//! 突变（702.140）、合铸（702.167）、起手牌里就能用的（「如果它在你的起手牌中……」）。
//!
//! 突变：施放时以一个你拥有的非人类生物为目标；结算时目标还合法，就由你选放在上面还是下面，
//! 两张牌合成一个永久物：特征取最上面那张，异能是所有牌的异能之和；它不算进场。
//! 合成的永久物离场时，里面每一张牌各自去同一个区（衍生物那张消失）。

use std::sync::Arc;

use crate::card::ability::{Effect, Node, TargetSlot};
use crate::card::keyword::additions::KwEffect;
use crate::card::{Ability, CardDef, ValidExpr};
use crate::decision::{Action, AltCast, Decision, EngineError, Opt, Purpose};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::pipeline::MoveOpts;
use crate::state::{Game, StackItem, Step, Target, TriggerCtx, Zone};

/// 合成永久物里的一张牌。
#[derive(Clone, Debug)]
pub struct MergedCard {
    pub def: Arc<CardDef>,
    pub owner: PlayerId,
    pub token: bool,
    /// 合进来之前这张牌是哪个对象（换区链靠它接上：合上去的指挥官仍是指挥官，离场后还能找回来）
    pub origin: Option<ObjectId>,
}

/// 几张牌合起来的样子：最上面那张的特征，加上下面各张的异能（702.140c）。
fn merged_def(parts: &[MergedCard]) -> Arc<CardDef> {
    let mut d = (*parts[0].def).clone();
    for p in &parts[1..] {
        d.keywords.extend(p.def.keywords.iter().cloned());
        d.activated.extend(p.def.activated.iter().cloned());
        d.mana_abilities.extend(p.def.mana_abilities.iter().cloned());
        d.triggers.extend(p.def.triggers.iter().cloned());
        d.statics.extend(p.def.statics.iter().cloned());
        d.replacements.extend(p.def.replacements.iter().cloned());
        for (k, v) in &p.def.tokens {
            d.tokens.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    Arc::new(d)
}

impl Game {
    /// 突变施放时咒语多一个目标位，结算时由 [`KwEffect::Mutate`] 合上去。
    pub(crate) fn mutate_compose(&self, ab: &mut Ability) {
        let slot = ab.slots.len();
        ab.slots.push(TargetSlot { valid: ValidExpr::parse("Creature.YouOwn+nonHuman").expect("固定写法"), zone: Zone::Battlefield, min: 1, max: 1, count: None });
        ab.nodes.push(Node { effect: Effect::Keyword(KwEffect::Mutate(slot)), condition: None, optional: false });
    }

    /// 突变的目标已经不合法：照一般的生物咒语结算（702.140b），不会因为目标不合法而失效。
    pub(crate) fn mutate_fallback(&mut self, item: &mut StackItem) {
        let Some(card) = item.card else { return };
        if self.obj(card).ext.alt != Some(AltCast::Mutate) {
            return;
        }
        let legal = item.ability.as_ref().is_some_and(|ab| {
            ab.slots.iter().enumerate().any(|(i, s)| item.targets.get(i).is_some_and(|ts| ts.iter().any(|t| self.target_still_legal(s, *t, item.source, item.controller))))
        });
        if !legal {
            item.ability = None;
            item.targets.clear();
        }
    }

    /// 结算：问放上面还是下面，然后合上去。咒语那张牌就此成为永久物的一部分（不进场）。
    pub(crate) fn exec_mutate(&mut self, slot: usize, item: &StackItem, answer: Option<Action>) -> Result<Option<Decision>, EngineError> {
        let Some(card) = item.card else { return Ok(None) };
        let Some(&Target::Object(t)) = self.who(&crate::card::Who::Slot(slot), item).first() else { return Ok(None) };
        let you = item.controller;
        let on_top = match answer {
            None => return Ok(Some(Decision::PickOptions { player: you, source: Some(card), purpose: Purpose::MutateOver, options: vec![Opt::Yes, Opt::No], min: 1, max: 1 })),
            Some(Action::PickOptions { picks }) => picks == [0],
            Some(a) => return Err(EngineError::Illegal(format!("要回答放在上面还是下面，不能 {a:?}"))),
        };
        let mine = MergedCard { def: self.obj(card).card.clone(), owner: self.obj(card).owner, token: self.obj(card).token, origin: Some(card) };
        let mut parts = self.kw.merged.remove(&t).unwrap_or_else(|| {
            let o = self.obj(t);
            vec![MergedCard { def: o.card.clone(), owner: o.owner, token: o.token, origin: Some(t) }]
        });
        if on_top {
            parts.insert(0, mine);
        } else {
            parts.push(mine);
        }
        let def = merged_def(&parts);
        self.set_face(t, def);
        self.kw.merged.insert(t, parts);
        // 咒语那张牌成为永久物的一部分，不再是单独的对象
        self.remove_from_zone_list(card);
        self.obj_mut(card).zone = Zone::Gone;
        // 换区链接到合成的永久物：合上去的是指挥官，整个永久物就是指挥官（903.3），指挥官伤害照算
        self.obj_mut(card).moved_to = Some(t);
        self.refresh();
        self.emit(Event::Mutated { card: t });
        Ok(None)
    }

    /// 合成的永久物换区之后：跟着对象走的是它原来那张牌，其余每张牌各自进同一个区（衍生物那张消失）。
    pub(crate) fn mutate_split(&mut self, old: ObjectId, to: Zone) {
        let Some(parts) = self.kw.merged.remove(&old) else { return };
        let own = self.obj(old).card.clone();
        let mut skipped = false;
        let mut siblings: Vec<ObjectId> = Vec::new();
        for p in parts {
            if !skipped && Arc::ptr_eq(&p.def, &own) {
                skipped = true;
                continue;
            }
            if p.token {
                continue;
            }
            // 合进来的指挥官：进牌库改进命令区（903.9b），换区链接到新对象，进坟场/放逐区照常能放回命令区
            let commander = p.origin.is_some_and(|o| self.commander_root(o).is_some());
            let z = if commander && to == Zone::Library { Zone::Command } else { to };
            let new_id = self.create_card(p.owner, p.def.clone(), z);
            if let (true, Some(o)) = (commander, p.origin) {
                self.obj_mut(o).moved_to = Some(new_id);
            }
            siblings.push(new_id);
        }
        // 「把那张牌移回」这类说的是换区后的它：合成永久物换区后指的是组成它的每一张（Ikoria 裁定，CR 730 合成永久物）。
        // 记下这一组；已经记住这个合成永久物的效果顺带记住其余各张
        let Some(main) = self.obj(old).moved_to else { return };
        if siblings.is_empty() {
            return;
        }
        self.kw.split_parts.insert(main, siblings.clone());
        for m in self.mem.objs.values_mut() {
            if m.remembered.iter().any(|t| *t == Target::Object(old) || *t == Target::Object(main)) {
                for &s in &siblings {
                    if !m.remembered.contains(&Target::Object(s)) {
                        m.remembered.push(Target::Object(s));
                    }
                }
            }
        }
    }

    /// 合成永久物换区后其余各张牌的新对象（不是合成永久物换区来的为空）。
    pub(crate) fn split_siblings(&self, id: ObjectId) -> &[ObjectId] {
        self.kw.split_parts.get(&id).map_or(&[], |v| v.as_slice())
    }

    /// 突变合成的永久物里的牌，最上面的在前；不是合成永久物为空。
    pub fn merged_cards(&self, id: ObjectId) -> &[MergedCard] {
        self.kw.merged.get(&id).map_or(&[], |p| p.as_slice())
    }

    pub(crate) fn times_mutated(&self, id: ObjectId) -> i32 {
        self.kw.merged.get(&id).map_or(0, |p| p.len() as i32 - 1)
    }

    // ---------- 融合 ----------

    /// 融合（701.42）：你拥有并操控名叫主牌、副牌的永久物各一个，就把它们放逐，
    /// 再把主牌以融合后的那一面放回战场；两张牌合成一个永久物，离场时各自进同一个区（712.4c）。
    pub(crate) fn exec_meld(&mut self, primary: &str, secondary: &str, secondary_type: Option<crate::card::CardType>, tapped: bool, attacking: bool, item: &StackItem) {
        let you = item.controller;
        let mine = |g: &Game, name: &str, ty: Option<crate::card::CardType>| {
            g.permanents_of(you).into_iter().find(|&id| {
                let o = g.obj(id);
                o.owner == you && o.card.name == name && !o.form.face_down && ty.is_none_or(|t| g.chars(id).is(t))
            })
        };
        let (Some(p), Some(s)) = (mine(self, primary, None), mine(self, secondary, secondary_type)) else { return };
        if self.obj(p).card.layout != crate::card::Layout::Meld || self.obj(p).card.faces.is_empty() {
            return;
        }
        let defender = self.defender_of(p).map(Target::Player).or_else(|| self.combat.as_ref().and_then(|c| c.attackers.iter().find(|(a, _)| *a == p || *a == s).map(|(_, d)| *d)));
        let (Some(pe), Some(se)) = (self.move_object(p, Zone::Exile, MoveOpts::default()), self.move_object(s, Zone::Exile, MoveOpts::default())) else { return };
        if self.obj(pe).zone != Zone::Exile || self.obj(se).zone != Zone::Exile {
            return;
        }
        let parts = vec![
            MergedCard { def: self.obj(pe).card.clone(), owner: you, token: false, origin: Some(pe) },
            MergedCard { def: self.obj(se).card.clone(), owner: you, token: false, origin: Some(se) },
        ];
        // 副牌那张从放逐区拿走，成为融合永久物的一部分
        self.remove_from_zone_list(se);
        self.obj_mut(se).zone = Zone::Gone;
        let Some(m) = self.move_object(pe, Zone::Battlefield, MoveOpts { controller: Some(you), tapped, face: crate::faces::EnterAs::Back, ..MoveOpts::default() }) else { return };
        if self.is_on_battlefield(m) {
            self.kw.merged.insert(m, parts);
            if let (true, Some(d), Some(c)) = (attacking, defender, self.combat.as_mut()) {
                c.attackers.push((m, d));
            }
        }
    }

    // ---------- 合铸 ----------

    /// 合铸结算：把（作为费用放逐的）这张牌以转化后的样子放回战场。
    pub(crate) fn exec_craft(&mut self, item: &StackItem) {
        let mut id = item.source;
        while let Some(n) = self.obj(id).moved_to {
            id = n;
        }
        if self.obj(id).zone != Zone::Exile || self.obj(id).card.layout != crate::card::Layout::Transform {
            return;
        }
        let owner = self.obj(id).owner;
        let Some(back) = self.move_object(id, Zone::Battlefield, MoveOpts { controller: Some(owner), face: crate::faces::EnterAs::Back, ..MoveOpts::default() }) else { return };
        // 作材料放逐的牌是「用来合铸它的」（Locus of Enlightenment 要认），记到回到战场的这个对象名下
        for mut c in self.cnt_paid_exiled(item.source) {
            if c == item.source {
                continue;
            }
            while let Some(n) = self.obj(c).moved_to {
                c = n;
            }
            if self.obj(c).zone == Zone::Exile {
                self.track.exiled_with.insert(c, back);
            }
        }
    }

    // ---------- 起手牌 ----------

    /// 开局洗牌之前：牌库里有「你可以从牌库里展示这张牌……」的牌，按座次把效果排上、照结算的办法逐个做
    /// （可选由效果自己问）。有要做的返回 true，做完由 [`Game::after_opening_resolution`] 洗牌抓起手。
    pub(crate) fn begin_opening_deck(&mut self, opening_hand: usize) -> bool {
        for p in self.apnap_from(self.first_player) {
            for c in self.player(p).library.clone() {
                for ab in self.obj(c).def.ext.opening_deck.clone() {
                    if ab.needs_decisions() {
                        self.kw.opening_pending.push((c, p, ab));
                    } else {
                        self.exec_sync(&ab, c, p, TriggerCtx::default());
                    }
                }
            }
        }
        self.kw.opening_deck = Some(opening_hand);
        if self.start_opening_resolution() {
            return true;
        }
        self.kw.opening_deck = None;
        false
    }

    /// 开局抓完起手牌后：按座次问每位牌手要不要用起手牌里的「如果它在你的起手牌中……」。
    /// 有要问的返回 true（第 1 回合等问完再开始）。
    pub(crate) fn begin_opening_hand_actions(&mut self) -> bool {
        let mut order = vec![self.first_player];
        let mut p = self.first_player;
        for _ in 1..self.players.len() {
            p = self.next_alive_after(p);
            if !order.contains(&p) {
                order.push(p);
            }
        }
        self.kw.opening_queue = order;
        self.ask_next_opening_hand()
    }

    fn opening_candidates(&self, p: PlayerId) -> Vec<ObjectId> {
        let first = self.same_team(p, self.first_player);
        self.player(p).hand.iter().copied().filter(|&c| self.obj(c).def.ext.opening_hand.iter().any(|(_, not_first)| !(first && *not_first))).collect()
    }

    fn ask_next_opening_hand(&mut self) -> bool {
        while !self.kw.opening_queue.is_empty() {
            let p = self.kw.opening_queue.remove(0);
            let options = self.opening_candidates(p);
            if !options.is_empty() {
                let max = options.len();
                self.awaiting = Some(Decision::PickCards { player: p, source: None, purpose: Purpose::OpeningHand, options, min: 0, max });
                return true;
            }
        }
        false
    }

    /// 回答了用哪些：依次执行（不上堆叠），问下一位；都问完了第 1 回合才开始。
    pub(crate) fn answer_opening_hand(&mut self, player: PlayerId, cards: Vec<ObjectId>) {
        let first = self.same_team(player, self.first_player);
        for c in cards {
            if self.obj(c).zone != Zone::Hand {
                continue;
            }
            let effects: Vec<Ability> = self.obj(c).def.ext.opening_hand.iter().filter(|(_, nf)| !(first && *nf)).map(|(a, _)| a.clone()).collect();
            for ab in effects {
                if ab.needs_decisions() {
                    self.kw.opening_pending.push((c, player, ab));
                } else {
                    self.exec_sync(&ab, c, player, TriggerCtx::default());
                }
            }
        }
        self.awaiting = None;
        if !self.start_opening_resolution() && !self.ask_next_opening_hand() {
            self.start_first_turn();
        }
    }

    /// 要问人的起手牌效果：照结算的办法做（不上堆叠），做完由 [`Game::after_opening_resolution`] 接着往下。
    fn start_opening_resolution(&mut self) -> bool {
        if self.kw.opening_pending.is_empty() {
            return false;
        }
        let (source, controller, ab) = self.kw.opening_pending.remove(0);
        let item = crate::state::StackItem { card: None, source, controller, ability: Some(std::sync::Arc::new(ab)), targets: vec![], x: 0, kicked: false, ctx: TriggerCtx::default(), optional: false };
        self.resolving = Some(crate::state::Resolving { item, next: 0, optional_answered: false, lki_targets: None, intervening: None, gate_held: None });
        self.progress = 0;
        self.node_confirmed = false;
        self.kw.opening_active = true;
        true
    }

    /// 一个起手牌效果结算完：还没开局，不给优先权；做下一个、问下一位，都完了开始第 1 回合。
    pub(crate) fn after_opening_resolution(&mut self) {
        if !self.kw.opening_active {
            return;
        }
        self.kw.opening_active = false;
        self.priority = None;
        if self.start_opening_resolution() {
            return;
        }
        // 洗牌前的都做完了：洗牌抓起手
        if let Some(n) = self.kw.opening_deck.take() {
            self.deal_opening_hands(n);
            return;
        }
        if !self.ask_next_opening_hand() {
            self.start_first_turn();
        }
    }

    /// 起手牌的事问完了，从第 1 回合的重置步骤开始。
    pub(crate) fn start_first_turn(&mut self) {
        // 「游戏开始时」的触发（先锋化身）：立即生效的当场做，其余在第一次有人拿优先权前放上堆叠
        self.emit(crate::events::Event::GameStarted);
        // 时空竞逐：先手翻开第一张时空（crate::seat::planechase，901.5）
        self.planar_start();
        // 起手牌（含调度重抓）是开局抓的，不在第 1 回合里（103.8）：清掉，「每回合抓第二张牌时」第 1 回合照常从 0 数
        self.kw.draws.clear();
        // 「每回合至多抓 N 张」（断粮、迷宫之灵）同理：起手抓的不算第 1 回合的
        self.track.drawn.clear();
        self.kw.dealing = false;
        self.enter_step(Step::Untap);
    }
}
