//! 「你可以……」问的事对作答的人纯有利、又不花他任何东西：界面据此给确认键上倒计时，没人答就替他答「是」。
//! 只认一小撮一眼看得清好坏的效果，其余（牺牲、弃牌、付生命、给对手东西、动自己的永久物……）一律不算，
//! 宁可多问也不替人做亏本的决定。

use crate::card::ability::Node;
use crate::card::{CounterKind, Effect};
use crate::decision::{Decision, Purpose};
use crate::state::{Game, StackItem, Target};

impl Game {
    /// 正在等的是结算中那条异能的「你可以」，且要做的每一步都是白给的。
    pub fn optional_is_pure_gain(&self) -> bool {
        let Some(r) = self.resolving.as_ref() else { return false };
        let item = &r.item;
        let Decision::PickOptions { player, source, purpose: Purpose::Optional, .. } = self.pending_raw() else { return false };
        if player != item.controller || source != Some(item.source) {
            return false;
        }
        let Some(ab) = item.ability.as_ref() else { return false };
        // 整条异能可选（OptionalDecider）：还没答、还没开始做，问的是全部各步
        let nodes: &[Node] = if item.optional && !r.optional_answered && r.next == 0 {
            &ab.nodes
        } else {
            // 单独一步可选：问的只是这一步
            match ab.nodes.get(r.next) {
                Some(n) if n.optional && !self.node_confirmed => std::slice::from_ref(n),
                _ => return false,
            }
        };
        !nodes.is_empty() && nodes.iter().all(|n| self.node_is_pure_gain(&n.effect, item))
    }

    fn node_is_pure_gain(&self, e: &Effect, item: &StackItem) -> bool {
        let me = item.controller;
        let only_me = |who| {
            let ps = self.who_players(who, item);
            !ps.is_empty() && ps.iter().all(|&p| p == me)
        };
        let only_foes = |who| {
            let ts = self.who(who, item);
            !ts.is_empty()
                && ts.iter().all(|t| match *t {
                    Target::Player(p) => self.is_opponent(me, p),
                    Target::Object(o) => self.is_opponent(me, self.obj(o).controller),
                })
        };
        match e {
            Effect::Noop => true,
            Effect::GainLife { who, .. } | Effect::Scry { who, .. } => only_me(who),
            // 抽牌：牌库够抽才算白给
            Effect::Draw { amount, who } => only_me(who) && (self.player(me).library.len() as i32) > self.amount(amount, item),
            Effect::LoseLife { who, .. } => only_foes(who),
            Effect::DealDamage { to, .. } => only_foes(to),
            // 自己的永久物上放 +1/+1、任务指示物（-1/-1、年代指示物这类有代价的不算）
            Effect::PutCounter { kind, who, .. } => {
                let good = match kind {
                    CounterKind::P1P1 => true,
                    CounterKind::Named(n) => n == "QUEST",
                    CounterKind::M1M1 => false,
                };
                let ts = self.who(who, item);
                good && !ts.is_empty() && ts.iter().all(|t| matches!(*t, Target::Object(o) if self.obj(o).controller == me))
            }
            _ => false,
        }
    }
}
