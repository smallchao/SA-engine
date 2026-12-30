//! 计数表达式第三批长尾（card/count/mod.rs、card/count/turn_stats.rs 之外）：付费时放逐／展示／横置的牌、施放时的战场快照、
//! 本回合统计（指示物增减、占卜、掷骰、各种伤害、起动过的异能）、牌手性质（`HasProperty…`、`Condition…`）。
//! 取值在 crate::count::history。

use serde::Serialize;

use crate::card::ability::Amount;
use crate::card::count::{CountExpr, Qty};
use crate::card::keyword::Keyword;
use crate::card::filter::valid::{Cmp, ValidExpr};
use crate::card::{CounterKind, Unsupported};
use crate::mana::Color;
use crate::state::Zone;

/// 取得出数值的关键字（crate::count::history::kw_magnitude 认的）。
const KW_MAGNITUDE: [&str; 4] = ["Toxic", "Bushido", "Rampage", "Afflict"];

type Op<'a> = &'a dyn Fn(&str) -> Result<CountExpr, Unsupported>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Cnt {
    /// 付费时放逐／展示／横置的牌上取的量（`Exiled$`、`Revealed$`、`Tapped$`）
    Paid { kind: PaidKind, qty: Qty },
    /// 只看来源自己（`ValidSelf`）
    SelfValid { valid: ValidExpr, per: Option<Qty> },
    /// 所有区的牌（`ValidAll`，含命令区、堆叠）
    AllCards { valid: ValidExpr, per: Option<Qty> },
    /// 施放来源时的战场快照（`LastStateBattlefieldWithFallback`：不是施放出来的就看现在的战场）
    CastBoard { valid: ValidExpr, per: Option<Qty> },
    /// 同上，看各坟场
    CastGrave { valid: ValidExpr, per: Option<Qty> },
    If { flag: CFlag, then: Box<CountExpr>, els: Box<CountExpr> },
    /// 战场上符合的牌里，共有同一生物类别的最多几张
    MostProminentType(ValidExpr),
    /// 战场上符合的牌里，同名的最多几张
    MostSameName(ValidExpr),
    /// 你法术力池里没用掉的法术力
    ManaPool,
    /// 你对来源选定颜色的献力
    DevotionChosen,
    /// 战场上符合的永久物身上有几种指示物
    CounterKinds(ValidExpr),
    /// 来源结附的那个永久物的操控者操控的生物数
    EnchantedControllerCreatures,
    /// 本回合放上的指示物（种类不限时 None）：放的人符合 `by`、放在符合 `on` 的永久物上
    CountersAdded { kind: Option<CounterKind>, by: PFilter, on: ValidExpr },
    /// 本回合移去的指示物：从你身上（`You`）或符合条件的永久物上
    CountersRemoved { kind: CounterKind, from: Option<ValidExpr> },
    /// 本回合你占卜／刺探的次数
    Scried { surveil: bool },
    /// 本回合你掷骰的次数（给了点数就是掷出这个点数的次数）
    Rolls(Option<i32>),
    Flips,
    /// 本回合有永久物牌进了你的坟场（下潜）
    Descended,
    /// 本局你施放过的咒语数
    CastThisGame,
    /// 本局你施放过多少张与来源同名的咒语（`Count$YouCastSameNameThisGame`）
    CastSameNameThisGame,
    /// 本回合你操控的生物咒语被反击的次数（`Count$YourCreatureCounteredThisTurn`）
    CreatureCounteredThisTurn,
    /// 本局你施放过的、不是起始套牌里的咒语数（Actualize）
    CastOutsideDeck,
    /// 本局你获得过的生命
    LifeGainedGame,
    /// 你起始套牌的张数
    StartingDeckSize,
    /// 你上一回合抓的牌数
    DrewLastTurn,
    /// 本回合已经结束的结束步骤数
    EndStepsFinished,
    /// 本回合的伤害（来源、受伤者都有筛选）：合计／笔数（按来源算）／最大一笔
    Damage { agg: DmgAgg, combat: Option<bool>, source: ValidExpr, target: ValidExpr },
    /// 本回合受到的符合来源条件的伤害（来源自己受的）
    DamageToSourceFrom(ValidExpr),
    /// 对手里单人本回合受到的最多伤害
    MaxOppDamage,
    /// 牌手里单人本回合受到的最多战斗伤害
    MaxCombatDamage,
    /// 本回合一个来源对一个永久物或牌手一次造成的最大伤害
    SingleMaxDamage,
    /// 这个生物本回合／本局进攻过几次
    CardAttacks { game: bool },
    /// 本回合你用来进攻过的符合条件的生物数
    CreaturesAttacked(ValidExpr),
    /// 本回合起动过的符合条件的异能次数
    Activated(ActFilter),
    /// 这个来源的触发在这一次之前整盘触发过几次（`Count$ActivatedThisGame`，用在触发自己的结算里）
    FiredBeforeThisGame,
    /// 上一回合进战场的符合条件的永久物
    LastTurnEntered(ValidExpr),
    /// 从你上一回合开始至今你施放过的符合条件的咒语
    CastSinceYourLastTurn(ValidExpr),
    /// 本回合你的队伍得到的生命
    TeamLifeGained,
    /// 起动这条异能时付的法术力有几种颜色
    AbilityColorsPaid,
    /// 起动这条异能时付的法术力里，来源符合条件的点数
    AbilitySpentFrom(ValidExpr),
    /// 施放来源时付的某种法术力点数（`EachSpentToCast.U`）
    SpentEach(usize),
    /// 法术力费用里某色（不给颜色是所有有色）的符号数：来源自己、你坟场里的牌、点名的对象
    Chroma { of: ChromaOf, color: Option<Color> },
    /// 你本回合对对手造成的伤害（嗜血量）
    Bloodthirst,
    /// 你操控的生物里具有这些异能的有几种
    KeywordsAmong(Vec<Keyword>),
    /// 来源身上某个关键字的数值（武士道 2 → 2）
    KwMagnitude(String),
    /// 触发它的那张牌法术力费用里某色的符号数
    TriggeredManaSymbols(Color),
    /// 左边是质数取前一个，否则后一个
    IsPrime { n: Box<CountExpr>, then: Box<CountExpr>, els: Box<CountExpr> },
    /// 一组牌手里符合性质的人数
    PlayersWith { set: PSet, prop: PProp },
    /// 一组牌手里某个量满足比较的人数
    PlayersWhere { set: PSet, qty: PQty, cmp: Cmp, rhs: Amount },
    /// 一组牌手身上的某个量（求和／最大／最小）
    PlayersQty { set: PSet, qty: PQty, agg: PAgg },
    /// 触发它的咒语：被增幅的次数、目标数、目标里符合条件的数
    TriggeredSpellKicked,
    TriggeredSpellTargets(Option<ValidExpr>),
    /// 触发它的咒语施放时选了几次模式（可重复选的模式每次都算）
    TriggeredSpellModes,
    /// 触发的施放之前（含它）本回合施放的符合条件的咒语
    CastUpToTrigger(ValidExpr),
    /// 触发上下文里记的数（反身触发 `RememberSVarAmount$` 记下的、触发事件的数量）
    TriggerAmount,
    /// 一批骰子里最大的结果（`TriggerCountMax$Result`）；不是一批骰子时同 TriggerAmount
    TriggerMax,
    /// 最近一次占卜放到牌库底的张数
    ScryBottom,
    /// 来源吞噬掉的符合条件的生物数
    Devoured(ValidExpr),
    /// 你操控的房间上一共开了几扇门
    UnlockedDoors,
    /// 来源本回合重生了几次
    Regenerated,
    /// 本回合堆叠上同时有过的、来自不同来源的咒语与异能最多几个
    MaxDistinctOnStack,
    /// 符合的永久物里第二常见的颜色有几个
    SecondColor(ValidExpr),
    /// 你完成过这个名字的地城（次数）
    DungeonCompleted(String),
    /// 从最小到最大（含）随机取一个数
    Random(Box<CountExpr>, Box<CountExpr>),
    /// 进攻触发里被攻击的牌手数
    PlayersAttackedInTrigger,
    /// 记住的牌里有没有两张共有牌类别（有取 1）
    RememberedShareType,
    /// 结附在点名对象上的符合条件的永久物（离场时的）
    AttachedTo { who: crate::card::ability::Who, valid: ValidExpr },
    /// 来源和点名的牌共有几种牌类别
    TypesSharedWith(Box<CountExpr>),
    /// 正在结算的这条起动异能付的费用里的量（`SVar$CostCountersRemoved`：这样移去的指示物数）
    CostPaid(PaidWhat),
    /// 你法术力池里某种颜色的法术力
    ManaPoolColor(usize),
    /// 本局已经开始过的回合总数
    TotalTurns,
    /// 本回合已经结束的维持步骤数
    UpkeepsFinished,
    /// 你操控的房间里已开的门有几种不同名字
    DistinctUnlockedDoors,
    /// 你开局时的牌库张数（牌库加起手）
    StartingLibrary,
    /// 本回合的非战斗伤害（来源符合的；受伤者不限）
    NonCombatDamageFrom(ValidExpr),
    /// 来源选定的颜色里，点名的那张牌有几种
    ChosenColorsOf(crate::card::ability::Who),
    /// 点名的咒语的目标里符合条件的个数（`TargetedByTarget$Valid …`）
    TargetsOfTargeted { who: crate::card::ability::Who, valid: ValidExpr },
    /// 触发它的那一批伤害里被伤害的牌手数
    TriggerPlayersHit,
    /// 点名的牌本回合受到的、来源符合条件的伤害
    DamageToFrom { who: crate::card::ability::Who, source: ValidExpr },
    /// 本回合搭乘过来源的、符合条件的生物数
    CrewedBy(ValidExpr),
    /// 本回合搜过自己牌库的对手数
    OppsSearchedLibrary,
    /// 这个咒语自己的目标里（不重复）符合条件的个数；算费用时取正在选的目标
    OwnTargets(Option<ValidExpr>),
    /// 这个咒语自己的目标（不重复）的法术力值总和；算费用时取正在选的目标
    OwnTargetsManaValue,
    /// 宿主（费用改变的来源，上下文里的牌）选定的颜色里，这张牌有几种
    HostChosenColors,
    /// 来源上存着的掷骰结果里，同一个数最多出现几次
    MaxSameStoredRolls,
    /// 触发它的那次付费（累积维持）付了几点这些颜色的法术力
    GatePaidColors(Vec<usize>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum PaidKind {
    Exiled,
    Revealed,
    Tapped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum DmgAgg {
    Sum,
    /// 造成过这种伤害的来源个数
    Sources,
    Max,
    /// 造成这种伤害最多的那一个来源一共造成了多少
    TopSource,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum PAgg {
    Sum,
    Highest,
    Lowest,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum ChromaOf {
    Source,
    YourGraveyard,
    Who(crate::card::ability::Who),
}

/// 放指示物的人：你、任意牌手。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum PFilter {
    You,
    Any,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum CFlag {
    /// 城市的祝福
    Blessing,
    /// 交易过（Bargain）
    Bargained,
    /// 以这种替代方式施放
    CastWith(crate::decision::AltCast),
    /// 施放时付了至少 n 点无色法术力
    SpentColorless(u32),
    /// 施放时展示了符合的牌，或操控着符合的永久物（「如果你展示了龙牌或操控龙」）
    Presence(ValidExpr),
    /// 触发它的进攻所攻击的牌手生命最多（或并列最多）
    AttackedMostLife,
    /// 进攻的牌手还有没被攻击的对手
    UnattackedOpponent,
    /// 触发它的那个生物力量或防御力比来源大
    Evolve,
    /// 现在是额外回合
    ExtraTurn,
    /// 起动触发它的那条异能时付了这种费用（有付就算）
    ActivationPaid(PaidWhat),
}

/// 起动费用里要回头看的几项（按那次起动记，crate::count::history）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum PaidWhat {
    /// 作为费用移去的指示物个数
    CountersRemoved,
    /// 付的生命
    Life,
    /// 牺牲的永久物个数
    Sacrificed,
}

/// 起动过的异能的筛选（`Activated.Loyalty+YouCtrl`……）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ActFilter {
    pub you: bool,
    pub loyalty: bool,
    pub cycling: bool,
    pub exhaust: bool,
    /// 来源是神器
    pub artifact: bool,
    pub zone: Option<Zone>,
    /// 佩带异能
    pub equip: bool,
    /// 来源是鹏洛客
    pub planeswalker: bool,
    /// 强化异能
    pub power_up: bool,
    /// 发掘异能
    pub unearth: bool,
    /// 有目标符合这个条件
    pub targeting: Option<ValidExpr>,
}

/// 牌手集合（`PlayerCount…$`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum PSet {
    All,
    Opponents,
    You,
    /// 已经输掉的
    Lost,
    /// 你以外的（还在场的）
    Others,
    /// 主动牌手以外的
    NonActive,
    /// 点名的牌手
    Defined(crate::card::ability::Who),
    /// 有这个性质的牌手
    With(Box<PProp>),
    /// 点名的牌手以外的（还在场的）
    Except(crate::card::ability::Who),
    /// 「相对的那位牌手」（`PlayerUID_RelativePlayerUID`）：逐位牌手比较时就是正在看的那位，单独取值时是你
    Relative,
}

/// 牌手的性质（`HasProperty…`、`PlayerCountProperty…`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum PProp {
    /// 本回合受过伤害（战斗／非战斗；可限定来源）
    DealtDamage { combat: Option<bool>, by: Option<ValidExpr> },
    /// 上一回合受过非战斗伤害
    NonCombatDamagedLastTurn,
    /// 某区里符合的牌的张数满足比较
    CardsIn { zone: Zone, valid: ValidExpr, cmp: Cmp, rhs: Amount },
    /// 有三个或更多毒性指示物
    Corrupted,
    /// 操控符合条件的永久物
    Controls(ValidExpr),
    /// 生物比你少／多
    FewerCreaturesThanYou,
    MoreCreaturesThanYou,
    /// 地比你至少多 n 个
    MoreLandsThanYou(i32),
    /// 生命比某数少
    LifeLt(Amount),
    /// 在他上一个回合／当前回合攻击过你
    AttackedYouLastTurn,
    AttackedYouThisTurn,
    /// 这次战斗里被攻击了
    AttackedThisCombat,
    /// 是你
    You,
    /// 是你的对手
    Opponent,
    /// 符合牌手筛选（filter 的牌手性质）
    Valid(ValidExpr),
    /// 被来源记住了，或操控着来源记住的牌
    RememberedOrController,
}

/// 牌手身上的量（这一批新增的）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum PQty {
    /// 现成的写法（card::count 的 PlayerQty）
    Base(crate::card::count::PlayerQty),
    /// 对这位牌手取的计数表达式（「你」换成他）
    Expr(Box<CountExpr>),
    /// 这些区里符合的牌（「YouOwn」相对这位牌手）
    ValidIn { zones: Vec<Zone>, valid: ValidExpr },
    /// 他本回合／本次战斗攻击过的对手数
    OpponentsAttacked { combat: bool },
    LifeLostLastTurn,
    /// 他本回合对对手造成的伤害
    DamageToOpps,
    /// 本回合他受到的非战斗伤害
    NonCombatDamageTaken,
    Domain,
    CreaturesInPlay,
    LandsInGraveyard,
    SpellsCastThisTurn,
    /// 本回合开始时的生命
    LifeAtTurnStart,
    /// 本回合他牺牲过的永久物有几种永久物类别
    SacrificedTypes,
    /// 魔戒诱惑过他几次
    RingTempted,
    /// 他从上一回合起受过战斗伤害
    CombatDamagedSinceLastTurn,
    /// 本回合开始时（重置之前）他操控的未横置的地
    UntappedLandsAtTurnStart,
}

/// 牌名 → 区。
fn zone(s: &str) -> Option<Zone> {
    Some(match s {
        "Battlefield" => Zone::Battlefield,
        "Graveyard" => Zone::Graveyard,
        "Hand" => Zone::Hand,
        "Library" => Zone::Library,
        "Exile" => Zone::Exile,
        "Stack" => Zone::Stack,
        "Command" => Zone::Command,
        _ => return None,
    })
}

fn color(s: &str) -> Option<Color> {
    Some(match s.to_ascii_lowercase().as_str() {
        "white" | "w" => Color::W,
        "blue" | "u" => Color::U,
        "black" | "b" => Color::B,
        "red" | "r" => Color::R,
        "green" | "g" => Color::G,
        _ => return None,
    })
}

/// `Valid… <筛选>[$<量>]` 的筛选与量。
fn filter_per(s: &str, qty: &dyn Fn(&str) -> Result<Qty, Unsupported>) -> Result<(ValidExpr, Option<Qty>), Unsupported> {
    Ok(match s.split_once('$') {
        Some((f, q)) => (ValidExpr::parse(f)?, Some(qty(q)?)),
        None => (ValidExpr::parse(s)?, None),
    })
}

/// `Count$` 后面的写法。
pub fn parse_count(rest: &str, op: Op, qty: &dyn Fn(&str) -> Result<Qty, Unsupported>) -> Result<Option<Cnt>, Unsupported> {
    let bad = || Unsupported(format!("计数 Count${rest}"));
    let simple = match rest {
        "ManaPool:All" => Some(Cnt::ManaPool),
        "Devotion.Chosen" => Some(Cnt::DevotionChosen),
        "EnchantedControllerCreatures" => Some(Cnt::EnchantedControllerCreatures),
        "YouScryThisTurn" => Some(Cnt::Scried { surveil: false }),
        "YouSurveilThisTurn" => Some(Cnt::Scried { surveil: true }),
        "YouRollThisTurn" => Some(Cnt::Rolls(None)),
        "YouFlipThisTurn" => Some(Cnt::Flips),
        "YouDescendedThisTurn" => Some(Cnt::Descended),
        "YouCastThisGame" => Some(Cnt::CastThisGame),
        "YouCastSameNameThisGame" => Some(Cnt::CastSameNameThisGame),
        "YourCreatureCounteredThisTurn" => Some(Cnt::CreatureCounteredThisTurn),
        "YouCastThisGameNotFromStartingDeck" => Some(Cnt::CastOutsideDeck),
        "LifeYouGainedThisGame" => Some(Cnt::LifeGainedGame),
        "YourStartingDeckSize" => Some(Cnt::StartingDeckSize),
        "YouDrewLastTurn" => Some(Cnt::DrewLastTurn),
        "FinishedEndOfTurnsThisTurn" => Some(Cnt::EndStepsFinished),
        "MaxOppDamageThisTurn" => Some(Cnt::MaxOppDamage),
        "MaxCombatDamageThisTurn" => Some(Cnt::MaxCombatDamage),
        "SingleMaxDamageThisTurn" => Some(Cnt::SingleMaxDamage),
        "CardNumAttacksThisTurn" => Some(Cnt::CardAttacks { game: false }),
        "CardNumAttacksThisGame" => Some(Cnt::CardAttacks { game: true }),
        "LifeYourTeamGainedThisTurn" => Some(Cnt::TeamLifeGained),
        "ManaColorsPaid" => Some(Cnt::AbilityColorsPaid),
        "BloodthirstAmount" => Some(Cnt::Bloodthirst),
        "RememberedWithSharedCardType" => Some(Cnt::RememberedShareType),
        "RegeneratedThisTurn" => Some(Cnt::Regenerated),
        "UnlockedDoors" => Some(Cnt::UnlockedDoors),
        "MaxDistinctOnStack" => Some(Cnt::MaxDistinctOnStack),
        "MaxSameStoredRolls" => Some(Cnt::MaxSameStoredRolls),
        "TriggerRememberAmount" => Some(Cnt::TriggerAmount),
        "TotalTurns" => Some(Cnt::TotalTurns),
        "FinishedUpkeepsThisTurn" => Some(Cnt::UpkeepsFinished),
        "DistinctUnlockedDoors" => Some(Cnt::DistinctUnlockedDoors),
        "YourStartingLibrarySize" => Some(Cnt::StartingLibrary),
        "SearchedLibrary.Opponent" => Some(Cnt::OppsSearchedLibrary),
        // 本回合搭乘过它的生物数
        "ActivatedThisGame" => Some(Cnt::FiredBeforeThisGame),
        "CrewSize" => Some(Cnt::CrewedBy(ValidExpr::parse("Card")?)),
        _ => None,
    };
    if simple.is_some() {
        return Ok(simple);
    }
    let two = |a: &str, b: &str| -> Result<(Box<CountExpr>, Box<CountExpr>), Unsupported> { Ok((Box::new(op(a)?), Box::new(op(b)?))) };
    let sq: Vec<&str> = rest.split('.').collect();
    if sq.len() == 3 {
        let flag = match sq[0] {
            "Blessing" => Some(CFlag::Blessing),
            "Bargain" => Some(CFlag::Bargained),
            "Freerunning" => Some(CFlag::CastWith(crate::decision::AltCast::Freerunning)),
            "Surge" => Some(CFlag::CastWith(crate::decision::AltCast::Surge)),
            s => s.strip_prefix("Presence_").map(|t| ValidExpr::parse(t)).transpose()?.map(CFlag::Presence),
        };
        if let Some(flag) = flag {
            let (then, els) = two(sq[1], sq[2])?;
            return Ok(Some(Cnt::If { flag, then, els }));
        }
        if let Some(n) = sq[0].strip_prefix("IsPrime ") {
            let (then, els) = two(sq[1], sq[2])?;
            return Ok(Some(Cnt::IsPrime { n: Box::new(op(n)?), then, els }));
        }
    }
    // Adamant[_n].Colorless.<真>.<假>（有色的在 card::count_x）
    if let Some(r) = rest.strip_prefix("Adamant") {
        if sq.len() == 4 && sq[1] == "Colorless" {
            let n = match r.split('.').next().and_then(|h| h.strip_prefix('_')) {
                Some(k) => k.parse().map_err(|_| bad())?,
                None => 3,
            };
            let (then, els) = two(sq[2], sq[3])?;
            return Ok(Some(Cnt::If { flag: CFlag::SpentColorless(n), then, els }));
        }
    }
    // 付累积维持时付的这些颜色的法术力点数（`TriggeredPayingMana.B.R`）
    if let Some(cs) = rest.strip_prefix("TriggeredPayingMana.") {
        return Ok(Some(Cnt::GatePaidColors(cs.split('.').map(|c| color(c).map(|c| c.index()).ok_or_else(bad)).collect::<Result<_, _>>()?)));
    }
    if let Some(c) = rest.strip_prefix("ManaPool:") {
        return Ok(Some(Cnt::ManaPoolColor(color(c).ok_or_else(bad)?.index())));
    }
    // 本回合来源符合的非战斗伤害（受伤者不限）
    if let Some(v) = rest.strip_prefix("NonCombatDamageThisTurn ").and_then(|v| v.strip_suffix(" Any")) {
        return Ok(Some(Cnt::NonCombatDamageFrom(ValidExpr::parse(v)?)));
    }
    // 来源选定的颜色里触发它的那张牌有几种（宿主写法要按正在施放的咒语另算，不认）
    if rest == "HasNumChosenColors.TriggeredCard" {
        return Ok(Some(Cnt::ChosenColorsOf(crate::card::ability::Who::Defined(crate::card::ability::Defined::TriggeredCard))));
    }
    // 费用改变里：宿主选定的颜色，正在施放的咒语有几种
    if rest == "HasNumChosenColors.OriginalHost" {
        return Ok(Some(Cnt::HostChosenColors));
    }
    if let Some(v) = rest.strip_prefix("YouRolledThisTurn") {
        return Ok(Some(Cnt::Rolls(Some(v.parse().map_err(|_| bad())?))));
    }
    if sq.len() == 3 && sq[0] == "Random" {
        let (a, b) = two(sq[1], sq[2])?;
        return Ok(Some(Cnt::Random(a, b)));
    }
    if let Some(v) = rest.strip_prefix("Devoured ") {
        return Ok(Some(Cnt::Devoured(ValidExpr::parse(v)?)));
    }
    if let Some(v) = rest.strip_prefix("MostProminentCreatureType ") {
        return Ok(Some(Cnt::MostProminentType(ValidExpr::parse(v)?)));
    }
    if let Some(v) = rest.strip_prefix("SecondMostProminentColor ") {
        return Ok(Some(Cnt::SecondColor(ValidExpr::parse(v)?)));
    }
    if let Some(v) = rest.strip_prefix("MostCardName ") {
        return Ok(Some(Cnt::MostSameName(ValidExpr::parse(v)?)));
    }
    if let Some(v) = rest.strip_prefix("DifferentCounterKinds_") {
        return Ok(Some(Cnt::CounterKinds(ValidExpr::parse(v)?)));
    }
    if let Some(v) = rest.strip_prefix("CountersAddedThisTurn ") {
        let w: Vec<&str> = v.split(' ').collect();
        let [k, by, on] = w.as_slice() else { return Err(bad()) };
        let kind = if *k == "Any" { None } else { Some(CounterKind::parse(k)) };
        let by = match *by {
            "You" => PFilter::You,
            "Player" => PFilter::Any,
            _ => return Err(bad()),
        };
        return Ok(Some(Cnt::CountersAdded { kind, by, on: ValidExpr::parse(on)? }));
    }
    if let Some(v) = rest.strip_prefix("CountersRemovedThisTurn ") {
        let (k, from) = v.split_once(' ').ok_or_else(bad)?;
        let from = if from == "You" { None } else { Some(ValidExpr::parse(from)?) };
        return Ok(Some(Cnt::CountersRemoved { kind: CounterKind::parse(k), from }));
    }
    // (Num|Max)?DamageThisTurn <来源> <受伤者>；TotalDamageThisTurn <来源>（来源自己受的）
    if let Some(v) = rest.strip_prefix("TotalDamageThisTurn ") {
        let src = if v == "Any" { ValidExpr::parse("Card")? } else { ValidExpr::parse(v)? };
        return Ok(Some(Cnt::DamageToSourceFrom(src)));
    }
    for (head, agg, combat) in [("NumCombatDamageThisTurn ", DmgAgg::Sources, Some(true)), ("NumDamageThisTurn ", DmgAgg::Sources, None), ("MaxDamageThisTurn ", DmgAgg::Max, None), ("TopSourceDamageThisTurn ", DmgAgg::TopSource, None), ("DamageThisTurn ", DmgAgg::Sum, None)] {
        if let Some(v) = rest.strip_prefix(head) {
            let (s, t) = v.split_once(' ').ok_or_else(bad)?;
            let source = if s == "Any" { ValidExpr::parse("Card")? } else { ValidExpr::parse(s)? };
            let target = if t == "You" { ValidExpr::parse("You")? } else { ValidExpr::parse(t)? };
            return Ok(Some(Cnt::Damage { agg, combat, source, target }));
        }
    }
    if let Some(v) = rest.strip_prefix("CreaturesAttackedThisTurn ") {
        let valid = ValidExpr::parse(v)?;
        // 数的是进攻过的生物：只写了牌手（`You`）就一张也对不上，判读不懂
        if !valid.allows_cards() {
            return Err(bad());
        }
        return Ok(Some(Cnt::CreaturesAttacked(valid)));
    }
    if let Some(v) = rest.strip_prefix("ThisTurnActivated_") {
        return Ok(Some(Cnt::Activated(act_filter(v).ok_or_else(bad)?)));
    }
    if let Some(v) = rest.strip_prefix("LastTurnEntered_Battlefield_") {
        return Ok(Some(Cnt::LastTurnEntered(ValidExpr::parse(v)?)));
    }
    if let Some(v) = rest.strip_prefix("CastSinceBeginningOfYourLastTurn_") {
        return Ok(Some(Cnt::CastSinceYourLastTurn(ValidExpr::parse(v)?)));
    }
    if let Some(v) = rest.strip_prefix("TotalManaSpent ") {
        return Ok(Some(Cnt::AbilitySpentFrom(ValidExpr::parse(v)?)));
    }
    if let Some(c) = rest.strip_prefix("EachSpentToCast.") {
        let i = match c {
            "C" => crate::mana::ManaPool::COLORLESS,
            c => color(c).ok_or_else(bad)?.index(),
        };
        return Ok(Some(Cnt::SpentEach(i)));
    }
    if let Some(c) = rest.strip_prefix("ChromaInGrave.") {
        return Ok(Some(Cnt::Chroma { of: ChromaOf::YourGraveyard, color: Some(color(c).ok_or_else(bad)?) }));
    }
    if let Some(c) = rest.strip_prefix("ChromaSource.") {
        return Ok(Some(Cnt::Chroma { of: ChromaOf::Source, color: Some(color(c).ok_or_else(bad)?) }));
    }
    if let Some(c) = rest.strip_prefix("TriggeredManaCostDevotion.") {
        return Ok(Some(Cnt::TriggeredManaSymbols(color(c).ok_or_else(bad)?)));
    }
    if let Some(list) = rest.strip_prefix("AbilityYouCtrl ") {
        return Ok(Some(Cnt::KeywordsAmong(list.split(',').map(|k| Keyword::parse_simple(k).ok_or_else(bad)).collect::<Result<_, _>>()?)));
    }
    if let Some(k) = rest.strip_prefix("TotalValue ").filter(|k| KW_MAGNITUDE.contains(&k.trim())) {
        return Ok(Some(Cnt::KwMagnitude(k.trim().to_string())));
    }
    if let Some(v) = rest.strip_prefix("TypesSharedWith ") {
        // 点名写成计数的样子（`ValidExile Card.ExiledWithSource`）
        return Ok(Some(Cnt::TypesSharedWith(Box::new(op(&format!("Count${v}"))?))));
    }
    // Valid<区> 的几个特殊区
    if let Some(v) = rest.strip_prefix("ValidSelf ") {
        let (valid, per) = filter_per(v, qty)?;
        return Ok(Some(Cnt::SelfValid { valid, per }));
    }
    if let Some(v) = rest.strip_prefix("ValidAll ") {
        let (valid, per) = filter_per(v, qty)?;
        return Ok(Some(Cnt::AllCards { valid, per }));
    }
    if let Some(v) = rest.strip_prefix("LastStateBattlefieldWithFallback ").or_else(|| rest.strip_prefix("LastStateBattlefield ")) {
        let (valid, per) = filter_per(v, qty)?;
        return Ok(Some(Cnt::CastBoard { valid, per }));
    }
    if let Some(v) = rest.strip_prefix("LastStateGraveyardWithFallback ").or_else(|| rest.strip_prefix("LastStateGraveyard ")) {
        let (valid, per) = filter_per(v, qty)?;
        return Ok(Some(Cnt::CastGrave { valid, per }));
    }
    Ok(None)
}

fn act_filter(v: &str) -> Option<ActFilter> {
    let rest = v.strip_prefix("Activated")?;
    let mut f = ActFilter::default();
    for p in rest.strip_prefix('.').unwrap_or("").split('+').filter(|p| !p.is_empty()) {
        // 嵌在里面的筛选用 ~ 代替 +
        if let Some(t) = p.strip_prefix("IsTargeting Valid ") {
            f.targeting = Some(ValidExpr::parse(&t.replace('~', "+")).ok()?);
            continue;
        }
        match p {
            "YouCtrl" => f.you = true,
            "Loyalty" => f.loyalty = true,
            "Cycling" => f.cycling = true,
            "Exhaust" => f.exhaust = true,
            "Artifact" => f.artifact = true,
            "Equip" => f.equip = true,
            "Planeswalker" => f.planeswalker = true,
            "PowerUp" => f.power_up = true,
            "Unearth" => f.unearth = true,
            z => f.zone = Some(zone(z.strip_prefix("inZone")?)?),
        }
    }
    Some(f)
}

/// `Exiled$`、`Revealed$` 这类点名头（不是 `Count$`）。返回 None 表示不归这里。
pub fn parse_head(kind: &str, rest: &str, own: Option<usize>, last: Option<usize>, op: Op, qty: &dyn Fn(&str) -> Result<Qty, Unsupported>) -> Result<Option<CountExpr>, Unsupported> {
    use crate::card::ability::{Defined, Who};
    use crate::card::effects::flow::MemRef;
    let bad = || Unsupported(format!("计数 {kind}${rest}"));
    let paid = match kind {
        "Exiled" => Some(PaidKind::Exiled),
        "Revealed" => Some(PaidKind::Revealed),
        "Tapped" => Some(PaidKind::Tapped),
        _ => None,
    };
    if let Some(kind) = paid {
        return Ok(Some(cnt(Cnt::Paid { kind, qty: qty(rest)? })));
    }
    let player_set = |k: &str| -> Result<Option<PSet>, Unsupported> {
        Ok(Some(match k {
            "Players" | "" => PSet::All,
            "Opponents" | "RegisteredOpponents" => PSet::Opponents,
            "PropertyYou" => PSet::You,
            "HasLost" => PSet::Lost,
            "NonActive" => PSet::NonActive,
            "Other" | "DefinedRegistered.Other" => PSet::Others,
            "DefinedPlayer.PlayerUID_RelativePlayerUID" => PSet::Relative,
            k => {
                // 点名的牌手以外的（`DefinedNonTargetedController`）
                if let Some(d) = k.strip_prefix("DefinedNon") {
                    // 条件比较里拿不到目标位：目标的操控者按整项目标取
                    let who = match (d, own.or(last)) {
                        ("TargetedController", None) => Who::Defined(Defined::Mem(MemRef::Controller(Box::new(MemRef::Targeted)))),
                        _ => crate::card::effects::flow::parse_any_defined(d, own, last)?,
                    };
                    return Ok(Some(PSet::Except(who)));
                }
                if let Some(p) = k.strip_prefix("Property") {
                    match pprop(p, op)? {
                        Some(p) => PSet::With(Box::new(p)),
                        None => return Ok(None),
                    }
                } else if let Some(d) = k.strip_prefix("Defined") {
                    PSet::Defined(crate::card::effects::flow::parse_any_defined(d, own, last)?)
                } else {
                    match crate::card::effects::flow::parse_any_defined(k, own, last) {
                        Ok(w) => PSet::Defined(w),
                        Err(_) => return Ok(None),
                    }
                }
            }
        }))
    };
    let players = |set: PSet| -> Result<Option<CountExpr>, Unsupported> {
        // 生命并列最高的人数
        if rest == "TiedForHighestLife" {
            let most = CountExpr::Players { set: crate::card::count::PlayerSet::All, qty: crate::card::count::PlayerQty::Highest(Box::new(crate::card::count::PlayerQty::Life)) };
            return Ok(Some(cnt(Cnt::PlayersWhere { set, qty: PQty::Base(crate::card::count::PlayerQty::Life), cmp: Cmp::Eq, rhs: Amount::Expr(Box::new(most)) })));
        }
        if let Some(p) = rest.strip_prefix("HasProperty") {
            return Ok(pprop(p, op)?.map(|prop| cnt(Cnt::PlayersWith { set, prop })));
        }
        if let Some(c) = rest.strip_prefix("Condition") {
            let (head, q) = c.split_once(' ').ok_or_else(bad)?;
            let (cmp, rhs) = if head.is_empty() { (Cmp::Ge, Amount::Fixed(1)) } else { (Cmp::parse(&head[..2]).ok_or_else(bad)?, rhs_amount(&head[2..], op)?) };
            let Some(qty) = pqty(q, op)? else { return Ok(None) };
            // 右边相对每位牌手取值（「他起始生命的一半」）：两边都对这位牌手取，比差值
            if !head.is_empty() && relative(&op(&head[2..])?) {
                let lhs = cnt(Cnt::PlayersQty { set: PSet::You, qty, agg: PAgg::Sum });
                let diff = CountExpr::Math(Box::new(lhs), crate::card::count::MathOp::Minus(Box::new(op(&head[2..])?)));
                return Ok(Some(cnt(Cnt::PlayersWhere { set, qty: PQty::Expr(Box::new(diff)), cmp, rhs: Amount::Fixed(0) })));
            }
            return Ok(Some(cnt(Cnt::PlayersWhere { set, qty, cmp, rhs })));
        }
        let (agg, q) = if let Some(q) = rest.strip_prefix("Highest") {
            (PAgg::Highest, q)
        } else if let Some(q) = rest.strip_prefix("Lowest") {
            (PAgg::Lowest, q)
        } else {
            (PAgg::Sum, rest)
        };
        if q == "Amount" && agg == PAgg::Sum {
            return Ok(Some(cnt(Cnt::PlayersQty { set, qty: PQty::Base(crate::card::count::PlayerQty::Amount), agg })));
        }
        Ok(pqty(q, op)?.map(|qty| cnt(Cnt::PlayersQty { set, qty, agg })))
    };
    if let Some(k) = kind.strip_prefix("PlayerCount") {
        let Some(set) = player_set(k)? else { return Ok(None) };
        return players(set);
    }
    match kind {
        // 目标上的牌手的量
        "TargetedPlayer" | "TargetedController" | "TriggeredPlayer" | "TriggeredCardController" | "TriggeredActivator" | "TriggeredDefendingPlayer" => {
            let who = match kind {
                "TargetedController" => match own.or(last) {
                    Some(i) => Who::Defined(Defined::TargetedController(i)),
                    None => Who::Defined(Defined::Mem(MemRef::Controller(Box::new(MemRef::Targeted)))),
                },
                "TriggeredActivator" => Who::Defined(Defined::TriggeredPlayer),
                k => crate::card::effects::flow::parse_any_defined(k, own, last)?,
            };
            return players(PSet::Defined(who));
        }
        "TriggerObjectsAttackers" | "TriggerObjectsCards" | "TriggerObjectsSources" => {
            let who = Who::Defined(Defined::Mem(MemRef::TriggerRemembered));
            return Ok(Some(CountExpr::Of { who, qty: qty(rest)? }));
        }
        // 掷骰触发的「掷出的结果」也记在触发数量里（一次掷好几颗的，取触发时那一颗）
        "TriggerCount" if matches!(rest, "DamageAmount" | "LifeAmount" | "ScryNum" | "Result") => return Ok(Some(cnt(Cnt::TriggerAmount))),
        "TriggerCountMax" if rest == "Result" => return Ok(Some(cnt(Cnt::TriggerMax))),
        "TriggerCount" if rest == "ScryBottom" => return Ok(Some(cnt(Cnt::ScryBottom))),
        // 被攻击的牌手（Defenders 只收这次战斗真被攻击的，取其中的牌手）
        "TriggeredPlayersAttackedTarget" | "TriggeredPlayersDefenders" if rest == "Amount" => return Ok(Some(cnt(Cnt::PlayersAttackedInTrigger))),
        "TriggeredSpellAbility" if rest == "TimesKicked" => return Ok(Some(cnt(Cnt::TriggeredSpellKicked))),
        "TriggeredSpellAbility" if rest == "NumTimesChoseMode" => return Ok(Some(cnt(Cnt::TriggeredSpellModes))),
        "TriggeredSpellAbility>TargetedObjects" if rest == "Amount" => return Ok(Some(cnt(Cnt::TriggeredSpellTargets(None)))),
        "TriggerObjectsSpellAbilityTargets" => {
            let v = rest.strip_prefix("Valid ").ok_or_else(bad)?;
            return Ok(Some(cnt(Cnt::TriggeredSpellTargets(Some(ValidExpr::parse(v)?)))));
        }
        "TriggerObjectsCurrentCastSpells" => {
            let v = rest.strip_prefix("Valid ").ok_or_else(bad)?;
            return Ok(Some(cnt(Cnt::CastUpToTrigger(ValidExpr::parse(v)?))));
        }
        "SpellTargeted" => {
            let who = crate::card::effects::flow::parse_any_defined("Targeted", own, last)?;
            return Ok(Some(CountExpr::Of { who, qty: qty(rest)? }));
        }
        "ReplacedCardLKI" => return Ok(Some(CountExpr::Of { who: Who::Defined(Defined::ReplacedCard), qty: qty(rest)? })),
        "DungeonsCompleted" => {
            let name = rest.strip_prefix("Valid Card.named").ok_or_else(bad)?;
            return Ok(Some(cnt(Cnt::DungeonCompleted(name.to_string()))));
        }
        // 收集的证据＝作费用放逐的牌
        "Collected" => return Ok(Some(cnt(Cnt::Paid { kind: PaidKind::Exiled, qty: qty(rest)? }))),
        "TriggeredExploited" => return Ok(Some(CountExpr::Of { who: Who::Defined(Defined::TriggeredCard), qty: qty(rest)? })),
        "TriggeredCardLKI" => return Ok(Some(CountExpr::Of { who: Who::Defined(Defined::TriggeredCard), qty: qty(rest)? })),
        // 放指示物触发里被放的那个对象
        "TriggeredObject" => return Ok(Some(CountExpr::Of { who: Who::Defined(Defined::TriggeredCard), qty: qty(rest)? })),
        // 触发它的伤害的受伤者
        "CardTriggeredTarget" => return Ok(Some(CountExpr::Of { who: Who::Defined(Defined::TriggeredTarget), qty: qty(rest)? })),
        // 吞噬触发里触发它的就是被吞噬的那个生物
        "TriggeredDevoured" => return Ok(Some(CountExpr::Of { who: Who::Defined(Defined::TriggeredCard), qty: qty(rest)? })),
        // 以涌现施放时作费用牺牲的那个生物（记在付费的牺牲里）
        "Emerged" => return Ok(Some(CountExpr::Of { who: crate::card::effects::flow::parse_any_defined("Sacrificed", own, last)?, qty: qty(rest)? })),
        "TriggeredPlayersTargets" if rest == "Amount" => return Ok(Some(cnt(Cnt::TriggerPlayersHit))),
        // 起动时选的目标里符合的（起动费用的减免）
        "AllTargeted" if rest == "CardManaCost" => return Ok(Some(cnt(Cnt::OwnTargetsManaValue))),
        "AllTargeted" => {
            let v = rest.strip_prefix("Valid ").ok_or_else(bad)?;
            return Ok(Some(cnt(Cnt::OwnTargets(Some(ValidExpr::parse(v)?)))));
        }
        "TargetedObjectsDistinct" => {
            let v = match rest {
                "Amount" => None,
                r => Some(ValidExpr::parse(r.strip_prefix("Valid ").ok_or_else(bad)?)?),
            };
            return Ok(Some(cnt(Cnt::OwnTargets(v))));
        }
        // 本回合搭乘过来源的生物里符合条件的
        "Crewed" => {
            let v = rest.strip_prefix("Valid ").ok_or_else(bad)?;
            return Ok(Some(cnt(Cnt::CrewedBy(ValidExpr::parse(v)?))));
        }
        "TargetedByTarget" => {
            let v = rest.strip_prefix("Valid ").ok_or_else(bad)?;
            let who = crate::card::effects::flow::parse_any_defined("Targeted", own, last)?;
            return Ok(Some(cnt(Cnt::TargetsOfTargeted { who, valid: ValidExpr::parse(v)? })));
        }
        // 触发它的那张牌本回合受到的伤害里来源符合的
        "TriggeredCard" if rest.starts_with("TotalDamageThisTurn ") => {
            let v = &rest["TotalDamageThisTurn ".len()..];
            return Ok(Some(cnt(Cnt::DamageToFrom { who: Who::Defined(Defined::TriggeredCard), source: ValidExpr::parse(v)? })));
        }
        _ => {}
    }
    // 点名对象上的几种新量
    if let Some(c) = rest.strip_prefix("ChromaSource") {
        let who = crate::card::effects::flow::parse_any_defined(kind, own, last)?;
        let color = match c.strip_prefix('.') {
            Some(c) => Some(color(c).ok_or_else(bad)?),
            None if c.is_empty() => None,
            None => return Err(bad()),
        };
        return Ok(Some(cnt(Cnt::Chroma { of: ChromaOf::Who(who), color })));
    }
    if let Some(v) = rest.strip_prefix("AttachedTo ") {
        let who = crate::card::effects::flow::parse_any_defined(kind, own, last)?;
        return Ok(Some(cnt(Cnt::AttachedTo { who, valid: ValidExpr::parse(v)? })));
    }
    Ok(None)
}

/// 取值要看「相对的那位牌手」的表达式。
fn relative(e: &CountExpr) -> bool {
    match e {
        CountExpr::Math(inner, _) => relative(inner),
        CountExpr::Cnt(c) => matches!(c.as_ref(), Cnt::PlayersQty { set: PSet::Relative, .. }),
        _ => false,
    }
}

fn rhs_amount(s: &str, op: Op) -> Result<Amount, Unsupported> {
    Ok(match op(s)? {
        CountExpr::Num(n) => Amount::Fixed(n),
        CountExpr::Simple(a) => a,
        e => Amount::Expr(Box::new(e)),
    })
}

fn cnt(c: Cnt) -> CountExpr {
    CountExpr::Cnt(Box::new(c))
}

/// 牌手性质。
fn pprop(p: &str, op: Op) -> Result<Option<PProp>, Unsupported> {
    let bad = || Unsupported(format!("计数 HasProperty{p}"));
    Ok(Some(match p {
        "wasDealtDamageThisTurn" => PProp::DealtDamage { combat: None, by: None },
        "wasDealtCombatDamageThisTurn" => PProp::DealtDamage { combat: Some(true), by: None },
        "wasDealtNonCombatDamageThisTurn" => PProp::DealtDamage { combat: Some(false), by: None },
        "wasDealtNonCombatDamageLastTurn" => PProp::NonCombatDamagedLastTurn,
        "IsCorrupted" => PProp::Corrupted,
        "hasFewerCreaturesInPlayThanYou" => PProp::FewerCreaturesThanYou,
        "withMoreCreaturesThanYou" => PProp::MoreCreaturesThanYou,
        "attackedYouTheirLastTurn" => PProp::AttackedYouLastTurn,
        "attackedYouTheirCurrentTurn" => PProp::AttackedYouThisTurn,
        "BeenAttackedThisCombat" => PProp::AttackedThisCombat,
        "You" => PProp::You,
        "Opponent" => PProp::Opponent,
        "IsRememberedOrController" => PProp::RememberedOrController,
        p => {
            if let Some(r) = p.strip_prefix("wasDealtCombatDamageThisTurnBy ") {
                // `<来源> GE1`：至少一个符合的来源
                let v = r.strip_suffix(" GE1").ok_or_else(bad)?;
                return Ok(Some(PProp::DealtDamage { combat: Some(true), by: Some(ValidExpr::parse(v)?) }));
            }
            if let Some(r) = p.strip_prefix("controls") {
                return Ok(Some(PProp::Controls(ValidExpr::parse(r)?)));
            }
            if let Some(r) = p.strip_prefix("lifeLT") {
                return Ok(Some(PProp::LifeLt(rhs_amount(r, op)?)));
            }
            if let Some(r) = p.strip_prefix("withAtLeast").and_then(|r| r.strip_suffix("MoreLandsThanYou")) {
                return Ok(Some(PProp::MoreLandsThanYou(r.parse().map_err(|_| bad())?)));
            }
            // HasCardsIn<区>_<筛选>_<比较>
            for (head, z) in [("HasCardsInHand_", Zone::Hand), ("HasCardsInGraveyard_", Zone::Graveyard), ("HasCardsInLibrary_", Zone::Library)] {
                if let Some(r) = p.strip_prefix(head) {
                    let (v, c) = r.rsplit_once('_').ok_or_else(bad)?;
                    if c.len() < 3 {
                        return Err(bad());
                    }
                    let cmp = Cmp::parse(&c[..2]).ok_or_else(bad)?;
                    let rhs = rhs_amount(&c[2..], op)?;
                    return Ok(Some(PProp::CardsIn { zone: z, valid: ValidExpr::parse(v)?, cmp, rhs }));
                }
            }
            // 其余照牌手筛选的写法认（`lifeGTX`、`hasInitiative`、`isMonarch`、`IsRememberedOrController`……）
            if let Ok(v) = ValidExpr::parse(&format!("Player.{p}")) {
                if v.is_players_only() {
                    return Ok(Some(PProp::Valid(v)));
                }
            }
            return Ok(None);
        }
    }))
}

/// 牌手身上的量：先试现成的，再试这一批新增的。
fn pqty(s: &str, op: Op) -> Result<Option<PQty>, Unsupported> {
    let q = match s {
        "OpponentsAttackedThisTurn" => PQty::OpponentsAttacked { combat: false },
        "OpponentsAttackedThisCombat" => PQty::OpponentsAttacked { combat: true },
        "LifeLostLastTurn" => PQty::LifeLostLastTurn,
        "DamageToOppsThisTurn" => PQty::DamageToOpps,
        "DomainPlayer" => PQty::Domain,
        "CreaturesInPlay" => PQty::CreaturesInPlay,
        "LandsInGraveyard" => PQty::LandsInGraveyard,
        "SpellsCastThisTurn" => PQty::SpellsCastThisTurn,
        "LifeStartedThisTurnWith" => PQty::LifeAtTurnStart,
        "NonCombatDamageDealtThisTurn" => PQty::NonCombatDamageTaken,
        "SacrificedPermanentTypesThisTurn" => PQty::SacrificedTypes,
        "RingTemptedYou" => PQty::RingTempted,
        "BeenDealtCombatDamageSinceLastTurn" => PQty::CombatDamagedSinceLastTurn,
        "NumPowerSurgeLands" => PQty::UntappedLandsAtTurnStart,
        // 速度（牌手那一块，card::seat）
        "Speed" => PQty::Expr(Box::new(op("Count$YourSpeed")?)),
        "TotalCommanderCastFromCommandZone" => PQty::Expr(Box::new(op("Count$TotalCommanderCastFromCommandZone")?)),
        "StartingLife" => PQty::Expr(Box::new(op("Count$YourStartingLife")?)),
        s => {
            if let Some(r) = s.strip_prefix("ThisTurnEntered_") {
                return Ok(Some(PQty::Expr(Box::new(op(&format!("Count$ThisTurnEntered_{r}"))?))));
            }
            if let Some(r) = s.strip_prefix("Valid") {
                if let Some((zs, v)) = r.split_once(' ') {
                    if !zs.is_empty() {
                        let zones = zs.split(',').map(zone).collect::<Option<Vec<_>>>().ok_or_else(|| Unsupported(format!("计数 {s}")))?;
                        return Ok(Some(PQty::ValidIn { zones, valid: ValidExpr::parse(v)? }));
                    }
                }
            }
            match crate::card::count::player_qty_pub(s) {
                Ok(q) => PQty::Base(q),
                Err(_) => return Ok(None),
            }
        }
    };
    Ok(Some(q))
}

impl Cnt {
    pub fn shift(&mut self, offset: usize) {
        let fix = |w: &mut crate::card::ability::Who| {
            use crate::card::ability::{Defined, Who};
            match w {
                Who::Slot(i) | Who::Defined(Defined::TargetedController(i) | Defined::TargetedOwner(i)) => *i += offset,
                _ => {}
            }
        };
        match self {
            Cnt::If { then, els, .. } | Cnt::Random(then, els) => {
                then.shift(offset);
                els.shift(offset);
            }
            Cnt::IsPrime { n, then, els } => {
                n.shift(offset);
                then.shift(offset);
                els.shift(offset);
            }
            Cnt::Chroma { of: ChromaOf::Who(w), .. } | Cnt::AttachedTo { who: w, .. } => fix(w),
            Cnt::PlayersWith { set: PSet::Defined(w) | PSet::Except(w), .. } | Cnt::PlayersWhere { set: PSet::Defined(w) | PSet::Except(w), .. } | Cnt::PlayersQty { set: PSet::Defined(w) | PSet::Except(w), .. } => fix(w),
            Cnt::ChosenColorsOf(w) | Cnt::TargetsOfTargeted { who: w, .. } | Cnt::DamageToFrom { who: w, .. } => fix(w),
            Cnt::TypesSharedWith(e) => e.shift(offset),
            _ => {}
        }
        if let Cnt::PlayersWhere { qty: PQty::Expr(e), .. } | Cnt::PlayersQty { qty: PQty::Expr(e), .. } = self {
            e.shift(offset);
        }
    }
}

/// 一组牌上取的量（这一批新增的）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum CntQty {
    /// 生物类别种数（千变算全部）
    CreatureTypes,
    /// 鹏洛客类别种数
    PlaneswalkerTypes,
    /// 永久物类别种数（神器、生物、结界、地、鹏洛客、战役）
    PermanentTypes,
    /// 两色组合数（多色牌的颜色两两成对，去重）
    ColorPairs,
    /// 施放它时付的法术力里，来源符合条件的点数
    ManaSpentFrom(ValidExpr),
    /// 某个关键字的数值之和（毒性 1、武士道 2……）
    KwMagnitude(String),
    /// 本回合造成／受到的伤害
    DamageDone,
    DamageReceived,
    /// 超类别、类别、子类别总数
    AllTypes,
    /// 都符合取前一个数，否则后一个（`CardMulticolor.4.2`）
    IfAll { valid: ValidExpr, then: i32, els: i32 },
    /// 基础力量（可复制值里的力量，不算指示物与效果）
    BasePower,
    BaseToughness,
    /// 这个指挥官从命令区施放过几次
    CommanderCasts,
    /// 本回合受到的超出致命的伤害
    ExcessReceived,
    /// 地类别种数（基本与非基本，`Remembered$LandType`）
    LandTypes,
    /// 非基本的地类别种数（沙漠、洞窟、闸门……，`$NonBasicLandType`）
    NonBasicLandTypes,
}

pub fn parse_qty(s: &str) -> Result<Option<CntQty>, Unsupported> {
    let bad = || Unsupported(format!("计数 {s}"));
    Ok(Some(match s {
        "CreatureType" => CntQty::CreatureTypes,
        "PlaneswalkerType" => CntQty::PlaneswalkerTypes,
        "CardTypesPermanent" => CntQty::PermanentTypes,
        "DifferentColorPair" => CntQty::ColorPairs,
        "TotalDamageDoneByThisTurn" => CntQty::DamageDone,
        "TotalDamageReceivedThisTurn" => CntQty::DamageReceived,
        "AllTypes" => CntQty::AllTypes,
        "CardBasePower" => CntQty::BasePower,
        "CardBaseToughness" => CntQty::BaseToughness,
        "CommanderCastFromCommandZone" => CntQty::CommanderCasts,
        "ExcessDamageReceivedThisTurn" => CntQty::ExcessReceived,
        "LandType" => CntQty::LandTypes,
        "NonBasicLandType" => CntQty::NonBasicLandTypes,
        s => {
            if let Some(v) = s.strip_prefix("CastTotalManaSpent ") {
                return Ok(Some(CntQty::ManaSpentFrom(ValidExpr::parse(v)?)));
            }
            if let Some(k) = s.strip_prefix("TotalValue ").filter(|k| KW_MAGNITUDE.contains(&k.trim())) {
                return Ok(Some(CntQty::KwMagnitude(k.trim().to_string())));
            }
            if let Some(r) = s.strip_prefix("CardMulticolor.") {
                let (a, b) = r.split_once('.').ok_or_else(bad)?;
                let (Ok(then), Ok(els)) = (a.parse(), b.parse()) else { return Err(bad()) };
                return Ok(Some(CntQty::IfAll { valid: ValidExpr::parse("Card.MultiColor")?, then, els }));
            }
            return Ok(None);
        }
    }))
}

/// 条件名（`Condition$ …`）的这一批：都折成「数值 ≥ 1」，取值在 crate::count::history。
pub fn named_condition(c: &str) -> Option<crate::card::ability::Condition> {
    use crate::card::ability::Condition;
    let flag = |f: CFlag| Condition::Compare {
        amount: Amount::Expr(Box::new(cnt(Cnt::If { flag: f, then: Box::new(CountExpr::Num(1)), els: Box::new(CountExpr::Num(0)) }))),
        cmp: Cmp::Ge,
        n: 1,
    };
    let more = |f: crate::card::count::turn_stats::Flag| Condition::Compare {
        amount: Amount::Expr(Box::new(CountExpr::More(Box::new(crate::card::count::turn_stats::MoreCount::If { flag: f, then: Box::new(CountExpr::Num(1)), els: Box::new(CountExpr::Num(0)) })))),
        cmp: Cmp::Ge,
        n: 1,
    };
    Some(match c {
        "Bargain" => Condition::Kw(crate::card::keyword::rare::KwCond::Bargained),
        // 命运时刻：你的生命不多于 5
        "FatefulHour" => Condition::Compare { amount: Amount::YourLife, cmp: Cmp::Le, n: 5 },
        "Foretold" => flag(CFlag::CastWith(crate::decision::AltCast::Foretold)),
        "Surge" => flag(CFlag::CastWith(crate::decision::AltCast::Surge)),
        "Revolt" => more(crate::card::count::turn_stats::Flag::Revolt),
        "Night" => more(crate::card::count::turn_stats::Flag::Night),
        // 凶猛：你操控力量不小于 4 的生物
        "Ferocious" => Condition::Present { valid: ValidExpr::parse("Creature.YouCtrl+powerGE4").ok()?, cmp: Cmp::Ge, n: 1 },
        "AttackedPlayerWithMostLife" => flag(CFlag::AttackedMostLife),
        "AttackerHasUnattackedOpp" => flag(CFlag::UnattackedOpponent),
        // 进化：进场的生物力量或防御力比来源大
        "Evolve" => flag(CFlag::Evolve),
        // 案件已破解（起动条件「Solved —」）
        "Solved" => Condition::DefinedCount {
            who: crate::card::ability::Who::Defined(crate::card::ability::Defined::Itself),
            valid: ValidExpr::parse("Card.IsSolved").ok()?,
            cmp: Cmp::Ge,
            n: 1,
        },
        // 现在是额外回合
        "ExtraTurn" => flag(CFlag::ExtraTurn),
        // 起动触发它的那条异能时付了生命／牺牲了永久物
        "LifePaid" => flag(CFlag::ActivationPaid(PaidWhat::Life)),
        "Sacrificed" => flag(CFlag::ActivationPaid(PaidWhat::Sacrificed)),
        _ => return None,
    })
}

/// `ConditionDefined$` 配变量的比较：点名里符合的个数与变量比。
pub fn defined_compare(who: crate::card::ability::Who, valid: ValidExpr, c: &str, svars: &std::collections::BTreeMap<String, String>) -> Result<crate::card::ability::Condition, Unsupported> {
    let (cmp, rhs) = crate::card::count::turn_stats::parse_cmp(c, svars)?;
    let count = Amount::Expr(Box::new(CountExpr::Of { who, qty: Qty::Valid(valid) }));
    Ok(crate::card::count::turn_stats::compare(count, cmp, rhs))
}
