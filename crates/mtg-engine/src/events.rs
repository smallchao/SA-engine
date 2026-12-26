use serde::Serialize;

use crate::card::CounterKind;
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Step, Target, Zone};

/// 引擎发生了什么。结构化、不带文字：战报、动画、音效、触发都从这里取，文字由前端按模板渲染。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Event {
    StepBegan { turn: u32, step: Step, active: PlayerId },
    ZoneChanged { from: ObjectId, to: ObjectId, card: String, from_zone: Zone, to_zone: Zone },
    Drew { player: PlayerId, card: ObjectId },
    LandPlayed { player: PlayerId, card: ObjectId },
    SpellCast { player: PlayerId, card: ObjectId, targets: Vec<Vec<Target>> },
    AbilityActivated { player: PlayerId, source: ObjectId },
    TriggerPut { player: PlayerId, source: ObjectId },
    Tapped { card: ObjectId },
    Untapped { card: ObjectId },
    Resolved { source: ObjectId },
    /// 目标全部不合法，不结算（608.2b）。
    Fizzled { source: ObjectId },
    Countered { card: ObjectId },
    /// 反击效果落在不能被反击的咒语上：什么都没发生，咒语留在堆叠（战报要说一声，不然看着像反击失灵）
    CounterFailed { card: ObjectId },
    Damage { source: ObjectId, target: Target, amount: i32, combat: bool },
    DamagePrevented { source: ObjectId, target: Target, amount: i32 },
    LifeChanged { player: PlayerId, delta: i32, life: i32 },
    CountersAdded { card: ObjectId, kind: CounterKind, amount: i32 },
    CountersRemoved { card: ObjectId, kind: CounterKind, amount: i32 },
    TokenCreated { card: ObjectId, name: String },
    Attached { card: ObjectId, to: ObjectId },
    ControlChanged { card: ObjectId, controller: PlayerId },
    /// 加了法术力：`colors` 第 i 位＝这次加了池子里第 i 种（WUBRG、无色）
    ManaAdded { player: PlayerId, colors: u8 },
    Died { card: ObjectId },
    AttackersDeclared { attackers: Vec<(ObjectId, Target)> },
    BlockersDeclared { player: PlayerId, blocks: Vec<(ObjectId, ObjectId)> },
    Discarded { player: PlayerId, card: ObjectId },
    Shuffled { player: PlayerId },
    PlayerLost { player: PlayerId },
    /// 身份局：亮出身份（自己亮，或出局时翻开）
    IdentityUnveiled { player: PlayerId, role: crate::seat::identity::Role, card: Option<ObjectId> },
    /// 亮出（给所有人看）
    Revealed { player: PlayerId, cards: Vec<ObjectId> },
    /// 检视某位牌手的手牌（只给 `viewer` 看，不是亮出）：吉塔夏探刺、窥视
    LookedAtHand { viewer: PlayerId, player: PlayerId, cards: Vec<ObjectId> },
    /// 看了某位牌手牌库顶的几张、没展示：只有看的人知道是什么
    LookedAtLibrary { viewer: PlayerId, player: PlayerId, cards: Vec<ObjectId> },
    /// 展示秘密做的选择（「展示你选的牌手／类别」这一费用）：选的牌手、类别
    ChoiceRevealed { player: PlayerId, source: ObjectId, chosen_player: Option<PlayerId>, types: Vec<String> },
    /// `heads`：硬币落下的那一面；`call`：掷之前猜的面（Some(true)＝猜正面），不猜的掷硬币为 None（正面当赢）
    CoinFlipped { player: PlayerId, won: bool, heads: bool, call: Option<bool> },
    DiceRolled { player: PlayerId, sides: i32, result: i32 },
    /// 一次掷的一批骰子都掷完了（「每当你掷一个或多个骰子时」只触发一次，看这一批的总和与最大值）
    DiceBatch { player: PlayerId, sides: i32, results: Vec<i32> },
    GameOver { winners: Vec<PlayerId> },
    /// 咒语或异能放上堆叠时，这是它的一个目标（115）。`serial` 是那一项在堆叠上的编号。
    BecameTarget { target: Target, source: ObjectId, controller: PlayerId, serial: u64, spell: bool },
    /// 循环了一张牌（702.29）
    Cycled { player: PlayerId, card: ObjectId },
    /// 牌手得到指示物（毒性、能量……）
    PlayerCountersAdded { player: PlayerId, kind: CounterKind, amount: i32 },
    /// 横置来产法术力（TapsForMana 触发）
    TappedForMana { card: ObjectId, player: PlayerId },
    /// 咒语或异能被反击
    AbilityCountered { source: ObjectId },
    /// 阻挡宣告完了，这些进攻生物没被阻挡
    AttackersUnblocked { attackers: Vec<ObjectId> },
    /// 被牺牲（`card` 是离场前的对象）
    Sacrificed { card: ObjectId, player: PlayerId },
    /// 同时造成的一批伤害：(来源, 受伤者, 数量, 是否战斗伤害)
    DamageBatch { hits: Vec<(ObjectId, Target, i32, bool)> },
    /// 同时换区的一批牌：(旧对象, 新对象, 从哪, 到哪)
    ZoneBatch { moves: Vec<(ObjectId, ObjectId, Zone, Zone)> },
    /// 同时弃掉的一批牌：(牌手, 弃到坟场的新对象)
    DiscardBatch { discards: Vec<(PlayerId, ObjectId)> },
    /// 转化到另一面（701.28）
    Transformed { card: ObjectId },
    /// 面朝下的永久物翻成面朝上（708.8）
    TurnedFaceUp { card: ObjectId },
    /// 职业升到某一级（716）
    ClassLevelGained { card: ObjectId, level: u32 },
    /// 房间打开一扇门（709.5）；`fully` 是两扇都开了
    DoorUnlocked { card: ObjectId, door: usize, fully: bool },
    /// 利用：`source` 牺牲了 `card`（离场前的对象）
    Exploited { card: ObjectId, source: ObjectId },
    /// 突变：有牌合到了这个永久物上
    Mutated { card: ObjectId },
    /// 冒险标记移进地城的某个房间（309.4c）
    RoomEntered { player: PlayerId, dungeon: ObjectId, room: usize },
    DungeonCompleted { player: PlayerId, dungeon: ObjectId },
    /// 取得主动权（725）
    InitiativeTaken { player: PlayerId },
    /// 启动了阴谋（701.31）
    SchemeSetInMotion { player: PlayerId, scheme: ObjectId },
    /// 放弃了阴谋（701.32）：`scheme` 是放弃前面朝上的那个
    SchemeAbandoned { player: PlayerId, scheme: ObjectId },
    /// 时空行走到（翻开了）这张时空／遭遇了这个现象（701.24）
    PlaneswalkedTo { player: PlayerId, plane: ObjectId },
    /// 时空行走离开这张时空（发的时候它还面朝上）
    PlaneswalkedFrom { player: PlayerId, plane: ObjectId },
    /// 混沌降临（901.9a）
    /// `plane`：只在这一张（翻出来的、没面朝上的）时空上引发；None＝面朝上的都算
    ChaosEnsued { player: PlayerId, plane: Option<ObjectId> },
    /// 掷了时空骰（901.9）
    PlanarDieRolled { player: PlayerId, face: crate::seat::planechase::PlanarFace },
    /// 魔戒诱惑（701.52）：选的持有者
    RingTempted { player: PlayerId, bearer: Option<ObjectId> },
    /// 比点（701.23）的结果
    Clashed { player: PlayerId, won: bool },
    /// 投票：投给第几个选项
    Voted { player: PlayerId, choice: usize },
    /// 这次投票大家都投完了（`player`：发起投票的一方）
    VotingDone { player: PlayerId },
    /// 蜕变成巨（701.37）
    /// `amount`：蜕变成巨 N 的 N（「当它蜕变成巨时」的异能读的 X，701.37c）
    BecameMonstrous { card: ObjectId, amount: i32 },
    /// 占卜（或刺探）完了：看了 `looked` 张，其中 `away` 张没留在牌库顶（占卜放到底、刺探进坟场）
    Scried { player: PlayerId, surveil: bool, looked: u32, away: u32 },
    /// 一张牌放进牌库后落在哪：`from_top` 是它上面还有几张（0＝牌库顶），`bottom`：放的是牌库底。
    /// 跟在它的换区事件后面发；「从顶数第 N 张」会再发一次，以后一次为准。
    /// 没有换区也会发：比点、勘察、看顶之后决定留在顶上或挪到底（牌一直在牌库里），也是公开的
    LibraryPlaced { card: ObjectId, from_top: u32, bottom: bool },
    /// 起手调度的一次宣告生效：`keep` 留牌（`bottom` 张放到牌库底），否则是第 `taken` 次调度
    MulliganDone { player: PlayerId, keep: bool, bottom: u32, taken: u32 },
    // 触发、替代这一块（crate::triggers::params）
    /// 付了法术力：本回合耗用的法术力从 `from` 涨到 `to`
    ManaExpended { player: PlayerId, from: u32, to: u32 },
    /// 昼夜交替（726.2）
    DayNightChanged { day: bool },
    /// 探险完了（`revealed`：亮出的那张）
    Explored { card: ObjectId, revealed: Option<ObjectId> },
    /// 竭力
    Exerted { card: ObjectId },
    Proliferated { player: PlayerId },
    /// 横置这些生物去搭乘载具
    Crewed { vehicle: ObjectId, crew: Vec<ObjectId> },
    /// 载具被搭乘了（搭乘异能结算）
    BecameCrewed { vehicle: ObjectId },
    BecameMonarch { player: PlayerId },
    /// 密谋完了
    Connived { card: ObjectId },
    /// 累积维持付了没有
    CumulativeUpkeepPaid { card: ObjectId, paid: bool },
    /// 「除非支付……」这类结算中途的费用，某位牌手付了没有（反击税、守护、Rhystic……）。
    /// `cost` 是这次落定的具体费用；付不起而没被问到的也算没付
    UnlessCostPaid { player: PlayerId, source: ObjectId, cost: crate::card::Cost, paid: bool },
    /// 被消灭（`card` 是离场前的对象；`by`：做这件事的咒语或异能的操控者）
    Destroyed { card: ObjectId, by: Option<PlayerId> },
    /// 搜了（`owner` 的）牌库
    LibrarySearched { player: PlayerId, owner: PlayerId },
    /// 搜牌库一张都没找到（`source`：让他搜的咒语或异能）。`empty`：能搜的范围里根本没有符合的牌；
    /// 否则是有得找、自己选了不找（701.19b）。界面据此提醒，免得看着像什么都没发生
    SearchFoundNothing { player: PlayerId, source: ObjectId, empty: bool },
    /// 复制了咒语（`card` 是复制品）
    SpellCopied { player: PlayerId, card: ObjectId },
    PhasedIn { card: ObjectId },
    /// 装备、灵气从永久物上卸下
    Unattached { card: ObjectId, from: ObjectId },
    Fought { a: ObjectId, b: ObjectId },
    /// 一批放指示物：(对象, 种类, 数量)；`by`：放的人
    CountersBatch { by: Option<PlayerId>, hits: Vec<(Target, CounterKind, i32)> },
    /// 一批横置（或重置）
    TapBatch { cards: Vec<ObjectId>, untap: bool },
    /// 一位牌手一次从牌库放进坟场的牌
    MillBatch { player: PlayerId, cards: Vec<ObjectId> },
    /// 一批失去生命
    LifeLossBatch { losses: Vec<(PlayerId, i32)> },
    /// 一批衍生物
    TokenBatch { cards: Vec<ObjectId> },
    /// 这些永久物将相位离开（它们还在战场上时发）
    PhasingOut { cards: Vec<ObjectId> },
    /// 一条异能触发了：`mode` 是触发模式名，`destination` 是换区触发要去的区，`own`：是造成它的那张牌自己的异能
    AbilityTriggered { source: ObjectId, mode: String, destination: Option<Zone>, own: bool },
    /// 关键字动作做完了（声名、征召、驭乘、谋划、赠礼、付生命……）
    Mechanic { what: crate::card::trigger::modes::Mechanic, player: PlayerId, card: Option<ObjectId>, amount: i32 },
    /// 游戏开始（起手调度与起手牌里的动作都做完，第 1 回合开始前）：先锋化身「游戏开始时」
    GameStarted,
    /// 一位牌手一次牺牲的一批永久物（离场前的对象）
    SacrificeBatch { player: PlayerId, cards: Vec<ObjectId> },
    /// 一位牌手一次寻获、放进手上的牌（炼金寻获，crate::digital）
    SoughtBatch { player: PlayerId, cards: Vec<ObjectId> },
    /// `by` 拥护了 `card`（被放逐的那张）
    Championed { card: ObjectId, by: ObjectId },
    /// 一条法术力异能结算完（605.3b，不用堆叠）：`amount` 是这次它产了几点
    ManaAbilityResolved { source: ObjectId, player: PlayerId, amount: u32 },
    /// 复制了堆叠上的异能（`source`：异能的来源；`serial`：复制品在堆叠上的编号）
    AbilityCopied { player: PlayerId, source: ObjectId, serial: u64 },
    /// 战场已满 `cap` 个永久物，衍生物没有产生（技术上限，不是规则；每步只发一次）
    TokenCapReached { player: PlayerId, cap: u32 },
    /// 成为已备法／已撤法（`on`：备法了）。只在状态真的变了时发
    PreparedChanged { card: ObjectId, on: bool },
    /// 打开了一张游乐设施（Unfinity）
    AttractionOpened { player: PlayerId, card: ObjectId },
    /// 拜访了一张游乐设施（Unfinity Visit）
    AttractionVisited { player: PlayerId, card: ObjectId },
    /// 领取了游乐设施奖品（Unfinity Prize）
    PrizeClaimed { player: PlayerId, card: ObjectId },
    /// 组装了一张奇械到某个曲柄槽（1–3）
    ContraptionAssembled { player: PlayerId, card: ObjectId, sprocket: u8 },
    /// 曲柄指示物推进到某个曲柄槽（1–3）
    CrankAdvanced { player: PlayerId, sprocket: u8 },
    /// 摇动了一张奇械（触发 CrankContraption）
    ContraptionCranked { player: PlayerId, card: ObjectId },
    /// 贴上了一张贴纸（Unfinity）
    StickerPlaced { player: PlayerId, card: ObjectId, kind: crate::card::seat::StickerKind },
    /// 拼装了一张拼装牌到宿主生物上（Unstable Host & Augment）
    Augmented { player: PlayerId, host: ObjectId },
}
