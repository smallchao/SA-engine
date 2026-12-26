//! 玩家反馈 12-26 回归测试（加载 cards 正式版脚本）。

use std::path::PathBuf;

use mtg_engine::card::CounterKind;
use mtg_engine::decision::{Action, Decision};
use mtg_engine::ids::PlayerId;
use mtg_engine::scenario::{self, Scenario};
use mtg_engine::state::{Step, Target, Zone};
use mtg_engine::{CardDb, Game, ObjectId};

const P0: PlayerId = PlayerId(0);
const P1: PlayerId = PlayerId(1);

const ISLAND: &str = "Name:Island\nManaCost:no cost\nTypes:Basic Land Island\nA:AB$ Mana | Cost$ T | Produced$ U | SpellDescription$ Add {U}.\nOracle:";
const FOREST: &str = "Name:Forest\nManaCost:no cost\nTypes:Basic Land Forest\nA:AB$ Mana | Cost$ T | Produced$ G | SpellDescription$ Add {G}.\nOracle:";
const BEAR: &str = "Name:Grizzly Bears\nManaCost:1 G\nTypes:Creature Bear\nPT:2/2\nOracle:";
const L: &str = r#""library": ["Island","Forest","Island","Forest","Island","Forest","Island","Forest","Island","Forest","Island","Forest"]"#;

/// 引擎有两份（SA-engine 与主仓库副本），正式版脚本都在 SA-engine/cards
fn cards_dir() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let local = manifest.join("../../cards");
    if local.is_dir() { local } else { manifest.join("../../SA-engine/cards") }
}

fn card(rel: &str) -> String {
    let p = cards_dir().join("cardsfolder").join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("读取 {} 失败：{e}", p.display()))
}

fn game(cards: &[&str], p0: &str, p1: &str, active: usize, phase: &str) -> Game {
    let loaded: Vec<String> = cards.iter().map(|c| card(c)).collect();
    let mut texts = vec![ISLAND, FOREST, BEAR];
    texts.extend(loaded.iter().map(String::as_str));
    let mut db = CardDb::from_texts(texts);
    let s: Scenario = serde_json::from_str(&format!(r#"{{ "name": "t", "players": [ {{ {p0} }}, {{ {p1} }} ], "start": {{ "turn": 4, "active": {active}, "phase": "{phase}" }} }}"#)).unwrap();
    scenario::run(&mut db, &s).unwrap()
}

fn step1(g: &mut Game) {
    let (p, a) = scenario::default_answer(g).unwrap();
    g.submit(p, a).unwrap();
}

fn settle(g: &mut Game) {
    for _ in 0..200 {
        if g.stack.is_empty() && g.resolving.is_none() && g.pending_triggers.is_empty() && matches!(g.pending(), Decision::Priority { .. }) {
            return;
        }
        step1(g);
    }
}

fn all(g: &Game, name: &str) -> Vec<ObjectId> {
    g.battlefield.iter().copied().filter(|&c| g.obj(c).def.name == name).collect()
}

/// 在 `active` 的回合由 P0 施放角鲸，回它进场后是不是横置
fn whale_enters_tapped(active: usize) -> bool {
    let islands = vec!["\"Island\""; 6].join(",");
    let mut g = game(&["h/horned_loch_whale.txt"], &format!(r#""battlefield":[{islands}],"hand":["Horned Loch-Whale"],{L}"#), L, active, "main1");
    if active == 1 {
        g.submit(P1, Action::Pass).unwrap();
    }
    let c = g.player(P0).hand[0];
    let cast = g.legal_actions_of_card(P0, c).into_iter().find(|a| matches!(a, Action::Cast { .. })).expect("能施放");
    g.submit(P0, cast).unwrap();
    settle(&mut g);
    let w = all(&g, "Horned Loch-Whale")[0];
    g.obj(w).tapped
}

/// 「除非是你的回合，否则横置进场」：`PlayerTurn$ False` 曾被当成没写
#[test]
fn horned_loch_whale_is_untapped_on_your_turn() {
    assert!(!whale_enters_tapped(0), "自己的回合：未横置");
    assert!(whale_enters_tapped(1), "对手的回合：横置");
}

/// 泰坦第三章只指一个；两个同名生物只有被指的那个长大
#[test]
fn titan_pumps_only_the_target() {
    let mut g = game(&["s/summon_titan.txt"], &format!(r#""battlefield":["Summon: Titan","Grizzly Bears","Grizzly Bears","Forest","Forest","Forest"],{L}"#), L, 1, "main1");
    let t = all(&g, "Summon: Titan")[0];
    std::sync::Arc::make_mut(&mut g.objects[t.0 as usize]).counters.insert(CounterKind::parse("LORE"), 2);
    let bears = all(&g, "Grizzly Bears");
    let mut asked = 0;
    for _ in 0..400 {
        if g.turn == 5 && g.step == Step::Main1 && g.stack.is_empty() && g.pending_triggers.is_empty() && g.resolving.is_none() && asked > 0 {
            break;
        }
        if let Decision::PickTargets { player, min, max, options, .. } = g.pending() {
            assert!(bears.iter().all(|&b| options.contains(&Target::Object(b))));
            assert_eq!((min, max), (1, 1));
            asked += 1;
            g.submit(player, Action::PickTargets { targets: vec![Target::Object(bears[0])] }).unwrap();
            continue;
        }
        step1(&mut g);
    }
    assert_eq!(asked, 1);
    let pt: Vec<_> = bears.iter().map(|&b| (g.characteristics(b).power, g.characteristics(b).toughness)).collect();
    assert_eq!(pt, [(Some(5), Some(5)), (Some(2), Some(2))]);
    assert!(g.obj(t).moved_to.is_some(), "第三章后牺牲");
}

/// 泰坦从手里打出、三章自然走完；两只一模一样的陆行鸟衍生物里也只有被指的那只长大
#[test]
fn titan_pumps_one_of_two_identical_tokens() {
    let token = std::fs::read_to_string(cards_dir().join("tokenscripts/g_2_2_bird_landfall_pump.txt")).unwrap();
    let texts = [ISLAND.to_string(), FOREST.to_string(), BEAR.to_string(), card("s/summon_titan.txt"), card("s/sidequest_raise_a_chocobo.txt")];
    let mut db = CardDb::from_texts(texts.iter().map(String::as_str).collect::<Vec<_>>());
    db.add_token_script("g_2_2_bird_landfall_pump", &token);
    let forests = vec!["\"Forest\""; 9].join(",");
    let s: Scenario = serde_json::from_str(&format!(
        r#"{{ "name": "t", "players": [ {{ "battlefield":[{forests}],"hand":["Sidequest: Raise a Chocobo","Sidequest: Raise a Chocobo","Summon: Titan"],{L} }}, {{ {L} }} ], "start": {{ "turn": 4, "active": 0, "phase": "main1" }} }}"#
    ))
    .unwrap();
    let mut g = scenario::run(&mut db, &s).unwrap();
    for _ in 0..3 {
        let hand = g.player(P0).hand.clone();
        let cast = hand.iter().flat_map(|&c| g.legal_actions_of_card(P0, c)).find(|a| matches!(a, Action::Cast { .. })).expect("能施放");
        g.submit(P0, cast).unwrap();
        settle(&mut g);
    }
    let birds: Vec<ObjectId> = g.battlefield.iter().copied().filter(|&c| g.obj(c).token).collect();
    assert_eq!(birds.len(), 2);
    let mut asked = 0;
    for _ in 0..2000 {
        if let Decision::PickTargets { player, min, max, .. } = g.pending() {
            assert_eq!((min, max), (1, 1));
            asked += 1;
            g.submit(player, Action::PickTargets { targets: vec![Target::Object(birds[1])] }).unwrap();
            settle(&mut g);
            break;
        }
        step1(&mut g);
    }
    assert_eq!(asked, 1, "只有第三章指目标");
    let lands = g.battlefield.iter().filter(|&&c| g.obj(c).controller == P0 && g.characteristics(c).types.has_subtype("Forest") | g.characteristics(c).types.has_subtype("Island")).count() as i32;
    assert_eq!(g.characteristics(birds[0]).power, Some(2), "没被指的那只不变");
    assert_eq!(g.characteristics(birds[1]).power, Some(2 + lands));
}

const GROWTH: &str = "Name:Giant Growth\nManaCost:G\nTypes:Instant\nA:SP$ Pump | ValidTgts$ Creature | NumAtt$ +3 | NumDef$ +3 | SpellDescription$ Target creature gets +3/+3 until end of turn.\nOracle:Target creature gets +3/+3 until end of turn.";

fn cast_named(g: &mut Game, p: PlayerId, name: &str) {
    let c = *g.player(p).hand.iter().find(|&&c| g.obj(c).def.name == name).unwrap_or_else(|| panic!("手里没有 {name}"));
    let a = g.legal_actions_of_card(p, c).into_iter().find(|a| matches!(a, Action::Cast { .. })).unwrap_or_else(|| panic!("不能施放 {name}"));
    g.submit(p, a).unwrap();
}

fn can_cast(g: &Game, p: PlayerId, name: &str) -> bool {
    let c = *g.player(p).hand.iter().find(|&&c| g.obj(c).def.name == name).unwrap();
    g.legal_actions_of_card(p, c).iter().any(|a| matches!(a, Action::Cast { .. }))
}

fn game_with(extra: &[String], p0: &str, p1: &str) -> Game {
    let mut texts = vec![ISLAND, FOREST, BEAR, GROWTH, "Name:Plains\nManaCost:no cost\nTypes:Basic Land Plains\nA:AB$ Mana | Cost$ T | Produced$ W | SpellDescription$ Add {W}.\nOracle:"];
    texts.extend(extra.iter().map(String::as_str));
    let mut db = CardDb::from_texts(texts);
    let s: Scenario = serde_json::from_str(&format!(r#"{{ "name": "t", "players": [ {{ {p0} }}, {{ {p1} }} ], "start": {{ "turn": 4, "active": 0, "phase": "main1" }} }}"#)).unwrap();
    scenario::run(&mut db, &s).unwrap()
}

/// 即决驳斥：放逐所有其他咒语（自己的、对手的）
#[test]
fn summary_dismissal_exiles_other_spells() {
    let mut g = game_with(
        &[card("s/summary_dismissal.txt")],
        &format!(r#""battlefield":["Forest","Forest","Grizzly Bears"],"hand":["Giant Growth","Giant Growth"],{L}"#),
        &format!(r#""battlefield":["Island","Island","Island","Island"],"hand":["Summary Dismissal"],{L}"#),
    );
    cast_named(&mut g, P0, "Giant Growth");
    cast_named(&mut g, P0, "Giant Growth");
    g.submit(P0, Action::Pass).unwrap();
    cast_named(&mut g, P1, "Summary Dismissal");
    assert_eq!(g.stack.len(), 3);
    settle(&mut g);
    let names = |v: &[ObjectId]| v.iter().map(|&c| g.obj(c).def.name.clone()).collect::<Vec<_>>();
    let exiled: Vec<ObjectId> = g.objects.iter().filter(|o| o.moved_to.is_none() && o.zone == Zone::Exile).map(|o| o.id).collect();
    assert_eq!(names(&exiled), ["Giant Growth", "Giant Growth"], "坟场 {:?}", names(&g.player(P0).graveyard));
    assert_eq!(g.characteristics(all(&g, "Grizzly Bears")[0]).power, Some(2));
}

/// 反射法师：弹回去的生物，拥有者直到你的下一个回合都不能施放
#[test]
fn reflector_mage_locks_the_name() {
    let mut g = game_with(
        &[card("r/reflector_mage.txt")],
        &format!(r#""battlefield":["Island","Island","Plains"],"hand":["Reflector Mage"],{L}"#),
        &format!(r#""battlefield":["Forest","Forest","Grizzly Bears"],"hand":[],{L}"#),
    );
    cast_named(&mut g, P0, "Reflector Mage");
    settle(&mut g);
    assert!(g.player(P1).hand.iter().any(|&c| g.obj(c).def.name == "Grizzly Bears"), "弹回手");
    for _ in 0..500 {
        if g.turn == 5 && g.step == Step::Main1 && matches!(g.pending(), Decision::Priority { player } if player == P1) { break; }
        step1(&mut g);
    }
    assert_eq!((g.turn, g.step), (5, Step::Main1));
    assert!(!can_cast(&g, P1, "Grizzly Bears"), "对手回合里不能施放同名的");
    for _ in 0..1500 {
        if g.turn == 7 && g.step == Step::Main1 { break; }
        step1(&mut g);
    }
    assert!(can_cast(&g, P1, "Grizzly Bears"), "过了你的下一个回合就能施放");
}

/// 即决驳斥的后半句：反击所有异能；不能被反击的咒语照样放逐
#[test]
fn summary_dismissal_counters_abilities() {
    let monk = "Name:Life Monk\nManaCost:W\nTypes:Creature Monk\nPT:1/1\nT:Mode$ SpellCast | ValidCard$ Card | ValidActivatingPlayer$ You | TriggerZones$ Battlefield | Execute$ TrigGain | TriggerDescription$ Whenever you cast a spell, you gain 5 life.\nSVar:TrigGain:DB$ GainLife | Defined$ You | LifeAmount$ 5\nOracle:Whenever you cast a spell, you gain 5 life.".to_string();
    let bear = "Name:Sure Bear\nManaCost:G\nTypes:Creature Bear\nPT:2/2\nR:Event$ Counter | ValidCard$ Card.Self | ValidSA$ Spell | Layer$ CantHappen | ActiveZones$ Stack | Description$ This spell can't be countered.\nOracle:This spell can't be countered.".to_string();
    let mut g = game_with(
        &[card("s/summary_dismissal.txt"), monk, bear],
        &format!(r#""battlefield":["Forest","Life Monk"],"hand":["Sure Bear"],{L}"#),
        &format!(r#""battlefield":["Island","Island","Island","Island"],"hand":["Summary Dismissal"],{L}"#),
    );
    let life = g.player(P0).life;
    cast_named(&mut g, P0, "Sure Bear");
    g.submit(P0, Action::Pass).unwrap();
    assert_eq!(g.stack.len(), 2, "咒语和触发都在堆叠上");
    cast_named(&mut g, P1, "Summary Dismissal");
    settle(&mut g);
    assert_eq!(g.player(P0).life, life, "触发被反击");
    assert!(g.objects.iter().any(|o| o.def.name == "Sure Bear" && o.zone == Zone::Exile && o.moved_to.is_none()));
}
