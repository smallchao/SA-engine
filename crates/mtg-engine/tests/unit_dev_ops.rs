//! 开发者动作 `Game::dev`（dev.rs）：每种动作的效果与边界（张数夹在 1–60、法术力颜色下标、指示物不为负）、
//! 不合法的拒收且局面整个退回、双头巨人里直接获胜不连累队友、摆局面换掉写到的区。

use mtg_engine::card::CounterKind;
use mtg_engine::dev::{CardSpec, PlayerSpec, StateSpec};
use mtg_engine::{Action, CardDb, DevOp, EngineError, Game, ObjectId, PlayerId, Step, Target, Zone};
use serde_json::json;

const P0: PlayerId = PlayerId(0);
const P1: PlayerId = PlayerId(1);

fn db() -> CardDb {
    CardDb::from_texts([
        "Name:Mountain\nManaCost:no cost\nTypes:Basic Land Mountain\nOracle:",
        "Name:Bear\nManaCost:1 G\nTypes:Creature Bear\nPT:2/2\nOracle:",
        "Name:Shock\nManaCost:R\nTypes:Instant\nA:SP$ DealDamage | ValidTgts$ Any | NumDmg$ 2 | SpellDescription$ Shock deals 2 damage to any target.\nOracle:",
    ])
}

fn game() -> (Game, CardDb) {
    let mut db = db();
    let sc: mtg_engine::scenario::Scenario = serde_json::from_value(json!({
        "name": "开发者", "start": { "turn": 2, "active": 0, "phase": "main1" },
        "players": [
            { "hand": ["Shock"], "battlefield": ["Mountain", "Bear"], "library": ["Mountain", "Mountain"] },
            { "battlefield": ["Bear"], "library": ["Mountain", "Mountain"] }
        ]
    }))
    .unwrap();
    let g = mtg_engine::scenario::build(&mut db, &sc).unwrap();
    (g, db)
}

fn bf(g: &Game, name: &str, owner: PlayerId) -> ObjectId {
    *g.battlefield.iter().find(|&&o| g.obj(o).def.name == name && g.obj(o).owner == owner).unwrap()
}

fn illegal(r: Result<Vec<mtg_engine::Event>, EngineError>) -> String {
    match r {
        Err(EngineError::Illegal(why)) => why,
        other => panic!("该拒收：{other:?}"),
    }
}

#[test]
fn put_clamps_count_and_respects_library_bottom() {
    let (mut g, mut db) = game();
    let bear = db.get("Bear").unwrap();
    let hand = g.player(P0).hand.len();
    g.dev(DevOp::Put { owner: P0, def: bear.clone(), zone: Zone::Hand, count: 0, ready: false, bottom: false }).unwrap();
    assert_eq!(g.player(P0).hand.len(), hand + 1, "0 张按 1 张算");
    g.dev(DevOp::Put { owner: P1, def: bear.clone(), zone: Zone::Graveyard, count: 500, ready: false, bottom: false }).unwrap();
    assert_eq!(g.player(P1).graveyard.len(), 60, "最多 60 张");
    let top_before = *g.player(P0).library.last().unwrap();
    g.dev(DevOp::Put { owner: P0, def: bear.clone(), zone: Zone::Library, count: 1, ready: false, bottom: true }).unwrap();
    let lib = &g.player(P0).library;
    assert_eq!(g.obj(lib[0]).def.name, "Bear", "放到牌库底（引擎里第 0 张是底）");
    assert_eq!(*lib.last().unwrap(), top_before, "顶不变");
    g.dev(DevOp::Put { owner: P0, def: bear.clone(), zone: Zone::Library, count: 1, ready: false, bottom: false }).unwrap();
    assert_eq!(g.obj(*g.player(P0).library.last().unwrap()).def.name, "Bear", "不放底就放顶");
    let err = illegal(g.dev(DevOp::Put { owner: P0, def: bear.clone(), zone: Zone::Stack, count: 1, ready: false, bottom: false }));
    assert!(err.contains("只能放进"), "{err}");
    let err = illegal(g.dev(DevOp::Put { owner: PlayerId(5), def: bear, zone: Zone::Hand, count: 1, ready: false, bottom: false }));
    assert!(err.contains("没有这位牌手"));
}

/// 放进战场：ready 的不算召唤失调，能马上起动横置
#[test]
fn put_onto_battlefield_ready_or_sick() {
    let (mut g, mut db) = game();
    let bear = db.get("Bear").unwrap();
    let before = g.battlefield.len();
    g.dev(DevOp::Put { owner: P0, def: bear.clone(), zone: Zone::Battlefield, count: 2, ready: true, bottom: false }).unwrap();
    assert_eq!(g.battlefield.len(), before + 2);
    let fresh: Vec<ObjectId> = g.battlefield[before..].to_vec();
    assert!(fresh.iter().all(|&o| g.obj(o).controlled_since == 0), "ready：从回合开始就在");
    g.dev(DevOp::Put { owner: P0, def: bear, zone: Zone::Battlefield, count: 1, ready: false, bottom: false }).unwrap();
    let sick = *g.battlefield.last().unwrap();
    assert!(g.obj(sick).controlled_since >= g.turn, "不 ready 就是刚进场");
}

#[test]
fn tap_counters_and_life() {
    let (mut g, _) = game();
    let bear = bf(&g, "Bear", P0);
    g.dev(DevOp::Tap { card: bear, tapped: true }).unwrap();
    assert!(g.obj(bear).tapped);
    g.dev(DevOp::Tap { card: bear, tapped: false }).unwrap();
    assert!(!g.obj(bear).tapped);
    let shock = g.player(P0).hand[0];
    assert!(illegal(g.dev(DevOp::Tap { card: shock, tapped: true })).contains("战场上"));

    g.dev(DevOp::Counters { card: bear, kind: CounterKind::P1P1, delta: 3 }).unwrap();
    assert_eq!(g.obj(bear).counters.get(&CounterKind::P1P1), Some(&3));
    g.dev(DevOp::Counters { card: bear, kind: CounterKind::P1P1, delta: -1 }).unwrap();
    assert_eq!(g.obj(bear).counters.get(&CounterKind::P1P1).copied().unwrap_or(0), 2);

    let poison = CounterKind::Named("POISON".into());
    g.dev(DevOp::PlayerCounters { player: P1, kind: poison.clone(), delta: 4 }).unwrap();
    assert_eq!(g.player(P1).counters.get(&poison), Some(&4));
    g.dev(DevOp::PlayerCounters { player: P1, kind: poison.clone(), delta: -10 }).unwrap();
    assert!(g.player(P1).counters.get(&poison).is_none(), "减到 0 以下就是没有");

    g.dev(DevOp::Life { player: P1, life: 7 }).unwrap();
    assert_eq!(g.player(P1).life, 7);
}

/// 法术力：颜色下标 0–5（白蓝黑红绿无色），超出的丢掉
#[test]
fn mana_respects_color_indices() {
    let (mut g, _) = game();
    g.dev(DevOp::Mana { player: P0, colors: vec![3, 5, 9], amount: 2 }).unwrap();
    let counts = g.player(P0).pool.counts();
    assert_eq!(counts[3], 2, "红");
    assert_eq!(counts[5], 2, "无色");
    assert_eq!(counts.iter().sum::<u32>(), 4, "下标 9 丢掉：{counts:?}");
}

/// 挪牌：堆叠上的不能动；同区不动（牌库除外）；移出对局后再动报「不在了」
#[test]
fn move_and_remove_rules() {
    let (mut g, _) = game();
    let shock = g.player(P0).hand[0];
    let bear = bf(&g, "Bear", P1);
    g.submit(P0, Action::cast(shock, vec![Target::Object(bear)])).unwrap();
    let on_stack = g.stack[0].card.expect("咒语有牌");
    assert!(illegal(g.dev(DevOp::Move { card: on_stack, zone: Zone::Hand, bottom: false })).contains("堆叠"));
    assert!(illegal(g.dev(DevOp::Remove { card: on_stack })).contains("堆叠"));

    let (mut g, _) = game();
    let bear = bf(&g, "Bear", P0);
    g.dev(DevOp::Move { card: bear, zone: Zone::Battlefield, bottom: false }).unwrap();
    assert_eq!(g.obj(bear).zone, Zone::Battlefield, "同区不动、不换对象");
    g.dev(DevOp::Remove { card: bear }).unwrap();
    assert_eq!(g.obj(bear).zone, Zone::Gone);
    assert!(!g.battlefield.contains(&bear));
    assert!(illegal(g.dev(DevOp::Move { card: bear, zone: Zone::Hand, bottom: false })).contains("不在了"));
    assert!(illegal(g.dev(DevOp::Move { card: ObjectId(9999), zone: Zone::Hand, bottom: false })).contains("不在了"));
    let land = bf(&g, "Mountain", P0);
    assert!(illegal(g.dev(DevOp::Move { card: land, zone: Zone::Command, bottom: false })).contains("只能移到"));
}

/// 拒收的动作整个退回：局面一点没变
#[test]
fn rejected_ops_leave_the_game_untouched() {
    let (mut g, _) = game();
    let before = serde_json::to_string(&mtg_engine::scenario::snapshot(&g)).unwrap();
    assert!(g.dev(DevOp::RigRoll { result: 0 }).is_err(), "掷骰结果至少是 1");
    assert!(g.dev(DevOp::Life { player: PlayerId(3), life: 1 }).is_err());
    assert!(g.dev(DevOp::Shuffle { player: PlayerId(2) }).is_err());
    assert_eq!(serde_json::to_string(&mtg_engine::scenario::snapshot(&g)).unwrap(), before);
    g.dev(DevOp::RigRoll { result: 6 }).unwrap();
}

/// 直接获胜：其余牌手出局；双头巨人里队友一起赢；对局结束后开发者动作不收
#[test]
fn win_ends_the_game_but_spares_teammates() {
    let (mut g, _) = game();
    g.dev(DevOp::Win { player: P0 }).unwrap();
    assert!(g.player(P1).lost && !g.player(P0).lost);
    assert!(g.game_over.is_some());
    assert!(matches!(g.dev(DevOp::Life { player: P0, life: 3 }), Err(EngineError::GameOver)));

    let mut g = Game::new(4, 1);
    g.set_two_headed_giant();
    g.start_at(2, P0, Step::Main1);
    g.dev(DevOp::Win { player: PlayerId(1) }).unwrap();
    assert!(!g.player(P0).lost && !g.player(PlayerId(1)).lost, "队友不出局");
    assert!(g.player(PlayerId(2)).lost && g.player(PlayerId(3)).lost);
}

/// 摆局面：写到的区整个换掉（牌库第一张是顶），没写的区不动；回合与步骤跳过去；堆叠清空
#[test]
fn setup_replaces_only_the_zones_it_names() {
    let (mut g, mut db) = game();
    let shock = g.player(P0).hand[0];
    let bear = bf(&g, "Bear", P1);
    g.submit(P0, Action::cast(shock, vec![Target::Object(bear)])).unwrap();
    assert_eq!(g.stack.len(), 1);
    let mut card = |name: &str, tapped: bool| CardSpec { def: db.get(name).unwrap(), token: false, tapped, sick: false, counters: vec![], damage: 0, id: None, attached_to: None, links: Default::default() };
    let spec = StateSpec {
        day: None,
        turn: Some(5),
        active: Some(P1),
        step: Some(Step::Main2),
        players: vec![
            PlayerSpec { life: Some(11), zones: vec![(Zone::Library, vec![card("Bear", false), card("Mountain", false)])], ..Default::default() },
            PlayerSpec { zones: vec![(Zone::Battlefield, vec![card("Mountain", true)])], ..Default::default() },
        ],
    };
    g.dev(DevOp::Setup(Box::new(spec))).unwrap();
    assert!(g.stack.is_empty(), "堆叠清空");
    assert_eq!((g.turn, g.active, g.step), (5, P1, Step::Main2));
    assert_eq!(g.player(P0).life, 11);
    let lib = &g.player(P0).library;
    assert_eq!(lib.len(), 2);
    assert_eq!(g.obj(*lib.last().unwrap()).def.name, "Bear", "文件里第一张是顶");
    let theirs: Vec<ObjectId> = g.battlefield.iter().copied().filter(|&o| g.obj(o).controller == P1).collect();
    assert_eq!(theirs.len(), 1, "P1 的战场整个换掉：熊没了");
    assert_eq!(g.obj(theirs[0]).def.name, "Mountain");
    assert!(g.obj(theirs[0]).tapped);
    assert_eq!(g.battlefield.iter().filter(|&&o| g.obj(o).controller == P0).count(), 2, "P0 的战场没写，不动");
    let too_many = StateSpec { players: vec![PlayerSpec::default(); 3], ..Default::default() };
    assert!(illegal(g.dev(DevOp::Setup(Box::new(too_many)))).contains("3 位牌手"));
}
