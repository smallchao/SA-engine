//! 进场、进攻时的关键字长尾在规则层的做法：吞噬、扩音、贡品、利用、嫁接、动员、征召、挑衅、
//! 御火（战斗法术力）、日光、结缘。触发本身是编译时照规则写法合成的（card::kw_more），这里是它们的效果。
//!
//! 「进场时选」的（吞噬、扩音、贡品）本是进场替代（614.1c）；换区不能停下来等人，所以排到进场之后马上问，
//! 指示物那时再放：和预读、进场时选颜色一样的简化。

use std::sync::Arc;

use crate::card::ability::{Amount, Effect, Node};
use crate::card::keyword::additions::{EndAction, KwEffect};
use crate::card::{Ability, CardType, CounterKind, Keyword, Mod};
use crate::decision::{Action, Decision, EngineError, Opt, Purpose};
use crate::events::Event;
use crate::ids::ObjectId;
use crate::mana::Color;
use crate::state::{ContinuousEffect, Game, PendingTrigger, StackItem, Step, TriggerCtx, Zone};

use crate::keywords::paid;

fn picked(answer: Option<Action>, options: &[ObjectId], min: usize, max: usize) -> Result<Option<Vec<ObjectId>>, EngineError> {
    match answer {
        None => Ok(None),
        Some(Action::PickCards { cards }) => {
            let mut u = cards.clone();
            u.sort();
            u.dedup();
            if u.len() != cards.len() || cards.len() < min || cards.len() > max || !cards.iter().all(|c| options.contains(c)) {
                return Err(EngineError::Illegal(format!("要从候选里选 {min}..={max} 张不同的牌")));
            }
            Ok(Some(cards))
        }
        Some(a) => Err(EngineError::Illegal(format!("要选牌，不能 {a:?}"))),
    }
}

impl Game {
    /// 触发、进场选择里这一族的效果。
    pub(crate) fn exec_etb_more(&mut self, k: &KwEffect, item: &StackItem, answer: Option<Action>) -> Result<Option<Decision>, EngineError> {
        let src = item.source;
        let you = item.controller;
        match k {
            KwEffect::MoveCounterToTriggered(kind) => {
                let Some(to) = item.ctx.card else { return Ok(None) };
                if self.is_on_battlefield(src) && self.is_on_battlefield(to) && self.obj(src).counters.get(kind).copied().unwrap_or(0) > 0 {
                    self.remove_counters(src, kind.clone(), 1);
                    self.add_counters(to, kind.clone(), 1);
                }
            }
            KwEffect::Devour { n, valid } => {
                if !self.is_on_battlefield(src) {
                    return Ok(None);
                }
                let options: Vec<ObjectId> = self
                    .permanents_of(you)
                    .into_iter()
                    .filter(|&id| {
                        id != src
                            && !self.stx_cant_sacrifice(id)
                            && match valid {
                                Some(v) => self.card_matches(v, id, src, you),
                                None => self.is_creature(id),
                            }
                    })
                    .collect();
                if options.is_empty() {
                    return Ok(None);
                }
                let Some(chosen) = picked(answer, &options, 0, options.len())? else {
                    let max = options.len();
                    return Ok(Some(Decision::PickCards { player: you, source: Some(src), purpose: Purpose::Sacrifice, options, min: 0, max }));
                };
                let k = chosen.len() as i32;
                self.cnt_note_devoured(src, &chosen);
                for c in chosen {
                    self.sacrifice(c);
                    self.trx_mechanic(crate::card::trigger::modes::Mechanic::Devoured, you, Some(c), 0);
                }
                self.memory_mut(src).stored.insert("Devoured".into(), k);
                // 吞噬 X（n 记 0）：每个给「吞噬的数量」个
                let per = if *n == 0 { k } else { *n as i32 };
                self.add_counters(src, CounterKind::P1P1, per * k);
            }
            KwEffect::Amplify(n) => {
                if !self.is_on_battlefield(src) {
                    return Ok(None);
                }
                let mine: Vec<String> = self.chars(src).types.subtypes.iter().filter(|s| crate::filter::valid::is_creature_type(s)).cloned().collect();
                let options: Vec<ObjectId> = self
                    .player(you)
                    .hand
                    .iter()
                    .copied()
                    .filter(|&c| self.chars(c).is(CardType::Creature) && mine.iter().any(|t| crate::filter::valid::has_subtype(self.chars(c), t)))
                    .collect();
                if options.is_empty() {
                    return Ok(None);
                }
                let Some(chosen) = picked(answer, &options, 0, options.len())? else {
                    let max = options.len();
                    return Ok(Some(Decision::PickCards { player: you, source: Some(src), purpose: Purpose::Reveal, options, min: 0, max }));
                };
                if !chosen.is_empty() {
                    self.emit(Event::Revealed { player: you, cards: chosen.clone() });
                }
                self.add_counters(src, CounterKind::P1P1, *n as i32 * chosen.len() as i32);
            }
            KwEffect::Tribute(n) => {
                if !self.is_on_battlefield(src) {
                    return Ok(None);
                }
                match answer {
                    // 由你选一位对手（两人局就是他），他决定给不给（702.104a）；带着他的回答回来时不再选
                    None => {
                        let opps = self.opponents(you);
                        let Some(opp) = self.mid_pick_player(you, Some(src), opps) else { return Ok(None) };
                        return Ok(Some(Decision::PickOptions { player: opp, source: Some(src), purpose: Purpose::Tribute, options: vec![Opt::Yes, Opt::No], min: 1, max: 1 }));
                    }
                    Some(Action::PickOptions { picks }) => {
                        if picks == [0] {
                            self.add_counters(src, CounterKind::P1P1, *n as i32);
                            self.obj_mut(src).ext.kw_paid |= paid::TRIBUTE;
                        }
                    }
                    Some(a) => return Err(EngineError::Illegal(format!("要回答给不给贡品，不能 {a:?}"))),
                }
            }
            KwEffect::Exploit => {
                let options: Vec<ObjectId> = self.permanents_of(you).into_iter().filter(|&id| self.is_creature(id)).collect();
                if options.is_empty() {
                    return Ok(None);
                }
                let Some(chosen) = picked(answer, &options, 0, 1)? else {
                    return Ok(Some(Decision::PickCards { player: you, source: Some(src), purpose: Purpose::Sacrifice, options, min: 0, max: 1 }));
                };
                for c in chosen {
                    let lki = c;
                    self.sacrifice(c);
                    self.emit(Event::Exploited { card: lki, source: src });
                }
            }
            KwEffect::Mobilize(n) => {
                let n = self.amount(n, item).max(0);
                // 效果给的动员：战士的脚本在给它的那张牌上（Waystone's Guidance）
                let def = self.token_def(src, "r_1_1_warrior").or_else(|| self.objects.iter().find_map(|o| o.def.tokens.get("r_1_1_warrior").cloned()));
                let Some(def) = def else { return Ok(None) };
                let n = self.replace_amount(crate::keywords::ReplQuery::Token { player: you, def: &def }, n);
                let mut made = Vec::new();
                let batch = self.begin_token_batch();
                for _ in 0..n {
                    let Some(t) = self.create_token(you, def.clone(), true) else { break };
                    self.obj_mut(t).ext.end_due = Some(EndAction::Sacrifice);
                    self.obj_mut(t).ext.end_due_by = Some(you);
                    made.push(t);
                }
                self.end_token_batch(batch);
                // 702.181a / 508.4：动员派出的战士横置且进攻进场，未指定攻击对象，由操控者为每个衍生物各自选防御者（对手、鹏洛客或战役）。
                for &t in &made {
                    self.tail_join_attack(t, &crate::card::effects::variants::AttackAs::Auto, item);
                }
            }
            KwEffect::Enlist => {
                if !self.is_on_battlefield(src) {
                    return Ok(None);
                }
                let attacking: Vec<ObjectId> = self.combat.as_ref().map(|c| c.attackers.iter().map(|(a, _)| *a).collect()).unwrap_or_default();
                let options: Vec<ObjectId> = self
                    .permanents_of(you)
                    .into_iter()
                    .filter(|&id| {
                        let o = self.obj(id);
                        id != src && self.is_creature(id) && !o.tapped && !attacking.contains(&id) && (self.controlled_since_turn_began(id) || self.has_keyword(id, &Keyword::Haste))
                    })
                    .collect();
                if options.is_empty() {
                    return Ok(None);
                }
                let Some(chosen) = picked(answer, &options, 0, 1)? else {
                    return Ok(Some(Decision::PickCards { player: you, source: Some(src), purpose: Purpose::CostTap, options, min: 0, max: 1 }));
                };
                if let Some(&c) = chosen.first() {
                    self.tap(c);
                    self.trx_mechanic(crate::card::trigger::modes::Mechanic::Enlisted, you, Some(src), 0);
                    let p = self.chars(c).power.unwrap_or(0);
                    if p != 0 {
                        let timestamp = self.next_timestamp();
                        self.effects.push(ContinuousEffect { source: self.resolving_source(), timestamp, affected: vec![src], mods: vec![Mod::AddPower(Amount::Fixed(p))], until_end_of_turn: true });
                    }
                }
            }
            KwEffect::MustBlockSource(w) => {
                for b in self.who_objects(w, item) {
                    if self.is_on_battlefield(b) && !self.kw.must_block.contains(&(b, src)) {
                        self.kw.must_block.push((b, src));
                    }
                }
            }
            KwEffect::CombatMana(n) => {
                let n = self.amount(n, item).max(0) as u32;
                if n > 0 {
                    let mut m = self.mana_unit(Color::R.index(), Some(src), crate::mana::ManaVia::Effect);
                    m.keep = crate::mana::ManaKeep::EndOfCombat;
                    self.player_mut(you).pool.add_n(m, n);
                    self.emit(Event::ManaAdded { player: you, colors: 1 << Color::R.index() });
                }
                // 御火（702.189）的触发产了法术力＝火之弯
                if item.card.is_none() && self.chars(src).keywords.iter().any(|k| matches!(k, crate::card::Keyword::Firebending(_))) {
                    self.elemental_bend(you, 2);
                }
            }
            KwEffect::SoulbondPair => {
                // 触发它的是另一个进场的生物（ctx.card）或来源自己进场（在候选里挑一个）
                if !self.is_on_battlefield(src) || self.paired_with(src).is_some() {
                    return Ok(None);
                }
                let options: Vec<ObjectId> = match item.ctx.card.filter(|&c| c != src) {
                    Some(c) => vec![c],
                    None => self.permanents_of(you).into_iter().filter(|&id| id != src && self.is_creature(id) && self.paired_with(id).is_none()).collect(),
                };
                let options: Vec<ObjectId> = options.into_iter().filter(|&c| self.is_on_battlefield(c) && self.is_creature(c) && self.obj(c).controller == you && self.paired_with(c).is_none()).collect();
                if options.is_empty() {
                    return Ok(None);
                }
                let Some(chosen) = picked(answer, &options, 0, 1)? else {
                    return Ok(Some(Decision::PickCards { player: you, source: Some(src), purpose: Purpose::Pair, options, min: 0, max: 1 }));
                };
                if let Some(&c) = chosen.first() {
                    self.obj_mut(src).ext.paired = Some(c);
                    self.obj_mut(c).ext.paired = Some(src);
                }
            }
            other => return self.exec_zone_more(other, item, answer),
        }
        Ok(None)
    }

    /// 暴动、释放：进场时的选择（702.136a、702.98a）。持续效果给的也算：它进场时就会有（614.12），
    /// 所以有这类赋予时先重算一次特征值再看；和吞噬一样排到进场之后马上问。
    pub(crate) fn riot_unleash_entering(&mut self, id: ObjectId) {
        let granting = self.active_statics().into_iter().any(|(_, st)| match st {
            crate::card::StaticDef::Continuous { mods, .. } => mods.iter().any(|m| matches!(m, Mod::AddKeyword(Keyword::Riot | Keyword::Unleash | Keyword::ReadAhead))),
            _ => false,
        });
        let printed = self.obj(id).def.keywords.iter().any(|k| matches!(k, Keyword::Riot | Keyword::Unleash));
        if !granting && !printed {
            return;
        }
        if granting {
            self.refresh();
        }
        let kws = self.chars(id).keywords.clone();
        self.riot_unleash_ask(id, &kws);
    }

    /// 照这几个关键字各问一次（几个暴动各选各的，702.136b）。
    pub(crate) fn riot_unleash_ask(&mut self, id: ObjectId, kws: &[Keyword]) {
        let controller = self.obj(id).controller;
        let ctx = TriggerCtx { replaced: Some(id), card: Some(id), ..TriggerCtx::default() };
        for k in kws {
            let line = match k {
                Keyword::Riot => "DB$ GenericChoice | Defined$ You | Choices$ KwRiotCounter,KwRiotHaste",
                Keyword::Unleash => "DB$ PutCounter | Defined$ Self | CounterType$ P1P1 | ETB$ True | Optional$ True",
                _ => continue,
            };
            let svars: std::collections::BTreeMap<String, String> = [
                ("KwRiotCounter".to_string(), "DB$ PutCounter | Defined$ Self | CounterType$ P1P1 | ETB$ True".to_string()),
                ("KwRiotHaste".to_string(), "DB$ Animate | Defined$ Self | Keywords$ Haste | Duration$ Permanent".to_string()),
            ]
            .into_iter()
            .collect();
            let ab = crate::card::ability::compile(line, &svars).expect("固定写法");
            // 进场途中就选（crate::suspend）
            self.exec_asking(Arc::new(ab), id, controller, ctx.clone(), false);
        }
    }

    /// 效果给的吞噬（Jund：施放生物咒语时它获得吞噬 5）：记在咒语上带过来，进场时照吞噬问。
    pub(crate) fn devour_granted_entering(&mut self, id: ObjectId) {
        // 咒语进场是新编号（400.7）：沿着「从哪来」找回堆叠上的那个咒语（上面记着效果给的吞噬）
        let mut from = Some(id);
        let mut granted = None;
        for _ in 0..2 {
            let Some(c) = from else { break };
            if let Some(n) = self.obj(c).ext.devour_granted {
                granted = Some(n);
                break;
            }
            from = self.obj(c).moved_from;
        }
        let Some(n) = granted else { return };
        let controller = self.obj(id).controller;
        let ctx = TriggerCtx { replaced: Some(id), card: Some(id), ..TriggerCtx::default() };
        let ab = Ability { slots: vec![], nodes: vec![Node { effect: Effect::Keyword(KwEffect::Devour { n, valid: None }), condition: None, optional: false }], modes: None };
        self.exec_asking(Arc::new(ab), id, controller, ctx, false);
    }

    /// 进场时就带上的指示物里，日光要看施放时付了几种颜色（702.44a）；效果给的日光记在施放的咒语上带过来。
    pub(crate) fn sunburst_entering(&mut self, id: ObjectId) {
        if !self.obj(id).def.keywords.contains(&Keyword::Sunburst) && !self.obj(id).ext.sunburst {
            return;
        }
        let n = self.obj(id).ext.colors_spent.count_ones() as i32;
        if n > 0 {
            let kind = if self.obj(id).def.types.has(CardType::Creature) { CounterKind::P1P1 } else { CounterKind::Named("CHARGE".into()) };
            self.add_entering_counters(id, kind, n);
        }
    }

    /// 结对的另一方（还在战场、还是生物、同一操控者才算，702.95e）。
    pub fn paired_with(&self, id: ObjectId) -> Option<ObjectId> {
        let o = self.obj(id);
        let p = o.ext.paired?;
        let q = self.obj(p);
        (o.zone == Zone::Battlefield && q.zone == Zone::Battlefield && q.ext.paired == Some(id) && q.controller == o.controller && self.is_creature(id) && self.is_creature(p)).then_some(p)
    }

    /// 结缘的触发：有结缘的进场时找别的生物结对；别的生物进场时，没结对的结缘生物可以和它结对。
    pub(crate) fn collect_soulbond_triggers(&mut self, ev: &Event, found: &mut Vec<PendingTrigger>) {
        let Event::ZoneChanged { to, to_zone: Zone::Battlefield, .. } = ev else { return };
        let to = *to;
        if !self.is_creature(to) {
            return;
        }
        let ctl = self.obj(to).controller;
        let pair = |source: ObjectId, card: Option<ObjectId>, optional: bool| PendingTrigger {
            source,
            controller: ctl,
            ability: Arc::new(Ability { slots: vec![], nodes: vec![Node { effect: Effect::Keyword(KwEffect::SoulbondPair), condition: None, optional: false }], modes: None }),
            optional,
            ctx: TriggerCtx { card, ..TriggerCtx::default() },
        };
        if self.has_keyword(to, &Keyword::Soulbond) && !self.chars(to).abilities_removed {
            found.push(pair(to, None, false));
        }
        for s in self.permanents_of(ctl) {
            if s != to && self.has_keyword(s, &Keyword::Soulbond) && !self.chars(s).abilities_removed && self.paired_with(s).is_none() {
                found.push(pair(s, Some(to), true));
            }
        }
    }

    /// 结束步骤开始时到期的事（`ObjExt::end_due`：冲锋、闪击、跃迁、发掘、动员的战士）、战斗结束时放逐或牺牲（衰朽）。
    pub(crate) fn collect_end_triggers(&mut self, ev: &Event, found: &mut Vec<PendingTrigger>) {
        if let Event::AttackersDeclared { attackers } = ev {
            for &(a, _) in attackers {
                if self.has_keyword(a, &Keyword::Decayed) {
                    self.obj_mut(a).ext.sac_end_combat = true;
                }
            }
            return;
        }
        if let Event::StepBegan { step: Step::EndCombat, .. } = ev {
            for id in self.battlefield.clone() {
                let o = self.obj(id);
                if o.ext.sac_end_combat {
                    // 延迟触发只触发一次（603.7c）：被挡下（无万大千法师）也不会下次战斗再来
                    self.obj_mut(id).ext.sac_end_combat = false;
                    let o = self.obj(id);
                    found.push(PendingTrigger {
                        source: id,
                        controller: o.controller,
                        ability: Arc::new(Ability { slots: vec![], nodes: vec![Node { effect: Effect::Keyword(KwEffect::EndOfTurn(EndAction::Sacrifice)), condition: None, optional: false }], modes: None }),
                        optional: false,
                        ctx: TriggerCtx { card: Some(id), ..TriggerCtx::default() },
                    });
                }
            }
        }
        let end_step = match ev {
            Event::StepBegan { step: Step::End, .. } => true,
            Event::StepBegan { step: Step::EndCombat, .. } => false,
            _ => return,
        };
        // 相位离开的当作不存在（702.26）：到期这一下它不在，这件事就落空，相位回来也不再补：
        // 记号不清的话，它回来后的下一个结束步骤（战斗结束）会补触发一次。别处登记的「回合结束时」本来就是这样（不在战场就丢）
        for (id, _) in self.tail.phased.clone() {
            if self.is_phased_out(id) {
                let e = &mut self.obj_mut(id).ext;
                if end_step {
                    e.end_due = None;
                    e.end_due_by = None;
                } else {
                    e.exile_end_combat = false;
                    e.sac_end_combat = false;
                }
            }
        }
        for id in self.battlefield.clone() {
            // 同上：延迟触发只触发一次，触发即清记号
            let e = &mut self.obj_mut(id).ext;
            let (due, by) = if end_step { (e.end_due.take(), e.end_due_by.take()) } else { (std::mem::take(&mut e.exile_end_combat).then_some(EndAction::Exile), None) };
            if let Some(action) = due {
                let o = self.obj(id);
                found.push(PendingTrigger {
                    source: id,
                    // 归当初施放（造出）它的牌手，离局了就归现在的操控者
                    controller: by.filter(|&p| !self.player(p).lost).unwrap_or(o.controller),
                    ability: Arc::new(Ability { slots: vec![], nodes: vec![Node { effect: Effect::Keyword(KwEffect::EndOfTurn(action)), condition: None, optional: false }], modes: None }),
                    optional: false,
                    ctx: TriggerCtx { card: Some(id), ..TriggerCtx::default() },
                });
            }
        }
    }

    /// 步骤结束时清空法术力池（500.4）；战斗中加的「到战斗结束前不会消失」的红色法术力留到战斗结束。
    pub(crate) fn empty_mana_pools(&mut self) {
        // 法术力灼烧（crate::statics）：清空前后比一比
        let burn: Vec<(crate::ids::PlayerId, u32)> = if self.stx_mana_burn() { self.players.iter().map(|p| (p.id, p.pool.total())).collect() } else { vec![] };
        self.empty_mana_pools_inner();
        for (p, before) in burn {
            let lost = before.saturating_sub(self.player(p).pool.total());
            if lost > 0 && !self.player(p).lost {
                self.lose_life(p, lost as i32);
            }
        }
    }

    fn empty_mana_pools_inner(&mut self) {
        use crate::mana::ManaKeep;
        let in_combat = matches!(self.step, Step::BeginCombat | Step::DeclareAttackers | Step::DeclareBlockers | Step::FirstStrikeDamage | Step::CombatDamage);
        let (turn, cleanup) = (self.turn, self.step == Step::Cleanup);
        // 「牌手不会失去没用掉的法术力」（crate::statics）：(牌手, 只留这一色；None＝全留)
        let stx_keep = self.stx_unspent_mana();
        // 没用掉的法术力改成无色（crate::triggers::params）
        let kept: Vec<(crate::ids::PlayerId, usize)> = self.alive().into_iter().filter_map(|p| self.trx_mana_kept(p).map(|c| (p, c))).collect();
        for p in &mut self.players {
            let into = kept.iter().find(|(q, _)| *q == p.id).map(|&(_, c)| c);
            let mut left = Vec::new();
            for mut m in p.pool.drain() {
                let stays = match m.keep {
                    ManaKeep::Step => false,
                    ManaKeep::EndOfCombat => in_combat,
                    // 到回合结束前不消失的：清除步骤里清掉
                    ManaKeep::EndOfTurn(t) => t == turn && !cleanup,
                } || stx_keep.iter().any(|&(q, c)| q == p.id && c.map_or(true, |c| c.index() == m.color));
                if stays {
                    left.push(m);
                } else if let Some(c) = into {
                    m.color = c;
                    left.push(m);
                }
            }
            for m in left {
                p.pool.add(m);
            }
        }
        if self.step == Step::EndCombat {
            self.kw.must_block.clear();
            self.kw.bands.clear();
        }
    }

    /// 「这次战斗能挡它就必须挡」（挑衅）没被满足：能挡却没去挡。
    pub(crate) fn must_block_violations(&self, candidates: &[ObjectId], blocks: &[(ObjectId, ObjectId)]) -> Option<(ObjectId, ObjectId)> {
        self.kw.must_block.iter().copied().find(|&(b, a)| {
            candidates.contains(&b)
                && self.is_on_battlefield(a)
                && self.combat.as_ref().is_some_and(|c| c.attackers.iter().any(|(x, _)| *x == a))
                && self.must_block_feasible(candidates, b, a)
                // 同一个生物被要求挡好几个时，挡了其中任何一个都算满足（509.1c：满足尽量多的要求）
                && !blocks.iter().any(|&(x, y)| x == b && self.kw.must_block.contains(&(x, y)))
        })
    }
}
