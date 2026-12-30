//! 结算（608）。结算是一台状态机：一个节点一个节点地执行，要人选的地方停下来交出问题，
//! 答案回来接着走：引擎从不在结算里等人。

use std::sync::Arc;

use crate::card::ability::{AnimateMod, Condition, DiscardMode, Effect, ManaProduce, Node};
use crate::card::statics::Mod;
use crate::card::{Amount, Defined, Keyword, Who};
use crate::decision::{Action, Decision, EngineError, Opt, Pile, Purpose};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::mana::{Color, ManaPool};
use crate::pipeline::MoveOpts;
use crate::state::{ContinuousEffect, Game, Resolving, StackItem, Target, Zone};

pub(crate) enum NodeResult {
    Done,
    Need(Decision),
    /// 一批同时询问已经开了（crate::simul），结算停在这个节点，收齐后重进
    Waiting,
}

impl Game {
    pub(crate) fn resolve_top(&mut self) {
        let Some(mut item) = self.stack.pop() else { return };
        self.loops_stack_popped();
        // 起动式异能：把起动时宣告的值写回来源名下（后来又起动过一次会把它改掉）
        if let Some(a) = item.ctx.more.as_ref().and_then(|m| m.announced.clone()) {
            let (kinds, values, choices) = *a;
            self.write_announced(item.source, &kinds, &values, &choices);
        }
        self.bestow_fallback(&mut item);
        self.mutate_fallback(&mut item);
        // 复核目标时，筛选里的数值（「法术力值不大于弃掉那张的」TriggerRemembered$、X）按这一项的现场取，
        // 跟放上堆叠时一样（crate::filter::props::filter_frame 认正在结算的那一项）
        let outer = self.resolving.replace(Resolving { item: item.clone(), next: 0, optional_answered: false, lki_targets: None, intervening: None, gate_held: None });
        // 取目标的，目标全都不合法就不结算（608.2b）
        if let Some(ab) = &item.ability {
            // 「就算目标不合法也照样结算」的不算（CantFizzle$）
            let had = item.targets.iter().any(|t| !t.is_empty()) && !ab.slots.iter().any(|s| s.count.as_ref().is_some_and(|c| c.cant_fizzle));
            if had {
                let any_legal = ab.slots.iter().enumerate().any(|(i, s)| {
                    item.targets.get(i).is_some_and(|ts| ts.iter().any(|t| self.target_still_legal_for(s, *t, &item)))
                });
                if !any_legal {
                    self.resolving = outer;
                    self.emit(Event::Fizzled { source: item.source });
                    if let Some(card) = item.card {
                        self.spell_leaves_stack(card);
                    }
                    self.priority = Some(self.active);
                    return;
                }
            }
        }
        let lki_targets = item.ability.as_ref().map(|ab| {
            item.targets
                .iter()
                .enumerate()
                .map(|(i, ts)| ts.iter().copied().filter(|t| ab.slots.get(i).map_or(true, |s| self.target_still_legal_for(s, *t, &item))).collect())
                .collect()
        });
        drop(outer);
        self.resolving = Some(Resolving { item, next: 0, optional_answered: false, lki_targets, intervening: None, gate_held: None });
        self.fix_intervening_if();
        self.begin_resolution();
        self.progress = 0;
        self.node_confirmed = false;
        // 「每回合只能这么做一次」：几条一起上了堆叠，前面已经做过一次，后面的结算时什么也不做、也不问（603.2i）
        if self.trigger_limit_spent() {
            self.finish_resolution_as(false);
            return;
        }
        // 没有答案时不会出错
        let _ = self.continue_resolution(None);
    }

    /// 插入式「如果」（603.4）开始结算时查一次、记下结果：这次结算自己的步骤改了局面也不再重查
    /// （「你可以移去一个 +1/+1 指示物，若你如此作则抓一张牌」移掉的是最后一个，牌照抓）。
    fn fix_intervening_if(&mut self) {
        let Some(r) = self.resolving.as_ref() else { return };
        if let Some(c) = r.item.ctx.more.as_ref().filter(|m| m.delayed).and_then(|m| m.delayed_condition.clone()) {
            let holds = self.condition_holds(&c, &r.item);
            self.resolving.as_mut().unwrap().intervening = Some((c, holds));
            return;
        }
        let Some(ti) = r.item.ctx.more.as_ref().and_then(|m| m.trigger_index) else { return };
        let src = r.item.source;
        let printed = &self.obj(src).def.triggers;
        let cond = match printed.get(ti) {
            Some(t) => t.ext.condition.clone(),
            None => self
                .chars(src)
                .granted
                .iter()
                .filter_map(|g| match g {
                    crate::card::activated::Granted::Trigger(t) => Some(t),
                    _ => None,
                })
                .nth(ti - printed.len())
                .and_then(|t| t.ext.condition.clone()),
        };
        let Some(c) = cond else { return };
        let holds = self.condition_holds(&c, &r.item);
        self.resolving.as_mut().unwrap().intervening = Some((c, holds));
    }

    /// 节点的条件成立吗：其中插入式「如果」那一段用开始结算时记下的结果。
    fn node_condition_holds(&self, c: &Condition, item: &StackItem) -> bool {
        if self.resolving.as_ref().is_some_and(|r| r.gate_held.as_ref().is_some_and(|(held, until)| r.next < *until && held == c)) {
            return true;
        }
        match self.resolving.as_ref().and_then(|r| r.intervening.as_ref()) {
            Some((fixed, holds)) if c == fixed => *holds,
            Some(_) => match c {
                Condition::All(list) => list.iter().all(|c| self.node_condition_holds(c, item)),
                _ => self.condition_holds(c, item),
            },
            None => self.condition_holds(c, item),
        }
    }

    /// 正在结算的这条触发本回合已经做满次数了（ResolvedLimit$；触发时也查一遍，crate::triggers::params）。
    fn trigger_limit_spent(&self) -> bool {
        let Some(r) = self.resolving.as_ref() else { return false };
        let Some(ti) = r.item.ctx.more.as_ref().and_then(|m| m.trigger_index) else { return false };
        let src = r.item.source;
        // 编号跟触发时一样数：卡面的在前，第 6 层获得的在后（crate::triggers）
        let printed = &self.obj(src).def.triggers;
        let limit = match printed.get(ti) {
            Some(t) => t.ext.trx.as_deref().and_then(|x| x.resolved_limit),
            None => self
                .chars(src)
                .granted
                .iter()
                .filter_map(|g| match g {
                    crate::card::activated::Granted::Trigger(t) => Some(t),
                    _ => None,
                })
                .nth(ti - printed.len())
                .and_then(|t| t.ext.trx.as_deref().and_then(|x| x.resolved_limit)),
        };
        limit.is_some_and(|n| self.track.resolved_triggers.get(&(src, ti)).copied().unwrap_or(0) >= n)
    }

    /// 接着结算；`answer` 是刚才那个问题的回答。
    pub(crate) fn continue_resolution(&mut self, mut answer: Option<Action>) -> Result<(), EngineError> {
        loop {
            let Some(r) = self.resolving.as_ref() else { return Ok(()) };
            let item = r.item.clone();
            // 「你可以……」要做的每一步都被条件挡掉了（魔法力库结算时已经竖着）：没有可决定的事，不问
            let nothing_to_do = item.optional
                && !r.optional_answered
                && r.next == 0
                && item.ability.as_ref().is_some_and(|a| !a.nodes.is_empty() && a.nodes.iter().all(|n| n.condition.as_ref().is_some_and(|c| !self.condition_holds(c, &item))));
            if nothing_to_do {
                self.finish_resolution();
                return Ok(());
            }
            if item.optional && !r.optional_answered {
                match answer.take() {
                    Some(Action::PickOptions { picks }) => {
                        self.resolving.as_mut().unwrap().optional_answered = true;
                        if picks != [0] {
                            // 选了不做：不占「每回合一次」的名额，后面那条还能做
                            self.finish_resolution_as(false);
                            return Ok(());
                        }
                    }
                    Some(a) => return Err(EngineError::Illegal(format!("要回答是否发动，不能 {a:?}"))),
                    None => {
                        self.awaiting = Some(Decision::yes_no(item.controller, item.source));
                        return Ok(());
                    }
                }
            }
            let nodes: Vec<Node> = item.ability.as_ref().map(|a| a.nodes.clone()).unwrap_or_default();
            let next = self.resolving.as_ref().unwrap().next;
            let Some(node) = nodes.get(next) else {
                // 永久物咒语「以……的复制品进场」：进场前先问复制谁
                if let Some(d) = self.clone_entry_choice(&item, answer.take())? {
                    self.awaiting = Some(d);
                    return Ok(());
                }
                self.finish_resolution();
                return Ok(());
            };
            // 往下一节走。`touched`：这一节动过局面，要把全场的特征重算一遍；只做判断的（条件不成立被跳过的、
            // 「若……则改为……」的分支节点：它只挑出接着做哪几节）没动局面，不用算
            //（硬盔虫聚群每条触发都先过一个分支节点，场上几百个永久物时白算一遍就是零点几毫秒）
            let step = |g: &mut Game, touched: bool| {
                g.resolving.as_mut().unwrap().next += 1;
                g.progress = 0;
                g.node_confirmed = false;
                g.kw.repl_order = None;
                if touched {
                    g.refresh();
                }
            };
            let advance = |g: &mut Game| step(g, true);
            if node.condition.as_ref().is_some_and(|c| !self.node_condition_holds(c, &item)) {
                step(self, false);
                continue;
            }
            if let (Some(c), crate::card::Effect::Keyword(crate::card::keyword::additions::KwEffect::Gate(g))) = (&node.condition, &node.effect) {
                if let crate::card::keyword::additions::GateKind::Branch { main, .. } = g.kind {
                    self.resolving.as_mut().unwrap().gate_held = Some((c.clone(), next + 1 + main));
                }
            }
            // 「你可以时空行走」（塔迪斯）：不是时空竞逐的对局走不了，不用问
            if node.optional && !self.is_planechase() && matches!(&node.effect, crate::card::Effect::Seat(e) if matches!(**e, crate::card::seat::SeatEffect::Planeswalk)) {
                step(self, false);
                continue;
            }
            if node.optional && !self.node_confirmed {
                match answer.take() {
                    Some(Action::PickOptions { picks }) if picks == [0] => self.node_confirmed = true,
                    Some(Action::PickOptions { .. }) => {
                        advance(self);
                        continue;
                    }
                    Some(a) => return Err(EngineError::Illegal(format!("要回答是否执行，不能 {a:?}"))),
                    None => {
                        // 由别人施放的（「目标对手可以施放……」）：要不要由施放者决定
                        let decider = match &node.effect {
                            crate::card::Effect::Obj(o) => match &**o {
                                crate::effects::objects::ObjEffect::Play(pl) => pl.caster.as_ref().and_then(|w| self.first_player(w, &item)).filter(|p| !self.player(*p).lost),
                                _ => None,
                            },
                            _ => None,
                        };
                        self.awaiting = Some(Decision::yes_no(decider.unwrap_or(item.controller), item.source));
                        return Ok(());
                    }
                }
            }
            // 616.1：有两个以上替代效果时先问顺序
            if let Some(d) = self.replacement_order_gate(node, &item, &mut answer)? {
                self.awaiting = Some(d);
                return Ok(());
            }
            // 结算推进到一个新节点是新的一次动作（crate::lki）：上一节点离场的牌这时已在坟场，看得见这一节点的离场。
            // 回答问题后接着做、当场执行的异能（替代效果、进场选择）都在动作中途
            if self.progress == 0 && answer.is_none() && !self.mid_inline() {
                self.begin_action();
            }
            let only_branches = matches!(&node.effect, crate::card::Effect::Flow(f) if matches!(**f, crate::card::effects::flow::FlowEffect::Branch { .. }));
            match self.exec_node(node, &item, answer.take())? {
                NodeResult::Done => step(self, !only_branches),
                NodeResult::Need(d) => {
                    self.awaiting = Some(d);
                    return Ok(());
                }
                NodeResult::Waiting => return Ok(()),
            }
        }
    }

    fn finish_resolution(&mut self) {
        self.finish_resolution_as(true);
    }

    /// `done`：这条触发真的做了（没做的，选了不做、次数已满，不记进「本回合结算过几次」）。
    fn finish_resolution_as(&mut self, done: bool) {
        let Some(r) = self.resolving.take() else { return };
        self.simul_answers.clear();
        self.fx.one_of.clear();
        // 当场执行的异能（替代效果、进场选择，crate::suspend）做完不算「结算」
        if self.mid_inline() {
            return;
        }
        self.tail.peek_subjects.clear();
        let item = r.item;
        if let Some(ti) = item.ctx.more.as_ref().and_then(|m| m.trigger_index) {
            if done {
                *self.track.resolved_triggers.entry((item.source, ti)).or_insert(0) += 1;
            }
        } else if let Some(ai) = item.ctx.more.as_ref().and_then(|m| m.ability_index) {
            *self.track.resolved_activated.entry((item.source, ai)).or_insert(0) += 1;
        }
        self.emit(Event::Resolved { source: item.source });
        if let Some(card) = item.card {
            let def = self.obj(card).def.clone();
            if def.types.is_permanent() {
                let carry = Some(self.obj(card).ext);
                let opts = MoveOpts { controller: Some(item.controller), kicked: item.kicked, x: item.x, carry, face: self.enter_as_from_stack(card), ..MoveOpts::default() };
                let new_id = self.move_object(card, Zone::Battlefield, opts);
                if let (true, Some(new_id)) = (def.is_aura(), new_id) {
                    match item.targets.first().and_then(|ts| ts.first()).copied() {
                        Some(Target::Object(t)) => {
                            // 「结附坟场里的生物牌」（Animate Dead）：贴在坟场里的那张牌上
                            let host_ok = self.is_on_battlefield(t) || self.obj(t).zone == Zone::Graveyard && def.enchant().is_some_and(|v| v.names_zone(Zone::Graveyard));
                            if host_ok && self.is_on_battlefield(new_id) {
                                self.obj_mut(new_id).attached_to = Some(t);
                                self.emit(Event::Attached { card: new_id, to: t });
                            }
                        }
                        // 结附牌手的灵气（诅咒）
                        Some(Target::Player(p)) if self.is_on_battlefield(new_id) && !self.player(p).lost => self.attach_to_player(new_id, p),
                        _ => {}
                    }
                }
            } else if !self.face_spell_resolved(card) && !self.spell_resolved_elsewhere(card) {
                self.spell_leaves_stack(card);
            }
        }
        self.refresh();
        self.priority = Some(self.active);
        if std::mem::take(&mut self.flow3.skip_priority) {
            self.priority = None;
        }
        self.after_opening_resolution();
    }

    /// 瞬间／法术离开堆叠：进坟场，以返照施放的改为放逐（702.34a）。
    pub(crate) fn spell_leaves_stack(&mut self, card: ObjectId) {
        let to = if self.obj(card).flashback { Zone::Exile } else { Zone::Graveyard };
        self.move_object(card, to, MoveOpts::default());
    }

    /// AI 读牌面：`card` 的「自己进场」触发里带插入式条件（「如果场上有五个或更多其他生物」）、而条件此刻不成立的那些异能。
    /// 按「由 `you` 现在把它放进战场」来查，牌自己还不在场，不算进「其他」里。
    pub fn unmet_etb_triggers(&self, card: ObjectId, you: PlayerId) -> Vec<&crate::card::ability::Ability> {
        use crate::card::trigger::TriggerMode;
        let ctx = crate::state::TriggerCtx::default();
        self.obj(card)
            .def
            .triggers
            .iter()
            .filter(|t| matches!(&t.mode, TriggerMode::ChangesZone { destination: Some(d), valid: Some(v), .. } if d.contains(&Zone::Battlefield) && v.alts.iter().all(|a| a.props.contains(&crate::card::filter::valid::Prop::Itself))))
            .filter(|t| t.ext.condition.as_ref().is_some_and(|c| !self.condition_at(c, card, you, false, 0, &ctx)))
            .map(|t| &t.ability)
            .collect()
    }

    pub(crate) fn condition_holds(&self, c: &Condition, item: &StackItem) -> bool {
        self.condition_at(c, item.source, item.controller, item.kicked, item.x, &item.ctx)
    }

    /// 堆叠上这一项要是此刻结算，这个条件成不成立。AI 给咒语打分用：「若本回合有对手施放过蓝色或黑色咒语，抓一张牌」
    /// 这种看局面的条件，放上堆叠后先算一遍，不成立的那一节不算分。
    /// 还没结算时「这次的目标」（`Targeted$CardManaCost`）别处取不到：照这一项选好的目标算（搅扰群列「目标法术力值是 X 才反击」）。
    pub fn condition_now(&self, c: &Condition, item: &StackItem) -> bool {
        let _chosen = crate::track::ChoosingGuard::enter(item.source, &item.targets);
        self.condition_holds(c, item)
    }

    pub(crate) fn condition_at(&self, c: &Condition, source: ObjectId, you: PlayerId, kicked: bool, x: u32, ctx: &crate::state::TriggerCtx) -> bool {
        let _filter_ctx = crate::track::FilterCtxGuard::enter_if_nonempty(source, x, ctx);
        let gy = &self.player(you).graveyard;
        match c {
            Condition::Kicked => kicked,
            Condition::NotKicked => !kicked,
            // 队友的回合也是「你的回合」（810.6）
            Condition::YourTurn => self.is_turn_of(you),
            Condition::NotYourTurn => !self.is_turn_of(you),
            Condition::Threshold => gy.len() >= 7,
            Condition::Delirium => {
                let mut types: Vec<crate::card::CardType> = gy.iter().flat_map(|&c| self.chars(c).types.types.clone()).collect();
                types.sort();
                types.dedup();
                types.len() >= 4
            }
            Condition::Metalcraft => self.permanents_of(you).into_iter().filter(|&p| self.chars(p).is(crate::card::CardType::Artifact)).count() >= 3,
            Condition::Hellbent => self.player(you).hand.is_empty(),
            Condition::Present { valid, cmp, n } => {
                let count = self.battlefield.iter().filter(|&&id| !self.tail.entering_now.contains(&id) && !self.tail.entry_peers.contains(&id) && self.card_matches(valid, id, source, you)).count() as i32
                    + self.count_valid_players(valid, source, you);
                cmp.test(count, *n)
            }
            Condition::Compare { amount, cmp, n } => cmp.test(self.eval_amount(amount, source, you, x, ctx), *n),
            Condition::All(list) => list.iter().all(|c| self.condition_at(c, source, you, kicked, x, ctx)),
            Condition::OptionalCostPaid => self.obj(source).ext.optional_paid,
            Condition::DefinedCount { who, valid, cmp, n } => cmp.test(self.defined_count(who, valid, source, you, x, ctx), *n),
            Condition::Kw(k) => self.kw_condition(k, source, ctx),
            Condition::Seat(s) => self.seat_condition(s, source, you, ctx),
            Condition::Trx(t) => self.trx_condition(t, source, you, ctx),
            Condition::Fxp(c) => self.fxp_condition(c, source, you, ctx),
        }
    }

    /// 静态能力此刻起不起作用：来源没失去异能、出现条件成立。
    pub fn static_condition_ok(&self, s: &crate::card::StaticAbility, source: ObjectId) -> bool {
        self.static_condition_ok_in(s, source, &crate::state::TriggerCtx::default())
    }

    fn static_condition_ok_in(&self, s: &crate::card::StaticAbility, source: ObjectId, ctx: &crate::state::TriggerCtx) -> bool {
        if self.chars(source).abilities_removed {
            return false;
        }
        let o = self.obj(source);
        s.condition.as_ref().map_or(true, |c| self.condition_at(c, source, o.controller, o.kicked, o.x, ctx))
    }

    /// 获得的静态能力此刻起不起作用：只看出现条件。
    pub(crate) fn granted_static_ok(&self, s: &crate::card::StaticAbility, source: ObjectId) -> bool {
        self.granted_static_ok_in(s, source, &crate::state::TriggerCtx::default())
    }

    fn granted_static_ok_in(&self, s: &crate::card::StaticAbility, source: ObjectId, ctx: &crate::state::TriggerCtx) -> bool {
        let o = self.obj(source);
        s.condition.as_ref().map_or(true, |c| self.condition_at(c, source, o.controller, o.kicked, o.x, ctx))
    }

    /// 这个来源此刻起作用的静态能力：卡面的（没失去异能、出现条件成立），后面接第 6 层获得的
    /// （「它获得『……』直到回合结束」；获得的不受「失去所有异能」影响，被清掉的早就不在 granted 里了）。
    /// 按来源查「谁有这条静态能力」都从这里取，别直接读 `def.statics`：那样会漏掉获得的。
    pub(crate) fn live_statics(&self, s: ObjectId) -> impl Iterator<Item = &crate::card::StaticAbility> + '_ {
        let printed = self.obj(s).def.statics.iter().filter(move |st| self.static_condition_ok(st, s));
        let granted = self.chars(s).granted.iter().filter_map(|g| match g {
            crate::card::activated::Granted::Static(st) => Some(st),
            _ => None,
        });
        printed.chain(granted.filter(move |st| self.granted_static_ok(st, s)))
    }

    /// 战场上此刻起作用的静态能力。
    pub(crate) fn active_statics(&self) -> Vec<(ObjectId, crate::card::StaticDef)> {
        self.active_statics_in(&crate::state::TriggerCtx::default())
    }

    /// 同上，出现条件在这个上下文里判（算起动费用时带着正在起动的那一条，crate::casting::cost_change）。
    pub(crate) fn active_statics_in(&self, ctx: &crate::state::TriggerCtx) -> Vec<(ObjectId, crate::card::StaticDef)> {
        self.active_statics_with(ctx, &[])
    }

    /// 同上，再加上 `extra` 这几个来源（离场事件回头看：crate::lki 的 lookback_static_sources）。
    pub(crate) fn active_statics_with(&self, ctx: &crate::state::TriggerCtx, extra: &[ObjectId]) -> Vec<(ObjectId, crate::card::StaticDef)> {
        let mut sources = self.ability_sources();
        sources.extend(extra.iter().copied().filter(|x| !sources.contains(x)).collect::<Vec<_>>());
        sources
            .into_iter()
            .flat_map(|s| {
                // 卡面的静态能力，加上第 6 层获得的
                let granted = self.chars(s).granted.iter().filter_map(|g| match g {
                    crate::card::activated::Granted::Static(st) => Some(st),
                    _ => None,
                });
                // 获得的不受「失去所有异能」影响（被它清掉的早就不在 granted 里了）
                let printed = self.obj(s).def.statics.iter().filter(move |st| self.static_condition_ok_in(st, s, ctx));
                printed.chain(granted.filter(move |st| self.granted_static_ok_in(st, s, ctx))).map(move |st| (s, st.def.clone()))
            })
            // 堆叠上的咒语自己起作用的（crate::statics）
            .chain(self.stx_stack_statics())
            .collect()
    }

    pub(crate) fn amount(&self, a: &Amount, item: &StackItem) -> i32 {
        self.eval_amount(a, item.source, item.controller, item.x, &item.ctx)
    }

    /// 作用对象：目标位上仍合法的目标（608.2b），或点名的。
    pub(crate) fn who(&self, who: &Who, item: &StackItem) -> Vec<Target> {
        match who {
            Who::Slot(i) => {
                // 超载：目标位改成「每个」
                if let Some(all) = self.overload_who(*i, item) {
                    return all;
                }
                let slot = item.ability.as_ref().and_then(|a| a.slots.get(*i));
                // 目标被本咒语前面的步骤放进了战场（「将目标生物牌移回战场，派出青年英雄角色结附于它」）：后面的步骤说的「它」是战场上的新对象
                let returned = |t: &Target| match *t {
                    Target::Object(o) if self.resolving.is_some() && self.obj(o).zone == Zone::Gone => self.returned_by_this_resolution(o).map(Target::Object),
                    _ => None,
                };
                // 608.2b：目标合不合法在开始结算时判一次。结算途中本咒语先做的事改了它的特征（命令射线先夺得操控权，
                // 「对手操控的生物」就不再成立），后面的步骤照样作用于它；只有换过区（成了新对象，400.7）的才算不在了
                if let Some(lki) = self.resolving.as_ref().filter(|r| r.item.source == item.source && r.item.ctx.serial == item.ctx.serial).and_then(|r| r.lki_targets.as_ref()) {
                    let zones = slot.map(crate::filter::targets::slot_zones);
                    return lki
                        .get(*i)
                        .map(|ts| {
                            ts.iter()
                                .filter_map(|t| {
                                    if let Some(now) = returned(t) {
                                        return Some(now);
                                    }
                                    let keep = match t {
                                        Target::Player(p) => !self.player(*p).lost,
                                        Target::Object(o) => zones.as_ref().map_or(true, |zs| zs.contains(&self.obj(*o).zone) || (zs.contains(&Zone::Stack) && self.stack.iter().any(|s| s.source == *o))),
                                    };
                                    keep.then_some(*t)
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                }
                item.targets
                    .get(*i)
                    .map(|ts| {
                        ts.iter()
                            .filter_map(|t| returned(t).or_else(|| slot.map_or(true, |s| self.target_still_legal_for(s, *t, item)).then_some(*t)))
                            .collect()
                    })
                    .unwrap_or_default()
            }
            Who::Defined(d) => self.defined(d, item),
        }
    }

    /// 同一个异能先把自己移进公开区，后面的步骤找得到移到的新对象（400.7 的例外：宝石洞穴进战场再放运气指示物、
    /// 温驯者之剑进战场再结附、先放逐自己再放回战场、施放自己再给这个咒语敏捷）。异能里没有「移动／施放自己」或新对象进了手牌／牌库的，照旧是原来那个。
    pub(crate) fn self_after_own_move(&self, src: ObjectId, item: &StackItem) -> ObjectId {
        // 带附加项的换区、以转化状态进场也算：追寻永生「然后将追寻永生移回战场且已转化」，灵气这时已在坟场
        fn moves_itself(e: &Effect) -> bool {
            use crate::card::effects::params::FxpEffect as F;
            match e {
                Effect::Move { who: Who::Defined(Defined::Itself), .. } => true,
                Effect::Tail(t) => matches!(t.as_ref(), crate::card::effects::misc::TailEffect::Move(m) if matches!(m.who, Who::Defined(Defined::Itself))),
                Effect::Form(crate::card::faces::FormEffect::EnterTransformed { who: Who::Defined(Defined::Itself), .. }) => true,
                Effect::Fxp(f) => match f.as_ref() {
                    F::AttachToPlayer { inner, .. } | F::AttachNew { inner, .. } | F::BlockingNew { inner, .. } | F::AltDest { inner, .. } | F::WithCounters { inner, .. } | F::Placer { inner, .. } => moves_itself(inner),
                    _ => false,
                },
                Effect::Obj(o) => o.casts_itself(),
                _ => false,
            }
        }
        if !item.ability.as_ref().is_some_and(|a| a.nodes.iter().any(|n| moves_itself(&n.effect))) {
            return src;
        }
        let mut id = src;
        while let Some(n) = self.obj(id).moved_to {
            if matches!(self.obj(n).zone, Zone::Hand | Zone::Library) {
                break;
            }
            id = n;
        }
        id
    }

    pub(crate) fn defined(&self, d: &Defined, item: &StackItem) -> Vec<Target> {
        let obj = |id: Option<ObjectId>| id.map(Target::Object).into_iter().collect::<Vec<_>>();
        let ply = |p: Option<PlayerId>| p.map(Target::Player).into_iter().collect::<Vec<_>>();
        match d {
            Defined::Itself => {
                // 来源若已换区，「自己」还是原来那个对象（400.7）；只有本异能自己把它移进了公开区，后面的步骤才找得到新对象
                obj(Some(self.self_after_own_move(item.source, item)))
            }
            Defined::You => ply(Some(item.controller)),
            Defined::Opponents => self.opponents(item.controller).into_iter().map(Target::Player).collect(),
            Defined::EachPlayer => self.alive().into_iter().map(Target::Player).collect(),
            Defined::ActivePlayer => ply(Some(self.active)),
            Defined::TriggeredCard => obj(item.ctx.card),
            Defined::TriggeredCards => match item.ctx.card {
                Some(c) => obj(Some(c)),
                None => item.ctx.remembered.iter().copied().filter(|t| matches!(t, Target::Object(_))).collect(),
            },
            Defined::TriggeredNewCard => obj(item.ctx.new_card.map(|c| self.returned_by_this_resolution(c).unwrap_or(c))),
            Defined::TriggeredCardController => ply(item.ctx.card.map(|c| self.obj(c).controller)),
            Defined::TriggeredPlayer => ply(item.ctx.player),
            Defined::TriggeredAttacker => obj(item.ctx.attacker),
            Defined::TriggeredBlocker => obj(item.ctx.blocker),
            Defined::TriggeredTarget => item.ctx.target.into_iter().collect(),
            Defined::Enchanted | Defined::Equipped => obj(self.attached_to_or_was(item.source)),
            // 被替代的那张牌已经被替代效果移走了：指移到的那张（「放逐它，你可以使用那张牌」）
            Defined::ReplacedCard => {
                let mut id = item.ctx.replaced;
                while let Some(next) = id.and_then(|i| (self.obj(i).zone == Zone::Gone).then(|| self.obj(i).moved_to).flatten()) {
                    id = Some(next);
                }
                obj(id)
            }
            // 「它的操控者……」看的是最后已知信息：目标在前一步被消灭、移走了也照样找得到（608.2h）。
            // 只认被指定的牌，被指定的牌手不算（Forge 同）：脑电击「目标牌手或鹏洛客……那位牌手或那个鹏洛客的操控者弃两张」
            // 分 TargetedPlayer、TargetedController 两步写，指牌手时第二步要落空，不然弃四张
            Defined::TargetedController(i) | Defined::TargetedOwner(i) => item
                .targets
                .get(*i)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter_map(|t| match t {
                    Target::Object(id) => Some(Target::Player(if matches!(d, Defined::TargetedOwner(_)) { self.obj(id).owner } else { self.obj(id).controller })),
                    Target::Player(_) => None,
                })
                .collect(),
            Defined::Mem(m) => self.mem_defined(m, item),
            Defined::Seat(s) => self.seat_defined(s, item),
            // 成为目标：来源在 new_card；造成伤害：来源就是 card
            Defined::TriggeredSource => obj(if item.ctx.target.is_some() && item.ctx.new_card.is_some() { item.ctx.new_card } else { item.ctx.card }),
            Defined::TriggeredSources => {
                let batch: Vec<Target> = item.ctx.remembered.iter().copied().filter(|t| matches!(t, Target::Object(_))).collect();
                if batch.is_empty() {
                    obj(if item.ctx.target.is_some() && item.ctx.new_card.is_some() { item.ctx.new_card } else { item.ctx.card })
                } else {
                    batch
                }
            }
            // 和 `DefendingPlayer` 同一套：「进攻」触发只填了 ctx.card（进攻者），没有 ctx.attacker（Conformer Shuriken）
            Defined::TriggeredDefendingPlayer => self.seat_defined(&crate::card::seat::SeatDefined::DefendingPlayer, item),
            Defined::TriggeredSpell => {
                if item.ctx.stack_ref != 0 {
                    // 异能不是对象：取它在堆叠上的替身（crate::filter::stack）
                    let serial = item.ctx.stack_ref;
                    let on_stack = self.stack.iter().find(|s| s.ctx.serial == serial).and_then(|s| s.card.or_else(|| self.cnt.stack_objs.iter().find(|&&(x, _)| x == serial).map(|&(_, o)| o)));
                    // 那个咒语已经离开堆叠（被反击了）：按离开前的样子认（608.2h），「复制那个咒语」照样复制
                    obj(on_stack.or_else(|| self.mem.spell_lki.iter().rev().find(|(_, s)| s.ctx.serial == serial).map(|&(c, _)| c)))
                } else {
                    obj(item.ctx.card)
                }
            }
            Defined::ExiledWith => {
                // 和 `Card.ExiledWithSource` 一样认：记录挂在来源换区前的旧对象名下也算
                let host = self.effect_host(item.source);
                self.players.iter().flat_map(|p| p.exile.iter().copied()).filter(|&c| self.track.exiled_with.get(&c).is_some_and(|&v| self.exiled_with_linked(c, v, host))).map(Target::Object).collect()
            }
            Defined::Union(list) => {
                let mut out: Vec<Target> = Vec::new();
                for d in list {
                    for t in self.defined(d, item) {
                        if !out.contains(&t) {
                            out.push(t);
                        }
                    }
                }
                out
            }
            Defined::Filtered(inner, v) => self
                .defined(inner, item)
                .into_iter()
                .filter(|t| match *t {
                    Target::Object(o) => self.card_matches(v, o, item.source, item.controller),
                    Target::Player(_) => false,
                })
                .collect(),
            Defined::X(xd) => self.xdefined(xd, item),
            // `Valid Player.Leader`：筛的是牌手（身份局魔像、先知），不去区里找牌
            Defined::ValidIn { valid, .. } if valid.is_players_only() => {
                self.alive().into_iter().filter(|&p| self.player_matches_from(valid, p, item.controller, Some(item.source))).map(Target::Player).collect()
            }
            Defined::ValidIn { zones, valid } => self
                .cards_in_zones(zones)
                .into_iter()
                .filter(|&o| self.card_matches(valid, o, item.source, item.controller))
                .map(Target::Object)
                .collect(),
            Defined::CtrlOf(inner) | Defined::OwnerOf(inner) => {
                let mut out: Vec<Target> = Vec::new();
                for t in self.defined(inner, item) {
                    let p = match t {
                        Target::Object(o) if matches!(d, Defined::OwnerOf(_)) => self.obj(o).owner,
                        Target::Object(o) => self.obj(o).controller,
                        Target::Player(p) => p,
                    };
                    if !out.contains(&Target::Player(p)) {
                        out.push(Target::Player(p));
                    }
                }
                out
            }
        }
    }

    pub(crate) fn who_objects(&self, who: &Who, item: &StackItem) -> Vec<ObjectId> {
        self.who(who, item)
            .into_iter()
            .filter_map(|t| match t {
                Target::Object(id) => Some(id),
                Target::Player(_) => None,
            })
            .collect()
    }

    /// 换区效果要挪的对象：离场触发记的旧编号顺着那次换区找到牌现在的样子（400.7 例外，见 lki::found_after_leaving）。
    /// 所有「把已知对象挪去别处」的效果都从这里取，别直接用 who_objects。
    pub(crate) fn who_to_move(&self, who: &Who, item: &StackItem, origin: Option<&[Zone]>) -> Vec<ObjectId> {
        self.who_objects(who, item).into_iter().map(|o| self.found_after_leaving(o, item, origin)).collect()
    }

    pub(crate) fn who_players(&self, who: &Who, item: &StackItem) -> Vec<PlayerId> {
        self.who(who, item)
            .into_iter()
            .filter_map(|t| match t {
                Target::Player(p) => Some(p),
                Target::Object(_) => None,
            })
            .collect()
    }

    pub(crate) fn matching_permanents(&self, v: &crate::card::ValidExpr, item: &StackItem) -> Vec<ObjectId> {
        self.battlefield.iter().copied().filter(|&id| self.card_matches(v, id, item.source, item.controller)).collect()
    }

    /// 执行一个节点。要人选时返回问题；带着答案再调一次就接着做。
    #[allow(clippy::too_many_arguments)]
    fn effect_dig_for(&mut self, p: PlayerId, src: ObjectId, dig: &Amount, change: &Option<Amount>, valid: &Option<crate::card::ValidExpr>, to: Zone, rest_to: Zone, optional: bool, rest_random: bool, item: &StackItem, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        // 第二段：挑完了，剩下的等牌手排好顺序放底（order::library）
        if !self.dig_rest.is_empty() {
            let rest = std::mem::take(&mut self.dig_rest);
            return match self.put_on_bottom_in_order(p, src, rest.clone(), answer)? {
                crate::order::LibraryOrder::Done => Ok(NodeResult::Done),
                crate::order::LibraryOrder::Ask(d) => {
                    self.dig_rest = rest;
                    Ok(NodeResult::Need(d))
                }
            };
        }
        let n = self.amount(dig, item).max(0) as usize;
        let looked: Vec<ObjectId> = self.player(p).library.iter().rev().take(n).copied().collect();
        let fits: Vec<ObjectId> = looked.iter().copied().filter(|&c| valid.as_ref().map_or(true, |v| self.card_matches(v, c, src, p))).collect();
        self.dig_looked.clear();
        // 看了几张是公开的（是哪几张只有他知道）
        if answer.is_none() && !looked.is_empty() {
            self.emit(Event::LookedAtLibrary { viewer: p, player: p, cards: looked.clone() });
        }
        let chosen: Vec<ObjectId> = match change {
            None => fits,
            Some(k) => {
                let k = (self.amount(k, item).max(0) as usize).min(fits.len());
                let min = if optional { 0 } else { k };
                match answer {
                    Some(Action::PickCards { cards }) => {
                        check_pick(&cards, &fits, min, k)?;
                        cards
                    }
                    Some(a) => return Err(EngineError::Illegal(format!("要选牌，不能 {a:?}"))),
                    // 有条件、可一张都不符合：照样问一次（候选是空的），让他看到这几张
                    None if min == k && k == fits.len() && !(k == 0 && valid.is_some() && !looked.is_empty()) => fits,
                    None => {
                        self.dig_looked = looked;
                        return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(src), purpose: Purpose::Dig, options: fits, min, max: k }));
                    }
                }
            }
        };
        let controller = if to == Zone::Battlefield { Some(p) } else { None };
        self.dig_chosen.clear();
        for &c in &chosen {
            if let Some(new) = self.move_object(c, to, MoveOpts { controller, ..MoveOpts::default() }) {
                self.dig_chosen.push(new);
            }
        }
        let mut rest: Vec<ObjectId> = looked.into_iter().filter(|c| !chosen.contains(c)).collect();
        if rest_random {
            self.rng.shuffle(&mut rest);
        } else if rest_to == Zone::Library && rest.len() > 1 {
            // 放底的顺序由牌手排
            match self.put_on_bottom_in_order(p, src, rest.clone(), None)? {
                crate::order::LibraryOrder::Done => {}
                crate::order::LibraryOrder::Ask(d) => {
                    self.dig_rest = rest;
                    return Ok(NodeResult::Need(d));
                }
            }
            return Ok(NodeResult::Done);
        }
        for c in rest {
            self.move_object(c, rest_to, MoveOpts { bottom: true, ..MoveOpts::default() });
        }
        Ok(NodeResult::Done)
    }

    /// 执行一个效果节点。节点里放进战场的对象记在一帧里：它们是同时进场的（见 `entry_frames`）。
    pub(crate) fn exec_node(&mut self, node: &Node, item: &StackItem, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        self.tail.entry_frames.push(Vec::new());
        self.tail.entry_events.push(Vec::new());
        self.tail.entry_rechecks.push(Vec::new());
        self.tail.entry_passed.push(Vec::new());
        let r = self.exec_node_inner(node, item, answer);
        let batch = self.tail.entry_frames.pop().map_or(0, |f| f.len());
        self.tail.entry_events.pop();
        let rechecks = self.tail.entry_rechecks.pop().unwrap_or_default();
        let passed = self.tail.entry_passed.pop().unwrap_or_default();
        if batch >= 2 {
            self.drop_entry_triggers_now_false(passed);
            self.recheck_entry_triggers(rechecks);
        }
        r
    }

    fn exec_node_inner(&mut self, node: &Node, item: &StackItem, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        let src = item.source;
        match &node.effect {
            Effect::DealDamage { amount, to, source } => {
                let n = self.amount(amount, item);
                let dmg_src = source
                    .as_ref()
                    .and_then(|d| self.defined(d, item).into_iter().find_map(|t| if let Target::Object(o) = t { Some(o) } else { None }))
                    .unwrap_or(src);
                let combat = self.fxp.as_combat;
                for t in self.who(to, item) {
                    self.deal_damage(dmg_src, t, n, combat);
                }
            }
            Effect::DamageAll { amount, cards, players } => {
                let n = self.amount(amount, item);
                let mut hits: Vec<Target> = Vec::new();
                if let Some(v) = cards {
                    hits.extend(self.matching_permanents(v, item).into_iter().map(Target::Object));
                }
                if let Some(v) = players {
                    hits.extend(self.alive().into_iter().filter(|&p| self.player_matches_from(v, p, item.controller, Some(item.source))).map(Target::Player));
                }
                for t in hits {
                    self.deal_damage(src, t, n, false);
                }
            }
            Effect::Pump { power, toughness, keywords, who, permanent } => {
                // 用时才定的关键字（所选类别的地行……）按来源此刻落定，crate::keywords::dynamic
                let dyn_kw;
                let keywords = if keywords.iter().any(|k| matches!(k, Keyword::Dyn(_))) {
                    dyn_kw = self.pump_keywords_now(keywords, item.source, item.controller);
                    &dyn_kw
                } else {
                    keywords
                };
                let affected: Vec<ObjectId> = self.who_objects(who, item).into_iter().filter(|&id| self.is_on_battlefield(id)).collect();
                if Game::is_own_amount(power) || Game::is_own_amount(toughness) {
                    for id in affected {
                        let (p, t) = (self.own_amount(power, id, item), self.own_amount(toughness, id, item));
                        self.add_pump(vec![id], p, t, keywords, !permanent);
                    }
                } else {
                    self.add_pump(affected, self.amount(power, item), self.amount(toughness, item), keywords, !permanent);
                }
            }
            Effect::PumpAll { power, toughness, keywords, valid } => {
                let affected = self.matching_permanents(valid, item);
                self.add_pump(affected, self.amount(power, item), self.amount(toughness, item), keywords, true);
            }
            Effect::Draw { amount, who } => {
                let n = self.amount(amount, item);
                for p in self.who_players(who, item) {
                    self.draw_cards(p, n);
                }
            }
            Effect::GainLife { amount, who } => {
                let n = self.amount(amount, item);
                for p in self.who_players(who, item) {
                    self.gain_life(p, n);
                }
            }
            Effect::LoseLife { amount, who } => {
                let n = self.amount(amount, item);
                let mut lost = 0;
                for p in self.who_players(who, item) {
                    let before = self.player(p).life;
                    self.lose_life(p, n);
                    lost += (before - self.player(p).life).max(0);
                }
                // 「这样失去的生命」（`AFLifeLost`，card::count）
                self.memory_mut(item.source).stored.insert(crate::card::count::AF_LIFE_LOST.to_string(), lost);
            }
            Effect::Destroy { who } => {
                for id in self.who_objects(who, item) {
                    self.destroy(id);
                }
            }
            Effect::DestroyAll { valid } => {
                for id in self.matching_permanents(valid, item) {
                    self.destroy(id);
                }
            }
            Effect::Move { who, origin, to, tapped, bottom, shuffle } => {
                let mut shuffled = Vec::new();
                for id in self.who_to_move(who, item, origin.as_deref()) {
                    if let Some(orig) = origin.as_deref() {
                        if !orig.contains(&self.obj(id).zone) {
                            continue;
                        }
                    }
                    let owner = self.obj(id).owner;
                    let controller = if *to == Zone::Battlefield { Some(self.fx.enter_controller.unwrap_or(owner)) } else { None };
                    if let Some(new) = self.move_object(id, *to, MoveOpts { tapped: *tapped, bottom: *bottom, controller, ..MoveOpts::default() }) {
                        self.remembered_moved_by(src, id, new);
                    }
                    if *to == Zone::Library && *shuffle && !shuffled.contains(&owner) {
                        shuffled.push(owner);
                    }
                }
                for p in shuffled {
                    self.shuffle_library(p);
                    self.emit(Event::Shuffled { player: p });
                }
            }
            Effect::MoveAll { valid, from, to } => {
                let mut ids = Vec::new();
                for z in from {
                    match z {
                        Zone::Battlefield => ids.extend(self.matching_permanents(valid, item)),
                        // 「放逐所有其他咒语」（Summary Dismissal）
                        Zone::Stack => ids.extend(self.cards_in_zones(&[Zone::Stack]).into_iter().filter(|&id| self.card_matches(valid, id, src, item.controller))),
                        z => {
                            for p in &self.players {
                                let list = match z {
                                    Zone::Graveyard => &p.graveyard,
                                    Zone::Hand => &p.hand,
                                    Zone::Library => &p.library,
                                    Zone::Exile => &p.exile,
                                    Zone::Sideboard => &p.sideboard,
                                    _ => continue,
                                };
                                ids.extend(list.iter().copied().filter(|&id| self.card_matches(valid, id, src, item.controller)));
                            }
                        }
                    }
                }
                for id in ids {
                    self.move_object(id, *to, MoveOpts::default());
                }
            }
            Effect::Search { from, valid, count, to, tapped, reveal } => {
                let chooser = item.controller;
                // 搜寻途中可以施放的牌（crate::keywords::cast_while_searching）：先给施放的机会，这次搜寻随后重来
                if *from == Zone::Library && answer.is_none() && self.progress == 0 && self.offer_cast_while_searching(chooser, node.effect.clone(), item) {
                    return Ok(NodeResult::Done);
                }
                let options: Vec<ObjectId> = match from {
                    // 「不能搜寻牌库」（crate::casting::variable_costs）
                    // 「不能搜寻」「只搜寻牌库顶四张」（crate::casting::variable_costs）
                    Zone::Library => self.searchable_library(chooser, chooser),
                    Zone::Hand => self.player(chooser).hand.clone(),
                    Zone::Graveyard => self.player(chooser).graveyard.clone(),
                    Zone::Exile => self.player(chooser).exile.clone(),
                    Zone::Sideboard => self.player(chooser).sideboard.clone(),
                    _ => self.permanents_of(chooser),
                }
                .into_iter()
                .filter(|&id| self.card_matches(valid, id, src, chooser))
                .collect();
                let n = self.amount(count, item).max(0) as usize;
                let max = n.min(options.len());
                // 从隐藏区找可以找不到（701.19b）；从战场选是强制的
                let min = if matches!(from, Zone::Library | Zone::Sideboard) { 0 } else { max };
                if *from == Zone::Library && answer.is_none() {
                    self.emit(Event::LibrarySearched { player: chooser, owner: chooser });
                }
                self.dig_looked.clear();
                let chosen = match answer {
                    Some(Action::PickCards { cards }) => {
                        check_pick(&cards, &options, min, max)?;
                        cards
                    }
                    Some(a) => return Err(EngineError::Illegal(format!("要选牌，不能 {a:?}"))),
                    None if min == max && max == options.len() => options.clone(),
                    None => {
                        // 搜自己的牌库：整副都翻看得到，不只是能拿的那几张
                        if *from == Zone::Library {
                            self.dig_looked = self.searchable_library(chooser, chooser);
                        }
                        return Ok(NodeResult::Need(Decision::PickCards { player: chooser, source: Some(src), purpose: Purpose::Search, options, min, max }));
                    }
                };
                if *from == Zone::Library && chosen.is_empty() && n > 0 {
                    self.emit(Event::SearchFoundNothing { player: chooser, source: src, empty: options.is_empty() });
                }
                if *reveal && !chosen.is_empty() {
                    self.emit(Event::Revealed { player: chooser, cards: chosen.clone() });
                }
                let controller = if *to == Zone::Battlefield { Some(chooser) } else { None };
                // 搜寻牌库找到的牌（换区替代「搜寻时找到的」看它，crate::triggers::params）
                let outer = std::mem::replace(&mut self.trx.found_searching, *from == Zone::Library);
                for id in chosen {
                    self.move_object(id, *to, MoveOpts { tapped: *tapped, controller, ..MoveOpts::default() });
                }
                self.trx.found_searching = outer;
                if *from == Zone::Library {
                    self.shuffle_library(chooser);
                    self.emit(Event::Shuffled { player: chooser });
                }
            }
            Effect::Token { script, amount, tapped } => {
                let n = self.amount(amount, item);
                let def = self.token_def(src, script);
                if let Some(def) = def {
                    // 「产生两倍数量」一类替代（614）
                    let n = self.replace_amount(crate::keywords::ReplQuery::Token { player: item.controller, def: &def }, n);
                    let batch = self.begin_token_batch();
                    for _ in 0..n {
                        if self.create_token(item.controller, def.clone(), *tapped).is_none() { break }
                    }
                    self.end_token_batch(batch);
                }
            }
            Effect::PutCounter { kind, amount, who } => {
                let n = self.amount(amount, item);
                for id in self.who_objects(who, item) {
                    // 堆叠上的咒语也能放（闪电风暴在堆叠上给自己加充电指示物）；命令区的先锋化身也能放（死冥权能化身的死指示物）；
                    // 放逐区里的牌也能放（延宕：反击后放逐并放三个时间指示物，122.1 指示物可以在任何区的对象上）
                    if self.is_on_battlefield(id) || matches!(self.obj(id).zone, Zone::Stack | Zone::Command | Zone::Exile) {
                        self.add_counters(id, kind.clone(), n);
                    }
                }
                // 牌手身上的指示物（能量、毒性……）
                for p in self.who_players(who, item) {
                    self.add_player_counter(p, kind.clone(), n);
                }
            }
            Effect::PutCounterAll { kind, amount, valid } => {
                let n = self.amount(amount, item);
                for id in self.matching_permanents(valid, item) {
                    self.add_counters(id, kind.clone(), n);
                }
            }
            Effect::Tap { who } => {
                for id in self.who_objects(who, item) {
                    self.tap(id);
                }
            }
            Effect::Untap { who } => {
                for id in self.who_objects(who, item) {
                    self.untap(id);
                }
            }
            Effect::TapAll { valid } => {
                for id in self.matching_permanents(valid, item) {
                    self.tap(id);
                }
            }
            Effect::UntapAll { valid } => {
                for id in self.matching_permanents(valid, item) {
                    self.untap(id);
                }
            }
            Effect::Discard { amount, who, mode } => {
                let n = self.amount(amount, item).max(0) as usize;
                let players = self.who_players(who, item);
                let mut answer = answer;
                // 几位牌手各自选弃哪几张：同时问（crate::simul），收齐后一起弃；一位或没得选的走下面老路
                if matches!(mode, DiscardMode::Choose) && self.progress == 0 {
                    let questions: Vec<Decision> = players
                        .iter()
                        .filter(|&&p| self.player(p).hand.len() > n)
                        .map(|&p| Decision::PickCards { player: p, source: Some(src), purpose: Purpose::Discard, options: self.player(p).hand.clone(), min: n, max: n })
                        .collect();
                    if questions.len() >= 2 || !self.simul_answers.is_empty() {
                        let map = match self.gather_answers(questions, answer.take())? {
                            crate::simul::Gathered::Ready(map) => map,
                            crate::simul::Gathered::Wait(r) => return Ok(r),
                        };
                        for &p in &players {
                            let hand = self.player(p).hand.clone();
                            let cards = match map.get(&p) {
                                Some(Action::PickCards { cards }) => {
                                    check_pick(cards, &hand, n, n)?;
                                    cards.clone()
                                }
                                _ => hand,
                            };
                            if self.mem.capture.is_some() {
                                self.mem.discarders.push(p);
                            }
                            for c in cards {
                                self.discard_card(p, c);
                            }
                        }
                        return Ok(NodeResult::Done);
                    }
                }
                // 多位牌手要选时一位一位问，progress 记着问到第几位
                while self.progress < players.len() {
                    let p = players[self.progress];
                    let hand = self.player(p).hand.clone();
                    let cards: Vec<ObjectId> = match mode {
                        DiscardMode::WholeHand => hand,
                        DiscardMode::Random => {
                            let mut h = hand;
                            self.rng.shuffle(&mut h);
                            h.into_iter().take(n).collect()
                        }
                        DiscardMode::Choose if hand.len() <= n => hand,
                        DiscardMode::Choose => match answer.take() {
                            Some(Action::PickCards { cards }) => {
                                check_pick(&cards, &hand, n, n)?;
                                cards
                            }
                            Some(a) => return Err(EngineError::Illegal(format!("要选弃哪几张，不能 {a:?}"))),
                            None => return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(src), purpose: Purpose::Discard, options: hand, min: n, max: n })),
                        },
                    };
                    if self.mem.capture.is_some() {
                        self.mem.discarders.push(p);
                    }
                    let random = matches!(mode, DiscardMode::Random);
                    self.trx.random += random as u32;
                    for c in cards {
                        self.discard_card(p, c);
                    }
                    self.trx.random -= random as u32;
                    self.progress += 1;
                }
            }
            Effect::Mill { amount, who } => {
                let n = self.amount(amount, item).max(0) as usize;
                for p in self.who_players(who, item) {
                    let n = self.trx_mill_amount(p, n as i32) as usize;
                    let top: Vec<ObjectId> = self.player(p).library.iter().rev().take(n).copied().collect();
                    for c in top {
                        let moved = self.move_object(c, Zone::Graveyard, MoveOpts::default());
                        self.flt_note_milled(moved, false);
                    }
                }
            }
            Effect::Scry { amount, who } | Effect::Surveil { amount, who } => {
                let surveil = matches!(node.effect, Effect::Surveil { .. });
                let n = self.amount(amount, item).max(0) as usize;
                let Some(&p) = self.who_players(who, item).first() else { return Ok(NodeResult::Done) };
                // 「占卜时多看一张」（crate::replacement::events）；「刺探时多看两张」（crate::statics）
                let n = if surveil { if n > 0 { n + self.stx_surveil_extra(p) as usize } else { n } } else { self.trx_scry_amount(p, n as i32) as usize };
                // 「如果你将占卜，改为……」（crate::triggers::params）
                if !surveil && n > 0 && answer.is_none() && self.progress == 0 && self.trx_replace_scry(p, n as i32) {
                    return Ok(NodeResult::Done);
                }
                let cards: Vec<ObjectId> = self.player(p).library.iter().rev().take(n).copied().collect();
                if cards.is_empty() {
                    return Ok(NodeResult::Done);
                }
                let (top, bottom) = match answer {
                    // 形状已由 check_answer 查过
                    Some(Action::Arrange { mut piles }) if piles.len() == 2 => {
                        let bottom = piles.pop().unwrap();
                        (piles.pop().unwrap(), bottom)
                    }
                    Some(a) => return Err(EngineError::Illegal(format!("要回答占卜，不能 {a:?}"))),
                    None => {
                        let (purpose, second) = if surveil { (Purpose::Surveil, Pile::Graveyard) } else { (Purpose::Scry, Pile::LibraryBottom) };
                        return Ok(NodeResult::Need(Decision::Arrange { player: p, source: Some(src), purpose, cards, piles: vec![Pile::LibraryTop, second] }));
                    }
                };
                self.cnt_note_scry(top.len() + bottom.len(), bottom.len());
                let bottom_n = bottom.len();
                if surveil {
                    for c in bottom {
                        let moved = self.move_object(c, Zone::Graveyard, MoveOpts::default());
                        self.flt_note_milled(moved, true);
                    }
                } else {
                    let lib = &mut self.player_mut(p).library;
                    lib.retain(|c| !bottom.contains(c));
                    // 每堆第一张在上面：最后一张压到最底
                    for c in bottom.iter().rev() {
                        lib.insert(0, *c);
                    }
                }
                let lib = &mut self.player_mut(p).library;
                lib.retain(|c| !top.contains(c));
                lib.extend(top.iter().rev());
                self.emit(Event::Scried { player: p, surveil, looked: (top.len() + bottom_n) as u32, away: bottom_n as u32 });
            }
            Effect::Sacrifice { valid, amount, who } => {
                let n = self.amount(amount, item).max(0) as usize;
                let players = self.who_players(who, item);
                let mut answer = answer;
                // 几位牌手各自选牺牲哪几个：同时问（crate::simul），收齐后一起牺牲
                if self.progress == 0 {
                    let options_of = |g: &Game, p: PlayerId| -> Vec<ObjectId> { g.permanents_of(p).into_iter().filter(|&id| g.card_matches(valid, id, src, item.controller)).collect() };
                    let questions: Vec<Decision> = players
                        .iter()
                        .filter(|&&p| options_of(self, p).len() > n)
                        .map(|&p| Decision::PickCards { player: p, source: Some(src), purpose: Purpose::Sacrifice, options: options_of(self, p), min: n, max: n })
                        .collect();
                    if questions.len() >= 2 || !self.simul_answers.is_empty() {
                        let map = match self.gather_answers(questions, answer.take())? {
                            crate::simul::Gathered::Ready(map) => map,
                            crate::simul::Gathered::Wait(r) => return Ok(r),
                        };
                        let mut chosen: Vec<ObjectId> = Vec::new();
                        for &p in &players {
                            let options = options_of(self, p);
                            match map.get(&p) {
                                Some(Action::PickCards { cards }) => {
                                    check_pick(cards, &options, n, n)?;
                                    chosen.extend(cards.iter().copied());
                                }
                                _ => chosen.extend(options),
                            }
                        }
                        for id in chosen {
                            self.sacrifice(id);
                        }
                        return Ok(NodeResult::Done);
                    }
                }
                while self.progress < players.len() {
                    let p = players[self.progress];
                    let options: Vec<ObjectId> = self.permanents_of(p).into_iter().filter(|&id| self.card_matches(valid, id, src, item.controller)).collect();
                    let chosen = if options.len() <= n {
                        options
                    } else {
                        match answer.take() {
                            Some(Action::PickCards { cards }) => {
                                check_pick(&cards, &options, n, n)?;
                                cards
                            }
                            Some(a) => return Err(EngineError::Illegal(format!("要选牺牲哪几个，不能 {a:?}"))),
                            None => return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(src), purpose: Purpose::Sacrifice, options, min: n, max: n })),
                        }
                    };
                    for id in chosen {
                        self.sacrifice(id);
                    }
                    self.progress += 1;
                }
            }
            Effect::Counter { who } => {
                for id in self.who_objects(who, item) {
                    if self.is_stack_ability(id) {
                        self.counter_stack_ability(id);
                        continue;
                    }
                    if let Some(pos) = self.stack.iter().position(|s| s.card == Some(id) && self.can_be_countered(id)) {
                        // 「反击改为……」（crate::replacement::events）
                        if self.trx_replace_counter(id) {
                            continue;
                        }
                        self.note_spell_lki(id);
                        self.stack.remove(pos);
                        self.emit(Event::Countered { card: id });
                        self.spell_leaves_stack(id);
                    } else if self.spell_uncounterable(id) {
                        self.emit(Event::CounterFailed { card: id });
                    }
                }
            }
            Effect::AddMana { produce, amount, to } => {
                let n = self.amount(amount, item).max(0) as u32;
                let chosen;
                let produce = if matches!(produce, ManaProduce::Chosen | ManaProduce::Noted) {
                    chosen = self.finalize_produce(src, produce);
                    &chosen
                } else {
                    produce
                };
                let recipients: Vec<PlayerId> = match to {
                    None => vec![item.controller],
                    Some(w) => self
                        .who(w, item)
                        .into_iter()
                        .map(|t| match t {
                            Target::Player(p) => p,
                            Target::Object(o) => self.obj(o).controller,
                        })
                        .collect(),
                };
                let Some(&chooser) = recipients.first() else { return Ok(NodeResult::Done) };
                let color = match produce {
                    ManaProduce::Chosen | ManaProduce::ChosenAny | ManaProduce::Circled | ManaProduce::NotedColors | ManaProduce::Noted => return Ok(NodeResult::Done),
                    ManaProduce::Color(c) => Some(*c),
                    ManaProduce::Special(s) if **s == crate::casting::mana_produce::SpecialMana::EnchantedCost => return self.add_mana_enchanted_cost(&recipients, src, answer),
                    ManaProduce::Colorless | ManaProduce::Reflected(_) | ManaProduce::Special(_) => None,
                    ManaProduce::AnyDifferent(each) => return self.add_mana_different(*each, n, &recipients, src, answer),
                    // 颜色任意组合：几点分给几种颜色（crate::casting::mana_produce）
                    ManaProduce::AnyCombo if n > 1 => return self.add_mana_combo(n, &Color::ALL, &recipients, src, answer),
                    ManaProduce::ComboOf(list) if n > 1 => return self.add_mana_combo(n, list, &recipients, src, answer),
                    ManaProduce::AnyColor | ManaProduce::AnyCombo | ManaProduce::OneOf(_) | ManaProduce::ComboOf(_) | ManaProduce::OneOfOrColorless(_) | ManaProduce::Identity => {
                        let options: Vec<Color> = match produce {
                            ManaProduce::OneOf(list) | ManaProduce::ComboOf(list) | ManaProduce::OneOfOrColorless(list) => list.clone(),
                            ManaProduce::Identity => self.color_identity(item.controller),
                            _ => Color::ALL.to_vec(),
                        };
                        match answer {
                            Some(Action::PickOptions { picks }) if picks.len() == 1 && picks[0] < options.len() => Some(options[picks[0]]),
                            Some(a) => return Err(EngineError::Illegal(format!("要选颜色，不能 {a:?}"))),
                            None if options.len() == 1 => Some(options[0]),
                            None => {
                                let opts = options.into_iter().map(Opt::Color).collect();
                                return Ok(NodeResult::Need(Decision::PickOptions { player: chooser, source: Some(src), purpose: Purpose::ManaColor, options: opts, min: 1, max: 1 }));
                            }
                        }
                    }
                };
                let i = color.map_or(ManaPool::COLORLESS, |c| c.index());
                for p in recipients {
                    self.add_mana(p, i, n, Some(src), crate::mana::ManaVia::Effect);
                    self.emit(Event::ManaAdded { player: p, colors: 1 << i });
                }
            }
            Effect::Attach { who } => {
                // 同一个异能先把自己放进战场再结附（温驯者之剑）：异能能找到它移到公开区的新对象（400.7c）
                let returned_itself = || {
                    item.ability.as_ref().is_some_and(|a| a.nodes.iter().any(|n| matches!(&n.effect, Effect::Move { who: Who::Defined(Defined::Itself), to: Zone::Battlefield, .. })))
                };
                let src = match self.obj(src).moved_to {
                    Some(n) if !self.is_on_battlefield(src) && self.is_on_battlefield(n) && self.obj(n).moved_to.is_none() && returned_itself() => n,
                    _ => src,
                };
                if let Some(t) = self.who_objects(who, item).into_iter().find(|&t| self.is_on_battlefield(t)) {
                    if self.is_on_battlefield(src) && src != t {
                        self.obj_mut(src).attached_to = Some(t);
                        let ts = self.next_timestamp();
                        self.obj_mut(src).timestamp = ts;
                        self.emit(Event::Attached { card: src, to: t });
                    }
                } else if let Some(p) = self.who(who, item).into_iter().find_map(|t| match t {
                    Target::Player(p) => Some(p),
                    Target::Object(_) => None,
                }) {
                    // 改结附到牌手（癫狂巫咒「然后将它结附在随机选出的另一位对手上」）：灵气要能结附这位牌手
                    let o = self.obj(src);
                    let can = self.is_on_battlefield(src) && !self.player(p).lost && o.def.enchant().is_some_and(|e| self.player_matches_from(e, p, o.controller, Some(src)));
                    if can && self.seat.curses.get(&src) != Some(&p) {
                        self.obj_mut(src).attached_to = None;
                        self.attach_to_player(src, p);
                        let ts = self.next_timestamp();
                        self.obj_mut(src).timestamp = ts;
                    }
                }
            }
            Effect::Dig { who, dig, change, valid, to, rest_to, optional, rest_random } => {
                // 「每位牌手」：轮流做，前一位要回答的问完了才轮到下一位
                let mut queue = match self.dig_players.take() {
                    Some((s, q)) if s == src && !q.is_empty() => q,
                    _ => self.who_players(who, item),
                };
                let mut answer = answer;
                while let Some(&p) = queue.first() {
                    match self.effect_dig_for(p, src, dig, change, valid, *to, *rest_to, *optional, *rest_random, item, answer.take()) {
                        Ok(NodeResult::Done) => {
                            queue.remove(0);
                        }
                        other => {
                            self.dig_players = Some((src, queue));
                            return other;
                        }
                    }
                }
            }
            Effect::Animate { who, mods, permanent } => {
                let affected: Vec<ObjectId> = self.who_objects(who, item).into_iter().filter(|&id| self.is_on_battlefield(id)).collect();
                if !affected.is_empty() {
                    let mods: Vec<Mod> = mods
                        .iter()
                        .filter_map(|m| {
                            Some(match m {
                                AnimateMod::Power(a) => Mod::SetPower(Amount::Fixed(self.amount(a, item))),
                                AnimateMod::Toughness(a) => Mod::SetToughness(Amount::Fixed(self.amount(a, item))),
                                AnimateMod::Type(t) => Mod::AddType(*t),
                                AnimateMod::Subtype(s) => Mod::AddSubtype(s.clone()),
                                AnimateMod::Keyword(k) => Mod::AddKeyword(k.clone()),
                                AnimateMod::SetColors(c) => Mod::SetColor(c.clone()),
                                AnimateMod::ChosenColors => Mod::SetColor(self.memory(item.source).map(|m| m.chosen_colors.clone()).unwrap_or_default()),
                                AnimateMod::ChosenType(i) => self.chosen_type_mod(*i, item.source)?,
                                AnimateMod::RemoveCreatureTypes => Mod::RemoveCreatureTypes,
                            })
                        })
                        .collect();
                    let timestamp = self.next_timestamp();
                    self.effects.push(ContinuousEffect { source: self.resolving_source(), timestamp, affected, mods, until_end_of_turn: !permanent });
                }
            }
            Effect::Regenerate { who } => {
                for id in self.who_objects(who, item) {
                    if self.is_on_battlefield(id) {
                        self.obj_mut(id).regen_shields += 1;
                    }
                }
            }
            Effect::Form(f) => return self.exec_form(f, item, answer),
            Effect::Noop => {}
            Effect::Keyword(k) => {
                if let Some(d) = self.exec_kw_effect(k, item, answer)? {
                    return Ok(NodeResult::Need(d));
                }
            }
            Effect::Obj(e) => return self.exec_obj(e, item, answer),
            Effect::Flow(f) => return self.exec_flow(f, item, answer),
            Effect::Tail(t) => return self.exec_tail(t, item, answer),
            Effect::Seat(e) => return self.exec_seat(e, item, answer),
            Effect::Stx(e) => return self.exec_stx(e, item, answer),
            Effect::Trx(e) => return self.exec_trx(e, item, answer),
            Effect::Fxp(e) => return self.exec_fxp(e, item, answer),
        }
        Ok(NodeResult::Done)
    }

    fn add_pump(&mut self, affected: Vec<ObjectId>, power: i32, toughness: i32, keywords: &[crate::card::Keyword], until_end_of_turn: bool) {
        if affected.is_empty() {
            return;
        }
        let mut mods = Vec::new();
        if power != 0 {
            mods.push(Mod::AddPower(Amount::Fixed(power)));
        }
        if toughness != 0 {
            mods.push(Mod::AddToughness(Amount::Fixed(toughness)));
        }
        mods.extend(keywords.iter().cloned().map(Mod::AddKeyword));
        if mods.is_empty() {
            return;
        }
        let timestamp = self.next_timestamp();
        self.effects.push(ContinuousEffect { source: self.resolving_source(), timestamp, affected, mods, until_end_of_turn });
    }
}

/// 选的牌：不重复、都在候选里、数量在范围内。
fn check_pick(cards: &[ObjectId], options: &[ObjectId], min: usize, max: usize) -> Result<(), EngineError> {
    let mut uniq = cards.to_vec();
    uniq.sort();
    uniq.dedup();
    if uniq.len() != cards.len() || cards.len() < min || cards.len() > max || !cards.iter().all(|c| options.contains(c)) {
        return Err(EngineError::Illegal(format!("要从候选里选 {min}..={max} 张不同的牌")));
    }
    Ok(())
}

#[allow(dead_code)]
fn _assert_send(_: Arc<Game>) {}
