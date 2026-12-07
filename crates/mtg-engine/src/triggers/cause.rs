//! 触发的起因：这件事是谁的咒语或异能造成的、是不是随机做的、一批里还有谁。
//!
//! 这些信息只在事件发生那一刻知道（之后结算完、换区了就查不到），所以收集触发时一次写进
//! `TriggerCtx::more`，各种触发条件与点名（`TriggeredCauseController`、`TriggeredTargets`……）都读这一处。

use crate::events::Event;
use crate::state::{Cause, Game, TriggerCtx};

impl Game {
    /// 此刻在做事的咒语或异能：同步执行的（替代、进场附带），否则正在结算的那一项。
    pub(crate) fn current_cause(&self) -> Option<Cause> {
        if let Some(&s) = self.track.acting.last() {
            return Some(Cause { controller: self.obj(s).controller, source: s, serial: 0, spell: false });
        }
        self.resolving.as_ref().map(|r| Cause { controller: r.item.controller, source: r.item.source, serial: r.item.ctx.serial, spell: r.item.is_spell() })
    }

    /// 这件事的起因。成为目标：就是那个咒语或异能自己，除非是被别的效果改成这个目标的（那就是改目标的那一项）。
    pub(crate) fn event_cause(&self, ev: &Event) -> Option<Cause> {
        match ev {
            Event::BecameTarget { source, controller, serial, spell, .. } if self.trx.retargeting == 0 => Some(Cause { controller: *controller, source: *source, serial: *serial, spell: *spell }),
            Event::ZoneBatch { .. } if self.kw.batch_cause.is_some() => self.kw.batch_cause,
            _ => self.current_cause(),
        }
    }

    /// 把起因与「随机」记进触发上下文（匹配时已经写了的不动）。
    pub(crate) fn fill_cause(&self, ev: &Event, ctx: &mut TriggerCtx) {
        let cause = self.event_cause(ev);
        let random = self.trx.random > 0;
        if cause.is_none() && !random && ctx.more.is_none() {
            return;
        }
        let m = ctx.more_mut();
        if m.cause.is_none() {
            m.cause = cause;
        }
        m.random |= random;
    }

    /// 随机做一件事：期间发的事件都记成随机的。
    pub(crate) fn at_random<R>(&mut self, f: impl FnOnce(&mut Game) -> R) -> R {
        self.trx.random += 1;
        let r = f(self);
        self.trx.random -= 1;
        r
    }
}
