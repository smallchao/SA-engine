//! 效果与效果参数的长尾：换区的各种附加项（进场带指示物、直到来源离场、随机、指定牌手……）、
//! 分配伤害与分配指示物、几种少见的效果。只认领真的实现了语义的参数；执行在 crate::effects::extra。
//!
//! 已有效果的扩展写法由 `ability::compile_node` 里的钩子按「参数超出老写法」转到这里，
//! 老写法照旧走原来的路，互不干扰。

use std::collections::BTreeMap;

use serde::Serialize;

use crate::card::ability::{parse_defined, Ability, Amount, Defined, Effect, TargetSlot, Who};
use crate::card::script::Params;
use crate::card::statics::StaticAbility;
use crate::card::filter::valid::ValidExpr;
use crate::card::{CounterKind, Unsupported};
use crate::state::Zone;

pub use crate::card::statics::layer_mods::{compile_zone_static, take_continuous, TailMod, TailStatic};

fn bad(s: impl Into<String>) -> Unsupported {
    Unsupported(s.into())
}

/// 进场（或进某区）时的附加项。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct EntryOpts {
    pub tapped: bool,
    /// 在谁的操控下进战场（GainControl$）；None＝主人
    pub controller: Option<Who>,
    /// 带着这些指示物进场（WithCountersType$／WithCountersAmount$）
    pub counters: Vec<(CounterKind, Amount)>,
    /// 结附在谁身上进场（AttachedTo$）
    pub attach_to: Option<Who>,
    /// 以转化状态进场
    pub transformed: bool,
    /// 面朝下放逐；`may_look`：放逐它的人可以看
    pub face_down: bool,
    pub may_look: bool,
    /// 进场后套上的持续效果（StaticEffect$，611.2e）
    pub static_effect: Option<Box<StaticAbility>>,
    /// 放逐的牌算作「由效果的来源放逐」（ExiledWithEffectSource$：命令区效果替它的来源记）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub exiled_with_host: bool,
    /// 放逐的牌不算「由来源放逐」（NoExiledWith$）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub no_exiled_with: bool,
    /// 上面那个持续效果只在这个条件成立时才套（StaticEffectCheckSVar$）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub static_if: Option<Box<crate::card::ability::Condition>>,
    /// 进牌库的位置：0 顶、-1 底、n 从顶数第 n+1 张
    pub lib_pos: Option<Amount>,
    /// 直到来源离开战场（Duration$ UntilHostLeavesPlay，610.3）
    pub until_host_leaves: bool,
    /// 那样还回来、在你的操控下进战场时触发的异能（ReturnAbility$：「当被放逐的牌这样在你的操控下进战场时……」）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub return_ability: Option<Box<crate::card::Ability>>,
    /// 进战场时就在进攻（不算宣告进攻，508.4）
    pub attacking: Option<crate::card::effects::variants::AttackAs>,
    /// 放逐后成为预示的牌（Foretold$）；`Some(true)`：预示费用是法术力费用减 {2}（ForetoldCost$）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub foretold: Option<bool>,
    /// 面朝下进战场，面朝下时是这个样子（类别行，攻防）：「它是 2/2 赛博人神器生物」
    #[serde(skip_serializing_if = "Option::is_none")]
    pub face_down_as: Option<(String, Option<(i32, i32)>)>,
    /// 带着来源（效果对象）记下的那些指示物进场（WithNotedCounters$）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub noted_counters: bool,
}

/// 面朝下时的样子（708.2 之外由效果指定的特征）。
pub fn face_down_def(types: &str, pt: Option<(i32, i32)>) -> Result<crate::card::CardDef, Unsupported> {
    let pt = pt.map(|(p, t)| format!("
PT:{p}/{t}")).unwrap_or_default();
    crate::card::CardDef::parse_face(&format!("Name:
ManaCost:no cost
Types:{types}{pt}"))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MoveSpec {
    /// 连同这些一起（ThisDefinedAndTgts$：自己和目标）
    pub also: Option<Who>,
    /// 可以改去的地方（DestinationAlternative$）：(区, 牌库位置, 谁决定)
    pub alt: Option<(Zone, Option<Amount>, Option<Who>)>,
    pub who: Who,
    /// 只移还在这些区的（已知来源的换区，400.7）
    pub origin: Option<Vec<Zone>>,
    pub to: Zone,
    pub shuffle: bool,
    pub opts: EntryOpts,
    /// 放到牌库顶的几张由这位牌手排先后（「以任意顺序放在牌库顶」，Chooser$）
    pub order_by: Option<Who>,
    /// 改去别处的前提（DestAltSVar$ 与 DestAltSVarCompare$，默认 ≥ 1）；`true`＝满足就必须改，不问
    pub alt_if: Option<(Box<crate::card::ability::Condition>, bool)>,
    /// 算作搜寻过牌库（Searched$：先「选」好、再放进战场的那种搜寻）
    pub searched: bool,
    /// 以随机顺序放（RandomOrder$：「以随机顺序放到牌库底」）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub random_order: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FetchSpec {
    pub from: Vec<Zone>,
    pub valid: ValidExpr,
    /// None＝全部（`ChangeNum$ All`）
    pub count: Option<Amount>,
    pub to: Zone,
    /// 从谁的区里找（DefinedPlayer$，或目标牌手）；None＝来源／见 `all_players`
    pub players: Option<Who>,
    /// 所有牌手的这些区（从坟场、战场找且没指定牌手时）
    pub all_players: bool,
    /// 谁来选（Chooser$）；None＝区的主人
    pub chooser: Option<Who>,
    pub mandatory: bool,
    pub random: bool,
    /// 找过牌库就洗
    pub shuffle: bool,
    /// 挑的牌名字要各不相同
    pub different_names: bool,
    pub opts: EntryOpts,
    /// 可以改去的地方与前提（同 MoveSpec）
    pub alt: Option<(Zone, Option<Amount>, Option<Who>)>,
    pub alt_if: Option<(Box<crate::card::ability::Condition>, bool)>,
    /// 挑出来的这组牌之间的要求
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<PickRule>,
    /// 只从这些点名的牌里挑（ChooseFromDefined$），不算搜寻
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pool: Option<Who>,
    /// 挑出的这堆先洗乱再放（ShuffleChangedPile$：「面朝下成一堆并洗乱」）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub shuffle_pile: bool,
    /// 进战场后结附到你选的一个符合的永久物上（AttachAfter$：「放进战场并装备给你操控的一个生物」）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attach_after: Option<ValidExpr>,
    /// 没有去处：找出来亮给大家、记住，牌留在原处（后面的效果按记住的牌处理）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub reveal_only: bool,
    /// 找到的牌要亮给大家（Reveal$ True，或去的不是战场且点了具体筛选；NoReveal$ 除外）
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reveal_found: bool,
}

/// 搜寻挑出的一组牌要满足的搭配（校验回答时查）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum PickRule {
    /// 法术力值各不相同
    DifferentCmc,
    /// 力量各不相同
    DifferentPower,
    /// 共有一个地类别
    ShareLandType,
    /// 力量总和至多这么多
    TotalPowerAtMost(Amount),
    /// 挑了的话，其中至少有这么多种牌类别
    TotalTypesAtLeast(Amount),
    /// 法术力值总和至多这么多
    TotalCmcAtMost(Amount),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MoveAllSpec {
    pub valid: ValidExpr,
    pub from: Vec<Zone>,
    pub to: Zone,
    /// 只动这些牌手的（目标牌手、Defined$）
    pub players: Option<Who>,
    pub shuffle: bool,
    /// 以随机顺序放
    pub random_order: bool,
    pub opts: EntryOpts,
    /// 最多动这么多张（`TypeLimit$`）；从牌库来的从顶上数
    pub limit: Option<Amount>,
}

/// `AlterAttribute$` 改的那项标记。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Attribute {
    /// 放逐区里的牌成为已策划（702.170：之后的回合可以不付法术力费用、按法术时机施放）
    Plotted,
    /// 坐骑本回合已上鞍（702.171）
    Saddled,
    /// 无限宝石已驾驭（它的 ∞ 异能起作用）
    Harnessed,
    /// 成为你的指挥官
    Commander,
    /// 有预备咒语的生物成为已准备
    Prepared,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum TailEffect {
    Move(Box<MoveSpec>),
    Fetch(Box<FetchSpec>),
    MoveAll(Box<MoveAllSpec>),
    Damage(Box<crate::card::effects::variants::DamageSpec>),
    Counters(Box<crate::card::effects::variants::CounterSpec>),
    Dig(Box<crate::card::effects::variants::DigSpec>),
    Token(Box<crate::card::effects::variants::TokenSpec>),
    Animate(Box<crate::card::effects::variants::AnimateSpec>),
    Discard(Box<crate::card::effects::variants::DiscardSpec>),
    /// 回合结束时处理（AtEOT$）：前一个效果碰过的对象
    /// `cond`：到时条件成立才处理（`AtEOTCondition$`，「除非你有城市的祝福」）
    AtEot { action: crate::card::effects::variants::EotAction, what: EotWhat, own_mark: bool, cond: Option<Box<crate::card::ability::Condition>> },
    /// 防止本回合所有战斗伤害
    Fog,
    /// 结束来源身上「给了它这条异能」的那个变身效果（触手虫的「支付……来结束此效果」）
    EndAnimate,
    /// 土之驭（Earthbend n）：目标地成为 0/0 敏捷生物、放 n 个 +1/+1，死去或被放逐时横置着回来
    Earthbend { who: Who, amount: Amount },
    /// 给来源这张牌记下一个数（`Pump | NoteNumber$ X`），离场换区也带着；`Count$NotedNumber` 读它
    NoteNumber(Amount),
    /// 从你开始每位牌手可以付任意点生命，一直轮到没人付为止；每付 1 点生命，付的人得到一个这种衍生物（Plague of Vermin）
    PayLifeTokens { script: String },
    /// Raging River：每位防御牌手把没有飞行的生物分成「左」「右」两堆，再为每个进攻生物选左或右；
    /// 它只能被有飞行的生物和所选那一堆的生物阻挡
    RagingRiver,
    /// 轮抓一条异能（Enter the Eternities）：从 `options`（异能原文）里随机亮出三条挑一条，挑中的下标记在来源名下的 `slot`
    DraftAbility { slot: String, options: Vec<String> },
    /// 用轮抓来的异能拼一个鹏洛客衍生物：牌名、颜色照记住的那个生物，忠诚指示物放 `loyalty` 个。
    /// `slots` 每项是（记下标的名字，各选项的起动式异能那一行）；`svars` 是这些异能要用的 SVar 行
    WalkerToken { script: String, slots: Vec<(String, Vec<String>)>, svars: String, loyalty: Amount },
    /// 赋能：没有这类衍生物鹏洛客就先产生一个，再给其中一个放忠诚指示物
    Empower { who: Who, subtype: String, amount: Amount },
    /// 相位（702.26）；`toggle`：相位已离开的改为相位回来
    Phases { who: Option<Who>, all: Option<ValidExpr>, toggle: bool, opts: PhaseOpts },
    /// 看牌库顶几张、按任意顺序放回；`may_shuffle`：也可以改为洗牌；`arranger`：由别人来看、来排（默认效果的操控者）
    Rearrange { who: Who, amount: Amount, may_shuffle: bool, arranger: Option<Who> },
    /// 孵化 n（701.53）
    Incubate { who: Who, amount: Amount, times: Amount },
    /// 显化恐惧（701.60）
    ManifestDread { who: Who, times: Amount, remember: bool },
    /// 发现 n（701.57）
    Discover { who: Who, amount: Amount, remember: bool },
    /// 移动指示物：`kind` 为空＝任选一种；`all_kinds`：全部种类；`amount` 为空＝全部；`any_number`：任选个数
    /// `more`：从多个来源移、移到多个去处、「每种它没有的」（见 [`MoveMore`]）
    MoveCounter { from: Who, to: Who, kind: Option<CounterKind>, all_kinds: bool, amount: Option<Amount>, any_number: bool, more: Option<Box<MoveMore>> },
    /// 起动限制（card/activated/limits.rs）：起动前查，结算时什么也不做
    Restrict(Box<crate::card::activated::limits::ActRestrict>),
    /// 由这位牌手决定要不要执行接下来的 `skip` 个节点（None＝剩下全部）；不要就跳过
    Decide { who: Who, skip: Option<usize> },
    /// 伤害效果的扩展写法之外，增益的持续时间（直到你下个回合、只要你操控……）
    Pump(Box<crate::card::effects::variants::PumpSpec>),
    /// 把某个结附物（Object$）结附到目标上
    AttachObject { object: Who, to: Who },
    /// 横置不重置（exert）来源：它的操控者下一个重置步骤不重置它
    Exert,
    /// 反击，之后那张牌去别的区（「反击，并放逐之」）
    CounterTo { who: Who, to: Zone, bottom: bool },
    /// 移出战斗；`unblock`：只被它挡住的进攻生物变成未被阻挡（UnblockCreaturesBlockedOnlyBy）
    RemoveFromCombat { who: Who, unblock: bool },
    /// 每个来源各自造成伤害（数量按来源自己算）
    EachDamage { damagers: Option<Who>, valid: Option<ValidExpr>, to: Who, amount: Amount, mode: EachDamageMode },
    /// 跳过这些牌手的下一个某步骤（或整个阶段的各步骤）
    SkipSteps { who: Who, steps: Vec<crate::state::Step>, window: SkipWindow },
    /// 重置至多 n 个符合的
    UntapUpTo { valid: ValidExpr, amount: Amount },
    /// 给点名的牌手加法术力
    ManaTo { produce: crate::card::ManaProduce, amount: Amount, who: Who },
    PumpAll { valid: ValidExpr, power: Amount, toughness: Amount, keywords: Vec<crate::card::Keyword>, duration: crate::card::duration::Duration },
    /// 分成两堆（Fact or Fiction 一类）
    TwoPiles(Box<PilesSpec>),
    /// 逐类牺牲：每类各牺牲一个（「牺牲一个神器和一个地」）
    SacEach { valids: Vec<ValidExpr>, who: Who },
    /// 成为（或不再是）被怀疑的（701.60：有威慑、不能阻挡）
    Suspect { who: Who, on: bool },
    /// 改变一项标记（`AlterAttribute$`）：可以施放的「已策划」、坐骑「已上鞍」、「已驾驭」、成为指挥官、「已准备」
    Attribute { who: Who, attr: Attribute, on: bool },
    /// 案件被破解（702.169 之外的 AlterAttribute Solved，见 crate::filter::players_defined）
    Solve { who: Who },
    /// 从符合的永久物上各移去指示物（`kind` 为空＝所有种类，`amount` 为空＝全部）
    RemoveCounterAll { valid: ValidExpr, kind: Option<CounterKind>, amount: Option<Amount> },
    /// 把来源记住的换成这些（结算中展开出来的，脚本里没有）
    SetRemembered(Vec<crate::state::Target>),
    /// 目标位的附加限制：目标要由这些牌手操控（`who`），或同一目标位的目标由同一位牌手操控。
    /// 选目标时查，结算时什么也不做
    /// `relate`：目标与另一目标位（父目标）的关系（共有列出的某个牌类别、法术力值／力量不超过它的）
    TargetRule { slot: usize, who: Option<Who>, same_controller: bool, relate: Option<(Who, Relate)> },
}

/// 目标与父目标的关系（交换控制权一类：「与它共有其中某个类别的另一个目标永久物」）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Relate {
    /// 与父目标共有这些牌类别里的一个（`TargetsWithSharedCardType$ ParentTarget`＋`TargetsWithSharedTypes$`）
    SharesType(Vec<crate::card::CardType>),
    /// 法术力值不超过父目标的（`TargetsWithRelatedProperty$ LECMC`）
    CmcAtMost,
    /// 力量不超过父目标的（`TargetsWithRelatedProperty$ LEPower`）
    PowerAtMost,
    /// 不是父目标（「任意另一个目标」：`ValidTgts$ Any.NotDefinedParentTarget`）
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PilesSpec {
    /// 谁的牌（目标牌手或点名的）
    pub who: Who,
    pub separator: Option<Who>,
    pub chooser: Option<Who>,
    pub zone: Option<Zone>,
    pub valid: ValidExpr,
    pub cards: Option<Who>,
    pub chosen: Vec<crate::card::ability::Node>,
    pub unchosen: Vec<crate::card::ability::Node>,
    /// 之后记住选中的那堆
    pub remember_chosen: bool,
    /// 面朝下的堆：`Some(false)`＝一堆面朝下一堆面朝上（分出来的那堆面朝下），`Some(true)`＝两堆都面朝下
    #[serde(skip_serializing_if = "Option::is_none")]
    pub face_down: Option<bool>,
    /// 两堆已经点名好了，不用分（DefinedPiles$）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub piles: Option<(Who, Who)>,
    /// 「左」「右」两堆：分出来的是左堆（选中），剩下的是右堆，不用再选（LeftRightPile$）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub left_right: bool,
    /// 只分牌库顶这么多张（DefinedCards$ Top_n_OfLibrary）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top: Option<u32>,
}

/// AtEOT 管的是哪些对象。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum EotWhat {
    /// 前一个效果换过区的（新对象）
    Changed,
    /// 前一个效果产生的衍生物
    Tokens,
    Objects(Who),
}

impl TailEffect {
    pub fn needs_decisions(&self) -> bool {
        use crate::card::effects::variants::CounterHow;
        match self {
            TailEffect::Fetch(f) => !f.random || f.alt.is_some() || f.attach_after.is_some(),
            TailEffect::Move(m) if m.alt.is_some() || m.order_by.is_some() => true,
            TailEffect::Move(_) | TailEffect::MoveAll(_) | TailEffect::Token(_) | TailEffect::Animate(_) | TailEffect::AtEot { .. } => false,
            TailEffect::Damage(d) => d.divided || d.choose.as_ref().is_some_and(|c| !c.random),
            TailEffect::Counters(c) => c.divided || matches!(c.how, CounterHow::Bolster | CounterHow::Choose(..) | CounterHow::PickKind(_) | CounterHow::EachKindAmong { .. } | CounterHow::SharedKeywords(_) | CounterHow::ExistingKind { .. } | CounterHow::ChooseEach(_) | CounterHow::Divided(_)),
            TailEffect::Dig(_) | TailEffect::Discard(_) => true,
            TailEffect::Phases { opts, .. } => opts.any_number,
            TailEffect::PayLifeTokens { .. } | TailEffect::RagingRiver | TailEffect::DraftAbility { .. } => true,
            TailEffect::WalkerToken { .. } => false,
            TailEffect::Fog | TailEffect::EndAnimate | TailEffect::NoteNumber(_) | TailEffect::Earthbend { .. } | TailEffect::Incubate { .. } | TailEffect::Restrict(_) | TailEffect::Pump(_) | TailEffect::AttachObject { .. } => false,
            TailEffect::Decide { .. } => true,
            TailEffect::Exert | TailEffect::CounterTo { .. } | TailEffect::RemoveFromCombat { .. } | TailEffect::EachDamage { .. } | TailEffect::SkipSteps { .. } | TailEffect::PumpAll { .. } => false,
            TailEffect::UntapUpTo { .. } | TailEffect::TwoPiles(_) | TailEffect::SacEach { .. } => true,
            TailEffect::SetRemembered(_) | TailEffect::TargetRule { .. } | TailEffect::Suspect { .. } | TailEffect::Attribute { .. } | TailEffect::Solve { .. } | TailEffect::RemoveCounterAll { .. } => false,
            // 选过的颜色从记忆里取，不用问
            TailEffect::ManaTo { produce, .. } => !matches!(produce, crate::card::ManaProduce::Color(_) | crate::card::ManaProduce::Colorless | crate::card::ManaProduce::Chosen),
            TailEffect::Empower { .. } | TailEffect::Rearrange { .. } | TailEffect::ManifestDread { .. } | TailEffect::Discover { .. } => true,
            TailEffect::MoveCounter { kind, any_number, more, .. } => (kind.is_none() && !more.as_ref().is_some_and(|m| m.each_not_on)) || *any_number,
        }
    }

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
        let fix_opts = |o: &mut EntryOpts| {
            if let Some(Who::Slot(i)) = &mut o.controller {
                *i += offset;
            }
            if let Some(Who::Slot(i)) = &mut o.attach_to {
                *i += offset;
            }
        };
        match self {
            TailEffect::Move(m) => {
                fix(&mut m.who);
                fix_opt(&mut m.also);
                fix_opt(&mut m.order_by);
                fix_opts(&mut m.opts);
                if let Some((_, _, Some(Who::Slot(i)))) = &mut m.alt {
                    *i += offset;
                }
            }
            TailEffect::Fetch(f) => {
                fix_opt(&mut f.players);
                fix_opt(&mut f.chooser);
                fix_opt(&mut f.pool);
                fix_opts(&mut f.opts);
                if let Some((_, _, Some(Who::Slot(i)))) = &mut f.alt {
                    *i += offset;
                }
            }
            TailEffect::MoveAll(m) => {
                fix_opt(&mut m.players);
                fix_opts(&mut m.opts);
            }
            TailEffect::Damage(d) => {
                fix(&mut d.to);
                if let Some(Defined::Mem(crate::card::effects::flow::MemRef::Slot(i))) = &mut d.source {
                    *i += offset;
                }
                if let Some((Some(w), _)) = &mut d.exile_if_dies {
                    fix(w);
                }
                if let Some(w) = &mut d.divider {
                    fix(w);
                }
            }
            TailEffect::Counters(c) => {
                fix(&mut c.who);
                if let crate::card::effects::variants::CounterHow::CopyFrom(w, _) = &mut c.how {
                    fix(w);
                }
            }
            TailEffect::Dig(d) => {
                fix(&mut d.who);
                fix_opt(&mut d.chooser);
                fix_opt(&mut d.looker);
                fix_opt(&mut d.exiler);
                fix_opts(&mut d.opts);
            }
            TailEffect::Token(t) => {
                fix(&mut t.owner);
                fix_opt(&mut t.attach_to);
                if let Some(crate::card::effects::variants::AttackAs::Defined(w)) = &mut t.attacking {
                    fix(w);
                }
            }
            TailEffect::Animate(a) => fix_opt(&mut a.who),
            TailEffect::Discard(d) => {
                fix(&mut d.who);
                fix_opt(&mut d.chooser);
            }
            TailEffect::AtEot { what: EotWhat::Objects(w), .. } => fix(w),
            TailEffect::AtEot { .. } | TailEffect::Fog | TailEffect::EndAnimate | TailEffect::Restrict(_) | TailEffect::Exert | TailEffect::UntapUpTo { .. } | TailEffect::PumpAll { .. } => {}
            TailEffect::CounterTo { who, .. } | TailEffect::RemoveFromCombat { who, .. } | TailEffect::SkipSteps { who, .. } | TailEffect::ManaTo { who, .. } | TailEffect::SacEach { who, .. } | TailEffect::Suspect { who, .. } | TailEffect::Attribute { who, .. } | TailEffect::Solve { who } => fix(who),
            TailEffect::EachDamage { damagers, to, .. } => {
                fix_opt(damagers);
                fix(to);
            }
            TailEffect::TwoPiles(s) => {
                fix(&mut s.who);
                fix_opt(&mut s.separator);
                fix_opt(&mut s.chooser);
                fix_opt(&mut s.cards);
                if let Some((a, b)) = &mut s.piles {
                    fix(a);
                    fix(b);
                }
                for n in s.chosen.iter_mut().chain(s.unchosen.iter_mut()) {
                    *n = n.shifted(offset);
                }
            }
            TailEffect::SetRemembered(_) | TailEffect::RemoveCounterAll { .. } | TailEffect::NoteNumber(_) | TailEffect::PayLifeTokens { .. } | TailEffect::RagingRiver | TailEffect::DraftAbility { .. } | TailEffect::WalkerToken { .. } => {}
            TailEffect::TargetRule { slot, who, relate, .. } => {
                *slot += offset;
                fix_opt(who);
                if let Some((Who::Slot(i), _)) = relate {
                    *i += offset;
                }
            }
            TailEffect::Earthbend { who, .. }
            | TailEffect::Empower { who, .. }
            | TailEffect::Incubate { who, .. }
            | TailEffect::ManifestDread { who, .. }
            | TailEffect::Discover { who, .. } => fix(who),
            TailEffect::Phases { who, .. } => fix_opt(who),
            TailEffect::Rearrange { who, arranger, .. } => {
                fix(who);
                fix_opt(arranger);
            }
            TailEffect::Decide { who, .. } => fix(who),
            TailEffect::Pump(p) => fix(&mut p.who),
            TailEffect::AttachObject { object, to } => {
                fix(object);
                fix(to);
            }
            TailEffect::MoveCounter { from, to, .. } => {
                fix(from);
                fix(to);
            }
        }
    }

    /// 换区后套上的持续效果（StaticEffect$）：原生林巨魔回场成灵气、给树林「牺牲此地：派出巨魔」。
    pub fn entry_static(&self) -> Option<&StaticAbility> {
        let opts = match self {
            TailEffect::Move(m) => &m.opts,
            TailEffect::Fetch(f) => &f.opts,
            TailEffect::MoveAll(m) => &m.opts,
            TailEffect::Dig(d) => &d.opts,
            _ => return None,
        };
        opts.static_effect.as_deref()
    }

    /// 里面带着的衍生物脚本。
    pub fn token_scripts(&self) -> Vec<String> {
        match self {
            TailEffect::Token(t) => std::iter::once(t.script.clone()).chain(t.extra.iter().cloned()).collect(),
            TailEffect::Incubate { .. } => vec![INCUBATOR.to_string()],
            TailEffect::Empower { .. } => vec![EMPOWER.to_string()],
            TailEffect::PayLifeTokens { script } => vec![script.clone()],
            // 鹏洛客衍生物本身，加上各条可选异能里产生的衍生物
            TailEffect::WalkerToken { script, slots, svars, .. } => {
                let mut out = vec![script.clone()];
                for text in slots.iter().flat_map(|(_, o)| o.iter()).chain(std::iter::once(svars)) {
                    for part in text.split("TokenScript$").skip(1) {
                        let name = part.split(['|', '\n']).next().unwrap_or("").trim();
                        if !name.is_empty() && !out.iter().any(|o| o == name) {
                            out.push(name.to_string());
                        }
                    }
                }
                out
            }
            _ => vec![],
        }
    }
}

// ---------------- 换区 ----------------

/// 老写法认识的 ChangeZone／ChangeZoneAll 参数（剩下的都是说明文字）。
const OLD_ZONE_KEYS: &[&str] = &["Origin", "Destination", "Tapped", "Shuffle", "LibraryPosition", "Transformed", "GainControl", "Mandatory", "ChangeType", "ChangeNum", "Defined", "SubAbility"];

/// 说明文字、给 AI 的，规则上不管。
fn cosmetic(k: &str) -> bool {
    k.starts_with("AI")
        || matches!(
            k,
            "SpellDescription"
                | "StackDescription"
                | "TgtPrompt"
                | "TriggerDescription"
                | "Description"
                | "PrecostDesc"
                | "CostDesc"
                | "ValidTgtsDesc"
                | "ValidDescription"
                | "ChangeTypeDesc"
                | "Secondary"
                | "IsCurse"
                | "PlayerTurnDesc"
                | "TypeDescription"
                | "SpellDescriptionSuffix"
                | "Hidden"
                | "ReplacementDescription"
                | "Reveal"
                | "NonBasicSpell"
        )
}

fn keys(p: &Params) -> Vec<String> {
    let line = p.to_line();
    line.split(" | ").filter_map(|kv| kv.split_once('$').map(|(k, _)| k.trim().to_string())).collect()
}

/// 这条 ChangeZone／ChangeZoneAll 要不要由这里编译（老写法编不了的才转过来）。
pub fn zone_wants(api: &str, p: &Params, own: Option<&TargetSlot>) -> bool {
    // 「各找一张」只有这里的搜寻会判（见 filter_x）
    if p.peek("ChangeType").is_some_and(|t| t.starts_with("EACH ")) {
        return true;
    }
    if keys(p).iter().any(|k| !OLD_ZONE_KEYS.contains(&k.as_str()) && !cosmetic(k)) {
        return true;
    }
    if api == "ChangeZoneAll" {
        return own.is_some() || p.peek("Defined").is_some() || p.peek("Shuffle").is_some() || p.peek("Tapped").is_some();
    }
    if own.is_some_and(|s| s.valid.is_players_only()) {
        return true;
    }
    if !matches!(p.peek("LibraryPosition"), None | Some("0") | Some("-1")) {
        return true;
    }
    let origin = p.peek("Origin").unwrap_or("");
    let known = own.is_some() || p.peek("Defined").is_some();
    // 从牌库／手牌／场外找牌去手牌、牌库等隐藏区（或明写 Reveal$）：找到的牌要亮出，老写法不会，交给 compile_zone
    if !known && api == "ChangeZone" && matches!(origin, "Library" | "Hand" | "Sideboard") && p.peek("NoReveal").is_none() {
        let to_hidden = p.peek("Destination").is_some_and(|d| d != "Battlefield");
        if p.peek("Reveal").is_some_and(|v| v.eq_ignore_ascii_case("true")) || (to_hidden && p.peek("ChangeType").is_some_and(|t| t != "Card")) {
            return true;
        }
    }
    if known {
        // 老写法的 GainControl 只认「放进战场」且不转化；已知对象的 ChangeNum／Mandatory 老写法不收
        // 「在某位牌手的操控下进场」（GainControl$ ChosenPlayer：潜藏密探珊迦）老写法只当「你」，也交给 compile_zone
        let gain = p.peek("GainControl").is_some_and(|g| !g.eq_ignore_ascii_case("true"))
            || (p.peek("GainControl").is_some() && (p.peek("Destination") != Some("Battlefield") || p.peek("Transformed").is_some()));
        return gain || p.peek("ChangeNum").is_some() || p.peek("Mandatory").is_some();
    }
    // 公开区来、没有目标也没说挑什么：是这张牌自己（下面 compile_zone 的默认），老写法会当成挑牌
    if matches!(origin, "Battlefield" | "Graveyard" | "Exile") && p.peek("ChangeType").is_none() && p.peek("ChangeNum").is_none() && p.peek("Hidden").is_none() {
        return true;
    }
    // 老写法的搜寻只认单一来源区，而且只翻自己的区；战场／坟场／放逐区没写 DefinedPlayer$ 是所有牌手的（Forge 同），
    // 交给这里的 all_players（致命掩盖「从对手的坟场放逐一张」、Drake Familiar「移回战场上一个结界」原来只能找自己的）
    // 放进牌库的也不收：老写法的搜寻不认牌库底、先洗再放顶（Vampiric Tutor 放顶后又洗、放牌库底的放成了顶）；
    // 手牌来的也不收：老写法不看 Mandatory$，没写就是「你可以」（Sneak Attack 原来被逼着放）
    // 「搜寻一张牌」不限条件的必须找到（701.19b，Mandatory$）：老写法一律当成可以找不到
    origin != "Library" || p.peek("Mandatory").is_some() || p.peek("Destination") == Some("Library") || p.peek("Transformed").is_some() || p.peek("GainControl").is_some()
}

pub fn parse_zone(s: &str) -> Result<Zone, Unsupported> {
    Ok(match s.trim() {
        "Battlefield" => Zone::Battlefield,
        "Hand" => Zone::Hand,
        "Graveyard" => Zone::Graveyard,
        "Library" => Zone::Library,
        "Exile" => Zone::Exile,
        "Stack" => Zone::Stack,
        "Command" | "AttractionDeck" | "ContraptionDeck" => Zone::Command,
        "Sideboard" => Zone::Sideboard,
        z => return Err(bad(format!("区域 {z}"))),
    })
}

fn parse_zones(s: &str) -> Result<Vec<Zone>, Unsupported> {
    if matches!(s.trim(), "Any" | "All") {
        return Ok(vec![Zone::Library, Zone::Hand, Zone::Battlefield, Zone::Graveyard, Zone::Exile, Zone::Stack]);
    }
    s.split(',').map(parse_zone).collect()
}

/// 面朝下（FaceDown$）：放逐就是面朝下放逐；进战场可以指定面朝下的样子。换区与看顶挑牌共用。
pub(crate) fn take_face_down(p: &mut Params, to: Zone, o: &mut EntryOpts) -> Result<(), Unsupported> {
    if !p.peek("FaceDown").is_some_and(|v| !v.eq_ignore_ascii_case("false")) {
        return Ok(());
    }
    p.take("FaceDown");
    match to {
        Zone::Exile => {
            o.face_down = true;
            o.may_look = p.flag("WithMayLook");
        }
        Zone::Battlefield => {
            let types = p.take("FaceDownSetType").map(|t| t.split('&').map(str::trim).collect::<Vec<_>>().join(" ")).unwrap_or_else(|| "Creature".into());
            let num = |v: String| v.trim().parse::<i32>().map_err(|_| bad(format!("面朝下的攻防 {v}")));
            let pt = match (p.take("FaceDownPower"), p.take("FaceDownToughness")) {
                (Some(a), Some(b)) => Some((num(a)?, num(b)?)),
                (None, None) if types.split_whitespace().any(|t| t == "Creature") => Some((2, 2)),
                (None, None) => None,
                _ => return Err(bad("面朝下只给了力量或防御力")),
            };
            face_down_def(&types, pt)?;
            o.face_down_as = Some((types, pt));
        }
        _ => return Err(bad("面朝下但不是放逐或进战场")),
    }
    Ok(())
}

/// 进场附加项（两种换区共用）。
fn take_entry(p: &mut Params, svars: &BTreeMap<String, String>, to: Zone, own: Option<usize>, last: Option<usize>) -> Result<EntryOpts, Unsupported> {
    let mut o = EntryOpts { tapped: p.flag("Tapped"), transformed: p.flag("Transformed"), ..EntryOpts::default() };
    if let Some(g) = p.take("GainControl") {
        o.controller = Some(match g.as_str() {
            "True" | "true" => Who::Defined(Defined::You),
            // 父异能的目标：自己也取目标时是前一个目标位
            "ParentTarget" => Who::Slot(own.and_then(|i| i.checked_sub(1)).or(last).ok_or_else(|| bad("ParentTarget 但没有父目标"))?),
            d => parse_defined(d, last)?,
        });
    }
    if let Some(t) = p.take("WithCountersType") {
        let n = match p.take("WithCountersAmount") {
            Some(v) => Amount::parse_at(&v, svars, own, last)?,
            None => Amount::Fixed(1),
        };
        for k in t.split(',') {
            o.counters.push((CounterKind::parse(k), n.clone()));
        }
    }
    if let Some(a) = p.take("AttachedTo") {
        if to != Zone::Battlefield {
            return Err(bad("AttachedTo 不是进战场"));
        }
        o.attach_to = Some(crate::card::filter::players_defined::attach_target(&a, last)?);
    }
    if p.flag("ExileFaceDown") {
        if to != Zone::Exile {
            return Err(bad("面朝下但不是放逐"));
        }
        o.face_down = true;
        o.may_look = p.flag("WithMayLook");
    }
    if p.flag("ExiledWithEffectSource") {
        if to != Zone::Exile {
            return Err(bad("ExiledWithEffectSource 不是放逐"));
        }
        o.exiled_with_host = true;
    }
    o.no_exiled_with = p.flag("NoExiledWith");
    // 谁放的指示物（`WithCountersPlacer$`）：card/effects/params.rs 包一层 Placer
    o.noted_counters = p.flag("WithNotedCounters");
    if p.flag("Foretold") {
        if to != Zone::Exile {
            return Err(bad("预示但不是放逐"));
        }
        o.foretold = Some(p.flag("ForetoldCost"));
    }
    take_face_down(p, to, &mut o)?;
    if let Some(name) = p.take("StaticEffect") {
        let line = svars.get(&name).ok_or_else(|| bad(format!("找不到 {name}")))?;
        let mut st = StaticAbility::compile(line, svars)?;
        if st.len() != 1 || !matches!(st[0].def, crate::card::StaticDef::Continuous { .. }) {
            return Err(bad("StaticEffect 的写法"));
        }
        o.static_effect = Some(Box::new(st.remove(0)));
        if let Some(v) = p.take("StaticEffectCheckSVar") {
            let (cmp, rhs) = crate::card::count::turn_stats::parse_cmp(&p.take("StaticEffectSVarCompare").unwrap_or_else(|| "GE1".into()), svars)?;
            o.static_if = Some(Box::new(crate::card::count::turn_stats::compare(Amount::parse_at(&v, svars, own, last)?, cmp, rhs)));
        }
    }
    match p.take("Duration").as_deref() {
        None => {}
        Some("UntilHostLeavesPlay") => o.until_host_leaves = true,
        Some(d) => return Err(bad(format!("换区的持续时间 {d}"))),
    }
    if let Some(name) = p.take("ReturnAbility") {
        if !o.until_host_leaves {
            return Err(bad("ReturnAbility 不是直到来源离场"));
        }
        // 只认「在你的操控下回来」这一种
        if p.take("ReturnValid").as_deref() != Some("Card.IsTriggerRemembered+YouCtrl") {
            return Err(bad("ReturnAbility 的 ReturnValid"));
        }
        let line = svars.get(&name).ok_or_else(|| bad(format!("找不到 {name}")))?;
        o.return_ability = Some(Box::new(crate::card::ability::compile(line, svars)?));
    }
    if let Some(a) = p.take("Attacking") {
        if to != Zone::Battlefield {
            return Err(bad("Attacking 不是进战场"));
        }
        o.attacking = Some(crate::card::effects::variants::attack_as(&a, last)?);
    }
    if let Some(v) = p.take("LibraryPosition") {
        if to != Zone::Library {
            return Err(bad("LibraryPosition 不是进牌库"));
        }
        o.lib_pos = Some(Amount::parse_at(&v, svars, own, last)?);
    }
    Ok(o)
}

/// ChangeZone／ChangeZoneAll 的完整写法。`slots` 是这条异能已有的目标位。
pub fn compile_zone(api: &str, p: &mut Params, svars: &BTreeMap<String, String>, slots: &[TargetSlot], own: Option<usize>, last: Option<usize>) -> Result<Effect, Unsupported> {
    // 放进战场时就在阻挡那个进攻生物：套上衍生物阻挡的那一层（card/effects/params.rs 的 BlockingNew）
    if let Some(d) = p.take("Blocking") {
        if p.peek("Destination") != Some("Battlefield") {
            return Err(bad("Blocking 不是进战场"));
        }
        let attacker = crate::card::effects::variants::defined_at(&d, own, last)?;
        let inner = compile_zone(api, p, svars, slots, own, last)?;
        return Ok(crate::card::effects::params::fxp(crate::card::effects::params::FxpEffect::BlockingNew { inner: Box::new(inner), attacker }));
    }
    let origin = p.take("Origin").map(|o| parse_zones(&o)).transpose()?;
    // 没写去处的搜寻（「亮出……由对手选一张」的第一步）：找出来亮出、记住，牌不动
    let reveal_only = api == "ChangeZone" && p.peek("Destination").is_none() && p.peek("ChangeType").is_some() && p.peek("Defined").is_none() && own.is_none();
    let to = match p.take("Destination") {
        Some(d) => parse_zone(&d)?,
        None if reveal_only => Zone::Library,
        None => return Err(bad(format!("{api} 缺 Destination"))),
    };
    // 「找不到也要洗」之外的洗牌确认：我们总是洗（没有限制搜寻的效果）
    p.take("ShuffleNonMandatory");
    p.take("SelectPrompt");
    let no_reveal = p.take("NoReveal").is_some_and(|v| !v.eq_ignore_ascii_case("false"));
    let explicit_reveal = p.flag("Reveal");
    p.take("OptionalPrompt");
    let shuffle_flag = if p.flag("NoShuffle") { Some(false) } else { p.take("Shuffle").map(|v| v.eq_ignore_ascii_case("true")) };
    // 「不看」只影响亮出与「搜寻」触发，挑法照旧；群体换区本来就把各来源区都算上
    p.take("NoLooking");
    if api == "ChangeZoneAll" {
        p.take("UseAllOriginZones");
    }
    let random_order = p.flag("RandomOrder");
    let different_names = p.flag("DifferentNames");
    // 可以（或必须）改去别处：「若已增幅，改为放进战场」「可以改为放进战场」
    let alt = match p.take("DestinationAlternative") {
        None => None,
        Some(z) => {
            let zone = parse_zone(&z)?;
            let pos = p.take("LibraryPositionAlternative").map(|v| Amount::parse_at(&v, svars, own, last)).transpose()?;
            let decider = p.take("AlternativeDecider").map(|d| parse_defined(&d, own.or(last))).transpose()?;
            Some((zone, pos, decider))
        }
    };
    let alt_if = match p.take("DestAltSVar") {
        None => None,
        Some(_) if alt.is_none() => return Err(bad("DestAltSVar 没有 DestinationAlternative")),
        Some(v) => {
            let (v, must) = match v.strip_prefix("MANDATORY ") {
                Some(r) => (r.to_string(), true),
                None => (v, false),
            };
            let (cmp, rhs) = crate::card::count::turn_stats::parse_cmp(&p.take("DestAltSVarCompare").unwrap_or_else(|| "GE1".into()), svars)?;
            Some((Box::new(crate::card::count::turn_stats::compare(Amount::parse_at(&v, svars, own, last)?, cmp, rhs)), must))
        }
    };
    if api == "ChangeZoneAll" {
        // 筛选里的变量本来就按 SVar 取值（Forge 要先文字替换）；「是否……」只是提问文字
        p.take("AbilityCount");
        p.take("OptionQuestion");
        // 「坟场最上面那张」本来就只有一张
        if p.peek("ChangeNum") == Some("1") && p.peek("ChangeType").is_some_and(|t| t.contains("TopGraveyard")) {
            p.take("ChangeNum");
        }
        let valid = ValidExpr::parse(&p.take("ChangeType").ok_or_else(|| bad("ChangeZoneAll 缺 ChangeType"))?)?;
        let from = origin.ok_or_else(|| bad("ChangeZoneAll 缺 Origin"))?;
        let players = match (own, p.take("Defined")) {
            (Some(i), _) if slots[i].valid.is_players_only() => Some(Who::Slot(i)),
            (Some(_), _) => return Err(bad("ChangeZoneAll 取牌作目标")),
            (None, Some(d)) => Some(parse_defined(&d, last)?),
            (None, None) => None,
        };
        let opts = take_entry(p, svars, to, own, last)?;
        if opts.attach_to.is_some() || opts.until_host_leaves || alt.is_some() {
            return Err(bad("ChangeZoneAll 的附加项"));
        }
        let shuffle = shuffle_flag.unwrap_or(false);
        if different_names {
            return Err(bad("ChangeZoneAll 的参数 DifferentNames"));
        }
        let limit = p.take("TypeLimit").map(|v| Amount::parse_at(&v, svars, own, last)).transpose()?;
        return Ok(tail(TailEffect::MoveAll(Box::new(MoveAllSpec { valid, from, to, players, shuffle, random_order, opts, limit }))));
    }
    let also = match p.take("ThisDefinedAndTgts") {
        None => None,
        // 父异能的目标：自己也取目标时是前一个目标位
        Some(d) if d == "ParentTarget" => Some(Who::Slot(own.and_then(|i| i.checked_sub(1)).ok_or_else(|| bad("ParentTarget 但没有父目标"))?)),
        Some(d) => Some(parse_defined(&d, last)?),
    };
    let pool = p.take("ChooseFromDefined").map(|d| crate::card::effects::params::defined_filtered(&d, own, last)).transpose()?;
    let hidden = pool.is_some() || p.flag("Hidden") || origin.as_ref().map_or(true, |z| z.iter().any(|z| matches!(z, Zone::Library | Zone::Hand | Zone::Sideboard)));
    let player_slot = own.filter(|&i| slots[i].valid.is_players_only());
    let defined = p.take("Defined");
    // 已知对象：目标（牌）、点名的，或没有 Hidden 也没写挑什么时默认是自己（公开区写了 ChangeType 的是挑牌）
    if (own.is_some() && player_slot.is_none()) || defined.is_some() || (!hidden && p.peek("ChangeType").is_none()) {
        let who = match (own, defined) {
            (Some(i), Some(d)) if matches!(d.as_str(), "Targeted" | "TargetedCard") => Who::Slot(i),
            (Some(_), Some(d)) => return Err(bad(format!("ChangeZone 同时有目标与点名 {d}"))),
            (Some(i), None) => Who::Slot(i),
            (None, Some(d)) => crate::card::effects::flow::parse_any_defined(&d, None, last)?,
            (None, None) => Who::Defined(Defined::Itself),
        };
        if p.peek("ChangeType").is_some() || p.peek("AtRandom").is_some() {
            return Err(bad("已知对象的换区带了搜寻参数"));
        }
        // 对象已经点名了，「从谁的区」只是复述
        p.take("DefinedPlayer");
        let searched = p.flag("Searched");
        // 挑的人：已知对象没什么可挑，只剩「放到牌库顶的先后由他排」
        let order_by = match p.take("Chooser") {
            None => None,
            Some(_) if to != Zone::Library || !matches!(p.peek("LibraryPosition"), None | Some("0")) => return Err(bad("已知对象的换区带了搜寻参数")),
            Some(d) => Some(parse_defined(&d, own.or(last))?),
        };
        // 已知对象的 ChangeNum 只是说明「一张」，Mandatory 同理
        p.take("ChangeNum");
        p.take("Mandatory");
        let opts = take_entry(p, svars, to, own, last)?;
        if opts.transformed && to != Zone::Battlefield {
            return Err(bad("Transformed 不是放进战场"));
        }
        let shuffle = shuffle_flag.unwrap_or(false);
        return Ok(tail(TailEffect::Move(Box::new(MoveSpec { also, alt, who, origin, to, shuffle, opts, order_by, alt_if, searched, random_order }))));
    }
    // 从隐藏区（或指明 Hidden 的公开区）挑牌；「和／或另外几个区」一起列出来挑（已知简化：不先问要不要找那几个区）
    let mut from = origin.unwrap_or_else(|| vec![Zone::Library]);
    if let Some(alt) = p.take("OriginAlternative") {
        from.extend(parse_zones(&alt)?);
    }
    let change_type = p.take("ChangeType");
    // Forge：去的不是战场、筛选点了具体条件（不是干脆的 Card）就亮出找到的牌；明写 Reveal$ 也亮
    let reveal_found = !no_reveal && pool.is_none() && from.iter().any(|z| matches!(z, Zone::Library | Zone::Hand | Zone::Sideboard)) && (explicit_reveal || (to != Zone::Battlefield && change_type.as_deref().is_some_and(|t| t != "Card")));
    let valid = ValidExpr::parse(&change_type.unwrap_or_else(|| "Card".into()))?;
    if valid.alts.iter().any(|a| matches!(&a.base, crate::card::filter::valid::Base::Subtype(s) if s == "EACH")) {
        return Err(bad("ChangeType EACH"));
    }
    let count = match p.take("ChangeNum").as_deref() {
        // 从点名的牌里挑，没说几张就是其中任意张
        None if pool.is_some() => Some(Amount::Fixed(i32::MAX / 4)),
        None => Some(Amount::Fixed(1)),
        Some("All") | Some("all") => None,
        Some(v) => Some(Amount::parse_at(v, svars, own, last)?),
    };
    let defined_player = p.take("DefinedPlayer");
    let named_players = defined_player.is_some();
    let players = match (defined_player, player_slot) {
        (Some(d), _) => Some(parse_defined(&d, last)?),
        (None, Some(i)) => Some(Who::Slot(i)),
        (None, None) => None,
    };
    let all_players = players.is_none() && !from.iter().any(|z| matches!(z, Zone::Library | Zone::Hand));
    let chooser = p.take("Chooser").map(|d| parse_defined(&d, last)).transpose()?;
    // 「搜寻目标对手的牌库」（贿赂）：找的是目标牌手的区，挑的仍是你（Forge：没写 DefinedPlayer$ 时
    // 取目标牌手的区、决定者仍是起动者）；写了 DefinedPlayer$ 的（展示「每位牌手」、阴谋成对的
    // `DefinedPlayer$ Targeted`「这些牌手各从其牌库中搜寻」）各自挑
    let chooser = match (chooser, &players) {
        (None, Some(Who::Slot(_))) if !named_players => Some(Who::Defined(Defined::You)),
        (c, _) => c,
    };
    let mandatory = p.flag("Mandatory");
    let shuffle_pile = p.flag("ShuffleChangedPile");
    let attach_after = match p.take("AttachAfter") {
        Some(_) if to != Zone::Battlefield => return Err(bad("AttachAfter 不是进战场")),
        Some(v) => Some(ValidExpr::parse(&v)?),
        None => None,
    };
    // 「可以一张都不挑」：没写 Mandatory$ 本来就是
    if !mandatory {
        p.take("ChoiceOptional");
    }
    let random = p.flag("AtRandom");
    let opts = take_entry(p, svars, to, own, last)?;
    if opts.until_host_leaves && to != Zone::Exile {
        return Err(bad("搜寻的持续时间"));
    }
    let mut rules = Vec::new();
    if p.flag("DifferentCMC") {
        rules.push(PickRule::DifferentCmc);
    }
    if p.flag("DifferentPower") {
        rules.push(PickRule::DifferentPower);
    }
    if p.flag("ShareLandType") {
        rules.push(PickRule::ShareLandType);
    }
    if let Some(v) = p.take("WithTotalPower") {
        rules.push(PickRule::TotalPowerAtMost(Amount::parse_at(&v, svars, own, last)?));
    }
    if let Some(v) = p.take("WithTotalCMC") {
        rules.push(PickRule::TotalCmcAtMost(Amount::parse_at(&v, svars, own, last)?));
    }
    if let Some(v) = p.take("WithTotalCardTypes") {
        rules.push(PickRule::TotalTypesAtLeast(Amount::parse_at(&v, svars, own, last)?));
    }
    // 「正好几张」：找得到就得找满（找不满照能找的算）
    let mandatory = mandatory || p.flag("Exactly");
    for k in ["Reorder", "NoLooking", "Searched"] {
        if p.peek(k).is_some() {
            return Err(bad(format!("ChangeZone 的参数 {k}")));
        }
    }
    // 从点名的牌里挑不算搜寻，写明了才洗
    // 在牌库顶三分之一里找是搜寻（Assemble the Team：「……然后洗牌」）
    let searched_pool = matches!(&pool, Some(Who::Defined(Defined::Mem(crate::card::effects::flow::MemRef::TopThirdOfLibrary(_)))));
    // 从别处洗进牌库（Stream of Thought「把坟墓场至多四张牌洗入牌库」）：写了 Shuffle$ True 才洗
    let shuffle = !reveal_only && if from.contains(&Zone::Library) { shuffle_flag.unwrap_or(pool.is_none() || searched_pool) } else { to == Zone::Library && shuffle_flag == Some(true) };
    let _ = random_order;
    Ok(tail(TailEffect::Fetch(Box::new(FetchSpec { from, valid, count, to, players, all_players, chooser, mandatory, random, shuffle, different_names, opts, alt, alt_if, rules, pool, shuffle_pile, attach_after, reveal_only, reveal_found }))))
}

/// 编译一个节点之前的预处理：只影响提示、给 AI 的参数拿掉；换个说法的改写成通用写法。
pub fn prepare(api: &str, p: &mut Params) -> Result<Prep, Unsupported> {
    let mut prep = Prep::default();
    // 「目标由某位牌手操控」由 take_slot 并进筛选（card::seat）；这里只管「目标同一操控者」，
    // 以及指向前面目标位的（「目标牌手坟场里的目标牌」）：要等前面的目标选好，放成目标限制节点
    prep.same_controller = p.flag("TargetsWithSameController");
    // 「由某位牌手选的、他自己操控的目标」：目标限定为那位牌手操控（谁来选见 card::effects::params 的 TargetingPlayer）
    if p.flag("TargetingPlayerControls") {
        prep.target_ctl = Some(p.peek("TargetingPlayer").ok_or_else(|| bad("TargetingPlayerControls 缺 TargetingPlayer"))?.to_string());
    }
    // 与父目标的关系
    if p.peek("TargetsWithSharedCardType") == Some("ParentTarget") {
        p.take("TargetsWithSharedCardType");
        let types = match p.take("TargetsWithSharedTypes") {
            Some(list) => list.split(',').map(|t| crate::card::TypeLine::parse(t.trim()).types.first().copied().ok_or_else(|| bad(format!("牌类别 {t}")))).collect::<Result<Vec<_>, _>>()?,
            None => vec![],
        };
        prep.relate = Some(Relate::SharesType(types));
    }
    // 「另一个目标」：从筛选里拿掉，改成与父目标的关系
    if let Some(v) = p.peek("ValidTgts").filter(|v| v.contains("NotDefinedParentTarget") || v.contains("NotDefinedTargeted")).map(str::to_string) {
        let v = v.replace("NotDefinedTargeted", "NotDefinedParentTarget").replace(".NotDefinedParentTarget+", ".").replace("+NotDefinedParentTarget", "").replace(".NotDefinedParentTarget", "");
        p.map_insert("ValidTgts", &v);
        prep.relate = Some(Relate::Other);
    }
    match p.take("TargetsWithRelatedProperty").as_deref() {
        None => {}
        Some("LECMC") => prep.relate = Some(Relate::CmcAtMost),
        Some("LEPower") => prep.relate = Some(Relate::PowerAtMost),
        Some(r) => return Err(bad(format!("TargetsWithRelatedProperty {r}"))),
    }
    // 只在战场上的增益就是普通增益
    if matches!(api, "Pump" | "PumpAll") && p.peek("PumpZone") == Some("Battlefield") {
        p.take("PumpZone");
    }
    if p.peek("TargetsWithDefinedController").is_some_and(crate::card::seat::is_cross_slot_controller) {
        prep.target_ctl = p.take("TargetsWithDefinedController");
    }
    // 筛选里写「由父目标（那位牌手／那个永久物的操控者）操控」：施放时依次选目标（601.2c），筛选本身取不到前面选的，
    // 改成看前面目标位的附加限制（与 TargetsWithDefinedController$ ParentTarget 同一条：牌手目标就是他本人、永久物看操控者）
    if prep.target_ctl.is_none() {
        // 「由被父目标造成过战斗伤害的那位牌手操控」（Glen Elendra）
        if let Some(v) = p.peek("ValidTgts").map(|v| v.replace(".ControlledBy Player.wasDealtCombatDamageThisCombatBy ParentTarget", "")).filter(|v| Some(v.as_str()) != p.peek("ValidTgts")) {
            p.map_insert("ValidTgts", &v);
            prep.target_ctl = Some("Player.wasDealtCombatDamageThisCombatBy ParentTarget".into());
        }
    }
    if prep.target_ctl.is_none() {
        if let Some(v) = p.peek("ValidTgts").and_then(strip_parent_controller).filter(|v| !v.is_empty()) {
            p.map_insert("ValidTgts", &v);
            prep.target_ctl = Some("ParentTarget".into());
        }
    }
    // 回合结束时处理碰过的对象（复制永久物的 AtEOT 自己管）
    if matches!(api, "Pump" | "PumpAll" | "Animate" | "Token" | "ChangeZone" | "ChangeZoneAll" | "Dig") {
        if let Some(a) = p.take("AtEOT") {
            // 「你的下一个结束步骤」「战斗结束时」「下一个维持」这些时间点见 card/effects/flow_rare.rs
            let (act, when) = crate::card::effects::flow_rare::parse_at_eot(&a)?;
            prep.at_eot = Some(act);
            prep.at_eot_when = when;
            if let Some(v) = p.take("AtEOTCondition") {
                if when.is_some() {
                    return Err(bad("AtEOTCondition 配别的时间点"));
                }
                prep.at_eot_cond = Some(v);
            }
            p.take("AtEOTDesc");
        }
    }
    // 复制永久物只有这些时间点的归这里（普通的回合结束由它自己管）
    if api == "CopyPermanent" && p.peek("AtEOT").is_some_and(|a| crate::card::effects::flow_rare::parse_at_eot(a).is_ok_and(|(_, w)| w.is_some())) {
        let (act, when) = crate::card::effects::flow_rare::parse_at_eot(&p.take("AtEOT").unwrap_or_default())?;
        prep.at_eot = Some(act);
        prep.at_eot_when = when;
    }
    // 「忘掉别的目标」只在同时记住目标时有意义：等于先清空记住的
    if p.take("ForgetOtherTargets").is_some() && p.peek("RememberTargets").is_some() {
        *p = Params::parse(&format!("{} | ForgetOtherRemembered$ True", p.to_line()))?;
    }
    // 宣告 X：施放／起动时就定了（法术力费用或费用里的 X），结算照 X 取值
    if api == "ChangeZone" && p.peek("Announce") == Some("X") {
        p.take("Announce");
    }
    // 「任意张」：搜寻本来就可以少挑（没写 Mandatory$ 的下限是 0）
    if api == "ChangeZone" && p.peek("AnyNumber").is_some() && p.peek("Mandatory").is_none() && p.peek("ChangeType").is_some() {
        p.take("AnyNumber");
    }
    // 「你选择的生物类别」只用来限定目标：选类别就是让这组目标共有一个生物类别
    if api == "ChangeZone" && p.peek("AnnounceType") == Some("CreatureType") && p.peek("SubAbility").is_none() {
        if let Some(v) = p.peek("ValidTgts").filter(|v| v.contains("ChosenType")).map(str::to_string) {
            let v = v.replace("+ChosenType", "").replace(".ChosenType", "");
            if !v.contains("ChosenType") {
                p.take("AnnounceType");
                p.map_insert("ValidTgts", &v);
                p.map_insert("TargetsWithSharedCreatureType", "True");
            }
        }
    }
    // 已知对象的「它的操控者可以……」：可以不可以由挑的人定（Chooser$ 配 Optional$）
    if api == "ChangeZone" && p.peek("ChangeType").is_none() && (p.peek("ValidTgts").is_some() || p.peek("Defined").is_some()) && p.peek("Optional").is_some() && p.peek("OptionalDecider").is_none() {
        if let Some(c) = p.take("Chooser") {
            p.take("Optional");
            p.map_insert("OptionalDecider", &c);
        }
    }
    if api == "ChangeZone" && p.flag("Unimprint") {
        prep.unimprint = true;
        // 先清空再烙印，烙印的本来就只剩这一张
        p.take("ImprintLast");
    }
    match api {
        // 「当前回合的牌手可以结束这个回合」：由他决定做不做
        "EndTurn" if p.peek("Defined") == Some("ActivePlayer") && p.peek("Optional") == Some("True") => {
            p.take("Defined");
            p.take("Optional");
            p.map_insert("OptionalDecider", "ActivePlayer");
        }
        // 选牌时的提示文字
        "Sacrifice" => {
            p.take("SacMessage");
        }
        // 伤害汇总表：我们逐件发伤害事件，同一次结算里的伤害本来就在下一次状态动作检查之前全部造成
        "DealDamage" | "DamageAll" | "EachDamage" => {
            p.take("DamageMap");
        }
        // 「不亮出」：没有知识模型，挑进手里的牌本来就只有自己看得到
        // 挑进去处的牌要不要亮给大家：Forge 的规则，写了 ChangeValid、没写 NoReveal、不是面朝下放逐，就亮出挑中的牌
        // （「你可以展示一张……放进手牌」）；亮出由 compile_dig 读 RevealChosen
        "Dig" => {
            let quiet = p.take("NoReveal").is_some_and(|v| !v.eq_ignore_ascii_case("false"));
            if !quiet && p.peek("ChangeValid").is_some() && p.peek("ExileFaceDown").is_none() {
                p.map_insert("RevealChosen", "True");
            }
        }
        // 「每位对手可以调查」：可以不可以由各人决定，交给调查自己（card/effects/flow.rs）
        "Investigate" if p.peek("Optional").is_some() && p.flag("RememberInvestigatingPlayers") => {
            p.take("Optional");
            p.map_insert("RememberInvestigatingPlayers", "Optional");
        }
        // 「那位牌手可以加或减」：可以不可以也由他决定
        "AddOrRemoveCounter" if p.peek("DefinedPlayer").is_some() && p.peek("Optional").is_some() => {
            p.take("Optional");
            let d = p.peek("DefinedPlayer").unwrap_or_default().to_string();
            p.map_insert("OptionalDecider", &d);
        }
        // 「由你选择模式」就是默认；附加说明只给界面
        "Charm" => {
            if p.peek("Defined") == Some("You") {
                p.take("Defined");
            }
            p.take("AdditionalDescription");
        }
        _ => {}
    }
    Ok(prep)
}

/// `Creature.ControlledBy ParentTargetedController,Creature.ControlledBy ParentTarget`：每一种写法都限「由父目标操控」时，
/// 去掉这一项（重复的写法并成一个）；有一种写法没写就不改（返回 None）。
fn strip_parent_controller(v: &str) -> Option<String> {
    let mut out: Vec<String> = Vec::new();
    for alt in v.split(',') {
        let (base, props) = alt.trim().split_once('.')?;
        let mut found = false;
        let kept: Vec<&str> = props
            .split('+')
            .filter(|q| {
                // `TargetedOrController` 写在子异能自己的目标筛选里，指的也只能是前面那个目标（Soul of Shandalar）
                let hit = matches!(q.trim(), "ControlledBy ParentTarget" | "ControlledBy ParentTargetedController" | "ControlledBy TargetedOrController");
                found |= hit;
                !hit
            })
            .collect();
        if !found {
            return None;
        }
        let alt = if kept.is_empty() { base.to_string() } else { format!("{base}.{}", kept.join("+")) };
        if !out.contains(&alt) {
            out.push(alt);
        }
    }
    Some(out.join(","))
}

/// 移动指示物的几种扩展写法。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MoveMore {
    /// 从这些永久物（去处之外）各自移到 `to`（`ValidSource$`）
    pub from_valid: Option<ValidExpr>,
    /// 从 `from` 移到这些永久物上，任意分配（`ValidDefined$`）
    pub to_valid: Option<ValidExpr>,
    /// `from` 上每种 `to` 没有的指示物各移 `amount` 个（`CounterType$ EachNotOn`）
    pub each_not_on: bool,
    /// 至少移一个（`NonZero$`）
    pub non_zero: bool,
    /// 来源是离场前的最后已知信息（`Source$ TriggeredCardLKICopy` 等）：不在战场时按 LKI 放上而不移除
    pub from_lki: bool,
}

/// 预处理拿走、要在效果节点前后补节点的参数。
#[derive(Clone, Debug, Default)]
pub struct Prep {
    pub at_eot: Option<crate::card::effects::variants::EotAction>,
    /// 不是「下一个结束步骤」的时间点（card/effects/flow_rare.rs）
    pub at_eot_when: Option<crate::card::effects::flow_rare::EotWhen>,
    /// 到时要成立的条件（SVar 名，≥1 才处理）
    pub at_eot_cond: Option<String>,
    /// 「由某人决定要不要做」（效果上的 OptionalDecider$）
    pub decider: Option<Who>,
    /// 目标要由这位牌手操控（TargetsWithDefinedController$）；目标同一操控者（TargetsWithSameController$）
    pub target_ctl: Option<String>,
    pub same_controller: bool,
    /// 目标与父目标的关系
    pub relate: Option<Relate>,
    /// 换区之前先忘掉烙印的牌（Unimprint$）
    pub unimprint: bool,
}

/// 效果节点之前补的节点（紧挨着效果节点，跳过的只是它）。`own` 是这个节点自己的目标位。
pub fn before_effect(prep: &Prep, condition: Option<crate::card::ability::Condition>, own: Option<usize>, last: Option<usize>) -> Result<Vec<crate::card::ability::Node>, Unsupported> {
    let mut out = Vec::new();
    if prep.target_ctl.is_some() || prep.same_controller || prep.relate.is_some() {
        let slot = own.ok_or_else(|| bad("目标限制但没有目标"))?;
        let relate = match &prep.relate {
            None => None,
            Some(r) => Some((Who::Slot(slot.checked_sub(1).ok_or_else(|| bad("与父目标比较但没有父目标"))?), r.clone())),
        };
        // 「父异能的目标」指的是这个目标位之前的那个
        let who = match prep.target_ctl.as_deref() {
            None => None,
            Some("ParentTarget") => Some(Who::Slot(slot.checked_sub(1).ok_or_else(|| bad("ParentTarget 但没有父目标"))?)),
            Some("ParentTargetedController") => Some(Who::Defined(crate::card::ability::Defined::TargetedController(slot.checked_sub(1).ok_or_else(|| bad("ParentTarget 但没有父目标"))?))),
            // 「父目标那位牌手的对手」
            Some("Player.OpponentOf ParentTarget") => {
                let parent = Who::Slot(slot.checked_sub(1).ok_or_else(|| bad("ParentTarget 但没有父目标"))?);
                let set = crate::card::filter::players_defined::XPlayers::OppOf(parent);
                Some(Who::Defined(crate::card::ability::Defined::X(Box::new(crate::card::filter::players_defined::XDefined::Players(set)))))
            }
            // 「被父目标造成过战斗伤害的牌手」
            Some("Player.wasDealtCombatDamageThisCombatBy ParentTarget") => {
                let parent = Who::Slot(slot.checked_sub(1).ok_or_else(|| bad("ParentTarget 但没有父目标"))?);
                let set = crate::card::filter::players_defined::XPlayers::DealtCombatDamageBy(parent);
                Some(Who::Defined(crate::card::ability::Defined::X(Box::new(crate::card::filter::players_defined::XDefined::Players(set)))))
            }
            Some(d) => Some(crate::card::effects::variants::defined_at(d, None, last.filter(|&l| l != slot))?),
        };
        out.push(crate::card::ability::Node { effect: tail(TailEffect::TargetRule { slot, who, same_controller: prep.same_controller, relate }), condition: None, optional: false });
    }
    if prep.unimprint {
        let op = crate::card::effects::flow::CleanupOp { imprinted: true, ..Default::default() };
        out.push(crate::card::ability::Node { condition: condition.clone(), ..crate::card::effects::flow::flow_node(crate::card::effects::flow::FlowEffect::Cleanup(op)) });
    }
    if let Some(who) = &prep.decider {
        out.push(crate::card::ability::Node { effect: tail(TailEffect::Decide { who: who.clone(), skip: Some(1) }), condition, optional: false });
    }
    Ok(out)
}

impl Prep {
    /// 要不要在效果节点前面开始记事件（给后面的 AtEOT 用）
    pub fn needs_mark(&self, api: &str) -> bool {
        self.at_eot.is_some() && matches!(api, "Token" | "ChangeZone" | "ChangeZoneAll" | "Dig" | "CopyPermanent")
    }
}

/// 效果节点之后补的节点。`marked`：前面已经为「记住」开始记事件了（那样就不由这里收尾）。
pub fn after_effect(api: &str, prep: &Prep, effect: &Effect, condition: Option<crate::card::ability::Condition>, marked: bool, svars: &BTreeMap<String, String>) -> Result<Vec<crate::card::ability::Node>, Unsupported> {
    let Some(action) = prep.at_eot else { return Ok(vec![]) };
    let cond = match &prep.at_eot_cond {
        None => None,
        Some(v) => Some(Box::new(crate::card::count::turn_stats::compare(Amount::parse(v, svars)?, crate::card::filter::valid::Cmp::Ge, Amount::Fixed(1)))),
    };
    let what = match api {
        "Token" | "CopyPermanent" => EotWhat::Tokens,
        "ChangeZone" | "ChangeZoneAll" | "Dig" => EotWhat::Changed,
        _ => match effect {
            Effect::Pump { who, .. } | Effect::Animate { who, .. } => EotWhat::Objects(who.clone()),
            // 群体增益：回合结束时处理此刻（增益之后）符合条件的战场上的永久物
            Effect::PumpAll { valid, .. } => EotWhat::Objects(Who::Defined(crate::card::ability::Defined::ValidIn { zones: vec![crate::state::Zone::Battlefield], valid: valid.clone() })),
            Effect::Tail(t) => match t.as_ref() {
                TailEffect::PumpAll { valid, .. } => EotWhat::Objects(Who::Defined(crate::card::ability::Defined::ValidIn { zones: vec![crate::state::Zone::Battlefield], valid: valid.clone() })),
                TailEffect::Animate(a) => match &a.who {
                    Some(w) => EotWhat::Objects(w.clone()),
                    None => return Ok(vec![]),
                },
                TailEffect::Pump(pm) => EotWhat::Objects(pm.who.clone()),
                _ => return Ok(vec![]),
            },
            _ => return Ok(vec![]),
        },
    };
    if let Some(when) = prep.at_eot_when {
        let f = crate::card::effects::flow_rare::Flow3::AtPhase { action, what, own_mark: !marked, when };
        return Ok(vec![crate::card::ability::Node { effect: Effect::Flow(Box::new(crate::card::effects::flow::FlowEffect::X(Box::new(f)))), condition, optional: false }]);
    }
    Ok(vec![crate::card::ability::Node { effect: tail(TailEffect::AtEot { action, what, own_mark: !marked, cond }), condition, optional: false }])
}

/// 相位的附加项。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct PhaseOpts {
    /// 相位离开的记下来（RememberAffected／RememberValids）
    pub remember: bool,
    /// 不在操控者的重置步骤相位回来（要等别的效果让它回来）
    pub stay_out: bool,
    /// 由你选其中任意几个相位离开
    pub any_number: bool,
    /// 相位回来时横置
    pub tapped: bool,
}

/// 「跳过……」管多久。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum SkipWindow {
    /// 跳过下一个（每个步骤用掉一次）
    Next,
    /// 本回合里下一个（用掉一次，回合结束作废）
    NextThisTurn,
    /// 本回合里每一个
    ThisTurn,
    /// 他的下一个回合里每一个
    TheirNextTurn,
}

/// 「每个……各造成伤害」打给谁：点名的对象、它自己，或几个之间互相打。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum EachDamageMode {
    To,
    /// 「每个生物对它自己造成等同于其力量的伤害」（`to` 不用）
    Itself,
    /// 「它们各自对另一个造成伤害」：伤害来源与 `to` 合在一起，两两互相打
    EachOther,
}

pub fn tail(e: TailEffect) -> Effect {
    Effect::Tail(Box::new(e))
}

/// 脚本一行里某个参数的值（`key` 带 `$`）。
pub fn script_param(line: &str, key: &str) -> Option<String> {
    line.split('|').find_map(|x| x.trim().strip_prefix(key)).map(|s| s.trim().to_string())
}

/// 拼出来的鹏洛客衍生物的整段脚本：牌名、颜色给定，异能是 `abilities` 这几行，牌面按各条的忠诚费用与描述写。
pub fn walker_script(name: &str, colors: &[crate::mana::Color], abilities: &[&str], svars: &str) -> String {
    use crate::mana::Color;
    let color = |c: &Color| match c {
        Color::W => "white",
        Color::U => "blue",
        Color::B => "black",
        Color::R => "red",
        Color::G => "green",
    };
    let colors = if colors.is_empty() { "colorless".to_string() } else { colors.iter().map(color).collect::<Vec<_>>().join(",") };
    let mut text = format!("Name:{name}\nManaCost:no cost\nColors:{colors}\nTypes:Legendary Planeswalker\nLoyalty:0\n");
    let mut oracle = Vec::new();
    for a in abilities {
        text.push_str(&format!("A:{a}\n"));
        let cost = script_param(a, "Cost$").unwrap_or_default();
        let n = cost.split('<').nth(1).and_then(|r| r.split('/').next()).unwrap_or("0").to_string();
        let sign = if cost.starts_with("AddCounter") { if n == "0" { "" } else { "+" } } else { "−" };
        oracle.push(format!("[{sign}{n}]: {}", script_param(a, "SpellDescription$").unwrap_or_default()));
    }
    text.push_str(svars);
    text.push_str(&format!("Oracle:{}", oracle.join("\\n")));
    text
}

/// 这一族管的新效果名。
pub fn handles(api: &str) -> bool {
    matches!(api, "DamageResolve" | "RemoveCounterAll" | "AlterAttribute" | "TwoPiles" | "EachDamage" | "RemoveFromCombat" | "SkipPhase" | "Fog" | "Earthbend" | "Empower" | "Phases" | "RearrangeTopOfLibrary" | "Incubate" | "ManifestDread" | "Discover" | "MoveCounter" | "DraftAbility")
}

/// 孵化器衍生物（双面，{2}：转化成 0/0 非瑞人神器生物）
pub const INCUBATOR: &str = "incubator_c_0_0_a_phyrexian";
/// 赋能的衍生物鹏洛客（类别由效果给）
pub const EMPOWER: &str = "u_empower";

/// 编译这一族的新效果。
#[allow(clippy::too_many_arguments)]
pub fn compile(api: &str, p: &mut Params, svars: &BTreeMap<String, String>, ab: &mut Ability, own: Option<usize>, last: Option<usize>, _depth: usize) -> Result<Effect, Unsupported> {
    let amount = |p: &mut Params, key: &str, default: i32| -> Result<Amount, Unsupported> {
        match p.take(key) {
            Some(v) => Amount::parse_at(&v, svars, own, last),
            None => Ok(Amount::Fixed(default)),
        }
    };
    // 作用于牌手的：自己的目标位，或 Defined$，默认你
    let player = |p: &mut Params, key: &str| -> Result<Who, Unsupported> {
        if let Some(i) = own {
            return Ok(Who::Slot(i));
        }
        match p.take(key) {
            Some(d) => crate::card::effects::variants::defined_at(&d, None, last),
            None => Ok(Who::Defined(Defined::You)),
        }
    };
    let e = match api {
        // 伤害汇总表的结算点：我们的伤害逐件造成，状态动作本来就等整串结算完才查
        "DamageResolve" => {
            // 「这样受到伤害的生物本回合若将死去，改为放逐」：前面几次伤害各自记下受伤的
            // （记下受伤的 RememberDamaged$ 由通用的「记住」接走；这里直接给前面每次伤害挂上改放逐）
            if let Some(d) = p.take("ReplaceDyingDefined") {
                if d != "Remembered" {
                    return Err(bad(format!("DamageResolve 的 ReplaceDyingDefined {d}")));
                }
                for n in ab.nodes.iter_mut() {
                    if matches!(n.effect, Effect::DealDamage { .. }) {
                        let inner = std::mem::replace(&mut n.effect, Effect::Noop);
                        n.effect = crate::card::effects::params::fxp(crate::card::effects::params::FxpEffect::ExileDying { inner: Box::new(inner), who: None, linked: false });
                    }
                }
            }
            return Ok(Effect::Noop);
        }
        "Fog" => TailEffect::Fog,
        "RemoveCounterAll" => {
            let valid = ValidExpr::parse(&p.take("ValidCards").ok_or_else(|| bad("RemoveCounterAll 缺 ValidCards"))?)?;
            let kind = match (p.take("CounterType"), p.flag("AllCounterTypes")) {
                (Some(k), false) => Some(CounterKind::parse(&k)),
                (None, true) => None,
                _ => return Err(bad("RemoveCounterAll 的种类")),
            };
            // 「所有种类的指示物」就是全部移去（不看 CounterNum）
            let amount = if p.flag("AllCounters") || kind.is_none() { None } else { Some(amount(p, "CounterNum", 1)?) };
            TailEffect::RemoveCounterAll { valid, kind, amount }
        }
        "AlterAttribute" => {
            let attr = match p.take("Attributes").as_deref() {
                Some("Suspected") => None,
                Some("Solved") => Some(None),
                Some("Plotted") => Some(Some(Attribute::Plotted)),
                Some("Saddled") => Some(Some(Attribute::Saddled)),
                Some("Harnessed") => Some(Some(Attribute::Harnessed)),
                Some("Commander") => Some(Some(Attribute::Commander)),
                Some("Prepared") => Some(Some(Attribute::Prepared)),
                a => return Err(bad(format!("AlterAttribute 的 {a:?}"))),
            };
            let on = !p.take("Activate").is_some_and(|v| v == "False");
            // 成为指挥官：伙伴、背景这些组成部分一并算（已知简化：没有组成部分）
            p.take("IncludeAllComponentCards");
            let who = match (own, p.take("Defined")) {
                (Some(i), _) => Who::Slot(i),
                (None, Some(d)) => match (d.strip_prefix("Valid "), d.strip_prefix("ValidAll ")) {
                    (Some(v), _) => Who::Defined(Defined::ValidIn { zones: vec![Zone::Battlefield], valid: ValidExpr::parse(v)? }),
                    (_, Some(v)) => Who::Defined(Defined::ValidIn { zones: vec![Zone::Battlefield, Zone::Command, Zone::Hand, Zone::Graveyard, Zone::Exile, Zone::Library], valid: ValidExpr::parse(v)? }),
                    _ => crate::card::effects::variants::defined_at(&d, None, last)?,
                },
                (None, None) => Who::Defined(Defined::Itself),
            };
            match attr {
                None => TailEffect::Suspect { who, on },
                Some(None) => TailEffect::Solve { who },
                Some(Some(attr)) => TailEffect::Attribute { who, attr, on },
            }
        }
        "EachDamage" => {
            p.take("DamageDesc");
            // 对自己：伤害来源按 ValidCards 找，各打自己
            if p.flag("EachToItself") {
                let valid = ValidExpr::parse(&p.take("ValidCards").ok_or_else(|| bad("EachDamage 对自己缺 ValidCards"))?)?;
                let amount = amount(p, "NumDmg", 0)?;
                return Ok(tail(TailEffect::EachDamage { damagers: None, valid: Some(valid), to: Who::Defined(Defined::Itself), amount, mode: EachDamageMode::Itself }));
            }
            // 互相打：父异能的目标与自己的目标（「那两个生物各对另一个造成伤害」）
            if let Some(d) = p.take("ToEachOther") {
                let (Some(i), "Targeted") = (own, d.as_str()) else { return Err(bad(format!("EachDamage 互相 {d}"))) };
                let Some(parent) = i.checked_sub(1) else { return Err(bad("EachDamage 互相但只有一个目标")) };
                let amount = amount(p, "NumDmg", 0)?;
                return Ok(tail(TailEffect::EachDamage { damagers: Some(Who::Slot(parent)), valid: None, to: Who::Slot(i), amount, mode: EachDamageMode::EachOther }));
            }
            let (damagers, mut valid) = match p.take("DefinedDamagers") {
                None => (None, None),
                Some(d) => match d.strip_prefix("Valid ") {
                    Some(v) => (None, Some(ValidExpr::parse(v)?)),
                    // 父异能的目标：自己也取目标时是前一个目标位
                    None if d == "ParentTarget" => (Some(Who::Slot(own.and_then(|i| i.checked_sub(1)).or(last).ok_or_else(|| bad("ParentTarget 但没有目标"))?)), None),
                    None => (Some(crate::card::effects::variants::defined_at(&d, None, last.filter(|&l| Some(l) != own))?), None),
                },
            };
            if let Some(v) = p.take("ValidCards") {
                valid = Some(ValidExpr::parse(&v)?);
            }
            if damagers.is_none() && valid.is_none() {
                return Err(bad("EachDamage 没有伤害来源"));
            }
            let to = match (own, p.take("Defined")) {
                (Some(i), _) => Who::Slot(i),
                (None, Some(d)) => crate::card::effects::variants::defined_at(&d, None, last)?,
                (None, None) => return Err(bad("EachDamage 没有受伤者")),
            };
            TailEffect::EachDamage { damagers, valid, to, amount: amount(p, "NumDmg", 0)?, mode: EachDamageMode::To }
        }
        "RemoveFromCombat" => {
            let who = match (own, p.take("Defined")) {
                (Some(i), _) => Who::Slot(i),
                (None, Some(d)) => crate::card::effects::variants::defined_at(&d, None, last)?,
                (None, None) => Who::Defined(Defined::Itself),
            };
            // 「只被它挡住的变成未被阻挡」：点名的就是被移出战斗的那个
            let unblock = match p.take("UnblockCreaturesBlockedOnlyBy").as_deref() {
                None => false,
                Some("Targeted" | "Self" | "TriggeredBlocker") => true,
                Some(o) => return Err(bad(format!("UnblockCreaturesBlockedOnlyBy {o}"))),
            };
            TailEffect::RemoveFromCombat { who, unblock }
        }
        "SkipPhase" => {
            let window = match (p.take("Duration").as_deref(), p.take("Start").as_deref()) {
                (None, None) => SkipWindow::Next,
                (Some("EndOfTurn"), None) => SkipWindow::ThisTurn,
                (Some("NextThisTurn"), None) => SkipWindow::NextThisTurn,
                (Some("UntilTheEndOfTargetedNextTurn"), Some("FromNext")) => SkipWindow::TheirNextTurn,
                (d, s) => return Err(bad(format!("SkipPhase 的持续时间 {d:?} {s:?}"))),
            };
            use crate::state::Step;
            let steps = match (p.take("Step").as_deref(), p.take("Phase").as_deref()) {
                (Some(s), None) => vec![crate::card::activated::limits::parse_steps(s)?.into_iter().next().ok_or_else(|| bad("SkipPhase 的步骤"))?],
                (None, Some("BeginCombat")) => vec![Step::BeginCombat, Step::DeclareAttackers, Step::DeclareBlockers, Step::FirstStrikeDamage, Step::CombatDamage, Step::EndCombat],
                // 「行动阶段」：两个都算
                (None, Some("Main")) => vec![Step::Main1, Step::Main2],
                (None, Some(ph)) => crate::card::activated::limits::parse_steps(ph)?,
                _ => return Err(bad("SkipPhase 的步骤")),
            };
            TailEffect::SkipSteps { who: player(p, "Defined")?, steps, window }
        }
        "TwoPiles" => {
            let face_down = match p.take("FaceDown").as_deref() {
                None | Some("False") => None,
                Some("One") => Some(false),
                Some("True") => Some(true),
                Some(v) => return Err(bad(format!("面朝下分堆 {v}"))),
            };
            let piles = match p.take("DefinedPiles") {
                None => None,
                Some(v) => {
                    let (a, b) = v.split_once(',').ok_or_else(|| bad(format!("DefinedPiles {v}")))?;
                    Some((crate::card::effects::variants::defined_at(a.trim(), own, last)?, crate::card::effects::variants::defined_at(b.trim(), own, last)?))
                }
            };
            let left_right = p.flag("LeftRightPile");
            let sub = |p: &mut Params, key: &str| -> Result<Vec<crate::card::ability::Node>, Unsupported> {
                match p.take(key) {
                    None => Ok(vec![]),
                    Some(n) => {
                        let ab = crate::card::ability::compile(svars.get(&n).ok_or_else(|| bad(format!("找不到 {n}")))?, svars)?;
                        if !ab.slots.is_empty() || ab.modes.is_some() {
                            return Err(bad("分堆后的异能自己取目标"));
                        }
                        Ok(ab.nodes)
                    }
                }
            };
            let chosen = sub(p, "ChosenPile")?;
            let unchosen = sub(p, "UnchosenPile")?;
            let mut zone = p.take("Zone").map(|z| parse_zone(&z)).transpose()?;
            // 牌库顶 n 张
            let top = match p.peek("DefinedCards").and_then(|d| d.strip_prefix("Top_")).and_then(|r| r.strip_suffix("_OfLibrary")) {
                Some(n) => {
                    let n = n.parse::<u32>().map_err(|_| bad(format!("DefinedCards Top_{n}_OfLibrary")))?;
                    p.take("DefinedCards");
                    zone = Some(Zone::Library);
                    Some(n)
                }
                None => None,
            };
            let cards = p.take("DefinedCards").map(|d| crate::card::effects::variants::defined_at(&d, own, last)).transpose()?;
            if zone.is_none() && cards.is_none() && piles.is_none() {
                return Err(bad("TwoPiles 没有牌"));
            }
            let valid = ValidExpr::parse(&p.take("ValidCards").unwrap_or_else(|| "Card".into()))?;
            let separator = p.take("Separator").map(|d| crate::card::effects::variants::defined_at(&d, own, last)).transpose()?;
            let chooser = p.take("Chooser").map(|d| crate::card::effects::variants::defined_at(&d, own, last)).transpose()?;
            let remember_chosen = p.flag("RememberChosen");
            p.take("KeepRemembered");
            // 既取目标又点名：点名的是谁的牌，目标另有用处（分堆的人）
            let who = match (own, p.take("Defined")) {
                (Some(_), Some(d)) => crate::card::effects::variants::defined_at(&d, None, last)?,
                (Some(i), None) => Who::Slot(i),
                (None, Some(d)) => crate::card::effects::variants::defined_at(&d, None, last)?,
                (None, None) => Who::Defined(Defined::You),
            };
            TailEffect::TwoPiles(Box::new(PilesSpec { who, separator, chooser, zone, valid, cards, chosen, unchosen, remember_chosen, face_down, piles, left_right, top }))
        }
        "Earthbend" => {
            // 土之驭自带目标：你操控的地
            let slot = match own {
                Some(i) => i,
                None => {
                    ab.slots.push(TargetSlot { valid: ValidExpr::parse("Land.YouCtrl")?, zone: Zone::Battlefield, min: 1, max: 1, count: None });
                    ab.slots.len() - 1
                }
            };
            TailEffect::Earthbend { who: Who::Slot(slot), amount: amount(p, "Num", 1)? }
        }
        "DraftAbility" => {
            let list = p.take("Abilities").ok_or_else(|| bad("DraftAbility 缺 Abilities"))?;
            let slot = p.take("ResultSVar").unwrap_or_else(|| "ChosenAbility".into());
            p.take("AILogic");
            let mut options = Vec::new();
            for name in list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                let line = svars.get(name).ok_or_else(|| bad(format!("DraftAbility 的选项 {name}")))?;
                options.push(script_param(line, "SpellDescription$").ok_or_else(|| bad(format!("DraftAbility 的选项 {name} 没有描述")))?);
            }
            if options.is_empty() {
                return Err(bad("DraftAbility 没有选项"));
            }
            TailEffect::DraftAbility { slot, options }
        }
        // `Token | TokenAbilities$ …`：衍生物的异能是前面几次 DraftAbility 挑出来的
        "WalkerToken" => {
            let script = p.take("TokenScript").ok_or_else(|| bad("Token 缺 TokenScript"))?;
            if !matches!(p.take("TokenOwner").as_deref(), None | Some("You")) || p.take("TokenName").as_deref() != Some("RememberedLKI") || p.take("TokenColors").as_deref() != Some("RememberedLKI") {
                return Err(bad("拼异能的衍生物只认：归你、牌名与颜色照记住的牌"));
            }
            if p.take("WithCountersType").as_deref() != Some("LOYALTY") {
                return Err(bad("拼异能的衍生物只认带忠诚指示物"));
            }
            let loyalty = amount(p, "WithCountersAmount", 0)?;
            p.flag("RememberTokens");
            let all: String = svars.iter().map(|(k, v)| format!("SVar:{k}:{v}\n")).collect();
            let mut slots = Vec::new();
            for slot in p.take("TokenAbilities").unwrap_or_default().split(',').map(str::trim).filter(|s| !s.is_empty()) {
                let draft = svars.values().find(|v| v.contains("$ DraftAbility") && script_param(v, "ResultSVar$").as_deref() == Some(slot)).ok_or_else(|| bad(format!("TokenAbilities 的 {slot} 没有对应的 DraftAbility")))?;
                let mut lines = Vec::new();
                for name in script_param(draft, "Abilities$").unwrap_or_default().split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    let line = svars.get(name).ok_or_else(|| bad(format!("DraftAbility 的选项 {name}")))?;
                    // 每条都要单独读得进：挑中哪条都能上桌
                    crate::card::CardDef::parse(&walker_script("Planeswalker Token", &[], &[line.as_str()], &all)).map_err(|u| bad(format!("可轮抓的异能 {name}：{}", u.0)))?;
                    lines.push(line.clone());
                }
                slots.push((slot.to_string(), lines));
            }
            if slots.is_empty() {
                return Err(bad("TokenAbilities 是空的"));
            }
            TailEffect::WalkerToken { script, slots, svars: all, loyalty }
        }
        "Empower" => {
            let subtype = p.take("Type").ok_or_else(|| bad("Empower 缺 Type"))?;
            TailEffect::Empower { amount: amount(p, "Num", 1)?, subtype, who: player(p, "Defined")? }
        }
        "Phases" => {
            let all = p.take("AllValid").map(|v| ValidExpr::parse(&v)).transpose()?;
            let toggle = p.flag("PhaseInOrOut");
            let opts = PhaseOpts {
                remember: p.flag("RememberAffected") | p.flag("RememberValids"),
                stay_out: p.flag("WontPhaseInNormal"),
                any_number: p.flag("AnyNumber"),
                tapped: p.flag("Tapped"),
            };
            let who = if all.is_some() {
                None
            } else {
                Some(match (own, p.take("Defined")) {
                    (Some(i), _) => Who::Slot(i),
                    (None, Some(d)) => crate::card::effects::variants::defined_at(&d, None, last)?,
                    (None, None) => Who::Defined(Defined::Itself),
                })
            };
            TailEffect::Phases { who, all, toggle, opts }
        }
        "RearrangeTopOfLibrary" => {
            let arranger = p.take("RearrangePlayer").map(|d| crate::card::effects::variants::defined_at(&d, own, last)).transpose()?;
            let may_shuffle = p.flag("MayShuffle");
            TailEffect::Rearrange { amount: amount(p, "NumCards", 1)?, may_shuffle, who: player(p, "Defined")?, arranger }
        }
        "Incubate" => TailEffect::Incubate { amount: amount(p, "Amount", 1)?, times: amount(p, "Times", 1)?, who: player(p, "Defined")? },
        "ManifestDread" => {
            let remember = p.flag("RememberManifested");
            TailEffect::ManifestDread { times: amount(p, "Amount", 1)?, remember, who: player(p, "DefinedPlayer")? }
        }
        "Discover" => {
            let remember = p.flag("RememberDiscovered");
            TailEffect::Discover { amount: amount(p, "Num", 1)?, remember, who: player(p, "Defined")? }
        }
        "MoveCounter" => {
            let from_valid = p.take("ValidSource").map(|v| ValidExpr::parse(&v)).transpose()?;
            let to_valid = p.take("ValidDefined").map(|v| ValidExpr::parse(&v)).transpose()?;
            let each_not_on = p.peek("CounterType") == Some("EachNotOn");
            // 「每种它没有的」：来源是目标，去处是 Defined$
            let swapped = match (each_not_on && p.peek("Source").is_none(), own) {
                (true, Some(i)) => Some((Who::Slot(i), crate::card::effects::variants::defined_at(&p.take("Defined").ok_or_else(|| bad("MoveCounter 没有去处"))?, None, last)?)),
                _ => None,
            };
            // 「从目标生物移到另一个目标生物」：恰好两个目标，第一个是来源、第二个是去处（Forge MoveCounterEffect）。
            // 来源和去处都写成这个目标位，结算时按先后分（effects/extra/rare.rs）
            let pair = own.filter(|&i| ab.slots[i].min == 2 && ab.slots[i].max == 2 && p.peek("Defined").is_none());
            let source_raw = p.take("Source");
            let from_lki = source_raw.as_deref().is_some_and(|s| s.contains("LKI"));
            let from = match source_raw {
                _ if swapped.is_some() => Who::Defined(Defined::Itself),
                None if pair.is_some() => Who::Slot(pair.unwrap()),
                None => Who::Defined(Defined::Itself),
                // 父异能的目标
                Some(s) if s == "ParentTarget" => Who::Slot(own.and_then(|i| i.checked_sub(1)).or(last).ok_or_else(|| bad("MoveCounter 的来源"))?),
                Some(s) => crate::card::effects::variants::defined_at(&s, None, last)?,
            };
            let to = match (own, p.take("Defined")) {
                _ if swapped.is_some() => Who::Defined(Defined::Itself),
                (Some(i), _) => Who::Slot(i),
                (None, Some(d)) => crate::card::effects::variants::defined_at(&d, None, last)?,
                // 去处是一批永久物：占位，结算看 to_valid
                (None, None) if to_valid.is_some() => Who::Defined(Defined::Itself),
                (None, None) => return Err(bad("MoveCounter 没有去处")),
            };
            let (from, to) = swapped.unwrap_or((from, to));
            let (kind, all_kinds) = match p.take("CounterType").as_deref() {
                Some("Any") => (None, false),
                Some("All") => (None, true),
                Some("EachNotOn") => (None, false),
                Some(k) if k.starts_with("Each") => return Err(bad(format!("MoveCounter 的种类 {k}"))),
                Some(k) => (Some(CounterKind::parse(k)), false),
                None => return Err(bad("MoveCounter 缺 CounterType")),
            };
            let (amount, any_number) = match p.take("CounterNum").as_deref() {
                None => (Some(Amount::Fixed(1)), false),
                Some("All") => (None, false),
                Some("Any") => (None, true),
                Some(v) => (Some(Amount::parse_at(v, svars, own, last)?), false),
            };
            let non_zero = p.flag("NonZero");
            if to_valid.is_some() && (kind.is_none() || !any_number) {
                return Err(bad("MoveCounter 分到多个去处的写法"));
            }
            let more = (from_valid.is_some() || to_valid.is_some() || each_not_on || non_zero || from_lki).then(|| Box::new(MoveMore { from_valid, to_valid, each_not_on, non_zero, from_lki }));
            TailEffect::MoveCounter { from, to, kind, all_kinds, amount, any_number, more }
        }
        other => return Err(bad(format!("效果 {other}"))),
    };
    Ok(tail(e))
}
