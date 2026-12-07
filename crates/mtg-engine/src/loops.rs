//! 循环（732、104.4b）。
//!
//! - 强制循环判和（104.4b、732.4）：没人做任何实际选择（只让过、只答唯一的答案），同一个局面（不看对象编号）一再出现：
//!   到第 [`MANDATORY_REPEATS`] 次时谁都没有让过以外的动作可做，判和局；有人能打破却一直让过，到第 [`DECLINED_REPEATS`] 次也判和局
//!   （等于每次都选了「继续」，732.5 要他报个数再换一个选择，他没换）。
//! - 停不下来的连锁判和（104.4b）：同一步骤里堆叠一直有东西在结算、谁都只在让过（结算中途的选择每次都有、
//!   局面还越滚越大，上面的指纹认不出重复），连续 [`RUNAWAY_PASSES`] 次让过、堆叠一直没降到新低就判和局
//!   （Spark Double 抄 Esper Terra：每个复制品进场就有章节触发再抄一个，强制、无穷）。堆叠在一条条变浅
//!   （几百只硬盔虫大军的地落触发）是会结束的连锁，降到新低就重新数；结算中途没人拿优先权时降到的新低也算
//!   （千年风暴底下的咒语一个个结算掉，每个上面又抄出几十份，堆叠再没浅回当初让过的那一层）。
//! - 循环捷径（732.2a、732.5）：同一位牌手在同一步骤里把同样一圈动作（按牌名、区域、操控者、横置、从新到旧的顺位认对象）
//!   连续做了 [`SHORTCUT_AFTER`] 遍（两遍可能只是凑巧，三遍才像在绕圈），问他一次「这一圈再重复几次」（复用「选数字」，用途 [`Purpose::LoopRepeat`]，0＝不用），照着重放。
//!   重放中途哪一步对不上（牌不在了、问的不是同一个问题、动作不合法）就停，之后照常一步一步来。
//!   对手不能在圈中间插手（732.2b 允许他们提出更短的次数）：圈数由捷径的发起人报，对手在捷径打完后照常拿优先权。
//!   回合外也认：堆叠清空后优先权先到主动牌手、别人让过才轮回绕圈的人，这些让过算在圈里，重放时照样代他们让过。
//!   一圈可以由几段轮着组成（最多 [`MAX_PERIOD`] 段：放逐区施放 Strike It Rich、坟场返照它，两段一轮），捷径把整轮拼起来重放。
//!   整圈只靠法术力异能转的也认（Basking Broodscale＋Sadistic Glee：牺牲孽裔产 {C}、死去触发放指示物、再造一只孽裔）：
//!   点法术力引出了触发、堆叠结算完又回到原地，同样的一小段连做三遍照样问，兜底照样数。
//!   锚点不必是空堆叠：回到这一段开头时的堆叠就算（对手的咒语还没结算，你在它上面反复重置玄武巨石，每圈都回到「只剩那个咒语」）；
//!   段若是从更浅处录起的，在更深处又回到同一时刻（同一人拿优先权、堆叠一模一样）、中间起动／施放过，这一截记成「内圈」，同样三遍也问。
//!   谁拿优先权按规则认（[`Game::pending_raw`]），不按替他点的人：操控对手的回合里（应许终末伊莫库），对手那份优先权也问到你，
//!   照提问者认的话「对手在空堆叠上让过→轮到你」像是你回到了原地，圈被拦腰截断（荒芜寺院＋焦黑的遗迹＋明炉戒）。重放时交给替他点的那位。
//!   结算中途「随圈变的问题」（探索地城选哪座、走哪间，占卜／刮削看到的牌，见 [`flexible`]）不进圈的比对：
//!   Aluren＋Acererak 每圈走的房间不同、占卜到的牌不同，照样三遍就问；重放时照这一步骤里最近一次的答法代答，没答过的停下来问，答完接着放。
//! - 只让过的触发连锁（732.2a）：圈里没有谁做动作，全是强制触发一条接一条（Enduring Tenacity／Vito＋Bloodthirsty Conqueror：
//!   得生命→对手失去生命→又得生命……生命在变，强制循环的指纹认不出；堆叠从不清空，上面的捷径也等不到锚点）。
//!   每一轮开头（堆叠变了、头一位拿到优先权）记下整个堆叠的样子，同样一圈（最多 [`CHAIN_PERIOD`] 轮）连着出现 [`CHAIN_AFTER`] 遍、
//!   中间谁都只让过，就问堆叠顶那条触发的操控者「再重复几次」，照着替所有人让过；堆叠样子对不上（有人死了、圈断了）就停。
//!   结算中途的问题（选目标、「你可以」、选牌、选数）每圈答法一样也算圈的一部分（[`ChainLap`]，目标按角色认）：
//!   南小路的罗西·科顿／护教军圣战＋晒日孽蜥，每圈点孽蜥、答「要」，两圈就问；重放照录下的答法代答，对不上就停下来问人。
//!   优先权上做了让过以外的动作才把连锁记录作废。
//! - 循环兜底（732.5 的上限）：同一段动作（按「施放／起动／下地哪张牌、它在哪个区」粗认，见 [`LoopKey`]）在同一步骤里
//!   累计做满 [`LOOP_MAX`] 次（手动、捷径重放都算），就当这个循环结束了：那一段起手的动作本步骤里不再合法，别的照常能做
//!   （攒完风暴照样能放 Grapeshot）。不管答不答捷径、圈是不是每遍一模一样，可选的无穷循环都停得下来。
//!   认得出整圈、圈里不止一种动作的（Grenzo 翻牌库底的 Workhorse、Tomb Trawler 把它放回牌库底），拦的是「把这一圈再绕完」
//!   而不是哪一个动作（见 [`Spent`]）：圈里的动作单拿出来照常能做，攒够了法术力，Grenzo 接着一张张翻牌库底；
//!   Tomb Trawler 换一张牌指也行。单做的那个动作重新数，再满一次就照老办法整个拦掉，所以还是停得下来。

use crate::decision::{Action, Choices, Decision, Purpose};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, Step, Target, Zone};

/// 强制循环：同一局面第几次出现、且谁都没别的可做时判和
const MANDATORY_REPEATS: usize = 3;
/// 有人能打破却一直让过：同一局面第几次出现判和
const DECLINED_REPEATS: usize = 30;
/// 同一步骤里堆叠非空、谁都只让过：连续这么多次判和（越滚越大的强制连锁，指纹认不出重复）
const RUNAWAY_PASSES: usize = 600;
/// 监视窗口（只看最近这么多个局面）
const WINDOW: usize = 400;
/// 一圈最多记几个动作（太长的不当循环）
const MAX_SEGMENT: usize = 64;
/// 同样一圈连续做到第几遍才问捷径
const SHORTCUT_AFTER: usize = 3;
/// 捷径一次最多重复几圈；同一段动作一个步骤里最多做几次（兜底）
pub const LOOP_MAX: i32 = 999;
/// 几段轮着来的循环，最多认几段一轮
const MAX_PERIOD: usize = 4;
/// 只让过的触发连锁：一圈最多几轮（几条触发轮着上堆叠）
const CHAIN_PERIOD: usize = 8;
/// 只让过的触发连锁：同样一圈连着出现几遍就问（整个堆叠一模一样、谁都只让过，两遍就不是凑巧）
const CHAIN_AFTER: usize = 2;
/// 同一锚点上连着记几段（认周期用）
const HISTORY: usize = SHORTCUT_AFTER * MAX_PERIOD;

/// 一个对象在一圈里的「角色」：重放时按它在当前局面里找对应的那一个。
#[derive(Clone, Debug, PartialEq, Eq)]
struct Role {
    name: String,
    zone: Zone,
    controller: PlayerId,
    tapped: bool,
    /// 衍生物与实体牌分开排顺位：Splinter Twin 每圈造一个同名衍生物，本体若混在一起排，顺位每圈都在变、永远认不出是同一圈
    token: bool,
    /// 同名同区同操控者同横置（同为衍生物或同为实体牌）的对象里，从新到旧第几个（新造的衍生物每圈都是「最新的那个」）
    rank: usize,
}

/// 兜底计数用的粗认：施放／起动／下地哪张牌（名字、区、操控者），不看付费细节、横置与顺位（每遍挑的宝物、地可能不同）。
#[derive(Clone, Debug, PartialEq, Eq)]
struct LoopKey {
    player: PlayerId,
    kind: u8,
    name: String,
    zone: Zone,
    controller: PlayerId,
    index: usize,
}

/// 做满了的一圈（认得出整圈、圈里不止一种动作）：这一步骤里不许再把它绕完，圈里的动作单做不拦。
#[derive(Clone, Debug)]
struct Spent {
    turn: u32,
    step: Step,
    /// 圈里算数的那几步（施放／起动／下地，或只靠法术力转的圈里点的法术力），同样的只留一份
    body: Vec<Step1>,
    /// 做满以后 `body` 里哪几步又做过了；只差最后一步时，那一步不再合法
    done: Vec<bool>,
}

impl Spent {
    /// 做了 `s` 就把这一圈又绕完了
    fn closes(&self, s: &Step1) -> bool {
        self.body.iter().enumerate().any(|(i, b)| b == s && self.done.iter().enumerate().all(|(j, d)| *d || j == i))
    }
}

/// 录下的一步：动作里的对象编号换成了角色表的下标（`ObjectId(i)` ＝ `roles[i]`）
#[derive(Clone, Debug, PartialEq, Eq)]
struct Step1 {
    player: PlayerId,
    action: Action,
    roles: Vec<Role>,
}

#[derive(Clone, Debug, Default)]
pub struct LoopWatch {
    /// 没人做实际选择以来的局面指纹
    seen: Vec<u64>,
    /// 指纹所在的回合与步骤（换步骤就清）
    at: Option<(u32, Step)>,
    /// 上一个锚点（谁有优先权、堆叠为空）以来的动作
    segment: Vec<Step1>,
    /// 这一段开头那一刻：谁有优先权、那时堆叠的样子（不是从有人拿优先权时开始的段不算一圈）
    seg_start: Option<Anchor>,
    /// 内圈：这一段里比开头深的那些优先权时刻（谁拿优先权、堆叠样子、上一次到这儿时段里录到第几步、
    /// 每回又回到这儿时中间那一截）。段是从空堆叠录起的，圈却在后来放上去的咒语上面转，主线等不到回原点，靠这个认。
    /// 主线（回到段开头）照旧认；主线回到原点就全部作废：那只是大圈里套的一小段回应
    marks: Vec<Mark>,
    anchor: Option<(PlayerId, u32, Step)>,
    /// 同一锚点上连着做的最近几段（认一段一轮、几段一轮的圈）
    history: Vec<Vec<Step1>>,
    /// 这一步骤里每种段（按 [`LoopKey`] 粗认）做了几次
    counts: Vec<(Vec<LoopKey>, i32)>,
    /// 做满 [`LOOP_MAX`] 次、这一步骤里不再合法的起手动作（回合、步骤）
    exhausted: Vec<(u32, Step, LoopKey)>,
    /// 做满 [`LOOP_MAX`] 次、这一步骤里不许再绕完的圈
    spent: Vec<Spent>,
    /// 这一步骤里已经问过（答了 0）的圈
    declined: Vec<Vec<Step1>>,
    /// 正在问「重复几次」的那一圈
    offered: Option<Vec<Step1>>,
    /// 正在重放：圈、还剩几圈、这一圈走到第几步
    replay: Option<(Vec<Step1>, i32, usize)>,
    /// 最外层的 submit 正在驱动重放（里层的 submit 只记录、不再驱动，免得一圈套一圈地递归）
    driving: bool,
    /// 留着接下一段的那部分有多长（之后新录的才是「这一小段」）
    held: usize,
    /// 只点法术力、引出了触发的小段，连着做的最近几段（整圈只靠法术力异能转的循环）
    mana_rounds: Vec<Vec<Step1>>,
    /// 这一步骤里堆叠非空时连续的让过（有人在优先权上做了别的就清零）
    idle_passes: usize,
    /// 这一串让过里堆叠最浅的时候有几项（降到新低就重新数）
    idle_low: usize,
    /// 这一步骤里「随圈变的问题」（[`flexible`]）最近一次怎么答的（回合、步骤）：重放时照着代答
    flex: Vec<(u32, Step, FlexKey, FlexAnswer)>,
    /// 触发连锁：没人在优先权上做动作以来，每一轮开头（堆叠变了、头一位拿到优先权）的样子
    chain: Vec<ChainLap>,
    /// 上一轮开头以来结算中途答的问题（下一轮开头并进那一轮）
    chain_answers: Vec<(Purpose, Step1)>,
    /// `chain` 记的是哪个回合、步骤（换步骤就清）
    chain_at: Option<(u32, Step)>,
    /// 这一步骤里问过、答了 0 的连锁圈（按 [`ChainLap::key`]）
    chain_declined: Vec<Vec<u64>>,
    /// 正在问「重复几次」的那串连锁圈
    chain_offered: Option<Vec<ChainLap>>,
    /// 正在替大家让过、代答：圈、还剩几圈、这一轮该是圈里第几个、这一轮的问题答到第几个
    chain_replay: Option<(Vec<ChainLap>, i32, usize, usize)>,
    /// 堆叠上结算掉过几项（一直累加）
    pops: u64,
    /// 上一次记进 `chain` 时的（`pops`，堆叠深度）：没结算过东西、堆叠没变就还是同一轮（施放窗口让过以后照样没人让过）
    chain_mark: Option<(u64, usize)>,
}

/// 触发连锁的一轮：开头的堆叠样子，加上从上一轮开头到这一轮开头之间结算中途答的问题（按角色录）。
/// 南小路的罗西·科顿＋晒日孽蜥：每轮都问「要不要造孽裔」、罗西的触发每次点孽蜥，答法每圈一样，就是圈的一部分
#[derive(Clone, Debug)]
struct ChainLap {
    /// 比对用：堆叠样子和答法一起算
    key: u64,
    /// 重放时核对的堆叠样子（[`Game::loops_stack_shape`]）
    shape: u64,
    answers: Vec<(Purpose, Step1)>,
}

/// 随圈变的问题按什么认「同一个问题」：谁答、什么用途、选项（选项的牌名；排序类只看张数与堆数）
#[derive(Clone, Debug, PartialEq, Eq)]
struct FlexKey {
    player: PlayerId,
    purpose: Purpose,
    shape: Vec<String>,
}

#[derive(Clone, Debug)]
enum FlexAnswer {
    /// 选了第几项
    Picks(Vec<usize>),
    /// 每一堆放问题里的第几张（按位置，不按是哪张牌）
    Piles(Vec<Vec<usize>>),
}

/// 结算中途「随圈变的问题」：探索地城选哪座、走哪间（Acererak 每圈走的房间不同），占卜／刮削看到的牌（每圈不同）。
/// 它们不进圈的比对（不然一整座地城走完才看得出重复，占卜到不同的牌就永远认不出），
/// 重放时照这个牌手这一步骤里最近一次的答法代答（选同名的那项、按位置放），答不了就停下来问他，答完接着放。
fn flexible(d: &Decision) -> Option<FlexKey> {
    match d {
        Decision::PickOptions { player, purpose: purpose @ (Purpose::ChooseDungeon | Purpose::DungeonRoom), options, .. } => {
            Some(FlexKey { player: *player, purpose: *purpose, shape: options.iter().map(|o| format!("{o:?}")).collect() })
        }
        Decision::Arrange { player, purpose: purpose @ (Purpose::Scry | Purpose::Surveil), cards, piles, .. } => {
            Some(FlexKey { player: *player, purpose: *purpose, shape: vec![cards.len().to_string(), piles.len().to_string()] })
        }
        _ => None,
    }
}

/// 诊断开关：`MTG_ENGINE_NO_LOOPS=1` 关掉循环监视（量它的开销用，产品里不设）
fn loops_off() -> bool {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OFF.get_or_init(|| std::env::var_os("MTG_ENGINE_NO_LOOPS").is_some())
}

impl Game {
    /// 提交前：把这一步按角色录下来（重放时要的是提交那一刻的局面）。
    pub(crate) fn loops_record(&mut self, player: PlayerId, action: &Action) -> Option<(Step1Rec, bool)> {
        if loops_off() {
            return None;
        }
        // 按规则该谁答，不看谁在替他点（操控对手的回合里，对手那份优先权也问到操控者头上：
        // 照提问者记的话，「对手在空堆叠上让过→轮到你」也像是你回到了原地，一圈被拦腰截成两段、永远凑不出三遍）
        let pending = self.pending_raw();
        let player = pending.player().unwrap_or(player);
        // 回答「重复几次」本身不录进圈里
        if matches!(pending, Decision::PickNumber { purpose: Purpose::LoopRepeat, .. }) {
            return None;
        }
        // 随圈变的问题：只记答法，不进圈
        if let Some(key) = flexible(&pending) {
            let answer = match (&pending, action) {
                (_, Action::PickOptions { picks }) => Some(FlexAnswer::Picks(picks.clone())),
                (Decision::Arrange { cards, .. }, Action::Arrange { piles }) => {
                    piles.iter().map(|p| p.iter().map(|c| cards.iter().position(|x| x == c)).collect::<Option<Vec<_>>>()).collect::<Option<Vec<_>>>().map(FlexAnswer::Piles)
                }
                _ => None,
            };
            let here = (self.turn, self.step);
            self.loops.flex.retain(|(t, s, k, _)| (*t, *s) == here && *k != key);
            if let Some(a) = answer {
                self.loops.flex.push((here.0, here.1, key, a));
            }
            return Some((Step1Rec(None, None), loops_is_real_choice(&pending, action)));
        }
        if self.loops.segment.is_empty() {
            self.loops.seg_start = match pending {
                Decision::Priority { player } if self.resolving.is_none() => Some((player, self.turn, self.step, self.loops_base())),
                _ => None,
            };
        }
        if let Decision::Priority { .. } = pending {
            // 堆叠降到这一串让过以来的新低＝连锁在收（几百个硬盔虫触发一条条结算完），不是停不下来，重新数
            let depth = self.stack.len();
            if matches!(action, Action::Pass) && depth > 0 {
                if self.loops.idle_passes == 0 || depth < self.loops.idle_low {
                    self.loops.idle_low = depth;
                    self.loops.idle_passes = 0;
                }
                self.loops.idle_passes += 1;
            } else {
                self.loops.idle_passes = 0;
            }
        }
        let real = loops_is_real_choice(&pending, action);
        // 结算中途的问题：触发连锁里每轮答法一样就算圈的一部分（见 ChainLap）
        let chain = match &pending {
            Decision::PickTargets { purpose, .. } | Decision::PickOptions { purpose, .. } | Decision::PickCards { purpose, .. } | Decision::PickNumber { purpose, .. } => Some(*purpose),
            _ => None,
        };
        Some((Step1Rec(Some(self.loops_template(player, action)?), chain), real))
    }

}

/// 这一步算不算「实际选择」：有优先权时做了让过以外的事，或者别的问题有不止一种答法。
fn loops_is_real_choice(pending: &Decision, action: &Action) -> bool {
    {
        match pending.clone() {
            Decision::Priority { .. } => !matches!(action, Action::Pass),
            Decision::PickCards { options, min, max, .. } => !(options.len() == min && min == max),
            Decision::PickTargets { options, min, max, .. } => !(options.len() == min && min == max),
            Decision::PickOptions { options, min, max, .. } => options.len() > 1 || min != max,
            Decision::PickNumber { min, max, .. } => min != max,
            _ => true,
        }
    }
}

impl Game {
    /// 提交成功、引擎推进完以后：判强制循环、记一圈、该问捷径就问、正在重放就接着放。
    pub(crate) fn loops_after(&mut self, rec: Option<(Step1Rec, bool)>, events: &mut Vec<Event>) {
        if self.game_over.is_some() || loops_off() {
            return;
        }
        let replaying = self.loops.replay.is_some();
        let recorded = rec.is_some();
        if let Some((Step1Rec(step, chain), real)) = &rec {
            if *real {
                self.loops.seen.clear();
            }
            match (step, chain) {
                // 结算中途答的问题（只有一种答法的也记，重放要代答）：下一轮开头并进去，答法每圈一样，连锁照样认得出
                (Some(step), Some(purpose)) => self.loops.chain_answers.push((*purpose, step.clone())),
                _ if *real => self.loops_chain_reset(),
                _ => {}
            }
        }
        if let Some((Step1Rec(Some(step), _), _)) = rec {
            let here = (self.turn, self.step);
            for x in self.loops.spent.iter_mut().filter(|x| (x.turn, x.step) == here) {
                for (i, b) in x.body.iter().enumerate() {
                    x.done[i] |= *b == step;
                }
            }
            if self.loops.segment.len() < MAX_SEGMENT {
                self.loops.segment.push(step);
            } else {
                self.loops.segment.clear();
                self.loops.marks.clear();
                self.loops.history.clear();
                self.loops.held = 0;
                self.loops.mana_rounds.clear();
            }
        }
        // 刚答完「重复几次」：局面没动，不再当作又出现了一次
        if recorded {
            self.loops_mandatory(events);
        }
        if self.game_over.is_some() {
            return;
        }
        self.loops_anchor(replaying);
        // 刚答完「重复几次」：还停在问之前那一轮的开头，别再记一遍
        if recorded {
            self.loops_chain();
        }
        if (self.loops.replay.is_some() || self.loops.chain_replay.is_some()) && !self.loops.driving && self.awaiting.is_none() {
            self.loops.driving = true;
            self.loops_replay(events);
            self.loops_chain_replay(events);
            self.loops.driving = false;
        }
    }

    /// 触发连锁：到了一轮开头（有人拿优先权、堆叠上有东西、这一轮还没人让过）就记下堆叠的样子和这一轮里结算中途的答法，
    /// 同样一圈连着出现 [`CHAIN_AFTER`] 遍就问堆叠顶那条的操控者「再重复几次」。
    fn loops_chain(&mut self) {
        let here = (self.turn, self.step);
        if self.loops.chain_at != Some(here) {
            self.loops.chain_at = Some(here);
            self.loops_chain_reset();
            self.loops.chain_declined.clear();
        }
        if !matches!(self.pending_raw(), Decision::Priority { .. }) || self.resolving.is_some() {
            return;
        }
        if self.stack.is_empty() {
            self.loops_chain_reset();
            return;
        }
        if self.passes != 0 || self.loops.chain_replay.is_some() || self.loops.replay.is_some() || self.loops.chain_offered.is_some() {
            return;
        }
        let mark = (self.loops.pops, self.stack.len());
        if self.loops.chain_mark.replace(mark) == Some(mark) {
            return;
        }
        let shape = self.loops_stack_shape();
        let answers = std::mem::take(&mut self.loops.chain_answers);
        let key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            shape.hash(&mut h);
            for (purpose, step) in &answers {
                format!("{purpose:?}{step:?}").hash(&mut h);
            }
            h.finish()
        };
        self.loops.chain.push(ChainLap { key, shape, answers });
        if self.loops.chain.len() > CHAIN_AFTER * CHAIN_PERIOD {
            self.loops.chain.remove(0);
        }
        let h: Vec<u64> = self.loops.chain.iter().map(|l| l.key).collect();
        let k = (1..=CHAIN_PERIOD).find(|&k| {
            if h.len() < CHAIN_AFTER * k {
                return false;
            }
            let last = &h[h.len() - k..];
            (1..CHAIN_AFTER).all(|r| &h[h.len() - (r + 1) * k..h.len() - r * k] == last)
        });
        let Some(k) = k.filter(|&k| !self.loops.chain_declined.contains(&rotation(&h[h.len() - k..]))) else { return };
        let Some(player) = self.stack.last().map(|s| s.controller) else { return };
        self.loops.chain_offered = Some(self.loops.chain[self.loops.chain.len() - k..].to_vec());
        self.awaiting = Some(Decision::PickNumber { player, source: None, purpose: Purpose::LoopRepeat, min: 0, max: LOOP_MAX });
    }

    /// 触发连锁的记录作废（有人在优先权上做了动作、堆叠清空、换了步骤）。
    fn loops_chain_reset(&mut self) {
        self.loops.chain.clear();
        self.loops.chain_answers.clear();
    }

    /// 正在问的「重复几次」是不是触发连锁（圈里没有优先权上的动作，重放就是替所有人让过、照录下的答法代答）。
    pub fn loop_offer_is_chain(&self) -> bool {
        self.loops.chain_offered.is_some()
    }

    /// 正在问的触发连锁里有结算中途的问题（重放时照上一圈的答法代答）：不只是替大家让过。
    pub fn loop_offer_has_answers(&self) -> bool {
        self.loops.chain_offered.as_ref().is_some_and(|b| b.iter().any(|l| !l.answers.is_empty()))
    }

    /// 替所有人让过、照录下的答法代答结算中途的问题，直到圈数用完、堆叠样子对不上圈、或者问到圈里没录过的问题（停下来等人答）。
    fn loops_chain_replay(&mut self, events: &mut Vec<Event>) {
        if self.loops.chain_replay.is_none() {
            return;
        }
        while let Some((body, left, pos, at)) = self.loops.chain_replay.clone() {
            if self.game_over.is_some() {
                break;
            }
            let pending = self.pending();
            let Decision::Priority { player } = pending else {
                // 结算中途的问题：照这一轮录下的答法（同一用途、同一个人，目标按角色找回当前的对象）
                let Some((purpose, step)) = body[pos].answers.get(at).cloned() else { break };
                // 录的是按规则该谁答；交给引擎时用替他点的那位（操控对手的回合）
                if pending.purpose() != Some(purpose) || self.pending_raw().player() != Some(step.player) || purpose == Purpose::LoopRepeat {
                    break;
                }
                let Some(action) = self.loops_resolve(&step) else { break };
                self.loops.chain_replay = Some((body, left, pos, at + 1));
                if self.submit(pending.player().unwrap_or(step.player), action).map(|ev| events.extend(ev)).is_err() {
                    break;
                }
                continue;
            };
            if self.stack.is_empty() || self.resolving.is_some() {
                break;
            }
            let mut next = (left, pos, at);
            if self.passes == 0 {
                // 一轮开头：堆叠得是圈里该到的那个样子，上一轮该答的问题都答过了
                if left <= 0 || self.loops_stack_shape() != body[pos].shape || at != body[pos].answers.len() {
                    break;
                }
                next = if pos + 1 >= body.len() { (left - 1, 0, 0) } else { (left, pos + 1, 0) };
            }
            self.loops.chain_replay = Some((body, next.0, next.1, next.2));
            if self.submit(player, Action::Pass).map(|ev| events.extend(ev)).is_err() {
                break;
            }
        }
        self.loops.chain_replay = None;
        self.loops_chain_reset();
    }

    /// 堆叠顶上一项拿去结算了：降到这一串让过以来的新低（清空也算）＝连锁在收，「连续让过」重新数。
    /// 新低那一下常常没人拿优先权（愤怒结算完，几百条离场触发紧接着就放上去；米兹的精通结算时一口气施放十几个咒语、
    /// 千年风暴各抄几十份，堆叠再没回到当初让过时那么浅），在让过时看不到，要结算这边告诉一声。
    pub(crate) fn loops_stack_popped(&mut self) {
        self.loops.pops += 1;
        if self.stack.is_empty() || self.stack.len() < self.loops.idle_low {
            self.loops.idle_passes = 0;
        }
    }

    /// 104.4b：没人做实际选择，局面一再重复。
    fn loops_mandatory(&mut self, events: &mut Vec<Event>) {
        let here = (self.turn, self.step);
        if self.loops.at != Some(here) {
            self.loops.at = Some(here);
            self.loops.seen.clear();
            self.loops.idle_passes = 0;
        }
        if self.loops.idle_passes >= RUNAWAY_PASSES {
            self.loops_draw(events);
            return;
        }
        // 只在有人拿优先权、堆叠上还有东西时看（循环总是靠堆叠转的）
        if !matches!(self.pending(), Decision::Priority { .. }) || self.stack.is_empty() {
            return;
        }
        let fp = self.loops_fingerprint();
        self.loops.seen.push(fp);
        if self.loops.seen.len() > WINDOW {
            self.loops.seen.remove(0);
        }
        let times = self.loops.seen.iter().filter(|&&x| x == fp).count();
        if times < MANDATORY_REPEATS {
            return;
        }
        let stuck = self.alive().into_iter().all(|p| self.legal_actions(p).iter().all(|a| matches!(a, Action::Pass | Action::ActivateMana { .. })));
        if stuck || times >= DECLINED_REPEATS {
            self.loops_draw(events);
        }
    }

    /// 判和局（104.4b）。
    fn loops_draw(&mut self, events: &mut Vec<Event>) {
        for p in self.alive() {
            self.player_mut(p).lost = true;
            let e = Event::PlayerLost { player: p };
            self.emit(e.clone());
            events.push(e);
        }
        let e = Event::GameOver { winners: vec![] };
        self.emit(e.clone());
        events.push(e);
        self.game_over = Some(vec![]);
        self.awaiting = None;
        self.priority = None;
    }

    /// 局面指纹：不看对象编号（每圈换区都是新编号），看牌名、区、操控者、横置、指示物、伤害、生命、法术力池、堆叠。
    fn loops_fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        // 谁有优先权、连续让过了几人也算进去：同一轮让过里局面没变，不能当成「重复」
        (self.turn, self.step as u8, self.active.0, self.priority.map(|p| p.0), self.passes).hash(&mut h);
        for p in &self.players {
            (p.life, p.lost, p.pool.counts(), p.library.len()).hash(&mut h);
            for (k, n) in &p.counters {
                (counter_key(k), n).hash(&mut h);
            }
            let mut hand: Vec<&str> = p.hand.iter().map(|&c| self.obj(c).def.name.as_str()).collect();
            hand.sort_unstable();
            hand.hash(&mut h);
            p.graveyard.iter().map(|&c| self.obj(c).def.name.as_str()).collect::<Vec<_>>().hash(&mut h);
            let mut exile: Vec<&str> = p.exile.iter().map(|&c| self.obj(c).def.name.as_str()).collect();
            exile.sort_unstable();
            exile.hash(&mut h);
        }
        // 战场按对象各算一个小哈希、排序后再并进来（不看先后、不看编号）
        let mut field: Vec<u64> = self
            .battlefield
            .iter()
            .map(|&c| {
                let o = self.obj(c);
                let mut x = std::collections::hash_map::DefaultHasher::new();
                (o.def.name.as_str(), o.controller.0, o.tapped, o.damage, o.attached_to.map(|a| self.obj(a).def.name.as_str())).hash(&mut x);
                // 职业升了级、翻了面：牌名没变，局面已经不是原来那个
                (o.form.class_level.max(1), o.form.face_down).hash(&mut x);
                for (k, n) in &o.counters {
                    (counter_key(k), n).hash(&mut x);
                }
                x.finish()
            })
            .collect();
        field.sort_unstable();
        field.hash(&mut h);
        self.loops_hash_stack(&mut h);
        h.finish()
    }

    /// 一圈的起点在堆叠上的样子：几项、整个堆叠的哈希（空堆叠就是 (0, 0)，不用算）
    fn loops_base(&self) -> Base {
        if self.stack.is_empty() {
            return (0, 0);
        }
        use std::hash::Hasher;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.loops_hash_stack(&mut h);
        (self.stack.len(), h.finish())
    }

    /// 只让过的触发连锁里一轮开头的样子：谁有优先权、整个堆叠（不看生命等别的，那些每圈都在变）。
    fn loops_stack_shape(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.priority.map(|p| p.0).hash(&mut h);
        self.loops_hash_stack(&mut h);
        h.finish()
    }

    fn loops_hash_stack(&self, mut h: &mut std::collections::hash_map::DefaultHasher) {
        use std::hash::Hash;
        // 堆叠上的东西要认到「哪一个异能、指着谁」：只认来源牌名的话，同一张牌接连放上来的几个不同异能
        // （Caretaker's Talent 升级 → 升到二级的复制触发 → 衍生物进场的抓牌触发）会被当成同一个局面出现了三次，误判和局。
        // 异能照内容算（不看地址：选过模式的每次都是新拼的），同一份在这一趟里只算一遍（几百条同样的触发不逐条重算）
        let mut shapes: std::collections::HashMap<*const crate::card::Ability, u64> = std::collections::HashMap::new();
        for s in &self.stack {
            (self.obj(s.source).def.name.as_str(), s.card.is_some(), s.controller.0, s.x, s.kicked).hash(&mut h);
            if let Some(a) = &s.ability {
                shapes.entry(std::sync::Arc::as_ptr(a)).or_insert_with(|| ability_shape(a)).hash(&mut h);
            }
            for slot in &s.targets {
                for t in slot {
                    match t {
                        Target::Player(p) => (0u8, p.0).hash(&mut h),
                        Target::Object(o) => (1u8, self.obj(*o).def.name.as_str()).hash(&mut h),
                    }
                }
                slot.len().hash(&mut h);
            }
        }
    }

    /// 到了锚点（有人拿优先权、堆叠回到这一段开头时的样子，或者比那时还浅）：这一圈和上一圈一样就问捷径。
    /// 不必等堆叠清空：对手的咒语还在堆叠上，你在它上面反复重置玄武巨石（明炉戒复制），每圈都回到「只剩那个咒语」。
    fn loops_anchor(&mut self, replaying: bool) {
        // 按规则拿优先权的那位（被操控的对手也是他自己，不是替他点的人）
        let Decision::Priority { player } = self.pending_raw() else { return };
        if self.resolving.is_some() {
            return;
        }
        let depth = self.loops.seg_start.map_or(0, |(.., b)| b.0);
        let here = (player, self.turn, self.step, self.loops_base());
        // 比这一段开头时深：主线的圈还在半路（开头不是优先权上的就等堆叠清空），只看内圈
        if self.stack.len() > depth {
            if replaying {
                self.loops.marks.clear();
            } else {
                self.loops_inner(here);
            }
            return;
        }
        self.loops.marks.clear();
        let segment = std::mem::take(&mut self.loops.segment);
        let started = self.loops.seg_start.take();
        // 换了步骤：连「答过 0 的圈」也忘掉
        if self.loops.anchor.map(|(_, t, s)| (t, s)) != Some((self.turn, self.step)) {
            self.loops.declined.clear();
            self.loops.counts.clear();
            self.loops.history.clear();
            self.loops.mana_rounds.clear();
        }
        self.loops.anchor = Some((player, self.turn, self.step));
        // 回合外绕圈（别人的回合结束前反复重置玄武巨石）：堆叠清空后优先权先回到主动牌手，他和其他人让过才轮回来。
        // 这一段是别人起的头、他做了让过以外的事，中间别人都只让过：圈还没回到起点，接着录，等他自己再拿优先权
        if let Some((p0, t0, s0, b0)) = started {
            if p0 != player
                && (t0, s0, b0) == (self.turn, self.step, here.3)
                && segment.iter().any(|s| s.player == p0 && !matches!(s.action, Action::Pass))
                && segment.iter().all(|s| s.player == p0 || matches!(s.action, Action::Pass))
            {
                self.loops.segment = segment;
                self.loops.seg_start = started;
                return;
            }
        }
        let held = std::mem::take(&mut self.loops.held).min(segment.len());
        if started != Some(here) {
            // 不是从同一个锚点出发又回到它的：不算一圈，重新开始比
            self.loops.history.clear();
            self.loops.mana_rounds.clear();
            return;
        }
        // 只让过、只点法术力的不算一圈
        let keys: Vec<LoopKey> = segment.iter().filter(|s| s.player == player).filter_map(loop_key).collect();
        // 这一段只点了法术力（Devoted Druid 横置产绿，下一步才起动重置；阿士诺的祭坛献掉回收秘耳，死去触发结算完才轮到
        // 施放回手的那只：点法术力引出的触发、随后的让过也在这一段里；塔拉辛＋噼里啪啦＋钯秘耳纯靠横置／重置法术力异能循环）：
        // 这一圈还没做完，留着接下一段，前面几圈也不作废
        if keys.is_empty() && segment.iter().any(|s| s.player == player && matches!(s.action, Action::ActivateMana { .. } | Action::ActivateManaPool { .. })) {
            let piece = segment[held..].to_vec();
            let mana_keys: Vec<LoopKey> = piece.iter().filter(|s| s.player == player).filter_map(mana_key).collect();
            let triggered = !mana_keys.is_empty() && piece.iter().any(|s| matches!(s.action, Action::Pass));
            let pure_mana = !mana_keys.is_empty() && !triggered && piece.len() == 1;
            // 和上一小段一样：前面留着的不用再留（不然一路攒到 MAX_SEGMENT 被整段清掉）
            let again = triggered && self.loops.mana_rounds.last() == Some(&piece);
            self.loops.segment = if again { piece.clone() } else { segment };
            self.loops.held = self.loops.segment.len();
            self.loops.seg_start = started;
            if !triggered && !pure_mana {
                self.loops.mana_rounds.clear();
                return;
            }
            self.loops.mana_rounds.push(piece);
            if self.loops.mana_rounds.len() > HISTORY {
                self.loops.mana_rounds.remove(0);
            }
            // 纯法术力异能（无堆叠／无让过）只有构成「横置 ↔ 重置（{Q}）」的多步循环才算循环：
            // 连点几块地或魔力石（全部都是未横置状态、没有 {Q}）绝不误判
            let body = repeated(&self.loops.mana_rounds).filter(|b| {
                triggered || (b.len() >= 2 && b.iter().any(|s| s.roles.first().is_some_and(|r| r.tapped)))
            });
            if body.is_some() && pure_mana {
                // 已凑满纯法术力循环，防止 segment 无限累积被 MAX_SEGMENT 清空
                self.loops.segment.clear();
                self.loops.held = 0;
            }
            if triggered || body.is_some() {
                self.loops_count(mana_keys, body.clone(), mana_key);
            }
            if !replaying {
                self.loops_offer(player, body);
            }
            return;
        }
        self.loops.mana_rounds.clear();
        if keys.is_empty() {
            self.loops.history.clear();
            return;
        }
        self.loops.history.push(segment);
        if self.loops.history.len() > HISTORY {
            self.loops.history.remove(0);
        }
        self.loops_count(keys, repeated(&self.loops.history), loop_key);
        if replaying {
            return;
        }
        self.loops_offer(player, repeated(&self.loops.history));
    }

    /// 比这一段开头深的优先权时刻：回到了这一段里先前的同一时刻（同一人拿优先权、堆叠一模一样），
    /// 中间做过起动／施放（只点法术力、只让过不算），这一截就是一小圈：段从空堆叠录起，圈却在后来放上去的咒语上面转
    /// （对手的咒语还没结算，你在它上面反复重置玄武巨石）。同样一截连着三遍就问做那几个动作的人。
    fn loops_inner(&mut self, here: Anchor) {
        let at = self.loops.segment.len();
        let Some(i) = self.loops.marks.iter().position(|m| m.0 == here) else {
            self.loops.marks.push((here, at, vec![]));
            return;
        };
        let from = self.loops.marks[i].1;
        if from >= at || !self.loops.segment[from..].iter().any(|s| loop_key(s).is_some()) {
            return;
        }
        let piece = self.loops.segment[from..].to_vec();
        let m = &mut self.loops.marks[i];
        m.1 = at;
        m.2.push(piece);
        if m.2.len() > HISTORY {
            m.2.remove(0);
        }
        let Some(body) = repeated(&m.2) else { return };
        // 同一圈从别的时刻数起也会凑满：问过一次就全清掉，免得换个起点再问
        for m in &mut self.loops.marks {
            m.2.clear();
        }
        // 答过 0 的圈换个起点也不再问
        if self.loops.declined.iter().any(|d| is_rotation(d, &body)) {
            return;
        }
        if let Some(who) = body.iter().find(|s| loop_key(s).is_some()).map(|s| s.player) {
            self.loops_offer(who, Some(body));
        }
    }

    /// 认出了一圈：这一步骤里没答过 0 就问「再重复几次」。
    fn loops_offer(&mut self, player: PlayerId, body: Option<Vec<Step1>>) {
        // 做满了的圈不再问（圈里的动作单做时，最近几段拼起来还是它）
        let here = (self.turn, self.step);
        let capped = |b: &Vec<Step1>| {
            b.iter().any(|s| self.loops_step_exhausted(s)) || self.loops.spent.iter().any(|x| (x.turn, x.step) == here && x.body.iter().all(|s| b.contains(s)))
        };
        if let Some(body) = body.filter(|b| b.len() <= MAX_SEGMENT && !self.loops.declined.contains(b) && !capped(b)) {
            self.loops.offered = Some(body);
            self.awaiting = Some(Decision::PickNumber { player, source: None, purpose: Purpose::LoopRepeat, min: 0, max: LOOP_MAX });
        }
    }

    /// 兜底：这一段在这一步骤里又做了一次；满 [`LOOP_MAX`] 次就把它起手的动作记成本步骤不合法。
    /// `body` 是认出来的整圈（认不出就没有），`key_of` 是这种圈里哪些步算数。
    fn loops_count(&mut self, keys: Vec<LoopKey>, body: Option<Vec<Step1>>, key_of: fn(&Step1) -> Option<LoopKey>) {
        let n = match self.loops.counts.iter_mut().find(|(k, _)| *k == keys) {
            Some((_, n)) => {
                *n += 1;
                *n
            }
            None => {
                self.loops.counts.push((keys.clone(), 1));
                1
            }
        };
        if n >= LOOP_MAX {
            let here = (self.turn, self.step);
            let first = keys.into_iter().next().expect("段里至少一个动作");
            self.loops.exhausted.retain(|(t, s, _)| (*t, *s) == here);
            self.loops.spent.retain(|x| (x.turn, x.step) == here);
            // 认得出整圈、圈里不止一种动作：只拦「再绕完这一圈」，圈里的动作重新数。
            // 这个动作已经在哪个做满的圈里（单做又满了一次）：不再放，照下面整个拦掉
            let mut steps: Vec<Step1> = vec![];
            let mut kinds: Vec<LoopKey> = vec![];
            for s in body.unwrap_or_default().into_iter().filter(|s| s.player == first.player) {
                let Some(k) = key_of(&s) else { continue };
                if !kinds.contains(&k) {
                    kinds.push(k);
                }
                if !steps.contains(&s) {
                    steps.push(s);
                }
            }
            let again = self.loops.spent.iter().any(|x| x.body.iter().filter_map(|s| loop_key(s).or_else(|| mana_key(s))).any(|k| k == first));
            if kinds.len() >= 2 && !again {
                self.loops.counts.retain(|(k, _)| !k.iter().all(|x| kinds.contains(x)));
                let done = vec![false; steps.len()];
                self.loops.spent.push(Spent { turn: here.0, step: here.1, body: steps, done });
                return;
            }
            if !self.loops.exhausted.iter().any(|(_, _, k)| *k == first) {
                self.loops.exhausted.push((here.0, here.1, first));
            }
        }
    }

    /// 这个动作是本步骤里已经做满 [`LOOP_MAX`] 次的那一圈的起手（兜底：当循环结束了，不再合法）。
    pub(crate) fn loops_blocked(&self, player: PlayerId, action: &Action) -> bool {
        if !self.loops_capped_here() {
            return false;
        }
        let here = (self.turn, self.step);
        let Some(step) = self.loops_template(player, action) else { return false };
        if self.loops.spent.iter().any(|x| (x.turn, x.step) == here && x.closes(&step)) {
            return true;
        }
        let Some(key) = loop_key(&step).or_else(|| mana_key(&step)) else { return false };
        self.loops.exhausted.iter().any(|(t, s, k)| (*t, *s) == here && *k == key)
    }

    /// 这一步骤里，这位牌手「施放／起动／下地这张牌（按牌名、区认）」这一段已经做了几次（循环兜底的计数）。
    /// AI 拿它判断可选的无穷循环转够了没有（Aang 与 Appa 互相隔空移物、有减费时免费重放：不收手就一直转到兜底的上限）。
    pub fn loop_repeats(&self, player: PlayerId, action: &Action) -> i32 {
        if self.loops.anchor.map(|(_, t, s)| (t, s)) != Some((self.turn, self.step)) {
            return 0;
        }
        let Some(key) = self.loops_template(player, action).as_ref().and_then(loop_key) else { return 0 };
        self.loops.counts.iter().filter(|(k, _)| k.first() == Some(&key)).map(|(_, n)| *n).max().unwrap_or(0)
    }

    /// 这一步骤里这位牌手「重复施放」累计几次：每张牌（按牌名、区认）第一次以后的施放都算。
    /// 循环用到很多张牌时（Hullbreaker Horror 每施放一个咒语就弹回一张、零费神器来回施放）单看每张牌的次数不够，AI 还看这个总数。
    pub fn loop_recasts(&self, player: PlayerId) -> i32 {
        if self.loops.anchor.map(|(_, t, s)| (t, s)) != Some((self.turn, self.step)) {
            return 0;
        }
        self.loops.counts.iter().filter(|(k, _)| k.first().is_some_and(|x| x.player == player && x.kind == 1)).map(|(_, n)| (n - 1).max(0)).sum()
    }

    /// 这一步骤里有没有做满了的圈。
    fn loops_capped_here(&self) -> bool {
        let here = (self.turn, self.step);
        !loops_off() && (self.loops.exhausted.iter().any(|(t, s, _)| (*t, *s) == here) || self.loops.spent.iter().any(|x| (x.turn, x.step) == here))
    }

    /// 录下的这一步是不是本步骤里已经做满的那一圈的起手。
    fn loops_step_exhausted(&self, step: &Step1) -> bool {
        let here = (self.turn, self.step);
        loop_key(step).or_else(|| mana_key(step)).is_some_and(|key| self.loops.exhausted.iter().any(|(t, s, k)| (*t, *s) == here && *k == key))
    }

    /// 这张牌上被循环兜底拦下的动作（本来合法、这一圈本步骤里做满了）：界面照样列出来，划线变灰、写明缘由，不让它悄悄消失。
    pub fn loop_capped_actions_of_card(&self, player: PlayerId, card: ObjectId) -> Vec<Action> {
        if !self.loops_capped_here() {
            return vec![];
        }
        self.listed_actions_of(player, &|c| c == card)
            .into_iter()
            .filter(|a| matches!(a, Action::PlayLand { card: c, .. } | Action::Cast { card: c, .. } | Action::Activate { source: c, .. } if *c == card))
            .filter(|a| self.loops_blocked(player, a))
            .collect()
    }

    /// 本步骤里有动作被循环兜底拦下的牌（[`Game::loop_capped_actions_of_card`] 非空的那些）。
    pub fn loop_capped_cards(&self, player: PlayerId) -> Vec<ObjectId> {
        if !self.loops_capped_here() {
            return vec![];
        }
        let mut out: Vec<ObjectId> = vec![];
        for a in self.listed_actions_of(player, &|_| true) {
            let (Action::PlayLand { card: c, .. } | Action::Cast { card: c, .. } | Action::Activate { source: c, .. }) = &a else { continue };
            if !out.contains(c) && self.loops_blocked(player, &a) {
                out.push(*c);
            }
        }
        out
    }

    /// 动作按角色录成模板（对象编号换成角色表下标）。
    fn loops_template(&self, player: PlayerId, action: &Action) -> Option<Step1> {
        let mut roles = Vec::new();
        let template = map_ids(action, &mut |id| {
            let role = self.role_of(id)?;
            let i = roles.iter().position(|r| *r == role).unwrap_or_else(|| {
                roles.push(role);
                roles.len() - 1
            });
            Some(ObjectId(i as u32))
        })?;
        Some(Step1 { player, action: template, roles })
    }

    /// 回答「这一圈再重复几次」。
    pub(crate) fn loops_answer(&mut self, n: i32) {
        // 只让过的触发连锁：问的时候正停在圈里最后一轮的开头，这一轮先放完（不算在 n 圈里）
        if let Some(body) = self.loops.chain_offered.take() {
            if n <= 0 {
                self.loops.chain_declined.push(rotation(&body.iter().map(|l| l.key).collect::<Vec<_>>()));
            } else {
                // 停在最后一轮的开头，这一轮的答法已经答过了
                let last = body.len() - 1;
                let at = body[last].answers.len();
                self.loops.chain_replay = Some((body, n.min(LOOP_MAX) + 1, last, at));
            }
            return;
        }
        let Some(segment) = self.loops.offered.take() else { return };
        if n <= 0 {
            self.loops.declined.push(segment);
            return;
        }
        self.loops.replay = Some((segment, n.min(LOOP_MAX), 0));
    }

    /// 照录下的那一圈接着放，直到放完、对不上或者又要人回答别的问题。
    fn loops_replay(&mut self, events: &mut Vec<Event>) {
        while let Some((segment, left, pos)) = self.loops.replay.clone() {
            let _ = pos;
            if left <= 0 || self.game_over.is_some() {
                self.loops.replay = None;
                return;
            }
            // 随圈变的问题不在录下的圈里：照最近一次的答法代答，答不了就停在这儿等人答（答完 loops_after 接着放）
            // 录的、比的都是按规则该谁答（loops_record）；交给引擎时用替他点的那位（操控对手的回合）
            let pending = self.pending_raw();
            let decider = self.pending().player();
            if let Some(key) = flexible(&pending) {
                let Some(action) = self.loops_flex_answer(&key, &pending) else { return };
                if self.submit(decider.unwrap_or(key.player), action).map(|ev| events.extend(ev)).is_err() {
                    self.loops.replay = None;
                    return;
                }
                continue;
            }
            let Some(step) = segment.get(pos) else {
                self.loops.replay = None;
                return;
            };
            // 兜底做满了：停在整圈上。圈里哪一步已经不让做，这一圈就不起头：
            // 不然先点了法术力、再起动重置时被拦，生物白白横置着停在半圈
            if pos == 0 && segment.iter().any(|s| self.loops_step_exhausted(s)) {
                self.loops.replay = None;
                return;
            }
            // 这一圈做满了：停在整圈上，重放途中补做的那几步不算「又做过」（接下来单做圈里哪个动作都行）
            let here = (self.turn, self.step);
            if let Some(x) = (pos == 0).then(|| self.loops.spent.iter_mut().find(|x| (x.turn, x.step) == here && x.body.iter().all(|b| segment.contains(b)))).flatten() {
                x.done.iter_mut().for_each(|d| *d = false);
                self.loops.replay = None;
                return;
            }
            let action = (pending.player() == Some(step.player)).then(|| self.loops_resolve(step)).flatten();
            let Some(action) = action else {
                self.loops.replay = None;
                return;
            };
            let next = if pos + 1 >= segment.len() { (left - 1, 0) } else { (left, pos + 1) };
            let player = decider.unwrap_or(step.player);
            self.loops.replay = Some((segment, next.0, next.1));
            // 每一步照常走 submit（备份、推进、记录）；不合法就停
            match self.submit(player, action) {
                Ok(ev) => events.extend(ev),
                Err(_) => {
                    self.loops.replay = None;
                    return;
                }
            }
        }
    }

    /// 随圈变的问题照最近一次的答法：选项按位置（选项一模一样才算同一个问题），排序按位置把这次的牌放进同样的堆。
    fn loops_flex_answer(&self, key: &FlexKey, pending: &Decision) -> Option<Action> {
        let (_, _, _, answer) = self.loops.flex.iter().find(|(t, s, k, _)| (*t, *s) == (self.turn, self.step) && k == key)?;
        match (answer, pending) {
            (FlexAnswer::Picks(picks), Decision::PickOptions { .. }) => Some(Action::PickOptions { picks: picks.clone() }),
            (FlexAnswer::Piles(piles), Decision::Arrange { cards, .. }) => {
                Some(Action::Arrange { piles: piles.iter().map(|p| p.iter().map(|&i| cards.get(i).copied()).collect::<Option<Vec<_>>>()).collect::<Option<_>>()? })
            }
            _ => None,
        }
    }

    /// 录下的一步 → 当前局面里的具体动作。
    fn loops_resolve(&self, step: &Step1) -> Option<Action> {
        let ids: Vec<ObjectId> = step.roles.iter().map(|r| self.find_role(r)).collect::<Option<_>>()?;
        map_ids(&step.action, &mut |i| ids.get(i.0 as usize).copied())
    }

    /// 和 `id` 同区的对象（只扫那一个区的列表，不扫全部历史对象：AI 推演里每次提交都要录）
    fn zone_members(&self, zone: Zone) -> Vec<ObjectId> {
        match zone {
            Zone::Battlefield => self.battlefield.clone(),
            Zone::Stack => self.stack.iter().filter_map(|s| s.card).collect(),
            Zone::Hand => self.players.iter().flat_map(|p| p.hand.iter().copied()).collect(),
            Zone::Graveyard => self.players.iter().flat_map(|p| p.graveyard.iter().copied()).collect(),
            Zone::Exile => self.players.iter().flat_map(|p| p.exile.iter().copied()).collect(),
            Zone::Library => self.players.iter().flat_map(|p| p.library.iter().copied()).collect(),
            Zone::Sideboard => self.players.iter().flat_map(|p| p.sideboard.iter().copied()).collect(),
            Zone::Command | Zone::Gone | Zone::PhasedOut => self.objects.iter().filter(|o| o.zone == zone).map(|o| o.id).collect(),
        }
    }

    fn role_of(&self, id: ObjectId) -> Option<Role> {
        let o = self.objects.get(id.index())?;
        if o.zone == Zone::Gone {
            return None;
        }
        let rank = self
            .zone_members(o.zone)
            .into_iter()
            .filter(|&x| x > id && { let y = self.obj(x); y.controller == o.controller && y.tapped == o.tapped && y.token == o.token && y.def.name == o.def.name })
            .count();
        Some(Role { name: o.def.name.clone(), zone: o.zone, controller: o.controller, tapped: o.tapped, token: o.token, rank })
    }

    fn find_role(&self, r: &Role) -> Option<ObjectId> {
        let mut same: Vec<ObjectId> = self
            .zone_members(r.zone)
            .into_iter()
            .filter(|&x| { let y = self.obj(x); y.zone == r.zone && y.controller == r.controller && y.tapped == r.tapped && y.token == r.token && y.def.name == r.name })
            .collect();
        same.sort_unstable_by(|a, b| b.cmp(a));
        same.get(r.rank).copied()
    }
}

/// 一步的粗认（让过、点法术力不算）。
fn loop_key(s: &Step1) -> Option<LoopKey> {
    let (kind, obj, index) = match &s.action {
        Action::PlayLand { card, .. } => (0, *card, 0),
        Action::Cast { card, .. } => (1, *card, 0),
        Action::Activate { source, index, .. } => (2, *source, *index),
        _ => return None,
    };
    let r = s.roles.get(obj.0 as usize)?;
    Some(LoopKey { player: s.player, kind, name: r.name.clone(), zone: r.zone, controller: r.controller, index })
}

/// 只靠法术力异能转的圈的粗认：点的是哪张牌的哪个法术力异能。
fn mana_key(s: &Step1) -> Option<LoopKey> {
    let (Action::ActivateMana { source, index, .. } | Action::ActivateManaPool { source, index, .. }) = &s.action else { return None };
    let r = s.roles.get(source.0 as usize)?;
    Some(LoopKey { player: s.player, kind: 3, name: r.name.clone(), zone: r.zone, controller: r.controller, index: *index })
}

/// 最近 k 段和再往前的两个 k 段一样（k＝1..MAX_PERIOD）：同样一轮做了三遍，拼成一圈。
fn repeated(h: &[Vec<Step1>]) -> Option<Vec<Step1>> {
    (1..=MAX_PERIOD).find_map(|k| {
        if h.len() < SHORTCUT_AFTER * k {
            return None;
        }
        let last = &h[h.len() - k..];
        let same = (1..SHORTCUT_AFTER).all(|r| &h[h.len() - (r + 1) * k..h.len() - r * k] == last);
        same.then(|| last.concat())
    })
}

/// 一圈的标准写法（转到字典序最小的那一种）：同一圈从哪一轮数起都认成同一个
fn rotation(b: &[u64]) -> Vec<u64> {
    (0..b.len()).map(|i| [&b[i..], &b[..i]].concat()).min().unwrap_or_default()
}

/// 一个异能的内容哈希（照它的调试写法，直接喂进哈希器、不另拼字符串）。
fn ability_shape(a: &crate::card::Ability) -> u64 {
    use std::fmt::Write;
    use std::hash::Hasher;
    struct Sink(std::collections::hash_map::DefaultHasher);
    impl Write for Sink {
        fn write_str(&mut self, s: &str) -> std::fmt::Result {
            self.0.write(s.as_bytes());
            Ok(())
        }
    }
    let mut sink = Sink(std::collections::hash_map::DefaultHasher::new());
    let _ = write!(sink, "{a:?}");
    sink.0.finish()
}

fn counter_key(k: &crate::card::CounterKind) -> &str {
    match k {
        crate::card::CounterKind::P1P1 => "+1/+1",
        crate::card::CounterKind::M1M1 => "-1/-1",
        crate::card::CounterKind::Named(n) => n,
    }
}

/// 一段开头时的堆叠：（几项，哈希）
type Base = (usize, u64);
/// 一个优先权时刻：谁拿优先权、回合、步骤、堆叠
type Anchor = (PlayerId, u32, Step, Base);
/// 内圈的记号：时刻、上次到这儿时段里录到第几步、每回又回到这儿时中间那一截
type Mark = (Anchor, usize, Vec<Vec<Step1>>);

/// `b` 是不是 `a` 换了个起点（同一圈从中间数起）
fn is_rotation(a: &[Step1], b: &[Step1]) -> bool {
    a.len() == b.len() && (0..a.len().max(1)).any(|i| a[i..].iter().chain(&a[..i]).eq(b.iter()))
}

/// `loops_record` 的结果（不让外面看到 Step1 的细节）
#[derive(Clone, Debug)]
pub(crate) struct Step1Rec(Option<Step1>, Option<Purpose>);

fn map_target(t: &Target, f: &mut impl FnMut(ObjectId) -> Option<ObjectId>) -> Option<Target> {
    Some(match t {
        Target::Object(o) => Target::Object(f(*o)?),
        Target::Player(p) => Target::Player(*p),
    })
}

fn map_vec(v: &[ObjectId], f: &mut impl FnMut(ObjectId) -> Option<ObjectId>) -> Option<Vec<ObjectId>> {
    v.iter().map(|&o| f(o)).collect()
}

fn map_choices(c: &Choices, f: &mut impl FnMut(ObjectId) -> Option<ObjectId>) -> Option<Choices> {
    let mut out = c.clone();
    out.targets = c.targets.iter().map(|slot| slot.iter().map(|t| map_target(t, f)).collect::<Option<Vec<_>>>()).collect::<Option<_>>()?;
    out.sacrifice = map_vec(&c.sacrifice, f)?;
    out.discard = map_vec(&c.discard, f)?;
    out.cost_picks = c.cost_picks.iter().map(|v| map_vec(v, f)).collect::<Option<_>>()?;
    out.tap = map_vec(&c.tap, f)?;
    out.splice = map_vec(&c.splice, f)?;
    out.permit = match c.permit {
        Some(p) => Some(f(p)?),
        None => None,
    };
    Some(out)
}

/// 把动作里出现的每个对象编号过一遍 `f`（换成角色下标，或从角色换回当前编号）。
fn map_ids(a: &Action, f: &mut impl FnMut(ObjectId) -> Option<ObjectId>) -> Option<Action> {
    Some(match a {
        Action::Pass => Action::Pass,
        Action::PlayLand { card, back } => Action::PlayLand { card: f(*card)?, back: *back },
        Action::Cast { card, choices } => Action::Cast { card: f(*card)?, choices: map_choices(choices, f)? },
        Action::Activate { source, index, choices } => Action::Activate { source: f(*source)?, index: *index, choices: map_choices(choices, f)? },
        Action::ActivateMana { source, index, color } => Action::ActivateMana { source: f(*source)?, index: *index, color: *color },
        Action::ActivateManaPool { source, index, color, pool_picks } => Action::ActivateManaPool { source: f(*source)?, index: *index, color: *color, pool_picks: pool_picks.clone() },
        Action::DeclareAttackers { attackers } => {
            Action::DeclareAttackers { attackers: attackers.iter().map(|(o, t)| Some((f(*o)?, map_target(t, f)?))).collect::<Option<_>>()? }
        }
        Action::DeclareBlockers { blocks } => Action::DeclareBlockers { blocks: blocks.iter().map(|(b, a)| Some((f(*b)?, f(*a)?))).collect::<Option<_>>()? },
        Action::PickCards { cards } => Action::PickCards { cards: map_vec(cards, f)? },
        Action::PickTargets { targets } => Action::PickTargets { targets: targets.iter().map(|t| map_target(t, f)).collect::<Option<_>>()? },
        Action::PickOptions { picks } => Action::PickOptions { picks: picks.clone() },
        Action::PickNumber { n } => Action::PickNumber { n: *n },
        Action::Arrange { piles } => Action::Arrange { piles: piles.iter().map(|p| map_vec(p, f)).collect::<Option<_>>()? },
        Action::Allocate { amounts } => Action::Allocate { amounts: amounts.clone() },
        Action::NameCard { name } => Action::NameCard { name: name.clone() },
        Action::Mulligan { keep, bottom } => Action::Mulligan { keep: *keep, bottom: map_vec(bottom, f)? },
        Action::MulliganExile { card } => Action::MulliganExile { card: f(*card)? },
    })
}
