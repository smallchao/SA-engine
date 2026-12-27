//! 补齐牌库的那批牌（packages/own-card-scripts/gap-1226）真打一遍：读 SA-engine/cards 的正式脚本，
//! 重点是为它们新加的机制（诡局开局、重掷、随机召现、忠诚随场面走、牌库里的维持触发……）。

use std::path::PathBuf;

use mtg_engine::card::CounterKind;
use mtg_engine::decision::{Action, Choices, Decision, Purpose};
use mtg_engine::dev::DevOp;
use mtg_engine::ids::PlayerId;
use mtg_engine::scenario::{self, Scenario};
use mtg_engine::state::{Step, Target, Zone};
use mtg_engine::{CardDb, Game, ObjectId};

const P0: PlayerId = PlayerId(0);
const P1: PlayerId = PlayerId(1);

fn db() -> CardDb {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let local = manifest.join("../../cards/cardsfolder");
    CardDb::from_dir(if local.is_dir() { local } else { manifest.join("../../SA-engine/cards/cardsfolder") })
}

/// 全卡池（说出牌名、随机召现要它），整个测试文件只读一次
fn library() -> std::sync::Arc<mtg_engine::db::CardLibrary> {
    static LIB: std::sync::OnceLock<std::sync::Arc<mtg_engine::db::CardLibrary>> = std::sync::OnceLock::new();
    LIB.get_or_init(|| std::sync::Arc::new(mtg_engine::db::CardLibrary::new(db()))).clone()
}

/// 两边的场面照写；没写牌库的给 20 张海岛。不付费（随便施放）。
fn game(p0: &str, p1: &str, phase: &str) -> Game {
    let fill = |p: &str| if p.contains("\"library\"") { p.to_string() } else { format!("{p}{}\"library\":[{}]", if p.is_empty() { "" } else { "," }, vec!["\"Island\""; 20].join(",")) };
    let s: Scenario = serde_json::from_str(&format!(r#"{{ "name": "t", "players": [ {{ {} }}, {{ {} }} ], "start": {{ "turn": 4, "active": 0, "phase": "{phase}" }} }}"#, fill(p0), fill(p1))).unwrap();
    let mut g = scenario::run(&mut db(), &s).unwrap();
    for p in [P0, P1] {
        g.dev(DevOp::FreeSpells { player: p, on: true }).unwrap();
    }
    g
}

/// 一直答到堆叠空、轮到人行动；`pick` 给了回答就用它的。
fn settle(g: &mut Game, mut pick: impl FnMut(&Game, &Decision) -> Option<Action>) {
    for _ in 0..400 {
        let d = g.pending();
        if g.stack.is_empty() && g.resolving.is_none() && g.pending_triggers.is_empty() && matches!(d, Decision::Priority { .. } | Decision::GameOver { .. }) {
            return;
        }
        let who = d.player().unwrap();
        match pick(g, &d) {
            Some(a) => g.submit(who, a).unwrap(),
            None => {
                let (p, a) = scenario::default_answer(g).unwrap();
                g.submit(p, a).unwrap()
            }
        };
    }
    panic!("一直没停下来：{:?}", g.pending());
}

fn until(g: &mut Game, turn: u32, step: Step, mut pick: impl FnMut(&Game, &Decision) -> Option<Action>) {
    for _ in 0..800 {
        let d = g.pending();
        if g.turn == turn && g.step == step && g.stack.is_empty() && matches!(d, Decision::Priority { .. }) {
            return;
        }
        let who = d.player().unwrap();
        let a = pick(g, &d).unwrap_or_else(|| scenario::default_answer(g).unwrap().1);
        g.submit(who, a).unwrap();
    }
    panic!("没走到 {turn} {step:?}");
}

fn on(g: &Game, name: &str) -> Vec<ObjectId> {
    g.battlefield.iter().copied().filter(|&c| g.characteristics(c).name == name).collect()
}

fn hand(g: &Game, p: PlayerId, name: &str) -> ObjectId {
    g.player(p).hand.iter().copied().find(|&c| g.obj(c).def.name == name).unwrap_or_else(|| panic!("手里没有 {name}"))
}

fn cast(g: &mut Game, p: PlayerId, name: &str, targets: Vec<Vec<Target>>, x: u32) {
    let card = hand(g, p, name);
    g.submit(p, Action::Cast { card, choices: Choices { x, targets, ..Choices::default() } }).unwrap_or_else(|e| panic!("施放 {name}：{e:?}"));
}

fn pt(g: &Game, c: ObjectId) -> (i32, i32) {
    let c = g.characteristics(c);
    (c.power.unwrap(), c.toughness.unwrap())
}

fn counters(g: &Game, c: ObjectId, k: &str) -> i32 {
    g.obj(c).counters.get(&CounterKind::parse(k)).copied().unwrap_or(0)
}

#[test]
fn brass_infiniscope() {
    let mut g = game(r#""battlefield":["Brass Infiniscope","Mountain"],"hand":["Blaze","Shock"]"#, "", "main1");
    let s = on(&g, "Brass Infiniscope")[0];
    g.submit(P0, Action::ActivateMana { source: s, index: 0, color: None }).unwrap();
    assert_eq!(g.player(P0).pool.counts().iter().sum::<u32>(), 2, "产 {{C}}{{C}}");
    // 费用里没有 X 的不算
    cast(&mut g, P0, "Shock", vec![vec![Target::Player(P1)]], 0);
    settle(&mut g, |_, _| None);
    assert_eq!((g.player(P0).life, g.player(P0).hand.len()), (20, 1));
    cast(&mut g, P0, "Blaze", vec![vec![Target::Player(P1)]], 5);
    settle(&mut g, |_, _| None);
    assert_eq!(g.player(P0).life, 22, "X=5，回复一半向下取整");
    assert_eq!(g.player(P0).hand.len(), 1, "抓一张");
    assert_eq!(g.player(P1).life, 20 - 2 - 5);
}

#[test]
fn bob_loyalty_follows_beebles() {
    let mut g = game(r#""hand":["B.O.B. (Bevy of Beebles)"]"#, r#""hand":["Shock","Shock"]"#, "main1");
    cast(&mut g, P0, "B.O.B. (Bevy of Beebles)", vec![], 0);
    settle(&mut g, |_, _| None);
    let bob = on(&g, "B.O.B. (Bevy of Beebles)")[0];
    let state = |g: &Game| (counters(g, bob, "LOYALTY"), on(g, "Beeble Token").len());
    assert_eq!(state(&g), (4, 4));
    g.submit(P0, Action::Activate { source: bob, index: 0, choices: Choices { targets: vec![vec![]], ..Choices::default() } }).unwrap();
    settle(&mut g, |_, _| None);
    assert_eq!(state(&g), (5, 5), "+1 多一只比泊");
    let b = on(&g, "Beeble Token")[0];
    g.submit(P0, Action::Pass).unwrap();
    cast(&mut g, P1, "Shock", vec![vec![Target::Object(b)]], 0);
    settle(&mut g, |_, _| None);
    assert_eq!(state(&g), (4, 4), "死一只比泊，忠诚跟着少");
    g.submit(P0, Action::Pass).unwrap();
    cast(&mut g, P1, "Shock", vec![vec![Target::Object(bob)]], 0);
    settle(&mut g, |_, _| None);
    assert_eq!(state(&g), (2, 2), "忠诚少两点，牺牲两只");
}

#[test]
fn conspiracies_before_the_game() {
    let mut db = db();
    let mut g = Game::new(2, 7);
    for p in [P0, P1] {
        for _ in 0..30 {
            g.create_card(p, db.get("Island").unwrap(), Zone::Library);
        }
    }
    g.add_conspiracy(P1, db.get("Power Play").unwrap());
    g.add_conspiracy(P1, db.get("Backup Plan").unwrap());
    g.add_conspiracy(P0, db.get("Sovereign's Realm").unwrap());
    let agenda = g.add_conspiracy(P0, db.get("Immediate Action").unwrap());
    g.start(P0, 7);
    let mut named = 0;
    let mut piles = 0;
    for _ in 0..40 {
        let d = g.pending();
        let who = d.player().unwrap();
        let a = match &d {
            Decision::NameCard { player, .. } => {
                assert_eq!(*player, P0);
                named += 1;
                Action::NameCard { name: "Grizzly Bears".into() }
            }
            Decision::PickOptions { purpose: Purpose::ChoosePile, .. } => {
                assert_eq!(who, P1);
                assert_eq!(g.pile_question().map(|p| [p[0].len(), p[1].len()]), Some([7, 7]), "两手都给看");
                piles += 1;
                Action::PickOptions { picks: vec![1] }
            }
            Decision::Mulligan { .. } => Action::Mulligan { keep: true, bottom: vec![] },
            _ => break,
        };
        g.submit(who, a).unwrap();
    }
    assert_eq!((named, piles), (1, 1));
    assert_eq!(g.first_player, P1, "权力游戏：先手");
    assert_eq!(g.player(P0).hand.len(), 5, "君王领土：起手五张");
    assert_eq!((g.player(P1).hand.len(), g.player(P1).library.len()), (7, 23), "备用计划：留一手，另一手洗回");
    assert!(g.agenda_hidden(agenda));
    let bears = db.get("Grizzly Bears").unwrap();
    g.dev(DevOp::Put { owner: P0, def: bears, zone: Zone::Battlefield, count: 1, ready: false, bottom: false }).unwrap();
    let b = on(&g, "Grizzly Bears")[0];
    assert!(g.characteristics(b).keywords.contains(&mtg_engine::card::Keyword::Haste), "说中的生物有敏捷");
    assert!(!g.agenda_hidden(agenda), "用上了就公开");
}

#[test]
fn world_champion_from_library() {
    let mut lib = vec!["\"Island\""; 10];
    lib.insert(6, "\"1996 World Champion\"");
    let mut g = game(&format!(r#""hand":["Shock"],"library":[{}]"#, lib.join(",")), "", "main1");
    until(&mut g, 6, Step::Draw, |_, d| match d {
        Decision::PickOptions { player, min: 1, max: 1, options, .. } if *player == P0 && options.len() == 2 => Some(Action::yes(true)),
        Decision::PickCards { player, purpose: Purpose::Search, options, .. } if *player == P0 => Some(Action::PickCards { cards: options.clone() }),
        _ => None,
    });
    let h: Vec<String> = g.player(P0).hand.iter().map(|&c| g.obj(c).def.name.clone()).collect();
    assert_eq!(h, ["1996 World Champion"], "弃光手牌、放到牌库顶、随后抓到");
}

#[test]
fn solaflora_shares_what_she_wears() {
    let mut g = game(r#""battlefield":["Solaflora, Intergalactic Icon","Grizzly Bears"],"hand":["Holy Strength","Flight"]"#, r#""battlefield":["Grizzly Bears"]"#, "main1");
    let s = on(&g, "Solaflora, Intergalactic Icon")[0];
    let bears = on(&g, "Grizzly Bears");
    for a in ["Holy Strength", "Flight"] {
        cast(&mut g, P0, a, vec![vec![Target::Object(s)]], 0);
        settle(&mut g, |_, _| None);
    }
    g.dev(DevOp::Counters { card: s, kind: CounterKind::parse("P1P1"), delta: 2 }).unwrap();
    assert_eq!(pt(&g, s), (3 + 1 + 2, 3 + 2 + 2));
    assert_eq!(pt(&g, bears[0]), (2 + 1 + 2, 2 + 2 + 2), "灵气与指示物也算在你别的生物身上");
    assert!(g.characteristics(bears[0]).keywords.contains(&mtg_engine::card::Keyword::Flying));
    assert_eq!(pt(&g, bears[1]), (2, 2), "对手的不算");
}

#[test]
fn killer_cosplay_copies_named_card_until_unattached() {
    let mut g = game(r#""battlefield":["Killer Cosplay","Grizzly Bears","Hill Giant","Forest","Forest","Forest"]"#, "", "main1");
    g.set_card_library(library());
    let (e, b, h) = (on(&g, "Killer Cosplay")[0], on(&g, "Grizzly Bears")[0], on(&g, "Hill Giant")[0]);
    let equip = |g: &mut Game, c: ObjectId, name: &'static str| {
        g.dev(DevOp::Mana { player: P0, colors: vec![5], amount: 3 }).unwrap();
        g.submit(P0, Action::Activate { source: e, index: 0, choices: Choices { targets: vec![vec![Target::Object(c)]], ..Choices::default() } }).unwrap();
        settle(g, |_, d| matches!(d, Decision::NameCard { .. }).then(|| Action::NameCard { name: name.into() }));
    };
    equip(&mut g, b, "Runeclaw Bear");
    assert_eq!(g.characteristics(b).name, "Runeclaw Bear");
    equip(&mut g, h, "Hill Giant");
    assert_eq!(g.characteristics(b).name, "Grizzly Bears", "解开就变回来");
}

#[test]
fn suffocation_and_backdraft() {
    let mut g = game(r#""hand":["Suffocation","Backdraft"]"#, r#""hand":["Lava Axe"]"#, "main1");
    until(&mut g, 5, Step::Main1, |_, _| None);
    cast(&mut g, P1, "Lava Axe", vec![vec![Target::Player(P0)]], 0);
    settle(&mut g, |_, _| None);
    assert_eq!(g.player(P0).life, 15);
    g.submit(P1, Action::Pass).unwrap();
    cast(&mut g, P0, "Suffocation", vec![], 0);
    settle(&mut g, |_, _| None);
    assert_eq!(g.player(P1).life, 16);
    g.submit(P1, Action::Pass).unwrap();
    cast(&mut g, P0, "Backdraft", vec![], 0);
    settle(&mut g, |_, _| None);
    assert_eq!(g.player(P1).life, 14, "熔岩斧 5 点的一半");
}

#[test]
fn skyshroud_ambush_draws_only_on_a_win() {
    for (mine, theirs, drew) in [("Hill Giant", "Grizzly Bears", 1), ("Grizzly Bears", "Grizzly Bears", 0), ("Grizzly Bears", "Hill Giant", 0)] {
        let mut g = game(&format!(r#""battlefield":["{mine}"],"hand":["Skyshroud Ambush"]"#), &format!(r#""battlefield":["{theirs}"]"#), "main1");
        let (a, b) = (g.battlefield[0], g.battlefield[1]);
        cast(&mut g, P0, "Skyshroud Ambush", vec![vec![Target::Object(a)], vec![Target::Object(b)]], 0);
        settle(&mut g, |_, _| None);
        assert_eq!(g.player(P0).hand.len(), drew, "{mine} 打 {theirs}");
    }
}

#[test]
fn bronze_tablet_swaps_owners_unless_ten_life() {
    for pay in [false, true] {
        let mut g = game(r#""battlefield":["Bronze Tablet"]"#, r#""battlefield":["Hill Giant"]"#, "main1");
        let (t, h) = (on(&g, "Bronze Tablet")[0], on(&g, "Hill Giant")[0]);
        g.dev(DevOp::Mana { player: P0, colors: vec![5], amount: 4 }).unwrap();
        g.submit(P0, Action::Activate { source: t, index: 0, choices: Choices { targets: vec![vec![Target::Object(h)]], ..Choices::default() } }).unwrap();
        settle(&mut g, |_, d| matches!(d, Decision::PickOptions { player: P1, .. }).then(|| Action::yes(pay)));
        let find = |n: &str| g.objects.iter().rev().find(|o| o.def.name == n && o.moved_to.is_none()).map(|o| (o.owner, o.zone)).unwrap();
        if pay {
            assert_eq!(g.player(P1).life, 10);
            assert_eq!((find("Bronze Tablet"), find("Hill Giant")), ((P0, Zone::Graveyard), (P1, Zone::Exile)));
        } else {
            assert_eq!((find("Bronze Tablet"), find("Hill Giant")), ((P1, Zone::Exile), (P0, Zone::Exile)));
        }
    }
}

#[test]
fn arboria_protects_the_idle() {
    let mut g = game(r#""battlefield":["Arboria","Grizzly Bears"]"#, r#""battlefield":["Grizzly Bears"]"#, "main1");
    until(&mut g, 5, Step::Main1, |_, _| None);
    // 你上一个自己的回合什么也没做：对手攻不到你
    let can = |g: &mut Game| {
        let mut any = false;
        until(g, g.turn, Step::Main2, |_, d| {
            if let Decision::DeclareAttackers { .. } = d {
                any = !format!("{d:?}").contains("options: []");
            }
            None
        });
        any
    };
    let first = can(&mut g);
    until(&mut g, 6, Step::Main1, |_, _| None);
    let mut db = db();
    let shock = db.get("Shock").unwrap();
    g.dev(DevOp::Put { owner: P0, def: shock, zone: Zone::Hand, count: 1, ready: false, bottom: false }).unwrap();
    cast(&mut g, P0, "Shock", vec![vec![Target::Player(P1)]], 0);
    settle(&mut g, |_, _| None);
    until(&mut g, 7, Step::Main1, |_, _| None);
    assert_eq!((first, can(&mut g)), (false, true));
}

#[test]
fn wrath_of_sod_makes_colored_lands() {
    let mut g = game(r#""battlefield":["Grizzly Bears"],"hand":["Wrath of Sod"]"#, r#""battlefield":["Hill Giant"]"#, "main1");
    let (b, h) = (g.battlefield[0], g.battlefield[1]);
    cast(&mut g, P0, "Wrath of Sod", vec![], 0);
    settle(&mut g, |_, _| None);
    for c in [b, h] {
        let ch = g.characteristics(c);
        assert!(ch.is(mtg_engine::card::CardType::Land) && !ch.is(mtg_engine::card::CardType::Creature));
    }
    g.submit(P0, Action::ActivateMana { source: b, index: 0, color: None }).or_else(|_| g.submit(P0, Action::ActivateMana { source: b, index: 0, color: Some(mtg_engine::mana::Color::G) })).unwrap();
    assert_eq!(g.player(P0).pool.counts()[4], 1, "绿生物变的地产绿");
}

#[test]
fn champions_of_archery_second_commander() {
    let mut g = game(r#""battlefield":["Forest"],"hand":["Champions of Archery","Isamaru, Hound of Konda"]"#, "", "main1");
    let c = hand(&g, P0, "Champions of Archery");
    let adventure = g.legal_actions_of_card(P0, c).into_iter().find(|a| matches!(a, Action::Cast { choices, .. } if format!("{choices:?}").contains("Adventure") || format!("{choices:?}").contains("face: Some")));
    let adventure = adventure.unwrap_or_else(|| panic!("{:?}", g.legal_actions_of_card(P0, c)));
    g.submit(P0, adventure).unwrap();
    settle(&mut g, |_, d| match d {
        Decision::PickCards { options, .. } if !options.is_empty() => Some(Action::PickCards { cards: vec![options[0]] }),
        _ => None,
    });
    let cmd = g.command_cards_of(P0);
    assert_eq!(cmd.len(), 1);
    assert!(g.is_commander(cmd[0]), "放进命令区的也是你的指挥官");
}

#[test]
fn monitor_monitor_rerolls() {
    let mut g = game(r#""battlefield":["Monitor Monitor","Forest"],"hand":["Kharis & The Beholder"]"#, "", "main1");
    g.dev(DevOp::Mana { player: P0, colors: vec![5], amount: 2 }).unwrap();
    g.dev(DevOp::RigRoll { result: 1 }).unwrap();
    cast(&mut g, P0, "Kharis & The Beholder", vec![], 0);
    let mut asked = 0;
    settle(&mut g, |g, d| match d {
        Decision::PickOptions { purpose: Purpose::DieReroll, .. } | Decision::PickCards { purpose: Purpose::DieReroll, .. } => {
            asked += 1;
            let _ = g;
            None
        }
        _ => None,
    });
    assert!(asked >= 1, "掷完骰子问要不要重掷");
    assert_eq!(on(&g, "Human Token").len(), 1);
}

#[test]
fn random_conjure_uses_the_whole_pool() {
    let mut g = game(r#""hand":["Ornate Imitations"]"#, "", "main1");
    g.set_card_library(library());
    cast(&mut g, P0, "Ornate Imitations", vec![], 3);
    settle(&mut g, |_, _| None);
    let mut mv: Vec<u32> = g.objects.iter().filter(|o| o.zone == Zone::Battlefield && !o.token).map(|o| o.def.mana_cost.mana_value()).collect();
    mv.sort();
    assert!([1, 2, 3].iter().all(|n| mv.contains(n)), "法术力值 1、2、3 各一只：{mv:?}");
}

#[test]
fn mystical_archive_drafts_face_down_and_gives_it_back() {
    let mut g = game(r#""battlefield":["Island","Island"],"hand":["The Mystical Archive","Shock"]"#, r#""battlefield":["Grizzly Bears"]"#, "main1");
    g.set_card_library(library());
    let land = hand(&g, P0, "The Mystical Archive");
    g.submit(P0, Action::PlayLand { card: land, back: false }).unwrap();
    let mut offered = 0;
    settle(&mut g, |_, d| {
        if let Decision::PickOptions { options, .. } = d {
            offered = options.len();
            // 种子固定，亮出的三张里有它
            let at = options.iter().position(|o| format!("{o:?}").contains("Abrade")).expect("亮出磨损");
            return Some(Action::PickOptions { picks: vec![at] });
        }
        None
    });
    assert_eq!(offered, 3, "三张里挑一张");
    let a = on(&g, "The Mystical Archive")[0];
    let exiled: Vec<ObjectId> = g.objects.iter().filter(|o| o.zone == Zone::Exile).map(|o| o.id).collect();
    assert_eq!(exiled.len(), 1);
    assert!(!g.knows(P1, exiled[0]), "面朝下：对手不知道是什么");
    let name = g.obj(exiled[0]).card.name.clone();
    // 拿回手上
    g.dev(DevOp::Mana { player: P0, colors: vec![5], amount: 2 }).unwrap();
    g.submit(P0, Action::Activate { source: a, index: 0, choices: Choices::default() }).unwrap();
    settle(&mut g, |_, d| match d {
        Decision::PickCards { options, .. } => Some(Action::PickCards { cards: vec![options[0]] }),
        _ => None,
    });
    let back = hand(&g, P0, &name);
    // 两点任意色只能施放不在起始套牌里的牌
    g.dev(DevOp::Tap { card: a, tapped: false }).unwrap();
    g.dev(DevOp::FreeSpells { player: P0, on: false }).unwrap();
    g.dev(DevOp::Mana { player: P0, colors: vec![5], amount: 1 }).unwrap();
    g.submit(P0, Action::ActivateMana { source: a, index: 1, color: Some(mtg_engine::mana::Color::R) }).unwrap();
    settle(&mut g, |_, _| None);
    let shock = hand(&g, P0, "Shock");
    let castable = |g: &Game, c: ObjectId| g.legal_actions_of_card(P0, c).iter().any(|a| matches!(a, Action::Cast { .. }));
    assert!(!castable(&g, shock), "电击在起始套牌里，付不了：{:?}", g.player(P0).pool.counts());
    assert!(g.player(P0).pool.counts().iter().sum::<u32>() >= 2, "产两点");
    assert!(castable(&g, back), "召来的不在起始套牌里，付得了");
}

#[test]
fn limitless_rekindling_casts_what_it_conjures() {
    let mut g = game(r#""hand":["Limitless Rekindling"]"#, r#""battlefield":["Grizzly Bears"]"#, "main1");
    g.set_card_library(library());
    let c = hand(&g, P0, "Limitless Rekindling");
    g.submit(P0, Action::Cast { card: c, choices: Choices::default() }).unwrap();
    settle(&mut g, |_, _| None);
    g.dev(DevOp::FreeSpells { player: P0, on: false }).unwrap();
    let made: Vec<ObjectId> = g.players.iter().flat_map(|p| p.exile.iter().copied()).collect();
    assert_eq!(made.len(), 1);
    // 没有法术力也能施放；要目标的可能此刻没有合法目标，看许可而不是看能不能放
    assert!(!g.play_permits(P0, made[0]).is_empty(), "{}", g.obj(made[0]).card.name);
}
