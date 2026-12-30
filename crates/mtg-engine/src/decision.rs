//! 玩家交互的唯一出口。
//!
//! 引擎要人做的一切决定都是 [`Decision`]，回答都是 [`Action`]，而且只有下面这十一种模式：
//!
//! | 模式 | 问什么 | 回答 |
//! |---|---|---|
//! | `Priority` | 有优先权，做什么（合法动作见 `legal_actions`） | 让过／下地／施放／起动／产法术力 |
//! | `DeclareAttackers` | 哪些生物攻击谁 | `DeclareAttackers` |
//! | `DeclareBlockers` | 哪些生物挡谁 | `DeclareBlockers` |
//! | `PickCards` | 从一组牌里选几张 | `PickCards` |
//! | `PickTargets` | 从一组目标（牌或牌手）里选几个 | `PickTargets` |
//! | `PickOptions` | 从一组选项里选几项（是否、颜色、模式、类别、牌手……） | `PickOptions`（选项下标） |
//! | `PickNumber` | 选一个数 | `PickNumber` |
//! | `Arrange` | 把几张牌分进几堆并排好顺序（占卜、刺探、排序） | `Arrange` |
//! | `Allocate` | 把一个总数分给几个目标（战斗伤害、分配指示物） | `Allocate` |
//! | `NameCard` | 说出一个牌名（候选是全卡池，前端搜牌名表，不列候选、不加载脚本） | `NameCard` |
//! | `Mulligan` | 起手留不留；留的话哪几张放到牌库底（伦敦调度，103.5） | `Mulligan` |
//!
//! 每个问题都带一个 [`Purpose`]（为了什么）。新规则只许复用这十一种模式、在 `Purpose` 里加用途，
//! 不许另起新的问题种类：界面样式、AI、日志、联机协议、排查都按「模式 × 用途」一一覆盖。

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::card::CardType;
use crate::ids::{ObjectId, PlayerId};
use crate::mana::Color;
use crate::state::Target;

/// 这个问题是为了什么。界面据此出提示与样式，AI 据此判断好坏，日志据此归类。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Purpose {
    /// 清除步骤弃到手牌上限
    CleanupDiscard,
    Discard,
    Sacrifice,
    /// 搜寻（牌库、手牌、坟场、放逐区、战场上选一个不取目标的）
    Search,
    /// 从看到的牌库顶牌里挑
    Dig,
    /// 传奇规则：留哪一个
    LegendKeep,
    /// 触发式异能放上堆叠时选目标
    TriggerTargets,
    /// 「你可以……」
    Optional,
    /// 产任意颜色的法术力选颜色
    ManaColor,
    /// 「加 X 点法术力，颜色任意组合」：把 X 点分给五色（Allocate，见 AllocSpec::mana）
    ManaCombination,
    Scry,
    Surveil,
    /// 探险（勘察）亮出非地：这张留在牌库顶还是进坟场（`Arrange`，堆：牌库顶、坟场）
    Explore,
    /// 同一牌手同时触发的几条异能，按什么顺序放上堆叠（603.3b）
    TriggerOrder,
    /// 几张牌以什么顺序放到牌库底（看顶挑牌剩下的……）
    LibraryOrder,
    /// 付不付这笔费用（「除非……」、结界守护、可选费用、累积维持、回响……）
    PayCost,
    /// 付费时选要放逐的牌
    CostExile,
    /// 付费时选要横置的永久物
    CostTap,
    /// 付费时选要移回手上的永久物
    CostReturn,
    /// 付费时选要展示的牌
    CostReveal,
    /// 付费时选要放上或移去指示物的永久物（凋零、移去任意指示物）
    CostCounter,
    /// 付费时选要移到别的区的牌（放回牌库、放逐区的牌进坟场）
    CostMove,
    /// 付费时选要重置的永久物
    CostUntap,
    /// 付费时选要从来源身上解下的装备
    CostUnattach,
    /// 付费时选一张牌（「作为附加费用，选择一个你操控的生物或……」）
    CostChoose,
    /// 付费时选要得到操控权的永久物
    CostGainControl,
    /// 进攻、阻挡的附加费用：选要牺牲、移回、横置的永久物
    CombatCost,
    /// 重置步骤里「最多重置 n 个」：选要重置的
    UntapLimited,
    /// 宣告进攻时的征召：选要横置的另一个生物（可以不选）
    Enlist,
    /// 重置步骤里「选一种类别、只重置那一类」（Storage Matrix）：选类别
    UntapType,
    /// 可以施放这张牌（疯狂、预示、延缓等施放窗口）；让过就是不施放
    CastWindow,
    /// 多个替代效果都要改同一件事：受影响的一方选先套用哪个（616.1）
    ReplacementOrder,
    /// 重置步骤里「你可以选择不重置」的永久物：选要保持横置的
    KeepTapped,
    /// 组装／重新组装奇械：选择放进哪一个曲柄槽（1–3）
    ChooseSprocket,
    /// 维持步骤或推进曲柄：选择要摇动的奇械
    CrankContraptions,
    /// 贴贴纸：选择要贴贴纸的永久物／牌
    ChooseStickerTarget,
    /// 贴贴纸：从三张贴纸页里选一张可用的贴纸
    ChooseSticker,
    /// 复制谁（克隆、复制永久物、繁衍）
    CopyChoice,
    /// 复制的咒语选新目标
    NewTargets,
    /// 把目标换成「磁石」（法术反射镜）：能换的不止一个时选换掉哪一个
    MagnetSwap,
    /// 获得哪色的保护
    ProtectionColor,
    /// 结算中施放：施放哪张、选模式、选目标
    CastCard,
    CastMode,
    CastTargets,
    /// 结算途中施放咒语（攻城战被击败后施放背面）时选目标
    SpellTargets,
    /// 预读：章节从第几章开始
    ReadAhead,
    /// 结算中选牌、选来源并记下（ChooseCard／ChooseSource）
    ChooseCard,
    ChooseSource,
    /// 选类别（生物类别、牌类别、地类别）
    ChooseType,
    ChooseColor,
    ChoosePlayer,
    /// 战役进场：选哪位对手当守护者（310.11a）
    BattleProtector,
    ChooseNumber,
    /// 说出一个牌名
    NameCard,
    /// 从几项效果里选一项（GenericChoice）
    ChooseEffect,
    /// 横置还是重置（选项 0 横置、1 重置）
    TapOrUntap,
    /// 选要亮出的牌
    Reveal,
    /// 增殖：选有指示物的永久物与牌手（`PickTargets`）
    Proliferate,
    /// 移去哪种指示物（选项是指示物种类的下标）
    CounterKind,
    /// 移去几个指示物
    CounterAmount,
    /// 集结：选一个军队
    Army,
    /// 贡品：对手决定给不给指示物（选项 0 给、1 不给）
    Tribute,
    /// 结缘：选和谁结对
    Pair,
    /// 突变：放在上面（选项 0）还是下面（选项 1）
    MutateOver,
    /// 开局：用起手牌里的哪些「如果它在你的起手牌中」
    OpeningHand,
    /// 开局：展示备牌里的哪张行侣（不选就不带行侣）
    Companion,
    /// 挖掘：用坟场里的哪张挖掘代替这次抓牌（不选就照常抓）
    Dredge,
    /// 编码：编码到哪个生物上
    Cipher,
    /// 结队：和这个进攻生物组成一队的
    Band,
    /// 分配战斗伤害（结队让别人来分配时）
    CombatDamage,
    /// 协助：替施放者付几点通用法术力
    Assist,
    /// 指挥官进了坟场或放逐区：放回命令区吗（903.9a）
    CommandZone,
    /// 投票：投给哪个选项
    Vote,
    /// 比点：选对手、亮出的牌放顶还是放底
    Clash,
    /// 冒险：进哪个地城
    ChooseDungeon,
    /// 冒险：走哪个房间
    DungeonRoom,
    /// 魔戒诱惑：选持有者
    RingBearer,
    /// 时空竞逐：翻出的几张时空里选一张放回时空套牌顶（跨时空通道）
    PlanarTop,
    /// 时空竞逐：时空套牌顶这张放不放到底（选中＝放底，无限阶梯）
    PlanarBottom,
    // 效果长尾（crate::effects::extra）
    /// 分配伤害（601.2d，结算时问）
    DivideDamage,
    /// 把防止伤害的总数分给几个目标
    DividePrevention,
    /// 选要相位离开的永久物（任意几个）
    PhaseOut,
    /// 选受到伤害的一方（不取目标）
    DamageRecipient,
    /// 分配指示物
    DivideCounters,
    /// 增援：防御力并列最小的生物里选一个
    Bolster,
    /// 模式触发放上堆叠时选模式（603.3c）
    TriggerMode,
    /// 排完牌库顶之后要不要洗牌（沉思）
    ShuffleInstead,
    /// 把牌库顶几张按任意顺序放回
    Rearrange,
    /// 放到原定的地方（是）还是另一个地方（否），如牌库顶或底
    ChooseDestination,
    /// 分成两堆：选进第一堆的牌
    SeparatePiles,
    /// 选哪一堆（选项 Mode(0) 是第一堆）
    ChoosePile,
    // 常规效果参数（crate::effects::params）
    /// 从几个关键字里选一个获得（选项是 `Opt::Keyword`）
    ChooseKeyword,
    // 选择与流程第三轮（crate::effects::flow_rare）
    /// 坚忍：放 +1/+1 指示物（选项 0）还是产生精怪衍生物（选项 1）
    Endure,
    /// 对每个……重复时排先后（选项是 `Source(对象)`，全选，点选的先后就是处理的先后）
    RepeatOrder,
    /// 学习：选备牌区的课程牌＝拿进手里，选手牌＝弃它抓一张，不选＝不做
    Learn,
    /// 加指示物（选项 0）还是减指示物（选项 1）
    AddOrRemove,
    /// 奇数（选项 0）还是偶数（选项 1）
    EvenOdd,
    /// 左（选项 0，按回合顺序的下一位）还是右（选项 1）
    Direction,
    /// 开哪扇门（选项是门的序号：0 左、1 右）
    UnlockDoor,
    /// 为一位牌手选组（朋友或敌人……，选项是组的序号）；按 AssignGroup 里牌手的顺序依次问
    AssignGroup,
    /// 从掷出的几个结果里选一个（选项 Mode 里是点数）
    DiceResult,
    /// 掷骰后改点：来源是付费改点的那个永久物，选项 Mode 里是改后的点数（加 1、减 1），不选＝不改
    DieModify,
    /// 掷骰后重掷：来源是付费重掷的那个永久物，选项 Mode 里是各颗骰子现在的点数，选中的重掷，不选＝不重掷
    DieReroll,
    /// 扇区（太空雕塑家）：选项 Mode 0 阿尔法、1 贝塔、2 伽马；来源是要分扇区的生物，或选扇区的那个永久物
    Sector,
    /// 掷两枚硬币无视一枚（Krark's Thumb）：两枚一赢一输时留哪枚。选项 Mode 0 留赢的、1 留输的
    CoinKeep,
    /// 掷硬币前猜正反面（705.2）：选项 Mode 0 猜正面、1 猜反面；来源是掷硬币的牌
    CoinCall,
    /// 改写文字：换掉哪个词（颜色或类别）
    TextFrom,
    /// 改写文字：换成哪个词
    TextTo,
    /// 竞价：出多少（等于当前最高价＝不加价）
    Bid,
    /// 循环捷径：同样一圈连做了三遍，再重复几次（0＝不用捷径，732.2a）
    LoopRepeat,
    /// 选结附物挂到哪：灵气不是施放进场（303.4f）、结算中把灵气／装备挂上去；`source` 是被挂的那张（AI 按它判敌我）
    AuraHost,
    /// 把任意数量的灵气／武具挂到同一个对象上：挑哪几件（可以不挑）；`source` 是要挂到的那个
    AttachAny,
    /// 重选进攻对象
    Reselect,
    /// 进场即进攻（508.4）：由操控者选择进攻哪位对手、对手操控的鹏洛客或对手守护的战役
    AttackDefender,
    /// 替别人的咒语或起动式异能选目标（「目标由对手选择」，601.2c）
    TargetsForOther,
    /// 替别人的咒语选模式（「由一位对手选一项」，选项是模式序号）
    ModeForOther,
    // 事件中途问人（crate::suspend）
    /// 骰子结果换基础力量（选项 0）还是基础防御力（选项 1）
    DiceSwap,
    /// 分堆阻挡：选进这一堆的生物（可以不选）
    BlockPile,
    /// 起动法术力异能时挑付费用的牌（牺牲、重置……；法术力异能不用堆叠，挑完马上加）
    ManaAbilityCost,
    // 炼金（crate::digital）
    /// 召现／轮抓：从亮出的几个牌名里挑一张召现（选项是 `Opt::CardName`）
    Conjure,
    /// 轮抓一条异能：从亮出的几条里挑一条（选项是 `Opt::Text`，异能原文）
    DraftAbility,
}

/// `PickOptions` 的一个选项。都是结构化的值，不带文字：文字由界面按用途与选项渲染。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum Opt {
    Yes,
    No,
    Mode(usize),
    Color(Color),
    CardType(CardType),
    Subtype(String),
    CardName(String),
    Player(PlayerId),
    /// 一个替代效果（以它的来源标识，616.1 选顺序用）
    Source(ObjectId),
    /// 一个关键字（卡牌脚本里的写法，如 `First Strike`、`Protection from red`）
    Keyword(String),
    /// 一种指示物（关键字指示物仍用 `Keyword`，界面认得）
    Counter(crate::card::CounterKind),
    /// 一个去处（`ChooseDestination`：第一项＝原定的地方，第二项＝改去的地方）。
    /// `pos` 只对牌库有意义：0＝顶，-1＝底，n＞0＝从顶数第 n 张之下；`keep`＝留在原处不动
    Destination { zone: crate::state::Zone, pos: i32, keep: bool },
    /// 一段牌面原文（轮抓异能时亮出的那条异能）
    Text(String),
}

impl Opt {
    /// 选去处的两项：原定的地方在前、改去的地方在后。
    pub fn destinations(primary: (crate::state::Zone, i32), alt: (crate::state::Zone, i32)) -> Vec<Opt> {
        vec![Opt::Destination { zone: primary.0, pos: primary.1, keep: false }, Opt::Destination { zone: alt.0, pos: alt.1, keep: false }]
    }
}

/// `Arrange` 的一堆去哪儿。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Pile {
    LibraryTop,
    LibraryBottom,
    Graveyard,
}

/// 起手调度时另一位牌手的公开进度。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MulliganPeer {
    pub player: PlayerId,
    /// 已经调度过几次（这一轮宣告了调度的还没算进去）
    pub taken: u32,
    /// Some(true)＝已留手（这一轮或更早）；Some(false)＝这一轮宣告了再调度；None＝还没轮到他宣告
    pub keep: Option<bool>,
}

/// 引擎在等谁、等什么。每个问题都写明由谁回答，并附上完整的合法范围：
/// 前端、AI、联机对端都只凭它行事，不用猜「现在能不能点」。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Decision {
    /// 有优先权：合法动作见 [`crate::Game::legal_actions`]。
    Priority { player: PlayerId },
    /// `defenders`：能被攻击的牌手与鹏洛客／战役（506.3）
    DeclareAttackers { player: PlayerId, candidates: Vec<ObjectId>, defenders: Vec<Target> },
    /// `candidates` 里每个阻挡者能挡哪些进攻者见 [`crate::Game::can_block`]
    DeclareBlockers { player: PlayerId, candidates: Vec<ObjectId>, attackers: Vec<ObjectId> },
    PickCards { player: PlayerId, source: Option<ObjectId>, purpose: Purpose, options: Vec<ObjectId>, min: usize, max: usize },
    PickTargets { player: PlayerId, source: Option<ObjectId>, purpose: Purpose, options: Vec<Target>, min: usize, max: usize },
    PickOptions { player: PlayerId, source: Option<ObjectId>, purpose: Purpose, options: Vec<Opt>, min: usize, max: usize },
    PickNumber { player: PlayerId, source: Option<ObjectId>, purpose: Purpose, min: i32, max: i32 },
    /// 把 `cards` 全部分进 `piles` 各堆；每堆按给出的顺序、每堆里第一张在上面（牌库顶那堆第一张是新的牌库顶，牌库底那堆最后一张是最底）
    Arrange { player: PlayerId, source: Option<ObjectId>, purpose: Purpose, cards: Vec<ObjectId>, piles: Vec<Pile> },
    /// 把一个总数分给几个目标：约束全在 `spec`（见 allocate 模块），`suggested` 是推荐分法（界面预填、可自动采用）
    Allocate { player: PlayerId, source: Option<ObjectId>, purpose: Purpose, spec: crate::allocate::AllocSpec, suggested: Vec<i32> },
    /// 说出一个牌名：只带约束（`filter` 为空＝任意牌名），候选是全卡池，前端搜牌名表
    NameCard { player: PlayerId, source: Option<ObjectId>, purpose: Purpose, filter: Option<crate::card::ValidExpr> },
    /// 起手调度：`hand` 是现在的起手，`taken` 是已经调度过几次，留手时要放 `bottom` 张到牌库底；
    /// `peers` 是其余牌手的公开进度（103.5 按座次宣告，排在前面的已经宣告了什么，后面的人看得到）；
    /// `exile_hand` 是手里能「放逐整手、抓同样张数」的牌（浆液粉末），可用 [`Action::MulliganExile`] 回答，不算调度
    Mulligan { player: PlayerId, hand: Vec<ObjectId>, taken: u32, bottom: usize, peers: Vec<MulliganPeer>, exile_hand: Vec<ObjectId> },
    GameOver { winners: Vec<PlayerId> },
}

impl Decision {
    pub fn player(&self) -> Option<PlayerId> {
        match self {
            Decision::Priority { player }
            | Decision::DeclareAttackers { player, .. }
            | Decision::DeclareBlockers { player, .. }
            | Decision::PickCards { player, .. }
            | Decision::PickTargets { player, .. }
            | Decision::PickOptions { player, .. }
            | Decision::PickNumber { player, .. }
            | Decision::Arrange { player, .. }
            | Decision::Allocate { player, .. }
            | Decision::NameCard { player, .. }
            | Decision::Mulligan { player, .. } => Some(*player),
            Decision::GameOver { .. } => None,
        }
    }

    pub fn purpose(&self) -> Option<Purpose> {
        match self {
            Decision::PickCards { purpose, .. }
            | Decision::PickTargets { purpose, .. }
            | Decision::PickOptions { purpose, .. }
            | Decision::PickNumber { purpose, .. }
            | Decision::Arrange { purpose, .. }
            | Decision::Allocate { purpose, .. }
            | Decision::NameCard { purpose, .. } => Some(*purpose),
            _ => None,
        }
    }

    /// 「你可以……」
    pub fn yes_no(player: PlayerId, source: ObjectId) -> Decision {
        Decision::PickOptions { player, source: Some(source), purpose: Purpose::Optional, options: vec![Opt::Yes, Opt::No], min: 1, max: 1 }
    }
}

/// 施放或起动时一次给全的选择（601.2b–h）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Choices {
    /// 每个目标位的目标（选了模式的，按模式顺序拼起来的目标位）
    pub targets: Vec<Vec<Target>>,
    pub x: u32,
    /// 模式咒语选的模式
    pub modes: Vec<usize>,
    pub kicked: bool,
    /// 以返照从坟场施放
    pub flashback: bool,
    /// 牺牲费用选的永久物
    pub sacrifice: Vec<ObjectId>,
    /// 弃牌费用选的牌
    pub discard: Vec<ObjectId>,
    /// 其他要挑牌的费用（放逐、横置、移回、展示……），按费用里出现的顺序每项一组。
    /// 为空时，第一项牺牲用 `sacrifice`、第一项弃牌用 `discard`。
    pub cost_picks: Vec<Vec<ObjectId>>,
    /// 用替代费用施放；None 是照法术力费用施放
    pub alt: Option<AltCast>,
    /// 付了第几个可选附加费用（买回、可选费用……）
    pub optional_costs: Vec<usize>,
    /// 几选一的附加费用选了第几个
    pub additional: usize,
    /// 菲瑞克西亚符号里用 2 点生命付的个数
    pub phyrexian_life: u32,
    /// 施放多面牌的哪一面（下标进 `faces`：背面、冒险、分割牌的左右半）；None＝正面／整张
    pub face: Option<usize>,
    /// 面朝下施放（变身、伪装，702.37c）
    pub face_down: bool,
    /// 以神授施放（702.103）
    pub bestow: bool,
    /// 横置作费用的生物（搭乘 702.122；施放时的共谋、协力）
    pub tap: Vec<ObjectId>,
    /// 可重复的附加费用付几次（多重增幅、复制、班组）
    pub times: u32,
    /// 连结到这个咒语上的手牌（702.47）
    pub splice: Vec<ObjectId>,
    /// 赠礼许给哪位对手（702.174）
    pub gift_to: Option<PlayerId>,
    /// 请哪位牌手协助付通用法术力（702.132）
    pub assist: Option<PlayerId>,
    /// 施放／起动时宣告的值（X 之外的：放逐几张、选的数、选的对手……），按异能上宣告的顺序（crate::casting::announce）
    pub announced: Vec<u32>,
    /// 靠哪一条许可施放（许可的来源）：好几条许可都能用时由施放者选（crate::statics）；None＝按默认挑
    pub permit: Option<ObjectId>,
    /// 掘穴放逐哪几张坟场牌（702.66，每张抵 {1}）；None＝付费时自动挑。真人在界面上亲手点的才填
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delve: Option<Vec<ObjectId>>,
    /// 召集时尽量别横的生物（组合技零件、要留着进攻的）：偏好，不横它们付不起时照常可横（702.51）
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub convoke_keep: Vec<ObjectId>,
    /// 施放者亲手横来抵费的永久物（召集 702.51 的生物、即兴 702.126 的神器、水弯的神器与生物）：
    /// 每个先抵一点（召集的生物先抵它颜色的有色符号），剩下的照常付。真人在付费环节亲手点的才填
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tap_to_pay: Vec<ObjectId>,
    /// 施放者亲手点名用池里的哪几点法术力（池的下标）：池里别的不动，不够的照常横置来源补。
    /// None＝池里用哪几点由付费规划定。真人在付费环节逐点挑的才填
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pool_picks: Option<Vec<usize>>,
    /// 「从你操控的生物上移去总共 n 个指示物」从哪只移哪种、几个：施放者逐只点生物时当场定的。
    /// 空＝付费时再一个一个问（AI、老录像）；对不上费用（总数不对、那只身上不够）也退回逐个问
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub counter_takes: Vec<CounterTake>,
    /// 花色条件凑不齐两条时先凑哪种颜色（虚妄：两点法术力，UU 弹回、BB 弃牌）。None＝付费规划自己定
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spend_prefer: Option<crate::mana::Color>,
}

/// 移去指示物作费用的一笔：从 `card` 上移去 `n` 个 `kind`。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CounterTake {
    pub card: ObjectId,
    pub kind: crate::card::CounterKind,
    pub n: u32,
}

/// 替代费用的种类（118.9）。`Static(i)` 是卡面第 i 条「你可以改为……」静态能力。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AltCast {
    Static(usize),
    /// 呼魂（702.74）：这张牌的第一条呼魂
    Evoke,
    /// 第 n 条呼魂（n ≥ 1）：自带呼魂又被别的效果给了一条（尖吼怪＋瀚力无边灰儿的呼魂 {4}），每条都能选
    EvokeNth(u8),
    Dash,
    Blitz,
    Escape,
    Madness,
    Foretold,
    Spectacle,
    Surge,
    Prowl,
    Emerge,
    Miracle,
    /// 不付法术力费用（延缓最后一个计时指示物移走时等）
    Free,
    /// 回溯（702.81）：从坟场施放，另弃一张地
    Retrace,
    /// 跃始（702.133）：从坟场施放，另弃一张牌，之后放逐
    JumpStart,
    /// 谋划过的牌（702.170）：之后的回合从放逐区免费施放
    Plotted,
    /// 别的效果允许从这个区施放（「你可以从坟场施放……」）
    Permitted,
    /// 超载（702.96）
    Overload,
    // 关键字长尾的替代施放方式（见 keywords/alt_more.rs）
    Warp,
    /// 跃迁放逐之后，从放逐区照法术力费用施放
    FromWarp,
    Mayhem,
    Harmonize,
    BeamMeUp,
    Sneak,
    WebSlinging,
    Freerunning,
    Awaken,
    Impending,
    Offering,
    Prototype,
    Mutate,
    /// 许可给的费用办法（不付法术力费用、改付生命……，见 crate::statics）
    PermitCost,
    /// 劈裂（702.148）
    Cleave,
}

impl AltCast {
    /// 同一种施放方式算一类（第几条呼魂都是呼魂）：「被呼魂施放的」这类判断用它比
    pub fn kind(self) -> AltCast {
        match self {
            AltCast::EvokeNth(_) => AltCast::Evoke,
            a => a,
        }
    }

    /// 「你可以付 [费用] 来施放它，而不付其法术力费用」这类关键字：没写从哪个区施放，有许可从别的区施放时照样能用（601.2b）。
    /// 跃迁写明「从你的手牌」（702.185a），逃脱、乱斗、预示这些只在它们自己的区，都不算。
    pub fn any_zone(self) -> bool {
        use AltCast as A;
        matches!(
            self,
            A::Evoke | A::EvokeNth(_) | A::Dash | A::Blitz | A::Spectacle | A::Surge | A::Prowl | A::Emerge | A::Overload | A::Sneak | A::WebSlinging | A::Freerunning | A::Awaken | A::Impending | A::Offering | A::Prototype | A::Mutate | A::Cleave
        )
    }
}

impl Choices {
    pub fn targets(targets: Vec<Vec<Target>>) -> Choices {
        Choices { targets, ..Choices::default() }
    }
}

/// 一个完整的动作。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Action {
    Pass,
    /// `back`：两面都是地的模态双面牌（通路）下背面。只有一面是地的照规则下那一面，不看它（712.12）
    PlayLand {
        card: ObjectId,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        back: bool,
    },
    Cast { card: ObjectId, #[serde(default)] choices: Choices },
    /// 起动式异能：`index` 是这个来源的第几条起动式异能（卡面的在前，关键字给的在后）
    Activate { source: ObjectId, index: usize, #[serde(default)] choices: Choices },
    /// 法术力异能：`index` 是第几条，`color` 是产任意色时选的颜色
    ActivateMana { source: ObjectId, index: usize, color: Option<Color> },
    /// 法术力异能，且由起动者亲手点名用池里的哪几点法术力付起动费用（盖伦碧堡等带法术力费用的产费异能）
    ActivateManaPool { source: ObjectId, index: usize, color: Option<Color>, pool_picks: Vec<usize> },
    DeclareAttackers { attackers: Vec<(ObjectId, Target)> },
    DeclareBlockers { blocks: Vec<(ObjectId, ObjectId)> },
    PickCards { cards: Vec<ObjectId> },
    PickTargets { targets: Vec<Target> },
    /// 选中的选项下标
    PickOptions { picks: Vec<usize> },
    PickNumber { n: i32 },
    /// 每堆一个列表，与问题里的 `piles` 一一对应
    Arrange { piles: Vec<Vec<ObjectId>> },
    /// 与问题里的 `targets` 一一对应
    Allocate { amounts: Vec<i32> },
    /// 说出的牌名（正式英文名；分割牌写整张的「左 // 右」）
    NameCard { name: String },
    /// `keep`＝留手，这时 `bottom` 按顺序放到牌库底（第一张在最底下）；不留就再调度一次，`bottom` 为空
    Mulligan { keep: bool, bottom: Vec<ObjectId> },
    /// 调度时用手里的浆液粉末：放逐整手，抓同样张数（不算一次调度），再问一次同一位
    MulliganExile { card: ObjectId },
}

impl Action {
    pub fn cast(card: ObjectId, targets: Vec<Target>) -> Action {
        let targets = if targets.is_empty() { vec![] } else { vec![targets] };
        Action::Cast { card, choices: Choices::targets(targets) }
    }

    pub fn yes(yes: bool) -> Action {
        Action::PickOptions { picks: vec![if yes { 0 } else { 1 }] }
    }

    /// 回答里点名的全部对象编号（外部传进来的，提交前要核在不在本局对象表里）。
    pub fn object_ids(&self) -> Vec<ObjectId> {
        let mut out = Vec::new();
        let targets = |out: &mut Vec<ObjectId>, ts: &[Target]| out.extend(ts.iter().filter_map(|t| if let Target::Object(o) = t { Some(*o) } else { None }));
        match self {
            Action::Pass | Action::PickOptions { .. } | Action::PickNumber { .. } | Action::Allocate { .. } | Action::NameCard { .. } => {}
            Action::PlayLand { card, .. } | Action::MulliganExile { card } => out.push(*card),
            Action::Cast { card: o, choices } | Action::Activate { source: o, choices, .. } => {
                out.push(*o);
                choices.object_ids_into(&mut out);
            }
            Action::ActivateMana { source, .. } | Action::ActivateManaPool { source, .. } => out.push(*source),
            Action::DeclareAttackers { attackers } => {
                for (a, t) in attackers {
                    out.push(*a);
                    targets(&mut out, std::slice::from_ref(t));
                }
            }
            Action::DeclareBlockers { blocks } => out.extend(blocks.iter().flat_map(|(a, b)| [*a, *b])),
            Action::PickCards { cards } => out.extend(cards.iter().copied()),
            Action::PickTargets { targets: ts } => targets(&mut out, ts),
            Action::Arrange { piles } => out.extend(piles.iter().flatten().copied()),
            Action::Mulligan { bottom, .. } => out.extend(bottom.iter().copied()),
        }
        out
    }
}

impl Choices {
    fn object_ids_into(&self, out: &mut Vec<ObjectId>) {
        out.extend(self.targets.iter().flatten().filter_map(|t| if let Target::Object(o) = t { Some(*o) } else { None }));
        out.extend(self.sacrifice.iter().chain(&self.discard).chain(self.cost_picks.iter().flatten()).chain(&self.tap).chain(&self.splice).copied());
        out.extend(self.permit);
        out.extend(self.delve.iter().flatten().copied());
        out.extend(self.convoke_keep.iter().chain(&self.tap_to_pay).copied());
        out.extend(self.counter_takes.iter().map(|c| c.card));
    }
}

/// 回答的形状对不对（数量、不重复、都在候选里）。具体语义由提问的那处再判。
pub fn check_answer(d: &Decision, a: &Action) -> Result<(), EngineError> {
    let bad = |why: String| Err(EngineError::Illegal(why));
    fn uniq<T: Ord + Clone>(v: &[T]) -> bool {
        let mut u = v.to_vec();
        u.sort();
        u.dedup();
        u.len() == v.len()
    }
    match (d, a) {
        (Decision::PickCards { options, min, max, .. }, Action::PickCards { cards }) => {
            if !uniq(cards) || cards.len() < *min || cards.len() > *max || !cards.iter().all(|c| options.contains(c)) {
                return bad(format!("要从候选里选 {min}..={max} 张不同的牌"));
            }
        }
        (Decision::PickTargets { options, min, max, .. }, Action::PickTargets { targets }) => {
            if !uniq(targets) || targets.len() < *min || targets.len() > *max || !targets.iter().all(|t| options.contains(t)) {
                return bad(format!("要从候选里选 {min}..={max} 个不同的目标"));
            }
        }
        (Decision::PickOptions { options, min, max, .. }, Action::PickOptions { picks }) => {
            if !uniq(picks) || picks.len() < *min || picks.len() > *max || picks.iter().any(|&i| i >= options.len()) {
                return bad(format!("要选 {min}..={max} 个不同的选项"));
            }
        }
        (Decision::PickNumber { min, max, .. }, Action::PickNumber { n }) => {
            if n < min || n > max {
                return bad(format!("要选 {min}..={max} 之间的数"));
            }
        }
        (Decision::Arrange { cards, piles, .. }, Action::Arrange { piles: answer }) => {
            let mut all: Vec<ObjectId> = answer.iter().flatten().copied().collect();
            all.sort();
            let mut want = cards.clone();
            want.sort();
            if answer.len() != piles.len() || all != want {
                return bad("每张牌都要分进某一堆，各一次".into());
            }
        }
        (Decision::Allocate { spec, .. }, Action::Allocate { amounts }) => {
            if let Err(why) = spec.validate(amounts) {
                return bad(why);
            }
        }
        (Decision::NameCard { .. }, Action::NameCard { name }) => {
            if name.trim().is_empty() {
                return bad("要说出一个牌名".into());
            }
        }
        (Decision::Mulligan { hand, bottom, .. }, Action::Mulligan { keep, bottom: answer }) => {
            let want = if *keep { *bottom } else { 0 };
            if answer.len() != want || !uniq(answer) || !answer.iter().all(|c| hand.contains(c)) {
                return bad(format!("留手时要从起手里放 {bottom} 张不同的牌到牌库底，调度时不放"));
            }
        }
        (Decision::Mulligan { exile_hand, .. }, Action::MulliganExile { card }) => {
            if !exile_hand.contains(card) {
                return bad("这张牌不能在调度时放逐整手".into());
            }
        }
        (d, a) => return bad(format!("现在要回答 {d:?}，不能 {a:?}")),
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineError {
    NotYourDecision,
    GameOver,
    Illegal(String),
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EngineError::NotYourDecision => write!(f, "现在不该你做决定"),
            EngineError::GameOver => write!(f, "对局已结束"),
            EngineError::Illegal(why) => write!(f, "不合法：{why}"),
        }
    }
}

impl std::error::Error for EngineError {}
