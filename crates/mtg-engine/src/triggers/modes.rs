//! 其余事件型触发的匹配（编译在 card/trigger/modes.rs），以及攒成一批再发的事件、按局面比对出来的事件（君主、卸下）。

use crate::card::trigger::modes::{SaAlt, TrxMode};
use crate::card::{CardType, CounterKind, ValidExpr};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, PendingTrigger, Target, TriggerCtx, Zone};

/// 「当……引起一个触发式异能触发时」（AbilityTriggered）的触发：指着的那个异能还没放上堆叠时的占位编号。
pub(crate) const ABILITY_REF_PENDING: u64 = u64::MAX;

/// 攒着的一批（run() 每一轮发一次）。
#[derive(Clone, Debug, Default)]
pub(crate) struct TrxBatch {
    /// (放的人, 放在谁身上, 种类, 数量)
    pub counters: Vec<(Option<PlayerId>, Target, CounterKind, i32)>,
    pub tapped: Vec<ObjectId>,
    pub untapped: Vec<ObjectId>,
    /// (牌手, 磨进坟场的新对象)
    pub milled: Vec<(PlayerId, ObjectId)>,
    pub life_lost: Vec<(PlayerId, i32)>,
    pub tokens: Vec<ObjectId>,
    /// 触发了的卡面异能：(来源, 触发模式名, 换区去的区, 是不是造成它的那张牌自己的)
    pub triggered: Vec<(ObjectId, String, Option<Zone>, bool)>,
    /// (牺牲的牌手, 离场前的对象)
    pub sacrificed: Vec<(PlayerId, ObjectId)>,
}

impl Game {
    /// 发事件时攒一批（trx_observe 里调用）。
    pub(crate) fn trx_batch_note(&mut self, ev: &Event) {
        match ev {
            Event::CountersAdded { card, kind, amount } => {
                let by = Some(self.counter_placer(self.obj(*card).controller));
                self.trx.batch.counters.push((by, Target::Object(*card), kind.clone(), *amount));
            }
            Event::PlayerCountersAdded { player, kind, amount } if *amount > 0 => {
                let by = Some(self.counter_placer(*player));
                self.trx.batch.counters.push((by, Target::Player(*player), kind.clone(), *amount));
            }
            Event::Tapped { card } => self.trx.batch.tapped.push(*card),
            Event::Untapped { card } => self.trx.batch.untapped.push(*card),
            Event::ZoneChanged { to, from_zone: Zone::Library, to_zone: Zone::Graveyard, .. } => {
                let owner = self.obj(*to).owner;
                self.trx.batch.milled.push((owner, *to));
            }
            Event::LifeChanged { player, delta, .. } if *delta < 0 => self.trx.batch.life_lost.push((*player, -*delta)),
            Event::TokenCreated { card, .. } => self.trx.batch.tokens.push(*card),
            Event::Sacrificed { card, player } => self.trx.batch.sacrificed.push((*player, *card)),
            _ => {}
        }
    }

    /// 把攒下的一批发出去；顺带比对君主、结附的变化（flush_batches 里调用）。
    pub(crate) fn trx_flush_batches(&mut self) {
        let b = std::mem::take(&mut self.trx.batch);
        if !b.counters.is_empty() {
            let mut bys: Vec<Option<PlayerId>> = b.counters.iter().map(|c| c.0).collect();
            bys.dedup();
            for by in bys {
                let hits: Vec<(Target, CounterKind, i32)> = b.counters.iter().filter(|c| c.0 == by).map(|c| (c.1, c.2.clone(), c.3)).collect();
                self.emit(Event::CountersBatch { by, hits });
            }
        }
        if !b.tapped.is_empty() {
            self.emit(Event::TapBatch { cards: b.tapped, untap: false });
        }
        if !b.untapped.is_empty() {
            self.emit(Event::TapBatch { cards: b.untapped, untap: true });
        }
        let mut millers: Vec<PlayerId> = b.milled.iter().map(|m| m.0).collect();
        millers.dedup();
        for p in millers {
            let cards: Vec<ObjectId> = b.milled.iter().filter(|m| m.0 == p).map(|m| m.1).collect();
            self.emit(Event::MillBatch { player: p, cards });
        }
        if !b.life_lost.is_empty() {
            let mut losses: Vec<(PlayerId, i32)> = Vec::new();
            for (p, n) in b.life_lost {
                match losses.iter_mut().find(|x| x.0 == p) {
                    Some(x) => x.1 += n,
                    None => losses.push((p, n)),
                }
            }
            self.emit(Event::LifeLossBatch { losses });
        }
        if !b.tokens.is_empty() {
            self.emit(Event::TokenBatch { cards: b.tokens });
        }
        let mut sacrificers: Vec<PlayerId> = b.sacrificed.iter().map(|s| s.0).collect();
        sacrificers.dedup();
        for p in sacrificers {
            let cards: Vec<ObjectId> = b.sacrificed.iter().filter(|s| s.0 == p).map(|s| s.1).collect();
            self.emit(Event::SacrificeBatch { player: p, cards });
        }
        for (source, mode, destination, own) in b.triggered {
            self.emit(Event::AbilityTriggered { source, mode, destination, own });
        }
        // 君主换人
        let monarch = self.fx.monarch;
        if monarch != self.trx.last_monarch {
            self.trx.last_monarch = monarch;
            if let Some(p) = monarch {
                self.emit(Event::BecameMonarch { player: p });
            }
        }
        // 装备、灵气从永久物上卸下
        let now: Vec<(ObjectId, ObjectId)> = self.battlefield.iter().filter_map(|&id| self.obj(id).attached_to.map(|t| (id, t))).collect();
        let before = std::mem::replace(&mut self.trx.attached, now);
        for (a, t) in before {
            if self.is_on_battlefield(a) && self.obj(a).attached_to != Some(t) {
                self.emit(Event::Unattached { card: a, from: t });
            }
        }
    }

    /// 卡面触发触发了：攒着，下一轮发「异能触发了」事件。
    /// 刚放上堆叠的一项（堆叠顶）与「某异能触发时」的触发互相接上（Strict Proctor 反击它、Aboleth Spawn 复制它）：
    /// 新放的是那种触发，就认领堆叠上那张牌还没被认领的触发式异能；新放的是触发式异能，就交给第一个等着它的。
    /// 两边谁先放上堆叠不一定（APNAP、同一牌手自己排序），所以两头都接。
    pub(crate) fn trx_link_triggered(&mut self) {
        let Some(top) = self.stack.last() else { return };
        let claimed = |g: &Game, serial: u64| g.stack.iter().any(|x| x.ctx.stack_ref == serial) || g.pending_triggers.iter().any(|t| t.ctx.stack_ref == serial);
        let is_trigger = |x: &crate::state::StackItem| x.card.is_none() && x.ctx.more.as_ref().is_some_and(|m| m.triggered);
        if top.ctx.stack_ref == ABILITY_REF_PENDING {
            let card = top.ctx.card;
            let found = self.stack.iter().rev().skip(1).find(|x| is_trigger(x) && Some(x.source) == card && x.ctx.stack_ref != ABILITY_REF_PENDING && !claimed(self, x.ctx.serial)).map(|x| x.ctx.serial);
            if let Some(serial) = found {
                self.stack.last_mut().unwrap().ctx.stack_ref = serial;
            }
            return;
        }
        if !is_trigger(top) || claimed(self, top.ctx.serial) {
            return;
        }
        let (src, serial) = (top.source, top.ctx.serial);
        if let Some(w) = self.pending_triggers.iter_mut().find(|t| t.ctx.stack_ref == ABILITY_REF_PENDING && t.ctx.card == Some(src)) {
            w.ctx.stack_ref = serial;
        } else if let Some(w) = self.stack.iter_mut().find(|x| x.ctx.stack_ref == ABILITY_REF_PENDING && x.ctx.card == Some(src)) {
            w.ctx.stack_ref = serial;
        }
    }

    /// 这条触发触发一次要记的那一笔（「异能触发了」事件的内容）；不归这类事件管的模式给 `None`。
    /// 每触发一次记一笔：「多触发一次」多出来的、效果赋予的触发都算（603.2）。
    pub(crate) fn trx_triggered_note(&self, src: ObjectId, mode: &crate::card::TriggerMode, ev: &Event) -> Option<(ObjectId, String, Option<Zone>, bool)> {
        let (mode, destination) = match mode {
            crate::card::TriggerMode::ChangesZone { .. } => ("ChangesZone", if let Event::ZoneChanged { to_zone, .. } = ev { Some(*to_zone) } else { None }),
            // 「一个或多个……进战场」：只进战场的那种按进战场记（Strict Proctor 要看去向）
            crate::card::TriggerMode::ChangesZoneAll { destination, .. } => ("ChangesZoneAll", destination.as_ref().filter(|z| z.as_slice() == [Zone::Battlefield]).map(|_| Zone::Battlefield)),
            crate::card::TriggerMode::Attacks { .. } => ("Attacks", None),
            crate::card::TriggerMode::AttackersDeclared { .. } => ("AttackersDeclared", None),
            crate::card::TriggerMode::CounterAdded { .. } => ("CounterAdded", None),
            crate::card::TriggerMode::Tail(x) if matches!(**x, crate::card::trigger::combat_state::TailTrigger::Attacks { .. }) => ("Attacks", None),
            crate::card::TriggerMode::Tail(x) if matches!(**x, crate::card::trigger::combat_state::TailTrigger::AttackersDeclared { one_target: true, .. }) => ("AttackersDeclaredOneTarget", None),
            crate::card::TriggerMode::Tail(x) if matches!(**x, crate::card::trigger::combat_state::TailTrigger::AttackersDeclared { .. }) => ("AttackersDeclared", None),
            _ => return None,
        };
        let own = match ev {
            Event::ZoneChanged { to, .. } => *to == src,
            Event::ZoneBatch { moves } => moves.iter().any(|(_, to, _, _)| *to == src),
            Event::AttackersDeclared { attackers } => attackers.iter().any(|(a, _)| *a == src),
            _ => false,
        };
        Some((src, mode.to_string(), destination, own))
    }

    /// 不走卡面触发定义的那些触发（`found[from..]`：关键字带出的御火、战嚎、利用、不死、勇武、结界守护……，
    /// 章节异能，刚进场时由持续效果赋予的触发）统一在这里补两件事：
    /// 「多触发一次」（二天一流一心、帕姆尼可、漫游王座这一类），以及每触发一次记一笔「异能触发了」。
    pub(crate) fn trx_side_triggers(&mut self, ev: &Event, from: usize, found: &mut Vec<PendingTrigger>) {
        use crate::card::statics::restrictions::TrigKind;
        if from >= found.len() {
            return;
        }
        // 这件事算哪一类触发（没有专门一类的只吃「任何触发」那种）
        let kind = match ev {
            Event::AttackersDeclared { .. } => Some(TrigKind::Attacks),
            Event::SpellCast { .. } | Event::SpellCopied { .. } => Some(TrigKind::SpellCast),
            Event::Damage { .. } | Event::DamageBatch { .. } => Some(TrigKind::Damage),
            Event::Drew { .. } => Some(TrigKind::Drawn),
            Event::TurnedFaceUp { .. } => Some(TrigKind::TurnFaceUp),
            // 回合结束时冲锋回手、闪击牺牲、发掘放逐是延迟触发，不是那个永久物的异能又触发了一次
            Event::StepBegan { step: crate::state::Step::End, .. } => return,
            _ => None,
        };
        let mut extra: Vec<PendingTrigger> = Vec::new();
        let mut doubled: Vec<(ObjectId, usize)> = Vec::new();
        for t in &found[from..] {
            let mut ctx = t.ctx.clone();
            let note = match ev {
                Event::AttackersDeclared { attackers } => {
                    let own = attackers.iter().any(|(a, _)| *a == t.source);
                    // 起因是进攻的那个生物：自己的关键字就是它自己，盛勇这类看触发上下文里记的那只
                    ctx.attacker = if own { Some(t.source) } else { t.ctx.attacker.or(t.ctx.card) };
                    Some(("Attacks", None, own))
                }
                Event::ZoneChanged { to, to_zone, .. } => Some(("ChangesZone", Some(*to_zone), *to == t.source)),
                _ => None,
            };
            let times = self.stx_extra_triggers_of(t.source, &ctx, ev, &|k| *k == TrigKind::Any || Some(*k) == kind) + self.extra_trigger_times(t.source, ev);
            for i in 0..=times {
                if let Some((mode, destination, own)) = note {
                    self.trx.batch.triggered.push((t.source, mode.to_string(), destination, own));
                }
                if i > 0 {
                    extra.push(t.clone());
                }
            }
            if times > 0 && !doubled.iter().any(|(s, _)| *s == t.source) {
                doubled.push((t.source, times));
            }
        }
        // 最后一章多触发了几次，「最后一章触发时」也多记几笔（crate::faces 已记过一笔）
        if matches!(ev, Event::CountersAdded { .. }) {
            for (src, times) in doubled {
                if self.trx.batch.triggered.iter().any(|(s, m, _, _)| *s == src && m == "LastChapter") {
                    for _ in 0..times {
                        self.trx.batch.triggered.push((src, "LastChapter".to_string(), None, false));
                    }
                }
            }
        }
        found.extend(extra);
    }

    /// 起动了异能、付完费用后：搭乘记下是谁搭乘的。
    pub(crate) fn trx_after_activation(&mut self, source: ObjectId, act: &crate::card::Activated, choices: &crate::decision::Choices) {
        let crew = act.ability.nodes.iter().any(|n| matches!(n.effect, crate::card::Effect::Form(crate::card::faces::FormEffect::Crewed)));
        if crew && !choices.tap.is_empty() {
            self.emit(Event::Crewed { vehicle: source, crew: choices.tap.clone() });
        }
        let saddle = act.ability.nodes.iter().any(|n| matches!(n.effect, crate::card::Effect::Keyword(crate::card::keyword::additions::KwEffect::Saddled)));
        if saddle {
            let player = self.obj(source).controller;
            for &c in &choices.tap {
                self.trx_mechanic(crate::card::trigger::modes::Mechanic::SaddledBy, player, Some(c), 0);
            }
        }
    }

    /// 水／土／火／气之弯（`kind`：0 水、1 土、2 火、3 气）：记进本回合，发事件。
    pub(crate) fn elemental_bend(&mut self, player: PlayerId, kind: u8) {
        *self.mem.turn.bends.entry(player).or_insert(0) |= 1 << kind;
        self.trx_mechanic(crate::card::trigger::modes::Mechanic::Bent, player, None, kind as i32);
    }

    /// 发「关键字动作做完了」事件。
    pub(crate) fn trx_mechanic(&mut self, what: crate::card::trigger::modes::Mechanic, player: PlayerId, card: Option<ObjectId>, amount: i32) {
        self.emit(Event::Mechanic { what, player, card, amount });
    }

    /// 这件事对不对得上咒语或异能筛选的某一项。`card`：咒语那张牌或异能的来源。
    fn trx_sa_ok(&self, alts: &[SaAlt], card: ObjectId, spell: bool, src: ObjectId, you: PlayerId) -> bool {
        alts.iter().any(|a| {
            (if spell { a.spell } else { a.ability })
                && a.card.as_ref().map_or(true, |v| self.card_matches(v, card, src, you))
                && (!a.loyalty || (!spell && self.trx_last_ability_is_loyalty(card)))
                && (!a.from_treasure || self.track.spent.get(&card).is_some_and(|s| s.sources.iter().any(|&m| self.chars(m).types.has_subtype("Treasure"))))
        })
    }

    /// 刚起动的那条异能（堆叠上来源是它的最上面一项）是不是忠诚异能。
    fn trx_last_ability_is_loyalty(&self, source: ObjectId) -> bool {
        let Some(item) = self.stack.iter().rev().find(|s| s.card.is_none() && s.source == source) else { return false };
        self.cnt.act_defs.get(&item.ctx.serial).is_some_and(|a| a.is_loyalty())
    }

    /// 起动的这条异能（堆叠上的 `item`）对不对得上异能种类、起动者、移去的指示物与花的法术力。
    fn trx_ability_kind_ok(&self, a: &SaAlt, source: ObjectId, item: &crate::state::StackItem, player: PlayerId, src: ObjectId, you: PlayerId) -> bool {
        let Some(act) = self.cnt.act_defs.get(&item.ctx.serial) else { return a.ways.is_empty() && a.removed_ge.is_none() };
        a.ways.iter().all(|w| self.ability_way_ok(w, source, act))
            && a.activator.as_ref().map_or(true, |v| self.player_matches_from(v, player, you, Some(src)))
            && (!a.own_source || self.obj(source).controller == player)
            && a.removed_ge.map_or(true, |n| self.cost_paid_of(crate::card::count::history::PaidWhat::CountersRemoved, &item.ctx, Some(source)) >= n)
            && a.spent_ge.map_or(true, |n| self.activation_spent_total(item.ctx.serial) >= n)
    }

    pub(crate) fn trx_mode_matches(&self, m: &TrxMode, ev: &Event, src: ObjectId, you: PlayerId) -> Vec<TriggerCtx> {
        let vm = |v: &Option<ValidExpr>, id: ObjectId| v.as_ref().map_or(true, |v| self.card_matches(v, id, src, you));
        let pm = |v: &Option<ValidExpr>, p: PlayerId| v.as_ref().map_or(true, |v| self.player_matches_from(v, p, you, Some(src)));
        let tm = |v: &Option<ValidExpr>, t: Target| v.as_ref().map_or(true, |v| self.target_matches(v, t, src, you));
        let one = |c: TriggerCtx| vec![c];
        match (m, ev) {
            (TrxMode::SpellAbilityCast { sa, activator, single_target, targets_valid, has_x }, Event::SpellCast { player, card, targets }) => {
                if !pm(activator, *player) || !self.trx_sa_ok(sa, *card, true, src, you) {
                    return vec![];
                }
                let flat: Vec<Target> = targets.iter().flatten().copied().collect();
                if (*single_target && flat.len() != 1) || (*has_x && self.obj(*card).def.mana_cost.x == 0) || !targets_valid.as_ref().map_or(true, |v| flat.iter().any(|&t| self.target_matches(v, t, src, you))) {
                    return vec![];
                }
                one(self.spell_cast_ctx(*card, *player))
            }
            (TrxMode::SpellAbilityCast { sa, activator, single_target, targets_valid, has_x }, Event::AbilityActivated { player, source }) => {
                let Some(item) = self.stack.iter().rev().find(|s| s.card.is_none() && s.source == *source) else { return vec![] };
                // 「起动费用含 {X}」：按异能编号取原费用看（无拘滋养）
                let cost_has_x = || item.ctx.more.as_ref().and_then(|m| m.ability_index).and_then(|i| self.activated_of(*source).into_iter().nth(i)).is_some_and(|a| a.cost.mana.x > 0);
                if (*has_x && !cost_has_x()) || !pm(activator, *player) {
                    return vec![];
                }
                if !sa.iter().any(|a| a.ability && self.trx_ability_kind_ok(a, *source, item, *player, src, you) && self.trx_sa_ok(std::slice::from_ref(a), *source, false, src, you)) {
                    return vec![];
                }
                let flat: Vec<Target> = item.targets.iter().flatten().copied().collect();
                if (*single_target && flat.len() != 1) || !targets_valid.as_ref().map_or(true, |v| flat.iter().any(|&t| self.target_matches(v, t, src, you))) {
                    return vec![];
                }
                one(TriggerCtx { card: Some(*source), player: Some(*player), stack_ref: item.ctx.serial, ..TriggerCtx::default() })
            }
            (TrxMode::CountersPut { by, object, object_to_by, kind }, Event::CountersBatch { by: b, hits }) => {
                let Some(placer) = *b else { return vec![] };
                if !pm(by, placer) {
                    return vec![];
                }
                let hit: Vec<&(Target, CounterKind, i32)> = hits
                    .iter()
                    .filter(|(t, k, _)| {
                        kind.as_ref().map_or(true, |x| x == k)
                            && tm(object, *t)
                            && object_to_by.as_ref().map_or(true, |v| match t {
                                Target::Object(o) => self.card_matches(v, *o, src, placer),
                                Target::Player(p) => self.player_matches_from(v, *p, placer, Some(src)),
                            })
                    })
                    .collect();
                if hit.is_empty() {
                    return vec![];
                }
                let card = hit.iter().find_map(|h| if let Target::Object(o) = h.0 { Some(o) } else { None });
                let mut counters: Vec<(CounterKind, i32)> = Vec::new();
                for (_, k, n) in &hit {
                    match counters.iter_mut().find(|c| c.0 == *k) {
                        Some(c) => c.1 += n,
                        None => counters.push((k.clone(), *n)),
                    }
                }
                one(TriggerCtx { card, player: Some(placer), amount: hit.iter().map(|h| h.2).sum(), target: Some(hit[0].0), counters, ..TriggerCtx::default() })
            }
            (TrxMode::SpellCopy { valid, player }, Event::SpellCopied { player: p, card }) if vm(valid, *card) && pm(player, *p) => {
                one(TriggerCtx { card: Some(*card), player: Some(*p), ..TriggerCtx::default() })
            }
            (TrxMode::SpellAbilityCopy { single_target }, Event::SpellCopied { player, card }) => {
                let Some(s) = self.stack.iter().find(|s| s.card == Some(*card)) else { return vec![] };
                if *single_target && s.targets.iter().flatten().count() != 1 {
                    return vec![];
                }
                one(TriggerCtx { card: Some(*card), player: Some(*player), stack_ref: s.ctx.serial, ..TriggerCtx::default() })
            }
            (TrxMode::SpellAbilityCopy { single_target }, Event::AbilityCopied { player, source, serial }) => {
                let Some(s) = self.stack.iter().find(|s| s.ctx.serial == *serial) else { return vec![] };
                if *single_target && s.targets.iter().flatten().count() != 1 {
                    return vec![];
                }
                one(TriggerCtx { card: Some(*source), player: Some(*player), stack_ref: *serial, ..TriggerCtx::default() })
            }
            (TrxMode::Explores { valid, explored }, Event::Explored { card, revealed }) => {
                if !vm(valid, *card) || (explored.is_some() && !revealed.is_some_and(|r| vm(explored, r))) {
                    return vec![];
                }
                one(TriggerCtx { card: Some(*card), new_card: *revealed, player: Some(self.obj(*card).controller), ..TriggerCtx::default() })
            }
            (TrxMode::Exerted { valid }, Event::Exerted { card }) if vm(valid, *card) => one(TriggerCtx { card: Some(*card), player: Some(self.obj(*card).controller), ..TriggerCtx::default() }),
            (TrxMode::Proliferate { player }, Event::Proliferated { player: p }) if pm(player, *p) => one(TriggerCtx { player: Some(*p), ..TriggerCtx::default() }),
            (TrxMode::Crewed { crew, vehicle }, Event::Crewed { vehicle: v, crew: c }) => {
                if !vm(vehicle, *v) {
                    return vec![];
                }
                c.iter().filter(|&&x| vm(crew, x)).map(|&x| TriggerCtx { card: Some(*v), new_card: Some(x), ..TriggerCtx::default() }).collect()
            }
            (TrxMode::BecomesCrewed { valid, first, crew_count }, Event::BecameCrewed { vehicle }) => {
                if !vm(valid, *vehicle) || (*first && self.trx.crewed_turn.iter().filter(|&&x| x == *vehicle).count() > 1) {
                    return vec![];
                }
                if let Some(n) = crew_count {
                    let crewed = self.events.iter().rev().find_map(|e| if let Event::Crewed { vehicle: v, crew } = e { (v == vehicle).then_some(crew.len()) } else { None });
                    if crewed.unwrap_or(0) < *n {
                        return vec![];
                    }
                }
                one(TriggerCtx { card: Some(*vehicle), ..TriggerCtx::default() })
            }
            (TrxMode::BecomeMonarch { player, begin_turn }, Event::BecameMonarch { player: p }) if pm(player, *p) => {
                if begin_turn.is_some() && !self.trx.monarch_at_turn_start.is_some_and(|m| pm(begin_turn, m)) {
                    return vec![];
                }
                one(TriggerCtx { player: Some(*p), ..TriggerCtx::default() })
            }
            (TrxMode::AbilityTriggered { modes, source, destination, own }, Event::AbilityTriggered { source: s, mode, destination: d, own: o }) => {
                if (!modes.is_empty() && !modes.contains(mode)) || destination.is_some_and(|x| *d != Some(x)) || (*own && !o) || !vm(source, *s) {
                    return vec![];
                }
                // 触发了的那个异能这时还没放上堆叠、没有编号：先记成「待认领」，放上堆叠时由 trx_link_triggered 接上
                one(TriggerCtx { card: Some(*s), player: Some(self.obj(*s).controller), stack_ref: ABILITY_REF_PENDING, ..TriggerCtx::default() })
            }
            (TrxMode::Connives { valid }, Event::Connived { card }) if vm(valid, *card) => one(TriggerCtx { card: Some(*card), player: Some(self.obj(*card).controller), ..TriggerCtx::default() }),
            (TrxMode::CumulativeUpkeep { valid, paid }, Event::CumulativeUpkeepPaid { card, paid: p }) if vm(valid, *card) && paid.map_or(true, |x| x == *p) => {
                // 刚付的这一笔抄进上下文（「每付一点 {B} 或 {R}」），结算前别的付费不会盖掉
                let more = Some(Box::new(crate::state::CtxMore { paid_mana: Some(self.cnt_gate_mana()), ..Default::default() }));
                one(TriggerCtx { card: Some(*card), more, ..TriggerCtx::default() })
            }
            (TrxMode::Destroyed { valid, causer }, Event::Destroyed { card, by }) => {
                if !vm(valid, *card) || (causer.is_some() && !by.is_some_and(|b| pm(causer, b))) {
                    return vec![];
                }
                one(TriggerCtx { card: Some(*card), player: *by, ..TriggerCtx::default() })
            }
            (TrxMode::SearchedLibrary { player, own }, Event::LibrarySearched { player: p, owner }) if pm(player, *p) && (!own || p == owner) => {
                one(TriggerCtx { player: Some(*p), ..TriggerCtx::default() })
            }
            (TrxMode::PhaseIn { valid }, Event::PhasedIn { card }) if vm(valid, *card) => one(TriggerCtx { card: Some(*card), ..TriggerCtx::default() }),
            (TrxMode::Unattached { attachment, object }, Event::Unattached { card, from }) if vm(attachment, *card) && vm(object, *from) => {
                one(TriggerCtx { card: Some(*card), new_card: Some(*from), target: Some(Target::Object(*from)), ..TriggerCtx::default() })
            }
            (TrxMode::TapAll { valid, untap, player }, Event::TapBatch { cards, untap: u }) if untap == u => {
                if player.is_some() && !pm(player, self.active) {
                    return vec![];
                }
                let n = cards.iter().filter(|&&c| vm(valid, c)).count();
                if n == 0 {
                    return vec![];
                }
                one(TriggerCtx { amount: n as i32, player: Some(self.active), ..TriggerCtx::default() })
            }
            (TrxMode::MilledOnce { player, valid }, Event::MillBatch { player: p, cards }) if pm(player, *p) => {
                let n = cards.iter().filter(|&&c| vm(valid, c)).count();
                if n == 0 {
                    return vec![];
                }
                one(TriggerCtx { player: Some(*p), amount: n as i32, ..TriggerCtx::default() })
            }
            (TrxMode::LifeLostAll { player, each }, Event::LifeLossBatch { losses }) => {
                let hit: Vec<&(PlayerId, i32)> = losses.iter().filter(|(p, n)| pm(player, *p) && each.map_or(true, |(c, x)| c.test(*n, x))).collect();
                if hit.is_empty() {
                    return vec![];
                }
                one(TriggerCtx { player: Some(hit[0].0), amount: hit.iter().map(|h| h.1).sum(), ..TriggerCtx::default() })
            }
            (TrxMode::TokenCreatedOnce { valid, only_first }, Event::TokenBatch { cards }) => {
                let n = cards.iter().filter(|&&c| vm(valid, c)).count();
                if n == 0 {
                    return vec![];
                }
                if only_first.is_some() {
                    // 本回合这位牌手之前产生过衍生物就不算
                    let owners: Vec<PlayerId> = cards.iter().map(|&c| self.obj(c).owner).filter(|&o| pm(only_first, o)).collect();
                    if owners.is_empty() {
                        return vec![];
                    }
                    // 这一批自己已经记进整回合的账（emit 先记账后触发）：同一位牌手有两条以上就是之前造过
                    let before = owners.iter().any(|o| self.mem.turn.token_batches.iter().filter(|p| *p == o).count() > 1);
                    if before {
                        return vec![];
                    }
                }
                one(TriggerCtx { amount: n as i32, ..TriggerCtx::default() })
            }
            (TrxMode::AttackerBlockedOnce { valid }, Event::BlockersDeclared { blocks, .. }) => {
                if blocks.iter().any(|(_, a)| vm(valid, *a)) {
                    one(TriggerCtx::default())
                } else {
                    vec![]
                }
            }
            (TrxMode::AttackerUnblockedOnce { attacking, defenders }, Event::AttackersUnblocked { attackers }) => {
                let hit = attackers.iter().any(|&a| pm(attacking, self.obj(a).controller) && self.defender_of(a).is_some_and(|d| pm(defenders, d)));
                if hit {
                    one(TriggerCtx { player: Some(self.active), ..TriggerCtx::default() })
                } else {
                    vec![]
                }
            }
            (TrxMode::BecomesTargetOnce { target, by, source: kinds }, Event::BecameTarget { target: t, controller, serial, source, .. }) => {
                if !tm(target, *t) || !pm(by, *controller) || kinds.as_ref().is_some_and(|k| !self.targeting_item_is(k, *serial, you, src)) {
                    return vec![];
                }
                // 同一项堆叠上的咒语或异能：前面已经有符合的就不再触发
                let earlier = self.events.iter().rev().take_while(|e| matches!(e, Event::BecameTarget { serial: s, .. } if s == serial));
                for e in earlier {
                    if let Event::BecameTarget { target: t2, controller: c2, .. } = e {
                        if tm(target, *t2) && pm(by, *c2) {
                            return vec![];
                        }
                    }
                }
                one(TriggerCtx { player: Some(*controller), new_card: Some(*source), stack_ref: *serial, target: Some(*t), ..TriggerCtx::default() })
            }
            (TrxMode::Fight { valid, once }, Event::Fought { a, b }) => {
                let hit: Vec<ObjectId> = [*a, *b].into_iter().filter(|&c| vm(valid, c)).collect();
                if hit.is_empty() {
                    return vec![];
                }
                if *once {
                    return one(TriggerCtx { card: Some(hit[0]), ..TriggerCtx::default() });
                }
                hit.into_iter().map(|c| TriggerCtx { card: Some(c), ..TriggerCtx::default() }).collect()
            }
            (TrxMode::ExcessDamage { target, combat, all: false }, Event::Damage { source, target: Target::Object(o), amount, combat: c }) => {
                let excess = self.trx_excess(*source, *o, *amount);
                if excess <= 0 || combat.is_some_and(|x| x != *c) || !vm(target, *o) {
                    return vec![];
                }
                one(TriggerCtx { card: Some(*source), new_card: Some(*o), amount: excess, target: Some(Target::Object(*o)), player: Some(self.obj(*o).controller), ..TriggerCtx::default() })
            }
            (TrxMode::ExcessDamage { target, combat, all: true }, Event::DamageBatch { hits }) => {
                let excess: i32 = hits
                    .iter()
                    .filter_map(|(s, t, n, c)| match t {
                        Target::Object(o) if combat.map_or(true, |x| x == *c) && vm(target, *o) => Some(self.trx_excess(*s, *o, *n)),
                        _ => None,
                    })
                    .filter(|&e| e > 0)
                    .sum();
                if excess <= 0 {
                    return vec![];
                }
                one(TriggerCtx { amount: excess, ..TriggerCtx::default() })
            }
            (TrxMode::CounterRemovedOnce { valid, kind }, Event::CountersRemoved { card, kind: k, amount }) if vm(valid, *card) && kind.as_ref().map_or(true, |x| x == k) => {
                one(TriggerCtx { card: Some(*card), amount: *amount, ..TriggerCtx::default() })
            }
            (TrxMode::PhaseOut { valid, self_only, all, other }, Event::PhasingOut { cards }) => {
                let hit: Vec<ObjectId> = cards.iter().copied().filter(|&c| vm(valid, c) && (!self_only || c == src) && (!other || c != src)).collect();
                if hit.is_empty() {
                    return vec![];
                }
                if *all {
                    return one(TriggerCtx { amount: hit.len() as i32, ..TriggerCtx::default() });
                }
                hit.into_iter().map(|c| TriggerCtx { card: Some(c), ..TriggerCtx::default() }).collect()
            }
            // 章节在最后一章触发后才会有足够的传奇指示物；结算完它才会被牺牲（714.4）
            (TrxMode::ManaAbilityResolves { source }, Event::ManaAbilityResolved { source: s, player, amount }) if vm(source, *s) => one(TriggerCtx { card: Some(*s), player: Some(*player), amount: *amount as i32, ..TriggerCtx::default() }),
            (TrxMode::LastChapterResolves { source }, Event::Resolved { source: s }) => {
                let o = self.obj(*s);
                let chapters = o.def.extra.chapters.len() as i32;
                let lore = o.counters.get(&CounterKind::Named("LORE".into())).copied().unwrap_or(0);
                if chapters == 0 || lore < chapters || !self.chars(*s).types.has_subtype("Saga") || self.chars(*s).abilities_removed || !vm(source, *s) {
                    return vec![];
                }
                one(TriggerCtx { card: Some(*s), player: Some(o.controller), ..TriggerCtx::default() })
            }
            (TrxMode::Milled { player, valid, all }, Event::MillBatch { player: p, cards }) if pm(player, *p) => {
                let hit: Vec<ObjectId> = cards.iter().copied().filter(|&c| vm(valid, c)).collect();
                if hit.is_empty() {
                    return vec![];
                }
                if *all {
                    return one(TriggerCtx { player: Some(*p), amount: hit.len() as i32, ..TriggerCtx::default() });
                }
                hit.into_iter().map(|c| TriggerCtx { card: Some(c), player: Some(*p), ..TriggerCtx::default() }).collect()
            }
            (TrxMode::Championed { card: vc, by: vb }, Event::Championed { card, by }) if vm(vc, *card) && vm(vb, *by) => {
                one(TriggerCtx { card: Some(*card), new_card: Some(*by), player: Some(self.obj(*by).controller), ..TriggerCtx::default() })
            }
            // 颜色看这次加的（事件带着加了哪几种）
            (TrxMode::ManaFromAbility { source, player, chosen_color }, Event::ManaAdded { player: p, colors }) if pm(player, *p) => {
                let Some(r) = self.resolving.as_ref() else { return vec![] };
                let color_ok = !*chosen_color || self.memory(src).and_then(|m| m.chosen_colors.first().copied()).is_some_and(|c| colors & (1 << c.index()) != 0);
                if r.item.is_spell() || !vm(source, r.item.source) || !color_ok {
                    return vec![];
                }
                one(TriggerCtx { card: Some(r.item.source), player: Some(*p), ..TriggerCtx::default() })
            }
            (TrxMode::SacrificedOnce { valid, player }, Event::SacrificeBatch { player: p, cards }) if pm(player, *p) && cards.iter().any(|&c| vm(valid, c)) => {
                one(TriggerCtx { player: Some(*p), amount: cards.iter().filter(|&&c| vm(valid, c)).count() as i32, ..TriggerCtx::default() })
            }
            (TrxMode::SeekAll { player }, Event::SoughtBatch { player: p, cards }) if pm(player, *p) => {
                one(TriggerCtx { player: Some(*p), remembered: cards.iter().map(|&c| Target::Object(c)).collect(), ..TriggerCtx::default() })
            }
            (TrxMode::GameStarted, Event::GameStarted) => one(TriggerCtx { player: Some(you), ..TriggerCtx::default() }),
            (TrxMode::BlockersDeclared, Event::BlockersDeclared { player, .. }) => one(TriggerCtx { player: Some(*player), ..TriggerCtx::default() }),
            (TrxMode::Mechanic { what, card, player, first, other }, Event::Mechanic { what: w, player: p, card: c, amount }) if what == w => {
                if card.is_some() && !c.is_some_and(|c| vm(card, c)) || !pm(player, *p) {
                    return vec![];
                }
                // 征召：被征召的那个生物（TriggeredEnlisted 指它，ValidEnlisted$ 筛它）
                let enlisted = match what {
                    crate::card::trigger::modes::Mechanic::Enlisted => c.and_then(|a| self.kw.enlisted_with.get(&a).copied()),
                    // 驻站：这一次横置的那个生物（seat/effects.rs 逐只发）
                    crate::card::trigger::modes::Mechanic::Stationed => self.kw.stationed_by,
                    _ => None,
                };
                if other.is_some() && !enlisted.is_some_and(|e| vm(other, e)) {
                    return vec![];
                }
                if let Some(e) = enlisted {
                    if !(*first && self.mem.turn.mechanics.iter().filter(|(w2, c2)| w2 == w && c2 == c).count() > 1) {
                        return one(TriggerCtx { card: *c, player: Some(*p), amount: *amount, target: Some(Target::Object(e)), ..TriggerCtx::default() });
                    }
                }
                // 同上：这一次自己已经记账，有两条以上才是之前做过
                if *first && self.mem.turn.mechanics.iter().filter(|(w2, c2)| w2 == w && c2 == c).count() > 1 {
                    return vec![];
                }
                one(TriggerCtx { card: *c, player: Some(*p), amount: *amount, ..TriggerCtx::default() })
            }
            (TrxMode::DamagePreventedOnce { target }, Event::DamagePrevented { source, target: t, amount }) if tm(target, *t) => {
                let player = if let Target::Player(p) = t { Some(*p) } else { None };
                one(TriggerCtx { card: Some(*source), target: Some(*t), player, amount: *amount, ..TriggerCtx::default() })
            }
            _ => vec![],
        }
    }

    /// `source` 对这个生物（刚受了 n 点伤害）造成的超量伤害（120.4a）：来源有死触时致命伤害只要 1 点（702.2c）。
    pub(crate) fn trx_excess(&self, source: ObjectId, o: ObjectId, n: i32) -> i32 {
        if !self.chars(o).types.has(CardType::Creature) {
            return 0;
        }
        // 感染、凋零的来源对生物的伤害变成 -1/-1 指示物，不记伤害（702.80、702.90）：
        // 受伤前的伤害就是现在记的，防御力要加回这次放的指示物
        let as_counters = self.has_keyword(source, &crate::card::Keyword::Infect) || self.has_keyword(source, &crate::card::Keyword::Wither);
        let t = self.chars(o).toughness.unwrap_or(0) + if as_counters { n } else { 0 };
        let before = if as_counters { self.obj(o).damage } else { self.obj(o).damage - n };
        let lethal = if before >= t {
            0
        } else if self.has_keyword(source, &crate::card::Keyword::Deathtouch) {
            1
        } else {
            t - before
        };
        (n - lethal).max(0)
    }
}
