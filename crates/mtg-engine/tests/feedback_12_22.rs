//! 玩家反馈 12-22 回归测试（加载 cards 正式版脚本）。

use std::path::PathBuf;

use mtg_engine::card::CounterKind;
use mtg_engine::decision::{Action, Choices, Decision, Opt, Purpose};
use mtg_engine::ids::PlayerId;
use mtg_engine::scenario::{self, Scenario};
use mtg_engine::state::{Step, Target, Zone};
use mtg_engine::{CardDb, Game};

const P0: PlayerId = PlayerId(0);
const P1: PlayerId = PlayerId(1);

const BASE_LANDS: &[&str] = &[
    "Name:Plains\nManaCost:no cost\nTypes:Basic Land Plains\nA:AB$ Mana | Cost$ T | Produced$ W | SpellDescription$ Add {W}.\nOracle:",
    "Name:Island\nManaCost:no cost\nTypes:Basic Land Island\nA:AB$ Mana | Cost$ T | Produced$ U | SpellDescription$ Add {U}.\nOracle:",
    "Name:Swamp\nManaCost:no cost\nTypes:Basic Land Swamp\nA:AB$ Mana | Cost$ T | Produced$ B | SpellDescription$ Add {B}.\nOracle:",
    "Name:Mountain\nManaCost:no cost\nTypes:Basic Land Mountain\nA:AB$ Mana | Cost$ T | Produced$ R | SpellDescription$ Add {R}.\nOracle:",
    "Name:Forest\nManaCost:no cost\nTypes:Basic Land Forest\nA:AB$ Mana | Cost$ T | Produced$ G | SpellDescription$ Add {G}.\nOracle:",
];

const BEAR: &str = "Name:Grizzly Bears\nManaCost:1 G\nTypes:Creature Bear\nPT:2/2\nOracle:";
const GIANT: &str = "Name:Hill Giant\nManaCost:3 R\nTypes:Creature Giant\nPT:3/3\nOracle:";
const SHORT_SWORD: &str = "Name:Short Sword\nManaCost:1\nTypes:Artifact Equipment\nS:Mode$ Continuous | Affected$ Creature.EquippedBy | AddPower$ 1 | AddToughness$ 1 | Description$ Equipped creature gets +1/+1.\nK:Equip:1\nOracle:Equipped creature gets +1/+1.\\nEquip {1}";

fn sa_cards_dir() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let local = manifest.join("../../cards");
    if local.is_dir() {
        local
    } else {
        manifest.join("../../SA-engine/cards")
    }
}

fn read_sa_card(rel: &str) -> String {
    let p = sa_cards_dir().join("cardsfolder").join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("读取 {} 失败：{e}", p.display()))
}

fn read_sa_token(name: &str) -> String {
    let p = sa_cards_dir().join("tokenscripts").join(format!("{name}.txt"));
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("读取 {} 失败：{e}", p.display()))
}

fn make_db(sa_cards: &[&str], sa_tokens: &[&str], extra: &[&str]) -> CardDb {
    let loaded: Vec<String> = sa_cards.iter().map(|rel| read_sa_card(rel)).collect();
    let mut texts: Vec<&str> = BASE_LANDS.to_vec();
    texts.extend_from_slice(extra);
    texts.extend(loaded.iter().map(|s| s.as_str()));
    let mut db = CardDb::from_texts(texts);
    for tok in sa_tokens {
        db.add_token_script(tok, &read_sa_token(tok));
    }
    db
}

fn drain_stack(g: &mut Game) {
    for _ in 0..120 {
        if g.stack.is_empty() && g.resolving.is_none() && g.pending_triggers.is_empty() && matches!(g.pending(), Decision::Priority { .. }) {
            break;
        }
        let (p, a) = scenario::default_answer(g).unwrap();
        g.submit(p, a).unwrap();
    }
}


fn game(cards: &[&str], tokens: &[&str], p0: &str, p1: &str, phase: &str) -> Game {
    let mut db = make_db(cards, tokens, &[BEAR, GIANT, SHORT_SWORD]);
    let s: Scenario = serde_json::from_str(&format!(r#"{{ "name": "t", "players": [ {{ {p0} }}, {{ {p1} }} ], "start": {{ "turn": 4, "active": 0, "phase": "{phase}" }} }}"#)).unwrap();
    scenario::run(&mut db, &s).unwrap()
}
fn id(g: &Game, name: &str) -> mtg_engine::ObjectId {
    g.objects.iter().rev().find(|o| o.moved_to.is_none() && g.obj(o.id).def.name == name).unwrap_or_else(|| panic!("没有 {name}")).id
}
fn cid(g: &Game, name: &str) -> mtg_engine::ObjectId {
    // 手里的优先（坟场里可能有同名的）
    [P0, P1].iter().flat_map(|&p| g.player(p).hand.iter().copied()).find(|&c| g.obj(c).def.name == name).unwrap_or_else(|| id(g, name))
}
fn casts(g: &Game, p: PlayerId, name: &str) -> Vec<Choices> {
    let c = cid(g, name);
    g.legal_actions_of_card(p, c).into_iter().filter_map(|a| if let Action::Cast { choices, .. } = a { Some(choices) } else { None }).collect()
}
fn cast(g: &mut Game, p: PlayerId, name: &str, f: impl Fn(&Choices) -> bool) {
    let c = cid(g, name);
    let ch = casts(g, p, name).into_iter().find(|x| f(x)).unwrap_or_else(|| panic!("不能施放 {name}"));
    g.submit(p, Action::Cast { card: c, choices: ch }).unwrap();
}
fn hits(c: &Choices, t: Target) -> bool {
    c.targets.iter().flatten().any(|x| *x == t)
}
fn step1(g: &mut Game) {
    let d = g.pending();
    let (p, a) = scenario::default_answer(g).unwrap();
    if !matches!(d, Decision::Priority { .. }) { eprintln!("  T{} {:?} {d:?} → {a:?}", g.turn, g.step); }
    g.submit(p, a).unwrap();
}
fn settle(g: &mut Game) {
    for _ in 0..200 {
        if g.stack.is_empty() && g.resolving.is_none() && g.pending_triggers.is_empty() && matches!(g.pending(), Decision::Priority { .. } | Decision::GameOver { .. }) { break; }
        step1(g);
    }
}
fn to_step(g: &mut Game, turn: u32, s: Step) {
    for _ in 0..2000 { if g.turn == turn && g.step == s { return; } step1(g); }
    panic!("走不到 {turn} {s:?}，停在 {} {:?}", g.turn, g.step);
}
fn board(g: &Game, p: PlayerId) -> Vec<String> { g.battlefield.iter().filter(|&&c| g.obj(c).controller == p).map(|&c| g.obj(c).def.name.clone()).collect() }
fn names(g: &Game, v: &[mtg_engine::ObjectId]) -> Vec<String> { v.iter().map(|&c| g.obj(c).def.name.clone()).collect() }
const L: &str = r#""library": ["Island","Forest","Island","Forest","Island","Forest","Island","Forest"]"#;

#[test]
fn a01_yume_assist() {
    let g = game(&["y/yume_chronicler_of_valor.txt"], &[], &format!(r#""battlefield":["Yume, Chronicler of Valor","Forest","Forest"],"hand":["Hill Giant","Grizzly Bears"],{L}"#).replace("Forest\"],\"hand", "Mountain\"],\"hand"), &format!(r#""battlefield":["Island","Island","Island"],{L}"#), "main1");
    eprintln!("giant {:?}", casts(&g, P0, "Hill Giant"));
    eprintln!("bears {:?}", casts(&g, P0, "Grizzly Bears"));
    assert!(casts(&g, P0, "Hill Giant").iter().any(|c| c.assist == Some(P1)));
}
#[test]
fn a02_doctor_copy_upkeep() {
    let lib: Vec<String> = std::iter::repeat("\"Forest\"".into()).take(16).chain(["\"The Ninth Doctor\"".to_string()]).collect();
    let _ = lib;
    let mut g = game(&["t/the_fourteenth_doctor.txt","t/the_ninth_doctor.txt","r/regenerations_restored.txt"], &[], r#""battlefield":["Mountain","Forest","Plains","Island","Island","Regenerations Restored"],"hand":["The Fourteenth Doctor"],"library":["The Ninth Doctor","Island","Forest","Island","Forest","Island","Forest","Island","Forest","Island","Forest","Island","Forest","Island","Forest","Island","Forest","Island","Forest","Island","Forest","Island","Forest"]"#, &format!(r#"{L}"#), "main1");
    let r = id(&g, "Regenerations Restored");
    std::sync::Arc::make_mut(&mut g.objects[r.0 as usize]).counters.insert(CounterKind::parse("TIME"), 5);
    cast(&mut g, P0, "The Fourteenth Doctor", |_| true);
    for _ in 0..40 {
        if let Decision::PickCards { player, purpose: Purpose::CopyChoice, options, .. } = g.pending() { g.submit(player, Action::PickCards { cards: vec![options[0]] }).unwrap(); break; }
        step1(&mut g);
    }
    settle(&mut g);
    eprintln!("{:?}", board(&g, P0));
    let doc = *g.battlefield.iter().last().unwrap();
    eprintln!("copy = {:?} def {}", g.characteristics(doc).name, g.obj(doc).def.name);
    std::sync::Arc::make_mut(&mut g.objects[doc.0 as usize]).tapped = true;
    to_step(&mut g, 6, Step::Upkeep);
    to_step(&mut g, 6, Step::Main1);
    let n = g.obj(r).counters.clone();
    assert_eq!(n.values().sum::<i32>(), 3, "两个维持：{n:?}");
}
#[test]
fn a05_will_copy_one_target() {
    // 徽记复制 +2：原来只指一个，复制品也能只指一个
    let mut g = game(&["r/rowan_kenrith.txt","w/will_kenrith.txt"], &[], &format!(r#""battlefield":["Rowan Kenrith","Will Kenrith","Grizzly Bears"],{L}"#), &format!(r#""battlefield":["Hill Giant","Hill Giant","Hill Giant"],{L}"#), "main1");
    let r = id(&g, "Rowan Kenrith");
    let w = id(&g, "Will Kenrith");
    std::sync::Arc::make_mut(&mut g.objects[r.0 as usize]).counters.insert(CounterKind::loyalty(), 9);
    std::sync::Arc::make_mut(&mut g.objects[w.0 as usize]).counters.insert(CounterKind::loyalty(), 4);
    let ult = g.legal_actions_of_card(P0, r).into_iter().filter(|a| matches!(a, Action::Activate { index: 2, choices, .. } if hits(choices, Target::Player(P0)))).next().unwrap();
    g.submit(P0, ult).unwrap();
    settle(&mut g);
    let giants: Vec<_> = g.battlefield.iter().copied().filter(|&c| g.obj(c).def.name == "Hill Giant").collect();
    let one = g.legal_actions_of_card(P0, w).into_iter().filter(|a| matches!(a, Action::Activate { index: 0, choices, .. } if choices.targets == vec![vec![Target::Object(giants[0])]])).next().unwrap();
    g.submit(P0, one).unwrap();
    for _ in 0..40 {
        if let Decision::PickTargets { player, min, max, options, .. } = g.pending() {
            assert_eq!((min, max, options.len()), (1, 1, 4), "原来指一个，复制品也指一个");
            g.submit(player, Action::PickTargets { targets: vec![Target::Object(giants[1])] }).unwrap();
            settle(&mut g);
            let small = giants.iter().filter(|&&c| g.characteristics(c).power == Some(0)).count();
            assert_eq!(small, 2);
            return;
        }
        step1(&mut g);
    }
    panic!("没问新目标");
}
#[test]
fn a05_rowan_must_attack() {
    let mut g = game(&["r/rowan_kenrith.txt"], &[], &format!(r#""battlefield":["Rowan Kenrith"],{L}"#), &format!(r#""battlefield":["Hill Giant"],{L}"#), "main1");
    let r = id(&g, "Rowan Kenrith");
    std::sync::Arc::make_mut(&mut g.objects[r.0 as usize]).counters.insert(CounterKind::loyalty(), 4);
    let a = g.legal_actions_of_card(P0, r).into_iter().find(|a| matches!(a, Action::Activate { index: 0, choices, .. } if hits(choices, Target::Player(P1)))).unwrap();
    g.submit(P0, a).unwrap();
    settle(&mut g);
    to_step(&mut g, 5, Step::DeclareAttackers);
    let r = g.submit(P1, Action::DeclareAttackers { attackers: vec![] });
    assert!(r.is_err(), "必须攻击");
}
#[test]
fn a07_map() {
    let mut g = game(&["a/archaeomancers_map.txt"], &[], &format!(r#""battlefield":["Archaeomancer's Map","Plains"],"hand":["Plains"],{L}"#), &format!(r#""battlefield":["Island"],"hand":["Island"],{L}"#), "main1");
    to_step(&mut g, 5, Step::Main1);
    let isl = g.player(P1).hand[0];
    g.submit(P1, Action::PlayLand { card: isl, back: false }).unwrap();
    for _ in 0..20 {
        match g.pending() {
            Decision::PickCards { player, options, .. } => { g.submit(player, Action::PickCards { cards: options }).unwrap(); }
            _ if g.stack.is_empty() && g.resolving.is_none() => break,
            _ => step1(&mut g),
        }
    }
    assert_eq!(board(&g, P0).iter().filter(|n| *n == "Plains").count(), 2);
}
#[test]
fn a08_expropriate() {
    let mut g = game(&["e/expropriate.txt"], &[], &format!(r#""battlefield":["Island","Island","Island","Island","Island","Island","Island","Island","Island"],"hand":["Expropriate"],{L}"#), &format!(r#""battlefield":["Hill Giant"],{L}"#), "main1");
    cast(&mut g, P0, "Expropriate", |_| true);
    for _ in 0..60 {
        let d = g.pending();
        if g.stack.is_empty() && matches!(d, Decision::Priority { .. }) { break; }
        if let Decision::PickOptions { player, purpose: Purpose::Vote, options, .. } = &d { eprintln!("{options:?}"); g.submit(*player, Action::PickOptions { picks: vec![1] }).unwrap(); } else { step1(&mut g); }
    }
    eprintln!("{:?} / {:?}", board(&g, P0), board(&g, P1));
    assert!(board(&g, P0).contains(&"Hill Giant".to_string()));
}
#[test]
fn a09_kefka() {
    let mut g = game(&["k/kefka_dancing_mad.txt","l/lightning_bolt.txt"], &[], &format!(r#""battlefield":["Kefka, Dancing Mad"],{L}"#), &format!(r#""graveyard":["Grizzly Bears"],{L}"#), "main1");
    for _ in 0..400 {
        if g.turn > 4 { break; }
        match g.pending() {
            Decision::PickCards { player, options, max, .. } => { eprintln!("pick {:?} max {max}", names(&g, &options)); let n = max.min(options.len()); g.submit(player, Action::PickCards { cards: options[..n].to_vec() }).unwrap(); }
            _ => step1(&mut g),
        }
    }
    eprintln!("{:?}", board(&g, P0));
    assert_eq!(g.player(P1).life, 18);
}
#[test]
fn a10_shiko_countered() {
    let mut g = game(&["s/shiko_and_narset_unified.txt","l/lightning_bolt.txt","c/counterspell.txt"], &[], &format!(r#""battlefield":["Shiko and Narset, Unified","Mountain","Mountain"],"hand":["Lightning Bolt","Lightning Bolt"],{L}"#), &format!(r#""battlefield":["Island","Island"],"hand":["Counterspell"],{L}"#), "main1");
    cast(&mut g, P0, "Lightning Bolt", |c| hits(c, Target::Player(P1)));
    settle(&mut g);
    cast(&mut g, P0, "Lightning Bolt", |c| hits(c, Target::Player(P1)));
    let bolt = g.stack.iter().find_map(|i| i.card).unwrap();
    g.submit(P0, Action::Pass).unwrap();
    cast(&mut g, P1, "Counterspell", |c| hits(c, Target::Object(bolt)));
    settle(&mut g);
    // 复制品的新目标照默认答（可能指自己）：两边合起来少 6 点＝第一发加复制品
    assert_eq!(g.player(P0).life + g.player(P1).life, 34, "原咒语被反击，复制品照样结算");
}
#[test]
fn a12_teferi_pool() {
    let mut g = game(&["t/teferi_mage_of_zhalfir.txt","k/knowledge_pool.txt"], &[], &format!(r#""battlefield":["Teferi, Mage of Zhalfir","Island","Island","Island","Island","Island","Island"],"hand":["Knowledge Pool"],{L}"#), r#""battlefield":["Forest","Forest"],"hand":["Grizzly Bears"],"library":["Hill Giant","Hill Giant","Hill Giant","Forest","Forest","Forest"]"#, "main1");
    cast(&mut g, P0, "Knowledge Pool", |_| true);
    settle(&mut g);
    to_step(&mut g, 5, Step::Main1);
    cast(&mut g, P1, "Grizzly Bears", |_| true);
    settle(&mut g);
    assert!(board(&g, P1).iter().all(|n| n == "Forest"), "锁死：{:?}", board(&g, P1));
}
#[test]
fn a13_domri_riot() {
    let mut g = game(&["d/domri_chaos_bringer.txt"], &["rg_4_4_beast_trample"], &format!(r#""battlefield":["Domri, Chaos Bringer","Forest"],"hand":["Grizzly Bears"],{L}"#), &format!(r#"{L}"#), "main1");
    let r = id(&g, "Domri, Chaos Bringer");
    std::sync::Arc::make_mut(&mut g.objects[r.0 as usize]).counters.insert(CounterKind::loyalty(), 5);
    let a = g.legal_actions_of_card(P0, r).into_iter().find(|a| matches!(a, Action::Activate { index: 0, .. })).unwrap();
    g.submit(P0, a).unwrap();
    settle(&mut g);
    cast(&mut g, P0, "Grizzly Bears", |_| true);
    settle(&mut g);
    let b = id(&g, "Grizzly Bears");
    eprintln!("{:?} {:?}", g.obj(b).counters, g.characteristics(b).keywords);
    assert!(g.obj(b).counters.values().sum::<i32>() == 1 || g.characteristics(b).has(&mtg_engine::card::Keyword::Haste));
}
#[test]
fn a17_inkshield() {
    let mut g = game(&["i/inkshield.txt"], &["wb_2_1_inkling_flying"], &format!(r#""battlefield":["Hill Giant"],{L}"#), &format!(r#""battlefield":["Plains","Swamp","Plains","Swamp","Plains"],"hand":["Inkshield"],{L}"#), "main1");
    while g.step != Step::DeclareAttackers { step1(&mut g); }
    let gi = id(&g, "Hill Giant");
    g.submit(P0, Action::DeclareAttackers { attackers: vec![(gi, Target::Player(P1))] }).unwrap();
    g.submit(P0, Action::Pass).unwrap();
    cast(&mut g, P1, "Inkshield", |_| true);
    settle(&mut g);
    eprintln!("{:?} {:?}", g.combat, g.step);
    to_step(&mut g, 4, Step::Main2);
    settle(&mut g);
    assert_eq!((g.player(P1).life, board(&g, P1).len()), (20, 8), "{:?}", board(&g, P1));
}
#[test]
fn a18_as_foretold_adventure() {
    let mut g = game(&["a/as_foretold.txt","v/virtue_of_persistence.txt"], &[], &format!(r#""battlefield":["As Foretold","Swamp","Swamp","Hill Giant"],"hand":["Virtue of Persistence"],{L}"#), &format!(r#"{L}"#), "main1");
    let r = id(&g, "As Foretold");
    std::sync::Arc::make_mut(&mut g.objects[r.0 as usize]).counters.insert(CounterKind::parse("TIME"), 2);
    eprintln!("hand {:?}", casts(&g, P0, "Virtue of Persistence"));
    let v = id(&g, "Virtue of Persistence");
    let ch = casts(&g, P0, "Virtue of Persistence").into_iter().find(|c| c.face.is_some() && c.permit.is_none()).unwrap();
    g.submit(P0, Action::Cast { card: v, choices: ch }).unwrap();
    settle(&mut g);
    eprintln!("exile {:?}", names(&g, &g.player(P0).exile));
    let after = casts(&g, P0, "Virtue of Persistence");
    assert!(after.is_empty(), "{after:?}");
}
#[test]
fn a19_torsten() {
    let mut g = game(&["t/torsten_founder_of_benalia.txt"], &["w_1_1_soldier"], r#""battlefield":["Forest","Plains","Plains","Plains","Plains","Plains","Plains"],"hand":["Torsten, Founder of Benalia"],"library":["Island","Forest","Hill Giant","Short Sword","Grizzly Bears","Island","Forest","Forest"]"#, L, "main1");
    cast(&mut g, P0, "Torsten, Founder of Benalia", |_| true);
    for _ in 0..40 { if let Decision::PickCards { max, .. } = g.pending() { assert_eq!(max, 6); return; } step1(&mut g); }
    panic!("没问");
}
#[test]
fn a22_necrobite() {
    let mut g = game(&["c/child_of_night.txt","r/razorfoot_griffin.txt","n/necrobite.txt"], &[], &format!(r#""battlefield":["Child of Night","Swamp","Swamp","Swamp"],"hand":["Necrobite"],{L}"#), &format!(r#""battlefield":["Razorfoot Griffin"],{L}"#), "main1");
    let (c, r) = (id(&g, "Child of Night"), id(&g, "Razorfoot Griffin"));
    while g.step != Step::DeclareAttackers { step1(&mut g); }
    g.submit(P0, Action::DeclareAttackers { attackers: vec![(c, Target::Player(P1))] }).unwrap();
    while !matches!(g.pending(), Decision::DeclareBlockers { .. }) { step1(&mut g); }
    g.submit(P1, Action::DeclareBlockers { blocks: vec![(r, c)] }).unwrap();
    cast(&mut g, P0, "Necrobite", |x| hits(x, Target::Object(c)));
    settle(&mut g);
    to_step(&mut g, 4, Step::Main2);
    eprintln!("{:?} / {:?}", board(&g, P0), board(&g, P1));
}
#[test]
fn a23_comet_storm() {
    let g = game(&["c/comet_storm.txt"], &[], &format!(r#""battlefield":["Mountain","Mountain","Mountain","Mountain","Mountain","Mountain"],"hand":["Comet Storm"],{L}"#), &format!(r#""battlefield":["Hill Giant","Grizzly Bears"],{L}"#), "main1");
    let v = casts(&g, P0, "Comet Storm");
    for c in &v { eprintln!("x{} times{} {:?}", c.x, c.times, c.targets); }
    assert!(v.iter().any(|c| c.times == 1 && c.targets.iter().flatten().count() == 2));
}
#[test]
fn a24_irencrag() {
    let mut g = game(&["t/the_irencrag.txt","y/yume_chronicler_of_valor.txt"], &[], &format!(r#""battlefield":["The Irencrag","Plains","Plains","Plains","Plains","Plains"],"hand":["Yume, Chronicler of Valor"],{L}"#), L, "main1");
    let i = id(&g, "The Irencrag");
    cast(&mut g, P0, "Yume, Chronicler of Valor", |c| c.assist.is_none());
    settle(&mut g);
    let y = id(&g, "Yume, Chronicler of Valor");
    eprintln!("{:?}", g.characteristics(i));
    let a = g.legal_actions_of_card(P0, i).into_iter().find(|a| matches!(a, Action::Activate { .. })).expect("能佩戴");
    g.submit(P0, a).unwrap();
    settle(&mut g);
    assert_eq!(g.obj(i).attached_to, Some(y));
    assert_eq!(g.characteristics(y).power, Some(4));
}
#[test]
fn a25_blood_moon() {
    let g = game(&["b/blood_moon.txt","a/ancient_tomb.txt","r/reliquary_tower.txt"], &[], &format!(r#""battlefield":["Blood Moon","Ancient Tomb","Reliquary Tower"],{L}"#), L, "main1");
    for n in ["Ancient Tomb", "Reliquary Tower"] { eprintln!("{n} {:?}", g.mana_abilities_of(id(&g, n))); assert_eq!(g.mana_abilities_of(id(&g, n)).len(), 1); }
}
#[test]
fn a26_raptors() {
    let mut g = game(&["w/wrathful_raptors.txt","l/lightning_bolt.txt"], &[], &format!(r#""battlefield":["Wrathful Raptors","Mountain"],"hand":["Lightning Bolt"],{L}"#), &format!(r#""battlefield":["Hill Giant"],{L}"#), "main1");
    let r = id(&g, "Wrathful Raptors");
    cast(&mut g, P0, "Lightning Bolt", |c| hits(c, Target::Object(r)));
    for _ in 0..30 { if let Decision::PickTargets { options, .. } = g.pending() { assert!(options.contains(&Target::Player(P1)), "{options:?}"); return; } step1(&mut g); }
    panic!("没问目标");
}

/// 脚本里写到的衍生物都要收进牌的衍生物表，漏一个就是「结算了却什么都没产生」
#[test]
fn zz_census_tokens() {
    let root = std::path::Path::new("../../cards/cardsfolder");
    let mut db = mtg_engine::db::CardDb::from_dir(root);
    let mut bad = vec![];
    for d in std::fs::read_dir(root).unwrap().flatten() {
        for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten() {
            let t = std::fs::read_to_string(f.path()).unwrap();
            if !t.contains("TokenScript$") { continue; }
            let Some(n) = t.lines().find_map(|l| l.strip_prefix("Name:")) else { continue };
            let Ok(def) = db.get(n.trim()) else { continue };
            let walked = def.token_scripts();
            for s in t.split("TokenScript$").skip(1).flat_map(|r| r.split(['|', '\n']).next().unwrap().split(',')).map(str::trim) {
                if s.chars().any(|c| c.is_ascii_uppercase()) { continue; } // Chosen 这类是变量，不是衍生物名
                if !def.tokens.contains_key(s) { bad.push(format!("缺 {n} {s}")); } else if !walked.iter().any(|w| w == s) { eprintln!("补上 {n} {s}"); }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn a21_bomat_courier_hidden() {
    let mut g = game(&["b/bomat_courier.txt"], &[], &format!(r#""battlefield":["Bomat Courier"],{L}"#), &format!(r#"{L}"#), "main1");
    let b = id(&g, "Bomat Courier");
    while g.step != Step::DeclareAttackers { step1(&mut g); }
    g.submit(P0, Action::DeclareAttackers { attackers: vec![(b, Target::Player(P1))] }).unwrap();
    settle(&mut g);
    let x = g.player(P0).exile[0];
    assert!(!g.knows(P0, x) && !g.knows(P1, x), "面朝下放逐，谁都不能看");
}
#[test]
fn a04_light_years_to_hand() {
    let mut g = game(&["s/70_000_light_years_from_home.txt"], &[], &format!(r#""battlefield":["Plains","Plains"],"hand":["70,000 Light-Years from Home"],{L}"#), &format!(r#""battlefield":["Hill Giant"],{L}"#), "main1");
    cast(&mut g, P0, "70,000 Light-Years from Home", |_| true);
    for _ in 0..60 {
        match g.pending() {
            Decision::PickOptions { player, purpose: Purpose::Optional, .. } => { g.submit(player, Action::PickOptions { picks: vec![0] }).unwrap(); }
            Decision::PickCards { player, options, .. } if !options.is_empty() => { g.submit(player, Action::PickCards { cards: vec![options[0]] }).unwrap(); }
            _ if g.stack.is_empty() && g.resolving.is_none() => break,
            _ => step1(&mut g),
        }
    }
    assert!(board(&g, P1).is_empty(), "{:?}", board(&g, P1));
    assert_eq!(g.player(P1).hand.len(), 1);
}

/// 「本回合第二个咒语」是触发事件里的条件：触发在堆叠上时自己又施放一个（变成第三个），照样结算（603.4 只再查「如果」）
#[test]
fn second_spell_trigger_survives_a_third_spell() {
    let mut g = game(&["b/brimstone_roundup.txt", "l/lightning_bolt.txt"], &["r_1_1_mercenary_pump_sorcery"], &format!(r#""battlefield":["Brimstone Roundup","Mountain","Mountain","Mountain"],"hand":["Lightning Bolt","Lightning Bolt","Lightning Bolt"],{L}"#), &format!(r#"{L}"#), "main1");
    cast(&mut g, P0, "Lightning Bolt", |c| hits(c, Target::Player(P1)));
    settle(&mut g);
    cast(&mut g, P0, "Lightning Bolt", |c| hits(c, Target::Player(P1)));
    cast(&mut g, P0, "Lightning Bolt", |c| hits(c, Target::Player(P1)));
    settle(&mut g);
    assert_eq!(board(&g, P0).iter().filter(|n| n.contains("Mercenary")).count(), 1, "{:?}", board(&g, P0));
}

/// 牌文让你看的两堆（敌意谈判），面朝下放逐了自己也认得
#[test]
fn hostile_negotiations_lets_you_look() {
    let mut g = game(&["h/hostile_negotiations.txt"], &[], &format!(r#""battlefield":["Swamp","Swamp","Swamp","Swamp"],"hand":["Hostile Negotiations"],{L}"#), L, "main1");
    cast(&mut g, P0, "Hostile Negotiations", |_| true);
    for _ in 0..30 {
        if g.player(P0).exile.len() == 6 { break; }
        step1(&mut g);
    }
    let ex = g.player(P0).exile.clone();
    assert_eq!(ex.len(), 6);
    assert!(ex.iter().all(|&c| g.knows(P0, c)), "你可以看");
}
