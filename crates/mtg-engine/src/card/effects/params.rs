//! 常规效果的参数长尾（ChangeZone、Pump、PutCounter、DealDamage、Token……这些已有效果身上老写法编不了的参数）。
//!
//! 三个入口，都由 `ability::compile_node` 一行钩子调用：
//! - [`prepare`]：编译一个节点之前拿走只影响提示的参数、把换个说法的条件收成 [`Condition`]、记下要在效果前后补节点的参数；
//! - [`wants`]／[`compile`]：老写法和别的长尾都编不了的整条效果写法（逼挡、复制某张牌、横置任意个……）；
//! - [`wrap`]／[`after`]：把效果包一层（结算时选关键字、记下超出的伤害），或在效果后面补「记下来」节点。
//!
//! 起动式异能行上的参数（任何牌手都可以起动、减费、夸耀、预报、替代费用）在 [`take_act`]，咒语的施放限制在 [`take_spell`]。
//! 执行在 `crate::effects::params`。

use std::collections::BTreeMap;

use serde::Serialize;

use crate::card::ability::{parse_defined, Ability, Amount, Condition, Defined, Effect, Node, Who};
use crate::card::script::Params;
use crate::card::filter::valid::{Cmp, ValidExpr};
use crate::card::{CounterKind, Keyword, Unsupported};
use crate::mana::Color;
use crate::state::{Step, Zone};

thread_local! {
    static STORED: std::cell::RefCell<Vec<Vec<String>>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// 编译一面牌期间登记着「结算时才写进来的数」的名字（`ExcessSVar$ Excess`），离开作用域自动摘下。
pub struct StoredScope(());

impl StoredScope {
    pub fn enter(raw: &crate::card::script::RawCard) -> StoredScope {
        let mut names = Vec::new();
        let lines = raw.abilities.iter().chain(raw.triggers.iter()).chain(raw.statics.iter()).chain(raw.replacements.iter()).chain(raw.svars.values());
        for l in lines {
            for part in l.split('|') {
                if let Some((k, v)) = part.trim().split_once('$') {
                    if k.trim() == "ExcessSVar" {
                        names.push(v.trim().to_string());
                    }
                }
            }
            // 按得票数重复（AmountFromVotes$）：每一轮的票数存在 Votes
            if l.contains("AmountFromVotes$") {
                names.push("Votes".into());
            }
            // 掷硬币把赢／输的次数交给子异能（Wins、Losses）；不猜又掷几枚的，正／反面次数存进 X（SaveNumFlipsToSVar$）
            if l.split('|').next().is_some_and(|h| h.trim().ends_with("$ FlipCoin")) {
                names.extend(["Wins".to_string(), "Losses".to_string()]);
                if l.contains("NoCall$") && l.contains("Amount$") {
                    let save = l.split('|').find_map(|p| p.trim().strip_prefix("SaveNumFlipsToSVar$").map(|v| v.trim().to_string()));
                    names.push(save.unwrap_or_else(|| "X".into()));
                }
            }
        }
        // 「选牌」默认要选满（选 X 个就是 X 个）；原文写了「至多／任意数量／可以」的才允许少选（card/effects/flow.rs）
        let oracle = raw.oracle.to_lowercase();
        if oracle.trim().is_empty() || oracle.contains("up to") || oracle.contains("any number") || oracle.split(|c: char| !c.is_alphabetic()).any(|w| w == "may") {
            names.push(CHOOSE_MAY_SKIP.into());
        }
        STORED.with(|s| s.borrow_mut().push(names));
        StoredScope(())
    }
}

impl Drop for StoredScope {
    fn drop(&mut self) {
        STORED.with(|s| {
            s.borrow_mut().pop();
        });
    }
}

/// 这张牌的原文允许「选牌」少选或不选（写了至多／任意数量／可以，或没有原文）的记号。
pub const CHOOSE_MAY_SKIP: &str = "\u{1}ChooseMaySkip";

/// 没写 Mandatory$ 的「选牌」能不能少选：看这张牌的原文（不在编译一张牌期间时照旧可以少选）。
pub fn choose_may_skip() -> bool {
    STORED.with(|s| s.borrow().last().map_or(true, |v| v.iter().any(|n| n == CHOOSE_MAY_SKIP)))
}

/// 这个名字是不是结算时才写进来的数。
pub fn is_stored_name(name: &str) -> bool {
    STORED.with(|s| s.borrow().last().is_some_and(|v| v.iter().any(|n| n == name)))
}

/// 记下的法术力存在来源记忆里的名字：每种（0–4 颜色、5 无色）各一条，值是点数（`Special LastNotedType` 取它）。
pub const NOTED_MANA: &str = "\u{1}NotedMana";

pub fn noted_mana_key(color: usize) -> String {
    format!("{NOTED_MANA}{color}")
}

/// 记下的数量存在来源记忆里的名字（`Count$RememberedNumber` 取它）。
pub const REM_NUMBER: &str = "\u{1}RememberedNumber";

fn bad(s: impl Into<String>) -> Unsupported {
    Unsupported(s.into())
}

/// 这一块的条件。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum FxpCond {
    /// 此刻在这些步骤里（结算中的 `ActivationPhases$`／`ConditionPhases$`）
    Steps(Vec<Step>),
    /// 为这张牌从轮抓里移出的牌带着这个关键字（`FromDraftNotes$`，crate::deck_notes）
    DraftKeyword { card: String, keyword: String },
    /// 施放它时花了这些颜色的法术力（`ConditionManaSpent$ U B`）；`spent` 为假是「没有花」
    ManaSpent { colors: Vec<Color>, spent: bool },
    /// 来源这条异能本回合起动过的次数满足比较（`ConditionActivationLimit$ GE4`，龙雏那种）
    Activations { cmp: Cmp, n: i32 },
    /// 来源选过这个颜色（`ConditionChosenColor$`）
    ChosenColor(Color),
    /// 几个条件有一个成立就行（`OrOtherConditionSVarCompare$`）
    Any(Vec<Condition>),
    /// 点名的几个对象颜色完全相同（`ConditionNoDifferentColors$`：「除非其中一个有另一个没有的颜色」）
    SameColors(Who),
}

/// 结算后要记下来的东西。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum RemWhat {
    /// 移去的指示物：每个算一条（`RememberRemoved$`，数 RememberedSize）
    RemovedEach,
    /// 移去或放上的指示物总数记成一个数（`RememberAmount$`，数 RememberedNumber）
    RemovedAmount,
    PutAmount,
    /// 放上了指示物的对象／牌手（`RememberPut$`、`RememberCards$`）
    PutOn,
    /// 点名的对象（被增益的、被结附的……）
    Objects(Who),
    /// 结附物本身（`RememberAttached$`：来源）
    Attached,
    /// 改变了操控者的对象
    Controlled,
    /// 被反击的咒语的法术力值记成一个数（`RememberCounteredCMC$`）
    CounteredCmc,
    /// 连结到被反击的咒语上的牌（`RememberSplicedOntoCounteredSpell$`）
    SplicedOntoCountered,
    /// 被反击的咒语与异能（`RememberCounteredSA$`）：咒语记它的牌，异能每条算一个不是对象的条目
    CounteredAll,
    /// 弃了牌的牌手（`RememberDiscardingPlayers$`）
    DiscardingPlayers,
    /// 换过区的牌（新对象）；`imprint`：记成烙印
    Changed { imprint: bool },
    /// 施放／使用了的牌：记住、从记住的里去掉（原来那个对象）、烙印
    Played { remember: bool, forget: bool, imprint: bool },
    /// 不是记住：刚进战场的那些离开战场时改为放逐
    LeaveExile,
    /// 换区进了这个区的牌（`RememberMovedToZone$`、刺探的 `RememberMoved$`）
    ChangedTo(Zone),
    /// 挖掘挑中的那几张（两个去处是同一个区时，`RememberMovedToZone$ 1` 靠去处分不出来）
    DigChosen,
    /// 找过牌库的牌手（找完会洗牌）
    Searchers,
    /// 重置了的永久物
    Untapped,
    /// 造成的伤害总数记成一个数（DealDamage 的 `RememberAmount$`，数 RememberedNumber）
    DamageAmount,
    /// 刺探后留在牌库顶的那几张（`RememberKept$`）
    SurveilKept,
    /// 记下起动这条异能付的法术力种类（`RememberCostMana$`）
    CostMana,
}

/// 筛选条件里这一块加的属性。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum FxpProp {
    /// 堆叠上的咒语：它有符合条件的目标（`TargetValidTargeting$`，「以你为目标的咒语」）
    Targeting(ValidExpr),
    /// 牌手：为这件事记下过牌（`Player.NotedForWar`，「选了战争的牌手」）
    NotedFor(String),
}

/// 牌手属性（`Player.NotedForX`）。
pub fn player_prop(p: &str) -> Option<crate::card::filter::valid::Prop> {
    // 轮抓时记下的牌手（Cogwork Tracker，crate::deck_notes）
    if p == "NotedDefender" {
        return Some(crate::card::filter::valid::Prop::X(Box::new(crate::card::filter::players_defined::XProp::DraftNote(crate::deck_notes::NoteProp::Defender))));
    }
    let key = p.strip_prefix("NotedFor")?;
    Some(crate::card::filter::valid::Prop::F(Box::new(crate::card::filter::props::FProp::Fxp(Box::new(FxpProp::NotedFor(key.to_string()))))))
}

/// 结附的完整写法（AttachEffect）：结附物是 `Object$`、结算时从 `Choices$` 里选的、或来源；
/// 结附到目标／点名的，或（有 Object 又有 Choices 时）结算时从 Choices 里选的。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AttachSpec {
    pub object: Option<Who>,
    pub choose_object: Option<ValidExpr>,
    pub to: Option<Who>,
    pub choose_to: Option<ValidExpr>,
    /// 谁来选；None＝操控者
    pub chooser: Option<Who>,
    /// `choose_to` 在哪个区里选（`ChoiceZone$`，结附坟场里的牌）；None＝战场
    pub choose_zone: Option<Zone>,
    /// 改为结附到结算时选的牌手（`PlayerChoices$`，诅咒）
    pub choose_player: Option<ValidExpr>,
    /// 结附到牌手后记住结附物（RememberAttached$）
    pub remember: bool,
    /// `object` 是一批里「任意数量」（Optional$）：结算时挑哪几件挂过去，可以一件不挑
    pub pick_any: bool,
}

/// 弃牌的扩展写法。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum DiscardHow {
    /// 弃 n 张，除非改为弃一张符合的（「弃两张牌，除非你弃一张神器牌」）
    Unless { amount: Amount, valid: ValidExpr },
    /// 弃点名的这些牌
    Defined(Who),
    /// 亮出手牌，弃掉所有符合的
    RevealAll(ValidExpr),
}

/// 逼挡（「目标生物本回合若能阻挡就必须阻挡 ~」）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MustBlockSpec {
    /// 必须阻挡的生物：目标或点名的
    pub blocker: Option<Who>,
    /// 或者结算时由某位牌手从符合的里选一个
    pub choose: Option<(ValidExpr, Who)>,
    /// 要被阻挡的进攻者；None＝来源
    pub attacker: Option<Who>,
}

/// 起动式异能行上的附加项，编译成异能末尾的一个标记节点（结算时什么也不做）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ActExtra {
    /// 起动费用减少的通用法术力（`ReduceCost$ X`）
    pub reduce: Option<Amount>,
    /// 起动费用少付这些法术力若干次（`ReduceCost$ 1 U | ReduceAmount$ X`）
    pub reduce_mana: Option<(crate::mana::ManaCost, Amount)>,
    /// 不用堆叠（`ST$`）：付完费就地生效，起动者保有优先权
    pub no_stack: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum FxpEffect {
    /// 结算时从几个关键字里选一个，加到里面那个增益效果上（`KWChoice$`）
    KwChoice { inner: Box<Effect>, choices: Vec<(String, Keyword)> },
    /// 结算时从几个关键字里随机挑 `n` 个（`RandomKeyword$`）；`fresh`：只挑作用对象还没有的（`NoRepetition$`）
    KwRandom { inner: Box<Effect>, choices: Vec<Keyword>, n: u32, fresh: bool },
    /// 获得来自某些牌手的保护（`KW$ Protection:Player.… | DefinedKW$ …`）：`who` 点名的牌手（`only_opponents`：其中是对手的），
    /// `opponents_of`：换成他们各自的对手。增益作用于牌手时是牌手获得保护
    ProtectionFromPlayers { inner: Box<Effect>, who: Who, only_opponents: bool, opponents_of: bool },
    /// 获得点名的地（牺牲掉的那块）每个地类别的地行（`DefinedLandwalk$`）
    LandwalkOf { inner: Box<Effect>, from: Who },
    /// 执行里面那个伤害效果，把超出致命伤害的部分（120.4a）存到这个名字下
    Excess { inner: Box<Effect>, name: String, valid: Option<ValidExpr> },
    /// 从刚才记下的事件里取（接在效果后面）；`keep`：后面还有别的「记下来」节点要读这些事件
    Remember { what: RemWhat, keep: bool },
    /// 从烙印里去掉（`Pump | ForgetImprinted$ TriggeredCard` 这种空增益）
    ForgetImprinted(Who),
    MustBlock(Box<MustBlockSpec>),
    /// 起动附加项的标记（见 [`ActExtra`]）
    Act(Box<ActExtra>),
    /// 产生某张牌（按牌名）的衍生物复制品（`CopyPermanent | DefinedName$`）；衍生物表里的键见 [`card_token`]
    /// `script` 为空＝来源说出的那个牌名；`remember`：造出来的记在来源上
    CopyNamed { script: String, amount: Amount, controller: Option<Who>, tapped: bool, attach_to: Option<Who>, remember: bool },
    /// 产生随机一张符合条件的牌（从模拟器支持范围内的全卡池里抽，`ValidSupportedCopy$ | RandomCopied$`）的衍生物复制品
    CopyRandom { valid: ValidExpr, amount: Amount, controller: Option<Who>, attach_to: Option<Who> },
    Attach(Box<AttachSpec>),
    Discard { who: Who, how: DiscardHow },
    /// 光辉：里面那个效果作用于目标位上的目标，以及与它有共同颜色的其他生物（作用对象已改成「整项的目标」）
    Radiance { inner: Box<Effect>, slot: usize },
    /// 里面那个效果造成的伤害不能被防止
    NoPrevent(Box<Effect>),
    /// 里面那个效果造成的伤害不能被转移（「改为对……造成」不适用）
    NoRedirect(Box<Effect>),
    /// Arena 数字牌机制：寻获、强度（card/effects/digital.rs）
    Digital(Box<crate::card::effects::digital::DigitalEffect>),
    /// 里面那个消灭效果消灭的不能重生（`NoRegen$`）；给了筛选就只有符合的不能重生（`NoRegenValid$`）
    NoRegen { inner: Box<Effect>, valid: Option<ValidExpr> },
    /// 里面那个效果放的指示物由这位牌手放（`Placer$`；点到永久物时是它的操控者）；
    /// None＝各由得到指示物的那个永久物的操控者放（`Placer$ Controller`：「每位牌手在他操控的生物上放」）
    Placer { inner: Box<Effect>, who: Option<Who> },
    /// 里面那个效果造成的伤害算战斗伤害（把战斗伤害改打别处的替代）
    AsCombat(Box<Effect>),
    /// 里面那个效果之后：点名的（None＝这次受到伤害的）本回合若将死去，改为放逐
    /// `linked`：放逐的牌算「被这个来源放逐的」（`ReplaceDyingExiledWith$`，Gut 之后复制它）
    ExileDying { inner: Box<Effect>, who: Option<Who>, linked: bool },
    /// 本回合还能多阻挡几个进攻者（None＝任意多个）
    ExtraBlocks { who: Who, amount: Option<u32> },
    /// 横置（重置）结算时选的（任意个／n 个）符合的永久物；`chooser` 为空是操控者选
    TapChoose { valid: ValidExpr, amount: Amount, any: bool, untap: bool, chooser: Option<Who> },
    /// 牺牲（或改为消灭）的完整写法：要牺牲够数才牺牲、随机挑
    /// `any`：「牺牲任意数量（至多 amount 个）」，可以选的个数从 0 起（变形地脉）
    SacrificeX { valid: ValidExpr, amount: Amount, who: Who, destroy: bool, strict: bool, random: bool, any: bool },
    /// 里面那个效果产生的衍生物各带着这些指示物
    WithCounters { inner: Box<Effect>, counters: Vec<(CounterKind, Amount)> },
    /// 抓至多 n 张（每位牌手自己决定抓几张）
    DrawUpTo { who: Who, amount: Amount },
    /// 按顺序执行几个不要人选的效果（放几种指示物……）
    Seq(Vec<Effect>),
    /// 每个符合的永久物各自对「与它相关的」造成伤害（`RelativeTarget$`）：
    /// `to_attached` 为真是对它结附的对象，否则是对它的操控者
    DamageEachRelative { valid: ValidExpr, amount: Amount, to_attached: bool },
    /// 群体伤害，伤害来源是点名的
    DamageAllFrom { amount: Amount, cards: Option<ValidExpr>, players: Option<ValidExpr>, source: Defined },
    /// 刚放进牌库同一处的那几张牌排先后（401.4；Reorder$ 或一次挑几张放回去）。
    /// `by_controller`：由效果的操控者排（看对手的手牌替他挑的那种），否则由拥有者排
    ReorderMoved { keep: bool, by_controller: bool },
    /// 里面那个效果放逐的牌，到来源离开战场时回来（610.3）
    Link(Box<Effect>),
    /// 目标位的附加规则（选目标时查，结算时什么也不做）
    TargetRule { slot: usize, rule: TargetRuleKind },
    /// 移去指示物的完整写法（至多几个、结算时选永久物……）
    RemoveCounters(Box<RemoveSpec>),
    /// 对目标造成伤害，超出致命的部分改为对点名的造成
    /// 超出致命量的伤害改打给 `excess_to`。`source`：伤害来源（默认本异能来源）；`only_if`：来源符合才改打（「若它有践踏」）；
    /// `remember`：改打的量记成 RememberedNumber
    DamageExcessTo { amount: Amount, to: Who, excess_to: Who, source: Option<Defined>, only_if: Option<ValidExpr>, remember: bool },
    /// 每个对象各放「按它自己算」的那么多个指示物（CounterNumPerDefined$）
    CountersPer { who: Who, kind: CounterKind, amount: Amount },
    /// 放至多 n 个；放完不超过 max 个（MaxFromEffect$）
    CountersUpTo { who: Who, kind: CounterKind, amount: Amount, max_total: Option<i32> },
    /// 在对象／牌手身上已有的指示物里多放 n 个：`each` 每种各放（EachExistingCounter），
    /// 否则每个对象各选其中一种（`CounterType$ ExistingCounter`：脓水月拳套、动画模组……，只有一种就不问）
    MoreOfExisting { who: Who, amount: Amount, each: bool },
    /// 这些永久物离开战场时改为放逐（None＝刚才进战场的那些）
    ExileOnLeave(Option<Who>),
    /// 结算时选几个符合的，把 n 个指示物分给它们（每个至少一个）
    /// `each`：不分配，选中的每个各放这么多（选牌时不受 total 限制）
    Distribute { valid: ValidExpr, min: Amount, max: Amount, kind: CounterKind, total: Amount, each: Option<Amount> },
    /// 执行里面那个复制咒语的效果，再记住复制品（「除了……以外」由复制咒语自己管，effects/objects）
    CopyMod { inner: Box<Effect>, remember: bool },
    /// 在点名的对象上放指示物，不管它在哪个区（放逐区里的牌也行）
    CountersAnyZone { who: Who, kind: CounterKind, amount: Amount },
    /// 某个区里符合的牌全部放上／移去指示物
    CountersAllIn { zone: Zone, valid: ValidExpr, kind: CounterKind, amount: Amount, remove: bool },
    /// 把选牌的那位牌手记成「选过的牌手」（Dig 的 SetChosenPlayer$）
    SetChosenPlayer(Who),
    /// 里面那个效果放进战场的灵气结附在这位牌手身上
    AttachToPlayer { inner: Box<Effect>, player: Who },
    /// 这些牌手为这些事记下（`NoteCards$`／`NoteCardsFor$`）；`clear`：改为清掉这些事的记录
    Note { who: Who, keys: Vec<String>, clear: bool },
    /// 这些牌为这些事记下（`NoteCards$ TriggeredSource／Remembered…`），之后 `Card.NotedForX` 找得到
    NoteCards { cards: Who, keys: Vec<String> },
    /// 先由某位牌手从符合的永久物里选一个（记成选过的牌），再执行里面那个效果（它点名「选过的牌」）
    ChooseFirst { valid: ValidExpr, chooser: Option<Who>, inner: Box<Effect> },
    /// 里面那个效果产生的衍生物结附在点名的对象上
    AttachNew { inner: Box<Effect>, to: Who },
    /// 里面那个效果产生的衍生物（或放进战场的牌）进场时就在阻挡点名的进攻生物
    BlockingNew { inner: Box<Effect>, attacker: Who },
    /// 记住这位牌手牌库顶的 n 张（看顶挑牌亮出的那些，RememberRevealed$）
    RememberTop { who: Who, amount: Amount },
    /// 记住的对象换过区的，改记换区后的那个（同一张牌，Forge 的记忆跟着牌走）
    FollowRemembered,
    /// 里面那个找牌效果放到原定地方的牌，逐张可以改放到另一个地方（`DestinationAlternative$`）
    AltDest { inner: Box<Effect>, zone: Zone, bottom: bool },
    /// 只获得「这些区里符合的牌也有的」那几个关键字（`SharedKeywordsZone$`）
    PumpShared { inner: Box<Effect>, zones: Vec<Zone>, restrict: ValidExpr, keywords: Vec<crate::card::Keyword> },
    /// 反击异能时连它的来源永久物一起消灭（`DestroyPermanent$`）：在反击之前记下来源并消灭
    /// 反击之前记下被反击的异能来自哪个永久物（`DestroyPermanent$`），反击之后由 DestroyNotedSources 消灭
    DestroyStackSource(Who),
    /// 消灭上面记下的来源（牌面顺序：先反击，再消灭）
    DestroyNotedSources,
    /// 目标咒语结算会消灭符合条件的永久物时才执行里面那个反击（`ConditionWouldDestroy$`）
    IfWouldDestroy { inner: Box<Effect>, valid: ValidExpr },
}

/// 这一块的持续效果改动（card::statics::Mod::Fxp）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum FxpMod {
    /// 第 4 层：加超类别（传奇、雪境……）
    AddSupertype(crate::card::Supertype),
    /// 改名（「成为名为……的传奇生物」）
    SetName(String),
    /// 法术力费用并入这些符号（炼金「永久并入 {R}」，`Incorporate$`）：颜色随费用；不走层，见 Game::cost_refresh
    Incorporate(crate::mana::ManaCost),
    /// 法术力费用变成这个（永久改动的 `Animate | ManaCost$`）：同上
    SetManaCost(crate::mana::ManaCost),
}

impl FxpMod {
    pub fn layer(&self) -> crate::card::statics::Layer {
        crate::card::statics::Layer::Type
    }
}

/// 目标位的附加规则。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum TargetRuleKind {
    /// 这些目标的法术力值／攻击力加起来不超过
    MaxTotal { power: bool, max: Amount },
    /// 两两有共同的生物类别（`TargetsWithSameCreatureType`）；`not`：两两没有
    SameCreatureType { not: bool },
    /// 防御力都相同
    EqualToughness,
    /// 目标的法术力值（`power`：力量）不超过它的操控者坟场里的牌数（`TargetsWithControllerProperty$`）
    StatLeControllerGraveyard { power: bool },
    /// 由这位牌手来选（`TargetingPlayer$`）：触发放上堆叠时问他；咒语与起动式异能放上堆叠后再问（effects/params.rs）
    Chooser(Who),
    /// 随机选（`TargetsAtRandom$`）：同上，放上堆叠时随机定
    Random,
    /// 随机选时目标个数也随机（`RandomNumTargets$`）：在最少与最多之间
    RandomNum,
}

/// 移去指示物。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RemoveSpec {
    /// 从谁身上；None＝结算时从 `choose` 里选
    pub who: Option<Who>,
    /// (符合的, 所在区, 可以不选, 恰好选几个)
    pub choose: Option<(ValidExpr, Zone, bool, Option<Amount>)>,
    /// None＝任意种类（Any）
    pub kind: Option<CounterKind>,
    pub all_kinds: bool,
    /// None＝全部
    pub amount: Option<Amount>,
    /// 至多：移去几个由操控者定
    pub up_to: bool,
    /// 数量是这些对象合起来的总数（`CounterNumShared$`），不是每个各移这么多
    pub shared: bool,
}

/// 按牌名复制出来的衍生物在衍生物表里的键（卡牌库读牌时按牌名去读那张牌）。
pub const CARD_TOKEN: &str = "@card:";

pub fn card_token(name: &str) -> String {
    format!("{CARD_TOKEN}{name}")
}

impl FxpEffect {
    pub fn needs_decisions(&self) -> bool {
        match self {
            FxpEffect::KwChoice { choices, .. } => choices.len() > 1,
            FxpEffect::KwRandom { .. } | FxpEffect::ProtectionFromPlayers { .. } | FxpEffect::LandwalkOf { .. } | FxpEffect::Digital(_) => false,
            FxpEffect::Excess { inner, .. } => node_needs(inner),
            FxpEffect::MustBlock(m) => m.choose.is_some(),
            FxpEffect::NoteCards { .. } | FxpEffect::Remember { .. } | FxpEffect::ForgetImprinted(_) | FxpEffect::Act(_) | FxpEffect::CopyNamed { .. } | FxpEffect::CopyRandom { .. } => false,
            FxpEffect::Attach(a) => a.choose_object.is_some() || a.choose_to.is_some(),
            FxpEffect::Discard { how, .. } => matches!(how, DiscardHow::Unless { .. }),
            FxpEffect::Radiance { inner, .. } | FxpEffect::NoPrevent(inner) | FxpEffect::NoRedirect(inner) | FxpEffect::Placer { inner, .. } | FxpEffect::AsCombat(inner) | FxpEffect::ExileDying { inner, .. } | FxpEffect::Link(inner) | FxpEffect::NoRegen { inner, .. } => node_needs(inner),
            FxpEffect::Seq(list) => list.iter().any(node_needs),
            FxpEffect::ExtraBlocks { .. } | FxpEffect::DamageAllFrom { .. } | FxpEffect::DamageEachRelative { .. } => false,
            FxpEffect::TapChoose { .. } | FxpEffect::DrawUpTo { .. } | FxpEffect::ReorderMoved { .. } | FxpEffect::SacrificeX { .. } => true,
            FxpEffect::WithCounters { inner, .. } => node_needs(inner),
            FxpEffect::TargetRule { .. } | FxpEffect::DamageExcessTo { .. } | FxpEffect::CountersPer { .. } => false,
            FxpEffect::MoreOfExisting { each, .. } => !each,
            FxpEffect::RemoveCounters(r) => r.up_to || r.choose.is_some() || r.kind.is_none() && !r.all_kinds,
            FxpEffect::CountersUpTo { .. } => true,
            FxpEffect::ExileOnLeave(_) => false,
            FxpEffect::Distribute { .. } => true,
            FxpEffect::CopyMod { inner, .. } | FxpEffect::AttachToPlayer { inner, .. } | FxpEffect::PumpShared { inner, .. } => node_needs(inner),
            FxpEffect::AltDest { .. } => true,
            FxpEffect::DestroyStackSource(_) | FxpEffect::DestroyNotedSources => false,
            FxpEffect::IfWouldDestroy { inner, .. } => node_needs(inner),
            FxpEffect::RememberTop { .. } | FxpEffect::FollowRemembered => false,
            FxpEffect::CountersAnyZone { .. } | FxpEffect::CountersAllIn { .. } | FxpEffect::SetChosenPlayer(_) | FxpEffect::Note { .. } => false,
            FxpEffect::ChooseFirst { .. } => true,
            FxpEffect::AttachNew { inner, .. } | FxpEffect::BlockingNew { inner, .. } => node_needs(inner),
        }
    }

    /// 包在里面的效果（找衍生物脚本时往里走）。
    pub fn inner_effects(&self) -> Vec<&Effect> {
        match self {
            FxpEffect::KwChoice { inner, .. }
            | FxpEffect::KwRandom { inner, .. }
            | FxpEffect::ProtectionFromPlayers { inner, .. }
            | FxpEffect::LandwalkOf { inner, .. }
            | FxpEffect::Excess { inner, .. }
            | FxpEffect::Radiance { inner, .. }
            | FxpEffect::NoPrevent(inner)
            | FxpEffect::NoRedirect(inner)
            | FxpEffect::Placer { inner, .. }
            | FxpEffect::AsCombat(inner)
            | FxpEffect::ExileDying { inner, .. }
            | FxpEffect::Link(inner)
            | FxpEffect::WithCounters { inner, .. }
            | FxpEffect::CopyMod { inner, .. }
            | FxpEffect::AttachToPlayer { inner, .. }
            | FxpEffect::PumpShared { inner, .. }
            | FxpEffect::IfWouldDestroy { inner, .. }
            | FxpEffect::AttachNew { inner, .. }
            | FxpEffect::BlockingNew { inner, .. }
            | FxpEffect::NoRegen { inner, .. } => vec![&**inner],
            FxpEffect::Seq(list) => list.iter().collect(),
            _ => vec![],
        }
    }

    /// 里面带着的衍生物脚本。
    pub fn token_scripts(&self) -> Vec<String> {
        match self {
            FxpEffect::CopyNamed { script, .. } if !script.is_empty() => vec![script.clone()],
            _ => vec![],
        }
    }

    pub fn shift(&mut self, offset: usize) {
        let fix = |w: &mut Who| {
            if let Who::Slot(i) = w {
                *i += offset;
            }
        };
        match self {
            FxpEffect::KwChoice { inner, .. } | FxpEffect::KwRandom { inner, .. } | FxpEffect::Excess { inner, .. } => shift_inner(inner, offset),
            FxpEffect::ProtectionFromPlayers { inner, who, .. } | FxpEffect::LandwalkOf { inner, from: who } => {
                shift_inner(inner, offset);
                if let Who::Slot(i) = who {
                    *i += offset;
                }
            }
            FxpEffect::Remember { what: RemWhat::Objects(w), .. } => fix(w),
            FxpEffect::NoteCards { cards, .. } => fix(cards),
            FxpEffect::Remember { .. } | FxpEffect::Act(_) => {}
            FxpEffect::ForgetImprinted(w) => fix(w),
            FxpEffect::Digital(d) => d.shift(offset),
            FxpEffect::MustBlock(m) => {
                for w in [&mut m.blocker, &mut m.attacker].into_iter().flatten() {
                    fix(w);
                }
                if let Some((_, w)) = &mut m.choose {
                    fix(w);
                }
            }
            FxpEffect::CopyNamed { controller, attach_to, .. } | FxpEffect::CopyRandom { controller, attach_to, .. } => {
                for w in [controller, attach_to].into_iter().flatten() {
                    fix(w);
                }
            }
            FxpEffect::Attach(a) => {
                for w in [&mut a.object, &mut a.to, &mut a.chooser].into_iter().flatten() {
                    fix(w);
                }
            }
            FxpEffect::Discard { who, how } => {
                fix(who);
                if let DiscardHow::Defined(w) = how {
                    fix(w);
                }
            }
            FxpEffect::Radiance { inner, slot } => {
                shift_inner(inner, offset);
                *slot += offset;
            }
            FxpEffect::NoPrevent(inner) | FxpEffect::NoRedirect(inner) | FxpEffect::AsCombat(inner) | FxpEffect::Link(inner) | FxpEffect::NoRegen { inner, .. } => shift_inner(inner, offset),
            FxpEffect::Placer { inner, who } => {
                shift_inner(inner, offset);
                if let Some(w) = who {
                    fix(w);
                }
            }
            FxpEffect::ExileDying { inner, who, .. } => {
                shift_inner(inner, offset);
                if let Some(w) = who {
                    fix(w);
                }
            }
            FxpEffect::ExtraBlocks { who, .. } | FxpEffect::DrawUpTo { who, .. } => fix(who),
            FxpEffect::Seq(list) => {
                for e in list {
                    let n = Node { effect: e.clone(), condition: None, optional: false }.shifted(offset);
                    *e = n.effect;
                }
            }
            FxpEffect::DamageAllFrom { source, .. } => {
                if let Defined::Mem(crate::card::effects::flow::MemRef::Slot(i)) = source {
                    *i += offset;
                }
            }
            FxpEffect::TapChoose { chooser, .. } => {
                if let Some(w) = chooser {
                    fix(w);
                }
            }
            FxpEffect::ReorderMoved { .. } => {}
            FxpEffect::SacrificeX { who, .. } => fix(who),
            FxpEffect::WithCounters { inner, .. } => shift_inner(inner, offset),
            FxpEffect::TargetRule { slot, rule } => {
                *slot += offset;
                if let TargetRuleKind::Chooser(w) = rule {
                    fix(w);
                }
            }
            FxpEffect::RemoveCounters(r) => {
                if let Some(w) = &mut r.who {
                    fix(w);
                }
            }
            FxpEffect::DamageExcessTo { to, excess_to, .. } => {
                fix(to);
                fix(excess_to);
            }
            FxpEffect::CountersPer { who, .. } | FxpEffect::CountersUpTo { who, .. } | FxpEffect::MoreOfExisting { who, .. } => fix(who),
            FxpEffect::ExileOnLeave(w) => {
                if let Some(w) = w {
                    fix(w);
                }
            }
            FxpEffect::Distribute { .. } => {}
            FxpEffect::CopyMod { inner, .. } => shift_inner(inner, offset),
            FxpEffect::AttachToPlayer { inner, player } => {
                shift_inner(inner, offset);
                fix(player);
            }
            FxpEffect::CountersAnyZone { who, .. } | FxpEffect::SetChosenPlayer(who) | FxpEffect::Note { who, .. } => fix(who),
            FxpEffect::ChooseFirst { chooser, inner, .. } => {
                shift_inner(inner, offset);
                if let Some(w) = chooser {
                    fix(w);
                }
            }
            FxpEffect::AttachNew { inner, to: w } | FxpEffect::BlockingNew { inner, attacker: w } => {
                shift_inner(inner, offset);
                fix(w);
            }
            FxpEffect::CountersAllIn { .. } | FxpEffect::FollowRemembered | FxpEffect::DamageEachRelative { .. } => {}
            FxpEffect::RememberTop { who, .. } => fix(who),
            FxpEffect::AltDest { inner, .. } | FxpEffect::PumpShared { inner, .. } | FxpEffect::IfWouldDestroy { inner, .. } => shift_inner(inner, offset),
            FxpEffect::DestroyStackSource(w) => fix(w),
            FxpEffect::DestroyNotedSources => {}
        }
    }
}

fn node_needs(e: &Effect) -> bool {
    Ability { slots: vec![], nodes: vec![Node { effect: e.clone(), condition: None, optional: false }], modes: None }.needs_decisions()
}

fn shift_inner(e: &mut Box<Effect>, offset: usize) {
    let n = Node { effect: (**e).clone(), condition: None, optional: false }.shifted(offset);
    **e = n.effect;
}

pub fn fxp(e: FxpEffect) -> Effect {
    Effect::Fxp(Box::new(e))
}

fn node(e: FxpEffect) -> Node {
    Node { effect: fxp(e), condition: None, optional: false }
}

// ---------------- 预处理 ----------------

/// 只影响提示、描述、界面的参数（这一块碰到的，通用的那些 Params 自己认）。
const COSMETIC: &[&str] = &[
    "ShowCurrentCard",
    // 宣告数量时的提示标题
    "AnnounceTitle",
    "ValidCardsDesc",
    "IfDesc",
    "DefinedDesc",
    "NumCardsDesc",
    "ChangeNumDesc",
    "ChoicesDesc",
    "ValidTgtDesc",
    "PreCostDesc",
    "ShowMilledCards",
    "ShowSacrificedCards",
    "ShowCardToActivator",
    "ChangeValidDesc",
    "AtEOTDesc",
    // 给 AI 的「这是终极异能」
    "Ultimate",
    "ChoicePrompt",
    "RevealTitle",
    "ChoiceTitle",
    "SelectPrompt",
    "OptionPrompt",
];

/// 预处理拿到的、要在效果前后补的东西。
#[derive(Clone, Debug, Default)]
pub struct Prep {
    pub conds: Vec<Condition>,
    kw_choice: Option<Vec<(String, Keyword)>>,
    kw_random: Option<(Vec<Keyword>, u32, bool)>,
    /// (点名的牌手, 只算其中的对手, 换成他们的对手)
    kw_players: Option<(String, bool, bool)>,
    landwalk_of: Option<String>,
    excess: Option<(String, Option<ValidExpr>)>,
    rem: Vec<RawRem>,
    forget_imprinted: Option<String>,
    /// 目标咒语要有符合的目标（并进这个节点的目标位筛选）
    targeting: Option<ValidExpr>,
    /// 目标还要符合这一条（并进目标位筛选）
    also_valid: Option<ValidExpr>,
    /// 光辉：目标和与它有共同颜色的其他生物都受影响
    radiance: bool,
    /// 这次伤害不能被防止
    no_prevent: bool,
    /// 这次伤害不能被转移
    no_redirect: bool,
    /// 消灭的不能重生（None＝可以重生；Some(None)＝都不能；Some(筛选)＝符合的不能）
    no_regen: Option<Option<ValidExpr>>,
    /// 放指示物的人（PutCounter 的 Placer$）
    placer: Option<String>,
    /// 这次伤害算战斗伤害
    as_combat: bool,
    /// 「本回合如果它将死去，改为放逐」：点名的（None＝这次受到伤害的）
    exile_dying: Option<Option<String>>,
    exile_dying_linked: bool,
    /// 本回合还能多阻挡几个（None＝任意多个）
    extra_blocks: Option<Option<u32>>,
    /// 放进牌库的几张牌要排先后
    reorder: bool,
    /// 先后由效果的操控者排（不是拥有者）
    reorder_by_controller: bool,
    /// 放逐到来源离开战场为止
    link: bool,
    /// 放指示物时由这位牌手选（PutCounter 的 Chooser$）
    chooser: Option<String>,
    /// 目标位的附加规则（牌手的写法先存成字符串，等知道目标位再解析）
    rules: Vec<TargetRuleKind>,
    rule_chooser: Option<String>,
    /// 做完之后清掉记住的（Play 的 ForgetRemembered$）
    forget_all: bool,
    /// 选牌的牌手记成选过的牌手
    set_chosen: Option<String>,
    /// 看顶挑牌之前先记住牌库顶这么多张
    reveal_top: Option<Amount>,
    /// 找到的牌可以改放到这里：(区, 放底)
    alt_dest: Option<(Zone, bool)>,
    /// 只获得这些区里符合的牌也有的关键字
    shared_kw: Option<(Vec<Zone>, ValidExpr, Vec<crate::card::Keyword>)>,
    /// 进战场的灵气结附在这位牌手身上
    attach_player: Option<String>,
    /// 离开战场时改为放逐（LeaveBattlefield$ Exile）；`leave_changed`：对象是这次换区进战场的
    exile_on_leave: bool,
    leave_changed: bool,
    /// 反击异能时连来源一起消灭
    destroy_source: bool,
    /// 目标咒语会消灭符合的永久物才反击
    would_destroy: Option<ValidExpr>,
}

#[derive(Clone, Debug)]
enum RawRem {
    What(RemWhat),
    /// 自己的目标位或点名的作用对象
    Affected,
}

impl Prep {
    /// 要不要在效果节点前面开始记事件。
    pub fn needs_mark(&self) -> bool {
        self.reorder || self.leave_changed || self.rem.iter().any(|r| matches!(r, RawRem::What(w) if !matches!(w, RemWhat::Objects(_))))
    }
}

fn step_list(s: &str) -> Result<Vec<Step>, Unsupported> {
    crate::card::activated::limits::parse_steps(s)
}

fn mana_colors(s: &str) -> Result<Vec<Color>, Unsupported> {
    s.split_whitespace().map(|t| Color::from_symbol(t).ok_or_else(|| bad(format!("花费的法术力 {s}")))).collect()
}

/// 编译一个节点之前：认领这一块的参数。`api` 是效果名。
pub fn prepare(api: &str, p: &mut Params, svars: &BTreeMap<String, String>, ab_line: bool) -> Result<Prep, Unsupported> {
    let mut prep = Prep::default();
    for k in COSMETIC {
        p.take(k);
    }
    // 只防文字改变效果（我们没有改文字的效果），规则上什么也不做
    p.take("LockInText");
    // 忠诚异能的标记只在起动行上有意义；子效果上抄来的（Grist 的衍生物）不起作用
    if !ab_line {
        p.take("Planeswalker");
    }
    // 已经亮出过（只影响亮不亮给别人看）
    p.take("AlreadyRevealed");
    // 结算时的条件换个说法
    // 写成 False 的是反过来的条件（「若不是你的回合」，Eddymurk Crab），不是没写
    for (key, yes, no) in [("ConditionPlayerTurn", Condition::YourTurn, Condition::NotYourTurn), ("ConditionOpponentTurn", Condition::NotYourTurn, Condition::YourTurn)] {
        match p.take(key).as_deref() {
            None => {}
            Some("True") => prep.conds.push(yes),
            Some("False") => prep.conds.push(no),
            Some(x) => return Err(bad(format!("{key} {x}"))),
        }
    }
    // 只在轮抓类对局里做（ConditionGameTypes$ Draft,QuestDraft，开局前动用轮抓牌池的牌）：引擎里没有对局内的轮抓牌池，条件永远不成立，节点整个略过
    if let Some(s) = p.take("ConditionGameTypes") {
        if !s.split(',').all(|t| matches!(t.trim(), "Draft" | "QuestDraft")) {
            return Err(bad(format!("ConditionGameTypes {s}")));
        }
        prep.conds.push(Condition::Compare { amount: Amount::Fixed(0), cmp: Cmp::Ge, n: 1 });
    }
    if let Some(s) = p.take("ConditionPhases") {
        prep.conds.push(Condition::Fxp(FxpCond::Steps(step_list(&s)?)));
    }
    // 起动限制（起动式异能行）与施放限制（咒语行）之外的 ActivationPhases 就是「此刻在这些步骤里」
    if let Some(s) = p.take("ActivationPhases") {
        prep.conds.push(Condition::Fxp(FxpCond::Steps(step_list(&s)?)));
    }
    if let Some(s) = p.take("ConditionManaSpent") {
        prep.conds.push(Condition::Fxp(FxpCond::ManaSpent { colors: mana_colors(&s)?, spent: true }));
    }
    if let Some(s) = p.take("ConditionManaNotSpent") {
        prep.conds.push(Condition::Fxp(FxpCond::ManaSpent { colors: mana_colors(&s)?, spent: false }));
    }
    if let Some(c) = p.take("ConditionActivationLimit") {
        let (cmp, n) = Cmp::parse_with_number(&c).ok_or_else(|| bad(format!("ConditionActivationLimit {c}")))?;
        prep.conds.push(Condition::Fxp(FxpCond::Activations { cmp, n }));
    }
    // 「不存在」：ConditionPresent 的反面
    // 跟着 ConditionDefined 的是「点名的里面没有」（Fallaji Archaeologist：记住的牌里没有＝没拿牌），
    // 改写成点名条件比 0，交给 take_condition_one 那一路；不能当成「战场上没有」
    if p.peek("ConditionDefined").is_some() && p.peek("ConditionPresent").is_none() && p.peek("ConditionCompare").is_none() {
        if let Some(v) = p.take("ConditionNotPresent") {
            p.map_insert("ConditionPresent", &v);
            p.map_insert("ConditionCompare", "EQ0");
        }
    }
    if let Some(v) = p.take("ConditionNotPresent") {
        prep.conds.push(crate::card::count::present_in(p.take("ConditionZone"), ValidExpr::parse(&v)?, Cmp::Eq, 0)?);
    }
    // 赠礼：kw 那边把「许了赠礼」改写成了 Condition$，剩下的比较与区在这里收
    if matches!(p.peek("Condition"), Some("GiftPromised")) && p.peek("ConditionPresent").is_none() {
        let not = matches!(p.peek("ConditionCompare"), Some("EQ0"));
        if p.peek("ConditionDefined") == Some("Self") || p.peek("ConditionDefined").is_none() {
            p.take("ConditionDefined");
            p.take("ConditionCompare");
            p.take("ConditionZone");
            if not {
                p.map_insert("Condition", "GiftNotPromised");
            }
        }
    }
    // 第二个「存在」条件
    if let Some(v) = p.take("ConditionPresent2") {
        let (cmp, n) = match p.take("ConditionCompare2") {
            Some(c) => Cmp::parse_with_number(&c).ok_or_else(|| bad(format!("条件比较 {c}")))?,
            None => (Cmp::Ge, 1),
        };
        prep.conds.push(crate::card::count::present_in(p.take("ConditionZone2"), ValidExpr::parse(&v)?, cmp, n)?);
    }
    // 「你的生命少于……」
    if let Some(a) = p.take("ConditionLifeAmount") {
        let life = match p.take("ConditionLifeTotal").as_deref() {
            None | Some("You") => Amount::YourLife,
            // 目标牌手，或目标永久物的操控者
            Some("TargetedOrController") => {
                let who = crate::card::ability::parse_defined("TargetedOrController", None)?;
                let e = crate::card::count::CountExpr::Players { set: crate::card::count::PlayerSet::Defined(who), qty: crate::card::count::PlayerQty::Highest(Box::new(crate::card::count::PlayerQty::Life)) };
                Amount::Expr(Box::new(e))
            }
            Some(w) => return Err(bad(format!("ConditionLifeTotal {w}"))),
        };
        let (cmp, rhs) = crate::card::count::turn_stats::parse_cmp(&a, svars)?;
        prep.conds.push(crate::card::count::turn_stats::compare(life, cmp, rhs));
    }
    // 「点名的牌手里有……」
    if let Some(v) = p.take("ConditionPlayerContains") {
        let d = p.take("ConditionPlayerDefined").ok_or_else(|| bad("ConditionPlayerContains 缺 ConditionPlayerDefined"))?;
        let valid = ValidExpr::parse(if v == "You" { "Player.You" } else { &v })?;
        // 目标位还没读到：「目标的操控者」就是整项目标的操控者
        let who = match d.as_str() {
            "TargetedController" => crate::card::Who::Defined(crate::card::Defined::Mem(crate::card::effects::flow::MemRef::Controller(Box::new(crate::card::effects::flow::MemRef::Targeted)))),
            _ => crate::card::effects::flow::parse_any_defined(&d, None, None)?,
        };
        prep.conds.push(Condition::DefinedCount { who, valid, cmp: Cmp::Ge, n: 1 });
    }
    if let Some(d) = p.take("ConditionNoDifferentColors") {
        prep.conds.push(Condition::Fxp(FxpCond::SameColors(crate::card::effects::flow::parse_any_defined(&d, None, None)?)));
    }
    if let Some(c) = p.take("ConditionChosenColor") {
        let col = crate::card::statics::layer_mods::color_list(&c)?.into_iter().next().ok_or_else(|| bad(format!("ConditionChosenColor {c}")))?;
        prep.conds.push(Condition::Fxp(FxpCond::ChosenColor(col)));
    }
    // 延迟触发的 IsPresent$／PlayerTurn$ 等是那条触发自己的条件（到时候判），Forge 原样交给触发，这里不收
    let delayed = api == "DelayedTrigger";
    // 结算中的「你的回合／对手的回合」
    if !delayed {
        prep.conds.extend(crate::card::keyword::additions::take_turn_conditions(p)?);
    }
    // 结算中的 IsPresent（起动、施放限制之外）：此刻存在
    if let Some(v) = (!delayed).then(|| p.take("IsPresent")).flatten() {
        let (cmp, n) = match p.take("PresentCompare") {
            Some(c) => Cmp::parse_with_number(&c).ok_or_else(|| bad(format!("PresentCompare {c}")))?,
            None => (Cmp::Ge, 1),
        };
        let valid = ValidExpr::parse(&v)?;
        prep.conds.push(match p.take("PresentDefined") {
            Some(d) => Condition::DefinedCount { who: crate::card::effects::flow::parse_any_defined(&d, None, None)?, valid, cmp, n },
            None => crate::card::count::present_in(p.take("PresentZone"), valid, cmp, n)?,
        });
    }
    // 「X 是 1，或 X 不小于 4」
    if let Some(or) = p.take("OrOtherConditionSVarCompare") {
        let v = p.take("ConditionCheckSVar").ok_or_else(|| bad("OrOtherConditionSVarCompare 缺 ConditionCheckSVar"))?;
        let x = Amount::parse(&v, svars)?;
        let (c1, r1) = crate::card::count::turn_stats::parse_cmp(&p.take("ConditionSVarCompare").unwrap_or_else(|| "GE1".into()), svars)?;
        let (c2, r2) = crate::card::count::turn_stats::parse_cmp(&or, svars)?;
        prep.conds.push(Condition::Fxp(FxpCond::Any(vec![crate::card::count::turn_stats::compare(x.clone(), c1, r1), crate::card::count::turn_stats::compare(x, c2, r2)])));
    }
    // 只有 ConditionCheckSVar 与比较写成 ConditionCompare 的
    if p.peek("ConditionCheckSVar").is_some() && p.peek("ConditionSVarCompare").is_none() && p.peek("ConditionPresent").is_none() && p.peek("ConditionDefined").is_none() {
        if let Some(c) = p.take("ConditionCompare") {
            p.map_insert("ConditionSVarCompare", &c);
        }
    }
    // 同时有点名条件和 SVar 条件：SVar 那个在这里收
    let has_present = p.peek("ConditionPresent").is_some() || p.peek("ConditionDefined").is_some() || p.peek("Condition").is_some();
    if has_present {
        if let Some(v) = p.take("ConditionCheckSVar") {
            let (cmp, rhs) = crate::card::count::turn_stats::parse_cmp(&p.take("ConditionSVarCompare").unwrap_or_else(|| "GE1".into()), svars)?;
            prep.conds.push(crate::card::count::turn_stats::compare(Amount::parse(&v, svars)?, cmp, rhs));
        }
    }
    if api == "Pump" {
        if let Some(list) = p.take("KWChoice") {
            let mut out = Vec::new();
            for k in list.split(',').map(str::trim).filter(|k| !k.is_empty()) {
                out.push((k.to_string(), Keyword::parse_granted(k)?));
            }
            prep.kw_choice = Some(out);
        }
        if p.flag("RandomKeyword") {
            let list = p.take("KW").ok_or_else(|| bad("RandomKeyword 没有 KW"))?;
            let kws = list.split('&').map(|k| Keyword::parse_granted(k.trim())).collect::<Result<Vec<_>, _>>()?;
            let n = match p.take("RandomKWNum") {
                Some(v) => v.trim().parse().map_err(|_| bad(format!("RandomKWNum {v}")))?,
                None => 1,
            };
            prep.kw_random = Some((kws, n, p.flag("NoRepetition")));
        }
        prep.landwalk_of = p.take("DefinedLandwalk");
        // 「来自（你的）对手的保护」：关键字里的牌手由 DefinedKW$ 点名（「所选类别的地行」的 DefinedKW$ ChosenType 归 card/ability.rs）
        if p.peek("DefinedKW").is_some_and(|d| d != "ChosenType" && d != "ChosenColor") {
            let d = p.take("DefinedKW").unwrap_or_default();
            let kw = p.take("KW").ok_or_else(|| bad("DefinedKW 没有 KW"))?;
            let opponents_of = if kw.starts_with("Protection:Player.PlayerUID_ChosenPlayerUID:") {
                false
            } else if kw.starts_with("Protection:Player.OpponentOf PlayerUID_ChosenPlayerUID:") {
                true
            } else {
                return Err(bad(format!("DefinedKW 的关键字 {kw}")));
            };
            let (d, only_opponents) = match d.strip_suffix(".Opponent") {
                Some(h) => (h.to_string(), true),
                None => (d, false),
            };
            prep.kw_players = Some((d, only_opponents, opponents_of));
        }
        prep.forget_imprinted = p.take("ForgetImprinted");
    }
    if matches!(api, "DealDamage" | "Fight") {
        if let Some(name) = p.take("ExcessSVar") {
            let valid = p.take("ExcessSVarCondition").map(|v| ValidExpr::parse(&v)).transpose()?;
            prep.excess = Some((name, valid));
        }
    }
    if let Some(v) = p.take("TargetValidTargeting") {
        prep.targeting = Some(ValidExpr::parse(&v)?);
    }
    // 「选择一位生命比你多的目标对手」：目标还要符合这一条（起动、施放时就查）。
    // Play 上的是「放上堆叠后这个咒语要符合」，归 effects/objects/play.rs
    if let Some(v) = if api == "Play" { None } else { p.take("ValidAfterStack") } {
        let rest = v.strip_prefix("Ability.IsTargeting ").ok_or_else(|| bad(format!("ValidAfterStack {v}")))?;
        prep.also_valid = Some(ValidExpr::parse(rest)?);
    }
    // 看过对手手牌、由你挑：与亮出后你挑是同一回事（只差给不给别人看）
    if api == "Discard" && p.peek("Mode") == Some("LookYouChoose") {
        p.map_insert("Mode", "RevealYouChoose");
    }
    // 子异能上的 Cost$（`AB$ Draw | Cost$ Discard<1/Card>`）：「你可以付……，若你付了，就……」。
    // 起动式异能行的 Cost$ 在外层就拿走了；DB 上的 Cost$ 是模式的附加费用之类，不归这里
    if let Some(c) = if ab_line { p.take("Cost") } else { None } {
        if p.peek("UnlessCost").is_some() {
            return Err(bad("子异能既有 Cost 又有 UnlessCost"));
        }
        // 「这笔费用付任意多次」（`Mana<2 R\NumTimes> | Announce$ NumTimes`）：付几次记进那个名字
        let (c, times) = crate::card::keyword::additions::take_times_cost(&c, p)?;
        if let Some(t) = times {
            p.map_insert("UnlessTimes", &t.name);
            if let Some(m) = t.max {
                p.map_insert("UnlessTimesMax", &m.to_string());
            }
        }
        p.map_insert("UnlessCost", &c);
        p.map_insert("UnlessPayer", "You");
        p.map_insert("UnlessSwitched", "True");
        // 「付任意多的生命（不超过……）」：X 付的时候选，`XMax$` 是上限（card::keyword::additions::take_unless）
        if let Some(m) = p.take("XMax") {
            p.map_insert("UnlessXMax", &m);
        }
    }
    for (key, power) in [("MaxTotalTargetCMC", false), ("MaxTotalTargetPower", true)] {
        if let Some(v) = p.take(key) {
            prep.rules.push(TargetRuleKind::MaxTotal { power, max: Amount::parse(&v, svars)? });
        }
    }
    if p.flag("TargetsWithSameCreatureType") {
        prep.rules.push(TargetRuleKind::SameCreatureType { not: false });
    }
    if p.flag("TargetsWithoutSameCreatureType") {
        prep.rules.push(TargetRuleKind::SameCreatureType { not: true });
    }
    if p.flag("TargetsWithEqualToughness") {
        prep.rules.push(TargetRuleKind::EqualToughness);
    }
    if p.flag("TargetsAtRandom") {
        prep.rules.push(TargetRuleKind::Random);
        if p.flag("RandomNumTargets") {
            prep.rules.push(TargetRuleKind::RandomNum);
        }
    }
    match p.take("TargetsWithControllerProperty").as_deref() {
        None => {}
        Some("cmcLECardsInGraveyard") => prep.rules.push(TargetRuleKind::StatLeControllerGraveyard { power: false }),
        Some("powerLECardsInGraveyard") => prep.rules.push(TargetRuleKind::StatLeControllerGraveyard { power: true }),
        Some(o) => return Err(bad(format!("TargetsWithControllerProperty {o}"))),
    }
    if api == "Counter" {
        // 「放到牌库顶或底」：先照常放顶，再问要不要改放底
        if let Some(d) = p.take("DestinationChoice") {
            if d != "BottomOfLibrary,TopOfLibrary" || p.peek("Destination").is_some() {
                return Err(bad(format!("反击后放到 {d}")));
            }
            p.map_insert("Destination", "TopOfLibrary");
            prep.alt_dest = Some((Zone::Library, true));
        }
        prep.destroy_source = p.flag("DestroyPermanent");
        prep.would_destroy = p.take("ConditionWouldDestroy").map(|v| ValidExpr::parse(&v)).transpose()?;
    }
    prep.rule_chooser = p.take("TargetingPlayer");
    match p.take("LeaveBattlefield").as_deref() {
        None => {}
        Some("Exile") => {
            prep.exile_on_leave = true;
            prep.leave_changed = matches!(api, "ChangeZone" | "ChangeZoneAll");
        }
        Some(z) => return Err(bad(format!("离场时改去 {z}"))),
    }
    prep.radiance = p.flag("Radiance");
    // 放指示物的「共有关键字」自己认（card/effects/variants.rs）
    if let Some(z) = (api != "PutCounter").then(|| p.take("SharedKeywordsZone")).flatten() {
        let zones = z.split(',').map(crate::card::effects::misc::parse_zone).collect::<Result<Vec<_>, _>>()?;
        let restrict = ValidExpr::parse(&p.take("SharedRestrictions").unwrap_or_else(|| "Card".into()))?;
        // 关键字单独读（里面可以有「地行」「保护」这种族），结算时再挑出共有的给增益（crate::keywords::dynamic）
        let keywords = crate::card::keyword::dynamic::parse_shared_list(&p.take("KW").ok_or_else(|| bad("共有关键字缺 KW"))?)?;
        prep.shared_kw = Some((zones, restrict, keywords));
    }
    // 搜到的牌放到原定的地方或另一个地方（已知对象的换区另有一套，不归这里）
    if api == "ChangeZone" && p.peek("DestAltSVar").is_none() && p.peek("Defined").is_none() && p.peek("ValidTgts").is_none() {
        if let Some(z) = p.take("DestinationAlternative") {
            let zone = crate::card::effects::misc::parse_zone(&z)?;
            let bottom = match p.take("LibraryPositionAlternative").as_deref() {
                None | Some("0") => false,
                Some("-1") => true,
                Some(x) => return Err(bad(format!("LibraryPositionAlternative {x}"))),
            };
            prep.alt_dest = Some((zone, bottom));
        }
    }
    prep.no_prevent = p.flag("NoPrevention");
    if matches!(api, "Destroy" | "DestroyAll") {
        if p.flag("NoRegen") {
            prep.no_regen = Some(None);
        } else if let Some(v) = p.take("NoRegenValid") {
            prep.no_regen = Some(Some(ValidExpr::parse(&v)?));
        }
    }
    prep.no_redirect = api == "DealDamage" && p.flag("NoRedirection");
    prep.as_combat = api == "DealDamage" && p.flag("CombatDamage");
    if matches!(api, "DamageAll" | "Pump" | "Fight") {
        if let Some(d) = p.take("ReplaceDyingDefined") {
            prep.exile_dying = Some(if d == "Remembered" && api == "DamageAll" { None } else { Some(d) });
            prep.exile_dying_linked = p.flag("ReplaceDyingExiledWith");
        }
    }
    if api == "Pump" {
        if p.flag("CanBlockAny") {
            prep.extra_blocks = Some(None);
        } else if let Some(n) = p.take("CanBlockAmount") {
            prep.extra_blocks = Some(Some(n.trim().parse().map_err(|_| bad(format!("CanBlockAmount {n}")))?));
        }
    }
    if api == "Play" {
        // 点名了牌又给了筛选：筛选并进「能施放的咒语」；点名了牌，区就不用再说
        if p.peek("Defined").is_some() {
            if let Some(v) = p.take("Valid") {
                if matches!(p.peek("ValidSA"), None | Some("Spell")) {
                    p.map_insert("ValidSA", &v);
                } else {
                    return Err(bad("Play 的 Valid 与 ValidSA"));
                }
            }
            p.take("ValidZone");
        }
        // 已知简化：只有瞬间、法术会在离开堆叠时被放逐，永久物咒语结算后本来就在战场上
        if p.peek("ReplaceGraveyardValid") == Some("Instant,Sorcery") {
            p.take("ReplaceGraveyardValid");
        }
        prep.forget_all = p.flag("ForgetRemembered");
    }
    // 谁放的指示物：「你放指示物时」一类触发看它（wrap 里包一层）
    if matches!(api, "PutCounter" | "PutCounterAll") && p.peek("AmountByChosenMap").is_none() {
        prep.placer = p.take("Placer");
    }
    // 「带着指示物换区」由谁放（Ertai's Meddling：目标咒语的操控者放）
    if let Some(w) = p.take("WithCountersPlacer") {
        prep.placer = Some(w);
    }
    // 换个说法的参数
    match api {
        // 群体消灭本来就只在战场上
        "DestroyAll" if p.peek("Zone") == Some("Battlefield") => {
            p.take("Zone");
        }
        "ChangeZone" => {
            if let Some(n) = p.take("NumCards") {
                if p.peek("ChangeNum").is_none() {
                    p.map_insert("ChangeNum", &n);
                }
            }
            if let Some(o) = p.take("ValidOrigin") {
                if p.peek("Origin").is_none() {
                    p.map_insert("Origin", &o);
                }
            }
            // 换区的「不能重生」、进场替代里的换区：没有额外含义
            p.take("NoRegen");
            p.take("ETB");
        }
        "Pump" => {
            if p.peek("ValidCard") == Some("Card.Self") {
                p.take("ValidCard");
            }
            p.take("Mandatory");
            if p.peek("CounterType").is_none() {
                p.take("CounterNum");
            }
        }
        "Dig" if p.peek("ChangeValid").is_none() => {
            if let Some(v) = p.take("ChangeType") {
                p.map_insert("ChangeValid", &v);
            }
        }
        // 弃自己手里你选的牌：就是弃牌的人自己选
        "Discard" if p.peek("Mode") == Some("YouChoose") && matches!(p.peek("Defined"), None | Some("You")) && p.peek("ValidTgts").is_none() => {
            p.map_insert("Mode", "TgtChoose");
        }
        "Mill" if p.peek("Mode") == Some("TgtChoose") => {
            p.take("Mode");
        }
        "ChangeZoneAll" => {
            // 洗进牌库本来就是随机顺序
            if p.peek("Random").is_some() && p.peek("Shuffle") == Some("True") {
                p.take("Random");
            }
            if p.peek("DefinedPlayer").is_some() && p.peek("DefinedPlayer") == p.peek("Defined") {
                p.take("DefinedPlayer");
            }
        }
        "PutCounter" if p.peek("Choices").is_some() => {
            p.take("Mandatory");
        }
        _ => {}
    }
    // 没写作用对象的伤害：就是来源自己
    if api == "DealDamage" && ["ValidTgts", "Defined", "DividedAsYouChoose", "CardChoices", "PlayerChoices"].iter().all(|k| p.peek(k).is_none()) {
        p.map_insert("Defined", "Self");
    }
    // 结附着进场与进场后结附没有区别
    if p.peek("AttachedTo").is_some() {
        p.take("AttachAfter");
    }
    // 已知简化：谁来横置只影响「某牌手横置……时」一类触发，按效果操控者算
    if matches!(api, "Tap" | "TapAll" | "TapOrUntap") {
        p.take("Tapper");
        p.take("TapperController");
    }
    // 只取目标、不做事的增益：来源区只是说明
    if api == "Pump" && p.peek("NumAtt").is_none() && p.peek("NumDef").is_none() && p.peek("KW").is_none() {
        p.take("Origin");
        // 脚本把 ValidTgts$ 写成了 ValidTarget$（只取目标的增益）
        if p.peek("ValidTgts").is_none() {
            if let Some(v) = p.take("ValidTarget") {
                p.map_insert("ValidTgts", &v);
            }
        }
        // 「选择目标对手」：目标本身就是那个选择
        if p.peek("Choices") == Some("Player") && p.peek("ValidTgts").is_some() {
            p.take("Choices");
        }
    }
    if api == "ChangeZone" && p.peek("ChangeNum").is_some() && p.peek("Origin") == Some("Hand") {
        p.take("Amount");
        if p.peek("ChoiceZone") == Some("Hand") {
            p.take("ChoiceZone");
        }
    }
    if api == "ChangeZoneAll" && p.peek("Defined").is_none() {
        if let Some(d) = p.take("DefinedPlayer") {
            p.map_insert("Defined", &d);
        }
    }
    // 没写作用对象的获得控制权：就是来源自己
    if api == "GainControl" && p.peek("ValidTgts").is_none() && p.peek("Defined").is_none() && p.peek("AllValid").is_none() && p.peek("Choices").is_none() {
        p.map_insert("Defined", "Self");
    }
    // 有自己的目标位时，`Defined$ Targeted` 只是重复说明
    if p.peek("ValidTgts").is_some() && matches!(p.peek("Defined"), Some("Targeted" | "TargetedCard" | "ThisTargetedCard")) {
        p.take("Defined");
    }
    match api {
        // 「牺牲 n 个」的另一种写法；牺牲它自己；「牺牲它」的提示
        "Sacrifice" => {
            if let Some(n) = p.take("ChangeNum") {
                if p.peek("Amount").is_none() {
                    p.map_insert("Amount", &n);
                }
            }
            if p.peek("SacValid").is_none() {
                if let Some(v) = p.take("ValidCard") {
                    p.map_insert("SacValid", &v);
                }
            }
            p.take("OrString");
            if p.peek("Mode") == Some("TgtChoose") {
                p.take("Mode");
            }
        }
        "Discard" => {
            p.take("Mandatory");
            // 自己挑着弃的 Optional$ 是「至多弃这么多张」（可以少弃或不弃），不是先答「是否弃」（Forge DiscardEffect：min 0）
            if p.peek("Mode") == Some("TgtChoose") && p.peek("UnlessType").is_none() && p.flag("Optional") {
                p.map_insert("UpTo", "True");
            }
        }

        // 进场替代里的重置：就是进场时重置（没有额外含义）
        "Untap" => {
            p.take("ETB");
        }
        "PutCounter" if p.peek("Choices").is_some() => {
            prep.chooser = p.take("Chooser");
        }
        "ChangeZone" => {
            // 401.4：一次把两张以上的牌放进牌库同一处，先后可以任意排，脚本写没写 Reorder$ 都一样
            // （Hidetsugu and Kairi、Jace 的 0、Riverwise Augur 都没写）。只管从别的区挑几张放进去、不洗牌的
            let explicit = p.flag("Reorder");
            let into_library = p.peek("Destination") == Some("Library") && !p.peek("Origin").is_some_and(|o| o.split(',').any(|z| z.trim() == "Library"));
            let several = p.peek("ChangeNum").is_some_and(|n| n != "1");
            let scrambled = p.peek("Shuffle") == Some("True") || p.peek("RandomOrder").is_some() || p.peek("AtRandom").is_some();
            prep.reorder = explicit || (into_library && several && !scrambled);
            // 指定牌手、又没让他自己挑：牌是操控者挑的，先后也归操控者（Agonizing Memories）
            prep.reorder_by_controller = p.peek("ValidTgts").is_some() && p.peek("Chooser").is_none() && p.peek("DefinedPlayer").is_none();
        }
        "ChangeZoneAll" => {
            if p.peek("ChangeType").is_none() {
                p.map_insert("ChangeType", "Card");
            }
            if p.peek("Duration") == Some("UntilHostLeavesPlay") {
                p.take("Duration");
                prep.link = true;
            }
        }
        _ => {}
    }
    // 记下来
    match api {
        "UntapAll" => {
            if p.flag("RememberUntapped") {
                prep.rem.push(RawRem::What(RemWhat::Untapped));
            }
        }
        "SacrificeAll" => {
            if p.flag("ImprintSacrificed") {
                prep.rem.push(RawRem::What(RemWhat::Changed { imprint: true }));
            }
        }
        "Animate" => {
            if p.flag("RememberAnimated") {
                prep.rem.push(RawRem::Affected);
            }
        }
        "Dig" if p.peek("RememberRevealed").is_some() => {
            p.take("RememberRevealed");
            // 「可以亮出」：亮不亮只是给不给别人看
            p.take("RevealOptional");
            let n = match p.peek("DigNum") {
                Some(v) => Amount::parse(v, svars)?,
                None => Amount::Fixed(1),
            };
            prep.reveal_top = Some(n);
        }
        "Dig" if p.peek("SetChosenPlayer").is_some() => {
            p.take("SetChosenPlayer");
            prep.set_chosen = Some(p.peek("Choser").or(p.peek("Chooser")).unwrap_or("You").to_string());
        }
        "ChangeZone" if p.peek("AttachedToPlayer").is_some() => {
            prep.attach_player = p.take("AttachedToPlayer");
        }
        "Surveil" => {
            if p.flag("RememberMoved") {
                prep.rem.push(RawRem::What(RemWhat::ChangedTo(Zone::Graveyard)));
            }
            if p.flag("RememberKept") {
                prep.rem.push(RawRem::What(RemWhat::SurveilKept));
            }
        }
        "Dig" => {
            if let Some(z) = p.take("RememberMovedToZone") {
                let zone = match z.as_str() {
                    "2" => crate::card::effects::misc::parse_zone(p.peek("DestinationZone2").unwrap_or("Library"))?,
                    "1" => crate::card::effects::misc::parse_zone(p.peek("DestinationZone").unwrap_or("Hand"))?,
                    o => return Err(bad(format!("RememberMovedToZone {o}"))),
                };
                let first = crate::card::effects::misc::parse_zone(p.peek("DestinationZone").unwrap_or("Hand"))?;
                let second = crate::card::effects::misc::parse_zone(p.peek("DestinationZone2").unwrap_or("Library"))?;
                prep.rem.push(RawRem::What(if first == second { if z == "1" { RemWhat::DigChosen } else { return Err(bad("RememberMovedToZone 2：两个去处相同".to_string())) } } else { RemWhat::ChangedTo(zone) }));
            }
        }
        "ChangeZone" => {
            if p.flag("RememberSearched") {
                prep.rem.push(RawRem::What(RemWhat::Searchers));
            }
        }
        "Token" => {
            if p.flag("RememberSource") {
                prep.rem.push(RawRem::What(RemWhat::Objects(Who::Defined(Defined::Itself))));
            }
        }
        "ChangeZoneAll" | "Mill" => {
            if p.flag("Imprint") {
                prep.rem.push(RawRem::What(RemWhat::Changed { imprint: true }));
            }
        }
        "Play" => {
            let (r, f, i) = (p.flag("RememberPlayed"), p.flag("ForgetPlayed"), p.flag("ImprintPlayed"));
            if r || f || i {
                prep.rem.push(RawRem::What(RemWhat::Played { remember: r, forget: f, imprint: i }));
            }
        }
        "Counter" => {
            if p.flag("RememberCounteredCMC") {
                prep.rem.push(RawRem::What(RemWhat::CounteredCmc));
            }
            if p.flag("RememberCounteredSA") {
                prep.rem.push(RawRem::What(RemWhat::CounteredAll));
            }
            if p.flag("RememberSplicedOntoCounteredSpell") {
                prep.rem.push(RawRem::What(RemWhat::SplicedOntoCountered));
            }
            // 记下被反击的那个（反击前记，之后按最后已知信息看它的操控者、名字）
            if p.flag("RememberForCounter") {
                prep.rem.push(RawRem::Affected);
            }
        }
        "DealDamage" => {
            if p.flag("RememberAmount") {
                prep.rem.push(RawRem::What(RemWhat::DamageAmount));
            }
        }
        "Discard" => {
            if p.flag("RememberDiscardingPlayers") {
                prep.rem.push(RawRem::What(RemWhat::DiscardingPlayers));
            }
        }
        "RemoveCounter" => {
            if p.flag("RememberRemoved") {
                prep.rem.push(RawRem::What(RemWhat::RemovedEach));
            }
            if p.flag("RememberAmount") {
                prep.rem.push(RawRem::What(RemWhat::RemovedAmount));
            }
        }
        "Proliferate" => {
            if p.flag("RememberPut") {
                prep.rem.push(RawRem::What(RemWhat::PutOn));
            }
        }
        // 移动＝从来源移去再放上：移了几个按移去的数，放在了谁身上按放上的记
        "MoveCounter" => {
            if p.flag("RememberAmount") {
                prep.rem.push(RawRem::What(RemWhat::RemovedAmount));
            }
            if p.flag("RememberPut") {
                prep.rem.push(RawRem::What(RemWhat::PutOn));
            }
        }
        "PutCounter" | "PutCounterAll" => {
            if p.flag("RememberCostMana") {
                prep.rem.push(RawRem::What(RemWhat::CostMana));
            }
            if p.flag("RememberAmount") {
                prep.rem.push(RawRem::What(RemWhat::PutAmount));
            }
            if p.flag("RememberPut") | p.flag("RememberCards") {
                prep.rem.push(RawRem::What(RemWhat::PutOn));
            }
        }
        "AlterAttribute" => {
            if p.flag("RememberAltered") {
                prep.rem.push(RawRem::Affected);
            }
        }
        "Pump" | "PumpAll" => {
            if p.flag("RememberPumped") {
                prep.rem.push(RawRem::Affected);
            }
        }
        "Attach" => {
            // 结附到牌手的（诅咒）没有「结附」事件可记，交给效果自己记（effects/params.rs）
            if p.peek("PlayerChoices").is_none() && p.flag("RememberAttached") {
                prep.rem.push(RawRem::What(RemWhat::Attached));
            }
        }
        "RemoveFromCombat" => {
            if p.flag("RememberRemovedFromCombat") {
                prep.rem.push(RawRem::Affected);
            }
        }
        "Goad" => {
            if p.flag("RememberGoaded") {
                prep.rem.push(RawRem::Affected);
            }
        }
        "GainControl" => {
            if p.flag("RememberControlled") {
                prep.rem.push(RawRem::What(RemWhat::Controlled));
            }
        }
        "Destroy" | "Tap" => {
            // 「就算没消灭／没横置也记住」：直接记作用对象（消灭前的样子）
            if p.flag("AlwaysRemember") {
                p.take("RememberLKI");
                p.take("RememberTapped");
                prep.rem.push(RawRem::Affected);
            }
        }
        _ => {}
    }
    Ok(prep)
}

/// 预处理收的条件并进节点条件。
pub fn with_conds(c: Option<Condition>, prep: &Prep) -> Option<Condition> {
    if prep.conds.is_empty() {
        return c;
    }
    let mut all: Vec<Condition> = c.into_iter().collect();
    all.extend(prep.conds.iter().cloned());
    Some(if all.len() == 1 { all.pop().unwrap() } else { Condition::All(all) })
}

/// PumpAll 的 RememberPumped 记的是符合的那些：借「放上指示物的对象」的写法不行，这里直接按筛选记。
fn pumped_all(effect: &Effect) -> Option<Who> {
    match effect {
        Effect::PumpAll { valid, .. } => Some(Who::Defined(Defined::ValidIn { zones: vec![Zone::Battlefield], valid: valid.clone() })),
        Effect::Tail(t) => match t.as_ref() {
            crate::card::effects::misc::TailEffect::PumpAll { valid, .. } => Some(Who::Defined(Defined::ValidIn { zones: vec![Zone::Battlefield], valid: valid.clone() })),
            _ => None,
        },
        Effect::Stx(e) => crate::card::effects::zone_grant::zone_pumped_all(e),
        _ => None,
    }
}

/// 效果的作用对象（给「记住被增益的」「就算没消灭也记住」用）。
/// 效果的作用对象（点名的或目标位）；结算时要先看它指向谁的包装用。
pub(crate) fn affected(effect: &Effect) -> Option<Who> {
    affected_of(effect)
}

fn affected_of(effect: &Effect) -> Option<Who> {
    match effect {
        Effect::Pump { who, .. } | Effect::Destroy { who } | Effect::Tap { who } | Effect::Counter { who } => Some(who.clone()),
        Effect::Animate { who, .. } => Some(who.clone()),
        Effect::Obj(o) => match o.as_ref() {
            crate::effects::objects::ObjEffect::Goad { who, .. } => Some(who.clone()),
            _ => None,
        },
        Effect::Tail(t) => match t.as_ref() {
            crate::card::effects::misc::TailEffect::CounterTo { who, .. } => Some(who.clone()),
            crate::card::effects::misc::TailEffect::Pump(p) => Some(p.who.clone()),
            crate::card::effects::misc::TailEffect::Animate(a) => a.who.clone(),
            crate::card::effects::misc::TailEffect::Suspect { who, .. } | crate::card::effects::misc::TailEffect::Attribute { who, .. } => Some(who.clone()),
            crate::card::effects::misc::TailEffect::RemoveFromCombat { who, .. } => Some(who.clone()),
            _ => None,
        },
        Effect::Stx(e) => match e.as_ref() {
            crate::card::effects::zone_grant::StxEffect::ZonePump { who: Some(w), .. } => Some(w.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// 光辉：把效果的作用对象（必须是自己的目标位）换成「整项的目标」，结算时再并进同色的生物。
fn radiate(effect: Effect) -> Result<Effect, Unsupported> {
    use crate::card::effects::flow::MemRef;
    let all = Who::Defined(Defined::Mem(MemRef::Targeted));
    let mut e = effect;
    let who: &mut Who = match &mut e {
        Effect::DealDamage { to, .. } => to,
        Effect::Pump { who, .. } | Effect::Destroy { who } | Effect::Untap { who } | Effect::Tap { who } => who,
        Effect::Tail(t) => match t.as_mut() {
            crate::card::effects::misc::TailEffect::Damage(d) => &mut d.to,
            crate::card::effects::misc::TailEffect::Pump(p) => &mut p.who,
            _ => return Err(bad("光辉的效果")),
        },
        Effect::Obj(o) => match o.as_mut() {
            crate::effects::objects::ObjEffect::PreventDamage { who, .. } | crate::effects::objects::ObjEffect::Protection { who, .. } => who,
            _ => return Err(bad("光辉的效果")),
        },
        _ => return Err(bad("光辉的效果")),
    };
    let Who::Slot(slot) = *who else { return Err(bad("光辉没有目标")) };
    *who = all;
    Ok(fxp(FxpEffect::Radiance { inner: Box::new(e), slot }))
}

/// 把效果包一层（结算时选关键字、记下超出的伤害、光辉、伤害不能被防止……）。
pub fn wrap(effect: Effect, prep: &Prep, own: Option<usize>, last: Option<usize>) -> Result<Effect, Unsupported> {
    let mut effect = effect;
    if prep.radiance {
        effect = radiate(effect)?;
    }
    if let Some(c) = &prep.chooser {
        let chooser = crate::card::effects::variants::defined_at(c, own, last)?;
        match &mut effect {
            Effect::Tail(t) => match t.as_mut() {
                crate::card::effects::misc::TailEffect::Counters(cs) if matches!(cs.how, crate::card::effects::variants::CounterHow::Choose(..)) => cs.who = chooser,
                _ => return Err(bad("PutCounter 的 Chooser")),
            },
            _ => return Err(bad("PutCounter 的 Chooser")),
        }
    }
    if prep.no_prevent {
        effect = fxp(FxpEffect::NoPrevent(Box::new(effect)));
    }
    if let Some(pl) = &prep.placer {
        let who = if pl == "Controller" { None } else { Some(crate::card::effects::variants::defined_at(pl, own, last)?) };
        effect = fxp(FxpEffect::Placer { inner: Box::new(effect), who });
    }
    if prep.no_redirect {
        effect = fxp(FxpEffect::NoRedirect(Box::new(effect)));
    }
    if let Some(valid) = &prep.no_regen {
        effect = fxp(FxpEffect::NoRegen { inner: Box::new(effect), valid: valid.clone() });
    }
    if prep.as_combat {
        effect = fxp(FxpEffect::AsCombat(Box::new(effect)));
    }
    if let Some(d) = &prep.exile_dying {
        let who = d.as_ref().map(|d| crate::card::effects::variants::defined_at(d, own, last)).transpose()?;
        effect = fxp(FxpEffect::ExileDying { inner: Box::new(effect), who, linked: prep.exile_dying_linked });
    }
    if prep.link {
        effect = fxp(FxpEffect::Link(Box::new(effect)));
    }
    if let Some((zone, bottom)) = prep.alt_dest {
        effect = fxp(FxpEffect::AltDest { inner: Box::new(effect), zone, bottom });
    }
    if let Some(valid) = &prep.would_destroy {
        effect = fxp(FxpEffect::IfWouldDestroy { inner: Box::new(effect), valid: valid.clone() });
    }
    if let Some((zones, restrict, keywords)) = &prep.shared_kw {
        effect = fxp(FxpEffect::PumpShared { inner: Box::new(effect), zones: zones.clone(), restrict: restrict.clone(), keywords: keywords.clone() });
    }
    if let Some(d) = &prep.attach_player {
        let player = match d.as_str() {
            "ParentTarget" => Who::Slot(own.and_then(|i| i.checked_sub(1)).or(last).ok_or_else(|| bad("ParentTarget 但没有目标"))?),
            d => crate::card::effects::variants::defined_at(d, own, last)?,
        };
        effect = fxp(FxpEffect::AttachToPlayer { inner: Box::new(effect), player });
    }
    if let Some(choices) = &prep.kw_choice {
        // 「自己和目标各得……」（ThisDefinedAndTgts）编成两个增益一串，选的关键字两个都给
        let pump_seq = matches!(&effect, Effect::Fxp(f) if matches!(f.as_ref(), FxpEffect::Seq(list) if list.iter().all(|e| matches!(e, Effect::Pump { .. }))));
        if !pump_seq && !matches!(&effect, Effect::Pump { .. } | Effect::Stx(_)) && !matches!(&effect, Effect::Tail(t) if matches!(t.as_ref(), crate::card::effects::misc::TailEffect::Pump(_))) {
            return Err(bad("KWChoice 不是增益"));
        }
        effect = fxp(FxpEffect::KwChoice { inner: Box::new(effect), choices: choices.clone() });
    }
    if let Some((d, only_opponents, opponents_of)) = &prep.kw_players {
        let is_pump = matches!(&effect, Effect::Pump { .. }) || matches!(&effect, Effect::Tail(t) if matches!(t.as_ref(), crate::card::effects::misc::TailEffect::Pump(_)));
        if !is_pump {
            return Err(bad("DefinedKW 不是增益"));
        }
        let who = crate::card::effects::variants::defined_at(d, None, own.or(last))?;
        effect = fxp(FxpEffect::ProtectionFromPlayers { inner: Box::new(effect), who, only_opponents: *only_opponents, opponents_of: *opponents_of });
    }
    if let Some(d) = &prep.landwalk_of {
        if !matches!(&effect, Effect::Pump { .. }) && !matches!(&effect, Effect::Tail(t) if matches!(t.as_ref(), crate::card::effects::misc::TailEffect::Pump(_))) {
            return Err(bad("DefinedLandwalk 不是增益"));
        }
        let from = crate::card::effects::variants::defined_at(d, None, own.or(last))?;
        effect = fxp(FxpEffect::LandwalkOf { inner: Box::new(effect), from });
    }
    if let Some((choices, n, fresh)) = &prep.kw_random {
        if !matches!(&effect, Effect::Pump { .. }) && !matches!(&effect, Effect::Tail(t) if matches!(t.as_ref(), crate::card::effects::misc::TailEffect::Pump(_))) {
            return Err(bad("RandomKeyword 不是增益"));
        }
        effect = fxp(FxpEffect::KwRandom { inner: Box::new(effect), choices: choices.clone(), n: *n, fresh: *fresh });
    }
    if let Some((name, valid)) = &prep.excess {
        effect = fxp(FxpEffect::Excess { inner: Box::new(effect), name: name.clone(), valid: valid.clone() });
    }
    Ok(effect)
}

/// 效果节点之前补的节点（「记住作用对象」要在它离场前记）。
pub fn before(prep: &Prep, effect: &Effect, api: &str, ab: &mut Ability, own: Option<usize>) -> Result<Vec<Node>, Unsupported> {
    let mut out = Vec::new();
    if let Some(v) = &prep.also_valid {
        let i = own.ok_or_else(|| bad("ValidAfterStack 没有目标"))?;
        let [extra] = v.alts.as_slice() else { return Err(bad("ValidAfterStack 的写法")) };
        for alt in &mut ab.slots[i].valid.alts {
            alt.props.extend(extra.props.iter().cloned());
        }
    }
    if let Some(v) = &prep.targeting {
        let i = own.ok_or_else(|| bad("TargetValidTargeting 没有目标"))?;
        for alt in &mut ab.slots[i].valid.alts {
            alt.props.push(crate::card::filter::valid::Prop::F(Box::new(crate::card::filter::props::FProp::Fxp(Box::new(FxpProp::Targeting(v.clone()))))));
        }
    }
    for r in &prep.rem {
        if let RawRem::Affected = r {
            let who = match api {
                "PumpAll" => pumped_all(effect),
                _ => affected_of(effect),
            }
            .ok_or_else(|| bad(format!("{api} 记不了作用对象")))?;
            out.push(node(FxpEffect::Remember { what: RemWhat::Objects(who), keep: true }));
        }
    }
    if let Some(d) = &prep.forget_imprinted {
        out.push(node(FxpEffect::ForgetImprinted(parse_defined(d, None)?)));
    }
    if prep.destroy_source {
        let who = affected_of(effect).ok_or_else(|| bad(format!("{api} 的 DestroyPermanent")))?;
        out.push(node(FxpEffect::DestroyStackSource(who)));
    }
    if !prep.rules.is_empty() || prep.rule_chooser.is_some() {
        let slot = own.ok_or_else(|| bad("目标规则但没有目标"))?;
        for rule in &prep.rules {
            out.push(node(FxpEffect::TargetRule { slot, rule: rule.clone() }));
        }
        if let Some(d) = &prep.rule_chooser {
            // 「父异能目标的操控者」：指这个目标位之前的那个
            let who = match d.as_str() {
                "ParentTargetedController" => Who::Defined(Defined::TargetedController(slot.checked_sub(1).ok_or_else(|| bad("ParentTargetedController 但没有父目标"))?)),
                d => crate::card::effects::variants::defined_at(d, None, slot.checked_sub(1))?,
            };
            out.push(node(FxpEffect::TargetRule { slot, rule: TargetRuleKind::Chooser(who) }));
        }
    }
    if prep.exile_on_leave {
        // 换区的：刚进战场的那些；其余：效果的作用对象
        let who = if matches!(api, "ChangeZone" | "ChangeZoneAll") { None } else { Some(affected_of(effect).ok_or_else(|| bad("离场改放逐的对象"))?) };
        if who.is_some() {
            out.push(node(FxpEffect::ExileOnLeave(who)));
        }
    }
    if let Some(n) = &prep.reveal_top {
        let who = match (own, effect) {
            (Some(i), _) => Who::Slot(i),
            (None, Effect::Dig { who, .. }) => who.clone(),
            (None, Effect::Tail(t)) => match t.as_ref() {
                crate::card::effects::misc::TailEffect::Dig(d) => d.who.clone(),
                _ => return Err(bad("RememberRevealed 的写法")),
            },
            _ => return Err(bad("RememberRevealed 的写法")),
        };
        out.push(node(FxpEffect::RememberTop { who, amount: n.clone() }));
    }
    if let Some(amount) = prep.extra_blocks {
        let who = affected_of(effect).ok_or_else(|| bad("多阻挡的对象"))?;
        out.push(node(FxpEffect::ExtraBlocks { who, amount }));
    }
    Ok(out)
}

/// 效果节点之后补的节点。`more`：后面还有别的「记下来」节点要读同一批事件。
pub fn after(prep: &Prep, more: bool) -> Vec<Node> {
    let whats: Vec<RemWhat> = prep
        .rem
        .iter()
        .filter_map(|r| match r {
            RawRem::What(w) => Some(w.clone()),
            _ => None,
        })
        .collect();
    let n = whats.len() + usize::from(prep.reorder);
    let n = n + usize::from(prep.exile_on_leave && prep.leave_changed);
    let mut out: Vec<Node> = whats.into_iter().enumerate().map(|(i, what)| node(FxpEffect::Remember { what, keep: more || i + 1 < n })).collect();
    if prep.exile_on_leave && prep.leave_changed {
        out.push(node(FxpEffect::Remember { what: RemWhat::LeaveExile, keep: more || prep.reorder }));
    }
    if prep.reorder {
        out.push(node(FxpEffect::ReorderMoved { keep: more, by_controller: prep.reorder_by_controller }));
    }
    if let Some(c) = &prep.set_chosen {
        if let Ok(w) = crate::card::effects::variants::defined_at(c, None, None) {
            out.push(node(FxpEffect::SetChosenPlayer(w)));
        }
    }
    if prep.destroy_source {
        out.push(node(FxpEffect::DestroyNotedSources));
    }
    if prep.reveal_top.is_some() {
        out.push(node(FxpEffect::FollowRemembered));
    }
    if prep.forget_all {
        out.push(crate::card::effects::flow::flow_node(crate::card::effects::flow::FlowEffect::Cleanup(crate::card::effects::flow::CleanupOp { remembered: true, ..Default::default() })));
    }
    out
}

// ---------------- 整条效果写法 ----------------

/// 这条效果要不要由这里编译。
pub fn wants(api: &str, p: &Params, own: Option<&crate::card::TargetSlot>) -> bool {
    let players_slot = own.is_some_and(|s| s.valid.is_players_only());
    match api {
        "MustBlock" => true,
        "CopyPermanent" if p.peek("DefinedName").is_some() || p.peek("ValidSupportedCopy").is_some() || p.peek("AtEOTTrig").is_some() || (players_slot && p.peek("Defined").is_some()) => true,
        "Attach" => {
            p.peek("Choices").is_some()
                || p.peek("Chooser").is_some()
                || (p.peek("Object").is_some() && (p.peek("Defined").is_some() || own.is_none()))
                // 任意数量的一批（亚德恩）：要结算时挑
                || (p.peek("Object").is_some_and(|o| o.starts_with("Valid ")) && p.peek("Optional").is_some())
        }
        "Discard" => p.peek("UnlessType").is_some() || matches!(p.peek("Mode"), Some("Defined" | "RevealDiscardAll")),
        "ChangeZoneAll" if p.peek("GainControl").is_some() || p.peek("LibraryPosition").is_some() => true,
        "Tap" => p.peek("CardChoices").is_some(),
        "Untap" if p.peek("UntapExactly").is_some() => true,
        // 区里的牌获得关键字交给 card/effects/zone_grant.rs（它还认返照、延缓与永久的持续时间）
        "Pump" | "PumpAll" if p.peek("PumpZone").is_some() => false,
        "Sacrifice" => p.peek("Destroy").is_some() || p.peek("StrictAmount").is_some() || p.peek("Random").is_some(),
        "Token" if p.peek("WithCountersType").is_some() => true,
        "UntapAll" | "PumpAll" | "TapAll" if p.peek("Defined").is_some() => true,
        "Untap" if p.peek("UntapUpTo").is_some() && p.peek("Defined").is_some() => true,
        "ChangeZoneAll" if own.is_some_and(|s| !s.valid.is_players_only()) => true,
        "ChangeZone" if own.is_some_and(|s| s.valid.is_players_only()) && p.peek("Defined").is_some_and(|d| !d.starts_with("Targeted")) && p.peek("ChangeType").is_none() => true,
        "PutCounter" if p.peek("TgtZone").is_some_and(|z| z != "Battlefield") && p.peek("Defined").is_some() => true,
        "PutCounterAll" | "RemoveCounterAll" if p.peek("ValidZone").is_some_and(|z| z != "Battlefield") => true,
        "PumpAll" => p.peek("Duration") == Some("Permanent"),
        "GainLife" | "LoseLife" => own.is_some() && p.peek("Defined").is_some(),
        "Draw" => p.peek("Upto").is_some() || p.peek("UpTo").is_some(),
        "PutCounterAll" => p.peek("CounterType2").is_some(),
        "DamageAll" => p.peek("DamageSource").is_some(),
        "RemoveCounter" => p.peek("UpTo").is_some() || p.peek("Choices").is_some() || p.peek("CounterNum") == Some("Any"),
        "PutCounter" if p.peek("ChoiceAmount").is_some() => true,
        "PutCounter" if p.peek("ForColor").is_some() => true,
        "Pump" if p.peek("NoteCards").is_some() || p.peek("ClearNotedCardsFor").is_some() => true,
        "GainControl" if p.peek("Choices").is_some() => true,
        "CopyPermanent" if p.peek("AttachedTo").is_some() && p.peek("Choices").is_none() => true,
        "Token" | "CopyPermanent" if p.peek("TokenBlocking").is_some() => true,
        "PutCounter" if p.peek("UpTo").is_some() && p.peek("MaxFromEffect").is_none() && p.peek("Choices").is_none() => true,
        "CopySpellAbility" => p.peek("RememberNewCard").is_some() || p.peek("RememberCopies").is_some(),
        "Animate" | "AnimateAll" => {
            let odd_type = p.peek("Types").is_some_and(|t| t.split(',').any(|t| t.trim().contains(' ') || matches!(t.trim(), "Legendary" | "Snow" | "Basic" | "World")));
            odd_type || p.peek("HiddenKeywords").is_some() || p.peek("Name").is_some() || p.peek("Incorporate").is_some() || (api == "Animate" && p.peek("ManaCost").is_some())
        }
        "DealDamage" if p.peek("RelativeTarget").is_some() => true,
        "DealDamage" => p.peek("ExcessDamage").is_some() || (own.is_some() && p.peek("Defined").is_some() && p.peek("DividedAsYouChoose").is_none() && p.peek("ReplaceDyingDefined").is_none()),
        "Pump" if own.is_some() && p.peek("ThisDefinedAndTgts").is_some() => true,
        "PutCounter" => {
            p.peek("CounterNumPerDefined").is_some()
                || p.peek("MaxFromEffect").is_some()
                || p.peek("EachExistingCounter").is_some()
                // 「选它身上已有的一种」（带 Choices$ 的是另一种写法，归 variants 的 ExistingKind）
                || (p.peek("CounterType") == Some("ExistingCounter") && p.peek("Choices").is_none())
                || (own.is_some() && p.peek("Defined").is_some_and(|d| !matches!(d, "Targeted" | "TargetedCard")))
        }
        _ => false,
    }
}

fn opt_defined(p: &mut Params, key: &str, own: Option<usize>, last: Option<usize>) -> Result<Option<Who>, Unsupported> {
    p.take(key).map(|d| crate::card::effects::variants::defined_at(&d, own, last)).transpose()
}

/// 编译这一块的整条效果。
pub fn compile(api: &str, p: &mut Params, svars: &BTreeMap<String, String>, ab: &mut Ability, own: Option<usize>, last: Option<usize>) -> Result<Effect, Unsupported> {
    let e = match api {
        "MustBlock" => {
            // 「父异能的目标」是自己目标位之前那个
            let parent = own.and_then(|i| i.checked_sub(1)).or(last.filter(|&l| Some(l) != own));
            let attacker = match p.take("DefinedAttacker") {
                None => None,
                Some(d) if d == "ParentTarget" => Some(Who::Slot(parent.ok_or_else(|| bad("ParentTarget 但没有父目标"))?)),
                Some(d) => Some(crate::card::effects::variants::defined_at(&d, None, parent)?),
            };
            // 只有一个进攻者：「挡住所有点名的」与「挡住它」一样
            p.take("BlockAllDefined");
            match p.take("Duration").as_deref() {
                None | Some("UntilEndOfCombat") => {}
                Some(d) => return Err(bad(format!("逼挡的持续时间 {d}"))),
            }
            let choose = match p.take("Choices") {
                Some(v) => {
                    let chooser = opt_defined(p, "Chooser", own, last)?.unwrap_or(Who::Defined(Defined::You));
                    Some((ValidExpr::parse(&v)?, chooser))
                }
                None => None,
            };
            let blocker = match (own, choose.is_some()) {
                (Some(i), _) => Some(Who::Slot(i)),
                (None, true) => None,
                (None, false) => Some(opt_defined(p, "Defined", None, last)?.ok_or_else(|| bad("MustBlock 没有阻挡者"))?),
            };
            FxpEffect::MustBlock(Box::new(MustBlockSpec { blocker, choose, attacker }))
        }
        "CopyPermanent" if p.peek("AttachedTo").is_none() && p.peek("TokenBlocking").is_none() => return compile_copy(p, svars, own, last),
        "Attach" => {
            p.take("Move");
            p.take("AttachAfter");
            let chooser = opt_defined(p, "Chooser", own, last)?;
            let object_batch = p.peek("Object").is_some_and(|o| o.starts_with("Valid "));
            let object = opt_defined(p, "Object", own, last)?;
            let choices = p.take("Choices").map(|v| ValidExpr::parse(&v)).transpose()?;
            let (choose_object, choose_to) = if object.is_some() { (None, choices) } else { (choices, None) };
            // 目标位若已当作结附物，结附到的就是点名的（默认来源）
            let slot_used = matches!(object, Some(Who::Slot(i)) if Some(i) == own);
            let to = match (p.take("Defined"), own) {
                (Some(d), _) => Some(crate::card::effects::variants::defined_at(&d, own, last)?),
                // 结附到的是结算时选的：目标位只是用来点名结附物的（「把结附在目标永久物上的灵气移到……」）
                (None, Some(_)) if choose_to.is_some() => None,
                (None, Some(i)) if !slot_used => Some(Who::Slot(i)),
                _ => None,
            };
            if choose_to.is_some() && to.is_some() {
                return Err(bad("Attach 既选结附到的又点名"));
            }
            let choose_zone = match p.take("ChoiceZone").as_deref() {
                None | Some("Battlefield") => None,
                Some("Graveyard") => Some(Zone::Graveyard),
                Some(z) => return Err(bad(format!("结附到 {z} 里的牌"))),
            };
            let choose_player = p.take("PlayerChoices").map(|v| ValidExpr::parse(&v)).transpose()?;
            if choose_player.is_some() && (to.is_some() || choose_to.is_some()) {
                return Err(bad("Attach 既选牌手又选牌"));
            }
            let remember = choose_player.is_some() && p.flag("RememberAttached");
            // 「把任意数量的灵气和武具结附到……」：Object$ Valid 加 Optional$，结算时挑哪几件
            let pick_any = object_batch && p.flag("Optional");
            FxpEffect::Attach(Box::new(AttachSpec { object, choose_object, to, choose_to, chooser, choose_zone, choose_player, remember, pick_any }))
        }
        "Discard" => {
            let who = match (own, p.take("Defined")) {
                (Some(i), _) => Who::Slot(i),
                (None, Some(d)) => crate::card::effects::variants::defined_at(&d, None, last)?,
                (None, None) => Who::Defined(Defined::You),
            };
            let how = match (p.take("Mode").as_deref(), p.take("UnlessType")) {
                (Some("TgtChoose") | None, Some(t)) => DiscardHow::Unless { amount: amount_of(p, "NumCards", 1, svars, own, last)?, valid: ValidExpr::parse(&t)? },
                (Some("Defined"), None) => DiscardHow::Defined(crate::card::effects::variants::defined_at(&p.take("DefinedCards").ok_or_else(|| bad("弃牌方式 Defined 缺 DefinedCards"))?, own, last)?),
                (Some("RevealDiscardAll"), None) => {
                    p.take("DiscardValidDesc");
                    DiscardHow::RevealAll(ValidExpr::parse(&p.take("DiscardValid").unwrap_or_else(|| "Card".into()))?)
                }
                (m, u) => return Err(bad(format!("弃牌方式 {m:?} {u:?}"))),
            };
            FxpEffect::Discard { who, how }
        }
        // 老写法的群体换区不认进场附加项：交给效果长尾那套完整写法
        "ChangeZoneAll" if p.peek("GainControl").is_some() || p.peek("LibraryPosition").is_some() => return crate::card::effects::misc::compile_zone(api, p, svars, &ab.slots, own, last),
        "Tap" => {
            let valid = ValidExpr::parse(&p.take("CardChoices").unwrap_or_default())?;
            let any = p.flag("AnyNumber");
            p.take("MinChoiceAmount");
            FxpEffect::TapChoose { valid, amount: amount_of(p, "ChoiceAmount", 1, svars, own, last)?, any, untap: false, chooser: None }
        }
        // 「点名的牌手操控的所有……」：筛选里并进操控者
        "UntapAll" | "PumpAll" | "TapAll" if p.peek("Defined").is_some() => {
            let d = p.take("Defined").unwrap_or_default();
            let valid = crate::card::seat::with_controller(ValidExpr::parse(&p.take("ValidCards").ok_or_else(|| bad(format!("{api} 缺 ValidCards")))?)?, &d, last)?;
            if api == "UntapAll" {
                return Ok(Effect::UntapAll { valid });
            }
            if api == "TapAll" {
                return Ok(Effect::TapAll { valid });
            }
            let keywords = match p.take("KW") {
                None => vec![],
                Some(list) => list.split('&').map(|k| Keyword::parse_granted(k.trim())).collect::<Result<Vec<_>, _>>()?,
            };
            let power = amount_of(p, "NumAtt", 0, svars, own, last)?;
            let toughness = amount_of(p, "NumDef", 0, svars, own, last)?;
            let duration = match p.take("Duration").as_deref() {
                None | Some("UntilEndOfTurn") => crate::card::duration::Duration::EndOfTurn,
                Some("Permanent") => crate::card::duration::Duration::Permanent,
                Some(d) => return Err(bad(format!("持续时间 {d}"))),
            };
            return Ok(crate::card::effects::misc::tail(crate::card::effects::misc::TailEffect::PumpAll { valid, power, toughness, keywords, duration }));
        }
        "CopySpellAbility" => {
            let remember = p.flag("RememberNewCard") | p.flag("RememberCopies");
            let inner = crate::effects::objects::compile(api, p, svars, own, last)?;
            FxpEffect::CopyMod { inner: Box::new(Effect::Obj(Box::new(inner))), remember }
        }
        // 牌手「记下」一件事（选了战争／和平……），之后按 NotedFor 找这些牌手
        "Pump" if p.peek("NoteCards").is_some() || p.peek("ClearNotedCardsFor").is_some() => {
            let clear = p.peek("ClearNotedCardsFor").is_some();
            let keys: Vec<String> = p.take(if clear { "ClearNotedCardsFor" } else { "NoteCardsFor" }).unwrap_or_default().split(',').map(|k| k.trim().to_string()).filter(|k| !k.is_empty()).collect();
            // 记下的是牌（`NoteCards$ Remembered`，轮抓里放逐的牌）：只有轮抓类对局才有这些牌，条件（ConditionGameTypes）永远不成立，Remembered 恒空，这一步什么也不记
            let noted_cards = p.peek("NoteCards") == Some("Remembered");
            let r = if noted_cards {
                p.take("NoteCards");
                p.take("Defined");
                let who = crate::card::effects::variants::defined_at("Remembered", own, last)?;
                FxpEffect::Note { who, keys: vec![], clear: false }
            } else {
            // 记的是牌（触发的来源、记住的牌……）：不是牌手
            if !clear && p.peek("NoteCards") != Some("Self") {
                let cards = crate::card::effects::variants::defined_at(&p.take("NoteCards").unwrap_or_default(), own, last)?;
                p.take("Defined");
                return Ok(fxp(FxpEffect::NoteCards { cards, keys }));
            }
            if !clear {
                p.take("NoteCards");
            }
            let who = crate::card::effects::variants::defined_at(&p.take("Defined").unwrap_or_else(|| "You".into()), own, last)?;
            FxpEffect::Note { who, keys, clear }
            };
            r
        }
        // 「由某人选一个……获得控制权」：先选，再按「选过的牌」获得控制权
        "GainControl" if p.peek("Choices").is_some() => {
            let valid = ValidExpr::parse(&p.take("Choices").unwrap_or_default())?;
            let chooser = opt_defined(p, "Chooser", own, last)?;
            match p.take("Defined").as_deref() {
                None | Some("ChosenCard") => {}
                Some(d) => return Err(bad(format!("GainControl 的 Choices 又点名 {d}"))),
            }
            p.map_insert("Defined", "ChosenCard");
            let inner = crate::effects::objects::compile(api, p, svars, own, last)?;
            FxpEffect::ChooseFirst { valid, chooser, inner: Box::new(Effect::Obj(Box::new(inner))) }
        }
        // 复制品结附在点名的对象上（灵气、装备的复制品）
        "CopyPermanent" if p.peek("AttachedTo").is_some() => {
            let to = crate::card::effects::variants::defined_at(&p.take("AttachedTo").unwrap_or_default(), own, last)?;
            p.take("AttachAfter");
            let inner = compile_copy(p, svars, own, last)?;
            FxpEffect::AttachNew { inner: Box::new(inner), to }
        }
        // 复制品进场时就在阻挡
        "CopyPermanent" if p.peek("TokenBlocking").is_some() => {
            let attacker = crate::card::effects::variants::defined_at(&p.take("TokenBlocking").unwrap_or_default(), own, last)?;
            FxpEffect::BlockingNew { inner: Box::new(compile_copy(p, svars, own, last)?), attacker }
        }
        // 衍生物进场时就在阻挡
        "Token" if p.peek("TokenBlocking").is_some() => {
            let attacker = crate::card::effects::variants::defined_at(&p.take("TokenBlocking").unwrap_or_default(), own, last)?;
            let inner = if crate::card::effects::variants::fx_wants(api, p, own.is_some()) {
                crate::card::effects::variants::compile_fx(api, p, svars, ab, own, last, false)?
            } else {
                let script = p.take("TokenScript").ok_or_else(|| bad("Token 缺 TokenScript"))?;
                match p.take("TokenOwner").as_deref() {
                    None | Some("You") => {}
                    Some(o) => return Err(bad(format!("衍生物归属 {o}"))),
                }
                Effect::Token { script, amount: amount_of(p, "TokenAmount", 1, svars, own, last)?, tapped: p.flag("TokenTapped") }
            };
            FxpEffect::BlockingNew { inner: Box::new(inner), attacker }
        }
        // 「放至多 n 个」
        "PutCounter" if p.peek("UpTo").is_some() && p.peek("MaxFromEffect").is_none() => {
            p.take("UpTo");
            p.take("ETB");
            let kind = CounterKind::parse(&p.take("CounterType").ok_or_else(|| bad("PutCounter 缺 CounterType"))?);
            let who = match (own, p.take("Defined")) {
                (Some(i), _) => Who::Slot(i),
                (None, Some(d)) => crate::card::effects::variants::defined_at(&d, None, last)?,
                (None, None) => Who::Defined(Defined::Itself),
            };
            FxpEffect::CountersUpTo { who, kind, amount: amount_of(p, "CounterNum", 1, svars, own, last)?, max_total: None }
        }
        // 「每种颜色各选一个那种颜色的……放指示物」：五步，每步把「选过的颜色」换成那种颜色
        "PutCounter" if p.peek("ForColor").is_some() => {
            p.take("ForColor");
            let valid = p.take("Choices").ok_or_else(|| bad("ForColor 缺 Choices"))?;
            if !valid.contains("ChosenColor") {
                return Err(bad("ForColor 的 Choices 不看颜色"));
            }
            p.take("ChoiceTitle");
            let kind = CounterKind::parse(&p.take("CounterType").ok_or_else(|| bad("PutCounter 缺 CounterType"))?);
            let n = amount_of(p, "CounterNum", 1, svars, own, last)?;
            let list = ["White", "Blue", "Black", "Red", "Green"].iter().map(|c| ValidExpr::parse(&valid.replace("ChosenColor", c))).collect::<Result<Vec<_>, _>>()?;
            let spec = crate::card::effects::variants::CounterSpec { who: Who::Defined(Defined::You), kinds: vec![(kind, n)], divided: false, how: crate::card::effects::variants::CounterHow::ChooseEach(list) };
            return Ok(crate::card::effects::misc::tail(crate::card::effects::misc::TailEffect::Counters(Box::new(spec))));
        }
        "PutCounter" if p.peek("ChoiceAmount").is_some() => {
            let valid = ValidExpr::parse(&p.take("Choices").ok_or_else(|| bad("分配指示物缺 Choices"))?)?;
            let kind = CounterKind::parse(&p.take("CounterType").ok_or_else(|| bad("PutCounter 缺 CounterType"))?);
            let max = amount_of(p, "ChoiceAmount", 1, svars, own, last)?;
            p.take("ChoiceTitle");
            let (total, each, min) = match p.take("DividedAsYouChoose") {
                Some(v) => {
                    p.take("CounterNum");
                    (Amount::parse_at(&v, svars, own, last)?, None, amount_of(p, "MinChoiceAmount", 1, svars, own, last)?)
                }
                // 不是分配：选中的每个各放 CounterNum 个；没写最少就是要选满
                None => {
                    if !matches!(p.take("Defined").as_deref(), None | Some("ChosenCard")) {
                        return Err(bad("ChoiceAmount 又点名别的对象"));
                    }
                    let min = match p.take("MinChoiceAmount") {
                        Some(v) => Amount::parse_at(&v, svars, own, last)?,
                        None => max.clone(),
                    };
                    (Amount::Fixed(0), Some(amount_of(p, "CounterNum", 1, svars, own, last)?), min)
                }
            };
            FxpEffect::Distribute { valid, min, max, kind, total, each }
        }
        // 「由点名的牌手重置至多 n 个」
        "Untap" if p.peek("UntapUpTo").is_some() => {
            p.take("UntapUpTo");
            let valid = ValidExpr::parse(&p.take("UntapType").ok_or_else(|| bad("Untap 缺 UntapType"))?)?;
            let chooser = Some(crate::card::effects::variants::defined_at(&p.take("Defined").unwrap_or_default(), own, last)?);
            FxpEffect::TapChoose { valid, amount: amount_of(p, "Amount", 1, svars, own, last)?, any: true, untap: true, chooser }
        }
        // 「目标永久物与结附在它上面的灵气」：先动灵气，再动目标
        "ChangeZoneAll" if own.is_some() => {
            let i = own.unwrap_or_default();
            let ct = p.take("ChangeType").unwrap_or_default();
            let (with_target, rest): (Vec<&str>, Vec<&str>) = ct.split(',').map(str::trim).partition(|a| *a == "TargetedCard.Self");
            p.take("UseAllOriginZones");
            let from = crate::card::ability::parse_zones_opt(p.take("Origin"))?.unwrap_or_else(|| vec![Zone::Battlefield]);
            let to = crate::card::effects::misc::parse_zone(&p.take("Destination").ok_or_else(|| bad("ChangeZoneAll 缺 Destination"))?)?;
            let mut list = Vec::new();
            if !rest.is_empty() {
                list.push(Effect::MoveAll { valid: ValidExpr::parse(&rest.join(","))?, from, to });
            }
            if !with_target.is_empty() {
                list.push(Effect::Move { who: Who::Slot(i), origin: None, to, tapped: false, bottom: false, shuffle: false });
            }
            FxpEffect::Seq(list)
        }
        // 目标是牌手（只拿来当付费者之类），换区的是点名的牌
        "ChangeZone" if p.peek("Defined").is_some_and(|d| !d.starts_with("Targeted")) && p.peek("ChangeType").is_none() => {
            if p.peek("DefinedPlayer") == Some("You") {
                p.take("DefinedPlayer");
            }
            p.take("Hidden");
            return crate::card::effects::misc::compile_zone(api, p, svars, &ab.slots, None, own);
        }
        "PutCounter" if p.peek("TgtZone").is_some() => {
            p.take("TgtZone");
            let who = crate::card::effects::variants::defined_at(&p.take("Defined").unwrap_or_default(), own, last)?;
            let kind = CounterKind::parse(&p.take("CounterType").ok_or_else(|| bad("PutCounter 缺 CounterType"))?);
            FxpEffect::CountersAnyZone { who, kind, amount: amount_of(p, "CounterNum", 1, svars, own, last)? }
        }
        "PutCounterAll" | "RemoveCounterAll" if p.peek("ValidZone").is_some() => {
            let zone = crate::card::effects::misc::parse_zone(&p.take("ValidZone").unwrap_or_default())?;
            let valid = ValidExpr::parse(&p.take("ValidCards").ok_or_else(|| bad(format!("{api} 缺 ValidCards")))?)?;
            let kind = CounterKind::parse(&p.take("CounterType").ok_or_else(|| bad(format!("{api} 缺 CounterType")))?);
            FxpEffect::CountersAllIn { zone, valid, kind, amount: amount_of(p, "CounterNum", 1, svars, own, last)?, remove: api == "RemoveCounterAll" }
        }
        "Untap" => {
            p.take("UntapExactly");
            let valid = ValidExpr::parse(&p.take("UntapType").ok_or_else(|| bad("Untap 缺 UntapType"))?)?;
            let chooser = match p.take("Defined") {
                Some(d) => Some(crate::card::effects::variants::defined_at(&d, own, last)?),
                None => None,
            };
            FxpEffect::TapChoose { valid, amount: amount_of(p, "Amount", 1, svars, own, last)?, any: false, untap: true, chooser }
        }
        "Sacrifice" => {
            let valid = match p.take("SacValid") {
                Some(v) if v != "Self" && v != "Card.Self" => ValidExpr::parse(&v)?,
                _ => ValidExpr::self_only(),
            };
            let who = match (own, p.take("Defined")) {
                (Some(i), _) => Who::Slot(i),
                (None, Some(d)) => crate::card::effects::variants::defined_at(&d, None, last)?,
                (None, None) => Who::Defined(Defined::You),
            };
            FxpEffect::SacrificeX { valid, amount: amount_of(p, "Amount", 1, svars, own, last)?, who, destroy: p.flag("Destroy"), strict: p.flag("StrictAmount"), random: p.flag("Random"), any: false }
        }
        "Token" if p.peek("WithCountersType").is_some() => {
            let kinds = p.take("WithCountersType").unwrap_or_default();
            let n = amount_of(p, "WithCountersAmount", 1, svars, own, last)?;
            let counters = kinds.split(',').map(|k| (CounterKind::parse(k), n.clone())).collect();
            let inner = if crate::card::effects::variants::fx_wants(api, p, own.is_some()) {
                crate::card::effects::variants::compile_fx(api, p, svars, ab, own, last, false)?
            } else {
                let script = p.take("TokenScript").ok_or_else(|| bad("Token 缺 TokenScript"))?;
                match p.take("TokenOwner").as_deref() {
                    None | Some("You") => {}
                    Some(o) => return Err(bad(format!("衍生物归属 {o}"))),
                }
                Effect::Token { script, amount: amount_of(p, "TokenAmount", 1, svars, own, last)?, tapped: p.flag("TokenTapped") }
            };
            FxpEffect::WithCounters { inner: Box::new(inner), counters }
        }
        "PumpAll" => {
            p.take("Duration");
            let valid = ValidExpr::parse(&p.take("ValidCards").ok_or_else(|| bad("PumpAll 缺 ValidCards"))?)?;
            let keywords = match p.take("KW") {
                None => vec![],
                Some(list) => list.split('&').map(|k| Keyword::parse_granted(k.trim())).collect::<Result<Vec<_>, _>>()?,
            };
            let power = amount_of(p, "NumAtt", 0, svars, own, last)?;
            let toughness = amount_of(p, "NumDef", 0, svars, own, last)?;
            return Ok(crate::card::effects::misc::tail(crate::card::effects::misc::TailEffect::PumpAll { valid, power, toughness, keywords, duration: crate::card::duration::Duration::Permanent }));
        }
        // 目标只用来算数值，得失生命的是点名的牌手
        "GainLife" | "LoseLife" => {
            let who = crate::card::effects::variants::defined_at(&p.take("Defined").unwrap_or_default(), None, last)?;
            let amount = amount_of(p, "LifeAmount", 0, svars, own, last)?;
            return Ok(if api == "GainLife" { Effect::GainLife { amount, who } } else { Effect::LoseLife { amount, who } });
        }
        "Draw" => {
            p.take("Upto");
            p.take("UpTo");
            let who = match (own, p.take("Defined")) {
                (Some(i), _) => Who::Slot(i),
                (None, Some(d)) => crate::card::effects::variants::defined_at(&d, None, last)?,
                (None, None) => Who::Defined(Defined::You),
            };
            FxpEffect::DrawUpTo { who, amount: amount_of(p, "NumCards", 1, svars, own, last)? }
        }
        "PutCounterAll" => {
            let valid = ValidExpr::parse(&p.take("ValidCards").ok_or_else(|| bad("PutCounterAll 缺 ValidCards"))?)?;
            let mut list = Vec::new();
            for (k, n, v) in [("CounterType", "CounterNum", "ValidCards0"), ("CounterType2", "CounterNum2", "ValidCards2")] {
                let Some(kind) = p.take(k) else { continue };
                let valid = match p.take(v) {
                    Some(x) => ValidExpr::parse(&x)?,
                    None => valid.clone(),
                };
                list.push(Effect::PutCounterAll { kind: CounterKind::parse(&kind), amount: amount_of(p, n, 1, svars, own, last)?, valid });
            }
            FxpEffect::Seq(list)
        }
        "DamageAll" => {
            let source = crate::card::effects::flow::parse_source(&p.take("DamageSource").unwrap_or_default(), own, last)?;
            FxpEffect::DamageAllFrom {
                amount: amount_of(p, "NumDmg", 0, svars, own, last)?,
                cards: p.take("ValidCards").map(|v| ValidExpr::parse(&v)).transpose()?,
                players: p.take("ValidPlayers").map(|v| ValidExpr::parse(&v)).transpose()?,
                source,
            }
        }
        "Animate" | "AnimateAll" => {
            // 超类别、改名这两样老写法不认：先摘出来，其余交给效果长尾的完整写法，再把它们加回改动里
            let mut extra: Vec<crate::card::statics::Mod> = Vec::new();
            if let Some(list) = p.take("Types") {
                let mut rest: Vec<String> = Vec::new();
                for t in list.split(',').map(str::trim).filter(|t| !t.is_empty()) {
                    let tl = crate::card::TypeLine::parse(t);
                    for s in tl.supertypes {
                        extra.push(crate::card::statics::Mod::Fxp(Box::new(FxpMod::AddSupertype(s))));
                    }
                    rest.extend(tl.types.iter().map(|ty| format!("{ty:?}")));
                    rest.extend(tl.subtypes.iter().cloned());
                }
                if !rest.is_empty() {
                    p.map_insert("Types", &rest.join(","));
                }
            }
            if let Some(h) = p.take("HiddenKeywords") {
                let kws = match p.take("Keywords") {
                    Some(k) => format!("{k} & {h}"),
                    None => h,
                };
                p.map_insert("Keywords", &kws);
            }
            if let Some(n) = p.take("Name") {
                extra.push(crate::card::statics::Mod::Fxp(Box::new(FxpMod::SetName(n))));
            }
            // 改法术力费用（炼金的永久改动）：只认永久的，费用改动不进层，由 Game::cost_refresh 换定义
            let cost = |v: &str| crate::mana::ManaCost::parse(v).map_err(|e| bad(format!("法术力费用 {v}：{e}")));
            if let Some(v) = p.take("Incorporate") {
                extra.push(crate::card::statics::Mod::Fxp(Box::new(FxpMod::Incorporate(cost(&v)?))));
            }
            if api == "Animate" {
                if let Some(v) = p.take("ManaCost") {
                    extra.push(crate::card::statics::Mod::Fxp(Box::new(FxpMod::SetManaCost(cost(&v)?))));
                }
            }
            if extra.iter().any(|m| matches!(m, crate::card::statics::Mod::Fxp(f) if matches!(**f, FxpMod::Incorporate(_) | FxpMod::SetManaCost(_)))) && p.peek("Duration") != Some("Perpetual") {
                return Err(bad("改法术力费用不是永久改动"));
            }
            let changes = ["Power", "Toughness", "Types", "Keywords", "Colors", "Abilities", "Triggers", "staticAbilities", "RemoveAllAbilities", "RemoveCardTypes", "RemoveCreatureTypes", "RemoveTypes", "RemoveType", "RemoveSubTypes", "RemoveKeywords", "RemoveLandTypes", "RemoveEnchantmentTypes", "AddAllCreatureTypes"];
            if api == "Animate" && !changes.iter().any(|k| p.peek(k).is_some()) {
                // 只加超类别／改名：自己拼
                let duration = match p.take("Duration").as_deref() {
                    None | Some("UntilEndOfTurn") | Some("EOT") => crate::card::duration::Duration::EndOfTurn,
                    Some("Permanent") => crate::card::duration::Duration::Permanent,
                    Some("Perpetual") => crate::card::duration::Duration::Perpetual,
                    Some(d) => return Err(bad(format!("持续时间 {d}"))),
                };
                let who = match (own, p.take("Defined")) {
                    (Some(i), _) => Who::Slot(i),
                    (None, Some(d)) => crate::card::effects::variants::defined_at(&d, None, last)?,
                    (None, None) => Who::Defined(Defined::Itself),
                };
                return Ok(crate::card::effects::misc::tail(crate::card::effects::misc::TailEffect::Animate(Box::new(crate::card::effects::variants::AnimateSpec { who: Some(who), all: None, power: None, toughness: None, mods: extra, duration, more: None }))));
            }
            let mut e = crate::card::effects::variants::compile_fx(api, p, svars, ab, own, last, false)?;
            match &mut e {
                Effect::Tail(t) => match t.as_mut() {
                    crate::card::effects::misc::TailEffect::Animate(a) => a.mods.extend(extra),
                    _ => return Err(bad("Animate 的写法")),
                },
                _ => return Err(bad("Animate 的写法")),
            }
            return Ok(e);
        }
        "RemoveCounter" => {
            let (kind, all_kinds) = match p.take("CounterType").as_deref() {
                Some("Any") => (None, false),
                Some("All") => (None, true),
                Some(k) => (Some(CounterKind::parse(k)), false),
                None => return Err(bad("RemoveCounter 缺 CounterType")),
            };
            // 「任意数量」（`CounterNum$ Any`）：每个对象、每种指示物各由操控者定移去几个
            let any_number = p.peek("CounterNum") == Some("Any");
            let amount = match p.take("CounterNum").as_deref() {
                Some("All") | Some("all") | Some("Any") => None,
                None => Some(Amount::Fixed(1)),
                Some(v) => Some(Amount::parse_at(v, svars, own, last)?),
            };
            let up_to = p.flag("UpTo") || any_number;
            let shared = p.flag("CounterNumShared");
            let choose = match p.take("Choices") {
                Some(v) => {
                    let zone = match p.take("ChoiceZone") {
                        Some(z) => crate::card::effects::misc::parse_zone(&z)?,
                        None => Zone::Battlefield,
                    };
                    let optional = p.flag("ChoiceOptional");
                    let num = p.take("ChoiceNum").map(|v| Amount::parse_at(&v, svars, own, last)).transpose()?;
                    Some((ValidExpr::parse(&v)?, zone, optional, num))
                }
                None => None,
            };
            let who = if choose.is_some() {
                None
            } else {
                Some(match (own, p.take("Defined")) {
                    (Some(i), _) => Who::Slot(i),
                    (None, Some(d)) => crate::card::effects::variants::defined_at(&d, None, last)?,
                    (None, None) => Who::Defined(Defined::Itself),
                })
            };
            FxpEffect::RemoveCounters(Box::new(RemoveSpec { who, choose, kind, all_kinds, amount, up_to, shared }))
        }
        // 「每个结界对它的操控者造成 2 点伤害」
        "DealDamage" if p.flag("RelativeTarget") => {
            let valid = match p.take("DamageSource").as_deref().and_then(|d| d.strip_prefix("Valid ")) {
                Some(v) => ValidExpr::parse(v)?,
                None => return Err(bad("RelativeTarget 的伤害来源")),
            };
            let to_attached = match p.take("Defined").as_deref() {
                Some("CardController") => false,
                Some("Enchanted") => true,
                d => return Err(bad(format!("RelativeTarget 的对象 {d:?}"))),
            };
            FxpEffect::DamageEachRelative { valid, amount: amount_of(p, "NumDmg", 0, svars, own, last)?, to_attached }
        }
        // 「对你和任意一个目标各造成……」
        "DealDamage" if p.peek("ExcessDamage").is_none() => {
            let i = own.ok_or_else(|| bad("DealDamage 没有目标"))?;
            let other = crate::card::effects::variants::defined_at(&p.take("Defined").unwrap_or_default(), None, Some(i))?;
            let source = p.take("DamageSource").map(|d| crate::card::effects::flow::parse_source(&d, own, last)).transpose()?;
            let amount = amount_of(p, "NumDmg", 0, svars, own, last)?;
            FxpEffect::Seq(vec![Effect::DealDamage { amount: amount.clone(), to: Who::Slot(i), source: source.clone() }, Effect::DealDamage { amount, to: other, source }])
        }
        // 「~ 与至多一个目标生物各得 +3/+3」
        "Pump" if p.peek("ThisDefinedAndTgts").is_some() => {
            let i = own.ok_or_else(|| bad("Pump 没有目标"))?;
            let other = crate::card::effects::variants::defined_at(&p.take("ThisDefinedAndTgts").unwrap_or_default(), None, Some(i))?;
            p.take("Defined");
            let keywords = match p.take("KW") {
                None => vec![],
                Some(list) => list.split('&').map(|k| Keyword::parse_granted(k.trim())).collect::<Result<Vec<_>, _>>()?,
            };
            let power = amount_of(p, "NumAtt", 0, svars, own, last)?;
            let toughness = amount_of(p, "NumDef", 0, svars, own, last)?;
            let pump = |who: Who| Effect::Pump { power: power.clone(), toughness: toughness.clone(), keywords: keywords.clone(), who, permanent: false };
            FxpEffect::Seq(vec![pump(other), pump(Who::Slot(i))])
        }
        "DealDamage" => {
            let to = Who::Slot(own.ok_or_else(|| bad("ExcessDamage 没有目标"))?);
            let excess_to = crate::card::effects::variants::defined_at(&p.take("ExcessDamage").unwrap_or_default(), None, own)?;
            p.take("Defined");
            let source = p.take("DamageSource").map(|d| crate::card::effects::flow::parse_source(&d, own, last)).transpose()?;
            let only_if = p.take("ExcessDamageCondition").map(|v| ValidExpr::parse(&v)).transpose()?;
            let remember = p.flag("RememberRedirectedExcess");
            FxpEffect::DamageExcessTo { amount: amount_of(p, "NumDmg", 0, svars, own, last)?, to, excess_to, source, only_if, remember }
        }
        "PutCounter" => {
            p.take("Placer");
            let kind = p.take("CounterType").ok_or_else(|| bad("PutCounter 缺 CounterType"))?;
            let who = match p.take("Defined") {
                Some(d) if !matches!(d.as_str(), "Targeted" | "TargetedCard") || own.is_none() => crate::card::effects::variants::defined_at(&d, own, last)?,
                _ => Who::Slot(own.ok_or_else(|| bad("PutCounter 没有作用对象"))?),
            };
            let each = p.flag("EachExistingCounter");
            if each && kind != "ExistingCounter" {
                return Err(bad("EachExistingCounter 的写法"));
            }
            // 「选它身上已有的一种指示物」：种类结算时才定，绝不能当成一种叫 ExistingCounter 的指示物
            if kind == "ExistingCounter" {
                FxpEffect::MoreOfExisting { who, amount: amount_of(p, "CounterNum", 1, svars, own, last)?, each }
            } else if let Some(v) = p.take("CounterNumPerDefined") {
                FxpEffect::CountersPer { who, kind: CounterKind::parse(&kind), amount: Amount::parse(&v, svars)? }
            } else if let Some(m) = p.take("MaxFromEffect") {
                p.take("UpTo");
                let max_total = Some(m.trim().parse().map_err(|_| bad(format!("MaxFromEffect {m}")))?);
                FxpEffect::CountersUpTo { who, kind: CounterKind::parse(&kind), amount: amount_of(p, "CounterNum", 1, svars, own, last)?, max_total }
            } else {
                p.take("ETB");
                return Ok(Effect::PutCounter { kind: CounterKind::parse(&kind), amount: amount_of(p, "CounterNum", 1, svars, own, last)?, who });
            }
        }
        other => return Err(bad(format!("效果 {other}"))),
    };
    Ok(fxp(e))
}

/// 点名，可以带「.筛选」后缀（`Remembered.White`、`Targeted.cmcLE4`）。
pub(crate) fn defined_filtered(d: &str, own: Option<usize>, last: Option<usize>) -> Result<Who, Unsupported> {
    if let Ok(w) = crate::card::effects::variants::defined_at(d, own, last) {
        return Ok(w);
    }
    let (head, filter) = d.split_once('.').ok_or_else(|| bad(format!("点名 {d}")))?;
    let valid = ValidExpr::parse(&format!("Card.{filter}"))?;
    let base = match crate::card::effects::variants::defined_at(head, own, last)? {
        Who::Defined(x) => x,
        Who::Slot(i) => Defined::Mem(crate::card::effects::flow::MemRef::Slot(i)),
    };
    Ok(Who::Defined(Defined::Filtered(Box::new(base), valid)))
}

fn amount_of(p: &mut Params, key: &str, default: i32, svars: &BTreeMap<String, String>, own: Option<usize>, last: Option<usize>) -> Result<Amount, Unsupported> {
    match p.take(key) {
        Some(v) => Amount::parse_at(&v, svars, own, last),
        None => Ok(Amount::Fixed(default)),
    }
}

/// 复制永久物的几种写法：按牌名复制、「除了它有『回合结束时牺牲它』」、目标牌手操控的每一个。
fn compile_copy(p: &mut Params, svars: &BTreeMap<String, String>, own: Option<usize>, last: Option<usize>) -> Result<Effect, Unsupported> {
    // 「一张随机的、法术力值为 X 的生物牌」：从游戏外的全卡池里抽（点名只是 Forge 给 AI 的参照，抽牌时不看）
    if let Some(v) = p.take("ValidSupportedCopy") {
        if !p.flag("RandomCopied") {
            return Err(bad("ValidSupportedCopy 但不随机"));
        }
        p.take("Defined");
        p.take("AttachAfter");
        let valid = ValidExpr::parse(&v)?;
        let amount = amount_of(p, "RandomNum", 1, svars, own, last)?;
        let controller = opt_defined(p, "Controller", own, last)?;
        let attach_to = opt_defined(p, "AttachedTo", own, last)?;
        return Ok(fxp(FxpEffect::CopyRandom { valid, amount, controller, attach_to }));
    }
    if let Some(name) = p.take("DefinedName") {
        p.take("AttachAfter");
        match p.take("TokenOwner").as_deref() {
            None | Some("You") => {}
            Some(o) => return Err(bad(format!("复制品归属 {o}"))),
        }
        let controller = opt_defined(p, "Controller", own, last)?;
        let attach_to = opt_defined(p, "AttachedTo", own, last)?;
        let amount = amount_of(p, "NumCopies", 1, svars, own, last)?;
        let script = if name.trim() == "ChosenName" { String::new() } else { card_token(name.trim()) };
        return Ok(fxp(FxpEffect::CopyNamed { script, amount, controller, tapped: p.flag("TokenTapped"), attach_to, remember: p.flag("RememberTokens") }));
    }
    let eot = p.take("AtEOTTrig");
    // 目标是牌手、点名的是那位牌手的永久物：点名里的 Targeted 指这个目标位
    let players_slot = own.is_some() && p.peek("Defined").is_some();
    let mut e = if players_slot { crate::effects::objects::compile("CopyPermanent", p, svars, None, own)? } else { crate::effects::objects::compile("CopyPermanent", p, svars, own, last)? };
    if let Some(a) = eot {
        let what = match a.as_str() {
            "Sacrifice" | "You_Sacrifice" => "DB$ Sacrifice | Defined$ Self",
            "Exile" | "You_Exile" => "DB$ ChangeZone | Defined$ Self | Origin$ Battlefield | Destination$ Exile",
            o => return Err(bad(format!("AtEOTTrig {o}"))),
        };
        // 「在下一个结束步骤开始时，牺牲／放逐这个永久物」：复制品自己带着这条触发
        let mut sv = svars.clone();
        sv.insert("FxpEotTrig".into(), what.into());
        let t = crate::card::TriggerDef::compile("Mode$ Phase | Phase$ End of Turn | TriggerZones$ Battlefield | Execute$ FxpEotTrig", &sv)?;
        match &mut e {
            crate::effects::objects::ObjEffect::CopyPermanent { mods, .. } => mods.add_triggers.push(t),
            _ => return Err(bad("AtEOTTrig 的写法")),
        }
    }
    Ok(Effect::Obj(Box::new(e)))
}

// ---------------- 产生衍生物的替代 ----------------

/// `ReplaceToken | Type$ AddToken`（另外再产生）与 `Type$ ReplaceToken`（改为产生这几种，脚本写死的）归这里。
pub fn claims_replace_token(p: &Params) -> bool {
    match p.peek("Type") {
        Some("AddToken") => p.peek("ValidCard").is_none(),
        Some("ReplaceToken") => p.peek("TokenScript").is_some_and(|s| s != "Chosen") && p.peek("ValidChoices").is_none(),
        _ => false,
    }
}

/// 衍生物归受影响的那位牌手（替代上下文里的 TriggeredPlayer）。
fn token_for_affected(script: &str, amount: Amount) -> Node {
    let spec = crate::card::effects::variants::TokenSpec {
        script: script.to_string(),
        extra: vec![],
        amount,
        owner: Who::Defined(Defined::TriggeredPlayer),
        tapped: false,
        power: None,
        toughness: None,
        attacking: None,
        attach_to: None,
        pump_keywords: vec![],
        more: None,
    };
    Node { effect: crate::card::effects::misc::tail(crate::card::effects::misc::TailEffect::Token(Box::new(spec))), condition: None, optional: false }
}

pub fn replace_token(p: &mut Params) -> Result<crate::card::ReplAction, Unsupported> {
    let scripts: Vec<String> = p.take("TokenScript").unwrap_or_default().split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    if scripts.is_empty() {
        return Err(bad("ReplaceToken 缺 TokenScript"));
    }
    Ok(match p.take("Type").as_deref() {
        // 照常产生，另外再产生 n 个
        Some("AddToken") => {
            let n = p.take("Amount").map(|v| v.trim().parse::<i32>().map_err(|_| bad(format!("ReplaceToken 的 Amount {v}")))).transpose()?.unwrap_or(1);
            crate::card::ReplAction::Updated(Ability { slots: vec![], nodes: scripts.iter().map(|s| token_for_affected(s, Amount::Fixed(n))).collect(), modes: None })
        }
        // 改为产生这几种，各与原来一样多
        _ => crate::card::ReplAction::Instead(Ability { slots: vec![], nodes: scripts.iter().map(|s| token_for_affected(s, Amount::TriggeredAmount)).collect(), modes: None }),
    })
}

// ---------------- 起动式异能行 ----------------

/// `Cost$ 3 T | AlternateCost$ R T`：两种费用任选一种起动，等于两条效果相同的起动式异能。
pub fn split_alt_cost(line: &str) -> Result<Vec<String>, Unsupported> {
    let mut p = Params::parse(line)?;
    // 「也可以在坟场起动」（AdditionalActivationZone$）：拆成两条，一条在原来的区、一条在那个区
    if let Some(z) = p.take("AdditionalActivationZone") {
        if p.peek("ActivationZone").is_some() {
            return Err(bad("同时写了 ActivationZone 与 AdditionalActivationZone"));
        }
        let base = p.to_line();
        p.map_insert("ActivationZone", &z);
        let mut out = split_alt_cost(&base)?;
        out.extend(split_alt_cost(&p.to_line())?);
        return Ok(out);
    }
    let Some(alt) = p.take("AlternateCost") else { return Ok(vec![line.to_string()]) };
    let base = p.to_line();
    p.map_insert("Cost", &alt);
    Ok(vec![base, p.to_line()])
}

/// 起动式异能行上这一块的参数；有的改写成起动限制的参数（交给 card::tailact），其余记进 [`ActExtra`]。
pub fn take_act(p: &mut Params, svars: &BTreeMap<String, String>) -> Result<Option<ActExtra>, Unsupported> {
    let mut x = ActExtra::default();
    if let Some(v) = p.take("ReduceCost") {
        // `ReduceCost$ 1 U | ReduceAmount$ X`：少付这些法术力 X 次
        match p.take("ReduceAmount") {
            Some(n) => x.reduce_mana = Some((crate::mana::ManaCost::parse(&v).map_err(|e| bad(format!("ReduceCost {v}：{e}")))?, Amount::parse(&n, svars)?)),
            None => x.reduce = Some(Amount::parse(&v, svars)?),
        }
    }
    let add = |p: &mut Params, k: &str, v: &str| -> Result<(), Unsupported> {
        if p.peek(k).is_some_and(|old| old != v) {
            return Err(bad(format!("起动限制冲突 {k}")));
        }
        p.map_insert(k, v);
        Ok(())
    };
    // 夸耀（702.142）：本回合这个生物进攻过才能起动，每回合一次
    if p.flag("Boast") | p.flag("IsBoast") {
        if p.peek("IsPresent").is_some() {
            return Err(bad("夸耀又带 IsPresent"));
        }
        add(p, "IsPresent", "Card.Self+attackedThisTurn")?;
        add(p, "ActivationLimit", "1")?;
        // 记号：夸耀（「每回合能夸耀两次」要认得出来，crate::statics）
        add(p, "IsBoast", "True")?;
    }
    // 预报（702.57）：只能在你的维持步骤、从手上起动，每回合一次
    if p.flag("Forecast") {
        add(p, "ActivationZone", "Hand")?;
        add(p, "ActivationPhases", "Upkeep")?;
        add(p, "PlayerTurn", "True")?;
        add(p, "ActivationLimit", "1")?;
    }
    Ok((x != ActExtra::default()).then_some(x))
}

/// 接到起动式异能末尾。
pub fn attach_act(mut ab: Ability, x: Option<ActExtra>) -> Ability {
    if let Some(x) = x {
        ab.nodes.push(node(FxpEffect::Act(Box::new(x))));
    }
    ab
}

/// 异能上的起动附加项。
pub fn act_of(ab: &Ability) -> Option<&ActExtra> {
    ab.nodes.iter().find_map(|n| match &n.effect {
        Effect::Fxp(f) => match f.as_ref() {
            FxpEffect::Act(x) => Some(x.as_ref()),
            _ => None,
        },
        _ => None,
    })
}

#[allow(dead_code)]
fn _unused(_: CounterKind) {}
