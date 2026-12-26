//! 效果长尾的执行（定义在 card/effects/misc.rs）：换区的附加项、分配、几种少见的效果，以及它们要记的局面状态。

pub(crate) mod delegated;
pub(crate) mod misc;
pub(crate) mod rare;
pub(crate) mod variants;
pub(crate) mod zone;



pub(crate) use crate::triggers::combat_state::ModeStep;

use std::collections::BTreeMap;

use crate::card::effects::misc::TailEffect;
use crate::decision::{Action, EngineError};
use crate::ids::{ObjectId, PlayerId};
use crate::resolve::NodeResult;
use crate::state::{Game, StackItem};

/// 这一块的局面状态。
#[derive(Clone, Debug, Default)]
pub struct TailState {
    /// 「直到来源离开战场」放逐的牌：(来源, 放逐区里的那张)。来源一离场就还回来（610.3）
    pub(crate) linked: Vec<(ObjectId, ObjectId)>,
    /// 上面那些里不是从战场放逐的：还回原来的区（610.3，手里的回手）
    pub(crate) linked_from: BTreeMap<ObjectId, crate::state::Zone>,
    /// 上面那些还回来时在这位牌手操控下进战场就触发的异能
    pub(crate) linked_return: BTreeMap<ObjectId, (std::sync::Arc<crate::card::Ability>, PlayerId)>,
    /// 面朝下放逐的牌，以及可以看它的牌手
    pub(crate) face_down: BTreeMap<ObjectId, Vec<PlayerId>>,
    /// 「这回合如果它将死去，改为放逐」：(对象, 回合)
    pub(crate) exile_if_dies: Vec<(ObjectId, u32)>,
    /// 上面那些里放逐了要算「被谁放逐」的：(对象, 来源)
    pub(crate) exile_if_dies_with: Vec<(ObjectId, ObjectId)>,
    /// 下一个结束步骤开始时要处理的（AtEOT$）
    pub(crate) at_eot: Vec<crate::effects::extra::variants::EotEntry>,
    /// 已经蜕变成巨的（701.37b）
    pub(crate) monstrous: Vec<ObjectId>,
    /// 被怀疑的（701.60）
    pub(crate) suspected: Vec<ObjectId>,
    /// 关键字指示物最近一次放上的时间戳（613.7：指示物给的异能以放上时为时间戳，晚于「失去所有异能」的照样有）
    pub(crate) counter_stamps: BTreeMap<(ObjectId, crate::card::CounterKind), u64>,
    /// 结算到一半：亮出来的牌
    pub(crate) revealed: Option<Vec<ObjectId>>,
    /// 正在问「选哪一堆」：第一堆、第二堆各是哪些牌（界面摊开给选的人看）
    pub(crate) pile_question: Option<[Vec<ObjectId>; 2]>,
    /// 正在问「横置还是重置」：问的是哪个永久物（几个目标逐个问，界面要靠它说清是哪一个）
    pub(crate) tap_subject: Option<ObjectId>,
    /// 正在问「放到哪里」：问的是哪几张牌（翻出来的那张不是来源也不是目标，界面要靠它摆出来）
    pub(crate) dest_subjects: Vec<ObjectId>,
    /// 正在问「检视后你可以展示」：刚看过的那几张（掘密师维持看的牌库顶，界面要先摆给看的人再问）
    pub(crate) peek_subjects: Vec<ObjectId>,
    /// 正在问「分两堆」：(来源, 面朝下设定, 选堆的人)，面朝下设定同 PilesSpec::face_down
    pub(crate) separate_faces: Option<(ObjectId, Option<bool>, PlayerId)>,
    /// 已经触发、还没离开堆叠的状态触发：(来源, 第几条, 那条异能)
    pub(crate) state_live: Vec<(ObjectId, usize, std::sync::Arc<crate::card::Ability>)>,
    /// 土之驭过的地：(地, 土之驭的操控者)，死去或被放逐时回来
    pub(crate) earthbent: Vec<(ObjectId, PlayerId)>,
    /// 相位离开的永久物：(对象, 操控者)
    pub(crate) phased: Vec<(ObjectId, PlayerId)>,
    /// 相位离开后不在重置步骤回来的（「直到……离开战场」）
    pub(crate) phase_locked: Vec<ObjectId>,
    /// 结算到一半：选好的指示物种类
    pub(crate) pick_kind: Option<crate::card::CounterKind>,
    /// 结算到一半：搜寻选好的去处（true＝改去别处）
    pub(crate) fetch_alt: Option<bool>,
    /// 结算到一半：搜寻放进战场、还没结附的（AttachAfter$）
    pub(crate) fetch_attach: Vec<ObjectId>,
    /// 「跳过……」：牌手、还要跳过的步骤、管多久
    pub(crate) skips: Vec<SkipEntry>,
    /// 坟场、手里获得了关键字的牌（特征值被改过，失效时要还原）
    pub(crate) zone_granted: Vec<ObjectId>,
    /// 本回合开始过几次战斗：(回合, 次数)
    pub(crate) combats: (u32, u32),
    /// 本回合结束过几次战斗阶段：(回合, 次数)。「直到战斗结束」按它到期（511.3）
    pub(crate) combats_ended: (u32, u32),
    /// 这次进场的对象「带着」这些指示物进场（122.6：进场前就在上面，进场触发看得到）；空＝没有
    pub(crate) enter_with: Vec<(crate::card::CounterKind, i32)>,
    /// 进场同时生效的 StaticEffect$（611.2e、603.6b：月公主作为名为月亮的地回场必须触发地落，
    /// 永存系列作为非生物结界回场不能触发生物进场）。进场替代与进场触发前先建好效果对象并重算层。
    pub(crate) enter_static: Option<(StackItem, crate::card::StaticAbility, Option<crate::card::ValidExpr>)>,
    /// 进场同时作为特定类别／攻防面朝下永久物（在进场触发前换好牌面）
    pub(crate) enter_face_down_as: Option<(String, Option<(i32, i32)>)>,
    /// 进场同时结附到指定永久物上（进场触发与层重算前就挂好）
    pub(crate) enter_attach: Option<ObjectId>,
    /// 正在套进场替代（横置进场、带指示物进场）的对象：替代在它进场之前生效（614.12），
    /// 这时「你操控两个或更多其他地」「你操控的生物数」之类的计数不把它自己算进去
    pub(crate) entering_now: Vec<ObjectId>,
    /// 一个效果节点一帧：这个节点已经放进战场的对象。同一个效果一次放进好几张（变境、集体复活）是同时进场，
    /// 牌是逐张移动的，后进的要靠它认出先进的那几张是同批
    pub(crate) entry_frames: Vec<Vec<ObjectId>>,
    /// 与 `entry_frames` 平行：这一帧里已经发出的进场事件。后进场的要补看先进场那几张的进场（603.6a），
    /// 「每当另一个生物进场」两张一起进场时彼此都看得见
    pub(crate) entry_events: Vec<Vec<crate::events::Event>>,
    /// 正在套进场替代的那个对象的同批：进场替代在进场之前生效（614.12），同时进场的牌那时都还不在战场上，
    /// 「以战场上某个……的复制品进场」不能选它们（维苏瓦不能复制同一次变境带进来的地）
    pub(crate) entry_peers: Vec<ObjectId>,
    /// 与 `entry_frames` 平行：同批进场事件当时没过插入式条件的触发 (事件, 来源, 第几条)。
    /// 「若你操控至少五个其他山脉」判的时候同批后进的还不在战场上，整批进完再判一次（603.6a，瓦拉库）
    pub(crate) entry_rechecks: Vec<Vec<(crate::events::Event, ObjectId, usize)>>,
    /// 与 `entry_frames` 平行：同批进场时过了插入式条件的触发 (来源, 第几条, 触发它的牌, 条件)。
    /// 反过来的「若你没有操控横置的地」：判的时候同批横置进场的地还没到，整批进完不成立就撤掉（殉道者之魂）
    pub(crate) entry_passed: Vec<Vec<(ObjectId, usize, Option<ObjectId>, crate::card::ability::Condition)>>,
    /// 正在复查 `entry_rechecks`：只收这一条触发
    pub(crate) recheck_only: Option<usize>,
    /// 按 `enter_with` 带着指示物进场了的对象（事后补放的那条路跳过它们）
    pub(crate) entered_with: Vec<ObjectId>,
    /// 效果写明了由谁放指示物（`Placer$`）时，结算那一段里放指示物的人；Some(None)＝各由得到指示物的永久物的操控者放
    pub(crate) placer: Option<Option<PlayerId>>,
    /// 每盘起动次数：(来源, 第几条异能) → 次数
    pub(crate) game_acts: BTreeMap<(ObjectId, usize), u32>,
    /// 结算到一半：「每有一种指示物」开始时数下的那几种
    pub(crate) each_kinds: Option<Vec<crate::card::CounterKind>>,
    /// 结算到一半：从多个来源移指示物时开始数下的 (来源, 种类)；分到多个去处时选好的总数
    pub(crate) move_pairs: Option<Vec<(ObjectId, crate::card::CounterKind)>>,
    pub(crate) move_total: Option<i32>,
    /// 结算到一半：选好的那个永久物
    pub(crate) picked_obj: Option<ObjectId>,
}

impl Game {
    pub(crate) fn exec_tail(&mut self, e: &TailEffect, item: &StackItem, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        match e {
            TailEffect::Move(m) => self.tail_move(m, item, answer),
            TailEffect::Fetch(f) => self.tail_fetch(f, item, answer),
            TailEffect::MoveAll(m) => self.tail_move_all(m, item),
            TailEffect::Damage(d) => self.tail_damage(d, item, answer),
            TailEffect::Counters(c) => self.tail_counters(c, item, answer),
            TailEffect::Dig(d) => self.tail_dig(d, item, answer),
            TailEffect::Token(t) => self.tail_token(t, item),
            TailEffect::Animate(a) => self.tail_animate(a, item),
            TailEffect::Discard(d) => self.tail_discard(d, item, answer),
            TailEffect::AtEot { action, what, own_mark, cond } => self.tail_at_eot(*action, what, *own_mark, cond.as_deref(), item),
            TailEffect::Fog => self.tail_fog(item),
            TailEffect::EndAnimate => self.tail_end_animate(item),
            TailEffect::RagingRiver => self.tail_raging_river(item, answer),
            TailEffect::PayLifeTokens { script } => self.tail_pay_life_tokens(script, item, answer),
            TailEffect::NoteNumber(a) => {
                let n = self.eval_amount(a, item.source, item.controller, item.x, &item.ctx);
                self.mem.noted_numbers.insert(item.source, n);
                Ok(NodeResult::Done)
            }
            TailEffect::Earthbend { who, amount } => self.tail_earthbend(who, amount, item),
            TailEffect::Empower { who, subtype, amount } => self.tail_empower(who, subtype, amount, item, answer),
            TailEffect::DraftAbility { slot, options } => self.tail_draft_ability(slot, options, item, answer),
            TailEffect::WalkerToken { script, slots, svars, loyalty } => self.tail_walker_token(script, slots, svars, loyalty, item),
            TailEffect::Phases { who, all, toggle, opts } => self.tail_phases(who, all, *toggle, *opts, item, answer),
            TailEffect::Rearrange { who, amount, may_shuffle, arranger } => self.tail_rearrange(who, amount, *may_shuffle, arranger.as_ref(), item, answer),
            TailEffect::Incubate { who, amount, times } => self.tail_incubate(who, amount, times, item),
            TailEffect::ManifestDread { who, times, remember } => self.tail_manifest_dread(who, times, *remember, item, answer),
            TailEffect::Discover { who, amount, remember } => self.tail_discover(who, amount, *remember, item),
            TailEffect::MoveCounter { from, to, kind, all_kinds, amount, any_number, more: Some(m) } => self.tail_move_counter_more(m, from, to, kind, *all_kinds, amount, *any_number, item, answer),
            TailEffect::MoveCounter { from, to, kind, all_kinds, amount, any_number, more: None } => self.tail_move_counter(from, to, kind, *all_kinds, amount, *any_number, item, answer),
            TailEffect::Restrict(_) => Ok(NodeResult::Done),
            TailEffect::Decide { who, skip } => self.tail_decide(who, *skip, item, answer),
            TailEffect::Pump(p) => self.tail_pump(p, item),
            TailEffect::AttachObject { object, to } => self.tail_attach_object(object, to, item),
            TailEffect::CounterTo { who, to, bottom } => self.tail_counter_to(who, *to, *bottom, item),
            TailEffect::RemoveFromCombat { who, unblock } => self.tail_remove_from_combat(who, *unblock, item),
            TailEffect::EachDamage { damagers, valid, to, amount, mode } => self.tail_each_damage(damagers, valid, to, amount, *mode, item),
            TailEffect::SkipSteps { who, steps, window } => self.tail_skip_steps(who, steps, *window, item),
            TailEffect::UntapUpTo { valid, amount } => self.tail_untap_up_to(valid, amount, item, answer),
            TailEffect::ManaTo { produce, amount, who } => self.tail_mana_to(produce, amount, who, item, answer),
            TailEffect::PumpAll { valid, power, toughness, keywords, duration } => self.tail_pump_all(valid, power, toughness, keywords, *duration, item),
            TailEffect::TwoPiles(s) => {
                let r = self.tail_two_piles(s, item, answer);
                if matches!(r, Ok(NodeResult::Done)) {
                    self.mem.turn.piled_guessed += 1;
                }
                r
            }
            TailEffect::SacEach { valids, who } => self.tail_sac_each(valids, who, item, answer),
            TailEffect::RemoveCounterAll { valid, kind, amount } => {
                for id in self.matching_permanents(valid, item) {
                    let kinds: Vec<(crate::card::CounterKind, i32)> = self.obj(id).counters.iter().filter(|(k, &n)| n > 0 && kind.as_ref().map_or(true, |x| x == *k)).map(|(k, &n)| (k.clone(), n)).collect();
                    for (k, have) in kinds {
                        let n = amount.as_ref().map_or(have, |a| self.amount(a, item).max(0).min(have));
                        self.remove_counters(id, k, n);
                    }
                }
                Ok(NodeResult::Done)
            }
            TailEffect::Attribute { who, attr, on } => {
                let turn = self.turn;
                for id in self.who_objects(who, item) {
                    let o = self.obj(id);
                    let (zone, owner, ctl) = (o.zone, o.owner, o.controller);
                    match attr {
                        crate::card::effects::misc::Attribute::Plotted if zone == crate::state::Zone::Exile => {
                            self.obj_mut(id).ext.plotted_turn = on.then_some(turn);
                            if *on {
                                self.trx_mechanic(crate::card::trigger::modes::Mechanic::Plotted, owner, Some(id), 0);
                            }
                        }
                        crate::card::effects::misc::Attribute::Saddled if zone == crate::state::Zone::Battlefield => {
                            self.obj_mut(id).ext.saddled_turn = on.then_some(turn);
                            if *on {
                                self.trx_mechanic(crate::card::trigger::modes::Mechanic::Saddled, ctl, Some(id), 0);
                            }
                        }
                        crate::card::effects::misc::Attribute::Harnessed if zone == crate::state::Zone::Battlefield => self.obj_mut(id).ext.harnessed = *on,
                        crate::card::effects::misc::Attribute::Prepared if zone == crate::state::Zone::Battlefield && self.obj(id).card.layout == crate::card::Layout::Prepare => {
                            if self.obj(id).ext.prepared != *on {
                                self.obj_mut(id).ext.prepared = *on;
                                self.emit(crate::events::Event::PreparedChanged { card: id, on: *on });
                                self.prepare_sync();
                            }
                        }
                        crate::card::effects::misc::Attribute::Commander => {
                            // 成为你的指挥官（按最初的编号记，之后换区跟着它）；不再是的从名单里去掉
                            match (self.commander_root(id), *on) {
                                (None, true) => self.seat.commanders.push((item.controller, id)),
                                (Some(r), false) => self.seat.commanders.retain(|(_, c)| *c != r),
                                _ => {}
                            }
                        }
                        _ => {}
                    }
                }
                self.refresh();
                Ok(NodeResult::Done)
            }
            TailEffect::Suspect { who, on } => {
                for id in self.who_objects(who, item) {
                    self.tail.suspected.retain(|&o| o != id);
                    if *on && self.is_on_battlefield(id) && !self.stx_cant_be_suspected(id) {
                        self.tail.suspected.push(id);
                    }
                }
                self.refresh();
                Ok(NodeResult::Done)
            }
            TailEffect::Solve { who } => {
                for id in self.who_objects(who, item) {
                    let before = self.flt.solved.contains(&id);
                    self.flt_solve(id);
                    // 「每当你破一桩案件」（crate::triggers::modes）
                    if !before && self.flt.solved.contains(&id) {
                        let p = self.obj(id).controller;
                        self.trx_mechanic(crate::card::trigger::modes::Mechanic::CaseSolved, p, Some(id), 0);
                    }
                }
                Ok(NodeResult::Done)
            }
            TailEffect::TargetRule { .. } => Ok(NodeResult::Done),
            TailEffect::SetRemembered(ts) => {
                self.memory_mut(item.source).remembered = ts.clone();
                Ok(NodeResult::Done)
            }
            TailEffect::Exert => {
                let src = item.source;
                if self.is_on_battlefield(src) {
                    self.flt.exerted.push(src);
                    let ts = self.next_timestamp();
                    self.effects.push(crate::state::ContinuousEffect { source: self.resolving_source(), timestamp: ts, affected: vec![src], mods: vec![crate::card::Mod::AddKeyword(crate::card::Keyword::SkipNextUntap)], until_end_of_turn: false });
                    self.emit(crate::events::Event::Exerted { card: src });
                }
                Ok(NodeResult::Done)
            }
        }
    }

    /// 发事件时顺带看一眼：结束步骤开始时处理 AtEOT；过期的登记清掉。
    pub(crate) fn tail_observe(&mut self, ev: &crate::events::Event) {
        if let crate::events::Event::StepBegan { step: crate::state::Step::End, turn, .. } = ev {
            self.tail_end_step(*turn);
        }
        if let crate::events::Event::AttackersDeclared { attackers } = ev {
            self.tail_exert_offers(attackers);
        }
        if let crate::events::Event::StepBegan { step: crate::state::Step::BeginCombat, turn, .. } = ev {
            let (t, n) = self.tail.combats;
            self.tail.combats = if t == *turn { (t, n + 1) } else { (*turn, 1) };
        }
        if let crate::events::Event::ZoneChanged { from, to, from_zone: crate::state::Zone::Battlefield, to_zone, .. } = ev {
            if !self.tail.earthbent.is_empty() {
                self.tail_earthbent_left(*from, *to, *to_zone);
            }
        }
        if let crate::events::Event::StepBegan { step: crate::state::Step::Untap, turn, .. } = ev {
            let t = *turn;
            self.tail.exile_if_dies.retain(|&(_, at)| at == t);
            let live: Vec<ObjectId> = self.tail.exile_if_dies.iter().map(|(o, _)| *o).collect();
            self.tail.exile_if_dies_with.retain(|(o, _)| live.contains(o));
        }
    }

    /// 记一张「直到来源离场」放逐的牌（610.3）。放逐的是突变合成的永久物时，组成它的每一张牌都放逐了，
    /// 「那张牌」指它们全部（Ikoria 裁定）：其余各张一并记上，来源离场时各自回来成为独立的永久物。
    /// 回来时的触发（`ret`）只挂在跟着对象走的那张上，不因拆成几张而多触发。
    pub(crate) fn tail_link(&mut self, src: ObjectId, card: ObjectId, ret: Option<(std::sync::Arc<crate::card::Ability>, PlayerId)>, from: Option<crate::state::Zone>) {
        let mut all = vec![card];
        all.extend(self.split_siblings(card).iter().copied().filter(|&s| self.obj(s).zone == crate::state::Zone::Exile));
        for c in all {
            if !self.tail.linked.contains(&(src, c)) {
                self.tail.linked.push((src, c));
            }
            if let Some(z) = from {
                self.tail.linked_from.insert(c, z);
            }
        }
        if let Some(r) = ret {
            self.tail.linked_return.insert(card, r);
        }
    }

    /// refresh 的第一步：来源离场了的「直到……离场」要还回来。
    pub(crate) fn tail_refresh(&mut self) {
        self.tail_state_triggers();
        self.tail_stack_chars();
        self.tail_zone_chars();
        if self.tail.linked.is_empty() {
            return;
        }
        let (due, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut self.tail.linked).into_iter().partition(|&(host, _)| !self.is_on_battlefield(host) && !self.is_phased_out(host));
        self.tail.linked = keep;
        for (host, card) in due {
            let back = self.tail.linked_from.remove(&card).unwrap_or(crate::state::Zone::Battlefield);
            let on_return = self.tail.linked_return.remove(&card);
            if self.obj(card).zone == crate::state::Zone::Exile {
                let owner = self.obj(card).owner;
                let controller = (back == crate::state::Zone::Battlefield).then_some(owner);
                let new = self.move_object(card, back, crate::pipeline::MoveOpts { controller, ..Default::default() });
                if let (Some(new), Some((ability, ctl))) = (new, on_return) {
                    if self.is_on_battlefield(new) && self.obj(new).controller == ctl {
                        let ctx = crate::state::TriggerCtx { card: Some(new), ..crate::state::TriggerCtx::default() };
                        self.pending_triggers.push(crate::state::PendingTrigger { source: host, controller: ctl, ability, optional: false, ctx });
                    }
                }
            }
        }
        let linked = std::mem::take(&mut self.tail.linked);
        self.tail.linked = linked.into_iter().filter(|&(_, c)| self.obj(c).zone == crate::state::Zone::Exile).collect();
    }

    /// 起动限制里写明的条件（「只有它上面有四个或更多探险指示物时才能起动」）此刻成不成立；没写条件的算成立。
    /// 只看条件，不看时机、步骤、次数和费用：给 AI 估「这台发动机开没开张」。
    pub fn activation_condition_met(&self, source: ObjectId, act: &crate::card::Activated) -> bool {
        let Some(c) = crate::card::activated::limits::restriction_of(&act.ability).and_then(|r| r.condition.as_ref()) else { return true };
        let o = self.obj(source);
        self.condition_at(c, source, o.controller, o.kicked, o.x, &crate::state::TriggerCtx::default())
    }

    /// 触发式异能写明的条件（「如果你操控六个或更多地」）此刻成不成立；没写条件的算成立。
    /// 只看条件，不看触发事件和每回合次数：给 AI 估「留它到下次会不会触发」。
    pub fn trigger_condition_met(&self, source: ObjectId, t: &crate::card::TriggerDef) -> bool {
        let Some(c) = t.ext.condition.as_ref() else { return true };
        let o = self.obj(source);
        self.condition_at(c, source, o.controller, o.kicked, o.x, &crate::state::TriggerCtx::default())
    }

    /// 起动限制（602.5b）：这条起动式异能此刻能不能起动。
    pub(crate) fn tail_activation_ok(&self, player: PlayerId, source: ObjectId, index: usize, act: &crate::card::Activated) -> bool {
        let Some(r) = crate::card::activated::limits::restriction_of(&act.ability) else { return true };
        if r.steps.as_ref().is_some_and(|s| !s.contains(&self.step)) {
            return false;
        }
        if r.commander_game && self.seat.commanders.is_empty() {
            return false;
        }
        if r.first_combat {
            use crate::state::Step;
            let in_combat = matches!(self.step, Step::BeginCombat | Step::DeclareAttackers | Step::DeclareBlockers | Step::FirstStrikeDamage | Step::CombatDamage | Step::EndCombat);
            let n = if self.tail.combats.0 == self.turn { self.tail.combats.1 } else { 0 };
            if n > u32::from(in_combat) {
                return false;
            }
        }
        let o = self.obj(source);
        if let Some(c) = &r.condition {
            if !self.condition_at(c, source, player, o.kicked, o.x, &crate::state::TriggerCtx::default()) {
                return false;
            }
        }
        if let Some(a) = &r.per_turn {
            let n = self.eval_amount(a, source, player, o.x, &crate::state::TriggerCtx::default());
            if o.activations.get(&index).copied().unwrap_or(0) as i32 >= n {
                return false;
            }
        }
        if let Some(n) = r.per_game {
            // 竭力、强化能多起动几次（crate::statics）
            let n = match self.stx_activation_limit(player, source, act) {
                Some(Some(m)) => n.max(m),
                Some(None) => u32::MAX,
                None => n,
            };
            if self.tail.game_acts.get(&(source, index)).copied().unwrap_or(0) >= n {
                return false;
            }
        }
        true
    }

    /// 起动了一次：记每盘次数。
    pub(crate) fn tail_note_activation(&mut self, source: ObjectId, index: usize, act: &crate::card::Activated) {
        if crate::card::activated::limits::restriction_of(&act.ability).is_some_and(|r| r.per_game.is_some()) {
            *self.tail.game_acts.entry((source, index)).or_insert(0) += 1;
        }
    }

    /// 放逐区里面朝下的牌：别人看不到它是什么。返回 Some(看的人能不能看)。
    pub(crate) fn tail_exile_hidden(&self, id: ObjectId, viewer: PlayerId) -> Option<bool> {
        self.tail.face_down.get(&id).map(|who| who.contains(&viewer))
    }
}

/// 登记着的「跳过……」。
#[derive(Clone, Debug)]
pub(crate) struct SkipEntry {
    /// 让他跳过的那个咒语或异能的来源（只给界面标「谁给的」）
    pub source: Option<ObjectId>,
    pub player: PlayerId,
    pub steps: Vec<crate::state::Step>,
    pub window: crate::card::effects::misc::SkipWindow,
    /// 登记时的回合
    pub turn: u32,
    /// 「他的下一个回合」落在第几回合（轮到时才定）
    pub which: Option<u32>,
}
