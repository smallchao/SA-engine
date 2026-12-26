//! 筛选条件与点名的续补（card/filter/valid.rs、card/filter/props.rs、card/seat.rs 之外的写法）：
//! 牌手属性（中毒、生命比较、操控几个某物、最多最少、被谁攻击或伤害过……）、
//! 牌的特征与对局史（蜕变成巨、被怀疑、转化过、搭乘驭乘、基础攻防、带某关键字、费用写法、最常见颜色……）、
//! 点名（以牌手为头再按牌手属性筛、「除了某人以外的对手」……）。这里只解析；对着局面判断在 crate::filter::players_defined。

use serde::Serialize;

use crate::card::ability::{Amount, Defined, Who};
use crate::card::filter::props::{var_amount, FProp, Stat};
use crate::card::effects::flow::{parse_any_defined, MemRef};
use crate::card::keyword::Keyword;
use crate::card::filter::valid::{Base, Cmp, Prop, ValidExpr};
use crate::card::{CardType, CounterKind, Unsupported};
use crate::mana::Color;
use crate::state::Zone;

/// 牌手身上可比的量。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum PStat {
    Life,
    CardsInHand,
    Permanents,
    /// 操控的某类永久物（牌类别或子类别）
    Type(String),
    /// 坟场里的生物牌
    CreaturesInYard,
    /// 速度（没有速度算 0）
    Speed,
}

/// 伤害从哪来。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum DmgBy {
    Any,
    Source,
    Valid(ValidExpr),
}

/// 伤害打到哪。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum DealtTo {
    Any,
    Player,
    You,
    Creature,
}

/// 阻挡关系的另一方：符合条件的，或点名的。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum BlockRef {
    Valid(ValidExpr),
    Who(Who),
}

/// 施放时的情形（`CastSa Spell.…`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum CastSa {
    ManaSpent(Cmp, i32),
    /// 付的法术力里有来自财宝（`treasure`）或神器的
    ManaFrom { treasure: bool },
    Alt(crate::decision::AltCast),
    /// 凭来源的「你可以施放」许可施放的
    MayPlaySource,
}

/// 一起挑的几张牌之间的约束。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum GroupRule {
    DifferentNames,
    SameName,
    /// 有共同的颜色
    SameColor,
    /// 有共同的牌类别
    SharedCardType,
    /// 是你坟场里符合条件的牌里最上面的那几张
    TopOfGraveyard,
    /// 这几张合起来至少有 n 种牌类别（`withTypesGE4`）
    TypesAtLeast(u8),
}

/// 有用途限制的法术力能付什么（`RestrictValid$`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum PayFor {
    /// 施放咒语（同一写法里别的属性看那个咒语）
    Spell,
    /// 起动异能（别的属性看异能的来源）
    Activated,
    /// 起动装备异能
    Equip,
    /// 职业升级
    ClassLevel,
    /// 强化（Power-up）
    PowerUp,
    /// 翻面（变身、显化）
    TurnFaceUp,
    /// 预示
    Foretell,
    /// 开房间的门
    Unlock,
    /// 除了施放非神器咒语，什么都行
    NotNonArtifactSpell,
    /// 除了从手上施放咒语，什么都行
    NotSpellFromHand,
    /// 不是施放咒语
    NotSpell,
    /// 费用里有 {X} 的咒语或异能
    WithX,
    /// 费用里有 {C} 的咒语或异能
    WithC,
    /// 什么都能付，只是不能付通用法术力（付费规划不拿它付通用）
    NoGeneric,
    /// 只能付累积维持
    CumulativeUpkeep,
}

/// 法术力的用途限制：`Spell.Artifact,Activated.Creature+inZoneBattlefield,Static.isTurnFaceUp,CantCastNonArtifactSpells`。
/// 每种写法都带一个 [`PayFor`]，付费时按「在付什么」来判；其余属性照常看咒语或异能来源。
pub fn parse_restrict(s: &str) -> Result<ValidExpr, Unsupported> {
    let bad = || Unsupported(format!("法术力用途 {s}"));
    let mut alts = Vec::new();
    for part in split_alts(s) {
        let part = part.trim();
        let (head, rest) = match part.split_once('.') {
            Some((h, r)) => (h, Some(r)),
            None => (part, None),
        };
        let (kind, props): (PayFor, Option<&str>) = match (head, rest) {
            ("Spell", r) => (PayFor::Spell, r),
            ("Activated", Some("Equip")) => (PayFor::Equip, None),
            ("Activated", Some("ClassLevelUp")) => (PayFor::ClassLevel, None),
            ("Activated", Some("PowerUp")) => (PayFor::PowerUp, None),
            ("Activated", r) => (PayFor::Activated, r),
            ("Static", Some(r)) => {
                let (k, more) = match r.split_once('+') {
                    Some((k, m)) => (k, Some(m)),
                    None => (r, None),
                };
                let kind = match k {
                    "isTurnFaceUp" | "MorphUp" | "ManifestUp" => PayFor::TurnFaceUp,
                    "Foretelling" => PayFor::Foretell,
                    "Unlock" => PayFor::Unlock,
                    _ => return Err(bad()),
                };
                (kind, more)
            }
            ("CantCastNonArtifactSpells", None) => (PayFor::NotNonArtifactSpell, None),
            ("CantCastSpellFromHand", None) => (PayFor::NotSpellFromHand, None),
            ("nonSpell", None) => (PayFor::NotSpell, None),
            ("CostContainsX", None) => (PayFor::WithX, None),
            ("CostContainsC", None) => (PayFor::WithC, None),
            ("CantPayGenericCosts", None) => (PayFor::NoGeneric, None),
            ("CumulativeUpkeep", None) => (PayFor::CumulativeUpkeep, None),
            _ => return Err(bad()),
        };
        let mut v = ValidExpr::parse(&match props {
            Some(p) => format!("Card.{p}"),
            None => "Card".to_string(),
        })?;
        let mut alt = v.alts.remove(0);
        alt.props.insert(0, x(XProp::PayFor(kind)));
        alts.push(alt);
    }
    Ok(ValidExpr { alts })
}

/// `EACH Forest & Plains`：各找一张（每类一张，挑的牌要能一一对上各类）。
/// 编成各类写法的并集，每种写法带上它属于第几类；数量与对应关系在搜寻那里判。
pub fn parse_each(groups: &str) -> Result<ValidExpr, Unsupported> {
    let mut alts = Vec::new();
    for (i, g) in groups.split(" & ").enumerate() {
        for mut alt in ValidExpr::parse(g.trim())?.alts {
            alt.props.insert(0, x(XProp::EachGroup(i as u8)));
            alts.push(alt);
        }
    }
    Ok(ValidExpr { alts })
}

/// 比名字的范围。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum NameScope {
    /// 战场上符合条件的
    Battlefield(ValidExpr),
    /// 你操控的别的永久物
    OtherYourBattlefield,
    YourGraveyard,
    /// 本回合施放过的咒语
    CastThisTurn,
}

/// 起动式异能的种类。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum ActKind {
    TapCost,
    Exhaust,
    /// 任何起动式异能（法术力异能也算）
    Any,
    /// 除了正在起动的这条以外还有别的起动式异能
    Other,
}

/// 灵气能结附的对象从哪来。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum EnchantTarget {
    Source,
    EquippedBySource,
    Remembered,
}

/// 一群牌手。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum XPlayers {
    /// 点名的（牌就算它的操控者）
    Who(Who),
    /// 你的对手里不是点名的那些
    OppNot(Who),
    /// 所有牌手里不是点名的那些
    Not(Who),
    /// 点名的那些牌手的对手
    OppOf(Who),
    /// 你与你的队友
    NonOpponent,
    /// 本回合被点名的那些对象造成过战斗伤害的牌手（`Player.wasDealtCombatDamageThisCombatBy ParentTarget`）
    DealtCombatDamageBy(Who),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum XProp {
    // 牌
    /// 已蜕变成巨（701.37b）
    Monstrous,
    /// 被怀疑（701.60）
    Suspected,
    /// 已驾驭
    Harnessed,
    /// 能转化（是转化双面牌、不是面朝下、没被禁止转化）
    CanTransform,
    /// 案件已破解
    Solved,
    /// 已预备
    Prepared,
    /// 与来源结成一队进攻
    BandedWithSource,
    /// 本回合被磨进坟场（`surveil`：刺探放进坟场）
    Milled { surveil: bool },
    /// 本回合横置作威逼（exert）
    Exerted,
    /// 地城（命令区里）
    IsDungeon,
    /// 转化双面牌背面朝上
    Transformed,
    /// 本回合为来源横置作搭乘（`saddle`：驭乘）的费用；`by_source`：反过来，是来源横置来搭乘它
    TappedFor { saddle: bool, by_source: bool },
    /// 基础攻防（第 7b 层之前）比较
    BaseStat { toughness: bool, cmp: Cmp, rhs: Amount },
    /// 印着的起始忠诚比较（`baseLoyaltyEQX`）；不是鹏洛客就不成立
    BaseLoyalty { cmp: Cmp, rhs: Amount },
    /// 攻击力与基础攻击力比
    PowerVsBase(Cmp),
    /// 脚本里写着这个关键字（编进别处的也算）
    KwName(String),
    /// 有某地行
    Landwalk(String),
    /// 灵气能结附的是这种写法（「结附生物」）
    EnchantIs(ValidExpr),
    NoName,
    /// 法术力费用正好是 {n}（没有法术力费用的不算）
    ManaCostExactly(u32),
    CostsHybrid,
    CostsPhyrexian,
    /// 法术力费用里有这种颜色的符号
    CostHasColor(Color),
    /// 法术力费用与点名的对象相同
    ManaCostSame(Who),
    /// 这种颜色是全场永久物里最常见的（并列也算）
    MostProminent(Color),
    /// 几个属性都成立（`Other.YouOwn` 这种用点连起来的）
    All(Vec<Prop>),
    /// 阻挡着来源所结附（装备）的那个生物
    BlockingHost,
    /// 阻挡着符合条件的进攻生物
    BlockingValid(ValidExpr),
    /// 独自阻挡（全场只有它一个阻挡者）
    BlockingAlone,
    /// 与来源攻击同一个对象
    AttackingSame,
    AttackingBattle,
    AttackedBattleThisTurn,
    /// 这次战斗进攻了，且进攻生物的总数满足比较
    AttackersThisCombat(Cmp, i32),
    /// 攻击力比触发它的进攻生物小
    LessPowerThanAttacker,
    LessPowerThanBlocker,
    /// 本回合打过架
    Fought,
    /// 本回合阻挡过（`by`：被……阻挡过）符合条件的生物
    BlockedThisTurn { by: bool, other: BlockRef },
    /// 自你上次维持以来阻挡过或被阻挡过
    BlockedSinceYourUpkeep,
    /// 与来源阻挡同一个进攻生物
    SharesBlocking,
    /// 造成过伤害：`game` 本局（否则本回合）、`combat` 限战斗或非战斗
    DealtDamage { game: bool, combat: Option<bool>, to: DealtTo },
    /// 受过伤害：`by_source` 限来源造成的
    WasDealtCard { game: bool, combat: Option<bool>, by_source: bool },
    /// 被来源的剥削牺牲了
    Exploited,
    Unearthed,
    /// 由来源产生的衍生物
    CreatedBySource,
    /// 本回合起动过忠诚异能
    ActivatedLoyalty,
    TurnedFaceUpThisTurn,
    /// 本回合进了你的手（施放出去的咒语看它在手里时那个对象）
    EnteredYourHandThisTurn,
    /// 在你上个回合结束之后进的战场
    EnteredSinceYourLastTurn,
    /// 在你的操控下进的战场
    EnteredUnderYou,
    /// 由你（你操控的来源）放逐的
    ExiledByYou,
    /// 你本回合最后抓的那张（还在手上）
    LastDrawn,
    /// 本回合施放的第几个咒语
    NthSpellThisTurn(usize),
    /// 就是来源那张实体牌（换过区也算）
    SameCardAsSource,
    /// 本回合被放上过指示物（`by_you`：由你放的）
    CountersReceived { kind: CounterKind, cmp: Cmp, n: i32, by_you: bool },
    /// 施放时付的法术力点数比较
    ManaSpent(Cmp, i32),
    /// 以咒语施放，施放时……
    CastSa(CastSa),
    /// 是堆叠上指定符合条件目标的咒语
    IsTargeting(ValidExpr),
    /// 堆叠上的 X 比较
    XCost(Cmp, i32),
    AttachedToWho(Who),
    /// 被符合条件（或点名）的装备装备着
    EquippedByValid(ValidExpr),
    EquippedByWho(Who),
    /// 被来源（工事）强化着
    FortifiedBy,
    /// 这张灵气能结附：来源、被来源装备的生物、来源记住的
    CanEnchant(EnchantTarget),
    /// 能被来源（灵气）结附
    CanBeEnchantedBySource,
    /// 拥有者是被来源（诅咒）结附的牌手
    EnchantedPlayerOwn,
    OwnerDoesntControl,
    /// 它的操控者操控的符合条件的永久物个数比较
    CtrlControls { valid: ValidExpr, cmp: Cmp, n: i32 },
    /// 它的操控者操控的地与你比
    CtrlLandsVsYou(Cmp),
    /// 在主人坟场里位于来源之上（`directly`：紧挨着）
    Above { directly: bool },
    /// 主人牌库底那张（或符合条件的里最底那张）
    BottomLibrary(Option<ValidExpr>),
    /// 主人坟场顶的 n 张之一
    TopGraveyardN(usize),
    /// 你坟场里攻击力最大的生物牌之一
    YardGreatestPower,
    /// 战场上法术力值最小的非地永久物之一
    LowestCmc,
    /// 战场上（可限谁操控的）某类永久物里法术力值最大的之一
    GreatestCmc { kind: Option<ValidExpr>, among: Option<Who> },
    /// 来源记住的牌里法术力值最大（最小）的之一
    RememberedCmc { least: bool },
    /// 战役的守护者：是你的对手（`None`），或是点名的牌手
    Protector(Option<Who>),
    /// 与全场最常见的颜色（之一）同色
    SharesProminentColor,
    /// 与点名的对象里别的（不是它自己的）某个同色（`color`）或有共同牌类别
    SharesWithOther { color: bool, who: Who },
    /// 与本回合最近施放的咒语同色
    SharesColorWithLastCast,
    /// 与起动正在结算的这条异能时付的法术力同色（`ActivationColor`；无色的不算颜色）
    SharesColorWithActivationMana,
    /// 与触发它的那次横置产的法术力同色（`TriggeredProduced`）
    SharesColorWithProduced,
    /// 法术力值与点名的对象之一相同
    SharesCmc(Who),
    /// 与来源（或点名的对象）同一个操控者／拥有者
    SameController(Option<Who>),
    SameOwner(Option<Who>),
    /// 与来源有共同的永久物类别
    SharesPermanentType,
    /// 与点名的对象全部都有共同的生物类别
    SharesCreatureTypeWithAll(Who),
    /// 与战场上符合条件的地有共同的地类别
    SharesLandType(ValidExpr),
    /// 与这些牌同名（`negate`：不同名）
    ShareName { scope: NameScope, negate: bool },
    /// 能产某色（None＝无色）法术力
    CanProduce(Option<Color>),
    /// 能产与来源相同种类的法术力
    CanProduceSameAs,
    /// 本回合受过超出致命的伤害
    WasDealtExcess,
    /// 施放时付了协力
    PaidTeamwork,
    /// 值得（雷神之锤）：红或白的传奇生物，不是恶棍
    Worthy,
    /// 与你操控的某个永久物同色
    ColorsYouCtrl,
    /// 恰好两色且互为敌对色
    EnemyColors,
    /// 与带这个关键字的对象（来源）同色：作「帽子（从它的各颜色）」用
    SharesColorWithSource,
    /// 是咒语的复制品
    CopiedSpell,
    /// 相位离开中（可限某类别）
    PhasedOut(Option<CardType>),
    /// 名字与被来源（诅咒）结附的牌手身上的诅咒都不同
    NameNotOnEnchantedPlayer,
    /// 有非基本地的地类别
    NonBasicLandType,
    /// 有某种起动式异能
    HasActivated(ActKind),
    /// 是指定牌手为目标的咒语
    IsTargetingPlayer,
    /// 由记住的进攻生物所攻击的牌手操控
    DefenderOfRememberedCtrl,
    /// 效果对象（命令区里的效果）
    IsEffect,
    /// 「各找一张」里属于第几类（见 [`parse_each`]），本身总成立
    EachGroup(u8),
    /// 作费用一起挑的几张之间的约束（本身总成立，挑完在费用那里整体判）
    Group(GroupRule),
    /// 法术力用途限制里的一种用途（见 [`parse_restrict`]）
    PayFor(PayFor),
    // 牌手
    /// 毒性指示物比较（中毒、腐化）
    Poison(Cmp, i32),
    Life(Cmp, Amount),
    /// 操控的符合条件的永久物个数比较
    Controls { valid: ValidExpr, cmp: Cmp, n: Amount },
    /// 某区里符合条件的牌张数比较
    CardsIn { zone: Zone, valid: ValidExpr, cmp: Cmp, n: Amount },
    /// 某个量最多（`least` 最少；`strict` 不许并列）
    Most { stat: PStat, least: bool, strict: bool },
    /// 与主动牌手比
    VsActive(PStat, Cmp),
    /// 与你比
    VsYou(PStat, Cmp),
    /// 本回合（`combat`：这次战斗）被来源攻击过
    AttackedBySource { combat: bool },
    /// 本回合宣告过进攻生物
    AttackedWithCreatures,
    /// 在他当前（或上一个）回合里攻击过你（`pw`：你的鹏洛客）
    AttackedYou { last: bool, pw: bool },
    /// 本回合被符合条件的生物攻击过
    WasAttackedBy(ValidExpr),
    /// 本回合（`game`：本局）受过伤害；`times`：按次数比；`n`：总量或次数比较
    WasDealt { by: DmgBy, combat: Option<bool>, game: bool, times: bool, n: Option<(Cmp, i32)> },
    /// 本回合他操控的某个来源一次造成过这么多伤害
    DamageSingleSource(Cmp, i32),
    CommittedCrime,
    PlayerCounters { kind: CounterKind, cmp: Cmp, n: Amount },
    /// 这种指示物不比任何一位牌手少（最多或并列最多）
    PlayerCountersMost { kind: CounterKind },
    /// 本回合为法术力横置过地
    TappedLandForMana,
    /// 本回合开始时手上有牌
    HadCardsAtTurnStart,
    /// 你的队友（不含你）
    Allies,
    /// 本回合施放过咒语
    CastSpellThisTurn,
    /// 本回合施放过这种咒语（`castThisTurn Sorcery`）
    CastThisTurn(ValidExpr),
    /// 自己的上一个回合里既没施放咒语，也没有非衍生永久物在他操控下进战场（还没进行过回合的也算）
    IdleLastTurn,
    /// 是这群牌手之一
    In(Box<XPlayers>),
    /// 堆叠上异能的替身（`Activated`：起动式；`Triggered`：触发式；None：都算）
    OnStackAbility(Option<bool>),
    /// 来源是咒语（「反有色咒语保护」：永久物的异能不算，702.16）
    OnStackSpell,
    /// 身上有伤害
    IsDamaged,
    /// 牌手：本回合失去的生命比较
    LifeLostThisTurn(Cmp, i32),
    /// 轮抓时记下的东西（阴谋系列：记下的牌名、颜色、类别、牌手、猜中没有；crate::deck_notes）
    DraftNote(crate::deck_notes::NoteProp),
    /// 与点名的对象里另一个的牌类别完全相同
    SharesAllTypesWithOther(Who),
    /// 能放上这种指示物（没有「不能放指示物」的效果管着）
    CanReceiveCounters(CounterKind),
    /// 牌手：被「把这条异能赋予来源的那个对象」记住（地狱斥责：施放它的人）
    OriginalHostRemembers,
    /// 房间的两扇门都开了（709.5）
    FullyUnlocked,
    /// 面朝下、能翻成面朝上（有变身类费用，或显化的生物牌）
    CanBeTurnedFaceUp,
    /// 这次战斗进攻了，而且是被要求进攻的（被逼战、「每次战斗若能则进攻」）
    HadToAttack,
    /// 能进攻却没在进攻（进攻宣告之后看）
    CouldAttackNotAttacking,
    /// 牌名最早印在这个系列（`setARN`，data/first_printed.txt）
    FirstPrinted(String),
    /// 以惊扰施放的咒语（从坟场施放背面）
    CastWithDisturb,
}

/// 按逗号分开几种写法；牌名里的逗号（`namedSkoa, Embermage`）不算分隔。
pub fn split_alts(s: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in s.split(',') {
        match out.last_mut() {
            // 牌名里、整句「关键字」里（`withoutAt the beginning of your upkeep, destroy…`）的逗号不是分隔
            Some(prev) if part.starts_with(' ') && (prev.contains("named") || prev.rsplit(['.', '+']).next().is_some_and(|w| w.starts_with("with") && w.contains(' '))) => {
                prev.push(',');
                prev.push_str(part);
            }
            _ => out.push(part.to_string()),
        }
    }
    out
}

fn x(p: XProp) -> Prop {
    Prop::X(Box::new(p))
}

fn color_word(s: &str) -> Option<Color> {
    Some(match s.to_ascii_lowercase().as_str() {
        "white" => Color::W,
        "blue" => Color::U,
        "black" => Color::B,
        "red" => Color::R,
        "green" => Color::G,
        _ => return None,
    })
}

/// `GE3`、`LTX`：比较符 + 数字或变量。
fn cmp_amount(s: &str) -> Option<(Cmp, Amount)> {
    if s.len() < 3 {
        return None;
    }
    Some((Cmp::parse(s.get(..2)?)?, var_amount(s.get(2..)?)?))
}

fn cmp_num(s: &str) -> Option<(Cmp, i32)> {
    Cmp::parse_with_number(s.trim())
}

/// 不是牌手属性也不是类别的开头：一群牌手（`OppNonTriggeredTarget`、`TargetedController`）。
pub fn parse_head(h: &str) -> Option<(Base, Vec<Prop>)> {
    match h {
        // `.Chosen`：开头省掉了 Player
        "" => return Some((Base::Player, vec![])),
        "Effect" => return Some((Base::Card, vec![x(XProp::IsEffect)])),
        // 堆叠上的起动式／触发式异能（`ValidStack Activated.OppCtrl`）
        "Activated" => return Some((Base::Card, vec![x(XProp::OnStackAbility(Some(true)))])),
        "Triggered" => return Some((Base::Card, vec![x(XProp::OnStackAbility(Some(false)))])),
        "Ability" => return Some((Base::Card, vec![x(XProp::OnStackAbility(None))])),
        "Dungeon" => return Some((Base::Card, vec![x(XProp::IsDungeon)])),
        _ => {}
    }
    if let Some(set) = player_set_word(h) {
        return Some((Base::Player, vec![x(XProp::In(Box::new(set)))]));
    }
    // `controlsArtifact`：逗号后面省掉了 Player.
    if h.starts_with("controls") {
        return parse_player(h).map(|p| (Base::Player, vec![p]));
    }
    // `Card+WithDifferentNames`：开头与属性之间写成了 +
    if let Some((a, b)) = h.split_once('+') {
        let v = ValidExpr::parse(&format!("{a}.{b}")).ok()?;
        let alt = v.alts.into_iter().next()?;
        return Some((alt.base, alt.props));
    }
    // 属性词直接当开头（`LastDrawn`、`NICKNAME`）。「选过的」颜色／类别写在关键字里时要在授予时代换，这里不认
    if h.starts_with("Chosen") || h.contains(' ') {
        return None;
    }
    let v = ValidExpr::parse(&format!("Card.{h}")).ok()?;
    let alt = v.alts.into_iter().next()?;
    Some((Base::Card, alt.props))
}

/// 写成一个词的牌手群。
fn player_set_word(h: &str) -> Option<XPlayers> {
    let def = |s: &str| parse_any_defined(s, None, None).ok();
    Some(match h {
        "NonOpponent" => XPlayers::NonOpponent,
        "NonChosenPlayer" => XPlayers::Not(def("ChosenPlayer")?),
        "TargetedController" | "ParentTargetedController" => XPlayers::Who(Who::Defined(Defined::Mem(MemRef::Controller(Box::new(MemRef::Targeted))))),
        // 「除目标的操控者之外的每位牌手」（微光盆地）
        "NonTargetedController" => XPlayers::Not(Who::Defined(Defined::Mem(MemRef::Controller(Box::new(MemRef::Targeted))))),
        _ => {
            if let Some(r) = h.strip_prefix("OppNon") {
                return Some(XPlayers::OppNot(def(r)?));
            }
            if let Some(r) = h.strip_prefix("Non") {
                return Some(XPlayers::Not(def(r)?));
            }
            // 点名的牌手（一定是牌手的写法才认，免得把牌的点名当成牌手）
            if !(h.ends_with("Controller") || h.ends_with("Player") || h.ends_with("Owner") || h.ends_with("Defender")) {
                return None;
            }
            XPlayers::Who(def(h)?)
        }
    })
}

/// 牌的属性（`Card.<这一段>`），前面几层都认不出时才到这里。
pub fn parse_card(p: &str) -> Option<Prop> {
    let def = |s: &str| parse_any_defined(s, None, None).ok();
    for (prefix, toughness) in [("basePower", false), ("baseToughness", true)] {
        if let Some(rest) = p.strip_prefix(prefix) {
            let (cmp, rhs) = cmp_amount(rest)?;
            return Some(x(XProp::BaseStat { toughness, cmp, rhs }));
        }
    }
    if let Some(rest) = p.strip_prefix("baseLoyalty") {
        let (cmp, rhs) = cmp_amount(rest)?;
        return Some(x(XProp::BaseLoyalty { cmp, rhs }));
    }
    // `powerLTCount$CardPower`：右边直接写计数
    for (prefix, stat) in [("power", Stat::Power), ("toughness", Stat::Toughness), ("cmc", Stat::Cmc)] {
        if let Some(r) = p.strip_prefix(prefix) {
            if let (Some(cmp), Some(rhs)) = (r.get(..2).and_then(Cmp::parse), r.get(2..).filter(|x| x.starts_with("Count$"))) {
                let rhs = Amount::parse(rhs, &Default::default()).ok()?;
                return Some(Prop::F(Box::new(FProp::Stat { stat, cmp, rhs })));
            }
        }
    }
    if let Some(rest) = p.strip_prefix("MostProminentColor ") {
        return color_word(rest).map(|c| x(XProp::MostProminent(c)));
    }
    if let Some(rest) = p.strip_prefix("ManaCostPartial") {
        return color_word(rest).map(|c| x(XProp::CostHasColor(c)));
    }
    if let Some(rest) = p.strip_prefix("ManaCost=") {
        return def(rest).map(|w| x(XProp::ManaCostSame(w)));
    }
    if let Some(rest) = p.strip_prefix("ManaCost") {
        return rest.parse().ok().map(|n| x(XProp::ManaCostExactly(n)));
    }
    if let Some(rest) = p.strip_prefix("hasKeywordLandwalk:") {
        return Some(x(XProp::Landwalk(rest.to_string())));
    }
    if let Some(rest) = p.strip_prefix("hasKeywordEnchant:") {
        return ValidExpr::parse(rest).ok().map(|v| x(XProp::EnchantIs(v)));
    }
    if let Some(rest) = p.strip_prefix("hasKeyword") {
        return keyword_prop(rest);
    }
    if let Some(rest) = p.strip_prefix("without") {
        return keyword_prop(rest).map(|k| Prop::Not(Box::new(k)));
    }
    if let Some(rest) = p.strip_prefix("with") {
        if let Some(k) = keyword_prop(rest) {
            return Some(k);
        }
    }
    if p == "isDamaged" {
        return Some(x(XProp::IsDamaged));
    }
    if let Some(code) = p.strip_prefix("set").filter(|c| c.len() == 3 && c.chars().all(|ch| ch.is_ascii_uppercase())) {
        return Some(x(XProp::FirstPrinted(code.to_string())));
    }
    if let Some(n) = p.strip_prefix("withTypesGE") {
        return n.parse().ok().map(|n| x(XProp::Group(GroupRule::TypesAtLeast(n))));
    }
    // 为来源（载具）搭乘过的
    if p == "TriggeredCrew" {
        return Some(x(XProp::TappedFor { saddle: false, by_source: false }));
    }
    if let Some(r) = p.strip_prefix("sharesAllCardTypesWithOther ") {
        return def(r).map(|w| x(XProp::SharesAllTypesWithOther(w)));
    }
    if let Some(r) = p.strip_prefix("canReceiveCounters ") {
        return Some(x(XProp::CanReceiveCounters(CounterKind::parse(r))));
    }
    // 轮抓笔记（阴谋系列）：记下的牌名、颜色、类别、猜的牌名
    if let Some(n) = crate::deck_notes::NoteProp::parse(p) {
        return Some(x(XProp::DraftNote(n)));
    }
    if p == "NotDefinedReplacedSimultaneousETB" {
        return Some(x(XProp::All(vec![])));
    }
    if let Some(rest) = p.strip_prefix("NotDefined") {
        // 父异能的目标要落到具体目标位上，这里拿不到目标位
        if rest.starts_with("Parent") || rest.starts_with("Replaced") {
            return None;
        }
        return def(rest).map(|w| Prop::Not(Box::new(Prop::F(Box::new(FProp::IsWho(w))))));
    }
    if let Some(r) = p.strip_prefix("blockingValid ") {
        return ValidExpr::parse(r).ok().map(|v| x(XProp::BlockingValid(v)));
    }
    for (prefix, by) in [("blockedValidThisTurn ", false), ("blockedByValidThisTurn ", true)] {
        if let Some(r) = p.strip_prefix(prefix) {
            let other = match def(r) {
                Some(w) => BlockRef::Who(w),
                None => BlockRef::Valid(ValidExpr::parse(r).ok()?),
            };
            return Some(x(XProp::BlockedThisTurn { by, other }));
        }
    }
    if let Some(r) = p.strip_prefix("attackedThisCombat ") {
        let (cmp, n) = cmp_num(r)?;
        return Some(x(XProp::AttackersThisCombat(cmp, n)));
    }
    if let Some(r) = p.strip_prefix("dealtCombatDamageThisTurn ") {
        let to = match r {
            "Player" => DealtTo::Player,
            "You" => DealtTo::You,
            "Creature" => DealtTo::Creature,
            _ => return None,
        };
        return Some(x(XProp::DealtDamage { game: false, combat: Some(true), to }));
    }
    if let Some(r) = p.strip_prefix("IsTargeting Valid ") {
        // 嵌在里面的「且」写成 ~
        return ValidExpr::parse(&r.replace('~', "+")).ok().map(|v| x(XProp::IsTargeting(v)));
    }
    if let Some(r) = p.strip_prefix("XCost") {
        let (cmp, n) = cmp_num(r)?;
        return Some(x(XProp::XCost(cmp, n)));
    }
    if let Some(r) = p.strip_prefix("DamagedBy") {
        // `DamagedBySpider.YouCtrl`：没有空格的写法；`;` 隔开的是「或」
        return ValidExpr::parse(&r.replace(';', ",")).ok().map(|v| Prop::F(Box::new(FProp::DamagedBy(Some(crate::card::filter::props::DamageFrom::Valid(v))))));
    }
    if let Some(r) = p.strip_prefix("countersReceivedThisTurn_") {
        // `countersReceivedThisTurn_GE1_P1P1_You`
        let parts: Vec<&str> = r.split('_').collect();
        let (cmp, n) = cmp_num(parts.first()?)?;
        let kind = CounterKind::parse(parts.get(1)?);
        let by_you = match parts.get(2) {
            None => false,
            Some(&"You") => true,
            Some(_) => return None,
        };
        return Some(x(XProp::CountersReceived { kind, cmp, n, by_you }));
    }
    if let Some(r) = p.strip_prefix("ManaSpent ") {
        let (cmp, n) = cmp_num(r)?;
        return Some(x(XProp::ManaSpent(cmp, n)));
    }
    if let Some(r) = p.strip_prefix("CastSa Spell.") {
        let sa = match r {
            "ManaFromTreasure" => CastSa::ManaFrom { treasure: true },
            "ManaFromArtifact" => CastSa::ManaFrom { treasure: false },
            "Warp" => CastSa::Alt(crate::decision::AltCast::Warp),
            "Mayhem" => CastSa::Alt(crate::decision::AltCast::Mayhem),
            "MayPlaySource" => CastSa::MayPlaySource,
            r => {
                let (cmp, n) = cmp_num(r.strip_prefix("ManaSpent ")?)?;
                CastSa::ManaSpent(cmp, n)
            }
        };
        return Some(x(XProp::CastSa(sa)));
    }
    if let Some(r) = p.strip_prefix("AttachedTo ") {
        return def(r).map(|w| x(XProp::AttachedToWho(w)));
    }
    if let Some(r) = p.strip_prefix("EquippedByValid ") {
        return ValidExpr::parse(r).ok().map(|v| x(XProp::EquippedByValid(v)));
    }
    if let Some(r) = p.strip_prefix("EquippedBy") {
        return def(r).map(|w| x(XProp::EquippedByWho(w)));
    }
    if let Some(r) = p.strip_prefix("ControllerControls") {
        return Some(x(match r {
            "MoreLand" => XProp::CtrlLandsVsYou(Cmp::Gt),
            "AtLeastAsManyLand" => XProp::CtrlLandsVsYou(Cmp::Ge),
            r => match r.split_once('_') {
                Some((v, c)) => {
                    let (cmp, n) = cmp_num(c)?;
                    XProp::CtrlControls { valid: ValidExpr::parse(v).ok()?, cmp, n }
                }
                None => XProp::CtrlControls { valid: ValidExpr::parse(r).ok()?, cmp: Cmp::Ge, n: 1 },
            },
        }));
    }
    if let Some(r) = p.strip_prefix("BottomLibrary") {
        return Some(x(XProp::BottomLibrary(match r.strip_prefix('_') {
            Some(v) => Some(ValidExpr::parse(v).ok()?),
            None if r.is_empty() => None,
            None => return None,
        })));
    }
    if let Some(r) = p.strip_prefix("TopGraveyard") {
        return r.parse().ok().map(|n| x(XProp::TopGraveyardN(n)));
    }
    if let Some(r) = p.strip_prefix("greatestCMC_") {
        let (kind, among) = match r.split_once("ControlledBy") {
            Some((k, w)) => (k, Some(def(w)?)),
            None => (r, None),
        };
        let kind = if kind == "NonLandPermanent" { None } else { Some(ValidExpr::parse(kind).ok()?) };
        return Some(x(XProp::GreatestCmc { kind, among }));
    }
    if let Some(r) = p.strip_prefix("ProtectedBy ") {
        return def(r).map(|w| x(XProp::Protector(Some(w))));
    }
    if let Some(r) = p.strip_prefix("SharesColorWith ") {
        return Some(x(match r {
            "MostProminentColor" => XProp::SharesProminentColor,
            "LastCastThisTurn" => XProp::SharesColorWithLastCast,
            "ActivationColor" => XProp::SharesColorWithActivationMana,
            "TriggeredProduced" => XProp::SharesColorWithProduced,
            r => return def(r).map(|w| Prop::F(Box::new(FProp::SharesColor(w)))),
        }));
    }
    for (prefix, color) in [("SharesColorWithOther ", true), ("sharesCardTypeWithOther ", false)] {
        if let Some(r) = p.strip_prefix(prefix) {
            return def(r).map(|who| x(XProp::SharesWithOther { color, who }));
        }
    }
    if let Some(r) = p.strip_prefix("SharesCMCWith ") {
        return def(r).map(|w| x(XProp::SharesCmc(w)));
    }
    if let Some(r) = p.strip_prefix("sharesOwnerWith ") {
        return def(r).map(|w| x(XProp::SameOwner(Some(w))));
    }
    if let Some(r) = p.strip_prefix("sharesControllerWith ") {
        return def(r).map(|w| x(XProp::SameController(Some(w))));
    }
    if let Some(r) = p.strip_prefix("sharesCreatureTypeWithAll ") {
        return def(r).map(|w| x(XProp::SharesCreatureTypeWithAll(w)));
    }
    if let Some(r) = p.strip_prefix("sharesLandTypeWith Valid ") {
        return ValidExpr::parse(r).ok().map(|v| x(XProp::SharesLandType(v)));
    }
    for (prefix, negate) in [("sharesNameWith ", false), ("doesNotShareNameWith ", true)] {
        if let Some(r) = p.strip_prefix(prefix) {
            // 点名的对象（Remembered、Targeted、Imprinted……）：和 `sharesNameWith <点名>` 同一套取法再取反。
            // 以前落进下面的「战场上符合 <r> 的永久物」，被反击、已在坟场的那张根本不在战场，
            // 「与之不同名」恒真（提拔特的诡计会翻到与被反击咒语同名的牌）
            let scoped = matches!(r, "NonToken" | "OtherYourBattlefield" | "YourGraveyard" | "ThisTurnCast" | "Graveyard" | "Battlefield");
            if !scoped && !r.contains(['.', '+']) {
                if let Some(f) = crate::card::filter::props::parse(&format!("sharesNameWith {r}"), &crate::card::filter::valid::Base::Card) {
                    let same = Prop::F(Box::new(f));
                    return Some(if negate { Prop::Not(Box::new(same)) } else { same });
                }
            }
            let scope = match r {
                "NonToken" => NameScope::Battlefield(ValidExpr::parse("Permanent.nonToken").ok()?),
                "OtherYourBattlefield" => NameScope::OtherYourBattlefield,
                "YourGraveyard" => NameScope::YourGraveyard,
                "ThisTurnCast" => NameScope::CastThisTurn,
                r => NameScope::Battlefield(ValidExpr::parse(r).ok()?),
            };
            return Some(x(XProp::ShareName { scope, negate }));
        }
    }
    if let Some(r) = p.strip_prefix("canProduceManaColor ") {
        return Some(x(XProp::CanProduce(match r {
            "Colorless" => None,
            c => Some(color_word(c)?),
        })));
    }
    if p == "hasAbility Activated" {
        return Some(x(XProp::HasActivated(ActKind::Any)));
    }
    if let Some(r) = p.strip_prefix("hasAbility Activated.") {
        return Some(x(XProp::HasActivated(match r {
            "hasTapCost" => ActKind::TapCost,
            "Exhaust" => ActKind::Exhaust,
            "otherAbility" => ActKind::Other,
            _ => return None,
        })));
    }
    // `cmcNEChosenNumber`：与选过的数比
    if let Some(r) = p.strip_prefix("cmc").and_then(|r| r.strip_suffix("ChosenNumber")) {
        return Some(Prop::F(Box::new(FProp::Stat { stat: Stat::Cmc, cmp: Cmp::parse(r)?, rhs: Amount::Expr(Box::new(crate::card::count::CountExpr::ChosenNumber)) })));
    }
    // `Other.YouOwn`：用点连起来的几个属性
    if p.contains('.') && !p.contains(' ') {
        let v = ValidExpr::parse(&format!("Card.{}", p.replace('.', "+"))).ok()?;
        return Some(x(XProp::All(v.alts.into_iter().next()?.props)));
    }
    Some(match p {
        // 「其余的异能」：正在结算的这一条已经离开堆叠，堆叠上的异能都算
        "otherAbility" => x(XProp::OnStackAbility(None)),
        "IsMonstrous" => x(XProp::Monstrous),
        "IsSuspected" => x(XProp::Suspected),
        "harnessed" => x(XProp::Harnessed),
        "CanTransform" => x(XProp::CanTransform),
        "IsSolved" => x(XProp::Solved),
        // 已预备的永久物；堆叠上的是「预备的咒语」（从预备永久物施放的复制品）
        "IsPrepared" | "prepared" => x(XProp::Prepared),
        "attackingYouOrYourPWLKI" => Prop::F(Box::new(FProp::AttackingYouOrYourPw)),
        // 没写数量：至少一个
        "counters_GE_M1M1" => Prop::F(Box::new(FProp::Counters { kind: CounterKind::M1M1, cmp: Cmp::Ge, n: Amount::Fixed(1) })),
        "attackersBandedWith" => x(XProp::BandedWithSource),
        // 引擎里没有「不能被牺牲」这回事
        "CanBeSacrificedBy" => x(XProp::All(vec![])),
        // 同时进场的那些已不在原区（逐张移动），剩下的都不是同时进场的
        "NotDefinedReplacedSimultaneousETB" => x(XProp::All(vec![])),
        "WithDifferentNames" => x(XProp::Group(GroupRule::DifferentNames)),
        "WithSameName" => x(XProp::Group(GroupRule::SameName)),
        "SameColor" => x(XProp::Group(GroupRule::SameColor)),
        "withSharedCardType" => x(XProp::Group(GroupRule::SharedCardType)),
        "FromTopGrave" => x(XProp::Group(GroupRule::TopOfGraveyard)),
        "FullyUnlocked" => x(XProp::FullyUnlocked),
        "canBeTurnedFaceUp" => x(XProp::CanBeTurnedFaceUp),
        "hadToAttackThisCombat" => x(XProp::HadToAttack),
        "couldAttackButNotAttacking" => x(XProp::CouldAttackNotAttacking),
        // 法术力用途「付惊扰费用」（`Spell.Disturb`）
        "Disturb" => x(XProp::CastWithDisturb),
        "isCastFaceDown" => Prop::F(Box::new(FProp::FaceDown)),
        "milledThisTurn" => x(XProp::Milled { surveil: false }),
        "surveilledThisTurn" => x(XProp::Milled { surveil: true }),
        "notExertedThisTurn" => Prop::Not(Box::new(x(XProp::Exerted))),
        "Transformed" => x(XProp::Transformed),
        "CrewedThisTurn" => x(XProp::TappedFor { saddle: false, by_source: false }),
        "SaddledThisTurn" => x(XProp::TappedFor { saddle: true, by_source: false }),
        "CrewedBySourceThisTurn" => x(XProp::TappedFor { saddle: false, by_source: true }),
        "powerGTbasePower" => x(XProp::PowerVsBase(Cmp::Gt)),
        "powerNOTbasePower" => x(XProp::PowerVsBase(Cmp::Ne)),
        "cmcM20" => Prop::F(Box::new(FProp::Odd(Stat::Cmc, false))),
        "cmcM21" => Prop::F(Box::new(FProp::Odd(Stat::Cmc, true))),
        "CostsHybridMana" => x(XProp::CostsHybrid),
        "CostsPhyrexianMana" => x(XProp::CostsPhyrexian),
        "noName" => x(XProp::NoName),
        "NICKNAME" => Prop::Itself,
        "OriginalHost" => Prop::F(Box::new(FProp::IsWho(def("OriginalHost")?))),
        "blockingSelf" => Prop::F(Box::new(FProp::BlockingSource)),
        "blockingEnchanted" | "blockingEquipped" => x(XProp::BlockingHost),
        "blockingCreatureYouCtrl" => x(XProp::BlockingValid(ValidExpr::parse("Creature.YouCtrl").ok()?)),
        "blockingAlone" => x(XProp::BlockingAlone),
        "attackingSame" => x(XProp::AttackingSame),
        "attackingBattle" => x(XProp::AttackingBattle),
        "attackedBattleThisTurn" => x(XProp::AttackedBattleThisTurn),
        "LessPowerThanAttacker" => x(XProp::LessPowerThanAttacker),
        "LessPowerThanBlocker" => x(XProp::LessPowerThanBlocker),
        "FoughtThisTurn" => x(XProp::Fought),
        "blockedByThisTurn" => Prop::F(Box::new(FProp::GotBlockedThisTurn)),
        "isBlockedByRemembered" => Prop::F(Box::new(FProp::BlockedByWho(def("Remembered")?))),
        "blockedOrBeenBlockedSinceYourLastUpkeep" => x(XProp::BlockedSinceYourUpkeep),
        "sharesBlockingAssignmentWith" => x(XProp::SharesBlocking),
        "dealtDamagetoAny" => x(XProp::DealtDamage { game: true, combat: None, to: DealtTo::Any }),
        "dealtCombatDamagetoAny" => x(XProp::DealtDamage { game: true, combat: Some(true), to: DealtTo::Any }),
        // 「这次战斗对牌手造成过战斗伤害」：按本回合算（一回合多个战斗阶段时会多算前一次，少见）
        "dealtCombatDamageThisCombat" => x(XProp::DealtDamage { game: false, combat: Some(true), to: DealtTo::Player }),
        "wasDealtNonCombatDamageThisTurn" => x(XProp::WasDealtCard { game: false, combat: Some(false), by_source: false }),
        "wasDealtDamageByThisGame" => x(XProp::WasDealtCard { game: true, combat: None, by_source: true }),
        "exploited" => x(XProp::Exploited),
        "IsUnearthed" => x(XProp::Unearthed),
        "CreatedBySource" => x(XProp::CreatedBySource),
        "activated" => x(XProp::ActivatedLoyalty),
        "turnedFaceUpThisTurn" => x(XProp::TurnedFaceUpThisTurn),
        "ThisTurnEnteredYourHand" => x(XProp::EnteredYourHandThisTurn),
        "EnteredSinceYourLastTurn" => x(XProp::EnteredSinceYourLastTurn),
        "EnteredUnder You" => x(XProp::EnteredUnderYou),
        "ExiledByYou" => x(XProp::ExiledByYou),
        "LastDrawn" => x(XProp::LastDrawn),
        "SecondSpellCastThisTurn" => x(XProp::NthSpellThisTurn(2)),
        "CastSaSource" => x(XProp::SameCardAsSource),
        "webSlinged" => Prop::F(Box::new(FProp::CastWith(crate::decision::AltCast::WebSlinging))),
        "FortifiedBy" => x(XProp::FortifiedBy),
        "CanEnchantSource" => x(XProp::CanEnchant(EnchantTarget::Source)),
        "CanEnchantEquippedBy" => x(XProp::CanEnchant(EnchantTarget::EquippedBySource)),
        "CanEnchantRemembered" => x(XProp::CanEnchant(EnchantTarget::Remembered)),
        "CanBeEnchantedBy" => x(XProp::CanBeEnchantedBySource),
        "EnchantedPlayerCtr" => Prop::Seat(crate::card::seat::SeatProp::EnchantedPlayerCtrl),
        "EnchantedPlayerOwn" => x(XProp::EnchantedPlayerOwn),
        "OwnerDoesntControl" => x(XProp::OwnerDoesntControl),
        "Above" => x(XProp::Above { directly: false }),
        "DirectlyAbove" => x(XProp::Above { directly: true }),
        "yardGreatestPower" => x(XProp::YardGreatestPower),
        "lowestCMC" => x(XProp::LowestCmc),
        "greatestRememberedCMC" => x(XProp::RememberedCmc { least: false }),
        "lowestRememberedCMC" => x(XProp::RememberedCmc { least: true }),
        "OppProtect" => x(XProp::Protector(None)),
        "SharesColorWith" => Prop::F(Box::new(FProp::SharesColor(def("Self")?))),
        "sharesControllerWith" => x(XProp::SameController(None)),
        "sharesOwnerWith" => x(XProp::SameOwner(None)),
        "sharesPermanentTypeWith" => x(XProp::SharesPermanentType),
        "canProduceSameManaTypeWith" => x(XProp::CanProduceSameAs),
        "wasDealtExcessDamageThisTurn" => x(XProp::WasDealtExcess),
        "Teamwork" => x(XProp::PaidTeamwork),
        "Worthy" => x(XProp::Worthy),
        "ColorsYouCtrl" => x(XProp::ColorsYouCtrl),
        "EnemyColor" => x(XProp::EnemyColors),
        "CardColors" => x(XProp::SharesColorWithSource),
        "copiedSpell" => x(XProp::CopiedSpell),
        "nonCopiedSpell" => Prop::Not(Box::new(x(XProp::CopiedSpell))),
        "phasedOutPermanent" => x(XProp::PhasedOut(None)),
        "phasedOutCreature" => x(XProp::PhasedOut(Some(CardType::Creature))),
        "phasedOutIsRemembered" => x(XProp::All(vec![x(XProp::PhasedOut(None)), Prop::Mem(crate::card::effects::flow::MemProp::IsRemembered)])),
        "NameNotEnchantingEnchantedPlayer" => x(XProp::NameNotOnEnchantedPlayer),
        "hasANonBasicLandType" => x(XProp::NonBasicLandType),
        "IsTargeting Player" => x(XProp::IsTargetingPlayer),
        "DefenderCtrlForRemembered" => x(XProp::DefenderOfRememberedCtrl),
        "ColorlessSource" => Prop::Colorless,
        "ChosenColorSource" | "AnyChosenColor" => Prop::Mem(crate::card::effects::flow::MemProp::ChosenColor),
        "Affinity" => keyword_prop("Affinity")?,
        // 就是点名的对象之一（`TriggeredAttackers`、`TriggeredNewCard`）
        other if other.starts_with("Triggered") => Prop::F(Box::new(FProp::IsWho(def(other)?))),
        _ => return None,
    })
}

/// `withMorph`、`hasKeywordPhasing`：带这个关键字。
fn keyword_prop(k: &str) -> Option<Prop> {
    let kind = |kw: Keyword| Some(Prop::F(Box::new(FProp::HasKind(kw))));
    let cost = crate::card::cost::Cost::default();
    match k {
        "Mutate" => kind(Keyword::Mutate(cost)),
        "Multikicker" => kind(Keyword::Multikicker(cost)),
        "Awaken" => kind(Keyword::Awaken(0, cost)),
        "Decayed" => kind(Keyword::Decayed),
        "Embalm" => kind(Keyword::Embalm(cost)),
        "Eternalize" => kind(Keyword::Eternalize(cost)),
        "Soulbond" => kind(Keyword::Soulbond),
        "Warp" => kind(Keyword::Warp(cost)),
        "Freerunning" => kind(Keyword::Freerunning(cost)),
        "Phasing" => kind(Keyword::Phasing),
        "Affinity" => kind(Keyword::Affinity(ValidExpr { alts: vec![] })),
        "Level up" => kind(Keyword::LevelUp(cost)),
        // 编进别处的关键字：看脚本里写没写
        "Morph" | "Megamorph" | "Disguise" | "Disturb" | "Modular" | "Doctor's companion" | "Protection" | "Partner" | "Augment" => Some(x(XProp::KwName(k.to_string()))),
        // 「~ 算作 Flame Burst」这类整句关键字
        _ if k.starts_with("CARDNAME count as ") => Some(x(XProp::KwName(k.to_string()))),
        _ => None,
    }
}

/// 牌手的属性（`Player.<这一段>`），前面几层都认不出时才到这里。
pub fn parse_player(p: &str) -> Option<Prop> {
    if let Some(rest) = p.strip_prefix("life") {
        let (cmp, n) = cmp_amount(rest)?;
        return Some(x(XProp::Life(cmp, n)));
    }
    if let Some(rest) = p.strip_prefix("controls") {
        // `controlsCreature.White_GE1`、`controlsLand_GE8`、`controlsLand.counters\_GE1\_CONTESTED`；没写数量就是至少一个
        let rest = rest.replace("\\_", "\u{1}");
        let (valid, cmp, n) = match rest.rsplit_once('_') {
            Some((v, c)) if c.get(..2).and_then(Cmp::parse).is_some() => {
                let (cmp, n) = cmp_amount(c)?;
                (v.to_string(), cmp, n)
            }
            _ => (rest.clone(), Cmp::Ge, Amount::Fixed(1)),
        };
        let valid = ValidExpr::parse(&valid.replace('\u{1}', "_")).ok()?;
        return Some(x(XProp::Controls { valid, cmp, n }));
    }
    if let Some(rest) = p.strip_prefix("HasCardsIn") {
        // `HasCardsInHand_Card_EQ0`
        let mut it = rest.splitn(2, '_');
        let zone = zone_word(it.next()?)?;
        let (valid, c) = it.next()?.rsplit_once('_')?;
        let (cmp, n) = cmp_amount(c)?;
        return Some(x(XProp::CardsIn { zone, valid: ValidExpr::parse(valid).ok()?, cmp, n }));
    }
    // `Player.ConditionGEMaxPoints Counters.POINT`：这种指示物数不少于任何一位牌手（最多或并列最多）
    if let Some(rest) = p.strip_prefix("ConditionGEMax") {
        let (_, kind) = rest.split_once(" Counters.")?;
        return Some(x(XProp::PlayerCountersMost { kind: CounterKind::parse(&kind.trim().to_ascii_uppercase()) }));
    }
    if let Some(rest) = p.strip_prefix("counters_") {
        let (c, kind) = rest.split_once('_')?;
        let (cmp, n) = cmp_amount(c)?;
        return Some(x(XProp::PlayerCounters { kind: CounterKind::parse(&kind.to_ascii_uppercase()), cmp, n }));
    }
    if let Some(rest) = p.strip_prefix("withMostType") {
        let (t, strict) = match rest.strip_suffix("Only") {
            Some(t) => (t, true),
            None => (rest, false),
        };
        return Some(x(XProp::Most { stat: PStat::Type(t.to_string()), least: false, strict }));
    }
    if let Some(rest) = p.strip_prefix("wasAttackedThisTurnBy ") {
        return ValidExpr::parse(rest).ok().map(|v| x(XProp::WasAttackedBy(v)));
    }
    if let Some(rest) = p.strip_prefix("castThisTurn ") {
        return ValidExpr::parse(rest).ok().map(|v| x(XProp::CastThisTurn(v)));
    }
    if let Some(rest) = p.strip_prefix("LostLifeThisTurn ") {
        let (cmp, n) = cmp_num(rest)?;
        return Some(x(XProp::LifeLostThisTurn(cmp, n)));
    }
    if let Some(rest) = p.strip_prefix("damageDoneSingleSource ") {
        let (cmp, n) = cmp_num(rest)?;
        return Some(x(XProp::DamageSingleSource(cmp, n)));
    }
    if let Some(rest) = p.strip_prefix("wasDealt") {
        return was_dealt(rest);
    }
    if let Some(rest) = p.strip_prefix("OpponentOf ") {
        let who = match rest {
            "PlayerUID_ChosenPlayerUID" => Who::Defined(Defined::Mem(MemRef::ChosenPlayer)),
            r => parse_any_defined(r, None, None).ok()?,
        };
        return Some(x(XProp::In(Box::new(XPlayers::OppOf(who)))));
    }
    let most = |stat, least| Some(x(XProp::Most { stat, least, strict: false }));
    let vs = |stat, cmp| Some(x(XProp::VsActive(stat, cmp)));
    match p {
        "IsPoisoned" => Some(x(XProp::Poison(Cmp::Ge, 1))),
        "hasMoreLife" => Some(x(XProp::VsYou(PStat::Life, Cmp::Gt))),
        "OriginalHostRemembered" => Some(x(XProp::OriginalHostRemembers)),
        "IsCorrupted" => Some(x(XProp::Poison(Cmp::Ge, 3))),
        "withMostCardsInHand" => most(PStat::CardsInHand, false),
        "withLowestLife" => most(PStat::Life, true),
        "withMostSpeed" => most(PStat::Speed, false),
        "withMostPermanentInPlay" => most(PStat::Permanents, false),
        "hasMoreLifeThanActive" => vs(PStat::Life, Cmp::Gt),
        "hasMoreCardsInHandThanActive" => vs(PStat::CardsInHand, Cmp::Gt),
        "hasFewerCreaturesInYardThanActive" => vs(PStat::CreaturesInYard, Cmp::Lt),
        "withMoreCreaturesThanActive" => vs(PStat::Type("Creature".into()), Cmp::Gt),
        "withMoreLandsThanActive" => vs(PStat::Type("Land".into()), Cmp::Gt),
        "withMoreCreaturesThanYou" => Some(x(XProp::VsYou(PStat::Type("Creature".into()), Cmp::Gt))),
        "withMoreArtifactsThanYou" => Some(x(XProp::VsYou(PStat::Type("Artifact".into()), Cmp::Gt))),
        "withMoreEnchantmentsThanYou" => Some(x(XProp::VsYou(PStat::Type("Enchantment".into()), Cmp::Gt))),
        "castSpellThisTurn" => Some(x(XProp::CastSpellThisTurn)),
        "idleLastTurn" => Some(x(XProp::IdleLastTurn)),
        "attackedBySourceThisTurn" => Some(x(XProp::AttackedBySource { combat: false })),
        "attackedBySourceThisCombat" => Some(x(XProp::AttackedBySource { combat: true })),
        "attackedWithCreaturesThisTurn" => Some(x(XProp::AttackedWithCreatures)),
        "attackedYouTheirCurrentTurn" => Some(x(XProp::AttackedYou { last: false, pw: false })),
        "attackedYouTheirLastTurn" => Some(x(XProp::AttackedYou { last: true, pw: false })),
        "attackedYouCtrlTheirCurrentTurn_Planeswalker" => Some(x(XProp::AttackedYou { last: false, pw: true })),
        "committedCrimeThisTurn" => Some(x(XProp::CommittedCrime)),
        "TappedLandForManaThisTurn" => Some(x(XProp::TappedLandForMana)),
        "CardsInHandAtBeginningOfTurn" => Some(x(XProp::HadCardsAtTurnStart)),
        "Allies" => Some(x(XProp::Allies)),
        "PlayerUID_ChosenPlayerUID" => Some(Prop::Mem(crate::card::effects::flow::MemProp::ChosenPlayer)),
        "CardOwner" => Some(x(XProp::In(Box::new(XPlayers::Who(Who::Defined(Defined::OwnerOf(Box::new(Defined::Itself)))))))),
        other => {
            // 点名的牌手（`TriggeredDefendingPlayer`、`ThisTargetedPlayer`）
            let set = player_set_word(other).or_else(|| Some(XPlayers::Who(parse_any_defined(other, None, None).ok()?)))?;
            Some(x(XProp::In(Box::new(set))))
        }
    }
}

/// `wasDealt…` 之后那段。
fn was_dealt(rest: &str) -> Option<Prop> {
    let (combat, rest) = if let Some(r) = rest.strip_prefix("CombatDamage") {
        (Some(true), r)
    } else if let Some(r) = rest.strip_prefix("NonCombatDamage") {
        (Some(false), r)
    } else {
        (None, rest.strip_prefix("Damage")?)
    };
    let (game, rest) = if let Some(r) = rest.strip_prefix("ThisTurn") {
        (false, r)
    } else if let Some(r) = rest.strip_prefix("ThisGame") {
        (true, r)
    } else if let Some(r) = rest.strip_prefix("ByThisGame") {
        // `wasDealtDamageByThisGame`：被来源伤害过（本局）
        if !r.is_empty() {
            return None;
        }
        return Some(x(XProp::WasDealt { by: DmgBy::Source, combat, game: true, times: false, n: None }));
    } else {
        return None;
    };
    let (by, times, n) = if rest.is_empty() {
        (DmgBy::Any, false, None)
    } else if let Some(r) = rest.strip_prefix("BySourceTimes ") {
        (DmgBy::Source, true, Some(cmp_num(r)?))
    } else if let Some(r) = rest.strip_prefix("BySource") {
        let n = match r.strip_prefix(' ') {
            Some(c) => Some(cmp_num(c)?),
            None if r.is_empty() => None,
            None => return None,
        };
        (DmgBy::Source, false, n)
    } else if let Some(r) = rest.strip_prefix("By ") {
        // `By Self`、`By Creature.Pirate GE3`（符合条件的来源各算一次，比个数）
        if r == "Self" {
            (DmgBy::Source, false, None)
        } else {
            let (v, c) = match r.rsplit_once(' ') {
                Some((v, c)) if cmp_num(c).is_some() => (v, Some(cmp_num(c)?)),
                _ => (r, None),
            };
            (DmgBy::Valid(ValidExpr::parse(v).ok()?), true, c)
        }
    } else {
        return None;
    };
    Some(x(XProp::WasDealt { by, combat, game, times, n }))
}

fn zone_word(s: &str) -> Option<Zone> {
    Some(match s {
        "Hand" => Zone::Hand,
        "Graveyard" => Zone::Graveyard,
        "Library" => Zone::Library,
        "Exile" => Zone::Exile,
        "Battlefield" => Zone::Battlefield,
        "Command" => Zone::Command,
        _ => return None,
    })
}

// ---------------- 点名 ----------------

/// 这一块认的点名。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum XDefined {
    /// 点名的牌手里符合条件的
    PlayersWhere(Box<Defined>, ValidExpr),
    Players(XPlayers),
    /// 你牌库底那张
    BottomOfLibrary,
    /// 付费时放逐、横置、移回、搜集证据用掉的牌（最后已知信息）
    Paid(PaidKind),
    /// 这一次放逐费用放逐的牌现在的对象（`ExiledCards`）：搜集证据放逐的不算，已离开放逐区的不算
    PaidExiledCards,
    /// 点名的（灵气、装备）当时结附着的对象
    AttachedBy(Box<Defined>),
    /// 结附在点名的对象上的（可再按条件筛）
    AttachedTo { host: Box<Defined>, valid: Option<ValidExpr> },
    /// 触发它的咒语的目标
    TriggeredSpellTargets,
    /// 阻挡触发它的进攻生物的全部阻挡者
    TriggeredBlockers,
    /// 本回合施放的咒语里符合条件的
    CastThisTurn(ValidExpr),
    /// 所有牌手（离开对局的也算）
    AllPlayers,
    /// 记住的第一个
    RememberedFirst,
    /// 你左手边下一位对手
    NextOpponent,
    /// 你右手边下一位牌手（回合顺序的上一位）
    PlayerToRight,
    /// 你的指挥官（现在的对象）
    YourCommanders,
    /// 把这条异能赋予来源的那个对象（装备、灵气、效果……）；没有就是来源自己
    OriginalHost,
    /// 你左手边下一位牌手（回合顺序的下一位）
    PlayerToLeft,
    /// 堆叠上符合条件的：咒语的牌与异能的替身（`ValidStack Activated.OppCtrl,Triggered.OppCtrl`）
    OnStack(ValidExpr),
    /// 替触发它的咒语付过法术力的、施放者以外的牌手（`TriggeredSpellAbility>ManaSpender.Other`，协助）
    TriggeredManaSpendersOther,
    /// 触发它的那一批里的全部受影响者（一批伤害的全部受伤者）
    TriggeredTargets,
    /// 造成触发事件的咒语或异能的操控者（`TriggeredCauseController`，crate::triggers::cause）
    CauseController,
    /// 让触发它的那颗骰子掷出来的咒语或异能（`TriggeredCause`，给复制用，见 Game::note_dice_cause）
    DiceCause,
    /// 本回合最后一个对你造成伤害的符合条件的来源的操控者（`LastSourceToDamageYou <筛选>`，已离场的按最后已知信息）
    LastDamagedYou(ValidExpr),
    /// 触发它的那条异能付费时用掉的牌（`TriggeredSpellAbility>TappedCards`）
    TriggeredPaid(PaidKind),
    /// 触发那一刻的战场快照里符合条件的（`TriggeredLastStateBattlefieldLKICopy.Creature+ControlledBy TriggeredPlayer`）
    TriggeredLki(Option<ValidExpr>),
}

/// 付费时用掉的牌。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum PaidKind {
    Exiled,
    Tapped,
    Returned,
    Collected,
    /// 召集横置的生物
    Convoked,
    /// 展示作费用的牌
    Revealed,
    /// 从放逐区移进坟场作费用的牌（`ExiledMoveToGrave`）
    MovedToGrave,
    /// 作费用放上指示物的永久物（枯萎：`CounterPutCards`）
    CounterPut,
}

/// 认得就返回 Some（可能是错误），不是这几种写法返回 None。
pub fn parse_defined(d: &str, last_slot: Option<usize>) -> Option<Result<Defined, Unsupported>> {
    let d = d.trim();
    let wrap = |x: XDefined| Some(Ok(Defined::X(Box::new(x))));
    let def = |s: &str| crate::card::ability::parse_defined(s, last_slot).ok().and_then(|w| match w {
        Who::Defined(d) => Some(d),
        Who::Slot(_) => None,
    });
    if let Some(v) = d.strip_prefix("LastSourceToDamageYou ") {
        return Some(ValidExpr::parse(v).map(|v| Defined::X(Box::new(XDefined::LastDamagedYou(v)))));
    }
    match d {
        "BottomOfLibrary" => return wrap(XDefined::BottomOfLibrary),
        "OriginalHost" => return wrap(XDefined::OriginalHost),
        "OriginalHostController" => return Some(Ok(Defined::CtrlOf(Box::new(Defined::X(Box::new(XDefined::OriginalHost)))))),
        "Revealed" => return wrap(XDefined::Paid(PaidKind::Revealed)),
        "TriggeredExploited" => return Some(Ok(Defined::TriggeredCard)),
        "TriggeredCardOpponent" => return wrap(XDefined::Players(XPlayers::OppOf(Who::Defined(Defined::TriggeredCardController)))),
        "TriggeredAttackerOwner" => return Some(Ok(Defined::OwnerOf(Box::new(Defined::TriggeredAttacker)))),
        "TriggeredCardLKIController" => return Some(Ok(Defined::TriggeredCardController)),
        "ReplacedTargetController" => return Some(Ok(Defined::CtrlOf(Box::new(Defined::TriggeredTarget)))),
        "TriggeredAttackedTargetAndYou" => {
            return Some(Ok(Defined::Union(vec![Defined::Seat(crate::card::seat::SeatDefined::TriggeredTargetController), Defined::You])));
        }
        ".Chosen,You" => return Some(Ok(Defined::Union(vec![Defined::Mem(MemRef::ChosenPlayer), Defined::You]))),
        "Exiled" => return wrap(XDefined::Paid(PaidKind::Exiled)),
        "Tapped" => return wrap(XDefined::Paid(PaidKind::Tapped)),
        "Returned" => return wrap(XDefined::Paid(PaidKind::Returned)),
        "MovedToGrave" => return wrap(XDefined::Paid(PaidKind::MovedToGrave)),
        "Collected" | "CastSA>Collected" => return wrap(XDefined::Paid(PaidKind::Collected)),
        "Convoked" => return wrap(XDefined::Paid(PaidKind::Convoked)),
        "CounterPutCards" => return wrap(XDefined::Paid(PaidKind::CounterPut)),
        "TriggeredSpellAbilityTargets" => return wrap(XDefined::TriggeredSpellTargets),
        "TriggeredSpellAbility>ManaSpender.Other" => return wrap(XDefined::TriggeredManaSpendersOther),
        "TriggeredBlockers" => return wrap(XDefined::TriggeredBlockers),
        "RememberedFirst" => return wrap(XDefined::RememberedFirst),
        // 刚才掷硬币掷出反面的牌手（FlipCoin 的 RememberResult$ 记下的）
        "FlippedTails" => return wrap(XDefined::PlayersWhere(Box::new(def("Player")?), ValidExpr::parse(&format!("Player.NotedFor{}", crate::card::effects::flow_rare::FLIPPED_TAILS)).ok()?)),
        // 所有登记过的牌手（离开对局的也算）
        "Registered" => return wrap(XDefined::AllPlayers),
        "NextOpponentToYourLeft" => return wrap(XDefined::NextOpponent),
        "NextPlayerToYourRight" => return wrap(XDefined::PlayerToRight),
        "NextPlayerToYourLeft" => return wrap(XDefined::PlayerToLeft),
        "Commander" => return wrap(XDefined::YourCommanders),
        // 施放这个咒语的人（结算时就是它的操控者）
        "Caster" => return Some(Ok(Defined::You)),
        // 「由对手选一项」的模式咒语里做选择的那位：选完以他为「记住的牌手」结算（crate::effects::flow_rare）
        "ChoosingPlayer" => return Some(Ok(Defined::Mem(MemRef::Remembered))),
        // 这张牌的操控者
        "CardController" => return Some(Ok(Defined::CtrlOf(Box::new(Defined::Itself)))),
        "RememberController" => return Some(Ok(Defined::Mem(MemRef::Controller(Box::new(MemRef::Remembered))))),
        "ReplacedCardLKIController" => return Some(Ok(Defined::CtrlOf(Box::new(Defined::ReplacedCard)))),
        // 打斗触发里那只打斗的生物（触发上下文的 card）
        "TriggeredFighter" | "TriggeredFighterLKICopy" => return Some(Ok(Defined::TriggeredCard)),
        "TriggeredSourcesController" => return Some(Ok(Defined::CtrlOf(Box::new(Defined::TriggeredSource)))),
        "TriggeredTargets" => return wrap(XDefined::TriggeredTargets),
        // 成为目标触发里被指定为目标的咒语：它那张牌就是触发上下文的 card
        "TriggeredTargetHostCard" => return Some(Ok(Defined::TriggeredCard)),
        "TriggeredCauseController" => return wrap(XDefined::CauseController),
        "TriggeredCause" => return wrap(XDefined::DiceCause),
        "TriggeredSpellAbility>TappedCards" => return wrap(XDefined::TriggeredPaid(PaidKind::Tapped)),
        "TriggeredLastStateBattlefieldLKICopy" => return wrap(XDefined::TriggeredLki(None)),
        "TriggeredSourceSA" => return Some(Ok(Defined::TriggeredSpell)),
        "ReplacedNewCard" => return Some(Ok(Defined::ReplacedCard)),
        "ReplacedCardController" => return Some(Ok(Defined::CtrlOf(Box::new(Defined::ReplacedCard)))),
        "ExiledWithSource" => return Some(Ok(Defined::ExiledWith)),
        "ParentTargetedController" => return last_slot.map(|i| Ok(Defined::TargetedController(i))),
        "ThisTargetedOwner" => return last_slot.map(|i| Ok(Defined::TargetedOwner(i))),
        "TargetedSource" => return last_slot.map(|i| Ok(Defined::Mem(MemRef::Slot(i)))),
        _ => {}
    }
    if let Some(v) = d.strip_prefix("TriggeredLastStateBattlefieldLKICopy.") {
        return Some(ValidExpr::parse(v).map(|v| Defined::X(Box::new(XDefined::TriggeredLki(Some(v))))));
    }
    // `ThisTurnCast_Card.nonCreature+YouCtrl`：本回合施放的咒语里符合条件的
    if let Some(r) = d.strip_prefix("ThisTurnCast_") {
        return Some(ValidExpr::parse(r).map(|v| Defined::X(Box::new(XDefined::CastThisTurn(v)))));
    }
    // `Spawner>TriggeredTarget`：造出这条（反身、延迟）触发的那一项的上下文。反身触发照抄上下文，
    // 延迟触发触发时把造它那一项的上下文补进空着的栏（crate::filter::players_defined::with_spawner），所以就是同一个点名
    if let Some(r) = d.strip_prefix("Spawner>") {
        return Some(crate::card::ability::parse_defined(r, last_slot).map(|w| match w {
            Who::Defined(d) => d,
            Who::Slot(i) => Defined::Mem(MemRef::Slot(i)),
        }));
    }
    if let Some(r) = d.strip_prefix("AttachedBy ") {
        // `AttachedBy Targeted`：目标位落成整项的目标（筛选里拿不到目标位）
        let host = def(r).or_else(|| matches!(r, "Targeted" | "TargetedCard").then_some(Defined::Mem(MemRef::Targeted)));
        return host.map(|h| Ok(Defined::X(Box::new(XDefined::AttachedBy(Box::new(h))))));
    }
    if let Some(r) = d.strip_prefix("AttachedTo ") {
        let (h, v) = match r.split_once('.') {
            Some((h, v)) => (h, Some(ValidExpr::parse(v).ok()?)),
            None => (r, None),
        };
        // 目标位要落成整项的目标（组合写法里的目标位不跟着模式拼接后移）
        let host = match crate::card::ability::parse_defined(h, last_slot).ok()? {
            Who::Defined(d) => d,
            Who::Slot(_) => Defined::Mem(MemRef::Targeted),
        };
        return wrap(XDefined::AttachedTo { host: Box::new(host), valid: v });
    }
    if let Some(set) = (d.starts_with("OppNon") || d.starts_with("Non")).then(|| player_set_word(d)).flatten() {
        return wrap(XDefined::Players(set));
    }
    // `TriggeredDefender.Opponent`、`You.!CardsInHandAtBeginningOfTurn`：点名的牌手再按牌手属性筛
    let (head, rest) = d.split_once('.')?;
    // 「A & B」是两项合起来（交给通用点名拆开），别把后半截当成牌手属性吞掉
    if head.is_empty() || head.contains(' ') || rest.is_empty() || head == "Player" || rest.contains(" & ") {
        return None;
    }
    let inner = def(head)?;
    let v = ValidExpr::parse(&format!("Player.{rest}")).ok()?;
    if !is_player_defined(&inner) {
        return None;
    }
    wrap(XDefined::PlayersWhere(Box::new(inner), v))
}

/// 计数 `点名$Valid <筛选>$<量>`：点名的对象先按条件筛，再取量（`RememberedLKI$Valid Card.RememberedPlayerCtrl$CardPower`）。
/// 不是这种写法返回 None。
pub fn count_where(who: &Who, rest: &str) -> Option<Result<crate::card::count::CountExpr, Unsupported>> {
    let (v, q) = rest.strip_prefix("Valid ")?.split_once('$')?;
    let inner = match who {
        Who::Defined(d) => d.clone(),
        Who::Slot(i) => Defined::Mem(MemRef::Slot(*i)),
    };
    Some((|| {
        let valid = ValidExpr::parse(v)?;
        Ok(crate::card::count::CountExpr::Of { who: Who::Defined(Defined::Filtered(Box::new(inner), valid)), qty: crate::card::count::qty(q)? })
    })())
}

/// 计数 `ThisTurnCast_<筛选>$<量>`：本回合施放的咒语里符合条件的，再取量（`$CardTypes`、`$GreatestCardManaCost`）。
pub fn count_cast_this_turn(rest: &str) -> Option<Result<crate::card::count::CountExpr, Unsupported>> {
    let (v, q) = rest.split_once('$')?;
    Some((|| {
        let valid = ValidExpr::parse(v)?;
        Ok(crate::card::count::CountExpr::Of { who: Who::Defined(Defined::X(Box::new(XDefined::CastThisTurn(valid)))), qty: crate::card::count::qty(q)? })
    })())
}

/// 进场时结附在谁身上（`AttachedTo$`）：点名的，或写成筛选（`Creature.YouCtrl`）＝战场上符合条件的。
/// 已知简化：符合条件的有好几个时不问人，取第一个能结附的。
pub fn attach_target(d: &str, last_slot: Option<usize>) -> Result<Who, Unsupported> {
    match crate::card::ability::parse_defined(d, last_slot) {
        Ok(w) => Ok(w),
        Err(e) => match ValidExpr::parse(d) {
            Ok(valid) if !valid.is_players_only() => Ok(Who::Defined(Defined::ValidIn { zones: vec![Zone::Battlefield], valid })),
            _ => Err(e),
        },
    }
}

/// `RememberObjects$ Targeted` 写在取目标的子异能之前（效果、延迟触发先记下「这一项的目标」）：
/// 还没有目标位可落时，就是整项的全部目标。
pub fn defined_or_all_targets(d: &str, slot: Option<usize>) -> Result<Who, Unsupported> {
    match (d, slot) {
        ("Targeted" | "TargetedCard", None) => Ok(Who::Defined(Defined::Mem(MemRef::Targeted))),
        _ => crate::card::ability::parse_defined(d, slot),
    }
}

/// 这个点名一定是牌手。
pub(crate) fn is_player_defined(d: &Defined) -> bool {
    use crate::card::seat::SeatDefined as S;
    match d {
        Defined::You | Defined::Opponents | Defined::EachPlayer | Defined::ActivePlayer | Defined::TriggeredPlayer | Defined::TriggeredCardController => true,
        Defined::TargetedController(_) | Defined::TargetedOwner(_) | Defined::CtrlOf(_) | Defined::OwnerOf(_) | Defined::TriggeredDefendingPlayer => true,
        Defined::Mem(MemRef::ChosenPlayer | MemRef::Players(_) | MemRef::Controller(_) | MemRef::Owner(_)) => true,
        Defined::Seat(s) => matches!(
            s,
            S::DefendingPlayer | S::AttackedTarget | S::AttackingPlayer | S::EnchantedController | S::EnchantedOwner | S::EnchantedPlayer | S::TargetedOrController(_) | S::TriggeredTargetController | S::TriggeredCardOwner | S::TriggeredAttackerController | S::TriggeredSourceController | S::TriggeredBlockerController | S::TriggeredSpellTargetsOrController | S::OppsNotTargetedBySpell | S::CombatDefenders | S::InitiativeHolder
        ),
        Defined::X(x) => matches!(**x, XDefined::PlayersWhere(..) | XDefined::Players(_) | XDefined::CauseController),
        _ => false,
    }
}
