//! 计数第三批长尾（card/count/history.rs）的取值，连同它要回头看的对局史：本回合放上／移去的指示物、占卜与掷骰、
//! 起动过的异能、付费时放逐／展示／横置的牌、施放时的战场快照……只从事件与付费处记，不参与别的规则。

use std::collections::BTreeMap;

use crate::card::count::history::{ActFilter, CFlag, ChromaOf, Cnt, CntQty, DmgAgg, PAgg, PFilter, PProp, PQty, PSet, PaidKind};
use crate::card::{CardType, CounterKind, Keyword};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, Step, Target, TriggerCtx, Zone};

/// 一次起动（本回合）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ActLog {
    player: PlayerId,
    source: ObjectId,
    zone: Zone,
    loyalty: bool,
    cycling: bool,
    exhaust: bool,
    equip: bool,
    power_up: bool,
    /// 发掘异能（Highway Reaver「每回合第一个发掘」）
    unearth: bool,
    targets: Vec<Target>,
}

#[derive(Clone, Debug, Default)]
pub struct CntState {
    /// 本回合的占卜（false）／刺探（true）
    scry: Vec<(PlayerId, bool)>,
    rolls: Vec<(PlayerId, i32)>,
    flips: Vec<PlayerId>,
    /// 本回合永久物牌进了谁的坟场
    descended: Vec<PlayerId>,
    /// 本回合生物咒语被反击的施放者
    countered_creature: Vec<PlayerId>,
    cast_game: BTreeMap<PlayerId, u32>,
    /// 本局某牌手施放过的同名咒语次数
    cast_named_game: BTreeMap<(PlayerId, String), u32>,
    /// 本局施放的、不是起始套牌里的咒语数
    cast_outside: BTreeMap<PlayerId, u32>,
    /// 本局获得过的生命
    life_game: BTreeMap<PlayerId, i32>,
    /// 施放记录：(回合, 施放者, 堆叠上的对象)
    cast_log: Vec<(u32, PlayerId, ObjectId)>,
    /// 各牌手最近两个自己回合的回合数
    turn_starts: BTreeMap<PlayerId, Vec<u32>>,
    drew_last: BTreeMap<PlayerId, i32>,
    lost_last: BTreeMap<PlayerId, i32>,
    /// 上一回合受过非战斗伤害的牌手
    noncombat_last: Vec<PlayerId>,
    /// 上一回合的对象编号区间
    prev_first: u32,
    prev_end: u32,
    /// 本回合放上的指示物：(种类, 放的人, 永久物, 数量)
    added: Vec<(CounterKind, PlayerId, ObjectId, i32)>,
    /// 本回合移去的指示物：(种类, 从谁身上, 数量)
    removed: Vec<(CounterKind, Target, i32)>,
    /// 各生物本局进攻过几次（换区是新对象，从头算）
    attacks_game: BTreeMap<ObjectId, u32>,
    end_steps: u32,
    activated: Vec<ActLog>,
    /// 起动异能付的法术力（按堆叠编号）
    ability_spent: BTreeMap<u64, crate::track::Spent>,
    /// 付费时放逐、展示、横置的牌（按来源；进场后抄给新对象）
    paid: BTreeMap<ObjectId, [Vec<ObjectId>; 3]>,
    /// 施放时的战场（按堆叠上的对象；进场后抄给新对象）
    cast_board: BTreeMap<ObjectId, Vec<ObjectId>>,
    /// 施放时各坟场里的牌（同上）
    cast_grave: BTreeMap<ObjectId, Vec<ObjectId>>,
    life_start: BTreeMap<PlayerId, i32>,
    /// 从自己上一回合开始起受过战斗伤害
    combat_hit: BTreeMap<PlayerId, bool>,
    ring_tempted: BTreeMap<PlayerId, u32>,
    /// 本回合开始（重置之前）主动牌手未横置的地数
    untapped_lands_at_start: i32,
    /// 本回合各永久物重生的次数
    regenerated: BTreeMap<ObjectId, u32>,
    /// 本回合堆叠上同时有过的不同来源数的最大值
    max_distinct: i32,
    /// 吞噬掉的生物（按吞噬者）
    devoured: BTreeMap<ObjectId, Vec<ObjectId>>,
    /// 最近一次占卜／刺探：(看了几张, 放到底／坟场几张)
    last_scry: (usize, usize),
    /// 堆叠上的异能 → 它的替身对象（crate::filter::stack）
    pub(crate) stack_objs: Vec<(u64, ObjectId)>,
    /// 堆叠上哪些是起动式异能（其余没有牌的是触发式）
    pub(crate) activated_serials: Vec<u64>,
    /// 本回合起动过的异能本身（按堆叠编号）：「每当你起动竭力异能」要按起动时的样子认
    pub(crate) act_defs: BTreeMap<u64, crate::card::Activated>,
    /// 起动异能付的费用里要回头看的量：(堆叠编号, 来源, [移去的指示物, 付的生命, 牺牲的永久物])
    cost_paid: Vec<(u64, ObjectId, [i32; 3])>,
    /// 本回合开始过的维持步骤数（含这一个；触发判断之前就记上）
    pub(crate) upkeeps: u32,
    /// 本回合搜过牌库：(搜的人, 牌库的主人)
    searched: Vec<(PlayerId, PlayerId)>,
    /// 本回合各生物受到的超出致命的伤害
    excess: BTreeMap<ObjectId, i32>,
    /// 最近一次结算中途付费付的各色法术力（W U B R G 无色）
    gate_mana: [u32; 6],
    /// 预示的牌：预示那一刻牌主进行过的回合数
    foretold_at: BTreeMap<ObjectId, u32>,
    /// 各牌手开局时的牌库张数（第一次重置步骤时的牌库加手牌）
    starting_library: BTreeMap<PlayerId, i32>,
    /// 各牌手开局时的备牌张数
    starting_side: BTreeMap<PlayerId, i32>,
    /// 这位牌手自己的上一个回合里施放过咒语、或有非衍生永久物在他操控下进过战场
    busy_last: BTreeMap<PlayerId, bool>,
    /// 当前这个回合是谁的（回合切换时用来结上一回合的账）
    turn_of: Option<PlayerId>,
}

impl Game {
    /// 发事件时最先调用（在对局史 crate::track 之前，上一回合的统计还没清）。
    pub(crate) fn cnt_observe(&mut self, ev: &Event) {
        match ev {
            Event::StepBegan { step: Step::Untap, active, turn } if !self.fx_in_extra_phase() => {
                let drew = self.mem.turn.drew.clone();
                let lost = self.mem.turn.life_lost.clone();
                let burned: Vec<PlayerId> = self.players.iter().map(|p| p.id).filter(|&p| self.track.damage.iter().any(|(_, t, n, combat)| *t == Target::Player(p) && *n > 0 && !*combat)).collect();
                let (first, end) = (self.track.turn_first, self.objects.len() as u32);
                let life: BTreeMap<PlayerId, i32> = self.players.iter().map(|p| (p.id, p.life)).collect();
                let decks: Vec<(PlayerId, i32)> = self.players.iter().map(|p| (p.id, (p.library.len() + p.hand.len()) as i32)).collect();
                // 结上一回合的账：回合属于谁，他忙没忙
                let last = self.cnt.turn_of.map(|p| {
                    let cast = self.cnt.cast_log.iter().any(|(t, q, _)| *q == p && *t + 1 == *turn);
                    let put = (first..end).map(ObjectId).any(|id| self.last_zone(id) == Zone::Battlefield && !self.obj(id).token && self.obj(id).controller == p);
                    (p, cast || put)
                });
                let c = &mut self.cnt;
                c.busy_last.extend(last);
                c.turn_of = Some(*active);
                for (p, n) in decks {
                    c.starting_library.entry(p).or_insert(n);
                }
                c.upkeeps = 0;
                c.searched.clear();
                c.excess.clear();
                c.drew_last = drew;
                c.lost_last = lost;
                c.noncombat_last = burned;
                c.prev_first = first;
                c.prev_end = end;
                c.life_start = life;
                c.scry.clear();
                c.rolls.clear();
                c.flips.clear();
                c.descended.clear();
                c.countered_creature.clear();
                c.added.clear();
                c.removed.clear();
                c.end_steps = 0;
                c.activated.clear();
                c.ability_spent.clear();
                c.act_defs.clear();
                c.regenerated.clear();
                c.max_distinct = 0;
                c.combat_hit.insert(*active, false);
                let starts = c.turn_starts.entry(*active).or_default();
                starts.push(*turn);
                if starts.len() > 2 {
                    starts.remove(0);
                }
                // 施放记录只留最近几个回合（「从你上一回合开始」最多回看一轮）
                let keep = turn.saturating_sub(self.players.len() as u32 * 2);
                c.cast_log.retain(|(t, ..)| *t >= keep);
            }
            Event::StepBegan { step: Step::End, .. } => self.cnt.end_steps += 1,
            Event::StepBegan { step: Step::Upkeep, .. } => self.cnt.upkeeps += 1,
            // 回合开始（重置之前）的未横置地数：取上一回合结束时的
            Event::StepBegan { step: Step::Cleanup, .. } => {
                let next = self.next_alive_after(self.active);
                self.cnt.untapped_lands_at_start = self.permanents_of(next).into_iter().filter(|&l| !self.obj(l).tapped && self.chars(l).is(CardType::Land)).count() as i32;
            }
            Event::SpellCast { .. } | Event::AbilityActivated { .. } | Event::TriggerPut { .. } => {
                let mut srcs: Vec<ObjectId> = self.stack.iter().map(|s| s.source).collect();
                srcs.sort();
                srcs.dedup();
                self.cnt.max_distinct = self.cnt.max_distinct.max(srcs.len() as i32);
                if let Event::SpellCast { .. } = ev {
                    self.cnt_observe_more(ev);
                }
            }
            Event::Scried { player, surveil, .. } => self.cnt.scry.push((*player, *surveil)),
            Event::DiceRolled { player, result, .. } => self.cnt.rolls.push((*player, *result)),
            Event::CoinFlipped { player, .. } => self.cnt.flips.push(*player),
            Event::Countered { card } => {
                let obj = self.obj(*card);
                if obj.def.types.types.contains(&CardType::Creature) {
                    let ctrl = obj.controller;
                    self.cnt.countered_creature.push(ctrl);
                }
            }
            _ => self.cnt_observe_more(ev),
        }
    }

    fn cnt_observe_more(&mut self, ev: &Event) {
        match ev {
            Event::LifeChanged { player, delta, .. } if *delta > 0 => *self.cnt.life_game.entry(*player).or_insert(0) += delta,
            Event::SpellCast { player, card, .. } => {
                *self.cnt.cast_game.entry(*player).or_insert(0) += 1;
                let name = self.obj(*card).def.name.clone();
                *self.cnt.cast_named_game.entry((*player, name)).or_insert(0) += 1;
                if self.outside_starting_deck(*card, *player) {
                    *self.cnt.cast_outside.entry(*player).or_insert(0) += 1;
                }
                self.cnt.cast_log.push((self.turn, *player, *card));
                // 只留还在堆叠或战场上的快照
                let live: Vec<ObjectId> = self.cnt.cast_board.keys().copied().filter(|&k| matches!(self.obj(k).zone, Zone::Stack | Zone::Battlefield)).collect();
                self.cnt.cast_board.retain(|k, _| live.contains(k));
                self.cnt.cast_grave.retain(|k, _| live.contains(k));
                let board = self.battlefield.clone();
                self.cnt.cast_board.insert(*card, board);
                let grave: Vec<ObjectId> = self.players.iter().flat_map(|p| p.graveyard.iter().copied()).collect();
                self.cnt.cast_grave.insert(*card, grave);
            }
            Event::ZoneChanged { from, to, from_zone, to_zone, .. } => {
                if *to_zone == Zone::Graveyard && self.obj(*to).def.types.is_permanent() && !self.obj(*to).token {
                    let owner = self.obj(*to).owner;
                    self.cnt.descended.push(owner);
                }
                if *from_zone == Zone::Stack && *to_zone == Zone::Battlefield {
                    if let Some(b) = self.cnt.cast_board.remove(from) {
                        self.cnt.cast_board.insert(*to, b);
                    }
                    if let Some(b) = self.cnt.cast_grave.remove(from) {
                        self.cnt.cast_grave.insert(*to, b);
                    }
                    if let Some(p) = self.cnt.paid.get(from).cloned() {
                        self.cnt.paid.insert(*to, p);
                    }
                    // 施放时作费用牺牲的（涌现）跟到永久物上：进场触发要读「牺牲的那个生物」
                    let sac = self.memory(*from).map(|m| m.paid_sacrificed.clone()).unwrap_or_default();
                    if !sac.is_empty() {
                        self.memory_mut(*to).paid_sacrificed = sac;
                    }
                }
            }
            Event::CountersAdded { card, kind, amount } => {
                let by = self.counter_placer(self.obj(*card).controller);
                self.cnt.added.push((kind.clone(), by, *card, *amount));
            }
            Event::CountersRemoved { card, kind, amount } => self.cnt.removed.push((kind.clone(), Target::Object(*card), *amount)),
            Event::AttackersDeclared { attackers } => {
                for (a, _) in attackers {
                    *self.cnt.attacks_game.entry(*a).or_insert(0) += 1;
                }
            }
            Event::Damage { target: Target::Player(p), combat: true, amount, .. } if *amount > 0 => {
                self.cnt.combat_hit.insert(*p, true);
            }
            Event::RingTempted { player, .. } => *self.cnt.ring_tempted.entry(*player).or_insert(0) += 1,
            Event::LibrarySearched { player, owner } => self.cnt.searched.push((*player, *owner)),
            // 超出致命伤害的部分（伤害已经记上）
            Event::Damage { source, target: Target::Object(o), amount, .. } => {
                let e = self.trx_excess(*source, *o, *amount);
                if e > 0 {
                    *self.cnt.excess.entry(*o).or_insert(0) += e;
                }
            }
            _ => {}
        }
    }

    pub(crate) fn cnt_note_regenerated(&mut self, id: ObjectId) {
        *self.cnt.regenerated.entry(id).or_insert(0) += 1;
    }

    pub(crate) fn cnt_note_devoured(&mut self, src: ObjectId, eaten: &[ObjectId]) {
        self.cnt.devoured.insert(src, eaten.to_vec());
    }

    pub(crate) fn cnt_note_scry(&mut self, looked: usize, bottom: usize) {
        self.cnt.last_scry = (looked, bottom);
    }

    /// 最近一次占卜看了几张、放到底几张（占卜触发取「这样看的张数」）。
    pub(crate) fn cnt_last_scry(&self) -> (i32, i32) {
        (self.cnt.last_scry.0 as i32, self.cnt.last_scry.1 as i32)
    }

    /// 这个来源最近一次付费放逐的牌（付之前的那些对象）。
    pub(crate) fn cnt_paid_exiled(&self, source: ObjectId) -> Vec<ObjectId> {
        self.cnt.paid.get(&source).map(|p| p[0].clone()).unwrap_or_default()
    }

    /// 付费时记下放逐、展示、横置的牌与付掉的能量（付之前调用，牌库顶的牌还在）。
    /// 付费记录跟到新编号（结算中施放先付费后上堆叠，见 Game::carry_paid_to_stack）。
    pub(crate) fn cnt_carry_paid(&mut self, from: ObjectId, to: ObjectId) {
        if let Some(p) = self.cnt.paid.remove(&from) {
            self.cnt.paid.insert(to, p);
        }
    }

    pub(crate) fn cnt_note_paid(&mut self, player: PlayerId, source: ObjectId, parts: &[crate::card::CostPart], picks_all: &[Vec<ObjectId>], x: u32) {
        use crate::card::CostPart;
        let mut got: [Vec<ObjectId>; 3] = Default::default();
        let mut picks = picks_all.iter();
        for part in parts {
            let pick: Vec<ObjectId> = if crate::casting::costs::pick_spec(part).is_some() { picks.next().cloned().unwrap_or_default() } else { vec![] };
            match part {
                CostPart::ExileFromGrave { .. } | CostPart::Exile { .. } | CostPart::ExileFromHand { .. } | CostPart::CollectEvidence(_) | CostPart::ExileCtrlOrGrave { .. } | CostPart::More(crate::card::cost::parts::MorePart::ExileAnyGrave { .. }) => got[0].extend(pick),
                CostPart::ExileSelf => got[0].push(source),
                CostPart::ExileFromTop(n) => got[0].extend(self.player(player).library.iter().rev().take(*n as usize).copied()),
                CostPart::Reveal { .. } => got[1].extend(pick),
                // 注视（展示或指认）的那张也算「展示的」（`Revealed$CardPower`）
                CostPart::More(crate::card::cost::parts::MorePart::Behold { exile: false, .. }) => got[1].extend(pick),
                CostPart::RevealSelf => got[1].push(source),
                CostPart::TapType { .. } => got[2].extend(pick),
                CostPart::PayEnergy(n) => self.cnt.removed.push((CounterKind::Named("ENERGY".into()), Target::Player(player), *n as i32)),
                _ => {}
            }
        }
        if got.iter().any(|g| !g.is_empty()) {
            self.cnt.paid.insert(source, got);
        }
        self.cnt_note_cost_paid(source, parts, picks_all, x);
    }

    /// 起动异能（刚放上堆叠的那一项）付的指示物、生命、牺牲：按那次起动的堆叠编号记。
    fn cnt_note_cost_paid(&mut self, source: ObjectId, parts: &[crate::card::CostPart], picks: &[Vec<ObjectId>], x: u32) {
        use crate::card::CostPart;
        if self.resolving.is_some() {
            return;
        }
        let Some(serial) = self.stack.last().filter(|s| s.card.is_none() && s.source == source).map(|s| s.ctx.serial) else { return };
        let mut tally = [0i32; 3];
        let mut picks = picks.iter();
        for part in parts {
            let pick = if crate::casting::costs::pick_spec(part).is_some() { picks.next().map_or(0, |p| p.len() as i32) } else { 0 };
            match part {
                CostPart::SubCounter { n, .. } => tally[0] += *n as i32,
                CostPart::SubCounterX { .. } => tally[0] += x as i32,
                // 从宿主装备上移去的（付费前已落成具体数，crate::casting::variable_costs）
                CostPart::More(crate::card::cost::parts::MorePart::SubCounterHost { n: Some(n), .. }) => tally[0] += *n as i32,
                CostPart::PayLife(n) => tally[1] += *n as i32,
                CostPart::SacSelf => tally[2] += 1,
                CostPart::Sacrifice { .. } => tally[2] += pick,
                _ => {}
            }
        }
        // 只留还在堆叠上的（结算中的那一项结算完之前不会再有新的起动）
        let live: Vec<u64> = self.stack.iter().map(|s| s.ctx.serial).collect();
        self.cnt.cost_paid.retain(|e| live.contains(&e.0));
        self.cnt.cost_paid.push((serial, source, tally));
    }

    /// 正在结算的起动异能付的量；`by_source`：改看这个来源最近一次起动付的（「起动它时付了生命」这类触发条件）。
    pub(crate) fn cost_paid_of(&self, what: crate::card::count::history::PaidWhat, ctx: &TriggerCtx, by_source: Option<ObjectId>) -> i32 {
        use crate::card::count::history::PaidWhat;
        let i = match what {
            PaidWhat::CountersRemoved => 0,
            PaidWhat::Life => 1,
            PaidWhat::Sacrificed => 2,
        };
        let hit = match by_source {
            Some(src) => self.cnt.cost_paid.iter().rev().find(|e| e.1 == src),
            None => {
                let serial = self.resolving.as_ref().map_or(ctx.serial, |r| r.item.ctx.serial);
                self.cnt.cost_paid.iter().find(|e| e.0 == serial)
            }
        };
        hit.map_or(0, |e| e.2[i])
    }

    /// 结算中途付费（累积维持等）付的各色法术力点数：给「这样付的 {B}、{R}」取。
    /// 开局时的套牌张数（牌库加手牌），起手发牌之前记。
    pub(crate) fn cnt_note_starting_library(&mut self) {
        let decks: Vec<(PlayerId, i32)> = self.players.iter().map(|p| (p.id, (p.library.len() + p.hand.len()) as i32)).collect();
        for (p, n) in decks {
            self.cnt.starting_library.insert(p, n);
        }
        self.cnt.starting_side = self.players.iter().map(|p| (p.id, p.sideboard.len() as i32)).collect();
    }

    pub(crate) fn cnt_starting_side(&self, p: PlayerId) -> i32 {
        self.cnt.starting_side.get(&p).copied().unwrap_or(0)
    }

    pub(crate) fn cnt_busy_last_turn(&self, p: PlayerId) -> bool {
        self.cnt.busy_last.get(&p).copied().unwrap_or(false)
    }

    /// 这位牌手本回合施放过符合条件的咒语。
    pub(crate) fn cnt_cast_this_turn(&self, p: PlayerId, v: &crate::card::ValidExpr, source: ObjectId, you: PlayerId) -> bool {
        self.cnt.cast_log.iter().any(|(t, q, c)| *t == self.turn && *q == p && self.card_matches(v, *c, source, you))
    }

    /// 预示时他已经进行过几个回合：记在预示的那张牌上。
    pub(crate) fn cnt_note_foretold(&mut self, card: ObjectId, p: PlayerId) {
        let n = self.track.turns_taken.get(&p).copied().unwrap_or(0);
        self.cnt.foretold_at.insert(card, n);
    }

    /// 来源被预示之后你又开始过几个回合（不是从预示那张放逐牌来的为 0）。
    pub(crate) fn cnt_turns_since_foretold(&self, source: ObjectId, you: PlayerId) -> i32 {
        let next = |c: ObjectId| self.obj(c).moved_to;
        let from = |c: ObjectId| c == source || next(c) == Some(source) || next(c).and_then(next) == Some(source);
        let Some((_, &then)) = self.cnt.foretold_at.iter().rev().find(|(&c, _)| from(c)) else { return 0 };
        self.track.turns_taken.get(&you).copied().unwrap_or(0).saturating_sub(then) as i32
    }

    /// 最近一次结算中途付费付的各色法术力点数。
    pub(crate) fn cnt_gate_mana(&self) -> [u32; 6] {
        self.cnt.gate_mana
    }

    pub(crate) fn cnt_note_gate_mana(&mut self, payment: &crate::casting::costs::Payment) {
        let mut colors = payment.from_pool;
        for &(_, _, c) in &payment.tap {
            colors[c.map_or(crate::mana::ManaPool::COLORLESS, |c| c.index())] += 1;
        }
        self.cnt.gate_mana = colors;
    }

    /// 这条异能起动时付的法术力够不够付这笔费用（有色、无色按色付，混血按能付的一边付，剩下的付通用）。
    pub(crate) fn ability_mana_can_pay(&self, serial: u64, cost: &crate::mana::ManaCost) -> bool {
        use crate::mana::{ManaPool, Shard};
        fn take(have: &mut [u32; 6], i: usize, n: u32) -> bool {
            if have[i] >= n {
                have[i] -= n;
                true
            } else {
                false
            }
        }
        let Some(s) = self.cnt.ability_spent.get(&serial) else { return false };
        let mut have = s.colors;
        for i in 0..5 {
            if !take(&mut have, i, cost.colored[i]) {
                return false;
            }
        }
        if !take(&mut have, ManaPool::COLORLESS, cost.colorless) {
            return false;
        }
        for sh in &cost.shards {
            let ok = match sh {
                Shard::Hybrid(a, b) | Shard::PhyrexianHybrid(a, b) => take(&mut have, a.index(), 1) || take(&mut have, b.index(), 1),
                Shard::Phyrexian(c) => take(&mut have, c.index(), 1),
                Shard::ColorlessOr(c) => take(&mut have, ManaPool::COLORLESS, 1) || take(&mut have, c.index(), 1),
                Shard::TwoOr(c) => {
                    if take(&mut have, c.index(), 1) {
                        true
                    } else {
                        // 两点通用：从还有的里随便拿两点
                        let mut left = 2;
                        for h in have.iter_mut() {
                            let d = (*h).min(left);
                            *h -= d;
                            left -= d;
                        }
                        left == 0
                    }
                }
            };
            if !ok {
                return false;
            }
        }
        have.iter().sum::<u32>() >= cost.generic
    }

    /// 起动了一条（用堆叠的）异能：记下来源、种类与付的法术力。
    pub(crate) fn cnt_note_activated(&mut self, player: PlayerId, source: ObjectId, serial: u64, act: &crate::card::Activated, payment: &crate::casting::costs::Payment) {
        let _ = (player, payment);
        let s = crate::track::Spent::of(&std::mem::take(&mut self.track.last_paid));
        self.cnt.ability_spent.insert(serial, s);
        self.cnt.act_defs.insert(serial, act.clone());
        let live: Vec<u64> = self.stack.iter().map(|s| s.ctx.serial).collect();
        self.cnt.activated_serials.retain(|x| live.contains(x));
        self.cnt.activated_serials.push(serial);
        let targets: Vec<Target> = self.stack.iter().find(|s| s.ctx.serial == serial).map(|s| s.targets.iter().flatten().copied().collect()).unwrap_or_default();
        let log = self.act_log(player, source, act, targets);
        self.cnt.activated.push(log);
    }

    /// 一次起动记成什么样（「本回合起动过的……」按它数）。
    pub(crate) fn act_log(&self, player: PlayerId, source: ObjectId, act: &crate::card::Activated, targets: Vec<Target>) -> ActLog {
        let restrict = crate::card::activated::limits::restriction_of(&act.ability);
        ActLog {
            player,
            source,
            zone: self.obj(source).zone,
            loyalty: act.is_loyalty(),
            cycling: crate::keywords::is_cycling(&act.ability),
            exhaust: restrict.is_some_and(|r| r.exhaust),
            equip: self.chars(source).types.has_subtype("Equipment") && matches!(act.ability.nodes.first().map(|n| &n.effect), Some(crate::card::Effect::Attach { .. })),
            power_up: restrict.is_some_and(|r| r.power_up),
            unearth: act.ability.nodes.iter().any(|n| matches!(n.effect, crate::card::Effect::Keyword(crate::card::keyword::additions::KwEffect::Unearth))),
            targets,
        }
    }

    pub(crate) fn eval_cnt(&self, c: &Cnt, source: ObjectId, you: PlayerId, x: u32, ctx: &TriggerCtx) -> i32 {
        let ev = |e: &crate::card::count::CountExpr| self.eval_expr(e, source, you, x, ctx);
        let per = |cards: Vec<ObjectId>, q: &Option<crate::card::count::Qty>| match q {
            None => cards.len() as i32,
            Some(q) => self.qty_of(&cards, q, source, you),
        };
        match c {
            Cnt::Paid { kind, qty } => {
                let i = match kind {
                    PaidKind::Exiled => 0,
                    PaidKind::Revealed => 1,
                    PaidKind::Tapped => 2,
                };
                let mut cards = self.cnt.paid.get(&source).map(|p| p[i].clone()).unwrap_or_default();
                if cards.is_empty() {
                    let mut cur = source;
                    for _ in 0..3 {
                        let Some(prev) = self.obj(cur).moved_from else { break };
                        if let Some(p) = self.cnt.paid.get(&prev).filter(|p| !p[i].is_empty()) {
                            cards = p[i].clone();
                            break;
                        }
                        cur = prev;
                    }
                }
                match qty {
                    crate::card::count::Qty::Amount => cards.len() as i32,
                    q => self.qty_of(&cards, q, source, you),
                }
            }
            Cnt::SelfValid { valid, per: q } => per(if self.card_matches(valid, source, source, you) { vec![source] } else { vec![] }, q),
            Cnt::AllCards { valid, per: q } => {
                let zones = [Zone::Battlefield, Zone::Hand, Zone::Library, Zone::Graveyard, Zone::Exile, Zone::Stack, Zone::Command];
                let mut cards = self.cards_in_zones(&zones);
                cards.sort();
                cards.dedup();
                per(cards.into_iter().filter(|&id| self.card_matches(valid, id, source, you)).collect(), q)
            }
            Cnt::CastBoard { valid, per: q } => {
                let board = self.cnt.cast_board.get(&source).cloned().unwrap_or_else(|| self.battlefield.clone());
                per(board.into_iter().filter(|&id| self.card_matches(valid, id, source, you)).collect(), q)
            }
            Cnt::CastGrave { valid, per: q } => {
                let grave = self.cnt.cast_grave.get(&source).cloned().unwrap_or_else(|| self.players.iter().flat_map(|p| p.graveyard.iter().copied()).collect());
                per(grave.into_iter().filter(|&id| self.card_matches(valid, id, source, you)).collect(), q)
            }
            Cnt::If { flag, then, els } => {
                if self.cnt_flag(flag, source, you, ctx) {
                    ev(then)
                } else {
                    ev(els)
                }
            }
            Cnt::MostProminentType(v) => {
                let cards: Vec<ObjectId> = self.battlefield.iter().copied().filter(|&id| self.card_matches(v, id, source, you)).collect();
                // 千变的算有所有类别：每个类别都加上它们
                let all = cards.iter().filter(|&&id| self.chars(id).has(&Keyword::Changeling)).count() as i32;
                let mut counts: BTreeMap<String, i32> = BTreeMap::new();
                for &id in &cards {
                    let ch = self.chars(id);
                    if ch.has(&Keyword::Changeling) {
                        continue;
                    }
                    let mut seen: Vec<&String> = ch.types.subtypes.iter().filter(|s| crate::filter::valid::is_creature_type(s)).collect();
                    seen.dedup();
                    for s in seen {
                        *counts.entry(s.clone()).or_insert(0) += 1;
                    }
                }
                all + counts.values().copied().max().unwrap_or(0)
            }
            Cnt::MostSameName(v) => {
                let mut counts: BTreeMap<String, i32> = BTreeMap::new();
                for &id in self.battlefield.iter().filter(|&&id| self.card_matches(v, id, source, you)) {
                    *counts.entry(self.chars(id).name.clone()).or_insert(0) += 1;
                }
                counts.values().copied().max().unwrap_or(0)
            }
            Cnt::ManaPool => self.player(you).pool.total() as i32,
            Cnt::DevotionChosen => {
                let cols = self.memory(source).map(|m| m.chosen_colors.clone()).unwrap_or_default();
                self.permanents_of(you).into_iter().map(|p| cols.iter().map(|c| mana_symbols(&self.obj(p).def.mana_cost, Some(*c))).sum::<i32>()).sum::<i32>() + self.stx_devotion_bonus(you)
            }
            Cnt::CounterKinds(v) => {
                let mut kinds: Vec<&CounterKind> = self
                    .battlefield
                    .iter()
                    .filter(|&&id| self.card_matches(v, id, source, you))
                    .flat_map(|&id| self.obj(id).counters.iter().filter(|(_, &n)| n > 0).map(|(k, _)| k))
                    .collect();
                kinds.sort();
                kinds.dedup();
                kinds.len() as i32
            }
            Cnt::EnchantedControllerCreatures => match self.attached_to_or_was(source) {
                Some(e) => {
                    let ctl = self.obj(e).controller;
                    self.permanents_of(ctl).into_iter().filter(|&p| self.chars(p).is(CardType::Creature)).count() as i32
                }
                _ => 0,
            },
            Cnt::CountersAdded { kind, by, on } => self
                .cnt
                .added
                .iter()
                .filter(|(k, p, card, _)| kind.as_ref().map_or(true, |kk| kk == k) && (*by == PFilter::Any || *p == you) && self.card_matches(on, *card, source, you))
                .map(|(.., n)| *n)
                .sum(),
            Cnt::CountersRemoved { kind, from } => self
                .cnt
                .removed
                .iter()
                .filter(|(k, t, _)| {
                    k == kind
                        && match (from, t) {
                            (None, Target::Player(p)) => *p == you,
                            (Some(v), Target::Object(o)) => self.card_matches(v, *o, source, you),
                            _ => false,
                        }
                })
                .map(|(.., n)| *n)
                .sum(),
            Cnt::Scried { surveil } => self.cnt.scry.iter().filter(|(p, s)| *p == you && s == surveil).count() as i32,
            Cnt::Rolls(n) => self.cnt.rolls.iter().filter(|(p, r)| *p == you && n.map_or(true, |n| n == *r)).count() as i32,
            Cnt::Flips => self.cnt.flips.iter().filter(|p| **p == you).count() as i32,
            Cnt::Descended => self.cnt.descended.iter().filter(|p| **p == you).count() as i32,
            Cnt::CastThisGame => self.cnt.cast_game.get(&you).copied().unwrap_or(0) as i32,
            Cnt::CastSameNameThisGame => self.cnt.cast_named_game.get(&(you, self.obj(source).def.name.clone())).copied().unwrap_or(0) as i32,
            Cnt::CreatureCounteredThisTurn => self.cnt.countered_creature.iter().filter(|p| **p == you).count() as i32,
            Cnt::CastOutsideDeck => self.cnt.cast_outside.get(&you).copied().unwrap_or(0) as i32,
            Cnt::LifeGainedGame => self.cnt.life_game.get(&you).copied().unwrap_or(0),
            Cnt::StartingDeckSize => self.starting_deck_size(you),
            Cnt::DrewLastTurn => self.cnt.drew_last.get(&you).copied().unwrap_or(0),
            Cnt::EndStepsFinished => self.cnt.end_steps.saturating_sub((self.step == Step::End) as u32) as i32,
            Cnt::Damage { agg, combat, source: sv, target: tv } => {
                let hits: Vec<(ObjectId, i32)> = self
                    .track
                    .damage
                    .iter()
                    .filter(|(s, t, n, c)| *n > 0 && combat.map_or(true, |cb| cb == *c) && self.card_matches(sv, *s, source, you) && self.target_matches(tv, *t, source, you))
                    .map(|(s, _, n, _)| (*s, *n))
                    .collect();
                match agg {
                    DmgAgg::Sum => hits.iter().map(|h| h.1).sum(),
                    DmgAgg::Max => hits.iter().map(|h| h.1).max().unwrap_or(0),
                    DmgAgg::TopSource => {
                        let mut by: BTreeMap<ObjectId, i32> = BTreeMap::new();
                        for (s, n) in hits {
                            *by.entry(s).or_insert(0) += n;
                        }
                        by.into_values().max().unwrap_or(0)
                    }
                    DmgAgg::Sources => {
                        let mut s: Vec<ObjectId> = hits.iter().map(|h| h.0).collect();
                        s.sort();
                        s.dedup();
                        s.len() as i32
                    }
                }
            }
            Cnt::DamageToSourceFrom(v) => self.track.damage.iter().filter(|(s, t, ..)| *t == Target::Object(source) && self.card_matches(v, *s, source, you)).map(|(_, _, n, _)| *n).sum(),
            Cnt::MaxOppDamage => self.opponents(you).into_iter().map(|p| self.damage_to_player(p, None)).max().unwrap_or(0),
            Cnt::MaxCombatDamage => self.players.iter().map(|p| self.damage_to_player(p.id, Some(true))).max().unwrap_or(0),
            Cnt::SingleMaxDamage => self.track.damage.iter().map(|d| d.2).max().unwrap_or(0),
            Cnt::CardAttacks { game } => {
                if *game {
                    self.cnt.attacks_game.get(&source).copied().unwrap_or(0) as i32
                } else {
                    self.track.attacks.iter().filter(|(a, _)| *a == source).count() as i32
                }
            }
            Cnt::CreaturesAttacked(v) => {
                let mut a: Vec<ObjectId> = self.track.attacks.iter().map(|(a, _)| *a).filter(|&a| self.card_matches(v, a, source, you)).collect();
                a.sort();
                a.dedup();
                a.len() as i32
            }
            // 正在结算的这一次在触发时已经记上了，去掉它
            Cnt::FiredBeforeThisGame => self.trx.fired_game.get(&source).copied().unwrap_or(0).saturating_sub(1) as i32,
            // 算起动费用时正在起动的那一条也算（「你本回合起动的第一个……」：起动它时它就是第一个）
            Cnt::Activated(f) => {
                let pending = ctx.more.as_ref().and_then(|m| m.activating.as_ref());
                self.cnt.activated.iter().chain(pending).filter(|a| self.act_matches(f, a, you)).count() as i32
            }
            Cnt::LastTurnEntered(v) => (self.cnt.prev_first..self.cnt.prev_end)
                .map(ObjectId)
                .filter(|&id| self.last_zone(id) == Zone::Battlefield && self.card_matches(v, id, source, you))
                .count() as i32,
            Cnt::CastSinceYourLastTurn(v) => {
                // 你上一个回合（不是现在这个）开始的那一回合；你还没有过回合就从头算
                let starts = self.cnt.turn_starts.get(&you).cloned().unwrap_or_default();
                let from = if self.active == you { starts.first().copied() } else { starts.last().copied() }.unwrap_or(0);
                self.cnt.cast_log.iter().filter(|(t, p, c)| *t >= from && *p == you && self.card_matches(v, *c, source, you)).count() as i32
            }
            Cnt::TeamLifeGained => {
                let mut team = self.teammates(you);
                team.push(you);
                team.into_iter().map(|p| self.mem.turn.life_gained.get(&p).copied().unwrap_or(0)).sum()
            }
            Cnt::AbilityColorsPaid => self.ability_spent(ctx).map_or(0, |s| s.colors[..5].iter().filter(|&&n| n > 0).count() as i32),
            Cnt::AbilitySpentFrom(v) => self.ability_spent(ctx).map_or(0, |s| s.sources.iter().filter(|&&src| self.card_matches(v, src, source, you)).count() as i32),
            Cnt::SpentEach(i) => self.track.spent.get(&source).map_or(0, |s| s.colors[*i] as i32),
            Cnt::Chroma { of, color } => {
                let cards: Vec<ObjectId> = match of {
                    ChromaOf::Source => vec![source],
                    ChromaOf::YourGraveyard => self.player(you).graveyard.clone(),
                    ChromaOf::Who(w) => self.who_at(w, source, you, x, ctx).into_iter().filter_map(|t| if let Target::Object(o) = t { Some(o) } else { None }).collect(),
                };
                cards.iter().map(|&id| mana_symbols(&self.obj(id).def.mana_cost, *color)).sum()
            }
            Cnt::Bloodthirst => self.opponents(you).into_iter().map(|p| self.damage_to_player(p, None)).sum(),
            Cnt::KeywordsAmong(ks) => {
                let mine: Vec<ObjectId> = self.permanents_of(you).into_iter().filter(|&p| self.chars(p).is(CardType::Creature)).collect();
                ks.iter().filter(|k| mine.iter().any(|&p| self.chars(p).has(k))).count() as i32
            }
            Cnt::KwMagnitude(k) => kw_magnitude(&self.chars(source).keywords, k),
            Cnt::TriggeredManaSymbols(c) => ctx.card.map_or(0, |id| mana_symbols(&self.obj(id).def.mana_cost, Some(*c))),
            Cnt::IsPrime { n, then, els } => {
                let v = ev(n);
                if v >= 2 && (2..v).take_while(|d| d * d <= v).all(|d| v % d != 0) {
                    ev(then)
                } else {
                    ev(els)
                }
            }
            Cnt::PlayersWith { set, prop } => self.pset(set, source, you, x, ctx).into_iter().filter(|&p| self.pprop(prop, p, source, you, x, ctx)).count() as i32,
            Cnt::PlayersWhere { set, qty, cmp, rhs } => {
                let r = self.eval_amount(rhs, source, you, x, ctx);
                self.pset(set, source, you, x, ctx).into_iter().filter(|&p| cmp.test(self.pqty(qty, p, source, x, ctx), r)).count() as i32
            }
            Cnt::PlayersQty { set, qty, agg } => {
                let vals: Vec<i32> = self.pset(set, source, you, x, ctx).into_iter().map(|p| self.pqty(qty, p, source, x, ctx)).collect();
                match agg {
                    PAgg::Sum => vals.iter().sum(),
                    PAgg::Highest => vals.iter().copied().max().unwrap_or(0),
                    PAgg::Lowest => vals.iter().copied().min().unwrap_or(0),
                }
            }
            Cnt::TriggeredSpellKicked => ctx.card.map_or(0, |c| self.obj(c).kicked as i32),
            Cnt::TriggeredSpellModes => ctx.card.and_then(|c| self.memory(c)).and_then(|m| m.stored.get(crate::casting::announce::MODES_CHOSEN).copied()).unwrap_or(0),
            Cnt::TriggeredSpellTargets(v) => {
                let Some(item) = ctx.card.and_then(|c| self.targeting_item(c)) else { return 0 };
                let mut ts: Vec<Target> = item.targets.iter().flatten().copied().collect();
                ts.sort();
                ts.dedup();
                match v {
                    None => ts.len() as i32,
                    Some(v) => ts.into_iter().filter(|t| matches!(t, Target::Object(o) if self.card_matches(v, *o, source, you))).count() as i32,
                }
            }
            Cnt::CastUpToTrigger(v) => {
                let cast = &self.mem.turn.cast;
                let upto = ctx.card.and_then(|c| cast.iter().position(|&x| x == c)).map_or(cast.len(), |i| i + 1);
                cast[..upto].iter().filter(|&&c| self.card_matches(v, c, source, you)).count() as i32
            }
            Cnt::TriggerAmount => ctx.amount,
            Cnt::TriggerMax => ctx.more.as_ref().and_then(|m| m.dice.iter().max().copied()).unwrap_or(ctx.amount),
            Cnt::ScryBottom => self.cnt_last_scry().1,
            Cnt::DungeonCompleted(name) => self.seat.completed.get(&you).map_or(0, |v| v.iter().filter(|n| *n == name).count() as i32),
            Cnt::Random(lo, hi) => {
                let (lo, hi) = (ev(lo), ev(hi));
                if hi <= lo {
                    return lo;
                }
                // 取值不能改动局面：从随机数状态派生一个，同一时刻同一来源取到同一个数（结果仍只由种子与动作决定）
                let salt = (source.0 as u64) << 32 ^ ctx.serial ^ self.timestamp.rotate_left(17);
                lo + self.rng.fork(salt).below((hi - lo + 1) as u64) as i32
            }
            Cnt::UnlockedDoors => self.permanents_of(you).into_iter().map(|p| self.obj(p).form.unlocked.iter().filter(|&&u| u).count() as i32).sum(),
            Cnt::Regenerated => self.cnt.regenerated.get(&source).copied().unwrap_or(0) as i32,
            Cnt::MaxDistinctOnStack => self.cnt.max_distinct,
            Cnt::SecondColor(v) => {
                let mut n = [0i32; 5];
                for &id in self.battlefield.iter().filter(|&&id| self.card_matches(v, id, source, you)) {
                    for c in &self.chars(id).colors {
                        n[c.index()] += 1;
                    }
                }
                n.sort();
                n[3]
            }
            Cnt::Devoured(v) => self.cnt.devoured.get(&source).map_or(0, |d| d.iter().filter(|&&c| self.card_matches(v, c, source, you)).count() as i32),
            Cnt::PlayersAttackedInTrigger => {
                let mut ps: Vec<PlayerId> = self.combat.as_ref().map(|c| c.attackers.iter().filter_map(|(_, d)| if let Target::Player(p) = d { Some(*p) } else { None }).collect()).unwrap_or_default();
                ps.sort();
                ps.dedup();
                ps.len() as i32
            }
            Cnt::RememberedShareType => {
                let cards: Vec<ObjectId> = self.memory(source).map(|m| m.remembered.iter().filter_map(|t| if let Target::Object(o) = t { Some(*o) } else { None }).collect()).unwrap_or_default();
                let share = cards.iter().enumerate().any(|(i, &a)| cards[i + 1..].iter().any(|&b| self.chars(a).types.types.iter().any(|t| self.chars(b).is(*t))));
                share as i32
            }
            Cnt::AttachedTo { who, valid } => {
                let hosts: Vec<ObjectId> = self.who_at(who, source, you, x, ctx).into_iter().filter_map(|t| if let Target::Object(o) = t { Some(o) } else { None }).collect();
                hosts.iter().flat_map(|&h| self.attachers_of_or_were(h)).filter(|&id| self.card_matches(valid, id, source, you)).count() as i32
            }
            Cnt::TypesSharedWith(e) => {
                // 点名写成计数：取出那组牌（`ValidExile …`）
                let crate::card::count::CountExpr::InZones { zones, valid, .. } = &**e else { return 0 };
                let mine = self.chars(source).types.types.clone();
                let mut hit: Vec<CardType> = self
                    .cards_in_zones(zones)
                    .into_iter()
                    .filter(|&id| self.card_matches(valid, id, source, you))
                    .flat_map(|id| self.chars(id).types.types.clone())
                    .filter(|t| mine.contains(t))
                    .collect();
                hit.sort();
                hit.dedup();
                hit.len() as i32
            }
            Cnt::CostPaid(w) => self.cost_paid_of(*w, ctx, None),
            Cnt::ManaPoolColor(i) => self.player(you).pool.count(*i) as i32,
            Cnt::TotalTurns => self.turn as i32,
            Cnt::UpkeepsFinished => self.cnt.upkeeps.saturating_sub((self.step == Step::Upkeep) as u32) as i32,
            Cnt::DistinctUnlockedDoors => {
                let mut names: Vec<String> = Vec::new();
                for p in self.permanents_of(you) {
                    let o = self.obj(p);
                    for (i, open) in o.form.unlocked.iter().enumerate() {
                        if let (true, Some(face)) = (*open, o.card.faces.get(i)) {
                            names.push(face.name.clone());
                        }
                    }
                }
                names.sort();
                names.dedup();
                names.len() as i32
            }
            Cnt::StartingLibrary => self.cnt.starting_library.get(&you).copied().unwrap_or(0),
            Cnt::NonCombatDamageFrom(v) => self.track.damage.iter().filter(|(s, _, n, c)| !*c && *n > 0 && self.card_matches(v, *s, source, you)).map(|d| d.2).sum(),
            Cnt::ChosenColorsOf(w) => {
                let cols = self.memory(source).map(|m| m.chosen_colors.clone()).unwrap_or_default();
                let cards: Vec<ObjectId> = self.who_at(w, source, you, x, ctx).into_iter().filter_map(|t| if let Target::Object(o) = t { Some(o) } else { None }).collect();
                cards.first().map_or(0, |&c| cols.iter().filter(|&&col| self.chars(c).has_color(col)).count() as i32)
            }
            Cnt::TargetsOfTargeted { who, valid } => {
                let mut spells: Vec<ObjectId> = self.who_at(who, source, you, x, ctx).into_iter().filter_map(|t| if let Target::Object(o) = t { Some(o) } else { None }).collect();
                // 施放中（算费用时）还没有目标位：上下文里是正在选的目标
                if spells.is_empty() {
                    spells = ctx.casting_targets().unwrap_or_default().iter().filter_map(|t| if let Target::Object(o) = t { Some(*o) } else { None }).collect();
                }
                let is_spell = |s: &crate::state::StackItem| s.card.is_some_and(|c| spells.contains(&c)) || self.cnt.stack_objs.iter().any(|&(serial, o)| serial == s.ctx.serial && spells.contains(&o));
                let mut ts: Vec<Target> = self.stack.iter().filter(|s| is_spell(s)).flat_map(|s| s.targets.iter().flatten().copied()).collect();
                ts.sort();
                ts.dedup();
                ts.into_iter().filter(|t| self.target_matches(valid, *t, source, you)).count() as i32
            }
            Cnt::TriggerPlayersHit => {
                let mut ps: Vec<PlayerId> = ctx.remembered.iter().filter_map(|t| if let Target::Player(p) = t { Some(*p) } else { None }).collect();
                ps.sort();
                ps.dedup();
                ps.len() as i32
            }
            Cnt::CrewedBy(v) => {
                let mut crew: Vec<ObjectId> = self.flt.tapped_for.iter().filter(|&&(vehicle, _, saddle)| vehicle == source && !saddle).map(|&(_, c, _)| c).collect();
                crew.sort();
                crew.dedup();
                crew.into_iter().filter(|&c| self.card_matches(v, c, source, you)).count() as i32
            }
            Cnt::GatePaidColors(cols) => {
                let paid = ctx.more.as_ref().and_then(|m| m.paid_mana).unwrap_or(self.cnt.gate_mana);
                cols.iter().map(|&i| paid[i] as i32).sum()
            }
            Cnt::MaxSameStoredRolls => {
                let rolls = self.flow3.stored_rolls.get(&source).cloned().unwrap_or_default();
                rolls.iter().map(|r| rolls.iter().filter(|x| *x == r).count() as i32).max().unwrap_or(0)
            }
            Cnt::HostChosenColors => {
                let host = ctx.more.as_ref().and_then(|m| m.change_host).unwrap_or(source);
                let cols = self.memory(host).map(|m| m.chosen_colors.clone()).unwrap_or_default();
                cols.iter().filter(|&&c| self.chars(source).has_color(c)).count() as i32
            }
            Cnt::OwnTargetsManaValue => {
                let mut ts: Vec<Target> = match ctx.casting_targets() {
                    Some(t) => t.to_vec(),
                    None => self.stack.iter().filter(|s| s.card == Some(source)).flat_map(|s| s.targets.iter().flatten().copied()).collect(),
                };
                ts.sort();
                ts.dedup();
                ts.into_iter().filter_map(|t| if let Target::Object(o) = t { Some(self.mana_value_of(o) as i32) } else { None }).sum()
            }
            Cnt::OwnTargets(v) => {
                // 施放中：上下文里是正在选的目标；否则看堆叠上这个咒语的目标
                let mut ts: Vec<Target> = match ctx.casting_targets() {
                    Some(t) => t.to_vec(),
                    None => self.stack.iter().filter(|s| s.card == Some(source)).flat_map(|s| s.targets.iter().flatten().copied()).collect(),
                };
                ts.sort();
                ts.dedup();
                ts.into_iter().filter(|t| v.as_ref().map_or(true, |v| self.target_matches(v, *t, source, you))).count() as i32
            }
            Cnt::OppsSearchedLibrary => {
                let mut ps: Vec<PlayerId> = self.cnt.searched.iter().filter(|&&(p, owner)| p == owner && self.is_opponent(you, p)).map(|&(p, _)| p).collect();
                ps.sort();
                ps.dedup();
                ps.len() as i32
            }
            Cnt::DamageToFrom { who, source: sv } => {
                let victims: Vec<Target> = self.who_at(who, source, you, x, ctx);
                self.track.damage.iter().filter(|(s, t, n, _)| *n > 0 && victims.contains(t) && self.card_matches(sv, *s, source, you)).map(|d| d.2).sum()
            }
        }
    }

    /// 本回合某牌手受到的伤害（可限定战斗／非战斗）。
    fn damage_to_player(&self, p: PlayerId, combat: Option<bool>) -> i32 {
        self.track.damage.iter().filter(|(_, t, _, c)| *t == Target::Player(p) && combat.map_or(true, |cb| cb == *c)).map(|d| d.2).sum()
    }

    /// 正在结算的这条起动异能付的法术力（记下法术力种类用）。
    pub(crate) fn cnt_ability_spent(&self, ctx: &TriggerCtx) -> Option<crate::track::Spent> {
        self.ability_spent(ctx).cloned()
    }

    /// 某次起动（按堆叠编号）付的法术力。
    /// 复制一条起动式异能：按堆叠编号记的那些（付的法术力、移去的指示物／生命／牺牲、异能本身）照抄给复制品（707.10），
    /// 不然复制品结算时「为它支付的……」全读成 0。
    pub(crate) fn cnt_copy_activation(&mut self, from: u64, to: u64) {
        if let Some(s) = self.cnt.ability_spent.get(&from).cloned() {
            self.cnt.ability_spent.insert(to, s);
        }
        if let Some(a) = self.cnt.act_defs.get(&from).cloned() {
            self.cnt.act_defs.insert(to, a);
        }
        if let Some(&(_, src, tally)) = self.cnt.cost_paid.iter().find(|e| e.0 == from) {
            self.cnt.cost_paid.push((to, src, tally));
        }
    }

    pub(crate) fn cnt_spent_by_serial(&self, serial: u64) -> Option<crate::track::Spent> {
        self.cnt.ability_spent.get(&serial).cloned()
    }

    /// 某次起动（按堆叠编号）付了多少法术力。
    pub(crate) fn activation_spent_total(&self, serial: u64) -> i32 {
        self.cnt.ability_spent.get(&serial).map_or(0, |s| s.colors.iter().sum::<u32>() as i32)
    }

    fn ability_spent(&self, ctx: &TriggerCtx) -> Option<&crate::track::Spent> {
        let serial = self.resolving.as_ref().map_or(ctx.serial, |r| r.item.ctx.serial);
        self.cnt.ability_spent.get(&serial)
    }

    fn act_matches(&self, f: &ActFilter, a: &ActLog, you: PlayerId) -> bool {
        (!f.you || a.player == you)
            && (!f.loyalty || a.loyalty)
            && (!f.cycling || a.cycling)
            && (!f.exhaust || a.exhaust)
            && (!f.artifact || self.chars(a.source).is(CardType::Artifact))
            && f.zone.map_or(true, |z| z == a.zone)
            && (!f.equip || a.equip)
            && (!f.power_up || a.power_up)
            && (!f.unearth || a.unearth)
            && (!f.planeswalker || self.chars(a.source).is(CardType::Planeswalker))
            && f.targeting.as_ref().map_or(true, |v| a.targets.iter().any(|&t| self.target_matches(v, t, a.source, you)))
    }

    fn cnt_flag(&self, f: &CFlag, source: ObjectId, you: PlayerId, ctx: &TriggerCtx) -> bool {
        match f {
            CFlag::Blessing => self.has_city_blessing(you),
            CFlag::Bargained => self.kw_condition(&crate::card::keyword::rare::KwCond::Bargained, source, ctx),
            CFlag::CastWith(alt) => self.obj(source).ext.alt.map(crate::decision::AltCast::kind) == Some(*alt),
            CFlag::SpentColorless(n) => self.track.spent.get(&source).is_some_and(|s| s.colors[crate::mana::ManaPool::COLORLESS] >= *n),
            CFlag::Evolve => {
                let Some(c) = ctx.card else { return false };
                let (a, b) = (self.chars(c), self.chars(source));
                a.power.unwrap_or(0) > b.power.unwrap_or(0) || a.toughness.unwrap_or(0) > b.toughness.unwrap_or(0)
            }
            CFlag::AttackedMostLife => {
                let Some(d) = ctx.player else { return false };
                let most = self.alive().into_iter().filter(|&p| p != self.active).map(|p| self.player(p).life).max().unwrap_or(0);
                self.player(d).life >= most
            }
            CFlag::UnattackedOpponent => {
                let attacker = ctx.player.unwrap_or(self.active);
                let attacked: Vec<PlayerId> = self.combat.as_ref().map(|c| c.attackers.iter().map(|&(_, t)| self.defending_player(t)).collect()).unwrap_or_default();
                self.opponents(attacker).into_iter().any(|p| !attacked.contains(&p))
            }
            CFlag::ExtraTurn => self.fx.in_extra_turn,
            // 触发上下文里的牌是被起动的那个来源
            CFlag::ActivationPaid(w) => ctx.card.is_some_and(|c| self.cost_paid_of(*w, ctx, Some(c)) > 0),
            CFlag::Presence(v) => {
                if self.cast_info(source).is_none() {
                    return false;
                }
                let revealed = self.cnt.paid.get(&source).is_some_and(|p| p[1].iter().any(|&c| self.card_matches(v, c, source, you)));
                let board = self.cnt.cast_board.get(&source);
                revealed || board.is_some_and(|b| b.iter().any(|&c| self.obj(c).controller == you && self.card_matches(v, c, source, you)))
            }
        }
    }

    fn pset(&self, s: &PSet, source: ObjectId, you: PlayerId, x: u32, ctx: &TriggerCtx) -> Vec<PlayerId> {
        match s {
            PSet::All => self.alive(),
            PSet::Opponents => self.opponents(you),
            PSet::You | PSet::Relative => vec![you],
            PSet::Lost => self.players.iter().filter(|p| p.lost).map(|p| p.id).collect(),
            PSet::Others => self.alive().into_iter().filter(|&p| p != you).collect(),
            PSet::NonActive => self.alive().into_iter().filter(|&p| p != self.active).collect(),
            PSet::Defined(w) => self.who_at(w, source, you, x, ctx).into_iter().filter_map(|t| if let Target::Player(p) = t { Some(p) } else { None }).collect(),
            PSet::With(prop) => self.alive().into_iter().filter(|&p| self.pprop(prop, p, source, you, x, ctx)).collect(),
            PSet::Except(w) => {
                let out: Vec<PlayerId> = self.who_at(w, source, you, x, ctx).into_iter().filter_map(|t| if let Target::Player(p) = t { Some(p) } else { None }).collect();
                self.alive().into_iter().filter(|p| !out.contains(p)).collect()
            }
        }
    }

    fn creatures_of(&self, p: PlayerId) -> usize {
        self.permanents_of(p).into_iter().filter(|&c| self.chars(c).is(CardType::Creature)).count()
    }

    fn pprop(&self, prop: &PProp, p: PlayerId, source: ObjectId, you: PlayerId, x: u32, ctx: &TriggerCtx) -> bool {
        match prop {
            PProp::DealtDamage { combat, by } => self.track.damage.iter().any(|(s, t, n, c)| {
                *t == Target::Player(p) && *n > 0 && combat.map_or(true, |cb| cb == *c) && by.as_ref().map_or(true, |v| self.card_matches(v, *s, source, you))
            }),
            PProp::NonCombatDamagedLastTurn => self.cnt.noncombat_last.contains(&p),
            PProp::CardsIn { zone, valid, cmp, rhs } => {
                let pl = self.player(p);
                let list = match zone {
                    Zone::Hand => &pl.hand,
                    Zone::Graveyard => &pl.graveyard,
                    _ => &pl.library,
                };
                let n = list.iter().filter(|&&c| self.card_matches(valid, c, source, you)).count() as i32;
                cmp.test(n, self.eval_amount(rhs, source, you, x, ctx))
            }
            PProp::Corrupted => self.player_counter(p, &CounterKind::Named("POISON".into())) >= 3,
            PProp::Controls(v) => self.battlefield.iter().any(|&c| self.obj(c).controller == p && self.card_matches(v, c, source, you)),
            PProp::FewerCreaturesThanYou => self.creatures_of(p) < self.creatures_of(you),
            PProp::MoreCreaturesThanYou => self.creatures_of(p) > self.creatures_of(you),
            PProp::MoreLandsThanYou(n) => {
                let lands = |q: PlayerId| self.permanents_of(q).into_iter().filter(|&c| self.chars(c).is(CardType::Land)).count() as i32;
                lands(p) >= lands(you) + n
            }
            PProp::LifeLt(a) => self.player(p).life < self.eval_amount(a, source, you, x, ctx),
            PProp::AttackedYouLastTurn => self.track.attacked_last_turn.get(&p).is_some_and(|v| v.iter().any(|&a| self.attacked_player_last_turn(a, you))),
            PProp::AttackedYouThisTurn => self.active == p && self.track.attacks.iter().any(|&(_, t)| self.defending_player(t) == you),
            PProp::AttackedThisCombat => self.combat.as_ref().is_some_and(|c| c.attackers.iter().any(|&(_, t)| self.defending_player(t) == p)),
            PProp::You => p == you,
            PProp::Opponent => self.is_opponent(you, p),
            PProp::Valid(v) => self.player_matches_from(v, p, you, Some(source)),
            PProp::RememberedOrController => self.memory(source).is_some_and(|m| {
                m.remembered.iter().any(|t| match *t {
                    Target::Player(q) => q == p,
                    Target::Object(o) => self.obj(o).controller == p,
                })
            }),
        }
    }

    /// 上一回合的进攻记录只记了生物：按那个生物现在（或最后已知）的操控者之外，无从得知攻击了谁；
    /// 近似为「攻击方的对手里包括你」（两人局准确）。
    fn attacked_player_last_turn(&self, _attacker: ObjectId, you: PlayerId) -> bool {
        self.players.len() == 2 || !self.player(you).lost
    }

    fn pqty(&self, q: &PQty, p: PlayerId, source: ObjectId, x: u32, ctx: &TriggerCtx) -> i32 {
        match q {
            PQty::Base(b) => self.player_qty_of(&[p], b, source),
            PQty::Expr(e) => self.eval_expr(e, source, p, x, ctx),
            PQty::ValidIn { zones, valid } => self.cards_in_zones(zones).into_iter().filter(|&c| self.card_matches(valid, c, source, p)).count() as i32,
            PQty::OpponentsAttacked { combat } => {
                let attacks: Vec<(ObjectId, Target)> = if *combat { self.combat.as_ref().map(|c| c.attackers.clone()).unwrap_or_default() } else { self.track.attacks.clone() };
                let mut ps: Vec<PlayerId> = attacks.iter().filter(|(a, _)| self.obj(*a).controller == p).map(|(_, t)| self.defending_player(*t)).filter(|&d| self.is_opponent(p, d)).collect();
                ps.sort();
                ps.dedup();
                ps.len() as i32
            }
            PQty::LifeLostLastTurn => self.cnt.lost_last.get(&p).copied().unwrap_or(0),
            PQty::DamageToOpps => self.track.damage.iter().filter(|(s, t, ..)| self.obj(*s).controller == p && matches!(t, Target::Player(q) if self.is_opponent(p, *q))).map(|d| d.2).sum(),
            PQty::NonCombatDamageTaken => self.damage_to_player(p, Some(false)),
            PQty::Domain => {
                let basics = ["Plains", "Island", "Swamp", "Mountain", "Forest"];
                let lands: Vec<ObjectId> = self.permanents_of(p).into_iter().filter(|&l| self.chars(l).is(CardType::Land)).collect();
                basics.iter().filter(|b| lands.iter().any(|&l| crate::filter::valid::has_subtype(&self.chars(l), b))).count() as i32
            }
            PQty::CreaturesInPlay => self.creatures_of(p) as i32,
            PQty::LandsInGraveyard => self.player(p).graveyard.iter().filter(|&&c| self.chars(c).is(CardType::Land)).count() as i32,
            PQty::SpellsCastThisTurn => self.cnt.cast_log.iter().filter(|(t, q, _)| *t == self.turn && *q == p).count() as i32,
            PQty::LifeAtTurnStart => self.cnt.life_start.get(&p).copied().unwrap_or_else(|| self.starting_life(p)),
            PQty::SacrificedTypes => {
                let mut ts: Vec<CardType> = self
                    .track
                    .sacrificed
                    .iter()
                    .filter(|(q, _)| *q == p)
                    .flat_map(|(_, c)| self.chars(*c).types.types.clone())
                    .filter(|t| matches!(t, CardType::Artifact | CardType::Creature | CardType::Enchantment | CardType::Land | CardType::Planeswalker | CardType::Battle))
                    .collect();
                ts.sort();
                ts.dedup();
                ts.len() as i32
            }
            PQty::RingTempted => self.cnt.ring_tempted.get(&p).copied().unwrap_or(0) as i32,
            PQty::CombatDamagedSinceLastTurn => self.cnt.combat_hit.get(&p).copied().unwrap_or(false) as i32,
            PQty::UntappedLandsAtTurnStart => {
                if p == self.active {
                    self.cnt.untapped_lands_at_start
                } else {
                    0
                }
            }
        }
    }

    /// 一组牌上取 card::cnt 新增的量。
    pub(crate) fn cnt_qty(&self, cards: &[ObjectId], q: &CntQty, source: ObjectId, you: PlayerId) -> i32 {
        let distinct = |mut v: Vec<String>| {
            v.sort();
            v.dedup();
            v.len() as i32
        };
        match q {
            CntQty::CreatureTypes => {
                if cards.iter().any(|&id| self.chars(id).has(&Keyword::Changeling)) {
                    return creature_type_count();
                }
                distinct(cards.iter().flat_map(|&id| self.chars(id).types.subtypes.iter().filter(|s| crate::filter::valid::is_creature_type(s)).cloned().collect::<Vec<_>>()).collect())
            }
            CntQty::LandTypes => distinct(
                cards
                    .iter()
                    .filter(|&&id| self.chars(id).is(CardType::Land))
                    .flat_map(|&id| self.chars(id).types.subtypes.iter().filter(|s| crate::filter::players_defined::is_land_type(s)).cloned().collect::<Vec<_>>())
                    .collect(),
            ),
            CntQty::NonBasicLandTypes => distinct(
                cards
                    .iter()
                    .filter(|&&id| self.chars(id).is(CardType::Land))
                    .flat_map(|&id| self.chars(id).types.subtypes.iter().filter(|s| crate::filter::players_defined::is_land_type(s) && !["Plains", "Island", "Swamp", "Mountain", "Forest"].contains(&s.as_str())).cloned().collect::<Vec<_>>())
                    .collect(),
            ),
            CntQty::PlaneswalkerTypes => distinct(
                cards
                    .iter()
                    .filter(|&&id| self.chars(id).is(CardType::Planeswalker))
                    .flat_map(|&id| self.chars(id).types.subtypes.iter().filter(|s| !crate::filter::valid::is_creature_type(s)).cloned().collect::<Vec<_>>())
                    .collect(),
            ),
            CntQty::PermanentTypes => {
                let mut ts: Vec<CardType> = cards
                    .iter()
                    .flat_map(|&id| self.chars(id).types.types.clone())
                    .filter(|t| matches!(t, CardType::Artifact | CardType::Creature | CardType::Enchantment | CardType::Land | CardType::Planeswalker | CardType::Battle))
                    .collect();
                ts.sort();
                ts.dedup();
                ts.len() as i32
            }
            CntQty::ColorPairs => {
                let mut pairs: Vec<(usize, usize)> = Vec::new();
                for &id in cards {
                    let cols: Vec<usize> = self.chars(id).colors.iter().map(|c| c.index()).collect();
                    for (i, &a) in cols.iter().enumerate() {
                        for &b in &cols[i + 1..] {
                            pairs.push((a.min(b), a.max(b)));
                        }
                    }
                }
                pairs.sort();
                pairs.dedup();
                pairs.len() as i32
            }
            CntQty::ManaSpentFrom(v) => cards.iter().map(|&id| self.mana_spent_of(id, Some(v), you)).sum(),
            CntQty::KwMagnitude(k) => cards.iter().map(|&id| kw_magnitude(&self.chars(id).keywords, k)).sum(),
            CntQty::DamageDone => cards.iter().map(|&id| self.track.damage.iter().filter(|(s, ..)| *s == id).map(|d| d.2).sum::<i32>()).sum(),
            CntQty::DamageReceived => cards.iter().map(|&id| self.track.damage.iter().filter(|(_, t, ..)| *t == Target::Object(id)).map(|d| d.2).sum::<i32>()).sum(),
            CntQty::AllTypes => cards
                .iter()
                .map(|&id| {
                    let t = &self.chars(id).types;
                    (t.supertypes.len() + t.types.len() + t.subtypes.len()) as i32
                })
                .sum(),
            CntQty::ExcessReceived => cards.iter().map(|id| self.cnt.excess.get(id).copied().unwrap_or(0)).sum(),
            CntQty::BasePower => cards.iter().map(|&id| self.obj(id).def.pt.map_or(0, |p| p.0)).sum(),
            CntQty::BaseToughness => cards.iter().map(|&id| self.obj(id).def.pt.map_or(0, |p| p.1)).sum(),
            CntQty::CommanderCasts => cards.iter().map(|&id| self.commander_root(id).and_then(|r| self.seat.tax.get(&r)).copied().unwrap_or(0) as i32).sum(),
            CntQty::IfAll { valid, then, els } => {
                if !cards.is_empty() && cards.iter().all(|&id| self.card_matches(valid, id, source, you)) {
                    *then
                } else {
                    *els
                }
            }
        }
    }
}

/// 法术力费用里某色的符号数（混血、菲瑞克西亚符号含这个颜色也算）；不给颜色数所有有色符号。
fn mana_symbols(cost: &crate::mana::ManaCost, color: Option<crate::mana::Color>) -> i32 {
    match color {
        Some(c) => cost.colored[c.index()] as i32 + cost.shards.iter().filter(|s| s.colors().contains(&c)).count() as i32,
        None => cost.colored.iter().sum::<u32>() as i32 + cost.shards.len() as i32,
    }
}

fn kw_magnitude(ks: &[Keyword], name: &str) -> i32 {
    ks.iter()
        .map(|k| match (k, name) {
            (Keyword::Toxic(n), "Toxic") | (Keyword::Bushido(n), "Bushido") | (Keyword::Rampage(n), "Rampage") | (Keyword::Afflict(n), "Afflict") => *n as i32,
            _ => 0,
        })
        .sum()
}

/// 生物类别总数（千变的牌有全部生物类别）。
fn creature_type_count() -> i32 {
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/data/creature_types.txt")).lines().filter(|l| !l.trim().is_empty()).count() as i32
}

impl Game {
    /// 这位牌手本回合有没有在这个永久物上放过指示物。
    pub(crate) fn counter_put_by_this_turn(&self, id: ObjectId, by: PlayerId) -> bool {
        self.cnt.added.iter().any(|(_, p, c, _)| *p == by && *c == id)
    }
}
