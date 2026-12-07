//! 关键字长尾的其余部分：相位（702.26）、发掘式抓牌（挖掘 702.52）、编码（702.99）、萦绕（702.55）、
//! 史诗（702.50）、涟漪（702.60）、范式（702.188）、强化（702.67）、践踏鹏洛客（702.19c）、嗜血 X。
//!
//! 「施放一张牌的复制品」一律做成：在放逐区造一个复制品（像衍生物一样离开就消失），再给一个免费施放窗口。

use std::sync::Arc;

use crate::card::ability::{Effect, Node, TargetSlot};
use crate::card::keyword::additions::KwEffect;
use crate::card::{Ability, CardType, CounterKind, Keyword, ValidExpr};
use crate::decision::{Action, AltCast, Decision, EngineError, Purpose};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::pipeline::MoveOpts;
use crate::state::{Game, PendingTrigger, StackItem, Step, Target, TriggerCtx, Zone};

use crate::keywords::cast::CastWindow;

/// 史诗留下的：每个维持开始时复制一次的咒语。
#[derive(Clone, Debug)]
pub struct EpicSpell {
    /// 史诗咒语那张牌（离开堆叠后的旧编号，只当触发的来源）
    pub source: ObjectId,
    pub player: PlayerId,
    pub def: Arc<crate::card::CardDef>,
    pub ability: Arc<Ability>,
    pub x: u32,
}

fn kw_node(k: KwEffect) -> Node {
    Node { effect: Effect::Keyword(k), condition: None, optional: false }
}

fn trig(source: ObjectId, controller: PlayerId, slots: Vec<TargetSlot>, nodes: Vec<Node>, optional: bool, ctx: TriggerCtx) -> PendingTrigger {
    PendingTrigger { source, controller, ability: Arc::new(Ability { slots, nodes, modes: None }), optional, ctx }
}

impl Game {
    // ---------- 相位 ----------

    /// 重置步骤里要相位离开的：主动牌手操控的、有相位的永久物（702.26a）。要在相位回来之前取，
    /// 刚相位回来的这次不再离开。
    pub(crate) fn phasing_out_candidates(&self, active: PlayerId) -> Vec<ObjectId> {
        self.permanents_of(active).into_iter().filter(|&id| self.has_keyword(id, &Keyword::Phasing)).collect()
    }

    // ---------- 挖掘 ----------

    fn dredge_options(&self, p: PlayerId) -> Vec<ObjectId> {
        let lib = self.player(p).library.len() as u32;
        self.player(p)
            .graveyard
            .iter()
            .copied()
            .filter(|&c| self.chars(c).keywords.iter().any(|k| matches!(k, Keyword::Dredge(n) if *n <= lib)))
            .collect()
    }

    /// 抓牌步骤的那一抓：坟场里有能挖掘的牌就先问（不挖就照常抓）。问了返回 true。
    /// 效果让你抓的牌不在这里问（结算中的抓牌不停下来），只按普通抓牌算：简化。
    pub(crate) fn dredge_prompt(&mut self, p: PlayerId) -> bool {
        if self.awaiting.is_some() {
            return false;
        }
        let options = self.dredge_options(p);
        if options.is_empty() {
            return false;
        }
        self.awaiting = Some(Decision::PickCards { player: p, source: None, purpose: Purpose::Dredge, options, min: 0, max: 1 });
        true
    }

    /// 回答挖掘：选了就磨 n 张、把它移回手上（替代这次抓牌）；没选就照常抓。
    pub(crate) fn answer_dredge(&mut self, p: PlayerId, cards: Vec<ObjectId>) {
        match cards.first() {
            Some(&c) if self.obj(c).zone == Zone::Graveyard => self.do_dredge(p, c),
            _ => self.draw_undredged(p),
        }
    }

    fn do_dredge(&mut self, p: PlayerId, c: ObjectId) {
        let n = self.chars(c).keywords.iter().find_map(|k| if let Keyword::Dredge(n) = k { Some(*n) } else { None }).unwrap_or(0);
        let top: Vec<ObjectId> = self.player(p).library.iter().rev().take(n as usize).copied().collect();
        for t in top {
            self.move_object(t, Zone::Graveyard, MoveOpts::default());
        }
        self.move_object(c, Zone::Hand, MoveOpts::default());
        *self.kw.draws.entry(p).or_insert(0) += 1;
    }

    /// 抓牌步骤以外的抓牌（效果让你抓、一次抓几张的每一张）也可以改为挖掘（702.52a）：在事件当下问（crate::suspend）。
    /// 挖掘了返回 true（这次抓牌被替代）。
    pub(crate) fn dredge_instead_of_draw(&mut self, p: PlayerId) -> bool {
        if self.awaiting.is_some() {
            return false;
        }
        let options = self.dredge_options(p);
        if options.is_empty() {
            return false;
        }
        let d = Decision::PickCards { player: p, source: None, purpose: Purpose::Dredge, options: options.clone(), min: 0, max: 1 };
        match self.mid_ask(d) {
            Some(crate::decision::Action::PickCards { cards }) => match cards.first() {
                Some(&c) if options.contains(&c) && self.obj(c).zone == Zone::Graveyard => {
                    self.do_dredge(p, c);
                    true
                }
                _ => false,
            },
            _ => false,
        }
    }

    // ---------- 编码、范式、涟漪：施放一张牌的复制品 ----------

    /// 在放逐区造一张牌的复制品，给它的主人一个免费施放窗口；不施放就留着，状态检查时消失。
    fn cast_copy_of(&mut self, player: PlayerId, def: Arc<crate::card::CardDef>) {
        let id = self.create_card(player, def, Zone::Exile);
        let o = self.obj_mut(id);
        o.token = true;
        o.controller = player;
        self.open_cast_window(CastWindow { player, card: id, alt: AltCast::Free, decline_to: None, face: None });
    }

    /// 这一族的触发（编码的生物造成战斗伤害、萦绕的生物死去、史诗与范式的阶段触发、嗜血统计）。
    pub(crate) fn collect_misc_triggers(&mut self, ev: &Event, found: &mut Vec<PendingTrigger>) {
        match ev {
            Event::Damage { source, target: Target::Player(p), amount, combat } => {
                *self.kw.damage_to.entry(*p).or_insert(0) += amount;
                if *combat {
                    for &(card, creature) in &self.kw.encoded {
                        if creature == *source && self.obj(card).zone == Zone::Exile && self.is_on_battlefield(creature) {
                            let ctl = self.obj(creature).controller;
                            found.push(trig(creature, ctl, vec![], vec![kw_node(KwEffect::CastCopyOf)], true, TriggerCtx { card: Some(card), ..TriggerCtx::default() }));
                        }
                    }
                }
            }
            Event::ZoneChanged { from, to, from_zone: Zone::Battlefield, to_zone: Zone::Graveyard, .. } => {
                // 萦绕着它的牌：执行萦绕效果
                for &(card, haunted) in &self.kw.haunting {
                    if haunted == *from && self.obj(card).zone == Zone::Exile {
                        if let Some(ab) = self.obj(card).def.ext.haunt.clone() {
                            let owner = self.obj(card).owner;
                            found.push(PendingTrigger { source: card, controller: owner, ability: Arc::new(ab), optional: false, ctx: TriggerCtx::default() });
                        }
                    }
                }
                // 有萦绕的生物死去：放逐它萦绕目标生物
                let c = self.chars(*from);
                if c.is(CardType::Creature) && c.has(&Keyword::Haunt) && !c.abilities_removed {
                    found.push(self.haunt_trigger(*to));
                }
            }
            Event::ZoneChanged { from, to, from_zone: Zone::Stack, to_zone: Zone::Graveyard, .. } if self.obj(*from).ext.haunt_resolved => {
                found.push(self.haunt_trigger(*to));
            }
            Event::StepBegan { step: Step::Upkeep, active, .. } => {
                for i in 0..self.kw.epic.len() {
                    if self.same_team(self.kw.epic[i].player, *active) {
                        let src = self.kw.epic[i].source;
                        found.push(trig(src, *active, vec![], vec![kw_node(KwEffect::EpicCopy(i))], false, TriggerCtx::default()));
                    }
                }
            }
            Event::StepBegan { step: Step::Main1, active, .. } => {
                // 队友的第一个行动阶段也算（双头巨人共用回合，810.6）
                for &(p, card) in &self.kw.paradigms {
                    if self.same_team(p, *active) {
                        found.push(trig(card, p, vec![], vec![kw_node(KwEffect::CastCopyOf)], true, TriggerCtx { card: Some(card), ..TriggerCtx::default() }));
                    }
                }
            }
            _ => {}
        }
    }

    /// 给界面看的萦绕关系：(放逐区的牌, 它萦绕的生物)。两头都还在才算，被萦绕的生物离场就断了
    pub fn haunt_links(&self) -> impl Iterator<Item = (ObjectId, ObjectId)> + '_ {
        self.kw.haunting.iter().copied().filter(|&(card, creature)| self.exile_link_alive(card, creature))
    }

    /// 给界面看的暗码关系：(放逐区的牌, 它编码在上面的生物)
    pub fn encoded_links(&self) -> impl Iterator<Item = (ObjectId, ObjectId)> + '_ {
        self.kw.encoded.iter().copied().filter(|&(card, creature)| self.exile_link_alive(card, creature))
    }

    fn exile_link_alive(&self, card: ObjectId, creature: ObjectId) -> bool {
        self.obj(card).zone == Zone::Exile && self.obj(card).moved_to.is_none() && self.is_on_battlefield(creature)
    }

    fn haunt_trigger(&self, card: ObjectId) -> PendingTrigger {
        let owner = self.obj(card).owner;
        let slot = TargetSlot { valid: ValidExpr::parse("Creature").expect("固定写法"), zone: Zone::Battlefield, min: 1, max: 1, count: None };
        trig(card, owner, vec![slot], vec![kw_node(KwEffect::HauntExile(0))], false, TriggerCtx { card: Some(card), ..TriggerCtx::default() })
    }

    /// 这一族效果的结算。
    pub(crate) fn exec_misc_more(&mut self, k: &KwEffect, item: &StackItem, answer: Option<Action>) -> Result<Option<Decision>, EngineError> {
        let src = item.source;
        let you = item.controller;
        match k {
            KwEffect::CipherEncode => {
                // 复制品不是牌，不能编码（702.99c）
                if self.obj(src).token {
                    return Ok(None);
                }
                let options: Vec<ObjectId> = self.permanents_of(you).into_iter().filter(|&id| self.is_creature(id)).collect();
                if options.is_empty() {
                    return Ok(None);
                }
                let chosen = match answer {
                    None => return Ok(Some(Decision::PickCards { player: you, source: Some(src), purpose: Purpose::Cipher, options, min: 0, max: 1 })),
                    Some(Action::PickCards { cards }) if cards.len() <= 1 && cards.iter().all(|c| options.contains(c)) => cards,
                    Some(a) => return Err(EngineError::Illegal(format!("要选编码到哪个生物上，不能 {a:?}"))),
                };
                if let Some(&c) = chosen.first() {
                    self.kw.cipher_pending.push((src, c));
                }
            }
            KwEffect::CastCopyOf => {
                let Some(card) = item.ctx.card else { return Ok(None) };
                if self.obj(card).zone != Zone::Exile {
                    return Ok(None);
                }
                let def = self.obj(card).card.clone();
                self.cast_copy_of(you, def);
            }
            KwEffect::HauntExile(slot) => {
                let Some(&Target::Object(t)) = self.who(&crate::card::Who::Slot(*slot), item).first() else { return Ok(None) };
                if self.obj(src).zone != Zone::Graveyard {
                    return Ok(None);
                }
                if let Some(n) = self.move_object(src, Zone::Exile, MoveOpts::default()) {
                    if self.obj(n).zone == Zone::Exile {
                        self.kw.haunting.push((n, t));
                    }
                }
            }
            KwEffect::HauntMark => {
                self.obj_mut(src).ext.haunt_resolved = true;
            }
            KwEffect::EpicStart => {
                if self.obj(src).token {
                    return Ok(None);
                }
                let def = self.obj(src).def.clone();
                let mut ab = (**item.ability.as_ref().expect("咒语有异能")).clone();
                ab.nodes.retain(|n| !matches!(n.effect, Effect::Keyword(KwEffect::EpicStart)));
                self.kw.epic.push(EpicSpell { source: src, player: you, def, ability: Arc::new(ab), x: item.x });
            }
            KwEffect::EpicCopy(i) => return self.epic_copy(*i, item, answer),
            KwEffect::Ripple(n) => {
                let name = self.obj(src).def.name.clone();
                let top: Vec<ObjectId> = self.player(you).library.iter().rev().take(*n as usize).copied().collect();
                if !top.is_empty() {
                    self.emit(Event::Revealed { player: you, cards: top.clone() });
                }
                let hit = top.iter().copied().find(|&c| self.obj(c).def.name == name && !self.chars(c).is(CardType::Land));
                for &c in top.iter().filter(|&&c| Some(c) != hit) {
                    self.move_object(c, Zone::Library, MoveOpts { bottom: true, ..MoveOpts::default() });
                }
                if let Some(c) = hit {
                    // 同名的可以免费施放；不施放就去底（只给第一张，简化）
                    self.open_cast_window(CastWindow { player: you, card: c, alt: AltCast::Free, decline_to: Some(Zone::Library), face: None });
                }
            }
            other => return self.exec_cost_more(other, item, answer),
        }
        Ok(None)
    }

    /// 史诗：把记下的咒语复制一份放上堆叠（不是施放），可以选新目标；只有一个目标位的才选。
    fn epic_copy(&mut self, i: usize, item: &StackItem, answer: Option<Action>) -> Result<Option<Decision>, EngineError> {
        let Some(e) = self.kw.epic.get(i).cloned() else { return Ok(None) };
        let targets = match e.ability.slots.as_slice() {
            [] => vec![],
            [slot] => {
                let options = self.legal_targets(slot, item.source, e.player);
                let (min, max) = (slot.min as usize, (slot.max as usize).max(slot.min as usize).min(options.len()));
                match answer {
                    Some(Action::PickTargets { targets }) => vec![targets],
                    Some(a) => return Err(EngineError::Illegal(format!("要选目标，不能 {a:?}"))),
                    None if options.len() < min || (min > 0 && options.is_empty()) => return Ok(None),
                    None => return Ok(Some(Decision::PickTargets { player: e.player, source: None, purpose: Purpose::NewTargets, options, min, max })),
                }
            }
            _ => return Ok(None),
        };
        let id = self.create_card(e.player, e.def.clone(), Zone::Stack);
        {
            let o = self.obj_mut(id);
            o.token = true;
            o.controller = e.player;
            o.x = e.x;
        }
        let serial = self.next_timestamp();
        self.stack.push(StackItem {
            card: Some(id),
            source: id,
            controller: e.player,
            ability: Some(e.ability.clone()),
            targets: targets.clone(),
            x: e.x,
            kicked: false,
            ctx: TriggerCtx { serial, ..TriggerCtx::default() },
            optional: false,
        });
        self.note_targets(e.player, id, serial, true, &targets);
        Ok(None)
    }

    /// 史诗之后你不能再施放咒语（702.50a）。
    pub(crate) fn epic_forbids(&self, player: PlayerId) -> bool {
        self.kw.epic.iter().any(|e| e.player == player)
    }

    /// 瞬间／法术结算完离开堆叠：编码的放逐到生物上，范式的放逐待之后施放。处理了返回 true。
    pub(crate) fn misc_spell_resolved(&mut self, card: ObjectId) -> bool {
        if let Some(pos) = self.kw.cipher_pending.iter().position(|(c, _)| *c == card) {
            let (_, creature) = self.kw.cipher_pending.remove(pos);
            if self.is_on_battlefield(creature) {
                if let Some(n) = self.move_object(card, Zone::Exile, MoveOpts::default()) {
                    if self.obj(n).zone == Zone::Exile {
                        self.kw.encoded.push((n, creature));
                    }
                    return true;
                }
            }
        }
        let o = self.obj(card);
        if !o.token && o.flashback == false && self.chars(card).has(&Keyword::Paradigm) {
            let (owner, name) = (o.owner, o.def.name.clone());
            // 同名的范式只在第一次结算时放逐
            if !self.kw.paradigms.iter().any(|&(p, c)| p == owner && self.obj(c).def.name == name) {
                if let Some(n) = self.move_object(card, Zone::Exile, MoveOpts::default()) {
                    if self.obj(n).zone == Zone::Exile {
                        self.kw.paradigms.push((owner, n));
                    }
                    return true;
                }
            }
        }
        false
    }

    // ---------- 嗜血 X、践踏鹏洛客、强化 ----------

    /// 本回合对手受到的伤害（嗜血 X）。
    pub(crate) fn damage_to_opponents(&self, you: PlayerId) -> i32 {
        self.kw.damage_to.iter().filter(|(p, _)| **p != you).map(|(_, n)| *n).sum()
    }

    /// 对鹏洛客的战斗伤害：有「践踏鹏洛客」的，超出致命的部分打到它的操控者（702.19c）。
    pub(crate) fn split_pw_trample(&self, atk: ObjectId, def: Target, amount: i32) -> Vec<(Target, i32)> {
        let Target::Object(pw) = def else { return vec![(def, amount)] };
        if !self.has_keyword(atk, &Keyword::TramplePlaneswalker) || !self.chars(pw).is(CardType::Planeswalker) {
            return vec![(def, amount)];
        }
        let lethal = self.obj(pw).counters.get(&CounterKind::loyalty()).copied().unwrap_or(0).max(0);
        let first = amount.min(lethal);
        let mut out = vec![(def, first)];
        if amount > first {
            out.push((Target::Player(self.obj(pw).controller), amount - first));
        }
        out
    }

    /// 强化：结附在地上的防御工事（不是生物也不掉下来）。
    pub(crate) fn fortifies(&self, equipment: ObjectId, host: ObjectId) -> bool {
        self.chars(equipment).types.has_subtype("Fortification") && self.chars(host).is(CardType::Land)
    }
}
