//! 触发式异能（603）：事件发生时收集，下一次有人要拿优先权之前按 APNAP 放上堆叠。

pub(crate) mod cause;
pub(crate) mod combat_state;
pub(crate) mod modes;
pub(crate) mod params;


use std::sync::Arc;

use crate::card::ability::{Amount, Condition, Effect, Node};
use crate::card::filter::valid::ValidExpr;
use crate::card::{Ability, CardType, Defined, Keyword, TriggerMode, Who};
use crate::decision::{Decision, Purpose};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, PendingTrigger, Placing, StackItem, Target, TriggerCtx, Zone};

impl Game {
    /// 这件事触发了哪些异能。离场类触发「回头看」（603.10）：用离场前的样子判断。
    pub(crate) fn collect_triggers(&mut self, ev: &Event) {
        self.collect_triggers_in(ev, None);
    }

    /// 只收 `only` 这一个来源被 `ev` 触发的异能（同时进场的后进者补看先进者的进场，crate::pipeline）。
    pub(crate) fn collect_triggers_of(&mut self, ev: &Event, only: ObjectId) {
        self.collect_triggers_in(ev, Some(only));
    }

    /// 同批进场整批进完：当时没过插入式条件的进场触发再判一次（603.6a）。
    /// 六块山脉一起进场，前五块的进场事件发出来时后面几块还不在战场上，瓦拉库「至少五个其他山脉」只有最后一块过得了
    pub(crate) fn recheck_entry_triggers(&mut self, rechecks: Vec<(Event, ObjectId, usize)>) {
        for (ev, src, ti) in rechecks {
            self.tail.recheck_only = Some(ti);
            self.collect_triggers_of(&ev, src);
            self.tail.recheck_only = None;
        }
    }

    /// 同批进场整批进完：当时过了插入式条件、现在不成立的进场触发撤掉（603.6a、603.4）。
    /// 殉道者之魂和一块横置进场的地同批进场，它先挪上来时那块地还没到，「若你没有操控横置的地」当时成立
    pub(crate) fn drop_entry_triggers_now_false(&mut self, passed: Vec<(ObjectId, usize, Option<ObjectId>, Condition)>) {
        if passed.is_empty() {
            return;
        }
        let pending = std::mem::take(&mut self.pending_triggers);
        let kept = pending
            .into_iter()
            .filter(|pt| {
                let ti = pt.ctx.more.as_ref().and_then(|m| m.trigger_index);
                passed.iter().filter(|(src, i, card, _)| *src == pt.source && Some(*i) == ti && *card == pt.ctx.card).all(|(src, _, _, c)| {
                    let o = self.obj(*src);
                    self.condition_at(c, *src, o.controller, o.kicked, o.x, &pt.ctx)
                })
            })
            .collect();
        self.pending_triggers = kept;
    }

    /// 这件进场事件属于还没进完的一批（crate::effects::extra 的 entry_frames）
    fn entering_in_open_batch(&self, ev: &Event) -> bool {
        matches!(ev, Event::ZoneChanged { to, to_zone: Zone::Battlefield, .. } if self.tail.entry_frames.last().is_some_and(|f| f.contains(to)))
    }

    fn collect_triggers_in(&mut self, ev: &Event, only: Option<ObjectId>) {
        let recheck = self.tail.recheck_only;
        let in_batch = recheck.is_none() && self.entering_in_open_batch(ev);
        let mut sources: Vec<ObjectId> = self.ability_sources();
        // 这件事里离开战场的对象（单张离场；「一张或数张……」的成批事件里离场的每一张）
        let left_here: Vec<ObjectId> = match ev {
            Event::ZoneChanged { from, from_zone: Zone::Battlefield, .. } => vec![*from],
            Event::ZoneBatch { moves } => moves.iter().filter(|m| m.2 == Zone::Battlefield).map(|m| m.0).collect(),
            // 牺牲、消灭是挪完区才发的：被牺牲的自己也回头看（普罗烽斯的试炼「当你牺牲此灵气时」）
            Event::Sacrificed { card, .. } | Event::Destroyed { card, .. } => vec![*card],
            // 榨取就是那次牺牲（702.110b）：被榨取掉的那个牺牲前还在场，它自己的「每当……榨取生物时」照样触发
            // （上校被别的传奇生物榨取掉，全队照样加指示物）
            Event::Exploited { card, .. } => vec![*card],
            _ => vec![],
        };
        let leaves_bf = !left_here.is_empty();
        if leaves_bf {
            // 离场的自己也回头看：柯塔摩斯被闪现放逐，「一张或数张牌从战场进放逐区」照样触发
            for &from in &left_here {
                if !sources.contains(&from) {
                    sources.push(from);
                }
            }
            // 同一次动作里先离场的永久物也回头看（603.10a）：艾维欣和熊一起被消灭，
            // 熊的离场事件发出来时艾维欣已经换了区，它「另一个生物死去」那半句也要触发
            for id in self.left_battlefield_this_action() {
                if !sources.contains(&id) {
                    sources.push(id);
                }
            }
        }
        // 利用了自己（牺牲的就是有利用异能的那个）：「当它利用一个生物时」照样触发（回头看）
        if let Event::Exploited { source, .. } = ev {
            if !sources.contains(source) {
                sources.push(*source);
            }
        }
        // 命令区里起作用的（先锋化身已在上面；显赫的指挥官）
        sources.extend(self.seat_trigger_sources());
        // 「在那张时空上引发混沌」：翻出来的那张没面朝上，单给它收这一次（crate::seat::planechase）
        if let Event::ChaosEnsued { plane: Some(x), .. } = ev {
            if !sources.contains(x) {
                sources.push(*x);
            }
        }
        // 在坟场、手里起作用的触发。离场事件回头看（603.10a）：同一次动作里刚离开战场的牌事件之前还在战场上，
        // 它在坟场才有的触发那时不存在：聚骨场祸害自己死、或和别的龙一起死，都不触发
        for p in &self.players {
            for &id in p.graveyard.iter().chain(p.hand.iter()).chain(p.exile.iter()) {
                if leaves_bf && self.just_left_battlefield(id) {
                    continue;
                }
                // 在这个区起作用的触发（「从任何地方进坟场」既在战场也在坟场起作用）
                let here = self.obj(id).zone;
                // 获得的触发也算（先知阿兰多给放逐的牌「移去最后一个计时指示物时」）
                let granted_here = || self.chars(id).granted.iter().any(|g| matches!(g, crate::card::activated::Granted::Trigger(t) if t.zones.contains(&here)));
                if self.obj(id).def.triggers.iter().any(|t| t.zones.contains(&here)) || granted_here() {
                    sources.push(id);
                }
            }
        }
        // 牌库里起作用的触发只认阶段、步骤开始（「在你的维持开始时，如果它在你的牌库里」）
        if let Event::StepBegan { .. } = ev {
            for p in &self.players {
                sources.extend(p.library.iter().copied().filter(|&id| self.obj(id).def.triggers.iter().any(|t| t.zones.contains(&Zone::Library))));
            }
        }
        // 堆叠上的咒语自己的触发（「当你施放此咒语时」），获得的也算（永久获得的施放触发，炼金）
        for id in self.stack.iter().filter_map(|s| s.card) {
            let granted = || self.chars(id).granted.iter().any(|g| matches!(g, crate::card::activated::Granted::Trigger(t) if t.zones.contains(&Zone::Stack)));
            if !sources.contains(&id) && (self.obj(id).def.triggers.iter().any(|t| t.zones.contains(&Zone::Stack)) || granted()) {
                sources.push(id);
            }
        }
        if let Some(only) = only {
            sources.retain(|&s| s == only);
        }
        let mut found = Vec::new();
        let mut fired: Vec<(ObjectId, usize)> = Vec::new();
        let mut retry: Vec<(ObjectId, usize)> = Vec::new();
        let mut passed: Vec<(ObjectId, usize, Option<ObjectId>, Condition)> = Vec::new();
        let mut noted = Vec::new();
        // 不走触发定义的触发（勇武、关键字、章节、刚进场获得的），最后一起过 trx_side_triggers
        let mut side: Vec<PendingTrigger> = Vec::new();
        let mut immediate: Vec<PendingTrigger> = Vec::new();
        let kw_sources = sources.clone();
        for src in sources {
            let o = self.obj(src);
            // 失去了异能：卡面的触发不再起作用，此后获得的照样有（613.7 按时间戳，获得的列表第 6 层已按此算好）
            let printed_off = self.chars(src).abilities_removed;
            // 离场对象按它原来所在的区（战场）算
            let zone = if o.zone == Zone::Gone { Zone::Battlefield } else { o.zone };
            // 卡面的触发，加上第 6 层获得的触发
            let granted: Vec<crate::card::TriggerDef> = self
                .chars(src)
                .granted
                .iter()
                .filter_map(|g| match g {
                    crate::card::activated::Granted::Trigger(t) => Some(t.clone()),
                    _ => None,
                })
                .collect();
            for (ti, t) in o.def.triggers.iter().chain(granted.iter()).enumerate() {
                if (printed_off && ti < o.def.triggers.len()) || !t.zones.contains(&zone) || recheck.is_some_and(|r| r != ti) || self.stx_trigger_disabled(src, &t.mode, ev) {
                    continue;
                }
                for mut ctx in self.trigger_matches(&t.mode, ev, src, o.controller) {
                    self.fill_cause(ev, &mut ctx);
                    ctx.more_mut().trigger_index = Some(ti);
                    // 被赋予的触发：记下赋予它的宿主（结算时 OriginalHost 指它，哪怕那时已不再赋予）
                    if let Some(gi) = ti.checked_sub(o.def.triggers.len()) {
                        if ctx.cost_host.is_none() {
                            let nth = granted[..gi].iter().filter(|x| **x == granted[gi]).count();
                            ctx.cost_host = self.trigger_grant_host(src, &granted[gi], nth);
                        }
                    }
                    // 插入式条件与每回合次数（603.4）
                    if !self.trigger_ext_ok(src, ti, t, &ctx, &fired, ev) {
                        // 同批还没进完：整批进完再判一次（recheck_entry_triggers）
                        if in_batch && t.ext.condition.is_some() {
                            retry.push((src, ti));
                        }
                        continue;
                    }
                    fired.push((src, ti));
                    if in_batch && !t.ext.immediate {
                        if let Some(c) = &t.ext.condition {
                            passed.push((src, ti, ctx.card, c.clone()));
                        }
                    }
                    // 每触发一次记一笔「异能触发了」，多触发的那几次也各记一笔（crate::triggers::modes）
                    let note = self.trx_triggered_note(src, &t.mode, ev);
                    noted.extend(note.clone());
                    // 「进场触发多触发一次」
                    // 触发由别人操控（`TriggerController$`，crate::triggers::params）
                    let controller = self.trx_trigger_controller(t, &ctx).unwrap_or(o.controller);
                    // 「一个或多个……进场」的成批触发同样多触发：只看这条触发数进去的那几张
                    if matches!(t.mode, TriggerMode::ChangesZone { .. } | TriggerMode::ChangesZoneAll { .. }) && matches!(zone, Zone::Battlefield | Zone::Command) {
                        for _ in 0..self.extra_trigger_times_in(src, ev, if matches!(t.mode, TriggerMode::ChangesZoneAll { .. }) { &ctx.remembered } else { &[] }) {
                            found.push(PendingTrigger { source: src, controller, ability: Arc::new(t.ability.clone()), optional: t.optional, ctx: ctx.clone() });
                            noted.extend(note.clone());
                        }
                    }
                    // 一般形式的「多触发一次」（crate::statics）
                    // `Static$` 立即生效的触发里，只有触发式法术力异能是真的触发式异能（605.1b：只是不用堆叠），照样多触发；
                    // 其余是脚本拿触发记账（清记号、存数），不重跑
                    if !t.ext.immediate || t.is_mana_trigger() {
                        for _ in 0..self.stx_extra_triggers(src, &t.mode, &ctx, ev) {
                            let more = PendingTrigger { source: src, controller, ability: Arc::new(t.ability.clone()), optional: t.optional, ctx: ctx.clone() };
                            if t.ext.immediate {
                                immediate.push(more);
                            } else {
                                found.push(more);
                            }
                            noted.extend(note.clone());
                        }
                    }
                    let pt = PendingTrigger { source: src, controller, ability: Arc::new(t.ability.clone()), optional: t.optional, ctx };
                    // 法术力触发一类立即生效，不用堆叠
                    if t.ext.immediate {
                        immediate.push(pt);
                    } else {
                        found.push(pt);
                    }
                }
            }
            // 勇武（702.108）：你施放非生物咒语时 +1/+1；有几份勇武就各自触发一次（702.108b，生机贤者鲁瑞杂尔）
            if o.zone == Zone::Battlefield {
                if let Event::SpellCast { player, card, .. } = ev {
                    if *player == o.controller && !self.chars(*card).is(CardType::Creature) {
                        for _ in 0..self.chars(src).count(&Keyword::Prowess) {
                            let mut ctx = TriggerCtx::default();
                            ctx.more_mut().keyword = Some(Keyword::Prowess);
                            side.push(PendingTrigger { source: src, controller: o.controller, ability: Arc::new(prowess()), optional: false, ctx });
                        }
                    }
                }
            }
        }
        if let Some(f) = self.tail.entry_rechecks.last_mut() {
            for (src, ti) in retry {
                if !f.iter().any(|(e, s, i)| e == ev && *s == src && *i == ti) {
                    f.push((ev.clone(), src, ti));
                }
            }
        }
        if let Some(f) = self.tail.entry_passed.last_mut() {
            f.extend(passed);
        }
        self.trx.batch.triggered.extend(noted);
        self.trx_note_fired(&fired);
        for k in fired {
            *self.kw.trigger_counts.entry(k).or_insert(0) += 1;
        }
        let side_from = found.len();
        found.extend(side);
        if recheck.is_none() {
            let kw_from = found.len();
            self.collect_keyword_triggers(ev, &kw_sources, &mut found);
            // 关键字的换区触发也受「进场（死去）不会让异能触发」管（迟钝法球挡呼魂的牺牲）
            if matches!(ev, Event::ZoneChanged { .. }) {
                let kw: Vec<_> = found.drain(kw_from..).filter(|t| !self.stx_zone_trigger_disabled(t.source, ev)).collect();
                found.extend(kw);
            }
        }
        // 不按来源分的这几类，补看时已在原事件里收过
        if only.is_none() {
            found.extend(self.form_triggers(ev));
            // 刚进场的永久物还没套上持续效果赋予的触发（crate::casting::variable_costs）
            found.extend(self.granted_entering_triggers(ev));
        }
        self.trx_side_triggers(ev, side_from, &mut found);
        self.pending_triggers.extend(found);
        for t in immediate {
            // 要问人的（选颜色、「你可以」）不能停在事件中途，排到手头的事做完马上问（crate::replacement::ask）
            if t.optional || t.ability.needs_decisions() {
                self.trx.deferred.push(crate::replacement::ask::Deferred { source: t.source, index: None, optional: t.optional, controller: t.controller, ability: t.ability, ctx: t.ctx });
            } else {
                self.exec_sync(&t.ability, t.source, t.controller, t.ctx);
            }
        }
    }

    /// 触发式异能的 X：「每当施放咒语」指那个咒语付的 X（斑斓模范札煞拉），反身触发指触发它的那一项的 X（幻境保卫者）；
    /// 别的触发指来源自己的（107.3k）。放上堆叠和选目标（「法术力值为 X 的目标牌」）都看它。
    pub(crate) fn trigger_x(&self, ctx: &TriggerCtx, source: ObjectId) -> u32 {
        ctx.more.as_ref().and_then(|m| m.cast_x).unwrap_or(self.obj(source).x)
    }

    /// 「施放咒语」触发的上下文：带上那个咒语付的 X 与堆叠编号。
    pub(crate) fn spell_cast_ctx(&self, card: ObjectId, player: PlayerId) -> TriggerCtx {
        let item = self.stack.iter().rev().find(|s| s.card == Some(card));
        let stack_ref = item.map_or(0, |s| s.ctx.serial);
        let targets = item.map_or_else(Vec::new, |s| s.targets.iter().flatten().copied().collect());
        let mut ctx = TriggerCtx { card: Some(card), player: Some(player), stack_ref, ..TriggerCtx::default() };
        let more = ctx.more_mut();
        more.cast_x = Some(self.obj(card).x);
        // 「获得那个生物的操控权」：触发它的咒语指定的那些目标（TriggeredTargets）
        more.targets = targets;
        ctx
    }

    fn vmatch(&self, v: &Option<ValidExpr>, id: ObjectId, src: ObjectId, you: PlayerId) -> bool {
        v.as_ref().map_or(true, |v| self.card_matches(v, id, src, you))
    }

    fn pmatch(&self, v: &Option<ValidExpr>, p: PlayerId, you: PlayerId, src: ObjectId) -> bool {
        v.as_ref().map_or(true, |v| self.player_matches_from(v, p, you, Some(src)))
    }

    /// 施放的这张牌是从哪个区移上堆叠的（601.2a）。施放复制品不是移牌，没有来处。
    /// 各条施放路径都经 `move_card_raw`：旧编号离开的区记在 `left_from`，比各路径自己记的 `cast_from` 全。
    pub(crate) fn cast_origin(&self, card: ObjectId) -> Option<Zone> {
        let o = self.obj(card);
        o.moved_from.and_then(|old| self.track.left_from.get(&old).copied()).or(o.ext.cast_from).filter(|_| !o.token)
    }

    /// 匹配就返回每次触发的上下文（一件事可能触发好几次：每个进攻者各一次）。
    pub(crate) fn trigger_matches(&self, mode: &TriggerMode, ev: &Event, src: ObjectId, you: PlayerId) -> Vec<TriggerCtx> {
        let one = |ctx: TriggerCtx| vec![ctx];
        match (mode, ev) {
            (TriggerMode::ChangesZone { origin, destination, valid }, Event::ZoneChanged { from, to, from_zone, to_zone, .. }) => {
                if crate::triggers::within_one_zone(*from_zone, *to_zone) || origin.as_ref().is_some_and(|z| !z.contains(from_zone)) || destination.as_ref().is_some_and(|z| !z.contains(to_zone)) {
                    return vec![];
                }
                let subject = if *from_zone == Zone::Battlefield { *from } else { *to };
                if !self.vmatch(valid, subject, src, you) {
                    return vec![];
                }
                // 从牌库、手里出来的：旧对象没什么可回头看的，「触发它的牌」就是新区里那张（梦生阿米巴把自己从坟场放进战场）
                let card = if *to_zone == Zone::Battlefield || matches!(from_zone, Zone::Library | Zone::Hand) { *to } else { *from };
                one(TriggerCtx { card: Some(card), new_card: Some(*to), player: Some(self.obj(*from).controller), ..TriggerCtx::default() })
            }
            // 施放＝把牌移到堆叠上（601.2a）：明写「进堆叠」的换区触发看它；不限去处的「离开坟场／手」也看它
            // （Muldrotha 从坟场施放，Teval「牌离开你的坟场」、Syr Konrad「生物牌离开你的坟场」都该触发）
            (TriggerMode::ChangesZone { origin, destination, valid }, Event::SpellCast { player, card, .. })
                if destination.as_ref().map_or(origin.is_some() && self.cast_origin(*card).is_some(), |d| d.contains(&Zone::Stack)) =>
            {
                let from = self.cast_origin(*card).unwrap_or(Zone::Hand);
                if origin.as_ref().is_some_and(|z| !z.contains(&from)) || !self.vmatch(valid, *card, src, you) {
                    return vec![];
                }
                one(TriggerCtx { card: Some(*card), new_card: Some(*card), player: Some(*player), ..TriggerCtx::default() })
            }
            (TriggerMode::Phase { steps, player }, Event::StepBegan { step, active, .. }) => {
                // 队伍共用回合：「你的维持」对队友也算（810.6）
                let team = if *active == self.active { self.turn_team() } else { vec![*active] };
                match team.into_iter().find(|&p| self.pmatch(player, p, you, src)) {
                    Some(p) if steps.contains(step) => one(TriggerCtx { player: Some(p), ..TriggerCtx::default() }),
                    _ => vec![],
                }
            }
            (TriggerMode::Attacks { valid }, Event::AttackersDeclared { attackers }) => attackers
                .iter()
                .filter(|(a, _)| self.vmatch(valid, *a, src, you))
                .map(|(a, d)| TriggerCtx { card: Some(*a), player: Some(self.defending_player(*d)), attacker: Some(*a), ..TriggerCtx::default() })
                .collect(),
            (TriggerMode::AttackersDeclared { player }, Event::AttackersDeclared { attackers }) => {
                if attackers.is_empty() {
                    return vec![];
                }
                self.attack_groups(attackers, player.is_some())
                    .into_iter()
                    .filter(|(p, _)| self.pmatch(player, *p, you, src))
                    .map(|(p, group)| {
                        // 记下这批进攻者（`TriggerObjectsAttackers$…` 要数）
                        let remembered = group.iter().map(|(a, _)| Target::Object(*a)).collect();
                        TriggerCtx { player: Some(p), amount: group.len() as i32, remembered, ..TriggerCtx::default() }
                    })
                    .collect()
            }
            (TriggerMode::Blocks { valid }, Event::BlockersDeclared { blocks, .. }) => {
                let mut seen = Vec::new();
                blocks
                    .iter()
                    .filter(|(b, _)| {
                        let fresh = !seen.contains(b);
                        seen.push(*b);
                        fresh && self.vmatch(valid, *b, src, you)
                    })
                    .map(|(b, a)| TriggerCtx { card: Some(*b), new_card: Some(*a), blocker: Some(*b), attacker: Some(*a), ..TriggerCtx::default() })
                    .collect()
            }
            (TriggerMode::AttackerBlocked { valid }, Event::BlockersDeclared { blocks, .. }) => {
                let mut seen = Vec::new();
                blocks
                    .iter()
                    .filter(|(_, a)| {
                        let fresh = !seen.contains(a);
                        seen.push(*a);
                        fresh && self.vmatch(valid, *a, src, you)
                    })
                    .map(|(b, a)| TriggerCtx { card: Some(*a), attacker: Some(*a), blocker: Some(*b), ..TriggerCtx::default() })
                    .collect()
            }
            (TriggerMode::SpellCast { valid, activator, .. }, Event::SpellCast { player, card, .. }) => {
                let _g = crate::track::TriggerMatchPlayerGuard::enter(src, *player);
                if self.vmatch(valid, *card, src, you) && self.pmatch(activator, *player, you, src) {
                    one(self.spell_cast_ctx(*card, *player))
                } else {
                    vec![]
                }
            }
            // 「施放或复制」：复制出来的咒语也算（707.10：复制品不是施放的，但 Magecraft 这类明写了复制）
            (TriggerMode::SpellCast { valid, activator, or_copy: true }, Event::SpellCopied { player, card }) => {
                let _g = crate::track::TriggerMatchPlayerGuard::enter(src, *player);
                if self.vmatch(valid, *card, src, you) && self.pmatch(activator, *player, you, src) {
                    one(self.spell_cast_ctx(*card, *player))
                } else {
                    vec![]
                }
            }
            (TriggerMode::DamageDone { source, target, combat }, Event::Damage { source: s, target: t, amount, combat: c }) => {
                if combat.is_some_and(|x| x != *c) || !self.vmatch(source, *s, src, you) {
                    return vec![];
                }
                if let Some(v) = target {
                    if !self.target_matches(v, *t, src, you) {
                        return vec![];
                    }
                }
                let player = match t {
                    Target::Player(p) => Some(*p),
                    Target::Object(_) => None,
                };
                one(TriggerCtx { card: Some(*s), player, amount: *amount, target: Some(*t), ..TriggerCtx::default() })
            }
            (TriggerMode::Drawn { valid }, Event::Drew { player, card }) => {
                if self.vmatch(valid, *card, src, you) {
                    one(TriggerCtx { card: Some(*card), player: Some(*player), ..TriggerCtx::default() })
                } else {
                    vec![]
                }
            }
            (TriggerMode::LifeGained { player }, Event::LifeChanged { player: p, delta, .. }) if *delta > 0 => {
                if self.pmatch(player, *p, you, src) {
                    one(TriggerCtx { player: Some(*p), amount: *delta, ..TriggerCtx::default() })
                } else {
                    vec![]
                }
            }
            (TriggerMode::Discarded { valid }, Event::Discarded { player, card }) => {
                if self.vmatch(valid, *card, src, you) {
                    one(TriggerCtx { card: Some(*card), player: Some(*player), ..TriggerCtx::default() })
                } else {
                    vec![]
                }
            }
            (TriggerMode::Form(f), ev) => self.form_trigger_matches(f, ev, src, you),
            (TriggerMode::Tail(t), ev) => self.tail_trigger_matches(t, ev, src, you),
            (TriggerMode::Seat(_), ev) => self.seat_trigger_matches(mode, ev, src, you),
            (TriggerMode::Trx(t), ev) => self.trx_trigger_matches(t, ev, src, you),
            _ => self.kw_trigger_matches(mode, ev, src, you),
        }
    }

    /// 把等着的触发放上堆叠：主动牌手的先放（最后结算），同一牌手的按发生顺序（603.3b；自选顺序以后做成问题）。
    /// 要选目标就停下来问；没有合法目标的触发直接移除（603.3d）。
    pub(crate) fn place_triggers(&mut self) {
        loop {
            if self.placing.is_none() {
                if self.pending_triggers.is_empty() {
                    return;
                }
                // 顺序由 order 模块定：APNAP，同一牌手的由他排（603.3b）
                if let Some(d) = self.ask_trigger_order() {
                    self.awaiting = Some(d);
                    return;
                }
                let next = self.next_trigger_index().expect("有待放的触发");
                let trigger = self.take_trigger(next);
                self.placing = Some(Placing { trigger, targets: vec![] });
            }
            // 模式触发先选模式（效果长尾，crate::effects::extra）
            match self.tail_trigger_modes() {
                crate::effects::extra::ModeStep::Proceed => {}
                crate::effects::extra::ModeStep::Drop => {
                    self.placing = None;
                    continue;
                }
                crate::effects::extra::ModeStep::Ask(d) => {
                    self.awaiting = Some(d);
                    return;
                }
            }
            let placing = self.placing.as_ref().unwrap();
            let slot_index = placing.targets.len();
            let ab = placing.trigger.ability.clone();
            if let Some(slot) = ab.slots.get(slot_index) {
                let (src, ctl) = (placing.trigger.source, placing.trigger.controller);
                let options = {
                    let _aiming = crate::track::TargetingAbilityGuard::enter(src, false);
                    self.legal_targets(slot, src, ctl)
                };
                // 目标的附加限制（「那位牌手操控的目标生物」，效果长尾）
                let options = self.tail_filter_targets(&ab, slot_index, options, src, ctl, &placing.trigger.ctx, &placing.targets);
                // 「另一个目标」（TargetUnique$）：前面目标位选过的不能再选
                let options: Vec<Target> = if slot.count.as_ref().is_some_and(|c| c.unique) {
                    options.into_iter().filter(|t| !placing.targets.iter().flatten().any(|u| u == t)).collect()
                } else {
                    options
                };
                let (min, max) = self.slot_bounds(slot, src, ctl, None);
                let mut max = max.min(options.len());
                if let Some(cap) = self.fxp_divided_cap(&ab, slot_index, src, ctl, &placing.trigger.ctx) {
                    max = max.min(cap);
                }
                // 合法目标凑不够卡面要的个数：没有合法目标，触发移除（603.3d）。要在下面把 min 压到 max 以前判：
                // max 已被候选数压过，一个候选都没有时 min 跟着成了 0，誓约这类「目标对手」没人可指也照样上了堆叠
                if options.len() < min {
                    self.placing = None;
                    continue;
                }
                let min = min.min(max);
                // 凑不出合卡面搭配要求的一组（龙女狐面「由不同牌手操控的两个生物」而别的生物全归一位牌手）也算没有合法目标（603.3d）
                let shaped = min == 0 || Game::shaped_pick(&options, min, |ts| self.slot_shape_ok(slot, ts)).is_some();
                if options.len() < min || (min > 0 && options.is_empty()) || !shaped {
                    self.placing = None;
                    continue;
                }
                if options.len() == min && min == max && self.slot_shape_ok(slot, &options) {
                    self.placing.as_mut().unwrap().targets.push(options);
                    continue;
                }
                // 由别的牌手选、随机选（card::fxp）
                let (asker, auto) = self.fxp_trigger_pick(&ab, slot_index, &options, max, src, ctl);
                if let Some(ts) = auto {
                    self.placing.as_mut().unwrap().targets.push(ts);
                    continue;
                }
                let ctl = asker;
                self.awaiting = Some(Decision::PickTargets { player: ctl, source: Some(src), purpose: Purpose::TriggerTargets, options, min, max });
                return;
            }
            let p = self.placing.take().unwrap();
            let t = p.trigger;
            let (t_ability, t_slots) = (t.ability.clone(), t.ability.slots.len());
            self.emit(Event::TriggerPut { player: t.controller, source: t.source });
            let x = self.trigger_x(&t.ctx, t.source);
            let kicked = self.obj(t.source).kicked;
            let serial = self.next_timestamp();
            let targets = p.targets.clone();
            let mut ctx = TriggerCtx { serial, ..t.ctx };
            ctx.more_mut().triggered = true;
            self.stack.push(StackItem {
                card: None,
                source: t.source,
                controller: t.controller,
                ability: Some(t.ability),
                targets: p.targets,
                x,
                kicked,
                ctx,
                optional: t.optional,
            });
            self.trx_link_triggered();
            // 随机选的目标：「成为目标」记成随机的（triggers::cause）
            let random = (0..t_slots).any(|i| Game::fxp_rules(&t_ability, i).any(|r| matches!(r, crate::card::effects::params::TargetRuleKind::Random)));
            self.trx.random += random as u32;
            self.note_targets(t.controller, t.source, serial, false, &targets);
            self.trx.random -= random as u32;
            // 603.3d / 601.2d：带分配伤害／防止伤害的触发异能在放上堆叠时就分配好
            self.fxp_divide_now(serial);
            if self.mid_halted() {
                return;
            }
        }
    }

    /// 正在给「你可以……」的触发选目标：这时可以直接说不用（答 `Action::Pass`），触发不放上堆叠。
    /// 等于放上去、结算时答否，省掉「先随便指一个再说不要」那两下；目标由别人选的不算。
    pub fn trigger_declinable(&self) -> bool {
        self.resolving.is_none()
            && self.mid_question().is_none()
            && self.placing.as_ref().is_some_and(|p| {
                p.trigger.optional && matches!(&self.awaiting, Some(Decision::PickTargets { player, purpose: Purpose::TriggerTargets, .. }) if *player == p.trigger.controller)
            })
    }

    /// 形状已由 check_answer 查过；这里再查卡面的搭配要求（每位牌手一个……）。
    pub(crate) fn answer_trigger_targets(&mut self, targets: Vec<Target>) -> Result<(), crate::decision::EngineError> {
        let placing = self.placing.as_ref().expect("正在放触发");
        if let Some(slot) = placing.trigger.ability.slots.get(placing.targets.len()) {
            self.check_slot_shape(slot, &targets)?;
        }
        let (ab, i, src, ctl) = (placing.trigger.ability.clone(), placing.targets.len(), placing.trigger.source, placing.trigger.controller);
        if !self.fxp_slot_ok(&ab, i, &targets, src, ctl, None) {
            return Err(crate::decision::EngineError::Illegal("这组目标不合卡面的要求（总值、共同类别……）".into()));
        }
        self.placing.as_mut().expect("正在放触发").targets.push(targets);
        Ok(())
    }
}

fn prowess() -> Ability {
    Ability {
        slots: vec![],
        nodes: vec![Node {
            effect: Effect::Pump { power: Amount::Fixed(1), toughness: Amount::Fixed(1), keywords: vec![], who: Who::Defined(Defined::Itself), permanent: false },
            condition: None,
            optional: false,
        }],
        modes: None,
    }
}

/// 牌在同一个区里挪位置（预知后放回牌库底、刺探留在顶上）不是换区（400.1）：换区触发一律不看。
/// 牌库、手、坟场、放逐区都只会是主人自己的那一个，同名区就是同一个区；战场和堆叠不在这里算。
pub(crate) fn within_one_zone(from: Zone, to: Zone) -> bool {
    from == to && matches!(from, Zone::Library | Zone::Hand | Zone::Graveyard | Zone::Exile)
}
