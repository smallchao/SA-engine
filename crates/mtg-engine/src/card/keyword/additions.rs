//! 关键字、费用这一块在编译层的附加定义：咒语的附加费用、触发的插入式条件、结算中途的费用闸门，
//! 以及关键字自带的效果（结界守护的反击、累积维持、回响……）。

use std::collections::BTreeMap;

use serde::Serialize;

use crate::card::ability::{Amount, Condition, Defined, Who};
use crate::card::cost::{Cost, CostPart};
use crate::card::script::Params;
use crate::card::filter::valid::ValidExpr;
use crate::card::{CounterKind, Unsupported};
use crate::state::Zone;

/// 卡牌层面的附加定义。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CardExt {
    /// 施放这个咒语的附加费用（601.2b）：SP$ 的 Cost$ 里法术力以外的部分。
    /// 多于一个时是「几选一」（AlternateAdditionalCost）。
    pub additional: Vec<Cost>,
    /// 狂欢、分级：每个模式的附加费用（与模式一一对应）
    pub mode_costs: Vec<Cost>,
    /// 赠礼给出的东西（受赠者当「你」来执行）
    pub gift: Option<crate::card::ability::Ability>,
    /// 「如果它在你的起手牌中……」：开局时可以用的效果，第二项是「你不是先手时」才行
    pub opening_hand: Vec<(crate::card::ability::Ability, bool)>,
    /// 「开局洗牌之前，你可以从牌库里展示这张牌……」（MayEffectFromOpeningDeck）
    pub opening_deck: Vec<crate::card::ability::Ability>,
    /// 萦绕（702.55）：进场时、它萦绕的生物死去时执行的效果
    pub haunt: Option<crate::card::ability::Ability>,
    /// 起始强度（Arena 数字牌 `Starting intensity N`）：开局时这张牌的强度（crate::digital）
    pub starting_intensity: Option<u32>,
    /// 脚本里写着的关键字名（编进别处、不留在关键字表里的，如变身、模块，筛选「带某关键字」要看）
    pub kw_names: Vec<String>,
    /// 劈裂施放时的咒语异能（卡面第二条 `SP$ … | PrecostDesc$ Cleave`）
    pub cleave: Option<crate::card::ability::Ability>,
    /// 卡面写着「没有法术力费用」（`ManaCost:no cost`，与 {0} 不同）：不能照法术力费用施放（118.6）
    pub no_mana_cost: bool,
    /// 「你能调度的任何时候、它在你手上，你可以放逐整手再抓同样张数」（浆液粉末，`K:MayExileHandOnMulligan`）
    pub mulligan_exile: bool,
    /// 开局前就生效的那几条（诡局），见 crate::seat::conspiracy
    pub setup: crate::seat::conspiracy::SetupDef,
    /// 脚本作者给 AI 的出牌提示（`NeedsToPlay`／`NeedsToPlayVar`，见 card::play_hint）；不是规则
    #[serde(skip_serializing_if = "Option::is_none")]
    pub play_hints: Option<Box<crate::card::play_hint::PlayHints>>,
}

/// 结算中途付费的闸门：付费者可以付这笔费用。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Gate {
    pub cost: Cost,
    pub payer: Who,
    /// 费用里 X 的值；没有就用这条异能的 X
    pub x: Option<Amount>,
    pub kind: GateKind,
    /// X 由付费者付的时候选（触发的「你可以付 {X}」）：Some(上限)；选好的 X 也成了这条异能的 X
    pub choose_x: Option<Option<Amount>>,
    /// 付费者先选付几次（0 就是不付），次数记进这个名字（StoreSVar 那张表）
    pub times: Option<Box<GateTimes>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GateTimes {
    pub name: String,
    /// 最多付几次（没写就是付得起的都行）
    pub max: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum GateKind {
    /// 「除非付费」：付了就跳过后面 n 个节点（None＝其余全部）
    Unless(Option<usize>),
    /// 「付了才……」：没付就跳过后面 n 个节点（None＝其余全部）
    IfPaid(Option<usize>),
    /// 脚本里 `UnlessCost$` 的通用形：本效果占后面 `main` 个节点、它的子异能再占 `subs` 个。
    /// 本效果在「付了＝main_when_paid」时执行；子异能 `subs_when` 为空＝照常执行，否则只在「付了＝它」时执行
    /// （`UnlessResolveSubs$ WhenPaid／WhenNotPaid`）。节点数编译完这一串才知道，由 card/ability.rs 回填。
    Branch { main: usize, subs: usize, main_when_paid: bool, subs_when: Option<bool> },
}

/// 关键字与费用这一块自带的效果，结算器交给 keywords 模块执行。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum KwEffect {
    Gate(Box<Gate>),
    /// 专精（炼金）：按作为费用弃掉的牌的颜色（基本地按地类别），这张牌永久换成那个颜色的专精面（crate::digital）
    Specialize,
    /// 反击触发这条异能的那个咒语或异能（结界守护）
    CounterTriggering,
    /// 累积维持：先放一个时间指示物，再按指示物数付费，不付就牺牲
    CumulativeUpkeep(Cost),
    /// 回响之类「在你维持开始时付费，不付就牺牲」的，付过一次就不再问
    ClearEcho,
    /// 延缓：维持开始时移去一个时间指示物
    SuspendTick,
    /// 辐射（725.1）：操控这条触发的牌手磨等同于他辐射指示物数量的牌，每磨到一张非地牌失去 1 点生命并移去一个辐射指示物
    Radiation,
    /// 延缓：最后一个时间指示物被移走（不管是谁移的），给施放窗口，不付法术力（702.62a 的第三个异能）
    SuspendCast,
    /// 疯狂：给这张（在放逐区的）牌一个施放窗口；不施放就进坟场
    MadnessWindow,
    /// 消逝（vanishing＝true）：移去一个时间指示物，移完最后一个就牺牲；
    /// 渐逝：移去一个消逝指示物，移不了就牺牲
    FadeTick { kind: CounterKind, vanishing: bool },
    /// 触发它的生物得到 +n/+n 直到回合结束（武士道、践踏冲锋……）
    PumpTriggered { power: Amount, toughness: Amount },
    /// 放 n 个 +1/+1 指示物到触发它的那张牌上（导师、声名……）
    CountersOnTriggered { kind: CounterKind, amount: Amount },
    /// 把死去的那张牌带一个指示物移回战场（不死、坚忍）
    ReturnWithCounter(CounterKind),
    /// 标记来源已声名（702.112）
    Renowned,
    /// 循环异能的记号：起动时发「循环了」事件，结算时什么也不做
    Cycling,
    /// 特殊动作：预示（702.143），付 {2} 把这张牌面朝下放逐
    Foretell,
    /// 特殊动作：行侣（702.139c），付 {3} 把展示过的行侣拿到手上，每局一次
    Companion,
    /// 特殊动作：掷时空骰（901.9），挂在面朝上的时空上，第 N 次掷付 {N-1}
    PlanarDie,
    /// 特殊动作：亮出身份（身份局，crate::seat::identity），付身份牌的亮出费用，把它翻成面朝上
    Unveil,
    /// 特殊动作：谋划（702.170），把这张牌放逐，之后的回合免费施放
    Plot,
    /// 特殊动作：延缓（702.62），把这张牌带 n 个时间指示物放逐
    Suspend(u32),
    /// 发掘：把这张牌从坟场移回战场，得敏捷，离场时改为放逐，回合结束时放逐
    Unearth,
    /// 忍术：把这张牌横置着、进攻着放进战场
    Ninjutsu,
    /// 把来源放逐（发掘、闪击到回合结束时）或移回手上（冲锋）或牺牲（闪击）
    EndOfTurn(EndAction),
    /// 奔流：从牌库顶放逐到一张法术力值较低的非地牌，给施放窗口，其余放底
    Cascade,
    /// 复卷：给这张（在放逐区的）牌一个免费施放窗口
    ReboundWindow,
    /// 奇迹：抓到时问要不要展示（不上堆叠、别人看不到）；展示了才有下面那个触发（702.94a）
    MiracleReveal,
    /// 奇迹：给这张（在手里的）牌一个用奇迹费用施放的窗口
    MiracleWindow,
    /// 勒索：每位对手失去 1 点生命，你得到等量的生命
    Drain,
    /// 灵体护甲这类「改为」之外的杂项：牺牲来源
    SacrificeSelf,
    // 关键字长尾
    /// 赠礼：受赠者当「你」执行卡面的赠礼效果
    Gift,
    /// 为来源产生 n 个衍生物复制品（班组；`one_one`：子嗣的 1/1 复制品）
    TokenCopies { times: u32, one_one: bool },
    /// 从来源移一个指示物到触发它的那个永久物上（嫁接）
    MoveCounterToTriggered(crate::card::CounterKind),
    /// 吞噬 n：选要牺牲的生物，每个给来源 n 个 +1/+1 指示物
    Devour { n: u32, valid: Option<ValidExpr> },
    /// 扩音 n：选要展示的手牌（与它有共同生物类别的），每张 n 个 +1/+1 指示物
    Amplify(u32),
    /// 贡品 n：一位对手决定给不给 n 个 +1/+1 指示物
    Tribute(u32),
    /// 利用：可以牺牲一个生物
    Exploit,
    /// 动员 n：产生横置且进攻中的 1/1 战士
    Mobilize(Amount),
    /// 征召：可以横置一个没进攻的生物，加上它的力量
    Enlist,
    /// 目标生物这次战斗能挡来源就必须挡它（挑衅）
    MustBlockSource(Who),
    /// 加红色法术力，到战斗结束前不会消失（御火）
    CombatMana(Amount),
    /// 加法术力，带「到回合结束前不消失」「只能用来施放……」的规矩（card/cost/parts.rs、crate::casting::variable_costs）
    ManaMore(Box<crate::card::cost::parts::ManaMore>),
    /// 结缘：来源与另一个生物结对
    SoulbondPair,
    /// 涂香／永生：为（已放逐的）来源产生衍生物复制品
    TokenCopyOfCard { eternalize: bool },
    /// 再演：为每位对手产生一个衍生物复制品
    Encore,
    /// 驭乘：来源本回合已驭乘
    Saddled,
    /// 从来源上移去一个这种指示物
    TickDown(crate::card::CounterKind),
    /// 触发它的那个咒语获得日光（记在堆叠上的咒语上，进场时照日光放指示物）
    GrantSunburst,
    /// 触发它的那个咒语获得吞噬 n（记在堆叠上的咒语上，进场时照吞噬问）
    GrantDevour(u32),
    /// 灵气交换：手里一张灵气换上来结附同一个对象，这张回手
    AuraSwap,
    /// 晋升（瞬间、法术上的，结算时看）
    Ascend,
    /// 突变：合到这个目标位上的生物上
    Mutate(usize),
    /// 合铸：把这张牌转化后放回战场
    CraftReturn,
    /// 编码：选一个你的生物，结算完把这张牌编码在它上面
    CipherEncode,
    /// 施放触发里那张（放逐区的）牌的复制品，不付法术力费用（编码、范式）
    CastCopyOf,
    /// 萦绕：把这张（坟场里的）牌放逐，萦绕这个目标位上的生物
    HauntExile(usize),
    /// 记下这个咒语结算了（瞬间、法术的萦绕，离开堆叠进坟场时才触发）
    HauntMark,
    /// 史诗：记下这个咒语，之后你每个维持开始时复制它，你不能再施放咒语
    EpicStart,
    /// 史诗：复制记下的第 i 个咒语
    EpicCopy(usize),
    /// 涟漪 n
    Ripple(u32),
    /// 特殊动作：延缓 X（放 X 个时间指示物）
    SuspendX,
    /// 融合：主牌与副牌（按名字）一起放逐，再融合成主牌背面放回战场
    Meld { primary: String, secondary: String, tapped: bool, attacking: bool, /** 副牌还得是这个类别（`SecondaryType$`） */ secondary_type: Option<crate::card::CardType> },
}

/// 回合结束时对来源做的事。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum EndAction {
    Exile,
    ReturnToHand,
    Sacrifice,
    /// 跃迁：放逐，之后的回合可以从放逐区施放
    WarpExile,
}

impl KwEffect {
    pub fn needs_decisions(&self) -> bool {
        matches!(
            self,
            KwEffect::Gate(_)
                | KwEffect::CumulativeUpkeep(_)
                | KwEffect::MadnessWindow
                | KwEffect::SuspendCast
                | KwEffect::Cascade
                | KwEffect::ReboundWindow
                | KwEffect::MiracleReveal
                | KwEffect::MiracleWindow
                | KwEffect::Devour { .. }
                | KwEffect::Amplify(_)
                | KwEffect::Tribute(_)
                | KwEffect::Exploit
                | KwEffect::Enlist
                | KwEffect::SoulbondPair
                | KwEffect::Mutate(_)
                | KwEffect::CipherEncode
                | KwEffect::EpicCopy(_)
                | KwEffect::AuraSwap
        )
    }

    pub fn shift(&mut self, offset: usize) {
        if let KwEffect::Gate(g) = self {
            if let Who::Slot(i) = &mut g.payer {
                *i += offset;
            }
            for part in &mut g.cost.parts {
                if let Some(i) = crate::card::cost::parts::target_slot_mut(part) {
                    *i += offset;
                }
            }
        }
        if let KwEffect::MustBlockSource(Who::Slot(i)) | KwEffect::Mutate(i) | KwEffect::HauntExile(i) = self {
            *i += offset;
        }
    }
}

/// 触发的附加定义：插入式条件（603.4）、每回合次数等。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct TriggerExt {
    /// 触发时要成立的条件；`recheck` 时结算时再查一次（插入式「如果」）
    pub condition: Option<Condition>,
    /// 每回合最多触发几次
    pub per_turn: Option<u32>,
    /// 立即生效、不用堆叠（法术力触发一类，`Static$ True`）
    pub immediate: bool,
    /// 施放者本回合施放的第几个咒语（`ActivatorThisTurnCast$ EQ2`）
    pub nth_spell: Option<(crate::card::filter::valid::Cmp, i32)>,
    /// 施放的咒语要以符合的对象为目标（`TargetsValid$`）
    pub targets_valid: Option<ValidExpr>,
    /// 抓的是本回合第几张（`Number$`）
    pub draw_number: Option<u32>,
    /// 触发、替代这一块的通用参数（card/trx.rs）
    pub trx: Option<Box<crate::card::trigger::params::TrxExt>>,
    /// 这是后援（702.165）的触发：「后援异能」认它
    pub backup: bool,
}

/// `UnlessCost$` 一族参数 → 放在效果节点前面的闸门。`last_slot` 用来解析默认的付费者（目标的操控者）。
pub fn take_unless(p: &mut Params, svars: &BTreeMap<String, String>, last_slot: Option<usize>) -> Result<Option<Gate>, Unsupported> {
    let Some(cost_text) = p.take("UnlessCost") else {
        for k in ["UnlessPayer", "UnlessSwitched", "UnlessResolveSubs"] {
            if p.peek(k).is_some() {
                return Err(Unsupported(format!("{k} 没有 UnlessCost")));
            }
        }
        return Ok(None);
    };
    p.take("UnlessAI");
    let (mut cost, x) = cost_with_x(&cost_text, svars)?;
    // 「让目标牌手抓牌」「在目标上放指示物」：落在这条异能最近的目标位上（card/cost/parts.rs 先记成第 0 个）
    for part in &mut cost.parts {
        if let Some(i) = crate::card::cost::parts::target_slot_mut(part) {
            *i = last_slot.ok_or_else(|| Unsupported("费用落在目标上但没有目标".into()))?;
        }
    }
    // 「每个风指示物付 {G}」：X 只能用这种颜色付
    if let Some(c) = p.take("UnlessColor") {
        if cost.mana.x == 0 {
            return Err(Unsupported("UnlessColor 的费用没有 X".into()));
        }
        let word = match c.trim() {
            "W" => "White",
            "U" => "Blue",
            "B" => "Black",
            "R" => "Red",
            "G" => "Green",
            o => o,
        };
        cost.mana.x_colors = crate::card::effects::flow_rare::x_colors(word)?;
    }
    let payer = match p.take("UnlessPayer") {
        None => match last_slot {
            Some(i) => Who::Defined(Defined::TargetedController(i)),
            None => return Err(Unsupported("除非费用没有付费者".into())),
        },
        Some(d) => match d.as_str() {
            "Player" => Who::Defined(Defined::EachPlayer),
            // 「目标牌手可以……」：这条异能最近的目标位
            "Player.targetedBy" => crate::card::ability::parse_defined("Targeted", last_slot)?,
            "Opponent" | "Player.Opponent" => Who::Defined(Defined::Opponents),
            other => crate::card::ability::parse_defined(other, last_slot)?,
        },
    };
    let switched = p.flag("UnlessSwitched");
    let subs_when = match p.take("UnlessResolveSubs").as_deref() {
        None => None,
        Some("WhenPaid") => Some(true),
        Some("WhenNotPaid") => Some(false),
        Some(o) => return Err(Unsupported(format!("UnlessResolveSubs {o}"))),
    };
    let kind = GateKind::Branch { main: 1, subs: 0, main_when_paid: switched, subs_when };
    // 付任意多次：只认纯法术力的费用（按次数乘上去就行）
    let times = match p.take("UnlessTimes") {
        None => None,
        Some(name) => {
            if !cost.parts.is_empty() || cost.tap || cost.untap || x.is_some() || !switched {
                return Err(Unsupported(format!("付任意多次的费用 {cost_text}")));
            }
            let max = p.take("UnlessTimesMax").map(|m| m.trim().parse::<u32>().map_err(|_| Unsupported(format!("AnnounceMax {m}")))).transpose()?;
            Some(Box::new(GateTimes { name, max }))
        }
    };
    // 「付任意多的生命，不超过……」：X 是付的时候选的（`Count$xPaid`），只认生命这一项里的 X
    let choose_x = match p.take("UnlessXMax") {
        None => None,
        Some(m) => {
            let chosen = svars.get("X").is_some_and(|v| v.trim() == "Count$xPaid");
            let rest: Vec<&crate::card::CostPart> = cost.parts.iter().filter(|p| !matches!(p, crate::card::CostPart::Mandatory)).collect();
            let life_x = cost.mana.is_free() && matches!(rest.as_slice(), [crate::card::CostPart::Scaled { base, n: Some(_) }] if matches!(**base, crate::card::CostPart::PayLife(_)));
            if !chosen || !life_x || times.is_some() {
                return Err(Unsupported(format!("XMax 的费用 {cost_text}")));
            }
            Some(Some(Amount::parse(&m, svars)?))
        }
    };
    let x = if choose_x.is_some() { None } else { x };
    Ok(Some(Gate { cost, payer, x, kind, times, choose_x }))
}

/// 「这笔费用付任意多次」（`Cost$ Mana<2 R\NumTimes> | Announce$ NumTimes | AnnounceMax$ 3`）：
/// 认出来就拿走 Announce 两个参数，返回单次的费用与次数的记法；不是这种写法原样返回。
pub fn take_times_cost(c: &str, p: &mut Params) -> Result<(String, Option<Box<GateTimes>>), Unsupported> {
    let Some((cost, name)) = c.strip_prefix("Mana<").and_then(|r| r.strip_suffix('>')).and_then(|r| r.split_once('\\')) else { return Ok((c.to_string(), None)) };
    if p.peek("Announce") != Some(name) {
        return Ok((c.to_string(), None));
    }
    p.take("Announce");
    let max = p.take("AnnounceMax").map(|m| m.trim().parse::<u32>().map_err(|_| Unsupported(format!("AnnounceMax {m}")))).transpose()?;
    Ok((cost.to_string(), Some(Box::new(GateTimes { name: name.to_string(), max }))))
}

/// 费用里的 X 由 SVar 给出（`UnlessCost$ X`、`Cost$ X`）。
pub fn cost_with_x(text: &str, svars: &BTreeMap<String, String>) -> Result<(Cost, Option<Amount>), Unsupported> {
    let t = text.trim();
    // `UnlessCost$ Y` 这种整个费用就是一个 SVar
    if !t.is_empty() && t.chars().all(|c| c.is_ascii_alphabetic()) && t != "X" && svars.contains_key(t) && crate::card::cost::Cost::parse(t).is_err() {
        let amount = Amount::parse(t, svars)?;
        return Ok((Cost::parse("X")?, Some(amount)));
    }
    let mut cost = Cost::parse(t)?;
    // 结算中途付的费用里没有别的 X（法术力 X、数量是 X 的项）时，`XMin1` 管不着什么：
    // 留着它，闸门按 X=0 判「X 至少 1」不成立，整笔费用被当成付不起、连问都不问（DIY：`XMin1 tapXType<Any/…+withTotalPowerGE3>`）
    let other_x = |c: &Cost| c.mana.x > 0 || c.parts.iter().any(|p| matches!(p, CostPart::SubCounterX { .. } | CostPart::Scaled { n: Some(Amount::X), .. }));
    if !other_x(&cost) {
        cost.parts.retain(|p| !matches!(p, CostPart::MinX(_)));
    }
    let x = if other_x(&cost) && svars.contains_key("X") { Some(Amount::parse("X", svars)?) } else { None };
    Ok((cost, x))
}

/// `PlayerTurn$`／`OpponentTurn$`：写成 False 是反过来的条件（「除非是你的回合」，Horned Loch-Whale），不是没写。
pub fn take_turn_conditions(p: &mut Params) -> Result<Vec<Condition>, Unsupported> {
    let mut out = Vec::new();
    for (key, yes, no) in [("PlayerTurn", Condition::YourTurn, Condition::NotYourTurn), ("OpponentTurn", Condition::NotYourTurn, Condition::YourTurn)] {
        match p.take(key).as_deref() {
            None => {}
            Some("True") => out.push(yes),
            Some("False") => out.push(no),
            Some(x) => return Err(Unsupported(format!("{key} {x}"))),
        }
    }
    Ok(out)
}

/// 触发的通用条件参数（`IsPresent$`、`CheckSVar$`、`PlayerTurn$`……）。
pub fn take_trigger_condition(p: &mut Params, svars: &BTreeMap<String, String>) -> Result<Option<Condition>, Unsupported> {
    let mut conds: Vec<Condition> = Vec::new();
    while let Some(c) = crate::card::ability::take_static_condition(p, svars)? {
        conds.push(c);
    }
    // 第二个 CheckSVar
    for (key, cmp_key) in [("CheckSecondSVar", "SecondSVarCompare"), ("CheckThirdSVar", "ThirdSVarCompare")] {
        if let Some(v) = p.take(key) {
            let (cmp, rhs) = crate::card::count::turn_stats::parse_cmp(&p.take(cmp_key).unwrap_or_else(|| "GE1".into()), svars)?;
            conds.push(crate::card::count::turn_stats::compare(Amount::parse(&v, svars)?, cmp, rhs));
        }
    }
    conds.extend(take_turn_conditions(p)?);
    for (key, c) in [("Threshold", Condition::Threshold), ("Delirium", Condition::Delirium), ("Metalcraft", Condition::Metalcraft), ("Hellbent", Condition::Hellbent)] {
        if p.flag(key) {
            conds.push(c);
        }
    }
    Ok(match conds.len() {
        0 => None,
        1 => conds.pop(),
        _ => Some(Condition::All(conds)),
    })
}

/// 关键字这一块补的触发模式。不认识返回 None。
pub fn kw_trigger_mode(name: &str, p: &mut Params) -> Result<Option<crate::card::TriggerMode>, Unsupported> {
    use crate::card::TriggerMode as M;
    let valid = |p: &mut Params, key: &str| p.take(key).map(|v| ValidExpr::parse(&v)).transpose();
    let combat = |p: &mut Params| -> Result<Option<bool>, Unsupported> {
        Ok(match p.take("CombatDamage").as_deref() {
            None => None,
            Some("True") => Some(true),
            Some("False") => Some(false),
            Some(x) => return Err(Unsupported(format!("CombatDamage {x}"))),
        })
    };
    Ok(Some(match name {
        "DamageDoneOnce" => M::DamageDoneOnce { source: valid(p, "ValidSource")?, target: valid(p, "ValidTarget")?, combat: combat(p)? },
        "DamageDealtOnce" => M::DamageDealtOnce { source: valid(p, "ValidSource")?, target: valid(p, "ValidTarget")?, combat: combat(p)? },
        "Taps" => M::Taps { valid: valid(p, "ValidCard")? },
        "Untaps" => M::Untaps { valid: valid(p, "ValidCard")? },
        "BecomesTarget" => {
            // ValidSource$ Spell / SpellAbility / SpellAbility.OppCtrl……
            let (spell_only, by, source) = match p.take("ValidSource").as_deref() {
                None => (false, None, None),
                Some(s) => {
                    let (head, rest) = s.split_once('.').unwrap_or((s, ""));
                    let spell_only = match head {
                        "Spell" => Some(true),
                        "SpellAbility" | "Card" => Some(false),
                        _ => None,
                    };
                    let by = match rest {
                        "" => Some(None),
                        "YouCtrl" => Some(Some(ValidExpr::parse("You")?)),
                        "OppCtrl" => Some(Some(ValidExpr::parse("Opponent")?)),
                        _ => None,
                    };
                    match (spell_only, by) {
                        (Some(so), Some(by)) => (so, by, None),
                        // 其余写法（灵气咒语、瞬间或法术、你操控的异能、只指定它一个的异能……）按堆叠上的种类判（card::slot）
                        _ => (false, None, Some(crate::card::slot::parse_stack_kinds(s).map_err(|_| Unsupported(format!("成为目标的来源 {s}")))?)),
                    }
                }
            };
            M::BecomesTarget { valid: valid(p, "ValidTarget")?, spell_only, by, source }
        }
        "ChangesZoneAll" => M::ChangesZoneAll {
            origin: crate::card::ability::parse_zones_opt(p.take("Origin"))?,
            destination: crate::card::ability::parse_zones_opt(p.take("Destination"))?,
            valid: valid(p, "ValidCards")?,
        },
        "Sacrificed" => M::Sacrificed { valid: valid(p, "ValidCard")?, player: valid(p, "ValidPlayer")? },
        "Cycled" => M::Cycled { valid: valid(p, "ValidCard")?, player: valid(p, "ValidPlayer")? },
        "AttackerBlockedByCreature" => M::AttackerBlockedByCreature { attacker: valid(p, "ValidCard")?, blocker: valid(p, "ValidBlocker")? },
        "AttackerUnblocked" => M::AttackerUnblocked { valid: valid(p, "ValidCard")? },
        "TapsForMana" => M::TapsForMana { valid: valid(p, "ValidCard")?, activator: valid(p, "Activator")? },
        "CounterAddedOnce" | "CounterAdded" => {
            if p.peek("ValidSource").is_some() || p.peek("CounterAmount").is_some() {
                return Err(Unsupported(format!("触发 {name} 的来源／数量条件")));
            }
            let kind = p.take("CounterType").map(|k| crate::card::CounterKind::parse(&k));
            M::CounterAdded { valid: valid(p, "ValidCard")?, player: valid(p, "ValidPlayer")?, kind, each: name == "CounterAdded" }
        }
        "AbilityCast" => {
            match p.take("ValidSA").as_deref() {
                None | Some("SpellAbility.!ManaAbility") | Some("Activated") | Some("Activated.!ManaAbility") => {}
                // 带异能种类的筛选并进「施放咒语或起动异能」（card/trigger/modes.rs）
                Some(x) => return crate::card::trigger::modes::compile_ability_cast(p, x).map(Some),
            }
            M::AbilityCast { valid: valid(p, "ValidCard")?, activator: valid(p, "ValidActivatingPlayer")? }
        }
        "LandPlayed" => M::LandPlayed { valid: valid(p, "ValidCard")? },
        "LifeLost" => M::LifeLost { player: valid(p, "ValidPlayer")? },
        // 施放或复制（Magecraft）：复制咒语也触发
        "SpellCastOrCopy" => M::SpellCast { valid: valid(p, "ValidCard")?, activator: valid(p, "ValidActivatingPlayer")?, or_copy: true },
        "DiscardedAll" => M::DiscardedAll { player: valid(p, "ValidPlayer")?, valid: valid(p, "ValidCard")? },
        "Exploited" => M::Exploited { valid: valid(p, "ValidCard")?, source: valid(p, "ValidSource")? },
        "Mutates" => M::Mutates { valid: valid(p, "ValidCard")? },
        _ => return Ok(None),
    }))
}

/// 一段区域写法里有没有某个区。
pub fn zone_in(list: &Option<Vec<Zone>>, z: Zone) -> bool {
    list.as_ref().map_or(true, |l| l.contains(&z))
}

/// 能被当成「就是这张牌自己」的筛选（`Card.Self`、`Creature.Self`）。
pub fn valid_is_self(v: &ValidExpr) -> bool {
    v.alts.len() == 1 && v.alts[0].props.iter().any(|p| *p == crate::card::filter::valid::Prop::Itself)
}

/// 「改数量／改产法术力」一类替代（ReplaceEffect、ReplaceDamage、ReplaceCounter、ReplaceToken、ReplaceMana）。
/// 不是这几类返回 None，由调用处按一般异能编译。
pub fn compile_replace_value(body: &str, event: &crate::card::ReplEvent, svars: &BTreeMap<String, String>) -> Result<Option<crate::card::ReplAction>, Unsupported> {
    use crate::card::{ReplAction, ReplEvent};
    let mut p = Params::parse(body)?;
    let Some(api) = p.peek("DB").map(str::to_string) else { return Ok(None) };
    // 原数量的写法：`ReplaceCount$DamageAmount/Twice` 这类交给计数表达式
    let amount = |v: &str| -> Result<Amount, Unsupported> {
        if svars.contains_key(v) || v.parse::<i32>().is_ok() {
            return Amount::parse(v, svars);
        }
        let mut sv = svars.clone();
        sv.insert("__ReplaceValue".into(), v.to_string());
        Amount::parse("__ReplaceValue", &sv)
    };
    // 「改为多加一颗骰的点数」：先掷骰（点数存进 ResultSVar$），子异能再按它改数量
    if api == "RollDice" && p.peek("ResultSVar").is_some() {
        if let Some(sub) = p.peek("SubAbility").map(str::to_string) {
            let body2 = svars.get(&sub).ok_or_else(|| Unsupported(format!("找不到 {sub}")))?;
            if let Some(inner) = compile_replace_value(body2, event, svars)? {
                let mut roll = Params::parse(body)?;
                roll.take("SubAbility");
                let first = crate::card::ability::compile_params(roll, svars)?;
                if first.needs_decisions() {
                    return Err(Unsupported("替代效果里要做选择".into()));
                }
                return Ok(Some(ReplAction::Before(first, Box::new(inner))));
            }
        }
    }
    let action = match api.as_str() {
        "ReplaceEffect" => {
            let var = p.take("VarName").unwrap_or_default();
            // 改伤害的受影响者（转移伤害），见 card/effects/variants.rs
            if var == "Affected" && matches!(event, ReplEvent::DamageDone { .. }) {
                return crate::card::effects::variants::redirect_action(&mut p, svars).map(Some);
            }
            let ok = matches!(
                (event, var.as_str()),
                (ReplEvent::DamageDone { .. }, "DamageAmount") | (ReplEvent::GainLife { .. }, "LifeGained") | (ReplEvent::AddCounter { .. } | ReplEvent::CreateToken { .. }, "Amount")
            );
            if !ok {
                return Err(Unsupported(format!("ReplaceEffect 改 {var}")));
            }
            ReplAction::Modify(amount(&p.take("VarValue").ok_or_else(|| Unsupported("ReplaceEffect 缺 VarValue".into()))?)?)
        }
        "ReplaceSplitDamage" if matches!(event, ReplEvent::DamageDone { .. }) => return crate::card::effects::flow_rare::split_damage(&mut p, svars).map(Some),
        "ReplaceDamage" if matches!(event, ReplEvent::DamageDone { .. }) => {
            let a = amount(&p.take("Amount").unwrap_or_else(|| "1".into()))?;
            if p.flag("DivideShield") {
                ReplAction::Shield(a)
            } else {
                ReplAction::Reduce(a)
            }
        }
        "ReplaceCounter" if matches!(event, ReplEvent::AddCounter { .. }) => {
            // 从几个来源同时放时由受影响方挑一种（ChooseCounter），这里每次只放一种
            p.take("ChooseCounter");
            // 谁放的已在替代效果本身上判断（card/trx）
            p.take("ValidSource");
            if let Some(k) = p.take("ValidCounterType") {
                if !matches!(event, ReplEvent::AddCounter { kind: Some(x), .. } if *x == crate::card::CounterKind::parse(&k)) {
                    return Err(Unsupported("ReplaceCounter 的指示物种类".into()));
                }
            }
            ReplAction::Modify(amount(&p.take("Amount").ok_or_else(|| Unsupported("ReplaceCounter 缺 Amount".into()))?)?)
        }
        // 「另外再产生一个……」「改为产生……」（card/effects/params.rs）
        "ReplaceToken" if matches!(event, ReplEvent::CreateToken { .. }) && crate::card::effects::params::claims_replace_token(&p) => crate::card::effects::params::replace_token(&mut p)?,
        "ReplaceToken" if matches!(event, ReplEvent::CreateToken { .. }) => match p.take("Type").as_deref() {
            Some("Amount") => {
                let m = p.take("Amount").unwrap_or_else(|| "Twice".into());
                ReplAction::Modify(amount(&format!("ReplaceCount$TokenNum/{m}"))?)
            }
            Some("ReplaceController") => match p.take("NewController").as_deref() {
                Some("You") => ReplAction::TokenToYou,
                x => return Err(Unsupported(format!("ReplaceToken 的 NewController {x:?}"))),
            },
            // 「那些衍生物外加一个……」：ValidCard 只是重述这条替代管的衍生物
            Some("AddToken") if matches!(event, ReplEvent::CreateToken { token: Some(t), .. } if p.peek("ValidCard").is_some_and(|v| ValidExpr::parse(v).ok().as_ref() == Some(t))) => {
                p.take("ValidCard");
                p.map_insert("Type", "AddToken");
                crate::card::effects::params::replace_token(&mut p)?
            }
            t => return Err(Unsupported(format!("ReplaceToken 的 Type {t:?}"))),
        },
        // 整个换掉（`ReplaceMana$ B`：只产一点黑）或只换颜色（`ReplaceColor$ Chosen`、`ReplaceColor$ C | ReplaceOnly$ W`）
        "ReplaceMana" if matches!(event, ReplEvent::ProduceMana { .. }) && (p.peek("ReplaceMana").is_some() || p.peek("ReplaceColor").is_some()) => {
            let swap = match (p.take("ReplaceMana"), p.take("ReplaceColor")) {
                (Some(m), None) => crate::card::replacement::ManaSwap { to: crate::card::ManaProduce::parse(&m)?, exact: true, colored_only: false, only: None },
                (None, Some(c)) => {
                    let only = p.take("ReplaceOnly").map(|o| crate::card::ManaProduce::parse(&o)).transpose()?;
                    // 颜色词（`ReplaceColor$ White`）与符号同义
                    let c = match c.as_str() {
                        "White" => "W",
                        "Blue" => "U",
                        "Black" => "B",
                        "Red" => "R",
                        "Green" => "G",
                        c => c,
                    };
                    crate::card::replacement::ManaSwap { to: crate::card::ManaProduce::parse(c)?, exact: false, colored_only: only.is_none(), only }
                }
                _ => return Err(Unsupported("ReplaceMana 同时换种类与颜色".into())),
            };
            ReplAction::ManaSwap(Box::new(swap))
        }
        "ReplaceMana" if matches!(event, ReplEvent::ProduceMana { .. }) => {
            let produce = match p.take("ReplaceType") {
                None => None,
                Some(t) => Some(crate::card::ManaProduce::parse(if t == "Any" { "Any" } else { &t })?),
            };
            let times = match p.take("ReplaceAmount") {
                None => 1,
                Some(n) => n.parse().map_err(|_| Unsupported(format!("ReplaceAmount {n}")))?,
            };
            if produce.is_none() && times == 1 {
                return Err(Unsupported("ReplaceMana 没有改什么".into()));
            }
            ReplAction::Mana { produce, times }
        }
        _ => return Ok(None),
    };
    p.take("DB");
    // 改完数量接着做的事（「……然后放逐这个效果」，card/trx）
    let action = match p.take("SubAbility") {
        None => action,
        Some(sub) => {
            let body = svars.get(&sub).ok_or_else(|| Unsupported(format!("找不到 {sub}")))?;
            let then = crate::card::ability::compile(body, svars)?;
            if then.needs_decisions() || then.modes.is_some() {
                return Err(Unsupported("替代效果里要做选择".into()));
            }
            ReplAction::Then(Box::new(action), then)
        }
    };
    p.finish(&format!("替代 {api}"))?;
    Ok(Some(action))
}
