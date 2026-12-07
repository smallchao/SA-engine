//! 合法动作是唯一出处（`Game::legal_actions`）：列出来的每一个提交都收；该有的有（下地、施放、让过），
//! 不该有的没有（一回合第二块地、对手回合的法术速度、付不起的）；非当事人一个都没有。

use mtg_engine::{Action, CardDb, Decision, Game, PlayerId, Step, Target, Zone};
use serde_json::json;

const P0: PlayerId = PlayerId(0);
const P1: PlayerId = PlayerId(1);

fn db() -> CardDb {
    CardDb::from_texts([
        "Name:Mountain\nManaCost:no cost\nTypes:Basic Land Mountain\nOracle:",
        "Name:Shock\nManaCost:R\nTypes:Instant\nA:SP$ DealDamage | ValidTgts$ Any | NumDmg$ 2 | SpellDescription$ Shock deals 2 damage to any target.\nOracle:",
        "Name:Ogre\nManaCost:2 R\nTypes:Creature Ogre\nPT:3/3\nOracle:",
        "Name:Lava Axe\nManaCost:4 R\nTypes:Sorcery\nA:SP$ DealDamage | ValidTgts$ Player | NumDmg$ 5 | SpellDescription$ Lava Axe deals 5 damage to target player.\nOracle:",
    ])
}

fn build(players: [serde_json::Value; 2], active: u8, phase: &str) -> Game {
    let sc: mtg_engine::scenario::Scenario = serde_json::from_value(json!({ "name": "合法动作", "players": players, "start": { "turn": 3, "active": active, "phase": phase } })).unwrap();
    mtg_engine::scenario::build(&mut db(), &sc).unwrap()
}

fn kinds(g: &Game, p: PlayerId) -> Vec<String> {
    let mut v: Vec<String> = g
        .legal_actions(p)
        .iter()
        .map(|a| match a {
            Action::Pass => "pass".to_string(),
            Action::PlayLand { card, .. } => format!("land:{}", g.obj(*card).def.name),
            Action::Cast { card, .. } => format!("cast:{}", g.obj(*card).def.name),
            Action::ActivateMana { source, .. } => format!("mana:{}", g.obj(*source).def.name),
            other => format!("{other:?}").split_whitespace().next().unwrap_or("").to_string(),
        })
        .collect();
    v.sort();
    v.dedup();
    v
}

/// 自己的行动阶段：能下地、能施放付得起的（电震、食人魔），熔岩斧付不起不列；对手什么都没有
#[test]
fn main_phase_lists_what_is_affordable() {
    let g = build(
        [json!({ "hand": ["Mountain", "Shock", "Ogre", "Lava Axe"], "battlefield": ["Mountain", "Mountain", "Mountain"], "library": ["Mountain"] }), json!({ "library": ["Mountain"] })],
        0,
        "main1",
    );
    let k = kinds(&g, P0);
    for want in ["pass", "land:Mountain", "cast:Shock", "cast:Ogre"] {
        assert!(k.contains(&want.to_string()), "少了 {want}：{k:?}");
    }
    assert!(!k.contains(&"cast:Lava Axe".to_string()), "5 费付不起：{k:?}");
    assert!(g.legal_actions(P1).is_empty());
}

/// 下过地之后不再列下地；堆叠上有东西时不列法术速度的（生物、法术），瞬间照列
#[test]
fn timing_restrictions() {
    let mut g = build(
        [json!({ "hand": ["Mountain", "Mountain", "Shock", "Shock", "Ogre"], "battlefield": ["Mountain", "Mountain", "Mountain"], "library": ["Mountain"] }), json!({ "library": ["Mountain"] })],
        0,
        "main1",
    );
    let land = *g.player(P0).hand.iter().find(|&&c| g.obj(c).def.name == "Mountain").unwrap();
    g.submit(P0, Action::PlayLand { card: land, back: false }).unwrap();
    assert!(!kinds(&g, P0).iter().any(|k| k.starts_with("land:")), "一回合一块地");
    let shock = *g.player(P0).hand.iter().find(|&&c| g.obj(c).def.name == "Shock").unwrap();
    g.submit(P0, Action::cast(shock, vec![Target::Player(P1)])).unwrap();
    let k = kinds(&g, P0);
    assert!(k.contains(&"cast:Shock".to_string()), "瞬间可以回应：{k:?}");
    assert!(!k.contains(&"cast:Ogre".to_string()), "堆叠非空：生物不能施放");
}

/// 别人的回合拿到优先权：只有瞬间速度的能做
#[test]
fn opponents_turn_allows_instants_only() {
    let g = build(
        [json!({ "library": ["Mountain"] }), json!({ "hand": ["Shock", "Ogre", "Mountain"], "battlefield": ["Mountain", "Mountain", "Mountain"], "library": ["Mountain"] })],
        0,
        "main1",
    );
    let mut g = g;
    g.submit(P0, Action::Pass).unwrap();
    assert_eq!(g.pending(), Decision::Priority { player: P1 });
    let k = kinds(&g, P1);
    assert!(k.contains(&"cast:Shock".to_string()), "{k:?}");
    assert!(!k.contains(&"cast:Ogre".to_string()) && !k.iter().any(|x| x.starts_with("land:")), "对手回合不能下地、放生物：{k:?}");
}

/// 一整局里每到一个优先权／宣告进攻，列出来的每个动作在副本上提交都收（列出来的就一定合法）
#[test]
fn every_listed_action_is_accepted() {
    let mut db = db();
    let mut g = Game::new(2, 4);
    for p in [P0, P1] {
        for i in 0..24 {
            g.create_card(p, db.get(["Mountain", "Mountain", "Shock", "Ogre"][i % 4]).unwrap(), Zone::Library);
        }
    }
    g.start(P0, 7);
    let mut checked = 0;
    for _ in 0..400 {
        if g.game_over.is_some() {
            break;
        }
        let d = g.pending();
        if let Some(who) = d.player() {
            if matches!(d, Decision::Priority { .. } | Decision::DeclareAttackers { .. }) {
                for a in g.legal_actions(who) {
                    let mut c = g.clone();
                    assert!(c.submit(who, a.clone()).is_ok(), "列出来却不收：{a:?}（{d:?}）");
                    checked += 1;
                }
            }
        }
        let Some((w, a)) = mtg_engine::scenario::default_answer(&g) else { break };
        g.submit(w, a).unwrap();
        if g.step == Step::Cleanup && g.turn > 12 {
            break;
        }
    }
    assert!(checked > 50, "检查过的动作太少：{checked}");
}

/// 不是他决定时提交：一律拒收、局面不动
#[test]
fn acting_out_of_turn_is_refused() {
    let mut g = build([json!({ "hand": ["Shock"], "battlefield": ["Mountain"], "library": ["Mountain"] }), json!({ "hand": ["Shock"], "battlefield": ["Mountain"], "library": ["Mountain"] })], 0, "main1");
    let theirs = g.player(P1).hand[0];
    let before = serde_json::to_string(&mtg_engine::scenario::snapshot(&g)).unwrap();
    assert!(g.submit(P1, Action::Pass).is_err());
    assert!(g.submit(P1, Action::cast(theirs, vec![Target::Player(P0)])).is_err());
    assert_eq!(serde_json::to_string(&mtg_engine::scenario::snapshot(&g)).unwrap(), before);
    let mine = g.player(P0).hand[0];
    assert!(g.submit(P0, Action::cast(mine, vec![Target::Object(theirs)])).is_err(), "目标不合法（对手手里的牌）");
    assert_eq!(serde_json::to_string(&mtg_engine::scenario::snapshot(&g)).unwrap(), before, "拒收不动局面");
}
