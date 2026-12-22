//! 额外阶段与额外步骤（500.8）：「这个阶段之后有一个额外的战斗阶段」「这个步骤之后多一个维持步骤」……
//!
//! 结算时登记「插在哪一步之后、插哪几段」；推进步骤（`fx_next_step`）走到那一步结束时就改走插进来的段落，
//! 走完再回到原来要去的那一步。同一步之后插了几次，后建的先进行（500.8）。插进来的段落里又插的，按栈接着走。

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Serialize;

use crate::card::ability::{Ability, Amount};
use crate::card::script::Params;
use crate::card::Unsupported;
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, StackItem, Step, TriggerCtx};

/// 插进来的一段：从哪一步走到哪一步。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Segment {
    pub first: Step,
    pub last: Step,
}

/// 插在哪一步之后。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Anchor {
    /// 当前这个阶段之后
    ThisPhase,
    /// 当前这个步骤之后
    ThisStep,
    /// 本回合某一步之后（`AfterPhase$`）
    After(Step),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AddPhaseSpec {
    /// 一次插进来的几段（额外战斗之后跟一个额外行动阶段就是两段）
    pub segments: Vec<Segment>,
    pub anchor: Anchor,
    /// 插几次（`NumPhases$`）
    pub count: Amount,
    /// 只在行动阶段里才有（`ConditionPhases$ Main1,Main2`）
    pub only_in_main: bool,
    /// 只在本回合第一个战斗阶段里才有（`ConditionFirstCombat$`）
    pub first_combat: bool,
    /// 只在你的回合才有（`ConditionPlayerTurn$`）
    pub your_turn: bool,
    /// 那段开始时登记的延迟触发（「在那个战斗开始时……」，ExtraPhaseDelayedTrigger）
    pub delayed: Option<Ability>,
}

/// 一段插进来的、带着开始时要做的事。
#[derive(Clone, Debug)]
pub(crate) struct Unit {
    seg: Segment,
    setup: Option<(Arc<Ability>, ObjectId, PlayerId)>,
}

/// 正在走的插入：这一段走到哪一步结束、之后还有哪几段、都走完回到哪一步。
#[derive(Clone, Debug)]
struct Frame {
    last: Step,
    pending: Vec<Unit>,
    resume: Step,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct PhaseState {
    /// (插在这一步之后, 要插的段落)；按登记先后
    inserts: Vec<(Step, Vec<Unit>)>,
    frames: Vec<Frame>,
}

fn bad(s: impl Into<String>) -> Unsupported {
    Unsupported(s.into())
}

fn phase_steps(s: &str) -> Result<Vec<Segment>, Unsupported> {
    let seg = |first, last| Segment { first, last };
    Ok(match s {
        "Combat" => vec![seg(Step::BeginCombat, Step::EndCombat)],
        "Beginning" => vec![seg(Step::Untap, Step::Draw)],
        "Upkeep" => vec![seg(Step::Upkeep, Step::Upkeep)],
        "End of Turn" => vec![seg(Step::End, Step::End)],
        "Main2" => vec![seg(Step::Main2, Step::Main2)],
        o => return Err(bad(format!("额外阶段 {o}"))),
    })
}

/// 编译 `AddPhase`。
pub fn compile(p: &mut Params, svars: &BTreeMap<String, String>) -> Result<AddPhaseSpec, Unsupported> {
    let kind = p.take("ExtraPhase").ok_or_else(|| bad("AddPhase 缺 ExtraPhase"))?;
    let mut segments = phase_steps(&kind)?;
    let single_step = matches!(kind.as_str(), "Upkeep" | "End of Turn");
    match p.take("FollowedBy").as_deref() {
        None => {}
        Some("Main2") if kind == "Combat" => segments.extend(phase_steps("Main2")?),
        Some(f) => return Err(bad(format!("额外阶段之后跟着 {f}"))),
    }
    let anchor = match p.take("AfterPhase").as_deref() {
        None if single_step => Anchor::ThisStep,
        None => Anchor::ThisPhase,
        Some(a) => Anchor::After(crate::card::activated::limits::parse_steps(a)?.into_iter().next().ok_or_else(|| bad(format!("AfterPhase {a}")))?),
    };
    // 「在第一个战斗后行动阶段结束之前」：我们只在那之后的第二行动阶段插，晚了就插不进（同 Forge）
    p.take("BeforeFirstPostCombatMainEnd");
    let only_in_main = match p.take("ConditionPhases").as_deref() {
        None => false,
        Some("Main1,Main2") => true,
        Some(c) => return Err(bad(format!("ConditionPhases {c}"))),
    };
    let first_combat = p.flag("ConditionFirstCombat");
    let your_turn = p.flag("ConditionPlayerTurn");
    let count = match p.take("NumPhases") {
        None => Amount::Fixed(1),
        Some(v) => Amount::parse(&v, svars)?,
    };
    // 脚本里两种拼法都有（Excute 是笔误）
    let exec = p.take("ExtraPhaseDelayedTriggerExecute").or_else(|| p.take("ExtraPhaseDelayedTriggerExcute"));
    let delayed = match p.take("ExtraPhaseDelayedTrigger") {
        None => None,
        Some(name) => {
            let body = svars.get(&name).ok_or_else(|| bad(format!("找不到 {name}")))?;
            let mut line = format!("DB$ DelayedTrigger | ThisTurn$ True | {body}");
            if let Some(e) = exec.filter(|_| !body.contains("Execute$")) {
                line += &format!(" | Execute$ {e}");
            }
            Some(crate::card::ability::compile(&line, svars)?)
        }
    };
    Ok(AddPhaseSpec { segments, anchor, count, only_in_main, first_combat, your_turn, delayed })
}

/// 这一步所在阶段的最后一步。
fn phase_end(step: Step) -> Step {
    match step {
        Step::Untap | Step::Upkeep | Step::Draw => Step::Draw,
        Step::BeginCombat | Step::DeclareAttackers | Step::DeclareBlockers | Step::FirstStrikeDamage | Step::CombatDamage | Step::EndCombat => Step::EndCombat,
        Step::End | Step::Cleanup => Step::Cleanup,
        s => s,
    }
}

impl Game {
    pub(crate) fn fx_add_phase(&mut self, spec: &AddPhaseSpec, item: &StackItem) {
        let in_combat = phase_end(self.step) == Step::EndCombat;
        let combats = if self.tail.combats.0 == self.turn { self.tail.combats.1 } else { 0 };
        if (spec.only_in_main && !self.step.is_main()) || (spec.first_combat && !(in_combat && combats <= 1)) || (spec.your_turn && self.active != item.controller) {
            return;
        }
        let at = match spec.anchor {
            Anchor::ThisPhase => phase_end(self.step),
            Anchor::ThisStep => self.step,
            // 重置步骤里触发的异能要到维持才放上堆叠（502.4）：结算时重置步骤已经过去，
            // 「在此步骤之后」就插在眼下这一步之后，不然插进一个已经走过的位置、额外的维持静默没了（第九任博士）
            Anchor::After(Step::Untap) if self.step != Step::Untap => self.step,
            Anchor::After(s) => s,
        };
        let n = self.amount(&spec.count, item).max(0);
        let setup = spec.delayed.as_ref().map(|a| (Arc::new(a.clone()), item.source, item.controller));
        let units: Vec<Unit> = (0..n).flat_map(|_| spec.segments.iter().enumerate().map(|(i, &seg)| Unit { seg, setup: if i == 0 { setup.clone() } else { None } })).collect();
        if !units.is_empty() {
            self.fx.phases.inserts.push((at, units));
        }
    }

    /// 推进步骤时：本该进入 `next`，看有没有插进来的段落要先走。
    pub(crate) fn fx_next_step(&mut self, next: Step) -> Step {
        let here = self.step;
        let mut next = next;
        // 正在走的那一段在这一步结束：接着走同一次插入的下一段，或者回到插入前要去的那一步
        if self.fx.phases.frames.last().is_some_and(|f| f.last == here) {
            let f = self.fx.phases.frames.last_mut().expect("刚判过");
            if f.pending.is_empty() {
                next = f.resume;
                self.fx.phases.frames.pop();
            } else {
                let u = f.pending.remove(0);
                f.last = u.seg.last;
                next = self.fx_start_unit(&u);
            }
        }
        // 插在这一步之后的：后登记的先走（500.8）
        let mut found: Vec<Vec<Unit>> = Vec::new();
        self.fx.phases.inserts.retain(|(at, units)| {
            if *at == here {
                found.push(units.clone());
                false
            } else {
                true
            }
        });
        let units: Vec<Unit> = found.into_iter().rev().flatten().collect();
        if let Some((first, rest)) = units.split_first() {
            self.fx.phases.frames.push(Frame { last: first.seg.last, pending: rest.to_vec(), resume: next });
            next = self.fx_start_unit(first);
        }
        next
    }

    /// 正在走插进来的段落（额外的开始阶段里的重置步骤不是新回合：本回合的统计、记录都不清）。
    pub(crate) fn fx_in_extra_phase(&self) -> bool {
        !self.fx.phases.frames.is_empty()
    }

    fn fx_start_unit(&mut self, u: &Unit) -> Step {
        if let Some((ab, source, controller)) = &u.setup {
            self.exec_sync(ab, *source, *controller, TriggerCtx::default());
        }
        u.seg.first
    }
}
