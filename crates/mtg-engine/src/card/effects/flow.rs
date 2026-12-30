//! 选择、记忆、控制流一族效果的中间表示与编译。
//!
//! 这些效果都挂在 [`Effect::Flow`] 底下，自成一族：结算时要么向牌手要个选择、要么把东西记到来源名下、
//! 要么把子异能的节点就地展开进正在结算的那串节点里（分支、重复、选项、掷骰）。
//! 执行在 `crate::effects`。

use std::collections::BTreeMap;

use serde::Serialize;

use crate::card::ability::{self, parse_defined, Ability, Amount, Condition, Defined, Effect, Node, TargetSlot, Who};
use crate::card::replacement::{ReplAction, ReplacementDef};
use crate::card::script::Params;
use crate::card::statics::StaticAbility;
use crate::card::trigger::TriggerDef;
use crate::card::filter::valid::{Cmp, ValidExpr};
use crate::card::{CounterKind, Unsupported};
use crate::mana::Color;
use crate::ids::PlayerId;
use crate::state::{Target, Zone};

/// 记在来源名下的东西（`Defined$ Remembered` 之类）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum MemRef {
    Remembered,
    /// `DirectRemembered`：来源记住的；来源已经把记住的清空了（亡者之舞离场时先清记忆、延迟触发后结算），
    /// 就照延迟触发登记那一刻记下的算
    DirectRemembered,
    Imprinted,
    ChosenCard,
    ChosenPlayer,
    /// 延迟／立即触发创建时记下的
    TriggerRemembered,
    /// 效果对象的来源（EffectSource）
    EffectSource,
    /// 正在结算的这一项的全部目标（数值里的 `Targeted$…`）
    Targeted,
    /// 效果的 `Defined$ Targeted`、前面不止一个目标位：Forge 指整串异能的全部目标位（十全十美「消灭目标神器、目标生物……」），
    /// 各目标位上仍合法的才算（608.2b）
    AllSlots,
    /// 这些对象的操控者／拥有者
    Controller(Box<MemRef>),
    Owner(Box<MemRef>),
    /// 符合条件的牌手（`Player.IsRemembered`）
    Players(ValidExpr),
    /// 某个目标位上的目标（只能点名的地方用，如伤害来源）
    Slot(usize),
    /// 你的牌库顶那张
    TopOfLibrary,
    /// 你的牌库顶三分之一（`true`＝舍去，默认进位）
    TopThirdOfLibrary(bool),
    /// 付费时牺牲／弃掉的牌
    Sacrificed,
    DiscardedCost,
    /// 作为费用注视（展示或指认）的牌（`RevealedCards`，Behold）
    BeheldCost,
}

/// 筛选条件里看记忆的属性（`Card.IsRemembered`、`Creature.ChosenType`……）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum MemProp {
    IsRemembered,
    IsImprinted,
    IsChosenCard,
    IsTriggerRemembered,
    /// 有来源选过的类别
    ChosenType,
    /// 有来源「记下」过的类别（ChooseType 的 Note$）
    NotedType,
    /// 有来源选过的颜色
    ChosenColor,
    /// 叫这个名字（NameCard 叫的）
    NamedCard,
    /// 叫这个名字的是来源记住的那位牌手（每位牌手各说一个牌名之后逐位处理）
    NamedByRememberedPlayer,
    /// 就是效果对象的来源
    EffectSource,
    /// 由来源选的牌手操控
    ChosenCtrl,
    /// 由来源记住的某位牌手操控
    RememberedPlayerCtrl,
    /// 牌手：就是来源选的牌手
    ChosenPlayer,
    /// 这张牌进场时选的是这一项（SetChosenMode，攻城战一类）
    ChosenMode(String),
    /// 法术力值的奇偶是（`true`：不是）来源选的那种
    ChosenParity(bool),
}

/// 选好的东西存到哪。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Store {
    Chosen,
    Remember,
    Imprint,
    /// 从记住的里去掉
    Forget,
}

/// Remember 节点记什么。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum RememberWhat {
    /// 换过区的牌（新对象）
    Changed,
    /// 换进这个区的牌（新对象）：挖掘只记挑中的那部分
    ChangedTo(Zone),
    /// 挖掘挑中的牌（新对象）：挑中的和剩下的去同一区（旋林共生「挑中的放顶、其余放底」都进牌库），按区分不开
    DigChosen,
    /// 换区前的样子（最后已知信息）
    ChangedLki,
    Discarded,
    Tokens,
    /// 「产生……。当你如此作时」（RememberOriginalTokens$）：只记原本要产生的那几种、至多原本的数量。
    /// 替代效果多产生的不算（学院制造工人另给的线索和食品、双倍季节多出来的那个），反身触发只按这件事本身触发（603.12a）
    OriginalTokens { scripts: Vec<String>, amount: Amount },
    Damaged,
    Drawn,
    Tapped,
    Countered,
    /// 点名或目标位上的对象
    Objects(Who),
    /// 群体效果「记住所有对象」：换了区的（最后已知信息），加上做完后仍符合条件、留在战场上的（不灭的）
    ChangedLkiAndStayed(crate::card::ValidExpr),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RememberOp {
    pub what: RememberWhat,
    pub store: Store,
    /// 记之前先清掉原来记住的（ForgetOtherRemembered）
    pub clear_first: bool,
    /// 后面还有同一效果的「记下来」：换区事件留给它们，这一条不取走
    pub keep_events: bool,
    /// 记到这些对象身上，不记在来源上（Animate 的 `RememberObjects$`／`ImprintCards$`：Forge 记在被改的那张上：
    /// 魔术师马西莫放逐的瞬间压印在进场的那只生物身上，它造成战斗伤害时复制的就是自己那张）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub onto: Option<crate::card::Who>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CleanupOp {
    pub remembered: bool,
    pub imprinted: bool,
    pub chosen_card: bool,
    pub chosen_player: bool,
    pub named: bool,
    pub chosen_type: bool,
    pub chosen_color: bool,
    pub trigger_remembered: bool,
    /// 只忘掉这些（ForgetDefined）
    pub forget: Option<Who>,
    /// 清掉「掷出反面」的记录（ClearCoinFlips$）
    pub coin_flips: bool,
}



/// 说出牌名的候选范围（问题里仍不列候选：约束写进筛选条件，按牌名校验）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct NameFrom {
    /// 从这几个牌名里选（`ChooseFromList$`）；这些牌随本牌一起读入，之后可以按牌名造出复制品
    pub list: Vec<String>,
    /// 从点名的牌的名字里选（`ChooseFromDefinedCards$`）
    pub defined: Option<Who>,
    /// 不能选这个来源选过的（`ExcludeChosen$`）；选过的都留着
    pub exclude_chosen: bool,
}

/// `Effect`：在命令区造一个带静态能力／触发／替代的效果对象。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EffectSpec {
    pub name: Option<String>,
    pub statics: Vec<StaticAbility>,
    pub triggers: Vec<TriggerDef>,
    pub replacements: Vec<ReplacementDef>,
    pub duration: crate::card::duration::Duration,
    pub remember: Vec<Who>,
    pub imprint: Option<Who>,
    /// 记住的对象离开这些区时，整个效果结束（ExileOnMoved）
    pub exile_on_moved: Option<Vec<Zone>>,
    /// 记住的对象离开这些区时忘掉它，都忘光了效果结束（ForgetOnMoved）
    pub forget_on_moved: Option<Vec<Zone>>,
    pub owner: Option<Who>,
    pub chosen_number: Option<Amount>,
    /// 这位牌手已经有同名效果就不再造（Unique）
    pub unique: bool,
    /// 第三轮补的附加项（card/effects/flow_rare.rs）
    pub more: crate::card::effects::flow_rare::EffectMore,
}

/// 反身触发（603.12）的附加项。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ImmediateExtra {
    /// 「你可以」：放上堆叠前问（`OptionalDecider$ You`）
    pub optional: bool,
    /// 触发几次时，每次只记住记下的那些里的一个（`RememberEach$`）
    pub each: bool,
    /// 要触发的正是正在读的这条异能（Discord「再来一次」）：读到第二层先不展开，触发时再按原文读
    pub lazy: Option<Box<LazyBody>>,
    /// 记下的是离场前最后的样子（`RememberObjects$ RememberedLKI`／`…LKICopy`）：刚离开战场的换成离场前的对象（608.2h）
    pub lki: bool,
}

/// 触发时才读的异能原文。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LazyBody {
    pub body: String,
    pub svars: BTreeMap<String, String>,
}

thread_local! {
    /// 正在展开的反身触发异能原文（防自己触发自己时无限展开）
    static IMMEDIATE_OPEN: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// 延迟触发（603.7）：结算时登记，下次事件匹配时触发一次。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DelayedSpec {
    pub trigger: TriggerDef,
    pub remember: Vec<Who>,
    /// 只在本回合内触发
    pub this_turn: bool,
    /// 从下一回合起才触发
    pub next_turn: bool,
    /// 只管这些牌手（「那位牌手的下一个维持开始时」，`DelayedTriggerDefinedPlayer$ Targeted`）：造它时就定下
    pub players: Option<Who>,
    /// 造它时记下的数（`RememberNumber$`：来源记下的那个数），触发里 `TriggerRememberAmount` 取它
    pub amount: Option<Amount>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum RepeatOver {
    Players(ValidExpr),
    /// 符合条件的牌（在这些区里）
    Cards { valid: ValidExpr, zones: Vec<Zone> },
    Defined(Who),
    /// 这些对象身上的每种牌类别（RepeatTypesFrom$）：每轮把那种类别记成「选过的类别」
    Types(Who),
    /// 堆叠上符合的咒语与异能（RepeatSpellAbilities$）：咒语记它的牌，异能记它的替身（crate::filter::stack）
    Stack(Vec<crate::card::slot::StackKind>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum TypeKind {
    Creature,
    Card,
    BasicLand,
    Land,
    Planeswalker,
    NonbasicLand,
    Letter,
}

/// 「记下」的类别存在来源记忆 stored 里的名字前缀（值无意义，当集合用）。
pub const NOTED_TYPE: &str = "\u{1}NotedType:";

/// 选类别的候选从哪来、选完怎么记。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct TypeMore {
    /// 只能选这位牌手套牌里的牌带的生物类别（`CreatureInTargetedDeck`）
    pub in_deck_of: Option<Who>,
    /// 只能选点名的这些牌共有的牌类别（`Shared` ＋ `TypesFromDefined$`）
    pub shared_by: Option<Who>,
    /// 只能选这位牌手牌库里最多的生物类别（`MostPrevalentInDefinedZone$ ChosenPlayer_Library`）
    pub most_in_library_of: Option<Who>,
    /// 只能选点名的牌带着的生物类别（`Type$ Creature | TypesFromDefined$ …`）
    pub types_of: Option<Who>,
    /// 选完还「记下」它（`Note$`）；`not_noted`：不能选记下过的（`ChooseNoted$`）
    pub note: bool,
    pub not_noted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ChooseCardSpec {
    pub chooser: Who,
    pub zones: Vec<Zone>,
    pub valid: Option<ValidExpr>,
    pub defined: Option<Who>,
    pub amount: Amount,
    pub min: Option<Amount>,
    pub mandatory: bool,
    pub random: bool,
    pub controlled_by_chooser: bool,
    /// 只从选的人左手边（true）／右手边（false）那位牌手操控的里面选（`ControlledByPlayer$ Left/Right`）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub neighbor: Option<bool>,
    pub target_controls: bool,
    pub store: Store,
    /// 每位牌手依次选时从谁开始（StartingWith$，card/effects/flow_rare.rs）
    pub start: Option<crate::card::effects::flow_rare::StartAt>,
    /// 选的几张之间的约束（力量各不相同、总力量不超过……），card/effects/flow_rare.rs
    pub limits: crate::card::effects::flow_rare::ChooseLimits,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DigUntilSpec {
    pub who: Who,
    pub valid: ValidExpr,
    pub amount: Amount,
    pub found_to: Zone,
    pub revealed_to: Zone,
    pub revealed_bottom: bool,
    pub revealed_random: bool,
    pub shuffle: bool,
    pub remember_found: Option<Store>,
    pub remember_revealed: bool,
    pub found_tapped: bool,
    /// 第三轮补的附加项（card/effects/flow_rare.rs）
    pub more: crate::card::effects::flow_rare::DigUntilMore,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum FlowEffect {
    /// 从这里开始记事件，给紧跟着的 Remember 用
    Mark,
    Remember(RememberOp),
    Cleanup(CleanupOp),
    CreateEffect(Box<EffectSpec>),
    Delayed(Box<DelayedSpec>),
    /// `amount`：`RememberSVarAmount$` 记下的数（触发里 `TriggerRememberAmount` 取它）；`times`：触发几次（TriggerAmount$）
    Immediate { ability: Box<Ability>, remember: Vec<Who>, amount: Option<Amount>, times: Option<Amount>, extra: ImmediateExtra },
    Branch { cond: Condition, then: Vec<Node>, els: Vec<Node> },
    /// `offer`：每次只随机亮出这么多项供选（`NumRandomChoices$`，Davriel 的提议与条件）
    GenericChoice { chooser: Who, choices: Vec<Vec<Node>>, random: bool, remember_chooser: bool, offer: Option<u32> },
    /// `from_votes`：每一轮先把这一个得的票数存成 `Votes`（AmountFromVotes$）
    RepeatEach { over: RepeatOver, body: Vec<Node>, imprint: bool, optional_each: bool, clear_first: bool, order: Option<Box<crate::card::effects::flow_rare::RepeatOrder>>, from_votes: bool },
    /// 至少做一次；之后每轮查 `until`（全都成立才继续）、问要不要再来，做满 `count` 次为止
    /// `decider`：「要不要再来」由谁决定（RepeatOptionalDecider$）；空＝操控者
    Repeat { count: Option<Amount>, body: Vec<Node>, optional: bool, until: Vec<Condition>, decider: Option<Who> },
    // 以下是结算时展开出来的，脚本里没有
    /// 对一个对象做一轮：先把它放进记忆，做完拿出来；`ask` 有值就先问他要不要做
    Iterate { t: Target, imprint: bool, body: Vec<Node>, ask: Option<PlayerId> },
    IterEnd { t: Target, imprint: bool },
    /// Repeat 的下一轮（已经做了 `done` 次）
    RepeatAgain { max: Option<i32>, done: u32, body: Vec<Node>, optional: bool, until: Vec<Condition>, decider: Option<Who> },
    /// GenericChoice 里某一位牌手的那次选择
    /// `allowed`：只能从这几项（下标）里选；None＝全部
    ChoiceFor { player: PlayerId, choices: Vec<Vec<Node>>, random: bool, remember_chooser: bool, allowed: Option<Vec<usize>> },
    ChooseCard(Box<ChooseCardSpec>),
    /// `second`：选的是第二个类别（ChooseType2$，记在第一个之后）
    ChooseType { chooser: Who, kind: TypeKind, valid: Vec<String>, invalid: Vec<String>, random: bool, second: bool, more: Option<Box<TypeMore>> },
    /// 选 `min..=count` 种颜色（「一种或多种」OrColors$、「至多两种」UpTo$）；`from_hand`：只能选你手上符合的牌带的颜色（ColorsFrom$ ValidHand）
    ChooseColor { chooser: Who, options: Vec<Color>, count: u32, random: bool, min: u32, from_hand: Option<ValidExpr> },
    /// `then`：(选到了就做, 没人可选就做)（ChooseSubAbility$／CantChooseSubAbility$）
    ChoosePlayer { chooser: Who, valid: ValidExpr, random: bool, store: Store, then: Option<Box<(Vec<Node>, Vec<Node>)>> },
    ChooseNumber { chooser: Who, min: Amount, max: Amount, random: bool },
    ChooseSource { chooser: Who, valid: ValidExpr, store: Store },
    /// `from`：只能说出其中的牌名（固定的几个、点名的牌的名字、还没选过的）
    NameCard { chooser: Who, valid: Option<ValidExpr>, random: bool, from: Option<Box<NameFrom>> },
    FlipCoin { flipper: Who, win: Vec<Node>, lose: Vec<Node>, more: Box<crate::card::effects::flow_rare::CoinMore> },
    /// `more`：用最高的一个骰而不是总和、每位牌手各掷记住最高的（card/effects/flow_rare.rs）
    RollDice { roller: Who, sides: i32, amount: Amount, results: Vec<(i32, i32, Vec<Node>)>, store: Option<String>, modifier: Option<Amount>, more: crate::card::effects::flow_rare::RollMore },
    /// `starting`：亮出之后效果的操控者成为先手（起手牌效果，第 1 回合开始前）
    Reveal { who: Who, valid: Option<ValidExpr>, count: Amount, random: bool, any_number: bool, defined: Option<Who>, remember: Option<Store>, starting: bool },
    /// `look`：只有效果的操控者看（「检视目标牌手的手牌」），不是亮给所有人；`remember_player`：记住亮手的牌手
    /// `only`：只亮／只看其中这类牌（`RevealType$ Creature`，Slayer's Bounty）
    RevealHand { who: Who, remember: Option<Store>, look: bool, remember_player: bool, only: Option<ValidExpr> },
    /// `who` 是谁的牌库（可以好几位，各看各的）；`looker` 是谁看（None＝效果的操控者；`no_peek` 时没人私下看）
    Peek { who: Who, amount: Amount, reveal_valid: Option<ValidExpr>, no_reveal: bool, optional: bool, remember_revealed: Option<Store>, remember_peeked: bool, looker: Option<Who>, no_peek: bool },
    Shuffle { who: Who },
    TapOrUntap { who: Who },
    DigUntil(Box<DigUntilSpec>),
    /// `remember`：把放了指示物的军队记下来（「你集结的军队」）
    Amass { subtype: String, amount: Amount, remember: bool },
    Explore { who: Who },
    Connive { who: Who, amount: Amount },
    Proliferate { amount: Amount },
    MultiplyCounter { who: Who, kind: Option<CounterKind>, factor: Amount },
    /// kind 为空＝任意种类（Any）或全部种类（all）；amount 为空＝全部
    RemoveCounter { who: Who, kind: Option<CounterKind>, all_kinds: bool, amount: Option<Amount> },
    SetLife { who: Who, amount: Amount },
    LosesGame { who: Who },
    WinsGame { who: Who },
    StoreSVar { name: String, value: Amount },
    /// 第三轮补的效果（card/effects/flow_rare.rs）
    X(Box<crate::card::effects::flow_rare::Flow3>),
}

impl FlowEffect {
    /// 结算中途要问人（替代效果里不能出现）。
    pub fn needs_decisions(&self) -> bool {
        use FlowEffect::*;
        match self {
            ChooseCard(_) | ChooseType { .. } | ChooseColor { .. } | ChoosePlayer { .. } | ChooseNumber { .. } | ChooseSource { .. } | NameCard { .. } | GenericChoice { .. } => true,
            Reveal { any_number, valid, .. } => *any_number || valid.is_some(),
            DigUntil(d) => d.more.optional_found,
            Peek { optional, .. } => *optional,
            TapOrUntap { .. } | Explore { .. } | Connive { .. } | Proliferate { .. } => true,
            RemoveCounter { kind: None, all_kinds: false, .. } => true,
            // 重复体里要问人的（「探险，然后再探险一次」每次都要问留顶还是进坟场）也算
            Repeat { optional, body, .. } | RepeatAgain { optional, body, .. } => *optional || nodes_need(body),
            ChoiceFor { .. } => true,
            Iterate { ask, body, .. } => ask.is_some() || nodes_need(body),
            RepeatEach { optional_each, body, order, .. } => *optional_each || nodes_need(body) || order.as_ref().is_some_and(|o| o.chooser.is_some()),
            Branch { then, els, .. } => nodes_need(then) || nodes_need(els),
            FlipCoin { win, lose, .. } => nodes_need(win) || nodes_need(lose),
            RollDice { results, .. } => results.iter().any(|r| nodes_need(&r.2)),
            X(f) => f.needs_decisions() || f.nested_nodes().into_iter().any(|ns| nodes_need(ns)),
            _ => false,
        }
    }

    /// 模式拼接时目标位下标整体后移。
    pub fn shift(&mut self, offset: usize) {
        let fix = |w: &mut Who| {
            if let Who::Slot(i) = w {
                *i += offset;
            }
        };
        let fix_nodes = |ns: &mut Vec<Node>| {
            for n in ns.iter_mut() {
                *n = n.shifted(offset);
            }
        };
        use FlowEffect::*;
        match self {
            Remember(RememberOp { what, onto, .. }) => {
                if let RememberWhat::Objects(w) = what {
                    fix(w)
                }
                if let Some(w) = onto.as_mut() {
                    fix(w)
                }
            }
            Cleanup(c) => {
                if let Some(w) = c.forget.as_mut() {
                    fix(w)
                }
            }
            CreateEffect(e) => {
                e.remember.iter_mut().for_each(fix);
                if let Some(w) = e.imprint.as_mut() {
                    fix(w)
                }
                if let Some(w) = e.owner.as_mut() {
                    fix(w)
                }
            }
            Delayed(d) => d.remember.iter_mut().for_each(fix),
            Immediate { remember, .. } => remember.iter_mut().for_each(fix),
            Branch { then, els, .. } => {
                fix_nodes(then);
                fix_nodes(els);
            }
            GenericChoice { chooser, choices, .. } => {
                fix(chooser);
                choices.iter_mut().for_each(fix_nodes);
            }
            RepeatEach { over, body, order, .. } => {
                if let RepeatOver::Defined(w) | RepeatOver::Types(w) = over {
                    fix(w)
                }
                if let Some(w) = order.as_mut().and_then(|o| o.chooser.as_mut()) {
                    fix(w)
                }
                fix_nodes(body);
            }
            Repeat { body, .. } | RepeatAgain { body, .. } | Iterate { body, .. } => fix_nodes(body),
            ChoiceFor { choices, .. } => choices.iter_mut().for_each(fix_nodes),
            FlipCoin { flipper, win, lose, .. } => {
                fix(flipper);
                fix_nodes(win);
                fix_nodes(lose);
            }
            RollDice { roller, results, .. } => {
                fix(roller);
                results.iter_mut().for_each(|r| fix_nodes(&mut r.2));
            }
            ChooseCard(c) => {
                fix(&mut c.chooser);
                if let Some(w) = c.defined.as_mut() {
                    fix(w)
                }
            }
            ChooseColor { chooser, .. } | ChooseNumber { chooser, .. } | ChooseSource { chooser, .. } => fix(chooser),
            ChoosePlayer { chooser, then, .. } => {
                fix(chooser);
                if let Some(t) = then.as_mut() {
                    fix_nodes(&mut t.0);
                    fix_nodes(&mut t.1);
                }
            }
            ChooseType { chooser, more, .. } => {
                fix(chooser);
                if let Some(m) = more.as_mut() {
                    for w in [&mut m.in_deck_of, &mut m.shared_by, &mut m.most_in_library_of].into_iter().flatten() {
                        fix(w);
                    }
                }
            }
            NameCard { chooser, from, .. } => {
                fix(chooser);
                if let Some(w) = from.as_mut().and_then(|f| f.defined.as_mut()) {
                    fix(w)
                }
            }
            Reveal { who, defined, .. } => {
                fix(who);
                if let Some(w) = defined.as_mut() {
                    fix(w)
                }
            }
            Peek { who, looker, .. } => {
                fix(who);
                if let Some(l) = looker {
                    fix(l);
                }
            }
            RevealHand { who, .. } | Shuffle { who } | TapOrUntap { who } | Explore { who } | Connive { who, .. } | MultiplyCounter { who, .. } | RemoveCounter { who, .. } | SetLife { who, .. } | LosesGame { who } | WinsGame { who } => fix(who),
            DigUntil(d) => {
                fix(&mut d.who);
                if let Some(w) = &mut d.more.attach_to {
                    fix(w);
                }
            }
            Mark | IterEnd { .. } | Amass { .. } | Proliferate { .. } | StoreSVar { .. } => {}
            X(f) => f.shift(offset),
        }
    }

    /// 里面带着的整条异能（造衍生物要预先读脚本）。
    pub fn nested(&self) -> Vec<&Ability> {
        use FlowEffect::*;
        match self {
            CreateEffect(e) => e
                .triggers
                .iter()
                .map(|t| &t.ability)
                .chain(e.replacements.iter().filter_map(|r| match &r.action {
                    ReplAction::Instead(a) | ReplAction::Updated(a) => Some(a),
                    _ => None,
                }))
                .collect(),
            Delayed(d) => vec![&d.trigger.ability],
            Immediate { ability, .. } => vec![ability.as_ref()],
            _ => vec![],
        }
    }

    /// 里面带着的节点串（展开执行的那些）。
    pub fn nested_nodes(&self) -> Vec<&Vec<Node>> {
        use FlowEffect::*;
        match self {
            Branch { then, els, .. } => vec![then, els],
            GenericChoice { choices, .. } | ChoiceFor { choices, .. } => choices.iter().collect(),
            RepeatEach { body, .. } | Repeat { body, .. } | RepeatAgain { body, .. } | Iterate { body, .. } => vec![body],
            FlipCoin { win, lose, .. } => vec![win, lose],
            ChoosePlayer { then: Some(t), .. } => vec![&t.0, &t.1],
            RollDice { results, .. } => results.iter().map(|r| &r.2).collect(),
            X(f) => f.nested_nodes(),
            _ => vec![],
        }
    }

    /// 衍生物脚本名（Amass 造军队）。
    pub fn token_script(&self) -> Vec<String> {
        match self {
            FlowEffect::Amass { subtype, .. } => vec![army_script(subtype)],
            // 列出的牌名随本牌读入，之后「造一张选中牌名的复制品」要用
            FlowEffect::NameCard { from: Some(f), .. } => f.list.iter().map(|n| crate::card::effects::params::card_token(n)).collect(),
            FlowEffect::X(f) => f.token_scripts(),
            _ => vec![],
        }
    }
}

/// 集结的军队衍生物脚本（b_0_0_<类别>_army）。
pub fn army_script(subtype: &str) -> String {
    format!("b_0_0_{}_army", subtype.to_lowercase())
}

fn nodes_need(ns: &[Node]) -> bool {
    ns.iter().any(|n| n.optional || Ability { slots: vec![], nodes: vec![n.clone()], modes: None }.needs_decisions())
}

// ---------------- 名字解析 ----------------

/// `Remembered`、`Imprinted`、`ChosenCard`……（`Defined$` 里的记忆引用）
pub fn parse_mem_defined(d: &str) -> Option<Defined> {
    let m = match d.trim() {
        "DirectRemembered" => MemRef::DirectRemembered,
        "Remembered" | "RememberedLKI" | "RememberedCard" | "RememberedPlayer" | "RememberedCardLKI" => MemRef::Remembered,
        "Imprinted" | "ImprintedLKI" => MemRef::Imprinted,
        "ChosenCard" | "ChosenCards" => MemRef::ChosenCard,
        "ChosenPlayer" => MemRef::ChosenPlayer,
        // 替代效果里被替代的那一批牌（奔流放逐的牌）也记在上下文的「记住的」里（crate::replacement::midway）
        "DelayTriggerRemembered" | "DelayTriggerRememberedLKI" | "TriggerRemembered" | "ReplacedCards" => MemRef::TriggerRemembered,
        "EffectSource" => MemRef::EffectSource,
        "RememberedController" => MemRef::Controller(Box::new(MemRef::Remembered)),
        "RememberedOwner" => MemRef::Owner(Box::new(MemRef::Remembered)),
        "ImprintedController" => MemRef::Controller(Box::new(MemRef::Imprinted)),
        "ImprintedOwner" => MemRef::Owner(Box::new(MemRef::Imprinted)),
        "ChosenCardController" => MemRef::Controller(Box::new(MemRef::ChosenCard)),
        "EffectSourceController" => MemRef::Controller(Box::new(MemRef::EffectSource)),
        "DelayTriggerRememberedController" => MemRef::Controller(Box::new(MemRef::TriggerRemembered)),
        "TopOfLibrary" => MemRef::TopOfLibrary,
        "TopThirdOfLibrary" => MemRef::TopThirdOfLibrary(false),
        "TopThirdOfLibraryRoundedDown" => MemRef::TopThirdOfLibrary(true),
        "Sacrificed" | "SacrificedCards" | "SacrificedLKI" => MemRef::Sacrificed,
        "Discarded" | "DiscardedCards" => MemRef::DiscardedCost,
        // 作为费用注视的牌（Behold）
        "RevealedCards" => MemRef::BeheldCost,
        other => {
            let rest = other.strip_prefix("Player.")?;
            if rest.is_empty() {
                return None;
            }
            MemRef::Players(ValidExpr::parse(other).ok()?)
        }
    };
    Some(Defined::Mem(m))
}

/// 筛选条件里的记忆属性。
pub fn parse_mem_prop(p: &str) -> Option<MemProp> {
    Some(match p {
        "IsRemembered" => MemProp::IsRemembered,
        "IsImprinted" => MemProp::IsImprinted,
        "ChosenCard" | "IsChosenCard" => MemProp::IsChosenCard,
        "IsTriggerRemembered" => MemProp::IsTriggerRemembered,
        "ChosenType" => MemProp::ChosenType,
        "NotedType" => MemProp::NotedType,
        "ChosenColor" => MemProp::ChosenColor,
        "NamedCard" => MemProp::NamedCard,
        // 咒语的名字是来源说出的（Discord）
        "NamedSpell" => MemProp::NamedCard,
        "NamedByRememberedPlayer" => MemProp::NamedByRememberedPlayer,
        "EffectSource" => MemProp::EffectSource,
        "ChosenCtrl" => MemProp::ChosenCtrl,
        "RememberedPlayerCtrl" => MemProp::RememberedPlayerCtrl,
        "Chosen" | "ChosenPlayer" => MemProp::ChosenPlayer,
        "cmcChosenEvenOdd" => MemProp::ChosenParity(false),
        "cmcNotChosenEvenOdd" => MemProp::ChosenParity(true),
        _ => match p.strip_prefix("ChosenMode") {
            Some(m) if !m.is_empty() => MemProp::ChosenMode(m.to_string()),
            _ => return None,
        },
    })
}

/// 数值、条件里的点名：记忆引用、目标（知道目标位就落到具体目标位上，不知道就是整项的全部目标），或普通点名。
pub fn parse_any_defined(d: &str, own: Option<usize>, last: Option<usize>) -> Result<Who, Unsupported> {
    if let Some(m) = parse_mem_defined(d) {
        return Ok(Who::Defined(m));
    }
    let slot = match d.trim() {
        "Targeted" | "TargetedCard" | "ThisTargetedCard" | "TargetedPlayer" | "ThisTargetedPlayer" | "TargetedLKICopy" | "TargetedObjects" => own.or(last),
        // 父异能的目标：自己也取目标时是前一个目标位
        "ParentTarget" | "ParentTargeted" => match own {
            Some(i) => i.checked_sub(1),
            None => last,
        },
        other => return parse_defined(other, None),
    };
    Ok(match slot {
        Some(i) => Who::Slot(i),
        None => Who::Defined(Defined::Mem(MemRef::Targeted)),
    })
}

/// `DamageSource$` 这类只能点名、不能是目标位的写法：目标位包成 MemRef::Slot。
pub fn parse_source(d: &str, own: Option<usize>, last: Option<usize>) -> Result<Defined, Unsupported> {
    Ok(match parse_any_defined(d, own, last)? {
        Who::Defined(x) => x,
        Who::Slot(i) => Defined::Mem(MemRef::Slot(i)),
    })
}

/// 模式拼接时，效果里数值和来源引用的目标位也要跟着后移。
pub fn shift_effect_refs(e: &mut Effect, offset: usize) {
    fn amt(a: &mut Amount, offset: usize) {
        if let Amount::Expr(x) = a {
            x.shift(offset);
        }
    }
    match e {
        Effect::DealDamage { amount, source, .. } => {
            amt(amount, offset);
            if let Some(Defined::Mem(MemRef::Slot(i))) = source {
                *i += offset;
            }
        }
        Effect::DamageAll { amount, .. } | Effect::Draw { amount, .. } | Effect::GainLife { amount, .. } | Effect::LoseLife { amount, .. } | Effect::Token { amount, .. } => amt(amount, offset),
        Effect::PutCounter { amount, .. } | Effect::PutCounterAll { amount, .. } | Effect::Discard { amount, .. } | Effect::Mill { amount, .. } | Effect::Sacrifice { amount, .. } => amt(amount, offset),
        Effect::Pump { power, toughness, .. } | Effect::PumpAll { power, toughness, .. } => {
            amt(power, offset);
            amt(toughness, offset);
        }
        _ => {}
    }
    // 群体效果筛选里落定的目标位（card/seat.rs 的 scope_all_to_target）
    let sv = crate::card::seat::shift_valid_slots;
    match e {
        Effect::DestroyAll { valid } | Effect::TapAll { valid } | Effect::UntapAll { valid } | Effect::PumpAll { valid, .. } | Effect::PutCounterAll { valid, .. } => sv(valid, offset),
        Effect::DamageAll { cards: Some(v), .. } => sv(v, offset),
        Effect::Tail(t) => {
            if let crate::card::effects::misc::TailEffect::Animate(a) = t.as_mut() {
                if let Some(v) = a.all.as_mut() {
                    sv(v, offset);
                }
            }
        }
        Effect::Obj(o) => {
            if let crate::effects::objects::ObjEffect::AnimateAll { valid, .. } = o.as_mut() {
                sv(valid, offset);
            }
        }
        _ => {}
    }
}

// ---------------- 编译 ----------------

/// 这一族管的效果名。
pub fn handles(api: &str) -> bool {
    matches!(
        api,
        "Effect"
            | "DelayedTrigger"
            | "ImmediateTrigger"
            | "Branch"
            | "GenericChoice"
            | "RepeatEach"
            | "Repeat"
            | "ChooseCard"
            | "ChooseType"
            | "ChooseColor"
            | "ChoosePlayer"
            | "ChooseNumber"
            | "ChooseSource"
            | "NameCard"
            | "FlipCoin"
            | "RollDice"
            | "Reveal"
            | "RevealHand"
            | "PeekAndReveal"
            | "Shuffle"
            | "TapOrUntap"
            | "DigUntil"
            | "Investigate"
            | "Amass"
            | "Explore"
            | "Connive"
            | "Proliferate"
            | "MultiplyCounter"
            | "RemoveCounter"
            | "SetLife"
            | "LosesGame"
            | "WinsGame"
            | "StoreSVar"
            | "Cleanup"
    ) || crate::card::effects::flow_rare::handles(api)
}

/// 挂在普通效果上的「记下来」参数：编译成紧跟其后的 Remember 节点。
pub fn take_remember(p: &mut Params, api: &str, svars: &BTreeMap<String, String>, own_slot: Option<usize>, last_slot: Option<usize>) -> Result<Vec<RememberOp>, Unsupported> {
    if handles(api) {
        return Ok(vec![]);
    }
    let mut out = Vec::new();
    let clear_first = p.flag("ForgetOtherRemembered");
    let mut push = |what: RememberWhat, store: Store| out.push(RememberOp { what, store, clear_first, keep_events: false, onto: None });
    // 挖掘「记住换过区的」只记挑中进第一去处的（Forge DigEffect remZone1）：剩下放回牌库底的也换了区，不算
    //（拓展狱界「少放几张地就增殖几次」原先把放底的也数进去，一次都不增殖）
    let changed = if api == "Dig" {
        let to = crate::card::effects::misc::parse_zone(p.peek("DestinationZone").unwrap_or("Hand"))?;
        let rest = crate::card::effects::misc::parse_zone(p.peek("DestinationZone2").unwrap_or("Library"))?;
        if to != rest { RememberWhat::ChangedTo(to) } else { RememberWhat::DigChosen }
    } else {
        RememberWhat::Changed
    };
    if p.flag("RememberChanged") {
        push(changed.clone(), Store::Remember);
    }
    if p.flag("RememberLKI") {
        push(RememberWhat::ChangedLki, Store::Remember);
    }
    if api == "ChangeZone" || api == "Dig" {
        if p.flag("Imprint") {
            push(changed, Store::Imprint);
        }
    }
    if p.flag("ForgetChanged") {
        push(RememberWhat::ChangedLki, Store::Forget);
    }
    for key in ["RememberDestroyed", "RememberSacrificed", "RememberMilled"] {
        if p.flag(key) {
            push(RememberWhat::Changed, Store::Remember);
        }
    }
    // 群体消灭「记住所有对象」：被消灭的记最后已知信息，没被消灭掉的（不灭）也记（之后按总力量算伤害）
    if api == "DestroyAll" && p.peek("RememberAllObjects").is_some() {
        p.take("RememberAllObjects");
        let valid = p.peek("ValidCards").map(crate::card::ValidExpr::parse).transpose()?.unwrap_or_else(|| crate::card::ValidExpr::parse("Permanent").expect("固定写法"));
        push(RememberWhat::ChangedLkiAndStayed(valid), Store::Remember);
    }
    if p.flag("RememberCountered") {
        push(RememberWhat::Countered, Store::Remember);
    }
    if p.flag("RememberDiscarded") {
        push(RememberWhat::Discarded, Store::Remember);
    }
    if p.flag("RememberTokens") {
        push(RememberWhat::Tokens, Store::Remember);
    }
    if api == "Token" && p.flag("RememberOriginalTokens") {
        let scripts = p.peek("TokenScript").unwrap_or_default().split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        let amount = p.peek("TokenAmount").map(|v| Amount::parse_at(v, svars, own_slot, last_slot)).transpose()?.unwrap_or(Amount::Fixed(1));
        push(RememberWhat::OriginalTokens { scripts, amount }, Store::Remember);
    }
    if p.flag("ImprintTokens") {
        push(RememberWhat::Tokens, Store::Imprint);
    }
    if p.flag("RememberDamaged") {
        push(RememberWhat::Damaged, Store::Remember);
    }
    if p.flag("RememberDrawn") {
        push(RememberWhat::Drawn, Store::Remember);
    }
    if p.flag("RememberTapped") {
        push(RememberWhat::Tapped, Store::Remember);
    }
    let slot = own_slot.or(last_slot);
    if p.flag("RememberTargets") {
        let i = slot.ok_or_else(|| Unsupported("RememberTargets 但没有目标".into()))?;
        push(RememberWhat::Objects(Who::Slot(i)), Store::Remember);
    }
    // Animate 记的是被改的那些（Forge AnimateEffect：gameCard.addRemembered／addImprintedCards）
    let animated = match api {
        "Animate" => Some(match own_slot {
            Some(i) => crate::card::Who::Slot(i),
            None => parse_defined(p.peek("Defined").unwrap_or("Self"), slot)?,
        }),
        _ => None,
    };
    for (key, store) in [("RememberObjects", Store::Remember), ("ImprintCards", Store::Imprint), ("ForgetObjects", Store::Forget)] {
        if let Some(d) = p.take(key) {
            for part in d.split('&') {
                let onto = if store == Store::Forget { None } else { animated.clone() };
                out.push(RememberOp { what: RememberWhat::Objects(parse_defined(part.trim(), slot)?), store, clear_first, keep_events: false, onto });
            }
        }
    }
    // 同一个效果挂了好几条「记下来」（RememberLKI$ 加 Imprint$：尼科放逐的生物既记住又烙印）：
    // 换区事件只有最后一条取走，前面的只看不拿，否则第二条什么都记不到
    let n = out.len();
    for op in out.iter_mut().take(n.saturating_sub(1)) {
        op.keep_events = true;
    }
    Ok(out)
}

fn plain(effect: Effect) -> Node {
    Node { effect, condition: None, optional: false }
}

pub fn flow_node(f: FlowEffect) -> Node {
    plain(Effect::Flow(Box::new(f)))
}

/// 编译一串子异能（分支、选项、重复的身体）：看得见父异能的目标位，但自己不许再取目标。
pub(crate) fn nested(name: &str, svars: &BTreeMap<String, String>, parent: &[TargetSlot], depth: usize) -> Result<Vec<Node>, Unsupported> {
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

/// 同 [`nested`]，但允许子异能自己取目标（随机选出一项再选它的目标）：目标位接在父异能的后面，
/// 返回的节点最前面多一个「结算到这里再选这些目标」。
pub(crate) fn nested_with_own_targets(name: &str, svars: &BTreeMap<String, String>, parent: &[TargetSlot], depth: usize) -> Result<Vec<Node>, Unsupported> {
    let line = svars.get(name.trim()).ok_or_else(|| Unsupported(format!("找不到子异能 {name}")))?;
    let mut sub = Ability { slots: parent.to_vec(), ..Ability::default() };
    ability::compile_into(line, svars, &mut sub, depth + 1)?;
    if sub.modes.is_some() {
        return Err(Unsupported("子异能自己取目标又带模式".into()));
    }
    let extra: Vec<TargetSlot> = sub.slots[parent.len()..].to_vec();
    let mut nodes = sub.nodes;
    if !extra.is_empty() {
        nodes.insert(0, flow_node(FlowEffect::X(Box::new(crate::card::effects::flow_rare::Flow3::OwnTargets(extra)))));
    }
    Ok(nodes)
}

fn opt_nested(p: &mut Params, key: &str, svars: &BTreeMap<String, String>, parent: &[TargetSlot], depth: usize) -> Result<Vec<Node>, Unsupported> {
    match p.take(key) {
        Some(n) => nested(&n, svars, parent, depth),
        None => Ok(vec![]),
    }
}

fn zones(s: &str) -> Result<Vec<Zone>, Unsupported> {
    s.split(',').map(|z| parse_zone_any(z.trim())).collect()
}

fn parse_zone_any(z: &str) -> Result<Zone, Unsupported> {
    Ok(match z {
        "Battlefield" => Zone::Battlefield,
        "Hand" => Zone::Hand,
        "Graveyard" => Zone::Graveyard,
        "Library" => Zone::Library,
        "Exile" => Zone::Exile,
        "Stack" => Zone::Stack,
        "Command" => Zone::Command,
        "Sideboard" => Zone::Sideboard,
        // 游戏外（MakeCard Zone$ None 召现的牌）
        "None" => Zone::Gone,
        z => return Err(Unsupported(format!("区域 {z}"))),
    })
}

pub(crate) fn parse_color_word(s: &str) -> Result<Color, Unsupported> {
    Ok(match s.trim().to_ascii_lowercase().as_str() {
        "white" => Color::W,
        "blue" => Color::U,
        "black" => Color::B,
        "red" => Color::R,
        "green" => Color::G,
        o => return Err(Unsupported(format!("颜色 {o}"))),
    })
}

/// 编译这一族的一个效果。`ab` 是正在编的那条异能（看它已有的目标位）。
pub fn compile(api: &str, p: &mut Params, svars: &BTreeMap<String, String>, ab: &Ability, own_slot: Option<usize>, last_slot: Option<usize>, depth: usize) -> Result<Effect, Unsupported> {
    let amount = |p: &mut Params, key: &str, default: i32| -> Result<Amount, Unsupported> {
        match p.take(key) {
            Some(v) => Amount::parse(&v, svars),
            None => Ok(Amount::Fixed(default)),
        }
    };
    // 以牌为目标的（「目标永久物获得反你所选颜色的保护」）：做选择、掷骰的缺省是你，不是那个目标
    let card_slot = own_slot.is_some_and(|i| !ab.slots[i].valid.is_players_only());
    let who = |p: &mut Params, key: &str, default: Option<Defined>| -> Result<Who, Unsupported> {
        let you = matches!(default, Some(Defined::You));
        if let Some(i) = own_slot.filter(|_| !(card_slot && you)) {
            return Ok(Who::Slot(i));
        }
        match p.take(key) {
            Some(d) => parse_defined(&d, own_slot.or(last_slot)),
            None => default.map(Who::Defined).ok_or_else(|| Unsupported(format!("{api} 没有作用对象"))),
        }
    };
    if crate::card::effects::flow_rare::handles(api) {
        return crate::card::effects::flow_rare::compile(api, p, svars, ab, own_slot, last_slot, depth);
    }
    let slots = &ab.slots[..];
    // 只给界面看的提示文字
    for k in ["ChoiceTitle", "ChoiceDesc", "ValidDescription", "ValidDesc", "ListTitle", "ChoiceTitleAppend", "RevealTitle", "ChoicePrompt"] {
        p.take(k);
    }
    // Raging River：左右两堆（效果对象、记住的对象、动画堆叠……全在一张牌里，规则层直接做）
    if api == "RepeatEach" && svars.values().any(|v| v.contains("Raging River Left")) {
        for k in ["RepeatPlayers", "RepeatSubAbility", "SubAbility", "StackDescription", "SpellDescription"] {
            p.take(k);
        }
        return Ok(crate::card::effects::misc::tail(crate::card::effects::misc::TailEffect::RagingRiver));
    }
    // 每位牌手轮流付生命、直到没人付，付多少得多少个衍生物（Plague of Vermin 的写法）
    if api == "Repeat" && svars.values().any(|v| v.contains("Type$ AdditiveForEach")) && svars.values().any(|v| v.contains("DB$ Token") && v.contains("LifePaidAmount")) {
        let script = svars.values().find(|v| v.contains("DB$ Token") && v.contains("LifePaidAmount")).and_then(|v| v.split('|').find_map(|f| f.trim().strip_prefix("TokenScript$ ")).map(|s| s.trim().to_string())).ok_or_else(|| Unsupported("Repeat 的衍生物".into()))?;
        for k in ["RepeatSubAbility", "RepeatCheckSVar", "RepeatSVarCompare", "SubAbility", "StackDescription", "SpellDescription"] {
            p.take(k);
        }
        return Ok(crate::card::effects::misc::tail(crate::card::effects::misc::TailEffect::PayLifeTokens { script }));
    }
    let f = match api {
        "Cleanup" => {
            let mut c = CleanupOp {
                remembered: p.flag("ClearRemembered"),
                imprinted: p.flag("ClearImprinted"),
                chosen_card: p.flag("ClearChosenCard"),
                chosen_player: p.flag("ClearChosenPlayer"),
                named: p.flag("ClearNamedCard"),
                chosen_type: p.flag("ClearChosenType"),
                chosen_color: p.flag("ClearChosenColor"),
                trigger_remembered: p.flag("ClearTriggered"),
                forget: None,
                coin_flips: p.flag("ClearCoinFlips"),
            };
            // Log 只是把记住的写进日志
            p.take("Log");
            if let Some(d) = p.take("ForgetDefined") {
                c.forget = Some(parse_defined(&d, last_slot)?);
            }
            FlowEffect::Cleanup(c)
        }
        "Effect" => {
            let mut statics = Vec::new();
            for name in p.take("StaticAbilities").iter().flat_map(|s| s.split(',').map(str::trim).map(String::from).collect::<Vec<_>>()) {
                // 脚本多写了一个不存在的名字（和平谈判）：Forge 当作没有，这里也一样
                let Some(line) = svars.get(&name) else { continue };
                // 效果对象的静态能力都在命令区起作用
                let line = line.replace("| EffectZone$ Command", "");
                statics.extend(StaticAbility::compile(&line, svars)?);
            }
            let mut triggers = Vec::new();
            for name in p.take("Triggers").iter().flat_map(|s| s.split(',').map(str::trim).map(String::from).collect::<Vec<_>>()) {
                let line = svars.get(&name).ok_or_else(|| Unsupported(format!("找不到 {name}")))?;
                let mut t = TriggerDef::compile(&normalize_trigger(line), svars)?;
                t.zones = vec![Zone::Command];
                triggers.push(t);
            }
            let mut replacements = Vec::new();
            for name in p.take("ReplacementEffects").iter().flat_map(|s| s.split(',').map(str::trim).map(String::from).collect::<Vec<_>>()) {
                let line = svars.get(&name).ok_or_else(|| Unsupported(format!("找不到 {name}")))?;
                let mut r = ReplacementDef::compile(line, svars)?;
                r.zones = vec![Zone::Command];
                replacements.push(r);
            }
            let duration = match p.take("Duration") {
                None => crate::card::duration::Duration::EndOfTurn,
                Some(d) => crate::card::duration::Duration::parse(&d)?,
            };
            let mut remember = Vec::new();
            if let Some(d) = p.take("RememberObjects") {
                for part in d.split('&') {
                    remember.push(crate::card::filter::players_defined::defined_or_all_targets(part.trim(), own_slot.or(last_slot))?);
                }
            }
            // 记下最后已知信息：换区即新对象（400.7），记住的旧编号本身就是它离开前的样子
            if let Some(d) = p.take("RememberLKI") {
                remember.push(crate::card::filter::players_defined::defined_or_all_targets(d.trim(), own_slot.or(last_slot))?);
            }
            let imprint = p.take("ImprintCards").map(|d| parse_defined(&d, own_slot.or(last_slot))).transpose()?;
            let exile_on_moved = p.take("ExileOnMoved").map(|z| zones(&z)).transpose()?;
            // `ForgetOnMoved$ True`：离开（它们现在所在的）战场就忘掉
            let forget_on_moved = p.take("ForgetOnMoved").map(|z| if z.trim() == "True" { Ok(vec![Zone::Battlefield]) } else { zones(&z) }).transpose()?;
            let forget_on_cast = p.take("ForgetOnCast");
            let owner = p.take("EffectOwner").map(|d| parse_defined(&d, own_slot.or(last_slot))).transpose()?;
            let chosen_number = p.take("SetChosenNumber").map(|v| Amount::parse(&v, svars)).transpose()?;
            let name = p.take("Name");
            // 忠诚异能的标记；点名的对象另有 RememberObjects$ 记着
            p.take("Ultimate");
            // 效果对象不作用于点名的对象（作用范围写在它的静态能力里），Defined$ 只是说明
            p.take("Defined");
            // 只影响显示与 AI；OneOff$ 写在效果行上 Forge 不读（一次性是效果里那条触发自己的 OneOff$）
            for k in ["Image", "Stackable", "OneOff"] {
                p.take(k);
            }
            // 效果对象用不到的参数（Forge 的 Effect 也不读）：给 AI 的 SVar、带进去的 SVar（编译时按本牌读过了）、
            // 抄来的 Execute／Affected／Amount（作用范围与数量写在各自的静态、替代能力里）
            for k in ["AddSVar", "SVars", "sVars", "Execute", "Affected", "AffectedZone", "Amount", "CounterType", "CounterNum"] {
                p.take(k);
            }
            let unique = p.flag("Unique");
            let note = p.take("NoteCounterDefined").map(|d| parse_defined(&d, own_slot.or(last_slot))).transpose()?;
            let mut more = crate::card::effects::flow_rare::take_effect_more(p, svars)?;
            more.note_counters = note;
            more.remember_spell = p.take("RememberSpell").map(|d| parse_defined(&d, own_slot.or(last_slot))).transpose()?;
            // Forge：记住了对象的，ForgetOnCast 只管记住的那些（ForgetOnMoved 已按施放上堆叠忘掉）；没记住的，施放一个合条件的咒语整个效果就结束
            if remember.is_empty() {
                more.forget_on_cast = forget_on_cast.filter(|v| !v.eq_ignore_ascii_case("False")).map(|v| crate::card::filter::valid::ValidExpr::parse(&v)).transpose()?;
            }
            // 只写了「记住谁」、里面什么能力都没有的效果对象：谁也不读它记的东西，多半是想记到来源上（该用 StoreSVar 之类）。
            // 静悄悄编过去，牌就少了一截（沃诺格探查的对手永远数成 0），宁可报不支持
            if name.is_none() && own_slot.is_none() && !remember.is_empty() && statics.is_empty() && triggers.is_empty() && replacements.is_empty() && more.activated.is_empty() && more.mana.is_empty() {
                return Err(Unsupported("效果对象里没有任何能力，只记了对象".into()));
            }
            FlowEffect::CreateEffect(Box::new(EffectSpec { name, statics, triggers, replacements, duration, remember, imprint, exile_on_moved, forget_on_moved, owner, chosen_number, unique, more }))
        }
        "DelayedTrigger" => {
            let mut remember = Vec::new();
            if let Some(d) = p.take("RememberObjects") {
                for part in d.split('&') {
                    remember.push(crate::card::filter::players_defined::defined_or_all_targets(part.trim(), own_slot.or(last_slot))?);
                }
            }
            let this_turn = p.flag("ThisTurn");
            // 只给 AI 看
            p.take("Stackable");
            // `UpcomingTurn$`：造它的这个回合不算
            let next_turn = p.flag("NextTurn") | p.flag("UpcomingTurn");
            let players = match p.peek("DelayedTriggerDefinedPlayer") {
                Some("Targeted") => {
                    p.take("DelayedTriggerDefinedPlayer");
                    Some(crate::card::filter::players_defined::defined_or_all_targets("Targeted", own_slot.or(last_slot))?)
                }
                _ => None,
            };
            let amount = if p.flag("RememberNumber") {
                let mut sv = svars.clone();
                sv.insert("\u{1}DelayedNumber".into(), "Count$RememberedNumber".into());
                Some(Amount::parse("\u{1}DelayedNumber", &sv)?)
            } else {
                None
            };
            // 余下的就是一条触发：Mode$ … | Execute$ …
            let keep = ["SubAbility", "SpellDescription", "StackDescription"];
            let rest = p.split_off_except(&keep);
            let mut line = rest.to_line();
            // 同一行写了 RememberObjects$ 的：触发条件里「记住的那个」就是这条延迟触发记住的（`ValidCard$ Card.IsRemembered`、
            // `ValidPlayer$ Player.IsRemembered`），不是来源牌名下记住的——来源名下没有它，永远对不上，触发静默落空
            // （萝婉·肯理斯「目标牌手的下一个回合中，其生物若能攻击则必须攻击」）
            if !remember.is_empty() {
                line = line
                    .split(" | ")
                    .map(|kv| if kv.starts_with("Valid") || kv.starts_with("Attacked") { kv.replace(".IsRemembered", ".IsTriggerRemembered").replace("+IsRemembered", "+IsTriggerRemembered") } else { kv.to_string() })
                    .collect::<Vec<_>>()
                    .join(" | ");
            }
            let mut t = TriggerDef::compile(&normalize_trigger(&line), svars)?;
            t.zones = vec![Zone::Command];
            FlowEffect::Delayed(Box::new(DelayedSpec { trigger: t, remember, this_turn, next_turn, players, amount }))
        }
        "ImmediateTrigger" => {
            // 反身触发自己的「你可以」（不是这一步做不做）；照抄触发它的对象本来就是（上下文随着走）；提示文字不管
            let mut extra = ImmediateExtra::default();
            if matches!(p.peek("OptionalDecider"), Some("You" | "True")) {
                p.take("OptionalDecider");
                extra.optional = true;
            }
            extra.each = p.flag("RememberEach");
            p.take("CopyTriggeringObjects");
            p.take("XAnnounceTitle");
            // 与 RememberObjects$ 重复写的 Defined$（Adaptive Armorer）、与 ConditionZone$ 重复写的 PresentZone$（Sigil of Myrkul）
            if p.peek("Defined").is_some() && p.peek("Defined") == p.peek("RememberObjects") {
                p.take("Defined");
            }
            // 没写 IsPresent$ 时 PresentZone$ 没有可管的（条件参数 ConditionZone$ 早已读走），是多抄的
            if p.peek("PresentZone").is_some() && p.peek("IsPresent").is_none() {
                p.take("PresentZone");
            }
            let mut remember = Vec::new();
            // 「弃掉两张。当你这样做时……」：记住的就是作费用弃掉的牌（此刻的「记住的」也正是它们）
            if p.flag("RememberDiscarded") {
                remember.push(Who::Defined(Defined::Mem(MemRef::DiscardedCost)));
                if p.peek("RememberObjects") == Some("Remembered") {
                    p.take("RememberObjects");
                }
            }
            if let Some(d) = p.take("RememberObjects") {
                extra.lki = d.split('&').any(|x| x.trim().ends_with("LKI") || x.trim().ends_with("LKICopy"));
                for part in d.split('&') {
                    remember.push(crate::card::filter::players_defined::defined_or_all_targets(part.trim(), own_slot.or(last_slot))?);
                }
            }
            p.take("TriggerDescription");
            let exec = p.take("Execute").ok_or_else(|| Unsupported("ImmediateTrigger 缺 Execute".into()))?;
            let body = svars.get(&exec).ok_or_else(|| Unsupported(format!("找不到 {exec}")))?;
            // 模式的立即触发：放上堆叠时选模式（见 crate::effects::extra）
            let open = IMMEDIATE_OPEN.with(|s| s.borrow().contains(body));
            let a = if open {
                extra.lazy = Some(Box::new(LazyBody { body: body.clone(), svars: svars.clone() }));
                Ability::default()
            } else {
                struct Open;
                impl Drop for Open {
                    fn drop(&mut self) {
                        IMMEDIATE_OPEN.with(|s| s.borrow_mut().pop());
                    }
                }
                IMMEDIATE_OPEN.with(|s| s.borrow_mut().push(body.clone()));
                let _open = Open;
                ability::compile(body, svars)?
            };
            let amount = p.take("RememberSVarAmount").map(|v| Amount::parse_at(&v, svars, own_slot, last_slot)).transpose()?;
            // 「这样做了几次就触发几次」
            let times = p.take("TriggerAmount").map(|v| Amount::parse(&v, svars)).transpose()?;
            FlowEffect::Immediate { ability: Box::new(a), remember, amount, times, extra }
        }
        "Branch" => {
            let v = p.take("BranchConditionSVar").ok_or_else(|| Unsupported("Branch 缺 BranchConditionSVar".into()))?;
            let (cmp, rhs) = crate::card::count::turn_stats::parse_cmp(&p.take("BranchConditionSVarCompare").unwrap_or_else(|| "GE1".into()), svars)?;
            let cond = crate::card::count::turn_stats::compare(Amount::parse(&v, svars)?, cmp, rhs);
            let then = opt_nested(p, "TrueSubAbility", svars, slots, depth)?;
            let els = opt_nested(p, "FalseSubAbility", svars, slots, depth)?;
            // 分支本身不作用于谁：Defined$ 只是说明条件看的是谁（条件里的数值自己点名）
            p.take("Defined");
            FlowEffect::Branch { cond, then, els }
        }
        "GenericChoice" => {
            let names = p.take("Choices").ok_or_else(|| Unsupported("GenericChoice 缺 Choices".into()))?;
            // 换区汇总表：我们逐件发事件，没有「一起发生」的批量触发要凑（同 RepeatEach）
            p.take("ChangeZoneTable");
            let set_mode = p.flag("SetChosenMode");
            let mut choices = Vec::new();
            let random_pick = p.peek("AtRandom").is_some();
            for n in names.split(',') {
                // 随机选一项的，选出的那项可以自己有目标（结算到这里才选）
                let mut body = if random_pick { nested_with_own_targets(n, svars, slots, depth)? } else { nested(n, svars, slots, depth)? };
                // 「选 A 或 B」记在来源上，筛选条件 `ChosenModeA` 看它（card/effects/flow_rare.rs）
                if set_mode {
                    body.insert(0, flow_node(FlowEffect::X(Box::new(crate::card::effects::flow_rare::Flow3::SetChosenMode(n.trim().to_string())))));
                }
                choices.push(body);
            }
            let random = p.take("AtRandom").is_some();
            p.take("ShowChoice");
            // 界面用的；Guess 只是给「猜」计数的统计，我们没有读它的牌
            // 秘密选择：按顺序问，选的只记在来源上（已知简化：不是同时亮出）
            for k in ["ShowCurrentCard", "LockInText", "Guess", "DamageMap", "Secretly"] {
                p.take(k);
            }
            // 选项自己已经写了付不起时怎么办（「除非……否则失去生命」），兜底异能用不上
            p.take("FallbackAbility");
            let remember_chooser = match p.take("TempRemember").as_deref() {
                None => false,
                Some("Chooser") => true,
                Some(t) => return Err(Unsupported(format!("TempRemember {t}"))),
            };
            // 取目标又点名的（「目标生物的操控者选」）：选的人是点名的那位
            let chooser = match p.take("Defined") {
                Some(d) => parse_defined(&d, own_slot.or(last_slot))?,
                None => who(p, "Defined", Some(Defined::You))?,
            };
            let offer = p.take("NumRandomChoices").map(|n| n.trim().parse::<u32>().map_err(|_| Unsupported(format!("NumRandomChoices {n}")))).transpose()?;
            FlowEffect::GenericChoice { chooser, choices, random, remember_chooser, offer }
        }
        "RepeatEach" => {
            let body_name = p.take("RepeatSubAbility").ok_or_else(|| Unsupported("RepeatEach 缺 RepeatSubAbility".into()))?;
            let body = nested(&body_name, svars, slots, depth)?;
            let over = if let Some(v) = p.take("RepeatPlayers") {
                // 记住的牌手（Remembered、Imprinted……）是点名，不是筛选
                match parse_mem_defined(&v) {
                    Some(d) if !v.starts_with("Player") => RepeatOver::Defined(Who::Defined(d)),
                    // 「目标与你」一类点名
                    _ if v == "TargetedAndYou" => RepeatOver::Defined(parse_defined(&v, own_slot.or(last_slot))?),
                    // 解析出来不可能是牌手的（`Targeted` 会被当成「以目标为参照的牌」）是点名：
                    // 当筛选用就一个牌手也对不上，整段重复静默落空（河漩纪念碑的竭绝）
                    _ => match ValidExpr::parse(&v) {
                        Ok(e) if e.allows_players() => RepeatOver::Players(e),
                        _ => RepeatOver::Defined(parse_any_defined(&v, own_slot, last_slot).or_else(|_| parse_defined(&v, own_slot.or(last_slot)))?),
                    },
                }
            } else if let Some(v) = p.take("RepeatCards") {
                let zs = p.take("Zone").map(|z| zones(&z)).transpose()?.unwrap_or_else(|| vec![Zone::Battlefield]);
                RepeatOver::Cards { valid: ValidExpr::parse(&v)?, zones: zs }
            } else if let Some(d) = p.take("DefinedCards") {
                // 点名的对象已经确定，Zone$ 只是说明它们在哪
                p.take("Zone");
                RepeatOver::Defined(parse_defined(&d, own_slot.or(last_slot))?)
            } else if let Some(d) = p.take("RepeatTypesFrom") {
                RepeatOver::Types(parse_defined(&d, own_slot.or(last_slot))?)
            } else if let Some(v) = p.take("RepeatSpellAbilities") {
                RepeatOver::Stack(crate::card::slot::parse_stack_kinds(&v)?)
            } else if let (Some(_), Some(i)) = (p.peek("RepeatTargeted"), own_slot) {
                // 「对每个目标……」
                p.take("RepeatTargeted");
                RepeatOver::Defined(Who::Slot(i))
            } else {
                return Err(Unsupported("RepeatEach 的重复对象".into()));
            };
            // 从谁开始、由谁排顺序（card/effects/flow_rare.rs）
            let order = crate::card::effects::flow_rare::take_repeat_order(p, own_slot.or(last_slot))?;
            for k in ["RepeatOptionalMessage", "OptionPrompt"] {
                p.take(k);
            }
            // 伤害／换区汇总表：我们逐件发事件，没有「一起发生」的批量触发要凑
            p.take("DamageMap");
            p.take("ChangeZoneTable");
            p.take("LoseLifeMap");
            let clear_first = p.flag("ClearRememberedBeforeLoop") | p.flag("ClearRemembered");
            // 「每位对手在他的下一个回合里……」：到那位牌手的下一个回合开始时才对他做（card/effects/flow_rare.rs）
            if p.flag("NextTurnForEachPlayer") {
                if !matches!(over, RepeatOver::Players(_) | RepeatOver::Defined(_)) || order.is_some() || clear_first {
                    return Err(Unsupported("NextTurnForEachPlayer 的重复对象".into()));
                }
                return Ok(Effect::Flow(Box::new(FlowEffect::X(Box::new(crate::card::effects::flow_rare::Flow3::AtNextTurnEach { over, body })))));
            }
            FlowEffect::RepeatEach { over, body, imprint: p.flag("UseImprinted"), optional_each: p.flag("RepeatOptionalForEachPlayer"), clear_first, order, from_votes: p.flag("AmountFromVotes") }
        }
        "Repeat" => {
            let body_name = p.take("RepeatSubAbility").ok_or_else(|| Unsupported("Repeat 缺 RepeatSubAbility".into()))?;
            let body = nested(&body_name, svars, slots, depth)?;
            let count = p.take("MaxRepeat").or_else(|| p.take("RepeatCount")).map(|v| Amount::parse(&v, svars)).transpose()?;
            let optional = p.flag("RepeatOptional");
            let decider = p.take("RepeatOptionalDecider").map(|d| parse_defined(&d, last_slot)).transpose()?;
            // 「只要……就再来一次」：每轮之后查
            let mut until = Vec::new();
            if let Some(v) = p.take("RepeatPresent") {
                let valid = ValidExpr::parse(&v)?;
                let alias = if p.peek("RepeatCheckSVar").is_none() { p.take("RepeatSVarCompare") } else { None };
                let (cmp, n) = match p.take("RepeatCompare").or(alias) {
                    Some(c) => Cmp::parse_with_number(&c).ok_or_else(|| Unsupported(format!("条件比较 {c}")))?,
                    None => (Cmp::Ge, 1),
                };
                until.push(match p.take("RepeatDefined") {
                    Some(d) => Condition::DefinedCount { who: parse_defined(&d, last_slot)?, valid, cmp, n },
                    None => Condition::Present { valid, cmp, n },
                });
            }
            if let Some(v) = p.take("RepeatCheckSVar") {
                // 右边可以是变量（`LTX`）
                let (cmp, rhs) = crate::card::count::turn_stats::parse_cmp(&p.take("RepeatSVarCompare").unwrap_or_else(|| "GE1".into()), svars)?;
                until.push(crate::card::count::turn_stats::compare(Amount::parse(&v, svars)?, cmp, rhs));
            }
            // 「必须重复」只是给 AI 的提示
            p.take("Mandatory");
            if count.is_none() && until.is_empty() && !optional {
                return Err(Unsupported("Repeat 没有次数".into()));
            }
            FlowEffect::Repeat { count, body, optional, until, decider }
        }
        "ChooseCard" => {
            let mut zones_v = p.take("ChoiceZone").map(|z| zones(&z)).transpose()?.unwrap_or_else(|| vec![Zone::Battlefield]);
            // 「从所有牌手的套牌里」：对局里的每个区都算，衍生物不是套牌里的牌
            let all_cards = p.flag("AllCards");
            if all_cards {
                zones_v = vec![Zone::Battlefield, Zone::Hand, Zone::Library, Zone::Graveyard, Zone::Exile, Zone::Stack, Zone::Command];
            }
            let valid = p
                .take("Choices")
                .map(|v| if all_cards { v.split(',').map(|a| if a.contains('.') { format!("{a}+nonToken") } else { format!("{a}.nonToken") }).collect::<Vec<_>>().join(",") } else { v })
                .map(|v| ValidExpr::parse(&v))
                .transpose()?;
            let defined = p.take("DefinedCards").map(|d| parse_defined(&d, last_slot)).transpose()?;
            let random = p.flag("AtRandom");
            let random_amount = p.peek("Amount") == Some("Random");
            if random_amount && !random {
                return Err(Unsupported("随机数量却不是随机选".into()));
            }
            let amount = match p.take("Amount").as_deref() {
                None | Some("Random") => Amount::Fixed(1),
                Some(v) => Amount::parse(v, svars)?,
            };
            let min = p.take("MinAmount").map(|v| Amount::parse(&v, svars)).transpose()?;
            let mut valid = valid;
            let mut neighbor = None;
            let controlled_by_chooser = match p.take("ControlledByPlayer").as_deref() {
                None => false,
                Some("Chooser") => true,
                Some("Left") => {
                    neighbor = Some(true);
                    false
                }
                Some("Right") => {
                    neighbor = Some(false);
                    false
                }
                // 「对每位牌手……」循环里记住的那位牌手：并进筛选（记住的牌不算，只看牌手）
                Some("Remembered") => {
                    let extra = ValidExpr::parse("Card.ControlledBy Player.IsRemembered")?.alts.remove(0).props;
                    let mut v = valid.take().unwrap_or_else(|| ValidExpr { alts: vec![crate::card::filter::valid::Alt { base: crate::card::filter::valid::Base::Card, props: vec![] }] });
                    for alt in &mut v.alts {
                        alt.props.extend(extra.iter().cloned());
                    }
                    valid = Some(v);
                    false
                }
                Some(c) => return Err(Unsupported(format!("ControlledByPlayer {c}"))),
            };
            let target_controls = p.flag("TargetControls");
            let store = if p.flag("RememberChosen") {
                Store::Remember
            } else if p.flag("ImprintChosen") {
                Store::Imprint
            } else if p.flag("ForgetChosen") {
                Store::Forget
            } else {
                Store::Chosen
            };
            // 烙印选中的同时把它们从记住的里去掉（card/effects/flow_rare.rs）
            let also_forget = store == Store::Imprint && p.flag("ForgetChosen");
            // 只是说明／标记：进场时选、提示里的「从中」、「如同搜寻牌库」（没有「不能搜寻」的效果要看）
            for k in ["ETB", "FromDesc", "QuasiLibrarySearch"] {
                p.take(k);
            }
            for k in ["Reveal", "RevealTitle", "ChoiceTitleAppend"] {
                p.take(k);
            }
            // 「选 X 个」照规则要选满能选的（Forge ChooseCardEffect 的下限也是 Amount$，Mandatory$ 只管能不能取消）；
            // 原文写了「至多／任意数量／可以」的才能少选
            let mandatory = p.flag("Mandatory") || !crate::card::effects::params::choose_may_skip();
            let chooser = match p.take("Defined") {
                Some(d) => parse_defined(&d, own_slot.or(last_slot))?,
                None => who(p, "Defined", Some(Defined::You))?,
            };
            // 秘密选择：引擎按顺序问，选的结果只记在来源上（已知简化：不是同时亮出）
            p.take("Secretly");
            let start = crate::card::effects::flow_rare::take_choose_start(p)?;
            let mut limits = crate::card::effects::flow_rare::take_choose_limits(p, svars)?;
            limits.random_amount = random_amount;
            // 「每种类别各选一个」（ChooseEach$、EachBasicType$，card/effects/flow_rare.rs）
            let each = crate::card::effects::flow_rare::take_choose_each(p)?;
            if each.is_some() && p.peek("ForgetOtherRemembered").is_some() {
                return Err(Unsupported("ChooseEach 又要先忘掉记住的".into()));
            }
            if p.flag("ForgetOtherRemembered") {
                // 选之前先忘掉别的记住的
                return Ok(Effect::Flow(Box::new(FlowEffect::X(Box::new(crate::card::effects::flow_rare::Flow3::ForgetThen(Box::new(FlowEffect::ChooseCard(Box::new(ChooseCardSpec {
                    chooser,
                    zones: zones_v,
                    valid,
                    defined,
                    amount,
                    min,
                    mandatory,
                    random,
                    controlled_by_chooser,
                    neighbor,
                    target_controls,
                    store,
                    start,
                    limits,
                })))))))));
            }
            let spec = ChooseCardSpec {
                chooser,
                zones: zones_v,
                valid,
                defined,
                amount,
                min,
                mandatory,
                random,
                controlled_by_chooser,
                neighbor,
                target_controls,
                store,
                start,
                limits,
            };
            match each {
                Some((types, labels)) => return Ok(Effect::Flow(Box::new(FlowEffect::X(Box::new(crate::card::effects::flow_rare::Flow3::ChooseEach { spec: Box::new(spec), types, labels, chosen_types: vec![] }))))),
                None if also_forget => FlowEffect::X(Box::new(crate::card::effects::flow_rare::Flow3::ForgetImprintedAfter(Box::new(FlowEffect::ChooseCard(Box::new(spec)))))),
                None => FlowEffect::ChooseCard(Box::new(spec)),
            }
        }
        "ChooseType" => {
            // 秘密选：引擎里的选择本来就只进来源的记忆，展示它的费用见 card/cost/parts.rs 的 RevealChosen
            p.take("Secretly");
            let mut more = TypeMore::default();
            let kind = match p.take("Type").as_deref() {
                // 「它的生物类别里选一个」：只能从点名的牌带的生物类别里选
                Some("Creature") if p.peek("TypesFromDefined").is_some() => {
                    let d = p.take("TypesFromDefined").unwrap_or_default();
                    more.types_of = Some(parse_defined(&d, last_slot)?);
                    TypeKind::Creature
                }
                Some("Creature") => TypeKind::Creature,
                Some("Card") => TypeKind::Card,
                Some("Basic Land") => TypeKind::BasicLand,
                Some("Land") => TypeKind::Land,
                Some("Planeswalker") => TypeKind::Planeswalker,
                Some("Nonbasic Land") => TypeKind::NonbasicLand,
                Some("Letter") => TypeKind::Letter,
                // 「目标对手套牌里的生物类别」：目标位是那位对手，选的还是你
                Some("CreatureInTargetedDeck") => {
                    more.in_deck_of = Some(Who::Slot(own_slot.ok_or_else(|| Unsupported("CreatureInTargetedDeck 没有目标".into()))?));
                    TypeKind::Creature
                }
                // 「点名的这些牌共有的牌类别」
                Some("Shared") => {
                    let d = p.take("TypesFromDefined").ok_or_else(|| Unsupported("Shared 缺 TypesFromDefined".into()))?;
                    more.shared_by = Some(parse_defined(&d, last_slot)?);
                    TypeKind::Card
                }
                t => return Err(Unsupported(format!("选类别 {t:?}"))),
            };
            if let Some(z) = p.take("MostPrevalentInDefinedZone") {
                let who = z.strip_suffix("_Library").ok_or_else(|| Unsupported(format!("MostPrevalentInDefinedZone {z}")))?;
                more.most_in_library_of = Some(parse_defined(who, last_slot)?);
            }
            more.note = p.flag("Note");
            more.not_noted = p.flag("ChooseNoted");
            let chooser_fixed = more.in_deck_of.is_some().then_some(Who::Defined(Defined::You));
            let more = (more != TypeMore::default()).then(|| Box::new(more));
            let list = |s: Option<String>| s.map(|s| s.split(',').map(|x| x.trim().to_string()).collect::<Vec<_>>()).unwrap_or_default();
            let valid = list(p.take("ValidTypes"));
            let invalid = list(p.take("InvalidTypes"));
            let random = p.flag("AtRandom");
            let second = p.flag("ChooseType2");
            // 进场时选（进场替代里）的标记
            p.take("ETB");
            let chooser = match chooser_fixed {
                Some(c) => c,
                None => who(p, "Defined", Some(Defined::You))?,
            };
            FlowEffect::ChooseType { chooser, kind, valid, invalid, random, second, more }
        }
        "ChooseColor" => {
            let mut options: Vec<Color> = match p.take("Choices") {
                Some(c) => c.split(',').map(parse_color_word).collect::<Result<_, _>>()?,
                None => Color::ALL.to_vec(),
            };
            if let Some(ex) = p.take("Exclude") {
                for c in ex.split(',') {
                    let c = parse_color_word(c)?;
                    options.retain(|x| *x != c);
                }
            }
            let (mut count, mut min) = if p.flag("TwoColors") { (2, 2) } else { (1, 1) };
            if p.flag("OrColors") {
                (count, min) = (options.len() as u32, 1);
            }
            if p.flag("UpTo") {
                min = 0;
            }
            let from_hand = match p.take("ColorsFrom") {
                None => None,
                Some(v) => match v.strip_prefix("ValidHand ") {
                    Some(valid) => Some(ValidExpr::parse(valid.trim())?),
                    None => return Err(Unsupported(format!("ColorsFrom {v}"))),
                },
            };
            let random = p.flag("Random");
            p.take("InstantSpeed");
            FlowEffect::ChooseColor { chooser: who(p, "Defined", Some(Defined::You))?, options, count, random, min, from_hand }
        }
        "ChoosePlayer" => {
            let valid = ValidExpr::parse(&p.take("Choices").unwrap_or_else(|| "Player".into()))?;
            let random = p.flag("Random");
            let store = if p.flag("RememberChosen") { Store::Remember } else { Store::Chosen };
            p.take("ChoiceTitle");
            let chooser = match p.take("Defined") {
                Some(d) => parse_defined(&d, own_slot.or(last_slot))?,
                None => who(p, "Defined", Some(Defined::You))?,
            };
            p.take("Secretly");
            // 选定后不向大家宣布（只影响日志）
            p.take("DontNotify");
            let then = if p.peek("ChooseSubAbility").is_some() || p.peek("CantChooseSubAbility").is_some() {
                Some(Box::new((opt_nested(p, "ChooseSubAbility", svars, slots, depth)?, opt_nested(p, "CantChooseSubAbility", svars, slots, depth)?)))
            } else {
                None
            };
            FlowEffect::ChoosePlayer { chooser, valid, random, store, then }
        }
        // 几位牌手各选一个数再比大小、猜数（card/effects/numbers.rs）
        "ChooseNumber" if crate::card::effects::numbers::wants(p) => {
            let choosers = who(p, "Defined", Some(Defined::You))?;
            let spec = crate::card::effects::numbers::compile(p, svars, slots, choosers, depth)?;
            FlowEffect::X(Box::new(crate::card::effects::flow_rare::Flow3::Numbers(Box::new(spec))))
        }
        "ChooseNumber" => {
            // 秘密选、选了不公开（KeepSecret$）：选定的数本来就不进视图；Notify$ 只是把选的数告诉大家
            p.take("Secretly");
            p.take("KeepSecret");
            p.take("Notify");
            let min = amount(p, "Min", 0)?;
            let max = amount(p, "Max", 99)?;
            p.take("ChooseAnyNumber");
            let random = p.flag("Random");
            p.take("ListTitle");
            FlowEffect::ChooseNumber { chooser: who(p, "Defined", Some(Defined::You))?, min, max, random }
        }
        "ChooseSource" => {
            let choices = p.take("Choices").unwrap_or_else(|| "Card".into());
            // 徽记不在我们的模型里（命令区效果不是「来源」），去掉
            let parts: Vec<&str> = choices.split(',').map(str::trim).filter(|c| !c.starts_with("Emblem")).collect();
            let valid = ValidExpr::parse(&parts.join(","))?;
            let store = if p.flag("RememberChosen") { Store::Remember } else { Store::Chosen };
            FlowEffect::ChooseSource { chooser: who(p, "Defined", Some(Defined::You))?, valid, store }
        }
        "NameCard" => {
            let valid = p.take("ValidCards").map(|v| ValidExpr::parse(&v)).transpose()?;
            p.take("ValidDesc");
            let random = p.flag("AtRandom");
            let list: Vec<String> = p.take("ChooseFromList").map(|l| l.split(',').map(|n| n.trim().replace(';', ",")).filter(|n| !n.is_empty()).collect()).unwrap_or_default();
            let defined = p.take("ChooseFromDefinedCards").map(|d| parse_defined(&d, last_slot)).transpose()?;
            let exclude_chosen = p.flag("ExcludeChosen");
            let from = (!list.is_empty() || defined.is_some() || exclude_chosen).then(|| Box::new(NameFrom { list, defined, exclude_chosen }));
            FlowEffect::NameCard { chooser: who(p, "Defined", Some(Defined::You))?, valid, random, from }
        }
        "FlipCoin" => {
            let no_call = p.flag("NoCall");
            let more = Box::new(crate::card::effects::flow_rare::take_coin_more(p, svars, no_call)?);
            // 不猜的掷硬币：正面／反面与赢／输一样是一半一半
            let (wk, lk) = if no_call && (p.peek("HeadsSubAbility").is_some() || p.peek("TailsSubAbility").is_some()) { ("HeadsSubAbility", "TailsSubAbility") } else { ("WinSubAbility", "LoseSubAbility") };
            // 赢了之后的子异能可以自己取目标（结算到这里才选：Kerblam! Warehouse「若你赢了，造成 3 点伤害给任意目标」）
            let win = match p.take(wk) {
                Some(n) => nested_with_own_targets(&n, svars, slots, depth)?,
                None => vec![],
            };
            // 「输了就记住掷的人」（RememberLoser$，解放乱流按它判断要不要再来一轮）：输的那一支开头补一步记住
            let lose = if p.flag("RememberLoser") {
                let mut sv = svars.clone();
                let tail = p.take(lk).map(|n| format!(" | SubAbility$ {n}")).unwrap_or_default();
                sv.insert("__RememberLoser".into(), format!("DB$ Pump | Defined$ You | RememberObjects$ You{tail}"));
                nested("__RememberLoser", &sv, slots, depth)?
            } else {
                opt_nested(p, lk, svars, slots, depth)?
            };
            // 起动时机的标记：瞬间速度本来就是默认
            p.take("InstantSpeed");
            let flipper = match p.take("Flipper").or_else(|| p.take("Defined")) {
                Some(d) => parse_defined(&d, last_slot)?,
                None => Who::Defined(Defined::You),
            };
            // 为每位牌手各掷一次（card/effects/flow_rare.rs）
            if let Some(each) = p.take("ForEachPlayer") {
                if more.amount.is_some() || more.until_lose || more.remember_number.is_some() || more.note_tails {
                    return Err(Unsupported("为每位牌手各掷又带连续掷硬币的写法".into()));
                }
                let each = parse_defined(&each, last_slot)?;
                return Ok(Effect::Flow(Box::new(FlowEffect::X(Box::new(crate::card::effects::flow_rare::Flow3::FlipEach { flipper, each, win, lose })))));
            }
            FlowEffect::FlipCoin { flipper, win, lose, more }
        }
        "RollDice" => {
            let sides: i32 = p.take("Sides").map(|s| s.parse().map_err(|_| Unsupported(format!("骰子面数 {s}")))).transpose()?.unwrap_or(6);
            let amount = amount(p, "Amount", 1)?;
            let mut results = Vec::new();
            if let Some(list) = p.take("ResultSubAbilities") {
                let mut other = None;
                for part in list.split(',') {
                    let (range, name) = part.split_once(':').ok_or_else(|| Unsupported(format!("掷骰结果 {part}")))?;
                    // 「其余结果」：放到最后，前面都没对上才轮到它（按结果查的是第一个对上的）
                    if range.trim() == "Else" {
                        other = Some(nested(name, svars, slots, depth)?);
                        continue;
                    }
                    let (lo, hi) = match range.split_once('-') {
                        Some((a, b)) => (a.trim().parse().ok(), b.trim().parse().ok()),
                        None => (range.trim().parse().ok(), range.trim().parse().ok()),
                    };
                    let (Some(lo), Some(hi)) = (lo, hi) else { return Err(Unsupported(format!("掷骰结果 {part}"))) };
                    results.push((lo, hi, nested(name, svars, slots, depth)?));
                }
                if let Some(nodes) = other {
                    results.push((i32::MIN, i32::MAX, nodes));
                }
            }
            let store = p.take("ResultSVar");
            let modifier = p.take("Modifier").map(|v| Amount::parse(&v, svars)).transpose()?;
            // 选一个结果、奇偶个数、不同结果个数、对子（card/effects/flow_rare.rs）
            let mut dmore = crate::card::effects::flow_rare::take_dice_more(p)?;
            let each = p.flag("SubsForEach");
            // 每颗骰各查一次结果时，「有没有掷出一样的」也记在这一支里
            let doubles = each && std::mem::take(&mut dmore.doubles);
            if dmore != crate::card::effects::flow_rare::DiceMore::default() {
                if !results.is_empty() || store.is_some() {
                    return Err(Unsupported("掷骰既按结果分支又要选结果".into()));
                }
                let roller = who(p, "Defined", Some(Defined::You))?;
                return Ok(Effect::Flow(Box::new(FlowEffect::X(Box::new(crate::card::effects::flow_rare::Flow3::Dice { roller, sides, amount, modifier, more: dmore })))));
            }
            // 「掷两颗、不计较低的那颗」＝只用最高的那颗
            let ignore_lower = match p.take("IgnoreLower") {
                None => false,
                Some(n) if amount == Amount::Fixed(n.trim().parse::<i32>().unwrap_or(-1) + 1) => true,
                Some(n) => return Err(Unsupported(format!("掷骰不计较低的 {n} 颗"))),
            };
            let more = crate::card::effects::flow_rare::RollMore {
                highest: p.flag("UseHighestRoll") || ignore_lower,
                remember_highest_player: p.flag("RememberHighestPlayer"),
                each,
                doubles,
                to_visit_attractions: p.flag("ToVisitYourAttractions"),
                use_difference: p.flag("UseDifferenceBetweenRolls"),
            };
            FlowEffect::RollDice { roller: who(p, "Defined", Some(Defined::You))?, sides, amount, results, store, modifier, more }
        }
        "Reveal" => {
            // 亮出起手牌里的这张来成为先手
            let starting = p.flag("BecomeStartingPlayer");
            // 「亮出手里所有符合的」：筛选之后张数不限，符合的全亮
            let all = p.take("RevealAllValid");
            let valid = all.as_deref().or(p.peek("RevealValid")).map(ValidExpr::parse).transpose()?;
            p.take("RevealValid");
            let count = if all.is_some() { Amount::Fixed(i32::MAX / 4) } else { amount(p, "NumCards", 1)? };
            let random = p.flag("Random");
            let any_number = p.flag("AnyNumber");
            let defined = p.take("RevealDefined").map(|d| parse_defined(&d, last_slot)).transpose()?;
            // 亮给所有人看：亮出本来就是公开的，只影响界面
            p.flag("RevealToAll");
            let remember = p.flag("RememberRevealed").then_some(Store::Remember);
            FlowEffect::Reveal { who: who(p, "Defined", Some(Defined::You))?, valid, count, random, any_number, defined, remember, starting }
        }
        "RevealHand" => {
            let look = p.flag("Look");
            let remember = if p.flag("RememberRevealed") {
                Some(Store::Remember)
            } else if p.flag("ImprintRevealed") {
                Some(Store::Imprint)
            } else {
                None
            };
            // 记住目标（亮手的就是目标牌手）、记住亮了手的牌手
            let remember_player = p.flag("RememberTargets") | p.flag("RememberRevealedPlayer");
            let only = p.take("RevealType").map(|t| ValidExpr::parse(&t)).transpose()?;
            FlowEffect::RevealHand { who: who(p, "Defined", Some(Defined::You))?, remember, look, remember_player, only }
        }
        "PeekAndReveal" => {
            let amount = amount(p, "PeekAmount", 1)?;
            let reveal_valid = p.take("RevealValid").map(|v| ValidExpr::parse(&v)).transpose()?;
            let no_peek = p.flag("NoPeek");
            // 既取目标又点名：点名的是谁的牌库；目标只在「不由你看」时是看牌的人（「目标对手检视你的牌库顶」）
            let (lib_of, looker) = match (own_slot, p.take("Defined")) {
                (Some(i), Some(d)) => (Some(parse_defined(&d, Some(i))?), no_peek.then_some(Who::Slot(i))),
                (_, Some(d)) => (Some(parse_defined(&d, last_slot)?), None),
                (_, None) => (None, None),
            };
            let no_reveal = p.flag("NoReveal");
            let optional = p.flag("RevealOptional");
            let remember_revealed = if p.flag("RememberRevealed") {
                Some(Store::Remember)
            } else if p.flag("ImprintRevealed") {
                Some(Store::Imprint)
            } else {
                None
            };
            let remember_peeked = p.flag("RememberPeeked");
            let who = match lib_of {
                Some(w) => w,
                None => who(p, "Defined", Some(Defined::You))?,
            };
            FlowEffect::Peek { who, amount, reveal_valid, no_reveal, optional, remember_revealed, remember_peeked, looker, no_peek }
        }
        "Shuffle" => FlowEffect::Shuffle { who: who(p, "Defined", Some(Defined::You))? },
        "TapOrUntap" => FlowEffect::TapOrUntap { who: who(p, "Defined", Some(Defined::Itself))? },
        "DigUntil" => {
            // 「你从你的牌库顶开始展示」：本来就是默认
            if p.peek("ValidPlayer") == Some("You") {
                p.take("ValidPlayer");
            }
            let valid = ValidExpr::parse(&p.take("Valid").unwrap_or_else(|| "Card".into()))?;
            p.take("ValidDescription");
            let found_dest = p.take("FoundDestination").map(|z| parse_zone_any(&z)).transpose()?;
            let found_to = found_dest.unwrap_or(Zone::Hand);
            let revealed_to = p.take("RevealedDestination").map(|z| parse_zone_any(&z)).transpose()?.unwrap_or(Zone::Graveyard);
            let revealed_bottom = match p.take("RevealedLibraryPosition").as_deref() {
                None | Some("-1") => true,
                Some("0") => false,
                Some(x) => return Err(Unsupported(format!("DigUntil 牌库位置 {x}"))),
            };
            let mut more = crate::card::effects::flow_rare::take_dig_until(p, svars, found_to, own_slot.or(last_slot))?;
            more.imprint_found = p.peek("RememberFound").is_some() && p.peek("ImprintFound").is_some();
            more.found_with_revealed = found_dest.is_none();
            let (rf, imf) = (p.flag("RememberFound"), p.flag("ImprintFound"));
            // 两个都写：记住的照记，烙印另外记一份（card/effects/flow_rare.rs 的 imprint_found）
            let _ = (rf, imf);
            let remember_found = if rf {
                Some(Store::Remember)
            } else if imf {
                Some(Store::Imprint)
            } else {
                None
            };
            let spec = DigUntilSpec {
                valid,
                amount: amount(p, "Amount", 1)?,
                found_to,
                revealed_to,
                revealed_bottom,
                revealed_random: p.flag("RevealRandomOrder"),
                shuffle: p.flag("Shuffle"),
                remember_found,
                remember_revealed: p.flag("RememberRevealed"),
                found_tapped: p.flag("Tapped"),
                more,
                who: match p.take("Defined") {
                    Some(d) => parse_defined(&d, last_slot)?,
                    None => match own_slot.filter(|&i| slots[i].valid.is_players_only()) {
                        Some(i) => Who::Slot(i),
                        None => Who::Defined(Defined::You),
                    },
                },
            };
            FlowEffect::DigUntil(Box::new(spec))
        }
        "Investigate" => {
            // 调查＝造一个线索（701.36）
            let n = amount(p, "Num", 1)?;
            let token = Effect::Token { script: "c_a_clue_draw".into(), amount: n, tapped: false };
            // 造完线索发「调查了」事件（crate::triggers::modes）；别人调查时在他名下做，事件也算他的
            let did = Effect::Trx(Box::new(crate::card::trigger::params::TrxEffect::Did(crate::card::trigger::modes::Mechanic::Investigated)));
            let token = Effect::Fxp(Box::new(crate::card::effects::params::FxpEffect::Seq(vec![token, did])));
            // 「每位对手可以调查」并记住调查了的：预处理把 Optional$ 并进了这里（card/effects/misc.rs）
            let may_each = match p.take("RememberInvestigatingPlayers").as_deref() {
                None => false,
                Some("Optional") => true,
                Some(r) => return Err(Unsupported(format!("RememberInvestigatingPlayers {r}"))),
            };
            // 别人调查：由那些牌手各以自己的名义造线索（card::seat）
            if let Some(d) = p.take("Defined").filter(|d| d != "You") {
                let w = crate::card::effects::variants::defined_at(&d, own_slot, last_slot).map_err(|_| Unsupported(format!("调查的人 {d}")))?;
                if may_each {
                    let node = Box::new(Node { effect: token, condition: None, optional: false });
                    return Ok(Effect::Seat(Box::new(crate::card::seat::SeatEffect::MayEach { who: w, node, remember: true })));
                }
                return Ok(crate::card::seat::as_players(w, token));
            }
            if may_each {
                return Err(Unsupported("RememberInvestigatingPlayers 没有点名牌手".into()));
            }
            return Ok(token);
        }
        "Amass" => {
            let subtype = p.take("Type").unwrap_or_else(|| "Zombie".into());
            let e = FlowEffect::Amass { subtype, amount: amount(p, "Num", 1)?, remember: p.flag("RememberAmass") };
            // 别人集结（「被消灭生物的操控者集结」）：以他的名义做
            if let Some(d) = p.take("Defined").filter(|d| d != "You") {
                return Ok(crate::card::seat::as_players(parse_defined(&d, last_slot)?, Effect::Flow(Box::new(e))));
            }
            e
        }
        "Explore" => {
            let e = FlowEffect::Explore { who: who(p, "Defined", Some(Defined::Itself))? };
            // 「探险，然后再探险一次」＝逐次重复（每次都单独受替代影响）
            match p.take("Num") {
                None => e,
                Some(n) => {
                    let body = vec![Node { effect: Effect::Flow(Box::new(e)), condition: None, optional: false }];
                    FlowEffect::Repeat { count: Some(Amount::parse_at(&n, svars, own_slot, last_slot)?), body, optional: false, until: vec![], decider: None }
                }
            }
        }
        "Connive" => FlowEffect::Connive { who: who(p, "Defined", Some(Defined::Itself))?, amount: amount(p, "ConniveNum", 1)? },
        "Proliferate" => FlowEffect::Proliferate { amount: amount(p, "Amount", 1)? },
        "MultiplyCounter" => {
            let kind = p.take("CounterType").map(|k| CounterKind::parse(&k));
            FlowEffect::MultiplyCounter { who: who(p, "Defined", Some(Defined::Itself))?, kind, factor: amount(p, "Multiplier", 2)? }
        }
        "RemoveCounter" => {
            let (kind, all_kinds) = match p.take("CounterType").as_deref() {
                Some("Any") => (None, false),
                Some("All") => (None, true),
                Some(k) => (Some(CounterKind::parse(k)), false),
                None => return Err(Unsupported("RemoveCounter 缺 CounterType".into())),
            };
            let amount = match p.take("CounterNum").as_deref() {
                Some("All") | Some("all") => None,
                None => Some(Amount::Fixed(1)),
                Some(v) => Some(Amount::parse(v, svars)?),
            };
            FlowEffect::RemoveCounter { who: who(p, "Defined", Some(Defined::Itself))?, kind, all_kinds, amount }
        }
        // 「重新分配任意几位牌手的生命总数」：选几位，再把他们原来的生命总数一人一个重新发下去
        "SetLife" if p.peek("Redistribute").is_some() => {
            p.take("Redistribute");
            if p.take("ChoiceAmount").as_deref() != Some("Any") {
                return Err(Unsupported("重新分配生命的人数".into()));
            }
            p.take("ChoicePrompt");
            let valid = ValidExpr::parse(&p.take("PlayerChoices").unwrap_or_else(|| "Player".into()))?;
            return Ok(Effect::Flow(Box::new(FlowEffect::X(Box::new(crate::card::effects::flow_rare::Flow3::Redistribute { valid })))));
        }
        "SetLife" => FlowEffect::SetLife { amount: amount(p, "LifeAmount", 0)?, who: who(p, "Defined", Some(Defined::You))? },
        "LosesGame" => FlowEffect::LosesGame { who: who(p, "Defined", Some(Defined::You))? },
        "WinsGame" => FlowEffect::WinsGame { who: who(p, "Defined", Some(Defined::You))? },
        "StoreSVar" => {
            let name = p.take("SVar").ok_or_else(|| Unsupported("StoreSVar 缺 SVar".into()))?;
            let value = match p.take("Type").as_deref() {
                Some("Number") => Amount::parse(&p.take("Expression").ok_or_else(|| Unsupported("StoreSVar 缺 Expression".into()))?, svars)?,
                Some("Count") => {
                    let e = p.take("Expression").ok_or_else(|| Unsupported("StoreSVar 缺 Expression".into()))?;
                    crate::card::count::parse_body(&format!("Count${e}"), svars)?
                }
                Some("CountSVar") => {
                    let e = p.take("Expression").ok_or_else(|| Unsupported("StoreSVar 缺 Expression".into()))?;
                    crate::card::count::parse_body(&format!("SVar${e}"), svars)?
                }
                // 照普通数值算（本牌的 SVar、`X`、`TargetedPlayer$LifeTotal`……）
                Some("Calculate") => Amount::parse_at(&p.take("Expression").ok_or_else(|| Unsupported("StoreSVar 缺 Expression".into()))?, svars, own_slot, last_slot)?,
                // 触发它的那张牌的某个量（`Triggered`＋`CardManaCost`：记下被放逐的牌的法术力值）
                Some("Triggered") => {
                    let e = p.take("Expression").ok_or_else(|| Unsupported("StoreSVar 缺 Expression".into()))?;
                    crate::card::count::parse_body_at(&format!("TriggeredCard${e}"), svars, own_slot, last_slot)?
                }
                Some("Targeted") => {
                    let e = p.take("Expression").ok_or_else(|| Unsupported("StoreSVar 缺 Expression".into()))?;
                    crate::card::count::parse_body_at(&format!("Targeted${e}"), svars, own_slot, last_slot)?
                }
                t => return Err(Unsupported(format!("StoreSVar 类型 {t:?}"))),
            };
            FlowEffect::StoreSVar { name, value }
        }
        other => return Err(Unsupported(format!("效果 {other}"))),
    };
    Ok(Effect::Flow(Box::new(f)))
}

/// 触发行里 Forge 大小写不统一的写法。
fn normalize_trigger(line: &str) -> String {
    line.replace("Phase$ End Of Turn", "Phase$ End of Turn")
}

/// 增益作用于牌手（「你获得辟邪直到你的下个回合」：特费利的护佑、至尊魔戒、夏日帷幕……）：
/// 只给关键字、作用对象是牌手。牌手的关键字只从静态能力来（Game::player_keywords），
/// 这里编成一个归那位牌手所有的效果对象，带「你具有……」，按 Duration$ 到期。
/// 带攻防、关键字几选一、按对手展开（DefinedKW$）、隐藏关键字、动态保护的不在此列，照旧走生物增益。
pub fn player_pump_wanted(p: &Params, own: Option<&TargetSlot>) -> bool {
    let Some(kw) = p.peek("KW") else { return false };
    if ["NumAtt", "NumDef", "DefinedKW", "KWChoice", "PumpZone"].iter().any(|k| p.peek(k).is_some()) || kw.contains("Protection:") || kw.contains("HIDDEN") {
        return false;
    }
    match own {
        Some(s) => s.valid.is_players_only(),
        // 「你和你操控的永久物」（夏日帷幕、黎明休战）：牌手那一半走效果对象，永久物那一半照常增益
        // `Valid Player.Leader`（身份局先知）：按条件筛出的牌手
        None => {
            matches!(p.peek("Defined"), Some("You" | "Player" | "Opponent" | "Player.Opponent"))
                || p.peek("Defined").is_some_and(|d| d.starts_with("You & "))
                || p.peek("Defined").and_then(|d| d.strip_prefix("Valid ")).is_some_and(|v| crate::card::filter::valid::ValidExpr::parse(v).is_ok_and(|v| v.is_players_only()))
        }
    }
}

pub fn compile_player_pump(p: &mut Params, svars: &BTreeMap<String, String>, own_slot: Option<usize>, last_slot: Option<usize>) -> Result<Effect, Unsupported> {
    let kw = p.take("KW").ok_or_else(|| Unsupported("Pump 缺 KW".into()))?;
    let statics = StaticAbility::compile(&format!("Mode$ Continuous | Affected$ You | AddKeyword$ {kw} | Description$ x"), svars)?;
    let duration = match p.take("Duration") {
        None => crate::card::duration::Duration::EndOfTurn,
        Some(d) => crate::card::duration::Duration::parse(&d)?,
    };
    let mut defined = p.take("Defined");
    // 「你 & 别的对象」：别的对象照常获得这些关键字
    let mut objects = None;
    if let Some(rest) = defined.as_deref().and_then(|d| d.strip_prefix("You & ")) {
        let keywords = kw.split('&').map(|k| crate::card::Keyword::parse_granted(k.trim())).collect::<Result<Vec<_>, _>>()?;
        objects = Some(Effect::Pump { power: Amount::Fixed(0), toughness: Amount::Fixed(0), keywords, who: parse_defined(rest.trim(), last_slot)?, permanent: duration == crate::card::duration::Duration::Permanent });
        if !matches!(duration, crate::card::duration::Duration::EndOfTurn | crate::card::duration::Duration::Permanent) {
            return Err(Unsupported("你和永久物一起获得关键字、持续时间不是到回合结束".into()));
        }
        defined = Some("You".into());
    }
    let owner = match (own_slot, defined) {
        (Some(i), _) => Who::Slot(i),
        (None, Some(d)) => parse_defined(&d, last_slot)?,
        (None, None) => return Err(Unsupported("牌手增益没有作用对象".into())),
    };
    let spec = EffectSpec {
        name: None,
        statics,
        triggers: vec![],
        replacements: vec![],
        duration,
        remember: vec![],
        imprint: None,
        exile_on_moved: None,
        forget_on_moved: None,
        owner: Some(owner),
        chosen_number: None,
        unique: false,
        more: Default::default(),
    };
    let player = Effect::Flow(Box::new(FlowEffect::CreateEffect(Box::new(spec))));
    Ok(match objects {
        None => player,
        Some(o) => Effect::Fxp(Box::new(crate::card::effects::params::FxpEffect::Seq(vec![player, o]))),
    })
}
