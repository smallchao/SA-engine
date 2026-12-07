//! 步骤、回合开始时的替代（614.1b、614.10）：「如果你将开始抓牌步骤，你可以改为跳过它，然后得 2 点生命」
//! 「如果你将开始你的回合，你可以改为跳过那个回合，然后重置它」。可选的在事件当下问（crate::suspend）。

use crate::card::{ReplAction, ReplEvent};
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, Step, TriggerCtx};

impl Game {
    /// 适用的「改为跳过并……」：(来源, 第几条)，按时间戳排。
    fn turn_repls(&self, hit: impl Fn(&ReplEvent, ObjectId, PlayerId) -> bool) -> Vec<(ObjectId, usize)> {
        let mut out: Vec<(ObjectId, usize, u64)> = Vec::new();
        for src in self.repl_sources(None) {
            let o = self.obj(src);
            for (i, r) in self.repls(src).iter().enumerate() {
                let instead = match &r.action {
                    ReplAction::Optional(inner) => matches!(**inner, ReplAction::Instead(_)),
                    a => matches!(a, ReplAction::Instead(_)),
                };
                if !instead || self.replacing.contains(&(src, i)) || !r.zones.contains(&o.zone) || !hit(&r.event, src, o.controller) {
                    continue;
                }
                if r.condition.as_ref().is_some_and(|c| !self.condition_at(c, src, o.controller, o.kicked, o.x, &TriggerCtx::default())) {
                    continue;
                }
                out.push((src, i, o.timestamp));
            }
        }
        out.sort_by_key(|x| x.2);
        out.into_iter().map(|(s, i, _)| (s, i)).collect()
    }

    /// 套第一条肯套用的（可选的问过、答了要）：执行它，返回 true＝这件事被跳过了。
    fn turn_replace(&mut self, list: Vec<(ObjectId, usize)>, player: PlayerId) -> bool {
        for (src, i) in list {
            let ctl = self.obj(src).controller;
            let ab = match self.repls(src)[i].action.clone() {
                ReplAction::Optional(inner) => {
                    if !self.mid_yes(ctl, src) {
                        continue;
                    }
                    match *inner {
                        ReplAction::Instead(ab) => ab,
                        _ => continue,
                    }
                }
                ReplAction::Instead(ab) => ab,
                _ => continue,
            };
            self.trx_run_replacement(&ab, src, i, ctl, TriggerCtx { player: Some(player), ..TriggerCtx::default() });
            return true;
        }
        false
    }

    /// 主动牌手将开始这个步骤：被改成「跳过并……」就返回 true。
    pub(crate) fn step_replaced(&mut self, step: Step, active: PlayerId) -> bool {
        let list = self.turn_repls(|e, s, you| match e {
            ReplEvent::BeginPhase { steps, player } => steps.contains(&step) && player.as_ref().map_or(true, |v| self.player_matches_from(v, active, you, Some(s))),
            _ => false,
        });
        !list.is_empty() && self.turn_replace(list, active)
    }

    /// 这位牌手将开始他的回合：被改成「跳过那个回合并……」就返回 true。
    pub(crate) fn turn_replaced(&mut self, p: PlayerId) -> bool {
        let list = self.turn_repls(|e, s, you| match e {
            ReplEvent::BeginTurn { player } => player.as_ref().map_or(true, |v| self.player_matches_from(v, p, you, Some(s))),
            _ => false,
        });
        !list.is_empty() && self.turn_replace(list, p)
    }
}
