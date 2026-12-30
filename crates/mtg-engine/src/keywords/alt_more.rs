//! 关键字长尾里「换一种方式施放」的：跃迁、乱斗、和鸣、Beam me up、潜行、蛛网摆荡、跑酷、涌现、潜伏、唤醒、迫临、供品、原型，
//! 以及改施放时机（多付费用或之后牺牲来换闪现）、按局面减费（不屈）、完化。
//!
//! 可不可以用、付什么在这里；进场后的样子（原型的攻防、迫临的时间指示物、潜行进攻）在 [`Game::alt_entering`]。

use std::sync::Arc;

use crate::card::ability::{AnimateMod, Effect, Node, TargetSlot};
use crate::card::keyword::additions::{EndAction, KwEffect};
use crate::card::{Ability, Amount, CardDef, CardType, Cost, CounterKind, Keyword, Who};
use crate::decision::{AltCast, Choices};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::mana::ManaCost;
use crate::state::{Game, PendingTrigger, Step, Target, TriggerCtx, Zone};

use crate::keywords::paid;

impl Game {
    fn kw_cost_of(&self, card: ObjectId, f: impl Fn(&Keyword) -> Option<&Cost>) -> Option<Cost> {
        self.cast_keywords(card).iter().find_map(|k| f(k)).cloned()
    }

    /// 这张牌在这个区时关键字长尾给的替代施放方式。
    pub(crate) fn kw_alt_casts(&self, card: ObjectId, zone: Zone) -> Vec<AltCast> {
        let o = self.obj(card);
        let mut out = Vec::new();
        for k in &self.cast_keywords(card) {
            let a = match (k, zone) {
                (Keyword::Warp(_), Zone::Hand) => AltCast::Warp,
                (Keyword::Mayhem(Some(_)), Zone::Graveyard) if self.kw.discarded_turn.contains(&card) => AltCast::Mayhem,
                (Keyword::Harmonize(_), Zone::Graveyard) => AltCast::Harmonize,
                // 没写费用的（Scotty 给的）只在你的主阶段能用
                (Keyword::BeamMeUp(c), Zone::Graveyard) if *c != Cost::default() || matches!(self.step, Step::Main1 | Step::Main2) => AltCast::BeamMeUp,
                // 潜行只在阻挡宣告之后（宣告阻挡步骤里）
                (Keyword::Sneak(_), Zone::Hand) if self.step == Step::DeclareBlockers && self.combat.is_some() => AltCast::Sneak,
                (Keyword::WebSlinging(_), Zone::Hand) => AltCast::WebSlinging,
                (Keyword::Freerunning(_), Zone::Hand) if self.kw.hits.iter().any(|h| h.player == self.caster_of(card) && h.assassin) => AltCast::Freerunning,
                (Keyword::Emerge(_), Zone::Hand) => AltCast::Emerge,
                (Keyword::Prowl(_), Zone::Hand) if self.prowl_ok(card) => AltCast::Prowl,
                (Keyword::Awaken(..), Zone::Hand) => AltCast::Awaken,
                (Keyword::Impending(..), Zone::Hand) => AltCast::Impending,
                (Keyword::Offering(_), Zone::Hand) => AltCast::Offering,
                (Keyword::Prototype(..), Zone::Hand) => AltCast::Prototype,
                (Keyword::Mutate(_), Zone::Hand) => AltCast::Mutate,
                (Keyword::Cleave(_), Zone::Hand) => AltCast::Cleave,
                _ => continue,
            };
            if !out.contains(&a) {
                out.push(a);
            }
        }
        if zone == Zone::Exile && o.ext.warped_turn.is_some_and(|t| t < self.turn) {
            out.push(AltCast::FromWarp);
        }
        out
    }

    /// 潜伏：本回合你的一个与它有共同生物类别的生物对牌手造成过战斗伤害（702.76a）。
    fn prowl_ok(&self, card: ObjectId) -> bool {
        let owner = self.caster_of(card);
        let c = self.chars(card);
        let changeling = c.has(&Keyword::Changeling);
        let mine: Vec<&String> = c.types.subtypes.iter().filter(|s| crate::filter::valid::is_creature_type(s)).collect();
        self.kw.hits.iter().any(|h| h.player == owner && (h.changeling || changeling && !h.types.is_empty() || h.types.iter().any(|t| mine.contains(&t))))
    }

    /// 关键字长尾的替代施放方式要从哪个区、付什么。
    pub(crate) fn kw_alt_cost(&self, card: ObjectId, alt: AltCast) -> Option<(Zone, Cost)> {
        let o = self.obj(card);
        let plus = |mut c: Cost, extra: &str| -> Cost {
            c.parts.extend(Cost::parse(extra).expect("固定写法").parts);
            c
        };
        let mana = || Cost { mana: o.def.mana_cost.clone(), ..Cost::default() };
        let found = match alt {
            AltCast::Warp => (Zone::Hand, self.kw_cost_of(card, |k| if let Keyword::Warp(c) = k { Some(c) } else { None })?),
            AltCast::FromWarp => (Zone::Exile, mana()),
            AltCast::Mayhem => (Zone::Graveyard, self.kw_cost_of(card, |k| if let Keyword::Mayhem(Some(c)) = k { Some(c) } else { None })?),
            AltCast::Harmonize => (Zone::Graveyard, self.kw_cost_of(card, |k| if let Keyword::Harmonize(c) = k { Some(c) } else { None })?),
            AltCast::BeamMeUp => {
                let cost = self.kw_cost_of(card, |k| if let Keyword::BeamMeUp(c) = k { Some(c) } else { None })?;
                // 没写费用（Scotty 给的）：费用等于这张牌的法术力费用
                let cost = if cost == Cost::default() { mana() } else { cost };
                (Zone::Graveyard, plus(cost, "Return<1/Creature.YouCtrl+beamable>"))
            }
            AltCast::Sneak => (Zone::Hand, plus(self.kw_cost_of(card, |k| if let Keyword::Sneak(c) = k { Some(c) } else { None })?, "Return<1/Creature.attacking+unblocked>")),
            AltCast::WebSlinging => (Zone::Hand, plus(self.kw_cost_of(card, |k| if let Keyword::WebSlinging(c) = k { Some(c) } else { None })?, "Return<1/Creature.tapped>")),
            AltCast::Freerunning => (Zone::Hand, self.kw_cost_of(card, |k| if let Keyword::Freerunning(c) = k { Some(c) } else { None })?),
            AltCast::Emerge => {
                let c = self.kw_cost_of(card, |k| if let Keyword::Emerge(c) = k { Some(c) } else { None })?;
                // 从神器涌现的费用里已经写好牺牲什么
                if c.parts.iter().any(|p| matches!(p, crate::card::CostPart::Sacrifice { .. })) {
                    (Zone::Hand, c)
                } else {
                    (Zone::Hand, plus(c, "Sac<1/Creature>"))
                }
            }
            AltCast::Prowl => (Zone::Hand, self.kw_cost_of(card, |k| if let Keyword::Prowl(c) = k { Some(c) } else { None })?),
            AltCast::Awaken => (Zone::Hand, self.kw_cost_of(card, |k| if let Keyword::Awaken(_, c) = k { Some(c) } else { None })?),
            AltCast::Impending => (Zone::Hand, self.kw_cost_of(card, |k| if let Keyword::Impending(_, c) = k { Some(c) } else { None })?),
            AltCast::Prototype => (Zone::Hand, self.kw_cost_of(card, |k| if let Keyword::Prototype(c, ..) = k { Some(c) } else { None })?),
            AltCast::Mutate => (Zone::Hand, self.kw_cost_of(card, |k| if let Keyword::Mutate(c) = k { Some(c) } else { None })?),
            AltCast::Cleave => (Zone::Hand, self.kw_cost_of(card, |k| if let Keyword::Cleave(c) = k { Some(c) } else { None })?),
            AltCast::Offering => {
                let valid = self.chars(card).keywords.iter().find_map(|k| if let Keyword::Offering(v) = k { Some(v.clone()) } else { None })?;
                let mut c = mana();
                c.parts.push(crate::card::CostPart::Sacrifice { n: 1, valid });
                (Zone::Hand, c)
            }
            _ => return None,
        };
        // 前提（潜伏要同类生物打过人、乱斗要这回合弃过、潜行要在阻挡之后……）和列合法动作同一处判：
        // 直接提交的施放也要过这一关，不能只靠列表不列
        if !self.kw_alt_casts(card, found.0).contains(&alt) {
            return None;
        }
        Some(found)
    }

    /// 替代施放方式自带的时机：潜行、供品可以在能施放瞬间的时候施放。
    pub(crate) fn kw_alt_timing(&self, alt: Option<AltCast>) -> bool {
        matches!(alt, Some(AltCast::Sneak | AltCast::Offering))
    }

    /// 如同有闪现一般施放：多付费用的要真付了（`strict`），之后牺牲的总可以。
    pub(crate) fn kw_flash_timing(&self, card: ObjectId, choices: &Choices, strict: bool) -> bool {
        let kws = &self.chars(card).keywords;
        if kws.contains(&Keyword::MayFlashSac) {
            return true;
        }
        kws.iter().any(|k| matches!(k, Keyword::MayFlashCost(_))) && (!strict || self.kw_paid_bits(card, choices) & paid::FLASH != 0)
    }

    /// 按局面、按付的东西减的通用费用（不屈、涌现、和鸣）。
    pub(crate) fn kw_cost_delta(&self, player: PlayerId, card: ObjectId, choices: &Choices) -> i32 {
        let mut delta = 0;
        if self.chars(card).has(&Keyword::Undaunted) {
            delta -= self.opponents(player).len() as i32;
        }
        if choices.assist.is_some() {
            delta -= self.kw.assist_paid.unwrap_or(0) as i32;
        }
        match choices.alt {
            Some(AltCast::Emerge) => {
                let sac = choices.sacrifice.first().or_else(|| choices.cost_picks.iter().flatten().next());
                if let Some(&s) = sac {
                    delta -= self.mana_value_of(s) as i32;
                }
            }
            Some(AltCast::Harmonize) => {
                if let Some(&t) = choices.tap.first() {
                    delta -= self.chars(t).power.unwrap_or(0).max(0);
                }
            }
            _ => {}
        }
        delta
    }

    /// 供品：减去牺牲的那个永久物的法术力费用（有色的先减同色，剩下的减通用）。
    pub(crate) fn kw_adjust_mana(&self, card: ObjectId, choices: &Choices, mana: &mut ManaCost) {
        if choices.alt != Some(AltCast::Offering) {
            return;
        }
        let sac = choices.sacrifice.first().or_else(|| choices.cost_picks.iter().flatten().next());
        let Some(&s) = sac else { return };
        let off = self.obj(s).def.mana_cost.clone();
        let _ = card;
        let mut left = off.generic;
        for i in 0..5 {
            let k = mana.colored[i].min(off.colored[i]);
            mana.colored[i] -= k;
            left += off.colored[i] - k;
        }
        *mana = mana.reduce_generic(left);
    }

    /// 和鸣横置的生物：至多一个，你操控的未横置生物。
    pub(crate) fn kw_alt_taps_ok(&self, player: PlayerId, choices: &Choices) -> Option<bool> {
        if choices.alt != Some(AltCast::Harmonize) {
            return None;
        }
        Some(choices.tap.len() <= 1 && choices.tap.iter().all(|&t| self.is_on_battlefield(t) && self.obj(t).controller == player && !self.obj(t).tapped && self.is_creature(t)))
    }

    /// 和鸣可以横置的生物（列合法动作用）。AI 的枚举只取力量最高的三个；
    /// 真人点牌时（放宽上限）列全：横哪个是牌手的事，力量小的也可能正是他想横的（留着大的进攻）。
    pub(crate) fn harmonize_taps(&self, player: PlayerId) -> Vec<ObjectId> {
        let mut v: Vec<ObjectId> = self.permanents_of(player).into_iter().filter(|&t| !self.obj(t).tapped && self.is_creature(t)).collect();
        v.sort_by_key(|&t| std::cmp::Reverse(self.chars(t).power.unwrap_or(0)));
        if !crate::casting::actions::enum_wide() {
            v.truncate(3);
        }
        v
    }

    /// 原型施放的那一面：法术力费用、颜色、攻防换成原型的（702.160）。
    pub(crate) fn prototype_def(&self, card: ObjectId) -> Option<Arc<CardDef>> {
        let base = &self.obj(card).card;
        let (cost, p, t) = base.keywords.iter().find_map(|k| if let Keyword::Prototype(c, p, t) = k { Some((c.clone(), *p, *t)) } else { None })?;
        let mut d = (**base).clone();
        d.colors = cost.mana.colors();
        d.mana_cost = cost.mana;
        d.pt = Some((p, t));
        Some(Arc::new(d))
    }

    /// 以某种关键字方式施放时，咒语是哪一面（原型、劈裂）。
    pub(crate) fn kw_cast_def(&self, card: ObjectId, c: &Choices) -> Option<Arc<CardDef>> {
        match c.alt {
            Some(AltCast::Prototype) => self.prototype_def(card),
            // 劈裂：换成去掉方括号字样的那一版咒语
            Some(AltCast::Cleave) => {
                let base = &self.obj(card).def;
                let spell = base.ext.cleave.clone()?;
                let mut d = (**base).clone();
                d.spell = Some(spell);
                Some(Arc::new(d))
            }
            _ => None,
        }
    }

    /// 唤醒：咒语另多一个目标位「你操控的地」，结算最后让它带指示物成为 0/0 元素生物、有敏捷。
    pub(crate) fn awaken_compose(&self, card: ObjectId, ab: &mut Ability) {
        let n = self.chars(card).keywords.iter().find_map(|k| if let Keyword::Awaken(n, _) = k { Some(*n) } else { None }).unwrap_or(0);
        let slot = ab.slots.len();
        ab.slots.push(TargetSlot { valid: crate::card::ValidExpr::parse("Land.YouCtrl").expect("固定写法"), zone: Zone::Battlefield, min: 1, max: 1, count: None });
        let node = |effect| Node { effect, condition: None, optional: false };
        ab.nodes.push(node(Effect::PutCounter { kind: CounterKind::P1P1, amount: Amount::Fixed(n as i32), who: Who::Slot(slot) }));
        ab.nodes.push(node(Effect::Animate {
            who: Who::Slot(slot),
            mods: vec![AnimateMod::Power(Amount::Fixed(0)), AnimateMod::Toughness(Amount::Fixed(0)), AnimateMod::Type(CardType::Creature), AnimateMod::Subtype("Elemental".into()), AnimateMod::Keyword(Keyword::Haste)],
            permanent: true,
        }));
    }

    /// 施放后按方式补记：和鸣之后放逐、潜行要进攻谁、完化用生命付了几个、不在法术时机施放的闪现牌。
    pub(crate) fn alt_after_cast(&mut self, player: PlayerId, on_stack: ObjectId, choices: &Choices, returned: &[ObjectId]) {
        let sorcery_time = self.active == player && self.step.is_main() && self.stack.len() <= 1;
        let mayflashsac = self.chars(on_stack).has(&Keyword::MayFlashSac);
        let o = self.obj_mut(on_stack);
        match choices.alt {
            // 和鸣、Beam me up：离开堆叠时放逐（同返照）
            Some(AltCast::Harmonize | AltCast::BeamMeUp) => o.flashback = true,
            _ => {}
        }
        o.ext.phyrexian_life = choices.phyrexian_life.min(255) as u8;
        if mayflashsac && !sorcery_time {
            o.ext.sac_at_cleanup = true;
        }
        if choices.alt == Some(AltCast::Sneak) {
            let d = returned.iter().find_map(|&r| self.combat.as_ref().and_then(|c| c.attackers.iter().find(|(a, _)| *a == r).map(|(_, d)| *d)));
            self.obj_mut(on_stack).ext.sneak_defender = d;
        }
    }

    /// 以替代方式施放的永久物进场时：原型的样子、迫临的时间指示物、潜行横置着进攻。
    pub(crate) fn alt_entering(&mut self, id: ObjectId) {
        let e = self.obj(id).ext;
        match e.alt {
            Some(AltCast::Prototype) => {
                if let Some(d) = self.prototype_def(id) {
                    self.set_face(id, d);
                }
            }
            Some(AltCast::Impending) => {
                let n = self.obj(id).def.keywords.iter().find_map(|k| if let Keyword::Impending(n, _) = k { Some(*n) } else { None }).unwrap_or(0);
                self.add_entering_counters(id, CounterKind::Named("TIME".into()), n as i32);
            }
            // 下一个结束步骤要走的：进场时记一次（ObjExt::end_due），触发即清。
            // 跃迁只看是不是付了跃迁费用，不看关键字还在不在：坚定副官塔努科只给手里的牌跃迁，进了战场就没有了
            Some(alt @ (AltCast::Dash | AltCast::Blitz | AltCast::Warp)) => {
                let o = self.obj_mut(id);
                o.ext.end_due = Some(match alt {
                    AltCast::Dash => EndAction::ReturnToHand,
                    AltCast::Blitz => EndAction::Sacrifice,
                    _ => EndAction::WarpExile,
                });
                o.ext.end_due_by = Some(o.controller);
            }
            Some(AltCast::Sneak) if self.obj(id).def.types.has(CardType::Creature) => {
                self.obj_mut(id).tapped = true;
                if let (Some(d), Some(c)) = (e.sneak_defender, self.combat.as_mut()) {
                    c.attackers.push((id, d));
                }
            }
            _ => {}
        }
    }

    /// 完化：用生命付了几个菲瑞克西亚符号，就少进场几个×2 忠诚指示物（702.150a）。
    pub(crate) fn compleated_entered(&mut self, id: ObjectId) {
        let n = self.obj(id).ext.phyrexian_life as i32;
        if n > 0 && self.obj(id).def.keywords.contains(&Keyword::Compleated) {
            let k = CounterKind::loyalty();
            let o = self.obj_mut(id);
            let have = o.counters.get(&k).copied().unwrap_or(0);
            o.counters.insert(k, have.saturating_sub(n.saturating_mul(2)).max(0));
        }
    }

    /// 迫临的「不是生物」：有时间指示物时去掉生物类别。
    pub(crate) fn impending_not_creature(&self, id: ObjectId) -> bool {
        let o = self.obj(id);
        o.ext.alt == Some(AltCast::Impending) && o.counters.get(&CounterKind::Named("TIME".into())).copied().unwrap_or(0) > 0 && o.def.keywords.iter().any(|k| matches!(k, Keyword::Impending(..)))
    }

    /// 这一块在回合里的记录：弃过的牌（乱斗）、对牌手造成战斗伤害的生物（跑酷、潜伏）。
    pub(crate) fn note_alt_stats(&mut self, ev: &Event) {
        match ev {
            Event::Discarded { card, .. } => self.kw.discarded_turn.push(*card),
            Event::Damage { source, target: Target::Player(_), combat: true, .. } => {
                let c = self.chars(*source);
                let hit = crate::keywords::Hit {
                    player: self.obj(*source).controller,
                    types: c.types.subtypes.iter().filter(|s| crate::filter::valid::is_creature_type(s)).cloned().collect(),
                    changeling: c.has(&Keyword::Changeling),
                    // 自由奔跑认「刺客或指挥官」（702.180a）
                    assassin: crate::filter::valid::has_subtype(c, "Assassin") || self.is_commander(*source),
                };
                self.kw.hits.push(hit);
            }
            _ => {}
        }
    }

    /// 结束步骤：迫临移去时间指示物（每个结束步骤都来）。跃迁的放逐是一次性的，在 `ObjExt::end_due`。
    pub(crate) fn collect_alt_end_triggers(&mut self, ev: &Event, found: &mut Vec<PendingTrigger>) {
        let Event::StepBegan { step: Step::End, active, .. } = ev else { return };
        let active = *active;
        for id in self.battlefield.clone() {
            let o = self.obj(id);
            let mut push = |k: KwEffect| {
                found.push(PendingTrigger {
                    source: id,
                    controller: o.controller,
                    ability: Arc::new(Ability { slots: vec![], nodes: vec![Node { effect: Effect::Keyword(k), condition: None, optional: false }], modes: None }),
                    optional: false,
                    ctx: TriggerCtx { card: Some(id), ..TriggerCtx::default() },
                });
            };
            if self.same_team(o.controller, active) && self.impending_not_creature(id) {
                push(KwEffect::TickDown(CounterKind::Named("TIME".into())));
            }
        }
    }

    /// 清除步骤开始时：不在法术时机当闪现施放的牌要牺牲。这是延迟触发：上堆叠、只触发一次，
    /// 清除步骤里有触发就给优先权、之后再来一个清除步骤（514.3a，finish_cleanup）。原来到点直接牺牲、记号也不清
    pub(crate) fn cleanup_sacrifices(&mut self) {
        for id in self.battlefield.clone() {
            if std::mem::take(&mut self.obj_mut(id).ext.sac_at_cleanup) {
                let controller = self.obj(id).controller;
                let ability = Ability { slots: vec![], nodes: vec![Node { effect: Effect::Keyword(KwEffect::EndOfTurn(EndAction::Sacrifice)), condition: None, optional: false }], modes: None };
                self.pending_triggers.push(PendingTrigger { source: id, controller, ability: Arc::new(ability), optional: false, ctx: TriggerCtx { card: Some(id), ..TriggerCtx::default() } });
            }
        }
    }
}
