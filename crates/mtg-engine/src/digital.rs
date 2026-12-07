//! Arena 数字牌（炼金）机制在规则层：永久改动（perpetually）、强度（Starting intensity／Intensify）、寻获（Seek）。
//!
//! - 永久改动是一条从不到期的持续效果（`Until::Perpetual`），作用对象换区后照样作用于那张牌的新对象：
//!   在战场上照层次与时间戳套（statics::layers），不在战场上时在各区照样套（statics::zone_chars）。
//!   它不是可复制的值：复制那个永久物的复制品拿不到。
//! - 强度是牌上记着的一个数：没改过就是起始强度，`Intensify` 加上去；同样跟着牌换区。
//! - 寻获：从牌库里随机拿符合条件的牌放进手上，不洗牌、不展示。

use crate::card::effects::digital::DigitalEffect;
use crate::card::statics::Mod;
use crate::decision::{Action, EngineError};
use crate::ids::ObjectId;
use crate::pipeline::MoveOpts;
use crate::resolve::NodeResult;
use crate::state::{ContinuousEffect, Game, StackItem, Zone};

impl Game {
    /// 换区（state::move_card_raw）：永久改动改为作用于新对象，强度带过去。
    pub(crate) fn digital_follow(&mut self, from: ObjectId, to: ObjectId) {
        if !self.fx.perpetual.is_empty() {
            let live: Vec<u64> = self.effects.iter().map(|e| e.timestamp).collect();
            self.fx.perpetual.retain(|t| live.contains(t));
            let perpetual = std::mem::take(&mut self.fx.perpetual);
            for e in self.effects.iter_mut().filter(|e| perpetual.contains(&e.timestamp)) {
                for a in e.affected.iter_mut().filter(|a| **a == from) {
                    *a = to;
                }
            }
            self.fx.perpetual = perpetual;
        }
        if let Some(&n) = self.mem.intensity.get(&from) {
            self.mem.intensity.insert(to, n);
        }
    }

    /// 这张牌对 `who` 来说不是起始套牌里的牌（Arena 的「isn't from your starting deck」）：
    /// 召现或轮抓造出来的、备牌里拿来的、别人的牌（劫掠来的），以及施放的复制品（备法咒语、「施放一张复制品」）。
    pub fn outside_starting_deck(&self, id: ObjectId, who: crate::ids::PlayerId) -> bool {
        let o = self.obj(id);
        o.token || o.ext.outsider || o.owner != who
    }

    /// 起始套牌的张数：这位牌手还在对局里的牌，去掉后来造出来的和备牌。
    pub fn starting_deck_size(&self, who: crate::ids::PlayerId) -> i32 {
        self.objects.iter().filter(|o| o.owner == who && !o.token && !o.ext.outsider && !matches!(o.zone, Zone::Gone | Zone::Sideboard)).count() as i32
    }

    /// 这张牌的强度：改过的按改过的，否则是起始强度；两样都没有就是没有强度。
    pub fn intensity(&self, id: ObjectId) -> Option<i32> {
        self.mem.intensity.get(&id).copied().or_else(|| self.obj(id).def.ext.starting_intensity.map(|n| n as i32))
    }

    /// 法术力费用的永久改动（「永久并入 {R}」「法术力费用永久变成 {5}」）：在算层之前，把改了费用的定义换进对象。
    /// 费用不是层里的特征（施法费用、法术力值、献祭等都直接读定义），换定义后各处照常读到新费用；
    /// 颜色随费用（202.2）：原本颜色就是费用定的，按新费用算，否则（有颜色标示）只把并入的颜色加上去。
    /// 底子：上次换进去的还在就沿用原来的底子，否则（复制、文字改变、翻面换了定义）以现在的为底子。
    pub(crate) fn cost_refresh(&mut self) {
        use crate::card::effects::params::FxpMod;
        use std::sync::Arc;
        let mut want: std::collections::BTreeMap<ObjectId, Vec<(u64, &FxpMod)>> = Default::default();
        for e in &self.effects {
            for m in &e.mods {
                if let Mod::Fxp(f) = m {
                    if matches!(**f, FxpMod::Incorporate(_) | FxpMod::SetManaCost(_)) {
                        for &a in &e.affected {
                            want.entry(a).or_default().push((e.timestamp, f));
                        }
                    }
                }
            }
        }
        if want.is_empty() && self.fx.cost_base.is_empty() {
            return;
        }
        let mut ids: Vec<ObjectId> = want.keys().chain(self.fx.cost_base.keys()).copied().collect();
        ids.sort();
        ids.dedup();
        let mut puts: Vec<(ObjectId, Arc<crate::card::CardDef>)> = Vec::new();
        let mut new_base = std::collections::BTreeMap::new();
        for id in ids {
            if self.obj(id).zone == Zone::Gone {
                continue;
            }
            let cur = self.obj(id).def.clone();
            let stored = self.fx.cost_base.get(&id).filter(|(_, last)| Arc::ptr_eq(last, &cur));
            let base = stored.map_or_else(|| cur.clone(), |(b, _)| b.clone());
            let mut cost = base.mana_cost.clone();
            let mut mods = want.get(&id).cloned().unwrap_or_default();
            mods.sort_by_key(|(t, _)| *t);
            for (_, m) in mods {
                cost = match m {
                    FxpMod::Incorporate(c) => cost.plus(c),
                    FxpMod::SetManaCost(c) => c.clone(),
                    _ => cost,
                };
            }
            if cost == base.mana_cost {
                // 改动都没了（或改了等于没改）：换回底子
                if !Arc::ptr_eq(&cur, &base) {
                    puts.push((id, base));
                }
                continue;
            }
            // 底子与结果都没变：上次换进去的照用
            if let Some((_, last)) = stored.filter(|(_, last)| last.mana_cost == cost) {
                new_base.insert(id, (base, last.clone()));
                continue;
            }
            let mut d = (*base).clone();
            let sorted = |mut v: Vec<crate::mana::Color>| {
                v.sort_by_key(|c| c.index());
                v
            };
            d.colors = if sorted(base.colors.clone()) == sorted(base.mana_cost.colors()) {
                cost.colors()
            } else {
                let mut c = base.colors.clone();
                c.extend(cost.colors().into_iter().filter(|x| !base.colors.contains(x)));
                c
            };
            d.mana_cost = cost;
            let d = Arc::new(d);
            puts.push((id, d.clone()));
            new_base.insert(id, (base, d));
        }
        for (id, d) in puts {
            self.set_face(id, d);
        }
        self.fx.cost_base = new_base;
    }

    /// 费用永久改动之前的定义：可复制值（707.2，永久改动不可复制）与文字改变的底子看这份。
    pub(crate) fn pre_cost(&self, id: ObjectId) -> std::sync::Arc<crate::card::CardDef> {
        let def = &self.obj(id).def;
        match self.fx.cost_base.get(&id) {
            Some((base, last)) if std::sync::Arc::ptr_eq(last, def) => base.clone(),
            _ => def.clone(),
        }
    }

    /// 作用于这个对象的永久改动（界面列「永久获得……」用）。
    pub fn perpetual_effects_on(&self, id: ObjectId) -> Vec<&ContinuousEffect> {
        if self.fx.perpetual.is_empty() {
            return vec![];
        }
        self.effects.iter().filter(|e| e.affected.contains(&id) && self.fx.perpetual.contains(&e.timestamp)).collect()
    }

    /// 对局里所有的牌（各区，连同堆叠上的咒语与命令区）。
    fn digital_all_cards(&self) -> Vec<ObjectId> {
        let mut out = self.battlefield.clone();
        for p in &self.players {
            out.extend(p.hand.iter().chain(&p.library).chain(&p.graveyard).chain(&p.exile));
        }
        out.extend(self.stack.iter().filter_map(|s| s.card));
        // 正在结算的那个咒语已经离开堆叠列表（「你拥有的所有合唱牌」包括它自己）
        out.extend(self.resolving.as_ref().and_then(|r| r.item.card));
        out.extend(self.command_cards());
        out.sort();
        out.dedup();
        out
    }

    pub(crate) fn exec_digital(&mut self, e: &DigitalEffect, item: &StackItem, _answer: Option<Action>) -> Result<NodeResult, EngineError> {
        match e {
            DigitalEffect::Seek { who, kinds, num, pool, top, store } => {
                let n = self.amount(num, item).max(0) as usize;
                if n == 0 {
                    return Ok(NodeResult::Done);
                }
                let mut found = Vec::new();
                for p in self.who_players(who, item) {
                    let before = found.len();
                    for k in kinds {
                        let base: Vec<ObjectId> = match (pool, top) {
                            (Some(w), _) => self.who_objects(w, item),
                            // 牌库末尾是顶
                            (None, Some(n)) => self.player(p).library.iter().rev().take(*n).copied().collect(),
                            (None, None) => self.player(p).library.clone(),
                        };
                        let mut cands: Vec<ObjectId> = base
                            .into_iter()
                            .filter(|&c| self.obj(c).zone == Zone::Library && self.obj(c).owner == p)
                            .filter(|&c| k.as_ref().map_or(true, |v| self.card_matches(v, c, item.source, item.controller)))
                            .collect();
                        for _ in 0..n {
                            if cands.is_empty() {
                                break;
                            }
                            let i = self.rng.below(cands.len() as u64) as usize;
                            let c = cands.remove(i);
                            if let Some(new) = self.move_object(c, Zone::Hand, MoveOpts::default()) {
                                if self.obj(new).zone == Zone::Hand {
                                    found.push(new);
                                }
                            }
                        }
                    }
                    if found.len() > before {
                        self.emit(crate::events::Event::SoughtBatch { player: p, cards: found[before..].to_vec() });
                    }
                }
                if let Some(s) = store {
                    if !found.is_empty() {
                        let host = item.source;
                        self.store_objects(host, *s, &found);
                    }
                }
                Ok(NodeResult::Done)
            }
            DigitalEffect::Intensify { who, all, amount } => {
                let n = self.amount(amount, item);
                let cards: Vec<ObjectId> = match (all, who) {
                    (Some(v), _) => self.digital_all_cards().into_iter().filter(|&c| self.card_matches(v, c, item.source, item.controller)).collect(),
                    (None, Some(w)) => self.who_objects(w, item),
                    (None, None) => vec![],
                };
                for c in cards {
                    let cur = self.intensity(c).unwrap_or(0);
                    self.mem.intensity.insert(c, cur + n);
                }
                Ok(NodeResult::Done)
            }
            DigitalEffect::LosePerpetual => {
                // 来源可能已换区（施放时触发的那张已上了战场）：永久改动跟着牌走，找它现在的对象
                let Some(ab) = item.ability.clone() else { return Ok(NodeResult::Done) };
                let mut host = item.source;
                while let Some(next) = self.obj(host).moved_to {
                    host = next;
                }
                let hit = |m: &Mod| matches!(m, Mod::Grant(g) if matches!(g.as_ref(), crate::card::activated::Granted::Trigger(t) if t.ability == *ab));
                let ended: Vec<u64> = self
                    .effects
                    .iter()
                    .filter(|e| self.fx.perpetual.contains(&e.timestamp) && e.affected.contains(&host) && e.mods.iter().any(hit))
                    .map(|e| e.timestamp)
                    .collect();
                if !ended.is_empty() {
                    self.effects.retain(|e| !ended.contains(&e.timestamp));
                    self.fx.perpetual.retain(|t| !ended.contains(t));
                    self.refresh();
                }
                Ok(NodeResult::Done)
            }
        }
    }
}

impl Game {
    /// 专精（炼金）：作为费用弃掉的那张牌是什么颜色（基本地按地类别：平原白、海岛蓝……），这张牌就永久换成那个颜色的专精面；
    /// 弃的牌有好几种颜色时选一种。换的是实体牌（`card`）：换区、离场回来都是专精后的那张。专精后发「专精了」。
    pub(crate) fn exec_specialize(&mut self, item: &StackItem, answer: Option<Action>) -> Result<Option<crate::decision::Decision>, EngineError> {
        use crate::card::Layout;
        use crate::decision::{Decision, Opt, Purpose};
        use crate::mana::Color;
        let src = item.source;
        let card = self.obj(src).card.clone();
        if card.layout != Layout::Specialize || card.faces.is_empty() || self.obj(src).zone == Zone::Gone {
            return Ok(None);
        }
        let Some(&dis) = self.memory(src).and_then(|m| m.paid_discarded.last()) else { return Ok(None) };
        let ch = self.chars(dis);
        let mut colors: Vec<Color> = ch.colors.clone();
        if ch.is(crate::card::CardType::Land) {
            for (sub, c) in [("Plains", Color::W), ("Island", Color::U), ("Swamp", Color::B), ("Mountain", Color::R), ("Forest", Color::G)] {
                if ch.types.has_subtype(sub) && !colors.contains(&c) {
                    colors.push(c);
                }
            }
        }
        colors.retain(|c| card.extra.specialize.contains(c));
        let color = match colors.as_slice() {
            [] => return Ok(None),
            [c] => *c,
            _ => match answer {
                Some(Action::PickOptions { picks }) if picks.len() == 1 && picks[0] < colors.len() => colors[picks[0]],
                Some(a) => return Err(EngineError::Illegal(format!("要选专精成哪种颜色，不能 {a:?}"))),
                None => {
                    let options = colors.iter().map(|&c| Opt::Color(c)).collect();
                    let player = self.obj(src).controller;
                    return Ok(Some(Decision::PickOptions { player, source: Some(src), purpose: Purpose::ChooseColor, options, min: 1, max: 1 }));
                }
            },
        };
        let Some(i) = card.extra.specialize.iter().position(|&c| c == color) else { return Ok(None) };
        // 专精面记着专精前那张（取消专精时换回去）：layout 仍是专精、faces 只有原来那张、没有专精颜色
        let mut face = (*card.faces[i]).clone();
        face.faces = vec![card.clone()];
        face.extra.specialize.clear();
        let face = std::sync::Arc::new(face);
        self.obj_mut(src).card = face.clone();
        self.set_face(src, face);
        self.settled = false;
        let ctl = self.obj(src).controller;
        self.trx_mechanic(crate::card::trigger::modes::Mechanic::Specialized, ctl, Some(src), 0);
        Ok(None)
    }

    /// 取消专精：专精过的换回专精前那张（不论在哪个区）。换了返回 true。
    pub(crate) fn unspecialize(&mut self, id: ObjectId) -> bool {
        let card = self.obj(id).card.clone();
        let specialized = card.layout == crate::card::Layout::Specialize && card.extra.specialize.is_empty() && card.faces.len() == 1;
        if !specialized || self.obj(id).zone == Zone::Gone {
            return false;
        }
        let base = card.faces[0].clone();
        self.obj_mut(id).card = base.clone();
        self.set_face(id, base);
        self.settled = false;
        true
    }
}
