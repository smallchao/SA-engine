//! 触发放上堆叠的顺序（603.3b）：按 APNAP 一位一位放；同一位牌手同时触发的几条，由他排先后。
//! 「每当一个异能触发时」（AbilityTriggered，严格的督学、Aboleth Spawn）是那条异能引起的，不和它同批：
//! 等这批别的触发全放上堆叠才放，总压在它指着的那条上面、先结算（督学的官方裁定），也不进排序框。

use std::sync::Arc;

use crate::decision::{Decision, Opt, Purpose};
use crate::ids::PlayerId;
use crate::state::{Game, PendingTrigger};

/// 因另一条异能触发而触发、指着的那条还没放上堆叠的（triggers::modes 的占位编号）。
fn caused_by_trigger(t: &PendingTrigger) -> bool {
    t.ctx.stack_ref == crate::triggers::modes::ABILITY_REF_PENDING
}

impl Game {
    /// 这一批里能放的：有别的触发就先放别的，「异能触发时」的那种留到下一批。
    fn in_current_wave(&self, t: &PendingTrigger) -> bool {
        !caused_by_trigger(t) || self.pending_triggers.iter().all(caused_by_trigger)
    }

    /// 这位牌手这一批要排的几条（排序框第 i 项＝这里第 i 条）；会话层排序框、记住的顺序都照这个取。
    pub fn trigger_order_candidates(&self, player: PlayerId) -> Vec<&PendingTrigger> {
        self.pending_triggers.iter().filter(|t| t.controller == player && self.in_current_wave(t)).collect()
    }

    /// 该放哪一条触发了：APNAP 里第一位有触发的牌手，按他排好的顺序取第一条。
    pub(crate) fn next_trigger_index(&self) -> Option<usize> {
        let order = self.apnap();
        self.pending_triggers
            .iter()
            .enumerate()
            .filter(|(_, t)| self.in_current_wave(t))
            .min_by_key(|(i, t)| (order.iter().position(|p| *p == t.controller).unwrap_or(99), *i))
            .map(|(i, _)| i)
    }

    /// 轮到的牌手有两条以上不同的触发、还没排过，就问他顺序。
    pub(crate) fn ask_trigger_order(&mut self) -> Option<Decision> {
        let p = self.pending_triggers.get(self.next_trigger_index()?)?.controller;
        if self.trigger_order_done == Some(p) {
            return None;
        }
        let mine = self.trigger_order_candidates(p);
        // 完全相同的几条（同一来源同一条异能）怎么排都一样，不问
        let same = mine.windows(2).all(|w| w[0].source == w[1].source && Arc::ptr_eq(&w[0].ability, &w[1].ability));
        if mine.len() < 2 || same {
            self.trigger_order_done = Some(p);
            return None;
        }
        let options = mine.iter().map(|t| Opt::Source(t.source)).collect();
        let n = mine.len();
        Some(Decision::PickOptions { player: p, source: None, purpose: Purpose::TriggerOrder, options, min: n, max: n })
    }

    /// 点选的先后＝放上堆叠的先后（先放的后结算）。形状已由 check_answer 查过。
    pub(crate) fn answer_trigger_order(&mut self, player: PlayerId, picks: Vec<usize>) {
        let wave: Vec<bool> = self.pending_triggers.iter().map(|t| t.controller == player && self.in_current_wave(t)).collect();
        let (mine, others): (Vec<(bool, PendingTrigger)>, Vec<(bool, PendingTrigger)>) = wave.into_iter().zip(std::mem::take(&mut self.pending_triggers)).partition(|(w, _)| *w);
        let (mine, others): (Vec<PendingTrigger>, Vec<PendingTrigger>) = (mine.into_iter().map(|x| x.1).collect(), others.into_iter().map(|x| x.1).collect());
        let mut ordered: Vec<PendingTrigger> = picks.into_iter().filter_map(|i| mine.get(i).cloned()).collect();
        ordered.extend(others);
        self.pending_triggers = ordered;
        self.trigger_order_done = Some(player);
    }

    /// 取走一条触发；这位牌手这一批的都放完了，下一位（或下一批）要重新问顺序。
    pub(crate) fn take_trigger(&mut self, i: usize) -> PendingTrigger {
        let t = self.pending_triggers.remove(i);
        if !self.pending_triggers.iter().any(|x| x.controller == t.controller && caused_by_trigger(x) == caused_by_trigger(&t)) {
            self.trigger_order_done = None;
        }
        t
    }
}
