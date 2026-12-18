//! 触发模式与触发参数的长尾：状态触发、单独进攻、进攻谁、宣告进攻时的进攻者筛选、向同一对象进攻、
//! 被某类生物阻挡、蜕变成巨、移去指示物、结附、洗牌、反击、产生衍生物、改变操控者、输掉游戏。
//! 匹配在 crate::effects::extra。

use serde::Serialize;

use crate::card::script::Params;
use crate::card::filter::valid::{Cmp, ValidExpr};
use crate::card::{CounterKind, TriggerMode, Unsupported};

fn bad(s: impl Into<String>) -> Unsupported {
    Unsupported(s.into())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum TailTrigger {
    /// 状态触发（603.8）：条件成立就触发，在堆叠上时不再触发
    State,
    /// 进攻时；`alone`：单独进攻；`attacked`：被攻击的牌手或永久物
    Attacks { valid: Option<ValidExpr>, alone: bool, attacked: Option<ValidExpr> },
    /// 宣告进攻者；`one_target`：每个被攻击的对象各触发一次
    AttackersDeclared { player: Option<ValidExpr>, attackers: Option<ValidExpr>, amount: (Cmp, i32), attacked: Option<ValidExpr>, one_target: bool },
    AttackerBlocked { valid: Option<ValidExpr>, blocker: Option<ValidExpr> },
    BecomeMonstrous { valid: Option<ValidExpr> },
    CounterRemoved { valid: Option<ValidExpr>, kind: Option<CounterKind> },
    /// 结附上了；`relative`：被结附的还要符合、按那个灵气（装备）来判断（`TargetRelativeToSource$`）
    Attached { source: Option<ValidExpr>, target: Option<ValidExpr>, relative: Option<ValidExpr> },
    Shuffled { player: Option<ValidExpr> },
    Countered { valid: Option<ValidExpr> },
    TokenCreated { valid: Option<ValidExpr>, player: Option<ValidExpr> },
    ChangesController { valid: Option<ValidExpr> },
    LosesGame { player: Option<ValidExpr> },
    /// 占卜／刺探了
    Scried { player: Option<ValidExpr>, surveil: bool },
}

/// 触发的预处理：宿主（Host，还没有增强）照常触发；「由触发它的那张牌的操控者操控」在它就是自己时就是默认。
pub fn prepare_trigger(p: &mut Params) -> Result<(), Unsupported> {
    p.take("Host");
    if p.peek("TriggerController") == Some("TriggeredCardController") && p.peek("ValidCard") == Some("Card.Self") {
        p.take("TriggerController");
    }
    Ok(())
}

/// 这条触发要不要由这里编译。
pub fn trigger_wants(name: &str, p: &Params) -> bool {
    match name {
        "Always" | "Scry" | "Surveil" | "AttackersDeclaredOneTarget" | "BecomeMonstrous" | "CounterRemoved" | "Attached" | "Shuffled" | "Countered" | "TokenCreated" | "ChangesController" | "LosesGame" => true,
        "Attacks" => p.peek("Alone").is_some() || p.peek("Attacked").is_some(),
        "AttackersDeclared" => p.peek("ValidAttackers").is_some() || p.peek("AttackedTarget").is_some() || p.peek("ValidAttackersAmount").is_some(),
        "AttackerBlocked" => p.peek("ValidBlocker").is_some(),
        _ => false,
    }
}

pub fn compile_trigger_mode(name: &str, p: &mut Params) -> Result<TriggerMode, Unsupported> {
    let valid = |p: &mut Params, key: &str| p.take(key).map(|v| ValidExpr::parse(&v)).transpose();
    let t = match name {
        "Always" => {
            // 状态触发没有插入式「如果」：结算时不再查条件，除非写明 ResolvingCheck
            if p.take("ResolvingCheck").is_none() {
                *p = Params::parse(&format!("{} | NoResolvingCheck$ True", p.to_line()))?;
            }
            TailTrigger::State
        }
        "Attacks" => TailTrigger::Attacks { valid: valid(p, "ValidCard")?, alone: p.flag("Alone"), attacked: valid(p, "Attacked")? },
        "AttackersDeclared" | "AttackersDeclaredOneTarget" => {
            let amount = match p.take("ValidAttackersAmount") {
                Some(c) => Cmp::parse_with_number(&c).ok_or_else(|| bad(format!("ValidAttackersAmount {c}")))?,
                None => (Cmp::Ge, 1),
            };
            TailTrigger::AttackersDeclared {
                player: valid(p, "AttackingPlayer")?,
                attackers: valid(p, "ValidAttackers")?,
                amount,
                attacked: valid(p, "AttackedTarget")?,
                one_target: name == "AttackersDeclaredOneTarget",
            }
        }
        "AttackerBlocked" => TailTrigger::AttackerBlocked { valid: valid(p, "ValidCard")?, blocker: valid(p, "ValidBlocker")? },
        "BecomeMonstrous" => TailTrigger::BecomeMonstrous { valid: valid(p, "ValidCard")? },
        "CounterRemoved" => TailTrigger::CounterRemoved { valid: valid(p, "ValidCard")?, kind: p.take("CounterType").map(|k| CounterKind::parse(&k)) },
        "Attached" => TailTrigger::Attached { source: valid(p, "ValidSource")?, target: valid(p, "ValidTarget")?, relative: valid(p, "TargetRelativeToSource")? },
        "Shuffled" => TailTrigger::Shuffled { player: valid(p, "ValidPlayer")? },
        "Countered" => TailTrigger::Countered { valid: valid(p, "ValidCard")? },
        "TokenCreated" => TailTrigger::TokenCreated { valid: valid(p, "ValidToken")?, player: valid(p, "ValidPlayer")? },
        "ChangesController" => TailTrigger::ChangesController { valid: valid(p, "ValidCard")? },
        "LosesGame" => TailTrigger::LosesGame { player: valid(p, "ValidPlayer")? },
        "Scry" | "Surveil" => TailTrigger::Scried { player: valid(p, "ValidPlayer")?, surveil: name == "Surveil" },
        other => return Err(bad(format!("触发 {other}"))),
    };
    Ok(TriggerMode::Tail(Box::new(t)))
}
