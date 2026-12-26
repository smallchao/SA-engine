//! 施放时的关键字长尾：可选的附加费用（交易、伤亡、子嗣、赠礼、共谋、协力、连用）、
//! 可重复的附加费用（多重增幅、复制、班组）、按模式／目标加的费用（升级、狂欢、分级、奋战）、
//! 超载（「目标」改成「每个」）与连结（把手里别的牌的效果接到咒语上）。
//!
//! 这些都在 601.2b–f 一次定下：选择写在 [`Choices`] 里（`optional_costs`、`times`、`tap`、`splice`、`gift_to`），
//! 施放后记进 ObjExt，结算和进场时再看。

use crate::card::ability::{Effect, Node};
use crate::card::keyword::additions::KwEffect;
use crate::card::{Ability, CardDef, CardType, Cost, Keyword};
use crate::decision::{AltCast, Choices, EngineError};
use crate::ids::{ObjectId, PlayerId};
use crate::mana::ManaCost;
use crate::state::{Game, Target, Zone};

use crate::keywords::cast::OptKind;
use crate::keywords::paid;

fn err(s: impl Into<String>) -> EngineError {
    EngineError::Illegal(s.into())
}

impl OptKind {
    /// 付了这项可选费用时在 ObjExt 上记的位。
    pub(crate) fn bit(self) -> u16 {
        match self {
            OptKind::Entwine => paid::ENTWINE,
            OptKind::Offspring => paid::OFFSPRING,
            OptKind::Bargain => paid::BARGAIN,
            OptKind::Casualty => paid::CASUALTY,
            OptKind::Gift => paid::GIFT,
            OptKind::Conspire => paid::CONSPIRE,
            OptKind::Teamwork => paid::TEAMWORK,
            OptKind::FlashCost => paid::FLASH,
            OptKind::Kicker2 => paid::KICKER2,
            OptKind::Buyback | OptKind::Optional | OptKind::CostMod(_) => 0,
        }
    }
}

impl Game {
    /// 关键字给的可选附加费用（接在买回、卡面可选费用之后）。
    pub(crate) fn kw_optional_costs(&self, card: ObjectId) -> Vec<(OptKind, Cost)> {
        let parse = |s: &str| Cost::parse(s).expect("固定写法");
        // 施放时作为咒语才获得的也算（Anhelo「你每回合施放的第一个瞬间或法术咒语具有伤亡 2」，601.3e 往前看）
        self.cast_keywords(card)
            .iter()
            .filter_map(|k| {
                Some(match k {
                    Keyword::Entwine(c) => (OptKind::Entwine, c.clone()),
                    Keyword::Offspring(c) => (OptKind::Offspring, c.clone()),
                    Keyword::Bargain => (OptKind::Bargain, parse("Sac<1/Artifact;Enchantment;Permanent.token>")),
                    Keyword::Casualty(n) => (OptKind::Casualty, parse(&format!("Sac<1/Creature.powerGE{n}>"))),
                    Keyword::CasualtyX => (OptKind::Casualty, parse("Sac<1/Creature>")),
                    Keyword::Gift => (OptKind::Gift, Cost::default()),
                    Keyword::Conspire => (OptKind::Conspire, Cost::default()),
                    Keyword::Teamwork(_) => (OptKind::Teamwork, Cost::default()),
                    Keyword::MayFlashCost(c) => (OptKind::FlashCost, c.clone()),
                    Keyword::Kicker2(c) => (OptKind::Kicker2, c.clone()),
                    _ => return None,
                })
            })
            .collect()
    }

    /// 这次施放付了哪些关键字的可选费用（位）。
    pub(crate) fn kw_paid_bits(&self, card: ObjectId, choices: &Choices) -> u16 {
        self.kw_paid_bits_by(self.caster_of(card), card, choices)
    }

    /// 同上，写明由谁施放。
    pub(crate) fn kw_paid_bits_by(&self, player: PlayerId, card: ObjectId, choices: &Choices) -> u16 {
        if choices.optional_costs.is_empty() {
            return 0;
        }
        let opts = self.optional_costs_by(player, card, choices);
        choices.optional_costs.iter().filter_map(|&i| opts.get(i)).fold(0, |acc, (k, _)| acc | k.bit())
    }

    /// 可重复的附加费用（多重增幅、复制、班组）。
    /// 被授予的也算（「你施放的瞬间与法术咒语具有复诵」，Djinn Illuminatus），看施放的那一面。
    pub(crate) fn repeatable_cost(&self, card: ObjectId, choices: &Choices) -> Option<Cost> {
        self.cast_view(card, choices).cast_keywords(card).iter().find_map(|k| match k {
            Keyword::Multikicker(c) | Keyword::PayTimes(c) | Keyword::Replicate(c) | Keyword::Squad(c) => Some(c.clone()),
            _ => None,
        })
    }

    /// 可重复的附加费用是不是复制（施放前、牌还在原区时看）。
    pub(crate) fn repeatable_is_replicate(&self, card: ObjectId, choices: &Choices) -> bool {
        self.cast_view(card, choices).cast_keywords(card).iter().find(|k| matches!(k, Keyword::Multikicker(_) | Keyword::PayTimes(_) | Keyword::Replicate(_) | Keyword::Squad(_))).is_some_and(|k| matches!(k, Keyword::Replicate(_)))
    }

    /// 关键字按选择另加的费用：付几次的、按模式的、按目标数的、连结的（601.2f）。
    pub(crate) fn kw_extra_cost(&self, card: ObjectId, def: &CardDef, choices: &Choices, mana: &mut ManaCost, parts: &mut Vec<crate::card::CostPart>) -> Result<(), EngineError> {
        let mut add = |c: &Cost, n: u32| {
            if n > 0 {
                let c = c.times(n);
                *mana = mana.plus(&c.mana);
                parts.extend(c.parts);
            }
        };
        if choices.times > 0 {
            let c = self.repeatable_cost(card, choices).ok_or_else(|| err("这张牌没有可重复的附加费用"))?;
            add(&c, choices.times);
        }
        let kws = &self.cast_keywords(card);
        let extra_modes = choices.modes.len().saturating_sub(1) as u32;
        let targets: u32 = choices.targets.iter().map(|t| t.len() as u32).sum();
        for k in kws {
            match k {
                Keyword::Escalate(c) => add(c, extra_modes),
                Keyword::Strive(c) => add(c, targets.saturating_sub(1)),
                _ => {}
            }
        }
        // 狂欢、分级，以及模式各自带费用的模式咒语（Growth Charm）
        if kws.iter().any(|k| matches!(k, Keyword::Spree | Keyword::Tiered)) || !def.ext.mode_costs.is_empty() {
            for &m in &choices.modes {
                let c = def.ext.mode_costs.get(m).ok_or_else(|| err("模式没有附加费用"))?;
                add(c, 1);
            }
        }
        for &s in &choices.splice {
            let c = self.splice_cost(s).ok_or_else(|| err("这张牌没有连结"))?;
            add(&c, 1);
        }
        Ok(())
    }

    fn splice_cost(&self, card: ObjectId) -> Option<Cost> {
        self.chars(card).keywords.iter().find_map(|k| if let Keyword::Splice(_, c) = k { Some(c.clone()) } else { None })
    }

    /// 能连结到这个咒语上的手牌（702.47a：连结对象要符合，而且不是这个咒语自己）。
    fn splice_candidates(&self, player: PlayerId, spell: ObjectId, def: &CardDef) -> Vec<ObjectId> {
        let is_spell = def.spell.is_some();
        self.player(player)
            .hand
            .iter()
            .copied()
            .filter(|&c| c != spell && is_spell)
            .filter(|&c| {
                self.chars(c).keywords.iter().any(|k| matches!(k, Keyword::Splice(v, _) if self.def_matches_spell_type(v, def)))
                    && self.obj(c).def.spell.as_ref().is_some_and(|s| s.modes.is_none())
            })
            .collect()
    }

    /// 连结的对象只看咒语的类别（秘教、瞬间、法术）。
    fn def_matches_spell_type(&self, v: &crate::card::ValidExpr, def: &CardDef) -> bool {
        use crate::card::filter::valid::Prop;
        v.alts.iter().any(|a| {
            a.props.iter().all(|p| match p {
                Prop::Type(t) => def.types.has(*t),
                Prop::Subtype(s) => def.types.has_subtype(s),
                _ => false,
            })
        })
    }

    /// 关键字这一块对施放选择的额外校验：横置的生物、连结的牌、赠礼对象、连用的模式。
    pub(crate) fn kw_check_cast(&self, player: PlayerId, card: ObjectId, def: &CardDef, choices: &Choices) -> Result<(), EngineError> {
        let bits = self.kw_paid_bits(card, choices);
        // 共谋、协力横置的生物
        let mut u = choices.tap.clone();
        u.sort();
        u.dedup();
        if u.len() != choices.tap.len() {
            return Err(err("横置的生物重复"));
        }
        let mine_untapped = |id: ObjectId| self.is_on_battlefield(id) && self.obj(id).controller == player && !self.obj(id).tapped && self.is_creature(id);
        if let Some(ok) = self.kw_alt_taps_ok(player, choices) {
            if !ok {
                return Err(err("和鸣只能横置你的一个未横置生物"));
            }
        } else if bits & paid::CONSPIRE != 0 {
            let colors = &self.chars(card).colors;
            let share = |id: ObjectId| self.chars(id).colors.iter().any(|c| colors.contains(c));
            if choices.tap.len() != 2 || !choices.tap.iter().all(|&t| mine_untapped(t) && share(t)) {
                return Err(err("共谋要横置两个与它有共同颜色的未横置生物"));
            }
        } else if bits & paid::TEAMWORK != 0 {
            let need = self.chars(card).keywords.iter().find_map(|k| if let Keyword::Teamwork(n) = k { Some(*n as i32) } else { None }).unwrap_or(0);
            let power: i32 = choices.tap.iter().map(|&t| self.chars(t).power.unwrap_or(0).max(0)).sum();
            if !choices.tap.iter().all(|&t| mine_untapped(t)) || power < need {
                return Err(err("协力要横置总力量够的未横置生物"));
            }
        } else if !choices.tap.is_empty() {
            return Err(err("施放不横置生物作费用"));
        }
        if let Some(h) = choices.assist {
            if h == player || !self.alive().contains(&h) || !self.has_assist(card) {
                return Err(err("不能这样协助"));
            }
        }
        if choices.times > 0 && self.repeatable_cost(card, choices).is_none() {
            return Err(err("这张牌没有可重复的附加费用"));
        }
        // 赠礼
        match (bits & paid::GIFT != 0, choices.gift_to) {
            (true, Some(p)) if self.opponents(player).contains(&p) => {}
            (false, None) => {}
            _ => return Err(err("赠礼要许给一位对手")),
        }
        // 连结
        if !choices.splice.is_empty() {
            let ok = self.splice_candidates(player, card, def);
            let mut s = choices.splice.clone();
            s.sort();
            s.dedup();
            if s.len() != choices.splice.len() || !choices.splice.iter().all(|c| ok.contains(c)) {
                return Err(err("不能连结这些牌"));
            }
        }
        // 连用：选全部模式
        if bits & paid::ENTWINE != 0 {
            let n = def.spell.as_ref().and_then(|s| s.modes.as_ref()).map_or(0, |m| m.choices.len());
            let mut m = choices.modes.clone();
            m.sort();
            if m != (0..n).collect::<Vec<_>>() {
                return Err(err("连用要选全部模式"));
            }
        }
        Ok(())
    }

    /// 连用付了时模式可以超过上限（全选）。
    pub(crate) fn kw_modes_unbounded(&self, card: ObjectId, choices: &Choices) -> bool {
        self.kw_paid_bits(card, choices) & paid::ENTWINE != 0
    }

    /// 施放时咒语的实际异能：超载把目标位变成「每个」，连结接上别的牌的效果，赠礼先给出赠礼。
    pub(crate) fn kw_compose_spell(&self, card: ObjectId, def: &CardDef, mut ab: Ability, choices: &Choices) -> Ability {
        if choices.alt == Some(AltCast::Overload) {
            for s in &mut ab.slots {
                s.min = 0;
                s.max = 0;
            }
        }
        if choices.alt == Some(AltCast::Awaken) {
            self.awaken_compose(card, &mut ab);
        }
        // 目标数随「许没许赠礼」变的（Into the Flood Maw：许了改指定非地永久物）：许不许在选目标之前定（601.2b），
        // 这时还没记进对象，按这次的选择把「许了取前一个、没许取后一个」定成定数
        for s in &mut ab.slots {
            if let Some(c) = s.count.as_mut() {
                for a in [&mut c.min, &mut c.max].into_iter().flatten() {
                    gift_fixed(a, choices.gift_to.is_some());
                }
            }
        }
        if choices.alt == Some(AltCast::Mutate) {
            self.mutate_compose(&mut ab);
        }
        // 瞬间、法术上的编码、史诗、萦绕：结算最后再做
        if !def.types.is_permanent() {
            for (k, e) in [(Keyword::Cipher, KwEffect::CipherEncode), (Keyword::Epic, KwEffect::EpicStart), (Keyword::Haunt, KwEffect::HauntMark)] {
                if def.keywords.contains(&k) {
                    ab.nodes.push(Node { effect: Effect::Keyword(e), condition: None, optional: false });
                }
            }
        }
        // 瞬间、法术上的晋升：结算时先看（702.131b）
        if !def.types.is_permanent() && def.keywords.contains(&Keyword::Ascend) {
            ab.nodes.insert(0, Node { effect: Effect::Keyword(KwEffect::Ascend), condition: None, optional: false });
        }
        for &s in &choices.splice {
            let Some(extra) = self.obj(s).def.spell.clone() else { continue };
            let offset = ab.slots.len();
            ab.slots.extend(extra.slots.iter().cloned());
            ab.nodes.extend(extra.nodes.iter().map(|n| n.shifted(offset)));
        }
        let _ = card;
        if choices.gift_to.is_some() && !def.types.is_permanent() && def.ext.gift.is_some() {
            ab.nodes.insert(0, Node { effect: Effect::Keyword(KwEffect::Gift), condition: None, optional: false });
        }
        ab
    }

    /// 施放成功后：记下付了什么，横置共谋、协力的生物。
    pub(crate) fn kw_after_cast(&mut self, on_stack: ObjectId, bits: u16, choices: &Choices, payment: &crate::casting::costs::Payment) {
        let multikicker = self.chars(on_stack).keywords.iter().any(|k| matches!(k, Keyword::Multikicker(_)));
        // 付了几点、哪几种颜色的法术力（日光、递增）
        let mut colors = 0u8;
        for i in 0..5 {
            if payment.from_pool[i] > 0 {
                colors |= 1 << i;
            }
        }
        for (_, _, c) in &payment.tap {
            if let Some(c) = c {
                colors |= 1 << c.index();
            }
        }
        let spent = payment.from_pool.iter().sum::<u32>() + payment.tap.len() as u32;
        let bits = bits | if choices.kicked { paid::KICKER1 } else { 0 };
        let kicked2 = bits & paid::KICKER2 != 0;
        if kicked2 {
            self.obj_mut(on_stack).kicked = true;
            if let Some(item) = self.stack.last_mut() {
                item.kicked = true;
            }
        }
        {
            let o = self.obj_mut(on_stack);
            o.ext.colors_spent = colors;
            o.ext.mana_spent = spent.min(u16::MAX as u32) as u16;
            o.ext.kw_paid = bits;
            o.ext.times = choices.times;
            o.ext.gift_to = choices.gift_to;
            if multikicker && choices.times > 0 {
                o.kicked = true;
            }
        }
        if multikicker && choices.times > 0 {
            if let Some(item) = self.stack.last_mut() {
                item.kicked = true;
            }
        }
        for &t in &choices.tap {
            self.tap(t);
        }
    }

    /// 超载的咒语结算时，目标位指的是「每个」符合的（不取目标，辟邪、帷幕挡不住）。
    pub(crate) fn overload_who(&self, slot: usize, item: &crate::state::StackItem) -> Option<Vec<Target>> {
        let card = item.card?;
        if self.obj(card).ext.alt != Some(AltCast::Overload) {
            return None;
        }
        let s = item.ability.as_ref()?.slots.get(slot)?;
        let mut out: Vec<Target> = Vec::new();
        if s.valid.allows_players() {
            out.extend(self.alive().into_iter().filter(|&p| self.player_matches_from(&s.valid, p, item.controller, Some(item.source))).map(Target::Player));
        }
        // 目标位指的哪个区就看哪个区（米捷兹的精研：「每张在你坟墓场中且为瞬间或法术的牌」）
        for z in crate::filter::targets::slot_zones(s) {
            let pool: Vec<ObjectId> = match z {
                Zone::Battlefield => self.battlefield.clone(),
                Zone::Graveyard => self.players.iter().flat_map(|p| p.graveyard.iter().copied()).collect(),
                Zone::Exile => self.players.iter().flat_map(|p| p.exile.iter().copied()).collect(),
                _ => vec![],
            };
            out.extend(pool.into_iter().filter(|&id| self.card_matches(&s.valid, id, item.source, item.controller)).map(Target::Object));
        }
        Some(out)
    }

    /// 可重复的附加费用列哪几种次数：付得起几次就列到几次（702.33c 等：次数不限）。
    /// 每次不花法术力的没有天然上限，照旧只列头几种；AI 的枚举除头几种外只多列「付满」那一种。最多到 X_MAX 次。
    fn repeat_times(&self, player: PlayerId, card: ObjectId, cost: &Cost, base: &Choices) -> Vec<u32> {
        const FEW: u32 = 3;
        if cost.mana.is_free() {
            return (1..=FEW).collect();
        }
        let ok = |t: u32| {
            let c = Choices { times: t, ..base.clone() };
            self.cast_cost(player, card, &c).is_ok_and(|cc| self.plan_payment_opts(player, &cc.mana, &[card], &cc.opts).is_some())
        };
        // 次数越多越贵：找付得起的最大次数
        if !ok(FEW + 1) {
            return (1..=FEW).collect();
        }
        let lo = crate::casting::announce::max_payable(FEW + 1, crate::casting::announce::X_MAX, ok);
        if crate::casting::actions::enum_wide() {
            // 次数太多时只列最大的一段和最小的（没列的由外壳在玩家填了以后单独校验），从小到大
            let mut v = crate::casting::announce::thin_xs((1..=lo).rev().collect(), crate::casting::announce::X_LISTED_WIDE);
            v.reverse();
            v
        } else {
            (1..=FEW).chain([lo]).collect()
        }
    }

    /// 在基本选法之上，关键字给的几种变化：付几次、连结哪张、赠礼许给谁、横置哪些生物（列合法动作用，各取少数几种）。
    pub(crate) fn kw_cast_variants(&self, player: PlayerId, card: ObjectId, base: &Choices) -> Vec<Choices> {
        let mut out = vec![base.clone()];
        let bits = self.kw_paid_bits(card, base);
        // AI 的枚举各取头几种；真人点牌时（放宽上限）列全，不然排在后面的那些在界面上点不了
        let few = if crate::casting::actions::enum_wide() { usize::MAX } else { 3 };
        if let Some(cost) = self.repeatable_cost(card, base) {
            let mut more = Vec::new();
            for c in &out {
                for t in self.repeat_times(player, card, &cost, c) {
                    more.push(Choices { times: t, ..c.clone() });
                }
            }
            out.extend(more);
        }
        let def = self.cast_def(card, base);
        let splices = self.splice_candidates(player, card, &def);
        if !splices.is_empty() {
            let mut more = Vec::new();
            for c in &out {
                for &s in splices.iter().take(few) {
                    more.push(Choices { splice: vec![s], ..c.clone() });
                }
            }
            out.extend(more);
        }
        if bits & paid::GIFT != 0 {
            let opps = self.opponents(player);
            out = out.into_iter().flat_map(|c| opps.iter().map(move |&p| Choices { gift_to: Some(p), ..c.clone() })).collect();
        }
        if self.has_assist(card) {
            let helpers: Vec<PlayerId> = self.alive().into_iter().filter(|&p| p != player).take(few).collect();
            let mut more = Vec::new();
            for c in &out {
                for &h in &helpers {
                    more.push(Choices { assist: Some(h), ..c.clone() });
                }
            }
            out.extend(more);
        }
        if base.alt == Some(AltCast::Harmonize) {
            let taps = self.harmonize_taps(player);
            out = out.into_iter().flat_map(|c| std::iter::once(c.clone()).chain(taps.iter().map(move |&t| Choices { tap: vec![t], ..c.clone() }))).collect();
        }
        if bits & (paid::CONSPIRE | paid::TEAMWORK) != 0 {
            let sets = self.tap_sets(player, card, bits);
            out = out.into_iter().flat_map(|c| sets.iter().map(move |t| Choices { tap: t.clone(), ..c.clone() })).collect();
        }
        out
    }

    /// 共谋、协力可以横置的几组生物。
    fn tap_sets(&self, player: PlayerId, card: ObjectId, bits: u16) -> Vec<Vec<ObjectId>> {
        let mine: Vec<ObjectId> = self.permanents_of(player).into_iter().filter(|&id| !self.obj(id).tapped && self.is_creature(id)).collect();
        let mut out = Vec::new();
        // AI 的枚举只取头四组；真人点牌时（放宽上限）多列，横哪几个由牌手挑
        let cap = if crate::casting::actions::enum_wide() { 64 } else { 4 };
        if bits & paid::CONSPIRE != 0 {
            let colors = self.chars(card).colors.clone();
            let ok: Vec<ObjectId> = mine.into_iter().filter(|&id| self.chars(id).colors.iter().any(|c| colors.contains(c))).collect();
            for set in crate::casting::actions::combos(ok.len(), 2, 2).into_iter().take(cap) {
                out.push(set.into_iter().map(|i| ok[i]).collect());
            }
        } else {
            let need = self.chars(card).keywords.iter().find_map(|k| if let Keyword::Teamwork(n) = k { Some(*n as i32) } else { None }).unwrap_or(0);
            let power = |set: &[usize]| set.iter().map(|&i| self.chars(mine[i]).power.unwrap_or(0).max(0)).sum::<i32>();
            for set in crate::casting::actions::combos(mine.len(), 1, mine.len().min(5)) {
                if power(&set) >= need && set.iter().all(|&skip| power(&set.iter().copied().filter(|&i| i != skip).collect::<Vec<_>>()) < need) {
                    out.push(set.into_iter().map(|i| mine[i]).collect());
                    if out.len() >= cap {
                        break;
                    }
                }
            }
        }
        out
    }

    /// 付了子嗣／班组、许了赠礼的永久物进场时的触发（以及交易等只看条件的，不在这里）。
    pub(crate) fn kw_cast_etb_triggers(&self, id: ObjectId) -> Vec<Node> {
        let o = self.obj(id);
        let c = self.chars(id);
        let mut out = Vec::new();
        let kw = |k: KwEffect| Node { effect: Effect::Keyword(k), condition: None, optional: false };
        if o.ext.kw_paid & paid::OFFSPRING != 0 && c.keywords.iter().any(|k| matches!(k, Keyword::Offspring(_))) {
            out.push(kw(KwEffect::TokenCopies { times: 1, one_one: true }));
        }
        if o.ext.times > 0 && c.keywords.iter().any(|k| matches!(k, Keyword::Squad(_))) {
            out.push(kw(KwEffect::TokenCopies { times: o.ext.times, one_one: false }));
        }
        if o.ext.gift_to.is_some() && c.has(&Keyword::Gift) && o.def.ext.gift.is_some() && o.def.types.is_permanent() && !c.is(CardType::Instant) {
            out.push(kw(KwEffect::Gift));
        }
        out
    }
}

/// `Count$PromisedGift.a.b` 这种按赠礼取值的数：按这次施放许没许赠礼定下来。
fn gift_fixed(a: &mut crate::card::Amount, promised: bool) {
    use crate::card::count::CountExpr;
    let crate::card::Amount::Expr(e) = a else { return };
    let CountExpr::Cond { cond, then, els } = e.as_ref() else { return };
    if !matches!(cond.as_ref(), crate::card::ability::Condition::Kw(crate::card::keyword::rare::KwCond::GiftPromised)) {
        return;
    }
    if let CountExpr::Num(n) = if promised { then.as_ref() } else { els.as_ref() } {
        *a = crate::card::Amount::Fixed(*n);
    }
}
