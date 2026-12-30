//! 记忆：结算中「记住」的东西、命令区的效果对象、延迟触发。
//!
//! 记忆都记在来源对象名下（按编号）。对象换区就是新编号（400.7），新对象从空白开始，不用专门清；
//! 旧编号的记录留着当最后已知信息（「离场时把放逐的牌还回来」读的就是它）。
//! 清掉记忆只有两条路：卡牌脚本里的 Cleanup，或效果对象结束。

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::card::effects::flow::{MemProp, MemRef};
use crate::card::trigger::TriggerDef;
use crate::card::filter::valid::ValidExpr;
use crate::card::{Ability, CardType, Who};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::statics::layers::Characteristics;
use crate::mana::Color;
use crate::state::{Game, PendingTrigger, StackItem, Step, Target, TriggerCtx, Zone};

/// 一个对象名下记着的东西。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    pub remembered: Vec<Target>,
    pub imprinted: Vec<ObjectId>,
    pub chosen_cards: Vec<ObjectId>,
    pub chosen_player: Option<PlayerId>,
    /// 选过的类别（生物类别、地类别，或牌类别名）
    pub chosen_types: Vec<String>,
    pub chosen_colors: Vec<Color>,
    pub named: Vec<String>,
    /// 每位牌手各说的牌名（「每位牌手各选一个牌名」）
    pub named_by: BTreeMap<PlayerId, String>,
    /// 每位牌手各自选定的牌（`ChooseCard | ChosenMap$ True`，Juggle the Performance）
    pub chosen_map: BTreeMap<PlayerId, Vec<ObjectId>>,
    pub chosen_number: Option<i32>,
    /// StoreSVar／掷骰结果存下的数
    pub stored: BTreeMap<String, i32>,
    /// 最近一次付费牺牲／弃掉的牌
    pub paid_sacrificed: Vec<ObjectId>,
    pub paid_discarded: Vec<ObjectId>,
    /// 最近一次作为费用注视（展示或指认）的牌（Territorial Strike「被注视的那条龙」）
    pub paid_beheld: Vec<ObjectId>,
    /// 记下的指示物种类与个数（Effect 的 NoteCounterDefined$，放回时 WithNotedCounters$ 照着放）
    pub noted_counters: Vec<(crate::card::CounterKind, i32)>,
}

/// 命令区里一个效果对象的附加信息。
#[derive(Clone, Debug)]
pub struct EffectObj {
    /// 造出它的那个来源
    pub host: ObjectId,
    /// 到期条件（crate::duration）；空＝一直在
    pub(crate) until: Vec<crate::duration::Until>,
    pub exile_on_moved: Option<Vec<Zone>>,
    pub forget_on_moved: Option<Vec<Zone>>,
    /// 记住／烙印的牌换区时跟着它走（记下指示物、放逐后再放回的 Tawnos's Coffin：前后指的是同一张实体牌）
    pub follow_moves: bool,
}

/// 登记着、等事件来触发一次的延迟触发（603.7）。
#[derive(Clone, Debug)]
pub struct Delayed {
    pub source: ObjectId,
    pub controller: PlayerId,
    pub trigger: Arc<TriggerDef>,
    pub remembered: Vec<Target>,
    pub turn: u32,
    pub this_turn: bool,
    pub next_turn: bool,
    /// 造出它的那一项的触发上下文（`Spawner>TriggeredCard` 之类回头看它，见 crate::filter::players_defined）
    pub spawn: TriggerCtx,
    /// 只管这些牌手（造它时定下；None＝不限）
    pub players: Option<Vec<PlayerId>>,
    /// 造它时记下的数（触发时放进上下文的数量）
    pub amount: Option<i32>,
    /// 造它那一刻的时间戳（701.28f）
    pub created: u64,
}

/// 本回合发生过的事（「本回合你得到的生命」「本回合施放的咒语」之类的计数）。
#[derive(Clone, Debug, Default)]
pub struct TurnLog {
    /// 各牌手操控的永久物本回合探索过几次（Herald's Reveille）
    pub explored: BTreeMap<PlayerId, i32>,
    pub life_gained: BTreeMap<PlayerId, i32>,
    pub life_lost: BTreeMap<PlayerId, i32>,
    /// 本回合有几个咒语或异能让牌手猜数或把牌分成两堆（Celestial Toymaker）
    pub piled_guessed: u32,
    pub drew: BTreeMap<PlayerId, i32>,
    /// 本回合下的地：(下地的人, 从哪个区, 牌的主人)
    pub lands_played_from: Vec<(PlayerId, Zone, PlayerId)>,
    /// 各牌手本回合面临过几次两难（为咒语或异能选模式一次算一次：Captain Benjamin Sisko、The Caretaker）
    pub dilemmas: BTreeMap<PlayerId, i32>,
    /// 施放的咒语（堆叠上那个对象，之后当最后已知信息看）
    pub cast: Vec<ObjectId>,
    /// 从战场进坟场的（离场前那个对象）
    pub to_graveyard: Vec<ObjectId>,
    /// 各牌手本回合做过哪几种「弯」（按位：水、土、火、气）
    pub bends: BTreeMap<PlayerId, u8>,
    /// 本回合每一批衍生物各归谁（一批一位牌手记一条）：「本回合第一次造衍生物」查它。
    /// 不能翻 `Game::events`，那份每个动作结束就被取走，隔一个动作就查不到「之前造过」，
    /// Akim 造的鸟又触发 Akim，没完没了（预组巡检：四人桌卡死在一个主阶段）
    pub token_batches: Vec<PlayerId>,
    /// 本回合做完的关键字动作（哪种、哪张牌），「本回合第一次」同样查它
    pub mechanics: Vec<(crate::card::trigger::modes::Mechanic, Option<ObjectId>)>,
}

#[derive(Clone, Debug, Default)]
pub struct MemState {
    pub objs: BTreeMap<ObjectId, Memory>,
    /// 命令区（按进入顺序）
    pub command: Vec<ObjectId>,
    pub effects: BTreeMap<ObjectId, EffectObj>,
    pub delayed: Vec<Delayed>,
    /// Mark 之后发生的事件，给紧跟着的 Remember 节点看
    pub(crate) capture: Option<Vec<Event>>,
    /// Mark 之后做了弃牌这一步的牌手：空手「弃掉手牌」没有弃牌事件，也算弃了（RememberDiscardingPlayers$）
    pub(crate) discarders: Vec<PlayerId>,
    /// 正在判断延迟触发时，它记着的对象（IsTriggerRemembered）
    pub(crate) matching_remembered: Vec<Target>,
    /// 重复每位牌手时暂时拿开的其他「记住的牌手」
    pub(crate) iter_stash: Vec<Vec<Target>>,
    /// 本回合的统计（回合开始清零）
    pub turn: TurnLog,
    /// 进场时要问人的附带效果（来源、操控者、异能、上下文），等手头的结算做完就问
    pub(crate) pending_etb: Vec<(ObjectId, PlayerId, Arc<Ability>, TriggerCtx)>,
    /// 最近被效果移出堆叠的咒语那一项（按它在堆叠上的牌），留给紧接着的「记住那个咒语」读（只留最近几项）
    pub(crate) spell_lki: Vec<(ObjectId, StackItem)>,
    /// 最近几个让人掷骰的咒语与异能（见 Game::note_dice_cause）：(咒语的牌或异能的替身, 那一项)
    pub(crate) dice_causes: Vec<(ObjectId, StackItem)>,
    /// 效果对象记住的咒语（RememberSpell$）：连同当时的目标、X、模式，之后能照原样放回堆叠
    pub(crate) remembered_spells: BTreeMap<ObjectId, StackItem>,
    /// 组牌／轮抓时记下的颜色与数（crate::deck_notes）
    pub deck_notes: crate::deck_notes::DeckNotes,
    /// 效果给这张牌记下的数（`NoteNumber$`，Lupine Harbingers 记预示时的回合数）；换区时跟着新对象走
    pub noted_numbers: BTreeMap<ObjectId, i32>,
    /// 强度（Arena 数字牌，`Intensify`）改过的牌的当前强度；没改过的是起始强度（crate::digital）。换区跟着新对象走
    pub intensity: BTreeMap<ObjectId, i32>,
    /// 面朝下、没翻回正面前遇到伤害／横置要先翻回正面的永久物（`ReplaceIlluMask$`）
    pub mask_flip: std::collections::BTreeSet<ObjectId>,
}

impl Game {
    pub fn memory(&self, id: ObjectId) -> Option<&Memory> {
        self.mem.objs.get(&id)
    }

    pub(crate) fn memory_mut(&mut self, id: ObjectId) -> &mut Memory {
        self.mem.objs.entry(id).or_default()
    }

    /// 静态能力、触发、替代效果的来源：战场上的永久物，加上命令区的效果对象。
    pub(crate) fn ability_sources(&self) -> Vec<ObjectId> {
        let mut out = self.battlefield.clone();
        out.extend(self.mem.command.iter().copied());
        // 先锋化身在命令区起作用
        out.extend(self.seat_sources());
        out
    }

    /// 效果对象的来源（不是效果对象就是它自己）。
    pub fn effect_host(&self, id: ObjectId) -> ObjectId {
        self.mem.effects.get(&id).map_or(id, |e| e.host)
    }

    pub(crate) fn remove_effect_object(&mut self, id: ObjectId) {
        self.mem.command.retain(|&x| x != id);
        self.mem.effects.remove(&id);
        self.mem.remembered_spells.remove(&id);
        if self.obj(id).zone == Zone::Command {
            self.obj_mut(id).zone = Zone::Gone;
        }
    }

    /// 付费时牺牲、弃掉的牌记到来源名下（`Sacrificed$CardPower` 之类要读；这些编号付完就是最后已知信息）。
    pub(crate) fn note_paid(&mut self, source: ObjectId, cost: &crate::card::Cost, choices: &crate::decision::Choices) {
        use crate::card::CostPart;
        let mut sac: Vec<ObjectId> = choices.sacrifice.clone();
        if cost.parts.iter().any(|p| matches!(p, CostPart::SacSelf)) {
            sac.push(source);
        }
        let mut discarded: Vec<ObjectId> = choices.discard.clone();
        if cost.parts.iter().any(|p| matches!(p, CostPart::DiscardSelf)) {
            discarded.push(source);
        }
        if sac.is_empty() && discarded.is_empty() {
            return;
        }
        let m = self.memory_mut(source);
        m.paid_sacrificed = sac;
        m.paid_discarded = discarded;
    }

    /// 结算中施放是先付费、后上堆叠（608.2g）：付费时记在牌上的「牺牲／弃掉／放逐了谁」跟到堆叠上的咒语。
    /// 普通施放先上堆叠再付，不走这里。
    pub(crate) fn carry_paid_to_stack(&mut self, card: ObjectId, on_stack: ObjectId) {
        if let Some(m) = self.mem.objs.get_mut(&card) {
            let (sac, dis) = (std::mem::take(&mut m.paid_sacrificed), std::mem::take(&mut m.paid_discarded));
            if !sac.is_empty() || !dis.is_empty() {
                let to = self.memory_mut(on_stack);
                to.paid_sacrificed = sac;
                to.paid_discarded = dis;
            }
        }
        self.cnt_carry_paid(card, on_stack);
        if let Some(p) = self.flt.paid.remove(&card) {
            self.flt.paid.insert(on_stack, p);
        }
    }

    /// 有排着的进场选择就开一次结算来问它（不上堆叠、不能被回应）。开了返回 true。
    pub(crate) fn start_pending_etb(&mut self) -> bool {
        if self.mem.pending_etb.is_empty() {
            return false;
        }
        let (source, controller, ability, ctx) = self.mem.pending_etb.remove(0);
        let item = StackItem { card: None, source, controller, ability: Some(ability), targets: vec![], x: self.obj(source).x, kicked: self.obj(source).kicked, ctx, optional: false };
        self.resolving = Some(crate::state::Resolving { item, next: 0, optional_answered: false, lki_targets: None, intervening: None, gate_held: None });
        self.progress = 0;
        self.node_confirmed = false;
        true
    }

    /// 发事件时顺带做的记忆维护：记事件、延迟触发、效果对象到期。
    pub(crate) fn memory_on_event(&mut self, ev: &Event) {
        if let Some(c) = self.mem.capture.as_mut() {
            c.push(ev.clone());
        }
        self.collect_delayed(ev);
        self.expire_effects(ev);
    }

    /// 本回合记录（crate::pipeline::emit 在收集触发之前调用）。
    pub(crate) fn log_turn(&mut self, ev: &Event) {
        // 额外的开始阶段里的重置步骤不是新回合
        let in_extra = self.fx_in_extra_phase();
        let t = &mut self.mem.turn;
        match ev {
            Event::StepBegan { step: Step::Untap, .. } if !in_extra => *t = TurnLog::default(),
            Event::LifeChanged { player, delta, .. } if *delta > 0 => *t.life_gained.entry(*player).or_insert(0) += delta,
            Event::LifeChanged { player, delta, .. } if *delta < 0 => *t.life_lost.entry(*player).or_insert(0) -= delta,
            Event::Drew { player, .. } => *t.drew.entry(*player).or_insert(0) += 1,
            Event::Explored { card, .. } => {
                let p = self.objects[card.index()].controller;
                *self.mem.turn.explored.entry(p).or_insert(0) += 1;
            }
            Event::SpellCast { card, .. } => t.cast.push(*card),
            Event::ZoneChanged { from, from_zone: Zone::Battlefield, to_zone: Zone::Graveyard, .. } => t.to_graveyard.push(*from),
            Event::TokenBatch { cards } => {
                let mut owners: Vec<PlayerId> = cards.iter().map(|&c| self.objects[c.index()].owner).collect();
                owners.sort();
                owners.dedup();
                self.mem.turn.token_batches.extend(owners);
            }
            Event::Mechanic { what, player, card, .. } => {
                if matches!(what, crate::card::trigger::modes::Mechanic::Dilemma) {
                    *t.dilemmas.entry(*player).or_insert(0) += 1;
                }
                t.mechanics.push((what.clone(), *card));
            }
            _ => {}
        }
    }

    fn collect_delayed(&mut self, ev: &Event) {
        if self.mem.delayed.is_empty() {
            return;
        }
        let mut fired = Vec::new();
        for (i, d) in self.mem.delayed.iter().enumerate() {
            if (d.this_turn && self.turn != d.turn) || (d.next_turn && self.turn <= d.turn) {
                continue;
            }
            self.mem.matching_remembered = d.remembered.clone();
            let ctxs = self.trigger_matches(&d.trigger.mode, ev, d.source, d.controller);
            self.mem.matching_remembered.clear();
            let ok_player = |c: &TriggerCtx| d.players.as_ref().map_or(true, |ps| c.player.is_some_and(|p| ps.contains(&p)));
            if let Some(ctx) = ctxs.into_iter().find(|c| ok_player(c)) {
                fired.push((i, ctx));
            }
        }
        // 延迟触发只触发一次（603.7c）
        for (i, ctx) in fired.into_iter().rev() {
            let d = self.mem.delayed.remove(i);
            let mut ctx = crate::filter::players_defined::with_spawner(TriggerCtx { remembered: d.remembered.clone(), ..ctx }, &d.spawn);
            if let Some(n) = d.amount {
                ctx.amount = n;
            }
            ctx.more_mut().delayed = true;
            ctx.more_mut().delayed_condition = d.trigger.ext.condition.clone();
            ctx.more_mut().delayed_since = Some(d.created);
            let ability = Arc::new(d.trigger.ability.clone());
            // `Static$ True`：不用堆叠、当场生效（伊莫库「那个回合之后再来一回合」在清除步骤里就要排上）
            if d.trigger.ext.immediate {
                if d.trigger.optional || ability.needs_decisions() {
                    self.trx.deferred.push(crate::replacement::ask::Deferred { source: d.source, index: None, optional: d.trigger.optional, controller: d.controller, ability, ctx });
                } else {
                    self.exec_sync(&ability, d.source, d.controller, ctx);
                }
                continue;
            }
            self.pending_triggers.push(PendingTrigger { source: d.source, controller: d.controller, ability, optional: d.trigger.optional, ctx });
        }
        // 只在本回合有效的，回合过了就作废
        let turn = self.turn;
        self.mem.delayed.retain(|d| !(d.this_turn && turn > d.turn));
    }

    fn expire_effects(&mut self, ev: &Event) {
        if self.mem.effects.is_empty() {
            return;
        }
        // 上堆叠的换区在 move_card_raw 里就做过了（施放不发 ZoneChanged，见 effects_on_move）
        if let Event::ZoneChanged { from, to, from_zone, to_zone, .. } = ev {
            if *to_zone != Zone::Stack {
                self.effects_on_move(*from, *to, *from_zone, *to_zone);
            }
        }
        // 效果对象被一般的换区移出命令区（Exhaustion「在那位牌手的重置步骤放逐本效果」走的是普通 ChangeZone，对象成了 Gone）：效果也结束
        let ended: Vec<ObjectId> = self.mem.effects.iter().filter(|(&id, e)| self.expired(&e.until) || self.obj(id).zone == Zone::Gone).map(|(&id, _)| id).collect();
        for id in ended {
            self.remove_effect_object(id);
        }
    }

    /// 效果对象跟着换区维护：跟随换区的改记新编号；记住的牌离开 ExileOnMoved／ForgetOnMoved 的区（或被施放）时忘掉它、忘光了效果结束。
    /// 每次换区都要走：包括施放上堆叠：施放不发 ZoneChanged，以前漏了这里，冲动抽牌（Reckless Impulse）的「可以使用」许可
    /// 在牌被施放后还认它（IsRemembered 按换区后的同一张牌认），返照放逐回来又能施放，Strike It Rich 一回合无限转。
    pub(crate) fn effects_on_move(&mut self, from: ObjectId, to: ObjectId, from_zone: Zone, to_zone: Zone) {
        if self.mem.effects.is_empty() {
            return;
        }
        let follow: Vec<ObjectId> = self.mem.effects.iter().filter(|(_, e)| e.follow_moves).map(|(&id, _)| id).collect();
        for id in follow {
            let m = self.memory_mut(id);
            for t in m.remembered.iter_mut() {
                if *t == Target::Object(from) {
                    *t = Target::Object(to);
                }
            }
            for o in m.imprinted.iter_mut() {
                if *o == from {
                    *o = to;
                }
            }
        }
        let mut ended = Vec::new();
        for (&id, e) in &self.mem.effects {
            let remembered = self.memory(id).is_some_and(|m| m.remembered.contains(&Target::Object(from)));
            let over = (remembered && e.exile_on_moved.as_ref().is_some_and(|z| z.contains(&from_zone)))
                || (remembered && e.forget_on_moved.as_ref().is_some_and(|z| z.contains(&from_zone) || to_zone == Zone::Stack) && self.forget_leaves_nothing(id, from));
            if over {
                ended.push(id);
            }
        }
        // ForgetOnMoved：离开的那张从记忆里去掉（效果还有别的要管就继续）
        let forget: Vec<ObjectId> = self
            .mem
            .effects
            .iter()
            .filter(|(_, e)| e.forget_on_moved.as_ref().is_some_and(|z| z.contains(&from_zone) || to_zone == Zone::Stack))
            .map(|(&id, _)| id)
            .collect();
        for id in forget {
            self.memory_mut(id).remembered.retain(|t| *t != Target::Object(from));
        }
        for id in ended {
            self.remove_effect_object(id);
        }
    }

    /// 结算中的异能自己把它记住的牌换了区：记忆改记换区后的那张（400.7 的新对象仍由移动它的效果找得到）。
    /// 灾祸征兆把记住的牌从牌库放逐，再「将其余所放逐的牌置于你手上」，原来点到的是牌库里的旧编号、一张也拿不回。
    /// 别的途径换区的（被施放、被别的效果移走）不跟，照旧算新对象。
    pub(crate) fn remembered_moved_by(&mut self, source: ObjectId, from: ObjectId, to: ObjectId) {
        if !self.memory(source).is_some_and(|m| m.remembered.contains(&Target::Object(from))) {
            return;
        }
        for t in self.memory_mut(source).remembered.iter_mut() {
            if *t == Target::Object(from) {
                *t = Target::Object(to);
            }
        }
    }

    /// 忘掉这一个之后，效果记住的对象就一个不剩了。
    fn forget_leaves_nothing(&self, effect: ObjectId, leaving: ObjectId) -> bool {
        self.memory(effect).map_or(true, |m| m.remembered.iter().all(|t| matches!(t, Target::Object(o) if *o == leaving)))
    }

    /// 结算时解析记忆引用。
    pub(crate) fn mem_defined(&self, m: &MemRef, item: &StackItem) -> Vec<Target> {
        let mem = self.memory(item.source);
        let objs = |v: &[ObjectId]| v.iter().copied().map(Target::Object).collect::<Vec<_>>();
        match m {
            MemRef::Remembered => mem.map(|m| m.remembered.clone()).unwrap_or_default(),
            MemRef::DirectRemembered => match mem.map(|m| m.remembered.clone()).filter(|v| !v.is_empty()) {
                Some(v) => v,
                None => item.ctx.remembered.clone(),
            },
            MemRef::Imprinted => mem.map(|m| objs(&m.imprinted)).unwrap_or_default(),
            MemRef::ChosenCard => mem.map(|m| objs(&m.chosen_cards)).unwrap_or_default(),
            MemRef::ChosenPlayer => mem.and_then(|m| m.chosen_player).map(Target::Player).into_iter().collect(),
            MemRef::TriggerRemembered => item.ctx.remembered.clone(),
            // 效果对象的来源；不是效果对象时就是它自己：Forge 把再生护盾做成效果牌，
            // 「它这样再生时」（RegenerationAbility）里的 EffectSource 指的是被再生的那张（骷髅拾荒者、马托皮魔像），
            // 我们的护盾直接挂在牌上、钩子以牌为来源
            MemRef::EffectSource => vec![Target::Object(self.effect_host(item.source))],
            MemRef::Targeted => item.targets.iter().flatten().copied().collect(),
            MemRef::AllSlots => (0..item.targets.len()).flat_map(|i| self.who(&crate::card::Who::Slot(i), item)).collect(),
            MemRef::Controller(inner) | MemRef::Owner(inner) => {
                let owner = matches!(m, MemRef::Owner(_));
                // 「目标的操控者／拥有者」只认被指定的牌，被指定的牌手不算（Forge 同）：
                // 和 resolve.rs 的 Defined::TargetedController 一致（脑电击指牌手时不能弃两遍）
                let targeted = matches!(**inner, MemRef::Targeted);
                let mut out: Vec<Target> = Vec::new();
                for t in self.mem_defined(inner, item) {
                    let p = match t {
                        Target::Object(o) if owner => self.obj(o).owner,
                        Target::Object(o) => self.obj(o).controller,
                        Target::Player(_) if targeted => continue,
                        Target::Player(p) => p,
                    };
                    if !out.contains(&Target::Player(p)) {
                        out.push(Target::Player(p));
                    }
                }
                out
            }
            MemRef::Sacrificed | MemRef::DiscardedCost | MemRef::BeheldCost => {
                let pick = |mm: &crate::memory::Memory| -> Vec<Target> {
                    match m {
                        MemRef::Sacrificed => objs(&mm.paid_sacrificed),
                        MemRef::DiscardedCost => objs(&mm.paid_discarded),
                        MemRef::BeheldCost => objs(&mm.paid_beheld),
                        _ => unreachable!(),
                    }
                };
                if let Some(v) = mem.map(pick).filter(|v| !v.is_empty()) {
                    v
                } else {
                    let mut cur = item.source;
                    let mut found = Vec::new();
                    for _ in 0..3 {
                        let Some(prev) = self.obj(cur).moved_from else { break };
                        if let Some(v) = self.memory(prev).map(pick).filter(|v| !v.is_empty()) {
                            found = v;
                            break;
                        }
                        cur = prev;
                    }
                    found
                }
            }
            MemRef::Slot(i) => self.who(&Who::Slot(*i), item),
            MemRef::TopOfLibrary => self.player(item.controller).library.last().copied().map(Target::Object).into_iter().collect(),
            MemRef::TopThirdOfLibrary(down) => {
                let lib = &self.player(item.controller).library;
                let n = if *down { lib.len() / 3 } else { lib.len().div_ceil(3) };
                lib.iter().rev().take(n).copied().map(Target::Object).collect()
            }
            MemRef::Players(v) => self.apnap().into_iter().filter(|&p| self.player_matches_from(v, p, item.controller, Some(item.source))).map(Target::Player).collect(),
        }
    }

    /// 在没有结算项的地方（条件、数值）解析点名：正在结算的就是这个来源的，就用那一项。
    pub(crate) fn who_at(&self, who: &Who, source: ObjectId, you: PlayerId, x: u32, ctx: &TriggerCtx) -> Vec<Target> {
        // 正在依次选目标的（601.2c、603.3d）：前面选好的看得到，哪怕这个来源正在结算（给自己的复制品选新目标）
        let choosing = crate::track::choosing_targets(source);
        let item = match self.resolving.as_ref() {
            Some(_) if choosing.is_some() => StackItem { card: None, source, controller: you, ability: None, targets: choosing.unwrap_or_default(), x, kicked: self.obj(source).kicked, ctx: ctx.clone(), optional: false },
            Some(r) if r.item.source == source => {
                // 读目标的数值按开始结算时的合法目标（最后已知信息，608.2h）：化剑为犁先放逐、再按「它的力量」回血
                if let (Who::Slot(i), Some(lki)) = (who, r.lki_targets.as_ref()) {
                    if self.overload_who(*i, &r.item).is_none() {
                        return lki.get(*i).cloned().unwrap_or_default();
                    }
                }
                r.item.clone()
            }
            _ => {
                let targets = match self.placing.as_ref().filter(|p| p.trigger.source == source) {
                    Some(p) => p.targets.clone(),
                    None => choosing.unwrap_or_default(),
                };
                // 算起动费用时选好的目标（龙火剑「按它指定为目标的生物每有一种颜色少付 {1}」）
                let targets = match ctx.casting_targets() {
                    Some(ts) if targets.is_empty() && !ts.is_empty() => vec![ts.to_vec()],
                    _ => targets,
                };
                StackItem { card: None, source, controller: you, ability: None, targets, x, kicked: self.obj(source).kicked, ctx: ctx.clone(), optional: false }
            }
        };
        self.who(who, &item)
    }

    /// ConditionDefined：点名的对象（或牌手）里符合条件的个数。
    pub(crate) fn defined_count(&self, who: &Who, valid: &ValidExpr, source: ObjectId, you: PlayerId, x: u32, ctx: &TriggerCtx) -> i32 {
        let hit: Vec<Target> = self
            .who_at(who, source, you, x, ctx)
            .into_iter()
            .filter(|t| match *t {
                // 刚离场的牌按离场前补看一眼；异能来源自己就是这个新对象（在放逐区起作用的异能问「它」）时只看现在，
                // 不拿好几回合前在战场上的样子顶替（复焚龙王达里迦：放逐区里还剩蛋，战场上那份是 0 个）
                Target::Object(o) => self.card_matches(valid, o, source, you) || (o != source && self.left_battlefield_as(o).is_some_and(|lki| self.card_matches(valid, lki, source, you))),
                Target::Player(p) => self.player_matches_from(valid, p, you, Some(source)),
            })
            .collect();
        let mut cards: Vec<ObjectId> = hit.iter().filter_map(|t| if let Target::Object(o) = t { Some(*o) } else { None }).collect();
        let all = cards.len();
        self.flt_same_name_only(valid, &mut cards);
        (hit.len() - (all - cards.len())) as i32
    }

    /// `old` 顺着换区链走能到 `now`（含自己）。
    fn same_card_after_moves(&self, old: ObjectId, now: ObjectId) -> bool {
        let mut cur = old;
        while cur != now {
            match self.obj(cur).moved_to {
                Some(n) => cur = n,
                None => return false,
            }
        }
        true
    }

    /// 牌的记忆属性。`source` 是看谁的记忆（异能来源；效果对象的静态能力就是效果对象）。
    pub(crate) fn mem_prop_card(&self, m: &MemProp, id: ObjectId, c: &Characteristics, source: ObjectId, _you: PlayerId) -> bool {
        let mem = self.memory(source);
        match m {
            MemProp::IsRemembered => mem.is_some_and(|m| m.remembered.iter().any(|t| matches!(t, Target::Object(x) if self.same_card_after_moves(*x, id)))),
            // 记住／印记的牌换了区（400.7 给了新对象）仍算同一张：Forge 脚本靠它数「手里有没有刚拿的那张」（Tainted Pact）
            MemProp::IsImprinted => mem.is_some_and(|m| m.imprinted.iter().any(|&x| self.same_card_after_moves(x, id))),
            MemProp::IsChosenCard => mem.is_some_and(|m| m.chosen_cards.contains(&id)),
            MemProp::IsTriggerRemembered => self.trigger_remembered_contains(Target::Object(id)),
            MemProp::ChosenType => mem.and_then(|m| m.chosen_types.first()).is_some_and(|t| crate::filter::valid::has_subtype(c, t) || type_named(t).is_some_and(|ct| c.is(ct))),
            MemProp::ChosenColor => mem.is_some_and(|m| m.chosen_colors.iter().any(|col| c.has_color(*col))),
            MemProp::NotedType => mem.is_some_and(|m| m.stored.keys().filter_map(|k| k.strip_prefix(crate::card::effects::flow::NOTED_TYPE)).any(|t| crate::filter::valid::has_subtype(c, t))),
            MemProp::NamedCard => mem.is_some_and(|m| m.named.iter().any(|n| self.has_name(c, n))),
            MemProp::NamedByRememberedPlayer => mem.is_some_and(|m| m.remembered.iter().any(|t| matches!(t, Target::Player(q) if m.named_by.get(q).is_some_and(|n| self.has_name(c, n))))),
            MemProp::EffectSource => self.effect_host(source) == id && self.mem.effects.contains_key(&source),
            MemProp::ChosenCtrl => mem.and_then(|m| m.chosen_player).is_some_and(|p| self.obj(id).controller == p),
            MemProp::RememberedPlayerCtrl => mem.is_some_and(|m| m.remembered.contains(&Target::Player(self.obj(id).controller))),
            MemProp::ChosenPlayer => false,
            MemProp::ChosenMode(name) => self.flow3.chosen_mode.get(&id) == Some(name),
            MemProp::ChosenParity(not) => self.flow3.even_odd.get(&source).is_some_and(|&odd| ((self.mana_value_of(id) % 2 == 1) == odd) != *not),
        }
    }

    pub(crate) fn mem_prop_player(&self, m: &MemProp, p: PlayerId, source: ObjectId) -> bool {
        let mem = self.memory(source);
        match m {
            MemProp::IsRemembered => mem.is_some_and(|m| m.remembered.contains(&Target::Player(p))),
            MemProp::ChosenPlayer => mem.and_then(|m| m.chosen_player) == Some(p),
            MemProp::IsTriggerRemembered => self.trigger_remembered_contains(Target::Player(p)),
            _ => false,
        }
    }

    fn trigger_remembered_contains(&self, t: Target) -> bool {
        self.mem.matching_remembered.contains(&t) || self.resolving.as_ref().is_some_and(|r| r.item.ctx.remembered.contains(&t))
    }
}

/// 牌类别名 → 类别（ChooseType Card 选的是这些名字）。
pub fn type_named(s: &str) -> Option<CardType> {
    Some(match s {
        "Artifact" => CardType::Artifact,
        "Battle" => CardType::Battle,
        "Creature" => CardType::Creature,
        "Enchantment" => CardType::Enchantment,
        "Instant" => CardType::Instant,
        "Kindred" | "Tribal" => CardType::Kindred,
        "Land" => CardType::Land,
        "Planeswalker" => CardType::Planeswalker,
        "Sorcery" => CardType::Sorcery,
        _ => return None,
    })
}
