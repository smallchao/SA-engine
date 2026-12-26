//! 关键字自带效果的结算：费用闸门、结界守护的反击、累积维持、回响、延缓、疯狂、渐逝、奔流……

use crate::card::keyword::additions::{EndAction, KwEffect};
use crate::card::{Ability, Amount, CardType, Cost, CounterKind, Effect, Keyword, Mod};
use crate::casting::costs::GateStep;
use crate::decision::{Action, AltCast, Decision, EngineError};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::pipeline::MoveOpts;
use crate::state::{ContinuousEffect, Game, StackItem, Target, Zone};

use crate::keywords::cast::CastWindow;

/// 这条异能是不是特殊动作（不用堆叠）：是就返回是哪一种。
pub(crate) fn special_action(ab: &Ability) -> Option<KwEffect> {
    match ab.nodes.as_slice() {
        [n] => match &n.effect {
            Effect::Keyword(k @ (KwEffect::Foretell | KwEffect::Plot | KwEffect::Suspend(_) | KwEffect::SuspendX | KwEffect::Companion | KwEffect::PlanarDie | KwEffect::Unveil)) => Some(k.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// 这条起动异能是不是循环（发「循环了」事件）。
pub(crate) fn is_cycling(ab: &Ability) -> bool {
    ab.nodes.first().is_some_and(|n| matches!(n.effect, Effect::Keyword(KwEffect::Cycling)))
}

impl Game {
    /// 执行一个关键字效果。要问人时返回问题。
    pub(crate) fn exec_kw_effect(&mut self, k: &KwEffect, item: &StackItem, answer: Option<Action>) -> Result<Option<Decision>, EngineError> {
        let src = item.source;
        match k {
            KwEffect::Gate(g) if g.times.is_some() => return self.run_gate_times(g, item, answer),
            KwEffect::Gate(g) if g.choose_x.is_some() => match self.run_gate_x(&g.cost, &g.payer, g.choose_x.as_ref().and_then(|m| m.as_ref()), item, answer)? {
                GateStep::Ask(d) => return Ok(Some(d)),
                GateStep::Done(paid) => self.finish_gate(g.kind, paid, item),
            },
            KwEffect::Gate(g) => match self.run_gate(&g.cost, &g.payer, g.x.as_ref(), item, answer)? {
                GateStep::Ask(d) => return Ok(Some(d)),
                GateStep::Done(paid) => self.finish_gate(g.kind, paid, item),
            },
            KwEffect::CounterTriggering => self.counter_by_serial(item.ctx.stack_ref),
            KwEffect::CumulativeUpkeep(cost) => {
                // 先放一个时间指示物（只放一次，progress 记着），再按总数付费，不付就牺牲
                if self.progress == 0 {
                    self.progress = 1;
                    if self.is_on_battlefield(src) {
                        self.add_counters(src, CounterKind::Named("AGE".into()), 1);
                    }
                }
                if !self.is_on_battlefield(src) {
                    return Ok(None);
                }
                let n = self.obj(src).counters.get(&CounterKind::Named("AGE".into())).copied().unwrap_or(0).max(0) as u32;
                let total = cost.times(n);
                let you = crate::card::Who::Defined(crate::card::Defined::You);
                self.kw.cost.paying_cumulative = true;
                let step = self.run_gate(&total, &you, None, item, answer);
                self.kw.cost.paying_cumulative = false;
                match step? {
                    GateStep::Ask(d) => return Ok(Some(d)),
                    GateStep::Done(true) => self.emit(crate::events::Event::CumulativeUpkeepPaid { card: src, paid: true }),
                    GateStep::Done(false) => {
                        self.emit(crate::events::Event::CumulativeUpkeepPaid { card: src, paid: false });
                        self.sacrifice(src);
                    }
                }
            }
            KwEffect::ClearEcho => self.obj_mut(src).ext.echo_pending = false,
            KwEffect::SuspendTick => {
                let time = CounterKind::Named("TIME".into());
                if self.obj(src).zone != Zone::Exile {
                    return Ok(None);
                }
                // 只管移；移走最后一个由「最后一个被移走」那条触发接手（collect_keyword_triggers），
                // 时间旅行之类别的效果移走的也一样走那条
                self.remove_counters(src, time, 1);
            }
            KwEffect::Radiation => self.flow3_radiation(item.controller),
            KwEffect::SuspendCast => {
                // 只看「若它在放逐区」：等结算的工夫又被放上指示物也照样施放
                if self.obj(src).zone == Zone::Exile {
                    let owner = self.obj(src).owner;
                    self.obj_mut(src).ext.suspend_haste = true;
                    self.open_cast_window(CastWindow { player: owner, card: src, alt: AltCast::Free, decline_to: None, face: None });
                }
            }
            KwEffect::MadnessWindow => {
                // 触发它的是被弃进放逐区的那张牌
                let Some(card) = item.ctx.card.or(item.ctx.new_card) else { return Ok(None) };
                if self.obj(card).zone != Zone::Exile {
                    return Ok(None);
                }
                let owner = self.obj(card).owner;
                self.open_cast_window(CastWindow { player: owner, card, alt: AltCast::Madness, decline_to: Some(Zone::Graveyard), face: None });
            }
            KwEffect::FadeTick { kind, vanishing } => {
                if !self.is_on_battlefield(src) {
                    return Ok(None);
                }
                let have = self.obj(src).counters.get(kind).copied().unwrap_or(0);
                if have > 0 {
                    self.remove_counters(src, kind.clone(), 1);
                }
                // 渐逝：移不了就牺牲。消逝的牺牲是另一条触发（最后一个时间指示物被移走，不管谁移的），见 collect_keyword_triggers
                if !*vanishing && have == 0 {
                    self.sacrifice(src);
                }
            }
            KwEffect::PumpTriggered { power, toughness } => {
                let Some(card) = item.ctx.card else { return Ok(None) };
                if self.is_on_battlefield(card) {
                    let p = self.eval_amount(power, src, item.controller, item.x, &item.ctx);
                    let t = self.eval_amount(toughness, src, item.controller, item.x, &item.ctx);
                    let mut mods = Vec::new();
                    if p != 0 {
                        mods.push(Mod::AddPower(Amount::Fixed(p)));
                    }
                    if t != 0 {
                        mods.push(Mod::AddToughness(Amount::Fixed(t)));
                    }
                    if !mods.is_empty() {
                        let timestamp = self.next_timestamp();
                        self.effects.push(ContinuousEffect { source: self.resolving_source(), timestamp, affected: vec![card], mods, until_end_of_turn: true });
                    }
                }
            }
            KwEffect::CountersOnTriggered { kind, amount } => {
                let Some(card) = item.ctx.card else { return Ok(None) };
                let n = self.eval_amount(amount, src, item.controller, item.x, &item.ctx);
                if self.is_on_battlefield(card) {
                    self.add_counters(card, kind.clone(), n);
                }
            }
            KwEffect::ReturnWithCounter(kind) => {
                // 死去的那张牌现在在坟场里的那个对象
                let Some(died) = item.ctx.card else { return Ok(None) };
                let Some(now) = self.obj(died).moved_to else { return Ok(None) };
                if self.obj(now).zone != Zone::Graveyard {
                    return Ok(None);
                }
                let owner = self.obj(now).owner;
                if let Some(id) = self.move_object(now, Zone::Battlefield, MoveOpts { controller: Some(owner), ..MoveOpts::default() }) {
                    if self.is_on_battlefield(id) {
                        self.add_counters(id, kind.clone(), 1);
                    }
                }
            }
            KwEffect::Renowned => {
                if self.is_on_battlefield(src) {
                    self.obj_mut(src).ext.renowned = true;
                    let ctl = self.obj(src).controller;
                    self.trx_mechanic(crate::card::trigger::modes::Mechanic::Renowned, ctl, Some(src), 0);
                }
            }
            KwEffect::Cycling => {}
            KwEffect::Specialize => return self.exec_specialize(item, answer),
            KwEffect::Foretell | KwEffect::Plot | KwEffect::Suspend(_) => self.do_kw_special_action(item.controller, src, k.clone()),
            KwEffect::Unearth => {
                if self.obj(src).zone == Zone::Graveyard {
                    let owner = self.obj(src).owner;
                    if let Some(id) = self.move_object(src, Zone::Battlefield, MoveOpts { controller: Some(owner), ..MoveOpts::default() }) {
                        if self.is_on_battlefield(id) {
                            self.obj_mut(id).ext.unearthed = true;
                            self.obj_mut(id).ext.end_due = Some(EndAction::Exile);
                            self.obj_mut(id).ext.end_due_by = Some(item.controller);
                            self.grant_haste(id);
                        }
                    }
                }
            }
            KwEffect::Ninjutsu => {
                // 指挥官忍术从命令区起动（702.49d）
                if matches!(self.obj(src).zone, Zone::Hand | Zone::Command) {
                    let owner = self.obj(src).owner;
                    // 攻击被换回手上的那个生物原本在攻击的牌手或鹏洛客（702.49c）
                    let defender = self.kw.ninja_defender.remove(&src).or_else(|| self.combat.as_ref().and_then(|c| c.attackers.first().map(|(_, d)| *d))).or_else(|| self.opponents(owner).first().map(|p| Target::Player(*p)));
                    if let Some(id) = self.move_object(src, Zone::Battlefield, MoveOpts { controller: Some(owner), tapped: true, ..MoveOpts::default() }) {
                        if let (true, Some(d), Some(c)) = (self.is_on_battlefield(id), defender, self.combat.as_mut()) {
                            // 直接放进战斗：没有宣告进攻，不触发「进攻时」（508.4）
                            c.attackers.push((id, d));
                        }
                    }
                }
            }
            KwEffect::EndOfTurn(a) => {
                let Some(card) = item.ctx.card else { return Ok(None) };
                if self.is_on_battlefield(card) {
                    match a {
                        EndAction::Exile => {
                            self.move_object(card, Zone::Exile, MoveOpts::default());
                        }
                        EndAction::ReturnToHand => {
                            self.move_object(card, Zone::Hand, MoveOpts::default());
                        }
                        // 牺牲不了别人操控的永久物（701.17a）：急袭的生物、动员的战士被夺走后，这条触发落空
                        EndAction::Sacrifice => {
                            if self.obj(card).controller == item.controller {
                                self.sacrifice(card);
                            }
                        }
                        EndAction::WarpExile => {
                            let turn = self.turn;
                            if let Some(n) = self.move_object(card, Zone::Exile, MoveOpts::default()) {
                                if self.obj(n).zone == Zone::Exile {
                                    self.obj_mut(n).ext.warped_turn = Some(turn);
                                }
                            }
                        }
                    }
                }
            }
            KwEffect::Cascade => self.cascade(item),
            KwEffect::ReboundWindow => {
                if self.obj(src).zone == Zone::Exile {
                    let owner = self.obj(src).owner;
                    self.open_cast_window(CastWindow { player: owner, card: src, alt: AltCast::Free, decline_to: None, face: None });
                }
            }
            KwEffect::MiracleReveal => {
                let Some(card) = item.ctx.card else { return Ok(None) };
                if self.obj(card).zone != Zone::Hand {
                    return Ok(None);
                }
                let owner = self.obj(card).owner;
                match answer {
                    // 付不起就不问：问了也施放不了，展示只是白白亮牌
                    None if !self.can_cast_in_window(CastWindow { player: owner, card, alt: AltCast::Miracle, decline_to: None, face: None }) => {}
                    None => return Ok(Some(Decision::yes_no(owner, card))),
                    Some(Action::PickOptions { picks }) => {
                        if picks == [0] {
                            self.emit(crate::events::Event::Revealed { player: owner, cards: vec![card] });
                            self.note_revealed(&[card]);
                            let window = crate::card::ability::Node { effect: Effect::Keyword(KwEffect::MiracleWindow), condition: None, optional: false };
                            let ability = std::sync::Arc::new(Ability { slots: vec![], nodes: vec![window], modes: None });
                            self.pending_triggers.push(crate::state::PendingTrigger { source: card, controller: owner, ability, optional: false, ctx: item.ctx.clone() });
                        }
                    }
                    Some(a) => return Err(EngineError::Illegal(format!("要回答是否展示奇迹牌，不能 {a:?}"))),
                }
            }
            KwEffect::MiracleWindow => {
                let Some(card) = item.ctx.card else { return Ok(None) };
                if self.obj(card).zone == Zone::Hand {
                    let owner = self.obj(card).owner;
                    self.open_cast_window(CastWindow { player: owner, card, alt: AltCast::Miracle, decline_to: None, face: None });
                }
            }
            KwEffect::Drain => {
                let you = item.controller;
                let mut lost = 0;
                for p in self.opponents(you) {
                    let before = self.player(p).life;
                    self.lose_life(p, 1);
                    lost += before - self.player(p).life;
                }
                self.gain_life(you, lost);
            }
            KwEffect::SacrificeSelf => {
                if self.is_on_battlefield(src) {
                    self.sacrifice(src);
                }
            }
            other => return self.exec_kw_more(other, item, answer),
        }
        Ok(None)
    }

    /// 「你可以付这笔费用任意多次」：先选付几次（付得起的范围内），一次付清，次数记进名字给后面的数值读。
    fn run_gate_times(&mut self, g: &crate::card::keyword::additions::Gate, item: &StackItem, answer: Option<Action>) -> Result<Option<Decision>, EngineError> {
        let Some(t) = g.times.as_ref() else { return Ok(None) };
        let payer = item.controller;
        let opts = crate::casting::variable_costs::cost_opts(&g.cost);
        // 次数越多越贵：找付得起的最大次数（没写上限的到 X_MAX）
        let max = crate::casting::announce::max_payable(0, t.max.unwrap_or(crate::casting::announce::X_MAX), |n| self.plan_payment_opts(payer, &g.cost.times(n).mana, &[], &opts).is_some());
        let n = match answer {
            Some(Action::PickNumber { n }) if (0..=max as i32).contains(&n) => n as u32,
            Some(a) => return Err(EngineError::Illegal(format!("要选付几次，不能 {a:?}"))),
            None if max == 0 => 0,
            None => return Ok(Some(Decision::PickNumber { player: payer, source: Some(item.source), purpose: crate::decision::Purpose::PayCost, min: 0, max: max as i32 })),
        };
        if n > 0 {
            let cost = g.cost.times(n);
            let Some(payment) = self.plan_payment_opts(payer, &cost.mana, &[], &opts) else { return Err(EngineError::Illegal("付不起".into())) };
            self.pay_mana(payer, &cost.mana, &payment);
        }
        self.memory_mut(item.source).stored.insert(t.name.clone(), n as i32);
        self.finish_gate(g.kind, n > 0, item);
        Ok(None)
    }

    /// 给一个永久物敏捷（冲锋、闪击、发掘、延缓）：跟着这个对象，换区就没了。
    pub(crate) fn grant_haste(&mut self, id: ObjectId) {
        let timestamp = self.next_timestamp();
        self.effects.push(ContinuousEffect { source: self.resolving_source(), timestamp, affected: vec![id], mods: vec![Mod::AddKeyword(Keyword::Haste)], until_end_of_turn: false });
    }

    /// 反击堆叠上编号为 serial 的咒语或异能（不能被反击的咒语不理会）。
    pub(crate) fn counter_by_serial(&mut self, serial: u64) {
        if serial == 0 {
            return;
        }
        let Some(pos) = self.stack.iter().position(|s| s.ctx.serial == serial) else { return };
        if let Some(card) = self.stack[pos].card {
            if !self.can_be_countered(card) {
                return self.emit(Event::CounterFailed { card });
            }
            if self.trx_replace_counter(card) {
                return;
            }
            self.note_spell_lki(card);
            self.stack.remove(pos);
            self.emit(Event::Countered { card });
            self.spell_leaves_stack(card);
        } else {
            let source = self.stack.remove(pos).source;
            self.emit(Event::AbilityCountered { source });
        }
    }

    /// 特殊动作（116.2）：付完费立刻做，不用堆叠。
    pub(crate) fn do_kw_special_action(&mut self, player: PlayerId, source: ObjectId, what: KwEffect) {
        if matches!(what, KwEffect::Companion) {
            return self.companion_to_hand(source);
        }
        if matches!(what, KwEffect::PlanarDie) {
            return self.roll_planar_die(player);
        }
        if matches!(what, KwEffect::Unveil) {
            // 亮出费用里的 {X}：记到身份牌上，「当此牌亮出时……X」的触发读它（选几个目标、数量）
            self.obj_mut(source).x = self.kw.special_x;
            return self.turn_identity_up(source);
        }
        // 谋划也可以从牌库顶（Fblthp）
        let from_library = matches!(what, KwEffect::Plot) && self.obj(source).zone == Zone::Library;
        if self.obj(source).zone != Zone::Hand && !from_library {
            return;
        }
        let turn = self.turn;
        // 效果给的预示（「你手里的牌有预示」）：预示后在放逐区还得有它，才能照预示费用施放
        let granted_foretell = self.chars(source).keywords.iter().find(|k| matches!(k, Keyword::Foretell(_)) && !self.obj(source).def.keywords.contains(k)).cloned();
        if let Some(id) = self.move_object(source, Zone::Exile, MoveOpts::default()) {
            match what {
                KwEffect::Foretell => {
                    self.obj_mut(id).ext.foretold_turn = Some(turn);
                    self.cnt_note_foretold(id, self.obj(id).owner);
                    if let Some(k) = granted_foretell {
                        let timestamp = self.next_timestamp();
                        self.effects.push(ContinuousEffect { source: self.resolving_source(), timestamp, affected: vec![id], mods: vec![Mod::AddKeyword(k)], until_end_of_turn: false });
                        self.stx_offzone_chars();
                    }
                    let owner = self.obj(id).owner;
                    self.trx_mechanic(crate::card::trigger::modes::Mechanic::Foretold, owner, Some(id), 0);
                }
                KwEffect::Plot => {
                    self.obj_mut(id).ext.plotted_turn = Some(turn);
                    let owner = self.obj(id).owner;
                    self.trx_mechanic(crate::card::trigger::modes::Mechanic::Plotted, owner, Some(id), 0);
                }
                KwEffect::Suspend(n) => {
                    self.obj_mut(id).ext.suspended = true;
                    self.add_counters(id, CounterKind::Named("TIME".into()), n as i32);
                }
                KwEffect::SuspendX => {
                    let n = self.kw.special_x;
                    self.obj_mut(id).ext.suspended = true;
                    self.add_counters(id, CounterKind::Named("TIME".into()), n as i32);
                }
                _ => {}
            }
        }
    }

    /// 奔流（702.85）：从牌库顶放逐，直到放逐到一张法术力值比奔流咒语小的非地牌；可以免费施放它；
    /// 其余放逐的牌以随机顺序放到牌库底（不施放的那张也去底）。
    fn cascade(&mut self, item: &StackItem) {
        let you = item.controller;
        let mv = self.mana_value_of(item.source);
        let mut exiled: Vec<ObjectId> = Vec::new();
        let mut hit = None;
        while let Some(top) = self.player(you).library.last().copied() {
            let Some(id) = self.move_object(top, Zone::Exile, MoveOpts::default()) else { break };
            let c = self.chars(id);
            if !c.is(CardType::Land) && self.mana_value_of(id) < mv {
                hit = Some(id);
                break;
            }
            exiled.push(id);
        }
        // 「奔流时，可以把放逐的牌里的一张地放进战场」：放逐完、决定施放之前（crate::replacement::midway）
        let all: Vec<ObjectId> = exiled.iter().copied().chain(hit).collect();
        self.midway_cascade(you, &all);
        self.rng.shuffle(&mut exiled);
        for c in exiled {
            if self.obj(c).zone == Zone::Exile {
                self.move_object(c, Zone::Library, MoveOpts { bottom: true, ..MoveOpts::default() });
            }
        }
        if let Some(card) = hit {
            self.open_cast_window(CastWindow { player: you, card, alt: AltCast::Free, decline_to: Some(Zone::Library), face: None });
        }
    }

    /// 咒语能不能被反击（「不能被反击」的替代效果，Layer$ CantHappen）。
    pub(crate) fn can_be_countered(&self, card: ObjectId) -> bool {
        // 用「不能被反击」的法术力施放的（crate::casting::variable_costs）
        !self.counter_prevented(card) && !self.rider_uncounterable(card)
    }

    /// 堆叠上的这个咒语此刻不能被反击（牌面写的、别的永久物给的、用灵魂洞窟一类法术力施放的都算）：给界面与 AI 看。
    pub fn spell_uncounterable(&self, card: ObjectId) -> bool {
        self.stack.iter().any(|s| s.card == Some(card)) && !self.can_be_countered(card)
    }

    /// 这笔费用谁都付不起时直接当没付（给「付费才……」一类用）。
    #[allow(dead_code)]
    pub(crate) fn cost_is_free(cost: &Cost) -> bool {
        cost.mana.is_free() && cost.parts.is_empty() && !cost.tap && !cost.untap
    }

    /// 某位牌手的毒性指示物。
    pub fn poison(&self, p: PlayerId) -> i32 {
        self.player_counter(p, &CounterKind::Named("POISON".into()))
    }

    /// 对牌手的伤害或效果带来的毒性指示物。
    pub(crate) fn give_poison(&mut self, p: PlayerId, n: i32) {
        if n <= 0 {
            return;
        }
        self.add_player_counter(p, CounterKind::Named("POISON".into()), n);
    }

    #[allow(dead_code)]
    fn target_player(t: Target) -> Option<PlayerId> {
        match t {
            Target::Player(p) => Some(p),
            Target::Object(_) => None,
        }
    }
}
