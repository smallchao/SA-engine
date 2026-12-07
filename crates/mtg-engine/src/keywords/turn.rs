//! 关键字挂在回合结构与事件管线上的部分：重置步骤、进场带指示物、离场改放逐、伤害改指示物、毒性。

use crate::card::{CardType, CounterKind, Keyword};
use crate::decision::{Decision, Opt, Purpose};
use crate::ids::{ObjectId, PlayerId};
use crate::keywords::ObjExt;
use crate::state::{Game, Target, Zone};

impl Game {
    /// 重置步骤（502.3）：不重置的留着；「你可以选择不重置」的问操控者。
    pub(crate) fn untap_step(&mut self, active: PlayerId) {
        // 相位（502.1）：有相位的相位离开、之前离开的相位回来，两件事同时发生
        let phasing = self.phasing_out_candidates(active);
        self.tail_phase_in_step(active, &phasing);
        let mut ask = Vec::new();
        // 「最多重置 n 个……」（冬之宝珠，crate::casting::variable_costs）：受限的先留着，下面问重置哪些
        let limits = self.untap_limits(active);
        let mut held = Vec::new();
        // 「选一种类别、只重置那一类」（Storage Matrix）：先留着，下面问选哪类
        let only_types: Option<Vec<CardType>> = self.player_keywords(active).into_iter().find_map(|k| match k {
            Keyword::OnlyUntapChosen(t) => Some(t),
            _ => None,
        });
        let mut by_type = Vec::new();
        // 「在你的下一个重置步骤、重置你的永久物时把它移回手上」
        let back: Vec<ObjectId> = self.battlefield.iter().copied().filter(|&id| self.obj(id).controller == active && self.chars(id).has(&Keyword::ReturnAtNextUntap)).collect();
        for id in back {
            self.move_object(id, Zone::Hand, crate::pipeline::MoveOpts::default());
        }
        for id in self.battlefield.clone() {
            if self.obj(id).controller != active {
                continue;
            }
            if self.chars(id).has(&Keyword::SkipNextUntap) {
                self.drop_skip_next_untap(id);
                continue;
            }
            // 「改为……」（crate::triggers::params）
            if self.obj(id).tapped && self.trx_untap_replaced(id) {
                continue;
            }
            if self.untap_prevented(id, true) {
                self.obj_mut(id).ext.skip_untap = false;
                continue;
            }
            if self.obj(id).tapped && only_types.is_some() {
                by_type.push(id);
                continue;
            }
            if self.obj(id).tapped && self.chars(id).has(&Keyword::MayNotUntap) {
                ask.push(id);
                continue;
            }
            if self.obj(id).tapped && self.untap_limited(&limits, id) {
                held.push(id);
                continue;
            }
            self.untap(id);
        }
        if self.ask_untap_limited(active, limits, held, &mut ask) {
            // 别的问题先问：类别按横置最多的那类自动定
            self.untap_by_type_auto(only_types.as_deref().unwrap_or(&[]), by_type);
            return;
        }
        if let Some(types) = only_types.filter(|_| !by_type.is_empty()) {
            // 只有一类（或没有可选的）就不用问
            let present: Vec<CardType> = types.into_iter().filter(|t| by_type.iter().any(|&id| self.chars(id).types.has(*t))).collect();
            match present.len() {
                0 => {}
                1 => {
                    for id in by_type {
                        if self.chars(id).types.has(present[0]) {
                            self.untap(id);
                        }
                    }
                }
                _ => {
                    if ask.is_empty() {
                        self.kw.untap_type_held = by_type;
                        let options = present.into_iter().map(Opt::CardType).collect();
                        self.awaiting = Some(Decision::PickOptions { player: active, source: None, purpose: Purpose::UntapType, options, min: 1, max: 1 });
                        return;
                    }
                    self.untap_by_type_auto(&present, by_type);
                }
            }
        }
        if !ask.is_empty() {
            let n = ask.len();
            self.awaiting = Some(Decision::PickCards { player: active, source: None, purpose: Purpose::KeepTapped, options: ask, min: 0, max: n });
        }
    }

    /// 选了哪一类就重置那一类（Storage Matrix）。
    pub(crate) fn answer_untap_type(&mut self, options: &[Opt], picks: &[usize]) {
        let held = std::mem::take(&mut self.kw.untap_type_held);
        let Some(Opt::CardType(t)) = picks.first().and_then(|&i| options.get(i)) else { return };
        for id in held {
            if self.chars(id).types.has(*t) {
                self.untap(id);
            }
        }
    }

    /// 同时还有别的重置问题等着：Storage Matrix 的类别按横置最多的那类自动定。
    fn untap_by_type_auto(&mut self, types: &[CardType], held: Vec<ObjectId>) {
        // 横置的里有的那几类；不止一类就问（事件中途提问），要停下来问时先按横置最多的那类
        let present: Vec<CardType> = types.iter().copied().filter(|t| held.iter().any(|&id| self.chars(id).types.has(*t))).collect();
        let most = present.iter().copied().max_by_key(|t| held.iter().filter(|&&id| self.chars(id).types.has(*t)).count());
        let active = self.active;
        let best = if present.len() > 1 {
            let d = Decision::PickOptions { player: active, source: None, purpose: Purpose::UntapType, options: present.iter().copied().map(Opt::CardType).collect(), min: 1, max: 1 };
            match self.mid_ask(d) {
                Some(crate::decision::Action::PickOptions { picks }) => picks.first().and_then(|&i| present.get(i)).copied().or(most),
                _ => most,
            }
        } else {
            most
        };
        if let Some(t) = best {
            for id in held {
                if self.chars(id).types.has(t) {
                    self.untap(id);
                }
            }
        }
    }

    /// 「下个重置步骤不重置」用过一次就没了：把给它这个关键字的效果撤掉。
    fn drop_skip_next_untap(&mut self, id: ObjectId) {
        let kw = crate::card::Mod::AddKeyword(Keyword::SkipNextUntap);
        for e in &mut self.effects {
            if !e.affected.contains(&id) || !e.mods.contains(&kw) {
                continue;
            }
            if e.affected.len() == 1 {
                e.mods.retain(|m| *m != kw);
            } else if e.mods.len() == 1 {
                e.affected.retain(|x| *x != id);
            }
        }
        self.effects.retain(|e| !e.mods.is_empty() && !e.affected.is_empty());
    }

    /// 选了保持横置的不重置，其余重置。
    pub(crate) fn answer_keep_tapped(&mut self, options: &[ObjectId], keep: &[ObjectId]) {
        for &id in options {
            if !keep.contains(&id) {
                self.untap(id);
            }
        }
    }

    /// 进场时就带上的指示物（消逝、渐逝、嗜血），在它被看见之前放好（614.1c）。
    /// `lost`：它在战场上会失去异能（谦卑下的生物，614.12），自己的关键字给的进场指示物与进场时的选择都不做。
    pub(crate) fn keyword_entering(&mut self, id: ObjectId, lost: bool) {
        let controller = self.obj(id).controller;
        let bloodied = self.kw.damaged_players.iter().any(|p| *p != controller);
        let mut add: Vec<(CounterKind, i32)> = Vec::new();
        for k in self.obj(id).def.keywords.iter().filter(|_| !lost) {
            match k {
                Keyword::Vanishing(n) => add.push((CounterKind::Named("TIME".into()), *n as i32)),
                Keyword::Fading(n) => add.push((CounterKind::Named("FADE".into()), *n as i32)),
                Keyword::Bloodthirst(n) if bloodied => add.push((CounterKind::P1P1, *n as i32)),
                Keyword::BloodthirstX => add.push((CounterKind::P1P1, self.damage_to_opponents(controller))),
                Keyword::EtbCounterIf(kind, amount, cond) => {
                    let o = self.obj(id);
                    let ctx = crate::state::TriggerCtx::default();
                    if self.condition_at(cond, id, controller, o.kicked, o.x, &ctx) {
                        add.push((kind.clone(), self.eval_amount(amount, id, controller, o.x, &ctx)));
                    }
                }
                _ => {}
            }
        }
        for (kind, n) in add {
            self.add_entering_counters(id, kind, n);
        }
        if !lost {
            self.sunburst_entering(id);
            self.devour_granted_entering(id);
            self.riot_unleash_entering(id);
        }
        self.alt_entering(id);
        // 用带附带好处的法术力施放的（crate::casting::variable_costs）
        self.rider_entering(id);
        // 冲锋、闪击、延缓施放出来的有敏捷
        let e = &self.obj(id).ext;
        if matches!(e.alt, Some(crate::decision::AltCast::Dash | crate::decision::AltCast::Blitz)) || e.suspend_haste {
            self.grant_haste(id);
        }
    }

    /// 离开战场时改去哪（发掘回来的改为放逐，702.84a）。
    pub(crate) fn redirect_move(&self, id: ObjectId, from: Zone, to: Zone, discard: bool) -> Zone {
        if from == Zone::Battlefield && to != Zone::Exile && (self.obj(id).ext.unearthed || self.fxp_exile_on_leave(id)) {
            return Zone::Exile;
        }
        // 「这回合如果它将死去，改为放逐」（效果长尾，crate::effects::extra）
        if from == Zone::Battlefield && to == Zone::Graveyard && self.tail_exile_instead(id) {
            return Zone::Exile;
        }
        // 终局指示物（crate::rule_counters）
        if self.rc_finality_exiles(id, from, to) {
            return Zone::Exile;
        }
        // 疯狂：弃掉它时，改为放逐而不是进坟场（702.35a）
        if discard && to == Zone::Graveyard && self.chars(id).keywords.iter().any(|k| matches!(k, Keyword::Madness(_))) {
            return Zone::Exile;
        }
        to
    }

    /// 伤害的结果由关键字改写（侵染、凋零、下毒）。返回 true 表示已经处理完，不再按普通伤害算。
    pub(crate) fn keyword_damage(&mut self, source: ObjectId, target: Target, amount: i32, combat: bool) -> bool {
        let c = self.chars(source);
        // 「伤害如同来源有凋零／侵染一般造成」（crate::statics）
        let infect = c.has(&Keyword::Infect) || matches!(target, Target::Player(p) if self.stx_infect_to(p));
        let wither = c.has(&Keyword::Wither) || self.stx_wither_all();
        let toxic: i32 = c.keywords.iter().map(|k| if let Keyword::Toxic(n) = k { *n as i32 } else { 0 }).sum();
        match target {
            Target::Player(p) if infect => {
                self.give_poison(p, amount);
                self.emit(crate::events::Event::Damage { source, target, amount, combat });
                true
            }
            Target::Player(p) => {
                if combat && toxic > 0 {
                    self.give_poison(p, toxic);
                }
                false
            }
            Target::Object(id) if (infect || wither) && self.is_creature(id) => {
                self.add_counters(id, CounterKind::M1M1, amount);
                if self.has_keyword(source, &Keyword::Deathtouch) {
                    self.obj_mut(id).deathtouched = true;
                }
                self.emit(crate::events::Event::Damage { source, target, amount, combat });
                true
            }
            _ => false,
        }
    }

    /// 瞬间／法术结算完离开堆叠的去处由关键字改写：买回回手、复卷放逐（从手施放的）。处理了返回 true。
    pub(crate) fn spell_resolved_elsewhere(&mut self, card: ObjectId) -> bool {
        if self.obj(card).flashback {
            return false;
        }
        if self.misc_spell_resolved(card) {
            return true;
        }
        let o = self.obj(card);
        if o.ext.buyback {
            self.move_object(card, Zone::Hand, crate::pipeline::MoveOpts::default());
            return true;
        }
        if o.ext.cast_from == Some(Zone::Hand) && self.chars(card).has(&Keyword::Rebound) {
            if let Some(id) = self.move_object(card, Zone::Exile, crate::pipeline::MoveOpts::default()) {
                if self.obj(id).zone == Zone::Exile {
                    self.obj_mut(id).ext.rebound = true;
                }
            }
            return true;
        }
        false
    }

    /// 灵体护甲（702.89）：被结附的永久物将被消灭时，改为移除它身上所有伤害并消灭这个灵气。
    pub(crate) fn umbra_armor_saves(&mut self, id: ObjectId) -> bool {
        let aura = self.battlefield.iter().copied().find(|&a| self.obj(a).attached_to == Some(id) && self.chars(a).has(&Keyword::UmbraArmor));
        let Some(aura) = aura else { return false };
        let o = self.obj_mut(id);
        o.damage = 0;
        o.deathtouched = false;
        self.destroy(aura);
        true
    }

    /// 毒性指示物满 10 个的牌手（704.5c；双头巨人全队 15 个）。
    pub(crate) fn poisoned(&self, p: PlayerId) -> bool {
        self.poison(p) >= self.poison_limit()
    }

    /// 换区时要跟到新对象上的状态（施放方式、可选费用……）。
    pub(crate) fn carry_ext(&mut self, new_id: ObjectId, carry: &ObjExt) {
        let e = &mut self.obj_mut(new_id).ext;
        e.alt = carry.alt;
        e.optional_paid = carry.optional_paid;
        e.suspend_haste = carry.suspend_haste;
        e.kw_paid = carry.kw_paid;
        e.times = carry.times;
        e.gift_to = carry.gift_to;
        e.colors_spent = carry.colors_spent;
        e.mana_spent = carry.mana_spent;
        e.phyrexian_life = carry.phyrexian_life;
        e.sac_at_cleanup = carry.sac_at_cleanup;
        e.sneak_defender = carry.sneak_defender;
        e.sunburst = carry.sunburst;
    }
}
