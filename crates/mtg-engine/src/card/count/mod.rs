//! SVar 计数表达式：`Count$Valid Creature.YouCtrl/Plus.1`、`Remembered$CardPower`、`Count$Compare X GE1.2.0`、
//! `PlayerCountOpponents$Amount`、`TargetedPlayer$CardsInHand`……编译成 [`CountExpr`]，结算时才取值（608.2h）。

pub mod history;
pub mod turn_stats;


use std::collections::BTreeMap;

use serde::Serialize;

use crate::card::ability::{named_condition, Amount, Condition, Defined, Who};
use crate::card::effects::flow::{parse_any_defined, MemRef};
use crate::card::filter::valid::{Cmp, ValidExpr};
use crate::card::{CounterKind, Unsupported};
use crate::mana::Color;
use crate::state::Zone;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum CountExpr {
    Num(i32),
    /// 已有的简单数值
    Simple(Amount),
    Math(Box<CountExpr>, MathOp),
    /// 这些区里符合条件的牌（每张取 `per`，没有就是张数）
    InZones { zones: Vec<Zone>, valid: ValidExpr, per: Option<Qty> },
    /// 点名的对象的某个量（张数、攻击力之和……）
    Of { who: Who, qty: Qty },
    Compare { lhs: Box<CountExpr>, cmp: Cmp, rhs: Box<CountExpr>, then: Box<CountExpr>, els: Box<CountExpr> },
    /// 条件成立取前一个，否则取后一个（`Count$Threshold.2.1`）
    Cond { cond: Box<Condition>, then: Box<CountExpr>, els: Box<CountExpr> },
    Players { set: PlayerSet, qty: PlayerQty },
    Kicked(i32, i32),
    /// 你操控的地有几种基本地类别
    Domain,
    Devotion(Vec<Color>),
    ChosenNumber,
    /// StoreSVar／掷骰结果存下的值；没存过取默认
    Stored { name: String, default: Box<CountExpr> },
    StartingLife,
    /// 本回合到目前为止的统计
    ThisTurn(TurnStat),
    /// 关键字这一块的计数（增幅了几次……），见 card::kw_more
    Kw(crate::card::keyword::rare::KwCount),
    /// 牌手、指挥官这一块的数（card::seat）
    Seat(crate::card::seat::SeatCount),
    /// 长尾写法（card/count/turn_stats.rs）
    More(Box<crate::card::count::turn_stats::MoreCount>),
    /// 第三批长尾（card/count/history.rs）
    Cnt(Box<crate::card::count::history::Cnt>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum TurnStat {
    LifeYouGained,
    LifeYouLost,
    LifeOppsLost,
    YouDrew,
    /// 你本回合面临过几次两难
    YouFacedDilemma,
    /// 你本局开始过几个额外回合（不随回合清零）
    YouBegunExtraTurnThisGame,
    /// 本回合施放过的符合条件的咒语
    Cast(ValidExpr),
    /// 本回合从战场进坟场的符合条件的牌（带量就是这些牌离场时的量之和：死去的达雷克的总攻击力）
    DiedOrPutIntoGraveyard(ValidExpr, Option<Qty>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum MathOp {
    Plus(Box<CountExpr>),
    Minus(Box<CountExpr>),
    NMinus(Box<CountExpr>),
    Times(Box<CountExpr>),
    Twice,
    Thrice,
    HalfUp,
    HalfDown,
    ThirdUp,
    ThirdDown,
    Negative,
    Abs,
    Mod(Box<CountExpr>),
    /// 乘方（`Pow.X`）
    Pow(Box<CountExpr>),
    LimitMax(Box<CountExpr>),
    LimitMin(Box<CountExpr>),
    DivDown(Box<CountExpr>),
    DivUp(Box<CountExpr>),
}

/// 一组牌上取的量。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Qty {
    Amount,
    /// 总条目数（含牌手与对象，如 `Count$RememberedSize`；区别于只数牌的 `Remembered$Amount`）
    TotalSize,
    Power,
    Toughness,
    ManaValue,
    Counters(CounterKind),
    /// 其中符合条件的张数
    Valid(ValidExpr),
    Greatest(Box<Qty>),
    Least(Box<Qty>),
    /// 牌类别种数
    CardTypes,
    /// 这张牌（记下类别的那个永久物）上记下了几种生物类别（`CardNumNotedTypes`，Volo）
    NotedTypes,
    /// 颜色种数
    Colors,
    /// 不同牌名数
    DifferentNames,
    /// 这些牌都有某个共同的牌类别时是张数，否则是 0（Rowdy Crew、All Good Things）
    SharesCardTypes,
    /// 不同攻击力／法术力值的个数
    DifferentPowers,
    DifferentManaValues,
    /// 不同法术力费用的个数（{2}{B} 和 {1}{B}{B} 算两种；没有法术力费用的牌不算）
    DifferentManaCosts,
    /// 攻防之和
    SumPT,
    /// 施放它时付的法术力点数／颜色数
    ManaSpent,
    Converge,
    /// 永久物上攻防贴纸的力量／防御力之和（Ambassador Blorpityblorpboop）
    StickerPower,
    StickerToughness,
    /// 法术力费用里的通用法术力点数（`TriggeredManaCostGeneric`）
    GenericMana,
    /// 第三批长尾（card/count/history.rs）
    Cnt(crate::card::count::history::CntQty),
    /// `RememberedLKI$…`、`ImprintedLKI$…`：记下的牌刚从战场离开的，按它离场前最后的样子取量（608.2h）。
    /// 记忆里存的是新对象（之后「不是记下的那张」之类的筛选要认得坟场里那张），只有取量时回头看
    Lki(Box<Qty>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum PlayerSet {
    All,
    Opponents,
    /// 已经输掉这盘游戏的牌手
    Lost,
    You,
    Defined(Who),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum PlayerQty {
    /// 人数
    Amount,
    Life,
    CardsInHand,
    CardsInLibrary,
    CardsInGraveyard,
    /// 他操控（或拥有，按条件写法）的符合条件的永久物数
    Valid(ValidExpr),
    Highest(Box<PlayerQty>),
    Lowest(Box<PlayerQty>),
    /// 长尾写法（card/count/turn_stats.rs）
    More(Box<crate::card::count::turn_stats::MorePQty>),
}

/// 失去生命的效果结算完记下的「这样失去的生命」（crate::resolve 写入）。
pub const AF_LIFE_LOST: &str = "AFLifeLost";

/// SVar 里某个名字会不会在结算时被改写（StoreSVar／掷骰结果）。
fn stored_name(name: &str, svars: &BTreeMap<String, String>) -> bool {
    name == AF_LIFE_LOST || crate::card::effects::params::is_stored_name(name) || svars.contains_key(&format!("{name}\u{1}stored")) || svars.values().any(|v| {
        (v.contains("StoreSVar") && v.split('|').any(|p| p.trim() == format!("SVar$ {name}")))
            || v.split('|').any(|p| matches!(p.trim().split_once('$'), Some(("ResultSVar" | "ChosenSVar" | "OtherSVar", n)) if n.trim() == name))
            // 「付任意多次」宣告的次数（card::keyword::additions 的 GateTimes 写入）
            || (name != "X" && v.split('|').any(|p| matches!(p.trim().split_once('$'), Some(("Announce", n)) if n.trim() == name)))
            // 掷骰顺带记下的（card/effects/flow_rare.rs 的 DiceMore）
            || (v.contains("EvenOddResults$") && matches!(name, "EvenResults" | "OddResults"))
            || (v.contains("DifferentResults$") && name == "DifferentResults")
            || (v.contains("NoteDoubles$") && name == "Doubles")
            || (v.contains("MaxRollsResults$") && name == "MaxRolls")
        // 掷硬币赢／输的次数由 card::effects::params::StoredScope 登记（连异能行上的掷硬币也算）
    })
}

/// SVar 名字或数字 → 表达式（给 `/Plus.X` 之类的第二个数用）。
fn operand(s: &str, cx: Cx, depth: usize) -> Result<CountExpr, Unsupported> {
    if let Ok(n) = s.trim().parse::<i32>() {
        return Ok(CountExpr::Num(n));
    }
    // 直接写在里面的表达式（`Compare ReplacedCard$CardManaCost LE4…`）
    if s.contains('$') && !cx.svars.contains_key(s.trim()) {
        return expr(s, cx, depth + 1);
    }
    // 付费时定下的量（这样移去的指示物数），按那次起动记
    if s.trim() == "CostCountersRemoved" && !cx.svars.contains_key(s.trim()) {
        return Ok(CountExpr::Cnt(Box::new(crate::card::count::history::Cnt::CostPaid(crate::card::count::history::PaidWhat::CountersRemoved))));
    }
    // 只由 StoreSVar／掷骰写入、没有定义初值的名字：没写过是 0
    if !cx.svars.contains_key(s.trim()) && stored_name(s.trim(), cx.svars) {
        return Ok(CountExpr::Stored { name: s.trim().to_string(), default: Box::new(CountExpr::Num(0)) });
    }
    let body = cx.svars.get(s.trim()).ok_or_else(|| Unsupported(format!("数值 {s}")))?;
    let e = expr(body, cx, depth + 1)?;
    Ok(if stored_name(s.trim(), cx.svars) { CountExpr::Stored { name: s.trim().to_string(), default: Box::new(e) } } else { e })
}

/// 解析时知道的目标位：自己的（own）和最近的（last）。数值里的 `Targeted$…` 据此落到具体目标位上。
#[derive(Clone, Copy)]
struct Cx<'a> {
    svars: &'a BTreeMap<String, String>,
    own: Option<usize>,
    last: Option<usize>,
}

/// SVar 名 → 数值：结算时会被改写的包成 Stored。给 Amount::parse 用。
pub fn parse_named(name: &str, svars: &BTreeMap<String, String>) -> Result<Option<Amount>, Unsupported> {
    if !stored_name(name, svars) {
        return Ok(None);
    }
    let cx = Cx { svars, own: None, last: None };
    let default = match svars.get(name) {
        Some(body) => expr(body, cx, 0)?,
        None => CountExpr::Num(0),
    };
    Ok(Some(Amount::Expr(Box::new(CountExpr::Stored { name: name.to_string(), default: Box::new(default) }))))
}

/// 一段 SVar 值（`Count$…`、`Number$…`、`Remembered$…`）→ 数值。
pub fn parse_body(body: &str, svars: &BTreeMap<String, String>) -> Result<Amount, Unsupported> {
    parse_body_at(body, svars, None, None)
}

pub fn parse_body_at(body: &str, svars: &BTreeMap<String, String>, own: Option<usize>, last: Option<usize>) -> Result<Amount, Unsupported> {
    Ok(match expr(body, Cx { svars, own, last }, 0)? {
        CountExpr::Num(n) => Amount::Fixed(n),
        CountExpr::Simple(a) => a,
        e => Amount::Expr(Box::new(e)),
    })
}

fn expr(body: &str, cx: Cx, depth: usize) -> Result<CountExpr, Unsupported> {
    if depth > 8 {
        return Err(Unsupported("计数嵌套太深".into()));
    }
    let bad = || Unsupported(format!("计数 {body}"));
    let body = body.trim();
    if let Ok(n) = body.parse::<i32>() {
        return Ok(CountExpr::Num(n));
    }
    // `4-X`：定数减一个 SVar
    if let Some((a, b)) = body.split_once('-') {
        if let (Ok(n), true) = (a.parse::<i32>(), !b.is_empty() && b.chars().all(|c| c.is_ascii_alphanumeric())) {
            return Ok(CountExpr::Math(Box::new(operand(b, cx, depth)?), MathOp::NMinus(Box::new(CountExpr::Num(n)))));
        }
    }
    // 算子挂在最后：`…/Plus.2/Twice` 从左到右套
    let mut parts = body.split('/');
    let head = parts.next().unwrap_or("");
    // 自己这一段认不出来就报整段；嵌套的 SVar 认不出来报里面那段（更准）
    let own = |u: &Unsupported| {
        let inner = u.0.strip_prefix("计数 ").or_else(|| u.0.strip_prefix("数值 "));
        inner.is_some_and(|i| body.contains(i.trim()))
    };
    let mut e = head_expr(head, cx, depth).map_err(|u| if own(&u) { bad() } else { u })?;
    for op in parts {
        e = CountExpr::Math(Box::new(e), math_op(op, cx, depth)?);
    }
    Ok(e)
}

fn math_op(op: &str, cx: Cx, depth: usize) -> Result<MathOp, Unsupported> {
    let (name, arg) = match op.split_once('.') {
        Some((n, a)) => (n, Some(a)),
        None => (op, None),
    };
    let arg = |cx: Cx| -> Result<Box<CountExpr>, Unsupported> { Ok(Box::new(operand(arg.ok_or_else(|| Unsupported(format!("算子 {op}")))?, cx, depth)?)) };
    Ok(match name {
        "Plus" => MathOp::Plus(arg(cx)?),
        "NMinus" => MathOp::NMinus(arg(cx)?),
        "Minus" => MathOp::Minus(arg(cx)?),
        "Times" => MathOp::Times(arg(cx)?),
        "Twice" => MathOp::Twice,
        "Thrice" => MathOp::Thrice,
        "HalfUp" => MathOp::HalfUp,
        "HalfDown" => MathOp::HalfDown,
        "ThirdUp" => MathOp::ThirdUp,
        "ThirdDown" => MathOp::ThirdDown,
        "Negative" => MathOp::Negative,
        "Abs" => MathOp::Abs,
        "Mod" => MathOp::Mod(arg(cx)?),
        "Pow" => MathOp::Pow(arg(cx)?),
        "LimitMax" => MathOp::LimitMax(arg(cx)?),
        "LimitMin" => MathOp::LimitMin(arg(cx)?),
        "DivideEvenlyDown" => MathOp::DivDown(arg(cx)?),
        "DivideEvenlyUp" => MathOp::DivUp(arg(cx)?),
        _ => return Err(Unsupported(format!("算子 {op}"))),
    })
}

pub(crate) fn qty(s: &str) -> Result<Qty, Unsupported> {
    let bad = || Unsupported(format!("计数 {s}"));
    Ok(match s {
        "Amount" | "Size" => Qty::Amount,
        "CardPower" => Qty::Power,
        "CardToughness" => Qty::Toughness,
        "CardManaCost" | "CardManaCostLKI" => Qty::ManaValue,
        "CardTypes" => Qty::CardTypes,
        "CardNumNotedTypes" => Qty::NotedTypes,
        "Colors" | "CardNumColors" => Qty::Colors,
        "DifferentCardNames" => Qty::DifferentNames,
        "SharesCardTypes" => Qty::SharesCardTypes,
        "DifferentCardPower" => Qty::DifferentPowers,
        "DifferentCardManaCost" => Qty::DifferentManaValues,
        "CardSumPT" => Qty::SumPT,
        "CastTotalManaSpent" => Qty::ManaSpent,
        "Converge" => Qty::Converge,
        "StickerPower" => Qty::StickerPower,
        "StickerToughness" => Qty::StickerToughness,
        s => {
            if let Some(k) = s.strip_prefix("CardCounters.") {
                return Ok(Qty::Counters(CounterKind::parse_count(k)));
            }
            if let Some(v) = s.strip_prefix("Valid ") {
                return Ok(Qty::Valid(ValidExpr::parse(v)?));
            }
            if let Some(q) = s.strip_prefix("Greatest") {
                return Ok(Qty::Greatest(Box::new(qty(q)?)));
            }
            if let Some(q) = s.strip_prefix("Least") {
                return Ok(Qty::Least(Box::new(qty(q)?)));
            }
            if let Some(q) = crate::card::count::history::parse_qty(s)? {
                return Ok(Qty::Cnt(q));
            }
            return Err(bad());
        }
    })
}

pub(crate) fn player_qty_pub(s: &str) -> Result<PlayerQty, Unsupported> {
    player_qty(s)
}

fn player_qty(s: &str) -> Result<PlayerQty, Unsupported> {
    Ok(match s {
        "Amount" => PlayerQty::Amount,
        "LifeTotal" => PlayerQty::Life,
        "CardsInHand" => PlayerQty::CardsInHand,
        "CardsInLibrary" => PlayerQty::CardsInLibrary,
        "CardsInGraveyard" => PlayerQty::CardsInGraveyard,
        s => {
            if let Some(v) = s.strip_prefix("Valid ") {
                return Ok(PlayerQty::Valid(ValidExpr::parse(v)?));
            }
            if let Some(q) = s.strip_prefix("Highest") {
                return Ok(PlayerQty::Highest(Box::new(player_qty(q)?)));
            }
            if let Some(q) = s.strip_prefix("Lowest") {
                return Ok(PlayerQty::Lowest(Box::new(player_qty(q)?)));
            }
            if let Some(m) = crate::card::count::turn_stats::parse_pqty(s)? {
                return Ok(PlayerQty::More(Box::new(m)));
            }
            return Err(Unsupported(format!("计数 {s}")));
        }
    })
}

fn zone_word(z: &str) -> Option<Zone> {
    Some(match z {
        "Battlefield" => Zone::Battlefield,
        "Graveyard" => Zone::Graveyard,
        "Hand" => Zone::Hand,
        "Library" => Zone::Library,
        "Exile" => Zone::Exile,
        "Stack" => Zone::Stack,
        "Command" => Zone::Command,
        "Sideboard" => Zone::Sideboard,
        _ => return None,
    })
}

/// 现成写法不认的，交给第三批长尾（card/count/history.rs）；那边也不认就报原来的原因。
fn head_expr(head: &str, cx: Cx, depth: usize) -> Result<CountExpr, Unsupported> {
    // 「生出它的那条异能」：反身触发、效果的数值取父异能那边的；我们的父子共用来源与触发上下文
    let head = head.strip_prefix("Spawner>").unwrap_or(head);
    match head_expr_base(head, cx, depth) {
        Ok(e) => Ok(e),
        Err(u) => {
            let Some((kind, rest)) = head.strip_prefix("CastSA>").unwrap_or(head).split_once('$') else { return Err(u) };
            let op = |s: &str| operand(s, cx, depth);
            let found = if kind == "Count" {
                crate::card::count::history::parse_count(rest, &op, &|q| qty(q))?.map(|c| CountExpr::Cnt(Box::new(c)))
            } else {
                crate::card::count::history::parse_head(kind, rest, cx.own, cx.last, &op, &|q| qty(q))?
            };
            found.ok_or(u)
        }
    }
}

fn head_expr_base(head: &str, cx: Cx, depth: usize) -> Result<CountExpr, Unsupported> {
    let bad = || Unsupported(format!("计数 {head}"));
    // `CastSA>…`：按施放它的那次施放取值；我们的施放信息本来就记在牌上
    let head = head.strip_prefix("CastSA>").unwrap_or(head);
    let (kind, rest) = head.split_once('$').ok_or_else(bad)?;
    if let Some(e) = crate::card::seat::count_expr(kind, rest) {
        return Ok(CountExpr::Seat(e));
    }
    match kind {
        "Number" => return rest.trim().parse().map(CountExpr::Num).map_err(|_| bad()),
        "SVar" => return operand(rest, cx, depth),
        "Count" => {}
        // 替代效果里被替代的那件事的数量（伤害、得到的生命、指示物、衍生物……）
        "ReplaceCount" if matches!(rest.split('/').next(), Some("DamageAmount" | "LifeGained" | "CounterNum" | "TokenNum" | "Amount")) => {
            return Ok(CountExpr::Simple(Amount::TriggeredAmount));
        }
        k if k.starts_with("PlayerCount") => {
            let set = match &k["PlayerCount".len()..] {
                "Players" | "" => PlayerSet::All,
                "Opponents" => PlayerSet::Opponents,
                // 已经输掉这盘游戏的牌手（身份局「每有一位牌手出局」）
                "Lost" => PlayerSet::Lost,
                "PropertyYou" => PlayerSet::You,
                "Remembered" => PlayerSet::Defined(Who::Defined(Defined::Mem(MemRef::Remembered))),
                s if s.starts_with("Defined") => PlayerSet::Defined(parse_any_defined(&s["Defined".len()..], cx.own, cx.last)?),
                _ => return Err(bad()),
            };
            return Ok(CountExpr::Players { set, qty: player_qty(rest)? });
        }
        "TargetedPlayer" | "ThisTargetedPlayer" => {
            return Ok(CountExpr::Players { set: PlayerSet::Defined(parse_any_defined(kind, cx.own, cx.last)?), qty: player_qty(rest)? });
        }
        "TriggeredPlayer" | "TriggeredActivator" => {
            return Ok(CountExpr::Players { set: PlayerSet::Defined(Who::Defined(Defined::TriggeredPlayer)), qty: player_qty(rest)? });
        }
        "Remembered" | "RememberedLKI" | "Imprinted" | "ImprintedLKI" | "ChosenCard" | "Targeted" | "ParentTargeted" | "TargetedLKICopy" | "TriggeredCard" | "TriggeredCardLKICopy"
        | "TriggeredNewCardLKICopy" | "Enchanted" | "Equipped" | "DelayTriggerRemembered" | "DelayTriggerRememberedLKI" | "ReplacedCard" | "Sacrificed" | "SacrificedLKI" | "Discarded" => {
            let who = parse_any_defined(kind, cx.own, cx.last)?;
            // `RememberedLKI$Valid Card.X$CardPower`：先按条件筛，再取量（见 card::filter_x）
            if let Some(r) = crate::card::filter::players_defined::count_where(&who, rest) {
                return r;
            }
            // `Remembered$Valid Creature/Plus.1`：Valid 后面整段是筛选
            let q = qty(rest)?;
            // 带 LKI 的点名取的是离场前的量（吞噬血肉：牺牲的生物离场前的防御力）
            let q = if kind.ends_with("LKI") && q != Qty::Amount { Qty::Lki(Box::new(q)) } else { q };
            return Ok(CountExpr::Of { who, qty: q });
        }
        "TriggerCount" if rest == "Amount" => return Ok(CountExpr::Simple(Amount::TriggeredAmount)),
        // 触发它的那条法术力异能产了几点（触发上下文记了数量）
        "TriggeredSpellAbility" if rest == "AmountManaProduced" => return Ok(CountExpr::Simple(Amount::TriggeredAmount)),
        // 宣告进攻触发里的进攻者数（触发上下文记了数量）
        "TriggerObjectsAttackers" if rest == "Amount" => return Ok(CountExpr::Simple(Amount::TriggeredAmount)),
        // 触发它的那一批进攻者（「每当一个或数个树妖攻击」只有树妖），不是那位牌手受到的全部进攻者
        "TriggeredAttackers" => {
            let who = Who::Defined(Defined::Mem(MemRef::TriggerRemembered));
            if let Some(r) = crate::card::filter::players_defined::count_where(&who, rest) {
                return r;
            }
            return Ok(CountExpr::Of { who, qty: qty(rest)? });
        }
        // 目标的操控者：落到目标位上；没有目标位可落时是整项目标的操控者
        "TargetedController" => {
            let who = match cx.own.or(cx.last) {
                Some(i) => Who::Defined(Defined::TargetedController(i)),
                None => Who::Defined(Defined::Mem(MemRef::Controller(Box::new(MemRef::Targeted)))),
            };
            return Ok(CountExpr::Players { set: PlayerSet::Defined(who), qty: player_qty(rest)? });
        }
        // 其余点名：对象取牌上的量，牌手取牌手的量
        k => {
            let who = parse_any_defined(k, cx.own, cx.last).map_err(|_| bad())?;
            return match qty(rest) {
                Ok(q) => Ok(CountExpr::Of { who, qty: q }),
                Err(_) => Ok(CountExpr::Players { set: PlayerSet::Defined(who), qty: player_qty(rest)? }),
            };
        }
    }
    // Count$…
    let simple = |a: Amount| Ok(CountExpr::Simple(a));
    match rest {
        "xPaid" => return simple(Amount::X),
        "CardsInYourHand" => return simple(Amount::CardsInYourHand),
        "YourLifeTotal" => return simple(Amount::YourLife),
        "CardPower" => return simple(Amount::SourcePower),
        "CardToughness" => return simple(Amount::SourceToughness),
        "ChosenNumber" => return Ok(CountExpr::ChosenNumber),
        "YourStartingLife" => return Ok(CountExpr::StartingLife),
        "OppGreatestLifeTotal" => return Ok(CountExpr::Players { set: PlayerSet::Opponents, qty: PlayerQty::Highest(Box::new(PlayerQty::Life)) }),
        "Domain" => return Ok(CountExpr::Domain),
        "LifeYouGainedThisTurn" => return Ok(CountExpr::ThisTurn(TurnStat::LifeYouGained)),
        "LifeYouLostThisTurn" => return Ok(CountExpr::ThisTurn(TurnStat::LifeYouLost)),
        "LifeOppsLostThisTurn" => return Ok(CountExpr::ThisTurn(TurnStat::LifeOppsLost)),
        "YouDrewThisTurn" => return Ok(CountExpr::ThisTurn(TurnStat::YouDrew)),
        "YouFaceDilemmaThisTurn" => return Ok(CountExpr::ThisTurn(TurnStat::YouFacedDilemma)),
        "YouBegunExtraTurnThisGame" => return Ok(CountExpr::ThisTurn(TurnStat::YouBegunExtraTurnThisGame)),
        "RememberedSize" => return Ok(CountExpr::Of { who: Who::Defined(Defined::Mem(MemRef::Remembered)), qty: Qty::TotalSize }),
        // 记下的数量（RememberAmount$，card::fxp）
        "RememberedNumber" => return Ok(CountExpr::Stored { name: crate::card::effects::params::REM_NUMBER.to_string(), default: Box::new(CountExpr::Num(0)) }),
        "ImprintedSize" => return Ok(CountExpr::Of { who: Who::Defined(Defined::Mem(MemRef::Imprinted)), qty: Qty::Amount }),
        "ImprintedCardManaCost" => return Ok(CountExpr::Of { who: Who::Defined(Defined::Mem(MemRef::Imprinted)), qty: Qty::ManaValue }),
        "ChosenSize" => return Ok(CountExpr::Of { who: Who::Defined(Defined::Mem(MemRef::ChosenCard)), qty: Qty::Amount }),
        "CardManaCost" => return Ok(CountExpr::Of { who: Who::Defined(Defined::Itself), qty: Qty::ManaValue }),
        "TriggeredCardManaCost" => return Ok(CountExpr::Of { who: Who::Defined(Defined::TriggeredCard), qty: Qty::ManaValue }),
        "TriggeredManaCostGeneric" => return Ok(CountExpr::Of { who: Who::Defined(Defined::TriggeredCard), qty: Qty::GenericMana }),
        "CardBasePower" => return Ok(CountExpr::Of { who: Who::Defined(Defined::Itself), qty: Qty::Cnt(crate::card::count::history::CntQty::BasePower) }),
        "CardBaseToughness" => return Ok(CountExpr::Of { who: Who::Defined(Defined::Itself), qty: Qty::Cnt(crate::card::count::history::CntQty::BaseToughness) }),
        _ => {}
    }
    if let Some(r) = rest.strip_prefix("ThisTurnCast_").and_then(crate::card::filter::players_defined::count_cast_this_turn) {
        return r;
    }
    if let Some(v) = rest.strip_prefix("ThisTurnCast_") {
        return Ok(CountExpr::ThisTurn(TurnStat::Cast(ValidExpr::parse(v)?)));
    }
    if let Some(v) = rest.strip_prefix("ThisTurnEntered_Graveyard_from_Battlefield_") {
        let (v, per) = match v.split_once('$') {
            Some((f, q)) => (f, Some(qty(q)?)),
            None => (v, None),
        };
        return Ok(CountExpr::ThisTurn(TurnStat::DiedOrPutIntoGraveyard(ValidExpr::parse(v)?, per)));
    }
    let sq: Vec<&str> = rest.split('.').collect();
    let first = sq[0];
    if let Some(k) = rest.strip_prefix("CardCounters.") {
        return Ok(CountExpr::Of { who: Who::Defined(Defined::Itself), qty: Qty::Counters(CounterKind::parse_count(k)) });
    }
    if first.starts_with("Compare ") {
        // Compare <左> <比较><右>.<真>.<假>
        let w: Vec<&str> = first.split_whitespace().collect();
        let [_, lhs, cmp_rhs] = w.as_slice() else { return Err(bad()) };
        if sq.len() != 3 || cmp_rhs.len() < 3 {
            return Err(bad());
        }
        let cmp = Cmp::parse(&cmp_rhs[..2]).ok_or_else(bad)?;
        return Ok(CountExpr::Compare {
            lhs: Box::new(operand(lhs, cx, depth)?),
            cmp,
            rhs: Box::new(operand(&cmp_rhs[2..], cx, depth)?),
            then: Box::new(operand(sq[1], cx, depth)?),
            els: Box::new(operand(sq[2], cx, depth)?),
        });
    }
    if first == "Kicked" && sq.len() == 3 {
        return Ok(match (sq[1].parse(), sq[2].parse()) {
            (Ok(a), Ok(b)) => CountExpr::Kicked(a, b),
            // 取值是 SVar 的：按条件取
            _ => CountExpr::Cond { cond: Box::new(Condition::Kicked), then: Box::new(operand(sq[1], cx, depth)?), els: Box::new(operand(sq[2], cx, depth)?) },
        });
    }
    if sq.len() == 3 {
        let cond = match first {
            // `Escaped.甲.乙`：这张牌是逃脱施放的取甲，否则取乙
            "Escaped" => Some(Condition::DefinedCount { who: Who::Defined(Defined::Itself), valid: ValidExpr::parse("Card.escaped")?, cmp: Cmp::Ge, n: 1 }),
            "FatefulHour" => Some(Condition::Compare { amount: Amount::YourLife, cmp: Cmp::Le, n: 5 }),
            "Threshold" | "Delirium" | "Metalcraft" | "Hellbent" => Some(named_condition(first)?),
            _ => crate::card::keyword::rare::count_condition(first).map(Condition::Kw),
        };
        if let Some(cond) = cond {
            return Ok(CountExpr::Cond { cond: Box::new(cond), then: Box::new(operand(sq[1], cx, depth)?), els: Box::new(operand(sq[2], cx, depth)?) });
        }
    }
    if first == "Devotion" || first == "DevotionDual" || first == "Chroma" {
        let cols = sq[1..]
            .iter()
            .map(|c| match c.to_ascii_lowercase().as_str() {
                "white" => Ok(Color::W),
                "blue" => Ok(Color::U),
                "black" => Ok(Color::B),
                "red" => Ok(Color::R),
                "green" => Ok(Color::G),
                _ => Err(bad()),
            })
            .collect::<Result<Vec<_>, _>>()?;
        return Ok(CountExpr::Devotion(cols));
    }
    if let Some(k) = crate::card::keyword::rare::count(rest) {
        return Ok(CountExpr::Kw(k));
    }
    if let Some(m) = crate::card::count::turn_stats::parse(rest, &|s| operand(s, cx, depth))? {
        return Ok(CountExpr::More(Box::new(m)));
    }
    if let Some(v) = rest.strip_prefix("ExactManaCost") {
        // ExactManaCost[区,区] <筛选>：这些牌里有几种不同的法术力费用
        let (zs, filter) = v.split_once(' ').ok_or_else(bad)?;
        let zones = if zs.is_empty() { vec![Zone::Battlefield] } else { zs.split(',').map(|z| zone_word(z).ok_or_else(bad)).collect::<Result<Vec<_>, _>>()? };
        return Ok(CountExpr::InZones { zones, valid: ValidExpr::parse(filter)?, per: Some(Qty::DifferentManaCosts) });
    }
    if let Some(v) = rest.strip_prefix("Valid") {
        // Valid[区,区] <筛选>[$<量>]
        let (zs, raw_filter) = v.split_once(' ').ok_or_else(bad)?;
        let zones = if zs.is_empty() { vec![Zone::Battlefield] } else { zs.split(',').map(|z| zone_word(z).ok_or_else(bad)).collect::<Result<Vec<_>, _>>()? };
        // 筛选里本身可能带 `$`（如 `Creature.!TriggeredCard+powerGETriggeredCard$CardPower`），
        // 只有把最后一个 `$` 拆成 `(<合法筛选>, <合法量>)` 都成立时，才当末尾的 `$<量>` 处理。
        let (filter, per) = match raw_filter.rsplit_once('$') {
            Some((f, q)) if ValidExpr::parse(f).is_ok() => (f, Some(qty(q)?)),
            _ => (raw_filter, None),
        };
        // 没写区、筛选里用 inZone 指了区的（塔莫耶夫 `Card+inZoneGraveyard`）：到那些区去数；
        // 没写 inZone 的那几项仍只认战场上的（`Permanent.YouCtrl,Card.YouOwn+inZoneGraveyard`）
        if zs.is_empty() && filter.contains("inZone") {
            let alts = crate::card::filter::players_defined::split_alts(filter);
            let mut zones = Vec::new();
            let mut rewritten = Vec::new();
            for a in &alts {
                let a = a.trim();
                let named: Vec<Zone> = a.split(['.', '+']).filter_map(|p| p.strip_prefix("inZone")).filter_map(|z| zone_word(z.trim())).collect();
                if named.is_empty() {
                    zones.push(Zone::Battlefield);
                    rewritten.push(if a.contains('.') { format!("{a}+inZoneBattlefield") } else { format!("{a}.inZoneBattlefield") });
                } else {
                    zones.extend(named);
                    rewritten.push(a.to_string());
                }
            }
            let mut seen = Vec::new();
            zones.retain(|z| if seen.contains(z) { false } else { seen.push(*z); true });
            return Ok(CountExpr::InZones { zones, valid: ValidExpr::parse(&rewritten.join(","))?, per });
        }
        return Ok(CountExpr::InZones { zones, valid: ValidExpr::parse(filter)?, per });
    }
    Err(bad())
}

/// `IsPresent$`／`ConditionPresent$` 带区域：战场用原来的 Present，别的区数那些区里的牌。
pub fn present_in(zone: Option<String>, valid: ValidExpr, cmp: Cmp, n: i32) -> Result<Condition, Unsupported> {
    let zones = match zone.as_deref() {
        None | Some("Battlefield") => return Ok(Condition::Present { valid, cmp, n }),
        Some(z) => z.split(',').map(|x| zone_word(x.trim()).ok_or_else(|| Unsupported(format!("条件区域 {z}")))).collect::<Result<Vec<_>, _>>()?,
    };
    Ok(Condition::Compare { amount: Amount::Expr(Box::new(CountExpr::InZones { zones, valid, per: None })), cmp, n })
}

impl CountExpr {
    /// 模式拼接时目标位下标后移。
    pub fn shift(&mut self, offset: usize) {
        let fix = |w: &mut Who| match w {
            Who::Slot(i) | Who::Defined(Defined::TargetedController(i) | Defined::TargetedOwner(i)) => *i += offset,
            _ => {}
        };
        match self {
            CountExpr::Math(e, op) => {
                e.shift(offset);
                match op {
                    MathOp::Plus(x) | MathOp::Minus(x) | MathOp::NMinus(x) | MathOp::Times(x) | MathOp::Mod(x) | MathOp::Pow(x) | MathOp::LimitMax(x) | MathOp::LimitMin(x) | MathOp::DivDown(x) | MathOp::DivUp(x) => x.shift(offset),
                    _ => {}
                }
            }
            CountExpr::Of { who, .. } => fix(who),
            CountExpr::Players { set: PlayerSet::Defined(w), .. } => fix(w),
            CountExpr::Compare { lhs, rhs, then, els, .. } => {
                for e in [lhs, rhs, then, els] {
                    e.shift(offset);
                }
            }
            CountExpr::Cond { then, els, .. } => {
                then.shift(offset);
                els.shift(offset);
            }
            CountExpr::Stored { default, .. } => default.shift(offset),
            CountExpr::More(m) => m.shift(offset),
            CountExpr::Cnt(c) => c.shift(offset),
            _ => {}
        }
    }
}
