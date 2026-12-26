//! 牌手、指挥官、多人这一块在编译层的定义：筛选条件里看牌手关系的属性（由谁操控、是不是指挥官、
//! 是不是徽记……）、点名（防御牌手、被结附的牌手……）、效果（冒险进地城、主动权、魔戒诱惑、投票、
//! 比点、中毒、以别人的名义做事）、关键字（同伴一族、启动引擎、驻站）与先锋化身的手牌／生命修正。
//! 规则层的做法在 src/seat/。

use std::collections::BTreeMap;

use serde::Serialize;

use crate::card::ability::{self, Ability, Amount, Defined, Effect, Node, TargetSlot, Who};
use crate::card::effects::flow::{parse_any_defined, MemRef};
use crate::card::script::Params;
use crate::card::trigger::{TriggerDef, TriggerMode};
use crate::card::filter::valid::{Alt, Base, Prop, ValidExpr};
use crate::card::Unsupported;
use crate::state::Zone;

// ---------------- 筛选条件 ----------------

/// 看牌手关系的筛选属性。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum SeatProp {
    /// 是某位牌手的指挥官（903.3）
    IsCommander,
    /// 是徽记（命令区里名字以 Emblem 开头的效果对象，114）
    Emblem,
    /// 由这条异能指定为目标的牌手操控
    TargetedPlayerCtrl,
    /// 由第 N 个目标位指的牌手操控：群体效果自己取的牌手目标（scope_all_to_target 落定）。
    /// 模式咒语合并后各模式的目标位挤在一条异能里，「目标牌手」只能认本模式那一位（沙垂兹银毫：墨灵给对手、指示物给自己）
    TargetedPlayerCtrlAt(usize),
    /// 由主动牌手操控
    ActivePlayerCtrl,
    /// 由（与来源相关的）防御牌手操控
    DefenderCtrl,
    /// 由来源所结附的永久物的操控者操控
    EnchantedControllerCtrl,
    /// 由被来源（诅咒）结附的牌手操控
    EnchantedPlayerCtrl,
    /// 由这些牌手之一操控：点名的，或符合条件的牌手
    ControlledBy(Box<PlayerSet>),
    /// 牌名就是这个（同伴「Partner with」找搭档用）
    Named(String),
    /// 是魔戒持有者
    RingBearer,
    /// 由你或你的队友操控
    YourTeamCtrl,
    /// 由这些牌手之一拥有
    OwnedBy(Box<PlayerSet>),
    /// 由这条异能指定为目标的牌手拥有
    TargetedPlayerOwn,
    /// 正在攻击你（或你的鹏洛客、你守护的战役）
    AttackingYou,
    /// 正在攻击这些牌手之一（或他们的鹏洛客、战役）
    AttackingPlayers(Box<PlayerSet>),
    // 牌手属性
    /// 牌手：来源所结附的永久物的操控者
    PlayerEnchantedController,
    /// 牌手：被来源（诅咒）结附
    PlayerEnchantedBy,
    /// 牌手：主动牌手
    PlayerActive,
    /// 牌手：有主动权
    PlayerHasInitiative,
    /// 牌手：（与来源相关的）防御牌手
    PlayerDefending,
    /// 牌手：不是你
    PlayerOther,
    /// 牌手：你或你的队友
    PlayerYourTeam,
    /// 牌手：君主
    PlayerMonarch,
    /// 身份局的主公（`Player.Leader`；主公是公开的）
    PlayerLeader,
    /// 牌手：速度到了 4
    PlayerMaxSpeed,
    /// 牌手：生命最多（并列也算）
    PlayerMostLife,
    /// 牌手：就是这些牌手之一
    PlayerIn(Box<PlayerSet>),
    /// 牌手：不是主动牌手
    PlayerNonActive,
    /// 牌手：主动牌手的对手
    PlayerOpponentToActive,
    /// 牌手：这些牌手之一的对手
    PlayerOpponentOf(Box<PlayerSet>),
    /// 牌手：本回合失去过生命
    PlayerLostLife,
    /// 牌手：本回合有永久物牌进了他的坟场（降临，700.14）
    PlayerDescended,
    /// 牌手：操控的地比你多
    PlayerMoreLandsThanYou,
    /// 牌手：是正在结算的这条异能指定的目标（`Player.targetedBy`，Kuroki）
    PlayerTargeted,
    /// 牌：拥有者是来源记住的某位牌手
    RememberedPlayerOwn,
    /// 永久物／牌身上贴有贴纸（`stickered` 或 `stickeredWith Name|Art|Ability|PT`）
    Stickered(Option<StickerKind>),
    /// 生物类别数量比较（`numCreatureTypesGE2`）
    NumCreatureTypes(crate::card::filter::valid::Cmp, i32),
    /// 宿主牌（Unstable `Types:Host Creature ...`）
    Host,
}

/// 一群牌手：点名的，或符合条件的。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum PlayerSet {
    Who(Who),
    Valid(ValidExpr),
}

/// 这个属性只看牌手。
pub fn is_player_prop(p: &SeatProp) -> bool {
    matches!(p, SeatProp::PlayerEnchantedController | SeatProp::PlayerEnchantedBy | SeatProp::PlayerActive | SeatProp::PlayerHasInitiative | SeatProp::PlayerDefending | SeatProp::PlayerOther | SeatProp::PlayerYourTeam | SeatProp::PlayerMonarch | SeatProp::PlayerLeader | SeatProp::PlayerMaxSpeed | SeatProp::PlayerMostLife | SeatProp::PlayerIn(_))
        || matches!(p, SeatProp::PlayerNonActive | SeatProp::PlayerOpponentToActive | SeatProp::PlayerOpponentOf(_) | SeatProp::PlayerLostLife | SeatProp::PlayerDescended | SeatProp::PlayerMoreLandsThanYou | SeatProp::PlayerTargeted)
}

/// 筛选条件开头的词：`Emblem`、`Emblem.YouCtrl`。
pub fn parse_head(h: &str) -> Option<(Base, Vec<Prop>)> {
    match h {
        "Emblem" => Some((Base::Card, vec![Prop::Seat(SeatProp::Emblem)])),
        _ => None,
    }
}

/// 筛选条件里的一个属性。`player`：写在 `Player.` 后面。
pub fn parse_prop(p: &str, player: bool) -> Option<SeatProp> {
    if player {
        return Some(match p {
            "EnchantedController" => SeatProp::PlayerEnchantedController,
            "EnchantedBy" => SeatProp::PlayerEnchantedBy,
            "Active" => SeatProp::PlayerActive,
            "hasInitiative" => SeatProp::PlayerHasInitiative,
            "Defending" | "DefendingPlayer" => SeatProp::PlayerDefending,
            "Other" => SeatProp::PlayerOther,
            "YourTeam" => SeatProp::PlayerYourTeam,
            "isMonarch" => SeatProp::PlayerMonarch,
            "Leader" => SeatProp::PlayerLeader,
            "MaxSpeed" => SeatProp::PlayerMaxSpeed,
            "withMostLife" => SeatProp::PlayerMostLife,
            "NonActive" => SeatProp::PlayerNonActive,
            "OpponentToActive" => SeatProp::PlayerOpponentToActive,
            "LostLifeThisTurn" => SeatProp::PlayerLostLife,
            "descended" => SeatProp::PlayerDescended,
            "withMoreLandsThanYou" => SeatProp::PlayerMoreLandsThanYou,
            "targetedBy" => SeatProp::PlayerTargeted,
            other => SeatProp::PlayerOpponentOf(Box::new(parse_player_set(other.strip_prefix("OpponentOf ")?.trim())?)),
        });
    }
    Some(match p {
        "IsCommander" => SeatProp::IsCommander,
        "TargetedPlayerCtrl" => SeatProp::TargetedPlayerCtrl,
        "ActivePlayerCtrl" => SeatProp::ActivePlayerCtrl,
        "DefenderCtrl" | "DefendingPlayerCtrl" => SeatProp::DefenderCtrl,
        "EnchantedPlayerCtrl" => SeatProp::EnchantedPlayerCtrl,
        "EnchantedControllerCtrl" => SeatProp::EnchantedControllerCtrl,
        "IsRingbearer" | "IsRingBearer" => SeatProp::RingBearer,
        "TargetedPlayerOwn" => SeatProp::TargetedPlayerOwn,
        "YourTeamCtrl" => SeatProp::YourTeamCtrl,
        "RememberedPlayerOwn" => SeatProp::RememberedPlayerOwn,
        "stickered" => SeatProp::Stickered(None),
        "Host" => SeatProp::Host,
        "attackingYou" => SeatProp::AttackingYou,
        _ => {
            if let Some(rest) = p.strip_prefix("stickeredWith ") {
                return Some(SeatProp::Stickered(Some(StickerKind::parse(rest.trim())?)));
            }
            if let Some(rest) = p.strip_prefix("numCreatureTypes") {
                let (cmp, n) = crate::card::filter::valid::Cmp::parse_with_number(rest)?;
                return Some(SeatProp::NumCreatureTypes(cmp, n));
            }
            if let Some(rest) = p.strip_prefix("ControlledBy ") {
                return Some(SeatProp::ControlledBy(Box::new(parse_player_set(rest.trim())?)));
            }
            if let Some(rest) = p.strip_prefix("OwnedBy ") {
                return Some(SeatProp::OwnedBy(Box::new(parse_player_set(rest.trim())?)));
            }
            let rest = p.strip_prefix("attacking ")?.trim();
            SeatProp::AttackingPlayers(Box::new(parse_player_set(rest)?))
        }
    })
}

/// `ControlledBy` 后面那段：`Player.IsRemembered` 这类筛选，或 `TriggeredTarget` 这类点名。
fn parse_player_set(s: &str) -> Option<PlayerSet> {
    if s.starts_with("Player") || s.starts_with("You") || s.starts_with("Opponent") {
        if let Ok(v) = ValidExpr::parse(s) {
            if v.is_players_only() {
                return Some(PlayerSet::Valid(v));
            }
        }
    }
    let who = match s {
        "TargetedController" | "ParentTargetedController" => Who::Defined(Defined::Mem(MemRef::Controller(Box::new(MemRef::Targeted)))),
        "TargetedOrController" => Who::Defined(Defined::Seat(SeatDefined::TargetedOrController(None))),
        _ => parse_any_defined(s, None, None).ok()?,
    };
    Some(PlayerSet::Who(who))
}

/// 群体效果（`…All`）自己取的牌手目标＝只管那位牌手操控的（Forge 各 `*AllEffect` 都按目标牌手过滤）：
/// 「消灭目标对手操控的所有非地永久物」。目标位不进筛选就等于没取：整片连自己的一起消灭。
/// 写的是目标位序号（`TargetedPlayerCtrlAt`）：模式咒语合并时 Node::shifted 经 [`shift_valid_slots`] 一起挪。
pub fn scope_all_to_target(effect: Effect, api: &str, own: Option<(usize, &TargetSlot)>) -> Result<Effect, Unsupported> {
    let Some((slot, _)) = own.filter(|(_, s)| s.valid.is_players_only()) else { return Ok(effect) };
    if !api.ends_with("All") {
        return Ok(effect);
    }
    // 落定成本模式自己的目标位（TargetedPlayerCtrlAt），合并模式时随 Node::shifted 一起挪（shift_valid_slots）；
    // 脚本里自己写的 TargetedPlayerCtrl 也换成这一位，免得把别的模式的目标牌手也算进来
    let ctrl = |mut v: ValidExpr| -> ValidExpr {
        for alt in v.alts.iter_mut().filter(|a| a.base != Base::Player) {
            alt.props.retain(|p| *p != Prop::Seat(SeatProp::TargetedPlayerCtrl));
            alt.props.push(Prop::Seat(SeatProp::TargetedPlayerCtrlAt(slot)));
        }
        v
    };
    Ok(match effect {
        Effect::DestroyAll { valid } => Effect::DestroyAll { valid: ctrl(valid) },
        Effect::TapAll { valid } => Effect::TapAll { valid: ctrl(valid) },
        Effect::UntapAll { valid } => Effect::UntapAll { valid: ctrl(valid) },
        Effect::PumpAll { power, toughness, keywords, valid } => Effect::PumpAll { power, toughness, keywords, valid: ctrl(valid) },
        Effect::PutCounterAll { kind, amount, valid } => Effect::PutCounterAll { kind, amount, valid: ctrl(valid) },
        // 只伤目标牌手的生物；牌手那一半照 ValidPlayers$
        Effect::DamageAll { amount, cards, players } => Effect::DamageAll { amount, cards: cards.map(ctrl), players },
        // 「目标牌手操控的生物都变成……」（Polymorphist's Jest、Mass Diminish）
        Effect::Tail(mut t) => {
            if let crate::card::effects::misc::TailEffect::Animate(a) = t.as_mut() {
                a.all = a.all.take().map(ctrl);
            }
            Effect::Tail(t)
        }
        Effect::Obj(mut o) => {
            if let crate::effects::objects::ObjEffect::AnimateAll { valid, .. } = o.as_mut() {
                *valid = ctrl(std::mem::replace(valid, ValidExpr { alts: vec![] }));
            }
            Effect::Obj(o)
        }
        // 其余写法（换区、献祭、变身……）各自的编译读了目标位；读没读到由 examples/all_target_audit.rs 全卡池审计盯着
        other => other,
    })
}

/// 合并模式时挪筛选里的目标位序号（只有 scope_all_to_target 落定的那种）。
pub fn shift_valid_slots(v: &mut ValidExpr, offset: usize) {
    fn prop(p: &mut Prop, offset: usize) {
        match p {
            Prop::Seat(SeatProp::TargetedPlayerCtrlAt(i)) => *i += offset,
            Prop::Not(q) => prop(q, offset),
            _ => {}
        }
    }
    for alt in &mut v.alts {
        alt.props.iter_mut().for_each(|p| prop(p, offset));
    }
}

/// `TargetsWithDefinedController$`：目标位的每一种写法都加上「由点名的牌手操控」（牌手目标就是他本人）。
/// 指向同一条异能别的目标位的（ParentTarget……）要跨目标位校验，由效果前的目标限制节点管（card/effects/misc.rs 的 prepare）。
/// `last`：前面最近的目标位（群体效果的 `Defined$ TargetedController`）。`Non…`：不由那位牌手操控。
pub fn with_controller(mut v: ValidExpr, d: &str, last: Option<usize>) -> Result<ValidExpr, Unsupported> {
    let bad = || Unsupported(format!("TargetsWithDefinedController {d}"));
    if is_cross_slot_controller(d) {
        return Err(bad());
    }
    // `Player.OpponentOf TriggeredPlayer`：写成牌手筛选
    if d.starts_with("Player.") {
        let set = PlayerSet::Valid(ValidExpr::parse(d).map_err(|_| bad())?);
        for alt in &mut v.alts {
            let set = Box::new(set.clone());
            alt.props.push(Prop::Seat(if alt.base == Base::Player { SeatProp::PlayerIn(set) } else { SeatProp::ControlledBy(set) }));
        }
        return Ok(v);
    }
    let (negate, name) = match d.strip_prefix("Non") {
        Some(rest) => (true, rest),
        None => (false, d),
    };
    let who = match name {
        // 「消灭了你的永久物的那位牌手」：消灭触发把肇事者记在触发牌手上
        "TriggeredCauser" => Who::Defined(Defined::TriggeredPlayer),
        _ => parse_any_defined(name, None, last).or_else(|_| crate::card::ability::parse_defined(name, last)).map_err(|_| bad())?,
    };
    for alt in &mut v.alts {
        let set = Box::new(PlayerSet::Who(who.clone()));
        let prop = Prop::Seat(if alt.base == Base::Player { SeatProp::PlayerIn(set) } else { SeatProp::ControlledBy(set) });
        alt.props.push(if negate { Prop::Not(Box::new(prop)) } else { prop });
    }
    Ok(v)
}

/// 这个点名指的是同一条异能前面那个目标位（或它的操控者）：要等前面的目标选好才能判。
pub fn is_cross_slot_controller(d: &str) -> bool {
    d.starts_with("Parent") || d.ends_with(" ParentTarget")
}

/// 按牌名找一张牌的筛选（不是脚本写法，给同伴用）。
pub fn named(name: &str) -> ValidExpr {
    ValidExpr { alts: vec![Alt { base: Base::Card, props: vec![Prop::Seat(SeatProp::Named(name.to_string()))] }] }
}

// ---------------- 点名 ----------------

/// 看牌手关系的点名。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum SeatDefined {
    /// 触发它的进攻生物所攻击的牌手（或所攻击的鹏洛客、战役的操控者／守护者）
    DefendingPlayer,
    /// 触发它的进攻生物所攻击的那一方本身（Forge 的 TriggeredDefender）：牌手，或被攻击的鹏洛客／战役
    AttackedTarget,
    /// 触发它的进攻生物的操控者（进攻牌手）
    AttackingPlayer,
    /// 来源所结附的：永久物的操控者，或被结附的牌手
    EnchantedController,
    /// 来源所结附的永久物的拥有者
    EnchantedOwner,
    /// 被来源（诅咒）结附的牌手
    EnchantedPlayer,
    /// 目标：是牌手就是他，是牌就是它的操控者（`None`＝这一项的全部目标）
    TargetedOrController(Option<usize>),
    /// 目标牌手与你
    TargetedAndYou(Option<usize>),
    /// 触发它的「成为目标的那个」的操控者
    TriggeredTargetController,
    TriggeredCardOwner,
    TriggeredAttackerController,
    /// 触发它的来源（造成伤害的那个）的操控者
    TriggeredSourceController,
    TriggeredBlockerController,
    /// 攻击「触发它的那个被攻击对象」的全部进攻生物
    TriggeredAttackers,
    /// 触发它的那个咒语的目标：是牌手就是他，是牌就是它的操控者（`TriggeredSpellAbilityTargetsOrController`）
    TriggeredSpellTargetsOrController,
    /// 这场战斗里被攻击的每个牌手和鹏洛客（`.Defending & Valid Planeswalker.Defending`）
    CombatDefenders,
    /// 除了上面那些以外的对手（`OppNonTriggeredSpellAbilityTargetsOrController`）
    OppsNotTargetedBySpell,
    /// 有主动权的牌手
    InitiativeHolder,
    /// 上一次投票里与你投了同一项（`same`）／投了你没投的一项的对手
    OpponentsVoted { same: bool },
}

/// 通用点名以外，这一块认的写法。
pub fn parse_defined(d: &str, last_slot: Option<usize>) -> Option<Defined> {
    Some(Defined::Seat(match d {
        "TriggeredDefendingPlayer" | "DefendingPlayer" => SeatDefined::DefendingPlayer,
        "TriggeredDefender" => SeatDefined::AttackedTarget,
        "TriggeredAttackingPlayer" | "AttackingPlayer" => SeatDefined::AttackingPlayer,
        "EnchantedController" => SeatDefined::EnchantedController,
        "EnchantedOwner" => SeatDefined::EnchantedOwner,
        "EnchantedPlayer" => SeatDefined::EnchantedPlayer,
        "TargetedOrController" => SeatDefined::TargetedOrController(last_slot),
        "TriggeredTargetController" => SeatDefined::TriggeredTargetController,
        "TriggeredCardOwner" => SeatDefined::TriggeredCardOwner,
        "TriggeredAttackerController" => SeatDefined::TriggeredAttackerController,
        "TriggeredSourceController" => SeatDefined::TriggeredSourceController,
        "TriggeredAttackedTarget" => return Some(Defined::TriggeredTarget),
        "TriggeredAttackers" => SeatDefined::TriggeredAttackers,
        "TriggeredSpellAbilityTargetsOrController" => SeatDefined::TriggeredSpellTargetsOrController,
        "OppNonTriggeredSpellAbilityTargetsOrController" => SeatDefined::OppsNotTargetedBySpell,
        "TriggeredBlockerController" => SeatDefined::TriggeredBlockerController,
        // 目标是牌手就是他，是牌就是它的操控者
        "ThisTargetedPlayer" | "ThisTargetedController" => SeatDefined::TargetedOrController(last_slot),
        "TargetedAndYou" => SeatDefined::TargetedAndYou(last_slot),
        "TriggeredOpponentVotedSame" => SeatDefined::OpponentsVoted { same: true },
        "TriggeredOpponentVotedDiff" => SeatDefined::OpponentsVoted { same: false },
        _ => return None,
    }))
}

impl SeatDefined {
    pub fn shift(&mut self, offset: usize) {
        if let SeatDefined::TargetedOrController(Some(i)) | SeatDefined::TargetedAndYou(Some(i)) = self {
            *i += offset;
        }
    }
}

// ---------------- 效果 ----------------

/// 这一块的效果，结算在 src/seat/。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum SeatEffect {
    /// 由这些牌手（依次）各做一次：`TokenOwner$`（衍生物归他）这类「以别人的名义」
    As { who: Who, node: Box<Node> },
    /// 「你可以」由别人决定（`OptionalDecider$`）：问他，答否就跳过其余节点
    AskOptional { who: Who },
    /// 得到毒性指示物
    Poison { who: Who, amount: Amount },
    /// 比点（701.23）：与一位对手各亮牌库顶，自己的法术力值较大就赢；`with`：指定的对手
    /// `remember`：把比点的对手记住（「那位牌手」）
    Clash { win: Vec<Node>, lose: Vec<Node>, with: Option<Who>, remember: bool },
    /// 投票（701.38）：各牌手依次投给一个选项
    Vote(Box<VoteSpec>),
    /// 冒险进入地城（701.46）；`undercity`：只能进地下城（主动权）
    Venture { who: Who, undercity: bool },
    /// 取得主动权（724）
    TakeInitiative { who: Who },
    /// 魔戒诱惑你（701.52）
    RingTempts,
    /// 速度（702.179）加一
    SpeedUp,
    /// 点名牌手的速度加一或减一（`ChangeSpeed$`）：加到 4 为止，减不到 1 以下；`start`：只让没有速度的变成 1（启动引擎）
    ChangeSpeed { who: Who, up: bool, start: bool },
    /// 驻站（702.184）：放等于横置生物力量数的充电指示物
    Station,
    /// 这些牌手各自决定要不要做，做的人以自己的名义做（「每位牌手可以抓一张」）；
    /// `remember`：把做了的牌手记住（「没调查的每位对手各失去 1 点生命」）
    MayEach { who: Who, node: Box<Node>, remember: bool },
    /// 由这位牌手决定要不要做这一步
    MayBy { who: Who, node: Box<Node> },
    /// 在这些牌手的下一个回合操控他们（722）
    /// `combat`：只操控他的下一个战斗阶段（Combat$）
    ControlPlayer { who: Who, controller: Who, combat: bool },
    /// 混战（702.121）：这次战斗你攻击了几位对手，就 +几/+几 直到回合结束
    Melee,
    /// 无数（702.116）：来源的复制品攻击防御牌手以外的每位对手（各问一次要不要）
    Myriad,
    /// 把这张（手里有色的）牌当作随机一张能产它某色法术力的基本地的复制品下出（`PlayLandVariant | Clone$ BasicLand`）
    PlayAsBasicLand,
    /// 放弃这个持续阴谋（701.32）：翻面放到阴谋牌库底；`remember`：把放弃的阴谋记在来源上（RememberAbandoned$）
    Abandon { remember: bool },
    /// 启动阴谋（701.31）：把阴谋牌库顶那张翻开；`again`：把触发它的那个阴谋再启动一次（Again$）
    SetInMotion { again: bool, amount: Amount },
    /// 时空行走（701.24）：时空操控者把面朝上的时空放到底、翻开新的一张
    Planeswalk,
    /// 混沌降临（901.9a）
    ChaosEnsues,
    /// 翻时空套牌的几种做法（跨时空通道、诺恩种核、空间融合、无限阶梯、沃土、悟道池），见 crate::seat::planechase
    PlanarOp(crate::seat::planechase::PlanarOp),
    /// 打开游乐设施（701.49）：从游乐设施牌库顶翻开 amount 张放进战场
    OpenAttraction { amount: Amount },
    /// 领取游乐设施奖品（Unfinity Prize）：执行来源的 Prize 异能并发 PrizeClaimed
    ClaimThePrize,
    /// 组装奇械（Unstable）：翻开奇械牌库顶放到选定的曲柄槽（1–3）；`reassemble` 为把已在场的奇械改放槽位
    AssembleContraption { amount: Amount, reassemble: bool, target: Option<Who> },
    /// 推进曲柄指示物到下一个槽位并可摇动该槽奇械（Clock of DOOOOOOOOOOOOM!）
    AdvanceCrank,
    /// 往永久物或坟场牌上贴贴纸（Unfinity PutSticker）
    PutSticker(Box<PutStickerSpec>),
    /// 拼装（Unstable Augment）：把一张带拼装的牌合到目标宿主生物上；`search_zones` 非空时先搜寻一张拼装牌
    CombineAugment { host: Who, augment: Option<Who>, search_zones: Vec<Zone> },
}

/// 拼装牌（Unstable Augment）的卡面定义。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AugmentSpec {
    pub cost: crate::card::Cost,
    pub power_mod: i32,
    pub toughness_mod: i32,
    /// 替换宿主的进场触发条件（`SVar:AugmentTrigger`）
    pub trigger: Option<Box<TriggerDef>>,
    /// 改为起动式异能的费用（`SVar:AugmentActivated`，Steam-Powered / Zombified）
    pub activated_cost: Option<crate::card::Cost>,
}

/// 贴纸种类（Unfinity）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum StickerKind {
    Name,
    Art,
    Ability,
    PT,
}

impl StickerKind {
    pub fn parse(s: &str) -> Option<StickerKind> {
        match s.trim() {
            "Name" => Some(StickerKind::Name),
            "Art" => Some(StickerKind::Art),
            "Ability" => Some(StickerKind::Ability),
            "PT" => Some(StickerKind::PT),
            _ => None,
        }
    }
}

/// 贴纸页上的单张贴纸定义（`SVar:STK1..STK10`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StickerSpec {
    pub kind: StickerKind,
    pub word: Option<String>,
    pub tickets: i32,
    pub text: String,
    pub pt: Option<(i32, i32)>,
    pub keywords: Vec<crate::card::Keyword>,
    pub activated: Vec<crate::card::Activated>,
    pub mana_abilities: Vec<crate::card::ManaAbility>,
    pub triggers: Vec<TriggerDef>,
    pub statics: Vec<crate::card::StaticAbility>,
}

/// `PutSticker` 效果的参数。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PutStickerSpec {
    pub kind: Option<StickerKind>,
    pub defined: Option<Who>,
    pub choices: Option<ValidExpr>,
    pub choice_zone: Zone,
    pub optional: bool,
    pub max_tickets: Option<Amount>,
    pub no_ticket_cost: bool,
}

/// `Count$CardStickers.*` 的查询种类。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum CardStickerQuery {
    All,
    Kind(StickerKind),
    NameMinLetters(usize),
    NameMaxLetters(usize),
    NameLetter(char),
    NameStartsWithChosenType,
}

/// 各对象／牌手的得票数存在来源记忆 stored 里的名字前缀。
pub const VOTES_KEY: &str = "\u{1}Votes:";

pub fn votes_key(t: crate::state::Target) -> String {
    match t {
        crate::state::Target::Player(p) => format!("{VOTES_KEY}P{}", p.index()),
        crate::state::Target::Object(o) => format!("{VOTES_KEY}O{}", o.0),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct VoteSpec {
    pub voters: Who,
    pub choices: Vec<Vec<Node>>,
    /// 平票时改做这个
    pub tied: Option<Vec<Node>>,
    /// 每个选项都做，`VoteNum` 是它得的票数
    pub store_num: bool,
    /// 投给牌（`VoteCard$`）：在哪个区的哪些牌、可以不投；得票最多的记住后做 `sub`
    pub cards: Option<(ValidExpr, Zone, bool)>,
    pub sub: Vec<Node>,
    /// 每一票都做一次它投的那一项（EachVote$）
    pub each: bool,
    /// 投给牌手：Some(true) 只能投给别人
    pub vote_player: Option<bool>,
    /// 只记下每个对象／牌手得了几票（之后按 `Votes` 取），不做别的
    pub tally: bool,
    /// 记住得了票的对象（RememberVotedObjects$）
    pub remember_voted: bool,
}

impl SeatEffect {
    pub fn needs_decisions(&self) -> bool {
        match self {
            SeatEffect::As { node, .. } => Ability { slots: vec![], nodes: vec![(**node).clone()], modes: None }.needs_decisions(),
            SeatEffect::MayEach { .. } | SeatEffect::MayBy { .. } => true,
            SeatEffect::PlayAsBasicLand | SeatEffect::Abandon { .. } | SeatEffect::Planeswalk | SeatEffect::ChaosEnsues | SeatEffect::OpenAttraction { .. } | SeatEffect::ClaimThePrize => false,
            SeatEffect::PlanarOp(op) => op.asks(),
            SeatEffect::Poison { .. } | SeatEffect::TakeInitiative { .. } | SeatEffect::SpeedUp | SeatEffect::ChangeSpeed { .. } | SeatEffect::Station | SeatEffect::ControlPlayer { .. } | SeatEffect::Melee => false,
            SeatEffect::Myriad => true,
            _ => true,
        }
    }

    pub fn shift(&mut self, offset: usize) {
        let fix = |w: &mut Who| match w {
            Who::Slot(i) => *i += offset,
            Who::Defined(Defined::Seat(s)) => s.shift(offset),
            _ => {}
        };
        let fix_nodes = |ns: &mut Vec<Node>| {
            for n in ns.iter_mut() {
                *n = n.shifted(offset);
            }
        };
        match self {
            SeatEffect::As { who, node } | SeatEffect::MayEach { who, node, .. } | SeatEffect::MayBy { who, node } => {
                fix(who);
                **node = node.shifted(offset);
            }
            SeatEffect::AskOptional { who } | SeatEffect::Poison { who, .. } | SeatEffect::Venture { who, .. } | SeatEffect::TakeInitiative { who } => fix(who),
            SeatEffect::Clash { win, lose, with, .. } => {
                fix_nodes(win);
                fix_nodes(lose);
                if let Some(w) = with.as_mut() {
                    fix(w);
                }
            }
            SeatEffect::Vote(v) => {
                fix(&mut v.voters);
                v.choices.iter_mut().for_each(fix_nodes);
                fix_nodes(&mut v.sub);
                if let Some(t) = v.tied.as_mut() {
                    fix_nodes(t);
                }
            }
            SeatEffect::ControlPlayer { who, controller, .. } => {
                fix(who);
                fix(controller);
            }
            SeatEffect::ChangeSpeed { who, .. } => fix(who),
            SeatEffect::AssembleContraption { target: Some(w), .. } => fix(w),
            SeatEffect::PutSticker(spec) => {
                if let Some(w) = spec.defined.as_mut() {
                    fix(w);
                }
            }
            SeatEffect::CombineAugment { host, augment, .. } => {
                fix(host);
                if let Some(a) = augment.as_mut() {
                    fix(a);
                }
            }
            SeatEffect::AssembleContraption { target: None, .. } | SeatEffect::AdvanceCrank => {}
            SeatEffect::RingTempts | SeatEffect::SpeedUp | SeatEffect::Station | SeatEffect::Melee | SeatEffect::Myriad | SeatEffect::PlayAsBasicLand | SeatEffect::Abandon { .. } | SeatEffect::SetInMotion { .. } | SeatEffect::Planeswalk | SeatEffect::ChaosEnsues | SeatEffect::PlanarOp(_) | SeatEffect::OpenAttraction { .. } | SeatEffect::ClaimThePrize => {}
        }
    }

    /// 里面带着的节点串（衍生物脚本要预先读）。
    pub fn nested_nodes(&self) -> Vec<Vec<Node>> {
        match self {
            SeatEffect::As { node, .. } | SeatEffect::MayEach { node, .. } | SeatEffect::MayBy { node, .. } => vec![vec![(**node).clone()]],
            SeatEffect::Clash { win, lose, .. } => vec![win.clone(), lose.clone()],
            SeatEffect::Vote(v) => v.choices.iter().cloned().chain(v.tied.clone()).chain(std::iter::once(v.sub.clone())).collect(),
            _ => vec![],
        }
    }

    /// 要用到的衍生物脚本（地城是衍生物脚本）。
    pub fn token_scripts(&self) -> Vec<String> {
        match self {
            SeatEffect::Venture { undercity: false, .. } => DUNGEONS.iter().map(|d| d.to_string()).collect(),
            SeatEffect::Venture { undercity: true, .. } | SeatEffect::TakeInitiative { .. } => vec![UNDERCITY.to_string()],
            _ => vec![],
        }
    }
}

/// 冒险能进的地城（衍生物脚本名）。
pub const DUNGEONS: [&str; 3] = ["lost_mine_of_phandelver", "dungeon_of_the_mad_mage", "tomb_of_annihilation"];
/// 主动权的地下城
pub const UNDERCITY: &str = "undercity";

pub fn handles(api: &str) -> bool {
    matches!(api, "Poison" | "Clash" | "Vote" | "Venture" | "TakeInitiative" | "RingTemptsYou" | "ControlPlayer" | "PlayLandVariant" | "ChangeSpeed" | "Abandon" | "SetInMotion" | "Planeswalk" | "ChaosEnsues" | "PlanarOp" | "OpenAttraction" | "ClaimThePrize" | "AssembleContraption" | "AdvanceCrank" | "PutSticker" | "CombineAugment")
}

/// 包一层「由这些牌手各做一次」（`TokenOwner$` 不是你时）。
pub fn as_players(who: Who, effect: Effect) -> Effect {
    Effect::Seat(Box::new(SeatEffect::As { who, node: Box::new(Node { effect, condition: None, optional: false }) }))
}

/// `OptionalDecider$`：`You`、`True` 就是普通的「你可以」，别的写法由别人决定。
pub fn optional_decider(d: &str) -> Result<Option<Who>, Unsupported> {
    Ok(match d {
        "You" | "True" => None,
        "TriggeredCardController" | "TriggeredSourceController" => Some(Who::Defined(Defined::TriggeredCardController)),
        "TriggeredPlayer" | "TriggeredActivator" => Some(Who::Defined(Defined::TriggeredPlayer)),
        "Opponent" => Some(Who::Defined(Defined::Opponents)),
        other => match ability::parse_defined(other, None) {
            Ok(w) => Some(w),
            Err(_) => return Err(Unsupported(format!("OptionalDecider {other}"))),
        },
    })
}

/// 效果上的 `OptionalDecider$`：抓牌是每位抓牌的人自己决定；其余由那位牌手决定这一步做不做。
pub fn optional_effect(effect: Effect, d: &str, last_slot: Option<usize>) -> Result<Effect, Unsupported> {
    let node = |e: Effect| Box::new(Node { effect: e, condition: None, optional: false });
    Ok(Effect::Seat(Box::new(match effect {
        Effect::Draw { amount, who } => SeatEffect::MayEach { who, node: node(Effect::Draw { amount, who: Who::Defined(Defined::You) }), remember: false },
        // 反身触发的「你可以」是触发自己的事，不是这一步做不做
        Effect::Flow(f) if matches!(*f, crate::card::effects::flow::FlowEffect::Immediate { .. }) => return Err(Unsupported("反身触发上的 OptionalDecider".into())),
        e => {
            let who = match d {
                "You" | "True" => Who::Defined(Defined::You),
                other => ability::parse_defined(other, last_slot).map_err(|_| Unsupported(format!("OptionalDecider {other}")))?,
            };
            SeatEffect::MayBy { who, node: node(e) }
        }
    })))
}

/// 牌手动作的「可以」（`Optional$`）由做这件事的牌手决定，不是效果的操控者：
/// 「其操控者可以搜寻……」（Erode、Path to Exile）、「任一对手可以牺牲……」、「目标牌手可以弃……」。
/// Forge 在各效果里问的都是那位牌手（ChangeZone 问 Chooser$ 或 DefinedPlayer$，Discard／Sacrifice／Scry／DigUntil 问 Defined$）。
/// 做事的人就是你的，原样交回（Err），照旧由操控者答。
pub fn optional_by_actor(effect: Effect) -> Result<Effect, Effect> {
    let you = || Who::Defined(Defined::You);
    let is_you = |w: &Who| *w == you();
    let each = |who: Who, e: Effect| Effect::Seat(Box::new(SeatEffect::MayEach { who, node: Box::new(Node { effect: e, condition: None, optional: false }), remember: false }));
    match effect {
        Effect::Discard { amount, who, mode } if !is_you(&who) => Ok(each(who, Effect::Discard { amount, who: you(), mode })),
        Effect::Sacrifice { valid, amount, who } if !is_you(&who) => Ok(each(who, Effect::Sacrifice { valid, amount, who: you() })),
        Effect::Scry { amount, who } if !is_you(&who) => Ok(each(who, Effect::Scry { amount, who: you() })),
        Effect::Surveil { amount, who } if !is_you(&who) => Ok(each(who, Effect::Surveil { amount, who: you() })),
        Effect::Mill { amount, who } if !is_you(&who) => Ok(each(who, Effect::Mill { amount, who: you() })),
        Effect::Tail(t) => match *t {
            crate::card::effects::misc::TailEffect::Fetch(f) => match (&f.chooser, &f.players) {
                // 由别人来挑（「你搜寻目标牌手的牌库」配 Chooser$）：挑的人决定
                (Some(c), _) if !is_you(c) => {
                    let who = c.clone();
                    Ok(Effect::Seat(Box::new(SeatEffect::MayBy { who, node: Box::new(Node { effect: Effect::Tail(Box::new(crate::card::effects::misc::TailEffect::Fetch(f))), condition: None, optional: false }) })))
                }
                (None, Some(w)) if !is_you(w) => {
                    let who = w.clone();
                    let mine = crate::card::effects::misc::FetchSpec { players: Some(you()), all_players: false, ..*f };
                    Ok(each(who, Effect::Tail(Box::new(crate::card::effects::misc::TailEffect::Fetch(Box::new(mine))))))
                }
                _ => Err(Effect::Tail(Box::new(crate::card::effects::misc::TailEffect::Fetch(f)))),
            },
            // 「亮出手牌，由你选一张弃掉」：挑的是你，照旧你答
            crate::card::effects::misc::TailEffect::Discard(d) if d.you_choose => Err(Effect::Tail(Box::new(crate::card::effects::misc::TailEffect::Discard(d)))),
            // 「弃任意张」：Optional$ 只是可以一张不弃，弃的人挑的时候自己决定，不另问
            crate::card::effects::misc::TailEffect::Discard(d) if d.any_number => Ok(Effect::Tail(Box::new(crate::card::effects::misc::TailEffect::Discard(d)))),
            crate::card::effects::misc::TailEffect::Discard(mut d) if !is_you(&d.who) && d.chooser.is_none() => {
                let who = std::mem::replace(&mut d.who, you());
                Ok(each(who, Effect::Tail(Box::new(crate::card::effects::misc::TailEffect::Discard(d)))))
            }
            t => Err(Effect::Tail(Box::new(t))),
        },
        Effect::Flow(fl) => match *fl {
            crate::card::effects::flow::FlowEffect::DigUntil(mut d) if !is_you(&d.who) => {
                let who = std::mem::replace(&mut d.who, you());
                Ok(each(who, Effect::Flow(Box::new(crate::card::effects::flow::FlowEffect::DigUntil(d)))))
            }
            fl => Err(Effect::Flow(Box::new(fl))),
        },
        e => Err(e),
    }
}

/// 触发的「你可以」由别人决定时：放一个问他的节点在最前面。
pub fn ask_first(ability: &mut Ability, who: Who) {
    ability.nodes.insert(0, Node { effect: Effect::Seat(Box::new(SeatEffect::AskOptional { who })), condition: None, optional: false });
}

fn nested(name: &str, svars: &BTreeMap<String, String>, parent: &[TargetSlot], depth: usize) -> Result<Vec<Node>, Unsupported> {
    let line = svars.get(name.trim()).ok_or_else(|| Unsupported(format!("找不到子异能 {name}")))?;
    let mut sub = Ability { slots: parent.to_vec(), ..Ability::default() };
    ability::compile_into(line, svars, &mut sub, depth + 1)?;
    if sub.modes.is_some() {
        return Err(Unsupported("分支或重复里的模式咒语".into()));
    }
    if sub.slots.len() != parent.len() {
        return Err(Unsupported("子异能自己取目标".into()));
    }
    Ok(sub.nodes)
}

pub fn compile(api: &str, p: &mut Params, svars: &BTreeMap<String, String>, ab: &Ability, own_slot: Option<usize>, last_slot: Option<usize>, depth: usize) -> Result<Effect, Unsupported> {
    let who = |p: &mut Params, default: Defined| -> Result<Who, Unsupported> {
        if let Some(i) = own_slot {
            return Ok(Who::Slot(i));
        }
        match p.take("Defined") {
            Some(d) => ability::parse_defined(&d, last_slot),
            None => Ok(Who::Defined(default)),
        }
    };
    let e = match api {
        "Poison" => SeatEffect::Poison { amount: Amount::parse(&p.take("Num").unwrap_or_else(|| "1".into()), svars)?, who: who(p, Defined::You)? },
        "Clash" => {
            let win = match p.take("WinSubAbility") {
                Some(n) => nested(&n, svars, &ab.slots, depth)?,
                None => vec![],
            };
            let lose = match p.take("OtherwiseSubAbility") {
                Some(n) => nested(&n, svars, &ab.slots, depth)?,
                None => vec![],
            };
            // 记住和谁比的点（后面「那位牌手」）
            let remember = p.flag("RememberClasher");
            // 和点名的对手比点；没点名就由你选一位对手（701.23a）。
            // 比点异能自己的目标（拔牙的「目标牌手」、漩涡吞噬的「目标生物」）是给后面效果用的，不决定和谁比
            let with = match p.take("Defined") {
                Some(d) => Some(ability::parse_defined(&d, own_slot.or(last_slot))?),
                None => None,
            };
            SeatEffect::Clash { win, lose, with, remember }
        }
        "Vote" => {
            // 投给牌：得票最多（并列也算）的记住，做 VoteSubAbility
            let cards = match p.take("VoteCard") {
                Some(v) => {
                    let zone = match p.take("Zone").as_deref() {
                        None | Some("Battlefield") => Zone::Battlefield,
                        Some("Graveyard") => Zone::Graveyard,
                        Some(z) => return Err(Unsupported(format!("投票的牌在 {z}"))),
                    };
                    Some((ValidExpr::parse(&v)?, zone, p.flag("UpTo")))
                }
                None => None,
            };
            let sub = match p.take("VoteSubAbility") {
                Some(n) if cards.is_some() => nested(&n, svars, &ab.slots, depth)?,
                Some(_) => return Err(Unsupported("投给选项又带 VoteSubAbility".into())),
                None => vec![],
            };
            // 投给牌手（`VotePlayer$ Player`；`Other`＝只能投给别人）
            let vote_player = match p.take("VotePlayer").as_deref() {
                None => None,
                Some("Player") => Some(false),
                Some("Other") => Some(true),
                Some(o) => return Err(Unsupported(format!("投给牌手 {o}"))),
            };
            // 只记票数、之后由「对每个……按得票数」处理（StoreVoteNum$＋RepeatEach 的 AmountFromVotes$）
            let tally = (cards.is_some() || vote_player.is_some()) && sub.is_empty() && p.peek("StoreVoteNum").is_some();
            let remember_voted = tally && p.flag("RememberVotedObjects");
            if cards.is_some() && !tally && (sub.is_empty() || p.peek("StoreVoteNum").is_some() || p.peek("RememberVotedObjects").is_some()) {
                return Err(Unsupported("投给牌的票数用法".into()));
            }
            let names = match (p.take("Choices"), &cards) {
                (Some(n), None) if vote_player.is_none() => n,
                (None, Some(_)) => String::new(),
                (None, None) if tally => String::new(),
                _ => return Err(Unsupported("投票不是投给选项".into())),
            };
            // 「投几票」存在 VoteNum 里：给选项里的 `VoteNum` 一个可存的名字
            let mut sv = svars.clone();
            sv.insert("VoteNum".into(), "Number$0".into());
            sv.insert("__VoteStore".into(), "DB$ StoreSVar | SVar$ VoteNum".into());
            let mut choices = Vec::new();
            for n in names.split(',').filter(|n| !n.trim().is_empty()) {
                choices.push(nested(n, &sv, &ab.slots, depth)?);
            }
            let tied = match p.take("VoteTiedAbility") {
                Some(n) => Some(nested(&n, &sv, &ab.slots, depth)?),
                None => None,
            };
            let store_num = p.flag("StoreVoteNum");
            // 秘密投票只影响显示（引擎不出文字，谁投了什么本来就在事件里）
            p.take("Secretly");
            p.take("VoteMessage");
            let each = p.flag("EachVote");
            // 取目标（投票决定怎么处理目标咒语）时，点名的是投票的人
            let voters = match p.take("Defined") {
                Some(d) => ability::parse_defined(&d, last_slot)?,
                None => who(p, Defined::EachPlayer)?,
            };
            SeatEffect::Vote(Box::new(VoteSpec { voters, choices, tied, store_num: store_num && !tally, cards, sub, each, vote_player, tally, remember_voted }))
        }
        "Venture" => {
            let undercity = match p.take("Dungeon").as_deref() {
                None => false,
                Some("Undercity") => true,
                Some(d) => return Err(Unsupported(format!("地城 {d}"))),
            };
            SeatEffect::Venture { who: who(p, Defined::You)?, undercity }
        }
        "TakeInitiative" => SeatEffect::TakeInitiative { who: who(p, Defined::You)? },
        "RingTemptsYou" => SeatEffect::RingTempts,
        "ChangeSpeed" => {
            let (up, start) = match p.take("Mode").as_deref() {
                Some("Increase") | None => (true, false),
                Some("Decrease") => (false, false),
                Some("Start") => (true, true),
                Some(m) => return Err(Unsupported(format!("ChangeSpeed 方式 {m}"))),
            };
            SeatEffect::ChangeSpeed { who: who(p, Defined::You)?, up, start }
        }
        "ControlPlayer" => {
            let controller = match p.take("Controller") {
                Some(c) => ability::parse_defined(&c, last_slot.and_then(|i| i.checked_sub(if own_slot.is_some() { 1 } else { 0 })))?,
                None => Who::Defined(Defined::You),
            };
            SeatEffect::ControlPlayer { combat: p.flag("Combat"), who: who(p, Defined::You)?, controller }
        }
        "PlayLandVariant" => {
            if p.take("Clone").as_deref() != Some("BasicLand") {
                return Err(Unsupported("PlayLandVariant 的 Clone".into()));
            }
            SeatEffect::PlayAsBasicLand
        }
        "Abandon" => SeatEffect::Abandon { remember: p.flag("RememberAbandoned") },
        "SetInMotion" => {
            let n = p.take("Amount").or_else(|| p.take("RepeatNum")).unwrap_or_else(|| "1".into());
            SeatEffect::SetInMotion { again: p.flag("Again"), amount: Amount::parse(&n, svars)? }
        }
        "Planeswalk" => {
            // 「时空行走到记住的那张」（从时空牌库里挑出来的）没做
            if p.peek("Defined").is_some() || p.peek("DontPlaneswalkAway").is_some() {
                return Err(Unsupported("Planeswalk 指定时空".into()));
            }
            SeatEffect::Planeswalk
        }
        "ChaosEnsues" => SeatEffect::ChaosEnsues,
        "PlanarOp" => {
            use crate::seat::planechase::PlanarOp;
            let n = p.take("Amount").and_then(|a| a.parse::<u32>().ok()).unwrap_or(1);
            match p.take("Op").as_deref() {
                Some("Tunnel") => SeatEffect::PlanarOp(PlanarOp::Tunnel(n)),
                Some("WalkTo") => SeatEffect::PlanarOp(PlanarOp::WalkTo { count: n, keep: p.flag("Keep") }),
                Some("Scry") => SeatEffect::PlanarOp(PlanarOp::Scry),
                Some("PickTop") => SeatEffect::PlanarOp(PlanarOp::PickTop(n)),
                Some("RunChaos") => SeatEffect::PlanarOp(PlanarOp::RunChaos { top: p.flag("Top").then_some(n) }),
                o => return Err(Unsupported(format!("PlanarOp {o:?}"))),
            }
        }
        "OpenAttraction" => {
            let amount = match p.take("Amount") {
                Some(a) => Amount::parse(&a, svars)?,
                None => Amount::Fixed(1),
            };
            SeatEffect::OpenAttraction { amount }
        }
        "ClaimThePrize" => SeatEffect::ClaimThePrize,
        "AssembleContraption" => {
            p.take("DefinedAssembler");
            let reassemble = p.flag("Reassemble");
            let target = match p.take("DefinedContraption") {
                Some(d) => Some(ability::parse_defined(&d, own_slot.or(last_slot))?),
                None if reassemble => own_slot.or(last_slot).map(Who::Slot),
                None => None,
            };
            let amount = match p.take("Amount") {
                Some(a) => Amount::parse(&a, svars)?,
                None => Amount::Fixed(1),
            };
            SeatEffect::AssembleContraption { amount, reassemble, target }
        }
        "AdvanceCrank" => SeatEffect::AdvanceCrank,
        "PutSticker" => {
            p.take("ChoiceTitle");
            let kind = match p.take("Kind") {
                None => None,
                Some(k) => Some(StickerKind::parse(&k).ok_or_else(|| Unsupported(format!("PutSticker Kind {k}")))?),
            };
            let defined = match p.take("Defined") {
                Some(d) => Some(ability::parse_defined(&d, own_slot.or(last_slot))?),
                None => None,
            };
            let choices = p.take("Choices").map(|v| ValidExpr::parse(&v)).transpose()?;
            let choice_zone = match p.take("ChoiceZone") {
                None => Zone::Battlefield,
                Some(z) => crate::card::effects::misc::parse_zone(&z)?,
            };
            let optional = p.flag("Optional");
            let max_tickets = p.take("MaxTickets").map(|a| Amount::parse(&a, svars)).transpose()?;
            let no_ticket_cost = p.flag("NoTicketCost");
            SeatEffect::PutSticker(Box::new(PutStickerSpec { kind, defined, choices, choice_zone, optional, max_tickets, no_ticket_cost }))
        }
        "CombineAugment" => {
            let host = match p.take("DefinedHost") {
                Some(d) => ability::parse_defined(&d, own_slot.or(last_slot))?,
                None => match own_slot.or(last_slot) {
                    Some(i) => Who::Slot(i),
                    None => Who::Defined(Defined::Itself),
                },
            };
            let augment = match p.take("DefinedAugment") {
                Some(d) => Some(ability::parse_defined(&d, own_slot.or(last_slot))?),
                None => None,
            };
            let search_zones = match p.take("SearchZones") {
                None => vec![],
                Some(zs) => zs.split(',').map(crate::card::effects::misc::parse_zone).collect::<Result<Vec<_>, _>>()?,
            };
            SeatEffect::CombineAugment { host, augment, search_zones }
        }
        other => return Err(Unsupported(format!("效果 {other}"))),
    };
    Ok(Effect::Seat(Box::new(e)))
}

/// 翻时空套牌的那几串子异能（Forge 把时空套牌当牌区，用 DigUntil／Dig／PeekAndReveal＋换区写）：
/// 认出整串是哪一种做法，换成一条 `DB$ PlanarOp`（时空套牌在原生引擎里只存牌的定义，不是牌区）。认不出的原样留着，照旧判不支持。
pub(crate) fn planar_deck_svars(svars: &mut BTreeMap<String, String>) {
    let names: Vec<String> = svars.iter().filter(|(_, b)| b.contains("PlanarDeck") && !b.contains("Origin$ PlanarDeck")).map(|(k, _)| k.clone()).collect();
    for name in names {
        let body = svars[&name].clone();
        let Ok(mut p) = Params::parse(&body) else { continue };
        let api = p.take("DB").unwrap_or_default();
        let amount = p.take("Amount").or_else(|| p.take("PeekAmount")).or_else(|| p.take("DigNum")).unwrap_or_else(|| "1".into());
        // 顺着子异能往下：做完这件事之后的那几步说明是哪一种
        let mut chain: Vec<String> = Vec::new();
        let sub = p.take("SubAbility");
        let mut next = sub.clone();
        while let Some(n) = next.filter(|n| !chain.contains(n)) {
            let Some(b) = svars.get(&n) else { break };
            chain.push(b.clone());
            next = Params::parse(b).ok().and_then(|mut q| q.take("SubAbility"));
        }
        let has = |s: &str| chain.iter().any(|b| b.contains(s));
        let op = match api.as_str() {
            "DigUntil" if body.contains("ImprintFound$ True") && has("LibraryPosition$ 0") && has("DB$ Planeswalk") => format!("Op$ Tunnel | Amount$ {amount}"),
            "DigUntil" if has("DontPlaneswalkAway$ True") => format!("Op$ WalkTo | Amount$ {amount} | Keep$ True"),
            "DigUntil" if has("DB$ Planeswalk | Defined$ Remembered") => format!("Op$ WalkTo | Amount$ {amount}"),
            "DigUntil" if has("DB$ ChaosEnsues | Defined$ Remembered") => "Op$ RunChaos".to_string(),
            "PeekAndReveal" if has("DB$ RunChaos") => format!("Op$ RunChaos | Amount$ {amount} | Top$ True"),
            "Dig" if body.contains("DestinationZone$ PlanarDeck") && body.contains("Optional$ True") => "Op$ Scry".to_string(),
            "Dig" if body.contains("DestinationZone$ PlanarDeck") && body.contains("DestinationZone2$ PlanarDeck") && body.contains("LibraryPosition$ -1") && body.contains("LibraryPosition2$ 0") && amount == "2" && p.peek("ChangeNum") == Some("1") => {
                match sub {
                    Some(s) => format!("Op$ PickTop | Amount$ {amount} | SubAbility$ {s}"),
                    None => format!("Op$ PickTop | Amount$ {amount}"),
                }
            }
            _ => continue,
        };
        svars.insert(name, format!("DB$ PlanarOp | {op}"));
    }
}

// ---------------- 卡面 ----------------

/// 同伴一族（702.124）：只影响组牌。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum PartnerKind {
    Partner,
    /// 有名字的同伴（「Partner with X」还带一个进场触发）
    With(String),
    /// 「Partner—Friends forever」这类限定同伴
    Group(String),
    ChooseBackground,
    DoctorsCompanion,
    /// 行侣（702.139）：条件在 [`SeatDef::companion`]
    Companion,
    /// 不是传奇生物也可以当指挥官
    CanBeCommander,
}

/// 行侣对起始套牌的要求（702.139a）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum CompanionRule {
    /// 起始套牌里每张牌都符合这个筛选
    Each(ValidExpr),
    /// 非地牌的牌名各不相同（鲁特莉）
    UniqueNames,
    /// 没有哪张牌的法术力费用里同一个法术力符号出现两次（耶刚莎）
    UniqueManaSymbols,
    /// 非地牌都有同一种牌类别（乌莫瑞）
    SharesCardType,
    /// 起始套牌比最少张数多至少二十张（悠里翁）
    DeckSizePlus20,
}

impl CompanionRule {
    /// `Companion:` 后面那段：`<筛选>:<叙述>` 或 `Special:<名字>:<叙述>`。
    fn parse(rest: &str) -> Result<CompanionRule, Unsupported> {
        let mut parts = rest.splitn(3, ':');
        let head = parts.next().unwrap_or("").trim();
        if head == "Special" {
            return match parts.next().unwrap_or("").trim() {
                "UniqueNames" => Ok(CompanionRule::UniqueNames),
                "UniqueManaSymbols" => Ok(CompanionRule::UniqueManaSymbols),
                "SharesCardType" => Ok(CompanionRule::SharesCardType),
                "DeckSizePlus20" => Ok(CompanionRule::DeckSizePlus20),
                other => Err(Unsupported(format!("行侣条件 Special:{other}"))),
            };
        }
        Ok(CompanionRule::Each(ValidExpr::parse(head).map_err(|e| Unsupported(format!("行侣条件 {head}：{}", e.0)))?))
    }
}

/// 地城的一个房间（309.4）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Room {
    pub name: String,
    pub ability: Ability,
    /// 通往的房间（下标）
    pub next: Vec<usize>,
}

/// 卡面上这一块的东西。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct SeatDef {
    pub partner: Vec<PartnerKind>,
    /// 行侣（702.139）对起始套牌的要求
    pub companion: Option<CompanionRule>,
    /// 先锋化身（手牌上限与起手、起始生命的修正）
    pub vanguard: Option<(i32, i32)>,
    /// 地城的房间，第一个是入口
    pub rooms: Vec<Room>,
    /// 启动引擎！（702.179）
    pub engines: bool,
    /// 「在每位其他牌手的重置步骤重置……」：要重置的永久物、出现条件
    pub untap_other: Vec<(ValidExpr, Option<crate::card::ability::Condition>)>,
    /// 指挥官税改付生命：每次之前从命令区施放过，不付 {2} 改付 2 点生命（丽莎）
    pub tax_in_life: bool,
    /// 规则叙述里法术力符号的颜色（颜色标识算它们，提示文字不算，903.4）：西塞、剑花娜吉拉的 {W}{U}{B}{R}{G}
    pub text_identity: Vec<crate::mana::Color>,
    /// 游乐设施（Unfinity）：固定亮灯数字、各版本亮灯变体、领奖异能（K:Prize）
    pub attraction_lights: Vec<u8>,
    pub attraction_variants: Vec<Vec<u8>>,
    pub prize: Option<Ability>,
    /// 贴纸页（SUNF，`K:StickerSheet`）：10 张贴纸（3 名 + 3 画 + 2 异能 + 2 攻防）
    pub sticker_sheet: Vec<StickerSpec>,
    /// 拼装牌（Unstable Augment，`K:Augment:<cost>:<+P/+T>`）
    pub augment: Option<Box<AugmentSpec>>,
}

/// 规则叙述里法术力符号带的颜色：`{W}`、混血 `{W/U}`、非瑞克西亚 `{G/P}` 都算；括号里的提示文字不算（903.4b）。
pub fn text_identity(oracle: &str) -> Vec<crate::mana::Color> {
    use crate::mana::Color;
    let mut out = Vec::new();
    let mut depth = 0u32;
    let mut sym: Option<String> = None;
    for ch in oracle.chars() {
        match (ch, sym.as_mut()) {
            ('{', _) => sym = Some(String::new()),
            ('}', Some(s)) => {
                if depth == 0 {
                    for part in s.split('/') {
                        let c = match part.trim() {
                            "W" => Color::W,
                            "U" => Color::U,
                            "B" => Color::B,
                            "R" => Color::R,
                            "G" => Color::G,
                            _ => continue,
                        };
                        if !out.contains(&c) {
                            out.push(c);
                        }
                    }
                }
                sym = None;
            }
            (_, Some(s)) => s.push(ch),
            ('(', None) => depth += 1,
            (')', None) => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    out
}

/// 「不付指挥官税的 {2}，改付 2 点生命」的那两行静态能力（`EffectZone$ Stack`、`Card.Self+wasCastFromCommand`）：
/// 减掉按次数算的 {2}、加上等量的生命。认领了返回 true。
pub fn tax_in_life_static(line: &str, svars: &BTreeMap<String, String>) -> bool {
    let Ok(p) = Params::parse(line) else { return false };
    if p.peek("ValidCard") != Some("Card.Self+wasCastFromCommand") || p.peek("EffectZone") != Some("Stack") || p.peek("Type") != Some("Spell") {
        return false;
    }
    let tax_x = svars.get("X").is_some_and(|v| v.trim() == "Count$CommanderCastFromCommandZone/Times.2");
    match p.peek("Mode") {
        Some("ReduceCost") => tax_x && p.peek("Amount") == Some("X") && p.peek("Cost").is_none(),
        Some("RaiseCost") => tax_x && p.peek("Cost") == Some("PayLife<X>") && p.peek("Amount").is_none(),
        _ => false,
    }
}

/// `S:Mode$ UntapOtherPlayer | ValidCard$ …`：认领了返回 Some。
pub fn untap_other_static(line: &str, svars: &BTreeMap<String, String>) -> Result<Option<(ValidExpr, Option<crate::card::ability::Condition>)>, Unsupported> {
    let mut p = Params::parse(line)?;
    if p.peek("Mode") != Some("UntapOtherPlayer") {
        return Ok(None);
    }
    p.take("Mode");
    let valid = ValidExpr::parse(&p.take("ValidCard").ok_or_else(|| Unsupported("UntapOtherPlayer 缺 ValidCard".into()))?)?;
    let cond = ability::take_static_condition(&mut p, svars)?;
    p.finish("静态能力 UntapOtherPlayer")?;
    Ok(Some((valid, cond)))
}

/// 这一块的关键字。认领了返回 true。
pub fn take_keyword(k: &str, svars: &BTreeMap<String, String>, def: &mut SeatDef, triggers: &mut Vec<TriggerDef>, activated: &mut Vec<crate::card::Activated>) -> Result<bool, Unsupported> {
    let (name, rest) = match k.split_once(':') {
        Some((n, r)) => (n.trim(), Some(r.trim())),
        None => (k.trim(), None),
    };
    match (name, rest) {
        ("Partner", None) => def.partner.push(PartnerKind::Partner),
        ("Partner", Some(g)) => def.partner.push(PartnerKind::Group(g.to_string())),
        ("Partner with", Some(other)) => {
            let other = other.split(':').next().unwrap_or(other).trim().to_string();
            triggers.push(partner_with_trigger(&other));
            def.partner.push(PartnerKind::With(other));
        }
        ("Choose a Background", None) => def.partner.push(PartnerKind::ChooseBackground),
        ("Doctor's companion", None) => def.partner.push(PartnerKind::DoctorsCompanion),
        ("Companion", Some(rest)) => {
            def.companion = Some(CompanionRule::parse(rest)?);
            def.partner.push(PartnerKind::Companion);
        }
        // 地下城只能由「冒险进入地下城」进入：冒险时本来就只从另外三个地城里选（crate::seat）
        ("You can't enter this dungeon unless you \"venture into Undercity.\"", None) => {}
        // 「可以当你的指挥官」只影响组牌
        ("CARDNAME can be your commander.", None) => def.partner.push(PartnerKind::CanBeCommander),
        ("Start your engines", None) => def.engines = true,
        ("Station", Some(_)) => activated.push(station_ability()),

        ("Dungeon", Some(list)) => {
            def.rooms = compile_rooms(list, svars)?;
        }
        ("Visit", Some(svar)) => {
            let line = svars.get(svar).ok_or_else(|| Unsupported(format!("Visit 找不到 {svar}")))?;
            let ability = ability::compile_params(Params::parse(line)?, svars)?;
            triggers.push(TriggerDef {
                mode: TriggerMode::Seat(SeatTrigger::VisitAttraction { card: Some(ValidExpr::self_only()), player: None }),
                zones: vec![Zone::Battlefield],
                ability,
                optional: false,
                ext: Default::default(),
            });
        }
        ("Prize", Some(svar)) => {
            let line = svars.get(svar).ok_or_else(|| Unsupported(format!("Prize 找不到 {svar}")))?;
            def.prize = Some(ability::compile_params(Params::parse(line)?, svars)?);
        }
        ("StickerSheet", Some(list)) => {
            def.sticker_sheet = compile_sticker_sheet(list, svars)?;
        }
        ("Augment", Some(spec_str)) => {
            // `K:Augment:1 B:+1/+1`：法术力费用 + 攻防修正，触发条件在 SVar:AugmentTrigger 或起动费在 SVar:AugmentActivated
            let (cost_s, pt_s) = spec_str.split_once(':').unwrap_or((spec_str, "+0/+0"));
            let cost = crate::card::Cost::parse(cost_s.trim())?;
            let (p_s, t_s) = pt_s.split_once('/').ok_or_else(|| Unsupported(format!("Augment PT {pt_s}")))?;
            let parse_mod = |s: &str| s.trim().trim_start_matches('+').parse::<i32>().map_err(|_| Unsupported(format!("Augment PT {pt_s}")));
            let power_mod = parse_mod(p_s)?;
            let toughness_mod = parse_mod(t_s)?;
            let trigger = match svars.get("AugmentTrigger") {
                None => None,
                Some(line) => {
                    let mut tmp = svars.clone();
                    tmp.insert("__AugDummy".into(), "DB$ BlankLine".into());
                    let with_exec = if line.contains("Execute$") { line.clone() } else { format!("{line} | Execute$ __AugDummy") };
                    Some(Box::new(TriggerDef::compile(&with_exec, &tmp)?))
                }
            };
            let activated_cost = match svars.get("AugmentActivated") {
                None => None,
                Some(c) => Some(crate::card::Cost::parse(c.trim())?),
            };
            def.augment = Some(Box::new(AugmentSpec { cost: cost.clone(), power_mod, toughness_mod, trigger, activated_cost }));
            activated.push(crate::card::Activated {
                cost,
                ability: Ability {
                    slots: vec![TargetSlot {
                        valid: ValidExpr::parse("Creature.Host+YouCtrl").expect("固定写法"),
                        zone: Zone::Battlefield,
                        min: 1,
                        max: 1,
                        count: None,
                    }],
                    nodes: vec![Node {
                        effect: Effect::Seat(Box::new(SeatEffect::CombineAugment {
                            host: Who::Slot(0),
                            augment: Some(Who::Defined(Defined::Itself)),
                            search_zones: vec![],
                        })),
                        condition: None,
                        optional: false,
                    }],
                    modes: None,
                },
                sorcery_speed: true,
                zone: Zone::Hand,
                once_per_turn: false,
            });
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// 「Partner with X」（702.124j）：进场时，目标牌手可以从牌库搜 X 放进手里，然后洗牌。
fn partner_with_trigger(other: &str) -> TriggerDef {
    let search = Effect::Search { from: Zone::Library, valid: named(other), count: Amount::Fixed(1), to: Zone::Hand, tapped: false, reveal: true };
    let ability = Ability {
        slots: vec![TargetSlot { valid: ValidExpr::parse("Player").expect("固定写法"), zone: Zone::Battlefield, min: 1, max: 1, count: None }],
        nodes: vec![Node { effect: as_players(Who::Slot(0), search), condition: None, optional: false }],
        modes: None,
    };
    TriggerDef {
        mode: TriggerMode::ChangesZone { origin: None, destination: Some(vec![Zone::Battlefield]), valid: Some(ValidExpr::self_only()) },
        zones: vec![Zone::Battlefield],
        ability,
        optional: false,
        ext: Default::default(),
    }
}


/// 驻站（702.184）：横置另一个你操控的未横置生物：放等于它力量的充电指示物。只能在法术时机。
fn station_ability() -> crate::card::Activated {
    let cost = crate::card::Cost::parse("tapXType<1/Creature.Other+YouCtrl/another untapped creature you control>").expect("固定写法");
    crate::card::Activated {
        cost,
        ability: Ability { slots: vec![], nodes: vec![Node { effect: Effect::Seat(Box::new(SeatEffect::Station)), condition: None, optional: false }], modes: None },
        sorcery_speed: true,
        zone: Zone::Battlefield,
        once_per_turn: false,
    }
}

/// `K:Dungeon:入口,房间,…`：每个房间是一条 SVar，`NextRoom$` 写通往哪些房间。
fn compile_rooms(list: &str, svars: &BTreeMap<String, String>) -> Result<Vec<Room>, Unsupported> {
    let names: Vec<&str> = list.split(',').map(str::trim).collect();
    let mut rooms = Vec::new();
    for n in &names {
        let line = svars.get(*n).ok_or_else(|| Unsupported(format!("找不到房间 {n}")))?;
        let mut p = Params::parse(line)?;
        let room = p.take("RoomName").unwrap_or_else(|| n.to_string());
        let next = match p.take("NextRoom") {
            None => vec![],
            Some(list) => list
                .split(',')
                .map(|x| names.iter().position(|m| *m == x.trim()).ok_or_else(|| Unsupported(format!("找不到房间 {x}"))))
                .collect::<Result<Vec<_>, _>>()?,
        };
        let ability = ability::compile_params(p, svars)?;
        if ability.modes.is_some() {
            return Err(Unsupported("地城房间有模式".into()));
        }
        rooms.push(Room { name: room, ability, next });
    }
    Ok(rooms)
}

/// `K:StickerSheet:STK1,STK2,...`：把贴纸页上的每张贴纸编译成 StickerSpec。
fn compile_sticker_sheet(list: &str, svars: &BTreeMap<String, String>) -> Result<Vec<StickerSpec>, Unsupported> {
    let mut out = Vec::new();
    for name in list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let line = svars.get(name).ok_or_else(|| Unsupported(format!("StickerSheet 找不到 {name}")))?;
        let mut p = Params::parse(line)?;
        let kind_s = p.take("Kind").ok_or_else(|| Unsupported(format!("贴纸 {name} 缺 Kind")))?;
        let kind = StickerKind::parse(&kind_s).ok_or_else(|| Unsupported(format!("贴纸 Kind {kind_s}")))?;
        let word = p.take("Word");
        let tickets = p.take("Tickets").and_then(|t| t.parse::<i32>().ok()).unwrap_or(0);
        let text = p.take("Text").unwrap_or_default();
        let pt = match (p.take("Power"), p.take("Toughness")) {
            (Some(pw), Some(th)) => Some((pw.parse::<i32>().map_err(|_| Unsupported(format!("贴纸 Power {pw}")))?, th.parse::<i32>().map_err(|_| Unsupported(format!("贴纸 Toughness {th}")))?)),
            _ => None,
        };
        let mut keywords = Vec::new();
        let mut activated = Vec::new();
        let mut mana_abilities = Vec::new();
        let mut triggers = Vec::new();
        let mut statics = Vec::new();
        if let Some(kws) = p.take("Keywords") {
            let mut kw_acc = crate::card::keyword::rare::KwAcc::default();
            for k in kws.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                if crate::card::keyword::rare::take(k, svars, &mut kw_acc)? {
                    continue;
                }
                keywords.push(crate::card::Keyword::parse(k)?);
            }
            keywords.extend(kw_acc.keywords);
            triggers.extend(kw_acc.triggers);
            activated.extend(kw_acc.activated);
        }
        if let Some(ab_list) = p.take("Ability") {
            for ab_name in ab_list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                let body = svars.get(ab_name).ok_or_else(|| Unsupported(format!("贴纸 Ability 找不到 {ab_name}")))?;
                match crate::card::activated::compile_ability_line(body, svars)? {
                    crate::card::activated::AbilityLine::Activated(a) => activated.push(a),
                    crate::card::activated::AbilityLine::Mana(m) => mana_abilities.push(m),
                }
            }
        }
        if let Some(tr_list) = p.take("Triggers") {
            for tr_name in tr_list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                let body = svars.get(tr_name).ok_or_else(|| Unsupported(format!("贴纸 Triggers 找不到 {tr_name}")))?;
                triggers.push(TriggerDef::compile(body, svars)?);
            }
        }
        if let Some(st_list) = p.take("Statics") {
            for st_name in st_list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                let body = svars.get(st_name).ok_or_else(|| Unsupported(format!("贴纸 Statics 找不到 {st_name}")))?;
                statics.extend(crate::card::StaticAbility::compile(body, svars)?);
            }
        }
        p.finish(&format!("贴纸 {name}"))?;
        out.push(StickerSpec { kind, word, tickets, text, pt, keywords, activated, mana_abilities, triggers, statics });
    }
    Ok(out)
}

/// `HandLifeModifier:+1/-3`（先锋化身）。
pub fn parse_vanguard(s: &str) -> Result<(i32, i32), Unsupported> {
    let bad = || Unsupported(format!("先锋化身修正 {s}"));
    let (h, l) = s.split_once('/').ok_or_else(bad)?;
    let n = |x: &str| x.trim().trim_start_matches('+').parse::<i32>().map_err(|_| bad());
    Ok((n(h)?, n(l)?))
}

// ---------------- 触发 ----------------

/// 这一块的触发模式。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum SeatTrigger {
    /// 魔戒诱惑你（ValidCard：选的持有者）
    RingTempted { bearer: Option<ValidExpr>, player: Option<ValidExpr> },
    /// 取得主动权
    TookInitiative { player: Option<ValidExpr> },
    /// 进入地城的房间
    RoomEntered { player: Option<ValidExpr> },
    /// 完成地城
    DungeonCompleted { player: Option<ValidExpr> },
    /// 比点；`won`：只算赢了（或输了）的
    Clashed { player: Option<ValidExpr>, won: Option<bool> },
    /// 大家投完票
    Voted,
    /// 「每当你攻击一位牌手」：每个被攻击的对象触发一次（有符合条件的进攻者、进攻牌手符合时）
    AttackedOneTarget { attackers: Option<ValidExpr>, target: Option<ValidExpr>, attacking: Option<ValidExpr>, amount: Option<(crate::card::filter::valid::Cmp, i32)> },
    /// 你启动了阴谋（ValidCard：启动的那个阴谋）
    SetInMotion { scheme: Option<ValidExpr> },
    /// 阴谋被放弃（ValidCard：放弃的那个阴谋）
    Abandoned { scheme: Option<ValidExpr> },
    /// 身份牌亮出（身份局，ValidCard：亮出的那张；出局翻开不算）
    Unveiled { card: Option<ValidExpr> },
    /// 每当混沌降临时（901.9a）
    ChaosEnsues,
    /// 你时空行走到某时空／遭遇某现象（ValidCard：翻开的那张）
    PlaneswalkedTo { plane: Option<ValidExpr> },
    /// 你时空行走离开某时空（ValidCard：离开的那张）
    PlaneswalkedFrom { plane: Option<ValidExpr> },
    /// 每当你掷时空骰（`face`：只算掷出这一面的）
    PlanarDice { face: Option<crate::seat::planechase::PlanarFace>, player: Option<ValidExpr> },
    /// 拜访游乐设施（K:Visit 与 T:Mode$ VisitAttraction）
    VisitAttraction { card: Option<ValidExpr>, player: Option<ValidExpr> },
    /// 打开了游乐设施（`Mode$ OpenAttraction`；每张各触发一次）
    OpenAttraction { card: Option<ValidExpr>, player: Option<ValidExpr> },
    /// 领取游乐设施奖品（T:Mode$ ClaimPrize）
    ClaimPrize { card: Option<ValidExpr> },
    /// 摇动奇械（T:Mode$ CrankContraption）
    CrankContraption { card: Option<ValidExpr> },
    /// 贴上贴纸（T:Mode$ StickerPlaced）
    StickerPlaced { player: Option<ValidExpr>, card: Option<ValidExpr>, kinds: Vec<StickerKind> },
    /// 拼装到宿主上（T:Mode$ Augmented，Surgeon General Commander）
    Augmented { player: Option<ValidExpr>, card: Option<ValidExpr> },
}

pub fn trigger_mode(name: &str, p: &mut Params) -> Result<Option<TriggerMode>, Unsupported> {
    let valid = |p: &mut Params, key: &str| p.take(key).map(|v| ValidExpr::parse(&v)).transpose();
    Ok(Some(TriggerMode::Seat(match name {
        "RingTemptsYou" => SeatTrigger::RingTempted { bearer: valid(p, "ValidCard")?, player: valid(p, "ValidPlayer")? },
        "TakesInitiative" => SeatTrigger::TookInitiative { player: valid(p, "ValidPlayer")? },
        "RoomEntered" => {
            if p.peek("ValidRoom").is_some() {
                return Err(Unsupported("指定房间的触发".into()));
            }
            SeatTrigger::RoomEntered { player: valid(p, "ValidPlayer")? }
        }
        "Clashed" => {
            let won = match p.take("Won").as_deref() {
                None => None,
                Some("True") => Some(true),
                Some("False") => Some(false),
                Some(w) => return Err(Unsupported(format!("Clashed 的 Won {w}"))),
            };
            SeatTrigger::Clashed { player: valid(p, "ValidPlayer")?, won }
        }
        "AttackersDeclaredOneTarget" => {
            let amount = match p.take("ValidAttackersAmount") {
                Some(c) => Some(crate::card::filter::valid::Cmp::parse_with_number(&c).ok_or_else(|| Unsupported(format!("ValidAttackersAmount {c}")))?),
                None => None,
            };
            SeatTrigger::AttackedOneTarget { attackers: valid(p, "ValidAttackers")?, target: valid(p, "AttackedTarget")?, attacking: valid(p, "AttackingPlayer")?, amount }
        }
        "Vote" => {
            // 「与你投得一样／不一样的对手」在结算时按上一次投票算（SeatDefined::OpponentsVoted）
            if let Some(l) = p.take("List") {
                if !l.split(',').all(|x| matches!(x.trim(), "OppVotedSame" | "OppVotedDiff")) {
                    return Err(Unsupported(format!("投票触发的 List {l}")));
                }
            }
            SeatTrigger::Voted
        }
        "SetInMotion" => {
            // 「每当你启动一个非持续阴谋」写成 `ValidCard$ !Ongoing`
            if p.peek("ValidCard") == Some("!Ongoing") {
                p.take("ValidCard");
                p.map_insert("ValidCard", "Card.nonOngoing");
            }
            SeatTrigger::SetInMotion { scheme: valid(p, "ValidCard")? }
        }
        "Abandoned" => SeatTrigger::Abandoned { scheme: valid(p, "ValidCard")? },
        "Unveiled" => SeatTrigger::Unveiled { card: valid(p, "ValidCard")? },
        "ChaosEnsues" => SeatTrigger::ChaosEnsues,
        "PlaneswalkedTo" => SeatTrigger::PlaneswalkedTo { plane: valid(p, "ValidCard")? },
        "PlaneswalkedFrom" => SeatTrigger::PlaneswalkedFrom { plane: valid(p, "ValidCard")? },
        "PlanarDice" => {
            use crate::seat::planechase::PlanarFace;
            let face = match p.take("Result").as_deref() {
                None => None,
                Some("Chaos") => Some(PlanarFace::Chaos),
                Some("Planeswalk") => Some(PlanarFace::Planeswalk),
                Some("Blank") => Some(PlanarFace::Blank),
                Some(r) => return Err(Unsupported(format!("PlanarDice 的 Result {r}"))),
            };
            SeatTrigger::PlanarDice { face, player: valid(p, "ValidPlayer")? }
        }
        "DungeonCompleted" => {
            p.take("ValidCard");
            SeatTrigger::DungeonCompleted { player: valid(p, "ValidPlayer")? }
        }
        "OpenAttraction" => SeatTrigger::OpenAttraction { card: valid(p, "ValidCard")?, player: valid(p, "ValidPlayer")? },
        "VisitAttraction" => SeatTrigger::VisitAttraction { card: valid(p, "ValidCard")?, player: valid(p, "ValidPlayer")? },
        "ClaimPrize" => SeatTrigger::ClaimPrize { card: valid(p, "ValidCard")? },
        "CrankContraption" => SeatTrigger::CrankContraption { card: valid(p, "ValidCard")? },
        "StickerPlaced" => {
            let kinds = match p.take("StickerKind") {
                None => vec![],
                Some(s) => s
                    .split(',')
                    .map(|k| StickerKind::parse(k).ok_or_else(|| Unsupported(format!("StickerKind {k}"))))
                    .collect::<Result<Vec<_>, _>>()?,
            };
            SeatTrigger::StickerPlaced { player: valid(p, "ValidPlayer")?, card: valid(p, "ValidCard")?, kinds }
        }
        "Augmented" => SeatTrigger::Augmented { player: valid(p, "ValidPlayer")?, card: valid(p, "ValidCard")? },
        _ => return Ok(None),
    })))
}

// ---------------- 计数与条件 ----------------

/// 这一块的数。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum SeatCount {
    /// 你完成过几个地城
    DungeonsCompleted,
    /// 你完成过几个不同名字的地城
    DungeonsCompletedNames,
    /// 你从命令区施放过指挥官的总次数
    CommanderCastsTotal,
    /// 你的指挥官颜色标识里有几种颜色（903.4）
    IdentityColors,
    /// 这个指挥官从命令区施放过几次
    CommanderCastsThis,
    YourSpeed,
    /// 你有主动权就是 1
    Initiative,
    /// 所有牌手里最高的速度
    HighestSpeed,
    /// 上一次投票里与你投了同一项（true）／投了你没投的一项的对手人数
    OpponentsVoted(bool),
    /// 你是君主就是 1
    Monarch,
    /// 你是先手取前一个，否则取后一个（`Count$StartingPlayer.1.0`）
    StartingPlayer(i32, i32),
    /// 条件成立取前一个，否则取后一个（`Count$Monarch.1.0`）
    Cond(SeatCond, i32, i32),
    /// 符合条件的牌手人数
    PlayersWith(ValidExpr),
    /// 你这回合时空行走到（这个名字的）时空几次
    PlaneswalkedTo(Option<String>),
    /// 你操控的永久物这回合探索过几次
    ExploredThisTurn,
    /// 你这回合拜访过几次游乐设施
    AttractionsVisitedThisTurn,
    /// 来源牌上符合条件的贴纸数（`Count$CardStickers.*`）
    CardStickers(CardStickerQuery),
}

pub fn count_expr(kind: &str, rest: &str) -> Option<SeatCount> {
    // `PlayerCountOpponents$HasPropertyLostLifeThisTurn`：符合某个牌手属性的人数
    if let (Some(set), Some(prop)) = (kind.strip_prefix("PlayerCount"), rest.strip_prefix("HasProperty")) {
        let who = match set {
            "Players" | "" => "Player",
            "Opponents" | "RegisteredOpponents" => "Opponent",
            "PropertyYou" => "You",
            _ => return None,
        };
        let v = ValidExpr::parse(&format!("{who}.{prop}")).ok()?;
        return v.is_players_only().then_some(SeatCount::PlayersWith(v));
    }
    Some(match (kind, rest) {
        ("DungeonsCompleted", "Amount") => SeatCount::DungeonsCompleted,
        ("DungeonsCompleted", "DifferentCardNames") => SeatCount::DungeonsCompletedNames,
        ("Count", "TotalCommanderCastFromCommandZone") => SeatCount::CommanderCastsTotal,
        ("Count", "ColorsColorIdentity") => SeatCount::IdentityColors,
        ("Count", "CommanderCastFromCommandZone") => SeatCount::CommanderCastsThis,
        ("Count", "YourSpeed") => SeatCount::YourSpeed,
        ("Count", "Initiative") => SeatCount::Initiative,
        ("Count", "HighestSpeed") => SeatCount::HighestSpeed,
        ("TriggeredPlayersOpponentVotedSame", "Amount") => SeatCount::OpponentsVoted(true),
        ("TriggeredPlayersOpponentVotedDiff", "Amount") => SeatCount::OpponentsVoted(false),
        ("Count", "Monarch") => SeatCount::Monarch,
        ("PlayerCountPropertyYou", "ExploredThisTurn") => SeatCount::ExploredThisTurn,
        ("PlayerCountPropertyYou", "AttractionsVisitedThisTurn") => SeatCount::AttractionsVisitedThisTurn,
        ("Count", r) if r.starts_with("CardStickers") => {
            let q = match r.strip_prefix("CardStickers.").unwrap_or("") {
                "" => CardStickerQuery::All,
                "Name" => CardStickerQuery::Kind(StickerKind::Name),
                "Art" => CardStickerQuery::Kind(StickerKind::Art),
                "Ability" => CardStickerQuery::Kind(StickerKind::Ability),
                "PT" => CardStickerQuery::Kind(StickerKind::PT),
                "NameStartsWith.ChosenType" => CardStickerQuery::NameStartsWithChosenType,
                s if s.starts_with("NameMinLetters.") => CardStickerQuery::NameMinLetters(s["NameMinLetters.".len()..].parse().ok()?),
                s if s.starts_with("NameMaxLetters.") => CardStickerQuery::NameMaxLetters(s["NameMaxLetters.".len()..].parse().ok()?),
                s if s.starts_with("NameLetter.") => CardStickerQuery::NameLetter(s["NameLetter.".len()..].chars().next()?.to_ascii_lowercase()),
                _ => return None,
            };
            SeatCount::CardStickers(q)
        }
        ("PlayerCountPropertyYou", r) if r.starts_with("PlaneswalkedToThisTurn") => SeatCount::PlaneswalkedTo(Some(r["PlaneswalkedToThisTurn".len()..].trim().to_string()).filter(|n| !n.is_empty())),
        ("Count", r) => {
            let (head, nums) = r.split_once('.')?;
            let (a, b) = two_numbers(nums)?;
            match head {
                "StartingPlayer" => SeatCount::StartingPlayer(a, b),
                "Monarch" => SeatCount::Cond(SeatCond::Monarch, a, b),
                "Initiative" => SeatCount::Cond(SeatCond::Initiative, a, b),
                "MaxSpeed" => SeatCount::Cond(SeatCond::MaxSpeed, a, b),
                _ => return None,
            }
        }
        _ => return None,
    })
}

/// 这一块的条件。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum SeatCond {
    /// 你的速度是 4（极速）
    MaxSpeed,
    /// 你有主动权
    Initiative,
    /// 你是君主
    Monarch,
    /// 有牌手符合条件（`CheckDefinedPlayer$ You.isMonarch`）
    AnyPlayer(ValidExpr),
    /// 触发它的进攻生物所攻击的对象符合条件（`Attacked$`）
    AttackedIs(ValidExpr),
    /// 有进攻生物攻击符合条件的对象（`AttackedTarget$`）
    AnyAttacked(ValidExpr),
    /// 没有对手的生命比被攻击的牌手多
    NoOpponentHasMoreLifeThanAttacked,
}

/// 触发行上这一块的附加条件：`CheckDefinedPlayer$`、`Attacked$`、`AttackedTarget$`。
pub fn trigger_condition(p: &mut Params, mode: &str) -> Result<Option<crate::card::ability::Condition>, Unsupported> {
    let mut out = Vec::new();
    if let Some(v) = p.take("CheckDefinedPlayer") {
        out.push(SeatCond::AnyPlayer(ValidExpr::parse(&v)?));
    }
    if matches!(mode, "Attacks") {
        if let Some(v) = p.take("Attacked") {
            out.push(SeatCond::AttackedIs(ValidExpr::parse(&v)?));
        }
    }
    if matches!(mode, "AttackersDeclared") {
        if let Some(v) = p.take("AttackedTarget") {
            out.push(SeatCond::AnyAttacked(ValidExpr::parse(&v)?));
        }
    }
    Ok(match out.len() {
        0 => None,
        1 => Some(crate::card::ability::Condition::Seat(out.remove(0))),
        _ => Some(crate::card::ability::Condition::All(out.into_iter().map(crate::card::ability::Condition::Seat).collect())),
    })
}

fn two_numbers(s: &str) -> Option<(i32, i32)> {
    let (a, b) = s.split_once('.')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

pub fn named_condition(c: &str) -> Option<SeatCond> {
    Some(match c {
        "MaxSpeed" => SeatCond::MaxSpeed,
        "Initiative" => SeatCond::Initiative,
        "Monarch" => SeatCond::Monarch,
        "NoOpponentHasMoreLifeThanAttacked" => SeatCond::NoOpponentHasMoreLifeThanAttacked,
        _ => return None,
    })
}
