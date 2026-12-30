//! 对象级效果：控制权（第 2 层）、复制（第 1 层）、直接施放，以及打斗、保护、防止伤害、群体变身、群体牺牲、
//! 去关键字、逼战、君主、额外回合与额外战斗。
//!
//! 编译在这里（[`compile`]），结算在 exec.rs，层与持续期限在 fx.rs，复制的细节在 copy.rs，
//! 结算中施放在 play.rs，改变咒语或异能的目标在 retarget.rs。
//! 额外阶段与额外步骤插在哪、怎么走在 extra_phase.rs。
//! 卡牌编译仍是全有或全无：只认领真的实现了语义的参数。

pub(crate) mod copy;
pub(crate) mod exec;
pub(crate) mod extra_phase;
pub(crate) mod play;
pub(crate) mod retarget;
pub(crate) mod state;



use std::collections::BTreeMap;

use serde::Serialize;

pub(crate) use crate::effects::objects::state::{ControlFx, ObjFx};
pub use crate::effects::objects::play::{Play, PlayFrom};

use crate::card::ability::{parse_defined, AnimateMod, Amount, Defined, Who};
use crate::card::script::Params;
use crate::card::filter::valid::ValidExpr;
use crate::card::{CardType, Keyword, Supertype, TypeLine, Unsupported};
use crate::mana::Color;
use crate::state::Zone;
pub use crate::card::duration::Duration;


/// 防止伤害的护盾防止了伤害之后接着做的事：`ability` 里「那个对象」（ShieldEffectTarget）是触发上下文的目标、
/// 「防止的量」（PreventedDamage）是触发上下文的数量；`on` 在立护盾时就定下来。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PreventThen {
    pub ability: crate::card::Ability,
    pub on: Who,
}

/// 额外回合开始时要做的：`delayed` 是登记「那个回合里……」延迟触发的异能（ExtraTurnDelayedTrigger），
/// `skip_untap`：跳过那个回合的重置步骤。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ExtraTurnSetup {
    pub delayed: Option<crate::card::Ability>,
    pub skip_untap: bool,
    /// 那个回合不能启动阴谋（All in Good Time，`NoSchemes$`）
    pub no_schemes: bool,
}

/// 控制权改变何时结束（`LoseControl$`）。任一发生就结束。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum LoseControl {
    EndOfTurn,
    EndOfYourNextTurn,
    /// 来源离开战场
    SourceLeaves,
    /// 你失去对来源的控制
    SourceControlLost,
    /// 来源重置
    SourceUntaps,
    /// 这次战斗结束
    EndOfCombat,
    /// 触发它的那个灵气不再结附在它上面（离场、卸下、结附到别处）
    AuraUnattached,
    /// 状态检查：[`ControlCheck`] 成立时结束
    Check,
}

/// 「只要……」一类的控制权期限：拿被控制的永久物算左边、来源算右边，比较成立就结束（`StaticCommandCheck`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ControlCheck {
    pub left: Amount,
    pub cmp: crate::card::filter::valid::Cmp,
    pub right: Amount,
}

/// 复制时的「除了……以外」（707.9）：改名、加类别、设定攻防、加关键字……这些都算进复制品的可复制值。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CopyMods {
    pub new_name: Option<String>,
    pub remove_card_types: bool,
    pub remove_subtypes: bool,
    pub add_types: Vec<CardType>,
    pub add_supertypes: Vec<Supertype>,
    pub add_subtypes: Vec<String>,
    /// 生物类别整个换掉
    pub set_creature_types: Option<Vec<String>>,
    pub non_legendary: bool,
    pub power: Option<i32>,
    pub toughness: Option<i32>,
    /// 攻防是变量（「等于它的力量」「那个生物力量的一半」）：结算时算出来填进 power／toughness
    pub power_of: Option<Amount>,
    pub toughness_of: Option<Amount>,
    pub add_keywords: Vec<Keyword>,
    /// 复制的对象没有同类关键字时才加的（`IfNew Vanishing:3`）
    pub add_keywords_if_new: Vec<Keyword>,
    pub set_colors: Option<Vec<Color>>,
    /// 复制品额外带的触发与静态能力（「除了它还有……」）
    pub add_triggers: Vec<crate::card::TriggerDef>,
    pub add_statics: Vec<crate::card::StaticAbility>,
    /// 「除了它还有『……』」的起动式与法术力异能（`AddAbilities$`）
    pub add_activated: Vec<crate::card::Activated>,
    pub add_mana: Vec<crate::card::ManaAbility>,
    /// 在原有颜色之外再加的颜色
    pub add_colors: Vec<Color>,
    pub remove_creature_types: bool,
    pub remove_keywords: Vec<Keyword>,
    /// 起始忠诚（`SetLoyalty$`）
    pub loyalty: Option<i32>,
    /// 「除了它没有这条异能」：去掉带着这个复制效果的触发（`DoesntHaveThisAbility$`）
    pub drop_this: bool,
    /// 没有法术力费用（`RemoveCost$`）
    pub remove_cost: bool,
}

/// 「成为复制品」的其余选项。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CloneOpts {
    /// 把被复制的那个记在来源名下（`RememberCloneOrigin$`，之后的子异能看它）
    pub remember_origin: bool,
    /// 名字不变（「除了名字以外」）
    pub keep_name: bool,
    /// 结算时从候选里选的可以不选
    pub choice_optional: bool,
    /// 选中的那个自己不变（「其余每个都成为它的复制品」）
    pub exclude_chosen: bool,
    /// 进场的是以涌现／防腐做出来的衍生物时另加的「除了……以外」（`Embalm$`）
    pub embalm: Option<CopyMods>,
    /// 效果给的关键字持续到何时（默认到回合结束）
    pub pump_until: Option<Duration>,
    /// 复制的是来源说出的那个牌名的牌（游戏外的牌，`CopyFromChosenName$`）
    pub from_chosen_name: bool,
    /// 成为复制品后不清掉它记住／烙印的牌（`ImprintRememberedNoCleanup$`，皮革出租车）
    pub keep_memory: bool,
}

/// 复制咒语时的其余写法。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CopySpellSpec {
    /// 「除了复制品是……」（红色、1/1、多一个类别、不是传奇）
    pub mods: CopyMods,
    /// 复制品的目标由效果定，不由复制者重选
    pub retarget: Option<Retarget>,
    /// 这条异能自己不能被复制（`CantCopy$`）
    pub uncopiable: bool,
    /// 不另造复制品：把效果记住的咒语那张牌照原来的选择放回堆叠（`UseOriginalHost$`，Ertai's Meddling）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub original_host: bool,
}

/// 复制品的目标怎么定（咒语只有一个目标时）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Retarget {
    /// 它能指定为目标、又符合条件的其余每一个各复制一份，各以其中一个为目标；
    /// `choose_one`：只从中选一个复制一份（707.10c）
    ForEach { valid: ValidExpr, choose_one: bool },
    /// 复制品以点名的为目标
    Defined(Who),
    /// 点名的每位牌手各一份：复制品的目标由控制者从「那位牌手，或他操控的符合的永久物」里选（Zevlor）
    PerPlayer(Who),
}

/// 复制品回合结束时怎么处理（`AtEOT$`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum AtEot {
    Exile,
    Sacrifice,
}

/// 保护从哪来。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum ProtectionFrom {
    Colors(Vec<Color>),
    /// 结算时从这几类里选一项（`Gains$ Choice`）；`by_controller`：由受保护永久物的操控者来选（`Choser$ Controller`）
    Choice { options: Vec<ProtOption>, by_controller: bool },
    /// 来源先前选定的颜色（`Gains$ ChosenColor`）
    Remembered,
    /// 点名对象的各个颜色（`TargetedCardColor`、`Defined TriggeredCard`）
    ColorsOf(Who),
    /// 某类牌（「保护，免于神器」）
    Quality(ValidExpr),
}

/// 「选一项获得保护」的一个选项。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum ProtOption {
    Color(Color),
    /// 来自某个牌类别（「来自神器」「来自你选的牌类别」）
    Type(CardType),
    /// 来自无色
    Colorless,
}

impl ProtOption {
    /// `Choices$` 的写法：`AnyColor`、`Artifact`、`colorless`、`CardType`（任一牌类别）。
    fn parse_list(list: &str) -> Result<Vec<ProtOption>, Unsupported> {
        let mut out = Vec::new();
        for w in list.split(',').map(str::trim) {
            match w {
                "AnyColor" => out.extend(Color::ALL.iter().map(|&c| ProtOption::Color(c))),
                "colorless" | "Colorless" => out.push(ProtOption::Colorless),
                "CardType" => out.extend(
                    [CardType::Artifact, CardType::Battle, CardType::Creature, CardType::Enchantment, CardType::Instant, CardType::Kindred, CardType::Land, CardType::Planeswalker, CardType::Sorcery]
                        .map(ProtOption::Type),
                ),
                t => match TypeLine::parse(t).types.as_slice() {
                    [ty] => out.push(ProtOption::Type(*ty)),
                    _ => return Err(bad(format!("保护的选项 {t}"))),
                },
            }
        }
        Ok(out)
    }

    pub(crate) fn opt(self) -> crate::decision::Opt {
        use crate::decision::Opt;
        match self {
            ProtOption::Color(c) => Opt::Color(c),
            ProtOption::Type(t) => Opt::CardType(t),
            ProtOption::Colorless => Opt::Keyword("Protection from colorless".into()),
        }
    }

    pub(crate) fn keyword(self) -> Keyword {
        match self {
            ProtOption::Color(c) => Keyword::Protection(c),
            ProtOption::Type(t) => Keyword::ProtectionFrom(ValidExpr::parse(&format!("Card.{t:?}")).expect("牌类别的筛选"), None),
            ProtOption::Colorless => Keyword::ProtectionFrom(ValidExpr::parse("Card.Colorless").expect("固定写法"), None),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum ObjEffect {
    /// 获得控制权（第 2 层）
    GainControl { who: Who, all: Option<ValidExpr>, new_controller: Option<Who>, lose: Vec<LoseControl>, untap: bool, keywords: Vec<Keyword>, check: Option<Box<ControlCheck>> },
    /// 交换两个永久物的控制权
    /// `remember`：换成了就记住两者（RememberExchanged$）
    ExchangeControl { first: Option<Who>, second: Who, remember: bool },
    /// 产生永久物的衍生物复制品
    CopyPermanent {
        who: Option<Who>,
        /// 结算时从战场上符合条件的里选一个复制（`Choices$`；`Populate$` 是「你操控的生物衍生物」）
        choose: Option<ValidExpr>,
        num: Amount,
        mods: CopyMods,
        controller: Option<Who>,
        tapped: bool,
        /// 复制品进场时就在攻击（`TokenAttacking$ True`／`RememberedPlayer` 等点名攻击谁）
        attacking: Option<crate::card::effects::variants::AttackAs>,
        at_eot: Option<AtEot>,
        /// 复制品获得的关键字与持续到何时
        pump_keywords: Vec<Keyword>,
        pump_until: Duration,
        /// 复制品另外带着进场的指示物（`WithCountersType$`／`WithCountersAmount$`）
        counters: Option<(crate::card::CounterKind, Amount)>,
        /// 复制品记下这些对象（`TokenRemembered$`，复制品自己的异能里「记住的」指它们）
        token_remembers: Option<Who>,
        /// 回合结束处理只在这个数（到时按来源算）大于 0 时做（`AtEOTCondition$`）
        at_eot_if: Option<Amount>,
        /// 由谁从候选里选（默认你）
        chooser: Option<Who>,
        /// 从候选里选任意多个名字各不相同的，各复制一份
        distinct_names: bool,
        /// 复制各牌手自己选定的牌（`Defined$ ChosenMap`，见 [`ObjEffect::ChooseMap`] 和 ChooseCard 的 `ChosenMap$`），每位牌手操控自己的那份；
        /// `Some(i)`：只复制他选的第 i 张（`ChosenMapIndex$`），`Some(None)`：他选的每一张
        #[serde(skip_serializing_if = "Option::is_none")]
        by_map: Option<Option<usize>>,
    },
    /// 成为……的复制品
    Clone {
        /// 复制谁：点名／目标
        copy_of: Option<Who>,
        /// 或者结算时从某区符合条件的里选
        choose: Option<(ValidExpr, Zone)>,
        /// 谁变成复制品（默认自己）
        target: Who,
        mods: CopyMods,
        duration: Duration,
        /// 这是「以……的复制品进场」的替代：复制谁在进场前就问过了
        on_entry: bool,
        /// 进场时可以不复制
        entry_optional: bool,
        tapped: bool,
        pump_keywords: Vec<Keyword>,
        /// 「除了它还有这条异能」
        gain_this: bool,
        opts: CloneOpts,
    },
    /// 复制堆叠上的咒语，可以选新目标
    CopySpell { who: Who, amount: Amount, new_targets: bool, controller: Option<Who>, spec: Box<CopySpellSpec> },
    /// `winner`：打完把赢家记在来源上（对方受到致命伤害、自己没有；`RememberWinner$`）
    Fight { first: Option<Who>, second: Option<Who>, winner: bool },
    /// 获得保护：点名的（`who`）或群体的（`all`）永久物，以及符合 `players` 的牌手
    Protection { who: Who, all: Option<ValidExpr>, players: Option<ValidExpr>, from: ProtectionFrom, duration: Duration },
    /// 防止接下来的 N 点伤害（护盾，本回合）。`divided`：总数由你分给几个目标（601.2d）；`combat`：只防战斗伤害；
    /// `then`：护盾防止了伤害就接着做的事（PreventionSubAbility）
    PreventDamage { who: Who, amount: Amount, divided: bool, combat: bool, then: Option<Box<PreventThen>>, random_among: Option<Box<crate::card::effects::variants::DamageChoose>> },
    AnimateAll { valid: ValidExpr, mods: Vec<AnimateMod>, duration: Duration },
    SacrificeAll { valid: Option<ValidExpr>, who: Option<Who>, controller: Option<Who> },
    /// 失去关键字；`landwalk`：失去它此刻有的全部地行（`AllSuffixKeywords$ walk`）
    Debuff { who: Who, keywords: Vec<Keyword>, landwalk: bool, duration: Duration },
    /// 逼战（701.38）；`stop`：「不再被逼战」
    Goad { who: Who, duration: Duration, stop: bool },
    BecomeMonarch { who: Who },
    /// 额外回合；`setup`：那个回合里要做的（登记延迟触发、跳过重置步骤）
    AddTurn { who: Who, num: Amount, setup: Option<Box<ExtraTurnSetup>> },
    /// 额外阶段或额外步骤（500.8）
    AddPhase(Box<extra_phase::AddPhaseSpec>),
    /// 给堆叠上的咒语选新目标（怎么改见 retarget.rs）
    ChangeTargets { who: Who, spec: Box<retarget::TargetChange> },
    /// 结算中施放
    Play(Play),
    /// 把点名／目标的牌在你的操控下放进战场（ChangeZone 的 `GainControl$ True`）
    MoveUnderYourControl { who: Who, tapped: bool },
    /// 召现（`MakeCard | Conjure$ True | Name$ …`）：凭空造出写死牌名的牌放进某区，归 `owner`。
    /// 牌名到结算时才问卡牌库（不随来源预读：几张牌互相召现会绕成圈）。
    /// 进牌库没写位置时洗牌（照 Forge）；`pos`：从顶数第几张（0 是顶，`LibraryPosition$ Count$Random.0.6` 每张各掷一次）。
    /// `owner` 点到几位牌手就各造一份；`token_card`：造出来的是衍生物牌（`TokenCard$ True`，见 [`crate::state::Obj::token_card`]）
    /// `dup_of`：召点名那些牌的复制品（`DefinedName$`，每张各一份，照实体牌、不带永久改动；衍生物没有实体牌，跳过），这时 `names` 是空的
    /// `attach`：进战场结附在每个符合的永久物上，各造一张（`AttachedTo$`）；`counters`：造出来带这些指示物（`WithCounter$`）；`face_down`：面朝下放逐、只有拥有者能看（`FaceDown$`）
    MakeCard { names: MakeNames, dup_of: Option<Who>, amount: Amount, zone: Zone, owner: Who, pos: Option<Amount>, tapped: bool, remember: bool, imprint: bool, token_card: bool, counters: Option<(crate::card::CounterKind, Amount)>, face_down: bool, attach: Option<ValidExpr> },
    /// 每位点到的牌手从（他右手边那位的）牌库里随机挑 `amount` 张，各记在来源上（`ChooseCard | ChosenMap$ True`，Juggle the Performance）
    ChooseMap { who: Who, amount: Amount, right: bool },
    /// 符合的永久物各放指示物，个数是它的操控者自己选定的第 `index` 张牌的力量（没选到就不放）
    /// （`PutCounterAll | AmountByChosenMap$ Count$CardPower INDEX n`，Human-Time Lord Meta-Crisis）
    CountersByMap { kind: crate::card::CounterKind, valid: ValidExpr, index: usize },
    /// 成为你的指挥官，指挥官税从 0 起；`replace`：你原来的指挥官不再是指挥官（`MakeCommander`）
    MakeCommander { who: Who, replace: bool },
}

/// 召现召哪些牌名。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum MakeNames {
    /// 写死的牌名（`Name$`；`Names$` 列几张就全召）
    Fixed(Vec<String>),
    /// 来源记下的说出的牌名（`Name$ ChosenName`）
    Chosen,
    /// 每位牌手召他自己选定的那些牌的复制品（`DefinedName$ ChosenMap`，见 [`ObjEffect::ChooseMap`]）
    ChosenMap,
    /// 从牌表里挑（`Spellbook$`／`Choices$`）或随机（`AtRandom$`）召 `count` 张，不重复。
    /// `offer`：每次随机亮出几个供挑（轮抓 `Draft` 是 3），0＝整张牌表都列；`filter`：只认符合的（`Filter$`）
    Pick { pool: Vec<String>, offer: usize, count: Amount, random: bool, filter: Option<ValidExpr> },
    /// 全卡池里随机一张符合条件的（`RandomCard$`）；`offer` 大于 0 时随机亮出这么多张，从中挑一张（`Offer$`，开一包补充包）
    Random { valid: ValidExpr, offer: usize },
}

const APIS: &[&str] = &[
    "GainControl",
    "ExchangeControl",
    "CopyPermanent",
    "Clone",
    "CopySpellAbility",
    "Fight",
    "Protection",
    "ProtectionAll",
    "PreventDamage",
    "AnimateAll",
    "SacrificeAll",
    "Debuff",
    "Goad",
    "BecomeMonarch",
    "AddTurn",
    "AddPhase",
    "Play",
    "MakeCard",
    "Draft",
    "ChangeTargets",
    "MakeCommander",
];

pub fn handles(api: &str) -> bool {
    APIS.contains(&api)
}

fn bad(s: impl Into<String>) -> Unsupported {
    Unsupported(s.into())
}

/// 作用对象：自己的目标位，或 `Defined$`，或默认值。
fn who(p: &mut Params, own_slot: Option<usize>, last_slot: Option<usize>, default: Option<Defined>, api: &str) -> Result<Who, Unsupported> {
    if let Some(i) = own_slot {
        // 有自己的目标位时 Defined$ Targeted 只是重复说明
        if matches!(p.peek("Defined"), Some("Targeted" | "TargetedCard")) {
            p.take("Defined");
        }
        return Ok(Who::Slot(i));
    }
    match p.take("Defined") {
        Some(d) => defined(&d, last_slot),
        None => default.map(Who::Defined).ok_or_else(|| bad(format!("{api} 没有作用对象"))),
    }
}

/// 在通用点名之外，认这一块常见的写法。
fn defined(d: &str, last_slot: Option<usize>) -> Result<Who, Unsupported> {
    match d.trim() {
        // 触发它的那个咒语或异能：异能不是对象，取它在堆叠上的替身（resolve.rs Defined::TriggeredSpell；不是异能就是那张牌）
        "TriggeredSpellAbility" => Ok(Who::Defined(Defined::TriggeredSpell)),
        other => parse_defined(other, last_slot),
    }
}

fn opt_who(p: &mut Params, key: &str, last_slot: Option<usize>) -> Result<Option<Who>, Unsupported> {
    p.take(key).map(|d| defined(&d, last_slot)).transpose()
}

fn amount(p: &mut Params, key: &str, default: i32, svars: &BTreeMap<String, String>) -> Result<Amount, Unsupported> {
    match p.take(key) {
        Some(v) => Amount::parse(&v, svars),
        None => Ok(Amount::Fixed(default)),
    }
}

fn keywords(list: &str) -> Result<Vec<Keyword>, Unsupported> {
    list.split('&').map(|k| Keyword::parse_granted(k.trim())).collect()
}


fn duration(p: &mut Params) -> Result<Duration, Unsupported> {
    Duration::parse_or(p.take("Duration").as_deref(), Duration::EndOfTurn)
}

fn color_word(w: &str) -> Result<Option<Color>, Unsupported> {
    Ok(Some(match w.trim().to_ascii_lowercase().as_str() {
        "white" => Color::W,
        "blue" => Color::U,
        "black" => Color::B,
        "red" => Color::R,
        "green" => Color::G,
        "colorless" => return Ok(None),
        o => return Err(bad(format!("颜色 {o}"))),
    }))
}

fn copy_mods(p: &mut Params, svars: &BTreeMap<String, String>) -> Result<CopyMods, Unsupported> {
    let mut m = CopyMods { new_name: p.take("NewName"), ..CopyMods::default() };
    m.remove_card_types = p.flag("RemoveCardTypes");
    m.remove_subtypes = p.flag("RemoveSubTypes");
    m.non_legendary = p.flag("NonLegendary");
    if let Some(list) = p.take("AddTypes") {
        for t in list.split('&').map(str::trim) {
            let tl = TypeLine::parse(t);
            match (tl.supertypes.as_slice(), tl.types.as_slice(), tl.subtypes.as_slice()) {
                ([], [ty], []) => m.add_types.push(*ty),
                ([s], [], []) => m.add_supertypes.push(*s),
                ([], [], [st]) => m.add_subtypes.push(crate::card::statics::layer_mods::known_subtype(st)?),
                _ => return Err(bad(format!("复制加类别 {t}"))),
            }
        }
    }
    if let Some(list) = p.take("SetCreatureTypes") {
        m.set_creature_types = Some(list.split(&['&', ' ', ','][..]).map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect());
    }
    let num = |p: &mut Params, key: &str| -> Result<Option<i32>, Unsupported> {
        p.take(key).map(|v| v.trim().parse().map_err(|_| bad(format!("{key} {v}")))).transpose()
    };
    // 写数字的直接定下；写变量的结算时再算
    for (key, fixed, var) in [("SetPower", &mut m.power, &mut m.power_of), ("SetToughness", &mut m.toughness, &mut m.toughness_of)] {
        if let Some(v) = p.take(key) {
            match v.trim().parse::<i32>() {
                Ok(n) => *fixed = Some(n),
                Err(_) => *var = Some(Amount::parse(&v, svars)?),
            }
        }
    }
    if let Some(list) = p.take("AddKeywords") {
        for k in list.split('&').map(str::trim) {
            // 同伴只影响组牌（指挥官），复制品上加不加对局里都一样
            if k == "Partner" {
                continue;
            }
            // 「如果它没有消逝，就有消逝 3」：复制的对象已有同类的就不加
            if let Some(rest) = k.strip_prefix("IfNew ") {
                m.add_keywords_if_new.push(Keyword::parse_granted(rest)?);
                continue;
            }
            m.add_keywords.push(Keyword::parse_granted(k)?);
        }
    }
    if let Some(c) = p.take("SetColor") {
        let cols = c.split(',').map(color_word).collect::<Result<Vec<_>, _>>()?;
        m.set_colors = Some(cols.into_iter().flatten().collect());
    }
    let named = |list: &str| -> Result<Vec<&String>, Unsupported> {
        list.split(',').map(|n| svars.get(n.trim()).ok_or_else(|| bad(format!("找不到 {}", n.trim())))).collect()
    };
    if let Some(list) = p.take("AddTriggers") {
        for body in named(&list)? {
            m.add_triggers.push(crate::card::TriggerDef::compile(body, svars)?);
        }
    }
    if let Some(list) = p.take("AddStaticAbilities") {
        for body in named(&list)? {
            m.add_statics.extend(crate::card::StaticAbility::compile(body, svars)?);
        }
    }
    if let Some(list) = p.take("AddAbilities") {
        for body in named(&list)? {
            match crate::card::activated::compile_ability_line(body, svars)? {
                crate::card::activated::AbilityLine::Activated(a) => m.add_activated.push(a),
                crate::card::activated::AbilityLine::Mana(a) => m.add_mana.push(a),
            }
        }
    }
    if let Some(c) = p.take("AddColors") {
        let cols = c.split(&[',', '&'][..]).map(color_word).collect::<Result<Vec<_>, _>>()?;
        m.add_colors = cols.into_iter().flatten().collect();
    }
    m.remove_creature_types = p.flag("RemoveCreatureTypes");
    if let Some(list) = p.take("RemoveKeywords") {
        // 去掉什么都行（结缘……），card/keyword/dynamic.rs
        m.remove_keywords = list.split('&').map(crate::card::keyword::dynamic::parse_removed).collect::<Result<Vec<_>, _>>()?;
    }
    m.loyalty = num(p, "SetLoyalty")?;
    m.drop_this = p.flag("DoesntHaveThisAbility");
    m.remove_cost = p.flag("RemoveCost");
    // 被赋予的能力引用的 SVar 就在这张牌里，编译时已经读过
    p.take("AddSVars");
    Ok(m)
}

fn pump_keywords(p: &mut Params) -> Result<(Vec<Keyword>, Duration), Unsupported> {
    let until = match p.take("PumpDuration").as_deref() {
        None | Some("EOT") => Duration::EndOfTurn,
        Some(d) => Duration::parse(d).map_err(|_| bad(format!("复制品关键字持续 {d}")))?,
    };
    Ok((p.take("PumpKeywords").map(|l| keywords(&l)).transpose()?.unwrap_or_default(), until))
}

fn lose_control(v: &str) -> Result<Vec<LoseControl>, Unsupported> {
    v.split(',')
        .map(|w| {
            Ok(match w.trim() {
                "EOT" => LoseControl::EndOfTurn,
                "UntilTheEndOfYourNextTurn" => LoseControl::EndOfYourNextTurn,
                "LeavesPlay" => LoseControl::SourceLeaves,
                "LoseControl" => LoseControl::SourceControlLost,
                "Untap" => LoseControl::SourceUntaps,
                "EndOfCombat" => LoseControl::EndOfCombat,
                "UntilSourceUnattached" => LoseControl::AuraUnattached,
                "StaticCommandCheck" => LoseControl::Check,
                o => return Err(bad(format!("LoseControl {o}"))),
            })
        })
        .collect()
}

/// 编译这一块的效果。`own_slot` 是这个节点自己的目标位，`last_slot` 是最近的目标位（Defined$ Targeted 指它）。
pub fn compile(api: &str, p: &mut Params, svars: &BTreeMap<String, String>, own_slot: Option<usize>, last_slot: Option<usize>) -> Result<ObjEffect, Unsupported> {
    Ok(match api {
        "GainControl" => {
            let all = p.take("AllValid").map(|v| ValidExpr::parse(&v)).transpose()?;
            // 「目标对手获得 CARDNAME 的控制权」：点名的是永久物，目标位是新操控者
            let defined_and_slot = own_slot.is_some() && p.peek("Defined").is_some_and(|d| !matches!(d, "Targeted" | "TargetedCard"));
            let (who, mut new_controller) = if defined_and_slot {
                (defined(&p.take("Defined").unwrap_or_default(), last_slot)?, own_slot.map(Who::Slot))
            } else if all.is_some() {
                (Who::Defined(Defined::You), None)
            } else {
                (who(p, own_slot, last_slot, None, api)?, None)
            };
            // 新操控者是「父异能的目标」时，指的是自己目标位之前的那个
            let parent_slot = match own_slot {
                // 没有更前面的目标位时就是自己这个（「目标对手获得……」的 TargetedPlayer）
                Some(i) => i.checked_sub(1).or(Some(i)),
                None => last_slot,
            };
            if let Some(nc) = opt_who(p, "NewController", parent_slot)? {
                new_controller = Some(nc);
            }
            let lose = p.take("LoseControl").map(|v| lose_control(&v)).transpose()?.unwrap_or_default();
            let check = if lose.contains(&LoseControl::Check) {
                let left = Amount::parse(&p.take("StaticCommandCheckSVar").ok_or_else(|| bad("StaticCommandCheck 缺 StaticCommandCheckSVar"))?, svars)?;
                let (cmp, right) = crate::card::count::turn_stats::parse_cmp(&p.take("StaticCommandSVarCompare").ok_or_else(|| bad("StaticCommandCheck 缺 StaticCommandSVarCompare"))?, svars)?;
                Some(Box::new(ControlCheck { left, cmp, right }))
            } else {
                None
            };
            let keywords = p.take("AddKWs").map(|l| keywords(&l)).transpose()?.unwrap_or_default();
            ObjEffect::GainControl { who, all, new_controller, lose, untap: p.flag("Untap"), keywords, check }
        }
        "ExchangeControl" => {
            let remember = p.flag("RememberExchanged");
            match own_slot {
                Some(i) => ObjEffect::ExchangeControl { first: opt_who(p, "Defined", last_slot.filter(|&l| l != i).or(i.checked_sub(1)))?, second: Who::Slot(i), remember },
                None => {
                    let first = who(p, None, last_slot, None, api)?;
                    ObjEffect::ExchangeControl { first: None, second: first, remember }
                }
            }
        }
        "CopyPermanent" => {
            let populate = p.flag("Populate");
            let choose = match (p.take("Choices"), populate) {
                (Some(v), false) => Some(ValidExpr::parse(&v)?),
                (None, true) => Some(ValidExpr::parse("Creature.token+YouCtrl")?),
                (None, false) => None,
                (Some(_), true) => return Err(bad("Populate 又带 Choices")),
            };
            p.take("ChoiceTitle");
            // 点名又给候选：从点名的里选一个（「复制其中一个」）
            let mut by_map = None;
            let who = match p.take("Defined") {
                // 各牌手自己选定的牌（ChooseCard 的 ChosenMap$）：每位牌手派出自己选的那份
                Some(d) if choose.is_none() && d.trim() == "ChosenMap" => {
                    let index = match p.take("ChosenMapIndex") {
                        Some(i) => Some(i.trim().parse::<usize>().map_err(|_| bad(format!("ChosenMapIndex {i}")))?),
                        None => None,
                    };
                    by_map = Some(index);
                    None
                }
                Some(d) if choose.is_some() && d.trim() == "TriggeredSpellAbilityTargets" => {
                    Some(Who::Defined(crate::card::filter::players_defined::parse_defined(&d, last_slot).unwrap_or_else(|| Err(bad("点名")))?))
                }
                Some(d) if choose.is_some() => Some(defined(&d, last_slot)?),
                Some(d) => {
                    p.map_insert("Defined", &d);
                    Some(who(p, own_slot, last_slot, None, api)?)
                }
                None if choose.is_some() => None,
                None => Some(who(p, own_slot, last_slot, None, api)?),
            };
            let at_eot = match p.take("AtEOT").as_deref() {
                None => None,
                Some("Exile") => Some(AtEot::Exile),
                Some("Sacrifice") => Some(AtEot::Sacrifice),
                Some(a) => return Err(bad(format!("AtEOT {a}"))),
            };
            let pk = pump_keywords(p)?;
            let counters = match p.take("WithCountersType") {
                Some(t) => Some((crate::card::CounterKind::parse(&t), amount(p, "WithCountersAmount", 1, svars)?)),
                None => None,
            };
            let token_remembers = opt_who(p, "TokenRemembered", last_slot)?;
            let at_eot_if = match p.take("AtEOTCondition") {
                Some(v) if at_eot.is_some() => Some(Amount::parse(&v, svars)?),
                Some(_) => return Err(bad("AtEOTCondition 但没有 AtEOT")),
                None => None,
            };
            p.take("AtEOTDesc");
            let chooser = if choose.is_some() { opt_who(p, "Chooser", last_slot)? } else { None };
            let distinct_names = choose.is_some() && p.flag("WithDifferentNames");
            ObjEffect::CopyPermanent {
                who,
                choose,
                num: amount(p, "NumCopies", 1, svars)?,
                // 归「父异能的目标」的：是自己目标位之前的那个（Echocasting Symposium「目标牌手派出由你操控的目标生物的复制品」）
                controller: {
                    let parent = match (p.peek("Controller"), own_slot) {
                        (Some("ParentTarget"), Some(i)) => i.checked_sub(1).or(Some(i)),
                        _ => last_slot,
                    };
                    opt_who(p, "Controller", parent)?
                },
                tapped: p.flag("TokenTapped"),
                attacking: p.take("TokenAttacking").filter(|v| !v.trim().eq_ignore_ascii_case("false")).map(|v| crate::card::effects::variants::attack_as(&v, last_slot)).transpose()?,
                at_eot,
                pump_keywords: pk.0,
                pump_until: pk.1,
                counters,
                token_remembers,
                at_eot_if,
                chooser,
                distinct_names,
                mods: copy_mods(p, svars)?,
                by_map,
            }
        }
        "Clone" => {
            let mut opts = CloneOpts {
                remember_origin: p.flag("RememberCloneOrigin"),
                keep_name: p.flag("KeepName"),
                keep_memory: p.flag("ImprintRememberedNoCleanup"),
                ..CloneOpts::default()
            };
            // 只是 AI 提示
            p.take("AiChoiceLogic");
            // 从战场上复制（点名的就在战场上）
            match p.take("CloneZone").as_deref() {
                None | Some("Battlefield") => {}
                Some(z) => return Err(bad(format!("复制来源区 {z}"))),
            }
            let choose = match p.take("Choices") {
                Some(v) => {
                    let zone = match p.take("ChoiceZone").as_deref() {
                        None | Some("Battlefield") => Zone::Battlefield,
                        Some("Graveyard") => Zone::Graveyard,
                        Some("Exile") => Zone::Exile,
                        Some(z) => return Err(bad(format!("复制候选在 {z}"))),
                    };
                    p.take("ChoiceTitle");
                    opts.choice_optional = p.flag("ChoiceOptional");
                    opts.exclude_chosen = p.flag("ExcludeChosen");
                    Some((ValidExpr::parse(&v)?, zone))
                }
                None => None,
            };
            // 有候选时目标位（若有）是「谁变成复制品」，否则目标位是「复制谁」；
            // 目标位与点名都有时点名的是「复制谁」、目标位是「谁变成复制品」
            let defined_copy = own_slot.is_some() && choose.is_none() && p.peek("Defined").is_some_and(|d| !matches!(d, "Targeted" | "TargetedCard"));
            let clone_target = |p: &mut Params| -> Result<Option<Who>, Unsupported> {
                match p.take("CloneTarget") {
                    Some(d) if matches!(d.trim(), "ThisTargetedCard" | "Targeted") && own_slot.is_some() => Ok(own_slot.map(Who::Slot)),
                    // 这个节点自己也有目标位（「它成为另一个目标生物的复制品」）：「父异能的目标」是前一个目标位，
                    // 不是最近的那个：最近的就是自己这一位，照它读成了「被复制的那只成为它自己的复制品」（映影飞逝、Cytoshape、Shapesharer）
                    Some(d) if d.trim() == "ParentTarget" && own_slot.is_some_and(|i| i > 0) => Ok(own_slot.map(|i| Who::Slot(i - 1))),
                    Some(d) => defined(&d, last_slot).map(Some),
                    None => Ok(None),
                }
            };
            opts.from_chosen_name = p.flag("CopyFromChosenName");
            let (copy_of, target) = if opts.from_chosen_name {
                (None, clone_target(p)?.unwrap_or(Who::Defined(Defined::Itself)))
            } else if choose.is_some() {
                let target = match (clone_target(p)?, own_slot) {
                    (Some(w), _) => w,
                    (None, Some(i)) => Who::Slot(i),
                    (None, None) => Who::Defined(Defined::Itself),
                };
                (None, target)
            } else if defined_copy {
                let d = p.take("Defined").unwrap_or_default();
                // 「父异能的目标」是自己目标位之前那个
                let copy_of = match (d.trim(), own_slot) {
                    ("ParentTarget", Some(i)) if i > 0 => Who::Slot(i - 1),
                    _ => defined(&d, last_slot.filter(|&l| Some(l) != own_slot))?,
                };
                let target = clone_target(p)?.or(own_slot.map(Who::Slot)).unwrap_or(Who::Defined(Defined::Itself));
                (Some(copy_of), target)
            } else {
                let copy_of = who(p, own_slot, last_slot, None, api)?;
                let target = clone_target(p)?.unwrap_or(Who::Defined(Defined::Itself));
                (Some(copy_of), target)
            };
            let duration = Duration::parse_or(p.take("Duration").as_deref(), Duration::Permanent)?;
            let tapped = p.flag("IntoPlayTapped");
            let gain_this = p.flag("GainThisAbility");
            let (pump, pump_until) = pump_keywords(p)?;
            opts.pump_until = Some(pump_until);
            // 防腐做出来的才另加的那几项：先把它们挪出去单独读
            if p.flag("Embalm") {
                let mut e = Params::parse("")?;
                for k in ["RemoveCost", "SetColor", "AddTypes"] {
                    if let Some(v) = p.take(k) {
                        e.map_insert(k, &v);
                    }
                }
                opts.embalm = Some(copy_mods(&mut e, svars)?);
                e.finish("防腐复制")?;
            }
            ObjEffect::Clone {
                copy_of,
                choose,
                target,
                duration,
                on_entry: false,
                entry_optional: false,
                tapped,
                gain_this,
                pump_keywords: pump,
                opts,
                mods: copy_mods(p, svars)?,
            }
        }
        "CopySpellAbility" => {
            // Forge 结算中途冻结堆叠的实现细节；这里的复制品本来就直接放上堆叠
            p.take("IgnoreFreeze");
            let controller = opt_who(p, "Controller", last_slot)?;
            let retarget = match (p.take("CopyForEachCanTarget"), p.take("DefinedTarget")) {
                (Some(v), None) => Some(Retarget::ForEach { valid: ValidExpr::parse(&v)?, choose_one: p.flag("ChooseOnlyOne") }),
                (None, Some(d)) if d == "OppNonTriggeredSpellAbilityTargetsOrController" => Some(Retarget::PerPlayer(defined(&d, last_slot)?)),
                (None, Some(d)) => Some(Retarget::Defined(defined(&d, last_slot)?)),
                (None, None) => None,
                (Some(_), Some(_)) => return Err(bad("复制咒语既逐个定目标又点名目标")),
            };
            let uncopiable = p.flag("CantCopy");
            let original_host = p.flag("UseOriginalHost");
            let mods = copy_mods(p, svars)?;
            let who = who(p, own_slot, last_slot, None, api)?;
            let new_targets = p.flag("MayChooseTarget");
            if retarget.is_some() && new_targets {
                return Err(bad("复制咒语既定目标又可重选"));
            }
            ObjEffect::CopySpell { who, amount: amount(p, "Amount", 1, svars)?, new_targets, controller, spec: Box::new(CopySpellSpec { mods, retarget, uncopiable, original_host }) }
        }
        "Fight" => {
            let first = opt_who(p, "Defined", last_slot.filter(|&l| Some(l) != own_slot).or_else(|| own_slot.and_then(|i| i.checked_sub(1))))?;
            let second = own_slot.map(Who::Slot);
            if first.is_none() && second.is_none() {
                return Err(bad("Fight 没有作用对象"));
            }
            ObjEffect::Fight { first, second, winner: p.flag("RememberWinner") }
        }
        "Protection" | "ProtectionAll" => {
            let all = p.take("ValidCards").map(|v| ValidExpr::parse(&v)).transpose()?;
            let players = p.take("ValidPlayers").map(|v| ValidExpr::parse(&v)).transpose()?;
            if api == "ProtectionAll" && all.is_none() && players.is_none() {
                return Err(bad("ProtectionAll 缺 ValidCards"));
            }
            let from = match p.take("Gains").as_deref() {
                Some("Choice") => {
                    let options = ProtOption::parse_list(&p.take("Choices").ok_or_else(|| bad("保护缺 Choices"))?)?;
                    let by_controller = match p.take("Choser").as_deref() {
                        None | Some("You") => false,
                        Some("Controller") => true,
                        Some(c) => return Err(bad(format!("保护的选择者 {c}"))),
                    };
                    ProtectionFrom::Choice { options, by_controller }
                }
                Some("ChosenColor") => ProtectionFrom::Remembered,
                Some("TargetedCardColor") => ProtectionFrom::ColorsOf(crate::card::effects::flow::parse_any_defined("Targeted", own_slot, last_slot)?),
                Some(d) if d.starts_with("Defined ") => ProtectionFrom::ColorsOf(crate::card::effects::flow::parse_any_defined(&d["Defined ".len()..], own_slot, last_slot)?),
                Some(t @ ("Artifact" | "Creature" | "Enchantment" | "Planeswalker" | "Land")) => ProtectionFrom::Quality(ValidExpr::parse(t)?),
                Some(list) => {
                    let cols = list.split(',').map(color_word).collect::<Result<Vec<_>, _>>()?;
                    if cols.iter().any(Option::is_none) {
                        return Err(bad("无色保护"));
                    }
                    ProtectionFrom::Colors(cols.into_iter().flatten().collect())
                }
                None => return Err(bad("Protection 缺 Gains")),
            };
            // 群体的没有点名对象（只给牌手的也不给来源自己）
            let who = if api == "ProtectionAll" { Who::Defined(Defined::You) } else { who(p, own_slot, last_slot, Some(Defined::Itself), api)? };
            ObjEffect::Protection { who, all, players, from, duration: duration(p)? }
        }
        "PreventDamage" => {
            // 分配的总数就是 Amount$
            let divided = p.take("DividedAsYouChoose").is_some();
            let combat = p.flag("CombatDamage");
            let then = match p.take("PreventionSubAbility") {
                None => None,
                Some(name) => {
                    let on = p.take("ShieldEffectTarget").ok_or_else(|| bad("PreventionSubAbility 缺 ShieldEffectTarget"))?;
                    let on = crate::card::effects::flow::parse_any_defined(&on, own_slot, last_slot)?;
                    let body = svars.get(&name).ok_or_else(|| bad(format!("找不到子异能 {name}")))?;
                    // 造出效果对象、到结束步骤才用「防止的量」的：量记成效果的「选过的数」，那时再读
                    let later = body.contains("DB$ Effect");
                    let amount = if later { "Count$ChosenNumber" } else { "TriggerCount$DamageAmount" };
                    let fix = |t: &str| t.replace("ShieldEffectTarget", "TriggeredTarget").replace("PreventedDamage", amount);
                    let svars2: BTreeMap<String, String> = svars.iter().map(|(k, v)| (k.clone(), fix(v))).collect();
                    let body = if later { format!("{} | SetChosenNumber$ TriggerCount$DamageAmount", fix(body)) } else { fix(body) };
                    let ability = crate::card::ability::compile(&body, &svars2)?;
                    Some(Box::new(PreventThen { ability, on }))
                }
            };
            // 「随机选的一个生物或牌手」（不取目标）：候选的写法与伤害的相同
            let random_among = if p.peek("CardChoices").is_some() || p.peek("PlayerChoices").is_some() {
                if !p.flag("Random") {
                    return Err(bad("PreventDamage 从候选里选但不随机"));
                }
                let cards = p.take("CardChoices").map(|v| ValidExpr::parse(&v)).transpose()?;
                let players = p.take("PlayerChoices").map(|v| ValidExpr::parse(&v)).transpose()?;
                Some(Box::new(crate::card::effects::variants::DamageChoose { cards, players, random: true }))
            } else {
                None
            };
            let who = if random_among.is_some() { Who::Defined(Defined::You) } else { who(p, own_slot, last_slot, None, api)? };
            ObjEffect::PreventDamage { who, amount: amount(p, "Amount", 0, svars)?, divided, combat, then, random_among }
        }
        "AnimateAll" => {
            let valid = ValidExpr::parse(&p.take("ValidCards").ok_or_else(|| bad("AnimateAll 缺 ValidCards"))?)?;
            match p.take("Zone").as_deref() {
                None | Some("Battlefield") => {}
                Some(z) => return Err(bad(format!("AnimateAll 在 {z}"))),
            }
            let duration = duration(p)?;
            ObjEffect::AnimateAll { valid, mods: animate_mods(p, svars)?, duration }
        }
        "SacrificeAll" => {
            let valid = p.take("ValidCards").map(|v| ValidExpr::parse(&v)).transpose()?;
            let who = if valid.is_none() { Some(who(p, own_slot, last_slot, None, api)?) } else { None };
            ObjEffect::SacrificeAll { valid, who, controller: opt_who(p, "Controller", last_slot)? }
        }
        "Debuff" => {
            let landwalk = match p.take("AllSuffixKeywords").as_deref() {
                None => false,
                Some("walk") => true,
                Some(s) => return Err(bad(format!("Debuff 的 AllSuffixKeywords {s}"))),
            };
            let kws = match p.take("Keywords") {
                // 失去的可以是关键字族（「所有『与……结队』」，card/keyword/dynamic.rs）
                Some(l) => l.split('&').map(crate::card::keyword::dynamic::parse_removed).collect::<Result<Vec<_>, _>>()?,
                None if landwalk => vec![],
                None => return Err(bad("Debuff 缺 Keywords")),
            };
            ObjEffect::Debuff { who: who(p, own_slot, last_slot, Some(Defined::Itself), api)?, keywords: kws, landwalk, duration: duration(p)? }
        }
        "Goad" => {
            let d = Duration::parse_or(p.take("Duration").as_deref(), Duration::UntilYourNextTurn)?;
            let stop = p.flag("NoLonger");
            // 「逼战目标牌手操控的每个生物」：目标是牌手，逼战的是点名的那些
            let who = match (own_slot, p.peek("Defined")) {
                (Some(_), Some(d)) if d.starts_with("Valid ") => {
                    let d = p.take("Defined").unwrap_or_default();
                    defined(&d, own_slot)?
                }
                _ => who(p, own_slot, last_slot, None, api)?,
            };
            ObjEffect::Goad { who, duration: d, stop }
        }
        "BecomeMonarch" => ObjEffect::BecomeMonarch { who: who(p, own_slot, last_slot, Some(Defined::You), api)? },
        "AddTurn" => {
            p.take("ShowMessage");
            let mut setup = ExtraTurnSetup { skip_untap: p.flag("SkipUntap"), no_schemes: p.flag("NoSchemes"), ..ExtraTurnSetup::default() };
            if let Some(name) = p.take("ExtraTurnDelayedTrigger") {
                let body = svars.get(&name).ok_or_else(|| bad(format!("找不到 {name}")))?;
                let exec = p.take("ExtraTurnDelayedTriggerExecute");
                // 「那个回合里」：到那个回合开始时才登记，所以 ThisTurn 指的就是那个回合
                let mut line = format!("DB$ DelayedTrigger | {body}");
                if let Some(e) = exec.filter(|_| !body.contains("Execute$")) {
                    line += &format!(" | Execute$ {e}");
                }
                setup.delayed = Some(crate::card::ability::compile(&line, svars)?);
            }
            let setup = (setup != ExtraTurnSetup::default()).then(|| Box::new(setup));
            ObjEffect::AddTurn { num: amount(p, "NumTurns", 1, svars)?, who: who(p, own_slot, last_slot, Some(Defined::You), api)?, setup }
        }
        "AddPhase" => ObjEffect::AddPhase(Box::new(extra_phase::compile(p, svars)?)),
        "ChangeTargets" => {
            let spec = retarget::compile(p, svars, last_slot)?;
            ObjEffect::ChangeTargets { who: who(p, own_slot, last_slot, None, api)?, spec: Box::new(spec) }
        }
        "Play" => ObjEffect::Play(play::compile(p, svars, own_slot, last_slot)?),
        // 轮抓（炼金）：从牌表里随机亮出三张，挑一张召进手；DraftNum$ 次
        "Draft" => {
            // 写在 SVar 里多带的 TriggerZones$（Loose in the Park）不起作用
            p.take("TriggerZones");
            let pool = spellbook_names(&p.take("Spellbook").ok_or_else(|| bad("Draft 缺 Spellbook"))?);
            ObjEffect::MakeCard {
                names: MakeNames::Pick { pool, offer: 3, count: amount(p, "DraftNum", 1, svars)?, random: false, filter: None },
                dup_of: None,
                amount: Amount::Fixed(1),
                // 抓到的不一定进手：放进战场、面朝下放逐
                zone: match p.take("Zone").as_deref() {
                    None | Some("Hand") => Zone::Hand,
                    Some("Battlefield") => Zone::Battlefield,
                    Some("Exile") => Zone::Exile,
                    Some(z) => return Err(bad(format!("Draft 去处 {z}"))),
                },
                owner: who(p, None, last_slot, Some(Defined::You), api)?,
                pos: None,
                tapped: p.flag("Tapped"),
                remember: p.flag("RememberDrafted"),
                imprint: false,
                token_card: false,
                counters: None,
                face_down: p.flag("FaceDown"),
                attach: None,
            }
        }
        "MakeCommander" => ObjEffect::MakeCommander { who: who(p, own_slot, last_slot, None, api)?, replace: p.flag("Replace") },
        // 每位牌手各随机挑几张记下（只认随机、从牌库、右手边那位或自己的）
        "ChooseMap" => {
            p.take("ChosenMap");
            if !p.flag("AtRandom") || p.take("ChoiceZone").as_deref() != Some("Library") {
                return Err(bad("ChooseCard 的 ChosenMap 只认随机从牌库挑"));
            }
            let right = match p.take("ControlledByPlayer").as_deref() {
                Some("Right") => true,
                None | Some("You") => false,
                Some(o) => return Err(bad(format!("ChooseCard 的 ControlledByPlayer {o}"))),
            };
            ObjEffect::ChooseMap { who: who(p, None, last_slot, Some(Defined::You), api)?, amount: amount(p, "Amount", 1, svars)?, right }
        }
        // 每位牌手按自己选定的第 n 张牌的力量，给符合的永久物放指示物
        "PutCounterAllMap" => {
            let spec = p.take("AmountByChosenMap").unwrap_or_default();
            let index = match spec.trim().strip_prefix("Count$CardPower INDEX ") {
                Some(i) => i.trim().parse::<usize>().map_err(|_| bad(format!("AmountByChosenMap {spec}")))?,
                None => return Err(bad(format!("AmountByChosenMap {spec}"))),
            };
            // 放指示物的是永久物的拥有者（衍生物归操控它的人）：效果上没有区别
            if !matches!(p.take("Placer").as_deref(), None | Some("Owner")) {
                return Err(bad("PutCounterAll 的 Placer 只认 Owner"));
            }
            let kind = crate::card::CounterKind::parse(&p.take("CounterType").ok_or_else(|| bad("PutCounterAll 缺 CounterType"))?);
            let valid = ValidExpr::parse(&p.take("ValidCards").ok_or_else(|| bad("PutCounterAll 缺 ValidCards"))?)?;
            ObjEffect::CountersByMap { kind, valid, index }
        }
        "MakeCard" => {
            // 写死的牌名、说出的牌名、「召一张某牌的复制品」（DefinedName$）、从牌表里挑或随机；开补充包不认
            p.flag("Conjure");
            p.flag("Reveal");
            p.take("SpellbookName");
            let pick = |p: &mut Params, key: &str| -> Result<Option<MakeNames>, Unsupported> {
                let Some(list) = p.take(key) else { return Ok(None) };
                let filter = p.take("Filter").map(|f| ValidExpr::parse(&f)).transpose()?;
                let count = amount(p, "SpellbookAmount", 1, svars)?;
                Ok(Some(MakeNames::Pick { pool: spellbook_names(&list), offer: 0, count, random: p.flag("AtRandom"), filter }))
            };
            let random = match p.take("RandomCard") {
                Some(v) => {
                    let offer = p.take("Offer").map(|n| n.trim().parse().map_err(|_| bad(format!("MakeCard 的 Offer {n}")))).transpose()?;
                    Some(MakeNames::Random { valid: ValidExpr::parse(&v)?, offer: offer.unwrap_or(0) })
                }
                None => None,
            };
            let picked = match pick(p, "Spellbook")?.or(random) {
                Some(n) => Some(n),
                None => pick(p, "Choices")?,
            };
            let (names, dup_of) = match (p.take("Name"), p.take("DefinedName"), p.take("Names"), picked) {
                (_, _, _, Some(n)) => (n, None),
                (None, None, Some(list), None) => (MakeNames::Fixed(spellbook_names(&list)), None),
                // 牌名本身可以带逗号（Calim, Djinn Emperor）：Name$ 只写一个牌名
                (Some(name), None, None, None) => match name.trim() {
                    "ChosenName" => (MakeNames::Chosen, None),
                    "NamedCard" => return Err(bad("MakeCard 牌名 NamedCard")),
                    n => (MakeNames::Fixed(vec![n.to_string()]), None),
                },
                (None, Some(d), None, None) if d.trim() == "ChosenMap" => (MakeNames::ChosenMap, None),
                (None, Some(d), None, None) => {
                    let who = match d.trim() {
                        // 这条召现自己取的目标
                        d @ ("Targeted" | "ThisTargetedCard") => match own_slot {
                            Some(i) => Who::Slot(i),
                            None => defined(d, last_slot)?,
                        },
                        d => defined(d, last_slot)?,
                    };
                    (MakeNames::Fixed(vec![]), Some(who))
                }
                _ => return Err(bad("MakeCard 没写召哪张牌（或是开补充包）")),
            };
            let attach = p.take("AttachedTo").map(|v| ValidExpr::parse(&v)).transpose()?;
            let zone = match p.take("Zone").as_deref() {
                _ if attach.is_some() => Zone::Battlefield,
                None | Some("Library") => Zone::Library,
                Some("Hand") => Zone::Hand,
                Some("Graveyard") => Zone::Graveyard,
                Some("Exile") => Zone::Exile,
                Some("Battlefield") => Zone::Battlefield,
                Some("None") => Zone::Gone,
                Some(z) => return Err(bad(format!("MakeCard 去处 {z}"))),
            };
            let pos = match p.take("LibraryPosition") {
                None => None,
                Some(_) if zone != Zone::Library => return Err(bad("MakeCard 的 LibraryPosition 不是进牌库")),
                Some(v) => Some(Amount::parse(&v, svars)?),
            };
            ObjEffect::MakeCard {
                names,
                dup_of,
                amount: amount(p, "Amount", 1, svars)?,
                zone,
                owner: who(p, None, last_slot, Some(Defined::You), api)?,
                pos,
                tapped: p.flag("Tapped"),
                remember: p.flag("RememberMade"),
                imprint: p.flag("ImprintMade"),
                token_card: p.flag("TokenCard"),
                counters: match p.take("WithCounter") {
                    Some(k) => Some((crate::card::CounterKind::parse(&k), amount(p, "WithCounterNum", 1, svars)?)),
                    None => None,
                },
                face_down: {
                    let f = p.flag("FaceDown");
                    if f && zone != Zone::Exile {
                        return Err(bad("MakeCard 面朝下不是进放逐区"));
                    }
                    f
                },
                attach,
            }
        }
        other => return Err(bad(format!("效果 {other}"))),
    })
}

/// 牌表（`Spellbook$`、`Names$`、`Choices$`）：逗号分隔；牌名里本身的逗号写成分号（Tovolar; Dire Overlord）。
fn spellbook_names(list: &str) -> Vec<String> {
    list.split(',').map(|s| s.trim().replace(';', ",")).filter(|s| !s.is_empty()).collect()
}

/// AnimateAll 的改动，写法与 Animate 相同。
fn animate_mods(p: &mut Params, svars: &BTreeMap<String, String>) -> Result<Vec<AnimateMod>, Unsupported> {
    let mut mods = Vec::new();
    if let Some(v) = p.take("Power") {
        mods.push(AnimateMod::Power(Amount::parse(&v, svars)?));
    }
    if let Some(v) = p.take("Toughness") {
        mods.push(AnimateMod::Toughness(Amount::parse(&v, svars)?));
    }
    // 先去掉原来的生物类别，再加这次给的
    if p.flag("RemoveCreatureTypes") {
        mods.push(AnimateMod::RemoveCreatureTypes);
    }
    if let Some(list) = p.take("Types") {
        for t in list.split(',').map(str::trim) {
            if let Some(i) = crate::card::statics::layer_mods::chosen_type_index(t) {
                mods.push(AnimateMod::ChosenType(i));
                continue;
            }
            let tl = TypeLine::parse(t);
            match (tl.types.as_slice(), tl.subtypes.as_slice()) {
                ([ty], []) if tl.supertypes.is_empty() => mods.push(AnimateMod::Type(*ty)),
                ([], [st]) if tl.supertypes.is_empty() => mods.push(AnimateMod::Subtype(crate::card::statics::layer_mods::known_subtype(st)?)),
                _ => return Err(bad(format!("AnimateAll 类别 {t}"))),
            }
        }
    }
    if let Some(list) = p.take("Keywords") {
        for k in list.split('&') {
            mods.push(AnimateMod::Keyword(Keyword::parse(k.trim())?));
        }
    }
    if let Some(c) = p.take("Colors") {
        if !p.flag("OverwriteColors") {
            return Err(bad("AnimateAll 加颜色"));
        }
        if c.trim() == "ChosenColor" {
            mods.push(AnimateMod::ChosenColors);
        } else if c.trim() == "All" {
            mods.push(AnimateMod::SetColors(Color::ALL.to_vec()));
        } else {
            let cols = c.split(',').map(color_word).collect::<Result<Vec<_>, _>>()?;
            mods.push(AnimateMod::SetColors(cols.into_iter().flatten().collect()));
        }
    }
    if mods.is_empty() {
        return Err(bad("AnimateAll 没有认识的改动"));
    }
    Ok(mods)
}

/// `K:ETBReplacement:Copy:SVar名[:Optional]`：以……的复制品进场（707.9、614.1c）。
/// 复制之后还可以接不问人的子异能（进场时另带指示物、记下复制了谁……）。
/// 不是「从候选里选一个复制」的（别的牌以它的复制品进场、进场时先放逐一张牌……）按一般的进场替代读（card/effects/variants.rs）。
pub fn clone_on_entry(rest: &str, svars: &BTreeMap<String, String>) -> Result<crate::card::ReplacementDef, Unsupported> {
    let mut parts = rest.split(':');
    let name = parts.next().unwrap_or("").trim();
    let body = svars.get(name).ok_or_else(|| bad(format!("找不到 {name}")))?;
    let mut ab = crate::card::ability::compile(body, svars)?;
    let chooses = matches!(ab.nodes.first().map(|n| &n.effect), Some(crate::card::Effect::Obj(e)) if matches!(e.as_ref(), ObjEffect::Clone { choose: Some(_), target: Who::Defined(Defined::Itself), .. }));
    if !chooses {
        return crate::card::effects::variants::etb_other(rest, svars);
    }
    let optional = match parts.next() {
        None => false,
        Some("Optional") => true,
        Some("Mandatory") => false,
        Some(o) => return Err(bad(format!("进场复制的附加项 {o}"))),
    };
    if parts.next().is_some() {
        return Err(bad("进场复制的附加项"));
    }
    let node = &mut ab.nodes[0];
    if node.condition.is_some() {
        return Err(bad("进场复制的写法"));
    }
    if let crate::card::Effect::Obj(e) = &mut node.effect {
        if let ObjEffect::Clone { on_entry, entry_optional, .. } = e.as_mut() {
            *on_entry = true;
            *entry_optional = optional || node.optional;
        }
    }
    node.optional = false;
    // 进场替代在换区中途执行，后面的子异能不能停下来问人
    if !ab.slots.is_empty() || ab.modes.is_some() || ab.needs_decisions() {
        return Err(bad("进场复制的子异能要问人"));
    }
    Ok(crate::card::ReplacementDef {
        condition: None,
        prevention: false,
        event: crate::card::ReplEvent::Moved { origin: None, destination: Some(vec![Zone::Battlefield]), valid: Some(ValidExpr::self_only()) },
        action: crate::card::ReplAction::Updated(ab),
        zones: vec![Zone::Stack, Zone::Hand, Zone::Graveyard, Zone::Exile, Zone::Library, Zone::Battlefield],
    })
}

impl ObjEffect {
    /// 里面带着的衍生物脚本（结算中施放写死牌名的复制品）。
    pub fn token_scripts(&self) -> Vec<String> {
        match self {
            ObjEffect::Play(p) => p.token_scripts(),
            _ => vec![],
        }
    }

    /// 施放来源这张牌本身（不是复制品）：「你可以施放它。若你以此法施放生物咒语，它获得敏捷」后面的「它」是堆叠上的咒语。
    pub fn casts_itself(&self) -> bool {
        match self {
            ObjEffect::Play(p) if !p.copy => match &p.from {
                PlayFrom::Who(Who::Defined(Defined::Itself)) => true,
                PlayFrom::Zone { valid, .. } => valid.is_self_only(),
                _ => false,
            },
            _ => false,
        }
    }

    /// 把已知对象放进战场（「在你的操控下移回战场」）：AI 认闪现（放逐再放回）要用。
    pub fn puts_onto_battlefield(&self) -> bool {
        matches!(self, ObjEffect::MoveUnderYourControl { .. })
    }

    /// 「从某些区里挑牌施放」（不是点名的牌、不是目标）：(牌的筛选, 哪些区, 限定能施放的咒语)。AI 读牌面用。
    pub fn plays_from_zones(&self) -> Option<(&ValidExpr, &[Zone], Option<&ValidExpr>)> {
        match self {
            ObjEffect::Play(p) => match &p.from {
                PlayFrom::Zone { valid, zones, .. } => Some((valid, zones, p.spell.as_ref())),
                _ => None,
            },
            _ => None,
        }
    }

    /// 把目标位上的东西夺到自己手里（新操控者就是你）：(谁, 只借到回合末／这次战斗结束)。AI 读牌面用。
    pub fn steals(&self) -> Option<(&Who, bool)> {
        match self {
            ObjEffect::GainControl { who, all: None, new_controller: None, lose, .. } => {
                Some((who, lose.iter().any(|l| matches!(l, LoseControl::EndOfTurn | LoseControl::EndOfCombat))))
            }
            _ => None,
        }
    }

    /// 「（谁）成为（谁）的复制品」：(变的那个, 照着变的那个, 只到回合结束)。AI 读牌面用。
    /// 结算时现挑对象的、以复制品进场的不算：照着谁变在出手时还看不出来。
    pub fn becomes_copy(&self) -> Option<(&Who, &Who, bool)> {
        match self {
            ObjEffect::Clone { copy_of: Some(of), choose: None, target, duration, on_entry: false, .. } => Some((target, of, matches!(duration, Duration::EndOfTurn))),
            _ => None,
        }
    }

    /// 复制的是正在结算的这个咒语本身（「复制这个咒语」，连锁蒸发一族）。AI 读牌面用。
    pub fn copies_itself(&self) -> bool {
        matches!(self, ObjEffect::CopySpell { who: Who::Defined(crate::card::ability::Defined::Itself), .. })
    }

    /// 「……成为君主」落到谁头上。AI 读牌面用。
    pub fn crowns(&self) -> Option<&Who> {
        match self {
            ObjEffect::BecomeMonarch { who } => Some(who),
            _ => None,
        }
    }

    /// 召现：(放进哪个区, 归谁, 几张)。AI 读牌面用。
    pub fn conjures(&self) -> Option<(Zone, &Who, &Amount)> {
        match self {
            ObjEffect::MakeCard { zone, owner, amount, .. } => Some((*zone, owner, amount)),
            _ => None,
        }
    }

    /// 复制一个点名的永久物（不是结算时现挑的）：(复制谁, 几份, 复制品归谁，没写就是你)。AI 读牌面用。
    pub fn copies_permanent(&self) -> Option<(&Who, &Amount, Option<&Who>)> {
        match self {
            ObjEffect::CopyPermanent { who: Some(who), choose: None, num, controller, .. } => Some((who, num, controller.as_ref())),
            _ => None,
        }
    }

    /// 额外的战斗阶段／步骤。AI 读牌面用。
    pub fn adds_phase(&self) -> bool {
        matches!(self, ObjEffect::AddPhase(_))
    }

    /// 「……全都牺牲」：(符合这个筛选的永久物, 没写筛选时点名的那几个, 只算这些牌手操控的)。AI 读牌面用。
    pub fn sacrifice_all(&self) -> Option<(Option<&ValidExpr>, Option<&Who>, Option<&Who>)> {
        match self {
            ObjEffect::SacrificeAll { valid, who, controller } => Some((valid.as_ref(), who.as_ref(), controller.as_ref())),
            _ => None,
        }
    }

    /// 「……多得一个回合」落到谁头上。AI 读牌面用（指着对手就是送他一个回合）。
    pub fn extra_turn_for(&self) -> Option<&Who> {
        match self {
            ObjEffect::AddTurn { who, .. } => Some(who),
            _ => None,
        }
    }

    /// 这条效果把东西交到谁手里：「目标牌手获得……的操控权」「目标牌手派出……的复制品」。AI 读牌面用。
    /// 回（收下的人, 交出去的是哪个现成的永久物：复制品是新造的，没有）。
    pub fn handed_to(&self) -> Option<(&Who, Option<&Who>)> {
        match self {
            ObjEffect::GainControl { who, all: None, new_controller: Some(w), .. } => Some((w, Some(who))),
            ObjEffect::CopyPermanent { controller: Some(w), .. } => Some((w, None)),
            _ => None,
        }
    }

    /// 互斗的两方（701.12）：(先写的那只, 后写的那只)，没写的是来源自己。AI 读牌面用。
    pub fn fights(&self) -> Option<(Option<&Who>, Option<&Who>)> {
        match self {
            ObjEffect::Fight { first, second, .. } => Some((first.as_ref(), second.as_ref())),
            _ => None,
        }
    }

    /// 逼战（不是「不再被逼战」）落到谁头上。AI 读牌面用。
    pub fn goads(&self) -> Option<&Who> {
        match self {
            ObjEffect::Goad { who, stop: false, .. } => Some(who),
            _ => None,
        }
    }

    /// 给点名／目标的那个挡伤害、给保护（不是群体的）：护的是谁。AI 读牌面用。
    pub fn shields(&self) -> Option<&Who> {
        match self {
            ObjEffect::PreventDamage { who, .. } | ObjEffect::Protection { who, all: None, players: None, .. } => Some(who),
            _ => None,
        }
    }

    /// 交换两个永久物的操控权：(先写的那个，没写是来源自己, 后写的那个)。AI 读牌面用。
    pub fn swaps_control(&self) -> Option<(Option<&Who>, &Who)> {
        match self {
            ObjEffect::ExchangeControl { first, second, .. } => Some((first.as_ref(), second)),
            _ => None,
        }
    }

    /// 照着现成的东西给你自己再来一份、或者把那张牌拿来施放：照着谁／施放谁。原物不受影响，是谁的都行。AI 读牌面用。
    /// 复制品归别人的（[`Self::handed_to`]）、成为复制品的不是来源自己的不算。
    pub fn borrows(&self) -> Option<&Who> {
        let you = |w: &Option<Who>| matches!(w, None | Some(Who::Defined(Defined::You)));
        match self {
            ObjEffect::CopyPermanent { who: Some(w), controller, .. } if you(controller) => Some(w),
            ObjEffect::CopySpell { who, controller, .. } if you(controller) => Some(who),
            ObjEffect::Clone { copy_of: Some(w), target: Who::Defined(Defined::Itself), .. } => Some(w),
            ObjEffect::Play(p) => match &p.from {
                PlayFrom::Who(w) if you(&p.caster) => Some(w),
                _ => None,
            },
            _ => None,
        }
    }

    /// 结算中途要不要问人。替代效果里执行时不能停，编译时拿它把关。
    pub fn needs_decisions(&self) -> bool {
        match self {
            // 进场复制的选择在进场前问过
            ObjEffect::Clone { on_entry: true, .. } => false,
            ObjEffect::Clone { choose, .. } => choose.is_some(),
            ObjEffect::CopyPermanent { choose, .. } => choose.is_some(),
            ObjEffect::CopySpell { new_targets, spec, .. } => *new_targets || matches!(spec.retarget, Some(Retarget::ForEach { choose_one: true, .. })),
            ObjEffect::Play(_) | ObjEffect::ChangeTargets { .. } => true,
            ObjEffect::Protection { from, .. } => matches!(from, ProtectionFrom::Choice { .. }),
            ObjEffect::PreventDamage { divided, .. } => *divided,
            // 抽选、从法术书里挑、亮出几张挑一张：放在进场替代里也要停下来问
            ObjEffect::MakeCard { names: MakeNames::Pick { random: false, .. }, .. } => true,
            ObjEffect::MakeCard { names: MakeNames::Random { offer, .. }, .. } => *offer > 0,
            _ => false,
        }
    }

    /// 模式拼接时目标位下标要平移。
    pub fn shift(&mut self, offset: usize) {
        let fix = |w: &mut Who| {
            if let Who::Slot(i) = w {
                *i += offset;
            }
        };
        let fix_opt = |w: &mut Option<Who>| {
            if let Some(Who::Slot(i)) = w {
                *i += offset;
            }
        };
        match self {
            ObjEffect::GainControl { who, new_controller, .. } => {
                fix(who);
                fix_opt(new_controller);
            }
            ObjEffect::ExchangeControl { first, second, .. } => {
                fix_opt(first);
                fix(second);
            }
            ObjEffect::CopyPermanent { who, controller, .. } => {
                fix_opt(who);
                fix_opt(controller);
            }
            ObjEffect::Clone { copy_of, target, .. } => {
                fix_opt(copy_of);
                fix(target);
            }
            ObjEffect::Fight { first, second, .. } => {
                fix_opt(first);
                fix_opt(second);
            }
            ObjEffect::SacrificeAll { who, controller, .. } => {
                fix_opt(who);
                fix_opt(controller);
            }
            ObjEffect::CopySpell { who, controller, spec, .. } => {
                fix(who);
                fix_opt(controller);
                if let Some(Retarget::Defined(w)) = &mut spec.retarget {
                    fix(w);
                }
            }
            ObjEffect::Protection { who, from: ProtectionFrom::ColorsOf(w), .. } => {
                fix(who);
                fix(w);
            }
            ObjEffect::PreventDamage { who, then, .. } => {
                fix(who);
                if let Some(t) = then {
                    fix(&mut t.on);
                }
            }
            ObjEffect::Protection { who, .. }
            | ObjEffect::Debuff { who, .. }
            | ObjEffect::Goad { who, .. }
            | ObjEffect::BecomeMonarch { who }
            | ObjEffect::AddTurn { who, .. }
            | ObjEffect::MoveUnderYourControl { who, .. }
            | ObjEffect::MakeCommander { who, .. }
            | ObjEffect::ChooseMap { who, .. } => fix(who),
            ObjEffect::MakeCard { owner, dup_of, .. } => {
                fix(owner);
                fix_opt(dup_of);
            }
            ObjEffect::ChangeTargets { who, spec } => {
                fix(who);
                spec.shift(offset);
            }
            ObjEffect::Play(pl) => {
                if let PlayFrom::Who(w) = &mut pl.from {
                    fix(w);
                }
                if let Some(w) = pl.caster.as_mut() {
                    fix(w);
                }
                if let Some(w) = pl.controlled_by.as_mut() {
                    fix(w);
                }
            }
            ObjEffect::AnimateAll { .. } | ObjEffect::AddPhase(_) | ObjEffect::CountersByMap { .. } => {}
        }
    }
}
