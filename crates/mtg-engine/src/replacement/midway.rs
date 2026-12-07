//! 在事件进行中插一步的替代（card/replacement/midway.rs 编译）：奔流放逐完、决定施放之前另做一件事；
//! 掷完骰、用结果之前拿一个结果换基础攻防；伤害将移去全部指示物时改为留下几个。要问人的在事件当下问（crate::suspend）。

use crate::card::replacement::midway::MidwayEvent;
use crate::card::{Ability, CounterKind, ReplAction, ReplEvent};
use crate::decision::{Action, Decision, Opt, Purpose};
use crate::ids::{ObjectId, PlayerId};
use crate::state::{ContinuousEffect, Game, Target, TriggerCtx};

impl Game {
    /// 此刻适用的这一类替代：(来源, 第几条)，按时间戳排。
    fn midway_repls(&self, hit: impl Fn(&MidwayEvent, ObjectId, PlayerId) -> bool) -> Vec<(ObjectId, usize)> {
        let mut out: Vec<(ObjectId, usize, u64)> = Vec::new();
        for src in self.repl_sources(None) {
            let o = self.obj(src);
            for (i, r) in self.repls(src).iter().enumerate() {
                let ReplEvent::Midway(e) = &r.event else { continue };
                if self.replacing.contains(&(src, i)) || !r.zones.contains(&o.zone) || !hit(e, src, o.controller) {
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

    /// 奔流放逐完、决定施放之前（702.85，Averna）：放逐的那些牌是这件事的「被替代的牌」。
    pub(crate) fn midway_cascade(&mut self, you: PlayerId, exiled: &[ObjectId]) {
        let list = self.midway_repls(|e, src, ctl| matches!(e, MidwayEvent::Cascade { player } if player.as_ref().map_or(true, |v| self.player_matches_from(v, you, ctl, Some(src)))));
        for (src, i) in list {
            let ReplAction::Updated(ab) = self.repls(src)[i].action.clone() else { continue };
            let ctl = self.obj(src).controller;
            let remembered = exiled.iter().copied().filter(|&c| self.obj(c).zone == crate::state::Zone::Exile).map(Target::Object).collect();
            self.trx_run_replacement(&ab, src, i, ctl, TriggerCtx { player: Some(you), remembered, ..TriggerCtx::default() });
        }
    }

    /// 掷完 `sides` 面骰（`kept` 是算数的那几颗）：每个「可以拿一个结果换这个生物的基础力量或防御力」的问一次。
    pub(crate) fn midway_dice(&mut self, p: PlayerId, sides: i32, kept: &mut [i32]) {
        if kept.is_empty() {
            return;
        }
        let list = self.midway_repls(|e, src, ctl| matches!(e, MidwayEvent::DiceExchange { player, sides: s } if *s == sides && player.as_ref().map_or(true, |v| self.player_matches_from(v, p, ctl, Some(src)))));
        // 它自己进场时掷的骰（「进场时掷两次」）不算：那时这条替代还没起作用
        let entering = self.resolving.as_ref().map(|r| r.item.source);
        for (src, _) in list {
            if !self.is_on_battlefield(src) || entering == Some(src) || self.tail.entering_now.contains(&src) {
                continue;
            }
            let options: Vec<Opt> = kept.iter().map(|&r| Opt::Mode(r as usize)).collect();
            let pick = self.mid_ask(Decision::PickOptions { player: p, source: Some(src), purpose: Purpose::DiceResult, options, min: 0, max: 1 });
            let Some(Action::PickOptions { picks }) = pick else { continue };
            let Some(&k) = picks.first() else { continue };
            let Some(Action::PickOptions { picks }) = self.mid_ask(Decision::PickOptions { player: p, source: Some(src), purpose: Purpose::DiceSwap, options: vec![Opt::Mode(0), Opt::Mode(1)], min: 1, max: 1 }) else { continue };
            let toughness = picks == [1];
            self.refresh();
            let Some((bp, bt)) = self.flt_base_of(src) else { continue };
            let old = if toughness { bt } else { bp };
            let r = kept[k];
            let m = if toughness { crate::card::Mod::SetToughness(crate::card::Amount::Fixed(r)) } else { crate::card::Mod::SetPower(crate::card::Amount::Fixed(r)) };
            let timestamp = self.next_timestamp();
            self.effects.push(ContinuousEffect { source: self.resolving_source(), timestamp, affected: vec![src], mods: vec![m], until_end_of_turn: false });
            kept[k] = old;
            self.refresh();
        }
    }

    /// 伤害要从这个永久物上移去 n 个这种指示物：套「改为只留下几个」后实际移去几个（Deification）。
    pub(crate) fn midway_damage_counters(&self, id: ObjectId, kind: &CounterKind, n: i32) -> i32 {
        let have = self.obj(id).counters.get(kind).copied().unwrap_or(0);
        let mut n = n;
        for (src, i) in self.midway_repls(|e, src, ctl| matches!(e, MidwayEvent::DamageRemovesCounters { card, kind: k, .. } if k.as_ref().map_or(true, |k| k == kind) && card.as_ref().map_or(true, |v| self.card_matches(v, id, src, ctl)))) {
            let ReplEvent::Midway(e) = &self.repls(src)[i].event else { continue };
            if let MidwayEvent::DamageRemovesCounters { result: (cmp, rhs), keep, .. } = e.as_ref() {
                if cmp.test(have - n, *rhs) {
                    n = n.min((have - keep).max(0));
                }
            }
        }
        n
    }

    /// 这位防御牌手改为分堆阻挡（Camouflage，509.1 的替代）：每堆问一次放哪些生物（可以空），
    /// 各堆随机配给一个进攻生物，堆里能挡那个进攻生物的就挡它。替代了返回 true。
    /// 有没有「改为分堆阻挡」的效果适用于这位牌手（不改局面）。
    pub(crate) fn midway_block_piles_applies(&self, player: PlayerId) -> bool {
        !self.midway_repls(|e, src, ctl| matches!(e, MidwayEvent::BlockPiles { player: v } if v.as_ref().map_or(true, |v| self.player_matches_from(v, player, ctl, Some(src))))).is_empty()
    }

    pub(crate) fn midway_block_piles(&mut self, player: PlayerId, candidates: &[ObjectId], attackers: &[ObjectId]) -> bool {
        let list = self.midway_repls(|e, src, ctl| matches!(e, MidwayEvent::BlockPiles { player: v } if v.as_ref().map_or(true, |v| self.player_matches_from(v, player, ctl, Some(src)))));
        let Some(&(src, _)) = list.first() else { return false };
        // 每个生物还能放进几堆：一般一堆；能额外阻挡的照它能挡的个数放进更多堆（Camouflage 原文）
        let mut room: Vec<(ObjectId, u32)> = candidates.iter().map(|&c| (c, self.tail_block_capacity(c).unwrap_or(attackers.len() as u32).max(1))).collect();
        let mut piles: Vec<Vec<ObjectId>> = Vec::new();
        for _ in attackers {
            let left: Vec<ObjectId> = room.iter().filter(|(_, n)| *n > 0).map(|(c, _)| *c).collect();
            let pile = if left.is_empty() {
                vec![]
            } else {
                let d = Decision::PickCards { player, source: Some(src), purpose: Purpose::BlockPile, options: left.clone(), min: 0, max: left.len() };
                match self.mid_ask(d) {
                    Some(Action::PickCards { cards }) => cards,
                    // 要停下来问：这一遍作废
                    _ => return true,
                }
            };
            for (c, n) in room.iter_mut() {
                if pile.contains(c) {
                    *n = n.saturating_sub(1);
                }
            }
            piles.push(pile);
        }
        let mut order: Vec<ObjectId> = attackers.to_vec();
        self.rng.shuffle(&mut order);
        let mut blocks: Vec<(ObjectId, ObjectId)> = Vec::new();
        for (pile, &a) in piles.iter().zip(order.iter()) {
            let can: Vec<ObjectId> = pile.iter().copied().filter(|&b| self.can_block(b, a)).collect();
            // 威慑的只被一个挡等于挡不成
            if can.len() == 1 && self.has_keyword(a, &crate::card::Keyword::Menace) {
                continue;
            }
            blocks.extend(can.into_iter().map(|b| (b, a)));
        }
        // 违反别的阻挡限制时只保留合法的部分做不到逐一取舍：整体不合法就当没挡
        let snapshot = self.clone();
        if self.declare_blockers(player, candidates, attackers, blocks).is_err() {
            *self = snapshot;
            let _ = self.declare_blockers(player, candidates, attackers, vec![]);
        }
        true
    }

    /// 正在结算的是模组的触发式异能（死去时把 +1/+1 指示物放到目标神器生物上）。
    pub(crate) fn midway_by_modular(&self) -> bool {
        let Some(r) = self.resolving.as_ref() else { return false };
        let item = &r.item;
        let src = self.obj(item.source);
        let modular = src.def.ext.kw_names.iter().chain(src.card.ext.kw_names.iter()).any(|n| n == "Modular");
        let shape = item.ability.as_deref().is_some_and(|ab: &Ability| {
            ab.slots.len() == 1 && ab.nodes.iter().any(|n| matches!(&n.effect, crate::card::Effect::PutCounter { kind: CounterKind::P1P1, who: crate::card::Who::Slot(0), .. }))
        });
        item.card.is_none() && modular && shape
    }
}
