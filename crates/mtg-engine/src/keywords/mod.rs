//! 关键字（702）在规则层的实现：关键字带出来的触发、起动、替代施放方式、战斗与伤害上的效果，
//! 以及它们用到的局面状态。编译层的定义在 card::keyword 与 card::ext。

pub(crate) mod abilities;
pub(crate) mod abilities_more;
pub(crate) mod alt_more;
pub(crate) mod assist;
pub(crate) mod banding;
pub(crate) mod cast;
pub(crate) mod cast_more;
/// 搜寻牌库途中施放（Panglacial Wurm）
pub(crate) mod cast_while_searching;
pub(crate) mod combat_rules;
pub(crate) mod companion;
pub(crate) mod copies;
pub(crate) mod designations;
pub(crate) mod enlist;
/// 掷骰后改点（Un 系列：Night Shift of the Living Dead、Xenosquirrels）
pub(crate) mod dice_modify;
/// 太空雕塑家与扇区（Un 系列：Space Beleren）
pub(crate) mod sectors;
/// 值到用时才定的关键字落地（变量数量、所选类别、按颜色的保护、共有关键字）
pub(crate) mod dynamic;
pub(crate) mod effects;
pub(crate) mod etb_more;
pub(crate) mod kw_values;
pub(crate) mod merge;
pub(crate) mod misc_more;
pub(crate) mod statics;
pub(crate) mod triggers;
pub(crate) mod turn;



pub use crate::keywords::triggers::keyword_token_scripts;

use std::collections::BTreeMap;

use serde::Serialize;

use crate::decision::AltCast;
use crate::ids::{ObjectId, PlayerId};

pub use crate::keywords::cast::CastWindow;
pub use crate::keywords::merge::MergedCard;
pub(crate) use crate::replacement::ReplQuery;
pub(crate) use crate::keywords::effects::{is_cycling, special_action};

/// 对象身上关键字这一块要记的状态。换区即新对象（400.7），这些都跟着清零：
/// 需要带到战场上的（以什么方式施放的）由施放、结算那里显式抄过去。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ObjExt {
    /// 已驾驭（无限宝石的 ∞ 异能起作用）
    pub harnessed: bool,
    /// 下一个重置步骤不重置（操练、「不重置」效果）
    pub skip_untap: bool,
    /// 施放时付了可选费用
    pub optional_paid: bool,
    /// 施放时付了买回
    pub buyback: bool,
    /// 用哪种替代费用施放的（冲锋、闪击、脱逃……），进战场后也记着
    pub alt: Option<AltCast>,
    /// 回响还没付（进场后的第一个维持要问）
    pub echo_pending: bool,
    /// 在哪一回合被预示（702.143：预示的那回合不能施放）
    pub foretold_turn: Option<u32>,
    /// 由效果预示、预示费用是法术力费用减 {2}（没有预示异能的牌也能这样施放）
    pub foretold_by_effect: bool,
    /// 延缓中（放逐区里带时间指示物）
    pub suspended: bool,
    /// 延缓施放出来的生物有敏捷（702.62a）
    pub suspend_haste: bool,
    /// 已声名
    pub renowned: bool,
    /// 这张牌在堆叠上时的编号（结界守护要反击「那个」咒语或异能）
    pub stack_serial: u64,
    /// 在哪一回合被谋划（之后的回合才能免费施放）
    pub plotted_turn: Option<u32>,
    /// 作为咒语时是从哪个区施放的（复卷只管从手施放的）
    pub cast_from: Option<crate::state::Zone>,
    /// 发掘回来的：离场时改为放逐
    pub unearthed: bool,
    /// 不是起始套牌里的牌（召现、从牌册轮抓来的、备牌里拿来的）；跟着这张牌换区（state::move_card_raw）
    pub outsider: bool,
    /// 复卷放逐的：你下个维持开始时可以免费施放
    pub rebound: bool,
    /// 施放时付了哪些关键字的附加费用（按 [`paid`] 里的位记）
    pub kw_paid: u16,
    /// 可重复的附加费用付了几次（多重增幅、复制、班组）
    pub times: u32,
    /// 赠礼许给了谁
    pub gift_to: Option<PlayerId>,
    /// 施放时付了哪几种颜色的法术力（日光，按 Color::index 记位）、一共付了几点（递增）
    pub colors_spent: u8,
    pub mana_spent: u16,
    /// 下一个结束步骤开始时要对它做的事：冲锋回手、闪击牺牲、跃迁与发掘放逐、动员与再演的衍生物牺牲。
    /// 这是延迟触发（603.7c），只触发一次：进场（或结算）时记上，触发那一下就清掉（collect_end_triggers）。
    /// 别改回「每个结束步骤看它是不是这样施放的」：触发被反击后，之后每个结束步骤都会再来一次
    pub end_due: Option<crate::card::keyword::additions::EndAction>,
    /// 那条延迟触发归谁操控：施放它（起动破坟、造出衍生物）的牌手，不跟着永久物换操控者走。
    /// 「牺牲它」只有他还操控着才牺牲得了：急袭的生物被对手夺走就留下了
    pub end_due_by: Option<PlayerId>,
    /// 战斗结束时放逐（无数的复制品）
    pub exile_end_combat: bool,
    /// 战斗结束时牺牲（衰朽的进攻过）
    pub sac_end_combat: bool,
    /// 结缘结对的另一方（双方都记着；是否还算结对见 Game::paired_with）
    pub paired: Option<ObjectId>,
    /// 跃迁放逐的回合（之后的回合可以从放逐区施放）
    pub warped_turn: Option<u32>,
    /// 施放时用生命付了几个菲瑞克西亚符号（完化）
    pub phyrexian_life: u8,
    /// 下个清除步骤开始时牺牲（当闪现施放的）
    pub sac_at_cleanup: bool,
    /// 潜行施放的生物进场后进攻谁
    pub sneak_defender: Option<crate::state::Target>,
    /// 太空雕塑家分到的扇区（0 阿尔法、1 贝塔、2 伽马），见 keywords/sectors.rs
    pub sector: Option<u8>,
    /// 这个永久物的异能选过的扇区
    pub chosen_sector: Option<u8>,
    /// 在哪一回合被驭乘
    pub saddled_turn: Option<u32>,
    /// 这一回合能攻击就必须攻击（再演的复制品）
    pub must_attack_turn: Option<u32>,
    /// 已预备（可以施放它那张咒语的复制品）
    pub prepared: bool,
    /// 这个萦绕的瞬间／法术结算了（离开堆叠进坟场时萦绕）
    pub haunt_resolved: bool,
    /// 作为咒语时效果给了日光（「它获得日光」），进场时照日光放指示物
    pub sunburst: bool,
    /// 作为咒语时效果给了吞噬 n（Jund），进场时照吞噬问
    pub devour_granted: Option<u32>,
}

/// 本回合一个生物对牌手造成的战斗伤害（跑酷、潜伏看它）。
#[derive(Clone, Debug)]
pub struct Hit {
    pub player: PlayerId,
    pub types: Vec<String>,
    pub changeling: bool,
    pub assassin: bool,
}

/// [`ObjExt::kw_paid`] 的各位。
pub mod paid {
    pub const ENTWINE: u16 = 1;
    pub const OFFSPRING: u16 = 1 << 1;
    pub const BARGAIN: u16 = 1 << 2;
    pub const CASUALTY: u16 = 1 << 3;
    pub const GIFT: u16 = 1 << 4;
    pub const CONSPIRE: u16 = 1 << 5;
    pub const TEAMWORK: u16 = 1 << 6;
    /// 贡品给了
    pub const TRIBUTE: u16 = 1 << 7;
    /// 多付了费用当闪现施放
    pub const FLASH: u16 = 1 << 8;
    /// 付了第一个、第二个增幅费用
    pub const KICKER1: u16 = 1 << 9;
    pub const KICKER2: u16 = 1 << 10;
    /// 付了几次的可重复费用是复制（Replicate）：赋予只在手上等区生效（Hugh, First of Many），上了堆叠就看不到关键字了
    pub const REPLICATE: u16 = 1 << 11;
}

/// 局面里关键字这一块的状态。
#[derive(Clone, Debug, Default)]
pub struct KwState {
    /// 重置步骤里等着按所选类别重置的永久物（Storage Matrix）
    pub untap_type_held: Vec<ObjectId>,
    /// 结算中途正在进行的费用闸门
    pub gate: Option<GateRun>,
    /// 正在问「付不付」的那笔费用：(问谁, 来源, 费用)，界面把费用写进问题（[`Game::pay_question_cost`]）
    pub gate_ask: Option<(PlayerId, ObjectId, crate::card::Cost)>,
    /// 闸门正在为施放这个咒语付费（结算中施放）：付费时认它的召集、即兴、掘穴，以及只能用于这类咒语的法术力
    pub gate_spell: Option<ObjectId>,
    /// 堆叠上的咒语 → 连结到它上面的牌（「与连结到那个咒语上的牌同名」）
    pub spliced: BTreeMap<ObjectId, Vec<ObjectId>>,
    /// 施放窗口（疯狂、延缓……）：此刻这位牌手可以施放这张牌，或让过放弃
    pub cast_window: Option<CastWindow>,
    /// 这份局面是「按施放的那一面看」的试算视图（[`Game::cast_view`]）：这张牌已经换成了施放的那一面
    pub cast_view: Option<ObjectId>,
    /// 本回合各触发（来源, 第几条）已经触发的次数
    pub trigger_counts: BTreeMap<(ObjectId, usize), u32>,
    /// 本回合每位牌手施放过的咒语数
    pub spells_cast: BTreeMap<PlayerId, u32>,
    /// 等着问的「你可以不重置」（牌手, 永久物）
    pub may_not_untap: Vec<ObjectId>,
    /// 本回合每位牌手失去的生命（奇观、流血……）
    pub life_lost: BTreeMap<PlayerId, i32>,
    /// 本回合受过伤害的牌手（嗜血）
    pub damaged_players: Vec<PlayerId>,
    /// 本回合每位牌手抓过的牌数（奇迹）
    pub draws: BTreeMap<PlayerId, u32>,
    /// 攒着的一批事件（伤害、换区、弃牌），run() 每一轮发一次「一批」事件
    pub batch: Vec<crate::events::Event>,
    /// 这一批换区的起因（第一件换区发生时正在做的咒语或异能）：批量事件到 run() 才发，那时结算可能已经结束
    pub batch_cause: Option<crate::state::Cause>,
    /// 受影响方选的替代效果顺序（来源），只管当前这个节点（616.1）
    pub repl_order: Option<Vec<ObjectId>>,
    /// 这次战斗「能挡就必须挡」的（阻挡者, 进攻者）（挑衅）
    pub must_block: Vec<(ObjectId, ObjectId)>,
    /// 本回合弃过的牌（坟场里的对象，乱斗）
    pub discarded_turn: Vec<ObjectId>,
    /// 本回合对牌手造成过战斗伤害的生物
    pub hits: Vec<Hit>,
    /// 备法咒语的复制品 → 它的来源永久物（722.3）。复制品待在主人的放逐区，但不是牌（205.2c）：
    /// 不进放逐区的牌列表，数牌、挑牌都碰不到它（crate::keywords::designations）
    pub prepared_copies: BTreeMap<ObjectId, ObjectId>,
    /// 施放上堆叠的备法复制品 → 施放时它的来源永久物：界面拿来借卡图（同一个咒语可以来自不同的永久物）。离开堆叠就清掉
    pub prepared_cast_from: BTreeMap<ObjectId, ObjectId>,
    /// 有城市的祝福、有不朽传说的牌手
    pub blessed: Vec<PlayerId>,
    pub enduring: Vec<PlayerId>,
    /// 衍生复制品 → 造出它的那张牌（复制效果的来源；Forge 的 cloneOrigin，「Cloned」认的就是它）
    pub clone_origin: BTreeMap<ObjectId, ObjectId>,
    /// 这一批衍生物（同一个效果一次产生的）里已经套过的「另外再产生……」：(来源, 第几条, 给谁)。
    /// 一次产生几种衍生物（复制几个永久物）是同一件事，只多给一次（crate::replacement）
    pub token_extra_done: Vec<(ObjectId, usize, PlayerId)>,
    /// 衍生复制品照着谁的样子，名字又不是那张牌的（[`Game::copy_look`]）
    pub token_look: BTreeMap<ObjectId, String>,
    /// 战场满了、衍生物没造出来的那一步（回合、步骤）：每步只发一次 [`crate::events::Event::TokenCapReached`]
    pub token_cap_noted: Option<(u32, crate::state::Step)>,
    /// 突变合成的永久物里的牌（最上面的在前）
    pub merged: BTreeMap<ObjectId, Vec<crate::keywords::merge::MergedCard>>,
    /// 合成永久物换区后：跟着对象走的那张牌的新对象 → 其余各张牌的新对象（「那张牌」指的是它们全部）
    pub split_parts: BTreeMap<ObjectId, Vec<ObjectId>>,
    /// 开局还没问起手牌效果的牌手
    pub opening_queue: Vec<PlayerId>,
    /// 起手牌效果里要问人的：(那张牌, 用它的牌手, 效果)，逐个照结算的办法做完（宝石洞窟放逐一张手牌）
    pub opening_pending: Vec<(ObjectId, PlayerId, crate::card::ability::Ability)>,
    /// 正在结算的是起手牌效果：结算完接着问下一位，不给优先权
    pub opening_active: bool,
    /// 开局洗牌之前、还在做「从牌库里展示」的效果：起手张数（做完再洗牌抓起手）
    pub opening_deck: Option<usize>,
    /// 开局还没问要不要展示行侣的牌手，与问完之后要抓的起手张数（crate::keywords::companion）
    pub companion_queue: Vec<PlayerId>,
    pub companion_hand: Option<usize>,
    /// 定先后手之前已经问过行侣了（比赛层先问，`start` 时不再问）
    pub companions_asked: bool,
    /// 这一局还没开始、正在定先后手之前问行侣：引擎不往下推进
    pub pregame: bool,
    /// 开局抓起手、调度到第 1 回合真正开始之前（103.8：起手不在任何回合里）；「每回合至多抓 N 张」此时不限
    pub dealing: bool,
    /// 各牌手展示了、还在命令区等着拿上手的行侣
    pub companions: BTreeMap<PlayerId, ObjectId>,
    /// 构筑的最少套牌张数（悠里翁要比它多二十张）；None＝按 60 算。由游戏模式定
    pub min_deck: Option<usize>,
    /// 编码：(放逐区的牌, 它编码在上面的生物)；结算中选好、还没放逐的
    pub encoded: Vec<(ObjectId, ObjectId)>,
    pub cipher_pending: Vec<(ObjectId, ObjectId)>,
    /// 萦绕：(放逐区的牌, 它萦绕的生物)
    pub haunting: Vec<(ObjectId, ObjectId)>,
    /// 史诗记下的咒语
    pub epic: Vec<crate::keywords::misc_more::EpicSpell>,
    /// 范式：(牌手, 放逐区里那张牌)
    pub paradigms: Vec<(PlayerId, ObjectId)>,
    /// 战斗伤害一起造成时攒下的系命：(来源, 它的操控者, 点数)。同一来源算一次得生命（119.9），造成完再一起得
    pub lifelink_batch: Option<Vec<(ObjectId, PlayerId, i32)>>,
    /// 本回合每位牌手受到的伤害（嗜血 X）
    pub damage_to: BTreeMap<PlayerId, i32>,
    /// 结队：这次战斗组成的队、还要问的结队生物、正在问的那个
    pub bands: Vec<Vec<ObjectId>>,
    pub band_queue: Vec<ObjectId>,
    /// 宣告进攻时等着问征召的进攻者，正在问的那个，和宣告的整批进攻
    pub enlist_queue: Vec<ObjectId>,
    /// Raging River：进攻生物 → 它能被阻挡的（没有飞行的）生物；战斗结束清掉
    pub river: BTreeMap<ObjectId, Vec<ObjectId>>,
    /// Raging River 分堆过程中：每位防御牌手的「左」堆、全部没有飞行的生物
    pub river_left: BTreeMap<PlayerId, Vec<ObjectId>>,
    pub river_all: BTreeMap<PlayerId, Vec<ObjectId>>,
    pub enlist_current: Option<ObjectId>,
    /// 进攻者征召了哪个生物（征召触发的 TriggeredEnlisted）
    pub enlisted_with: std::collections::BTreeMap<ObjectId, ObjectId>,
    /// 正在发「驻站了」事件时，为它横置的那个生物
    pub stationed_by: Option<ObjectId>,
    pub enlist_attackers: Vec<(ObjectId, crate::state::Target)>,
    pub band_current: Option<ObjectId>,
    /// 等人分配的战斗伤害
    pub pending_combat: Option<crate::keywords::banding::PendingCombat>,
    /// 这次搜寻前面已经插过「搜寻途中施放」（重来的那次不再插，crate::keywords::cast_while_searching）
    pub search_offered: bool,
    /// 这一轮战斗伤害里要由人分配的（多阻挡、践踏有余量、一个阻挡者挡几个进攻者），combat_damage 攒好交给 banding_allocations
    pub combat_reqs: Vec<crate::keywords::banding::AllocReq>,
    /// 等协助的牌手回答的施放；协助的牌手答应付的点数（施放那一刻用）
    pub pending_assist: Option<(PlayerId, ObjectId, crate::decision::Choices)>,
    pub assist_paid: Option<u32>,
    /// 协助的牌手这次要付的：(他, 费用, 方案)，施放付费那一刻替他付（601.2h）
    pub assist_pay: Option<(PlayerId, crate::mana::ManaCost, crate::casting::costs::Payment)>,
    /// 正在做的特殊动作的 X（延缓 X）
    pub special_x: u32,
    /// 最近一次「结算中途付 {X}」选的 X（结算中施放的咒语带上它）
    pub last_gate_x: u32,
    /// 忍术：付费时移回手上的那个进攻生物原本在攻击的对象，按忍者的牌记（702.49c）
    pub ninja_defender: BTreeMap<ObjectId, crate::state::Target>,
    /// 费用、法术力这一块的状态（crate::casting::variable_costs）
    pub cost: crate::casting::variable_costs::CostState,
    /// 正在做防腐的衍生物（它进场时的复制效果看这个，effects/objects）
    pub embalming: bool,
    /// 掷骰后改点：正在问的那一轮，以及每个改点永久物本回合用了几次（keywords/dice_modify.rs）
    pub die_mod: Option<crate::keywords::dice_modify::DieModRun>,
    pub die_mod_uses: BTreeMap<ObjectId, (u32, u32)>,
    /// 正在问哪个生物分到哪个扇区（状态动作，keywords/sectors.rs）
    pub sector_asking: Option<ObjectId>,
}

impl KwState {
    /// 新回合：清掉「本回合」的统计。
    pub fn new_turn(&mut self) {
        self.trigger_counts.clear();
        self.spells_cast.clear();
        self.life_lost.clear();
        self.damaged_players.clear();
        self.draws.clear();
        self.discarded_turn.clear();
        self.hits.clear();
        self.damage_to.clear();
        self.cost.mana_uses.clear();
        self.cost.riders.clear();
    }
}

/// 一道费用闸门跑到哪了。
#[derive(Clone, Debug, Default)]
pub struct GateRun {
    pub payers: Vec<PlayerId>,
    pub idx: usize,
    /// 当前付费者答了「付」
    pub confirmed: bool,
    /// 已经挑好的牌（每个挑牌项一组）
    pub picks: Vec<Vec<ObjectId>>,
    pub x: u32,
    pub paid: bool,
    /// X 要付的时候选、而且已经选好了
    pub x_chosen: bool,
    /// 搜集证据挑了一部分、法术力值还不够：先记下，接着问剩下的
    pub partial: Vec<ObjectId>,
    /// 结算中施放带掘穴的咒语时，牌手手动挑出来抵扣通用法术力的坟场牌
    pub delve: Option<Vec<ObjectId>>,
}
