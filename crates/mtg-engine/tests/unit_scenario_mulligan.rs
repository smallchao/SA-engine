//! 测试场景层（scenario.rs）：摆局面的报错、动作执行、断言逐条报告没过的项；
//! 以及起手调度（伦敦调度）的公开流程：调度重抓、留手放底张数、多人局第一次免费、免费次数可改。

use mtg_engine::scenario::{self, Scenario};
use mtg_engine::{Action, CardDb, Decision, Game, PlayerId, Zone};
use serde_json::json;

const P0: PlayerId = PlayerId(0);

fn db() -> CardDb {
    CardDb::from_texts([
        "Name:Mountain\nManaCost:no cost\nTypes:Basic Land Mountain\nOracle:",
        "Name:Shock\nManaCost:R\nTypes:Instant\nA:SP$ DealDamage | ValidTgts$ Any | NumDmg$ 2 | SpellDescription$ Shock deals 2 damage to any target.\nOracle:",
        "Name:Bear\nManaCost:1 G\nTypes:Creature Bear\nPT:2/2\nOracle:",
    ])
}

fn sc(v: serde_json::Value) -> Scenario {
    serde_json::from_value(v).unwrap()
}

#[test]
fn build_reports_unknown_cards_and_steps() {
    let e = scenario::build(&mut db(), &sc(json!({ "name": "x", "players": [{ "hand": ["Nope"] }, {}], "start": { "turn": 1, "active": 0, "phase": "main1" } }))).err().unwrap();
    assert!(e.contains("Nope"), "{e}");
    let e = scenario::build(&mut db(), &sc(json!({ "name": "x", "players": [{}, {}], "start": { "turn": 1, "active": 0, "phase": "brunch" } }))).err().unwrap();
    assert!(e.contains("brunch"), "{e}");
}

/// 摆出来的局面：生命、各区、牌库顺序（第一张是顶）、主动牌手与步骤
#[test]
fn build_lays_out_the_position() {
    let g = scenario::build(
        &mut db(),
        &sc(json!({ "name": "x", "players": [
            { "life": 7, "library": ["Bear", "Mountain"], "hand": ["Shock"], "graveyard": ["Bear"], "exile": ["Shock"] },
            { "battlefield": ["Bear", "Mountain"] } ],
          "start": { "turn": 4, "active": 1, "phase": "main2" } })),
    )
    .unwrap();
    assert_eq!(g.player(P0).life, 7);
    assert_eq!(g.obj(*g.player(P0).library.last().unwrap()).def.name, "Bear", "第一张是牌库顶");
    assert_eq!(g.player(P0).graveyard.len(), 1);
    assert_eq!(g.player(P0).exile.len(), 1);
    assert_eq!(g.permanents_of(PlayerId(1)).len(), 2);
    assert_eq!((g.turn, g.active, g.step), (4, PlayerId(1), mtg_engine::Step::Main2));
    let s = scenario::snapshot(&g);
    assert_eq!(s.seats[0].hand, vec!["Shock".to_string()]);
    assert_eq!(s.seats[0].library, 2);
    assert_eq!(s.turn, 4);
}

/// 跑动作：施放电震打熊、让过到结算；断言都过时 check 为空
#[test]
fn run_executes_actions_and_check_passes() {
    let s = sc(json!({ "name": "电震打熊", "players": [
            { "hand": ["Shock"], "battlefield": ["Mountain"], "library": ["Mountain"] },
            { "battlefield": ["Bear"], "library": ["Mountain"] } ],
        "start": { "turn": 2, "active": 0, "phase": "main1" },
        "actions": [ { "seat": 0, "cast": "Shock", "targets": [ { "card": "Bear", "seat": 1 } ] }, { "passUntil": "stackEmpty" } ],
        "expect": [ { "seat": 1, "zone": "graveyard", "contains": ["Bear"], "count": 1 }, { "seat": 0, "permanent": "Mountain", "tapped": true }, { "player": 1, "life": 20 } ] }));
    let g = scenario::run(&mut db(), &s).unwrap();
    assert_eq!(scenario::check(&g, &s), Vec::<String>::new());
}

/// 断言没过：每一条各报一句，说清应该是什么、实际是什么
#[test]
fn check_reports_each_failed_expectation() {
    let s = sc(json!({ "name": "错的断言", "players": [ { "battlefield": ["Bear"], "library": ["Mountain"] }, { "library": ["Mountain"] } ],
        "start": { "turn": 2, "active": 0, "phase": "main1" },
        "expect": [
            { "player": 1, "life": 3 },
            { "seat": 0, "zone": "hand", "contains": ["Shock"] },
            { "seat": 0, "zone": "battlefield", "count": 5 },
            { "seat": 0, "zone": "sideboard" },
            { "seat": 0, "permanent": "Bear", "power": 9 },
            { "seat": 0, "permanent": "Ghost" },
            { "gameOver": true }
        ] }));
    let g = scenario::run(&mut db(), &s).unwrap();
    let fails = scenario::check(&g, &s);
    assert_eq!(fails.len(), 7, "{fails:#?}");
    assert!(fails[0].contains("生命应为 3，实际 20"));
    assert!(fails[1].contains("应有 Shock"));
    assert!(fails[2].contains("应有 5 张，实际 1"));
    assert!(fails[3].contains("不认识的区域 sideboard"));
    assert!(fails[4].contains("攻防应为 Some(9)"));
    assert!(fails[5].contains("场上应有 Ghost"));
    assert!(fails[6].contains("对局结束应为 true"));
}

/// 断言里同名牌要几张就得有几张（contains 逐张消耗）
#[test]
fn contains_counts_duplicates() {
    let s = sc(json!({ "name": "两只熊", "players": [ { "battlefield": ["Bear"], "library": ["Mountain"] }, { "library": ["Mountain"] } ],
        "start": { "turn": 2, "active": 0, "phase": "main1" },
        "expect": [ { "seat": 0, "zone": "battlefield", "contains": ["Bear", "Bear"] } ] }));
    let g = scenario::run(&mut db(), &s).unwrap();
    assert_eq!(scenario::check(&g, &s).len(), 1, "只有一只熊");
}

fn opening(players: usize) -> Game {
    let mut db = db();
    let mut g = Game::new(players, 9);
    for p in 0..players {
        for i in 0..30 {
            g.create_card(PlayerId(p as u8), db.get(["Mountain", "Shock", "Bear"][i % 3]).unwrap(), Zone::Library);
        }
    }
    g.start(P0, 7);
    g
}

fn mulligan_q(g: &Game) -> (PlayerId, Vec<mtg_engine::ObjectId>, u32, usize) {
    match g.pending() {
        Decision::Mulligan { player, hand, taken, bottom, .. } => (player, hand, taken, bottom),
        d => panic!("该是调度：{d:?}"),
    }
}

/// 先手先宣告；调度后重抓七张、放底数等于调度次数；留手时放底张数不对的拒收；放的牌到牌库底
#[test]
fn london_mulligan_flow() {
    let mut g = opening(2);
    let (who, hand, taken, bottom) = mulligan_q(&g);
    assert_eq!((who, hand.len(), taken, bottom), (P0, 7, 0, 0), "先手先问，七张，不用放底");
    g.submit(P0, Action::Mulligan { keep: false, bottom: vec![] }).unwrap();
    // 对手留手
    let (who, ..) = mulligan_q(&g);
    assert_eq!(who, PlayerId(1));
    g.submit(who, Action::Mulligan { keep: true, bottom: vec![] }).unwrap();
    let (who, hand, taken, bottom) = mulligan_q(&g);
    assert_eq!((who, hand.len(), taken, bottom), (P0, 7, 1, 1), "重抓七张，留手要放一张");
    assert!(g.submit(P0, Action::Mulligan { keep: true, bottom: vec![] }).is_err(), "少放了");
    assert!(g.submit(P0, Action::Mulligan { keep: true, bottom: vec![hand[0], hand[1]] }).is_err(), "多放了");
    assert!(g.submit(P0, Action::Mulligan { keep: true, bottom: vec![hand[0], hand[0]] }).is_err(), "放重复的");
    let outsider = *g.player(P0).library.last().unwrap();
    assert!(g.submit(P0, Action::Mulligan { keep: true, bottom: vec![outsider] }).is_err(), "不是手里的牌");
    g.submit(P0, Action::Mulligan { keep: true, bottom: vec![hand[3]] }).unwrap();
    assert_eq!(g.player(P0).hand.len(), 6);
    assert_eq!(g.player(P0).library[0], hand[3], "放的那张在牌库底");
    assert_eq!(g.obj(hand[3]).zone, Zone::Library);
    assert_eq!(g.player(PlayerId(1)).hand.len(), 7);
    assert!(!matches!(g.pending(), Decision::Mulligan { .. }), "都留了：开始第一回合");
}

/// 多人局第一次调度免费（不用放底）；可以改成不免费
#[test]
fn multiplayer_gets_one_free_mulligan_unless_overridden() {
    let mut g = opening(3);
    g.submit(P0, Action::Mulligan { keep: false, bottom: vec![] }).unwrap();
    for p in [1u8, 2] {
        g.submit(PlayerId(p), Action::Mulligan { keep: true, bottom: vec![] }).unwrap();
    }
    let (_, _, taken, bottom) = mulligan_q(&g);
    assert_eq!((taken, bottom), (1, 0), "多人局第一次免费");

    let mut g = opening(3);
    g.set_free_mulligans(0);
    g.submit(P0, Action::Mulligan { keep: false, bottom: vec![] }).unwrap();
    for p in [1u8, 2] {
        g.submit(PlayerId(p), Action::Mulligan { keep: true, bottom: vec![] }).unwrap();
    }
    assert_eq!(mulligan_q(&g).3, 1, "改成不免费");

    let mut g = opening(2);
    g.set_free_mulligans(2);
    g.submit(P0, Action::Mulligan { keep: false, bottom: vec![] }).unwrap();
    g.submit(PlayerId(1), Action::Mulligan { keep: true, bottom: vec![] }).unwrap();
    assert_eq!(mulligan_q(&g).3, 0, "双人局也能给免费次数");
}
