//! 其余的事件型触发模式：咒语或异能、放指示物（一批）、复制咒语、探险、竭力、增殖、搭乘、君主、密谋、
//! 累积维持、被消灭、搜牌库、相位、卸下、一批横置／磨牌／失去生命／衍生物、打斗、超量伤害……
//! 匹配在 crate::triggers::modes。

use serde::Serialize;

use crate::card::script::Params;
use crate::card::filter::valid::{Cmp, ValidExpr};
use crate::card::{CounterKind, TriggerMode, Unsupported};
use crate::card::trigger::params::TrxTrigger;

fn bad(s: impl Into<String>) -> Unsupported {
    Unsupported(s.into())
}

/// 咒语或异能筛选里的一项（`Instant.YouCtrl`、`Activated.Loyalty`、`SpellAbility.!ManaAbility`……）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SaAlt {
    pub spell: bool,
    pub ability: bool,
    /// 咒语那张牌／异能的来源要符合
    pub card: Option<ValidExpr>,
    pub loyalty: bool,
    pub from_treasure: bool,
    /// 异能的种类（竭力、夸耀、持久、有无横置符号……），每项都要符合
    pub ways: Vec<crate::card::cost::change::AbilityWay>,
    /// 起动者（`OppCtrl`／`YouCtrl`）
    pub activator: Option<ValidExpr>,
    /// 为起动它移去了至少这么多指示物（`CountersRemovedToPayGE2`）
    pub removed_ge: Option<i32>,
    /// 为起动它花了至少这么多法术力（`ManaSpent GE4`）
    pub spent_ge: Option<i32>,
    /// 来源由起动者操控（`ValidSAonCard$ Activated.YouCtrl`）
    pub own_source: bool,
}

impl SaAlt {
    pub fn new(spell: bool, ability: bool) -> SaAlt {
        SaAlt { spell, ability, card: None, loyalty: false, from_treasure: false, ways: vec![], activator: None, removed_ge: None, spent_ge: None, own_source: false }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum TrxMode {
    /// 施放咒语或起动异能
    SpellAbilityCast { sa: Vec<SaAlt>, activator: Option<ValidExpr>, single_target: bool, targets_valid: Option<ValidExpr>, has_x: bool },
    /// 一批放指示物：`by`：放的人；`object`：放在谁身上（永久物或牌手）；`object_to_by`：按放的人来判断的对象筛选
    CountersPut { by: Option<ValidExpr>, object: Option<ValidExpr>, object_to_by: Option<ValidExpr>, kind: Option<CounterKind> },
    SpellCopy { valid: Option<ValidExpr>, player: Option<ValidExpr> },
    /// 咒语或异能的复制品放上了堆叠；`single_target`：它恰好一个目标
    SpellAbilityCopy { single_target: bool },
    Explores { valid: Option<ValidExpr>, explored: Option<ValidExpr> },
    Exerted { valid: Option<ValidExpr> },
    Proliferate { player: Option<ValidExpr> },
    /// 横置去搭乘了（`crew`：搭乘的生物；`vehicle`：载具）
    Crewed { crew: Option<ValidExpr>, vehicle: Option<ValidExpr> },
    /// 载具被搭乘了；`first`：本回合第一次；`crew_count`：搭乘它的生物数
    BecomesCrewed { valid: Option<ValidExpr>, first: bool, crew_count: Option<usize> },
    /// 成为君主；`begin_turn`：本回合开始时的君主要符合
    BecomeMonarch { player: Option<ValidExpr>, begin_turn: Option<ValidExpr> },
    Connives { valid: Option<ValidExpr> },
    CumulativeUpkeep { valid: Option<ValidExpr>, paid: Option<bool> },
    Destroyed { valid: Option<ValidExpr>, causer: Option<ValidExpr> },
    /// 搜了牌库；`own`：搜的是自己的牌库
    SearchedLibrary { player: Option<ValidExpr>, own: bool },
    PhaseIn { valid: Option<ValidExpr> },
    /// 从永久物上卸下（装备、灵气）
    Unattached { attachment: Option<ValidExpr>, object: Option<ValidExpr> },
    /// 一批横置／重置
    TapAll { valid: Option<ValidExpr>, untap: bool, player: Option<ValidExpr> },
    /// 一位牌手一次磨了一张或数张
    MilledOnce { player: Option<ValidExpr>, valid: Option<ValidExpr> },
    /// 同时失去生命的一批：每位符合的牌手一次；`each`：失去的量
    LifeLostAll { player: Option<ValidExpr>, each: Option<(Cmp, i32)> },
    /// 一批衍生物；`only_first`：本回合这位牌手第一次产生衍生物
    TokenCreatedOnce { valid: Option<ValidExpr>, only_first: Option<ValidExpr> },
    /// 某条异能触发了（`modes`：触发模式名；`destination`：换区触发要去的区；`own`：那条异能是造成它的那张牌自己的）
    AbilityTriggered { modes: Vec<String>, source: Option<ValidExpr>, destination: Option<crate::state::Zone>, own: bool },
    AttackerBlockedOnce { valid: Option<ValidExpr> },
    AttackerUnblockedOnce { attacking: Option<ValidExpr>, defenders: Option<ValidExpr> },
    /// 同一个咒语或异能以一个或数个符合的为目标，只触发一次；`source`：那个咒语或异能的种类（card::slot）
    BecomesTargetOnce { target: Option<ValidExpr>, by: Option<ValidExpr>, source: Option<Vec<crate::card::slot::StackKind>> },
    /// 打斗；`once`：一次打斗只触发一次
    Fight { valid: Option<ValidExpr>, once: bool },
    /// 受到超量伤害；`all`：一批只触发一次
    ExcessDamage { target: Option<ValidExpr>, combat: Option<bool>, all: bool },
    CounterRemovedOnce { valid: Option<ValidExpr>, kind: Option<CounterKind> },
    /// 伤害被防止
    DamagePreventedOnce { target: Option<ValidExpr> },
    /// 某个关键字动作做完了（声名、征召、驭乘、谋划、赠礼、付生命、搜集证据、探索、显化恐惧）
    /// `other`：动作牵涉的另一个对象要符合（征召的 `ValidEnlisted$`：被征召的生物）
    Mechanic { what: Mechanic, card: Option<ValidExpr>, player: Option<ValidExpr>, first: bool, other: Option<ValidExpr> },
    /// 宣告完阻挡者
    BlockersDeclared,
    /// 磨了牌：`all`＝一批只触发一次，否则每张一次
    Milled { player: Option<ValidExpr>, valid: Option<ValidExpr>, all: bool },
    /// 章节的最后一章结算了
    LastChapterResolves { source: Option<ValidExpr> },
    /// 来源的一条法术力异能结算了（`AbilityResolves` 的 `SpellAbility.ManaAbility`）
    ManaAbilityResolves { source: Option<ValidExpr> },
    /// 游戏开始时（先锋化身）
    GameStarted,
    /// 模拟器支持的赛制里不会发生的事（参观景点、为参观景点掷骰、凭空变出牌），永不触发
    Absent,
    /// 不是法术力异能的异能让牌手加了法术力（`color`：要加的是来源选定的颜色）
    ManaFromAbility { source: Option<ValidExpr>, player: Option<ValidExpr>, chosen_color: bool },
    /// 一位牌手一次牺牲了一个或数个符合的永久物
    SacrificedOnce { valid: Option<ValidExpr>, player: Option<ValidExpr> },
    /// 一位牌手一次寻获了一张或数张牌（炼金，crate::digital）：那些牌是「触发它的牌」
    SeekAll { player: Option<ValidExpr> },
    /// 拥护了一个永久物（`card`：被拥护的，`by`：拥护它的）
    Championed { card: Option<ValidExpr>, by: Option<ValidExpr> },
    /// 相位离开；`self_only`：只看它自己；`all`：一批只触发一次，`other`：除它以外的
    PhaseOut { valid: Option<ValidExpr>, self_only: bool, all: bool, other: bool },
}

/// 关键字动作（事件 `Event::Mechanic` 带着它）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Mechanic {
    /// 成为已声名
    Renowned,
    /// 征召了（`card`：征召的那个进攻生物）
    Enlisted,
    /// 坐骑成为被驭乘
    Saddled,
    /// 横置去驭乘了（`card`：去驭乘的生物）
    SaddledBy,
    Plotted,
    GiftGiven,
    /// 付了生命（`amount`）
    LifePaid,
    EvidenceCollected,
    Discovered,
    DreadManifested,
    /// 进化了（进化异能结算）
    Evolved,
    /// 训练了
    Trained,
    /// 导师了（`card`：导师的那个生物）
    Mentored,
    /// 被吞噬（`card`：被牺牲的那个生物）
    Devoured,
    /// 付了回响
    EchoPaid,
    /// 调查了
    Investigated,
    /// 觅食了
    Foraged,
    /// 破了一桩案件（`card`：那张案件）
    CaseSolved,
    /// 面临抉择：为咒语或异能选了一个或数个模式
    Dilemma,
    /// 预示了一张牌（`card`：放逐区里预示的那张）
    Foretold,
    /// 适应了（`card`：放上了指示物的那个生物）
    Adapted,
    /// 水／土／火／气之弯（`amount`：0 水、1 土、2 火、3 气）
    Bent,
    /// 专精了（炼金；`card`：专精的那张牌）
    Specialized,
    /// 有生物为它驻站（702.184；`card`：飞船，被横置的生物见触发上下文的目标位）
    Stationed,
}

pub fn wants(name: &str) -> bool {
    matches!(
        name,
        "SpellAbilityCast"
            | "CounterPlayerAddedAll"
            | "CounterAddedAll"
            | "CounterTypeAddedAll"
            | "SpellCopy"
            | "SpellAbilityCopy"
            | "Explores"
            | "Exerted"
            | "Proliferate"
            | "Crewed"
            | "BecomesCrewed"
            | "BecomeMonarch"
            | "Connives"
            | "PayCumulativeUpkeep"
            | "Destroyed"
            | "SearchedLibrary"
            | "PhaseIn"
            | "Unattached"
            | "TapAll"
            | "UntapAll"
            | "MilledOnce"
            | "LifeLostAll"
            | "TokenCreatedOnce"
            | "AttackerBlockedOnce"
            | "AttackerUnblockedOnce"
            | "BecomesTargetOnce"
            | "Fight"
            | "FightOnce"
            | "ExcessDamage"
            | "ExcessDamageAll"
            | "CounterRemovedOnce"
            | "DamagePreventedOnce"
            | "BecomeRenowned"
            | "Enlisted"
            | "BecomesSaddled"
            | "Saddled"
            | "BecomesPlotted"
            | "GiveGift"
            | "PayLife"
            | "CollectEvidence"
            | "Discover"
            | "ManifestDread"
            | "BlockersDeclared"
            | "AbilityTriggered"
            | "PhaseOut"
            | "PhaseOutAll"
            | "Evolved"
            | "Specializes"
            | "Stationed"
            | "Trains"
            | "Mentored"
            | "Devoured"
            | "PayEcho"
            | "AbilityResolves"
            | "Milled"
            | "MilledAll"
            | "NewGame"
            | "ConjureAll"
            | "Investigated"
            | "Forage"
            | "FacesDilemma"
            | "CaseSolved"
            | "Championed"
            | "SacrificedOnce"
            | "SeekAll"
            | "ManaAdded"
            | "Foretell"
            | "Adapt"
            | "ElementalBend"
    )
}

fn by_who(s: &str) -> Result<ValidExpr, Unsupported> {
    ValidExpr::parse(match s {
        "SpellAbility.OppCtrl" | "Spell.OppCtrl" => "Opponent",
        "SpellAbility.YouCtrl" | "Spell.YouCtrl" => "You",
        x => x,
    })
}

fn combat(p: &mut Params) -> Result<Option<bool>, Unsupported> {
    Ok(match p.take("CombatDamage").as_deref() {
        None => None,
        Some("True") => Some(true),
        Some("False") => Some(false),
        Some(x) => return Err(bad(format!("CombatDamage {x}"))),
    })
}

/// `Instant.YouCtrl,Activated.!ManaAbility,SpellAbility.ManaFromTreasure`……
fn sa_alts(v: &str) -> Result<Vec<SaAlt>, Unsupported> {
    let mut out = Vec::new();
    for alt in v.split(',') {
        let alt = alt.trim();
        let (head, rest) = alt.split_once('.').unwrap_or((alt, ""));
        let mut a = SaAlt::new(false, false);
        let mut props: Vec<&str> = Vec::new();
        // 只对异能有意义的属性（咒语那一项写了就不认）
        let mut ability_only = false;
        for p in rest.split('+').filter(|p| !p.is_empty()) {
            match p {
                "!ManaAbility" => {}
                "Loyalty" => a.loyalty = true,
                "ManaFromTreasure" => a.from_treasure = true,
                "OppCtrl" if head != "Spell" => a.activator = Some(ValidExpr::parse("Opponent")?),
                "YouCtrl" if head == "Activated" => a.activator = Some(ValidExpr::parse("You")?),
                p if p.starts_with("CountersRemovedToPayGE") => {
                    a.removed_ge = Some(p["CountersRemovedToPayGE".len()..].parse().map_err(|_| bad(format!("咒语或异能筛选 {p}")))?);
                    ability_only = true;
                }
                p if p.starts_with("ManaSpent GE") => {
                    a.spent_ge = Some(p["ManaSpent GE".len()..].parse().map_err(|_| bad(format!("咒语或异能筛选 {p}")))?);
                    ability_only = true;
                }
                p => match crate::card::cost::change::AbilityWay::from_prop(p) {
                    Some(w) if head != "Spell" && !matches!(w, crate::card::cost::change::AbilityWay::Loyalty) => {
                        a.ways.push(w);
                        ability_only = true;
                    }
                    _ => props.push(p),
                },
            }
        }
        let card_text = |base: &str, props: &[&str]| if props.is_empty() { base.to_string() } else { format!("{base}.{}", props.join("+")) };
        match head {
            "Spell" => {
                a.spell = true;
                // 「永久物咒语」：不是瞬间、法术的
                let props: Vec<&str> = props.iter().map(|p| if *p == "Permanent" { "nonInstant+nonSorcery" } else { p }).collect();
                if !props.is_empty() {
                    a.card = Some(ValidExpr::parse(&card_text("Card", &props))?);
                }
            }
            "Activated" => {
                a.ability = true;
                if !props.is_empty() {
                    a.card = Some(ValidExpr::parse(&card_text("Card", &props))?);
                }
            }
            "SpellAbility" => {
                a.spell = !ability_only;
                a.ability = true;
                if !props.is_empty() {
                    a.card = Some(ValidExpr::parse(&card_text("Card", &props))?);
                }
            }
            t @ ("Instant" | "Sorcery" | "Creature" | "Artifact" | "Enchantment" | "Planeswalker") => {
                a.spell = true;
                a.card = Some(ValidExpr::parse(&card_text(t, &props))?);
            }
            x => return Err(bad(format!("咒语或异能筛选 {x}"))),
        }
        out.push(a);
    }
    Ok(out)
}

/// `Mode$ AbilityCast` 带异能种类筛选（`Activated.Exhaust`、`Activated.Loyalty+OppCtrl`……）：
/// 并进「施放咒语或起动异能」，每一项都只认起动式异能。
pub fn compile_ability_cast(p: &mut Params, sa: &str) -> Result<TriggerMode, Unsupported> {
    let mut alts = sa_alts(sa)?;
    let card = p.take("ValidCard").map(|v| ValidExpr::parse(&v)).transpose()?;
    let own_source = match p.take("ValidSAonCard").as_deref() {
        None => false,
        Some("Activated.YouCtrl") => true,
        Some(x) => return Err(bad(format!("ValidSAonCard {x}"))),
    };
    for a in &mut alts {
        if !a.ability {
            return Err(bad(format!("AbilityCast 的 ValidSA {sa}")));
        }
        a.spell = false;
        a.own_source = own_source;
        match (&a.card, &card) {
            (_, None) => {}
            (None, Some(c)) => a.card = Some(c.clone()),
            (Some(_), Some(_)) => return Err(bad(format!("AbilityCast 的 ValidSA {sa} 又有 ValidCard"))),
        }
    }
    let valid = |p: &mut Params, key: &str| p.take(key).map(|v| ValidExpr::parse(&v)).transpose();
    let m = TrxMode::SpellAbilityCast {
        sa: alts,
        activator: valid(p, "ValidActivatingPlayer")?,
        single_target: p.flag("IsSingleTarget"),
        targets_valid: valid(p, "TargetsValid")?,
        has_x: p.flag("HasXManaCost"),
    };
    Ok(TriggerMode::Trx(Box::new(TrxTrigger::More(Box::new(m)))))
}

pub fn compile(name: &str, p: &mut Params) -> Result<TriggerMode, Unsupported> {
    let valid = |p: &mut Params, key: &str| p.take(key).map(|v| ValidExpr::parse(&v)).transpose();
    let m = match name {
        "SpellAbilityCast" => {
            if matches!(p.peek("ValidCard"), Some("Card")) {
                p.take("ValidCard");
            }
            let sa = sa_alts(&p.take("ValidSA").unwrap_or_else(|| "SpellAbility".into()))?;
            TrxMode::SpellAbilityCast {
                sa,
                activator: valid(p, "ValidActivatingPlayer")?,
                single_target: p.flag("IsSingleTarget"),
                targets_valid: valid(p, "TargetsValid")?,
                has_x: p.flag("HasXManaCost"),
            }
        }
        "CounterPlayerAddedAll" | "CounterAddedAll" | "CounterTypeAddedAll" => {
            let object = match (p.take("ValidObject"), p.take("Valid")) {
                (Some(v), None) | (None, Some(v)) => Some(ValidExpr::parse(&v)?),
                (None, None) => None,
                _ => return Err(bad("放指示物的对象写了两遍")),
            };
            TrxMode::CountersPut {
                by: p.take("ValidSource").map(|s| by_who(&s)).transpose()?,
                object,
                object_to_by: valid(p, "ValidObjectToSource")?,
                kind: p.take("CounterType").map(|k| CounterKind::parse(&k)),
            }
        }
        "SpellCopy" => TrxMode::SpellCopy { valid: valid(p, "ValidCard")?, player: valid(p, "ValidActivatingPlayer")? },
        "SpellAbilityCopy" => TrxMode::SpellAbilityCopy { single_target: p.flag("IsSingleTarget") },
        "Explores" => TrxMode::Explores { valid: valid(p, "ValidCard")?, explored: valid(p, "ValidExplored")? },
        "Exerted" => TrxMode::Exerted { valid: valid(p, "ValidCard")? },
        "Proliferate" => TrxMode::Proliferate { player: valid(p, "ValidPlayer")? },
        "Crewed" => TrxMode::Crewed { crew: valid(p, "ValidCrew")?, vehicle: valid(p, "ValidVehicle")? },
        "BecomesCrewed" => TrxMode::BecomesCrewed {
            valid: valid(p, "ValidCard")?,
            first: p.flag("FirstTimeCrewed"),
            crew_count: p.take("ValidCrewAmount").map(|n| n.parse().map_err(|_| bad(format!("ValidCrewAmount {n}")))).transpose()?,
        },
        "BecomeMonarch" => TrxMode::BecomeMonarch { player: valid(p, "ValidPlayer")?, begin_turn: valid(p, "BeginTurn")? },
        "Connives" => TrxMode::Connives { valid: valid(p, "ValidCard")? },
        "PayCumulativeUpkeep" => {
            let paid = match p.take("Paid").as_deref() {
                None => None,
                Some("True") => Some(true),
                Some("False") => Some(false),
                Some(x) => return Err(bad(format!("Paid {x}"))),
            };
            TrxMode::CumulativeUpkeep { valid: valid(p, "ValidCard")?, paid }
        }
        "Destroyed" => TrxMode::Destroyed { valid: valid(p, "ValidCard")?, causer: valid(p, "ValidCauser")? },
        "SearchedLibrary" => TrxMode::SearchedLibrary { player: valid(p, "ValidPlayer")?, own: p.flag("SearchOwnLibrary") },
        "PhaseIn" => TrxMode::PhaseIn { valid: valid(p, "ValidCard")? },
        "Unattached" => TrxMode::Unattached { attachment: valid(p, "ValidAttachment")?, object: valid(p, "ValidObject")? },
        "TapAll" | "UntapAll" => TrxMode::TapAll { valid: valid(p, "ValidCards")?, untap: name == "UntapAll", player: valid(p, "ValidPlayer")? },
        "MilledOnce" => TrxMode::MilledOnce { player: valid(p, "ValidPlayer")?, valid: valid(p, "ValidCard")? },
        "LifeLostAll" => TrxMode::LifeLostAll {
            player: valid(p, "ValidPlayer")?,
            each: p.take("ValidAmountEach").map(|c| Cmp::parse_with_number(&c).ok_or_else(|| bad(format!("ValidAmountEach {c}")))).transpose()?,
        },
        "TokenCreatedOnce" => TrxMode::TokenCreatedOnce { valid: valid(p, "ValidToken")?, only_first: valid(p, "OnlyFirst")? },
        "AbilityTriggered" => {
            // 「萨加的最后一章触发时」：章节异能是规则带出的放指示物触发，按「LastChapter」记（crate::faces）
            let last_chapter = match p.take("ValidSpellAbility").as_deref() {
                None => false,
                Some("Triggered.LastChapter") if p.peek("ValidMode") == Some("CounterAdded") => {
                    p.take("ValidMode");
                    true
                }
                Some(x) => return Err(bad(format!("触发 AbilityTriggered 的 ValidSpellAbility {x}"))),
            };
            let modes = if last_chapter { vec!["LastChapter".to_string()] } else { p.take("ValidMode").map(|m| m.split(',').map(|x| x.trim().to_string()).collect()).unwrap_or_default() };
            let destination = match p.take("ValidDestination").as_deref() {
                None => None,
                Some("Battlefield") => Some(crate::state::Zone::Battlefield),
                Some(x) => return Err(bad(format!("ValidDestination {x}"))),
            };
            TrxMode::AbilityTriggered { modes, source: valid(p, "ValidSource")?, destination, own: p.flag("TriggeredOwnAbility") }
        }
        "AttackerBlockedOnce" => TrxMode::AttackerBlockedOnce { valid: valid(p, "ValidCard")? },
        "AttackerUnblockedOnce" => TrxMode::AttackerUnblockedOnce { attacking: valid(p, "ValidAttackingPlayer")?, defenders: valid(p, "ValidDefenders")? },
        "BecomesTargetOnce" => {
            let (by, source) = match p.take("ValidSource").as_deref() {
                None | Some("SpellAbility") | Some("Card") => (None, None),
                Some("SpellAbility.OppCtrl") => (Some(ValidExpr::parse("Opponent")?), None),
                Some("SpellAbility.YouCtrl") => (Some(ValidExpr::parse("You")?), None),
                // 其余按堆叠上的种类判（起动式异能、后援异能……）
                Some(x) => (None, Some(crate::card::slot::parse_stack_kinds(x).map_err(|_| bad(format!("成为目标的来源 {x}")))?)),
            };
            TrxMode::BecomesTargetOnce { target: valid(p, "ValidTarget")?, by, source }
        }
        "Fight" | "FightOnce" => TrxMode::Fight { valid: valid(p, "ValidCard")?, once: name == "FightOnce" },
        "ExcessDamage" | "ExcessDamageAll" => TrxMode::ExcessDamage { target: valid(p, "ValidTarget")?, combat: combat(p)?, all: name == "ExcessDamageAll" },
        "CounterRemovedOnce" => TrxMode::CounterRemovedOnce { valid: valid(p, "ValidCard")?, kind: p.take("CounterType").map(|k| CounterKind::parse(&k)) },
        "DamagePreventedOnce" => TrxMode::DamagePreventedOnce { target: valid(p, "ValidTarget")? },
        "BlockersDeclared" => TrxMode::BlockersDeclared,
        "NewGame" => TrxMode::GameStarted,
        // 凭空变出牌（conjure）批量触发：暂不触发
        "ConjureAll" => {
            for k in ["ValidCard", "ValidPlayer"] {
                p.take(k);
            }
            TrxMode::Absent
        }
        "Milled" | "MilledAll" => TrxMode::Milled { player: valid(p, "ValidPlayer")?, valid: valid(p, "ValidCard")?, all: name == "MilledAll" },
        "AbilityResolves" => match p.take("ValidSpellAbility").as_deref() {
            Some("Triggered.LastChapter" | "Ability.LastChapter") => TrxMode::LastChapterResolves { source: valid(p, "ValidSource")? },
            Some("SpellAbility.ManaAbility") => TrxMode::ManaAbilityResolves { source: valid(p, "ValidSource")? },
            x => return Err(bad(format!("触发 AbilityResolves 的 ValidSpellAbility {x:?}"))),
        },
        // `phasedOutSelf`／`phasedOutOther`：相位离开的是它自己／别的
        "PhaseOut" | "PhaseOutAll" => {
            let key = if name == "PhaseOut" { "ValidCard" } else { "ValidCards" };
            let v = p.take(key).unwrap_or_else(|| "Card".into());
            let (rest, self_only, other) = if let Some(r) = v.strip_suffix(".phasedOutSelf") {
                (r.to_string(), true, false)
            } else if let Some(r) = v.strip_suffix(".phasedOutOther") {
                (r.to_string(), false, true)
            } else {
                (v.clone(), false, false)
            };
            // 相位离开时它还没离开战场：按「永久物」筛
            let rest = if rest == "Permanent" { "Card".to_string() } else { rest };
            TrxMode::PhaseOut { valid: Some(ValidExpr::parse(&rest)?), self_only, all: name == "PhaseOutAll", other }
        }
        "BecomeRenowned" | "Enlisted" | "BecomesPlotted" => {
            let what = match name {
                "BecomeRenowned" => Mechanic::Renowned,
                "Enlisted" => Mechanic::Enlisted,
                _ => Mechanic::Plotted,
            };
            let other = if what == Mechanic::Enlisted { valid(p, "ValidEnlisted")? } else { None };
            TrxMode::Mechanic { what, card: valid(p, "ValidCard")?, player: None, first: false, other }
        }
        "BecomesSaddled" => TrxMode::Mechanic { what: Mechanic::Saddled, card: valid(p, "ValidSaddled")?, player: None, first: p.flag("FirstTimeSaddled"), other: None },
        "Saddled" => TrxMode::Mechanic { what: Mechanic::SaddledBy, card: valid(p, "ValidCrew")?, player: None, first: false, other: None },
        "Adapt" => TrxMode::Mechanic { what: Mechanic::Adapted, card: valid(p, "ValidCard")?, player: None, first: false, other: None },
        "Evolved" => TrxMode::Mechanic { what: Mechanic::Evolved, card: valid(p, "ValidCard")?, player: None, first: false, other: None },
        "Stationed" => TrxMode::Mechanic { what: Mechanic::Stationed, card: valid(p, "ValidCard")?, player: None, first: false, other: valid(p, "ValidCrew")? },
        "Specializes" => TrxMode::Mechanic { what: Mechanic::Specialized, card: valid(p, "ValidCard")?, player: None, first: false, other: None },
        "Trains" => TrxMode::Mechanic { what: Mechanic::Trained, card: valid(p, "ValidCard")?, player: None, first: false, other: None },
        "Mentored" => TrxMode::Mechanic { what: Mechanic::Mentored, card: valid(p, "ValidSource")?, player: None, first: false, other: None },
        "Devoured" => TrxMode::Mechanic { what: Mechanic::Devoured, card: valid(p, "ValidDevoured")?, player: None, first: false, other: None },
        "PayEcho" => {
            if p.take("Paid").as_deref() != Some("True") {
                return Err(bad("触发 PayEcho 只认付了的"));
            }
            TrxMode::Mechanic { what: Mechanic::EchoPaid, card: valid(p, "ValidCard")?, player: None, first: false, other: None }
        }
        "Investigated" | "Forage" | "FacesDilemma" | "Foretell" | "ElementalBend" => {
            let what = match name {
                "ElementalBend" => Mechanic::Bent,
                "Investigated" => Mechanic::Investigated,
                "Forage" => Mechanic::Foraged,
                "Foretell" => Mechanic::Foretold,
                _ => Mechanic::Dilemma,
            };
            TrxMode::Mechanic { what, card: None, player: valid(p, "ValidPlayer")?, first: false, other: None }
        }
        "CaseSolved" => TrxMode::Mechanic { what: Mechanic::CaseSolved, card: valid(p, "ValidCard")?, player: valid(p, "ValidPlayer")? , first: false, other: None },
        "ManaAdded" if p.peek("ValidSA") == Some("SpellAbility.!ManaAbility") => {
            p.take("ValidSA");
            let chosen_color = match p.take("Produced").as_deref() {
                None => false,
                Some("ChosenColor") => true,
                Some(x) => return Err(bad(format!("ManaAdded 的 Produced {x}"))),
            };
            TrxMode::ManaFromAbility { source: valid(p, "ValidSource")?, player: valid(p, "Player")?, chosen_color }
        }
        "SacrificedOnce" => TrxMode::SacrificedOnce { valid: valid(p, "ValidCard")?, player: valid(p, "ValidPlayer")? },
        "SeekAll" => TrxMode::SeekAll { player: valid(p, "ValidPlayer")? },
        "Championed" => TrxMode::Championed { card: valid(p, "ValidCard")?, by: valid(p, "ValidSource")? },
        "GiveGift" | "PayLife" | "CollectEvidence" | "Discover" | "ManifestDread" => {
            let what = match name {
                "GiveGift" => Mechanic::GiftGiven,
                "PayLife" => Mechanic::LifePaid,
                "CollectEvidence" => Mechanic::EvidenceCollected,
                "Discover" => Mechanic::Discovered,
                _ => Mechanic::DreadManifested,
            };
            TrxMode::Mechanic { what, card: None, player: valid(p, "ValidPlayer")?, first: false, other: None }
        }
        other => return Err(bad(format!("触发 {other}"))),
    };
    Ok(TriggerMode::Trx(Box::new(TrxTrigger::More(Box::new(m)))))
}
