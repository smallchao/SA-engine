//! 回头看的记录（track.rs）与桌面状态的只读口（view.rs）：最后已知的区、本回合进入、以咒语施放出来的来历、
//! 本回合施放与抓牌计数（换回合清零）、手牌上限与下地次数。

use mtg_engine::{Action, CardDb, Decision, Game, ObjectId, PlayerId, Step, Target, Zone};
use serde_json::json;

const P0: PlayerId = PlayerId(0);
const P1: PlayerId = PlayerId(1);

fn game() -> Game {
    let mut db = CardDb::from_texts([
        "Name:Mountain\nManaCost:no cost\nTypes:Basic Land Mountain\nOracle:",
        "Name:Shock\nManaCost:R\nTypes:Instant\nA:SP$ DealDamage | ValidTgts$ Any | NumDmg$ 2 | SpellDescription$ Shock deals 2 damage to any target.\nOracle:",
        "Name:Bear\nManaCost:1 G\nTypes:Creature Bear\nPT:2/2\nOracle:",
        "Name:Golem\nManaCost:2\nTypes:Artifact Creature Golem\nPT:2/2\nOracle:",
    ]);
    let sc: mtg_engine::scenario::Scenario = serde_json::from_value(json!({
        "name": "回头看", "start": { "turn": 2, "active": 0, "phase": "main1" },
        "players": [
            { "hand": ["Shock", "Shock", "Mountain", "Golem"], "battlefield": ["Mountain", "Mountain"], "library": ["Mountain", "Mountain", "Mountain"] },
            { "battlefield": ["Bear"], "library": ["Mountain", "Mountain", "Mountain"] }
        ]
    }))
    .unwrap();
    mtg_engine::scenario::build(&mut db, &sc).unwrap()
}

fn resolve_all(g: &mut Game) {
    for _ in 0..20 {
        if g.stack.is_empty() {
            return;
        }
        let Decision::Priority { player } = g.pending() else { panic!("{:?}", g.pending()) };
        g.submit(player, Action::Pass).unwrap();
    }
}

fn shocks(g: &Game) -> Vec<ObjectId> {
    g.player(P0).hand.iter().copied().filter(|&c| g.obj(c).def.name == "Shock").collect()
}

/// 熊被电震打死：旧对象记得离开前在战场；电震结算后的旧堆叠对象记得在堆叠；还在的就是现在的区
#[test]
fn last_known_zone_after_leaving() {
    let mut g = game();
    let bear = *g.battlefield.iter().find(|&&o| g.obj(o).def.name == "Bear").unwrap();
    let shock = shocks(&g)[0];
    assert_eq!(g.last_zone(shock), Zone::Hand);
    g.submit(P0, Action::cast(shock, vec![Target::Object(bear)])).unwrap();
    let on_stack = g.stack[0].card.expect("咒语的牌");
    resolve_all(&mut g);
    assert_eq!(g.obj(bear).zone, Zone::Gone);
    assert_eq!(g.last_zone(bear), Zone::Battlefield, "最后已知在战场");
    assert_eq!(g.last_zone(on_stack), Zone::Stack);
    let corpse = g.obj(bear).moved_to.expect("进了坟场");
    assert_eq!(g.last_zone(corpse), Zone::Graveyard);
}

/// 施放来历：咒语在堆叠上时看它自己；永久物咒语结算进场后，战场上的新对象接着记得是谁从哪里施放的；下的地不是施放的
#[test]
fn cast_info_remembers_who_and_from_where() {
    let mut g = game();
    let golem = *g.player(P0).hand.iter().find(|&&c| g.obj(c).def.name == "Golem").unwrap();
    assert_eq!(g.cast_info(golem), None, "手里的牌没施放过");
    g.submit(P0, Action::cast(golem, vec![])).unwrap();
    let on_stack = g.stack[0].card.unwrap();
    assert_eq!(g.cast_info(on_stack), Some((P0, Some(Zone::Hand))));
    resolve_all(&mut g);
    let on_bf = *g.battlefield.iter().find(|&&o| g.obj(o).def.name == "Golem").expect("魔像进场");
    assert_eq!(g.cast_info(on_bf), Some((P0, Some(Zone::Hand))), "来历跟到战场上的新对象");
    let land = *g.battlefield.iter().find(|&&o| g.obj(o).def.name == "Mountain").unwrap();
    assert_eq!(g.cast_info(land), None);
}

/// 风暴计数与抓牌计数：施放两个咒语记 2；换到下个回合清零；对手抓的记在对手名下
#[test]
fn per_turn_counters_reset_on_the_next_turn() {
    let mut g = game();
    assert_eq!(g.spells_cast_this_turn(), 0);
    for s in shocks(&g) {
        g.submit(P0, Action::cast(s, vec![Target::Player(P1)])).unwrap();
        resolve_all(&mut g);
    }
    assert_eq!(g.spells_cast_this_turn(), 2);
    assert_eq!(g.player(P1).life, 16);
    for _ in 0..60 {
        if g.active == P1 && g.step == Step::Main1 {
            break;
        }
        let (w, a) = mtg_engine::scenario::default_answer(&g).unwrap();
        g.submit(w, a).unwrap();
    }
    assert_eq!(g.active, P1);
    assert_eq!(g.spells_cast_this_turn(), 0, "新回合清零");
    assert_eq!(g.cards_drawn_this_turn(P1), 1, "对手抓牌步抓了一张");
    assert_eq!(g.cards_drawn_this_turn(P0), 0);
}

/// 本回合进入：这回合下的地算，到下个回合就不算了
#[test]
fn entered_this_turn_tracks_new_objects() {
    let mut g = game();
    let land = *g.player(P0).hand.iter().find(|&&c| g.obj(c).def.name == "Mountain").unwrap();
    g.submit(P0, Action::PlayLand { card: land, back: false }).unwrap();
    let played = g.obj(land).moved_to.unwrap_or(land);
    assert!(g.entered_this_turn(played), "刚下的地");
    for _ in 0..60 {
        if g.active == P1 && g.step == Step::Main1 {
            break;
        }
        let (w, a) = mtg_engine::scenario::default_answer(&g).unwrap();
        g.submit(w, a).unwrap();
    }
    assert!(!g.entered_this_turn(played), "换了回合就不是本回合进的了");
}

/// 手牌上限缺省 7；下地缺省一回合一次；没有君王
#[test]
fn table_state_defaults() {
    let g = game();
    assert_eq!(g.hand_size_limit(P0), Some(7));
    assert_eq!(g.land_plays_limit(P0), 1);
    assert_eq!(g.monarch(), None);
}
