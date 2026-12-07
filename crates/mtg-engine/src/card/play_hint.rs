//! 脚本作者给 AI 的出牌提示：`SVar:NeedsToPlay`（战场上要有这样的永久物）、`SVar:NeedsToPlayVar`（某个数要过线），
//! 以及增幅、呼魂施放时各自的那一份（`NeedsToPlayKicked[Var]`、`NeedsToPlayEvoked[Var]`）。
//!
//! 这不是规则：读不懂的提示当没写，不连累这张牌上桌；真人怎么打也不看它。只有 AI 出牌前问一句「现在打值不值」。

use std::collections::BTreeMap;

use serde::Serialize;

use crate::card::ability::Amount;
use crate::card::filter::valid::{Cmp, ValidExpr};
use crate::card::CardDef;
use crate::ids::{ObjectId, PlayerId};
use crate::state::Game;

/// 一种施放方式下的提示。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct PlayHint {
    /// 战场上至少要有一个符合的永久物
    pub present: Option<ValidExpr>,
    /// 左边的数与右边的数要满足这个比较
    pub compare: Option<(Amount, Cmp, Amount)>,
}

/// 一张牌（一面）上的全部提示。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct PlayHints {
    pub plain: PlayHint,
    pub kicked: PlayHint,
    pub evoked: PlayHint,
}

/// 这次施放是哪一种：照常、付了增幅、呼魂。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CastKind {
    Plain,
    Kicked,
    Evoked,
}

impl PlayHints {
    pub fn compile(svars: &BTreeMap<String, String>) -> PlayHints {
        let hint = |infix: &str| PlayHint {
            // 「WillAttack」（这只生物放下去得能进攻）不是场面条件，留给 AI 自己的进攻判断
            present: svars.get(&format!("NeedsToPlay{infix}")).and_then(|v| ValidExpr::parse(v.trim()).ok()),
            compare: svars.get(&format!("NeedsToPlay{infix}Var")).and_then(|v| {
                let mut f = v.split_whitespace();
                let (lhs, cmp) = (f.next()?, f.next()?);
                // 按这次施放的目标取值的（「目标的操控者有几个中毒指示物」）：出牌前目标还没定，问不出来，当没写
                let aimed = |name: &str| svars.get(name).is_some_and(|v| v.contains("Targeted"));
                if aimed(lhs) || aimed(cmp.get(2..).unwrap_or("")) {
                    return None;
                }
                let lhs = Amount::parse(lhs, svars).ok()?;
                let (cmp, rhs) = crate::card::count::turn_stats::parse_cmp(cmp, svars).ok()?;
                Some((lhs, cmp, rhs))
            }),
        };
        PlayHints { plain: hint(""), kicked: hint("Kicked"), evoked: hint("Evoked") }
    }

    pub fn is_empty(&self) -> bool {
        *self == PlayHints::default()
    }

    /// 这种施放方式看哪一份：呼魂的没另写就看平常的；付了增幅的只看增幅那份，没写就是没有要求。
    fn pick(&self, kind: CastKind) -> (Option<&ValidExpr>, Option<&(Amount, Cmp, Amount)>) {
        match kind {
            CastKind::Plain => (self.plain.present.as_ref(), self.plain.compare.as_ref()),
            CastKind::Kicked => (self.kicked.present.as_ref(), self.kicked.compare.as_ref()),
            CastKind::Evoked => (self.evoked.present.as_ref().or(self.plain.present.as_ref()), self.evoked.compare.as_ref().or(self.plain.compare.as_ref())),
        }
    }
}

impl Game {
    /// `you` 现在以 `kind` 这种方式施放 `card`（按 `def` 这一面）合不合脚本作者的出牌提示。没有提示就是合。
    /// `x`：这次施放宣告的 X（提示里按 X 算的要用）。
    pub fn play_hint_met(&self, you: PlayerId, card: ObjectId, def: &CardDef, kind: CastKind, x: u32) -> bool {
        let Some(hints) = def.ext.play_hints.as_deref() else { return true };
        let (present, compare) = hints.pick(kind);
        if let Some(valid) = present {
            if !self.battlefield.iter().any(|&o| self.card_matches(valid, o, card, you)) {
                return false;
            }
        }
        if let Some((lhs, cmp, rhs)) = compare {
            let ctx = crate::state::TriggerCtx::default();
            if !cmp.test(self.eval_amount(lhs, card, you, x, &ctx), self.eval_amount(rhs, card, you, x, &ctx)) {
                return false;
            }
        }
        true
    }
}
