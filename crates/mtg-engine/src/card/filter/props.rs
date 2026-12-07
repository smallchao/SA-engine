//! 筛选条件的长尾写法（card/filter/valid.rs 的补充）：所在区、带变量的比较、指示物、对局史（本回合进场、怎么施放的、
//! 受过伤、被谁放逐……）、结附与战斗关系、同名同类。这里只解析；对着局面判断在 crate::filter::props。
//!
//! `cmcLEX` 里的 X 是这张牌的 SVar。筛选解析的入口没有带 SVar，编译一张牌（一面）时由 [`SvarScope`] 挂上，
//! 解析到变量时去查；没挂（运行时拼的固定写法）就判不认识。

use std::cell::RefCell;
use std::collections::BTreeMap;

use serde::Serialize;

use crate::card::ability::{Amount, Who};
use crate::card::effects::flow::parse_any_defined;
use crate::card::keyword::Keyword;
use crate::card::filter::valid::{Base, Cmp, Prop, ValidExpr};
use crate::card::{CounterKind, Supertype};
use crate::mana::Color;
use crate::state::Zone;

thread_local! {
    static SVARS: RefCell<Vec<BTreeMap<String, String>>> = const { RefCell::new(Vec::new()) };
}

/// 编译一面牌期间挂着它的 SVar 表（离开作用域自动摘下）。
pub struct SvarScope(());

impl SvarScope {
    pub fn enter(svars: &BTreeMap<String, String>) -> SvarScope {
        SVARS.with(|s| s.borrow_mut().push(svars.clone()));
        SvarScope(())
    }
}

impl Drop for SvarScope {
    fn drop(&mut self) {
        SVARS.with(|s| {
            s.borrow_mut().pop();
        });
    }
}

/// 数字，或当前这张牌的 SVar。
pub fn var_amount(s: &str) -> Option<Amount> {
    let s = s.trim();
    if let Ok(n) = s.parse::<i32>() {
        return Some(Amount::Fixed(n));
    }
    let svars = SVARS.with(|st| st.borrow().last().cloned())?;
    // 直接写的计数式（`powerLTTriggeredCard$CardPower`，Warzone Duplicator「力量小于它」）
    if s.contains('$') {
        return Amount::parse(s, &svars).ok();
    }
    // 结算时才写进来的数（`ExcessSVar$ X`，Brazen Boarding「法术力值等于超出的伤害」）也认
    if !svars.contains_key(s) && !crate::card::effects::params::is_stored_name(s) {
        return None;
    }
    Amount::parse(s, &svars).ok()
}

/// 这张牌的筛选里用 with／without 查这句整句「关键字」（有就当标记关键字认，见 `Keyword::Marker`）。
pub fn marker_checked(text: &str) -> bool {
    text.contains(' ') && SVARS.with(|st| st.borrow().last().is_some_and(|sv| sv.values().any(|v| v.contains(&format!("with{text}")) || v.contains(&format!("without{text}")))))
}

/// 这张牌的效果会给出这句整句「关键字」（筛选里的 with／without 据此当标记关键字查）。
pub fn marker_granted(text: &str) -> bool {
    text.contains(' ') && SVARS.with(|st| st.borrow().last().is_some_and(|sv| sv.values().any(|v| v.contains(&format!("Keywords$ {text}")) || v.contains(&format!("KW$ {text}")))))
}

/// 比较的对象：攻防、法术力值……
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Stat {
    Power,
    Toughness,
    Cmc,
    /// 攻防之和
    TotalPT,
    NumColors,
    /// 牌类别个数
    NumTypes,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum FProp {
    /// 此刻能按时机施放它（假如有优先权；`CouldCastTiming`）：可以按法术速度施放，或它是瞬间／有闪现；有迅速结算的咒语在堆叠上时不行
    CouldCastTiming,
    /// 最后已知在这个区（离场的看离开前）
    InZone(Zone),
    /// 此刻真在这个区
    InRealZone(Zone),
    /// 数值比较，右边是变量或选过的数
    Stat { stat: Stat, cmp: Cmp, rhs: Amount },
    /// 两个数值互比（攻击力小于防御力……）
    StatVs(Stat, Cmp, Stat),
    /// 奇偶
    Odd(Stat, bool),
    Counters { kind: CounterKind, cmp: Cmp, n: Amount },
    HasCounters,
    /// 神器、传奇或传奇以外的史迹（700.6）
    Historic,
    /// 有「启动引擎！」（702.179，卡面 `K:Start your engines`，不是 Keyword）
    StartYourEngines,
    /// 拥有者牌库里从顶往下第一张符合的牌就是它（`TopLibrary_Creature`、`TopLibrary_Creature.withoutFlying`）
    TopOfLibrary(Box<crate::card::filter::valid::ValidExpr>),
    /// 有一个生物类别是「你牌库里的生物牌中最多的」（并列都算；炼金 Faceless Agent）
    MostProminentTypeInLibrary,
    /// 边框颜色（`BorderColorSilver`……）：看牌的印次，见 [`crate::card::Border`]
    Border(crate::card::Border),
    /// 在来源选过的扇区里（`ChosenSector`）；和来源不在同一扇区（`DifferentSector`），见 keywords/sectors.rs
    ChosenSector,
    DifferentSector,
    Permanent,
    /// 亡命之徒：刺客、佣兵、海盗、浪客、邪术师
    Outlaw,
    /// 队伍：僧侣、浪客、战士、法术师
    Party,
    MonoColor,
    AllColors,
    /// 有灵气结附
    Enchanted,
    /// 有装备
    Equipped,
    /// 是结附着东西的灵气
    Enchanting,
    Equipping,
    /// 被改动：有指示物、被装备、或被它操控者的灵气结附（700.9）
    Modified,
    /// 结附在来源上
    AttachedToSource,
    /// 结附在符合条件的对象上
    AttachedTo(ValidExpr),
    /// 本回合进入现在的区；带区就是本回合进了那个区（`ThisTurnEntered_Graveyard`）
    EnteredThisTurn(Option<Zone>),
    /// 本回合从某区进入现在的区
    EnteredFrom(Zone),
    /// 以咒语施放出来的；可限定施放的区、施放者是你、从自己（Your）／别人（Their）的区
    WasCast { from: Option<Zone>, by_you: bool, whose: Option<bool> },
    /// 是其操控者起始套牌里的牌（`!fromStartingDeck`：Actualize 认的咒语，crate::digital）
    FromStartingDeck,
    /// 本回合受过伤害
    WasDealtDamage,
    /// 本回合受过来源（或点名的对象、或符合条件的来源）的伤害
    DamagedBy(Option<DamageFrom>),
    /// 本回合对来源造成过伤害
    DamagedSource,
    /// 本回合造成过伤害（对任何东西／对你／对你的对手）
    DealtDamage(DealtTo),
    /// 被来源放逐的（ExiledWith）；`effect`：看效果对象的来源
    ExiledWithSource { effect: bool },
    FaceDown,
    FaceUp,
    /// 阻挡着来源／被来源阻挡／被阻挡了
    BlockingSource,
    BlockedBySource,
    Blocked,
    /// 进攻着你；独自进攻
    AttackingYou,
    AttackingAlone,
    /// 本回合进攻过／在它操控者上一回合进攻过
    AttackedThisTurn,
    /// 你本回合在它上面放过指示物（La Forge, Thoughtful as Ever）
    CounterPutByYouThisTurn,
    /// 这场战斗里征召过一个生物
    EnlistedThisCombat,
    /// 这张牌的法术力费用能用这条异能付的法术力付掉（`CanPayManaCost`，Illusionary Mask 的 X）
    CanPayManaCost,
    /// 触发这条异能的那个咒语能指定它为目标（`CanBeTargetedByTriggeredSpellAbility`）
    CanBeTargetedByTriggeredSpell,
    AttackedLastTurn,
    /// 本回合阻挡过
    BlockedThisTurn,
    HasXCost,
    /// 与来源（或点名的对象）有共同的生物类别
    SharesCreatureType(Option<Who>),
    /// 与来源（或点名的对象）同名
    SameName(Option<Who>),
    /// 与点名的对象有共同的牌类别／颜色
    SharesCardType(Who),
    SharesColor(Who),
    /// 与任一牌手的牌库顶那张有共同的牌类别（`sharesCardTypeWith EachTopLibrary`，Skybreen）
    SharesCardTypeWithTopOfLibraries,
    /// 没有异能（第 6 层之后）
    NoAbilities,
    /// 有这一类关键字（带参数的也算，只看种类）
    HasKind(Keyword),
    /// 攻击力最大（最小）的生物之一；可限定在谁操控的里面比
    Extreme { stat: Stat, least: bool, among: Option<Who> },
    /// 主人坟场顶那张（或最顶的生物牌、最底那张）
    TopGraveyard,
    TopGraveyardCreature,
    BottomGraveyard,
    /// 是正在结算的咒语或异能的目标
    TargetedBy,
    /// 已声名
    Renowned,
    /// 名字是……
    Named(String),
    /// 不是来源选过的牌
    NotChosenCard,
    /// 冒险者牌
    AdventureCard,
    /// 以点名的对象为参照（`Remembered.sameName`：与记住的牌同名）：有一个参照对象让这些属性都成立
    Rel { who: Who, props: Vec<Prop> },
    /// 是正在结算那一项的目标之一
    DefinedTargeted,
    /// 阻挡着触发它的进攻生物
    BlockingTriggeredAttacker,
    /// 延缓中
    Suspended,
    /// 以跃迁施放过、跃迁放逐在放逐区里的
    Warped,
    /// 以这种替代方式施放出来的（脱逃、奇观、汹涌……）
    CastWith(crate::decision::AltCast),
    /// 被逼战
    Goaded,
    /// 有基本地类别
    HasBasicLandType,
    /// 有法术力异能
    HasManaAbility,
    /// 本回合抓到／弃掉的牌
    DrawnThisTurn,
    DiscardedThisTurn,
    /// 这次战斗进攻过（离开战斗也算）
    AttackedThisCombat,
    /// 阻挡着／被……阻挡：对象是点名的（记住的）
    BlockingWho(Who),
    BlockedByWho(Who),
    /// 与某些区里的牌同名；`yours`：只看你的（坟场）
    SameNameIn { zones: Vec<Zone>, yours: bool },
    /// 本回合才受现操控者操控
    FirstTurnControlled,
    /// 本回合施放的
    ThisTurnCast,
    /// 被预示的（或以预示施放的）
    Foretold,
    /// 就是点名的那个对象之一
    IsWho(Who),
    /// 双面牌
    DoubleFaced,
    /// 本回合进攻过你
    AttackedYouThisTurn,
    /// 正在进攻你或你的鹏洛客
    AttackingYouOrYourPw,
    /// 本回合被阻挡过；本回合被来源阻挡过
    GotBlockedThisTurn,
    BlockedBySourceThisTurn,
    /// 有非法术力的起动式异能
    HasNonManaActivated,
    /// 被符合条件的灵气结附
    EnchantedByValid(ValidExpr),
    /// 贴着符合筛选的东西（`AttachedBy Communicator`：灵气、武具、工事都算）
    AttachedByValid(ValidExpr),
    /// 进攻着符合条件的牌手（进攻鹏洛客算它的操控者）
    AttackingPlayer(ValidExpr),
    /// 常规效果参数这一块加的属性（card::fxp）
    Fxp(Box<crate::card::effects::params::FxpProp>),
    /// 本回合开始时是未横置的
    StartedTurnUntapped,
    /// 自你上一个维持步骤以来进攻或阻挡过
    FoughtSinceYourUpkeep,
    /// 是以来源的掘穴放逐的
    Delved,
    /// 是恩惠
    Boon,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum DamageFrom {
    Who(Who),
    Valid(ValidExpr),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum DealtTo {
    Any,
    You,
    Opponent,
}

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

fn who(s: &str) -> Option<Who> {
    parse_any_defined(s.trim(), None, None).ok()
}

/// `powerLTX`、`cmcEQChosen`：比较符 + 右边的量。
fn stat_cmp(stat: Stat, rest: &str) -> Option<FProp> {
    if rest.len() < 3 {
        return None;
    }
    let (c, rhs) = rest.split_at(2);
    let cmp = Cmp::parse(c)?;
    let rhs = match rhs {
        "Chosen" => Amount::Expr(Box::new(crate::card::count::CountExpr::ChosenNumber)),
        r => var_amount(r)?,
    };
    Some(FProp::Stat { stat, cmp, rhs })
}

/// 卡牌的属性（`Card.<这一段>`）。认不出返回 None。
pub fn parse(p: &str, base: &Base) -> Option<FProp> {
    let _ = base;
    for (prefix, stat) in [("power", Stat::Power), ("toughness", Stat::Toughness), ("cmc", Stat::Cmc), ("totalPT_", Stat::TotalPT), ("numColors", Stat::NumColors), ("numTypes", Stat::NumTypes)] {
        if let Some(rest) = p.strip_prefix(prefix) {
            match rest {
                "LTtoughness" if stat == Stat::Power => return Some(FProp::StatVs(Stat::Power, Cmp::Lt, Stat::Toughness)),
                "GTtoughness" if stat == Stat::Power => return Some(FProp::StatVs(Stat::Power, Cmp::Gt, Stat::Toughness)),
                "Even" => return Some(FProp::Odd(stat, false)),
                "Odd" => return Some(FProp::Odd(stat, true)),
                // 行侣条件的写法：除以二余几（`cmcM20` 偶数、`cmcM21` 奇数）
                "M20" => return Some(FProp::Odd(stat, false)),
                "M21" => return Some(FProp::Odd(stat, true)),
                _ => {}
            }
            if let Some(f) = stat_cmp(stat, rest) {
                return Some(f);
            }
        }
    }
    if p == "CouldCastTiming" {
        return Some(FProp::CouldCastTiming);
    }
    if p == "equalPT" {
        return Some(FProp::StatVs(Stat::Power, Cmp::Eq, Stat::Toughness));
    }
    // 也有在区名前空一格的写法（`inRealZone Graveyard`）
    if let Some(z) = p.strip_prefix("inZone") {
        return zone(z.trim()).map(FProp::InZone);
    }
    if let Some(z) = p.strip_prefix("inRealZone") {
        return zone(z.trim()).map(FProp::InRealZone);
    }
    // counters_GE1_P1P1、counters_EQ0_TIME
    if let Some(rest) = p.strip_prefix("counters_") {
        let (cmp_n, kind) = rest.split_once('_')?;
        if cmp_n.len() < 3 || kind.contains('_') {
            return None;
        }
        let (c, n) = cmp_n.split_at(2);
        return Some(FProp::Counters { kind: CounterKind::parse(kind), cmp: Cmp::parse(c)?, n: var_amount(n)? });
    }
    if let Some(rest) = p.strip_prefix("ThisTurnEnteredFrom_") {
        return zone(rest).map(FProp::EnteredFrom);
    }
    if let Some(rest) = p.strip_prefix("ThisTurnEntered_") {
        return zone(rest).map(|z| FProp::EnteredThisTurn(Some(z)));
    }
    if p == "fromStartingDeck" {
        return Some(FProp::FromStartingDeck);
    }
    if let Some(rest) = p.strip_prefix("wasCast") {
        // wasCast、wasCastByYou、wasCastFromYourHandByYou、wasCastFromExile、wasCastFromTheirHand
        let (rest, by_you) = match rest.strip_suffix("ByYou") {
            Some(r) => (r, true),
            None => (rest, false),
        };
        if rest.is_empty() {
            return Some(FProp::WasCast { from: None, by_you, whose: None });
        }
        let z = rest.strip_prefix("From")?;
        let (z, whose) = if let Some(z) = z.strip_prefix("Your") {
            (z, Some(true))
        } else if let Some(z) = z.strip_prefix("Their") {
            (z, Some(false))
        } else {
            (z, None)
        };
        return Some(FProp::WasCast { from: Some(zone(z)?), by_you, whose });
    }
    if let Some(rest) = p.strip_prefix("DamagedBy") {
        return Some(FProp::DamagedBy(match rest.strip_prefix(' ') {
            None if rest.is_empty() => None,
            None => return None,
            Some(r) => Some(match who(r) {
                Some(w) => DamageFrom::Who(w),
                None => DamageFrom::Valid(ValidExpr::parse(r).ok()?),
            }),
        }));
    }
    if let Some(rest) = p.strip_prefix("AttachedBy ") {
        return ValidExpr::parse(rest).ok().map(FProp::AttachedByValid);
    }
    if let Some(rest) = p.strip_prefix("EnchantedBy ") {
        return ValidExpr::parse(rest).ok().map(FProp::EnchantedByValid);
    }
    if let Some(rest) = p.strip_prefix("attacking ") {
        let v = ValidExpr::parse(rest).ok()?;
        return v.is_players_only().then_some(FProp::AttackingPlayer(v));
    }
    if let Some(rest) = p.strip_prefix("AttachedTo ") {
        return ValidExpr::parse(rest).ok().map(FProp::AttachedTo);
    }
    if let Some(rest) = p.strip_prefix("sharesCreatureTypeWith") {
        return match rest.strip_prefix(' ') {
            None if rest.is_empty() => Some(FProp::SharesCreatureType(None)),
            Some(r) => who(r).map(|w| FProp::SharesCreatureType(Some(w))),
            None => None,
        };
    }
    if let Some(r) = p.strip_prefix("sharesNameWith ") {
        let zones = match r {
            "YourGraveyard" | "Graveyard" => Some(vec![Zone::Graveyard]),
            "Battlefield" => Some(vec![Zone::Battlefield]),
            _ => None,
        };
        if let Some(zones) = zones {
            return Some(FProp::SameNameIn { zones, yours: r.starts_with("Your") });
        }
    }
    if let Some(rest) = p.strip_prefix("sharesNameWith") {
        return match rest.strip_prefix(' ') {
            None if rest.is_empty() => Some(FProp::SameName(None)),
            Some(r) => who(r).map(|w| FProp::SameName(Some(w))),
            None => None,
        };
    }
    if p == "sharesCardTypeWith EachTopLibrary" {
        return Some(FProp::SharesCardTypeWithTopOfLibraries);
    }
    if let Some(r) = p.strip_prefix("sharesCardTypeWith ") {
        return who(r).map(FProp::SharesCardType);
    }
    if let Some(r) = p.strip_prefix("SharesColorWith ") {
        return who(r).map(FProp::SharesColor);
    }
    if let Some(name) = p.strip_prefix("named") {
        if name.is_empty() {
            return None;
        }
        return Some(FProp::Named(name.replace(';', ",").replace('_', " ")));
    }
    for (prefix, least) in [("greatestPower", false), ("leastPower", true), ("leastToughness", true), ("greatestToughness", false)] {
        if let Some(rest) = p.strip_prefix(prefix) {
            let stat = if prefix.ends_with("Power") { Stat::Power } else { Stat::Toughness };
            let among = match rest.strip_prefix("ControlledBy") {
                None if rest.is_empty() => None,
                Some(w) => Some(who(w)?),
                None => return None,
            };
            return Some(FProp::Extreme { stat, least, among });
        }
    }
    if let Some(k) = p.strip_prefix("hasKeyword") {
        return keyword_kind(k).map(FProp::HasKind);
    }
    if p == "MostProminentCreatureTypeInLibrary" {
        return Some(FProp::MostProminentTypeInLibrary);
    }
    if let Some(rest) = p.strip_prefix("TopLibrary_") {
        return crate::card::filter::valid::ValidExpr::parse(rest).ok().map(|v| FProp::TopOfLibrary(Box::new(v)));
    }
    if p == "withStart your engines" {
        return Some(FProp::StartYourEngines);
    }
    if let Some(k) = p.strip_prefix("with") {
        if Keyword::parse_simple(k).is_none() {
            return keyword_kind(k).map(FProp::HasKind);
        }
    }
    if let Some(b) = p.strip_prefix("BorderColor") {
        use crate::card::Border;
        return Some(FProp::Border(match b {
            "Black" => Border::Black,
            "White" => Border::White,
            "Silver" => Border::Silver,
            "Gold" => Border::Gold,
            _ => return None,
        }));
    }
    Some(match p {
        "HasCounters" => FProp::HasCounters,
        "ChosenSector" => FProp::ChosenSector,
        "DifferentSector" => FProp::DifferentSector,
        "Historic" => FProp::Historic,
        "Permanent" => FProp::Permanent,
        "Outlaw" => FProp::Outlaw,
        "Party" => FProp::Party,
        "MonoColor" => FProp::MonoColor,
        "AllColors" => FProp::AllColors,
        "enchanted" => FProp::Enchanted,
        "equipped" => FProp::Equipped,
        "enchanting" => FProp::Enchanting,
        "equipping" => FProp::Equipping,
        "modified" => FProp::Modified,
        "Attached" => FProp::AttachedToSource,
        "ThisTurnEntered" => FProp::EnteredThisTurn(None),
        "wasDealtDamageThisTurn" => FProp::WasDealtDamage,
        "Damaged" => FProp::DamagedSource,
        "dealtDamageThisTurn" => FProp::DealtDamage(DealtTo::Any),
        "dealtDamageToYouThisTurn" => FProp::DealtDamage(DealtTo::You),
        "dealtDamageToOppThisTurn" => FProp::DealtDamage(DealtTo::Opponent),
        "ExiledWithSource" | "ExiledWithSourceLKI" => FProp::ExiledWithSource { effect: false },
        "ExiledWithEffectSource" => FProp::ExiledWithSource { effect: true },
        "faceDown" => FProp::FaceDown,
        "faceUp" => FProp::FaceUp,
        "blockingSource" => FProp::BlockingSource,
        "blockedBySource" | "blockedBySourceLKI" => FProp::BlockedBySource,
        "blocked" => FProp::Blocked,
        "attackingYou" => FProp::AttackingYou,
        "attackingAlone" => FProp::AttackingAlone,
        "attackedThisTurn" => FProp::AttackedThisTurn,
        "CounterAddedThisTurnByYou" => FProp::CounterPutByYouThisTurn,
        "enlistedThisCombat" => FProp::EnlistedThisCombat,
        "CanPayManaCost" => FProp::CanPayManaCost,
        "CanBeTargetedByTriggeredSpellAbility" => FProp::CanBeTargetedByTriggeredSpell,
        "attackedLastTurn" => FProp::AttackedLastTurn,
        "blockedThisTurn" => FProp::BlockedThisTurn,
        "hasXCost" => FProp::HasXCost,
        "sameName" => FProp::SameName(None),
        "NoAbilities" => FProp::NoAbilities,
        "TopGraveyard" => FProp::TopGraveyard,
        "TopGraveyardCreature" => FProp::TopGraveyardCreature,
        "BottomGraveyard" => FProp::BottomGraveyard,
        "targetedBy" => FProp::TargetedBy,
        "IsRenowned" => FProp::Renowned,
        "nonChosenCard" => FProp::NotChosenCard,
        "AdventureCard" => FProp::AdventureCard,
        "NotDefinedTargeted" => return None,
        "DefinedTargeted" => FProp::DefinedTargeted,
        "blockingTriggeredAttacker" => FProp::BlockingTriggeredAttacker,
        "suspended" => FProp::Suspended,
        "warped" => FProp::Warped,
        "escaped" => FProp::CastWith(crate::decision::AltCast::Escape),
        "spectacle" => FProp::CastWith(crate::decision::AltCast::Spectacle),
        "surged" => FProp::CastWith(crate::decision::AltCast::Surge),
        "blitzed" => FProp::CastWith(crate::decision::AltCast::Blitz),
        "dashed" => FProp::CastWith(crate::decision::AltCast::Dash),
        "evoked" => FProp::CastWith(crate::decision::AltCast::Evoke),
        "prowled" => FProp::CastWith(crate::decision::AltCast::Prowl),
        "madness" => FProp::CastWith(crate::decision::AltCast::Madness),
        "IsGoaded" => FProp::Goaded,
        "hasABasicLandType" => FProp::HasBasicLandType,
        "hasManaAbility" => FProp::HasManaAbility,
        "DrawnThisTurn" => FProp::DrawnThisTurn,
        "DiscardedThisTurn" => FProp::DiscardedThisTurn,
        "attackedThisCombat" => FProp::AttackedThisCombat,
        "CostContainsX" => FProp::HasXCost,
        "firstTurnControlled" => FProp::FirstTurnControlled,
        "ThisTurnCast" => FProp::ThisTurnCast,
        "blockingRemembered" => FProp::BlockingWho(who("Remembered")?),
        "blockedByRemembered" | "blockedRemembered" => FProp::BlockedByWho(who("Remembered")?),
        "sharesCardTypeWith" => FProp::SharesCardType(who("Self")?),
        "foretold" => FProp::Foretold,
        "DoubleFaced" => FProp::DoubleFaced,
        "attackedYouThisTurn" => FProp::AttackedYouThisTurn,
        "attackingYouOrYourPW" => FProp::AttackingYouOrYourPw,
        "gotBlockedThisTurn" => FProp::GotBlockedThisTurn,
        "blockedBySourceThisTurn" => FProp::BlockedBySourceThisTurn,
        "hasNonManaActivatedAbility" => FProp::HasNonManaActivated,
        "greatestCMC_Creature" => FProp::Extreme { stat: Stat::Cmc, least: false, among: None },
        "blockedThisCombat" => FProp::Blocked,
        // 就是触发它的那张（进攻者、来源）
        "TriggeredCard" => FProp::IsWho(who("TriggeredCard")?),
        "TriggeredCards" => FProp::IsWho(who("TriggeredCards")?),
        "TriggeredAttacker" => FProp::IsWho(who("TriggeredAttacker")?),
        "TriggeredSource" => FProp::IsWho(who("TriggeredSource")?),
        // 被攻击的鹏洛客／战役（`Valid Planeswalker.TriggeredDefender`）
        "TriggeredDefender" => FProp::IsWho(who("TriggeredDefender")?),
        "NotDefinedTriggeredCard" => return None,
        "startedTheTurnUntapped" => FProp::StartedTurnUntapped,
        "attackedOrBlockedSinceYourLastUpkeep" => FProp::FoughtSinceYourUpkeep,
        "delved" => FProp::Delved,
        _ => return None,
    })
}

/// `withCycling`、`hasKeywordFlash`：只看关键字的种类。
pub fn keyword_kind(k: &str) -> Option<Keyword> {
    if let Some(kw) = Keyword::parse_simple(k) {
        return Some(kw);
    }
    let cost = crate::card::cost::Cost::default();
    Some(match k {
        "Cycling" => Keyword::Cycling(cost),
        "Flashback" => Keyword::Flashback(cost),
        "Kicker" => Keyword::Kicker(cost),
        "Ward" => Keyword::Ward(cost),
        "Madness" => Keyword::Madness(cost),
        "Unearth" => Keyword::Unearth(cost),
        "Foretell" => Keyword::Foretell(cost),
        "Echo" => Keyword::Echo(cost),
        "Ninjutsu" => Keyword::Ninjutsu(cost),
        "Evoke" => Keyword::Evoke(cost),
        "Dash" => Keyword::Dash(cost),
        "Blitz" => Keyword::Blitz(cost),
        "Escape" => Keyword::Escape(cost),
        "Buyback" => Keyword::Buyback(cost),
        "Miracle" => Keyword::Miracle(cost),
        "Equip" => Keyword::Equip(cost),
        "Toxic" => Keyword::Toxic(0),
        "Poisonous" => Keyword::Poisonous(0),
        "Bushido" => Keyword::Bushido(0),
        "Rampage" => Keyword::Rampage(0),
        "Afflict" => Keyword::Afflict(0),
        "Afterlife" => Keyword::Afterlife(0),
        "Annihilator" => Keyword::Annihilator(0),
        "Renown" => Keyword::Renown(0),
        "Bloodthirst" => Keyword::Bloodthirst(0),
        "Frenzy" => Keyword::Frenzy(0),
        "Vanishing" => Keyword::Vanishing(0),
        "Fading" => Keyword::Fading(0),
        "Suspend" => Keyword::Suspend(0, cost),
        "Cumulative upkeep" => Keyword::CumulativeUpkeep(cost),
        "TypeCycling" => Keyword::TypeCycling(ValidExpr { alts: vec![] }, cost),
        _ => return None,
    })
}

/// 筛选的开头不是类别的写法：`Legendary`（超类别）、`Historic`、`Other`、小写的 `card`。
pub fn parse_head(h: &str) -> Option<(Base, Vec<Prop>)> {
    let sup = |s| Some((Base::Card, vec![Prop::Supertype(s)]));
    match h {
        "Legendary" => sup(Supertype::Legendary),
        "Snow" => sup(Supertype::Snow),
        "Basic" => sup(Supertype::Basic),
        "card" => Some((Base::Card, vec![])),
        "Self" => Some((Base::Card, vec![Prop::Itself])),
        // 咒语或异能的来源（成为目标的触发里 `ValidSource$ SpellAbility.OppCtrl`）
        "SpellAbility" => Some((Base::Card, vec![])),
        "EnchantedBy" => Some((Base::Card, vec![Prop::EnchantedBy])),
        "Other" => Some((Base::Card, vec![Prop::Other])),
        "Historic" | "Outlaw" | "Party" => Some((Base::Card, vec![Prop::F(Box::new(parse(h, &Base::Card)?))])),
        // 法术力的用途限制「只能用来付含 {X} 的费用」
        "CostContainsX" => Some((Base::Card, vec![Prop::F(Box::new(FProp::HasXCost))])),
        // 宿主（Unstable）：类别行上的 Host，我们记成子类别
        "Host" => Some((Base::Subtype("Host".into()), vec![])),
        // 恩惠（命令区里的效果对象）
        "Boon" => Some((Base::Card, vec![Prop::F(Box::new(FProp::Boon))])),
        _ => None,
    }
}

/// 当参照对象用的开头：`Remembered`、`Targeted`、`TriggeredCard`……
pub fn rel_head(h: &str) -> Option<Who> {
    let name = match h {
        "Triggered" => "TriggeredCard",
        "Remembered" | "RememberedLKI" | "Imprinted" | "ImprintedLKI" | "Targeted" | "TargetedCard" | "TriggeredCard" | "TriggeredCardLKICopy" | "ChosenCard" | "Enchanted" | "Equipped"
        | "ParentTarget" | "ReplacedCard" | "Sacrificed" | "Discarded" | "EffectSource" | "TriggeredAttacker" | "TriggeredBlocker" | "TriggeredTarget" => h,
        _ => return None,
    };
    who(name)
}

/// 颜色名带 Source 后缀（`RedSource`：作为伤害来源时的颜色）当颜色看。
pub fn source_color(p: &str) -> Option<Color> {
    let c = p.strip_suffix("Source")?;
    Some(match c {
        "White" => Color::W,
        "Blue" => Color::U,
        "Black" => Color::B,
        "Red" => Color::R,
        "Green" => Color::G,
        _ => return None,
    })
}
