//! 在事件进行中插一步的替代：奔流放逐完、决定施放之前；掷完骰、用结果之前；伤害移去指示物之前。
//! 规则层在 crate::replacement::midway，要问人的在事件当下问（crate::suspend）。

use std::collections::BTreeMap;

use serde::Serialize;

use crate::card::ability::{self, Amount};
use crate::card::filter::valid::{Cmp, ValidExpr};
use crate::card::script::Params;
use crate::card::{CounterKind, ReplAction, ReplEvent, ReplacementDef, Unsupported};
use crate::state::Zone;

fn bad(s: impl Into<String>) -> Unsupported {
    Unsupported(s.into())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum MidwayEvent {
    /// 奔流：放逐完、决定施放之前另做一件事（`ReplacedCards` 是放逐的那些牌）
    Cascade { player: Option<ValidExpr> },
    /// 掷 `sides` 面骰：掷完可以拿一个结果与这个生物的基础力量或基础防御力互换
    DiceExchange { player: Option<ValidExpr>, sides: i32 },
    /// 伤害将从永久物上移去这种指示物、移完后剩的数量符合 `result`：改为移到只剩 `keep` 个
    DamageRemovesCounters { card: Option<ValidExpr>, kind: Option<CounterKind>, result: (Cmp, i32), keep: i32 },
    /// 这位防御牌手不宣告阻挡，改为把生物分成与进攻生物一样多的堆、随机各配一个进攻生物（Camouflage）
    BlockPiles { player: Option<ValidExpr> },
}

/// 这里管的替代：整条编译；不是这里管的返回 None。
pub fn compile(name: &str, p: &mut Params, svars: &BTreeMap<String, String>) -> Result<Option<ReplacementDef>, Unsupported> {
    let valid = |p: &mut Params, key: &str| p.take(key).map(|v| ValidExpr::parse(&v)).transpose();
    let body = |p: &Params| p.peek("ReplaceWith").and_then(|n| svars.get(n)).cloned().unwrap_or_default();
    let (event, action) = match name {
        "Cascade" if p.peek("ReplacementResult") == Some("Updated") => {
            let ab = ability::compile(&body(p), svars)?;
            if ab.modes.is_some() || !ab.slots.is_empty() {
                return Err(bad("奔流替代里要取目标"));
            }
            p.take("ReplaceWith");
            p.take("ReplacementResult");
            (MidwayEvent::Cascade { player: valid(p, "ValidPlayer")? }, ReplAction::Updated(ab))
        }
        "RollDice" if p.peek("ValidSides").is_some() => {
            let mut bp = Params::parse(&body(p))?;
            if bp.take("DB").as_deref() != Some("ReplaceEffect") || bp.take("VarName").as_deref() != Some("DicePTExchanges") || bp.take("VarValue").as_deref() != Some("Self") {
                return Err(bad("替代 RollDice 改成别的事"));
            }
            bp.take("VarType");
            bp.finish("替代 RollDice 的 ReplaceEffect")?;
            p.take("ReplaceWith");
            let sides = p.take("ValidSides").and_then(|s| s.trim().parse().ok()).ok_or_else(|| bad("ValidSides"))?;
            (MidwayEvent::DiceExchange { player: valid(p, "ValidPlayer")?, sides }, ReplAction::Updated(crate::card::Ability::default()))
        }
        "RemoveCounter" if p.peek("IsDamage") == Some("True") && p.peek("Result").is_some() => {
            let mut bp = Params::parse(&body(p))?;
            if bp.take("DB").as_deref() != Some("ReplaceEffect") || bp.take("VarName").as_deref() != Some("Result") {
                return Err(bad("替代 RemoveCounter 改的量"));
            }
            let keep: i32 = bp.take("VarValue").and_then(|v| v.trim().parse().ok()).ok_or_else(|| bad("RemoveCounter 的 VarValue"))?;
            bp.finish("替代 RemoveCounter 的 ReplaceEffect")?;
            p.take("ReplaceWith");
            p.take("IsDamage");
            let r = p.take("Result").unwrap_or_default();
            let result = Cmp::parse_with_number(&r).ok_or_else(|| bad(format!("Result {r}")))?;
            let card = valid(p, "ValidCard")?;
            let kind = p.take("ValidCounterType").map(|k| CounterKind::parse(&k));
            (MidwayEvent::DamageRemovesCounters { card, kind, result, keep }, ReplAction::Modify(Amount::Fixed(keep)))
        }
        "DeclareBlocker" => {
            let mut bp = Params::parse(&body(p))?;
            if bp.take("DB").as_deref() != Some("Camouflage") {
                return Err(bad("替代 DeclareBlocker 改成别的事"));
            }
            // 分堆的是被替代的那位防御牌手；AI 提示不影响规则
            for k in ["Defined", "Defender", "AILogic"] {
                bp.take(k);
            }
            bp.finish("替代 DeclareBlocker 的 Camouflage")?;
            p.take("ReplaceWith");
            (MidwayEvent::BlockPiles { player: valid(p, "ValidPlayer")? }, ReplAction::Instead(crate::card::Ability::default()))
        }
        _ => return Ok(None),
    };
    let condition = crate::card::keyword::additions::take_trigger_condition(p, svars)?;
    let zones = match p.take("ActiveZones") {
        None => vec![Zone::Battlefield],
        Some(z) => ability::parse_zones_opt(Some(z))?.unwrap_or_default(),
    };
    p.take("Description");
    std::mem::replace(p, Params::parse("")?).finish(&format!("替代 {name}"))?;
    Ok(Some(ReplacementDef { event: ReplEvent::Midway(Box::new(event)), action, zones, condition, prevention: false }))
}
