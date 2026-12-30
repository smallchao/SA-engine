//! 费用改变（601.2f、602.2b）：加费、减费、另加有色法术力或别的费用、只管某种施放方式或某类起动式异能。
//!
//! 全部费用改变只有一种表示（`card::cost::change::CostMod`，挂在 `StaticDef::CostChange` 下），也只在这里套：
//! 施放用 [`Game::spell_cost_changes`]，起动用 [`Game::ability_cost_delta`] 与 [`Game::ability_extra_costs`]。
//! 亲和、关键字给的减费（keywords）和「法术力当任意颜色用」（statics）不属于这里。

use crate::card::cost::change::{AbilityWay, CostMod, SpellWay};
use crate::card::{Activated, CardDef, CostPart, Keyword, StaticDef};
use crate::decision::{AltCast, Choices};
use crate::ids::{ObjectId, PlayerId};
use crate::mana::{Color, ManaCost, Shard};
use crate::state::{Game, TriggerCtx};

/// 费用里这种颜色的符号有几个（混血、菲瑞克西亚符号也算）。
fn shard_count(m: &ManaCost, c: Color) -> u32 {
    m.colored[c.index()]
        + m.shards
            .iter()
            .filter(|s| match s {
                Shard::Hybrid(a, b) | Shard::PhyrexianHybrid(a, b) => *a == c || *b == c,
                Shard::TwoOr(a) | Shard::Phyrexian(a) | Shard::ColorlessOr(a) => *a == c,
            })
            .count() as u32
}

impl Game {
    /// 起作用的费用改变：场上的，加上这张牌自己在任何区都起作用的（「这个咒语减费」）。
    fn cost_mods(&self, card: Option<ObjectId>) -> Vec<(ObjectId, CostMod)> {
        let player = card.map(|c| self.obj(c).controller);
        self.cost_mods_in(card.map(|c| (c, &*self.obj(c).def)), player, &TriggerCtx::default())
    }

    /// `card` 带着施放的那一面：自带的减费写在哪一面就只管那一面（模态双面牌背面的「每牺牲一个生物少付 {2}」）。
    /// CR 601.2f / 109.5：牌自身在任何区起作用的费用改变（如从对手放逐区施放绝望终局伊莫库），条件里的「你」是施放者 `caster` 而非原拥有者。
    fn cost_mods_in(&self, card: Option<(ObjectId, &CardDef)>, caster: Option<PlayerId>, ctx: &TriggerCtx) -> Vec<(ObjectId, CostMod)> {
        let own_ok = |s: &crate::card::StaticAbility, c: ObjectId| {
            if self.chars(c).abilities_removed {
                return false;
            }
            let o = self.obj(c);
            let you = caster.unwrap_or(o.controller);
            s.condition.as_ref().map_or(true, |cond| self.condition_at(cond, c, you, o.kicked, o.x, ctx))
        };
        let own = card.into_iter().flat_map(|(c, def)| def.statics.iter().filter(move |s| s.anywhere && own_ok(s, c)).map(move |s| (c, s.def.clone())));
        // 牌在手上、堆叠上获得的「这个咒语减费」（炼金「永久获得『此咒语减少 {1} 来施放』」）；在战场上获得的已在 active_statics_in 里
        let granted = card.filter(|&(c, _)| self.obj(c).zone != crate::state::Zone::Battlefield).into_iter().flat_map(|(c, _)| {
            self.chars(c).granted.iter().filter_map(move |g| match g {
                crate::card::activated::Granted::Static(s) if s.anywhere && own_ok(s, c) => Some((c, s.def.clone())),
                _ => None,
            })
        });
        self.active_statics_in(ctx)
            .into_iter()
            .chain(own)
            .chain(granted)
            .filter_map(|(s, st)| match st {
                StaticDef::CostChange(m) => Some((s, *m)),
                _ => None,
            })
            .collect()
    }

    /// 共同的前提：谁施放、以谁为目标、此刻的步骤与条件、改的是不是这张牌。
    fn cost_mod_applies(&self, m: &CostMod, s: ObjectId, player: PlayerId, card: ObjectId, choices: &Choices) -> bool {
        self.cost_mod_applies_in(m, s, player, card, choices, &TriggerCtx::default())
    }

    /// 起动式异能的费用改变要在这个上下文里判：条件里「本回合起动过的」把正在起动的这一条算进去
    /// （宝条教授「你回合中起动的第一个……」：起动它时它就是第一个，第二个起动时已经有两个）。
    fn activating_ctx(&self, player: PlayerId, source: ObjectId, act: &Activated, choices: &Choices) -> TriggerCtx {
        let mut ctx = TriggerCtx::default();
        ctx.more_mut().activating = Some(self.act_log(player, source, act, choices.targets.iter().flatten().copied().collect()));
        ctx
    }

    fn cost_mod_applies_in(&self, m: &CostMod, s: ObjectId, player: PlayerId, card: ObjectId, choices: &Choices, ctx: &TriggerCtx) -> bool {
        // 601.2f / 109.5：咒语自身的减费／加费（s == card）由施放者操控，其中「你」指施放者而非放逐区里的原拥有者
        let ctl = if s == card { player } else { self.obj(s).controller };
        if m.your_turn && self.active != ctl {
            return false;
        }
        if !m.steps.is_empty() && !m.steps.contains(&self.step) {
            return false;
        }
        if let Some(c) = &m.cond {
            let o = self.obj(s);
            if !self.condition_at(c, s, ctl, o.kicked, o.x, ctx) {
                return false;
            }
        }
        if m.activator.as_ref().is_some_and(|v| !self.player_matches_from(v, player, ctl, Some(s))) {
            return false;
        }
        if m.target.as_ref().is_some_and(|v| choices.targets.iter().flatten().any(|&t| self.target_matches(v, t, s, ctl)) == m.target_unless) {
            return false;
        }
        // 面朝下施放的咒语是 2/2 无名生物（708.4），按施放方式认，不再筛牌
        m.spell == Some(SpellWay::FaceDown) || self.card_matches(&m.valid, card, s, ctl)
    }

    /// 次数（或点数）：按来源算；`relative` 的按施放者与这个咒语算；`per_shard` 的再乘上费用里那种颜色的符号数。
    fn cost_mod_times(&self, m: &CostMod, s: ObjectId, player: PlayerId, card: ObjectId, choices: &Choices, base: &ManaCost) -> i32 {
        let ctl = if s == card { player } else { self.obj(s).controller };
        let n = if let Some(k) = m.per_target {
            choices.targets.iter().flatten().count() as i32 - k
        } else if m.relative {
            // 施放时选的目标与费用改变的宿主放进上下文（「它有几个目标」「宿主选定的颜色里它有几种」，crate::count::history）
            let ctx = TriggerCtx::for_cost(&choices.targets, Some(s));
            self.eval_amount(&m.amount, card, player, choices.x, &ctx)
        } else {
            self.eval_static_amount(&m.amount, Some(s), ctl)
        };
        match m.per_shard {
            Some(c) => n * shard_count(base, c) as i32,
            None => n,
        }
    }

    fn buyback_costs(&self, card: ObjectId) -> Vec<crate::card::Cost> {
        self.chars(card).keywords.iter().filter_map(|k| if let Keyword::Buyback(c) = k { Some(c.clone()) } else { None }).collect()
    }

    fn spell_way_ok(&self, way: &SpellWay, s: ObjectId, player: PlayerId, card: ObjectId, choices: &Choices) -> bool {
        let ctl = if s == card { player } else { self.obj(s).controller };
        match way {
            SpellWay::Any => true,
            SpellWay::Flashback => choices.flashback,
            SpellWay::Dash => choices.alt == Some(AltCast::Dash),
            SpellWay::Blitz => choices.alt == Some(AltCast::Blitz),
            // 可选费用里买回排在最前（Game::optional_costs）
            SpellWay::Buyback => choices.optional_costs.iter().any(|&i| i < self.buyback_costs(card).len()),
            SpellWay::Bargain => self.kw_paid_bits(card, choices) & crate::keywords::paid::BARGAIN != 0,
            SpellWay::FaceDown => choices.face_down,
            SpellWay::Permit => self.stx_way_alt(player, card, choices).is_some(),
            SpellWay::Filter(v) => self.card_matches(v, card, s, ctl),
        }
    }

    pub(crate) fn ability_way_ok(&self, way: &AbilityWay, source: ObjectId, act: &Activated) -> bool {
        use crate::card::activated::limits::restriction_of;
        match way {
            AbilityWay::Any | AbilityWay::AnyWithMana => true,
            AbilityWay::Loyalty => act.is_loyalty(),
            AbilityWay::Equip => self.chars(source).types.has_subtype("Equipment") && matches!(act.ability.nodes.first().map(|n| &n.effect), Some(crate::card::Effect::Attach { .. })),
            AbilityWay::Cycling => crate::keywords::is_cycling(&act.ability),
            AbilityWay::PowerUp => restriction_of(&act.ability).is_some_and(|r| r.power_up),
            AbilityWay::Exhaust => restriction_of(&act.ability).is_some_and(|r| r.exhaust),
            AbilityWay::Ninjutsu => act.ability.nodes.iter().any(|n| matches!(n.effect, crate::card::Effect::Keyword(crate::card::keyword::additions::KwEffect::Ninjutsu))),
            AbilityWay::Boast => restriction_of(&act.ability).is_some_and(|r| r.boast),
            AbilityWay::Embalm(eternal) => act
                .ability
                .nodes
                .iter()
                .any(|n| matches!(n.effect, crate::card::Effect::Keyword(crate::card::keyword::additions::KwEffect::TokenCopyOfCard { eternalize }) if eternalize == *eternal)),
            // 持久（702.107）：横置、只在法术时机、在自己身上放一个 +1/+1 指示物
            AbilityWay::Outlast => {
                act.sorcery_speed
                    && act.cost.tap
                    && self.chars(source).keywords.iter().any(|k| matches!(k, crate::card::Keyword::Outlast(_)))
                    && matches!(act.ability.nodes.first().map(|n| &n.effect), Some(crate::card::Effect::PutCounter { kind: crate::card::CounterKind::P1P1, who: crate::card::Who::Defined(crate::card::Defined::Itself), .. }))
            }
            AbilityWay::Specialize => act.ability.nodes.iter().any(|n| matches!(n.effect, crate::card::Effect::Keyword(crate::card::keyword::additions::KwEffect::Specialize))),
            AbilityWay::TapCost(t) => act.cost.tap == *t,
            AbilityWay::Plot => act.ability.nodes.iter().any(|n| matches!(n.effect, crate::card::Effect::Keyword(crate::card::keyword::additions::KwEffect::Plot))),
            // 法术力异能不走这里（mana_ability_extra）
            AbilityWay::Mana => false,
            AbilityWay::Foretell => crate::keywords::special_action(&act.ability) == Some(crate::card::keyword::additions::KwEffect::Foretell),
            AbilityWay::TurnFaceUp { morph_only } => {
                act.ability.nodes.iter().any(|n| matches!(n.effect, crate::card::Effect::Form(crate::card::faces::FormEffect::TurnUpSpecial)))
                    && (!morph_only || self.obj(source).card.extra.morph.as_ref().is_some_and(|(k, c)| *k != crate::card::faces::MorphKind::Disguise && *c == act.cost))
            }
            AbilityWay::Unlock => act.ability.nodes.iter().any(|n| matches!(n.effect, crate::card::Effect::Form(crate::card::faces::FormEffect::UnlockDoor(_)))),
        }
    }

    /// 这位牌手本回合预示过牌了（预示的牌那回合还在放逐区，不能施放，702.143）。
    fn foretold_this_turn(&self, player: PlayerId) -> bool {
        self.player(player).exile.iter().any(|&c| self.obj(c).ext.foretold_turn == Some(self.turn))
    }

    /// 法术力异能上的费用改变（「这张牌的法术力异能起动时另付 1 点生命」）；不分法术力异能与否的「起动式异能少付／多付 {N}」
    /// （神力神器、心石，605.1a 法术力异能也是起动式异能）也套在这里，减费的下限照 `MinMana$`。
    pub(crate) fn mana_ability_extra(&self, source: ObjectId, mut m: crate::card::ManaAbility) -> crate::card::ManaAbility {
        let player = self.obj(source).controller;
        let (mut delta, mut floor) = (0i32, 0u32);
        for (s, cm) in self.cost_mods(None) {
            let way_ok = match cm.ability {
                Some(AbilityWay::Mana) => true,
                Some(AbilityWay::AnyWithMana) => true,
                Some(AbilityWay::TapCost(t)) => m.cost.tap == t,
                _ => false,
            };
            if !way_ok || !self.cost_mod_applies(&cm, s, player, source, &Choices::default()) {
                continue;
            }
            let n = self.cost_mod_times(&cm, s, player, source, &Choices::default(), &m.cost.mana).max(0);
            if let Some(p) = cm.parts.as_ref().filter(|_| cm.raise) {
                for _ in 0..n {
                    m.cost.parts.extend(p.parts.iter().cloned());
                }
                continue;
            }
            if cm.ability == Some(AbilityWay::Mana) || cm.free || cm.mana.is_some() || cm.parts.is_some() {
                continue;
            }
            delta += if cm.raise { n } else { -n };
            if !cm.raise {
                floor = floor.max(cm.min_mana);
            }
        }
        if delta > 0 {
            m.cost.mana.generic += delta as u32;
        } else if delta < 0 {
            let room = m.cost.mana.mana_value().saturating_sub(floor);
            m.cost.mana = m.cost.mana.reduce_generic(((-delta) as u32).min(room));
        }
        m
    }

    /// 本回合这位牌手已经施放过符合的咒语了（「每回合第一个……咒语」）。
    fn cast_before(&self, player: PlayerId, m: &CostMod, s: ObjectId) -> bool {
        let ctl = self.obj(s).controller;
        self.stx.cast_this_turn.iter().any(|&(p, c, t)| {
            t == self.turn && p == player && self.card_matches(&m.valid, c, s, ctl) && match &m.spell {
                Some(SpellWay::Filter(v)) => self.card_matches(v, c, s, ctl),
                _ => true,
            }
        })
    }

    /// 施放完成（咒语已在堆叠上）：记进本回合施放过的咒语。
    pub(crate) fn note_spell_cast(&mut self, player: PlayerId, on_stack: ObjectId) {
        // 此后随它放逐的牌不再是施放时付费放逐的（crate::track）
        self.track.cast_sealed.insert(on_stack, self.objects.len() as u32);
        let turn = self.turn;
        self.stx.cast_this_turn.retain(|e| e.2 == turn);
        self.stx.cast_this_turn.push((player, on_stack, turn));
    }

    /// 施放费用上套全部费用改变：通用部分的增减返回（与亲和等一起先加后减），有色的直接加减，另加的费用直接加进去。
    pub(crate) fn spell_cost_changes(&self, player: PlayerId, card: ObjectId, choices: &Choices, def: &CardDef, mana: &mut ManaCost, parts: &mut Vec<CostPart>) -> i32 {
        let mut delta = 0i32;
        let mut colored_cut: Vec<(ManaCost, bool)> = Vec::new();
        // 「买回费用减少」只减买回那一部分：几块记忆水晶合起来也减不过买回费用本身
        let mut buyback_left = self.buyback_costs(card).first().map_or(0, |c| c.mana.generic as i32);
        // 可选的那几条：施放者选了付它的费用才生效（费用本身已随可选费用付）
        let opts = self.optional_costs(card);
        let paid_optional = choices.optional_costs.iter().any(|&i| opts.get(i).is_some_and(|(k, _)| *k == crate::keywords::cast::OptKind::Optional));
        let _optional = crate::track::CastingOptionalGuard::enter(card, paid_optional);
        let mut nth_optional = 0u8;
        for (s, m) in self.cost_mods_in(Some((card, def)), Some(player), &TriggerCtx::default()) {
            let Some(way) = &m.spell else { continue };
            if !self.spell_way_ok(way, s, player, card, choices) || !self.cost_mod_applies(&m, s, player, card, choices) {
                continue;
            }
            if m.optional.is_some() {
                let k = nth_optional;
                nth_optional += 1;
                let chosen = opts.iter().position(|(kind, _)| *kind == crate::keywords::cast::OptKind::CostMod(k)).is_some_and(|i| choices.optional_costs.contains(&i));
                if !chosen {
                    continue;
                }
            }
            if m.first_only && self.cast_before(player, &m, s) {
                continue;
            }
            let mut n = self.cost_mod_times(&m, s, player, card, choices, &def.mana_cost);
            if n <= 0 {
                continue;
            }
            match &m.mana {
                None if m.parts.is_none() => {
                    if *way == SpellWay::Buyback && !m.raise {
                        n = n.min(buyback_left);
                        buyback_left -= n;
                    }
                    delta += if m.raise { n } else { -n };
                }
                None => {}
                Some(unit) if m.raise => {
                    for _ in 0..n {
                        *mana = mana.plus(unit);
                    }
                }
                Some(unit) => {
                    delta -= (unit.generic * n as u32) as i32;
                    for _ in 0..n {
                        colored_cut.push((unit.clone(), m.colored_only));
                    }
                }
            }
            if let (true, Some(p)) = (m.raise, &m.parts) {
                for _ in 0..n {
                    parts.extend(p.parts.iter().cloned());
                }
            }
        }
        // 有色减费：先减同色符号，再减含这色的混血符号；还减不掉的抵通用（118.7d）。
        // 「只减有色」（IgnoreGeneric$，墨菲隆）的减不掉就作废。
        for (unit, colored_only) in colored_cut {
            let mut excess = 0u32;
            for c in crate::mana::Color::ALL {
                let i = c.index();
                let mut want = unit.colored[i];
                let cut = want.min(mana.colored[i]);
                mana.colored[i] -= cut;
                want -= cut;
                while want > 0 {
                    let Some(k) = mana.shards.iter().position(|s| s.colors().contains(&c)) else { break };
                    mana.shards.remove(k);
                    want -= 1;
                }
                excess += want;
            }
            let cut = unit.colorless.min(mana.colorless);
            mana.colorless -= cut;
            excess += unit.colorless - cut;
            if !colored_only {
                delta -= excess as i32;
            }
        }
        delta
    }

    /// 施放这张牌时可以另付的费用（可选的费用改变，按 cost_mods 的顺序）。
    pub(crate) fn optional_cost_mods(&self, card: ObjectId) -> Vec<crate::card::Cost> {
        let player = self.obj(card).controller;
        let choices = Choices::default();
        self.cost_mods(Some(card))
            .into_iter()
            .filter(|(s, m)| m.optional.is_some() && m.spell.as_ref().is_some_and(|w| self.spell_way_ok(w, *s, player, card, &choices)) && self.cost_mod_applies(m, *s, player, card, &choices))
            .filter_map(|(_, m)| m.optional)
            .collect()
    }

    /// 改起动费用的：场上的，加上来源自己带的「这个异能减费」（来源在坟场、手牌、放逐区里起动时；在场的已经算在前面）。
    fn ability_cost_mods(&self, player: PlayerId, source: ObjectId, ctx: &TriggerCtx) -> Vec<(ObjectId, CostMod)> {
        let o = self.obj(source);
        let own = (o.zone != crate::state::Zone::Battlefield).then(|| (source, &*o.def));
        self.cost_mods_in(own, own.map(|_| player), ctx)
    }

    /// 起动费用的法术力整个改成 {0}（「付 {0} 而不付充能费用」）。
    pub(crate) fn ability_mana_free(&self, player: PlayerId, source: ObjectId, act: &Activated, choices: &Choices) -> bool {
        let ctx = self.activating_ctx(player, source, act, choices);
        self.ability_cost_mods(player, source, &ctx).into_iter().any(|(s, m)| m.free && m.ability.as_ref().is_some_and(|w| self.ability_way_ok(w, source, act)) && self.cost_mod_applies_in(&m, s, player, source, choices, &ctx))
    }

    /// 起动费用通用部分的增减，以及减费后至少还要付几点（`MinMana$`）。
    pub(crate) fn ability_cost_delta(&self, player: PlayerId, source: ObjectId, act: &Activated, choices: &Choices) -> (i32, u32) {
        let mut delta = 0;
        let mut floor = 0;
        let ctx = self.activating_ctx(player, source, act, choices);
        for (s, m) in self.ability_cost_mods(player, source, &ctx) {
            let Some(way) = &m.ability else { continue };
            if m.free || m.mana.is_some() || m.parts.is_some() || !self.ability_way_ok(way, source, act) || !self.cost_mod_applies_in(&m, s, player, source, choices, &ctx) {
                continue;
            }
            // 「每回合第一次预示」
            if m.first_only && *way == AbilityWay::Foretell && self.foretold_this_turn(player) {
                continue;
            }
            let n = self.cost_mod_times(&m, s, player, source, choices, &act.cost.mana);
            delta += if m.raise { n } else { -n };
            if !m.raise {
                floor = floor.max(m.min_mana);
            }
        }
        (delta, floor)
    }

    /// 起动费用上另加的费用（有色法术力、牺牲、指示物……）：直接改这条异能的费用。
    pub(crate) fn ability_extra_costs(&self, player: PlayerId, source: ObjectId, act: &mut Activated) {
        let base = act.cost.mana.clone();
        let ctx = self.activating_ctx(player, source, act, &Choices::default());
        for (s, m) in self.ability_cost_mods(player, source, &ctx) {
            let Some(way) = &m.ability else { continue };
            if !m.raise || (m.mana.is_none() && m.parts.is_none()) || !self.ability_way_ok(way, source, act) {
                continue;
            }
            if !self.cost_mod_applies_in(&m, s, player, source, &Choices::default(), &ctx) {
                continue;
            }
            let n = self.cost_mod_times(&m, s, player, source, &Choices::default(), &base).max(0);
            for _ in 0..n {
                if let Some(u) = &m.mana {
                    act.cost.mana = act.cost.mana.plus(u);
                }
                if let Some(p) = &m.parts {
                    act.cost.parts.extend(p.parts.iter().cloned());
                }
            }
        }
    }
}
