//! Arena 数字牌（炼金）机制在编译层的写法：寻获（`Seek`）、强度（`Intensify`）、失去永久赋予的异能（`LosePerpetual`）。
//! 永久改动（`Duration$ Perpetual`）不在这里：它只是一种持续时间（card/duration.rs），各效果照常编。
//! 规则层的做法见 crate::digital。

use std::collections::BTreeMap;

use serde::Serialize;

use crate::card::ability::{Defined, Who};
use crate::card::effects::flow::Store;
use crate::card::filter::valid::ValidExpr;
use crate::card::script::Params;
use crate::card::{Amount, Unsupported};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum DigitalEffect {
    /// 寻获：从牌库里随机拿 `num` 张符合条件的牌放进手上，不洗牌（`kinds` 每种各拿一次；`None`＝任意一张牌）。
    /// `pool`：只从这些牌里拿（`DefinedCards$`）；`store`：拿到的记在来源上（`RememberFound$`／`ImprintFound$`）
    /// `top`：只从牌库顶这么多张里拿（`DefinedCards$ Top_n_OfLibrary`）
    Seek { who: Who, kinds: Vec<Option<ValidExpr>>, num: Amount, pool: Option<Who>, top: Option<usize>, store: Option<Store> },
    /// 强度加 `amount`（永久，跟着牌换区）：点名的牌，或对局里所有符合条件的牌（`AllDefined$`，不论在哪个区）
    Intensify { who: Option<Who>, all: Option<ValidExpr>, amount: Amount },
    /// 「这张牌永久失去这条异能」：撤掉把正在结算的这条触发永久赋予来源的那条永久改动（`LosePerpetual`）
    LosePerpetual,
}

impl DigitalEffect {
    /// 目标位整体后移（拼进别的异能时）。
    pub(crate) fn shift(&mut self, offset: usize) {
        let fix = |w: &mut Who| {
            if let Who::Slot(i) = w {
                *i += offset;
            }
        };
        match self {
            DigitalEffect::Seek { who, pool, .. } => {
                fix(who);
                if let Some(p) = pool {
                    fix(p);
                }
            }
            DigitalEffect::Intensify { who, .. } => {
                if let Some(w) = who {
                    fix(w);
                }
            }
            DigitalEffect::LosePerpetual => {}
        }
    }
}

pub fn handles(api: &str) -> bool {
    matches!(api, "Seek" | "Intensify" | "LosePerpetual")
}

fn bad(s: impl Into<String>) -> Unsupported {
    Unsupported(s.into())
}

/// 牌的种类：`Card` 是任意一张，其余按筛选读。
fn kind(s: &str) -> Result<Option<ValidExpr>, Unsupported> {
    let s = s.trim();
    if s == "Card" {
        return Ok(None);
    }
    ValidExpr::parse(s).map(Some)
}

pub fn compile(api: &str, p: &mut Params, svars: &BTreeMap<String, String>, own: Option<usize>, last: Option<usize>) -> Result<DigitalEffect, Unsupported> {
    let amount = |p: &mut Params, key: &str| -> Result<Amount, Unsupported> {
        match p.take(key) {
            Some(v) => Amount::parse_at(&v, svars, own, last),
            None => Ok(Amount::Fixed(1)),
        }
    };
    Ok(match api {
        "Seek" => {
            let kinds = match (p.take("Types"), p.take("Type")) {
                (Some(list), None) => list.split(',').map(kind).collect::<Result<Vec<_>, _>>()?,
                (None, Some(t)) => vec![kind(&t)?],
                (None, None) => vec![None],
                (Some(_), Some(_)) => return Err(bad("Seek 同时写了 Types 与 Type")),
            };
            let num = amount(p, "Num")?;
            let who = match own {
                Some(i) => Who::Slot(i),
                None => match p.take("Defined") {
                    Some(d) => crate::card::effects::variants::defined_at(&d, None, last)?,
                    None => Who::Defined(Defined::You),
                },
            };
            // 牌库顶 n 张（Grow Old Together）
            let top = match p.peek("DefinedCards").and_then(|d| d.strip_prefix("Top_")).and_then(|r| r.strip_suffix("_OfLibrary")) {
                Some(n) => {
                    let n = n.parse::<usize>().map_err(|_| bad(format!("DefinedCards Top_{n}_OfLibrary")))?;
                    p.take("DefinedCards");
                    Some(n)
                }
                None => None,
            };
            let pool = p.take("DefinedCards").map(|d| crate::card::effects::variants::defined_at(&d, None, last)).transpose()?;
            let store = match (p.flag("RememberFound"), p.flag("ImprintFound")) {
                (false, false) => None,
                (true, false) => Some(Store::Remember),
                (false, true) => Some(Store::Imprint),
                (true, true) => return Err(bad("Seek 同时记住与烙印")),
            };
            DigitalEffect::Seek { who, kinds, num, pool, top, store }
        }
        "Intensify" => {
            // 只是叠在堆叠描述里的文字
            p.take("DefinedDesc");
            let all = p.take("AllDefined").map(|v| ValidExpr::parse(&v)).transpose()?;
            let who = match (own, all.is_some()) {
                (Some(i), _) => Some(Who::Slot(i)),
                (None, true) => None,
                (None, false) => Some(match p.take("Defined") {
                    Some(d) => crate::card::effects::variants::defined_at(&d, None, last)?,
                    None => Who::Defined(Defined::Itself),
                }),
            };
            DigitalEffect::Intensify { who, all, amount: amount(p, "Amount")? }
        }
        "LosePerpetual" => DigitalEffect::LosePerpetual,
        other => return Err(bad(format!("效果 {other}"))),
    })
}

/// 点名了区的永久增益（`Pump`／`PumpAll | PumpZone$ … | Duration$ Perpetual`）：
/// 单个的照点名给（永久改动本来就不论牌在哪个区）；群体的给那些区里符合条件的牌。
pub fn perpetual_pump(api: &str, p: &mut Params, svars: &BTreeMap<String, String>, own: Option<usize>, last: Option<usize>) -> Result<crate::card::Effect, Unsupported> {
    use crate::card::effects::misc::TailEffect;
    use crate::card::effects::variants::PumpSpec;
    let zones = crate::card::ability::parse_zones_opt(p.take("PumpZone"))?.unwrap_or_default();
    p.take("Duration");
    let amount = |p: &mut Params, key: &str| -> Result<Amount, Unsupported> {
        use crate::card::count::{turn_stats::MoreCount, CountExpr, MathOp};
        // 「永久加倍／变成三倍」（Mephidross Slime）：加上它自己此刻的攻防（的两倍），逐个对象取值
        let itself = |power: bool| CountExpr::More(Box::new(if power { MoreCount::OwnPower } else { MoreCount::OwnToughness }));
        match p.take(key) {
            Some(v) if v == "Double" => Ok(Amount::Expr(Box::new(itself(key == "NumAtt")))),
            Some(v) if v == "Triple" => Ok(Amount::Expr(Box::new(CountExpr::Math(Box::new(itself(key == "NumAtt")), MathOp::Twice)))),
            Some(v) => Amount::parse_at(&v, svars, own, last),
            None => Ok(Amount::Fixed(0)),
        }
    };
    let power = amount(p, "NumAtt")?;
    let toughness = amount(p, "NumDef")?;
    let keywords = match p.take("KW") {
        None => vec![],
        Some(list) => list.split('&').map(crate::card::effects::zone_grant::zone_keyword).collect::<Result<Vec<_>, _>>()?,
    };
    let who = if api == "PumpAll" {
        let valid = ValidExpr::parse(&p.take("ValidCards").ok_or_else(|| bad("PumpAll 缺 ValidCards"))?)?;
        // 凭空（Gone）不是区
        let zones = zones.into_iter().filter(|z| *z != crate::state::Zone::Gone).collect();
        Who::Defined(Defined::ValidIn { zones, valid })
    } else {
        match (own, p.take("Defined")) {
            (Some(i), _) => Who::Slot(i),
            (None, Some(d)) => crate::card::effects::variants::defined_at(&d, None, last)?,
            (None, None) => Who::Defined(Defined::Itself),
        }
    };
    Ok(crate::card::effects::misc::tail(TailEffect::Pump(Box::new(PumpSpec { who, power, toughness, keywords, duration: crate::card::duration::Duration::Perpetual }))))
}

/// 起始强度（`K:Starting intensity:N`）。
pub(crate) fn starting_intensity(k: &str) -> Option<Result<u32, Unsupported>> {
    let n = k.strip_prefix("Starting intensity:")?;
    Some(n.trim().parse().map_err(|_| bad(format!("关键字 {k}"))))
}
