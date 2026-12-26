//! 选择与流程一族的第三轮补充：之前还不认识的效果（阻挡要求、拘留、辐射、跳过回合、坚忍……）。
//!
//! 能改写成已有积木的（反派抉择＝由对手选的 GenericChoice、拘留＝带静态能力的效果对象、辐射＝牌手指示物）
//! 就直接编成已有的效果；真正的新语义挂在 [`FlowEffect::X`] 底下，执行在 `crate::effects::flow_rare`。

use std::collections::BTreeMap;

use serde::Serialize;

use crate::card::ability::{parse_defined, Ability, Amount, Defined, Effect, Node, Who};
use crate::card::duration::Duration;
use crate::card::effects::flow::{EffectSpec, FlowEffect};
use crate::card::script::Params;
use crate::card::statics::StaticAbility;
use crate::card::{CounterKind, Unsupported};
use crate::ids::PlayerId;
use crate::state::{Target, Zone};

fn bad(s: impl Into<String>) -> Unsupported {
    Unsupported(s.into())
}

/// 坚忍 n 的衍生物：n/n 白色精怪
pub const ENDURE_SPIRIT: &str = "w_x_x_spirit";
/// 征召的衍生物：1/1 白色人类士兵
pub const RECRUIT_SOLDIER: &str = "w_1_1_human_soldier";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Flow3 {
    /// 几位牌手各选一个数再按结果分支（card/effects/numbers.rs）
    Numbers(Box<crate::card::effects::numbers::NumberSpec>),
    /// 立刻重生（701.15，「改为重生它」）
    RegenerateNow { who: Who },
    /// 看一看（LookAt）：只让你知道这些牌（不展示给别人）
    LookAt { who: Who },
    /// 重生护盾；用上时（它这样重生时）做 `then`
    RegenerateThen { who: Who, then: Vec<Node> },
    /// 对每位牌手：到他的下一个回合开始时，记住他再做 `body`（NextTurnForEachPlayer$）
    AtNextTurnEach { over: crate::card::effects::flow::RepeatOver, body: Vec<Node> },
    /// 重新分配生命总数：选任意几位符合的牌手，把他们原来的生命总数一人一个重新分给他们
    Redistribute { valid: crate::card::ValidExpr },
    /// `blockers` 这次战斗能挡 `attackers` 就得挡（没写进攻者就是来源）
    MustBlock { blockers: Who, attackers: Option<Who> },
    /// 跳过接下来的 n 个回合
    SkipTurns { who: Who, amount: Amount },
    /// 坚忍 n（701.63）：放 n 个 +1/+1 指示物，或产生一个 n/n 精怪
    Endure { who: Who, amount: Amount },
    /// 交换生命总数（两位牌手）
    /// `remember`：换完记下一个数（RememberedNumber），1＝两人生命之差（前者减后者），2＝前者失去的生命
    ExchangeLife { a: Who, b: Who, remember: u8 },
    /// 卸下装备／灵气
    Unattach { who: Who },
    /// 由一位对手从几项里选一项；`slots`：各项自己的目标位（下标区间 [起, 止)），有目标位时在施放时就选
    /// （放上堆叠后先问对手选哪项、再由施放者为那一项选目标，见 effects/params.rs 的 fxp_defer_targets）
    OpponentChooses { choices: Vec<Vec<Node>>, slots: Vec<(usize, usize)> },
    /// 为每位牌手各掷一次硬币：赢过的（记住赢时对应的牌手）做一次 `win`、输过的做一次 `lose`，次数存进 Wins／Losses
    FlipEach { flipper: Who, each: Who, win: Vec<Node>, lose: Vec<Node> },
    /// 把来源记住的换成这些（掷硬币分组执行时用，执行完换回来）
    SetRemembered(Vec<crate::state::Target>),
    /// 记下来源选的是哪一项（GenericChoice 的 SetChosenMode）
    SetChosenMode(String),
    /// 来源的操控者选一个扇区，记在来源上（太空雕塑家，keywords/sectors.rs）
    ChooseSector,
    /// 由 `chooser` 排好这些对象的先后，再逐个对它做一轮 `body`
    OrderedRepeat { chooser: PlayerId, rest: Vec<Target>, body: Vec<Node>, imprint: bool },
    /// 在某个时间点（战斗结束、下一个维持、你的结束步骤）处理前一个效果碰过的对象
    AtPhase { action: crate::card::effects::variants::EotAction, what: crate::card::effects::misc::EotWhat, own_mark: bool, when: EotWhen },
    /// 触发它的那个永久物刚产的那种法术力，给 `who` 加一点（法术力反射一类的触发式法术力异能）
    ReflectProduced { who: Who },
    /// 学习（701.48）：从备牌区拿一张课程牌，或弃一张抓一张
    Learn { who: Who },
    /// 改写文字（612，第 3 层）：把一种颜色词／地类别词／生物类别词换成另一种；`from`/`to` 为空是结算时选
    ChangeText { who: Who, kind: WordKind, from: Option<String>, to: Option<String>, forbidden: Vec<String>, permanent: bool },
    /// 交换两个永久物的规则文字框（第 3 层）。没写持续时间的一直有效（集换卡牌死侍：一方离场另一方也不复原）；
    /// `while_source`：「只要这个结界还在战场上」（AsLongAsInPlay），来源离场就结束
    ExchangeText { who: Who, while_source: bool },
    /// 得到堆叠上咒语的控制权（`to` 为空是你）；`exchange`：同时把来源给那个咒语原来的操控者，都换成了就记住两者
    ControlSpell { who: Who, to: Option<Who>, exchange: bool },
    /// 子游戏（715）：以各自的牌库当套牌另打一局；结束后记住赢家（`remember_winners`）或没赢的牌手
    Subgame { life: Amount, remember_winners: bool },
    /// 重开对局（727）：留下被来源放逐的非灵气永久物牌，重开后在你的操控下进战场
    RestartGame,
    /// 竞价付生命：按回合顺序加价，没人再加就结束；出价最高的记住、出价记成选定的数，再做 `then`
    BidLife { start: BidStart, only: Option<Who>, then: Vec<Node> },
    /// 重选进攻对象（或让不在进攻的生物进入进攻）；`to` 为空是由操控者在能攻击的对象里选
    ChangeCombatants { who: Who, to: Option<Who>, optional: bool },
    /// 随机选出的那一项自己的目标：结算到这里才选（Urza, Academy Headmaster），加在这条异能的目标后面
    OwnTargets(Vec<crate::card::ability::TargetSlot>),
    /// 两个进攻者互换阻挡者（`attackers`）或两个阻挡者互换所挡的进攻者；换不了的移出战斗（`remove`）
    SwitchBlock { who: Who, attackers: bool, remove: bool },
    /// 让这些生物阻挡那些进攻生物
    Block { blockers: Who, attackers: Who },
    /// 把这个类别记成来源「选过的类别」
    SetChosenType(String),
    /// 按类别逐轮做完后把「选过的类别」放回循环前的样子（循环变量不该留在牌上）
    RestoreChosenTypes(Vec<String>),
    /// 把这个数记成来源「选定的数」
    SetChosenNumber(i32),
    /// 记住这些牌手
    RememberPlayers(Vec<PlayerId>),
    /// 反转回合顺序
    ReverseTurnOrder,
    /// 这些牌的拥有者改成那位牌手
    GainOwnership { who: Who, player: Who },
    /// 那位牌手起动他每块地的一条法术力异能
    ActivateLandMana { who: Who },
    /// 把来源「抛到桌上」：落在哪些永久物上记住（已知简化：随机落在对手的零到两个永久物上）
    FlipOnto,
    /// 每位牌手把他操控的这些永久物分成 n 堆，随机选一堆记住，然后做 `then`
    Piles { valid: crate::card::ValidExpr, piles: usize, then: Vec<Node> },
    /// 劫掠（Heist）目标对手的牌库 n 次：随机看三张非地牌，面朝下放逐其中一张，你之后可以施放它
    Heist { who: Who, times: Amount, statics: Vec<StaticAbility> },
    /// 加这些对象颜色中的一种法术力，共 n 点（每点各选）
    ReflectIs { who: Who, amount: Amount },
    /// 把这些牌从对局中彻底移除（不去任何区）；`named`：所有叫选定牌名的牌（连同备牌区）
    RemoveFromGame { who: Option<Who>, named: bool },
    /// 结束战斗阶段：移出所有进攻和阻挡的生物、放逐堆叠上所有东西，进入战斗结束步骤
    EndCombatPhase,
    /// 交换两个生物的力量（直到回合结束；`base`：交换的是基础力量，永久）
    /// `until`：到回合结束（默认）或到战斗结束（沉静大师）
    /// `base`：交换的是基础力量（印刷的，`BasePower$`，炼金 High Fae Prankster 永久交换）
    ExchangePower { a: Who, b: Who, until: crate::card::duration::Duration, base: bool },
    /// 两位目标牌手各选同样多的生物，交换它们的操控权
    ExchangeControlMany { who: Who },
    /// 改堆叠上那个咒语的 X：定值，或加倍
    ChangeX { who: Who, to: Option<Amount> },
    /// 变成白天（true）或夜晚
    SetDay(bool),
    /// 夜晚变白天，否则变夜晚
    SwitchDay,
    /// 结束这个回合（723）
    EndTurn,
    /// 时间旅行（701.54）：你拥有的暂离的牌、你操控的有时间指示物的永久物，各可以加或减一个时间指示物
    TimeTravel { times: Amount },
    /// 征召：抓一张再弃一张，弃的是非地牌就产生 1/1 人类士兵
    Recruit { who: Who },
    /// 枯萎 n：那位牌手选一个他操控的生物，放 n 个 -1/-1 指示物
    Blight { who: Who, amount: Amount },
    /// 选一种（已有的）指示物，加或减 n 个；`each`：每种已有的都来一次
    /// `remove_if`：不问人，条件成立就减、否则加（`RemoveConditionSVar$`）；`chooser`：由这位牌手选（`DefinedPlayer$`）；
    /// `remember_removed`：减了就把那个对象记住（`RememberRemovedCards$`）
    AddOrRemoveCounter { who: Who, kind: Option<CounterKind>, amount: Amount, each: bool, remove_if: Option<Box<(Amount, crate::card::filter::valid::Cmp, Amount)>>, chooser: Option<Who>, remember_removed: bool },
    /// 移除伤害
    HealDamage { who: Who },
    /// 清空那些牌手的法术力池；`to_you`：清掉的加进你的池
    /// `remember`：失去的点数记成 RememberedNumber（`RememberDrainedMana$`）
    DrainMana { who: Who, to_you: bool, remember: bool },
    /// 这盘游戏是平局
    GameDrawn,
    /// 把坟场按随机顺序重排；`by_player`：由那位牌手自己排
    ShuffleGraveyard { who: Who, by_player: bool },
    /// 气之驭（701.65）：放逐，其拥有者之后可以支付 {2} 从放逐区施放它
    Airbend { who: Who, statics: Vec<StaticAbility> },
    /// 看牌库顶几张，每种条件各可以挑一张（DigMultiple）
    DigMultiple(Box<DigMultipleSpec>),
    /// 选奇数或偶数（记在来源上，`cmcChosenEvenOdd` 看它）
    ChooseEvenOdd { who: Who },
    /// 选左或右（记在来源上）
    ChooseDirection,
    /// 一批永久物各换操控者
    ControlVariant { valid: crate::card::ValidExpr, how: ControlHow },
    /// 成为被阻挡
    BecomesBlocked { who: Who },
    /// 打开一个房间的一扇锁着的门；`rooms` 为空是从 `choices` 里选
    /// `toggle`：选一扇门，锁着的开、开着的锁上（`Mode$ LockOrUnlock`）
    UnlockDoor { rooms: Option<Who>, choices: Option<crate::card::ValidExpr>, toggle: bool },
    /// 为每位牌手选一组（朋友或敌人……），然后每组各做一次那一组的事（组员记为「记住的牌手」）
    AssignGroup { players: Who, choices: Vec<Vec<Node>> },
    /// 平衡：每位牌手把这类永久物（或手牌）弃／牺牲到和最少的那位一样多
    Balance { valid: Option<crate::card::ValidExpr> },
    /// 生命总数与来源的力量（`toughness`：防御力）交换
    ExchangeLifeWithPt { who: Who, toughness: bool },
    /// 横置或重置所有这些（`player`：只看这位牌手操控的）
    TapOrUntapAll { player: Option<Who>, valid: crate::card::ValidExpr },
    /// 掷骰并记下选的结果、奇偶个数、不同结果个数、有没有对子
    Dice { roller: Who, sides: i32, amount: Amount, modifier: Option<Amount>, more: DiceMore },
    /// 先忘掉记住的，再做里面这个（ForgetOtherRemembered）
    ForgetThen(Box<FlowEffect>),
    /// 做完里面这个，把烙印的从记住的里去掉（ImprintChosen 又 ForgetChosen）
    ForgetImprintedAfter(Box<FlowEffect>),
    /// 每位选的人从每种类别里各选一个（没有就跳过）；`labels` 与 `types` 一一对应（脚本原写法，界面当组名）。
    /// `chosen_types` 非空＝按「选过的类别」分组（RepeatTypesFrom$ 套 ChooseCard，见 effects/control.rs）
    ChooseEach { spec: Box<crate::card::effects::flow::ChooseCardSpec>, types: Vec<crate::card::ValidExpr>, labels: Vec<String>, chosen_types: Vec<String> },
}

/// 掷骰的附加记录（结果写进来源的 stored，数值里按名字读）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DiceMore {
    /// 从掷出的结果里选一个存成这个名字，其余的存成 `other`
    pub chosen: Option<String>,
    pub other: Option<String>,
    /// 存 EvenResults／OddResults
    pub even_odd: bool,
    /// 存 DifferentResults
    pub different: bool,
    /// 有两个一样的就存 Doubles＝1
    pub doubles: bool,
    /// 存 MaxRolls（掷出最大点数的个数）
    pub max_rolls: bool,
    /// 把掷出的结果存在来源上（`StoreResults$`）
    pub store_results: bool,
    /// 不掷新的：重掷来源上存着的结果里任意几个（`RerollResults$`）
    pub reroll: bool,
}

pub fn take_dice_more(p: &mut Params) -> Result<DiceMore, Unsupported> {
    // 进场时掷（ETB$）与起动时机（InstantSpeed$）只是标记
    p.take("ETB");
    p.take("InstantSpeed");
    Ok(DiceMore {
        chosen: p.take("ChosenSVar"),
        other: p.take("OtherSVar"),
        even_odd: p.flag("EvenOddResults"),
        different: p.flag("DifferentResults"),
        doubles: p.flag("NoteDoubles"),
        max_rolls: p.flag("MaxRollsResults"),
        store_results: p.flag("StoreResults"),
        reroll: p.flag("RerollResults"),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum ControlHow {
    /// 回到拥有者操控下
    Owner,
    /// 每个随机给一位牌手
    Random,
    /// 给来源选的方向上的下一位牌手（原操控者的下一位）
    NextInDirection,
    /// 每位牌手得到他右手边那位操控的一个，由你替每位牌手选
    YouChooseFromRight,
    /// 从你开始按选的方向，每位牌手选一个方向上下一位操控的，自己得到它
    EachChoosesFromNext,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DigMultipleSpec {
    pub who: Who,
    pub dig: Amount,
    pub valids: Vec<crate::card::ValidExpr>,
    pub to: Zone,
    pub rest_to: Zone,
    /// 其余放进牌库时放底
    pub rest_bottom: bool,
    pub rest_random: bool,
    /// 挑中的先不动，只记住（ChangeLater$）；`imprint_rest`：其余的记成烙印（ImprintRest$）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub later: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub imprint_rest: bool,
    /// 挑中的里再选这么多张放去另一个区（ChooseAmount$／ChosenZone$）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chosen_zone: Option<(Amount, Zone)>,
}

impl Flow3 {
    pub fn needs_decisions(&self) -> bool {
        matches!(
            self,
            Flow3::Endure { .. } | Flow3::OpponentChooses { .. } | Flow3::OrderedRepeat { .. } | Flow3::Learn { .. } | Flow3::ChangeText { .. } | Flow3::TimeTravel { .. } | Flow3::Recruit { .. } | Flow3::Blight { .. } | Flow3::AddOrRemoveCounter { .. }
                | Flow3::DigMultiple(_)
                | Flow3::ChooseEvenOdd { .. }
                | Flow3::ChooseDirection
                | Flow3::UnlockDoor { .. }
                | Flow3::AssignGroup { .. }
                | Flow3::BidLife { .. }
                | Flow3::ChangeCombatants { .. }
                | Flow3::OwnTargets(_)
                | Flow3::ActivateLandMana { .. }
                | Flow3::Piles { .. }
                | Flow3::Heist { .. }
                | Flow3::ReflectIs { .. }
                | Flow3::ExchangeControlMany { .. }
                | Flow3::Balance { .. }
                | Flow3::TapOrUntapAll { .. }
                | Flow3::ChooseSector
                | Flow3::Dice { .. }
                | Flow3::ChooseEach { .. }
                | Flow3::Numbers(_)
                | Flow3::Redistribute { .. }
                | Flow3::ControlVariant { how: ControlHow::YouChooseFromRight | ControlHow::EachChoosesFromNext, .. }
        ) || matches!(self, Flow3::ForgetThen(f) | Flow3::ForgetImprintedAfter(f) if f.needs_decisions())
            || matches!(self, Flow3::ShuffleGraveyard { by_player: true, .. })
    }

    pub fn shift(&mut self, offset: usize) {
        let fix = |w: &mut Who| {
            if let Who::Slot(i) = w {
                *i += offset;
            }
        };
        match self {
            Flow3::MustBlock { blockers, attackers } => {
                fix(blockers);
                if let Some(a) = attackers.as_mut() {
                    fix(a)
                }
            }
            Flow3::SkipTurns { who, .. } | Flow3::Endure { who, .. } | Flow3::Unattach { who } | Flow3::ReflectProduced { who } | Flow3::Learn { who } => fix(who),
            Flow3::ChangeText { who, .. } | Flow3::ExchangeText { who, .. } => fix(who),
            Flow3::ControlSpell { who, to, .. } => {
                fix(who);
                if let Some(w) = to.as_mut() {
                    fix(w)
                }
            }
            Flow3::Recruit { who } | Flow3::Blight { who, .. } | Flow3::AddOrRemoveCounter { who, .. } | Flow3::HealDamage { who } | Flow3::DrainMana { who, .. } | Flow3::ShuffleGraveyard { who, .. } => fix(who),
            Flow3::SetDay(_) | Flow3::SwitchDay | Flow3::EndTurn | Flow3::TimeTravel { .. } | Flow3::GameDrawn => {}
            Flow3::Subgame { .. } | Flow3::RestartGame | Flow3::Redistribute { .. } | Flow3::SetChosenType(_) | Flow3::RestoreChosenTypes(_) | Flow3::SetChosenNumber(_) | Flow3::RememberPlayers(_) | Flow3::ReverseTurnOrder | Flow3::FlipOnto => {}
            Flow3::GainOwnership { who, player } => {
                fix(who);
                fix(player);
            }
            Flow3::ActivateLandMana { who } | Flow3::Heist { who, .. } | Flow3::ReflectIs { who, .. } => fix(who),
            Flow3::RemoveFromGame { who, .. } => {
                if let Some(w) = who.as_mut() {
                    fix(w)
                }
            }
            Flow3::EndCombatPhase => {}
            Flow3::ExchangePower { a, b, .. } => {
                fix(a);
                fix(b);
            }
            Flow3::ExchangeControlMany { who } | Flow3::ChangeX { who, .. } => fix(who),
            Flow3::Piles { then, .. } => then.iter_mut().for_each(|n| *n = n.shifted(offset)),
            Flow3::BidLife { only, then, .. } => {
                if let Some(w) = only.as_mut() {
                    fix(w)
                }
                then.iter_mut().for_each(|n| *n = n.shifted(offset));
            }
            Flow3::ChangeCombatants { who, to, .. } => {
                fix(who);
                if let Some(w) = to.as_mut() {
                    fix(w)
                }
            }
            Flow3::OwnTargets(_) => {}
            Flow3::SwitchBlock { who, .. } => fix(who),
            Flow3::Block { blockers, attackers } => {
                fix(blockers);
                fix(attackers);
            }
            Flow3::Airbend { who, .. } | Flow3::ChooseEvenOdd { who } | Flow3::BecomesBlocked { who } => fix(who),
            Flow3::DigMultiple(d) => fix(&mut d.who),
            Flow3::UnlockDoor { rooms, .. } => {
                if let Some(w) = rooms.as_mut() {
                    fix(w)
                }
            }
            Flow3::ChooseDirection | Flow3::ControlVariant { .. } | Flow3::Balance { .. } => {}
            Flow3::Numbers(s) => s.shift(offset),
            Flow3::RegenerateNow { who } => fix(who),
            Flow3::LookAt { who } => fix(who),
            Flow3::AtNextTurnEach { over, body } => {
                if let crate::card::effects::flow::RepeatOver::Defined(w) = over {
                    fix(w);
                }
                body.iter_mut().for_each(|n| *n = n.shifted(offset));
            }
            Flow3::RegenerateThen { who, then } => {
                fix(who);
                then.iter_mut().for_each(|n| *n = n.shifted(offset));
            }
            Flow3::AssignGroup { players, choices } => {
                fix(players);
                choices.iter_mut().for_each(|ns| ns.iter_mut().for_each(|n| *n = n.shifted(offset)));
            }
            Flow3::ExchangeLifeWithPt { who, .. } => fix(who),
            Flow3::Dice { roller, .. } => fix(roller),
            Flow3::ForgetThen(f) | Flow3::ForgetImprintedAfter(f) => f.shift(offset),
            Flow3::ChooseEach { spec, .. } => {
                fix(&mut spec.chooser);
                if let Some(w) = spec.defined.as_mut() {
                    fix(w)
                }
            }
            Flow3::TapOrUntapAll { player, .. } => {
                if let Some(w) = player.as_mut() {
                    fix(w)
                }
            }
            Flow3::ExchangeLife { a, b, .. } => {
                fix(a);
                fix(b);
            }
            Flow3::OpponentChooses { choices, slots } => {
                choices.iter_mut().for_each(|ns| ns.iter_mut().for_each(|n| *n = n.shifted(offset)));
                slots.iter_mut().for_each(|(a, b)| {
                    *a += offset;
                    *b += offset;
                });
            }
            Flow3::FlipEach { flipper, each, win, lose } => {
                fix(flipper);
                fix(each);
                win.iter_mut().chain(lose.iter_mut()).for_each(|n| *n = n.shifted(offset));
            }
            Flow3::SetRemembered(_) => {}
            Flow3::SetChosenMode(_) | Flow3::ChooseSector => {}
            Flow3::OrderedRepeat { body, .. } => body.iter_mut().for_each(|n| *n = n.shifted(offset)),
            Flow3::AtPhase { what, .. } => {
                if let crate::card::effects::misc::EotWhat::Objects(w) = what {
                    fix(w)
                }
            }
        }
    }

    pub fn nested_nodes(&self) -> Vec<&Vec<Node>> {
        match self {
            Flow3::OpponentChooses { choices, .. } => choices.iter().collect(),
            Flow3::OrderedRepeat { body, .. } => vec![body],
            Flow3::Numbers(s) => s.branches(),
            Flow3::RegenerateThen { then, .. } => vec![then],
            Flow3::AtNextTurnEach { body, .. } => vec![body],
            Flow3::BidLife { then, .. } | Flow3::Piles { then, .. } => vec![then],
            Flow3::AssignGroup { choices, .. } => choices.iter().collect(),
            Flow3::FlipEach { win, lose, .. } => vec![win, lose],
            _ => vec![],
        }
    }

    pub fn token_scripts(&self) -> Vec<String> {
        match self {
            Flow3::Endure { .. } => vec![ENDURE_SPIRIT.into()],
            Flow3::Recruit { .. } => vec![RECRUIT_SOLDIER.into()],
            _ => vec![],
        }
    }
}

/// 这一轮补的效果名。
pub fn handles(api: &str) -> bool {
    matches!(
        api,
        "MustBlock"
            | "Detain"
            | "Radiation"
            | "SkipTurn"
            | "VillainousChoice"
            | "Endure"
            | "ExchangeLife"
            | "Unattach"
            | "BlankLine"
            | "Planeswalk"
            | "RollPlanarDice"
            | "Learn"
            | "ChangeText"
            | "ControlSpell"
            | "Subgame"
            | "BidLife"
            | "ReverseTurnOrder"
            | "GainOwnership"
            | "ActivateAbility"
            | "FlipOntoBattlefield"
            | "MultiplePiles"
            | "Heist"
            | "RemoveFromGame"
            | "RemoveFromMatch"
            | "EndCombatPhase"
            | "ExchangePower"
            | "ExchangeControlVariant"
            | "ChangeX"
            | "ChangeCombatants"
            | "SwitchBlock"
            | "Block"
            | "RestartGame"
            | "ExchangeTextBox"
            | "LookAt"
            | "DayTime"
            | "EndTurn"
            | "TimeTravel"
            | "Recruit"
            | "Blight"
            | "AddOrRemoveCounter"
            | "HealDamage"
            | "DrainMana"
            | "GameDrawn"
            | "ReorderZone"
            | "ChaosEnsues"
            | "Airbend"
            | "DigMultiple"
            | "ChooseEvenOdd"
            | "ChooseDirection"
            | "Regeneration"
            | "GainControlVariant"
            | "BecomesBlocked"
            | "UnlockDoor"
            | "AssignGroup"
            | "Balance"
            | "ExchangeLifeVariant"
            | "TapOrUntapAll"
            | "TaporUntapAll"
            | "ChooseSector"
    )
}

fn x(f: Flow3) -> Effect {
    Effect::Flow(Box::new(FlowEffect::X(Box::new(f))))
}

/// 编译这一轮的一个效果。
pub fn compile(api: &str, p: &mut Params, svars: &BTreeMap<String, String>, ab: &Ability, own: Option<usize>, last: Option<usize>, depth: usize) -> Result<Effect, Unsupported> {
    let amount = |p: &mut Params, key: &str, default: i32| -> Result<Amount, Unsupported> {
        match p.take(key) {
            Some(v) => Amount::parse_at(&v, svars, own, last),
            None => Ok(Amount::Fixed(default)),
        }
    };
    let who = |p: &mut Params, default: Option<Defined>| -> Result<Who, Unsupported> {
        if let Some(i) = own {
            // 取目标又写了 Defined$（`Targeted`、目标的操控者……）：照点名的
            return match p.take("Defined") {
                Some(d) => parse_defined(&d, Some(i)),
                None => Ok(Who::Slot(i)),
            };
        }
        match p.take("Defined") {
            Some(d) => parse_defined(&d, last),
            None => default.map(Who::Defined).ok_or_else(|| bad(format!("{api} 没有作用对象"))),
        }
    };
    for k in ["TgtPrompt", "ValidTgtsDesc", "StackDescription", "AILogic", "IsCurse", "ListTitle"] {
        p.take(k);
    }
    Ok(match api {
        // 时空牌库相关旧占位与 BlankLine（界面空行）
        "BlankLine" | "Planeswalk" | "RollPlanarDice" | "ChaosEnsues" => Effect::Noop,
        "MustBlock" => {
            if p.peek("BlockAllDefined").is_some() || p.peek("Choices").is_some() {
                return Err(bad("MustBlock 挡住全部／由人选"));
            }
            match p.take("Duration").as_deref() {
                // 阻挡要求在战斗结束时清掉：本回合与本次战斗一样
                None | Some("UntilEndOfCombat") => {}
                Some(d) => return Err(bad(format!("持续时间 {d}"))),
            }
            // `ParentTarget`：父异能的目标（自己也取目标时是前一个目标位）
            let attackers = p.take("DefinedAttacker").map(|d| crate::card::effects::flow::parse_any_defined(&d, own, last)).transpose()?;
            x(Flow3::MustBlock { blockers: who(p, None)?, attackers })
        }
        "Detain" => {
            // 拘留（701.35）：直到你下个回合，不能攻击、阻挡，起动式异能不能起动
            let target = who(p, None)?;
            let mut statics = Vec::new();
            for line in ["Mode$ CantAttack,CantBlock | ValidCard$ Card.IsRemembered", "Mode$ CantBeActivated | ValidCard$ Card.IsRemembered"] {
                statics.extend(StaticAbility::compile(line, svars)?);
            }
            Effect::Flow(Box::new(FlowEffect::CreateEffect(Box::new(EffectSpec {
                name: None,
                statics,
                triggers: vec![],
                replacements: vec![],
                duration: Duration::UntilYourNextTurn,
                remember: vec![target],
                imprint: None,
                exile_on_moved: None,
                forget_on_moved: Some(vec![Zone::Battlefield]),
                owner: None,
                chosen_number: None,
                unique: false,
                more: EffectMore::default(),
            }))))
        }
        // 辐射指示物（牌手指示物）；每回合第一个主阶段开始时的磨牌由 effects::flow3 处理
        "Radiation" => Effect::PutCounter { kind: CounterKind::Named(RAD.into()), amount: amount(p, "Num", 1)?, who: who(p, Some(Defined::You))? },
        "SkipTurn" => x(Flow3::SkipTurns { amount: amount(p, "NumTurns", 1)?, who: who(p, Some(Defined::You))? }),
        // 反派抉择：面对的牌手自己从两项里选一项（701.56）；选的人记为「记住的牌手」
        "VillainousChoice" => {
            let names = p.take("Choices").ok_or_else(|| bad("VillainousChoice 缺 Choices"))?;
            let mut choices = Vec::new();
            for n in names.split(',') {
                choices.push(crate::card::effects::flow::nested(n, svars, &ab.slots, depth)?);
            }
            let chooser = who(p, None)?;
            let choice = Effect::Flow(Box::new(FlowEffect::GenericChoice { chooser: chooser.clone(), choices, random: false, remember_chooser: true, offer: None }));
            // 「多面对一次」由静态能力定，做完一次再看（crate::statics）
            let again = Effect::Stx(Box::new(crate::card::effects::zone_grant::StxEffect::VillainousAgain { choice: Box::new(choice.clone()), chooser }));
            Effect::Fxp(Box::new(crate::card::effects::params::FxpEffect::Seq(vec![choice, again])))
        }
        "Endure" => x(Flow3::Endure { amount: amount(p, "Num", 1)?, who: who(p, Some(Defined::Itself))? }),
        "ExchangeLife" => {
            // 两个目标牌手，或你与一个目标牌手
            let (a, b) = match (own, ab.slots.get(own.unwrap_or(usize::MAX))) {
                (Some(i), Some(s)) if s.max >= 2 => (Who::Slot(i), Who::Slot(i)),
                (Some(i), _) => (Who::Defined(Defined::You), Who::Slot(i)),
                (None, _) => {
                    let d = p.take("Defined").ok_or_else(|| bad("ExchangeLife 没有牌手"))?;
                    (Who::Defined(Defined::You), parse_defined(&d, last)?)
                }
            };
            let remember = if p.flag("RememberDifference") {
                1
            } else if p.flag("RememberOwnLoss") {
                2
            } else {
                0
            };
            x(Flow3::ExchangeLife { a, b, remember })
        }
        "Unattach" => x(Flow3::Unattach { who: who(p, None)? }),
        "Learn" => x(Flow3::Learn { who: who(p, Some(Defined::You))? }),
        "ChangeText" => {
            let permanent = match p.take("Duration").as_deref() {
                None => false,
                Some("Permanent") => true,
                Some(d) => return Err(bad(format!("ChangeText 的持续时间 {d}"))),
            };
            let (kind, words) = match (p.take("ChangeColorWord"), p.take("ChangeTypeWord")) {
                (Some(w), None) => (WordKind::Color, w),
                (None, Some(w)) => {
                    let k = if w.contains("ChooseCreatureType") { WordKind::CreatureType } else { WordKind::BasicLandType };
                    (k, w)
                }
                _ => return Err(bad("ChangeText 改什么")),
            };
            let (a, b) = words.split_once(' ').ok_or_else(|| bad(format!("ChangeText {words}")))?;
            let fixed = |w: &str| (!w.starts_with("Choose")).then(|| w.to_string());
            let forbidden = p.take("ForbiddenNewTypes").map(|s| s.split(',').map(|x| x.trim().to_string()).collect()).unwrap_or_default();
            x(Flow3::ChangeText { from: fixed(a), to: fixed(b), kind, forbidden, permanent, who: who(p, None)? })
        }
        "Subgame" => {
            let remember_winners = match p.take("RememberPlayers").as_deref() {
                Some("Win") => true,
                Some("NotWin") => false,
                r => return Err(bad(format!("Subgame 记住 {r:?}"))),
            };
            x(Flow3::Subgame { life: amount(p, "StartingLife", 20)?, remember_winners })
        }
        "RestartGame" => {
            // 只认 Karn Liberated 的写法：留下被它放逐的非灵气永久物牌，重开后放进战场
            let ok = p.take("RestrictFromZone").as_deref() == Some("Exile")
                && p.take("RestrictFromValid").as_deref() == Some("Card.!ExiledWithSource,Spell,Card.Aura")
                && p.peek("SubAbility").is_some_and(|s| svars.get(s).is_some_and(|l| l.contains("ChangeZoneAll") && l.contains("ExiledWithSource") && l.contains("Destination$ Battlefield")));
            if !ok {
                return Err(bad("RestartGame 的写法"));
            }
            // 之后那一步由重开本身完成（原局面整个没了，结算不会再往下走）
            p.take("SubAbility");
            x(Flow3::RestartGame)
        }
        "ReverseTurnOrder" => x(Flow3::ReverseTurnOrder),
        "GainOwnership" => {
            let player = parse_defined(&p.take("DefinedPlayer").ok_or_else(|| bad("GainOwnership 缺 DefinedPlayer"))?, own.or(last))?;
            x(Flow3::GainOwnership { who: who(p, None)?, player })
        }
        "ActivateAbility" => {
            if p.take("Type").as_deref() != Some("Land") || !p.flag("ManaAbility") {
                return Err(bad("ActivateAbility 只认起动地的法术力异能"));
            }
            x(Flow3::ActivateLandMana { who: who(p, None)? })
        }
        "FlipOntoBattlefield" => x(Flow3::FlipOnto),
        "MultiplePiles" => {
            if p.take("Zone").as_deref() != Some("Battlefield") || !p.flag("RandomChosen") {
                return Err(bad("MultiplePiles 的写法"));
            }
            let valid = crate::card::ValidExpr::parse(&p.take("ValidCards").unwrap_or_else(|| "Permanent".into()))?;
            let piles = p.take("Piles").and_then(|n| n.parse().ok()).ok_or_else(|| bad("MultiplePiles 的堆数"))?;
            let then = match p.take("ChosenPile") {
                Some(n) => crate::card::effects::flow::nested(&n, svars, &ab.slots, depth)?,
                None => vec![],
            };
            p.take("Defined");
            x(Flow3::Piles { valid, piles, then })
        }
        "Heist" => {
            // 你可以施放它，施放时法术力可以当任意类别用（702.172）
            let line = "Mode$ Continuous | MayPlay$ True | Affected$ Card.IsRemembered+nonLand | AffectedZone$ Exile";
            let mana = "Mode$ ManaConvert | ValidPlayer$ You | ValidCard$ Card.IsRemembered | ValidSA$ Spell | ManaConversion$ AnyType->AnyType | AffectedZone$ Exile";
            let mut statics = StaticAbility::compile(line, svars)?;
            statics.extend(StaticAbility::compile(mana, svars)?);
            x(Flow3::Heist { times: amount(p, "Num", 1)?, statics, who: who(p, None)? })
        }
        "RemoveFromGame" => x(Flow3::RemoveFromGame { who: Some(who(p, None)?), named: false }),
        "RemoveFromMatch" => {
            // 一局之内就是移出对局；「比赛剩下的时间」没有比赛层，跟移出对局一样
            p.take("RemoveFromInventory");
            p.take("LogMessage");
            p.take("IncludeSideboard");
            match p.take("RemoveType").as_deref() {
                None => x(Flow3::RemoveFromGame { who: Some(who(p, None)?), named: false }),
                Some("Card.NamedCard") => x(Flow3::RemoveFromGame { who: None, named: true }),
                Some(t) => return Err(bad(format!("RemoveFromMatch 的 RemoveType {t}"))),
            }
        }
        "EndCombatPhase" => x(Flow3::EndCombatPhase),
        "ExchangePower" => {
            let until = match p.take("Duration").as_deref() {
                None => crate::card::duration::Duration::EndOfTurn,
                Some("UntilEndOfCombat") => crate::card::duration::Duration::UntilEndOfCombat,
                Some("Perpetual") => crate::card::duration::Duration::Perpetual,
                Some(d) => return Err(bad(format!("ExchangePower 的持续时间 {d}"))),
            };
            let base = p.flag("BasePower");
            p.take("TargetUnique");
            // 一个目标和点名的（多半是自己），或两个目标
            let (a, b) = match (own, p.take("Defined")) {
                (Some(i), Some(d)) => (parse_defined(&d, Some(i))?, Who::Slot(i)),
                (Some(i), None) => (Who::Slot(i), Who::Slot(i)),
                (None, _) => return Err(bad("ExchangePower 没有目标")),
            };
            x(Flow3::ExchangePower { a, b, until, base })
        }
        "ExchangeControlVariant" => {
            if p.take("Zone").as_deref() != Some("Battlefield") || p.take("Type").as_deref() != Some("Creature") {
                return Err(bad("ExchangeControlVariant 的写法"));
            }
            x(Flow3::ExchangeControlMany { who: who(p, None)? })
        }
        "ChangeX" => {
            let d = p.take("Defined").ok_or_else(|| bad("ChangeX 缺 Defined"))?;
            if d != "TriggeredSpellAbility" {
                return Err(bad(format!("ChangeX 改 {d}")));
            }
            let to = match p.take("Value").as_deref() {
                Some("TriggeredSpellAbility>Count$xPaid/Twice") => None,
                Some(v) => Some(Amount::parse(v, svars)?),
                None => return Err(bad("ChangeX 缺 Value")),
            };
            x(Flow3::ChangeX { who: Who::Defined(Defined::TriggeredSpell), to })
        }
        "BidLife" => {
            let start = match p.take("StartBidding").as_deref() {
                None => BidStart::Fixed(0),
                Some("Any") => BidStart::Any,
                Some(n) => BidStart::Fixed(n.parse().map_err(|_| bad(format!("起价 {n}")))?),
            };
            let only = p.take("OtherBidder").map(|d| parse_defined(&d, own.or(last))).transpose()?;
            p.take("AIBidMax");
            let then = match p.take("BidSubAbility") {
                Some(n) => crate::card::effects::flow::nested(&n, svars, &ab.slots, depth)?,
                None => vec![],
            };
            x(Flow3::BidLife { start, only, then })
        }
        "ChangeCombatants" => {
            let to = match p.take("Attacking").as_deref() {
                None | Some("True") => None,
                Some("Targeted") => Some(Who::Slot(own.and_then(|i| i.checked_sub(1)).ok_or_else(|| bad("ChangeCombatants 的对象"))?)),
                // 被攻击的牌手或鹏洛客（Tahngarth）
                Some(".Defending & Valid Planeswalker.Defending") => Some(Who::Defined(crate::card::Defined::Seat(crate::card::seat::SeatDefined::CombatDefenders))),
                Some(d) => Some(crate::card::effects::flow::parse_any_defined(d.trim_start_matches('.'), None, last).or_else(|_| parse_defined(&format!("Player{d}"), last))?),
            };
            let optional = p.flag("Optional");
            x(Flow3::ChangeCombatants { who: who(p, None)?, to, optional })
        }
        "SwitchBlock" => {
            let (da, db) = (p.take("DefinedAttacker"), p.take("DefinedBlocker"));
            let attackers = match (da.as_deref(), db.as_deref()) {
                (Some("Targeted"), _) => true,
                (_, Some("Targeted")) => false,
                _ => return Err(bad("SwitchBlock 的写法")),
            };
            let remove = p.flag("RemoveFromCombat");
            x(Flow3::SwitchBlock { who: who(p, None)?, attackers, remove })
        }
        "Block" => {
            let a = p.take("DefinedAttacker").ok_or_else(|| bad("Block 缺 DefinedAttacker"))?;
            let b = p.take("DefinedBlocker").ok_or_else(|| bad("Block 缺 DefinedBlocker"))?;
            x(Flow3::Block { attackers: crate::card::effects::flow::parse_any_defined(&a, own, last)?, blockers: crate::card::effects::flow::parse_any_defined(&b, own, last)? })
        }
        "ControlSpell" => {
            let exchange = match p.take("Mode").as_deref() {
                None | Some("Gain") => false,
                Some("Exchange") => {
                    p.take("Remember");
                    true
                }
                Some(m) => return Err(bad(format!("ControlSpell 的模式 {m}"))),
            };
            let to = p.take("NewController").map(|d| parse_defined(&d, last)).transpose()?;
            let e = x(Flow3::ControlSpell { who: who(p, None)?, to, exchange });
            // 先记下目标（那个咒语），后面的复制、改目标点名它
            if p.flag("RememberTargets") {
                let i = own.ok_or_else(|| bad("RememberTargets 但没有目标"))?;
                let op = crate::card::effects::flow::RememberOp { what: crate::card::effects::flow::RememberWhat::Objects(crate::card::Who::Slot(i)), store: crate::card::effects::flow::Store::Remember, clear_first: false, keep_events: false, onto: None };
                crate::card::effects::params::fxp(crate::card::effects::params::FxpEffect::Seq(vec![crate::card::effects::flow::flow_node(crate::card::effects::flow::FlowEffect::Remember(op)).effect, e]))
            } else {
                e
            }
        }
        "ExchangeTextBox" => {
            // 没写持续时间：一直有效（611.2a，牌面没说到何时为止）；AsLongAsInPlay：来源在场期间
            let while_source = match p.take("Duration").as_deref() {
                None => false,
                Some("AsLongAsInPlay") => true,
                Some(d) => return Err(bad(format!("ExchangeTextBox 的持续时间 {d}"))),
            };
            x(Flow3::ExchangeText { who: who(p, None)?, while_source })
        }
        // 看一眼面朝下的牌：引擎还没有「谁知道什么」的知识模型，看不改局面
        "LookAt" => x(Flow3::LookAt { who: who(p, None)? }),
        "DayTime" => match p.take("Value").as_deref() {
            Some("Day") => x(Flow3::SetDay(true)),
            Some("Night") => x(Flow3::SetDay(false)),
            Some("Switch") => x(Flow3::SwitchDay),
            v => return Err(bad(format!("DayTime 的值 {v:?}"))),
        },
        "EndTurn" => x(Flow3::EndTurn),
        "TimeTravel" => x(Flow3::TimeTravel { times: amount(p, "Amount", 1)? }),
        "Recruit" => x(Flow3::Recruit { who: who(p, Some(Defined::You))? }),
        "Blight" => x(Flow3::Blight { amount: amount(p, "Num", 1)?, who: who(p, Some(Defined::You))? }),
        "AddOrRemoveCounter" => {
            // 「可以」由选的那位牌手决定：预处理改成了 OptionalDecider$（card/effects/misc.rs）
            if p.peek("Optional").is_some() {
                return Err(bad("AddOrRemoveCounter 的选择者／可选"));
            }
            p.take("AITgts");
            let chooser = p.take("DefinedPlayer").map(|d| parse_defined(&d, last)).transpose()?;
            let remove_if = match p.take("RemoveConditionSVar") {
                None => None,
                Some(v) => {
                    let (cmp, rhs) = crate::card::count::turn_stats::parse_cmp(&p.take("RemoveConditionSVarCompare").unwrap_or_else(|| "GE1".into()), svars)?;
                    Some(Box::new((Amount::parse_at(&v, svars, own, last)?, cmp, rhs)))
                }
            };
            let remember_removed = p.flag("RememberRemovedCards");
            x(Flow3::AddOrRemoveCounter {
                remove_if,
                chooser,
                remember_removed,
                kind: p.take("CounterType").map(|k| CounterKind::parse(&k)),
                amount: amount(p, "CounterNum", 1)?,
                each: p.flag("EachExistingCounter"),
                who: who(p, Some(Defined::Itself))?,
            })
        }
        "HealDamage" => x(Flow3::HealDamage { who: who(p, Some(Defined::Itself))? }),
        "DrainMana" => x(Flow3::DrainMana { to_you: p.flag("DrainMana"), remember: p.flag("RememberDrainedMana"), who: who(p, None)? }),
        "GameDrawn" => x(Flow3::GameDrawn),
        "Airbend" => {
            let line = "Mode$ Continuous | MayPlay$ True | MayPlayWithoutManaCost$ True | RaiseCost$ 2 | Affected$ Card.IsRemembered+nonLand | AffectedZone$ Exile";
            x(Flow3::Airbend { who: who(p, None)?, statics: StaticAbility::compile(line, svars)? })
        }
        "DigMultiple" => {
            let zone = |p: &mut Params, k: &str, d: Zone| -> Result<Zone, Unsupported> { p.take(k).map(|z| crate::card::effects::misc::parse_zone(&z)).transpose().map(|z| z.unwrap_or(d)) };
            let later = p.flag("ChangeLater");
            let imprint_rest = p.flag("ImprintRest");
            // 先不动的：挑中的就是「换过区的」，记住它们
            if later && !p.flag("RememberChanged") {
                return Err(bad("DigMultiple 的 ChangeLater 没有记住"));
            }
            if imprint_rest && !later {
                return Err(bad("DigMultiple 的 ImprintRest"));
            }
            let chosen_zone = match (p.take("ChooseAmount"), p.take("ChosenZone")) {
                (None, None) => None,
                (Some(a), Some(z)) => Some((Amount::parse(&a, svars)?, crate::card::effects::misc::parse_zone(&z)?)),
                _ => return Err(bad("DigMultiple 的 ChooseAmount／ChosenZone 不成对")),
            };
            match p.take("SourceZone").as_deref() {
                None | Some("Library") => {}
                Some(z) => return Err(bad(format!("DigMultiple 从 {z} 找"))),
            }
            let valids = p.take("ChangeValid").ok_or_else(|| bad("DigMultiple 缺 ChangeValid"))?.split(',').map(|v| crate::card::ValidExpr::parse(v.trim())).collect::<Result<Vec<_>, _>>()?;
            let to = zone(p, "DestinationZone", Zone::Hand)?;
            let rest_to = zone(p, "DestinationZone2", Zone::Library)?;
            let rest_bottom = match p.take("LibraryPosition").as_deref() {
                None | Some("-1") => true,
                Some("0") => false,
                Some(x) => return Err(bad(format!("DigMultiple 牌库位置 {x}"))),
            };
            // 亮不亮只是给人看；Optional 就是「可以一张都不挑」，本来每种都可以不挑
            p.take("Reveal");
            p.take("Optional");
            let rest_random = p.flag("RestRandomOrder");
            let dig = amount(p, "DigNum", 1)?;
            x(Flow3::DigMultiple(Box::new(DigMultipleSpec { who: who(p, Some(Defined::You))?, dig, valids, to, rest_to, rest_bottom, rest_random, later, imprint_rest, chosen_zone })))
        }
        "ChooseEvenOdd" => {
            p.take("Notify");
            x(Flow3::ChooseEvenOdd { who: who(p, Some(Defined::You))? })
        }
        "ChooseDirection" => x(Flow3::ChooseDirection),
        // 立刻重生（替代效果「改为重生它」）
        "Regeneration" => x(Flow3::RegenerateNow { who: who(p, Some(Defined::Itself))? }),
        // 重生护盾，用上时再做 then（「它这样重生时……」）
        "Regenerate" => {
            let then = crate::card::effects::flow::nested(&p.take("RegenerationAbility").unwrap_or_default(), svars, &ab.slots, depth)?;
            x(Flow3::RegenerateThen { who: who(p, Some(Defined::Itself))?, then })
        }
        "GainControlVariant" => {
            let valid = crate::card::ValidExpr::parse(&p.take("AllValid").ok_or_else(|| bad("GainControlVariant 缺 AllValid"))?)?;
            let how = match p.take("ChangeController").as_deref() {
                Some("CardOwner") => ControlHow::Owner,
                Some("Random") => ControlHow::Random,
                Some("NextPlayerInChosenDirection") => ControlHow::NextInDirection,
                Some("ChooseFromPlayerToTheirRight") => ControlHow::YouChooseFromRight,
                Some("ChooseNextPlayerInChosenDirection") => ControlHow::EachChoosesFromNext,
                c => return Err(bad(format!("GainControlVariant 的 ChangeController {c:?}"))),
            };
            x(Flow3::ControlVariant { valid, how })
        }
        "BecomesBlocked" => {
            // 「只能在阻挡者宣告之后起动」：ActivationPhases$ 已限在宣告阻挡步骤之后
            p.take("ActivationAfterBlockers");
            let w = who(p, None)?;
            let bb = x(Flow3::BecomesBlocked { who: w.clone() });
            if p.flag("RememberTargets") {
                use crate::card::effects::flow::{FlowEffect, RememberOp, RememberWhat, Store};
                let rem = Effect::Flow(Box::new(FlowEffect::Remember(RememberOp { what: RememberWhat::Objects(w), store: Store::Remember, clear_first: false, keep_events: false, onto: None })));
                Effect::Fxp(Box::new(crate::card::effects::params::FxpEffect::Seq(vec![bb, rem])))
            } else {
                bb
            }
        }
        "AssignGroup" => {
            let names = p.take("Choices").ok_or_else(|| bad("AssignGroup 缺 Choices"))?;
            let mut choices = Vec::new();
            for n in names.split(',') {
                choices.push(crate::card::effects::flow::nested(n, svars, &ab.slots, depth)?);
            }
            x(Flow3::AssignGroup { players: who(p, Some(Defined::EachPlayer))?, choices })
        }
        "Balance" => {
            let valid = match (p.take("Valid"), p.take("Zone").as_deref()) {
                (Some(v), None | Some("Battlefield")) => Some(crate::card::ValidExpr::parse(&v)?),
                (None, Some("Hand")) => None,
                (v, z) => return Err(bad(format!("Balance {v:?} {z:?}"))),
            };
            x(Flow3::Balance { valid })
        }
        "ExchangeLifeVariant" => {
            let toughness = match p.take("Mode").as_deref() {
                Some("Power") => false,
                Some("Toughness") => true,
                m => return Err(bad(format!("ExchangeLifeVariant 的模式 {m:?}"))),
            };
            x(Flow3::ExchangeLifeWithPt { who: who(p, Some(Defined::You))?, toughness })
        }
        "ChooseSector" => x(Flow3::ChooseSector),
        "TapOrUntapAll" | "TaporUntapAll" => {
            p.take("ValidMessage");
            let valid = crate::card::ValidExpr::parse(&p.take("ValidCards").ok_or_else(|| bad("TapOrUntapAll 缺 ValidCards"))?)?;
            let player = match own {
                Some(i) => Some(Who::Slot(i)),
                None => p.take("Defined").map(|d| parse_defined(&d, last)).transpose()?,
            };
            x(Flow3::TapOrUntapAll { player, valid })
        }
        "UnlockDoor" => {
            let toggle = match p.take("Mode").as_deref() {
                Some("Unlock") => false,
                Some("LockOrUnlock") => true,
                m => return Err(bad(format!("UnlockDoor 的模式 {m:?}"))),
            };
            let choices = p.take("Choices").map(|v| crate::card::ValidExpr::parse(&v)).transpose()?;
            let rooms = if choices.is_some() { None } else { Some(who(p, None)?) };
            x(Flow3::UnlockDoor { rooms, choices, toggle })
        }
        "ReorderZone" => {
            if p.take("Zone").as_deref() != Some("Graveyard") {
                return Err(bad("ReorderZone 不是坟场"));
            }
            // 随机重排，或由那位牌手按自己的意思排（「排列」模式，坟场一堆）
            let by_player = !p.flag("Random");
            x(Flow3::ShuffleGraveyard { who: who(p, Some(Defined::You))?, by_player })
        }
        other => return Err(bad(format!("效果 {other}"))),
    })
}

/// 辐射指示物的名字
pub const RAD: &str = "RAD";

// ---------------- 模式咒语的附加规则 ----------------

/// 「选一个……没选过的模式」的范围。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum ModeLimit {
    ThisTurn,
    ThisGame,
    /// 你上一次战斗中选过的不能选（炼金 Yotian Courier：攻击触发，看上一个选过模式的回合）
    YourLastCombat,
}

/// 模式咒语／模式触发的附加规则（700.2）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ModeRules {
    /// 同一个模式可以选不止一次（700.2d）
    pub repeat: bool,
    /// 只能选这段时间里这个来源还没选过的模式
    pub limit: Option<ModeLimit>,
    /// 爪印：(预算, 每个模式的花费)
    pub pawprint: Option<(u32, Vec<u32>)>,
    /// 随机选模式
    pub random: bool,
    /// 只在这个条件成立时随机选，否则照常由操控者选（`Random$ Compare`）
    pub random_if: Option<crate::card::ability::Condition>,
}

/// 去掉模式那一行的 `Pawprint$ n`，返回剩下的行与花费。
pub fn strip_pawprint(line: &str) -> Result<(String, Option<u32>), Unsupported> {
    let mut p = Params::parse(line)?;
    match p.take("Pawprint") {
        None => Ok((line.to_string(), None)),
        Some(v) => {
            let n = v.trim().parse().map_err(|_| bad(format!("爪印 {v}")))?;
            Ok((p.to_line(), Some(n)))
        }
    }
}

/// Charm 的附加参数。`count_var`：选几个是变量。
pub fn take_mode_rules(p: &mut Params, paws: Vec<Option<u32>>, svars: &BTreeMap<String, String>) -> Result<Option<Box<ModeRules>>, Unsupported> {
    let mut r = ModeRules { repeat: p.flag("CanRepeatModes"), ..ModeRules::default() };
    r.limit = match p.take("ChoiceRestriction").as_deref() {
        None => None,
        Some("ThisTurn") => Some(ModeLimit::ThisTurn),
        Some("ThisGame") => Some(ModeLimit::ThisGame),
        Some("YourLastCombat") => Some(ModeLimit::YourLastCombat),
        Some(o) => return Err(bad(format!("Charm 的参数 ChoiceRestriction {o}"))),
    };
    if let Some(v) = p.take("Pawprint") {
        let budget = v.trim().parse().map_err(|_| bad(format!("爪印 {v}")))?;
        let costs = paws.into_iter().collect::<Option<Vec<u32>>>().ok_or_else(|| bad("有的模式没写爪印"))?;
        r.pawprint = Some((budget, costs));
    } else if paws.iter().any(|x| x.is_some()) {
        return Err(bad("模式写了爪印、咒语没写预算"));
    }
    // X 写在法术力费用里，施放时本来就宣告；模式数本身是 X 的，列选法时按每个 X 各列一遍（keywords/cast.rs）
    if p.peek("Announce") == Some("X") {
        p.take("Announce");
    }
    if p.peek("Random") == Some("True") {
        p.take("Random");
        r.random = true;
    }
    // 「随机选一项；若本回合你弃过牌，改为由你选」
    if p.peek("Random") == Some("Compare") {
        p.take("Random");
        let v = p.take("RandomCompareSVar").ok_or_else(|| bad("Random$ Compare 缺 RandomCompareSVar"))?;
        let (cmp, rhs) = crate::card::count::turn_stats::parse_cmp(&p.take("RandomCompare").unwrap_or_else(|| "GE1".into()), svars)?;
        r.random = true;
        r.random_if = Some(crate::card::count::turn_stats::compare(crate::card::Amount::parse(&v, svars)?, cmp, rhs));
    }
    p.take("AdditionalDescription");
    Ok((r != ModeRules::default()).then(|| Box::new(r)))
}

/// 「由一位对手选一项」的模式咒语：模式都不取目标时，改成结算时由对手选（选哪个不影响施放）；
/// 有模式取目标时，各模式的目标位并进 `ab`，放上堆叠后先由对手选模式、再由施放者选那一项的目标（601.2b–c）。
pub fn charm_as_choice(p: &mut Params, choices: &[Ability], _svars: &BTreeMap<String, String>, ab: &mut Ability) -> Result<Option<Effect>, Unsupported> {
    let Some(c) = p.peek("Chooser") else { return Ok(None) };
    if c != "Opponent" {
        return Err(bad(format!("Charm 的参数 Chooser {c}")));
    }
    if choices.iter().any(|a| a.modes.is_some()) || p.peek("CharmNum").is_some() {
        return Err(bad("对手选的模式又带模式或选几项"));
    }
    p.take("Chooser");
    let mut nodes = Vec::new();
    let mut slots = Vec::new();
    for a in choices {
        let start = ab.slots.len();
        nodes.push(a.nodes.iter().map(|n| n.shifted(start)).collect());
        ab.slots.extend(a.slots.iter().cloned());
        slots.push((start, ab.slots.len()));
    }
    if ab.slots.is_empty() {
        slots.clear();
    }
    Ok(Some(x(Flow3::OpponentChooses { choices: nodes, slots })))
}

/// 列出能选的模式（可重复的每个模式按最多能选几次重复列出，界面按选项下标回答）。
pub fn mode_options(m: &crate::card::ability::Modes, allowed: &[usize]) -> Vec<usize> {
    let Some(r) = m.ext.as_ref().filter(|r| r.repeat) else { return allowed.to_vec() };
    let mut out = Vec::new();
    for &i in allowed {
        let times = match &r.pawprint {
            Some((budget, costs)) => budget / costs.get(i).copied().unwrap_or(1).max(1),
            None => m.max,
        };
        out.extend(std::iter::repeat(i).take(times.min(m.max).min(8) as usize));
    }
    out
}

/// 这组模式合不合附加规则（不重复、爪印预算）。
pub fn modes_ok(m: &crate::card::ability::Modes, modes: &[usize]) -> bool {
    let repeat = m.ext.as_ref().is_some_and(|r| r.repeat);
    let mut u = modes.to_vec();
    u.sort();
    u.dedup();
    if !repeat && u.len() != modes.len() {
        return false;
    }
    match m.ext.as_ref().and_then(|r| r.pawprint.as_ref()) {
        Some((budget, costs)) => modes.iter().map(|&i| costs.get(i).copied().unwrap_or(u32::MAX / 16)).sum::<u32>() <= *budget,
        None => true,
    }
}

/// 施放时各种模式选法：不可重复的是组合，可重复的是多重集合（按爪印预算筛）。
pub fn mode_sets(m: &crate::card::ability::Modes, min: usize, max: usize) -> Vec<Vec<usize>> {
    let n = m.choices.len();
    if !m.ext.as_ref().is_some_and(|r| r.repeat) {
        return crate::casting::actions::combos(n, min, max).into_iter().filter(|s| modes_ok(m, s)).collect();
    }
    fn rec(start: usize, n: usize, k: usize, cur: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
        if cur.len() == k {
            out.push(cur.clone());
            return;
        }
        for i in start..n {
            cur.push(i);
            rec(i, n, k, cur, out);
            cur.pop();
            if out.len() > 256 {
                return;
            }
        }
    }
    let mut out = Vec::new();
    for k in min..=max {
        let mut all = Vec::new();
        rec(0, n, k, &mut Vec::new(), &mut all);
        out.extend(all.into_iter().filter(|s| modes_ok(m, s)));
        if out.len() > 256 {
            break;
        }
    }
    out
}

// ---------------- RepeatEach 的顺序 ----------------

/// 对每个……重复时从谁开始（StartingWith$）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum StartAt {
    You,
    /// 从你之后的下一位对手开始
    Opponent,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RepeatOrder {
    pub start: Option<StartAt>,
    /// 由这位牌手决定逐个处理的顺序（ChooseOrder$）
    pub chooser: Option<Who>,
}

pub fn take_repeat_order(p: &mut Params, last: Option<usize>) -> Result<Option<Box<RepeatOrder>>, Unsupported> {
    let start = match p.take("StartingWith").as_deref() {
        None => None,
        Some("You") => Some(StartAt::You),
        Some("Opponent") => Some(StartAt::Opponent),
        Some(o) => return Err(bad(format!("RepeatEach 从 {o} 开始"))),
    };
    let chooser = match p.take("ChooseOrder").as_deref() {
        None => None,
        Some("True") => Some(Who::Defined(Defined::You)),
        Some(d) => Some(parse_defined(d, last)?),
    };
    Ok((start.is_some() || chooser.is_some()).then(|| Box::new(RepeatOrder { start, chooser })))
}

// ---------------- DigUntil 的附加项 ----------------

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DigUntilMore {
    /// 找到的在你的操控下进战场
    pub gain_control: bool,
    /// 找到的／亮出的留在原处
    pub no_move_found: bool,
    pub no_move_revealed: bool,
    /// 没写 FoundDestination$：找到的不单独去哪，按亮出次序混在亮出的牌里一起走、一起记住（Goblin Charbelcher、Erratic Mutation）
    pub found_with_revealed: bool,
    /// 找到的「你可以」放过去，不放就跟亮出的一起走（或去 `optional_else`）
    pub optional_found: bool,
    pub optional_else: Option<Zone>,
    /// 找到的放进牌库时放底（FoundLibraryPosition$ -1）
    pub found_bottom: bool,
    pub imprint_revealed: bool,
    /// 找到时先忘掉别的记住的
    pub forget_other: bool,
    /// 最多亮几张
    pub max_revealed: Option<Amount>,
    /// 亮到总法术力值至少这么多为止（不看 Valid）
    pub min_total_cmc: Option<Amount>,
    /// 找到的进战场时在进攻
    pub attacking: Option<crate::card::effects::variants::AttackAs>,
    /// 找到的另外也烙印（和记住同时写时）
    pub imprint_found: bool,
    /// 洗牌只在一张都没找到时（ShuffleCondition$ NoneFound）
    pub shuffle_if_none: bool,
    /// 没找到够数时，亮出的改去这里（NoneFoundDestination$）
    pub none_found_to: Option<(Zone, bool)>,
    /// 找到的进战场后结附在这个对象上（AttachedTo$：「放进战场并装备给那个生物」）
    pub attach_to: Option<Who>,
}

pub fn take_dig_until(p: &mut Params, svars: &BTreeMap<String, String>, found_to: Zone, last: Option<usize>) -> Result<DigUntilMore, Unsupported> {
    let num = |p: &mut Params, k: &str| p.take(k).map(|v| Amount::parse(&v, svars)).transpose();
    let mut m = DigUntilMore {
        gain_control: p.flag("GainControl"),
        no_move_found: p.flag("NoMoveFound"),
        no_move_revealed: p.flag("NoMoveRevealed"),
        optional_found: p.flag("OptionalFoundMove"),
        imprint_revealed: p.flag("ImprintRevealed"),
        forget_other: p.flag("ForgetOtherRemembered"),
        ..DigUntilMore::default()
    };
    m.optional_else = p.take("OptionalNoDestination").map(|z| crate::card::effects::misc::parse_zone(&z)).transpose()?;
    m.found_bottom = match p.take("FoundLibraryPosition").as_deref() {
        None | Some("0") => false,
        Some("-1") => true,
        Some(x) => return Err(bad(format!("DigUntil 牌库位置 {x}"))),
    };
    m.max_revealed = num(p, "MaxRevealed")?;
    m.min_total_cmc = num(p, "MinTotalCMC")?;
    if let Some(a) = p.take("Attacking") {
        if found_to != Zone::Battlefield {
            return Err(bad("DigUntil 进攻但不是进战场"));
        }
        m.attacking = Some(match a.as_str() {
            "True" | "true" => crate::card::effects::variants::AttackAs::Auto,
            d => crate::card::effects::variants::AttackAs::Defined(parse_defined(d, last)?),
        });
    }
    if let Some(a) = p.take("AttachedTo") {
        if found_to != Zone::Battlefield {
            return Err(bad("DigUntil 结附但不是进战场"));
        }
        m.attach_to = Some(crate::card::filter::players_defined::attach_target(&a, last)?);
    }
    p.take("NoPutDesc");
    // 「一张都没找到才洗牌」
    match p.take("ShuffleCondition").as_deref() {
        None => {}
        Some("NoneFound") => m.shuffle_if_none = true,
        Some(o) => return Err(bad(format!("ShuffleCondition {o}"))),
    }
    if let Some(z) = p.take("NoneFoundDestination") {
        let bottom = !matches!(p.take("NoneFoundLibraryPosition").as_deref(), Some("0"));
        m.none_found_to = Some((crate::card::effects::misc::parse_zone(&z)?, bottom));
    }
    Ok(m)
}

// ---------------- AtEOT 的时间点 ----------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum EotAt {
    EndStep,
    EndCombat,
    Upkeep,
}

/// `AtEOT$` 的时间点：`Your…` 只在你的回合，`…Combat` 战斗结束时，`…Upkeep` 下一个维持开始时。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct EotWhen {
    pub at: EotAt,
    pub your: bool,
}

/// 拆开 `AtEOT$` 的值：(做什么, 时间点)。时间点是普通的「下一个结束步骤」时为 None。
pub fn parse_at_eot(s: &str) -> Result<(crate::card::effects::variants::EotAction, Option<EotWhen>), Unsupported> {
    let s = s.trim();
    let (your, rest) = match s.strip_prefix("Your") {
        Some(r) => (true, r),
        None => (false, s),
    };
    let (at, rest) = if let Some(r) = rest.strip_suffix("Combat") {
        (EotAt::EndCombat, r)
    } else if let Some(r) = rest.strip_suffix("Upkeep") {
        (EotAt::Upkeep, r)
    } else {
        (EotAt::EndStep, rest)
    };
    // 「由其操控者牺牲」：牺牲本来就是操控者做
    let rest = if rest == "SacrificeCtrl" { "Sacrifice" } else { rest };
    let act = crate::card::effects::variants::EotAction::parse(rest).map_err(|_| bad(format!("AtEOT {s}")))?;
    let when = (your || at != EotAt::EndStep).then_some(EotWhen { at, your });
    Ok((act, when))
}

/// `DB$ ManaReflected | ColorOrType$ Type | ReflectProperty$ Produced`：加一点触发它的永久物刚产的那种法术力。
/// 别的写法不归这里，返回 None。
pub fn reflect_produced(p: &mut Params, last: Option<usize>) -> Result<Option<Effect>, Unsupported> {
    // `ReflectProperty$ Is | Valid$ Defined.X`：点名对象的颜色之一
    if p.peek("ReflectProperty") == Some("Is") && p.peek("ColorOrType") == Some("Color") && p.peek("Valid").is_some_and(|v| v.starts_with("Defined.")) {
        p.take("ReflectProperty");
        p.take("ColorOrType");
        let d = p.take("Valid").unwrap_or_default();
        let who = parse_defined(d.trim_start_matches("Defined."), last)?;
        match p.take("Produced").as_deref() {
            None | Some("Combo") => {}
            Some(o) => return Err(bad(format!("ManaReflected 产出 {o}"))),
        }
        let amount = match p.take("Amount") {
            Some(v) => Amount::parse(&v, &BTreeMap::new())?,
            None => Amount::Fixed(1),
        };
        return Ok(Some(x(Flow3::ReflectIs { who, amount })));
    }
    if p.peek("ReflectProperty") != Some("Produced") || p.peek("ColorOrType") != Some("Type") || p.peek("Valid").is_some() || p.peek("Amount").is_some() {
        return Ok(None);
    }
    p.take("ReflectProperty");
    p.take("ColorOrType");
    let who = match p.take("Defined") {
        Some(d) => parse_defined(&d, last)?,
        None => Who::Defined(Defined::You),
    };
    Ok(Some(x(Flow3::ReflectProduced { who })))
}

/// 「接下来 n 点伤害改为对 `to` 造成」。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SplitDamage {
    pub to: Who,
    /// 一共转多少（VarName$，默认 1）
    pub shield: Amount,
}

pub fn split_damage(p: &mut Params, svars: &BTreeMap<String, String>) -> Result<crate::card::ReplAction, Unsupported> {
    p.take("DB");
    let to = crate::card::effects::flow::parse_any_defined(&p.take("DamageTarget").ok_or_else(|| bad("ReplaceSplitDamage 缺 DamageTarget"))?, None, None)?;
    let shield = match p.take("VarName") {
        None => Amount::Fixed(1),
        Some(v) => Amount::parse(&v, svars)?,
    };
    // 一次伤害分给好几个对象时护盾怎么分（DivideShield）：我们逐个对象发伤害事件，按先来先用
    p.take("DivideShield");
    let rest = std::mem::replace(p, Params::parse("")?);
    rest.finish("ReplaceSplitDamage")?;
    Ok(crate::card::ReplAction::SplitRedirect(Box::new(SplitDamage { to, shield })))
}

/// 咒语那一行带不带施放限制（602.5b 的咒语版本）。
pub fn spell_restricted(p: &Params) -> bool {
    ["ActivationPhases", "ActivationFirstCombat", "PlayerTurn", "OpponentTurn", "CheckSVar", "IsPresent", "Activation"].iter().any(|k| p.peek(k).is_some())
}

// ---------------- Effect 的附加项 ----------------

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct EffectMore {
    /// 记住的对象身上没有这种指示物了就忘掉它，都忘光了效果结束（ForgetCounter$）
    pub forget_counter: Option<CounterKind>,
    /// 把效果对象烙印在来源上（ImprintOnHost$）
    pub imprint_on_host: bool,
    /// 效果的操控者输了，效果结束（ExileOnLost$）
    pub exile_on_lost: bool,
    /// 下一个结束步骤处理来源（AtEOT$，例如「在下一个结束步骤开始时放逐它」）
    pub host_at_eot: Option<(crate::card::effects::variants::EotAction, Option<EotWhen>)>,
    /// 效果对象自己带的起动式异能（Abilities$），在命令区起动
    pub activated: Vec<crate::card::Activated>,
    /// 效果对象自己带的法术力异能（引导：「你可以付 1 点生命，加 {C}」），在命令区起动
    pub mana: Vec<crate::card::ManaAbility>,
    /// 记住的对象相位回来就忘掉它，都忘光了效果结束（ForgetOnPhasedIn$）
    pub forget_on_phased_in: bool,
    /// 记下这个对象身上的指示物种类与个数（NoteCounterDefined$）
    pub note_counters: Option<Who>,
    /// 记住这个咒语（连同目标、X；RememberSpell$），它可能刚被移出堆叠
    pub remember_spell: Option<Who>,
    /// 恩惠（Boon$）：它的触发触发过一次就消失；触发带 BoonAmount$ 的，触发够次数才消失
    pub boon: bool,
    /// 施放了这样的咒语，效果就结束（ForgetOnCast$，「你施放的下一个……」）；没记住对象时才单独生效
    pub forget_on_cast: Option<crate::card::filter::valid::ValidExpr>,
}

pub fn take_effect_more(p: &mut Params, svars: &BTreeMap<String, String>) -> Result<EffectMore, Unsupported> {
    let mut activated = Vec::new();
    let mut mana = Vec::new();
    if let Some(list) = p.take("Abilities") {
        for n in list.split(',').map(str::trim) {
            let line = svars.get(n).ok_or_else(|| bad(format!("找不到 {n}")))?;
            let line = line.replace("| ActivationZone$ Command", "");
            match crate::card::activated::compile_ability_line(&line, svars)? {
                crate::card::activated::AbilityLine::Activated(mut a) => {
                    a.zone = Zone::Command;
                    activated.push(a);
                }
                crate::card::activated::AbilityLine::Mana(mut m) => {
                    if m.ext.zone.is_some() {
                        return Err(bad("效果对象的法术力异能另写了区域"));
                    }
                    m.ext.zone = Some(Zone::Command);
                    mana.push(m);
                }
            }
        }
    }
    Ok(EffectMore {
        activated,
        mana,
        forget_counter: p.take("ForgetCounter").map(|k| CounterKind::parse(&k)),
        imprint_on_host: p.flag("ImprintOnHost"),
        exile_on_lost: p.flag("ExileOnLost"),
        forget_on_phased_in: p.flag("ForgetOnPhasedIn"),
        boon: p.flag("Boon"),
        host_at_eot: p.take("AtEOT").map(|a| parse_at_eot(&a)).transpose()?,
        note_counters: None,
        remember_spell: None,
        forget_on_cast: None,
    })
}

pub fn take_choose_start(p: &mut Params) -> Result<Option<StartAt>, Unsupported> {
    Ok(match p.take("StartingWith").as_deref() {
        None => None,
        Some("You") => Some(StartAt::You),
        Some("Opponent") => Some(StartAt::Opponent),
        Some(o) => return Err(bad(format!("ChooseCard 从 {o} 开始"))),
    })
}

/// `ChooseEach$ Artifact & Creature & …`、`ChooseEach$ Party`、`EachBasicType$ True`：每种类别各选一个。
/// 返回（筛选，脚本原写法）两列一一对应。
pub fn take_choose_each(p: &mut Params) -> Result<Option<(Vec<crate::card::ValidExpr>, Vec<String>)>, Unsupported> {
    let list: Vec<String> = if let Some(v) = p.take("ChooseEach") {
        match v.trim() {
            // 队伍：牧师、盗贼、战士、法师各一个（700.8）
            "Party" => ["Cleric", "Rogue", "Warrior", "Wizard"].iter().map(|s| format!("Creature.{s}")).collect(),
            v => v.split('&').map(|s| s.trim().to_string()).collect(),
        }
    } else if p.flag("EachDifferentPower") {
        // 空表＝按力量分组（effects::flow3 的 flow3_choose_each）
        return Ok(Some((vec![], vec![])));
    } else if p.flag("EachBasicType") {
        ["Plains", "Island", "Swamp", "Mountain", "Forest"].iter().map(|s| s.to_string()).collect()
    } else {
        return Ok(None);
    };
    let types = list.iter().map(|s| crate::card::ValidExpr::parse(s)).collect::<Result<Vec<_>, _>>()?;
    Ok(Some((types, list)))
}

// ---------------- 文字改变（612、613.1c） ----------------

/// 换哪一类词。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum WordKind {
    Color,
    BasicLandType,
    CreatureType,
}

/// 把脚本里的一个词换成另一个（只换当词用的地方：前后不是字母，或前面是 `non`，
/// 地类别后面可以接 `walk`；颜色词大小写两种都换）。牌名、法术力费用、颜色标识、规则说明不动（612.2）。
pub fn replace_word(text: &str, from: &str, to: &str, kind: WordKind) -> String {
    let variants: Vec<(String, String)> = match kind {
        WordKind::Color => vec![(from.to_string(), to.to_string()), (from.to_lowercase(), to.to_lowercase())],
        _ => vec![(from.to_string(), to.to_string())],
    };
    text.lines()
        .map(|line| {
            let keep = ["Name:", "ManaCost:", "Colors:", "Oracle:", "PT:", "AI:", "Loyalty:", "Defense:"].iter().any(|k| line.starts_with(k));
            if keep {
                return line.to_string();
            }
            let mut out = line.to_string();
            for (f, t) in &variants {
                out = replace_in_line(&out, f, t, kind == WordKind::BasicLandType);
            }
            out
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn replace_in_line(line: &str, from: &str, to: &str, walk: bool) -> String {
    let b = line.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    while i < line.len() {
        if line[i..].starts_with(from) {
            let before_ok = i == 0 || !b[i - 1].is_ascii_alphabetic() || line[..i].ends_with("non");
            let rest = &line[i + from.len()..];
            let after_ok = rest.is_empty() || !rest.as_bytes()[0].is_ascii_lowercase() || (walk && rest.starts_with("walk"));
            if before_ok && after_ok {
                out.push_str(to);
                i += from.len();
                continue;
            }
        }
        let ch = line[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

// ---------------- 谁能起动（602.2 的例外：「任何牌手都可以起动」） ----------------

/// 竞价从多少起。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum BidStart {
    Fixed(i32),
    /// 你先出任意一个数
    Any,
}

/// `XColor$ Black,Red`：X 能用的颜色。
pub fn x_colors(s: &str) -> Result<Vec<crate::mana::Color>, Unsupported> {
    use crate::mana::Color;
    s.split(',')
        .map(|w| {
            Ok(match w.trim() {
                "White" => Color::W,
                "Blue" => Color::U,
                "Black" => Color::B,
                "Red" => Color::R,
                "Green" => Color::G,
                o => return Color::from_symbol(o).ok_or_else(|| bad(format!("XColor {o}"))),
            })
        })
        .collect()
}

/// 节点条件里的附加写法：`ConditionManaSpent$ W U`（施放它时付过这些颜色的法术力）、
/// `ConditionPlayerDefined$ A | ConditionPlayerContains$ B`（点名的牌手里有 B）。
pub fn extra_conditions(p: &mut Params, svars: &BTreeMap<String, String>) -> Result<Vec<crate::card::ability::Condition>, Unsupported> {
    use crate::card::ability::Condition;
    use crate::card::filter::valid::Cmp;
    let mut out = Vec::new();
    if let Some(list) = p.take("ConditionManaSpent") {
        for c in list.split_whitespace() {
            let amount = crate::card::count::parse_body(&format!("Count$EachSpentToCast.{c}"), svars)?;
            out.push(Condition::Compare { amount, cmp: Cmp::Ge, n: 1 });
        }
    }
    if let Some(d) = p.take("ConditionPlayerDefined") {
        let c = p.take("ConditionPlayerContains").ok_or_else(|| bad("ConditionPlayerDefined 缺 ConditionPlayerContains"))?;
        let who = crate::card::effects::flow::parse_any_defined(&d, None, None)?;
        let valid = if c == d {
            crate::card::ValidExpr::parse("Player")?
        } else if c == "You" {
            crate::card::ValidExpr::parse("Player.You")?
        } else {
            return Err(bad(format!("ConditionPlayerContains {c}")));
        };
        out.push(Condition::DefinedCount { who, valid, cmp: Cmp::Ge, n: 1 });
    }
    Ok(out)
}

/// ChooseCard 选的几张之间的约束。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ChooseLimits {
    /// 力量各不相同（WithDifferentPowers$）
    pub different_powers: bool,
    /// 法术力值各不相同（DifferentCMC$）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub different_cmc: bool,
    /// 总力量不超过（WithTotalPower$）
    pub total_power: Option<Amount>,
    /// 每人选两次：一个自己操控的、一个不是自己操控的（ControlAndNot$）
    pub control_and_not: bool,
    /// 堆叠上的咒语不论筛选也在候选里（IncludeSpellsOnStack$，「一个咒语或永久物」）
    pub include_stack: bool,
    /// 随机选随机张数：0 到候选数之间（`Amount$ Random`）
    pub random_amount: bool,
    /// 每位牌手各自选的记进「各人选定的牌」（`ChosenMap$ True`，Caught in a Parallel Universe）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub map: bool,
}

pub fn take_choose_limits(p: &mut Params, svars: &BTreeMap<String, String>) -> Result<ChooseLimits, Unsupported> {
    Ok(ChooseLimits {
        different_powers: p.flag("WithDifferentPowers"),
        different_cmc: p.flag("DifferentCMC"),
        total_power: p.take("WithTotalPower").map(|v| Amount::parse(&v, svars)).transpose()?,
        control_and_not: p.flag("ControlAndNot"),
        include_stack: p.flag("IncludeSpellsOnStack"),
        random_amount: false,
        map: p.flag("ChosenMap"),
    })
}

/// 掷硬币的附加写法：一次掷几枚、一直掷到输、次数交给子异能、记下结果。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CoinMore {
    /// 一次掷几枚（`Amount$`）；None＝一枚
    pub amount: Option<Amount>,
    /// 一直掷到输一次为止（`FlipUntilYouLose$`，705.3 依次掷）
    pub until_lose: bool,
    /// 走赢（正）那一支前把次数存进前一个名字、走输（反）那一支前存进后一个
    pub counts: Option<(String, String)>,
    /// 把赢（true）或输的次数记成 RememberedNumber（`RememberNumber$`）
    pub remember_number: Option<bool>,
    /// 掷出反面（输）的牌手记下来（`RememberResult$`，点名 FlippedTails 取他们，ClearCoinFlips 清掉）
    pub note_tails: bool,
    /// 掷之前要先猜正反面（没写 `NoCall$`，705.2）
    pub call: bool,
}

/// 记「掷出反面」的牌手用的记号（与「记下」一件事共用一张表）。
pub const FLIPPED_TAILS: &str = "FlippedTails";

pub fn take_coin_more(p: &mut Params, svars: &BTreeMap<String, String>, no_call: bool) -> Result<CoinMore, Unsupported> {
    let amount = p.take("Amount").map(|v| Amount::parse(&v, svars)).transpose()?;
    let save = p.take("SaveNumFlipsToSVar");
    let counts = match (no_call, &amount) {
        (false, _) => Some(("Wins".to_string(), "Losses".to_string())),
        (true, Some(_)) => {
            let x = save.unwrap_or_else(|| "X".into());
            Some((x.clone(), x))
        }
        (true, None) => None,
    };
    let remember_number = match p.take("RememberNumber").as_deref() {
        None => None,
        Some(w) if w.starts_with("Win") => Some(true),
        Some(w) if w.starts_with("Loss") => Some(false),
        Some(w) => return Err(Unsupported(format!("RememberNumber {w}"))),
    };
    Ok(CoinMore { amount, until_lose: p.flag("FlipUntilYouLose"), counts, remember_number, note_tails: p.flag("RememberResult"), call: !no_call })
}

/// 掷骰的另两种取值。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct RollMore {
    /// 按掷出的最高点数而不是总和查结果（UseHighestRoll$）
    pub highest: bool,
    /// 点名的每位牌手各掷一次，记住掷得最高的（RememberHighestPlayer$）
    pub remember_highest_player: bool,
    /// 每颗骰子各按自己的点数查一次结果（SubsForEach$）
    pub each: bool,
    /// 掷出了一样的就存 Doubles＝1（NoteDoubles$）
    pub doubles: bool,
    /// 为拜访游乐设施掷骰（ToVisitYourAttractions$）
    pub to_visit_attractions: bool,
    /// 取两颗骰子点数之差（UseDifferenceBetweenRolls$，Hard Hat Area）
    pub use_difference: bool,
}
