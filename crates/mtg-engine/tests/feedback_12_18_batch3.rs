//! 玩家反馈 12-18 第三批回归测试（加载 SA-engine/cards 正式版脚本）：
//! - 拉顿哈克:顿：造出杀手衍生物并从坟场移回武具后，武具佩戴在衍生物上
//! - 地底纵帆船：被生物搭载并进攻时，触发勘探并能指定该搭载生物
//! - Mohiam, Imperial Truthsayer：结束步骤放逐牌库顶非地牌后设谋，下回合牌主可免费施放
//! - 虚空侍从：在对手回合也能起动异能
//! - 深水城逸才盖尔 + 掘穴：结算中施放掘穴咒语先问牌手选掘穴牌，再横地付剩余费用
//! - 晚市司贡提：踢中后背面朝上放逐的牌仅攻击者操控者可见，对手不可见
//! - 泰莎卡洛夫：仅对操控者的死亡触发与生物衍生物生效，不影响对手
//! - 炽场帮头目脂牙：载具在回合末前离场进坟/放逐后，不再被移回手牌
//! - 潜势波涟：场上多个带指示物的永久物选超过 1 个时，正常增殖并可选择跃离
//! - 尊者拟生原浆：进场放逐坟场生物后，起动 {2} 异能自身变成所放逐生物的 0/0 复制
//! - 兼职变种伊尔玛：战斗开始时伊尔玛变成目标其他生物的复制，而非反向复制

use std::path::PathBuf;

use mtg_engine::card::{CounterKind, Keyword};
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

/// 37（上）：拉顿哈克:顿造出杀手衍生物并从坟场移回武具后，武具应佩戴在该杀手衍生物上。
#[test]
fn ratonhnhaketon_returns_equipment_attached_to_assassin_token() {
    let mut db = make_db(&["r/ratonhnhakéton.txt"], &["b_1_1_assassin_menace"], &[SHORT_SWORD]);
    let s: Scenario = serde_json::from_str(
        r#"{
            "name": "raton_equip",
            "players": [
                { "battlefield": ["Ratonhnhaké꞉ton"], "graveyard": ["Short Sword"], "library": ["Island"] },
                { "library": ["Forest"] }
            ],
            "start": { "turn": 2, "active": 0, "phase": "main1" }
        }"#,
    )
    .unwrap();
    let mut g = scenario::run(&mut db, &s).unwrap();
    while g.step != Step::DeclareAttackers {
        let (p, a) = scenario::default_answer(&g).unwrap();
        g.submit(p, a).unwrap();
    }
    let raton = g.battlefield.iter().copied().find(|&id| g.obj(id).def.name == "Ratonhnhaké꞉ton").unwrap();
    g.submit(P0, Action::DeclareAttackers { attackers: vec![(raton, Target::Player(P1))] }).unwrap();
    for _ in 0..80 {
        if g.step == Step::Main2 && g.stack.is_empty() && g.resolving.is_none() {
            break;
        }
        match g.pending() {
            Decision::DeclareBlockers { player, .. } => {
                g.submit(player, Action::DeclareBlockers { blocks: vec![] }).unwrap();
            }
            Decision::PickTargets { player, options, .. } => {
                g.submit(player, Action::PickTargets { targets: vec![options[0]] }).unwrap();
            }
            _ => {
                let (p, a) = scenario::default_answer(&g).unwrap();
                g.submit(p, a).unwrap();
            }
        }
    }
    let token = g.battlefield.iter().copied().find(|&id| g.obj(id).token && g.obj(id).def.name.contains("Assassin")).expect("应派出杀手衍生物");
    let sword = g.battlefield.iter().copied().find(|&id| g.obj(id).def.name == "Short Sword").expect("短剑应移回战场");
    assert_eq!(g.obj(sword).attached_to, Some(token), "短剑应佩戴在刚派出的杀手衍生物上");
    let c = g.characteristics(token);
    assert_eq!((c.power, c.toughness), (Some(2), Some(2)), "佩戴短剑后 1/1 杀手应为 2/2");
}

/// 38（上）：地底纵帆船被生物搭载后进攻，应触发勘探并能指定该搭载生物。
#[test]
fn subterranean_schooner_explores_crewing_creature() {
    let mut db = make_db(&["s/subterranean_schooner.txt"], &[], &[BEAR]);
    let s: Scenario = serde_json::from_str(
        r#"{
            "name": "schooner_explore",
            "players": [
                { "battlefield": ["Subterranean Schooner", "Grizzly Bears"], "library": ["Grizzly Bears"] },
                { "library": ["Forest"] }
            ],
            "start": { "turn": 2, "active": 0, "phase": "main1" }
        }"#,
    )
    .unwrap();
    let mut g = scenario::run(&mut db, &s).unwrap();
    let schooner = g.battlefield.iter().copied().find(|&id| g.obj(id).def.name == "Subterranean Schooner").unwrap();
    let bear = g.battlefield.iter().copied().find(|&id| g.obj(id).def.name == "Grizzly Bears").unwrap();
    // 用灰棕熊搭载地底纵帆船
    let crew_act = g
        .legal_actions_of_card(P0, schooner)
        .into_iter()
        .find(|a| matches!(a, Action::Activate { .. }))
        .expect("应能起动搭载异能");
    g.submit(P0, crew_act).unwrap();
    drain_stack(&mut g);
    // 推进到宣告进攻者
    while g.step != Step::DeclareAttackers {
        let (p, a) = scenario::default_answer(&g).unwrap();
        g.submit(p, a).unwrap();
    }
    g.submit(P0, Action::DeclareAttackers { attackers: vec![(schooner, Target::Player(P1))] }).unwrap();
    for _ in 0..60 {
        if g.step == Step::DeclareBlockers && g.stack.is_empty() && g.resolving.is_none() {
            break;
        }
        match g.pending() {
            Decision::PickTargets { player, options, .. } => {
                assert!(options.contains(&Target::Object(bear)), "搭载生物应在勘探目标中：{options:?}");
                g.submit(player, Action::PickTargets { targets: vec![Target::Object(bear)] }).unwrap();
            }
            _ => {
                let (p, a) = scenario::default_answer(&g).unwrap();
                g.submit(p, a).unwrap();
            }
        }
    }
    assert_eq!(g.obj(bear).counters.get(&CounterKind::P1P1).copied().unwrap_or(0), 1, "牌库顶是非地牌，搭载生物勘探应获得一个 +1/+1 指示物");
}

/// 27：Mohiam, Imperial Truthsayer 结束步骤放逐两位牌手牌库顶非地牌后应设谋，下回合牌主可免费施放。
#[test]
fn mohiam_plots_exiled_nonland_cards_and_owners_can_cast_later() {
    let mut db = make_db(&["m/mohiam_imperial_truthsayer.txt"], &[], &[BEAR, GIANT]);
    let s: Scenario = serde_json::from_str(
        r#"{
            "name": "mohiam_plot",
            "players": [
                { "battlefield": ["Mohiam, Imperial Truthsayer", "Island", "Swamp"], "library": ["Grizzly Bears", "Island"] },
                { "library": ["Hill Giant", "Forest"] }
            ],
            "start": { "turn": 2, "active": 0, "phase": "main2" }
        }"#,
    )
    .unwrap();
    let mut g = scenario::run(&mut db, &s).unwrap();
    // 推进到结束步骤并结算 Mohiam 触发：支付 {2}，选 P0 与 P1
    for _ in 0..80 {
        if g.turn == 3 && g.step == Step::Main1 && g.stack.is_empty() && g.resolving.is_none() {
            break;
        }
        match g.pending() {
            Decision::PickOptions { player, options, .. } if options.contains(&Opt::Yes) => {
                let idx = options.iter().position(|o| *o == Opt::Yes).unwrap();
                g.submit(player, Action::PickOptions { picks: vec![idx] }).unwrap();
            }
            Decision::PickTargets { player, options, min, .. } if min == 2 => {
                g.submit(player, Action::PickTargets { targets: options[..2].to_vec() }).unwrap();
            }
            _ => {
                let (p, a) = scenario::default_answer(&g).unwrap();
                g.submit(p, a).unwrap();
            }
        }
    }
    assert_eq!(g.player(P0).life, 18, "P0 放逐法术力值 2 的灰棕熊应失去 2 点生命");
    assert_eq!(g.player(P1).life, 16, "P1 放逐法术力值 4 的山丘巨人应失去 4 点生命");
    let plotted_giant = g.player(P1).exile.iter().copied().find(|&c| g.obj(c).def.name == "Hill Giant").expect("山丘巨人应在 P1 放逐区");
    assert!(g.obj(plotted_giant).ext.plotted_turn.is_some(), "山丘巨人应带有设谋标记");
    // 现在是第 3 回合 P1 主阶段 1，P1 应能免费施放设谋的山丘巨人
    let cast_giant = g
        .legal_actions_of_card(P1, plotted_giant)
        .into_iter()
        .find(|a| matches!(a, Action::Cast { .. }))
        .expect("P1 下回合主阶段应能施放被 Mohiam 设谋的牌");
    g.submit(P1, cast_giant).unwrap();
    drain_stack(&mut g);
    assert!(g.battlefield.iter().any(|&id| g.obj(id).def.name == "Hill Giant" && g.obj(id).controller == P1), "施放后山丘巨人应进战场");
}

/// 30：虚空侍从的异能在对手回合也应能正常起动。
#[test]
fn void_attendant_can_activate_on_opponent_turn() {
    let mut db = make_db(&["v/void_attendant.txt"], &["c_1_1_eldrazi_scion"], &[BEAR]);
    let s: Scenario = serde_json::from_str(
        r#"{
            "name": "void_attendant_opp_turn",
            "players": [
                { "battlefield": ["Void Attendant", "Forest", "Forest"], "library": ["Forest"] },
                { "exile": ["Grizzly Bears"], "library": ["Forest"] }
            ],
            "start": { "turn": 2, "active": 1, "phase": "main1" }
        }"#,
    )
    .unwrap();
    let mut g = scenario::run(&mut db, &s).unwrap();
    // P1（当前回合牌手）让过优先权给 P0
    g.submit(P1, Action::Pass).unwrap();
    let va = g.battlefield.iter().copied().find(|&id| g.obj(id).def.name == "Void Attendant").unwrap();
    let act = g
        .legal_actions_of_card(P0, va)
        .into_iter()
        .find(|a| matches!(a, Action::Activate { .. }))
        .expect("对手回合拿到优先权时应能起动虚空侍从异能");
    g.submit(P0, act).unwrap();
    drain_stack(&mut g);
    assert!(g.player(P1).graveyard.iter().any(|&id| g.obj(id).def.name == "Grizzly Bears"), "对手放逐区的牌应被置入坟场");
    assert!(g.battlefield.iter().any(|&id| g.obj(id).token && g.obj(id).controller == P0), "应派出奥札奇孽裔衍生物");
}

/// 31：深水城逸才盖尔结算中施放掘穴咒语时，应先让牌手选掘穴放逐的牌，再横地付剩余费用。
#[test]
fn gale_delve_asks_player_to_delve_before_tapping_lands() {
    let mut db = make_db(&["g/gale_waterdeep_prodigy.txt", "l/lightning_bolt.txt", "t/treasure_cruise.txt"], &[], &[]);
    let s: Scenario = serde_json::from_str(
        r#"{
            "name": "gale_delve_order",
            "players": [
                {
                    "battlefield": ["Gale, Waterdeep Prodigy", "Mountain", "Island", "Island", "Island", "Island"],
                    "hand": ["Lightning Bolt"],
                    "graveyard": ["Treasure Cruise", "Forest", "Forest", "Forest", "Forest", "Forest", "Forest", "Forest"],
                    "library": ["Forest", "Forest", "Forest", "Forest"]
                },
                { "library": ["Forest"] }
            ],
            "start": { "turn": 2, "active": 0, "phase": "main1" }
        }"#,
    )
    .unwrap();
    let mut g = scenario::run(&mut db, &s).unwrap();
    let bolt = g.player(P0).hand[0];
    let tc = g.player(P0).graveyard.iter().copied().find(|&c| g.obj(c).def.name == "Treasure Cruise").unwrap();
    g.submit(P0, Action::Cast { card: bolt, choices: Choices { targets: vec![vec![Target::Player(P1)]], ..Choices::default() } }).unwrap();
    let mut asked_delve = false;
    for _ in 0..60 {
        if g.stack.is_empty() && g.resolving.is_none() && matches!(g.pending(), Decision::Priority { .. }) {
            break;
        }
        match g.pending() {
            Decision::PickTargets { player, options, .. } if options.contains(&Target::Object(tc)) => {
                g.submit(player, Action::PickTargets { targets: vec![Target::Object(tc)] }).unwrap();
            }
            Decision::PickOptions { player, options, .. } if options.first() == Some(&Opt::Yes) => {
                g.submit(player, Action::yes(true)).unwrap();
            }
            Decision::PickCards { player, purpose: Purpose::CostExile, options, max, .. } => {
                asked_delve = true;
                assert_eq!(max, 7, "寻宝航行 {{7}}{{U}} 应允许最多掘穴 7 张");
                // 牌手主动选择掘穴全部 7 张牌，只用 1 张海岛付 {U}
                g.submit(player, Action::PickCards { cards: options[..7].to_vec() }).unwrap();
            }
            Decision::PickCards { player, options, max, .. } => {
                let n = max.min(options.len());
                g.submit(player, Action::PickCards { cards: options[..n].to_vec() }).unwrap();
            }
            _ => {
                let (p, a) = scenario::default_answer(&g).unwrap();
                g.submit(p, a).unwrap();
            }
        }
    }
    assert!(asked_delve, "应先询问牌手选择要掘穴放逐的坟场牌");
    let untapped_islands = g.battlefield.iter().filter(|&&id| g.obj(id).def.name == "Island" && !g.obj(id).tapped).count();
    assert_eq!(untapped_islands, 3, "掘穴 7 张后只需横置 1 张海岛，其余 3 张海岛应保持未横置");
    assert_eq!(g.player(P0).hand.len(), 3, "寻宝航行结算应抓 3 张牌");
}

/// 32：晚市司贡提踢中对手后，背面朝上放逐的牌仅攻击生物操控者可见，被踢对手不可见。
#[test]
fn gonti_face_down_exile_hidden_from_owner_visible_to_attacker() {
    let mut db = make_db(&["g/gonti_night_minister.txt"], &["c_a_treasure_sac"], &[BEAR]);
    let s: Scenario = serde_json::from_str(
        r#"{
            "name": "gonti_face_down",
            "players": [
                { "battlefield": ["Gonti, Night Minister", "Grizzly Bears"], "library": ["Swamp"] },
                { "library": ["Grizzly Bears", "Forest"] }
            ],
            "start": { "turn": 2, "active": 0, "phase": "main1" }
        }"#,
    )
    .unwrap();
    let mut g = scenario::run(&mut db, &s).unwrap();
    while g.step != Step::DeclareAttackers {
        let (p, a) = scenario::default_answer(&g).unwrap();
        g.submit(p, a).unwrap();
    }
    let bear = g.battlefield.iter().copied().find(|&id| g.obj(id).def.name == "Grizzly Bears").unwrap();
    g.submit(P0, Action::DeclareAttackers { attackers: vec![(bear, Target::Player(P1))] }).unwrap();
    for _ in 0..60 {
        if g.step == Step::Main2 && g.stack.is_empty() && g.resolving.is_none() {
            break;
        }
        match g.pending() {
            Decision::DeclareBlockers { player, .. } => {
                g.submit(player, Action::DeclareBlockers { blocks: vec![] }).unwrap();
            }
            _ => {
                let (p, a) = scenario::default_answer(&g).unwrap();
                g.submit(p, a).unwrap();
            }
        }
    }
    let exiled = g.player(P1).exile.first().copied().expect("应背面朝上放逐对手牌库顶一张牌");
    assert!(g.knows(P0, exiled), "攻击生物的操控者 P0 应能查看被贡提背面朝上放逐的牌");
    assert!(!g.knows(P1, exiled), "对手 P1 不应看到被贡提背面朝上放逐的牌");
}

/// 33：泰莎卡洛夫仅对操控者的死亡触发与生物衍生物生效，不影响对手。
#[test]
fn teysa_karlov_only_affects_controllers_permanents_and_tokens() {
    const DIES_LIFE: &str = "Name:Death Watcher\nManaCost:1 B\nTypes:Creature Human\nPT:1/1\nT:Mode$ ChangesZone | Origin$ Battlefield | Destination$ Graveyard | ValidCard$ Creature | TriggerZones$ Battlefield | Execute$ TrigGain | TriggerDescription$ Whenever a creature dies, you gain 1 life.\nSVar:TrigGain:DB$ GainLife | Defined$ You | LifeAmount$ 1\nOracle:Whenever a creature dies, you gain 1 life.";
    const KILL: &str = "Name:Kill Spell\nManaCost:B\nTypes:Instant\nA:SP$ Destroy | ValidTgts$ Creature | SpellDescription$ Destroy target creature.\nOracle:Destroy target creature.";
    const MAKE_TOK: &str = "Name:Make Bear\nManaCost:G\nTypes:Sorcery\nA:SP$ Token | TokenScript$ g_2_2_bear | TokenOwner$ You | SpellDescription$ Create a 2/2 green Bear creature token.\nOracle:Create a 2/2 green Bear creature token.";
    let mut db = make_db(&["t/teysa_karlov.txt"], &["g_2_2_bear"], &[DIES_LIFE, KILL, MAKE_TOK, BEAR]);
    let s: Scenario = serde_json::from_str(
        r#"{
            "name": "teysa_only_you",
            "players": [
                { "battlefield": ["Death Watcher", "Grizzly Bears", "Swamp", "Forest"], "hand": ["Kill Spell", "Make Bear"], "library": ["Swamp"] },
                { "battlefield": ["Teysa Karlov"], "library": ["Swamp"] }
            ],
            "start": { "turn": 2, "active": 0, "phase": "main1" }
        }"#,
    )
    .unwrap();
    let mut g = scenario::run(&mut db, &s).unwrap();
    let make_bear = g.player(P0).hand.iter().copied().find(|&c| g.obj(c).def.name == "Make Bear").unwrap();
    g.submit(P0, Action::Cast { card: make_bear, choices: Choices::default() }).unwrap();
    drain_stack(&mut g);
    let tok = g.battlefield.iter().copied().find(|&id| g.obj(id).token && g.obj(id).controller == P0).unwrap();
    let tc = g.characteristics(tok);
    assert!(!tc.keywords.contains(&Keyword::Vigilance) && !tc.keywords.contains(&Keyword::Lifelink), "对手操控泰莎卡洛夫时，P0 的生物衍生物不应获得警戒/系命");
    let kill = g.player(P0).hand.iter().copied().find(|&c| g.obj(c).def.name == "Kill Spell").unwrap();
    let bear = g.battlefield.iter().copied().find(|&id| g.obj(id).def.name == "Grizzly Bears").unwrap();
    g.submit(P0, Action::Cast { card: kill, choices: Choices { targets: vec![vec![Target::Object(bear)]], ..Choices::default() } }).unwrap();
    drain_stack(&mut g);
    assert_eq!(g.player(P0).life, 21, "对手操控泰莎卡洛夫时，P0 的死亡触发只应触发 1 次（+1 生命而非 +2）");
}

/// 34：炽场帮头目脂牙拉回来的载具如果在回合结束前已死入坟，回合末不应被移回手牌。
#[test]
fn greasefang_does_not_return_vehicle_after_leaving_battlefield() {
    const KILL_ART: &str = "Name:Shatter Test\nManaCost:R\nTypes:Instant\nA:SP$ Destroy | ValidTgts$ Artifact | SpellDescription$ Destroy target artifact.\nOracle:Destroy target artifact.";
    let mut db = make_db(&["g/greasefang_okiba_boss.txt", "s/subterranean_schooner.txt"], &[], &[KILL_ART]);
    let s: Scenario = serde_json::from_str(
        r#"{
            "name": "greasefang_leaves",
            "players": [
                { "battlefield": ["Greasefang, Okiba Boss", "Mountain"], "hand": ["Shatter Test"], "graveyard": ["Subterranean Schooner"], "library": ["Swamp"] },
                { "library": ["Forest"] }
            ],
            "start": { "turn": 2, "active": 0, "phase": "main1" }
        }"#,
    )
    .unwrap();
    let mut g = scenario::run(&mut db, &s).unwrap();
    // 推进到战斗开始并结算脂牙触发，把纵帆船拉上战场
    for _ in 0..40 {
        if g.battlefield.iter().any(|&id| g.obj(id).def.name == "Subterranean Schooner") && g.stack.is_empty() && g.resolving.is_none() {
            break;
        }
        match g.pending() {
            Decision::PickTargets { player, options, .. } => {
                g.submit(player, Action::PickTargets { targets: vec![options[0]] }).unwrap();
            }
            _ => {
                let (p, a) = scenario::default_answer(&g).unwrap();
                g.submit(p, a).unwrap();
            }
        }
    }
    // 消灭刚拉回来的载具，使其进坟
    let schooner = g.battlefield.iter().copied().find(|&id| g.obj(id).def.name == "Subterranean Schooner").unwrap();
    let shatter = g.player(P0).hand[0];
    g.submit(P0, Action::Cast { card: shatter, choices: Choices { targets: vec![vec![Target::Object(schooner)]], ..Choices::default() } }).unwrap();
    drain_stack(&mut g);
    assert!(g.player(P0).graveyard.iter().any(|&id| g.obj(id).def.name == "Subterranean Schooner"), "载具应已进坟");
    // 推进过本回合结束步骤
    while g.turn == 2 {
        let (p, a) = scenario::default_answer(&g).unwrap();
        g.submit(p, a).unwrap();
    }
    assert!(g.player(P0).graveyard.iter().any(|&id| g.obj(id).def.name == "Subterranean Schooner"), "已离场进坟的载具在回合末不应被拉回手牌");
    assert!(!g.player(P0).hand.iter().any(|&id| g.obj(id).def.name == "Subterranean Schooner"));
}

/// 35：潜势波涟在场上有多个带指示物的永久物时，增殖选超过 1 个后应正常增殖并可选跃离。
#[test]
fn ripples_of_potential_proliferates_and_phases_out_multiple_permanents() {
    let mut db = make_db(&["r/ripples_of_potential.txt"], &[], &[BEAR, GIANT]);
    let s: Scenario = serde_json::from_str(
        r#"{
            "name": "ripples_multi",
            "players": [
                {
                    "battlefield": ["Grizzly Bears", "Hill Giant", "Island", "Island"],
                    "hand": ["Ripples of Potential"],
                    "library": ["Island"]
                },
                { "library": ["Forest"] }
            ],
            "start": { "turn": 2, "active": 0, "phase": "main1" }
        }"#,
    )
    .unwrap();
    let mut g = scenario::run(&mut db, &s).unwrap();
    let bear = g.battlefield.iter().copied().find(|&id| g.obj(id).def.name == "Grizzly Bears").unwrap();
    let giant = g.battlefield.iter().copied().find(|&id| g.obj(id).def.name == "Hill Giant").unwrap();
    std::sync::Arc::make_mut(&mut g.objects[bear.index()]).counters.insert(CounterKind::P1P1, 1);
    std::sync::Arc::make_mut(&mut g.objects[giant.index()]).counters.insert(CounterKind::P1P1, 1);
    let ripples = g.player(P0).hand[0];
    g.submit(P0, Action::Cast { card: ripples, choices: Choices::default() }).unwrap();
    let mut saw_phase_choice = false;
    for _ in 0..40 {
        if g.stack.is_empty() && g.resolving.is_none() && matches!(g.pending(), Decision::Priority { .. }) {
            break;
        }
        match g.pending() {
            Decision::PickTargets { player, purpose: Purpose::Proliferate, .. } => {
                // 选择 2 个永久物一起增殖
                g.submit(player, Action::PickTargets { targets: vec![Target::Object(bear), Target::Object(giant)] }).unwrap();
            }
            Decision::PickCards { player, purpose: Purpose::ChooseCard, options, .. } => {
                saw_phase_choice = true;
                assert!(options.contains(&bear) && options.contains(&giant), "两个被增殖的永久物都应在跃离候选中：{options:?}");
                g.submit(player, Action::PickCards { cards: vec![bear, giant] }).unwrap();
            }
            _ => {
                let (p, a) = scenario::default_answer(&g).unwrap();
                g.submit(p, a).unwrap();
            }
        }
    }
    assert!(saw_phase_choice, "增殖 2 个永久物后应询问选择要跃离的永久物");
    assert_eq!(g.obj(bear).counters.get(&CounterKind::P1P1).copied().unwrap_or(0), 2);
    assert_eq!(g.obj(giant).counters.get(&CounterKind::P1P1).copied().unwrap_or(0), 2);
    assert_eq!(g.obj(bear).zone, Zone::PhasedOut, "灰棕熊应跃离");
    assert_eq!(g.obj(giant).zone, Zone::PhasedOut, "山丘巨人应跃离");
}

/// 36：尊者拟生原浆进场放逐坟场生物后，起动 {2} 异能应能将自身变成所放逐生物的 0/0 复制。
#[test]
fn mimeoplasm_revered_one_exiles_and_becomes_copy_of_exiled_creature() {
    let mut db = make_db(&["m/mimeoplasm_revered_one.txt"], &[], &[GIANT]);
    let s: Scenario = serde_json::from_str(
        r#"{
            "name": "mimeoplasm_copy",
            "players": [
                {
                    "battlefield": ["Swamp", "Forest", "Island", "Island", "Island", "Island"],
                    "hand": ["Mimeoplasm, Revered One"],
                    "graveyard": ["Hill Giant"],
                    "library": ["Island"]
                },
                { "library": ["Forest"] }
            ],
            "start": { "turn": 2, "active": 0, "phase": "main1" }
        }"#,
    )
    .unwrap();
    let mut g = scenario::run(&mut db, &s).unwrap();
    let mimeo_card = g.player(P0).hand[0];
    // 以 X = 1 施放尊者拟生原浆（付 {1}{B}{G}{U}，剩 2 张海岛起动 {2} 异能）
    g.submit(P0, Action::Cast { card: mimeo_card, choices: Choices { x: 1, ..Choices::default() } }).unwrap();
    for _ in 0..40 {
        if g.stack.is_empty() && g.resolving.is_none() && matches!(g.pending(), Decision::Priority { .. }) {
            break;
        }
        match g.pending() {
            Decision::PickCards { player, options, .. } => {
                g.submit(player, Action::PickCards { cards: vec![options[0]] }).unwrap();
            }
            _ => {
                let (p, a) = scenario::default_answer(&g).unwrap();
                g.submit(p, a).unwrap();
            }
        }
    }
    let mimeo = g.battlefield.iter().copied().find(|&id| g.obj(id).def.name == "Mimeoplasm, Revered One").expect("尊者拟生原浆应进战场");
    assert_eq!(g.obj(mimeo).counters.get(&CounterKind::P1P1).copied().unwrap_or(0), 3, "放逐 1 张生物牌应带 3 个 +1/+1 指示物");
    let exiled_giant = g.player(P0).exile.iter().copied().find(|&c| g.obj(c).def.name == "Hill Giant").expect("山丘巨人应在放逐区");
    let act = g
        .legal_actions_of_card(P0, mimeo)
        .into_iter()
        .find(|a| matches!(a, Action::Activate { .. }))
        .expect("费用足够且放逐了生物牌时，应能起动尊者拟生原浆的 {2} 异能");
    let act = match act {
        Action::Activate { source, index, mut choices } => {
            choices.targets = vec![vec![Target::Object(exiled_giant)]];
            Action::Activate { source, index, choices }
        }
        other => other,
    };
    g.submit(P0, act).unwrap();
    drain_stack(&mut g);
    let c = g.characteristics(mimeo);
    assert_eq!(c.name, "Hill Giant", "尊者拟生原浆自身应变成山丘巨人的复制品");
    assert_eq!((c.power, c.toughness), (Some(3), Some(3)), "基础 0/0 加上 3 个 +1/+1 指示物应为 3/3");
}

/// 37（下）：兼职变种伊尔玛在战斗开始时选中另一个生物后，应是伊尔玛变成该生物的复制（而非对方变成伊尔玛）。
#[test]
fn irma_part_time_mutant_copies_other_creature_not_vice_versa() {
    let mut db = make_db(&["i/irma_part_time_mutant.txt"], &[], &[GIANT]);
    let s: Scenario = serde_json::from_str(
        r#"{
            "name": "irma_copy",
            "players": [
                { "battlefield": ["Irma, Part-Time Mutant", "Hill Giant"], "library": ["Island"] },
                { "library": ["Forest"] }
            ],
            "start": { "turn": 2, "active": 0, "phase": "main1" }
        }"#,
    )
    .unwrap();
    let mut g = scenario::run(&mut db, &s).unwrap();
    let irma = g.battlefield.iter().copied().find(|&id| g.obj(id).def.name == "Irma, Part-Time Mutant").unwrap();
    let giant = g.battlefield.iter().copied().find(|&id| g.obj(id).def.name == "Hill Giant").unwrap();
    // 推进到战斗开始并结算伊尔玛触发，指定山丘巨人
    for _ in 0..40 {
        if g.step == Step::DeclareAttackers && g.stack.is_empty() && g.resolving.is_none() {
            break;
        }
        match g.pending() {
            Decision::PickTargets { player, .. } => {
                g.submit(player, Action::PickTargets { targets: vec![Target::Object(giant)] }).unwrap();
            }
            _ => {
                let (p, a) = scenario::default_answer(&g).unwrap();
                g.submit(p, a).unwrap();
            }
        }
    }
    let ic = g.characteristics(irma);
    let gc = g.characteristics(giant);
    assert_eq!(ic.name, "Irma, Part-Time Mutant", "伊尔玛应保留自己的牌名");
    assert!(ic.types.has_subtype("Giant"), "伊尔玛应复制了山丘巨人的生物类别");
    assert_eq!((ic.power, ic.toughness), (Some(4), Some(4)), "伊尔玛复制 3/3 并获得 1 个 +1/+1 指示物后应为 4/4");
    assert_eq!(gc.name, "Hill Giant", "山丘巨人不应被改成伊尔玛的复制");
    assert_eq!((gc.power, gc.toughness), (Some(3), Some(3)), "山丘巨人应保持原样 3/3");
}
