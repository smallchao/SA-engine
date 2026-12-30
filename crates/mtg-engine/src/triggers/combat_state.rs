//! 触发长尾的匹配、状态触发的检查、模式触发放上堆叠时选模式。

use std::sync::Arc;

use crate::card::trigger::combat_state::TailTrigger;
use crate::card::{Ability, TriggerMode, ValidExpr};
use crate::decision::{Decision, Opt, Purpose};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, PendingTrigger, Target, TriggerCtx, Zone};

/// 放模式触发上堆叠时这一步怎么走。
pub(crate) enum ModeStep {
    /// 不是模式触发，或模式已选好
    Proceed,
    /// 一个模式都选不了：这个触发移除（700.2a）
    Drop,
    Ask(Decision),
}

impl Game {
    pub(crate) fn tail_trigger_matches(&self, t: &TailTrigger, ev: &Event, src: ObjectId, you: PlayerId) -> Vec<TriggerCtx> {
        let vm = |v: &Option<ValidExpr>, id: ObjectId| v.as_ref().map_or(true, |v| self.card_matches(v, id, src, you));
        let pm = |v: &Option<ValidExpr>, p: PlayerId| v.as_ref().map_or(true, |v| self.player_matches_from(v, p, you, Some(src)));
        let tm = |v: &Option<ValidExpr>, t: Target| v.as_ref().map_or(true, |v| self.target_matches(v, t, src, you));
        match (t, ev) {
            (TailTrigger::Attacks { valid, alone, attacked }, Event::AttackersDeclared { attackers }) => {
                if *alone && attackers.len() != 1 {
                    return vec![];
                }
                attackers
                    .iter()
                    .filter(|(a, d)| vm(valid, *a) && tm(attacked, *d))
                    .map(|(a, d)| TriggerCtx { card: Some(*a), player: Some(self.defending_player(*d)), attacker: Some(*a), target: Some(*d), ..TriggerCtx::default() })
                    .collect()
            }
            (TailTrigger::AttackersDeclared { player, attackers: va, amount, attacked, one_target }, Event::AttackersDeclared { attackers }) => {
                if attackers.is_empty() {
                    return vec![];
                }
                let mut out = Vec::new();
                for (p, group) in self.attack_groups(attackers, player.is_some()) {
                    if !pm(player, p) {
                        continue;
                    }
                    let hits: Vec<(ObjectId, Target)> = group.into_iter().filter(|(a, d)| vm(va, *a) && tm(attacked, *d)).collect();
                    if !*one_target {
                        let n = hits.len() as i32;
                        let enough = amount.0.test(n, amount.1);
                        let remembered = hits.iter().map(|h| Target::Object(h.0)).collect();
                        if enough {
                            out.push(TriggerCtx { player: Some(p), amount: n, target: hits.first().map(|h| h.1), remembered, ..TriggerCtx::default() });
                        }
                        continue;
                    }
                    // 每个被攻击的对象各一次
                    let mut defenders: Vec<Target> = Vec::new();
                    for (_, d) in &hits {
                        if !defenders.contains(d) {
                            defenders.push(*d);
                        }
                    }
                    out.extend(defenders.into_iter().filter_map(|d| {
                        let remembered: Vec<Target> = hits.iter().filter(|h| h.1 == d).map(|h| Target::Object(h.0)).collect();
                        let n = remembered.len() as i32;
                        amount.0.test(n, amount.1).then(|| TriggerCtx { player: Some(self.defending_player(d)), amount: n, target: Some(d), remembered, ..TriggerCtx::default() })
                    }));
                }
                out
            }
            (TailTrigger::AttackerBlocked { valid, blocker }, Event::BlockersDeclared { blocks, .. }) => {
                let mut seen: Vec<ObjectId> = Vec::new();
                let mut out = Vec::new();
                for &(b, a) in blocks {
                    if seen.contains(&a) || !vm(valid, a) || !vm(blocker, b) {
                        continue;
                    }
                    seen.push(a);
                    out.push(TriggerCtx { card: Some(a), attacker: Some(a), blocker: Some(b), ..TriggerCtx::default() });
                }
                out
            }
            (TailTrigger::BecomeMonstrous { valid }, Event::BecameMonstrous { card, amount }) if vm(valid, *card) => vec![TriggerCtx { card: Some(*card), amount: *amount, ..TriggerCtx::default() }],
            (TailTrigger::CounterRemoved { valid, kind }, Event::CountersRemoved { card, kind: k, amount }) => {
                if kind.as_ref().is_some_and(|x| x != k) || !vm(valid, *card) {
                    return vec![];
                }
                (0..(*amount).max(0)).map(|_| TriggerCtx { card: Some(*card), amount: 1, ..TriggerCtx::default() }).collect()
            }
            (TailTrigger::Attached { source, target, relative }, Event::Attached { card, to })
                if vm(source, *card) && vm(target, *to) && relative.as_ref().map_or(true, |v| self.card_matches(v, *to, *card, self.obj(*card).controller)) =>
            {
                vec![TriggerCtx { card: Some(*card), new_card: Some(*to), target: Some(Target::Object(*to)), ..TriggerCtx::default() }]
            }
            (TailTrigger::Shuffled { player }, Event::Shuffled { player: p }) if pm(player, *p) => vec![TriggerCtx { player: Some(*p), ..TriggerCtx::default() }],
            (TailTrigger::Countered { valid }, Event::Countered { card }) if vm(valid, *card) => vec![TriggerCtx { card: Some(*card), player: Some(self.obj(*card).controller), ..TriggerCtx::default() }],
            (TailTrigger::TokenCreated { valid, player }, Event::TokenCreated { card, .. }) if vm(valid, *card) && pm(player, self.obj(*card).controller) => {
                vec![TriggerCtx { card: Some(*card), player: Some(self.obj(*card).controller), ..TriggerCtx::default() }]
            }
            (TailTrigger::ChangesController { valid }, Event::ControlChanged { card, controller }) if vm(valid, *card) => {
                vec![TriggerCtx { card: Some(*card), player: Some(*controller), ..TriggerCtx::default() }]
            }
            (TailTrigger::LosesGame { player }, Event::PlayerLost { player: p }) if pm(player, *p) => {
                // 他离开对局前操控的永久物（800.4a 之后就不在了），给「他输掉时」回头看
                let lki: Vec<ObjectId> = self.battlefield.iter().copied().filter(|&o| self.obj(o).controller == *p).collect();
                vec![TriggerCtx { player: Some(*p), more: Some(Box::new(crate::state::CtxMore { lki, ..Default::default() })), ..TriggerCtx::default() }]
            }
            (TailTrigger::Scried { player, surveil }, Event::Scried { player: p, surveil: s, .. }) if s == surveil && pm(player, *p) => vec![TriggerCtx { player: Some(*p), amount: self.cnt_last_scry().0, ..TriggerCtx::default() }],
            _ => vec![],
        }
    }

    /// 这条异能此刻是否还在等着放、在堆叠上或正在结算。
    fn tail_ability_live(&self, ab: &Arc<Ability>) -> bool {
        self.pending_triggers.iter().any(|t| Arc::ptr_eq(&t.ability, ab))
            || self.placing.as_ref().is_some_and(|p| Arc::ptr_eq(&p.trigger.ability, ab))
            || self.stack.iter().any(|s| s.ability.as_ref().is_some_and(|a| Arc::ptr_eq(a, ab)))
            || self.resolving.as_ref().is_some_and(|r| r.item.ability.as_ref().is_some_and(|a| Arc::ptr_eq(a, ab)))
    }

    /// 这个永久物在战场上的状态触发（603.8）：每条给出异能和条件此刻成不成立。
    /// 给 AI 用：同名传奇二选一时，条件已经成立的那个留下来马上就触发（没有冰指示物的 Dark Depths 复制品）。
    pub fn state_triggers(&self, id: ObjectId) -> Vec<(&Ability, bool)> {
        let o = self.obj(id);
        o.def.triggers.iter()
            .filter(|t| matches!(&t.mode, TriggerMode::Tail(x) if **x == TailTrigger::State) && t.zones.contains(&Zone::Battlefield))
            .map(|t| (&t.ability, t.ext.condition.as_ref().map_or(true, |c| self.condition_at(c, id, o.controller, o.kicked, o.x, &TriggerCtx::default()))))
            .collect()
    }

    /// 状态触发（603.8）：条件成立就触发一次；它还在等着放、在堆叠上时不再触发。
    pub(crate) fn tail_state_triggers(&mut self) {
        let states = std::mem::take(&mut self.tail.state_live);
        self.tail.state_live = states.into_iter().filter(|(_, _, ab)| self.tail_ability_live(ab)).collect();
        // 有牌正在进场、进场替代还没套完（「进场时在神器上放指示物」正问着选哪个）：局面是半截的，不查。
        // 不然避邪符巫妖还没放上护命匣指示物就被看成「没有带指示物的永久物」而触发牺牲（614.12）；
        // 套完之后有人拿优先权前还会再查一遍
        if self.game_over.is_some() || !self.tail.entering_now.is_empty() {
            return;
        }
        let mut fired = Vec::new();
        for &src in &self.battlefield {
            if self.chars(src).abilities_removed {
                continue;
            }
            let o = self.obj(src);
            for (i, t) in o.def.triggers.iter().enumerate() {
                if !matches!(&t.mode, TriggerMode::Tail(x) if **x == TailTrigger::State) || !t.zones.contains(&Zone::Battlefield) {
                    continue;
                }
                if self.tail.state_live.iter().any(|(s, j, _)| *s == src && *j == i) {
                    continue;
                }
                let ok = t.ext.condition.as_ref().map_or(true, |c| self.condition_at(c, src, o.controller, o.kicked, o.x, &TriggerCtx::default()));
                if ok {
                    fired.push((src, i, o.controller, Arc::new(t.ability.clone()), t.optional));
                }
            }
        }
        for (src, i, controller, ability, optional) in fired {
            self.tail.state_live.push((src, i, ability.clone()));
            // 「任何触发多触发一次」也管状态触发；多出来的几份共用同一个异能，全离开堆叠后才会再触发
            let times = self.stx_extra_triggers_of(src, &TriggerCtx::default(), &Event::Resolved { source: src }, &|k| *k == crate::card::statics::restrictions::TrigKind::Any);
            for _ in 0..times {
                self.pending_triggers.push(PendingTrigger { source: src, controller, ability: ability.clone(), optional, ctx: TriggerCtx { card: Some(src), ..TriggerCtx::default() } });
            }
            self.pending_triggers.push(PendingTrigger { source: src, controller, ability, optional, ctx: TriggerCtx { card: Some(src), ..TriggerCtx::default() } });
        }
    }

    /// 目标位的附加限制（要由某位牌手操控、同一操控者）。`chosen` 是前面目标位已经选好的目标。
    fn tail_target_rules_ok(&self, ab: &Ability, slot: usize, t: Target, src: ObjectId, you: PlayerId, ctx: &TriggerCtx, chosen: &[Vec<Target>]) -> bool {
        let ctl_of = |t: Target| match t {
            Target::Player(p) => p,
            Target::Object(o) => self.obj(o).controller,
        };
        for n in &ab.nodes {
            let crate::card::Effect::Tail(e) = &n.effect else { continue };
            let crate::card::effects::misc::TailEffect::TargetRule { slot: s, who, relate, .. } = e.as_ref() else { continue };
            if *s != slot {
                continue;
            }
            let item = crate::state::StackItem { card: None, source: src, controller: you, ability: None, targets: chosen.to_vec(), x: self.obj(src).x, kicked: self.obj(src).kicked, ctx: ctx.clone(), optional: false };
            if let Some(w) = who {
                let players: Vec<PlayerId> = self.who(w, &item).into_iter().map(ctl_of).collect();
                if !players.contains(&ctl_of(t)) {
                    return false;
                }
            }
            // 与父目标的关系：父目标已经选好（在 chosen 里）
            if let (Some((w, r)), Target::Object(o)) = (relate, t) {
                use crate::card::effects::misc::Relate;
                let parents: Vec<ObjectId> = self.who(w, &item).into_iter().filter_map(|x| if let Target::Object(p) = x { Some(p) } else { None }).collect();
                let ok = parents.iter().all(|&p| match r {
                    Relate::SharesType(list) => {
                        let (a, b) = (self.chars(o), self.chars(p));
                        a.types.types.iter().any(|ty| b.is(*ty) && (list.is_empty() || list.contains(ty)))
                    }
                    Relate::CmcAtMost => self.mana_value_of(o) <= self.mana_value_of(p),
                    Relate::PowerAtMost => self.chars(o).power.unwrap_or(0) <= self.chars(p).power.unwrap_or(0),
                    Relate::Other => o != p,
                });
                if !ok {
                    return false;
                }
            }
        }
        true
    }

    /// 这个目标位有没有要看前面目标的附加限制（由点名的牌手操控、与父目标的关系）。
    pub(crate) fn tail_slot_has_rule(&self, ab: &Ability, slot: usize) -> bool {
        ab.nodes.iter().any(|n| matches!(&n.effect, crate::card::Effect::Tail(e) if matches!(e.as_ref(), crate::card::effects::misc::TailEffect::TargetRule { slot: s, who, relate, .. } if *s == slot && (who.is_some() || relate.is_some()))))
    }

    /// 放触发上堆叠时：候选目标再按附加限制筛一遍。
    pub(crate) fn tail_filter_targets(&self, ab: &Ability, slot: usize, options: Vec<Target>, src: ObjectId, you: PlayerId, ctx: &TriggerCtx, chosen: &[Vec<Target>]) -> Vec<Target> {
        options.into_iter().filter(|&t| self.tail_target_rules_ok(ab, slot, t, src, you, ctx, chosen)).collect()
    }

    /// 施放、起动时整组目标的附加限制。
    pub(crate) fn tail_targets_ok(&self, ab: &Ability, src: ObjectId, you: PlayerId, targets: &[Vec<Target>]) -> bool {
        let ctl_of = |t: Target| match t {
            Target::Player(p) => p,
            Target::Object(o) => self.obj(o).controller,
        };
        for n in &ab.nodes {
            let crate::card::Effect::Tail(e) = &n.effect else { continue };
            let crate::card::effects::misc::TailEffect::TargetRule { slot, same_controller, .. } = e.as_ref() else { continue };
            let Some(ts) = targets.get(*slot) else { continue };
            if *same_controller && ts.windows(2).any(|w| ctl_of(w[0]) != ctl_of(w[1])) {
                return false;
            }
            if !ts.iter().all(|&t| self.tail_target_rules_ok(ab, *slot, t, src, you, &TriggerCtx::default(), &targets[..*slot])) {
                return false;
            }
        }
        true
    }

    /// 模式触发放上堆叠时先选模式（603.3c）；选不了任何模式就移除。
    pub(crate) fn tail_trigger_modes(&mut self) -> ModeStep {
        let Some(placing) = self.placing.as_ref() else { return ModeStep::Proceed };
        let Some(m) = placing.trigger.ability.modes.clone() else { return ModeStep::Proceed };
        let (src, ctl) = (placing.trigger.source, placing.trigger.controller);
        // 没有足够合法目标的模式不能选（700.2a）
        let allowed: Vec<usize> = {
            let _aiming = crate::track::TargetingAbilityGuard::enter(src, false);
            (0..m.choices.len()).filter(|&i| m.choices[i].slots.iter().all(|s| s.min == 0 || self.legal_targets(s, src, ctl).len() >= s.min as usize)).collect()
        };
        // 「选一个之前没选过的」、随机选、可以重复选（card/effects/flow_rare.rs）
        let allowed = self.flow3_mode_filter(&m, src, allowed);
        let repeat = m.ext.as_ref().is_some_and(|x| x.repeat);
        if allowed.len() < m.min as usize && !(repeat && !allowed.is_empty()) {
            return ModeStep::Drop;
        }
        if allowed.is_empty() {
            return self.tail_set_modes(vec![]);
        }
        if let Some(pick) = self.flow3_random_modes(&m, &allowed, src, ctl) {
            return self.at_random(|g| g.tail_set_modes(pick));
        }
        let options = crate::card::effects::flow_rare::mode_options(&m, &allowed);
        // 选几项是变量的（「选至多 X 项，X 是你为那个咒语选择模式的次数」）：按这次触发算
        let ctx = self.placing.as_ref().map(|p| p.trigger.ctx.clone()).unwrap_or_default();
        let eval = |a: &Option<crate::card::Amount>, fixed: u32| a.as_ref().map_or(fixed as usize, |a| self.eval_amount(a, src, ctl, 0, &ctx).max(0) as usize);
        let (min, max) = match m.count.as_deref() {
            None => (m.min as usize, m.max as usize),
            Some((lo, hi)) => (eval(lo, m.min), eval(hi, m.max)),
        };
        let max = max.min(options.len());
        let min = min.min(max);
        if max == 0 {
            return self.tail_set_modes(vec![]);
        }
        if min == max && max == options.len() {
            return self.tail_set_modes(options);
        }
        ModeStep::Ask(Decision::PickOptions { player: ctl, source: Some(src), purpose: Purpose::TriggerMode, options: options.into_iter().map(Opt::Mode).collect(), min, max })
    }

    fn tail_set_modes(&mut self, mut chosen: Vec<usize>) -> ModeStep {
        chosen.sort();
        if let Some(src) = self.placing.as_ref().map(|p| p.trigger.source) {
            self.flow3_note_modes(src, &chosen);
        }
        if let Some(p) = self.placing.as_mut() {
            p.trigger.ability = Arc::new(p.trigger.ability.with_modes(&chosen));
            if !chosen.is_empty() {
                p.trigger.ctx.more_mut().modes = chosen.clone();
            }
        }
        // 选了模式＝面临抉择（随机选的在 at_random 里，事件记成随机的）
        if let (false, Some(ctl)) = (chosen.is_empty(), self.placing.as_ref().map(|p| p.trigger.controller)) {
            self.trx_mechanic(crate::card::trigger::modes::Mechanic::Dilemma, ctl, None, 0);
        }
        ModeStep::Proceed
    }

    /// 回答模式触发的模式（选项是 `Opt::Mode(模式序号)`）。
    pub(crate) fn answer_trigger_modes(&mut self, options: &[Opt], picks: Vec<usize>) {
        let chosen: Vec<usize> = picks.iter().filter_map(|&i| if let Some(Opt::Mode(m)) = options.get(i) { Some(*m) } else { None }).collect();
        self.tail_set_modes(chosen);
    }
}
