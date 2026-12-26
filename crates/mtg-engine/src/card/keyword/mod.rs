//! 关键字（702）。能跑的列在这里；脚本里出现别的关键字，整张牌判不支持。

//!
//! | 文件 | 内容 |
//! |---|---|
//! | `additions` | 附加费用、费用闸门、关键字自带的效果 |
//! | `rare` | 主表之外的 `K:` 行关键字，带触发、替代的合成 |
//! | `dynamic` | 值到用时才定的关键字（变量数量、所选类别、按颜色的保护、共有关键字）与关键字族 |

pub mod additions;
pub mod dynamic;
pub mod rare;


use serde::Serialize;

use crate::card::cost::Cost;
use crate::card::filter::valid::ValidExpr;
use crate::card::{Amount, CounterKind, Unsupported};
use crate::mana::Color;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Keyword {
    Flying,
    Reach,
    Trample,
    Vigilance,
    Haste,
    FirstStrike,
    DoubleStrike,
    Deathtouch,
    Lifelink,
    Menace,
    Defender,
    Flash,
    Hexproof,
    Shroud,
    Indestructible,
    Intimidate,
    Fear,
    Prowess,
    /// 缺色（702.114）：牌是无色的
    Devoid,
    /// 千变（702.73）：所有生物类别
    Changeling,
    /// 地行：防御牌手操控这类地就不能被阻挡。
    Landwalk(String),
    /// 反色保护（702.16）。
    Protection(Color),
    /// 灵气能结附什么（303.4）。
    Enchant(ValidExpr),
    Equip(Cost),
    /// 进场时带指示物（一种替代效果）。
    EtbCounter(CounterKind, Amount),
    Cycling(Cost),
    Flashback(Cost),
    Kicker(Cost),
    // 关键字这一块补的（规则实现在 keywords 模块）
    /// 结界守护（702.21）：成为对手咒语或异能的目标时，除非其操控者付费，否则反击之
    Ward(Cost),
    /// 召集（702.51）
    Convoke,
    /// 即兴（702.126）
    Improvise,
    /// 掘穴（702.66）
    Delve,
    /// 类别循环（702.29e）：弃这张，找一张符合的牌
    TypeCycling(ValidExpr, Cost),
    /// 累积维持（702.24）
    CumulativeUpkeep(Cost),
    /// 亲和（702.41）：每有一个符合的永久物，减 {1}
    Affinity(ValidExpr),
    /// 延缓（702.62）：n 个时间指示物、延缓费用
    Suspend(u32, Cost),
    /// 疯狂（702.35）
    Madness(Cost),
    /// 发掘（702.84）
    Unearth(Cost),
    /// 预示（702.143）
    Foretell(Cost),
    /// 回响（702.30）
    Echo(Cost),
    /// 忍术（702.49）
    Ninjutsu(Cost),
    /// 侵染（702.90）：对生物造成的伤害改为 -1/-1 指示物，对牌手的改为毒性指示物
    Infect,
    /// 凋零（702.80）：对生物造成的伤害改为 -1/-1 指示物
    Wither,
    /// 下毒 n（702.164）：对牌手造成战斗伤害时，他另得 n 个毒性指示物
    Toxic(u32),
    /// 毒害 n（702.70）：对牌手造成战斗伤害时，他得 n 个毒性指示物
    Poisonous(u32),
    /// 买回（702.27）
    Buyback(Cost),
    /// 保护（702.16）：来自符合条件的来源；第二项是「这个效果不移除……」的例外（Spectra Ward、White Ward）
    ProtectionFrom(ValidExpr, Option<Box<ProtSpare>>),
    /// 来自某位牌手的保护（702.16j）：那位牌手操控的来源都算；只由效果在结算时给出
    ProtectionFromPlayer(crate::ids::PlayerId),
    /// 辟邪（702.11d）：不能成为对手的、来源符合条件的咒语或异能的目标
    HexproofFrom(ValidExpr),
    /// 惊惧化身（702.74）：可以改付这笔费用施放，进场时牺牲
    Evoke(Cost),
    /// 冲锋（702.109）：改付这笔费用施放，得敏捷，回合结束时回手
    Dash(Cost),
    /// 闪击（702.152）：改付这笔费用施放，得敏捷与「死去时抓一张」，回合结束时牺牲
    Blitz(Cost),
    /// 脱逃（702.138）：从坟场改付这笔费用施放
    Escape(Cost),
    /// 奇观（702.137）：本回合对手失去过生命时可以改付
    Spectacle(Cost),
    /// 汹涌（702.117）：本回合你施放过别的咒语时可以改付
    Surge(Cost),
    /// 回溯（702.81）
    Retrace,
    /// 跃始（702.133）
    JumpStart,
    /// 谋划（702.170）
    Plot(Cost),
    /// 不死（702.93）
    Undying,
    /// 坚忍（702.79）
    Persist,
    /// 盛勇（702.83）
    Exalted,
    /// 侧击（702.25）
    Flanking,
    /// 武士道 n（702.45）
    Bushido(u32),
    /// 暴走 n（702.23）
    Rampage(u32),
    /// 苦痛 n（702.130）
    Afflict(u32),
    /// 导师（702.134）
    Mentor,
    /// 暗影（702.28）
    Shadow,
    /// 骑术（702.31）
    Horsemanship,
    /// 潜匿（702.118）
    Skulk,
    /// 消逝 n（702.63）
    Vanishing(u32),
    /// 渐逝 n（702.32）
    Fading(u32),
    /// 勒索（702.101）
    Extort,
    /// 声名 n（702.112）
    Renown(u32),
    /// 嗜血 n（702.54）
    Bloodthirst(u32),
    /// 冲锋陷阵（702.91）：进攻时别的进攻生物 +1/+0
    BattleCry,
    /// 双打（炼金 Double team）：进攻时若不是衍生物，召一张它的复制品进手，然后两张都永久失去双打
    DoubleTeam,
    /// 棱彩（炼金 Prismatic）：施放它时，法术力可以如同任意颜色的法术力一般使用
    Prismatic,
    /// 歼灭者 n（702.86）
    Annihilator(u32),
    /// 废黜（702.105）
    Dethrone,
    /// 死后（702.135）
    Afterlife(u32),
    /// 训练（702.149）
    Training,
    /// 狂乱 n（702.68）：进攻且未受阻挡时 +n/+0
    Frenzy(u32),
    /// 迅速（702.61）：在堆叠上时，别人不能施放咒语或起动非法术力异能
    SplitSecond,
    /// 「你可以选择不在你的重置步骤重置它」
    MayNotUntap,
    /// 「你施放生物咒语时可以另付任意数量的法术力，它进场时多带那么多 +1/+1 指示物」（合唱团，crate::casting::announce）
    PayAnyManaForCounters,
    /// 「X 只能用有色法术力付，每种颜色至多一点」（纹章魔像的增幅 X，crate::casting::announce）
    XDistinctColors,
    /// 奇迹（702.94）
    Miracle(Cost),
    /// 奔流（702.85）
    Cascade,
    /// 复卷（702.88）
    Rebound,
    /// 灵体护甲（702.89）
    UmbraArmor,
    /// 不能阻挡（写成整句关键字的）
    CantBlock,
    /// 进化（702.100）
    Evolve,
    /// 装备，只能装备在符合的生物上（「装备传奇生物 {1}」）
    EquipTo(Cost, ValidExpr),
    /// 有条件的进场指示物（「如果它被增幅，进场时带两个 +1/+1 指示物」）
    EtbCounterIf(CounterKind, Amount, crate::card::ability::Condition),
    /// 在它操控者的下一个重置步骤不重置（效果给的，重置步骤过后就没了）
    SkipNextUntap,
    // 关键字长尾（编译在 card::kw_more，规则在 keywords 下各文件）
    /// 防止将对它造成的伤害；`combat_only` 只防战斗伤害；`also_by` 连它造成的战斗伤害也防止
    PreventDamageTo { combat_only: bool, also_by: bool },
    /// 不能攻击也不能阻挡
    CantAttackOrBlock,
    /// 不能单独攻击；`block`：也不能单独阻挡
    CantAttackAlone { block: bool },
    CantBlockAlone,
    /// 只能单独攻击
    AttackOnlyAlone,
    /// 能被阻挡就必须被阻挡（509.1c 的要求）
    MustBeBlocked,
    /// 能阻挡它的（符合条件的）生物都要阻挡它
    AllMustBlock(Option<ValidExpr>),
    /// 能的话必须被恰好一个／两个以上生物阻挡
    BlockedByExactlyOne,
    BlockedByTwoOrMore,
    /// 地行，对象写成筛选（「传奇地行」「雪境树林行」）
    LandwalkValid(ValidExpr),
    /// 风暴（702.40）：施放时，本回合在它之前每施放过一个咒语就复制一次
    Storm,
    /// 坟暴（702.69）：施放时，本回合每有一个永久物从战场进坟场就复制一次
    Gravestorm,
    /// 复制（702.56）：可以付任意次，每付一次复制一份
    Replicate(Cost),
    /// 多重增幅（702.33c）：增幅费用可以付任意次
    Multikicker(Cost),
    /// 「作为附加费用，你可以付这笔费用任意次」（Taste of Paradise）：付法与次数同多重增幅，但不算增幅过
    PayTimes(Cost),
    /// 班组（702.157）：可以付任意次，进场时每次产生一个衍生物复制品
    Squad(Cost),
    /// 子嗣（702.175）：付了就在进场时产生一个 1/1 的衍生物复制品
    Offspring(Cost),
    /// 交易（702.166）：可以牺牲一个神器、结界或衍生物
    Bargain,
    /// 伤亡 n（702.153）：可以牺牲一个力量不小于 n 的生物，付了就复制
    Casualty(u32),
    /// 伤亡 X（Ob Nixilis）：牺牲任意生物，X 是它的力量；复制品不是传奇、起始忠诚为 X
    CasualtyX,
    /// 赠礼（702.174）：可以许给一位对手，许了就给出赠礼
    Gift,
    /// 共谋（702.78）：可以横置两个与它有共同颜色的生物，付了就复制
    Conspire,
    /// 协力 n：可以横置总力量不小于 n 的生物
    Teamwork(u32),
    /// 连用（702.42）：付了就选全部模式
    Entwine(Cost),
    /// 升级（702.120）：第一个模式之外每选一个另付一次
    Escalate(Cost),
    /// 狂欢（702.172）：每个模式各有附加费用
    Spree,
    /// 分级：选一个模式，付它的附加费用
    Tiered,
    /// 奋战（702.99）：第一个目标之外每多一个另付一次
    Strive(Cost),
    /// 超载（702.96）：改付这笔费用，「目标」都改成「每个」
    Overload(Cost),
    /// 连结（702.47）：可以把这张手牌连结到符合的咒语上，付连结费用，那个咒语多出这张牌的效果
    Splice(ValidExpr, Cost),
    /// 示范（702.144）：施放时可以复制它，复制了就让一位对手也复制
    Demonstrate,
    /// 日光（702.44）：进场时每付过一种颜色的法术力就带一个指示物（生物是 +1/+1，否则是充电）
    Sunburst,
    /// 结缘（702.95）
    Soulbond,
    /// 暗藏（702.75）：只作记号，效果在合成的触发里
    Hideaway,
    /// 反射（Mirrored Lotus）：只作记号，进场触发在合成的触发里；复制品去掉它
    Reflect,
    /// 动员：只作记号（读牌时带上战士衍生物的脚本），效果在合成的触发里
    Mobilize,
    /// 效果给的动员 n（Waystone's Guidance 给咒语的）：规则层按关键字触发（卡面的动员另由合成的触发做）
    MobilizeN(u32),
    /// 效果给的伪装，费用＝它的法术力费用（Disguise Agent 给指挥官的；卡面的伪装在 card/faces.rs）
    DisguiseManaCost,
    // 从别的区起动、换一种方式施放的
    /// 涂香（702.128）：从坟场放逐它，产生白色木乃伊衍生物复制品
    Embalm(Cost),
    /// 永生（702.129）：从坟场放逐它，产生 4/4 黑色木乃伊衍生物复制品
    Eternalize(Cost),
    /// 腐食（702.97）：从坟场放逐它，在目标生物上放等于它力量的 +1/+1 指示物
    Scavenge(Cost),
    /// 转化（702.53）：弃掉它，找一张法术力值相同的牌
    Transmute(Cost),
    /// 再演（702.141）：从坟场放逐它，为每位对手产生一个进攻他的衍生物复制品
    Encore(Cost),
    /// 增援 n（702.77）：弃掉它，在目标生物上放 n 个 +1/+1 指示物
    Reinforce(Amount, Cost),
    /// 持久（702.107）：付费并横置，放一个 +1/+1 指示物
    Outlast(Cost),
    /// 升级（702.87）：放一个等级指示物
    LevelUp(Cost),
    /// 驭乘 n（702.171）：横置总力量不小于 n 的其他生物，本回合成为已驭乘
    Saddle(u32),
    /// 跃迁（702.185）：从手里改付这笔费用施放；下个结束步骤开始时放逐，之后的回合可以从放逐区施放
    Warp(Cost),
    /// 乱斗（702.186）：本回合弃过它，就可以从坟场改付这笔费用施放（地则可以从坟场下）
    Mayhem(Option<Cost>),
    /// 和鸣（702.180）：从坟场改付这笔费用施放，可以横置一个生物按它的力量减费，之后放逐
    Harmonize(Cost),
    /// Beam me up（Un 系列）：从坟场改付这笔费用施放，另把你操控的一个生物移回手上，之后放逐
    BeamMeUp(Cost),
    /// 掷骰后改点（Un 系列：Night Shift of the Living Dead、Xenosquirrels）：你掷骰之后可以付这笔费用把结果加减 1；
    /// `limit` 是每回合至多几次（None＝不限）
    DieModify { cost: Cost, limit: Option<u32> },
    /// 掷骰后重掷（Monitor Monitor）：你掷骰之后可以付这笔费用，重掷其中任意几颗；`limit` 是每回合至多几次
    DieReroll { cost: Cost, limit: Option<u32> },
    /// 太空雕塑家（Un 系列）：把战场分成阿尔法、贝塔、伽马三个扇区，没分的生物由操控者分（对手先分）
    SpaceSculptor,
    /// 潜行（702.190）：阻挡宣告后，另把一个未受阻挡的进攻生物移回手上，改付这笔费用施放；是生物就横置、进攻着进场
    Sneak(Cost),
    /// 蛛网摆荡：另把一个横置的生物移回手上，改付这笔费用施放
    WebSlinging(Cost),
    /// 跑酷（702.173）：本回合你的刺客对牌手造成过战斗伤害，就可以改付这笔费用施放
    Freerunning(Cost),
    /// 涌现（702.119）：另牺牲一个生物，改付这笔费用施放，减去那个生物的法术力值
    Emerge(Cost),
    /// 潜伏（702.76）：本回合你的同类生物对牌手造成过战斗伤害，就可以改付这笔费用施放
    Prowl(Cost),
    /// 唤醒 n（702.113）：改付这笔费用施放，另让你的目标地带 n 个 +1/+1 指示物成为 0/0 元素生物
    Awaken(u32, Cost),
    /// 迫临 n（702.176）：改付这笔费用施放，带 n 个时间指示物进场，有时间指示物时不是生物
    Impending(u32, Cost),
    /// 供品（702.48）：可以牺牲一个符合的永久物，在能施放瞬间的时机施放，减去它的法术力费用
    Offering(ValidExpr),
    /// 不屈（702.125）：每有一位对手就减 {1}
    Undaunted,
    /// 多付这笔费用就可以如同有闪现一般施放
    MayFlashCost(Cost),
    /// 可以如同有闪现一般施放；不在法术时机施放的，下个清除步骤开始时牺牲
    MayFlashSac,
    /// 完化（702.150）：用生命付菲瑞克西亚符号的，每个少两个忠诚指示物
    Compleated,
    /// 原型（702.160）：改付原型费用施放，攻防、颜色随之改变
    Prototype(Cost, i32, i32),
    /// 攻防互换（效果给的，第 7d 层）；有几个就换几次
    SwitchPt,
    /// 晋升（702.131）：你操控十个以上永久物就得到城市的祝福
    Ascend,
    /// 传颂：你操控三个以上神器、传奇或章节就有了不朽传说
    Storied,
    /// 突变（702.140）
    Mutate(Cost),
    /// 合铸（702.167）：放逐它与材料，把它转化后放回战场
    Craft(Cost),
    /// 相位（702.26）
    Phasing,
    /// 挖掘 n（702.52）
    Dredge(u32),
    /// 编码（702.99）
    Cipher,
    /// 萦绕（702.55）：效果在 CardExt::haunt
    Haunt,
    /// 史诗（702.50）
    Epic,
    /// 涟漪 n（702.60）
    Ripple(u32),
    /// 范式（702.188）
    Paradigm,
    /// 践踏鹏洛客（702.19c）
    TramplePlaneswalker,
    /// 嗜血 X：进场时带本回合对手受到的伤害那么多个 +1/+1 指示物
    BloodthirstX,
    /// 强化（702.67）
    Fortify(Cost),
    /// 第二个增幅费用（「增幅 A 和／或 B」）
    Kicker2(Cost),
    /// 带限制的装备：`once` 每回合一次；`alt` 另一种装备费用
    EquipExt { cost: Cost, once: bool, alt: Option<Cost> },
    /// 结队（702.22）
    Banding,
    /// 与其他……结队（702.22c）：只和都符合这个条件的生物组队、分伤害（crate::keywords::banding）
    BandsWithOther(ValidExpr),
    /// 衰朽（702.147）：不能阻挡；进攻时在战斗结束时牺牲
    Decayed,
    /// 协助（702.132）
    Assist,
    /// 延缓 X（费用里有 X，放 X 个时间指示物）
    SuspendX(Cost),
    /// 防止它将造成的（战斗）伤害
    PreventDamageBy { combat_only: bool },
    /// 不能攻击
    CantAttackKw,
    /// 御火 n
    Firebending(Amount),
    /// 利用（702.110）
    Exploit,
    /// 变形（702.71）：付费并牺牲它，找一张法术力值相同的生物放进战场
    Transfigure(Cost),
    /// 除非别的生物也一起进攻／阻挡，否则不能进攻／阻挡
    CombatUnless(CombatUnless),
    /// 混战（702.121）：攻击时这次战斗你每攻击一位对手就 +1/+1（触发在 crate::seat）
    Melee,
    /// 挑衅（702.39）：效果给的（卡面的挑衅是编译时合成的触发），进攻时由 keywords::triggers 收
    Provoke,
    /// 征召（702.154）：宣告进攻时问（crate::keywords::enlist），不再是进攻触发，这样「征召过」在进攻触发收集前就已知
    Enlist,
    /// 无数（702.116）：攻击时为防御牌手以外的每位对手各造一个横置并攻击他的复制品，战斗结束时放逐
    Myriad,
    /// 效果给的返照，返照费用就是它的法术力费用（「获得返照」）
    FlashbackOwnCost,
    /// 给牌手的：重置步骤里这类永久物最多重置 n 个（`UntapAdjust:Land:1`，冬之宝珠）
    UntapLimit(ValidExpr, u32),
    /// 给牌手的：重置步骤选其中一种类别，只重置那一类永久物（`OnlyUntapChosen:Artifact,Creature,Land`，Storage Matrix）
    OnlyUntapChosen(Vec<crate::card::CardType>),
    /// 给牌手的：可以如同别人的坟场里的牌在你的坟场里一样，施放它们（Shaman's Trance）
    ShamansTrance,
    /// 给牌手的：不能搜寻牌库
    CantSearchLibrary,
    /// 给牌手的：可以横置别人的地来产法术力，这些法术力只能用来施放咒语（海盗行为）
    Piracy,
    /// 持续效果给的搭乘 n（卡面自己的在 extra.crew）
    Crew(u32),
    /// 值到用时才定的（card/keyword/dynamic.rs）：套到第 6 层或增益结算时落成普通关键字
    Dyn(Box<crate::card::keyword::dynamic::DynKw>),
    /// 关键字族（「失去保护」「共有地行」），只出现在去掉与共有里
    Family(crate::card::keyword::dynamic::KwFamily),
    /// 暴动（702.136）：进场时选一个 +1/+1 指示物或敏捷
    Riot,
    /// 释放（702.98）：可以带一个 +1/+1 指示物进场；有 +1/+1 指示物时不能阻挡
    Unleash,
    /// 吸收 n（702.64）
    Absorb(u32),
    /// 给牌手的：可以在任何牌手的回合预示
    ForetellAnyTurn,
    /// 能的话必须被一个符合的生物阻挡
    MustBeBlockedBy(ValidExpr),
    // 给牌手的（规则在 crate::casting::variable_costs 的「给牌手的关键字」一节与各自的规则处）
    /// 从牌库底抓牌
    DrawFromBottom,
    /// 搜寻牌库时改为只搜寻牌库顶四张（艾文心灵检查员）
    LimitSearchLibrary,
    /// 攻击你的生物的战斗伤害由你分配（防御阵式）
    AssignAttackersDamage,
    /// 你操控的永久物的回响可以改付 {0}
    EchoFree,
    /// 这种颜色的每个法术力符号可以改付 2 点生命（克里克）
    PayLifeFor(Color),
    /// 在你的下一个重置步骤、重置你的永久物时把它移回手上
    ReturnAtNextUntap,
    /// 预读（702.155），效果给的（卡面自己的在 extra.read_ahead）
    ReadAhead,
    /// 将对它造成的伤害不能被转移
    NoRedirect,
    /// 除非单一来源造成的致命伤害标记在它上面，否则不会因致命伤害被消灭
    LethalFromOneSource,
    /// 战斗伤害可以随意分给防御牌手和／或他操控的任意数量生物
    AssignAmongDefenders,
    /// 未被阻挡时可以把战斗伤害全部分给防御牌手操控的一个生物
    AssignUnblockedToCreature,
    /// 你搜寻牌库时可以从牌库施放本牌（crate::keywords::cast_while_searching）
    CastWhileSearching,
    /// 指挥官忍术（702.49d）：手里或命令区里都能起动
    CommanderNinjutsu(Cost),
    /// 灵气交换（702.65）
    AuraSwap(Cost),
    /// 结界守护，两种费用任付一种（「弃一张牌或付 {2}」）
    WardEither(Cost, Cost),
    /// 劈裂（702.148）：改付这笔费用施放，咒语换成去掉方括号字样的那一版（`ext.cleave`）
    Cleave(Cost),
    /// 只起标记作用的整句异能：本身不做事，同一张牌的筛选里用 with／without 查它
    /// （Musician：「如果它没有这句异能，就获得它」，真正做事的是一并给的那条触发）
    Marker(String),
}

/// 「除非……也进攻／阻挡」的几种条件。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum CombatUnless {
    /// 除非有符合的生物也进攻
    AttackWith(ValidExpr),
    /// 除非有力量更大的生物也进攻
    AttackGreaterPower,
    /// 除非至少另有两个生物进攻
    AttackTwoOthers,
    BlockGreaterPower,
    BlockTwoOthers,
}

impl Keyword {
    /// 没有参数的关键字。筛选条件 `withFirst Strike`、增益 `KW$ Flying & Trample` 都用这个。
    pub fn parse_simple(s: &str) -> Option<Keyword> {
        Some(match s.trim() {
            "Flying" => Keyword::Flying,
            "Reach" => Keyword::Reach,
            "Trample" => Keyword::Trample,
            "Vigilance" => Keyword::Vigilance,
            "Haste" => Keyword::Haste,
            "First Strike" | "FirstStrike" => Keyword::FirstStrike,
            "Double Strike" | "DoubleStrike" => Keyword::DoubleStrike,
            "Deathtouch" => Keyword::Deathtouch,
            "Lifelink" => Keyword::Lifelink,
            "Menace" => Keyword::Menace,
            "Defender" => Keyword::Defender,
            "Reflect" => Keyword::Reflect,
            "Shaman's Trance" => Keyword::ShamansTrance,
            "Flash" => Keyword::Flash,
            "Hexproof" => Keyword::Hexproof,
            "Shroud" => Keyword::Shroud,
            "Indestructible" => Keyword::Indestructible,
            "Intimidate" => Keyword::Intimidate,
            "Fear" => Keyword::Fear,
            "Prowess" => Keyword::Prowess,
            "Devoid" => Keyword::Devoid,
            "Changeling" => Keyword::Changeling,
            "Convoke" => Keyword::Convoke,
            "Improvise" => Keyword::Improvise,
            "Delve" => Keyword::Delve,
            "Infect" => Keyword::Infect,
            "Wither" => Keyword::Wither,
            "Retrace" => Keyword::Retrace,
            "Jump-start" => Keyword::JumpStart,
            "Undying" => Keyword::Undying,
            "Persist" => Keyword::Persist,
            "Exalted" => Keyword::Exalted,
            "Flanking" => Keyword::Flanking,
            "Mentor" => Keyword::Mentor,
            "Shadow" => Keyword::Shadow,
            "Horsemanship" => Keyword::Horsemanship,
            "Skulk" => Keyword::Skulk,
            "Extort" => Keyword::Extort,
            "Battle cry" | "Battle Cry" => Keyword::BattleCry,
            "Double team" => Keyword::DoubleTeam,
            "Prismatic" => Keyword::Prismatic,
            "Dethrone" => Keyword::Dethrone,
            "Training" => Keyword::Training,
            "Evolve" => Keyword::Evolve,
            "Melee" => Keyword::Melee,
            "Enlist" => Keyword::Enlist,
            "Myriad" => Keyword::Myriad,
            "Foretell on any player's turn" => Keyword::ForetellAnyTurn,
            "You draw cards from the bottom of your library instead of the top of your library." => Keyword::DrawFromBottom,
            "LimitSearchLibrary" => Keyword::LimitSearchLibrary,
            // 「你操控的咒语与异能不能让你搜寻牌库」：会让他搜寻的只有他自己的咒语与异能，等于不能搜寻
            "Spells and abilities you control can't cause you to search your library." => Keyword::CantSearchLibrary,
            "You assign combat damage of each creature attacking you." => Keyword::AssignAttackersDamage,
            "You may pay 0 rather than pay the echo cost for permanents you control." => Keyword::EchoFree,
            "During your next untap step, as you untap your permanents, return CARDNAME to its owner's hand." => Keyword::ReturnAtNextUntap,
            "Riot" => Keyword::Riot,
            "Read ahead" => Keyword::ReadAhead,
            "Damage that would be dealt to CARDNAME can't be redirected." => Keyword::NoRedirect,
            "CARDNAME can't be destroyed by lethal damage unless lethal damage dealt by a single source is marked on it." => Keyword::LethalFromOneSource,
            "You may assign CARDNAME's combat damage divided as you choose among defending player and/or any number of creatures they control." => Keyword::AssignAmongDefenders,
            "If CARDNAME is unblocked, you may have it assign its combat damage to a creature defending player controls." => Keyword::AssignUnblockedToCreature,
            "While you're searching your library, you may cast CARDNAME from your library." => Keyword::CastWhileSearching,
            "Unleash" => Keyword::Unleash,
            "HIDDEN This card doesn't untap during your next untap step." | "This card doesn't untap during your next untap step." => Keyword::SkipNextUntap,
            "Split second" => Keyword::SplitSecond,
            "Cascade" => Keyword::Cascade,
            "Rebound" => Keyword::Rebound,
            "Umbra armor" | "Totem armor" => Keyword::UmbraArmor,
            "You may choose not to untap CARDNAME during your untap step." => Keyword::MayNotUntap,
            "As an additional cost to cast creature spells, you may pay any amount of mana. If you do, that creature enters with that many additional +1/+1 counters on it." => Keyword::PayAnyManaForCounters,
            "Spend only colored mana on X. No more than one mana of each color may be spent this way." => Keyword::XDistinctColors,
            "HIDDEN CARDNAME can't block." | "CARDNAME can't block." => Keyword::CantBlock,
            "HIDDEN CARDNAME's power and toughness are switched" => Keyword::SwitchPt,
            other => {
                let color = other.strip_prefix("Protection from ")?;
                Keyword::Protection(match color {
                    "white" => Color::W,
                    "blue" => Color::U,
                    "black" => Color::B,
                    "red" => Color::R,
                    "green" => Color::G,
                    _ => return None,
                })
            }
        })
    }

    /// 效果给的关键字（`KW$`、`Keywords$`）：去掉 HIDDEN 前缀；带参数的只认在战场上起作用的那些：
    /// 引擎的特征值只算战场上的，给坟场、手里的牌加返照之类会悄悄不生效，那种照样判不支持。
    pub fn parse_granted(s: &str) -> Result<Keyword, Unsupported> {
        if let Some(k) = Keyword::parse_simple(s) {
            return Ok(k);
        }
        let k = Keyword::parse(s.trim())?;
        if crate::card::keyword::rare::works_granted(&k) {
            Ok(k)
        } else {
            Err(Unsupported(format!("关键字 {}", s.trim())))
        }
    }

    /// `K:` 行。
    pub fn parse(s: &str) -> Result<Keyword, Unsupported> {
        if let Some(k) = Keyword::parse_simple(s) {
            return Ok(k);
        }
        // 「HIDDEN」只是不显示在卡面上
        if let Some(rest) = s.strip_prefix("HIDDEN ") {
            return Keyword::parse(rest);
        }
        let mut parts = s.split(':');
        let name = parts.next().unwrap_or("").trim();
        let rest: Vec<&str> = parts.collect();
        let bad = || Unsupported(format!("关键字 {name}"));
        let num = |x: &str| -> Result<u32, Unsupported> { x.trim().parse().map_err(|_| Unsupported(format!("关键字 {name}"))) };
        let only_cost = |rest: &[&str]| -> Result<Cost, Unsupported> {
            if rest.len() != 1 {
                return Err(bad());
            }
            Cost::parse(rest[0])
        };
        // 值到用时才定的（歼灭者 X、所选类别地行、按颜色的保护）
        if let Some(k) = crate::card::keyword::dynamic::parse(name, &rest) {
            return Ok(k);
        }
        Ok(match name {
            "Enchant" => {
                // 结附牌手的灵气（诅咒）：挂在哪位牌手身上由 seat 模块记
                let valid = ValidExpr::parse(rest.first().ok_or_else(bad)?)?;
                if valid.allows_players() && valid.allows_cards() {
                    return Err(Unsupported("结附牌或牌手的灵气".into()));
                }
                Keyword::Enchant(valid)
            }
            "Equip" if rest.len() == 1 => Keyword::Equip(only_cost(&rest)?),
            // 第二段是能装备的对象，第三段是说明文字
            // 第二段是装备的别名（`Flavor Abraxas`，只影响文字）
            "Equip" if rest.len() == 2 && rest[1].starts_with("Flavor ") => Keyword::Equip(Cost::parse(rest[0])?),
            "Equip" if (2..=3).contains(&rest.len()) && !rest[1].is_empty() => Keyword::EquipTo(Cost::parse(rest[0])?, ValidExpr::parse(rest[1])?),
            "Cycling" => Keyword::Cycling(only_cost(&rest)?),
            "Flashback" if rest.is_empty() => Keyword::FlashbackOwnCost,
            // `Flashback:8 G G:ReduceCost$ X:说明`：这样施放少付 {X}（付费前落定，card/cost/parts.rs）
            "Flashback" if rest.len() == 3 && rest[1].starts_with("ReduceCost$ ") => {
                let mut cost = Cost::parse(rest[0])?;
                cost.parts.push(crate::card::cost::parts::reduce_generic(rest[1].trim_start_matches("ReduceCost$ "))?);
                Keyword::Flashback(cost)
            }
            "Flashback" => Keyword::Flashback(only_cost(&rest)?),
            // 效果给的延缓（「如果它没有延缓，它获得延缓」）：只管放逐区里带时间指示物的那一段
            "Suspend" if rest.is_empty() => Keyword::Suspend(0, Cost::default()),
            "Kicker" => Keyword::Kicker(only_cost(&rest)?),
            "Ward" if rest.len() == 2 => Keyword::WardEither(Cost::parse(rest[0])?, Cost::parse(rest[1])?),
            "Ward" => Keyword::Ward(only_cost(&rest)?),
            // 「基本地循环」写成 Basic
            "TypeCycling" if rest.len() == 2 => {
                let t = if rest[0] == "Basic" { "Land.Basic" } else { rest[0] };
                Keyword::TypeCycling(ValidExpr::parse(t)?, Cost::parse(rest[1])?)
            }
            "Cumulative upkeep" if !rest.is_empty() => Keyword::CumulativeUpkeep(Cost::parse(rest[0])?),
            "Affinity" if !rest.is_empty() => Keyword::Affinity(ValidExpr::parse(rest[0])?),
            "Suspend" if rest.len() == 2 && rest[0] != "X" => Keyword::Suspend(num(rest[0])?, Cost::parse(rest[1])?),
            "Madness" => Keyword::Madness(only_cost(&rest)?),
            "Unearth" => Keyword::Unearth(only_cost(&rest)?),
            "Foretell" if !rest.is_empty() => Keyword::Foretell(only_cost(&rest)?),
            "Echo" => Keyword::Echo(only_cost(&rest)?),
            "Ninjutsu" if rest.len() == 2 && rest[1] == "Commander" => Keyword::CommanderNinjutsu(Cost::parse(rest[0])?),
            "Aura swap" => Keyword::AuraSwap(only_cost(&rest)?),
            "Ninjutsu" => Keyword::Ninjutsu(only_cost(&rest)?),
            "Toxic" if rest.len() == 1 => Keyword::Toxic(num(rest[0])?),
            "Disguise" if rest == ["CardManaCost"] => Keyword::DisguiseManaCost,
            "Mobilize" if rest.len() == 1 && rest[0].trim().parse::<u32>().is_ok() => Keyword::MobilizeN(num(rest[0])?),
            "Poisonous" if rest.len() == 1 => Keyword::Poisonous(num(rest[0])?),
            "Buyback" => Keyword::Buyback(only_cost(&rest)?),
            // 第二段是说明文字
            // 第三段是「这个效果不移除……」的例外，第四段 `SBA` 只是说只管状态动作（本来就只管那里）
            "Protection" if !rest.is_empty() => Keyword::ProtectionFrom(protection_valid(rest[0])?, rest.get(2).map(|s| ProtSpare::parse(s)).transpose()?.map(Box::new)),
            "Hexproof" if !rest.is_empty() => Keyword::HexproofFrom(parse_color_or_valid(rest[0])?),
            "Evoke" => Keyword::Evoke(only_cost(&rest)?),
            "Dash" => Keyword::Dash(only_cost(&rest)?),
            // 「闪电战费用等于它的法术力费用」（炼金 Riveteers Provocateur 永久给的，第二段只是说管生物咒语）
            "Blitz" if rest.first().map(|s| s.trim()) == Some("CardManaCost") && rest.len() <= 2 => Keyword::Blitz(Cost::parse("CardManaCost")?),
            "Blitz" => Keyword::Blitz(only_cost(&rest)?),
            "Escape" => Keyword::Escape(only_cost(&rest)?),
            "Spectacle" => Keyword::Spectacle(only_cost(&rest)?),
            "Surge" => Keyword::Surge(only_cost(&rest)?),
            "Plot" => Keyword::Plot(only_cost(&rest)?),
            "Bushido" if rest.len() == 1 => Keyword::Bushido(num(rest[0])?),
            "Rampage" if rest.len() == 1 => Keyword::Rampage(num(rest[0])?),
            "Afflict" if rest.len() == 1 => Keyword::Afflict(num(rest[0])?),
            "Vanishing" if rest.len() == 1 => Keyword::Vanishing(num(rest[0])?),
            "Fading" if rest.len() == 1 => Keyword::Fading(num(rest[0])?),
            "Renown" if rest.len() == 1 => Keyword::Renown(num(rest[0])?),
            "Bloodthirst" if rest.len() == 1 && rest[0] != "X" => Keyword::Bloodthirst(num(rest[0])?),
            "Annihilator" if rest.len() == 1 => Keyword::Annihilator(num(rest[0])?),
            "Afterlife" if rest.len() == 1 => Keyword::Afterlife(num(rest[0])?),
            "Frenzy" if rest.len() == 1 => Keyword::Frenzy(num(rest[0])?),
            "Miracle" if rest.len() == 1 => Keyword::Miracle(only_cost(&rest)?),
            // 写成筛选的（`Land.Legendary`、`Land`）在 kw_more 里认
            "Landwalk" if rest.len() == 1 && !rest[0].contains('.') && rest[0] != "Land" && !rest[0].starts_with("Chosen") => Keyword::Landwalk(rest[0].to_string()),
            // 第三段是 "no Condition"（无条件，后面是说明文字）也算
            "etbCounter" if rest.len() == 2 || (rest.len() >= 3 && rest[2] == "no Condition") => {
                let amount = match rest[1] {
                    "X" => Amount::X,
                    n => Amount::Fixed(n.parse().map_err(|_| bad())?),
                };
                Keyword::EtbCounter(CounterKind::parse(rest[0]), amount)
            }
            _ => return crate::card::keyword::rare::parse(name, &rest)?.ok_or_else(bad),
        })
    }

    pub fn same_kind(&self, other: &Keyword) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

/// `Hexproof:Black`（颜色词）或 `Hexproof:Artifact`（筛选）。
fn parse_color_or_valid(s: &str) -> Result<ValidExpr, Unsupported> {
    let t = s.trim();
    if matches!(t, "White" | "Blue" | "Black" | "Red" | "Green") {
        return ValidExpr::parse(&format!("Card.{t}"));
    }
    // 辟邪里的 `Triggered` 说的是触发式异能，不是筛选里常见的「触发它的那张牌」（`TriggeredCard` 的简写）
    if t == "Triggered" {
        if let Some((base, props)) = crate::card::filter::players_defined::parse_head(t) {
            return Ok(ValidExpr { alts: vec![crate::card::filter::valid::Alt { base, props }] });
        }
    }
    ValidExpr::parse(t)
}

/// 保护「不移除」的那些贴附物（`Protection:筛选:说明:例外`）：只在状态动作判灵气、武具还挂不挂得住时放过（704.5m／704.5n），
/// 能不能成为目标、能不能新贴上去照旧挡。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ProtSpare {
    pub what: SpareWhat,
    /// 给出这条保护的牌（静态能力赋予时记下；印在牌上的是 None＝牌自己）
    pub host: Option<crate::ids::ObjectId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum SpareWhat {
    /// 给出保护的那张牌自己（`Card.CardUID_HostCardUID`：White Ward「这个效果不移除本灵气」）
    Host,
    /// 符合的贴附物；`你`＝给出保护那张牌的操控者
    Valid(ValidExpr),
    /// 没有例外，只记下给出保护的牌（筛选里的「所选颜色／牌手／类别」要看它的记忆）
    Nothing,
}

impl ProtSpare {
    fn parse(s: &str) -> Result<ProtSpare, Unsupported> {
        let s = s.trim();
        let what = if s == "Card.CardUID_HostCardUID" {
            SpareWhat::Host
        } else {
            SpareWhat::Valid(ValidExpr::parse(&s.replace(".ControlledBy Player.PlayerUID_HostCardControllerUID", ".YouCtrl"))?)
        };
        Ok(ProtSpare { what, host: None })
    }
}

/// 「反……保护」的那一类。只写了咒语的（`Spell.nonColorless`：反有色咒语保护）只认堆叠上的咒语，
/// 永久物的异能不算。
fn protection_valid(v: &str) -> Result<ValidExpr, Unsupported> {
    use crate::card::filter::players_defined::XProp;
    use crate::card::filter::valid::Prop;
    let mut valid = ValidExpr::parse(v)?;
    for (alt, text) in valid.alts.iter_mut().zip(crate::card::filter::players_defined::split_alts(v)) {
        if text.trim().starts_with("Spell") {
            alt.props.push(Prop::X(Box::new(XProp::OnStackSpell)));
        }
    }
    Ok(valid)
}
