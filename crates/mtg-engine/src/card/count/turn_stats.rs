//! 计数表达式的长尾（card/count/mod.rs 的补充）：本回合的统计（进攻者、进场、离场、牺牲、弃牌、结算次数）、
//! 条件取值（死亡征兆、施放自某区、起始牌手……）、队伍、牌手身上的指示物。取值在 crate::count::turn_stats。

use serde::Serialize;

use crate::card::count::CountExpr;
use crate::card::filter::valid::ValidExpr;
use crate::card::{CounterKind, Unsupported};
use crate::state::Zone;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum MoreCount {
    /// 本回合你宣告过进攻的不同生物数
    AttackersDeclared,
    /// 本回合进入某区（可限定从哪来）的符合条件的牌
    Entered { to: Zone, from: Option<Zone>, valid: ValidExpr },
    /// 本回合离开战场／坟场的符合条件的牌
    LeftBattlefield(ValidExpr),
    LeftGraveyard(ValidExpr),
    /// 条件成立取前一个，否则后一个
    If { flag: Flag, then: Box<CountExpr>, els: Box<CountExpr> },
    /// 你的队伍人数（僧侣、浪客、战士、法术师各至多一个）
    Party,
    /// 这条异能本回合结算到第几次（正在结算的这次也算）
    ResolvedThisTurn,
    /// 你身上的某种指示物
    YourCounters(CounterKind),
    /// 对手们的毒性指示物总数
    OppPoison,
    /// 你已经进行过的回合数
    YourTurns,
    /// 主动牌手已经进行过的回合数（含这一个）
    ActivePlayerTurns,
    /// 来源被预示之后你又开始过几个回合
    TurnsSinceForetold,
    /// 你开局时备牌有几张（没有备牌＝卡池里的牌全在牌库与命令区）
    StartingSideboardSize,
    /// 轮抓时为这个牌名记下的数里最大的（`DraftNotesHighest.牌名`；没记过为 0，见 crate::deck_notes）
    DraftNotesHighest(String),
    /// 轮抓时为这个牌名记了几笔（`DraftNotesCount.牌名`；没记过为 0）
    DraftNotesCount(String),
    /// 本回合让牌手猜数或分堆的咒语与异能个数
    PiledGuessed,
    /// 来源这张牌被记下的数（`NoteNumber$` 记的，没记过为 0）
    NotedNumber,
    /// 来源的强度（Arena 数字牌；没有强度为 0，见 crate::digital）
    Intensity,
    /// 来源本回合造成的伤害总数
    DamageDoneByThisTurn,
    /// 来源的颜色数
    SourceColors,
    /// 你牌库顶那张的法术力值
    TopOfLibraryCmc,
    /// 被增幅的次数（我们只记是否增幅：0 或 1）
    TimesKicked,
    /// 所有手牌数
    InAllHands,
    /// 主动牌手的地有几种基本地类别
    DomainActive,
    /// 受影响的那个对象自己的攻击力／防御力（「使其攻击力加倍」：+X，X 是它此刻的攻击力）
    OwnPower,
    OwnToughness,
    /// 你的永久物（可限定未横置的）能产几种颜色的法术力
    ManaColorsProducible { untapped_only: bool },
    /// 来源本回合受到的伤害总数
    DamageReceivedThisTurn,
    /// 施放来源时付的法术力有几种颜色（汇流）
    Converge,
    /// 施放来源时付的法术力总数；带筛选时只数来源符合的
    ManaSpent(Option<ValidExpr>),
    /// 施放来源时替 X 付的这几种法术力（颜色下标，5＝无色）共几点
    XColorPaid(Vec<usize>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Flag {
    /// 本回合有生物从战场进了坟场
    Morbid,
    /// 本回合有非地永久物离开过战场
    Void,
    /// 你是先手
    StartingPlayer,
    /// 本回合有地在你的操控下进场
    Landfall,
    /// 来源是以咒语施放出来的：从哪个区、是否你的区、是否由你施放
    CastFrom { zone: Zone, your: bool, by_you: bool },
    /// 本回合你犯过罪（咒语或异能指定了对手、对手的东西为目标）
    CommittedCrime,
    /// 在自己的行动阶段施放的
    CastInOwnMain,
    /// 本回合你操控的永久物离开过战场（反抗）
    Revolt,
    /// 施放时付了至少 n 点这个颜色的法术力（坚毅）
    Adamant(crate::mana::Color, u32),
    /// 以卡面上「你可以改为付……」的替代费用施放的
    AltCost,
    /// 你操控乌尔萨矿坑、乌尔萨动力厂、乌尔萨塔三种
    UrzaLands,
    /// 以这种替代方式施放的（预示、疯狂……）
    CastWith(crate::decision::AltCast),
    /// 现在是夜晚
    Night,
    /// 施放时付了可选费用
    OptionalPaid,
    /// 本回合你水、土、火、气四种弯都做过
    AllFourBend,
}

/// 牌手身上取的量（`PlayerCount…$` 后面那段）的长尾。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum MorePQty {
    /// 本回合从放逐区下的地（Visions of Phyrexia）
    LandsPlayedFromExile,
    /// 本回合不是从自己手牌下的地（Spider-Man 2099）
    LandsPlayedNotFromOwnHand,
    Counters(CounterKind),
    /// 本回合弃掉的牌数
    DiscardedThisTurn,
    /// 本回合牺牲的符合条件的永久物数
    SacrificedThisTurn(ValidExpr),
    LifeLostThisTurn,
    LifeGainedThisTurn,
    /// 本回合宣告过进攻的生物数
    AttackersDeclared,
    /// 本回合下过的地
    LandsPlayed,
    /// 本回合受到的伤害
    DamageThisTurn,
    CardsDrawnThisTurn,
}

fn zone(s: &str) -> Option<Zone> {
    Some(match s {
        "Battlefield" => Zone::Battlefield,
        "Graveyard" => Zone::Graveyard,
        "Hand" => Zone::Hand,
        "Library" => Zone::Library,
        "Exile" => Zone::Exile,
        "Stack" => Zone::Stack,
        _ => return None,
    })
}

/// `Count$` 后面的写法。`operand` 把 SVar 名或数字变成表达式。
pub fn parse(rest: &str, operand: &dyn Fn(&str) -> Result<CountExpr, Unsupported>) -> Result<Option<MoreCount>, Unsupported> {
    let bad = || Unsupported(format!("计数 Count${rest}"));
    let simple = match rest {
        "AttackersDeclared" => Some(MoreCount::AttackersDeclared),
        "Party" => Some(MoreCount::Party),
        "ResolvedThisTurn" => Some(MoreCount::ResolvedThisTurn),
        "TotalOppPoisonCounters" => Some(MoreCount::OppPoison),
        "YourTurns" => Some(MoreCount::YourTurns),
        "ActivePlayerTurns" => Some(MoreCount::ActivePlayerTurns),
        "TurnsBegunSinceForetold" => Some(MoreCount::TurnsSinceForetold),
        "StartingSideboardSize" => Some(MoreCount::StartingSideboardSize),
        "NotedNumber" => Some(MoreCount::NotedNumber),
        "Intensity" => Some(MoreCount::Intensity),
        "NumPiledGuessedSA" => Some(MoreCount::PiledGuessed),
        "TotalDamageDoneByThisTurn" => Some(MoreCount::DamageDoneByThisTurn),
        "CardNumColors" => Some(MoreCount::SourceColors),
        "TopOfLibraryCMC" => Some(MoreCount::TopOfLibraryCmc),
        "TimesKicked" => Some(MoreCount::TimesKicked),
        "NumInAllHands" => Some(MoreCount::InAllHands),
        "DomainActivePlayer" => Some(MoreCount::DomainActive),
        "Converge" => Some(MoreCount::Converge),
        "UniqueManaColorsProduced" => Some(MoreCount::ManaColorsProducible { untapped_only: false }),
        "UniqueManaColorsProduced.ByUntappedSources" => Some(MoreCount::ManaColorsProducible { untapped_only: true }),
        "TotalDamageReceivedThisTurn" => Some(MoreCount::DamageReceivedThisTurn),
        "CastTotalManaSpent" => Some(MoreCount::ManaSpent(None)),
        _ => None,
    };
    if simple.is_some() {
        return Ok(simple);
    }
    if let Some(name) = rest.strip_prefix("DraftNotesCount.") {
        return Ok(Some(MoreCount::DraftNotesCount(name.trim().to_string())));
    }
    if let Some(name) = rest.strip_prefix("DraftNotesHighest.") {
        return Ok(Some(MoreCount::DraftNotesHighest(name.trim().to_string())));
    }
    if let Some(k) = rest.strip_prefix("YourCounters") {
        return Ok(Some(MoreCount::YourCounters(CounterKind::parse_count(&k.to_ascii_uppercase()))));
    }
    // ThisTurnEntered_<去>[_from_<来>]_<筛选>
    if let Some(r) = rest.strip_prefix("ThisTurnEntered_") {
        let parts: Vec<&str> = r.splitn(4, '_').collect();
        let to = zone(parts[0]).ok_or_else(bad)?;
        let (from, filter) = match parts.as_slice() {
            [_, "from", f, v] => (Some(zone(f).ok_or_else(bad)?), v.to_string()),
            [_, _, ..] => (None, r[parts[0].len() + 1..].to_string()),
            _ => return Err(bad()),
        };
        return Ok(Some(MoreCount::Entered { to, from, valid: ValidExpr::parse(&filter)? }));
    }
    if let Some(v) = rest.strip_prefix("CastTotalManaSpent ") {
        return Ok(Some(MoreCount::ManaSpent(Some(ValidExpr::parse(v)?))));
    }
    if let Some(v) = rest.strip_prefix("xColorPaid ") {
        let colors = v
            .split_whitespace()
            .map(|c| if c == "C" { Some(crate::mana::ManaPool::COLORLESS) } else { crate::mana::Color::from_symbol(c).map(|c| c.index()) })
            .collect::<Option<Vec<usize>>>()
            .ok_or_else(bad)?;
        return Ok(Some(MoreCount::XColorPaid(colors)));
    }
    // Adamant[_n].<颜色>.<真>.<假>
    if let Some(r) = rest.strip_prefix("Adamant") {
        let sq: Vec<&str> = r.split('.').collect();
        if sq.len() == 4 {
            let n = match sq[0].strip_prefix('_') {
                Some(k) => k.parse().map_err(|_| bad())?,
                None if sq[0].is_empty() => 3,
                None => return Err(bad()),
            };
            let color = match sq[1] {
                "White" => crate::mana::Color::W,
                "Blue" => crate::mana::Color::U,
                "Black" => crate::mana::Color::B,
                "Red" => crate::mana::Color::R,
                "Green" => crate::mana::Color::G,
                _ => return Err(bad()),
            };
            return Ok(Some(MoreCount::If { flag: Flag::Adamant(color, n), then: Box::new(operand(sq[2])?), els: Box::new(operand(sq[3])?) }));
        }
    }
    if let Some(v) = rest.strip_prefix("LeftBattlefieldThisTurn ") {
        return Ok(Some(MoreCount::LeftBattlefield(ValidExpr::parse(v)?)));
    }
    if let Some(v) = rest.strip_prefix("LeftGraveyardThisTurn ") {
        return Ok(Some(MoreCount::LeftGraveyard(ValidExpr::parse(v)?)));
    }
    // <条件>.<真>.<假>
    let sq: Vec<&str> = rest.split('.').collect();
    if sq.len() == 3 {
        let flag = match sq[0] {
            "Morbid" => Some(Flag::Morbid),
            "Void" => Some(Flag::Void),
            "StartingPlayer" => Some(Flag::StartingPlayer),
            "Landfall" => Some(Flag::Landfall),
            "CommittedCrimeThisTurn" => Some(Flag::CommittedCrime),
            "IfCastInOwnMainPhase" => Some(Flag::CastInOwnMain),
            "Revolt" => Some(Flag::Revolt),
            "AltCost" => Some(Flag::AltCost),
            "UrzaLands" => Some(Flag::UrzaLands),
            "Foretold" => Some(Flag::CastWith(crate::decision::AltCast::Foretold)),
            "Madness" => Some(Flag::CastWith(crate::decision::AltCast::Madness)),
            "Night" => Some(Flag::Night),
            "AllFourBend" => Some(Flag::AllFourBend),
            "OptionalGenericCostPaid" => Some(Flag::OptionalPaid),
            "InOwnMainPhase" => Some(Flag::CastInOwnMain),
            s => match s.strip_prefix("wasCastFrom") {
                Some(z) => {
                    let (z, your) = match z.strip_prefix("Your") {
                        Some(z) => (z, true),
                        None => (z, false),
                    };
                    let (z, by_you) = match z.strip_suffix("ByYou") {
                        Some(z) => (z, true),
                        None => (z, false),
                    };
                    Some(Flag::CastFrom { zone: zone(z).ok_or_else(bad)?, your, by_you })
                }
                None => None,
            },
        };
        if let Some(flag) = flag {
            return Ok(Some(MoreCount::If { flag, then: Box::new(operand(sq[1])?), els: Box::new(operand(sq[2])?) }));
        }
    }
    Ok(None)
}

/// 条件比较 `GE3`／`GTY`：右边可以是这张牌的 SVar。
pub fn parse_cmp(c: &str, svars: &std::collections::BTreeMap<String, String>) -> Result<(crate::card::filter::valid::Cmp, crate::card::ability::Amount), Unsupported> {
    let bad = || Unsupported(format!("条件比较 {c}"));
    if c.len() < 3 {
        return Err(bad());
    }
    let (op, rhs) = c.split_at(2);
    let cmp = crate::card::filter::valid::Cmp::parse(op).ok_or_else(bad)?;
    // 右边的 SVar 本身认不出来时报它里面的原因（更准）
    let rhs = crate::card::ability::Amount::parse(rhs, svars).map_err(|u| if u.0 == format!("数值 {rhs}") || !svars.contains_key(rhs) { bad() } else { u })?;
    Ok((cmp, rhs))
}

/// 「左 比较 右」写成一段（`GE3`、`GTY`，以及 `M21`：除以 2 余 1）→ 条件。
pub fn compare_text(amount: crate::card::ability::Amount, c: &str, svars: &std::collections::BTreeMap<String, String>) -> Result<crate::card::ability::Condition, Unsupported> {
    let b = c.as_bytes();
    if c.len() == 3 && b[0] == b'M' && b[1].is_ascii_digit() && b[2].is_ascii_digit() {
        let (k, r) = ((b[1] - b'0') as i32, (b[2] - b'0') as i32);
        let m = CountExpr::Math(Box::new(CountExpr::Simple(amount)), crate::card::count::MathOp::Mod(Box::new(CountExpr::Num(k))));
        return Ok(crate::card::ability::Condition::Compare { amount: crate::card::ability::Amount::Expr(Box::new(m)), cmp: crate::card::filter::valid::Cmp::Eq, n: r });
    }
    let (cmp, rhs) = parse_cmp(c, svars)?;
    Ok(compare(amount, cmp, rhs))
}

/// 「左 比较 右」的条件；右边不是定数时比较两者之差与 0。
pub fn compare(amount: crate::card::ability::Amount, cmp: crate::card::filter::valid::Cmp, rhs: crate::card::ability::Amount) -> crate::card::ability::Condition {
    use crate::card::ability::{Amount, Condition};
    match rhs {
        Amount::Fixed(n) => Condition::Compare { amount, cmp, n },
        rhs => Condition::Compare {
            amount: Amount::Expr(Box::new(CountExpr::Math(Box::new(CountExpr::Simple(amount)), crate::card::count::MathOp::Minus(Box::new(CountExpr::Simple(rhs)))))),
            cmp,
            n: 0,
        },
    }
}

/// `PlayerCount…$` 后面那段的长尾。
pub fn parse_pqty(s: &str) -> Result<Option<MorePQty>, Unsupported> {
    Ok(Some(match s {
        "CardsDiscardedThisTurn" => MorePQty::DiscardedThisTurn,
        "LifeLostThisTurn" => MorePQty::LifeLostThisTurn,
        "LifeGainedThisTurn" => MorePQty::LifeGainedThisTurn,
        "AttackersDeclared" => MorePQty::AttackersDeclared,
        "LandsPlayed" => MorePQty::LandsPlayed,
        "LandsPlayed Card.inRealZoneExile" => MorePQty::LandsPlayedFromExile,
        "LandsPlayed Card.!inRealZoneHand,Card.YouDontOwn" => MorePQty::LandsPlayedNotFromOwnHand,
        "DamageThisTurn" => MorePQty::DamageThisTurn,
        "CardsDrawn" | "CardsDrawnThisTurn" => MorePQty::CardsDrawnThisTurn,
        s => {
            if let Some(k) = s.strip_prefix("Counters.") {
                return Ok(Some(MorePQty::Counters(CounterKind::parse_count(&k.to_ascii_uppercase()))));
            }
            if let Some(v) = s.strip_prefix("SacrificedThisTurn ") {
                return Ok(Some(MorePQty::SacrificedThisTurn(ValidExpr::parse(v)?)));
            }
            return Ok(None);
        }
    }))
}

impl MoreCount {
    pub fn shift(&mut self, offset: usize) {
        if let MoreCount::If { then, els, .. } = self {
            then.shift(offset);
            els.shift(offset);
        }
    }
}
