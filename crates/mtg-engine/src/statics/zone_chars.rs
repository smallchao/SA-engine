//! 这一块的效果与不在战场上的牌的特征值：效果给坟场、放逐区里的牌的关键字（返照、延缓）。
//!
//! 层系统只算战场；不在战场上的牌被效果点名给了关键字时，在这里按「印刷值（或区里的静态能力给的）＋效果给的关键字」重算。

use crate::card::statics::restrictions::StxStatic;
use crate::card::effects::zone_grant::StxEffect;
use crate::card::statics::Layer;
use crate::card::{CounterKind, Keyword, Mod, StaticDef};
use crate::ids::PlayerId;
use crate::statics::layers::Characteristics;
use crate::decision::{Action, EngineError};
use crate::ids::ObjectId;
use crate::resolve::NodeResult;
use crate::state::{Game, StackItem, Zone};

fn off_zone(z: Zone) -> bool {
    matches!(z, Zone::Graveyard | Zone::Exile | Zone::Hand | Zone::Library | Zone::Stack | Zone::Command)
}

impl Game {
    pub(crate) fn exec_stx(&mut self, e: &StxEffect, item: &StackItem, _answer: Option<Action>) -> Result<NodeResult, EngineError> {
        match e {
            StxEffect::ZonePump { who, all, zone, keywords, duration } => {
                // 堆叠上的：点名的咒语也可能刚成为永久物（进场替代里给的），那就直接给它
                let in_zone = |g: &Game, c: ObjectId| g.obj(c).zone == *zone || (*zone == Zone::Stack && g.is_on_battlefield(c));
                let cards: Vec<ObjectId> = match (who, all) {
                    (Some(w), _) => self.who_objects(w, item).into_iter().filter(|&c| in_zone(self, c)).collect(),
                    (None, Some(v)) => {
                        let mut out = Vec::new();
                        if *zone == Zone::Stack {
                            out.extend(self.stack.iter().filter_map(|s| s.card).filter(|&c| self.card_matches(v, c, item.source, item.controller)));
                        }
                        for p in &self.players {
                            let list = match zone {
                                Zone::Graveyard => &p.graveyard,
                                Zone::Exile => &p.exile,
                                Zone::Hand => &p.hand,
                                Zone::Library => &p.library,
                                _ => continue,
                            };
                            out.extend(list.iter().copied().filter(|&c| self.card_matches(v, c, item.source, item.controller)));
                        }
                        out
                    }
                    (None, None) => vec![],
                };
                if keywords.is_empty() || cards.is_empty() {
                    return Ok(NodeResult::Done);
                }
                // 不在战场上的牌没有「来源离场」一说：跟来源有关的持续时间按一直算
                let until = self.until_for(*duration, item).unwrap_or_default();
                for c in cards {
                    // 「返照费用就是它的法术力费用」落成这张牌自己的费用
                    let mods: Vec<Mod> = keywords.iter().cloned().map(Mod::AddKeyword).collect();
                    if keywords.iter().any(|k| matches!(k, Keyword::Suspend(..))) && self.obj(c).counters.get(&CounterKind::Named("TIME".into())).copied().unwrap_or(0) > 0 {
                        // 放逐区里带时间指示物、有延缓的牌就是延缓中（702.62b）
                        self.obj_mut(c).ext.suspended = true;
                    }
                    self.add_timed(vec![c], mods, until.clone());
                    if self.obj(c).zone == Zone::Stack {
                        let ts = self.effects.last().map(|e| e.timestamp).unwrap_or(0);
                        self.stx.carry.push(ts);
                    }
                }
                self.stx_offzone_chars();
                self.refresh();
                Ok(NodeResult::Done)
            }
            StxEffect::VillainousAgain { choice, chooser } => {
                let players = self.who_players(chooser, item);
                let mut n = 0;
                for (s, st) in self.stx_statics() {
                    if let StxStatic::VillainousExtra { player, extra } = st {
                        let ctl = self.obj(s).controller;
                        if players.iter().any(|&p| self.player_matches_from(&player, p, ctl, Some(s))) {
                            n += extra as usize;
                        }
                    }
                }
                let node = crate::card::ability::Node { effect: (**choice).clone(), condition: None, optional: false };
                self.splice(item, std::iter::repeat(node).take(n).collect());
                Ok(NodeResult::Done)
            }
            StxEffect::IgnoreStatic => {
                self.stx_ignore(item.source, item.controller);
                self.refresh();
                Ok(NodeResult::Done)
            }
        }
    }

    /// 咒语成为永久物：作为咒语获得关键字的持续效果改为作用于这个永久物（其余的留在旧对象上随它作废）。
    pub(crate) fn stx_carry_from_stack(&mut self, old: ObjectId, new: ObjectId) {
        if self.stx.carry.is_empty() {
            return;
        }
        let live: Vec<u64> = self.effects.iter().map(|e| e.timestamp).collect();
        self.stx.carry.retain(|t| live.contains(t));
        let carry = self.stx.carry.clone();
        for e in self.effects.iter_mut().filter(|e| carry.contains(&e.timestamp)) {
            for a in e.affected.iter_mut().filter(|a| **a == old) {
                *a = new;
            }
        }
    }

    /// 不在战场上的牌：效果给的关键字、作用于别的区的持续效果（refresh 最后一步）。
    pub(crate) fn stx_offzone_chars(&mut self) {
        type Hit = (Layer, u64, Option<ObjectId>, PlayerId, Mod);
        let mut now: Vec<(ObjectId, Vec<Hit>)> = Vec::new();
        let add = |now: &mut Vec<(ObjectId, Vec<Hit>)>, id: ObjectId, h: Hit| match now.iter_mut().find(|(o, _)| *o == id) {
            Some(x) => x.1.push(h),
            None => now.push((id, vec![h])),
        };
        for e in &self.effects {
            // 永久（perpetually）改动在哪个区都照常作用：类别、颜色、攻防、异能各在各的层（crate::digital）
            let perpetual = self.fx.perpetual.contains(&e.timestamp);
            for &id in &e.affected {
                if !off_zone(self.obj(id).zone) {
                    continue;
                }
                // 其余的区外只吃异能这一层：关键字，和获得的异能（「你坟墓场中的生物牌获得『你可以从坟墓场施放此牌』」）
                for m in e.mods.iter().filter(|m| perpetual || matches!(m, Mod::AddKeyword(_) | Mod::Grant(_))) {
                    let layer = if perpetual { m.layer() } else { Layer::Ability };
                    add(&mut now, id, (layer, e.timestamp, None, self.obj(id).owner, m.clone()));
                }
            }
        }
        for (s, st) in self.stx_statics() {
            let StxStatic::InZones { zones, inner } = st else { continue };
            let StaticDef::Continuous { affected, mods, .. } = &inner.def else { continue };
            if !self.static_condition_ok(&inner, s) {
                continue;
            }
            let ctl = self.obj(s).controller;
            let ts = self.obj(s).timestamp;
            let mut cards: Vec<ObjectId> = Vec::new();
            for z in &zones {
                match z {
                    Zone::Stack => cards.extend(self.stack.iter().filter_map(|i| i.card)),
                    // 命令区里的指挥官（「你拥有的指挥官有伪装」）
                    Zone::Command => cards.extend(self.command_cards()),
                    Zone::Hand | Zone::Graveyard | Zone::Library | Zone::Exile => {
                        for p in &self.players {
                            cards.extend(match z {
                                Zone::Hand => p.hand.iter(),
                                Zone::Graveyard => p.graveyard.iter(),
                                Zone::Library => p.library.iter(),
                                _ => p.exile.iter(),
                            });
                        }
                    }
                    _ => {}
                }
            }
            for c in cards {
                let hit = match (&affected.defined, &affected.valid) {
                    (None, Some(v)) => self.card_matches(v, c, s, ctl),
                    (Some(crate::card::Defined::Itself), v) => c == s && v.as_ref().map_or(true, |v| self.card_matches(v, c, s, ctl)),
                    _ => false,
                };
                if hit {
                    for m in mods {
                        add(&mut now, c, (m.layer(), ts, Some(s), ctl, m.clone()));
                    }
                }
            }
        }
        // 特征定义异能在各区都起作用（604.3）：手牌、坟场、牌库、放逐、堆叠、命令区里的塔莫耶夫照样按坟场算攻防。
        // 时间戳记 0：同一层里排在别的效果前面（613.3）
        let mut cda_cards: Vec<ObjectId> = self.stack.iter().filter_map(|i| i.card).collect();
        cda_cards.extend(self.command_cards());
        for p in &self.players {
            cda_cards.extend(p.hand.iter().chain(&p.graveyard).chain(&p.library).chain(&p.exile));
        }
        for c in cda_cards {
            let o = self.obj(c);
            if o.form.face_down {
                continue;
            }
            for st in &o.def.statics {
                // 「在各区都起作用、只改自己」的（法拉吉旅人「是五色，此异能不影响标识色」写成 CharacteristicDefining$ False | EffectZone$ All）
                // 同样在堆叠上、手里生效：延森「若该咒语是五色」要看见它
                let self_anywhere = |a: &crate::card::statics::Affected| {
                    st.anywhere && (matches!(a.defined, Some(crate::card::Defined::Itself)) || a.defined.is_none() && a.valid.as_ref().is_some_and(|v| v.is_self_only()))
                };
                if let StaticDef::Continuous { mods, affected, cda } = &st.def {
                    if !*cda && !self_anywhere(affected) {
                        continue;
                    }
                    // 带条件的（「只要你操控沙漠，它有闪现」）条件不满足就不套
                    if !self.granted_static_ok(st, c) {
                        continue;
                    }
                    for m in mods {
                        add(&mut now, c, (m.layer(), 0, Some(c), o.owner, m.clone()));
                    }
                }
            }
        }
        // 坟场里的牌给自己的（「只要它在坟场里，它有……」）
        for (c, inner) in self.stx_graveyard_statics() {
            let StaticDef::Continuous { affected, mods, .. } = &inner.def else { continue };
            let ctl = self.obj(c).controller;
            if affected.defined.is_none() && affected.valid.as_ref().is_some_and(|v| v.is_self_only() && self.card_matches(v, c, c, ctl)) {
                for m in mods {
                    add(&mut now, c, (m.layer(), self.obj(c).timestamp, Some(c), ctl, m.clone()));
                }
            }
        }
        let before = std::mem::take(&mut self.stx.offzone);
        if now.is_empty() && before.is_empty() {
            return;
        }
        let mut touched: Vec<ObjectId> = before;
        touched.extend(now.iter().map(|(o, _)| *o));
        touched.sort();
        touched.dedup();
        for o in touched {
            let zone = self.obj(o).zone;
            if !off_zone(zone) || self.obj(o).form.face_down {
                continue;
            }
            // 起点：印刷值；区里静态能力给过关键字的（crate::effects::extra）这一轮已经从印刷值重算过，在它上面加；
            // 堆叠上的咒语加上作为咒语获得的关键字
            let mut ch = if self.tail.zone_granted.contains(&o) { (*self.chars[o.index()]).clone() } else { Characteristics::printed(&self.obj(o).def) };
            if zone == Zone::Stack {
                // 不去重：瀑击这类触发式关键字每个实例各触发一次（702.85c，虚空饕体祖禄铎给「瀑击，瀑击」）
                ch.keywords.extend(self.tail_spell_keywords(o, self.obj(o).controller));
            }
            if let Some((_, hits)) = now.iter_mut().find(|(x, _)| *x == o) {
                hits.sort_by_key(|h| (h.0, h.1));
                // 永久地「成为 4/4 生物」的非生物牌：设攻防之前要先有攻防
                if ch.power.is_none() && hits.iter().any(|h| matches!(h.4, Mod::SetPower(_) | Mod::SetToughness(_))) {
                    ch.power = Some(0);
                    ch.toughness = Some(0);
                }
                for (_, _, src, ctl, m) in hits.iter() {
                    self.stx_apply_offzone(m, &mut ch, *src, *ctl);
                }
            }
            self.chars[o.index()] = std::sync::Arc::new(ch);
        }
        self.stx.offzone = now.into_iter().map(|(o, _)| o).collect();
    }

    /// 牌刚换进战场以外的区：有作用于那个区的静态能力（阿米娜图「你手上的结界牌有奇迹」）时立刻重算，
    /// 换区事件触发的东西（本回合第一抓的奇迹）要看到它在新区里的样子，不能等下一次 refresh。
    pub(crate) fn stx_offzone_chars_on_entry(&mut self, to: Zone) {
        use crate::card::effects::misc::TailStatic;
        let tail = self.active_statics().iter().any(|(_, st)| matches!(st, StaticDef::Tail(t) if matches!(&**t, TailStatic::ZoneKeywords { zones, .. } if zones.contains(&to))));
        if tail || self.stx_statics().iter().any(|(_, st)| matches!(st, StxStatic::InZones { zones, .. } if zones.contains(&to))) {
            self.tail_zone_chars();
            self.stx_offzone_chars();
        }
    }

    /// 牌进了战场以外的区：它「不在战场上时」的特征定义套上。
    pub(crate) fn stx_off_battlefield_chars(&mut self, id: ObjectId) {
        let mods: Vec<Mod> = self
            .obj(id)
            .def
            .statics
            .iter()
            .filter_map(|st| match &st.def {
                StaticDef::Stx(b) => match &**b {
                    StxStatic::OffBattlefieldSelf { mods } => Some(mods.clone()),
                    _ => None,
                },
                _ => None,
            })
            .flatten()
            .collect();
        if mods.is_empty() {
            return;
        }
        let mut ch = (*self.chars[id.index()]).clone();
        let ctl = self.obj(id).owner;
        let mut ordered = mods;
        ordered.sort_by_key(|m| m.layer());
        for m in &ordered {
            // 攻防改动要先有攻防（「它是 1/1 生物」）
            if matches!(m, Mod::SetPower(_) | Mod::SetToughness(_)) {
                if ch.power.is_none() {
                    ch.power = Some(0);
                }
                if ch.toughness.is_none() {
                    ch.toughness = Some(0);
                }
            }
            self.stx_apply_offzone(m, &mut ch, Some(id), ctl);
        }
        self.chars[id.index()] = std::sync::Arc::new(ch);
    }

    /// 不在战场上的牌套一条改动（层的顺序由调用方排好）。
    fn stx_apply_offzone(&self, m: &Mod, c: &mut Characteristics, src: Option<ObjectId>, ctl: PlayerId) {
        match m {
            Mod::AddType(t) => {
                if !c.types.types.contains(t) {
                    c.types.types.push(*t);
                }
            }
            Mod::AddSubtype(s) => {
                if !c.types.has_subtype(s) {
                    c.types.subtypes.push(s.clone());
                }
            }
            Mod::RemoveCreatureTypes => c.types.subtypes.retain(|s| !crate::filter::valid::is_creature_type(s)),
            Mod::SetColor(cols) => c.colors = cols.clone(),
            Mod::SetChosenColor => c.colors = src.and_then(|s| self.memory(s)).map(|m| m.chosen_colors.clone()).unwrap_or_default(),
            Mod::SetCommanderColor => {
                if let Some(col) = src.and_then(|s| self.commander_color(s)) {
                    c.colors = vec![col];
                }
            }
            Mod::AddKeyword(k) => {
                if !c.keywords.contains(k) {
                    c.keywords.push(k.clone());
                }
            }
            Mod::RemoveKeyword(k) => c.keywords.retain(|x| x != k),
            Mod::RemoveAllAbilities => {
                c.keywords.clear();
                c.granted.clear();
                c.gained_from.clear();
                c.abilities_removed = true;
            }
            Mod::Grant(g) => c.granted.push((**g).clone()),
            Mod::SetPower(a) => c.power = c.power.map(|_| self.eval_static_amount(a, src, ctl)),
            Mod::SetToughness(a) => c.toughness = c.toughness.map(|_| self.eval_static_amount(a, src, ctl)),
            Mod::AddPower(a) => c.power = c.power.map(|p| p + self.eval_static_amount(a, src, ctl)),
            Mod::AddToughness(a) => c.toughness = c.toughness.map(|t| t + self.eval_static_amount(a, src, ctl)),
            Mod::Tail(t) => self.apply_tail_mod(t, c, src, ctl, None),
            Mod::Stx(m) => crate::statics::apply_stx_mod(m, c),
            Mod::Fxp(f) => crate::effects::params::apply_mod(f, c),
            Mod::GainControl | Mod::GainControlMonarch | Mod::Goad => {}
        }
    }
}
