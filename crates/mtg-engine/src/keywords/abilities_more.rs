//! 关键字长尾给的起动式异能：涂香、永生、腐食、转化、再演、增援、持久、升级、驭乘、强化、变形、合铸、延缓 X。
//! 驭乘和搭乘一样要横置别的生物作费用，挑的生物放在 `Choices::tap`。

use crate::card::ability::{Amount, Effect, Node, TargetSlot};
use crate::card::keyword::additions::KwEffect;
use crate::card::{Ability, Activated, Cost, CostPart, CounterKind, Keyword, ValidExpr, Who};
use crate::decision::{Action, Choices, Decision, EngineError};
use crate::ids::{ObjectId, PlayerId};
use crate::effects::objects::CopyMods;
use crate::state::{Game, StackItem, Zone};

fn node(effect: Effect) -> Node {
    Node { effect, condition: None, optional: false }
}

fn act(cost: Cost, slots: Vec<TargetSlot>, nodes: Vec<Effect>, zone: Zone, sorcery_speed: bool) -> Activated {
    Activated { cost, ability: Ability { slots, nodes: nodes.into_iter().map(node).collect(), modes: None }, sorcery_speed, zone, once_per_turn: false }
}

fn with(c: &Cost, part: CostPart) -> Cost {
    let mut c = c.clone();
    c.parts.push(part);
    c
}

fn creature_slot() -> TargetSlot {
    TargetSlot { valid: ValidExpr::parse("Creature").expect("固定写法"), zone: Zone::Battlefield, min: 1, max: 1, count: None }
}

impl Game {
    /// 关键字长尾给的起动式异能（接在关键字给的之后）。
    pub(crate) fn kw_more_activated(&self, source: ObjectId) -> Vec<Activated> {
        let c = self.chars(source);
        let mut out = Vec::new();
        for k in &c.keywords {
            match k {
                Keyword::Embalm(cost) => out.push(act(with(cost, CostPart::ExileSelf), vec![], vec![Effect::Keyword(KwEffect::TokenCopyOfCard { eternalize: false })], Zone::Graveyard, true)),
                Keyword::Eternalize(cost) => out.push(act(with(cost, CostPart::ExileSelf), vec![], vec![Effect::Keyword(KwEffect::TokenCopyOfCard { eternalize: true })], Zone::Graveyard, true)),
                Keyword::Scavenge(cost) => out.push(act(
                    with(cost, CostPart::ExileSelf),
                    vec![creature_slot()],
                    vec![Effect::PutCounter { kind: CounterKind::P1P1, amount: Amount::SourcePower, who: Who::Slot(0) }],
                    Zone::Graveyard,
                    true,
                )),
                Keyword::Transmute(cost) => {
                    let mv = self.mana_value_of(source);
                    let valid = ValidExpr::parse(&format!("Card.cmcEQ{mv}")).expect("固定写法");
                    out.push(act(with(cost, CostPart::DiscardSelf), vec![], vec![Effect::Search { from: Zone::Library, valid, count: Amount::Fixed(1), to: Zone::Hand, tapped: false, reveal: false }], Zone::Hand, true));
                }
                Keyword::Transfigure(cost) => {
                    let mv = self.mana_value_of(source);
                    let valid = ValidExpr::parse(&format!("Creature.cmcEQ{mv}")).expect("固定写法");
                    out.push(act(with(cost, CostPart::SacSelf), vec![], vec![Effect::Search { from: Zone::Library, valid, count: Amount::Fixed(1), to: Zone::Battlefield, tapped: false, reveal: false }], Zone::Battlefield, true));
                }
                Keyword::Encore(cost) => out.push(act(with(cost, CostPart::ExileSelf), vec![], vec![Effect::Keyword(KwEffect::Encore)], Zone::Graveyard, true)),
                Keyword::Reinforce(n, cost) => {
                    out.push(act(with(cost, CostPart::DiscardSelf), vec![creature_slot()], vec![Effect::PutCounter { kind: CounterKind::P1P1, amount: n.clone(), who: Who::Slot(0) }], Zone::Hand, false))
                }
                Keyword::Outlast(cost) => {
                    let mut c = cost.clone();
                    c.tap = true;
                    out.push(act(c, vec![], vec![Effect::PutCounter { kind: CounterKind::P1P1, amount: Amount::Fixed(1), who: Who::Defined(crate::card::Defined::Itself) }], Zone::Battlefield, true));
                }
                Keyword::LevelUp(cost) => out.push(act(
                    cost.clone(),
                    vec![],
                    vec![Effect::PutCounter { kind: CounterKind::Named("LEVEL".into()), amount: Amount::Fixed(1), who: Who::Defined(crate::card::Defined::Itself) }],
                    Zone::Battlefield,
                    true,
                )),
                Keyword::Saddle(_) => out.push(act(Cost::default(), vec![], vec![Effect::Keyword(KwEffect::Saddled)], Zone::Battlefield, true)),
                Keyword::Fortify(cost) => out.push(act(
                    cost.clone(),
                    vec![TargetSlot { valid: ValidExpr::parse("Land.YouCtrl").expect("固定写法"), zone: Zone::Battlefield, min: 1, max: 1, count: None }],
                    vec![Effect::Attach { who: Who::Slot(0) }],
                    Zone::Battlefield,
                    true,
                )),
                Keyword::EquipExt { cost, once, alt } => {
                    for c in std::iter::once(cost).chain(alt.iter()) {
                        let mut a = act(
                            c.clone(),
                            vec![TargetSlot { valid: ValidExpr::parse("Creature.YouCtrl+Other").expect("固定写法"), zone: Zone::Battlefield, min: 1, max: 1, count: None }],
                            vec![Effect::Attach { who: Who::Slot(0) }],
                            Zone::Battlefield,
                            true,
                        );
                        a.once_per_turn = *once;
                        out.push(a);
                    }
                }
                Keyword::SuspendX(cost) => {
                    let instant = c.is(crate::card::CardType::Instant) || c.has(&Keyword::Flash);
                    out.push(act(cost.clone(), vec![], vec![Effect::Keyword(KwEffect::SuspendX)], Zone::Hand, !instant));
                }
                Keyword::Craft(cost) => out.push(act(with(cost, CostPart::ExileSelf), vec![], vec![Effect::Keyword(KwEffect::CraftReturn)], Zone::Battlefield, true)),
                _ => {}
            }
        }
        out
    }

    /// 这条异能是不是驭乘（要横置别的生物作费用）。
    fn tap_kind(act: &Activated) -> Option<TapKind> {
        match act.ability.nodes.first().map(|n| &n.effect) {
            Some(Effect::Keyword(KwEffect::Saddled)) => Some(TapKind::Saddle),
            _ => None,
        }
    }

    /// 驭乘可以横置的生物：你操控的、别的、未横置的生物（召唤失调的也行）。
    fn tap_candidates(&self, player: PlayerId, source: ObjectId) -> Vec<ObjectId> {
        self.permanents_of(player).into_iter().filter(|&id| id != source && !self.obj(id).tapped && self.is_creature(id)).collect()
    }

    fn saddle_need(&self, source: ObjectId) -> i32 {
        self.chars(source).keywords.iter().find_map(|k| if let Keyword::Saddle(n) = k { Some(*n as i32) } else { None }).unwrap_or(0)
    }

    /// 驭乘、驻站的几种横置挑法（列合法动作用）。不是这两种返回 None。
    pub(crate) fn kw_activation_bases(&self, player: PlayerId, source: ObjectId, index: usize, act: &Activated) -> Option<Vec<Choices>> {
        // X 有下限的（延缓 X、多头蛇巢穴「X 不能为 0」）：法术力里有 X 的列下限到付得起的最大值（从大到小），
        // 以前只列下限起四档，场上地再多也封顶在下限＋3。费用里没有 {T} 的来源自己也能产法术力付这笔费
        if let Some(n) = act.cost.parts.iter().find_map(|p| if let CostPart::MinX(n) = p { Some(*n) } else { None }) {
            let opts = crate::casting::variable_costs::activation_opts(source, index, &act.cost);
            let exclude = self.activation_exclude(source, act, &[]).0;
            let ok = |x: u32| self.plan_payment_opts(player, &act.cost.mana.with_x(x), &exclude, &opts).is_some();
            if act.cost.mana.x == 0 {
                return Some((n..n + 4).filter(|&x| ok(x)).map(|x| Choices { x, ..Choices::default() }).collect());
            }
            if !ok(n) {
                return Some(Vec::new());
            }
            let top = crate::casting::announce::max_payable(n, crate::casting::announce::X_MAX, ok);
            let xs = crate::casting::announce::thin_xs((n..=top).rev().collect(), crate::casting::announce::x_listed());
            return Some(xs.into_iter().map(|x| Choices { x, ..Choices::default() }).collect());
        }
        let TapKind::Saddle = Self::tap_kind(act)?;
        let cands = self.tap_candidates(player, source);
        let mut out = Vec::new();
        {
            let need = self.saddle_need(source);
            let power = |set: &[usize]| set.iter().map(|&i| self.tap_power(cands[i], false)).sum::<i32>();
            for set in crate::casting::actions::combos(cands.len(), 1, cands.len().min(6)) {
                if power(&set) >= need && set.iter().all(|&skip| power(&set.iter().copied().filter(|&i| i != skip).collect::<Vec<_>>()) < need) {
                    out.push(Choices { tap: set.iter().map(|&i| cands[i]).collect(), ..Choices::default() });
                    if out.len() >= 8 {
                        break;
                    }
                }
            }
        }
        Some(out)
    }

    /// 驭乘、驻站横置的生物合不合规。不是这两种返回 None。
    pub(crate) fn kw_activation_taps_ok(&self, player: PlayerId, source: ObjectId, act: &Activated, c: &Choices) -> Option<bool> {
        if Self::tap_kind(act).is_none() {
            return None;
        }
        let TapKind::Saddle = Self::tap_kind(act)?;
        let ok = self.tap_candidates(player, source);
        let mut u = c.tap.clone();
        u.sort();
        u.dedup();
        if u.len() != c.tap.len() || !c.tap.iter().all(|t| ok.contains(t)) {
            return Some(false);
        }
        Some(c.tap.iter().map(|&t| self.tap_power(t, false)).sum::<i32>() >= self.saddle_need(source))
    }

    /// 起动之后的补记（眼下没有要记的）。
    pub(crate) fn kw_after_activate(&mut self, _act: &Activated, _c: &Choices) {}

    /// 这一族效果的结算。
    pub(crate) fn exec_zone_more(&mut self, k: &KwEffect, item: &StackItem, _answer: Option<Action>) -> Result<Option<Decision>, EngineError> {
        let src = item.source;
        let you = item.controller;
        match k {
            KwEffect::TokenCopyOfCard { eternalize } => {
                // 复制的是那张牌（已作为费用放逐，用最后已知信息），不带法术力费用（707.9d）
                let mut mods = CopyMods { set_colors: Some(vec![if *eternalize { crate::mana::Color::B } else { crate::mana::Color::W }]), add_subtypes: vec!["Zombie".into()], ..CopyMods::default() };
                if *eternalize {
                    mods.power = Some(4);
                    mods.toughness = Some(4);
                }
                let mut def = (*self.copiable(src, &mods)).clone();
                def.mana_cost = crate::mana::ManaCost::default();
                let def = std::sync::Arc::new(def);
                let batch = self.begin_token_batch();
                for _ in 0..self.token_count(you, &def, 1) {
                    self.kw.embalming = !*eternalize;
                    let made = self.create_token_copy(you, def.clone(), false, src);
                    self.kw.embalming = false;
                    if made.is_none() { break }
                }
                self.end_token_batch(batch);
            }
            KwEffect::Encore => {
                let mut def = (*self.copiable(src, &CopyMods::default())).clone();
                def.keywords.push(Keyword::Haste);
                let def = std::sync::Arc::new(def);
                let batch = self.begin_token_batch();
                for _ in self.opponents(you) {
                    for _ in 0..self.token_count(you, &def, 1) {
                        let Some(t) = self.create_token_copy(you, def.clone(), false, src) else { break };
                        let turn = self.turn;
                        let e = &mut self.obj_mut(t).ext;
                        e.end_due = Some(crate::card::keyword::additions::EndAction::Sacrifice);
                        e.end_due_by = Some(you);
                        e.must_attack_turn = Some(turn);
                    }
                }
                self.end_token_batch(batch);
            }
            // 灵气交换（702.65）：手里一张能结附同一个对象的灵气换上来，这张回手
            KwEffect::AuraSwap => {
                let Some(host) = self.obj(src).attached_to.filter(|_| self.is_on_battlefield(src)) else { return Ok(None) };
                let options: Vec<ObjectId> = self
                    .player(you)
                    .hand
                    .iter()
                    .copied()
                    .filter(|&c| self.obj(c).def.enchant().is_some_and(|v| self.card_matches(v, host, c, you)))
                    .collect();
                if options.is_empty() {
                    return Ok(None);
                }
                let pick = match _answer {
                    Some(Action::PickCards { cards }) if cards.len() == 1 && options.contains(&cards[0]) => cards[0],
                    Some(a) => return Err(EngineError::Illegal(format!("要选一张灵气，不能 {a:?}"))),
                    None => return Ok(Some(Decision::PickCards { player: you, source: Some(src), purpose: crate::decision::Purpose::ChooseCard, options, min: 1, max: 1 })),
                };
                if let Some(new) = self.move_object(pick, Zone::Battlefield, crate::pipeline::MoveOpts { controller: Some(you), ..Default::default() }) {
                    if self.is_on_battlefield(host) {
                        self.fxp_attach(new, host);
                    }
                }
                self.move_object(src, Zone::Hand, crate::pipeline::MoveOpts::default());
            }
            KwEffect::Saddled => {
                if self.is_on_battlefield(src) {
                    let turn = self.turn;
                    self.obj_mut(src).ext.saddled_turn = Some(turn);
                    let ctl = self.obj(src).controller;
                    self.trx_mechanic(crate::card::trigger::modes::Mechanic::Saddled, ctl, Some(src), 0);
                }
            }
            KwEffect::TickDown(kind) => {
                if self.is_on_battlefield(src) {
                    self.remove_counters(src, kind.clone(), 1);
                }
            }
            KwEffect::GrantSunburst => {
                if let Some(c) = item.ctx.card.filter(|&c| self.obj(c).zone == crate::state::Zone::Stack) {
                    self.obj_mut(c).ext.sunburst = true;
                }
            }
            KwEffect::GrantDevour(n) => {
                if let Some(c) = item.ctx.card.filter(|&c| self.obj(c).zone == crate::state::Zone::Stack) {
                    self.obj_mut(c).ext.devour_granted = Some(*n);
                }
            }
            KwEffect::Ascend => self.exec_designation(k, item),
            KwEffect::Mutate(slot) => return self.exec_mutate(*slot, item, _answer),
            KwEffect::CraftReturn => self.exec_craft(item),
            KwEffect::Meld { primary, secondary, tapped, attacking, secondary_type } => self.exec_meld(primary, secondary, *secondary_type, *tapped, *attacking, item),
            other => return self.exec_misc_more(other, item, _answer),
        }
        Ok(None)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TapKind {
    Saddle,
}
