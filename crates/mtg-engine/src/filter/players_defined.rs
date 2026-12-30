//! 筛选与点名续补的写法（card::filter_x 编译出来的 [`XProp`]、[`XDefined`]）对着局面判断，
//! 以及它们要回头看的对局史（谁为谁横置作搭乘、基础攻防、为法术力横置过地的牌手、整局的伤害……）。

use std::collections::BTreeMap;
use mtg_meter::HashMap;

use crate::card::filter::players_defined::{ActKind, BlockRef, CastSa, DealtTo, DmgBy, EnchantTarget, NameScope, PStat, PaidKind, PayFor, XDefined, XPlayers, XProp};
use crate::card::{CardType, CounterKind, Keyword, Layout, Who};
use crate::decision::Choices;
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::statics::layers::Characteristics;
use crate::mana::{Color, Shard};
use crate::state::{Game, StackItem, Step, Target, Zone};

#[derive(Clone, Debug, Default)]
pub struct FltState {
    /// 本回合为搭乘（`saddle`：驭乘）横置作费用：(被搭乘的, 横置的生物, 是否驭乘)
    pub(crate) tapped_for: Vec<(ObjectId, ObjectId, bool)>,
    /// 第 7b 层之后的攻防（基础攻防），refresh 时记
    pub(crate) base_pt: BTreeMap<ObjectId, (i32, i32)>,
    /// 本回合为法术力横置过地的牌手
    pub(crate) tapped_land_mana: Vec<PlayerId>,
    /// 本回合开始时各牌手手上几张牌
    pub(crate) hand_at_start: BTreeMap<PlayerId, usize>,
    /// 各牌手上一个自己的回合里宣告的进攻
    pub(crate) attacks_last: BTreeMap<PlayerId, Vec<(ObjectId, Target)>>,
    /// 本局每一笔伤害：(来源, 受伤者, 数量, 是否战斗伤害)
    pub(crate) game_damage: Vec<(ObjectId, Target, i32, bool)>,
    active: Option<PlayerId>,
    /// 剥削牺牲的：(被牺牲的, 剥削的那个)
    pub(crate) exploited: Vec<(ObjectId, ObjectId)>,
    /// 衍生物 → 产生它的来源
    pub(crate) created_by: BTreeMap<ObjectId, ObjectId>,
    /// 本回合翻成面朝上的
    pub(crate) turned_up: Vec<ObjectId>,
    /// 换区得到的新对象 → 换区前那个对象
    pub(crate) prev: BTreeMap<ObjectId, ObjectId>,
    /// 各牌手上个回合结束时的对象编号（之后产生的对象都是那之后进来的）
    pub(crate) turn_end_mark: BTreeMap<PlayerId, u32>,
    /// 进战场的对象 → 进场时的操控者
    pub(crate) entered_ctl: BTreeMap<ObjectId, PlayerId>,
    /// 本回合施放的咒语（堆叠上的对象），按先后
    pub(crate) cast_log: Vec<ObjectId>,
    /// 本回合放上的指示物：(对象, 种类, 数量, 放的牌手)
    pub(crate) counters_log: Vec<(ObjectId, CounterKind, i32, PlayerId)>,
    /// 本局每一次阻挡：(阻挡者, 进攻者)
    pub(crate) block_log: Vec<(ObjectId, ObjectId)>,
    /// 各牌手上次、这次维持开始时 block_log 的长度
    pub(crate) upkeep_marks: BTreeMap<PlayerId, (usize, usize)>,
    /// 本回合打过架的生物
    pub(crate) fought: Vec<ObjectId>,
    /// 本回合受过超出致命伤害的
    pub(crate) excess: Vec<ObjectId>,
    /// 各来源最近一次付费用掉的牌（放逐、横置、移回、搜集证据、召集）
    pub(crate) paid: BTreeMap<ObjectId, Vec<(PaidKind, Vec<ObjectId>)>>,
    /// 堆叠上每次起动各自付掉的牌（按堆叠编号）：连续起动时不互相覆盖
    pub(crate) paid_item: BTreeMap<u64, Vec<(PaidKind, Vec<ObjectId>)>>,
    /// 本回合磨进坟场的（第二项：是刺探放进去的）
    pub(crate) milled: Vec<(ObjectId, bool)>,
    /// 本回合横置作威逼的
    pub(crate) exerted: Vec<ObjectId>,
    /// 已破解的案件
    pub(crate) solved: Vec<ObjectId>,
    /// 凭「你可以施放」许可施放的咒语（堆叠上的对象）→ 给许可的来源
    pub(crate) permitted_by: BTreeMap<ObjectId, ObjectId>,
}

impl Game {
    // ---------------- 对局史 ----------------

    /// 发事件时最先调用（在 track 清本回合记录之前）。
    pub(crate) fn flt_observe(&mut self, ev: &Event) {
        match ev {
            Event::StepBegan { step: Step::Untap, active, .. } if !self.fx_in_extra_phase() => {
                if let Some(prev) = self.flt.active {
                    let attacks = self.track.attacks.clone();
                    self.flt.attacks_last.insert(prev, attacks);
                    let mark = self.objects.len() as u32;
                    self.flt.turn_end_mark.insert(prev, mark);
                }
                self.flt.active = Some(*active);
                self.flt.tapped_for.clear();
                self.flt.tapped_land_mana.clear();
                self.flt.turned_up.clear();
                self.flt.cast_log.clear();
                self.flt.counters_log.clear();
                self.flt.fought.clear();
                self.flt.excess.clear();
                self.flt.milled.clear();
                self.flt.exerted.clear();
                self.flt.hand_at_start = self.players.iter().map(|p| (p.id, p.hand.len())).collect();
            }
            Event::StepBegan { step: Step::Upkeep, active, .. } => {
                let now = self.flt.block_log.len();
                let e = self.flt.upkeep_marks.entry(*active).or_insert((0, 0));
                *e = (e.1, now);
            }
            Event::ZoneChanged { from, to, to_zone, from_zone, .. } => {
                self.flt.prev.insert(*to, *from);
                // 「本回合被磨掉的」：和磨牌触发一样认牌库进坟场（挖掘、捞起、磨到某张为止都算）；刺探的另记（flt_note_milled）
                if *from_zone == Zone::Library && *to_zone == Zone::Graveyard && !self.flt.milled.contains(&(*to, false)) {
                    self.flt.milled.push((*to, false));
                }
                if *to_zone == Zone::Battlefield {
                    let ctl = self.obj(*to).controller;
                    self.flt.entered_ctl.insert(*to, ctl);
                }
            }
            Event::BlockersDeclared { blocks, .. } => self.flt.block_log.extend(blocks.iter().copied()),
            Event::TurnedFaceUp { card } => self.flt.turned_up.push(*card),
            Event::SpellCast { card, .. } => {
                self.flt.cast_log.push(*card);
                // 施放时已按实际用的那条许可记过（keywords/cast.rs）的不再猜
                if self.obj(*card).ext.alt == Some(crate::decision::AltCast::Permitted) && !self.flt.permitted_by.contains_key(card) {
                    if let Some(s) = self.flt.prev.get(card).copied().and_then(|old| self.permit_source(*card, old)) {
                        self.flt.permitted_by.insert(*card, s);
                    }
                }
            }
            // 凭许可从手以外的区下的地，同样记下许可来源（「如果你以此法下地」）
            Event::LandPlayed { card, .. } => {
                if let Some(old) = self.flt.prev.get(card).copied().filter(|&old| self.last_zone(old) != Zone::Hand) {
                    if let Some(s) = self.permit_source(*card, old) {
                        self.flt.permitted_by.insert(*card, s);
                    }
                }
            }
            Event::CountersAdded { card, kind, amount } => {
                let by = self.resolving.as_ref().map_or(self.obj(*card).controller, |r| r.item.controller);
                self.flt.counters_log.push((*card, kind.clone(), *amount, by));
            }
            Event::TokenCreated { card, .. } => {
                if let Some(s) = self.track.acting.last().copied().or_else(|| self.resolving.as_ref().map(|r| r.item.source)) {
                    let host = self.effect_host(s);
                    self.flt.created_by.insert(*card, host);
                }
            }
            Event::Exploited { card, source } => self.flt.exploited.push((*card, *source)),
            Event::TappedForMana { card, player } if self.chars(*card).is(CardType::Land) && !self.flt.tapped_land_mana.contains(player) => {
                self.flt.tapped_land_mana.push(*player);
            }
            Event::Damage { source, target, amount, combat } => {
                self.flt.game_damage.push((*source, *target, *amount, *combat));
                // 伤害已经记上：记上后超过防御力就是有超出致命的部分
                if let Target::Object(o) = *target {
                    if self.chars(o).toughness.is_some_and(|t| self.obj(o).damage > t) && !self.flt.excess.contains(&o) {
                        self.flt.excess.push(o);
                    }
                }
            }
            _ => {}
        }
    }

    /// 这张牌是不是靠这个来源给的许可施放（下）出来的（`MayPlaySource`）。
    pub(crate) fn played_through(&self, id: ObjectId, source: ObjectId) -> bool {
        let host = self.effect_host(source);
        // 正在算费用的那张还没上堆叠：看这次施放靠的许可
        if let Some(s) = crate::track::casting_permit_of(id) {
            return s == host || s == source;
        }
        // 堆叠上的咒语看自己；进了战场（或别处）的沿换区链往回找那个咒语
        let mut cur = Some(id);
        for _ in 0..3 {
            let Some(k) = cur else { break };
            if let Some(&s) = self.flt.permitted_by.get(&k) {
                return s == host || s == source;
            }
            cur = self.flt.prev.get(&k).copied();
        }
        false
    }

    /// 施放前那个对象（`old`，还在原来的区）是凭哪个来源的「你可以施放」许可（照 may_play 的顺序找第一个）。
    fn permit_source(&self, card: ObjectId, old: ObjectId) -> Option<ObjectId> {
        use crate::card::statics::StaticDef;
        let zone = self.last_zone(old);
        let player = self.obj(card).controller;
        for (s, st) in self.active_statics() {
            let StaticDef::MayPlay { valid, zones, .. } = &st else { continue };
            let ctl = self.obj(s).controller;
            if ctl == player && zones.contains(&zone) && self.card_matches(valid, old, s, ctl) {
                return Some(self.effect_host(s));
            }
        }
        None
    }

    /// 磨牌、刺探放进坟场的牌（换区后的对象）。
    pub(crate) fn flt_note_milled(&mut self, moved: Option<ObjectId>, surveil: bool) {
        if let Some(n) = moved.filter(|&n| self.obj(n).zone == Zone::Graveyard) {
            if surveil {
                self.flt.milled.retain(|&m| m != (n, false));
            }
            if !self.flt.milled.contains(&(n, surveil)) {
                self.flt.milled.push((n, surveil));
            }
        }
    }

    /// 破解案件（只对战场上的起作用；换区就是新对象，没破解）。
    pub(crate) fn flt_solve(&mut self, id: ObjectId) {
        if self.is_on_battlefield(id) && !self.flt.solved.contains(&id) {
            self.flt.solved.push(id);
        }
    }

    /// 起动异能付完费：记下为搭乘、驭乘横置的生物。
    pub(crate) fn flt_note_activation(&mut self, source: ObjectId, c: &Choices) {
        if c.tap.is_empty() {
            return;
        }
        let def = &self.obj(source).def;
        let saddle = if def.extra.crew.is_some() {
            false
        } else if def.keywords.iter().any(|k| matches!(k, Keyword::Saddle(_))) {
            true
        } else {
            return;
        };
        for &t in &c.tap {
            self.flt.tapped_for.push((source, t, saddle));
        }
    }

    /// 付完费：记下放逐、横置、移回、搜集证据用掉的牌（换区前的对象，当最后已知信息）。
    pub(crate) fn flt_note_paid(&mut self, player: PlayerId, source: ObjectId, cost: &crate::card::Cost, picks: &[Vec<ObjectId>]) {
        use crate::card::CostPart as P;
        let mut out: Vec<(PaidKind, Vec<ObjectId>)> = Vec::new();
        let mut add = |k: PaidKind, ids: &[ObjectId]| match out.iter_mut().find(|(kk, _)| *kk == k) {
            Some((_, v)) => v.extend_from_slice(ids),
            None => out.push((k, ids.to_vec())),
        };
        for (part, pick) in cost.parts.iter().filter(|p| crate::casting::costs::pick_spec(p).is_some()).zip(picks) {
            match part {
                P::ExileFromGrave { .. } | P::Exile { .. } | P::ExileFromHand { .. } | P::ExileCtrlOrGrave { .. } => add(PaidKind::Exiled, pick),
                P::CollectEvidence(_) => {
                    add(PaidKind::Collected, pick);
                    add(PaidKind::Exiled, pick);
                }
                P::TapType { .. } => add(PaidKind::Tapped, pick),
                P::Return { .. } => add(PaidKind::Returned, pick),
                P::Reveal { .. } | P::More(crate::card::cost::parts::MorePart::Behold { exile: false, .. } | crate::card::cost::parts::MorePart::RevealFromExile { .. } | crate::card::cost::parts::MorePart::ChooseCard { .. }) => add(PaidKind::Revealed, pick),
                P::More(crate::card::cost::parts::MorePart::ExileFromStack { .. } | crate::card::cost::parts::MorePart::ExileAnyGrave { .. } | crate::card::cost::parts::MorePart::Total { tap: false, .. }) => add(PaidKind::Exiled, pick),
                P::More(crate::card::cost::parts::MorePart::Total { tap: true, .. }) => add(PaidKind::Tapped, pick),
                P::More(crate::card::cost::parts::MorePart::ExiledToGrave { .. }) => add(PaidKind::MovedToGrave, pick),
                P::More(crate::card::cost::parts::MorePart::PutCounter { .. }) => add(PaidKind::CounterPut, pick),
                _ => {}
            }
        }
        for part in &cost.parts {
            match part {
                P::ExileSelf => add(PaidKind::Exiled, &[source]),
                P::ReturnSelf => add(PaidKind::Returned, &[source]),
                // 不用挑，牌库顶还在（付费前调用）
                P::ExileFromTop(n) => {
                    let top: Vec<ObjectId> = self.player(player).library.iter().rev().take(*n as usize).copied().collect();
                    add(PaidKind::Exiled, &top);
                }
                _ => {}
            }
        }
        if !out.is_empty() {
            self.flt.paid.insert(source, out);
        }
    }

    /// 起动付完费：把这一笔按堆叠编号存一份，结算时读自己付的，不读回应它的那次起动付的。
    pub(crate) fn flt_note_item_paid(&mut self, serial: u64, source: ObjectId) {
        let live: Vec<u64> = self.stack.iter().map(|s| s.ctx.serial).collect();
        self.flt.paid_item.retain(|k, _| live.contains(k));
        if let Some(p) = self.flt.paid.get(&source).cloned() {
            self.flt.paid_item.insert(serial, p);
        }
    }

    /// 堆叠上这一项付掉的牌：它自己没记这一类时看来源最近一次付的。
    fn paid_of_item(&self, item: &StackItem, k: PaidKind) -> Vec<ObjectId> {
        match self.flt.paid_item.get(&item.ctx.serial).and_then(|v| v.iter().find(|(kk, _)| *kk == k)) {
            Some((_, ids)) => ids.clone(),
            None => self.paid_of(item.source, k),
        }
    }

    /// 施放付完法术力：记下召集横置的生物。
    pub(crate) fn flt_note_convoke(&mut self, card: ObjectId, tapped: &[ObjectId]) {
        let creatures: Vec<ObjectId> = tapped.iter().copied().filter(|&t| self.is_creature(t)).collect();
        if !creatures.is_empty() {
            self.flt.paid.entry(card).or_default().push((PaidKind::Convoked, creatures));
        }
    }

    fn paid_of(&self, source: ObjectId, k: PaidKind) -> Vec<ObjectId> {
        let host = self.effect_host(source);
        // 来源不是效果对象时宿主就是它自己：只查一次，不然同一笔付费数两遍
        let mut keys = if host == source { vec![source] } else { vec![source, host] };
        // 施放费用（搜集证据、召集、蛛丝甩荡回手、放逐、横置、展示等）记在堆叠上的咒语对象上，
        // 结算进场后的永久物是新对象（400.7），进场替代与进场触发需要顺着换区链往回找到那笔费用。
        {
            let mut cur = source;
            for _ in 0..3 {
                match self.obj(cur).moved_from {
                    Some(prev) => {
                        if !keys.contains(&prev) {
                            keys.push(prev);
                        }
                        cur = prev;
                    }
                    None => break,
                }
            }
        }
        keys.iter()
            .filter_map(|s| self.flt.paid.get(s))
            .flat_map(|v| v.iter().filter(|(kk, _)| *kk == k).flat_map(|(_, ids)| ids.iter().copied()))
            .collect()
    }

    // ---------------- 法术力的用途限制 ----------------

    /// 付费规划时这条法术力异能能不能用：给咒语付照原样判；给起动式异能付时按 [`PayFor`] 判用途。
    pub(crate) fn mana_usable_opts(&self, source: ObjectId, m: &crate::card::ManaAbility, opts: &crate::casting::costs::PayOpts) -> bool {
        // 只能如同瞬间般起动的（狮眼钻）：付费途中没有优先权，不能起动
        if m.ext.instant_speed {
            return false;
        }
        match (&m.ext.restrict, opts.spell, opts.activation) {
            (Some(v), None, Some((src, index))) => {
                let o = self.obj(source);
                if let Some(c) = &m.ext.condition {
                    if !self.condition_at(c, source, o.controller, o.kicked, o.x, &crate::state::TriggerCtx::default()) {
                        return false;
                    }
                }
                self.restrict_allows_activation(v, source, o.controller, src, index)
            }
            (Some(v), None, None) if opts.mana_ability.is_some() => {
                let o = self.obj(source);
                if let Some(c) = &m.ext.condition {
                    if !self.condition_at(c, source, o.controller, o.kicked, o.x, &crate::state::TriggerCtx::default()) {
                        return false;
                    }
                }
                opts.mana_ability.is_some_and(|(src, index)| self.restrict_allows_mana_ability(v, source, o.controller, src, index))
            }
            // 面朝下施放：别的条件照常判，用途那条按「面朝下的咒语」判
            (Some(v), Some(card), _) if opts.face_down => {
                let mut free = m.clone();
                free.ext.restrict = None;
                self.mana_usable(source, &free, Some(card)) && self.restrict_allows_spell(v, card, source, self.obj(source).controller, true, None)
            }
            // 施放另一面（历险、预兆……）、牌还没上堆叠：用途那条按要施放的那一面判
            (Some(v), Some(card), _) if opts.face.is_some() && self.obj(card).zone != Zone::Stack => {
                let mut free = m.clone();
                free.ext.restrict = None;
                let c = self.spell_face_chars(card, opts.face);
                self.mana_usable(source, &free, Some(card)) && self.restrict_allows_spell(v, card, source, self.obj(source).controller, false, c.as_ref())
            }
            _ => self.mana_usable(source, m, opts.spell),
        }
    }

    /// 用途限制放不放行这个咒语。面朝下施放时牌还在手里、没翻过去，「面朝下施放的咒语」（`isCastFaceDown`）
    /// 那条属性照着牌判永远不成立：`face_down` 时算它成立，其余属性照常看这张牌。
    /// `chars`：还没上堆叠、施放的是另一面时那一面的特征（[`Game::spell_face_chars`]），None 照这张牌此刻的特征判。
    pub(crate) fn restrict_allows_spell(&self, v: &crate::card::ValidExpr, card: ObjectId, source: ObjectId, you: PlayerId, face_down: bool, chars: Option<&Characteristics>) -> bool {
        use crate::card::filter::valid::Prop;
        let is_fd = |p: &Prop| matches!(p, Prop::F(f) if matches!(**f, crate::card::filter::props::FProp::FaceDown));
        if face_down && v.alts.iter().any(|a| a.props.iter().any(is_fd)) {
            let mut w = v.clone();
            for a in &mut w.alts {
                a.props.retain(|p| !is_fd(p));
            }
            return self.card_matches_with(&w, card, source, you, chars);
        }
        self.card_matches_with(v, card, source, you, chars)
    }

    /// 施放另一面时这个咒语的特征（601.2a：先上堆叠、成为那一面，再付费）。手里的匿迹水獭是生物，
    /// 施放历险那半「林地馈赠」时是法术：图书馆大厅「只能用来施放瞬间或法术」的法术力得能付。已在堆叠上、或照常施放的给 None
    pub(crate) fn spell_face_chars(&self, card: ObjectId, face: Option<usize>) -> Option<Characteristics> {
        let face = face?;
        if self.obj(card).zone == Zone::Stack {
            return None;
        }
        let def = self.cast_def(card, &Choices { face: Some(face), ..Choices::default() });
        Some(Characteristics::printed(&def))
    }

    /// 用途限制放不放行这条法术力异能的费用：它也是起动式异能，只是没有装备、升级、翻面这些特别的种类。
    pub(crate) fn restrict_allows_mana_ability(&self, v: &crate::card::ValidExpr, mana_src: ObjectId, you: PlayerId, src: ObjectId, index: usize) -> bool {
        let Some(ma) = self.mana_abilities_of(src).into_iter().nth(index) else { return false };
        let c = self.chars(src);
        v.alts.iter().any(|alt| {
            let mut kind = None;
            let rest_ok = alt.props.iter().all(|p| match p {
                crate::card::filter::valid::Prop::X(xp) if matches!(**xp, XProp::PayFor(_)) => {
                    if let XProp::PayFor(k) = **xp {
                        kind = Some(k);
                    }
                    true
                }
                p => self.prop_matches_card(p, src, c, mana_src, you, None),
            });
            let kind_ok = match kind {
                Some(PayFor::Activated | PayFor::NotNonArtifactSpell | PayFor::NotSpellFromHand | PayFor::NotSpell | PayFor::NoGeneric) => true,
                Some(PayFor::WithX) => ma.cost.mana.x > 0,
                Some(PayFor::WithC) => ma.cost.mana.colorless > 0,
                _ => false,
            };
            kind_ok && rest_ok
        })
    }

    /// 用途限制放不放行这条起动式异能（`mana_src` 是产法术力的来源，属性里的「你」「选过的」看它）。
    pub(crate) fn restrict_allows_activation(&self, v: &crate::card::ValidExpr, mana_src: ObjectId, you: PlayerId, src: ObjectId, index: usize) -> bool {
        use crate::card::faces::FormEffect;
        let Some(act) = self.activated_of(src).into_iter().nth(index) else { return false };
        let form = match act.ability.nodes.first().map(|n| &n.effect) {
            Some(crate::card::Effect::Form(f)) => Some(f.clone()),
            _ => None,
        };
        let kw_special = crate::keywords::special_action(&act.ability);
        let is_equip = act.ability.nodes.iter().any(|n| matches!(n.effect, crate::card::Effect::Attach { .. }));
        let restrict = crate::card::activated::limits::restriction_of(&act.ability);
        let c = self.chars(src);
        v.alts.iter().any(|alt| {
            let mut kind = None;
            let rest_ok = alt.props.iter().all(|p| match p {
                crate::card::filter::valid::Prop::X(xp) if matches!(**xp, XProp::PayFor(_)) => {
                    if let XProp::PayFor(k) = **xp {
                        kind = Some(k);
                    }
                    true
                }
                p => self.prop_matches_card(p, src, c, mana_src, you, None),
            });
            let kind_ok = match kind {
                Some(PayFor::Activated) => true,
                Some(PayFor::Equip) => is_equip,
                Some(PayFor::ClassLevel) => matches!(form, Some(FormEffect::ClassLevel(_))),
                Some(PayFor::PowerUp) => restrict.is_some_and(|r| r.power_up),
                Some(PayFor::TurnFaceUp) => matches!(form, Some(FormEffect::TurnUpSpecial)),
                Some(PayFor::Foretell) => matches!(kw_special, Some(crate::card::keyword::additions::KwEffect::Foretell)),
                Some(PayFor::Unlock) => matches!(form, Some(FormEffect::UnlockDoor(_))),
                Some(PayFor::NotNonArtifactSpell | PayFor::NotSpellFromHand | PayFor::NotSpell) => true,
                Some(PayFor::WithX) => act.cost.mana.x > 0,
                Some(PayFor::WithC) => act.cost.mana.colorless > 0,
                Some(PayFor::NoGeneric) => true,
                Some(PayFor::Spell | PayFor::CumulativeUpkeep) | None => false,
            };
            // 翻面、预示、开门这些用途的其余属性看的是那张牌，照样用来源判
            kind_ok && rest_ok
        })
    }

    /// 给咒语付费时（`id` 是那个咒语）这一种用途放不放行。
    fn pay_for_spell(&self, k: PayFor, id: ObjectId) -> bool {
        let o = self.obj(id);
        match k {
            PayFor::Spell => true,
            PayFor::NotNonArtifactSpell => self.chars(id).is(CardType::Artifact),
            PayFor::NotSpellFromHand => o.zone != Zone::Hand && o.ext.cast_from != Some(Zone::Hand),
            PayFor::WithX => o.def.mana_cost.x > 0,
            PayFor::WithC => o.def.mana_cost.colorless > 0,
            PayFor::NoGeneric => true,
            _ => false,
        }
    }

    /// 只是「不能用来施放某类咒语」的反向限制（振金「不能用来施放非神器咒语」）：
    /// 不施放咒语的付费（进攻税、结算中途「你可以付」、维持费……）照样能用。
    pub(crate) fn restrict_spell_ban_only(v: &crate::card::ValidExpr) -> bool {
        !v.alts.is_empty()
            && v.alts.iter().all(|a| a.props.iter().any(|p| matches!(p, crate::card::filter::valid::Prop::X(xp) if matches!(**xp, XProp::PayFor(PayFor::NotNonArtifactSpell | PayFor::NotSpellFromHand | PayFor::NotSpell)))))
    }

    /// 用途限制里有没有这一种用途。
    pub(crate) fn restrict_has(v: &crate::card::ValidExpr, k: PayFor) -> bool {
        v.alts.iter().any(|a| a.props.iter().any(|p| matches!(p, crate::card::filter::valid::Prop::X(xp) if matches!(**xp, XProp::PayFor(x) if x == k))))
    }

    /// 第 7b 层套完时记下基础攻防。
    pub(crate) fn flt_base_snapshot(&mut self, cur: &HashMap<ObjectId, Characteristics>) {
        self.flt.base_pt = cur.iter().filter_map(|(&id, c)| Some((id, (c.power?, c.toughness?)))).collect();
    }

    /// 这个对象此刻的基础攻防（第 7b 层套完时的值）。
    pub(crate) fn flt_base_of(&self, id: ObjectId) -> Option<(i32, i32)> {
        self.base_pt(id, self.chars(id))
    }

    /// 基础攻防。层系统算到一半（传进来的不是存着的特征值）时，那一份就是此刻的基础值。
    fn base_pt(&self, id: ObjectId, c: &Characteristics) -> Option<(i32, i32)> {
        if !std::ptr::eq(c, self.chars(id)) {
            return Some((c.power?, c.toughness?));
        }
        if self.obj(id).zone == Zone::Battlefield {
            if let Some(&pt) = self.flt.base_pt.get(&id) {
                return Some(pt);
            }
        }
        self.obj(id).def.pt.filter(|_| c.power.is_some())
    }

    // ---------------- 牌 ----------------

    pub(crate) fn xprop_card(&self, p: &XProp, id: ObjectId, c: &Characteristics, source: ObjectId, you: PlayerId, x: Option<u32>) -> bool {
        let o = self.obj(id);
        let cost = &o.def.mana_cost;
        match p {
            XProp::Monstrous => self.tail.monstrous.contains(&id),
            XProp::Suspected => self.tail.suspected.contains(&id),
            XProp::Harnessed => o.ext.harnessed,
            XProp::CanTransform => o.card.layout.transforms() && !o.form.face_down && !self.stx_cant_transform(id),
            XProp::Solved => self.flt.solved.contains(&id),
            XProp::Prepared => o.ext.prepared,
            XProp::BandedWithSource => id != source && self.kw.bands.iter().any(|b| b.contains(&id) && b.contains(&source)),
            XProp::Milled { surveil } => self.flt.milled.contains(&(id, *surveil)),
            XProp::Exerted => self.flt.exerted.contains(&id),
            XProp::IsDungeon => !o.def.seat.rooms.is_empty(),
            XProp::Transformed => o.card.layout == Layout::Transform && self.shows_back(id),
            XProp::TappedFor { saddle, by_source } => self.flt.tapped_for.iter().any(|&(vehicle, crew, s)| s == *saddle && if *by_source { vehicle == id && crew == source } else { vehicle == source && crew == id }),
            XProp::BaseStat { toughness, cmp, rhs } => self.base_pt(id, c).is_some_and(|(bp, bt)| cmp.test(if *toughness { bt } else { bp }, self.filter_amount(rhs, source, you, x))),
            XProp::BaseLoyalty { cmp, rhs } => o.def.loyalty.is_some_and(|l| cmp.test(l, self.filter_amount(rhs, source, you, x))),
            XProp::PowerVsBase(cmp) => match (c.power, self.base_pt(id, c)) {
                (Some(p), Some((bp, _))) => cmp.test(p, bp),
                _ => false,
            },
            XProp::KwName(n) => {
                o.def.ext.kw_names.contains(n)
                    || o.card.ext.kw_names.contains(n)
                    // 同伴的各种写法（Partner with、Partner—Friends forever）都算有同伴
                    || (n == "Partner" && o.def.ext.kw_names.iter().any(|k| k.starts_with("Partner")))
                    || (n == "Protection" && c.keywords.iter().any(|k| matches!(k, Keyword::Protection(_) | Keyword::ProtectionFrom(..) | Keyword::ProtectionFromPlayer(_))))
                    || (n == "Augment" && (o.def.seat.augment.is_some() || o.card.seat.augment.is_some()))
            }
            XProp::Landwalk(s) => c.keywords.iter().any(|k| matches!(k, Keyword::Landwalk(l) if l == s)),
            XProp::EnchantIs(v) => c.keywords.iter().any(|k| matches!(k, Keyword::Enchant(e) if e == v)),
            XProp::NoName => c.name.is_empty(),
            XProp::ManaCostExactly(n) => {
                // 地与（不是复制品的）衍生物没有法术力费用
                !c.is(CardType::Land)
                    && !(o.token && cost.mana_value() == 0)
                    && cost.generic == *n
                    && cost.colored.iter().all(|&k| k == 0)
                    && cost.colorless == 0
                    && cost.x == 0
                    && cost.shards.is_empty()
                    && cost.snow == 0
            }
            XProp::CostsHybrid => cost.shards.iter().any(|s| matches!(s, Shard::Hybrid(..) | Shard::TwoOr(_) | Shard::PhyrexianHybrid(..) | Shard::ColorlessOr(_))),
            XProp::CostsPhyrexian => cost.shards.iter().any(|s| matches!(s, Shard::Phyrexian(_) | Shard::PhyrexianHybrid(..))),
            XProp::CostHasColor(col) => cost.colored[col.index()] > 0 || cost.shards.iter().any(|s| s.colors().contains(col)),
            XProp::ManaCostSame(w) => self.xwho_objects(w, source, you, x).iter().any(|&other| self.obj(other).def.mana_cost == *cost),
            XProp::MostProminent(col) => {
                let counts: Vec<usize> = Color::ALL.iter().map(|k| self.battlefield.iter().filter(|&&b| self.chars(b).has_color(*k)).count()).collect();
                let max = counts.iter().copied().max().unwrap_or(0);
                counts[col.index()] == max
            }
            XProp::All(props) => props.iter().all(|q| self.prop_matches_card(q, id, c, source, you, x)),
            _ => self.xprop_card_more(p, id, c, source, you, x),
        }
    }

    fn in_combat(&self, f: impl Fn(&crate::state::Combat) -> bool) -> bool {
        self.combat.as_ref().is_some_and(f)
    }

    /// 换区链走到底：同一张实体牌现在的那个对象。
    pub(crate) fn latest(&self, mut id: ObjectId) -> ObjectId {
        while let Some(n) = self.obj(id).moved_to {
            id = n;
        }
        id
    }

    fn xprop_card_more(&self, p: &XProp, id: ObjectId, c: &Characteristics, source: ObjectId, you: PlayerId, x: Option<u32>) -> bool {
        let o = self.obj(id);
        let src = self.obj(source);
        let matches = |v: &crate::card::ValidExpr, t: ObjectId| self.card_matches_x(v, t, source, you, x);
        let attached = |host: ObjectId| self.attachers_of_or_were(host).into_iter();
        let src_host = self.attached_to_or_was(source);
        match p {
            XProp::BlockingHost => src_host.is_some_and(|h| self.in_combat(|cb| cb.blocks.iter().any(|&(b, a)| b == id && a == h))),
            XProp::BlockingValid(v) => self.in_combat(|cb| cb.blocks.iter().any(|&(b, a)| b == id && matches(v, a))),
            XProp::BlockingAlone => self.in_combat(|cb| !cb.blocks.is_empty() && cb.blocks.iter().all(|&(b, _)| b == id)),
            XProp::AttackingSame => {
                id != source
                    && self.in_combat(|cb| {
                        let t = |a: ObjectId| cb.attackers.iter().find(|(x, _)| *x == a).map(|(_, t)| *t);
                        t(id).is_some() && t(id) == t(source)
                    })
            }
            XProp::AttackingBattle => self.in_combat(|cb| cb.attackers.iter().any(|&(a, t)| a == id && matches!(t, Target::Object(b) if self.chars(b).is(CardType::Battle)))),
            XProp::AttackedBattleThisTurn => self.track.attacks.iter().any(|&(a, t)| a == id && matches!(t, Target::Object(b) if self.chars(b).is(CardType::Battle))),
            XProp::AttackersThisCombat(cmp, n) => match self.combat.as_ref() {
                Some(cb) => cb.attackers.iter().any(|&(a, _)| a == id) && cmp.test(cb.attackers.len() as i32, *n),
                None => self.track.attacks.iter().any(|&(a, _)| a == id) && cmp.test(self.track.attacks.len() as i32, *n),
            },
            XProp::LessPowerThanAttacker | XProp::LessPowerThanBlocker => {
                let (_, ctx) = self.filter_frame(source, x);
                let vs_attacker = matches!(p, XProp::LessPowerThanAttacker);
                // 触发上下文里有就比那一个；判触发条件时还没有上下文，就比它在战斗里对上的那些
                let others: Vec<ObjectId> = match if vs_attacker { ctx.attacker } else { ctx.blocker } {
                    Some(a) => vec![a],
                    None => self.combat.as_ref().map(|cb| cb.blocks.iter().filter_map(|&(b, a)| if vs_attacker { (b == id).then_some(a) } else { (a == id).then_some(b) }).collect()).unwrap_or_default(),
                };
                c.power.is_some_and(|pw| others.iter().any(|&a| pw < self.chars(a).power.unwrap_or(0)))
            }
            XProp::Fought => self.flt.fought.contains(&id),
            XProp::BlockedThisTurn { by, other } => {
                let ok = |t: ObjectId| match other {
                    BlockRef::Valid(v) => matches(v, t),
                    BlockRef::Who(w) => self.xwho_objects(w, source, you, x).contains(&t),
                };
                self.track.blocks.iter().any(|&(b, a)| if *by { a == id && ok(b) } else { b == id && ok(a) })
            }
            XProp::BlockedSinceYourUpkeep => {
                let from = self.flt.upkeep_marks.get(&you).map_or(0, |m| m.0);
                self.flt.block_log[from.min(self.flt.block_log.len())..].iter().any(|&(b, a)| b == id || a == id)
            }
            XProp::SharesBlocking => id != source && self.in_combat(|cb| cb.blocks.iter().any(|&(b, a)| b == id && cb.blocks.contains(&(source, a)))),
            XProp::DealtDamage { game, combat, to } => {
                let list = if *game { &self.flt.game_damage } else { &self.track.damage };
                list.iter().any(|&(s, t, amt, cb)| {
                    s == id
                        && amt > 0
                        && combat.map_or(true, |w| w == cb)
                        && match to {
                            DealtTo::Any => true,
                            DealtTo::Player => matches!(t, Target::Player(_)),
                            DealtTo::You => t == Target::Player(you),
                            DealtTo::Creature => matches!(t, Target::Object(v) if self.chars(v).is(CardType::Creature)),
                        }
                })
            }
            XProp::WasDealtCard { game, combat, by_source } => {
                let list = if *game { &self.flt.game_damage } else { &self.track.damage };
                list.iter().any(|&(s, t, amt, cb)| t == Target::Object(id) && amt > 0 && combat.map_or(true, |w| w == cb) && (!*by_source || s == source))
            }
            XProp::Exploited => self.flt.exploited.iter().any(|&(k, s)| k == id && s == source),
            XProp::Unearthed => o.ext.unearthed,
            XProp::CreatedBySource => o.token && self.flt.created_by.get(&id) == Some(&self.effect_host(source)),
            XProp::ActivatedLoyalty => {
                let acts = self.activated_of(id);
                o.activations.iter().any(|(&i, &n)| n > 0 && acts.get(i).is_some_and(|a| a.is_loyalty()))
            }
            XProp::TurnedFaceUpThisTurn => self.flt.turned_up.contains(&id),
            XProp::EnteredYourHandThisTurn => {
                let mut cur = Some(id);
                for _ in 0..4 {
                    let Some(k) = cur else { break };
                    if self.last_zone(k) == Zone::Hand && self.entered_this_turn(k) && self.obj(k).owner == you {
                        return true;
                    }
                    cur = self.flt.prev.get(&k).copied();
                }
                false
            }
            XProp::EnteredSinceYourLastTurn => id.0 >= self.flt.turn_end_mark.get(&you).copied().unwrap_or(0),
            XProp::EnteredUnderYou => self.flt.entered_ctl.get(&id) == Some(&you),
            XProp::ExiledByYou => o.zone == Zone::Exile && self.track.exiled_with.get(&id).is_some_and(|&h| self.obj(h).controller == you),
            XProp::LastDrawn => o.zone == Zone::Hand && self.track.drawn.iter().rev().find(|&&d| self.obj(d).owner == you) == Some(&id),
            XProp::NthSpellThisTurn(n) => self.flt.cast_log.get(n - 1).is_some_and(|&s| self.latest(s) == self.latest(id)),
            XProp::SameCardAsSource => self.latest(id) == self.latest(source),
            XProp::CountersReceived { kind, cmp, n, by_you } => {
                let total: i32 = self.flt.counters_log.iter().filter(|(k, kk, _, by)| *k == id && kk == kind && (!*by_you || *by == you)).map(|(_, _, a, _)| *a).sum();
                cmp.test(total, *n)
            }
            XProp::ManaSpent(cmp, n) => cmp.test(o.ext.mana_spent as i32, *n),
            XProp::CastSa(sa) => {
                (matches!(sa, CastSa::MayPlaySource) || self.cast_info(id).is_some())
                    && match sa {
                        CastSa::ManaSpent(cmp, n) => cmp.test(o.ext.mana_spent as i32, *n),
                        CastSa::ManaFrom { treasure } => self.track.spent.get(&id).is_some_and(|s| {
                            s.sources.iter().any(|&m| if *treasure { self.chars(m).types.has_subtype("Treasure") } else { self.chars(m).is(CardType::Artifact) })
                        }),
                        CastSa::Alt(a) => o.ext.alt == Some(*a),
                        CastSa::MayPlaySource => self.played_through(id, source),
                    }
            }
            // 咒语看它的牌，堆叠上的异能看它的替身
            // 已经离开堆叠的（被反击了）按离开前那一刻看（608.2h）：「若它指定了永久物或牌手为目标，复制它」
            XProp::IsTargeting(v) => {
                let hit = |t: &Target| match *t {
                    Target::Object(t) => matches(v, t),
                    Target::Player(p) => self.player_matches_from(v, p, you, Some(source)),
                };
                match (self.targeting_item(id), crate::faces::casting_try(id)) {
                    (Some(s), _) => s.targets.iter().flatten().any(hit),
                    (None, Some(crate::faces::CastTry::Listing)) => true,
                    (None, Some(crate::faces::CastTry::With { targets, .. })) => targets.iter().flatten().any(hit),
                    (None, None) => false,
                }
            }
            XProp::XCost(cmp, n) => match crate::faces::casting_try(id) {
                Some(crate::faces::CastTry::Listing) => cmp.test(0, *n) || cmp.test(crate::casting::announce::X_MAX as i32, *n) || cmp.test(*n, *n),
                Some(crate::faces::CastTry::With { x, .. }) => cmp.test(x as i32, *n),
                None => cmp.test(o.x as i32, *n),
            },
            XProp::AttachedToWho(w) => self.attached_to_or_was(id).is_some_and(|h| self.xwho_objects(w, source, you, x).contains(&h)),
            XProp::EquippedByValid(v) => attached(id).any(|a| self.chars(a).types.has_subtype("Equipment") && matches(v, a)),
            XProp::EquippedByWho(w) => {
                let eq = self.xwho_objects(w, source, you, x);
                attached(id).any(|a| self.chars(a).types.has_subtype("Equipment") && eq.contains(&a))
            }
            XProp::FortifiedBy => src_host == Some(id) && self.chars(source).types.has_subtype("Fortification"),
            XProp::CanEnchant(from) => {
                let hosts: Vec<ObjectId> = match from {
                    EnchantTarget::Source => vec![source],
                    EnchantTarget::EquippedBySource => src_host.into_iter().collect(),
                    EnchantTarget::Remembered => self.memory(source).map(|m| m.remembered.iter().filter_map(|t| if let Target::Object(o) = t { Some(*o) } else { None }).collect()).unwrap_or_default(),
                };
                // 武具没有「结附于」：只能贴在生物上（301.5）。原来只认灵气的「结附于」，
                // 写成 `Equipment.CanEnchantSource` 的一律筛空：宾纳里亚之望达妮娅带不下手里、坟场里的武具，先人披风捡不回武具
                if c.types.has_subtype("Equipment") && !c.keywords.iter().any(|k| matches!(k, Keyword::Enchant(_))) {
                    return hosts.iter().any(|&h| self.is_creature(h) && !self.stx_cant_attach(id, h));
                }
                c.keywords.iter().any(|k| matches!(k, Keyword::Enchant(v) if hosts.iter().any(|&h| self.card_matches(v, h, id, you))))
            }
            XProp::CanBeEnchantedBySource => self.chars(source).keywords.iter().any(|k| matches!(k, Keyword::Enchant(v) if self.card_matches(v, id, source, src.controller))),
            XProp::EnchantedPlayerOwn => self.seat.curses.get(&source) == Some(&o.owner),
            XProp::OwnerDoesntControl => o.owner != o.controller,
            XProp::CtrlControls { valid, cmp, n } => cmp.test(self.permanents_of(o.controller).into_iter().filter(|&b| matches(valid, b)).count() as i32, *n),
            XProp::CtrlLandsVsYou(cmp) => {
                let lands = |p: PlayerId| self.permanents_of(p).into_iter().filter(|&l| self.chars(l).is(CardType::Land)).count() as i32;
                cmp.test(lands(o.controller), lands(you))
            }
            XProp::Above { directly } => {
                let g = &self.player(o.owner).graveyard;
                match (g.iter().position(|&k| k == id), g.iter().position(|&k| k == source)) {
                    (Some(a), Some(b)) => if *directly { a == b + 1 } else { a > b },
                    _ => false,
                }
            }
            XProp::BottomLibrary(v) => o.zone == Zone::Library && self.player(o.owner).library.iter().find(|&&k| v.as_ref().map_or(true, |v| matches(v, k))) == Some(&id),
            XProp::TopGraveyardN(n) => o.zone == Zone::Graveyard && self.player(o.owner).graveyard.iter().rev().take(*n).any(|&k| k == id),
            XProp::YardGreatestPower => {
                let mine = c.power.unwrap_or(0);
                c.is(CardType::Creature) && self.player(you).graveyard.iter().filter(|&&g| self.chars(g).is(CardType::Creature)).all(|&g| self.chars(g).power.unwrap_or(0) <= mine)
            }
            XProp::LowestCmc => {
                let mine = self.mana_value_of(id);
                self.battlefield.iter().filter(|&&b| !self.chars(b).is(CardType::Land)).all(|&b| self.mana_value_of(b) >= mine)
            }
            XProp::GreatestCmc { kind, among } => {
                let owners: Option<Vec<PlayerId>> = among.as_ref().map(|w| {
                    let (xx, ctx) = self.filter_frame(source, x);
                    let targets = self.who_at(w, source, you, xx, &ctx);
                    // RepeatPlayers$ 途中记忆里可能同时装着「当前牌手」和前面已选的牌：优先按牌手，避免把前面已选牌的操控者混进来
                    let players: Vec<PlayerId> = targets.iter().filter_map(|t| match t {
                        Target::Player(p) => Some(*p),
                        Target::Object(_) => None,
                    }).collect();
                    if !players.is_empty() {
                        players
                    } else {
                        targets.into_iter().filter_map(|t| match t {
                            Target::Object(o) => Some(self.obj(o).controller),
                            Target::Player(_) => None,
                        }).collect()
                    }
                });
                let fits = |b: ObjectId| {
                    let bc = self.chars(b);
                    owners.as_ref().map_or(true, |ps| ps.contains(&self.obj(b).controller))
                        && match kind {
                            None => !bc.is(CardType::Land),
                            Some(v) => self.card_matches(v, b, source, you),
                        }
                };
                let set: Vec<ObjectId> = self.battlefield.iter().copied().filter(|&b| fits(b)).collect();
                let max = set.iter().map(|&b| self.mana_value_of(b)).max();
                set.contains(&id) && Some(self.mana_value_of(id)) == max
            }
            XProp::RememberedCmc { least } => {
                let set: Vec<ObjectId> = self.memory(source).map(|m| m.remembered.iter().filter_map(|t| if let Target::Object(o) = t { Some(*o) } else { None }).collect()).unwrap_or_default();
                let vals = set.iter().map(|&b| self.mana_value_of(b));
                let best = if *least { vals.min() } else { vals.max() };
                set.contains(&id) && Some(self.mana_value_of(id)) == best
            }
            XProp::Protector(w) => match (o.form.protector, w) {
                (Some(p), None) => self.is_opponent(you, p),
                (Some(p), Some(w)) => {
                    let (xx, ctx) = self.filter_frame(source, x);
                    self.who_at(w, source, you, xx, &ctx).contains(&Target::Player(p))
                }
                (None, _) => false,
            },
            _ => self.xprop_card_shares(p, id, c, source, you, x),
        }
    }

    fn colors_of(&self, id: ObjectId) -> &[Color] {
        &self.chars(id).colors
    }

    fn produces(&self, id: ObjectId) -> Vec<Option<Color>> {
        let abilities = self.mana_abilities_of(id);
        let mut out = Vec::new();
        for k in std::iter::once(None).chain(Color::ALL.iter().map(|&c| Some(c))) {
            if abilities.iter().any(|m| m.produce.can_make(k)) {
                out.push(k);
            }
        }
        out
    }

    fn xprop_card_shares(&self, p: &XProp, id: ObjectId, c: &Characteristics, source: ObjectId, you: PlayerId, x: Option<u32>) -> bool {
        let o = self.obj(id);
        let who = |w: &Who| self.xwho_objects(w, source, you, x);
        let share_color = |a: &[Color], b: &[Color]| a.iter().any(|k| b.contains(k));
        match p {
            XProp::SharesProminentColor => {
                let counts: Vec<usize> = Color::ALL.iter().map(|k| self.battlefield.iter().filter(|&&b| self.chars(b).has_color(*k)).count()).collect();
                let max = counts.iter().copied().max().unwrap_or(0);
                max > 0 && c.colors.iter().any(|k| counts[k.index()] == max)
            }
            XProp::SharesWithOther { color, who: w } => who(w).into_iter().filter(|&r| self.latest(r) != self.latest(id)).any(|r| {
                let rc = self.chars(r);
                if *color {
                    share_color(&c.colors, &rc.colors)
                } else {
                    c.types.types.iter().any(|t| rc.is(*t))
                }
            }),
            XProp::SharesColorWithLastCast => self.flt.cast_log.last().is_some_and(|&s| share_color(&c.colors, self.colors_of(s))),
            XProp::SharesColorWithActivationMana => {
                let paid = self.cnt_ability_spent(&crate::state::TriggerCtx::default()).map(|s| s.colors).unwrap_or_default();
                c.colors.iter().any(|k| paid[k.index()] > 0)
            }
            XProp::SharesColorWithProduced => {
                let produced = self.resolving.as_ref().and_then(|r| r.item.ctx.card).and_then(|card| self.flow3.produced.get(&card).copied().flatten());
                produced.is_some_and(|k| c.colors.contains(&k))
            }
            XProp::SharesCmc(w) => who(w).into_iter().any(|r| self.mana_value_of(r) == self.mana_value_of(id)),
            XProp::SameController(w) => match w {
                None => self.obj(source).controller == o.controller,
                Some(w) => who(w).into_iter().any(|r| self.obj(r).controller == o.controller),
            },
            XProp::SameOwner(w) => match w {
                None => self.obj(source).owner == o.owner,
                Some(w) => who(w).into_iter().any(|r| self.obj(r).owner == o.owner),
            },
            XProp::SharesPermanentType => {
                let sc = self.chars(source);
                [CardType::Artifact, CardType::Creature, CardType::Enchantment, CardType::Land, CardType::Planeswalker, CardType::Battle].iter().any(|&t| c.is(t) && sc.is(t))
            }
            XProp::SharesCreatureTypeWithAll(w) => {
                let others = who(w);
                !others.is_empty()
                    && others.iter().all(|&r| {
                        let rc = self.chars(r);
                        c.types.subtypes.iter().any(|s| crate::filter::valid::is_creature_type(s) && crate::filter::valid::has_subtype(rc, s))
                            || (c.has(&Keyword::Changeling) && rc.types.subtypes.iter().any(|s| crate::filter::valid::is_creature_type(s)))
                            || (rc.has(&Keyword::Changeling) && c.types.subtypes.iter().any(|s| crate::filter::valid::is_creature_type(s)))
                    })
            }
            XProp::SharesLandType(v) => {
                let lands: Vec<ObjectId> = self.battlefield.iter().copied().filter(|&b| self.card_matches_x(v, b, source, you, x)).collect();
                c.types.subtypes.iter().filter(|s| is_land_type(s)).any(|s| lands.iter().any(|&l| self.chars(l).types.has_subtype(s)))
            }
            XProp::ShareName { scope, negate } => {
                let pool: Vec<ObjectId> = match scope {
                    NameScope::Battlefield(v) => self.battlefield.iter().copied().filter(|&b| b != id && self.card_matches_x(v, b, source, you, x)).collect(),
                    NameScope::OtherYourBattlefield => self.permanents_of(you).into_iter().filter(|&b| b != id).collect(),
                    NameScope::YourGraveyard => self.player(you).graveyard.iter().copied().filter(|&g| g != id).collect(),
                    NameScope::CastThisTurn => self.flt.cast_log.clone(),
                };
                let hit = pool.iter().any(|&b| self.share_name(self.chars(b), c));
                hit != *negate
            }
            XProp::CanProduce(k) => self.produces(id).contains(k),
            XProp::CanProduceSameAs => {
                let mine = self.produces(source);
                self.produces(id).iter().any(|k| mine.contains(k))
            }
            XProp::WasDealtExcess => self.flt.excess.contains(&id),
            XProp::PaidTeamwork => match crate::faces::casting_try(id) {
                Some(crate::faces::CastTry::Listing) => true,
                Some(crate::faces::CastTry::With { paid, .. }) => paid & crate::keywords::paid::TEAMWORK != 0,
                None => o.ext.kw_paid & crate::keywords::paid::TEAMWORK != 0,
            },
            XProp::Worthy => {
                c.is(CardType::Creature) && c.types.has_supertype(crate::card::Supertype::Legendary) && !c.types.has_subtype("Villain") && (c.has_color(Color::R) || c.has_color(Color::W))
            }
            XProp::ColorsYouCtrl => self.permanents_of(you).into_iter().any(|b| share_color(&c.colors, self.colors_of(b))),
            XProp::EnemyColors => {
                // 敌对色：白黑、白红、蓝红、蓝绿、黑绿
                let enemies = [(Color::W, Color::B), (Color::W, Color::R), (Color::U, Color::R), (Color::U, Color::G), (Color::B, Color::G)];
                c.colors.len() == 2 && enemies.iter().any(|&(a, b)| c.has_color(a) && c.has_color(b))
            }
            XProp::SharesColorWithSource => share_color(&c.colors, self.colors_of(source)),
            XProp::CopiedSpell => o.token && (o.zone == Zone::Stack || self.track.came_from.get(&id) == Some(&Zone::Stack)),
            XProp::PhasedOut(t) => self.tail.phased.iter().any(|&(p, _)| p == id) && t.map_or(true, |t| c.is(t)),
            XProp::NameNotOnEnchantedPlayer => match self.seat.curses.get(&source) {
                Some(&pl) => !self.curses_on(pl).into_iter().any(|a| self.share_name(self.chars(a), c)),
                None => true,
            },
            XProp::NonBasicLandType => c.types.subtypes.iter().any(|s| is_land_type(s) && !["Plains", "Island", "Swamp", "Mountain", "Forest"].contains(&s.as_str())),
            XProp::HasActivated(ActKind::Any) => self.has_activated_ability(id),
            XProp::HasActivated(k) => self.activated_of(id).iter().any(|a| match k {
                ActKind::TapCost => a.cost.tap,
                ActKind::Exhaust => crate::card::activated::limits::restriction_of(&a.ability).is_some_and(|r| r.exhaust),
                ActKind::Any | ActKind::Other => true,
            }) || match k {
                // 法术力异能也是起动式异能（605.1a）：「费用含 {T}」的也算它（领法师之石重置露西亚·凯恩）
                ActKind::TapCost => self.mana_abilities_of(id).iter().any(|m| m.cost.tap),
                // 「还有别的起动式异能」：法术力异能里除了正在起动的这条（赋予的那条）之外还有
                ActKind::Other => self.mana_abilities_of(id).len() > 1,
                _ => false,
            },
            XProp::IsTargetingPlayer => self.targeting_item(id).into_iter().any(|s| s.targets.iter().flatten().any(|t| matches!(t, Target::Player(_)))),
            XProp::DefenderOfRememberedCtrl => {
                let rem: Vec<ObjectId> = self.memory(source).map(|m| m.remembered.iter().filter_map(|t| if let Target::Object(o) = t { Some(*o) } else { None }).collect()).unwrap_or_default();
                self.in_combat(|cb| cb.attackers.iter().any(|&(a, t)| rem.contains(&a) && self.defending_player(t) == o.controller))
            }
            XProp::IsEffect => self.mem.effects.contains_key(&id),
            // 选目标时咒语牌还没上堆叠（在手上、坟场……），所以按「不是哪条异能的来源」认：
            // 战场上的永久物、堆叠上异能的替身、正在结算或等在堆叠上的异能的来源都不是咒语
            XProp::OnStackSpell => {
                let ability = |it: &crate::state::StackItem| it.source == id && !it.is_spell();
                o.zone != Zone::Battlefield
                    && !self.is_stack_ability(id)
                    && !self.resolving.as_ref().is_some_and(|r| ability(&r.item))
                    && (o.zone == Zone::Stack || !self.stack.iter().any(ability))
            }
            XProp::OnStackAbility(kind) => {
                // 正以异能的身份指定目标的来源（「反起动式异能的辟邪」拿来源来比）
                let aiming = kind.zip(crate::track::targeting_ability(id)).is_some_and(|(want, activated)| want == activated);
                aiming
                    || self.is_stack_ability(id)
                        && kind.map_or(true, |activated| {
                            let serial = self.cnt.stack_objs.iter().find(|&&(_, o)| o == id).map(|&(s, _)| s);
                            serial.is_some_and(|s| self.cnt.activated_serials.contains(&s)) == activated
                        })
            }
            XProp::IsDamaged => o.damage > 0,
            XProp::FullyUnlocked => o.form.unlocked == [true, true],
            // 被效果翻成正面：任何面朝下的都行，除非被「不能翻成正面」挡住；显化的瞬间、法术牌只亮出、仍面朝下（701.40e）。
            // （自己用特殊动作翻面才要变身类费用或显化的生物牌，那在 crate::faces）
            XProp::CanBeTurnedFaceUp => {
                o.form.face_down && !self.trx_face_up_prevented(id) && !(o.form.manifested && (o.card.types.has(CardType::Instant) || o.card.types.has(CardType::Sorcery)))
            }
            XProp::HadToAttack => self.in_combat(|cb| cb.had_to_attack.contains(&id)),
            XProp::CouldAttackNotAttacking => !self.in_combat(|cb| cb.attackers.iter().any(|&(a, _)| a == id)) && self.attack_candidates().contains(&id),
            XProp::FirstPrinted(code) => first_printed(code, &c.name),
            XProp::CastWithDisturb => o.ext.cast_from == Some(Zone::Graveyard) && o.card.extra.disturb.is_some(),
            XProp::SharesAllTypesWithOther(w) => {
                let mut mine = c.types.types.clone();
                mine.sort();
                self.xwho_objects(w, source, you, x).into_iter().filter(|&r| r != id).any(|r| {
                    let mut t = self.chars(r).types.types.clone();
                    t.sort();
                    t == mine
                })
            }
            XProp::CanReceiveCounters(kind) => o.zone == Zone::Battlefield && !self.stx_cant_put_counter(id, kind),
            XProp::DraftNote(n) => self.draft_note_card(n, c, source, you),
            XProp::PayFor(k) => self.pay_for_spell(*k, id),
            XProp::EachGroup(_) | XProp::Group(_) => true,
            _ => false,
        }
    }

    /// 点名的对象（牌手不算）。
    pub(crate) fn xwho_objects(&self, w: &Who, source: ObjectId, you: PlayerId, x: Option<u32>) -> Vec<ObjectId> {
        let (xx, ctx) = self.filter_frame(source, x);
        self.who_at(w, source, you, xx, &ctx).into_iter().filter_map(|t| if let Target::Object(o) = t { Some(o) } else { None }).collect()
    }

    // ---------------- 牌手 ----------------

    fn pstat(&self, q: PlayerId, s: &PStat) -> i32 {
        let pl = self.player(q);
        match s {
            PStat::Life => pl.life,
            PStat::Speed => self.speed(q) as i32,
            PStat::CardsInHand => pl.hand.len() as i32,
            PStat::Permanents => self.permanents_of(q).len() as i32,
            PStat::Type(t) => self.permanents_of(q).into_iter().filter(|&id| {
                let c = self.chars(id);
                match t.as_str() {
                    "Creature" => c.is(CardType::Creature),
                    "Land" => c.is(CardType::Land),
                    "Artifact" => c.is(CardType::Artifact),
                    "Enchantment" => c.is(CardType::Enchantment),
                    "Planeswalker" => c.is(CardType::Planeswalker),
                    s => crate::filter::valid::has_subtype(c, s),
                }
            }).count() as i32,
            PStat::CreaturesInYard => pl.graveyard.iter().filter(|&&g| self.chars(g).is(CardType::Creature)).count() as i32,
        }
    }

    /// 算牌手属性时拿来当「来源」的对象：没有来源时找一个战场上的（只影响「自己」「别的」这类属性）。
    fn some_source(&self, source: Option<ObjectId>) -> Option<ObjectId> {
        source.or_else(|| self.battlefield.first().copied())
    }

    pub(crate) fn xprop_player(&self, p: &XProp, q: PlayerId, you: PlayerId, source: Option<ObjectId>) -> bool {
        let amount = |a: &crate::card::Amount| match source {
            Some(s) => self.filter_amount(a, s, you, None),
            None => self.eval_static_amount(a, None, you),
        };
        match p {
            XProp::Poison(cmp, n) => cmp.test(self.player_counter(q, &CounterKind::Named("POISON".into())), *n),
            XProp::Life(cmp, n) => cmp.test(self.player(q).life, amount(n)),
            XProp::Controls { valid, cmp, n } => {
                let Some(src) = self.some_source(source) else { return cmp.test(0, amount(n)) };
                let k = self.permanents_of(q).into_iter().filter(|&id| self.card_matches(valid, id, src, you)).count() as i32;
                cmp.test(k, amount(n))
            }
            XProp::CardsIn { zone, valid, cmp, n } => {
                let pl = self.player(q);
                let list: Vec<ObjectId> = match zone {
                    Zone::Hand => pl.hand.clone(),
                    Zone::Graveyard => pl.graveyard.clone(),
                    Zone::Library => pl.library.clone(),
                    Zone::Exile => pl.exile.clone(),
                    Zone::Battlefield => self.permanents_of(q),
                    Zone::Command => self.command_zone_of(q),
                    _ => vec![],
                };
                let Some(src) = self.some_source(source) else { return cmp.test(list.len() as i32, amount(n)) };
                let k = list.into_iter().filter(|&id| self.card_matches(valid, id, src, you)).count() as i32;
                cmp.test(k, amount(n))
            }
            XProp::Most { stat, least, strict } => {
                let mine = self.pstat(q, stat);
                self.alive().into_iter().filter(|&o| o != q).all(|o| {
                    let v = self.pstat(o, stat);
                    match (least, strict) {
                        (false, false) => v <= mine,
                        (false, true) => v < mine,
                        (true, false) => v >= mine,
                        (true, true) => v > mine,
                    }
                })
            }
            XProp::VsActive(stat, cmp) => cmp.test(self.pstat(q, stat), self.pstat(self.active, stat)),
            XProp::VsYou(stat, cmp) => cmp.test(self.pstat(q, stat), self.pstat(you, stat)),
            XProp::LifeLostThisTurn(cmp, n) => cmp.test(self.mem.turn.life_lost.get(&q).copied().unwrap_or(0), *n),
            XProp::OriginalHostRemembers => source.is_some_and(|src| {
                self.ability_sources().into_iter().filter(|&h| h != src && self.grants_to(h, src)).any(|h| self.memory(h).is_some_and(|m| m.remembered.contains(&Target::Player(q))))
            }),
            XProp::AttackedBySource { combat } => {
                let Some(src) = source else { return false };
                if *combat {
                    self.combat.as_ref().is_some_and(|c| c.attackers.iter().any(|&(a, t)| a == src && self.defending_player(t) == q))
                } else {
                    self.track.attacks.iter().any(|&(a, t)| a == src && self.defending_player(t) == q)
                }
            }
            XProp::AttackedWithCreatures => self.track.attacks.iter().any(|&(a, _)| self.obj(a).controller == q),
            XProp::AttackedYou { last, pw } => {
                let hits_you = |t: Target| match t {
                    Target::Player(p) => !*pw && p == you,
                    Target::Object(o) => *pw && self.obj(o).controller == you && self.chars(o).is(CardType::Planeswalker),
                };
                if *last {
                    self.flt.attacks_last.get(&q).is_some_and(|v| v.iter().any(|&(_, t)| hits_you(t)))
                } else {
                    self.active == q && self.track.attacks.iter().any(|&(a, t)| self.obj(a).controller == q && hits_you(t))
                }
            }
            XProp::WasAttackedBy(v) => {
                let Some(src) = self.some_source(source) else { return false };
                self.track.attacks.iter().any(|&(a, t)| t == Target::Player(q) && self.card_matches(v, a, src, you))
            }
            XProp::WasDealt { by, combat, game, times, n } => {
                let list = if *game { &self.flt.game_damage } else { &self.track.damage };
                let hits: Vec<ObjectId> = list
                    .iter()
                    .filter(|(s, t, amt, cb)| {
                        *t == Target::Player(q)
                            && *amt > 0
                            && combat.map_or(true, |want| want == *cb)
                            && match by {
                                DmgBy::Any => true,
                                DmgBy::Source => source.is_some_and(|src| self.effect_host(src) == *s || src == *s),
                                DmgBy::Valid(v) => self.some_source(source).is_some_and(|src| self.card_matches(v, *s, src, you)),
                            }
                    })
                    .map(|(s, ..)| *s)
                    .collect();
                let total: i32 = list
                    .iter()
                    .filter(|(s, t, amt, cb)| *t == Target::Player(q) && *amt > 0 && combat.map_or(true, |want| want == *cb) && hits.contains(s))
                    .map(|(_, _, amt, _)| *amt)
                    .sum();
                let value = match (times, by) {
                    (true, DmgBy::Valid(_)) => {
                        let mut u = hits.clone();
                        u.sort();
                        u.dedup();
                        u.len() as i32
                    }
                    (true, _) => hits.len() as i32,
                    (false, _) => total,
                };
                match n {
                    Some((cmp, k)) => cmp.test(value, *k),
                    None => !hits.is_empty(),
                }
            }
            XProp::DamageSingleSource(cmp, n) => {
                let mut per: BTreeMap<ObjectId, i32> = BTreeMap::new();
                for &(s, _, amt, _) in &self.track.damage {
                    if self.obj(s).controller == q {
                        *per.entry(s).or_insert(0) += amt;
                    }
                }
                per.values().any(|&v| cmp.test(v, *n))
            }
            XProp::CommittedCrime => self.track.crimes.get(&q).copied().unwrap_or(0) > 0,
            XProp::PlayerCounters { kind, cmp, n } => cmp.test(self.player_counter(q, kind), amount(n)),
            XProp::PlayerCountersMost { kind } => {
                let mine = self.player_counter(q, kind);
                self.alive().into_iter().all(|o| self.player_counter(o, kind) <= mine)
            }
            XProp::TappedLandForMana => self.flt.tapped_land_mana.contains(&q),
            XProp::HadCardsAtTurnStart => self.flt.hand_at_start.get(&q).copied().unwrap_or(0) > 0,
            XProp::Allies => q != you && self.same_team(you, q),
            XProp::CastSpellThisTurn => self.day_night.this_turn.get(q.index()).copied().unwrap_or(0) > 0,
            XProp::CastThisTurn(v) => source.is_some_and(|s| self.cnt_cast_this_turn(q, v, s, you)),
            XProp::IdleLastTurn => !self.cnt_busy_last_turn(q),
            XProp::In(set) => self.xplayers(set, source, you).contains(&q),
            XProp::DraftNote(n) => source.is_some_and(|s| self.draft_note_player(n, q, s, you)),
            _ => false,
        }
    }

    /// 一群牌手（没有结算项的地方：条件、筛选）。
    fn xplayers(&self, set: &XPlayers, source: Option<ObjectId>, you: PlayerId) -> Vec<PlayerId> {
        let item = match source {
            Some(s) => self.seat_ctx_item(s, you),
            None => match self.battlefield.first() {
                Some(&b) => StackItem { card: None, source: b, controller: you, ability: None, targets: vec![], x: 0, kicked: false, ctx: Default::default(), optional: false },
                None => return if matches!(set, XPlayers::NonOpponent) { self.alive().into_iter().filter(|&p| self.same_team(you, p)).collect() } else { vec![] },
            },
        };
        self.xplayers_at(set, &item)
    }

    fn players_of(&self, w: &Who, item: &StackItem) -> Vec<PlayerId> {
        let mut out = Vec::new();
        for t in self.who(w, item) {
            let p = match t {
                Target::Player(p) => p,
                Target::Object(o) => self.obj(o).controller,
            };
            if !out.contains(&p) {
                out.push(p);
            }
        }
        out
    }

    fn xplayers_at(&self, set: &XPlayers, item: &StackItem) -> Vec<PlayerId> {
        let you = item.controller;
        match set {
            XPlayers::Who(w) => self.players_of(w, item),
            XPlayers::OppNot(w) => {
                let not = self.players_of(w, item);
                self.opponents(you).into_iter().filter(|p| !not.contains(p)).collect()
            }
            XPlayers::Not(w) => {
                let not = self.players_of(w, item);
                self.apnap().into_iter().filter(|p| !not.contains(p)).collect()
            }
            XPlayers::OppOf(w) => {
                let of = self.players_of(w, item);
                self.apnap().into_iter().filter(|&p| self.opponent_of_each(&of, p)).collect()
            }
            XPlayers::NonOpponent => self.apnap().into_iter().filter(|&p| self.same_team(you, p)).collect(),
            XPlayers::DealtCombatDamageBy(w) => {
                let by: Vec<Target> = self.who(w, item);
                self.apnap()
                    .into_iter()
                    .filter(|&p| self.track.damage.iter().any(|&(s, t, n, cb)| cb && n > 0 && t == Target::Player(p) && by.contains(&Target::Object(s))))
                    .collect()
            }
        }
    }

    // ---------------- 点名 ----------------

    /// 被赋予的触发 `t` 是谁给 `target` 的（第 `nth` 个同样的那份对第 `nth` 个宿主）。
    /// 触发时就抄下：结算中途它离场了（幻变阴影先消灭这个生物），宿主就不再「赋予」它，OriginalHost 找不回灵气。
    pub(crate) fn trigger_grant_host(&self, target: ObjectId, t: &crate::card::TriggerDef, nth: usize) -> Option<ObjectId> {
        use crate::card::activated::Granted;
        use crate::card::statics::StaticDef;
        let gives = |h: ObjectId| {
            let granted = self.chars(h).granted.iter().filter_map(|g| match g {
                Granted::Static(st) => Some(st),
                _ => None,
            });
            self.obj(h).def.statics.iter().chain(granted).any(|s| match &s.def {
                StaticDef::Continuous { mods, .. } => mods.iter().any(|m| matches!(m, crate::card::statics::Mod::Grant(g) if matches!(g.as_ref(), Granted::Trigger(x) if x == t))),
                _ => false,
            })
        };
        let hosts: Vec<ObjectId> = self.ability_sources().into_iter().filter(|&h| h != target && gives(h) && self.grants_to(h, target)).collect();
        hosts.get(nth).or(hosts.first()).copied()
    }

    /// `host` 有没有用静态能力把异能赋予 `target`（装备、灵气、效果给的「具有『……』」）。
    fn grants_to(&self, host: ObjectId, target: ObjectId) -> bool {
        use crate::card::statics::StaticDef;
        let o = self.obj(host);
        let granted = self.chars(host).granted.iter().filter_map(|g| match g {
            crate::card::activated::Granted::Static(st) => Some(st),
            _ => None,
        });
        o.def.statics.iter().chain(granted).any(|s| match &s.def {
            StaticDef::Continuous { affected, mods, .. } if mods.iter().any(|m| matches!(m, crate::card::statics::Mod::Grant(_))) => match &affected.defined {
                Some(crate::card::Defined::Enchanted | crate::card::Defined::Equipped) => o.attached_to == Some(target),
                Some(crate::card::Defined::Itself) => host == target,
                Some(d) => {
                    let item = self.seat_ctx_item(host, o.controller);
                    self.defined(d, &item).contains(&Target::Object(target))
                }
                None => affected.valid.as_ref().is_some_and(|v| self.card_matches(v, target, host, o.controller)),
            },
            _ => false,
        })
    }

    pub(crate) fn xdefined(&self, d: &XDefined, item: &StackItem) -> Vec<Target> {
        match d {
            XDefined::PlayersWhere(inner, v) => self
                .defined(inner, item)
                .into_iter()
                .filter(|t| match *t {
                    Target::Player(p) => self.player_matches_from(v, p, item.controller, Some(item.source)),
                    Target::Object(_) => false,
                })
                .collect(),
            XDefined::Players(set) => self.xplayers_at(set, item).into_iter().map(Target::Player).collect(),
            XDefined::BottomOfLibrary => self.player(item.controller).library.first().copied().map(Target::Object).into_iter().collect(),
            XDefined::Paid(k) => self.paid_of_item(item, *k).into_iter().map(Target::Object).collect(),
            XDefined::PaidExiledCards => {
                let evidence = self.paid_of_item(item, PaidKind::Collected);
                self.paid_of_item(item, PaidKind::Exiled)
                    .into_iter()
                    .filter(|c| !evidence.contains(c))
                    .filter_map(|c| self.obj(c).moved_to)
                    .filter(|&c| self.obj(c).zone == Zone::Exile && self.obj(c).moved_to.is_none())
                    .map(Target::Object)
                    .collect()
            }
            XDefined::AttachedBy(inner) => {
                let mut out = Vec::new();
                for t in self.defined(inner, item) {
                    if let Target::Object(a) = t {
                        // 结附者已离场（实界销蚀「此灵气离开战场时，所结附的永久物……」）：换区那一刻结附就解开了，
                        // 按离场前结附着谁算（608.2h）；拿到的是新区里的新对象时回到它离场前的旧编号
                        let was = self.attached_to_or_was(a).or_else(|| self.left_battlefield_as(a).and_then(|old| self.attached_to_or_was(old)));
                        if let Some(h) = was.map(|h| self.latest(h)).filter(|&h| self.obj(h).zone == Zone::Battlefield) {
                            if !out.contains(&Target::Object(h)) {
                                out.push(Target::Object(h));
                            }
                        }
                    }
                }
                out
            }
            XDefined::AttachedTo { host, valid } => {
                let hosts: Vec<ObjectId> = self.defined(host, item).into_iter().filter_map(|t| if let Target::Object(o) = t { Some(o) } else { None }).collect();
                // 宿主已离场时按离场那一刻贴着它的、现在还在场上的（状态动作还没把灵气送走）
                let mut on: Vec<ObjectId> = Vec::new();
                for a in hosts.iter().flat_map(|&h| self.attachers_of_or_were(h)) {
                    if self.is_on_battlefield(a) && !on.contains(&a) {
                        on.push(a);
                    }
                }
                on.into_iter()
                    .filter(|&a| valid.as_ref().map_or(true, |v| self.card_matches(v, a, item.source, item.controller)))
                    .map(Target::Object)
                    .collect()
            }
            XDefined::TriggeredSpellTargets => {
                let spell = if item.ctx.stack_ref != 0 { self.stack.iter().find(|s| s.ctx.serial == item.ctx.stack_ref) } else { item.ctx.card.and_then(|c| self.stack.iter().find(|s| s.card == Some(c))) };
                spell.map(|s| s.targets.iter().flatten().copied().collect()).unwrap_or_default()
            }
            XDefined::TriggeredManaSpendersOther => {
                let Some(card) = item.ctx.card else { return vec![] };
                let caster = self.obj(card).controller;
                self.track.spent.get(&card).map(|s| s.payers()).unwrap_or_default().into_iter().filter(|&p| p != caster).map(Target::Player).collect()
            }
            XDefined::TriggeredTargets => item.ctx.all_targets(),
            XDefined::TriggeredPaid(k) => item.ctx.card.map_or_else(Vec::new, |c| self.paid_of(c, *k)).into_iter().map(Target::Object).collect(),
            XDefined::TriggeredLki(v) => item
                .ctx
                .more
                .as_ref()
                .map(|m| m.lki.iter().copied().filter(|&o| v.as_ref().map_or(true, |v| self.card_matches(v, o, item.source, item.controller))).map(Target::Object).collect())
                .unwrap_or_default(),
            XDefined::DiceCause => {
                let Some(c) = item.ctx.cause() else { return vec![] };
                self.mem.dice_causes.iter().rev().find(|(_, s)| s.ctx.serial == c.serial).map(|&(id, _)| Target::Object(id)).into_iter().collect()
            }
            XDefined::LastDamagedYou(v) => {
                let you = Target::Player(item.controller);
                self.track.damage.iter().rev().find(|(s, t, n, _)| *t == you && *n > 0 && self.card_matches(v, *s, item.source, item.controller)).map(|d| Target::Player(self.obj(d.0).controller)).into_iter().collect()
            }
            XDefined::CauseController => item.ctx.cause().map(|c| Target::Player(c.controller)).into_iter().collect(),
            XDefined::TriggeredBlockers => match (item.ctx.attacker, self.combat.as_ref()) {
                (Some(a), Some(cb)) => cb.blocks.iter().filter(|&&(_, x)| x == a).map(|&(b, _)| Target::Object(b)).collect(),
                _ => vec![],
            },
            XDefined::CastThisTurn(v) => self.mem.turn.cast.iter().copied().filter(|&c| self.card_matches(v, c, item.source, item.controller)).map(Target::Object).collect(),
            XDefined::AllPlayers => self.players.iter().map(|p| Target::Player(p.id)).collect(),
            XDefined::RememberedFirst => self.memory(self.effect_host(item.source)).or_else(|| self.memory(item.source)).and_then(|m| m.remembered.first().copied()).into_iter().collect(),
            XDefined::OriginalHost => {
                // 作费用解下的那件装备（它已不再赋予这条异能）
                if let Some(h) = item.ctx.cost_host {
                    return vec![Target::Object(h)];
                }
                let hosts: Vec<Target> = self.ability_sources().into_iter().filter(|&h| h != item.source && self.grants_to(h, item.source)).map(Target::Object).collect();
                if hosts.is_empty() {
                    vec![Target::Object(item.source)]
                } else {
                    hosts
                }
            }
            XDefined::YourCommanders => {
                self.seat.commanders.iter().filter(|(p, _)| *p == item.controller).map(|&(_, c)| self.commander_now(c)).filter(|&c| self.obj(c).zone != Zone::Gone).map(Target::Object).collect()
            }
            XDefined::PlayerToLeft => {
                let n = self.players.len();
                (1..n).map(|i| PlayerId(((item.controller.index() + i) % n) as u8)).find(|&p| !self.player(p).lost).map(Target::Player).into_iter().collect()
            }
            XDefined::OnStack(v) => {
                let mut out: Vec<ObjectId> = self.stack.iter().filter_map(|s| s.card).collect();
                out.extend(self.cnt.stack_objs.iter().map(|&(_, o)| o).filter(|&o| self.is_stack_ability(o)));
                out.into_iter().filter(|&o| self.card_matches(v, o, item.source, item.controller)).map(Target::Object).collect()
            }
            XDefined::PlayerToRight => {
                let n = self.players.len();
                (1..n).map(|i| PlayerId(((item.controller.index() + n - i) % n) as u8)).find(|&p| !self.player(p).lost).map(Target::Player).into_iter().collect()
            }
            XDefined::NextOpponent => {
                let n = self.players.len();
                (1..n).map(|i| PlayerId(((item.controller.index() + i) % n) as u8)).find(|&p| !self.player(p).lost && self.is_opponent(item.controller, p)).map(Target::Player).into_iter().collect()
            }
        }
    }
}

/// 延迟触发触发时：自己的上下文里空着的栏用造它那一项的补上（`Spawner>…` 要回头看）。
pub(crate) fn with_spawner(mut ctx: crate::state::TriggerCtx, spawn: &crate::state::TriggerCtx) -> crate::state::TriggerCtx {
    ctx.card = ctx.card.or(spawn.card);
    ctx.new_card = ctx.new_card.or(spawn.new_card);
    ctx.player = ctx.player.or(spawn.player);
    ctx.attacker = ctx.attacker.or(spawn.attacker);
    ctx.blocker = ctx.blocker.or(spawn.blocker);
    ctx.target = ctx.target.or(spawn.target);
    ctx.replaced = ctx.replaced.or(spawn.replaced);
    ctx
}

/// 「各找一张」的类数（不是这种写法为 0）。
pub(crate) fn each_groups(v: &crate::card::ValidExpr) -> usize {
    v.alts
        .iter()
        .filter_map(|a| match a.props.first() {
            Some(crate::card::filter::valid::Prop::X(x)) => match **x {
                XProp::EachGroup(i) => Some(i as usize + 1),
                _ => None,
            },
            _ => None,
        })
        .max()
        .unwrap_or(0)
}

/// 这个牌名最早印在这个系列（data/first_printed.txt）。
fn first_printed(code: &str, name: &str) -> bool {
    static TABLE: std::sync::OnceLock<mtg_meter::HashSet<(String, String)>> = std::sync::OnceLock::new();
    TABLE
        .get_or_init(|| {
            include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/data/first_printed.txt"))
                .lines()
                .filter(|l| !l.starts_with('#'))
                .filter_map(|l| l.split_once('\t'))
                .map(|(c, n)| (c.to_string(), n.to_string()))
                .collect()
        })
        .contains(&(code.to_string(), name.to_string()))
}

impl Game {
    /// 筛选写了「与其中另一张同名」（`WithSameName`）的：只留下这一堆里有同名伴的。
    pub(crate) fn flt_same_name_only(&self, v: &crate::card::ValidExpr, set: &mut Vec<ObjectId>) {
        use crate::card::filter::players_defined::GroupRule;
        let asks = v.alts.iter().flat_map(|a| a.props.iter()).any(|p| matches!(p, crate::card::filter::valid::Prop::X(x) if matches!(**x, XProp::Group(GroupRule::SameName))));
        if asks {
            let all = set.clone();
            set.retain(|&c| all.iter().any(|&o| o != c && self.share_name(self.chars(o), self.chars(c))));
        }
    }

    /// 作费用一起挑的几张满不满足筛选里的整体约束（名字各不相同、同色、坟场最上面的几张……）。
    pub(crate) fn flt_group_ok(&self, v: &crate::card::ValidExpr, pick: &[ObjectId], source: ObjectId, you: PlayerId) -> bool {
        use crate::card::filter::players_defined::GroupRule;
        let rules: Vec<GroupRule> = v
            .alts
            .iter()
            .flat_map(|a| a.props.iter())
            .filter_map(|p| match p {
                crate::card::filter::valid::Prop::X(x) => match **x {
                    XProp::Group(g) => Some(g),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        rules.into_iter().all(|g| match g {
            GroupRule::DifferentNames => {
                let mut names: Vec<&str> = pick.iter().map(|&c| self.chars(c).name.as_str()).collect();
                names.sort();
                names.dedup();
                names.len() == pick.len()
            }
            GroupRule::SameName => pick.windows(2).all(|w| self.share_name(self.chars(w[0]), self.chars(w[1]))),
            GroupRule::SameColor => {
                let first = pick.first().map(|&c| self.chars(c).colors.clone()).unwrap_or_default();
                Color::ALL.iter().any(|k| first.contains(k) && pick.iter().all(|&c| self.chars(c).has_color(*k))) || pick.len() <= 1
            }
            GroupRule::SharedCardType => {
                let first = pick.first().map(|&c| self.chars(c).types.types.clone()).unwrap_or_default();
                first.iter().any(|t| pick.iter().all(|&c| self.chars(c).is(*t))) || pick.len() <= 1
            }
            GroupRule::TypesAtLeast(n) => {
                let mut all: Vec<crate::card::CardType> = pick.iter().flat_map(|&c| self.chars(c).types.types.clone()).collect();
                all.sort();
                all.dedup();
                all.len() >= n as usize
            }
            GroupRule::TopOfGraveyard => {
                // 同一个坟场里符合条件（去掉这条约束本身也一样）的，从顶往下数前几张
                let tops: Vec<ObjectId> = self.player(you).graveyard.iter().rev().copied().filter(|&g| self.card_matches(v, g, source, you)).take(pick.len()).collect();
                pick.iter().all(|c| tops.contains(c))
            }
        })
    }

    /// 挑的牌能不能一一对上各类（每类最多 `per` 张）。
    pub(crate) fn each_assign_ok(&self, v: &crate::card::ValidExpr, cards: &[ObjectId], per: usize, source: ObjectId, you: PlayerId) -> bool {
        let groups = each_groups(v);
        let fits = |c: ObjectId, g: usize| {
            v.alts.iter().any(|a| {
                matches!(a.props.first(), Some(crate::card::filter::valid::Prop::X(x)) if matches!(**x, XProp::EachGroup(i) if i as usize == g))
                    && self.card_matches(&crate::card::ValidExpr { alts: vec![a.clone()] }, c, source, you)
            })
        };
        // 小规模回溯：逐张分到还有空位的类
        fn place(i: usize, cards: &[ObjectId], left: &mut Vec<usize>, fits: &dyn Fn(ObjectId, usize) -> bool) -> bool {
            if i == cards.len() {
                return true;
            }
            for g in 0..left.len() {
                if left[g] > 0 && fits(cards[i], g) {
                    left[g] -= 1;
                    if place(i + 1, cards, left, fits) {
                        return true;
                    }
                    left[g] += 1;
                }
            }
            false
        }
        let mut left = vec![per.max(1); groups];
        place(0, cards, &mut left, &fits)
    }
}

/// 地类别（基本地类别与非基本的地类别）。
pub(crate) fn is_land_type(s: &str) -> bool {
    matches!(s, "Plains" | "Island" | "Swamp" | "Mountain" | "Forest" | "Desert" | "Gate" | "Lair" | "Locus" | "Mine" | "Power-Plant" | "Tower" | "Urza's" | "Cave" | "Sphere" | "Town")
}
