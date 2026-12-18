//! 玩家反馈 12-18 第二批（#25–#34）引擎回归测试（加载 SA-engine/cards 正式版脚本）：
//! - #25：爱书狂瓦兹作为指挥官且起始牌组满 120 张时，游空牧鸟约力昂可在开局展示为行侣
//! - #26：夺命逃犯艾庄塔的刺客造成战斗伤害时，正确匿伏对手牌库顶牌
//! - #27：太初龙后裔搜寻裂坟庞巨龙进坟并变成其复制品时，不会触发庞巨龙的进坟捞回异能
//! - #28：咒语书商贩造出的术士角色衍生物给结附生物 +1/+1
//! - #29：破碎之人琼艾瑞尼卡斯结束步骤触发正确结算（易主、两个 +1/+1、横置、煽动、不能牺牲）
//! - #30：奇点撕裂消灭所有牌手场上的生物（即使只指定部分牌手磨牌）
//! - #31：大量永久物一次性进场时，族群祭坛正常触发全部磨牌
//! - #32：毒雨倾盆的 PayLife<X> 费用正确落定（含 RaiseCost 写法）
//! - #33：英勇巅史家悠梦让你每回合施放的第一个咒语具有协助，且他人付费后双方各抓一张
//! - #34：迈勒提斯的库瑙斯与提罗触发后，对手可以从自己手牌放地进战场

use std::path::PathBuf;

use mtg_engine::card::cost::CostPart;
use mtg_engine::decision::{Action, Choices, Decision, Opt, Purpose};
use mtg_engine::ids::PlayerId;
use mtg_engine::scenario::{self, Scenario};
use mtg_engine::seat::CommanderRules;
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

fn drain_stack(g: &mut Game) {
    while !(g.stack.is_empty() && g.resolving.is_none() && g.pending_triggers.is_empty()) {
        let (p, a) = scenario::default_answer(g).unwrap();
        g.submit(p, a).unwrap();
    }
}

/// #25：爱书狂瓦兹作指挥官且起始套牌满 120 张（1 指挥官 + 119 牌库），开局可展示游空牧鸟约力昂为行侣；
/// 普通 100 张指挥官套牌（1 指挥官 + 99 牌库）则不能展示。
#[test]
fn issue25_whtz_commander_can_reveal_yorion_companion() {
    let whtz = read_sa_card("w/whtz_the_bibliophile.txt");
    let yorion = read_sa_card("y/yorion_sky_nomad.txt");
    let mut db = CardDb::from_texts([BASE_LANDS[0], whtz.as_str(), yorion.as_str()]);

    // 1 指挥官 + 119 张牌库 = 120 >= 100 + 20，允许展示约力昂
    let mut g = Game::new(2, 1);
    g.set_commander_rules(CommanderRules::COMMANDER);
    g.set_min_deck_size(100);
    g.add_commander(P0, db.get("Whtz, the Bibliophile").unwrap());
    for _ in 0..119 {
        g.create_card(P0, db.get("Plains").unwrap(), Zone::Library);
    }
    g.create_card(P0, db.get("Yorion, Sky Nomad").unwrap(), Zone::Sideboard);
    for _ in 0..99 {
        g.create_card(P1, db.get("Plains").unwrap(), Zone::Library);
    }
    g.start(P0, 7);
    match g.pending() {
        Decision::PickCards { player, purpose: Purpose::Companion, options, .. } => {
            assert_eq!(player, P0);
            let names: Vec<&str> = options.iter().map(|&id| g.obj(id).def.name.as_str()).collect();
            assert_eq!(names, vec!["Yorion, Sky Nomad"]);
        }
        other => panic!("120 张爱书狂瓦兹指挥官套牌应弹出约力昂行侣展示，实际 {other:?}"),
    }

    // 1 指挥官 + 99 张牌库 = 100 < 120，不能展示约力昂
    let mut g2 = Game::new(2, 2);
    g2.set_commander_rules(CommanderRules::COMMANDER);
    g2.set_min_deck_size(100);
    g2.add_commander(P0, db.get("Whtz, the Bibliophile").unwrap());
    for _ in 0..99 {
        g2.create_card(P0, db.get("Plains").unwrap(), Zone::Library);
    }
    g2.create_card(P0, db.get("Yorion, Sky Nomad").unwrap(), Zone::Sideboard);
    for _ in 0..99 {
        g2.create_card(P1, db.get("Plains").unwrap(), Zone::Library);
    }
    g2.start(P0, 7);
    assert!(
        !matches!(g2.pending(), Decision::PickCards { purpose: Purpose::Companion, .. }),
        "100 张指挥官套牌不应展示约力昂，实际 {:?}",
        g2.pending()
    );
}

/// #26：夺命逃犯艾庄塔的刺客对对手造成战斗伤害时，匿伏该对手牌库顶的一张牌。
#[test]
fn issue26_etrata_deadly_fugitive_cloaks_opponent_top_card() {
    let etrata = read_sa_card("e/etrata_deadly_fugitive.txt");
    let mut db = CardDb::from_texts([BASE_LANDS[0], BEAR, etrata.as_str()]);
    let sc: Scenario = serde_json::from_str(
        r#"{
            "name": "艾庄塔战斗伤害匿伏对手牌库顶",
            "seed": 1,
            "players": [
                { "battlefield": ["Etrata, Deadly Fugitive"] },
                { "library": ["Grizzly Bears", "Plains"] }
            ],
            "start": { "turn": 2, "active": 0, "phase": "main1" },
            "actions": []
        }"#,
    )
    .unwrap();
    let mut g = scenario::run(&mut db, &sc).unwrap();
    let etrata_id = g.battlefield.iter().copied().find(|&id| g.obj(id).def.name == "Etrata, Deadly Fugitive").unwrap();
    let opp_lib_before = g.player(P1).library.len();

    // 推进到宣告进攻者，派艾庄塔进攻 P1
    while !matches!(g.pending(), Decision::DeclareAttackers { .. }) {
        let (p, a) = scenario::default_answer(&g).unwrap();
        g.submit(p, a).unwrap();
    }
    g.submit(P0, Action::DeclareAttackers { attackers: vec![(etrata_id, Target::Player(P1))] }).unwrap();
    // 走完阻挡、战斗伤害及艾庄塔触发结算，直到进入主阶段 2
    while g.step != Step::Main2 {
        let (p, a) = scenario::default_answer(&g).unwrap();
        g.submit(p, a).unwrap();
    }

    assert_eq!(g.player(P1).library.len(), opp_lib_before - 1, "对手牌库顶应被匿伏 1 张");
    let cloaked: Vec<_> = g.battlefield.iter().copied().filter(|&id| g.obj(id).form.face_down && g.obj(id).controller == P0).collect();
    assert_eq!(cloaked.len(), 1, "P0 场上应有 1 个面朝下被匿伏的永久物");
    let c = g.chars(cloaked[0]);
    assert_eq!((c.power, c.toughness), (Some(2), Some(2)), "匿伏生物应为 2/2");
}

/// #27：太初龙后裔把裂坟庞巨龙从牌库置入坟场并变成其复制品时，后裔不应看到那次进坟而把庞巨龙本体捞上战场。
#[test]
fn issue27_scion_of_the_ur_dragon_does_not_reanimate_colossal_grave_reaver() {
    let scion = read_sa_card("s/scion_of_the_ur_dragon.txt");
    let reaver = read_sa_card("c/colossal_grave_reaver.txt");
    let mut db = CardDb::from_texts([BASE_LANDS[0], scion.as_str(), reaver.as_str()]);
    let sc: Scenario = serde_json::from_str(
        r#"{
            "name": "太初龙后裔搜裂坟庞巨龙不触发捞回",
            "seed": 1,
            "players": [
                { "battlefield": ["Scion of the Ur-Dragon", "Plains", "Plains"], "library": ["Colossal Grave-Reaver", "Plains"] },
                { "library": ["Plains"] }
            ],
            "start": { "turn": 2, "active": 0, "phase": "main1" },
            "actions": []
        }"#,
    )
    .unwrap();
    let mut g = scenario::run(&mut db, &sc).unwrap();
    let scion_id = g.battlefield.iter().copied().find(|&id| g.obj(id).def.name == "Scion of the Ur-Dragon").unwrap();

    g.submit(P0, Action::Activate { source: scion_id, index: 0, choices: Choices::default() }).unwrap();
    while !(g.stack.is_empty() && g.resolving.is_none() && g.pending_triggers.is_empty()) {
        let (p, a) = match g.pending() {
            Decision::PickCards { player, options, .. } => {
                let reaver_opt = options.iter().copied().find(|&id| g.obj(id).def.name == "Colossal Grave-Reaver").unwrap_or(options[0]);
                (player, Action::PickCards { cards: vec![reaver_opt] })
            }
            _ => scenario::default_answer(&g).unwrap(),
        };
        g.submit(p, a).unwrap();
    }

    let in_gy = g.player(P0).graveyard.iter().filter(|&&id| g.obj(id).def.name == "Colossal Grave-Reaver").count();
    let bf_reavers: Vec<_> = g.battlefield.iter().copied().filter(|&id| g.chars(id).name == "Colossal Grave-Reaver").collect();
    assert_eq!(in_gy, 1, "裂坟庞巨龙本体应留在坟场，不应被后裔捞回战场");
    assert_eq!(bf_reavers, vec![scion_id], "场上只应有变成庞巨龙的后裔，不应有第二个庞巨龙");
    assert_eq!((g.chars(scion_id).power, g.chars(scion_id).toughness), (Some(7), Some(6)));
}

/// #28：咒语书商贩造出的术士角色衍生物应给结附生物 +1/+1。
#[test]
fn issue28_spellbook_vendor_sorcerer_role_gives_plus_1_plus_1() {
    let vendor = read_sa_card("s/spellbook_vendor.txt");
    let role_tok = read_sa_token("sorcerer_role");
    let mut db = CardDb::from_texts([BASE_LANDS[0], vendor.as_str()]);
    db.add_token_script("sorcerer_role", &role_tok);

    let sc: Scenario = serde_json::from_str(
        r#"{
            "name": "咒语书商贩术士角色加攻防",
            "seed": 1,
            "players": [
                { "battlefield": ["Spellbook Vendor", "Plains"] },
                { "library": ["Plains"] }
            ],
            "start": { "turn": 2, "active": 0, "phase": "main1" },
            "actions": []
        }"#,
    )
    .unwrap();
    let mut g = scenario::run(&mut db, &sc).unwrap();
    let vendor_id = g.battlefield.iter().copied().find(|&id| g.obj(id).def.name == "Spellbook Vendor").unwrap();
    assert_eq!((g.chars(vendor_id).power, g.chars(vendor_id).toughness), (Some(2), Some(2)));

    // 推进到战斗开始，触发咒语书商贩：选择支付 {1} 并指定自己
    while g.step != Step::DeclareAttackers {
        let (p, a) = match g.pending() {
            Decision::PickOptions { player, options, .. } if options.first() == Some(&Opt::Yes) => {
                (player, Action::PickOptions { picks: vec![0] })
            }
            Decision::PickTargets { player, options, .. } if options.contains(&Target::Object(vendor_id)) => {
                (player, Action::PickTargets { targets: vec![Target::Object(vendor_id)] })
            }
            _ => scenario::default_answer(&g).unwrap(),
        };
        g.submit(p, a).unwrap();
    }

    let role = g.battlefield.iter().copied().find(|&id| g.obj(id).attached_to == Some(vendor_id));
    assert!(role.is_some(), "术士角色衍生物应结附在咒语书商贩上");
    assert_eq!(
        (g.chars(vendor_id).power, g.chars(vendor_id).toughness),
        (Some(3), Some(3)),
        "术士角色应给结附生物 +1/+1（2/2 -> 3/3）"
    );
}

/// #29：破碎之人琼艾瑞尼卡斯结束步骤触发正确结算。
#[test]
fn issue29_jon_irenicus_shattered_one_end_step_resolves() {
    let jon = read_sa_card("j/jon_irenicus_shattered_one.txt");
    let mut db = CardDb::from_texts([BASE_LANDS[0], BEAR, jon.as_str()]);
    let sc: Scenario = serde_json::from_str(
        r#"{
            "name": "琼艾瑞尼卡斯结束步骤赠予生物",
            "seed": 1,
            "players": [
                { "battlefield": ["Jon Irenicus, Shattered One", "Grizzly Bears"] },
                { "library": ["Plains"] }
            ],
            "start": { "turn": 2, "active": 0, "phase": "main2" },
            "actions": []
        }"#,
    )
    .unwrap();
    let mut g = scenario::run(&mut db, &sc).unwrap();
    let bear_id = g.battlefield.iter().copied().find(|&id| g.obj(id).def.name == "Grizzly Bears").unwrap();

    // 推进到结束步骤并结算琼艾瑞尼卡斯触发：选 P1 为目标对手，选 Grizzly Bears 为目标生物
    while !(g.step == Step::End && g.stack.is_empty() && g.resolving.is_none() && g.pending_triggers.is_empty() && g.placing.is_none()) {
        let (p, a) = match g.pending() {
            Decision::PickTargets { player, options, .. } if options.contains(&Target::Player(P1)) => {
                (player, Action::PickTargets { targets: vec![Target::Player(P1)] })
            }
            Decision::PickTargets { player, options, .. } if options.contains(&Target::Object(bear_id)) => {
                (player, Action::PickTargets { targets: vec![Target::Object(bear_id)] })
            }
            _ => scenario::default_answer(&g).unwrap(),
        };
        g.submit(p, a).unwrap();
    }

    assert_eq!(g.obj(bear_id).controller, P1, "对手应获得 Grizzly Bears 的操控权");
    assert_eq!((g.chars(bear_id).power, g.chars(bear_id).toughness), (Some(4), Some(4)), "应放上两个 +1/+1 指示物");
    assert!(g.obj(bear_id).tapped, "应被横置");
}

/// #30：奇点撕裂只指定一名牌手磨牌时，仍应消灭所有牌手场上的生物。
#[test]
fn issue30_singularity_rupture_destroys_all_creatures_even_untargeted_players() {
    let rupture = read_sa_card("s/singularity_rupture.txt");
    let mut db = CardDb::from_texts([BASE_LANDS[1], BASE_LANDS[2], BEAR, rupture.as_str()]);
    let sc: Scenario = serde_json::from_str(
        r#"{
            "name": "奇点撕裂全场清怪且仅磨目标牌手",
            "seed": 1,
            "players": [
                {
                    "hand": ["Singularity Rupture"],
                    "battlefield": ["Grizzly Bears", "Island", "Island", "Island", "Island", "Swamp", "Swamp"],
                    "library": ["Island", "Island", "Island", "Island", "Island", "Island", "Island", "Island", "Island", "Island"]
                },
                {
                    "battlefield": ["Grizzly Bears"],
                    "library": ["Swamp", "Swamp", "Swamp", "Swamp", "Swamp", "Swamp", "Swamp", "Swamp", "Swamp", "Swamp"]
                }
            ],
            "start": { "turn": 2, "active": 0, "phase": "main1" },
            "actions": []
        }"#,
    )
    .unwrap();
    let mut g = scenario::run(&mut db, &sc).unwrap();
    let card = g.player(P0).hand[0];

    // 只指定 P1 磨牌，不指定 P0
    g.submit(
        P0,
        Action::Cast { card, choices: Choices { targets: vec![vec![Target::Player(P1)]], ..Default::default() } },
    )
    .unwrap();
    drain_stack(&mut g);

    let creatures_left = g.battlefield.iter().filter(|&&id| g.is_creature(id)).count();
    assert_eq!(creatures_left, 0, "所有牌手（包括未被指磨牌的 P0）场上的生物都应被消灭");
    assert_eq!(g.player(P1).library.len(), 5, "被指定的 P1 应磨掉一半牌库（10 -> 5）");
    assert_eq!(g.player(P0).library.len(), 10, "未被指定的 P0 不应磨牌");
}

/// #31：大量永久物一次性进场时，族群祭坛应触发全部磨牌。
#[test]
fn issue31_altar_of_the_brood_triggers_for_mass_entering_permanents() {
    let altar = read_sa_card("a/altar_of_the_brood.txt");
    let make_tokens = "Name:Mass Token Spell\nManaCost:W\nTypes:Sorcery\nA:SP$ Token | TokenAmount$ 15 | TokenScript$ w_1_1_soldier | SpellDescription$ Create fifteen 1/1 white Soldier creature tokens.\nOracle:";
    let soldier = "Name:Soldier Token\nManaCost:no cost\nColors:white\nTypes:Creature Soldier\nPT:1/1\nOracle:";
    let mut db = CardDb::from_texts([BASE_LANDS[0], altar.as_str(), make_tokens]);
    db.add_token_script("w_1_1_soldier", soldier);

    let mut g = Game::new(2, 1);
    g.create_card(P0, db.get("Altar of the Brood").unwrap(), Zone::Battlefield);
    g.create_card(P0, db.get("Plains").unwrap(), Zone::Battlefield);
    let spell = g.create_card(P0, db.get("Mass Token Spell").unwrap(), Zone::Hand);
    for _ in 0..30 {
        g.create_card(P1, db.get("Plains").unwrap(), Zone::Library);
    }
    g.start_at(2, P0, Step::Main1);

    g.submit(P0, Action::Cast { card: spell, choices: Choices::default() }).unwrap();
    drain_stack(&mut g);

    assert_eq!(g.player(P1).graveyard.len(), 15, "15 个永久物同时进场，族群祭坛应让对手磨 15 张牌");
}

/// #32：毒雨倾盆的 PayLife<X> 费用在 spell_cost_parts 中应正确反映为 PayLife(X)（包括 RaiseCost 写法）。
#[test]
fn issue32_toxic_deluge_x_life_cost_parsed_and_resolved() {
    let deluge = read_sa_card("t/toxic_deluge.txt");
    let deluge_raise = "Name:Toxic Deluge Raise\nManaCost:2 B\nTypes:Sorcery\nS:Mode$ RaiseCost | ValidCard$ Card.Self | Type$ Spell | EffectZone$ All | Cost$ PayLife<X> | Description$ As an additional cost to cast this spell, pay X life.\nA:SP$ PumpAll | ValidCards$ Creature | NumAtt$ -X | NumDef$ -X | IsCurse$ True | SpellDescription$ All creatures get -X/-X until end of turn.\nSVar:X:Count$xPaid\nOracle:";
    let mut db = CardDb::from_texts([BASE_LANDS[2], BEAR, deluge.as_str(), deluge_raise]);

    for name in ["Toxic Deluge", "Toxic Deluge Raise"] {
        let mut g = Game::new(2, 1);
        for _ in 0..3 {
            g.create_card(P0, db.get("Swamp").unwrap(), Zone::Battlefield);
        }
        g.create_card(P1, db.get("Grizzly Bears").unwrap(), Zone::Battlefield);
        let card = g.create_card(P0, db.get(name).unwrap(), Zone::Hand);
        g.start_at(2, P0, Step::Main1);

        let cost = g.spell_cost_parts(P0, card, &Choices { x: 2, ..Default::default() }).expect(name);
        let life_paid: u32 = cost.parts.iter().filter_map(|p| if let CostPart::PayLife(n) = p { Some(*n) } else { None }).sum();
        assert_eq!(life_paid, 2, "{name}: 宣告 X=2 时 spell_cost_parts 应明确返回 PayLife(2)");

        g.submit(P0, Action::Cast { card, choices: Choices { x: 2, ..Default::default() } }).unwrap();
        drain_stack(&mut g);
        assert_eq!(g.player(P0).life, 18, "{name}: 应只支付 2 点生命");
        assert_eq!(g.battlefield.iter().filter(|&&id| g.is_creature(id)).count(), 0, "{name}: 对手 2/2 应被 -2/-2 清掉");
    }
}

/// #33：英勇巅史家悠梦让你每回合施放的第一个咒语具有协助，且另一位牌手付费后你与该牌手各抓一张。
#[test]
fn issue33_yume_chronicler_of_valor_grants_assist_and_draws() {
    let yume = read_sa_card("y/yume_chronicler_of_valor.txt");
    let three_drop = "Name:White Knight Test\nManaCost:2 W\nTypes:Creature Knight\nPT:2/2\nOracle:";
    let mut db = CardDb::from_texts([BASE_LANDS[0], yume.as_str(), three_drop]);
    let sc: Scenario = serde_json::from_str(
        r#"{
            "name": "英勇巅史家悠梦赋予协助并抓牌",
            "seed": 1,
            "players": [
                {
                    "hand": ["White Knight Test", "White Knight Test"],
                    "battlefield": ["Yume, Chronicler of Valor", "Plains"],
                    "library": ["Plains", "Plains"]
                },
                {
                    "battlefield": ["Plains", "Plains"],
                    "library": ["Plains", "Plains"]
                }
            ],
            "start": { "turn": 2, "active": 0, "phase": "main1" },
            "actions": []
        }"#,
    )
    .unwrap();
    let mut g = scenario::run(&mut db, &sc).unwrap();
    let first = g.player(P0).hand[0];
    let second = g.player(P0).hand[1];
    let p0_hand_before = g.player(P0).hand.len();
    let p1_hand_before = g.player(P1).hand.len();

    // 第一个咒语应能以协助（P1 帮忙付 {2}）施放
    g.submit(P0, Action::Cast { card: first, choices: Choices { assist: Some(P1), ..Default::default() } }).unwrap();
    match g.pending() {
        Decision::PickNumber { player, purpose: Purpose::Assist, max, .. } => {
            assert_eq!(player, P1);
            assert_eq!(max, 2);
        }
        other => panic!("应询问 P1 协助支付几点，实际 {other:?}"),
    }
    g.submit(P1, Action::PickNumber { n: 2 }).unwrap();
    drain_stack(&mut g);

    assert_eq!(g.player(P0).hand.len(), p0_hand_before - 1 + 1, "施放 1 张后悠梦触发让 P0 抓 1 张");
    assert_eq!(g.player(P1).hand.len(), p1_hand_before + 1, "悠梦触发让协助付费的 P1 也抓 1 张");

    // 本回合第二个咒语不再具有协助
    assert!(
        g.submit(P0, Action::Cast { card: second, choices: Choices { assist: Some(P1), ..Default::default() } }).is_err(),
        "本回合第二个咒语不应再具有协助"
    );
}

/// #34：迈勒提斯的库瑙斯与提罗触发后，对手可以从自己手牌放地进战场；未放地的对手抓一张牌。
#[test]
fn issue34_kynaios_and_tiro_lets_opponent_put_land_from_hand() {
    let kt = read_sa_card("k/kynaios_and_tiro_of_meletis.txt");
    let mut db = CardDb::from_texts([BASE_LANDS[0], BASE_LANDS[4], kt.as_str()]);
    let sc: Scenario = serde_json::from_str(
        r#"{
            "name": "库瑙斯与提罗对手放地进场",
            "seed": 1,
            "players": [
                {
                    "battlefield": ["Kynaios and Tiro of Meletis"],
                    "hand": ["Plains"],
                    "library": ["Plains", "Plains"]
                },
                {
                    "hand": ["Forest"],
                    "library": ["Forest", "Forest"]
                }
            ],
            "start": { "turn": 2, "active": 0, "phase": "main2" },
            "actions": []
        }"#,
    )
    .unwrap();
    let mut g = scenario::run(&mut db, &sc).unwrap();
    let opp_forest = g.player(P1).hand[0];
    let mut opp_was_asked = false;

    while g.turn == 2 {
        let (p, a) = match g.pending() {
            Decision::PickCards { player, options, .. } if player == P1 && options.contains(&opp_forest) => {
                opp_was_asked = true;
                (player, Action::PickCards { cards: vec![opp_forest] })
            }
            Decision::PickOptions { player, options, .. } if options.first() == Some(&Opt::Yes) => {
                (player, Action::PickOptions { picks: vec![0] })
            }
            _ => scenario::default_answer(&g).unwrap(),
        };
        g.submit(p, a).unwrap();
    }

    assert!(opp_was_asked, "对手应被询问从自己手牌选择一张地放进战场");
    let opp_forests_bf = g.battlefield.iter().filter(|&&id| g.obj(id).controller == P1 && g.obj(id).def.name == "Forest").count();
    assert_eq!(opp_forests_bf, 1, "对手的 Forest 应已放进战场");
    assert_eq!(g.player(P1).hand.len(), 0, "对手放了地进场，不应额外抓牌");
}
