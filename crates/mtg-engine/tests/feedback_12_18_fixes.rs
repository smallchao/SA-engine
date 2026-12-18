//! 玩家反馈 12-18 引擎回归测试：
//! - Issue 3：幽寂（或瞬间放逐）在风雨法师拉尔翻面异能结算前放逐拉尔，拉尔不再从放逐区以已翻面状态回到战场
//! - Issue 4：永生煞神刻法涅触发在堆叠上时，玩家响应施放抓到的瞬间导致其离手进坟，刻法涅异能干净结束不再卡死
//! - Issue 6：律法使者托米克只在对手用至少两个生物攻击你或你的鹏洛客时触发，单个生物攻击不触发
//! - Issue 7：创兴总课放逐到市镇历险牌（正面地、背面历险）时可以选择并施放其历险面
//! - Issue 8：晚市司贡提只在牌手施放自己不拥有的咒语时触发，施放自己的咒语不触发
//! - Issue 9：龙神尼可波拉斯借用流离谋士杰斯 -5 复制自身 5 次（场上 11 个老龙）后，异能不指数膨胀、不崩溃
//! - Issue 14：赫尔穆特·泽莫男爵（正式版 SA-engine 脚本）炫威异能攻击前不能起动，攻击后放逐凑够 15 黑色符号可免费施放至多三张复制品，且每回合仅限一次

use mtg_engine::decision::{Action, Choices, Decision, Opt, Purpose};
use mtg_engine::ids::PlayerId;
use mtg_engine::scenario::{self, Scenario};
use mtg_engine::state::Target;
use mtg_engine::{CardDb, Game};

const BASE_LANDS: &[&str] = &[
    "Name:Mountain\nManaCost:no cost\nTypes:Basic Land Mountain\nA:AB$ Mana | Cost$ T | Produced$ R | SpellDescription$ Add {R}.\nOracle:",
    "Name:Island\nManaCost:no cost\nTypes:Basic Land Island\nA:AB$ Mana | Cost$ T | Produced$ U | SpellDescription$ Add {U}.\nOracle:",
    "Name:Plains\nManaCost:no cost\nTypes:Basic Land Plains\nA:AB$ Mana | Cost$ T | Produced$ W | SpellDescription$ Add {W}.\nOracle:",
    "Name:Swamp\nManaCost:no cost\nTypes:Basic Land Swamp\nA:AB$ Mana | Cost$ T | Produced$ B | SpellDescription$ Add {B}.\nOracle:",
    "Name:Forest\nManaCost:no cost\nTypes:Basic Land Forest\nA:AB$ Mana | Cost$ T | Produced$ G | SpellDescription$ Add {G}.\nOracle:",
];

fn on_battlefield(g: &Game, name: &str) -> usize {
    g.battlefield.iter().filter(|&&id| g.obj(id).def.name == name).count()
}

fn in_exile(g: &Game, name: &str) -> usize {
    g.players.iter().flat_map(|p| p.exile.iter()).filter(|&&id| g.obj(id).def.name == name).count()
}

/// Issue 3: 拉尔的翻面触发在堆叠上时被放逐，触发结算（即使硬币赢了）也不能把拉尔从放逐区拉回战场翻面。
#[test]
fn issue3_ral_exiled_in_response_does_not_return_transformed() {
    let cards = [
        BASE_LANDS[0],
        BASE_LANDS[2],
        "Name:Shock\nManaCost:R\nTypes:Instant\nA:SP$ DealDamage | ValidTgts$ Any | NumDmg$ 2 | SpellDescription$ Shock deals 2 damage to any target.\nOracle:",
        "Name:Swords to Plowshares\nManaCost:W\nTypes:Instant\nA:SP$ ChangeZone | ValidTgts$ Creature | Origin$ Battlefield | Destination$ Exile | SpellDescription$ Exile target creature.\nOracle:",
        r#"Name:Ral, Monsoon Mage
ManaCost:1 R
Types:Legendary Creature Human Wizard
PT:1/3
S:Mode$ ReduceCost | ValidCard$ Instant,Sorcery | Type$ Spell | Activator$ You | Amount$ 1 | Description$ Instant and sorcery spells you cast cost {1} less to cast.
T:Mode$ SpellCast | ValidCard$ Instant,Sorcery | ValidActivatingPlayer$ You | PlayerTurn$ True | TriggerZones$ Battlefield | Execute$ TrigFlip | TriggerDescription$ Whenever you cast an instant or sorcery spell during your turn, flip a coin. If you lose the flip, Ral deals 1 damage to you. If you win the flip, you may exile Ral. If you do, return him to the battlefield transformed under his owner's control.
SVar:TrigFlip:DB$ FlipCoin | WinSubAbility$ DBExile | LoseSubAbility$ DBDmg
SVar:DBDmg:DB$ DealDamage | Defined$ You | NumDmg$ 1
SVar:DBExile:DB$ ChangeZone | Defined$ Self | Origin$ Battlefield | Destination$ Exile | Optional$ True | RememberChanged$ True | SubAbility$ DBReturn
SVar:DBReturn:DB$ ChangeZone | Defined$ Remembered | Origin$ Exile | Destination$ Battlefield | Transformed$ True | SubAbility$ DBCleanup
SVar:DBCleanup:DB$ Cleanup | ClearRemembered$ True
AlternateMode:DoubleFaced
Oracle:
ALTERNATE
Name:Ral, Leyline Prodigy
ManaCost:no cost
Types:Legendary Planeswalker Ral
Colors:blue,red
Loyalty:2
Oracle:"#,
    ];

    // 跑多个种子覆盖硬币赢和输两种情况，任何种子下拉尔都不应以翻面形态回到战场
    for seed in 0u64..12 {
        let mut db = CardDb::from_texts(cards.iter().copied());
        let sc: Scenario = serde_json::from_str(&format!(
            r#"{{
            "name": "拉尔被放逐后翻面触发结算",
            "seed": {seed},
            "players": [
                {{ "hand": ["Shock"], "battlefield": ["Ral, Monsoon Mage", "Mountain"] }},
                {{ "hand": ["Swords to Plowshares"], "battlefield": ["Plains"] }}
            ],
            "start": {{ "turn": 1, "active": 0, "phase": "main1" }},
            "actions": []
        }}"#
        ))
        .unwrap();
        let mut g = scenario::run(&mut db, &sc).unwrap();
        // 0 号玩家施放 Shock 指对手，触发拉尔翻面异能进入堆叠
        let shock = g.player(PlayerId(0)).hand[0];
        let ral = g.battlefield.iter().copied().find(|&id| g.obj(id).def.name == "Ral, Monsoon Mage").unwrap();
        let swords = g.player(PlayerId(1)).hand[0];
        g.submit(
            PlayerId(0),
            Action::Cast { card: shock, choices: Choices { targets: vec![vec![Target::Player(PlayerId(1))]], ..Default::default() } },
        )
        .unwrap();
        // 0 号让过优先权，1 号响应拉尔触发施放化剑为犁放逐拉尔
        g.submit(PlayerId(0), Action::Pass).unwrap();
        g.submit(
            PlayerId(1),
            Action::Cast { card: swords, choices: Choices { targets: vec![vec![Target::Object(ral)]], ..Default::default() } },
        )
        .unwrap();
        // 结算堆叠：凡是「是否」确认都选「是」，模拟玩家试图把拉尔放逐翻面
        while !(g.stack.is_empty() && g.resolving.is_none()) {
            let (p, a) = match g.pending() {
                Decision::PickOptions { player, options, .. } if options.first() == Some(&Opt::Yes) => {
                    (player, Action::PickOptions { picks: vec![0] })
                }
                _ => scenario::default_answer(&g).unwrap(),
            };
            g.submit(p, a).unwrap();
        }
        assert_eq!(on_battlefield(&g, "Ral, Leyline Prodigy"), 0, "seed {seed}: 已被放逐的拉尔不应翻面回到战场");
        assert_eq!(on_battlefield(&g, "Ral, Monsoon Mage"), 0, "seed {seed}: 拉尔应留在放逐区");
        assert_eq!(in_exile(&g, "Ral, Monsoon Mage"), 1, "seed {seed}: 拉尔应在放逐区");
    }
}

/// Issue 4: 刻法涅触发在堆叠上时，玩家响应施放抓到的瞬间进坟；刻法涅触发结算时不应弹出无法选的 PickCards 卡死。
#[test]
fn issue4_kefnet_trigger_does_not_softlock_when_drawn_instant_cast_in_response() {
    let cards = [
        BASE_LANDS[0],
        BASE_LANDS[1],
        "Name:Shock\nManaCost:R\nTypes:Instant\nA:SP$ DealDamage | ValidTgts$ Any | NumDmg$ 2 | SpellDescription$ Shock deals 2 damage to any target.\nOracle:",
        "Name:Opt\nManaCost:U\nTypes:Instant\nA:SP$ Draw | Defined$ You | NumCards$ 1 | SpellDescription$ Draw a card.\nOracle:",
        r#"Name:God-Eternal Kefnet
ManaCost:2 U U
Types:Legendary Creature Zombie God
PT:4/5
K:Flying
T:Mode$ Drawn | ValidCard$ Card.Instant,Card.Sorcery | ValidPlayer$ You | Number$ 1 | TriggerZones$ Battlefield | OptionalDecider$ You | Execute$ TrigPlay | TriggerDescription$ You may reveal the first card you draw each turn as you draw it. Whenever you reveal an instant or sorcery card this way, copy it and you may cast the copy. That copy costs {2} less to cast.
SVar:TrigPlay:DB$ Play | Defined$ TriggeredCard | CopyCard$ True | PlayReduceCost$ 2 | Optional$ True
Oracle:"#,
    ];
    let mut db = CardDb::from_texts(cards.iter().copied());
    let sc: Scenario = serde_json::from_str(
        r#"{
        "name": "刻法涅响应施放瞬间不卡死",
        "players": [
            { "hand": ["Opt"], "battlefield": ["God-Eternal Kefnet", "Island", "Mountain"], "library": ["Shock", "Island"] },
            { }
        ],
        "start": { "turn": 1, "active": 0, "phase": "main1" },
        "actions": [
            { "seat": 0, "cast": "Opt" }
        ]
    }"#,
    )
    .unwrap();
    let mut g = scenario::run(&mut db, &sc).unwrap();
    let mut shock_cast = false;
    for _ in 0..40 {
        if g.stack.is_empty() && g.resolving.is_none() && shock_cast {
            break;
        }
        match g.pending() {
            Decision::PickOptions { player, options, .. } if options.first() == Some(&Opt::Yes) => {
                g.submit(player, Action::PickOptions { picks: vec![0] }).unwrap();
            }
            Decision::Priority { player } if player == PlayerId(0) && !shock_cast => {
                if let Some(&shock_id) = g.player(PlayerId(0)).hand.iter().find(|&&id| g.obj(id).def.name == "Shock") {
                    if !g.stack.is_empty() {
                        g.submit(
                            PlayerId(0),
                            Action::Cast { card: shock_id, choices: Choices { targets: vec![vec![Target::Player(PlayerId(1))]], ..Default::default() } },
                        )
                        .unwrap();
                        shock_cast = true;
                        continue;
                    }
                }
                g.submit(player, Action::Pass).unwrap();
            }
            Decision::PickCards { purpose: Purpose::CastCard, options, .. } => {
                panic!("Shock 已经离开手牌进坟，刻法涅不应再弹出 CastCard 选择（options={options:?}）");
            }
            _ => {
                let (p, a) = scenario::default_answer(&g).unwrap();
                g.submit(p, a).unwrap();
            }
        }
    }
    assert!(shock_cast, "应成功响应刻法涅触发施放 Shock");
    assert_eq!(g.player(PlayerId(1)).life, 18, "Shock 结算造成 2 点伤害");
}

/// Issue 6: 律法使者托米克在对手只派 1 只生物进攻时不触发，2 只生物进攻时才触发。
#[test]
fn issue6_tomik_requires_two_attackers() {
    let cards = [
        "Name:Grizzly Bears\nManaCost:1 G\nTypes:Creature Bear\nPT:2/2\nOracle:",
        r#"Name:Tomik, Wielder of Law
ManaCost:1 W B
Types:Legendary Creature Human Advisor
PT:2/4
K:Affinity:Planeswalker
K:Flying
K:Vigilance
T:Mode$ AttackersDeclared | AttackingPlayer$ Opponent | AttackedTarget$ You,Planeswalker.YouCtrl | ValidAttackersAmount$ GE2 | TriggerZones$ Battlefield | Execute$ TrigLose | TriggerDescription$ Whenever an opponent attacks with creatures, if two or more of those creatures are attacking you and/or planeswalkers you control, that opponent loses 3 life and you draw a card.
SVar:TrigLose:DB$ LoseLife | Defined$ TriggeredPlayer | LifeAmount$ 3 | SubAbility$ DBDraw
SVar:DBDraw:DB$ Draw | Defined$ You | NumCards$ 1
Oracle:"#,
    ];

    let run_attack = |num_bears: usize| -> Game {
        let mut db = CardDb::from_texts(cards.iter().copied());
        let bears = vec!["\"Grizzly Bears\""; num_bears].join(", ");
        let sc: Scenario = serde_json::from_str(&format!(
            r#"{{
            "name": "托米克进攻测试",
            "players": [
                {{ "battlefield": [{bears}] }},
                {{ "battlefield": ["Tomik, Wielder of Law"], "library": ["Grizzly Bears", "Grizzly Bears"] }}
            ],
            "start": {{ "turn": 2, "active": 0, "phase": "main1" }},
            "actions": []
        }}"#
        ))
        .unwrap();
        let mut g = scenario::run(&mut db, &sc).unwrap();
        // 推进到宣攻步骤
        for _ in 0..20 {
            match g.pending() {
                Decision::DeclareAttackers { player, candidates, .. } => {
                    let attackers = candidates.into_iter().map(|id| (id, Target::Player(PlayerId(1)))).collect();
                    g.submit(player, Action::DeclareAttackers { attackers }).unwrap();
                    break;
                }
                _ => {
                    let (p, a) = scenario::default_answer(&g).unwrap();
                    g.submit(p, a).unwrap();
                }
            }
        }
        g
    };

    // 1 只进攻：不触发
    let g1 = run_attack(1);
    assert_eq!(g1.stack.len(), 0, "只有 1 只生物进攻时托米克不应触发");
    assert_eq!(g1.player(PlayerId(0)).life, 20);
    assert_eq!(g1.player(PlayerId(1)).hand.len(), 0);

    // 2 只进攻：触发，对手失 3 血、你抓 1 牌
    let mut g2 = run_attack(2);
    assert_eq!(g2.stack.len(), 1, "2 只生物进攻时托米克应触发 1 次");
    while !(g2.stack.is_empty() && g2.resolving.is_none()) {
        let (p, a) = scenario::default_answer(&g2).unwrap();
        g2.submit(p, a).unwrap();
    }
    assert_eq!(g2.player(PlayerId(0)).life, 17, "对手应失去 3 点生命");
    assert_eq!(g2.player(PlayerId(1)).hand.len(), 1, "托米克操控者应抓 1 张牌");
}

/// Issue 7: 创兴总课放逐到市镇历险牌（Midgar, City of Mako // Reactor Raid）时，应能选择并免费施放其历险面。
#[test]
fn issue7_improvisation_capstone_can_cast_town_adventure() {
    let cards = [
        BASE_LANDS[0],
        "Name:Big Vanilla\nManaCost:4\nTypes:Artifact Creature Construct\nPT:4/4\nOracle:",
        r#"Name:Midgar, City of Mako
ManaCost:no cost
Types:Land Town
A:AB$ Mana | Cost$ T | Produced$ B | SpellDescription$ Add {B}.
AlternateMode:Adventure
Oracle:
ALTERNATE
Name:Reactor Raid
ManaCost:2 B
Types:Sorcery Adventure
Colors:colorless
A:SP$ Draw | Defined$ You | NumCards$ 2 | SpellDescription$ Draw two cards.
Oracle:"#,
        r#"Name:Improvisation Capstone
ManaCost:5 R R
Types:Sorcery Lesson
A:SP$ DigUntil | Defined$ You | MinTotalCMC$ 4 | RevealedDestination$ Exile | RememberRevealed$ True | SubAbility$ DBPlay | SpellDescription$ Exile cards from the top of your library until you exile cards with total mana value 4 or greater. You may cast any number of spells from among them without paying their mana costs.
SVar:DBPlay:DB$ Play | Defined$ Remembered | ValidSA$ Spell | Amount$ All | WithoutManaCost$ True | Optional$ True | SubAbility$ DBCleanup
SVar:DBCleanup:DB$ Cleanup | ClearRemembered$ True
K:Paradigm
Oracle:"#,
    ];
    let mut db = CardDb::from_texts(cards.iter().copied());
    let sc: Scenario = serde_json::from_str(
        r#"{
        "name": "创兴总课施放市镇历险",
        "players": [
            {
                "hand": ["Improvisation Capstone"],
                "battlefield": ["Mountain", "Mountain", "Mountain", "Mountain", "Mountain", "Mountain", "Mountain"],
                "library": ["Midgar, City of Mako", "Big Vanilla", "Mountain", "Mountain", "Mountain"]
            },
            { }
        ],
        "start": { "turn": 1, "active": 0, "phase": "main1" },
        "actions": [
            { "seat": 0, "cast": "Improvisation Capstone" }
        ]
    }"#,
    )
    .unwrap();
    let mut g = scenario::run(&mut db, &sc).unwrap();
    let mut saw_midgar_in_cast_options = false;
    for _ in 0..40 {
        if g.stack.is_empty() && g.resolving.is_none() {
            break;
        }
        match g.pending() {
            Decision::PickCards { player, purpose: Purpose::CastCard, options, .. } => {
                if let Some(&midgar_id) = options.iter().find(|&&id| g.obj(id).def.name == "Midgar, City of Mako") {
                    saw_midgar_in_cast_options = true;
                    g.submit(player, Action::PickCards { cards: vec![midgar_id] }).unwrap();
                    continue;
                }
                g.submit(player, Action::PickCards { cards: vec![] }).unwrap();
            }
            _ => {
                let (p, a) = scenario::default_answer(&g).unwrap();
                g.submit(p, a).unwrap();
            }
        }
    }
    assert!(saw_midgar_in_cast_options, "创兴总课应把市镇历险牌列为可施放选项");
    assert_eq!(g.player(PlayerId(0)).hand.len(), 2, "免费施放 Reactor Raid 应抓 2 张牌");
    assert_eq!(on_battlefield(&g, "Midgar, City of Mako"), 0, "应施放历险面而非直接下地");
    assert_eq!(in_exile(&g, "Midgar, City of Mako"), 1, "历险结算后应回到放逐区待冒险");
}

/// Issue 8: 晚市司贡提施放自己的咒语不应触发，只有施放非自己拥有的咒语才触发。
#[test]
fn issue8_gonti_night_minister_does_not_trigger_on_own_spells() {
    let cards = [
        BASE_LANDS[0],
        BASE_LANDS[3],
        "Name:Shock\nManaCost:R\nTypes:Instant\nA:SP$ DealDamage | ValidTgts$ Any | NumDmg$ 2 | SpellDescription$ Shock deals 2 damage to any target.\nOracle:",
        r#"Name:Gonti, Night Minister
ManaCost:2 B B
Types:Legendary Creature Aetherborn Rogue
PT:3/4
T:Mode$ SpellCast | ValidCard$ Card.!OwnedBy TriggeredActivator | TriggerZones$ Battlefield | Execute$ TrigTreasure | TriggerDescription$ Whenever a player casts a spell they don't own, that player creates a Treasure token.
SVar:TrigTreasure:DB$ Draw | Defined$ TriggeredActivator | NumCards$ 1
Oracle:"#,
    ];
    let mut db = CardDb::from_texts(cards.iter().copied());
    let sc: Scenario = serde_json::from_str(
        r#"{
        "name": "晚市司贡提施放自己咒语不触发",
        "players": [
            { "hand": ["Shock"], "battlefield": ["Gonti, Night Minister", "Mountain"] },
            { }
        ],
        "start": { "turn": 1, "active": 0, "phase": "main1" },
        "actions": []
    }"#,
    )
    .unwrap();
    let mut g = scenario::run(&mut db, &sc).unwrap();
    let shock = g.player(PlayerId(0)).hand[0];
    g.submit(
        PlayerId(0),
        Action::Cast { card: shock, choices: Choices { targets: vec![vec![Target::Player(PlayerId(1))]], ..Default::default() } },
    )
    .unwrap();
    // 堆叠上应该只有 Shock 自己，没有贡提的触发
    assert_eq!(g.stack.len(), 1, "施放自己拥有的咒语时晚市司贡提不应触发");
}

/// Issue 9: 龙神尼可波拉斯借用流离谋士杰斯的 -5 复制自身 5 次（场上 11 个老龙）后，
/// 异能列表保持去重，不出现指数爆炸或崩溃。
#[test]
fn issue9_nicol_bolas_copying_self_five_times_via_jace_does_not_explode() {
    let cards = [
        r#"Name:Nicol Bolas, Dragon-God
ManaCost:U B B B R
Types:Legendary Planeswalker Bolas
Loyalty:6
S:Mode$ Continuous | Affected$ Card.Self | GainsAbilitiesOf$ Planeswalker.Other | GainsValidAbilities$ Activated.Loyalty | Description$ Nicol Bolas has all loyalty abilities of all other planeswalkers on the battlefield.
A:AB$ Draw | Cost$ AddCounter<1/LOYALTY> | Planeswalker$ True | Defined$ You | NumCards$ 1 | SpellDescription$ You draw a card.
A:AB$ Destroy | Cost$ SubCounter<3/LOYALTY> | Planeswalker$ True | ValidTgts$ Creature,Planeswalker | SpellDescription$ Destroy target creature or planeswalker.
A:AB$ LoseLife | Cost$ SubCounter<8/LOYALTY> | Planeswalker$ True | Defined$ Opponent | LifeAmount$ 10 | SpellDescription$ Opponent loses 10 life.
Oracle:"#,
        r#"Name:Jace, Cunning Castaway
ManaCost:1 U U
Types:Legendary Planeswalker Jace
Loyalty:3
A:AB$ Draw | Cost$ AddCounter<1/LOYALTY> | Planeswalker$ True | Defined$ You | NumCards$ 1 | SpellDescription$ Draw a card.
A:AB$ GainLife | Cost$ SubCounter<2/LOYALTY> | Planeswalker$ True | Defined$ You | LifeAmount$ 2 | SpellDescription$ Gain 2 life.
A:AB$ CopyPermanent | Cost$ SubCounter<5/LOYALTY> | Planeswalker$ True | Defined$ Self | NumCopies$ 2 | NonLegendary$ True | SpellDescription$ Create two tokens that are copies of Jace, except they're not legendary.
Oracle:"#,
    ];
    let mut db = CardDb::from_texts(cards.iter().copied());
    let sc: Scenario = serde_json::from_str(
        r#"{
        "name": "老龙借杰斯复制5次不崩溃",
        "players": [
            { "battlefield": ["Nicol Bolas, Dragon-God", "Jace, Cunning Castaway"] },
            { }
        ],
        "start": { "turn": 1, "active": 0, "phase": "main1" },
        "actions": []
    }"#,
    )
    .unwrap();
    let mut g = scenario::run(&mut db, &sc).unwrap();

    // 连续 5 次找一个能合法起动借来的杰斯 -5 复制自身异能的尼可波拉斯并起动
    for round in 0..5 {
        let act = g
            .legal_actions(PlayerId(0))
            .into_iter()
            .find(|a| match a {
                Action::Activate { source, index, .. } => {
                    g.obj(*source).def.name == "Nicol Bolas, Dragon-God"
                        && g.activated_of(*source).get(*index).is_some_and(|ab| format!("{:?}", ab.ability).contains("Copy"))
                }
                _ => false,
            })
            .unwrap_or_else(|| panic!("第 {round} 轮应有可起动杰斯 -5 复制异能的尼可波拉斯"));

        g.submit(PlayerId(0), act).unwrap_or_else(|e| panic!("第 {round} 轮起动 -5 失败: {e}"));
        while !(g.stack.is_empty() && g.resolving.is_none()) {
            let (p, a) = scenario::default_answer(&g).unwrap();
            g.submit(p, a).unwrap();
        }
    }

    let bolases: Vec<_> = g.battlefield.iter().copied().filter(|&id| g.obj(id).def.name == "Nicol Bolas, Dragon-God").collect();
    assert_eq!(bolases.len(), 11, "1 个原始老龙 + 5 次复制各造 2 个 = 11 个老龙");
    for id in bolases {
        let granted_count = g.chars(id).granted.len();
        assert!(granted_count <= 10, "每个老龙借来的去重后异能数应很小，实际 {granted_count}");
    }
}

/// Issue 14: 赫尔穆特·泽莫男爵（读正式版 SA-engine 脚本）：
/// 1) 攻击前即使坟场凑够 15 个黑色法术力符号也不能起动炫威；
/// 2) 攻击后起动炫威放逐坟场黑牌，结算时必须提供这些放逐牌的复制品免费施放（至多三张），且同回合不能再次起动。
#[test]
fn issue14_baron_helmut_zemo_boast_requires_attack_and_casts_copies() {
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let zemo_path = [
        manifest.join("../../cards/cardsfolder/b/baron_helmut_zemo.txt"),
        manifest.join("../../SA-engine/cards/cardsfolder/b/baron_helmut_zemo.txt"),
    ]
    .into_iter()
    .find(|p| p.is_file())
    .expect("应能找到 SA-engine/cards/cardsfolder/b/baron_helmut_zemo.txt");
    let zemo_script = std::fs::read_to_string(&zemo_path).expect("读取泽莫男爵脚本失败");

    let cards: Vec<&str> = vec![
        BASE_LANDS[1],
        &zemo_script,
        "Name:Infernal Contract\nManaCost:B B B\nTypes:Sorcery\nA:SP$ Draw | NumCards$ 4 | SubAbility$ DBLoseLife | SpellDescription$ Draw four cards. You lose half your life, rounded up.\nSVar:DBLoseLife:DB$ LoseLife | LifeAmount$ X\nSVar:X:Count$YourLifeTotal/HalfUp\nOracle:",
    ];
    let mut db = CardDb::from_texts(cards.into_iter());
    let lib = vec!["\"Island\""; 13].join(", ");
    let sc: Scenario = serde_json::from_str(&format!(
        r#"{{
        "name": "泽莫男爵炫威必须攻击过且可免费施放至多三张复制品",
        "players": [
            {{
                "battlefield": ["Baron Helmut Zemo"],
                "graveyard": [
                    "Infernal Contract", "Infernal Contract", "Infernal Contract", "Infernal Contract", "Infernal Contract",
                    "Infernal Contract", "Infernal Contract", "Infernal Contract", "Infernal Contract", "Infernal Contract"
                ],
                "library": [{lib}]
            }},
            {{ }}
        ],
        "start": {{ "turn": 2, "active": 0, "phase": "main1" }},
        "actions": []
    }}"#
    ))
    .unwrap();
    let mut g = scenario::run(&mut db, &sc).unwrap();

    let zemo = g.battlefield.iter().copied().find(|&id| g.obj(id).def.name == "Baron Helmut Zemo").unwrap();

    // 1) 攻击前不能起动炫威
    let pre_attack_can_activate = g
        .legal_actions(PlayerId(0))
        .into_iter()
        .any(|a| matches!(a, Action::Activate { source, .. } if source == zemo));
    assert!(!pre_attack_can_activate, "泽莫男爵攻击前不能起动炫威异能");

    // 推进到宣告攻击者并让泽莫男爵进攻
    loop {
        match g.pending() {
            Decision::DeclareAttackers { player, .. } if player == PlayerId(0) => {
                g.submit(PlayerId(0), Action::DeclareAttackers { attackers: vec![(zemo, Target::Player(PlayerId(1)))] }).unwrap();
                break;
            }
            Decision::GameOver { .. } => panic!("未到达宣告攻击者步骤"),
            _ => {
                let (p, a) = scenario::default_answer(&g).unwrap();
                g.submit(p, a).unwrap();
            }
        }
    }
    // 等到 P0 拿回优先权
    while !matches!(g.pending(), Decision::Priority { player } if player == PlayerId(0)) {
        let (p, a) = scenario::default_answer(&g).unwrap();
        g.submit(p, a).unwrap();
    }

    // 2) 攻击后可以起动炫威
    let act = g
        .legal_actions(PlayerId(0))
        .into_iter()
        .find(|a| matches!(a, Action::Activate { source, .. } if *source == zemo))
        .expect("泽莫男爵进攻过且坟场黑色符号够数，应该能起动炫威");
    g.submit(PlayerId(0), act).unwrap();

    let mut offered = 0usize;
    let mut offered_max = 0usize;
    let mut guard = 0;
    while !(g.stack.is_empty() && g.resolving.is_none()) {
        guard += 1;
        assert!(guard < 200, "结算超过 200 步，可能卡死");
        match g.pending() {
            Decision::PickCards { player, purpose: Purpose::CastCard, options, max, .. } => {
                offered = offered.max(options.len());
                offered_max = offered_max.max(max);
                let picks = options.into_iter().take(max).collect();
                g.submit(player, Action::PickCards { cards: picks }).unwrap();
            }
            Decision::PickOptions { player, purpose: Purpose::Optional, .. } => {
                g.submit(player, Action::yes(true)).unwrap();
            }
            Decision::GameOver { .. } => break,
            _ => {
                let (p, a) = scenario::default_answer(&g).unwrap();
                g.submit(p, a).unwrap();
            }
        }
    }

    assert!(offered >= 5, "放逐的牌至少 5 张应提供给玩家选择施放，实际 {offered}");
    assert_eq!(offered_max, 3, "至多选择 3 张复制品免费施放");
    assert_eq!(g.player(PlayerId(0)).hand.len(), 12, "施放 3 张地狱契约复制品共抓 12 张牌");
    assert_eq!(g.player(PlayerId(0)).life, 2, "施放 3 张地狱契约复制品：20→10→5→2");
    assert!(in_exile(&g, "Infernal Contract") >= 5, "原牌仍留在放逐区");

    // 3) 每回合限一次：即使坟场还有 5 张（15 黑色符号），本回合也不能再次起动
    let can_activate_twice = g
        .legal_actions(PlayerId(0))
        .into_iter()
        .any(|a| matches!(a, Action::Activate { source, .. } if source == zemo));
    assert!(!can_activate_twice, "炫威异能每回合只能起动一次");
}
