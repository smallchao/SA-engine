//! 局面：一整局的全部状态。克隆一份就是一个独立的平行世界，AI 推演、非法动作回退都靠它。

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::card::{Ability, CardDef, CounterKind, Mod};
use crate::decision::Decision;
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::statics::layers::Characteristics;
use crate::mana::ManaPool;
use crate::rng::Rng;

/// 战场上永久物的技术上限（全桌合计）。规则本身没有上限；这是防止翻倍类衍生物（硬盔虫大军、
/// 双倍季）把局面撑到卡死的保险：满了以后衍生物不再产生，触发与同一效果的其余部分照常。
/// 实体牌数量本来有限，不拦。
pub const PERMANENT_CAP: usize = 2000;

/// 复制出来的局面（AI 推演、试算、出牌提示的探针）里的永久物上限。真局面从不复制后接着打，副本只用来估值：
/// 一手造上千个衍生物的牌（Doppelgang X 很大、复制一排地）在推演里每试一次都要真造满上限，
/// 推演一个决定会反复试几十次，单次结算又插不进截止时间：AI 一想就是几分钟（10-16 史迹对打 Nyxbloom 组合技）
pub const SIM_PERMANENT_CAP: usize = 250;

/// 这一局的永久物上限：真局面 [`PERMANENT_CAP`]；`clone()` 出来的副本自动降到 [`SIM_PERMANENT_CAP`]（见那里）
#[derive(Debug)]
pub struct PermanentCap(pub usize);

impl Clone for PermanentCap {
    fn clone(&self) -> Self {
        PermanentCap(self.0.min(SIM_PERMANENT_CAP))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Zone {
    Library,
    Hand,
    Battlefield,
    Graveyard,
    Stack,
    Exile,
    /// 命令区：临时效果对象（Effect 产生的「效果牌」）待在这里，不在任何牌手的区列表里。
    Command,
    /// 已经换区（或衍生物已消失），这个编号只剩「最后已知信息」（608.2h）。
    Gone,
    /// 游戏外：牌手带着的备牌（构筑的备牌、轮抓没用上的牌）。愿望类效果从这里拿牌（400.11）。
    /// 只有拥有者自己知道里面有什么。
    Sideboard,
    /// 相位离开（702.26）：规则上还在战场，只是当作不存在。单独一个区，凡是认「在战场」「在命令区」的地方都看不到它；
    /// 不在任何区列表里，由 `tail.phased` 记着（连同离开时的操控者），相位回来还是同一个对象。
    PhasedOut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Step {
    Untap,
    Upkeep,
    Draw,
    Main1,
    BeginCombat,
    DeclareAttackers,
    DeclareBlockers,
    FirstStrikeDamage,
    CombatDamage,
    EndCombat,
    Main2,
    End,
    Cleanup,
}

impl Step {
    const ORDER: [Step; 13] = [
        Step::Untap,
        Step::Upkeep,
        Step::Draw,
        Step::Main1,
        Step::BeginCombat,
        Step::DeclareAttackers,
        Step::DeclareBlockers,
        Step::FirstStrikeDamage,
        Step::CombatDamage,
        Step::EndCombat,
        Step::Main2,
        Step::End,
        Step::Cleanup,
    ];

    pub fn next(self) -> Option<Step> {
        let i = Step::ORDER.iter().position(|s| *s == self)?;
        Step::ORDER.get(i + 1).copied()
    }

    pub fn is_main(self) -> bool {
        matches!(self, Step::Main1 | Step::Main2)
    }

    pub fn parse(s: &str) -> Option<Step> {
        serde_json::from_value(serde_json::Value::String(s.to_string())).ok()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Target {
    Player(PlayerId),
    Object(ObjectId),
}

#[derive(Clone, Debug)]
pub struct Obj {
    pub id: ObjectId,
    /// 此刻朝上的那一面（或分割牌施放的那一半、面朝下时的 2/2）的定义
    pub def: Arc<CardDef>,
    /// 实体牌本身（多面牌是正面、分割牌是合并特征）。换区时回到它（711.8、709.4）
    pub card: Arc<CardDef>,
    pub owner: PlayerId,
    pub controller: PlayerId,
    pub zone: Zone,
    pub tapped: bool,
    pub damage: i32,
    /// 受过带死触来源的伤害，下一次状态动作检查时消灭（704.5h）
    pub deathtouched: bool,
    /// 从第几回合起连续受现操控者操控（302.6 召唤失调）。场景里预摆的牌是 0。
    pub controlled_since: u32,
    /// 换区后的新编号。
    pub moved_to: Option<ObjectId>,
    /// 换区前的旧编号（这个对象由它换区而来，crate::lki）
    pub moved_from: Option<ObjectId>,
    pub counters: BTreeMap<CounterKind, i32>,
    /// 结附／装备在谁身上
    pub attached_to: Option<ObjectId>,
    pub token: bool,
    /// 衍生物牌（`MakeCard | TokenCard$ True`，测试牌）：是牌、能在任何区待着，但「衍生物」的条件也认它（照 Forge 的 isTokenCard）
    pub token_card: bool,
    /// 进入当前区的时间戳（613.7）
    pub timestamp: u64,
    pub kicked: bool,
    /// 施放时的 X
    pub x: u32,
    /// 本回合各起动式异能用过几次（按异能序号）
    pub activations: BTreeMap<usize, u32>,
    /// 从坟场以返照施放：离开堆叠时放逐
    pub flashback: bool,
    /// 本回合的重生护盾数（701.15）
    pub regen_shields: u32,
    /// 关键字、费用这一块记的状态
    pub ext: crate::keywords::ObjExt,
    /// 牌的形态状态（面朝下、在冒险中、职业等级……），见 faces 模块
    pub form: crate::faces::Form,
}

#[derive(Clone, Debug)]
pub struct Player {
    pub id: PlayerId,
    pub life: i32,
    /// 牌库，末尾是顶。
    pub library: Vec<ObjectId>,
    pub hand: Vec<ObjectId>,
    /// 坟场，末尾是顶。
    pub graveyard: Vec<ObjectId>,
    pub exile: Vec<ObjectId>,
    /// 游戏外的备牌（Zone::Sideboard）
    pub sideboard: Vec<ObjectId>,
    pub pool: ManaPool,
    pub lands_played: u32,
    pub lost: bool,
    pub drew_from_empty: bool,
    /// 牌手身上的指示物（毒性、能量……）
    pub counters: BTreeMap<CounterKind, i32>,
}

/// 触发（或替代）时的上下文：`TriggeredCard`、`TriggerCount$DamageAmount` 这类取值的来处。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TriggerCtx {
    /// 触发它的那张牌（离场类用离场前的最后已知信息）
    pub card: Option<ObjectId>,
    /// 换区后的新对象
    pub new_card: Option<ObjectId>,
    pub player: Option<PlayerId>,
    pub amount: i32,
    /// 替代效果里被替代的那张牌
    pub replaced: Option<ObjectId>,
    /// 堆叠上这一项的编号（放上堆叠时给）
    pub serial: u64,
    /// 触发它的那个咒语或异能在堆叠上的编号（成为目标之类）
    pub stack_ref: u64,
    /// 触发它的进攻生物、阻挡生物、成为目标或受伤的那个
    pub attacker: Option<ObjectId>,
    pub blocker: Option<ObjectId>,
    pub target: Option<Target>,
    /// 延迟／立即触发创建时记下的对象（DelayTriggerRemembered）
    pub remembered: Vec<Target>,
    /// 起动时作费用解下的装备（「解下某装备：……」，结算时 OriginalHost 指它）
    pub cost_host: Option<ObjectId>,
    /// 放指示物触发的那一批：每种各放了几个（`TriggeredCounterMap$`）
    pub counters: Vec<(CounterKind, i32)>,
    /// 起因与一批里的其余信息（triggers::cause）：谁的咒语或异能造成的、是不是随机的、一批里的全部对象
    pub more: Option<Box<CtxMore>>,
}

/// 触发上下文的补充：发事件那一刻才知道、各种触发与点名共用的信息。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CtxMore {
    /// 算起动费用时：正在起动的这一条（「本回合起动过的……」把它也算进去，见 count::history）
    pub(crate) activating: Option<crate::count::history::ActLog>,
    /// 造成这件事的咒语或异能（事件发生时正在结算、同步执行，或正被放上堆叠的那一项）
    pub cause: Option<Cause>,
    /// 这件事是随机做的（随机弃牌、随机选目标、随机选模式）
    pub random: bool,
    /// 同一批里的全部受影响者（一批伤害的全部受伤者……）；空＝只有 `target` 那一个
    pub targets: Vec<Target>,
    /// 事件发生前的战场快照（输掉游戏那一刻他操控的永久物……）
    pub lki: Vec<ObjectId>,
    /// 起动式异能放上堆叠时：来源的第几条起动式异能（「这条异能本回合起动过几次」按它数）
    pub ability_index: Option<usize>,
    /// 起动时宣告过值的：宣告了什么、各是多少。同一个永久物又起动一次会改写来源名下的宣告值，
    /// 结算这一项时先把这几项写回去（只写宣告的那几项），各次起动用各自宣告的数
    pub announced: Option<Box<(Vec<crate::card::cost::announce::AnnounceKind>, Vec<u32>, crate::decision::Choices)>>,
    /// 一批骰子的各颗结果（「一个或多个骰子」的触发：总和在 amount，最大值从这里取）
    pub dice: Vec<i32>,
    /// 付累积维持这一下付的各色法术力点数（触发时抄下，之后别的付费不会盖掉它）
    pub paid_mana: Option<[u32; 6]>,
    /// 算费用时（施放中）正在选的目标：「它有几个目标」「它的目标的总法术力值」读它
    pub casting_targets: Option<Vec<Target>>,
    /// 算费用改变时那条改变的宿主：「宿主选定的颜色里它有几种」读它
    pub change_host: Option<ObjectId>,
    /// 触发式异能：来源的第几条触发（「这条异能本回合结算过几次」按它数，ResolvedLimit$；界面按它找牌文的那一行）
    pub trigger_index: Option<usize>,
    /// 这一项是触发式异能（界面标「触发」）
    pub triggered: bool,
    /// 延迟触发（DelayedTrigger 造出来的，没有 `trigger_index`；界面按脚本里那条延迟触发的描述找牌文）
    pub delayed: bool,
    /// 延迟触发的插入式「如果」（603.4）：没有 `trigger_index` 可找，触发时抄下，开始结算时判一次（crate::resolve）
    pub delayed_condition: Option<crate::card::ability::Condition>,
    /// 延迟触发：造出它那一刻的时间戳（701.28f「造出后转化过就不再转化」从这时算起，不从放上堆叠算）
    pub delayed_since: Option<u64>,
    /// 施放时分好的分配（601.2d）：(目标位, 按这个目标位上目标的顺序各分几点)；结算时照这份分，复制品跟着抄
    pub divisions: Vec<(usize, Vec<i32>)>,
    /// 「每当施放咒语」的触发：触发它的那个咒语付的 X。这类触发里的 `Count$xPaid` 指那个咒语的 X，不是来源自己的。
    /// 反身触发（603.12）同理：指触发它的那一项的 X（「你可以付 {X}。当你如此作时……」）
    pub cast_x: Option<u32>,
    /// 施放／起动／放上堆叠时选定的模式（模式序号，同一项可重复）。公开信息：界面与战报据此写出选了哪几项；复制品跟着抄
    pub modes: Vec<usize>,
    /// 关键字带出来的触发（勇武、盛勇、武士道、回响……）：出自哪个关键字。牌面上没有这一行，界面按它写关键字名
    pub keyword: Option<crate::card::Keyword>,
    /// 君主的固有触发（724.2）：牌面上没有这一行，界面按效果写「君主，……」
    pub monarch: bool,
}

/// 造成一件事的咒语或异能。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cause {
    pub controller: PlayerId,
    /// 咒语那张牌，或异能的来源
    pub source: ObjectId,
    /// 它在堆叠上的编号（同步执行的替代、进场附带没有，是 0）
    pub serial: u64,
    pub spell: bool,
}

impl TriggerCtx {
    pub fn cause(&self) -> Option<Cause> {
        self.more.as_ref().and_then(|m| m.cause)
    }

    pub fn random(&self) -> bool {
        self.more.as_ref().is_some_and(|m| m.random)
    }

    /// 算费用用的上下文：施放中选的目标，和费用改变的宿主（没有就是 None）。
    pub(crate) fn for_cost(targets: &[Vec<Target>], host: Option<ObjectId>) -> TriggerCtx {
        let more = CtxMore { casting_targets: Some(targets.iter().flatten().copied().collect()), change_host: host, ..Default::default() };
        TriggerCtx { more: Some(Box::new(more)), ..TriggerCtx::default() }
    }

    /// 施放中正在选的目标（只在算费用时有）。
    pub(crate) fn casting_targets(&self) -> Option<&[Target]> {
        self.more.as_ref().and_then(|m| m.casting_targets.as_deref())
    }

    pub fn more_mut(&mut self) -> &mut CtxMore {
        self.more.get_or_insert_with(Default::default)
    }

    /// 一批里的全部受影响者；没记就是 `target` 那一个。
    pub fn all_targets(&self) -> Vec<Target> {
        match self.more.as_ref().filter(|m| !m.targets.is_empty()) {
            Some(m) => m.targets.clone(),
            None => self.target.into_iter().collect(),
        }
    }
}

/// 堆叠上的一项：咒语，或起动／触发式异能。
#[derive(Clone, Debug)]
pub struct StackItem {
    /// 咒语的那张牌（在堆叠区）；异能没有
    pub card: Option<ObjectId>,
    /// 异能的来源；咒语就是那张牌自己
    pub source: ObjectId,
    pub controller: PlayerId,
    /// 选定模式之后的异能；永久物咒语（非灵气）为空
    pub ability: Option<Arc<Ability>>,
    /// 每个目标位选的目标
    pub targets: Vec<Vec<Target>>,
    pub x: u32,
    pub kicked: bool,
    pub ctx: TriggerCtx,
    /// 「你可以」的触发：结算时先问
    pub optional: bool,
}

impl StackItem {
    pub fn is_spell(&self) -> bool {
        self.card.is_some()
    }
}

/// 结算出来的持续效果（611）：受影响的对象在结算时就定下（611.2c），数值也已算好。
#[derive(Clone, Debug)]
pub struct ContinuousEffect {
    /// 结算出它的那个咒语或异能的来源（效果对象算宿主）；不是结算出来的为空。只给界面标「谁给的」，规则不读
    pub source: Option<ObjectId>,
    pub timestamp: u64,
    pub affected: Vec<ObjectId>,
    pub mods: Vec<Mod>,
    pub until_end_of_turn: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Combat {
    /// (进攻生物, 被攻击的牌手或鹏洛客／战役)
    pub attackers: Vec<(ObjectId, Target)>,
    /// (阻挡生物, 被阻挡的进攻生物)
    pub blocks: Vec<(ObjectId, ObjectId)>,
    /// 被阻挡过的进攻生物（阻挡者后来离场也还是「被阻挡」，509.1h）
    pub blocked: Vec<ObjectId>,
    /// 还没宣告阻挡的防御牌手（依 APNAP 顺序）。
    pub defenders_to_ask: Vec<PlayerId>,
    /// 在先攻伤害步骤造成过伤害的生物（510.4）
    pub dealt_first_strike: Vec<ObjectId>,
    /// 宣告进攻那一刻被要求攻击的进攻者（「本次战斗它必须攻击」按宣告时算）
    pub had_to_attack: Vec<ObjectId>,
    /// 各防御牌手同时宣告的阻挡（crate::simul）：问到他时直接用，不再问
    pub prefilled_blocks: std::collections::BTreeMap<PlayerId, Vec<(ObjectId, ObjectId)>>,
    /// 这场战斗的阻挡已经同时问过一遍了
    pub blocks_asked: bool,
}

/// 等着放上堆叠的触发（603.3）。
#[derive(Clone, Debug)]
pub struct PendingTrigger {
    pub source: ObjectId,
    pub controller: PlayerId,
    pub ability: Arc<Ability>,
    pub optional: bool,
    pub ctx: TriggerCtx,
}

/// 结算到一半、等人回答的状态。
#[derive(Clone, Debug)]
pub struct Resolving {
    pub item: StackItem,
    /// 下一个要执行的节点
    pub next: usize,
    /// 「你可以」已经答过
    pub optional_answered: bool,
    /// 开始结算时仍合法的目标（逐目标位）。读目标的数值（「它的力量」）按这份最后已知信息，
    /// 前面的步骤把目标移走了也照样读得到（608.2h）；施加效果仍只作用于当下合法的（608.2b）。
    /// `None`：不是从堆叠正常结算来的，读法退回当下合法的。
    pub lki_targets: Option<Vec<Vec<Target>>>,
    /// 触发的插入式「如果」在开始结算时的结果（603.4）：只查这一次，后面各步沿用，
    /// 不因这次结算自己的前几步（付费移掉了最后一个指示物）改口。
    pub intervening: Option<(crate::card::ability::Condition, bool)>,
    /// 付费闸门放行时成立的条件，和它管到第几个节点（不含）：「若其上有四个或更多指示物，你可以移去它们，若如此作便转化」
    /// 条件问在付费之前，付掉了指示物之后的那几步不再重查。
    pub gate_held: Option<(crate::card::ability::Condition, usize)>,
}

/// 正在放上堆叠、等人选目标的触发。
#[derive(Clone, Debug)]
pub struct Placing {
    pub trigger: PendingTrigger,
    pub targets: Vec<Vec<Target>>,
}

#[derive(Clone, Debug)]
pub struct Game {
    /// 谁知道哪张牌（knowledge 模块）
    pub(crate) knowledge: crate::knowledge::Knowledge,
    /// 全卡池牌名索引（说出牌名时校验回答）
    pub name_index: Option<std::sync::Arc<crate::interact::NameIndex>>,
    /// 对局中按牌名拿牌的定义（随机造牌、按说出的牌名复制；db::CardLibrary）
    pub card_library: Option<std::sync::Arc<crate::db::CardLibrary>>,
    /// 起手调度进行中
    pub mulligan: Option<crate::interact::MulliganState>,
    /// 同时询问进行中（crate::simul）：每人一个问题，收齐才生效
    pub batch: Option<crate::simul::Batch>,
    /// 结算中「每位牌手各自选」收到的回答（crate::simul::gather_answers）
    pub(crate) simul_answers: std::collections::BTreeMap<PlayerId, crate::decision::Action>,
    /// 最后已知信息与「同一次动作」（crate::lki）
    pub(crate) lki: crate::lki::Lki,
    /// 正在一批造的衍生物（Game::begin_token_batch）：已摆上战场、还没发进场事件
    pub(crate) token_batch: Option<Vec<ObjectId>>,
    /// 这一批触发里这位牌手的顺序已经排过（order::triggers）
    pub(crate) trigger_order_done: Option<PlayerId>,
    /// 看顶挑牌挑剩下、等牌手排好顺序放到牌库底的牌
    pub(crate) dig_rest: Vec<ObjectId>,
    /// 正在问的「看牌库顶 N 张、从中挑」这一问里看的全部牌（挑不了的也在内，照牌库顶起的顺序）；答完就清
    pub(crate) dig_looked: Vec<ObjectId>,
    /// 最近一次挖掘挑中的牌（换区后的新对象）：给「记住换过区的」只记挑中的用（RememberWhat::DigChosen）
    pub(crate) dig_chosen: Vec<ObjectId>,
    /// 几位牌手轮流看顶（effects::extra::tail_dig）：来源＋还没轮完的牌手，第一位是正在做的
    pub(crate) dig_players: Option<(ObjectId, Vec<PlayerId>)>,
    /// 清除步骤里有人拿过优先权：结束后再来一次清除步骤（order::cleanup，514.3a）
    pub(crate) cleanup_again: bool,
    /// 每位牌手最近一个回合是第几回合开始的（302.6 召唤失调按「自他最近一个回合开始时起」算）；没轮到过是 0
    pub(crate) turn_began: Vec<u32>,
    /// 循环：强制循环判和、循环捷径（crate::loops）
    pub(crate) loops: crate::loops::LoopWatch,
    /// 所有对象按编号存放；换区不删旧对象，旧对象就是最后已知信息。
    /// 写时复制（obj_mut 才复制那一个）：每次提交前的备份、AI 推演的副本都只复制指针
    pub objects: Vec<Arc<Obj>>,
    /// 各对象的特征值（层系统算好的；离场对象保留离场前那一份）
    pub(crate) chars: Vec<Arc<Characteristics>>,
    pub players: Vec<Player>,
    pub battlefield: Vec<ObjectId>,
    /// 堆叠，末尾是顶。
    pub stack: Vec<StackItem>,
    pub turn: u32,
    pub active: PlayerId,
    pub first_player: PlayerId,
    pub step: Step,
    pub priority: Option<PlayerId>,
    /// 连续让过的人数；有人做了事就清零。
    pub passes: u32,
    /// 局面已经推进到头、正等着有优先权的人行动（`run` 正常停下时置上）。提交之外改局面的入口
    /// （开发者工具、预摆牌、洗牌库、认输、和局）会放下它：放下时哪怕只是让过也要整套推进一遍。
    pub(crate) settled: bool,
    /// 优先权以外的待决问题
    pub awaiting: Option<Decision>,
    pub combat: Option<Combat>,
    pub effects: Vec<ContinuousEffect>,
    pub timestamp: u64,
    pub rng: Rng,
    /// 永久物上限（真局面 2000、副本 250，见 [`PermanentCap`]）
    pub permanent_cap: PermanentCap,
    pub pending_triggers: Vec<PendingTrigger>,
    pub placing: Option<Placing>,
    pub resolving: Option<Resolving>,
    /// 正在付的这笔费用里，施放者亲手定的「从哪只移哪种指示物」（Choices::counter_takes）：只在付费那一下有
    pub(crate) counter_takes: Vec<crate::decision::CounterTake>,
    /// 对局结束时的赢家（全员同时输＝平局，赢家为空）。
    pub game_over: Option<Vec<PlayerId>>,
    pub(crate) events: Vec<Event>,
    /// 正在执行的替代效果（防止同一替代对同一事件用两次，616.5）
    pub(crate) replacing: Vec<(ObjectId, usize)>,
    /// 结算中的节点做到第几位牌手（多位牌手各自要选时）
    pub(crate) progress: usize,
    /// 结算中的「你可以」节点已经答了是
    pub(crate) node_confirmed: bool,
    /// 关键字、费用这一块的局面状态
    pub(crate) kw: crate::keywords::KwState,
    /// 复制、控制权等对象级效果的状态（见 crate::effects::objects）
    pub(crate) fx: crate::effects::objects::ObjFx,
    /// 昼夜（726）与判定昼夜要数的咒语
    pub day_night: crate::faces::DayNight,
    /// 记忆（记住／烙印／选过的）、命令区的效果对象、延迟触发
    pub mem: crate::memory::MemState,
    /// 效果长尾这一块的状态（见 crate::effects::extra）
    pub(crate) tail: crate::effects::extra::TailState,
    /// 牌手、指挥官、多人这一块（命令区的牌、指挥官税与伤害、主动权、地城……），见 crate::seat
    pub seat: crate::seat::SeatState,
    /// 故事关卡的胜负目标（crate::objectives）；不是故事局是 None
    pub objectives: Option<crate::objectives::Objectives>,
    /// 开发者开关（crate::dev）
    pub dev: crate::dev::DevState,
    /// 对局史（本回合进场、施放方式、伤害、放逐来源……），见 crate::track
    pub track: crate::track::Track,
    /// 静态能力、费用改变这一块（许可的次数……），见 crate::statics
    pub(crate) stx: crate::statics::StxState,
    /// 触发、替代这一块（只触发一次、本回合统计……），见 crate::triggers::params
    pub(crate) trx: crate::triggers::params::TrxState,
    /// 常规效果参数这一块的状态（见 crate::effects::params）
    pub(crate) fxp: crate::effects::params::FxpState,
    /// 筛选与点名这一块续补的对局史（搭乘驭乘、基础攻防、为法术力横置的地……），见 crate::filter::players_defined
    pub(crate) flt: crate::filter::players_defined::FltState,
    /// 选择与流程一族第三轮补的状态（跳过的回合……），见 crate::effects
    pub(crate) flow3: crate::effects::Flow3State,
    /// 计数第三批长尾要回头看的对局史，见 crate::count::history
    pub(crate) cnt: crate::count::history::CntState,
    /// 事件进行到一半要问人：回放起点与已答的回答，见 crate::suspend
    pub(crate) mid: crate::suspend::MidState,
}

pub const STARTING_LIFE: i32 = 20;
pub const MAX_HAND_SIZE: usize = 7;

/// 召唤失调（302.6）：所有判定都走这里，别在别处拿 `controlled_since` 跟回合数比。
impl Game {
    /// 记下这位牌手的回合开始了（第几回合）。
    pub(crate) fn note_turn_began(&mut self, p: PlayerId) {
        let i = p.index();
        if self.turn_began.len() <= i {
            self.turn_began.resize(i + 1, 0);
        }
        self.turn_began[i] = self.turn;
    }

    /// 这位牌手最近一个回合是第几回合开始的；还没轮到过是 0。
    pub fn last_turn_began(&self, p: PlayerId) -> u32 {
        self.turn_began.get(p.index()).copied().unwrap_or(0)
    }

    /// 302.6：它的操控者自他最近一个回合开始时起就一直操控着它。
    /// 在对手的回合里，你上个回合才下的生物仍然「不是」从你最近一个回合开始时就在你操控下：它照样召唤失调，
    /// 要等到你下一个回合开始。场景预摆、开局放进战场的（`controlled_since == 0`）一开始就算。
    pub fn controlled_since_turn_began(&self, id: ObjectId) -> bool {
        let o = self.obj(id);
        o.controlled_since == 0 || o.controlled_since < self.last_turn_began(o.controller)
    }

    /// 生物有召唤失调，不看敏捷：只要不是从操控者最近一个回合开始时起就一直受他操控（302.6，Forge 的 firstTurnControlled）。
    pub fn first_turn_controlled(&self, id: ObjectId) -> bool {
        !self.controlled_since_turn_began(id)
    }

    /// 这个生物现在不能付 {T}／{Q} 费用（302.6）：召唤失调、没有敏捷、也没有「如同具有敏捷般起动异能」。
    /// 不是生物的永久物（包括获得了别的牌异能的非生物）不受召唤失调限制。
    pub fn summoning_sick_for_abilities(&self, id: ObjectId) -> bool {
        self.is_creature(id) && self.first_turn_controlled(id) && !self.has_keyword(id, &crate::card::Keyword::Haste) && !self.stx_abilities_as_if_haste(id)
    }
}

impl Game {
    pub fn new(num_players: usize, seed: u64) -> Game {
        let players = (0..num_players)
            .map(|i| Player {
                id: PlayerId(i as u8),
                life: STARTING_LIFE,
                library: vec![],
                hand: vec![],
                graveyard: vec![],
                exile: vec![],
                sideboard: vec![],
                pool: ManaPool::default(),
                lands_played: 0,
                lost: false,
                drew_from_empty: false,
                counters: BTreeMap::new(),
            })
            .collect();
        Game {
            objects: vec![],
            chars: vec![],
            players,
            battlefield: vec![],
            stack: vec![],
            turn: 0,
            active: PlayerId(0),
            first_player: PlayerId(0),
            step: Step::Untap,
            priority: None,
            passes: 0,
            settled: false,
            awaiting: None,
            combat: None,
            effects: vec![],
            timestamp: 0,
            rng: Rng::new(seed),
            permanent_cap: PermanentCap(PERMANENT_CAP),
            pending_triggers: vec![],
            placing: None,
            resolving: None,
            counter_takes: vec![],
            game_over: None,
            events: vec![],
            replacing: vec![],
            progress: 0,
            node_confirmed: false,
            name_index: None,
            card_library: None,
            knowledge: Default::default(),
            mulligan: None,
            batch: None,
            simul_answers: Default::default(),
            lki: Default::default(),
            token_batch: None,
            trigger_order_done: None,
            dig_rest: vec![],
            dig_looked: vec![],
            dig_chosen: vec![],
            dig_players: None,
            cleanup_again: false,
            turn_began: Vec::new(),
            loops: Default::default(),
            kw: Default::default(),
            fx: Default::default(),
            day_night: Default::default(),
            mem: crate::memory::MemState::default(),
            tail: Default::default(),
            seat: Default::default(),
            objectives: None,
            dev: Default::default(),
            trx: Default::default(),
            track: Default::default(),
            stx: Default::default(),
            fxp: Default::default(),
            flt: Default::default(),
            flow3: Default::default(),
            cnt: Default::default(),
            mid: Default::default(),
        }
    }

    pub fn obj(&self, id: ObjectId) -> &Obj {
        &self.objects[id.index()]
    }

    pub(crate) fn obj_mut(&mut self, id: ObjectId) -> &mut Obj {
        Arc::make_mut(&mut self.objects[id.index()])
    }

    pub fn player(&self, p: PlayerId) -> &Player {
        &self.players[p.index()]
    }

    pub(crate) fn player_mut(&mut self, p: PlayerId) -> &mut Player {
        &mut self.players[p.index()]
    }

    pub fn alive(&self) -> Vec<PlayerId> {
        self.players.iter().filter(|p| !p.lost).map(|p| p.id).collect()
    }

    /// 按座次找 `p` 之后下一位还在场的牌手。
    pub fn next_alive_after(&self, p: PlayerId) -> PlayerId {
        let n = self.players.len();
        (1..=n)
            .map(|k| PlayerId(((p.index() + k) % n) as u8))
            .find(|q| !self.player(*q).lost)
            .unwrap_or(p)
    }

    pub fn opponents(&self, p: PlayerId) -> Vec<PlayerId> {
        // 队友不是对手（810.2，crate::seat）
        self.alive().into_iter().filter(|q| *q != p && !self.same_team(p, *q)).collect()
    }

    pub fn is_on_battlefield(&self, id: ObjectId) -> bool {
        self.obj(id).zone == Zone::Battlefield
    }

    fn push_object(&mut self, owner: PlayerId, def: Arc<CardDef>, zone: Zone, token: bool) -> ObjectId {
        let id = ObjectId(self.objects.len() as u32);
        let timestamp = self.next_timestamp();
        self.chars.push(Arc::new(Characteristics::printed(&def)));
        self.objects.push(Arc::new(Obj {
            id,
            card: def.clone(),
            def,
            owner,
            controller: owner,
            zone,
            tapped: false,
            damage: 0,
            deathtouched: false,
            controlled_since: self.turn,
            moved_to: None,
            moved_from: None,
            counters: BTreeMap::new(),
            attached_to: None,
            token,
            token_card: false,
            timestamp,
            kicked: false,
            x: 0,
            activations: BTreeMap::new(),
            flashback: false,
            regen_shields: 0,
            ext: Default::default(),
            form: Default::default(),
        }));
        self.add_to_zone_list(id);
        // 不在战场上时的特征定义（crate::statics）
        if zone != Zone::Battlefield {
            self.stx_off_battlefield_chars(id);
        }
        id
    }

    /// 凭空放一张牌进某区（开局、场景）。进牌库的放在顶上；进战场的不算召唤失调。
    pub fn create_card(&mut self, owner: PlayerId, def: Arc<CardDef>, zone: Zone) -> ObjectId {
        self.settled = false;
        let id = self.push_object(owner, def, zone, false);
        self.obj_mut(id).controlled_since = 0;
        if zone == Zone::Battlefield {
            // 预摆的鹏洛客、战役、章节也带上进场时的指示物
            self.form_entered(id);
        }
        id
    }

    /// 产生一个衍生物（111），直接在战场上。
    pub(crate) fn create_token_object(&mut self, owner: PlayerId, def: Arc<CardDef>) -> ObjectId {
        self.push_object(owner, def, Zone::Battlefield, true)
    }

    /// 换区的底层动作：旧编号留作最后已知信息，新对象拿新编号、状态归零（400.7）。
    /// 替代效果、触发都不在这里：走 [`Game::move_object`]。
    pub(crate) fn move_card_raw(&mut self, id: ObjectId, to: Zone) -> ObjectId {
        self.remove_from_zone_list(id);
        let old = self.obj(id).clone();
        // 换区后回到实体牌（400.7）：复制效果（第 1 层）不再适用，多面牌回到正面
        let new_id = self.push_object(old.owner, old.card.clone(), to, old.token);
        self.obj_mut(new_id).moved_from = Some(id);
        self.obj_mut(new_id).token_card = old.token_card;
        // 「不是起始套牌里的牌」跟着牌走；从备牌进到对局里的也算（Actualize）
        if old.ext.outsider || old.zone == Zone::Sideboard {
            self.obj_mut(new_id).ext.outsider = true;
        }
        // 离开战场的衍生物不是牌（108.2、111.6）：区换了、事件照发，但不进那个区的牌列表：
        // 同一次结算里后面的「弃一张牌」「抓一张牌」「移回一张生物牌」选不到也数不到它；状态动作时消失（704.5d）
        if old.token && old.zone == Zone::Battlefield && to != Zone::Battlefield {
            self.remove_from_zone_list(new_id);
        }
        // 旧编号原来在哪个区：上堆叠等不发换区事件的路径也记上（Game::last_zone）
        self.track.left_from.insert(id, old.zone);
        self.carry_knowledge(id, new_id, to);
        if let Some(&n) = self.mem.noted_numbers.get(&id) {
            self.mem.noted_numbers.insert(new_id, n);
        }
        // 永久改动与强度跟着这张牌走（crate::digital）；离场的衍生物不再是牌，不跟
        if !(old.token && old.zone == Zone::Battlefield && to != Zone::Battlefield) {
            self.digital_follow(id, new_id);
        }
        if matches!(to, Zone::Stack | Zone::Battlefield) && self.mem.mask_flip.remove(&id) {
            self.mem.mask_flip.insert(new_id);
        }
        {
            let o = self.obj_mut(id);
            o.zone = Zone::Gone;
            o.moved_to = Some(new_id);
            o.attached_to = None;
        }
        // 结附在它身上的东西不再结附（状态动作会处理灵气）；留一份给离场触发回头看
        let mut attachers = Vec::new();
        for other in self.battlefield.clone() {
            if self.obj(other).attached_to == Some(id) {
                self.obj_mut(other).attached_to = None;
                attachers.push(other);
            }
        }
        self.lki_note_move(id, new_id, old.zone, to, attachers, old.attached_to);
        // 上堆叠（施放）多数路径不发 ZoneChanged：效果对象的换区维护在这里统一做（ForgetOnMoved 等，见 effects_on_move）
        if to == Zone::Stack {
            self.effects_on_move(id, new_id, old.zone, Zone::Stack);
        }
        new_id
    }

    fn zone_list_mut(&mut self, owner: PlayerId, zone: Zone) -> Option<&mut Vec<ObjectId>> {
        let p = &mut self.players[owner.index()];
        match zone {
            Zone::Library => Some(&mut p.library),
            Zone::Hand => Some(&mut p.hand),
            Zone::Graveyard => Some(&mut p.graveyard),
            Zone::Exile => Some(&mut p.exile),
            Zone::Sideboard => Some(&mut p.sideboard),
            Zone::Battlefield => Some(&mut self.battlefield),
            Zone::Stack | Zone::Gone | Zone::Command | Zone::PhasedOut => None,
        }
    }

    fn add_to_zone_list(&mut self, id: ObjectId) {
        let (owner, zone) = (self.obj(id).owner, self.obj(id).zone);
        if let Some(list) = self.zone_list_mut(owner, zone) {
            list.push(id);
        }
    }

    pub(crate) fn remove_from_zone_list(&mut self, id: ObjectId) {
        let (owner, zone) = (self.obj(id).owner, self.obj(id).zone);
        if let Some(list) = self.zone_list_mut(owner, zone) {
            list.retain(|x| *x != id);
        }
    }

    pub fn shuffle_library(&mut self, p: PlayerId) {
        self.settled = false;
        self.forget_library(p);
        let mut lib = std::mem::take(&mut self.player_mut(p).library);
        self.rng.shuffle(&mut lib);
        self.player_mut(p).library = lib;
    }

    /// 某牌手操控的战场永久物。
    pub fn permanents_of(&self, p: PlayerId) -> Vec<ObjectId> {
        self.battlefield.iter().copied().filter(|&id| self.obj(id).controller == p).collect()
    }
}
