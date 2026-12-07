//! 操控别的牌手（722，精神奴役器一类）：在他的下一个回合里，他要做的决定都由操控者替他做。
//!
//! 局面里仍然是「他」在施放、付费、宣告进攻；变的只是谁来回答：对外的问题写成操控者，
//! 操控者提交的动作按被操控那位的身份执行，操控者也看得到他的手牌。

use crate::decision::Decision;
use crate::events::Event;
use crate::ids::PlayerId;
use crate::state::{Game, Step};

impl Game {
    /// 这个问题实际由谁回答。
    pub(crate) fn for_decider(&self, d: Decision) -> Decision {
        // 「由你宣告进攻／阻挡」（crate::statics）
        let d = self.stx_redirect_combat(d);
        let Some((x, y)) = self.seat.controlling else { return d };
        if d.player() != Some(x) {
            return d;
        }
        let mut d = d;
        match &mut d {
            Decision::Priority { player }
            | Decision::DeclareAttackers { player, .. }
            | Decision::DeclareBlockers { player, .. }
            | Decision::PickCards { player, .. }
            | Decision::PickTargets { player, .. }
            | Decision::PickOptions { player, .. }
            | Decision::PickNumber { player, .. }
            | Decision::Arrange { player, .. }
            | Decision::Allocate { player, .. }
            | Decision::NameCard { player, .. }
            | Decision::Mulligan { player, .. } => *player = y,
            Decision::GameOver { .. } => {}
        }
        d
    }

    /// 操控者提交的动作以谁的身份做：此刻轮到被操控的那位做决定时是他，否则就是提交者自己。
    pub fn acting_player(&self, submitter: PlayerId) -> PlayerId {
        if let Some(p) = self.stx_combat_actor(submitter) {
            return p;
        }
        match self.seat.controlling {
            Some((x, y)) if y == submitter && self.pending_raw().player() == Some(x) => x,
            _ => submitter,
        }
    }

    /// `viewer` 此刻操控着 `p` 的回合。
    pub fn controls_player(&self, viewer: PlayerId, p: PlayerId) -> bool {
        self.seat.controlling == Some((p, viewer))
    }

    pub(crate) fn control_observe(&mut self, ev: &Event) {
        // 只操控战斗阶段的：开始战斗步骤接手，战斗阶段过了就还回去（这一回合没有战斗阶段就等下一个）
        if let Event::StepBegan { step, active, turn } = ev {
            if *step == Step::BeginCombat && self.seat.controlling.is_none() {
                // 登记之后才开始的战斗阶段（登记的那个回合里正在进行的不算）
                if let Some(i) = self.seat.control_combat.iter().position(|(p, _, t)| p == active && turn > t) {
                    let (p, ctl, _) = self.seat.control_combat.remove(i);
                    if !self.player(ctl).lost {
                        self.seat.controlling = Some((p, ctl));
                        self.seat.controlling_combat_only = true;
                    }
                }
            } else if self.seat.controlling_combat_only && matches!(step, Step::Main2 | Step::End | Step::Cleanup) {
                self.seat.controlling = None;
                self.seat.controlling_combat_only = false;
            }
        }
        let Event::StepBegan { step: Step::Untap, active, turn } = ev else { return };
        // 额外的开始阶段里的重置步骤不是新回合
        if self.fx_in_extra_phase() {
            return;
        }
        self.seat.controlling_combat_only = false;
        // 上一个被操控的回合结束
        self.seat.controlling = None;
        if let Some(i) = self.seat.control_next.iter().position(|(p, _, t)| p == active && turn > t) {
            let (p, ctl, _) = self.seat.control_next.remove(i);
            if !self.player(ctl).lost {
                self.seat.controlling = Some((p, ctl));
            }
        }
    }
}
