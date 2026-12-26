//! 几种少见效果的结算：迷雾、土之驭、赋能、相位、重排牌库顶、孵化、显化恐惧、发现、移动指示物。

use std::sync::Arc;

use crate::card::ability::{Ability, Node};
use crate::card::statics::Mod;
use crate::card::{Amount, CardDef, CardType, CounterKind, Defined, Effect, Keyword, ReplAction, ReplEvent, ReplacementDef, TypeLine, Who};
use crate::decision::{Action, AltCast, Decision, EngineError, Opt, Pile, Purpose};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::keywords::CastWindow;
use crate::memory::EffectObj;
use crate::pipeline::MoveOpts;
use crate::resolve::NodeResult;
use crate::state::{Game, PendingTrigger, StackItem, Target, TriggerCtx, Zone};

type Res = Result<NodeResult, EngineError>;

impl Game {
    /// 在命令区造一个效果对象（带替代效果／静态能力），记住这些对象。
    pub(crate) fn tail_create_effect(&mut self, item: &StackItem, statics: Vec<crate::card::StaticAbility>, replacements: Vec<ReplacementDef>, duration: crate::card::duration::Duration, remembered: Vec<Target>, exile_on_moved: Option<Vec<Zone>>) -> ObjectId {
        let src = item.source;
        let host = self.obj(src).def.clone();
        let def = Arc::new(CardDef {
            name: host.name.clone(),
            mana_cost: Default::default(),
            types: TypeLine::default(),
            pt: None,
            keywords: vec![],
            spell: None,
            activated: vec![],
            mana_abilities: vec![],
            triggers: vec![],
            statics,
            replacements,
            ..(*host).clone()
        });
        let id = self.create_card(item.controller, def, Zone::Command);
        self.obj_mut(id).x = item.x;
        self.mem.command.push(id);
        let until = self.until_for(duration, item).unwrap_or_default();
        self.mem.effects.insert(id, EffectObj { host: src, until, exile_on_moved, forget_on_moved: None, follow_moves: false });
        self.memory_mut(id).remembered = remembered;
        self.refresh();
        id
    }

    pub(crate) fn tail_fog(&mut self, item: &StackItem) -> Res {
        let prevent = ReplacementDef {
            event: ReplEvent::DamageDone { source: None, target: None, combat: Some(true) },
            action: ReplAction::Prevent,
            zones: vec![Zone::Command],
            condition: None,
            prevention: false,
        };
        self.tail_create_effect(item, vec![], vec![prevent], crate::card::duration::Duration::EndOfTurn, vec![], None);
        Ok(NodeResult::Done)
    }

    pub(crate) fn tail_earthbend(&mut self, who: &Who, amount: &Amount, item: &StackItem) -> Res {
        let n = self.amount(amount, item);
        for id in self.who_objects(who, item) {
            if !self.is_on_battlefield(id) {
                continue;
            }
            let mods = vec![Mod::SetPower(Amount::Fixed(0)), Mod::SetToughness(Amount::Fixed(0)), Mod::AddType(CardType::Creature), Mod::AddKeyword(Keyword::Haste)];
            self.add_timed(vec![id], mods, vec![]);
            // 先让它真成为生物再放指示物：坚固鳞甲、倍产季这类「你控制的生物」替代才认得它
            self.refresh();
            self.add_counters(id, CounterKind::P1P1, n);
            self.tail.earthbent.push((id, item.controller));
        }
        self.elemental_bend(item.controller, 1);
        Ok(NodeResult::Done)
    }

    /// 这块地土之驭过：死去或被放逐时会横置着回来（给 AI 判「解掉它」值不值）。
    pub fn earthbent(&self, id: ObjectId) -> bool {
        self.tail.earthbent.iter().any(|(o, _)| *o == id)
    }

    /// 土之驭过的地死去或被放逐：横置着回到战场（一个触发）。
    pub(crate) fn tail_earthbent_left(&mut self, from: ObjectId, to: ObjectId, to_zone: Zone) {
        let Some(pos) = self.tail.earthbent.iter().position(|(o, _)| *o == from) else { return };
        let (_, controller) = self.tail.earthbent.remove(pos);
        if !matches!(to_zone, Zone::Graveyard | Zone::Exile) {
            return;
        }
        let back = Node { effect: Effect::Move { who: Who::Defined(Defined::Itself), origin: None, to: Zone::Battlefield, tapped: true, bottom: false, shuffle: false }, condition: None, optional: false };
        let ability = Ability { slots: vec![], nodes: vec![back], modes: None };
        self.pending_triggers.push(PendingTrigger { source: to, controller, ability: Arc::new(ability), optional: false, ctx: TriggerCtx { card: Some(to), ..TriggerCtx::default() } });
    }

    pub(crate) fn tail_empower(&mut self, who: &Who, subtype: &str, amount: &Amount, item: &StackItem, answer: Option<Action>) -> Res {
        let Some(p) = self.who_players(who, item).into_iter().next() else { return Ok(NodeResult::Done) };
        let is_it = |g: &Game, id: ObjectId| g.obj(id).token && g.chars(id).is(CardType::Planeswalker) && crate::filter::valid::has_subtype(g.chars(id), subtype);
        // 「可以改为在你操控的一个杰斯上放等量忠诚指示物」（Remnants of Beleren）：有不是衍生物的同类别鹏洛客才问；不选就照常强化
        let redirect = self.active_statics().iter().any(|(s, st)| matches!(st, crate::card::StaticDef::EmpowerInstead { subtype: t } if t == subtype && self.obj(*s).controller == p));
        let real: Vec<ObjectId> = if redirect { self.permanents_of(p).into_iter().filter(|&id| !self.obj(id).token && self.chars(id).is(CardType::Planeswalker) && crate::filter::valid::has_subtype(self.chars(id), subtype)).collect() } else { vec![] };
        let answer = match answer {
            None if !real.is_empty() => return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(item.source), purpose: Purpose::ChooseCard, options: real, min: 0, max: 1 })),
            Some(Action::PickCards { cards }) if cards.len() == 1 && real.contains(&cards[0]) => {
                let n = self.amount(amount, item);
                self.add_counters(cards[0], CounterKind::loyalty(), n);
                return Ok(NodeResult::Done);
            }
            Some(Action::PickCards { cards }) if cards.is_empty() && !real.is_empty() => None,
            a => a,
        };
        if answer.is_none() && !self.permanents_of(p).into_iter().any(|id| is_it(self, id)) {
            if let Some(base) = self.token_def(item.source, crate::card::effects::misc::EMPOWER) {
                let mut types = base.types.clone();
                types.subtypes.push(subtype.to_string());
                let def = Arc::new(CardDef { name: format!("{subtype} Token"), types, ..(*base).clone() });
                for _ in 0..self.token_count(p, &def, 1) {
                    if self.create_token(p, def.clone(), false).is_none() { break }
                }
                self.refresh();
            }
        }
        let options: Vec<ObjectId> = self.permanents_of(p).into_iter().filter(|&id| is_it(self, id)).collect();
        let pick = match answer {
            Some(Action::PickCards { cards }) if cards.len() == 1 && options.contains(&cards[0]) => cards[0],
            Some(a) => return Err(EngineError::Illegal(format!("要选一个鹏洛客，不能 {a:?}"))),
            None => match options.as_slice() {
                [] => return Ok(NodeResult::Done),
                [one] => *one,
                _ => return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(item.source), purpose: Purpose::ChooseCard, options, min: 1, max: 1 })),
            },
        };
        let n = self.amount(amount, item);
        self.add_counters(pick, CounterKind::loyalty(), n);
        Ok(NodeResult::Done)
    }

    /// 轮抓一条异能：随机亮出三条，挑一条；挑中的下标记在来源名下，拼衍生物时读。
    pub(crate) fn tail_draft_ability(&mut self, slot: &str, options: &[String], item: &StackItem, answer: Option<Action>) -> Res {
        let key = |i: usize| format!("{slot}#{i}");
        let offered: Vec<usize> = if answer.is_none() {
            let mut idx: Vec<usize> = (0..options.len()).collect();
            self.rng.shuffle(&mut idx);
            idx.truncate(3);
            let m = self.memory_mut(item.source);
            m.stored.retain(|k, _| k != slot && !k.starts_with(&format!("{slot}#")));
            for (i, &o) in idx.iter().enumerate() {
                m.stored.insert(key(i), o as i32);
            }
            idx
        } else {
            (0..3).filter_map(|i| self.memory(item.source).and_then(|m| m.stored.get(&key(i)).copied()).map(|v| v as usize)).collect()
        };
        let picked = match answer {
            None if offered.len() > 1 => {
                let options = offered.iter().map(|&i| Opt::Text(options[i].clone())).collect();
                return Ok(NodeResult::Need(Decision::PickOptions { player: item.controller, source: Some(item.source), purpose: Purpose::DraftAbility, options, min: 1, max: 1 }));
            }
            None => offered.first().copied(),
            Some(Action::PickOptions { picks }) if picks.len() == 1 && picks[0] < offered.len() => Some(offered[picks[0]]),
            Some(a) => return Err(EngineError::Illegal(format!("要挑一条异能，不能 {a:?}"))),
        };
        if let Some(i) = picked {
            self.memory_mut(item.source).stored.insert(slot.to_string(), i as i32);
        }
        Ok(NodeResult::Done)
    }

    /// 用轮抓来的异能拼一个传奇鹏洛客衍生物：牌名、颜色照记住的那个生物，带 `loyalty` 个忠诚指示物。
    pub(crate) fn tail_walker_token(&mut self, script: &str, slots: &[(String, Vec<String>)], svars: &str, loyalty: &Amount, item: &StackItem) -> Res {
        let p = item.controller;
        let from = self.memory(item.source).and_then(|m| m.remembered.iter().find_map(|t| if let Target::Object(o) = t { Some(*o) } else { None }));
        let (name, colors) = match from {
            Some(o) => (self.obj(o).card.name.clone(), self.chars(o).colors.clone()),
            None => (self.token_def(item.source, script).map(|d| d.name.clone()).unwrap_or_else(|| "Planeswalker Token".into()), vec![]),
        };
        let stored = self.memory(item.source).map(|m| m.stored.clone()).unwrap_or_default();
        let lines: Vec<&str> = slots.iter().filter_map(|(slot, opts)| stored.get(slot).and_then(|&i| opts.get(i as usize)).map(String::as_str)).collect();
        let Ok(mut def) = CardDef::parse(&crate::card::effects::misc::walker_script(&name, &colors, &lines, svars)) else { return Ok(NodeResult::Done) };
        // 它的异能要产生的衍生物：照来源那张牌备好的
        def.tokens = self.obj(item.source).card.tokens.clone();
        let def = Arc::new(def);
        let n = self.amount(loyalty, item);
        for _ in 0..self.token_count(p, &def, 1) {
            let Some(id) = self.create_token(p, def.clone(), false) else { break };
            self.add_counters(id, CounterKind::loyalty(), n);
        }
        self.refresh();
        Ok(NodeResult::Done)
    }

    pub(crate) fn tail_phases(&mut self, who: &Option<Who>, all: &Option<crate::card::ValidExpr>, toggle: bool, opts: crate::card::effects::misc::PhaseOpts, item: &StackItem, answer: Option<Action>) -> Res {
        let mut ids: Vec<ObjectId> = match (all, who) {
            (Some(v), _) => self.matching_permanents(v, item),
            (None, Some(w)) => self.who_objects(w, item),
            _ => vec![],
        };
        // 「你可以让其中任意几个相位离开」
        if opts.any_number {
            let options: Vec<ObjectId> = ids.iter().copied().filter(|&id| self.is_on_battlefield(id)).collect();
            ids = match answer {
                Some(Action::PickCards { cards }) if cards.iter().all(|c| options.contains(c)) => cards,
                Some(a) => return Err(EngineError::Illegal(format!("要选相位离开的，不能 {a:?}"))),
                None if options.is_empty() => return Ok(NodeResult::Done),
                None => {
                    let max = options.len();
                    return Ok(NodeResult::Need(Decision::PickCards { player: item.controller, source: Some(item.source), purpose: Purpose::PhaseOut, options, min: 0, max }));
                }
            };
        }
        let mut to_in = Vec::new();
        let mut to_out = Vec::new();
        for id in ids {
            if toggle && self.tail.phased.iter().any(|(o, _)| *o == id) {
                if !self.stx_cant_phase_in(id) {
                    to_in.push(id);
                }
            } else if self.is_on_battlefield(id) {
                to_out.push(id);
            }
        }
        let gone = self.phase_simultaneous(&to_in, &to_out, opts.tapped);
        if opts.stay_out {
            self.tail.phase_locked.extend(gone.iter().copied());
        }
        if opts.remember {
            self.remember(item.source, gone.into_iter().map(crate::state::Target::Object));
        }
        Ok(NodeResult::Done)
    }

    /// 这位牌手相位离开的永久物（702.26：当作不存在，但还在战场上、仍归他操控）。界面照样摆在他的战场上、画成离开状态。
    pub fn phased_out_of(&self, p: PlayerId) -> Vec<ObjectId> {
        self.tail.phased.iter().filter(|&&(o, c)| c == p && self.obj(o).zone == Zone::PhasedOut).map(|&(o, _)| o).collect()
    }

    /// 这个永久物正处于相位离开。
    pub fn is_phased_out(&self, id: ObjectId) -> bool {
        self.obj(id).zone == Zone::PhasedOut
    }

    /// 同时处理一批相位回来与相位离开（502.1、702.26、603.6a）：
    /// 1. 仍在战场上时收集并发送 PhasingOut；
    /// 2. 所有离开与回来的区位变更同时落位；
    /// 3. 重算层，让同时回来的永久物彼此看得到最新的持续效果与异能（背誓者之王与同批精怪）；
    /// 4. 最后为所有相位回来的永久物依次发 PhasedIn。
    pub(crate) fn phase_simultaneous(&mut self, to_in: &[ObjectId], to_out: &[ObjectId], tap_in: bool) -> Vec<ObjectId> {
        let mut out_entries: Vec<(ObjectId, PlayerId)> = Vec::new();
        for &id in to_out {
            if !self.is_on_battlefield(id) || self.stx_cant_phase_out(id) || out_entries.iter().any(|(o, _)| *o == id) {
                continue;
            }
            let mut all = vec![id];
            let mut i = 0;
            while i < all.len() {
                let cur = all[i];
                for &o in &self.battlefield {
                    if self.obj(o).attached_to == Some(cur) && !all.contains(&o) {
                        all.push(o);
                    }
                }
                i += 1;
            }
            let ctl = self.obj(id).controller;
            for o in all {
                if !out_entries.iter().any(|(x, _)| *x == o) {
                    out_entries.push((o, ctl));
                }
            }
        }
        let out_ids: Vec<ObjectId> = out_entries.iter().map(|&(o, _)| o).collect();
        if !out_ids.is_empty() {
            // 相位离开的触发（crate::triggers::params）：还在战场上时发
            self.emit(crate::events::Event::PhasingOut { cards: out_ids.clone() });
        }
        let mut entered = Vec::new();
        // 「不能相位回来」在这批回来之前一次判完：同时回来的凯路忍信徒不能挡住和它一起回来的（502.1）
        let blocked: Vec<ObjectId> = to_in.iter().copied().filter(|&id| self.stx_cant_phase_in(id)).collect();
        for &id in to_in {
            if blocked.contains(&id) {
                continue;
            }
            self.tail.phased.retain(|(o, _)| *o != id);
            self.tail.phase_locked.retain(|o| *o != id);
            if self.obj(id).zone != Zone::PhasedOut {
                continue;
            }
            self.obj_mut(id).zone = Zone::Battlefield;
            self.battlefield.push(id);
            if tap_in {
                self.tap(id);
            }
            entered.push(id);
        }
        for (o, ctl) in out_entries {
            self.remove_from_zone_list(o);
            self.obj_mut(o).zone = Zone::PhasedOut;
            if let Some(c) = self.combat.as_mut() {
                c.attackers.retain(|(a, _)| *a != o);
                c.blocks.retain(|(b, a)| *b != o && *a != o);
            }
            self.tail.phased.push((o, ctl));
        }
        if !entered.is_empty() || !out_ids.is_empty() {
            self.refresh();
        }
        for id in entered {
            self.emit(crate::events::Event::PhasedIn { card: id });
        }
        out_ids
    }

    /// 重置步骤开始：这位牌手相位离开的永久物相位回来、有相位的永久物相位离开，两件事同时发生（502.1）。
    pub(crate) fn tail_phase_in_step(&mut self, active: PlayerId, phasing_out: &[ObjectId]) {
        self.tail_untap_others(active);
        let back: Vec<ObjectId> = self.tail.phased.iter().filter(|(o, c)| *c == active && !self.tail.phase_locked.contains(o) && !self.stx_cant_phase_in(*o)).map(|(o, _)| *o).collect();
        if back.is_empty() && phasing_out.is_empty() {
            return;
        }
        self.phase_simultaneous(&back, phasing_out, false);
    }

    pub(crate) fn tail_rearrange(&mut self, who: &Who, amount: &Amount, may_shuffle: bool, arranger: Option<&Who>, item: &StackItem, answer: Option<Action>) -> Res {
        let Some(p) = self.who_players(who, item).into_iter().next() else { return Ok(NodeResult::Done) };
        let by = match arranger {
            Some(w) => self.one_player(w, item).unwrap_or(item.controller),
            None => item.controller,
        };
        let mut answer = answer;
        // 先看牌、排好放回，再问洗不洗（沉思：「……然后将它们以任意顺序放回。你可以洗牌。」）
        if self.progress == 0 {
            let n = self.amount(amount, item).max(0) as usize;
            let cards: Vec<ObjectId> = self.player(p).library.iter().rev().take(n).copied().collect();
            if answer.is_none() && !cards.is_empty() {
                self.emit(Event::LookedAtLibrary { viewer: by, player: p, cards: cards.clone() });
            }
            if cards.len() < 2 {
                // 只有一张也看过了
                self.note_seen(by, &cards);
            } else {
                let order = match answer.take() {
                    Some(Action::Arrange { mut piles }) if piles.len() == 1 => piles.remove(0),
                    Some(a) => return Err(EngineError::Illegal(format!("要排牌库顶的顺序，不能 {a:?}"))),
                    None => return Ok(NodeResult::Need(Decision::Arrange { player: by, source: Some(item.source), purpose: Purpose::Rearrange, cards, piles: vec![Pile::LibraryTop] })),
                };
                let lib = &mut self.player_mut(p).library;
                lib.retain(|c| !order.contains(c));
                lib.extend(order.iter().rev());
            }
            self.progress = 1;
        }
        if !may_shuffle {
            return Ok(NodeResult::Done);
        }
        match answer.take() {
            Some(Action::PickOptions { picks }) if picks == [0] => {
                self.shuffle_library(p);
                self.emit(Event::Shuffled { player: p });
            }
            Some(Action::PickOptions { .. }) => {}
            Some(a) => return Err(EngineError::Illegal(format!("要回答洗不洗牌，不能 {a:?}"))),
            None => return Ok(NodeResult::Need(Decision::PickOptions { player: by, source: Some(item.source), purpose: Purpose::ShuffleInstead, options: vec![Opt::Yes, Opt::No], min: 1, max: 1 })),
        }
        Ok(NodeResult::Done)
    }

    pub(crate) fn tail_incubate(&mut self, who: &Who, amount: &Amount, times: &Amount, item: &StackItem) -> Res {
        let Some(def) = self.token_def(item.source, crate::card::effects::misc::INCUBATOR) else { return Ok(NodeResult::Done) };
        let n = self.amount(amount, item);
        let times = self.amount(times, item).max(0);
        let batch = self.begin_token_batch();
        for p in self.who_players(who, item) {
            for _ in 0..self.token_count(p, &def, times) {
                let Some(id) = self.create_token(p, def.clone(), false) else { break };
                self.add_counters(id, CounterKind::P1P1, n);
            }
        }
        self.end_token_batch(batch);
        Ok(NodeResult::Done)
    }

    pub(crate) fn tail_manifest_dread(&mut self, who: &Who, times: &Amount, remember: bool, item: &StackItem, answer: Option<Action>) -> Res {
        let Some(p) = self.who_players(who, item).into_iter().next() else { return Ok(NodeResult::Done) };
        let times = self.amount(times, item).max(0) as usize;
        let mut answer = answer;
        if self.progress == 0 && answer.is_none() && times > 0 {
            self.trx_mechanic(crate::card::trigger::modes::Mechanic::DreadManifested, p, None, 0);
        }
        while self.progress < times {
            let top: Vec<ObjectId> = self.player(p).library.iter().rev().take(2).copied().collect();
            if top.is_empty() {
                break;
            }
            let pick = match answer.take() {
                Some(Action::PickCards { cards }) if cards.len() == 1 && top.contains(&cards[0]) => cards[0],
                Some(a) => return Err(EngineError::Illegal(format!("要选显化哪张，不能 {a:?}"))),
                None if top.len() == 1 => top[0],
                None => return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(item.source), purpose: Purpose::ChooseCard, options: top, min: 1, max: 1 })),
            };
            if let Some(new) = self.move_object(pick, Zone::Battlefield, MoveOpts { controller: Some(p), face: crate::faces::EnterAs::FaceDown, ..MoveOpts::default() }) {
                if self.obj(new).form.face_down {
                    self.obj_mut(new).form.manifested = true;
                }
                if remember {
                    self.remember(item.source, [Target::Object(new)]);
                }
            }
            for c in top.into_iter().filter(|&c| c != pick) {
                self.move_object(c, Zone::Graveyard, MoveOpts::default());
            }
            self.progress += 1;
        }
        Ok(NodeResult::Done)
    }

    pub(crate) fn tail_discover(&mut self, who: &Who, amount: &Amount, remember: bool, item: &StackItem) -> Res {
        let Some(p) = self.who_players(who, item).into_iter().next() else { return Ok(NodeResult::Done) };
        let n = self.amount(amount, item);
        // 事件带上发掘的数值：「再度发掘相同数值」（圣阳造物监管人）读它
        self.trx_mechanic(crate::card::trigger::modes::Mechanic::Discovered, p, None, n);
        let mut exiled = Vec::new();
        let mut hit = None;
        while let Some(top) = self.player(p).library.last().copied() {
            let Some(id) = self.move_object(top, Zone::Exile, MoveOpts::default()) else { break };
            if !self.chars(id).is(CardType::Land) && self.mana_value_of(id) as i32 <= n {
                hit = Some(id);
                break;
            }
            exiled.push(id);
        }
        if !exiled.is_empty() || hit.is_some() {
            let mut shown = exiled.clone();
            shown.extend(hit);
            self.emit(Event::Revealed { player: p, cards: shown });
        }
        self.rng.shuffle(&mut exiled);
        for c in exiled {
            if self.obj(c).zone == Zone::Exile {
                self.move_object(c, Zone::Library, MoveOpts { bottom: true, ..MoveOpts::default() });
            }
        }
        if let Some(card) = hit {
            if remember {
                self.remember(item.source, [Target::Object(card)]);
            }
            // 可以不付法术力费用施放它，不施放就放进手里（701.57a）
            self.open_cast_window(CastWindow { player: p, card, alt: AltCast::Free, decline_to: Some(Zone::Hand), face: None });
        }
        Ok(NodeResult::Done)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn tail_move_counter(&mut self, from: &Who, to: &Who, kind: &Option<CounterKind>, all_kinds: bool, amount: &Option<Amount>, any_number: bool, item: &StackItem, answer: Option<Action>) -> Res {
        self.tail_move_counter_min(from, to, kind, all_kinds, amount, any_number, 0, false, item, answer)
    }

    fn move_counter_src(&self, from: &Who, to: &Who, from_lki: bool, item: &StackItem) -> Option<ObjectId> {
        let allow_lki = from_lki || matches!(from, Who::Defined(crate::card::Defined::TriggeredCard));
        // 来源和去处是同一个目标位（「从目标生物移到另一个目标生物」）：第一个目标是来源，它不在了就什么也不移
        if from == to {
            self.who_objects(from, item).into_iter().next().filter(|&o| self.is_on_battlefield(o))
        } else if allow_lki {
            self.who_objects(from, item).into_iter().next().map(|o| {
                if !self.is_on_battlefield(o) && self.obj(o).counters.is_empty() {
                    self.obj(o).moved_from.unwrap_or(o)
                } else {
                    o
                }
            })
        } else {
            self.who_objects(from, item).into_iter().find(|&o| self.is_on_battlefield(o))
        }
    }

    /// `min_n`：任选个数时至少移几个（「移一个或更多」）；`from_lki`：允许读已离场对象的最后已知指示物
    #[allow(clippy::too_many_arguments)]
    fn tail_move_counter_min(&mut self, from: &Who, to: &Who, kind: &Option<CounterKind>, all_kinds: bool, amount: &Option<Amount>, any_number: bool, min_n: i32, from_lki: bool, item: &StackItem, answer: Option<Action>) -> Res {
        let Some(src) = self.move_counter_src(from, to, from_lki, item) else { return Ok(NodeResult::Done) };
        let dests: Vec<ObjectId> = self.who_objects(to, item).into_iter().filter(|&o| self.is_on_battlefield(o) && o != src).collect();
        if dests.is_empty() {
            return Ok(NodeResult::Done);
        }
        let src_live = self.is_on_battlefield(src);
        let have: Vec<(CounterKind, i32)> = self.obj(src).counters.iter().filter(|(_, &n)| n > 0).map(|(k, &n)| (k.clone(), n)).collect();
        if all_kinds {
            for (k, n) in have {
                if src_live {
                    self.remove_counters(src, k.clone(), n);
                }
                self.add_counters(dests[0], k, n);
            }
            return Ok(NodeResult::Done);
        }
        let mut answer = answer;
        // 先定种类
        if self.progress == 0 {
            let k = match (kind, have.as_slice()) {
                (Some(k), _) => Some(k.clone()),
                (None, []) => None,
                (None, [(k, _)]) => Some(k.clone()),
                (None, _) => match answer.take() {
                    Some(Action::PickOptions { picks }) if picks.len() == 1 && picks[0] < have.len() => Some(have[picks[0]].0.clone()),
                    Some(a) => return Err(EngineError::Illegal(format!("要选指示物种类，不能 {a:?}"))),
                    None => {
                        let options = have.iter().map(|(k, _)| crate::effects::extra::variants::counter_opt(k)).collect();
                        return Ok(NodeResult::Need(Decision::PickOptions { player: item.controller, source: Some(item.source), purpose: Purpose::CounterKind, options, min: 1, max: 1 }));
                    }
                },
            };
            let Some(k) = k else { return Ok(NodeResult::Done) };
            self.tail.pick_kind = Some(k);
            self.progress = 1;
        }
        let Some(k) = self.tail.pick_kind.clone() else { return Ok(NodeResult::Done) };
        let count = self.obj(src).counters.get(&k).copied().unwrap_or(0);
        let n = if any_number {
            match answer.take() {
                Some(Action::PickNumber { n }) if (min_n.min(count)..=count).contains(&n) => n,
                Some(a) => return Err(EngineError::Illegal(format!("要选移几个，不能 {a:?}"))),
                None if count == 0 => 0,
                None => return Ok(NodeResult::Need(Decision::PickNumber { player: item.controller, source: Some(item.source), purpose: Purpose::CounterAmount, min: min_n.min(count), max: count })),
            }
        } else {
            amount.as_ref().map_or(count, |a| self.amount(a, item).max(0).min(count))
        };
        self.tail.pick_kind = None;
        if n > 0 {
            if src_live {
                self.remove_counters(src, k.clone(), n);
            }
            self.add_counters(dests[0], k, n);
        }
        Ok(NodeResult::Done)
    }

    /// 移动指示物的扩展写法（card::effects::misc::MoveMore）。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn tail_move_counter_more(&mut self, m: &crate::card::effects::misc::MoveMore, from: &Who, to: &Who, kind: &Option<CounterKind>, all_kinds: bool, amount: &Option<Amount>, any_number: bool, item: &StackItem, answer: Option<Action>) -> Res {
        let mut answer = answer;
        // 「每种它没有的」各移 n 个
        if m.each_not_on {
            let Some(src) = self.who_objects(from, item).into_iter().find(|&o| self.is_on_battlefield(o)) else { return Ok(NodeResult::Done) };
            let Some(dest) = self.who_objects(to, item).into_iter().find(|&o| self.is_on_battlefield(o) && o != src) else { return Ok(NodeResult::Done) };
            let n = amount.as_ref().map_or(1, |a| self.amount(a, item));
            let missing: Vec<(CounterKind, i32)> = self.obj(src).counters.iter().filter(|(k, &c)| c > 0 && self.obj(dest).counters.get(*k).copied().unwrap_or(0) == 0).map(|(k, &c)| (k.clone(), c)).collect();
            for (k, c) in missing {
                let n = n.min(c);
                self.remove_counters(src, k.clone(), n);
                self.add_counters(dest, k, n);
            }
            return Ok(NodeResult::Done);
        }
        // 从一个来源任意分到多个去处：先选移几个，再分（crate::allocate）
        if let (Some(v), Some(k)) = (&m.to_valid, kind) {
            let Some(src) = self.move_counter_src(from, to, m.from_lki, item) else { return Ok(NodeResult::Done) };
            let src_live = self.is_on_battlefield(src);
            let dests: Vec<ObjectId> = self.matching_permanents(v, item).into_iter().filter(|&o| o != src).collect();
            let have = self.obj(src).counters.get(k).copied().unwrap_or(0);
            if dests.is_empty() || have == 0 {
                return Ok(NodeResult::Done);
            }
            if self.progress == 0 {
                let min = if m.non_zero { 1 } else { 0 };
                let n = match answer.take() {
                    Some(Action::PickNumber { n }) if (min..=have).contains(&n) => n,
                    Some(a) => return Err(EngineError::Illegal(format!("要选移几个，不能 {a:?}"))),
                    None => return Ok(NodeResult::Need(Decision::PickNumber { player: item.controller, source: Some(item.source), purpose: Purpose::CounterAmount, min, max: have })),
                };
                self.tail.move_total = Some(n);
                self.progress = 1;
            }
            let total = self.tail.move_total.unwrap_or(0).min(have);
            let targets: Vec<Target> = dests.iter().map(|&o| Target::Object(o)).collect();
            let spec = crate::allocate::AllocSpec::new(total, targets, 0);
            let amounts = match (answer, spec.forced()) {
                (_, Some(f)) => f,
                (Some(Action::Allocate { amounts }), None) => {
                    spec.validate(&amounts).map_err(EngineError::Illegal)?;
                    amounts
                }
                (Some(a), None) => return Err(EngineError::Illegal(format!("要分配指示物，不能 {a:?}"))),
                (None, None) => {
                    let suggested = spec.suggest();
                    return Ok(NodeResult::Need(Decision::Allocate { player: item.controller, source: Some(item.source), purpose: Purpose::DivideCounters, spec, suggested }));
                }
            };
            self.tail.move_total = None;
            for (&o, a) in dests.iter().zip(amounts) {
                if a > 0 {
                    if src_live {
                        self.remove_counters(src, k.clone(), a);
                    }
                    self.add_counters(o, k.clone(), a);
                }
            }
            return Ok(NodeResult::Done);
        }
        let Some(fv) = &m.from_valid else {
            // 只有「至少移一个」或「来源看 LKI」：照普通的移
            return self.tail_move_counter_min(from, to, kind, all_kinds, amount, any_number, i32::from(m.non_zero), m.from_lki, item, answer);
        };
        // 从多个来源各自移到一个去处：(来源, 种类) 在开始时数好，逐个问移几个
        let Some(dest) = self.who_objects(to, item).into_iter().find(|&o| self.is_on_battlefield(o)) else { return Ok(NodeResult::Done) };
        if (self.progress == 0 && answer.is_none()) || self.tail.move_pairs.is_none() {
            let mut pairs = Vec::new();
            for s in self.matching_permanents(fv, item).into_iter().filter(|&o| o != dest) {
                for (k, &n) in &self.obj(s).counters {
                    if n > 0 && (all_kinds || kind.as_ref() == Some(k)) {
                        pairs.push((s, k.clone()));
                    }
                }
            }
            self.tail.move_pairs = Some(pairs);
        }
        let pairs = self.tail.move_pairs.clone().unwrap_or_default();
        while self.progress < pairs.len() {
            let (s, k) = pairs[self.progress].clone();
            let have = if self.is_on_battlefield(s) { self.obj(s).counters.get(&k).copied().unwrap_or(0) } else { 0 };
            let n = if have == 0 {
                0
            } else if any_number {
                match answer.take() {
                    Some(Action::PickNumber { n }) if (0..=have).contains(&n) => n,
                    Some(a) => return Err(EngineError::Illegal(format!("要选移几个，不能 {a:?}"))),
                    None => return Ok(NodeResult::Need(Decision::PickNumber { player: item.controller, source: Some(s), purpose: Purpose::CounterAmount, min: 0, max: have })),
                }
            } else {
                amount.as_ref().map_or(have, |a| self.amount(a, item).max(0).min(have))
            };
            if n > 0 {
                self.remove_counters(s, k.clone(), n);
                self.add_counters(dest, k, n);
            }
            self.progress += 1;
        }
        self.tail.move_pairs = None;
        Ok(NodeResult::Done)
    }
}
