//! 选择与流程一族第三轮补的效果的执行（定义在 card/effects/flow_rare.rs），以及它们要记的局面状态。

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::mana::Color;
use crate::card::effects::flow_rare::{Flow3, ENDURE_SPIRIT, RAD};
use crate::card::{CardDef, CounterKind};
use crate::decision::{Action, Decision, EngineError, Opt, Purpose};
use crate::ids::{ObjectId, PlayerId};
use crate::pipeline::MoveOpts;
use crate::resolve::NodeResult;
use crate::state::{Game, StackItem, Step, Target, Zone};

use crate::effects::Res;

/// 这一块的局面状态。
#[derive(Clone, Debug, Default)]
pub struct Flow3State {
    /// 还要跳过几个回合
    pub(crate) skip_turns: BTreeMap<PlayerId, u32>,
    /// 各来源选过的模式：(回合, 模式)，给「选一个没选过的」用
    pub(crate) chosen_modes: BTreeMap<ObjectId, Vec<(u32, usize)>>,
    /// 进场时选的那一项（攻城战的「选可汗或龙王」）
    pub(crate) chosen_mode: BTreeMap<ObjectId, String>,
    /// 等某个时间点处理的对象（AtEOT$ 的战斗结束、维持、你的结束步骤）
    pub(crate) timed: Vec<Timed>,
    /// 各来源最近一次横置产的法术力颜色（None＝无色），给「加一点它产的那种」用
    pub(crate) produced: BTreeMap<ObjectId, Option<crate::mana::Color>>,
    /// 「接下来 n 点伤害改由……承受」还剩多少：(来源, 第几条替代)
    pub(crate) split_left: BTreeMap<(ObjectId, usize), i32>,
    /// 效果对象：记住的对象没了这种指示物就忘掉（ForgetCounter）
    pub(crate) forget_counter: BTreeMap<ObjectId, CounterKind>,
    /// 记住的对象相位回来就忘掉的效果对象
    pub(crate) forget_phased_in: Vec<ObjectId>,
    /// 操控者输了就结束的效果对象
    pub(crate) exile_on_lost: Vec<ObjectId>,
    /// 恩惠（效果对象）：触发过就消失（crate::triggers::params）
    pub(crate) boons: Vec<ObjectId>,
    /// 施放了合条件的咒语就结束的效果对象（ForgetOnCast$）
    pub(crate) forget_on_cast: Vec<(ObjectId, crate::card::filter::valid::ValidExpr)>,
    /// 存在牌上的掷骰结果（`StoreResults$`，换区就是新对象、自然清掉）
    pub(crate) stored_rolls: BTreeMap<ObjectId, Vec<i32>>,
    /// 结算到一半的多步选择（时间旅行选好的牌、加减指示物的种类……）
    pub(crate) scratch: Vec<ObjectId>,
    pub(crate) scratch_kinds: Vec<CounterKind>,
    /// 正在问的「每组各选一张」的分组（crate::group_pick）；界面靠它摆分组、换选
    pub(crate) pick_groups: Vec<crate::group_pick::PickGroup>,
    /// 来源选的奇偶（true＝奇数）
    pub(crate) even_odd: BTreeMap<ObjectId, bool>,
    /// 来源选的方向（true＝左，即按回合顺序的下一位）
    pub(crate) left: BTreeMap<ObjectId, bool>,
    /// 为每位牌手选的组
    pub(crate) groups: Vec<usize>,
    /// 掷出来、等人选一个的结果
    pub(crate) rolls: Vec<i32>,
    /// 第 3 层：文字改变效果（effects/text_change.rs）
    pub(crate) text: crate::effects::TextState,
    /// 等着开始的子游戏／重开（effects/subgame.rs）
    pub(crate) switch: Option<crate::effects::subgame::GameSwitch>,
    /// 子游戏进行中：被换下来的外层对局
    pub(crate) outer: Option<Box<Game>>,
    /// 刚结束的子游戏的赢家
    pub(crate) sub_result: Option<Vec<PlayerId>>,
    /// 竞价进行中：(最高价, 出价的人, 下一个轮到的下标, 连续不加价的人数)
    pub(crate) bid: Option<(i32, PlayerId, usize, usize)>,
    /// 回合顺序反过来了
    pub(crate) reversed: bool,
    /// 分堆进行中：已经分好的堆（每位牌手的各堆依次排着）
    pub(crate) piles: Vec<Vec<ObjectId>>,
    /// 秘密选数进行中：已经选好的（牌手, 数）（effects/numbers.rs）
    pub(crate) numbers: Vec<(PlayerId, i32)>,
    /// 结算到一半选好的那位牌手（猜数的人……）
    pub(crate) scratch_player: Option<PlayerId>,
    /// 「展示直到」亮出的牌已放进牌库、等这位牌手排先后（「以任意顺序」）
    pub(crate) dig_order: Option<(PlayerId, Vec<ObjectId>)>,
    /// 带附加效果的重生护盾：(被保护的, 来源, 操控者, 用上时做的节点)；随护盾在清除步骤一起清掉
    pub(crate) regen_hooks: Vec<(ObjectId, ObjectId, PlayerId, Vec<crate::card::ability::Node>)>,
    /// 等着某位牌手的下一个回合开始时做的：(那位牌手, 来源, 操控者, 节点, 登记的回合)
    pub(crate) next_turn: Vec<(PlayerId, ObjectId, PlayerId, Vec<crate::card::ability::Node>, u32)>,
    /// 结束回合／结束战斗阶段刚结算：这一步不给优先权，直接进下一步（723.1c、724.1）
    pub(crate) skip_priority: bool,
}

/// 登记着、到时间点要处理的一个对象。
#[derive(Clone, Debug)]
pub(crate) struct Timed {
    pub(crate) card: ObjectId,
    /// 登记它的那个咒语或异能的来源（界面标「谁定的」）
    pub(crate) source: ObjectId,
    pub(crate) action: crate::card::effects::variants::EotAction,
    pub(crate) when: crate::card::effects::flow_rare::EotWhen,
    /// 「你的」：谁的回合
    pub(crate) owner: PlayerId,
    pub(crate) turn: u32,
    pub(crate) step: Step,
}

impl Game {
    pub(crate) fn exec_flow3(&mut self, f: &Flow3, item: &StackItem, answer: Option<Action>) -> Res {
        let src = item.source;
        match f {
            Flow3::MustBlock { blockers, attackers } => {
                let attackers: Vec<ObjectId> = match attackers {
                    Some(w) => self.who_objects(w, item),
                    None => vec![src],
                };
                for b in self.who_objects(blockers, item) {
                    if !self.is_on_battlefield(b) {
                        continue;
                    }
                    for &a in &attackers {
                        if a != b && !self.kw.must_block.contains(&(b, a)) {
                            self.kw.must_block.push((b, a));
                        }
                    }
                }
            }
            Flow3::SkipTurns { who, amount } => {
                let n = self.amount(amount, item).max(0) as u32;
                for p in self.who_players(who, item) {
                    *self.flow3.skip_turns.entry(p).or_insert(0) += n;
                }
            }
            Flow3::Endure { who, amount } => {
                let n = self.amount(amount, item);
                // 坚忍 0 什么也不做（701.63b）
                if n < 1 {
                    return Ok(NodeResult::Done);
                }
                let list = self.who_objects(who, item);
                let mut answer = answer;
                while self.progress < list.len() {
                    let c = list[self.progress];
                    let ctl = self.obj(c).controller;
                    if self.is_on_battlefield(c) {
                        match answer.take() {
                            None => return Ok(NodeResult::Need(Decision::PickOptions { player: ctl, source: Some(src), purpose: Purpose::Endure, options: vec![Opt::Mode(0), Opt::Mode(1)], min: 1, max: 1 })),
                            Some(Action::PickOptions { picks }) if picks == [0] => {
                                self.add_counters(c, CounterKind::P1P1, n);
                                self.progress += 1;
                                continue;
                            }
                            Some(Action::PickOptions { .. }) => {}
                            Some(a) => return Err(EngineError::Illegal(format!("要选放指示物还是产生衍生物，不能 {a:?}"))),
                        }
                    }
                    self.endure_spirit(src, ctl, n);
                    self.progress += 1;
                }
            }
            Flow3::ExchangeLife { a, b, remember } => {
                let mut ps = self.who_players(a, item);
                if a != b {
                    ps.extend(self.who_players(b, item));
                }
                ps.dedup();
                if let [p, q] = ps[..] {
                    let (lp, lq) = (self.player(p).life, self.player(q).life);
                    self.flow3_set_life(p, lq);
                    self.flow3_set_life(q, lp);
                    // 记下差值或前者失去的生命（之后按 RememberedNumber 抓牌、定衍生物攻防）
                    let n = match remember {
                        1 => lp - lq,
                        2 => (lp - self.player(p).life).max(0),
                        _ => 0,
                    };
                    if *remember != 0 {
                        *self.memory_mut(src).stored.entry(crate::card::effects::params::REM_NUMBER.to_string()).or_default() += n;
                    }
                }
            }
            Flow3::FlipEach { flipper, each, win, lose } => {
                let Some(p) = self.one_player(flipper, item) else { return Ok(NodeResult::Done) };
                let (mut won, mut lost) = (Vec::new(), Vec::new());
                for q in self.who_players(each, item) {
                    let w = self.rng.below(2) == 0;
                    self.emit(crate::events::Event::CoinFlipped { player: p, won: w, heads: w, call: None });
                    if w { won.push(Target::Player(q)) } else { lost.push(Target::Player(q)) }
                }
                let m = self.memory_mut(src);
                m.stored.insert("Wins".into(), won.len() as i32);
                m.stored.insert("Losses".into(), lost.len() as i32);
                let before = m.remembered.clone();
                // 赢的那组、输的那组各做一次，做的时候「记住的」是那一组牌手，做完换回原来的
                let set = |ts: Vec<Target>| crate::card::effects::flow::flow_node(crate::card::effects::flow::FlowEffect::X(Box::new(Flow3::SetRemembered(ts))));
                let mut nodes = Vec::new();
                if !won.is_empty() {
                    nodes.push(set(won));
                    nodes.extend(win.iter().cloned());
                }
                if !lost.is_empty() {
                    nodes.push(set(lost));
                    nodes.extend(lose.iter().cloned());
                }
                nodes.push(set(before));
                self.splice(item, nodes);
            }
            Flow3::SetRemembered(ts) => self.memory_mut(src).remembered = ts.clone(),
            Flow3::OpponentChooses { choices, .. } => {
                // 多人局里由你指定的对手来选（只有一位对手就不问）
                let Some(opp) = self.one_player(&crate::card::Who::Defined(crate::card::ability::Defined::Opponents), item) else {
                    return Ok(NodeResult::Done);
                };
                // 以选的人为「记住的牌手」结算：模式里写的 ChoosingPlayer 就是他
                self.splice(item, vec![crate::card::effects::flow::flow_node(crate::card::effects::flow::FlowEffect::ChoiceFor { player: opp, choices: choices.clone(), random: false, remember_chooser: true, allowed: None })]);
            }
            Flow3::OrderedRepeat { chooser, rest, body, imprint } => {
                // 排先后照 order 模块的做法：一次选全部，点选的先后就是处理的先后
                // 记住的可能是离场前的样子（RememberLKI$，区是 Gone）：照样每个一轮，和不排先后的 RepeatEach 一样。
                // 趋异转化放逐两只生物后记的是回头看的样子，这里滤掉了就一只都不翻
                let alive: Vec<ObjectId> = rest.iter().filter_map(|t| if let Target::Object(o) = t { Some(*o) } else { None }).collect();
                let order: Vec<ObjectId> = match (alive.len(), answer) {
                    (0, _) => return Ok(NodeResult::Done),
                    (1, _) => alive.clone(),
                    (n, None) => return Ok(NodeResult::Need(Decision::PickOptions { player: *chooser, source: Some(src), purpose: Purpose::RepeatOrder, options: alive.iter().map(|&o| Opt::Source(o)).collect(), min: n, max: n })),
                    (_, Some(Action::PickOptions { picks })) => picks.iter().filter_map(|&i| alive.get(i).copied()).collect(),
                    (_, Some(a)) => return Err(EngineError::Illegal(format!("要排先后，不能 {a:?}"))),
                };
                let nodes = order.into_iter().map(|o| crate::card::effects::flow::flow_node(crate::card::effects::flow::FlowEffect::Iterate { t: Target::Object(o), imprint: *imprint, body: body.clone(), ask: None })).collect();
                self.splice(item, nodes);
            }
            Flow3::AtPhase { action, what, own_mark, when } => {
                use crate::card::effects::misc::EotWhat;
                let events = if *own_mark { self.mem.capture.take().unwrap_or_default() } else { self.mem.capture.clone().unwrap_or_default() };
                let objs: Vec<ObjectId> = match what {
                    EotWhat::Objects(w) => self.who_objects(w, item),
                    EotWhat::Changed => events.iter().filter_map(|e| if let crate::events::Event::ZoneChanged { to, to_zone: Zone::Battlefield, .. } = e { Some(*to) } else { None }).collect(),
                    EotWhat::Tokens => events.iter().filter_map(|e| if let crate::events::Event::TokenCreated { card, .. } = e { Some(*card) } else { None }).collect(),
                };
                for card in objs {
                    if self.is_on_battlefield(card) {
                        self.flow3.timed.push(Timed { card, source: self.effect_host(src), action: *action, when: *when, owner: item.controller, turn: self.turn, step: self.step });
                    }
                }
            }
            Flow3::ReflectProduced { who } => {
                let Some(card) = item.ctx.card else { return Ok(NodeResult::Done) };
                let Some(color) = self.flow3.produced.get(&card).copied() else { return Ok(NodeResult::Done) };
                let i = color.map_or(crate::mana::ManaPool::COLORLESS, |c| c.index());
                for p in self.who_players(who, item) {
                    self.add_mana(p, i, 1, Some(src), crate::mana::ManaVia::Effect);
                    self.emit(crate::events::Event::ManaAdded { player: p, colors: 1 << i });
                }
            }
            Flow3::Learn { who } => {
                // 学习（701.48）：从对局外（备牌区）亮出一张课程牌放进手里，或弃一张牌再抓一张，或都不做。
                // 一次问完：选备牌区的课程＝拿它，选手牌＝弃它抓一张，不选＝不做
                let Some(p) = self.one_player(who, item) else { return Ok(NodeResult::Done) };
                // 「如果你将学习，你可以改为……」（crate::replacement::events）
                if answer.is_none() && self.trx_replace_learn(p) {
                    return Ok(NodeResult::Done);
                }
                let lessons: Vec<ObjectId> = self.player(p).sideboard.iter().copied().filter(|&c| self.chars(c).types.has_subtype("Lesson")).collect();
                let hand = self.player(p).hand.clone();
                let mut options = lessons.clone();
                options.extend(hand.iter().copied());
                if options.is_empty() {
                    return Ok(NodeResult::Done);
                }
                match answer {
                    None => return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(src), purpose: Purpose::Learn, options, min: 0, max: 1 })),
                    Some(Action::PickCards { cards }) => {
                        if let Some(&c) = cards.first() {
                            if lessons.contains(&c) {
                                self.emit(crate::events::Event::Revealed { player: p, cards: vec![c] });
                                self.move_object(c, Zone::Hand, MoveOpts::default());
                            } else if hand.contains(&c) {
                                self.discard_card(p, c);
                                self.draw_cards(p, 1);
                            } else {
                                return Err(EngineError::Illegal("不在候选里".into()));
                            }
                        }
                    }
                    Some(a) => return Err(EngineError::Illegal(format!("要选学习的牌，不能 {a:?}"))),
                }
            }
            Flow3::ChangeText { who, kind, from, to, forbidden, permanent } => return self.text_change(who, *kind, from, to, forbidden, *permanent, item, answer),
            Flow3::ExchangeText { who, while_source } => {
                let objs: Vec<ObjectId> = self.who_objects(who, item).into_iter().filter(|&o| self.is_on_battlefield(o)).collect();
                match objs[..] {
                    [a, b] => self.text_exchange(a, b, while_source.then_some(src)),
                    [other] if other != src && self.is_on_battlefield(src) => self.text_exchange(src, other, while_source.then_some(src)),
                    _ => {}
                }
            }
            Flow3::ControlSpell { who, to, exchange } => {
                let newc = match to {
                    Some(w) => match self.one_player(w, item) {
                        Some(p) => p,
                        None => return Ok(NodeResult::Done),
                    },
                    None => item.controller,
                };
                for c in self.who_objects(who, item) {
                    // 只有还在堆叠上的咒语（之后它结算时的「你」就是新操控者）
                    let Some(i) = self.stack.iter().position(|s| s.card == Some(c)) else { continue };
                    let old = self.stack[i].controller;
                    if old == newc {
                        continue;
                    }
                    self.stack[i].controller = newc;
                    self.obj_mut(c).controller = newc;
                    self.emit(crate::events::Event::ControlChanged { card: c, controller: newc });
                    if *exchange && self.is_on_battlefield(src) {
                        let timestamp = self.next_timestamp();
                        self.fx.control.push(crate::effects::objects::ControlFx { source: self.resolving_source(), timestamp, target: src, controller: old, until: vec![], check: None });
                        self.remember(src, [Target::Object(src), Target::Object(c)]);
                    }
                }
                self.refresh();
            }
            Flow3::Subgame { life, remember_winners } => {
                match self.flow3.sub_result.take() {
                    Some(winners) => {
                        let ps: Vec<Target> = self.alive().into_iter().filter(|p| winners.contains(p) == *remember_winners).map(Target::Player).collect();
                        self.remember(src, ps);
                    }
                    None => {
                        let life = self.amount(life, item).max(1);
                        self.flow3.switch = Some(crate::effects::subgame::GameSwitch::Subgame { first: item.controller, life });
                        // 占位：换局在 run() 下一轮开头进行
                        return Ok(NodeResult::Need(Decision::Priority { player: item.controller }));
                    }
                }
            }
            Flow3::RestartGame => {
                let keep: Vec<ObjectId> = self
                    .players
                    .iter()
                    .flat_map(|p| p.exile.iter().copied())
                    .filter(|c| self.track.exiled_with.get(c) == Some(&src))
                    .filter(|&c| self.obj(c).card.types.is_permanent() && !self.obj(c).card.is_aura())
                    .collect();
                self.flow3.switch = Some(crate::effects::subgame::GameSwitch::Restart { first: item.controller, keep });
                return Ok(NodeResult::Need(Decision::Priority { player: item.controller }));
            }
            Flow3::BidLife { start, only, then } => return self.flow3_bid(*start, only, then, item, answer),
            Flow3::OwnTargets(slots) => return self.flow3_own_targets(slots, item, answer),
            Flow3::ChangeCombatants { who, to, optional } => return self.flow3_change_combatants(who, to, *optional, item, answer),
            // 「如果两者都能阻挡／被阻挡对方的全部……，则互换」：有一对换不成就整个不换（Sorrow's Path 也不移出战斗）。
            // 被移出战斗再去阻挡（`remove`）和直接换，换完的阻挡局面一样；换来的阻挡记进本回合的阻挡记录（「本回合阻挡过／被阻挡过」）
            Flow3::SwitchBlock { who, attackers, remove: _ } => {
                let objs = self.who_objects(who, item);
                if let ([a, b], Some(c)) = (&objs[..], self.combat.as_ref()) {
                    let (a, b) = (*a, *b);
                    let old = c.blocks.clone();
                    let swap = |x: ObjectId| if x == a { b } else if x == b { a } else { x };
                    let blocks: Vec<(ObjectId, ObjectId)> = old.iter().map(|&(bl, at)| if *attackers { (bl, swap(at)) } else { (swap(bl), at) }).collect();
                    let legal = blocks.iter().zip(&old).all(|(&(nb, na), &was)| (nb, na) == was || old.contains(&(nb, na)) || self.can_block(nb, na));
                    if legal {
                        for &pair in &blocks {
                            if !old.contains(&pair) && !self.track.blocks.contains(&pair) {
                                self.track.blocks.push(pair);
                            }
                        }
                        if let Some(c) = self.combat.as_mut() {
                            c.blocks = blocks;
                        }
                    }
                }
            }
            Flow3::Block { blockers, attackers } => {
                let atts: Vec<ObjectId> = self.who_objects(attackers, item).into_iter().filter(|&a| self.combat.as_ref().is_some_and(|c| c.attackers.iter().any(|(x, _)| *x == a))).collect();
                let bls: Vec<ObjectId> = self.who_objects(blockers, item).into_iter().filter(|&b| self.is_on_battlefield(b) && self.is_creature(b)).collect();
                if let Some(c) = self.combat.as_mut() {
                    for &b in &bls {
                        for &a in &atts {
                            if !c.blocks.contains(&(b, a)) {
                                c.blocks.push((b, a));
                            }
                            if !c.blocked.contains(&a) {
                                c.blocked.push(a);
                            }
                        }
                    }
                }
            }
            Flow3::ReverseTurnOrder => self.flow3.reversed = !self.flow3.reversed,
            Flow3::GainOwnership { who, player } => {
                let Some(to) = self.one_player(player, item) else { return Ok(NodeResult::Done) };
                for c in self.who_objects(who, item) {
                    // 改的是那张实体牌归谁：同一条异能先把它放逐了，跟到它现在的那个对象
                    let c = self.latest(c);
                    self.flow3_set_owner(c, to);
                }
            }
            Flow3::ActivateLandMana { who } => return self.flow3_activate_land_mana(who, item, answer),
            Flow3::FlipOnto => {
                // 起动式（混沌法球）：牌面「如果它在战场上」才抛，回应中被拆或闪走就落不到东西。
                // 咒语（落星）结算时本来就在堆叠上，不看战场
                if !item.is_spell() && !self.is_on_battlefield(src) {
                    return Ok(NodeResult::Done);
                }
                let pool: Vec<ObjectId> = self.battlefield.iter().copied().filter(|&o| o != src && self.opponents(item.controller).contains(&self.obj(o).controller)).collect();
                let k = (self.rng.below(3) as usize).min(pool.len());
                let hit = self.random_objects(pool, k);
                self.remember(src, hit.into_iter().map(Target::Object));
            }
            Flow3::Piles { valid, piles, then } => return self.flow3_piles(valid, *piles, then, item, answer),
            Flow3::Heist { who, times, statics } => return self.flow3_heist(who, times, statics, item, answer),
            Flow3::ReflectIs { who, amount } => return self.flow3_reflect_is(who, amount, item, answer),
            Flow3::RemoveFromGame { who, named } => {
                let list: Vec<ObjectId> = match (who, named) {
                    (Some(w), _) => self.who_objects(w, item),
                    (None, true) => {
                        let names = self.memory(src).map(|m| m.named.clone()).unwrap_or_default();
                        (0..self.objects.len())
                            .map(|i| self.objects[i].id)
                            .filter(|&o| self.obj(o).zone != Zone::Gone && names.contains(&self.obj(o).card.name))
                            .collect()
                    }
                    _ => vec![],
                };
                for o in list {
                    self.flow3_remove_from_game(o);
                }
            }
            Flow3::EndCombatPhase => {
                // 堆叠上所有咒语与异能放逐（连同这个咒语）
                let stack = std::mem::take(&mut self.stack);
                for s in stack {
                    if let Some(c) = s.card {
                        self.move_object(c, Zone::Exile, MoveOpts::default());
                    }
                }
                if let Some(c) = item.card {
                    self.move_object(c, Zone::Exile, MoveOpts::default());
                }
                // 生物移出战斗，战斗阶段直接结束：没有战斗结束步骤，也不给优先权，接着进下一个阶段（724.1）
                if self.combat.is_some() {
                    self.combat = Some(crate::state::Combat::default());
                    self.step = Step::EndCombat;
                    self.passes = 0;
                    self.flow3.skip_priority = true;
                }
            }
            Flow3::ExchangePower { a, b, until, base } => {
                let mut objs: Vec<ObjectId> = self.who_objects(a, item);
                for o in self.who_objects(b, item) {
                    if !objs.contains(&o) {
                        objs.push(o);
                    }
                }
                let objs: Vec<ObjectId> = objs.into_iter().filter(|&o| self.is_on_battlefield(o) && self.is_creature(o)).collect();
                if let [x, y] = objs[..] {
                    // 基础力量：牌面印的（不算增益、指示物）
                    let pw = |g: &Game, o: ObjectId| if *base { g.obj(o).def.pt.map_or(0, |(p, _)| p) } else { g.chars(o).power.unwrap_or(0) };
                    let (px, py) = (pw(self, x), pw(self, y));
                    // 持续到回合结束或战斗结束（沉静大师「直到战斗结束」）
                    let Some(until) = self.until_for(*until, item) else { return Ok(NodeResult::Done) };
                    self.add_timed(vec![x], vec![crate::card::Mod::SetPower(crate::card::Amount::Fixed(py))], until.clone());
                    self.add_timed(vec![y], vec![crate::card::Mod::SetPower(crate::card::Amount::Fixed(px))], until);
                    self.refresh();
                }
            }
            Flow3::ExchangeControlMany { who } => return self.flow3_exchange_many(who, item, answer),
            Flow3::ChangeX { who: _, to } => {
                // 「每当你施放咒语」的触发不带 stack_ref，按触发的那张牌在堆叠上找（无拘滋养）
                let serial = item.ctx.stack_ref;
                let card = item.ctx.card;
                let v = to.as_ref().map(|a| self.amount(a, item));
                let hit = |s: &StackItem| if serial != 0 { s.ctx.serial == serial } else { card.is_some() && s.card == card };
                if let Some(s) = self.stack.iter_mut().find(|s| hit(s)) {
                    let nx = match v {
                        Some(n) => n.max(0) as u32,
                        None => s.x * 2,
                    };
                    s.x = nx;
                    if let Some(c) = s.card {
                        self.obj_mut(c).x = nx;
                    }
                }
            }
            Flow3::SetChosenType(t) => self.memory_mut(src).chosen_types = vec![t.clone()],
            Flow3::RestoreChosenTypes(ts) => self.memory_mut(src).chosen_types = ts.clone(),
            Flow3::SetChosenNumber(n) => self.memory_mut(src).chosen_number = Some(*n),
            Flow3::RememberPlayers(ps) => self.remember(src, ps.iter().map(|&p| Target::Player(p))),
            Flow3::Numbers(s) => {
                let r = self.exec_numbers(s, item, answer);
                if s.guess.is_some() && matches!(r, Ok(NodeResult::Done)) {
                    self.mem.turn.piled_guessed += 1;
                }
                return r;
            }
            Flow3::LookAt { who } => {
                let cards = self.who_objects(who, item);
                self.note_seen(item.controller, &cards);
            }
            Flow3::RegenerateNow { who } => {
                for id in self.who_objects(who, item) {
                    if self.is_on_battlefield(id) && !self.tail_cant_regenerate(id) {
                        self.regenerate_in_place(id);
                    }
                }
            }
            Flow3::Redistribute { valid } => {
                // 第一步选哪几位（记在 numbers 里：牌手, 原来的生命）；之后每位依次从剩下的原生命里分一个
                let mut answer = answer;
                if self.progress == 0 {
                    let cands: Vec<PlayerId> = self.apnap().into_iter().filter(|&p| self.player_matches_from(valid, p, item.controller, Some(src))).collect();
                    let chosen: Vec<PlayerId> = match answer.take() {
                        Some(Action::PickOptions { picks }) if picks.iter().all(|&i| i < cands.len()) => picks.iter().map(|&i| cands[i]).collect(),
                        Some(a) => return Err(EngineError::Illegal(format!("要选牌手，不能 {a:?}"))),
                        None if cands.len() < 2 => return Ok(NodeResult::Done),
                        None => return Ok(NodeResult::Need(Decision::PickOptions { player: item.controller, source: Some(src), purpose: Purpose::ChoosePlayer, max: cands.len(), options: cands.into_iter().map(Opt::Player).collect(), min: 0 })),
                    };
                    self.flow3.numbers = chosen.iter().map(|&p| (p, self.player(p).life)).collect();
                    self.flow3.groups.clear();
                    self.progress = 1;
                }
                let pool: Vec<(PlayerId, i32)> = self.flow3.numbers.clone();
                // 已经分出去的（按原主人记在 groups 里）
                while self.progress <= pool.len() {
                    let left: Vec<(PlayerId, i32)> = pool.iter().copied().filter(|(q, _)| !self.flow3.groups.contains(&q.index())).collect();
                    let from = match answer.take() {
                        Some(Action::PickOptions { picks }) if picks.len() == 1 && picks[0] < left.len() => left[picks[0]].0,
                        Some(a) => return Err(EngineError::Illegal(format!("要选给哪个生命总数，不能 {a:?}"))),
                        None if left.len() == 1 => left[0].0,
                        None => return Ok(NodeResult::Need(Decision::PickOptions { player: item.controller, source: Some(src), purpose: Purpose::ChoosePlayer, options: left.iter().map(|(q, _)| Opt::Player(*q)).collect(), min: 1, max: 1 })),
                    };
                    self.flow3.groups.push(from.index());
                    self.progress += 1;
                }
                // 第 i 位得到第 i 个选出的原生命
                for (i, &(p, _)) in pool.iter().enumerate() {
                    let life = pool.iter().find(|(q, _)| q.index() == self.flow3.groups[i]).map(|x| x.1).unwrap_or(self.player(p).life);
                    self.flow3_set_life(p, life);
                }
                self.flow3.numbers.clear();
                self.flow3.groups.clear();
            }
            Flow3::AtNextTurnEach { over, body } => {
                let players: Vec<PlayerId> = match over {
                    crate::card::effects::flow::RepeatOver::Players(v) => self.apnap().into_iter().filter(|&p| self.player_matches_from(v, p, item.controller, Some(src))).collect(),
                    crate::card::effects::flow::RepeatOver::Defined(w) => self.who_players(w, item),
                    _ => vec![],
                };
                for p in players {
                    self.flow3.next_turn.push((p, src, item.controller, body.clone(), self.turn));
                }
            }
            Flow3::RegenerateThen { who, then } => {
                for id in self.who_objects(who, item) {
                    if self.is_on_battlefield(id) {
                        self.obj_mut(id).regen_shields += 1;
                        self.flow3.regen_hooks.push((id, src, item.controller, then.clone()));
                    }
                }
            }
            Flow3::SetDay(day) => self.flow3_set_day(*day),
            Flow3::SwitchDay => self.flow3_set_day(self.day_night.day == Some(false)),
            Flow3::EndTurn => self.flow3_end_turn(item),
            Flow3::TimeTravel { times } => return self.flow3_time_travel(times, item, answer),
            Flow3::Recruit { who } => {
                let Some(p) = self.one_player(who, item) else { return Ok(NodeResult::Done) };
                if self.progress == 0 {
                    self.draw_cards(p, 1);
                    self.progress = 1;
                }
                let hand = self.player(p).hand.clone();
                if hand.is_empty() {
                    return Ok(NodeResult::Done);
                }
                let c = match answer {
                    None => return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(src), purpose: Purpose::Discard, options: hand, min: 1, max: 1 })),
                    Some(Action::PickCards { cards }) if cards.len() == 1 && hand.contains(&cards[0]) => cards[0],
                    Some(a) => return Err(EngineError::Illegal(format!("要弃一张手牌，不能 {a:?}"))),
                };
                let nonland = !self.chars(c).is(crate::card::CardType::Land);
                self.discard_card(p, c);
                if nonland {
                    if let Some(def) = self.token_def(src, crate::card::effects::flow_rare::RECRUIT_SOLDIER) {
                        let k = self.replace_amount(crate::keywords::ReplQuery::Token { player: p, def: &def }, 1);
                        let batch = self.begin_token_batch();
                        for _ in 0..k {
                            if self.create_token(p, def.clone(), false).is_none() { break }
                        }
                        self.end_token_batch(batch);
                    }
                }
            }
            Flow3::Blight { who, amount } => {
                let n = self.amount(amount, item);
                let players = self.who_players(who, item);
                let mut answer = answer;
                while self.progress < players.len() {
                    let p = players[self.progress];
                    let mine: Vec<ObjectId> = self.permanents_of(p).into_iter().filter(|&c| self.is_creature(c)).collect();
                    if !mine.is_empty() && n > 0 {
                        let c = match answer.take() {
                            None => return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(src), purpose: Purpose::ChooseCard, options: mine, min: 1, max: 1 })),
                            Some(Action::PickCards { cards }) if cards.len() == 1 && mine.contains(&cards[0]) => cards[0],
                            Some(a) => return Err(EngineError::Illegal(format!("要选一个生物，不能 {a:?}"))),
                        };
                        self.add_counters(c, CounterKind::M1M1, n);
                    }
                    self.progress += 1;
                }
            }
            Flow3::AddOrRemoveCounter { who, kind, amount, each, remove_if, chooser, remember_removed } => {
                let decide = match remove_if {
                    Some(c) => {
                        let (l, r) = (self.amount(&c.0, item), self.amount(&c.2, item));
                        Some(!c.1.test(l, r))
                    }
                    None => None,
                };
                let chooser = match chooser {
                    Some(w) => self.one_player(w, item),
                    None => None,
                };
                return self.flow3_add_or_remove(who, kind, amount, *each, (decide, chooser, *remember_removed), item, answer);
            }
            Flow3::HealDamage { who } => {
                for id in self.who_objects(who, item) {
                    if self.is_on_battlefield(id) {
                        self.obj_mut(id).damage = 0;
                        self.obj_mut(id).deathtouched = false;
                    }
                }
            }
            Flow3::DrainMana { who, to_you, remember } => {
                let mut drained: Vec<crate::mana::Mana> = Vec::new();
                for p in self.who_players(who, item) {
                    drained.extend(self.player_mut(p).pool.drain());
                }
                if *remember {
                    self.memory_mut(src).stored.insert(crate::card::effects::params::REM_NUMBER.to_string(), drained.len() as i32);
                }
                if *to_you && !drained.is_empty() {
                    // 移到你池里的是这个效果加的（颜色照旧）
                    let you = item.controller;
                    for m in &drained {
                        self.add_mana(you, m.color, 1, Some(src), crate::mana::ManaVia::Effect);
                    }
                    let colors = drained.iter().fold(0u8, |b, m| b | 1 << m.color);
                    self.emit(crate::events::Event::ManaAdded { player: you, colors });
                }
            }
            Flow3::GameDrawn => {
                if self.game_over.is_none() {
                    for p in self.alive() {
                        self.player_mut(p).lost = true;
                        self.emit(crate::events::Event::PlayerLost { player: p });
                    }
                    self.emit(crate::events::Event::GameOver { winners: vec![] });
                    self.game_over = Some(vec![]);
                }
            }
            Flow3::ShuffleGraveyard { who, by_player: true } => {
                // 只排第一位（卡面都是「你的坟场」）；回答里第一张在最上面
                let Some(p) = self.who_players(who, item).into_iter().next() else { return Ok(NodeResult::Done) };
                let cards: Vec<ObjectId> = self.player(p).graveyard.iter().rev().copied().collect();
                if cards.len() < 2 {
                    return Ok(NodeResult::Done);
                }
                let order = match answer {
                    Some(Action::Arrange { mut piles }) if piles.len() == 1 => piles.remove(0),
                    Some(a) => return Err(EngineError::Illegal(format!("要排坟场的顺序，不能 {a:?}"))),
                    None => return Ok(NodeResult::Need(Decision::Arrange { player: p, source: Some(item.source), purpose: Purpose::Rearrange, cards, piles: vec![crate::decision::Pile::Graveyard] })),
                };
                self.player_mut(p).graveyard = order.into_iter().rev().collect();
            }
            Flow3::ShuffleGraveyard { who, .. } => {
                for p in self.who_players(who, item) {
                    let mut g = std::mem::take(&mut self.player_mut(p).graveyard);
                    self.rng.shuffle(&mut g);
                    self.player_mut(p).graveyard = g;
                }
            }
            Flow3::Airbend { who, statics } => {
                let mut moved = false;
                for id in self.who_objects(who, item) {
                    let zone = self.obj(id).zone;
                    if !matches!(zone, Zone::Battlefield | Zone::Stack) {
                        continue;
                    }
                    if zone == Zone::Stack {
                        self.note_spell_lki(id);
                        self.stack.retain(|s| s.card != Some(id));
                    }
                    let token = self.obj(id).token;
                    let Some(new) = self.move_object(id, Zone::Exile, MoveOpts::default()) else { continue };
                    moved = true;
                    if token || self.obj(new).zone != Zone::Exile {
                        continue;
                    }
                    let owner = self.obj(new).owner;
                    self.flow3_make_effect(src, owner, statics.clone(), vec![Target::Object(new)]);
                }
                // 真放逐了东西才算气之弯（701.65b）
                if moved {
                    self.elemental_bend(item.controller, 3);
                }
            }
            Flow3::DigMultiple(d) => return self.flow3_dig_multiple(d, item, answer),
            Flow3::ChooseEvenOdd { who } => {
                let Some(p) = self.one_player(who, item) else { return Ok(NodeResult::Done) };
                match answer {
                    None => return Ok(NodeResult::Need(Decision::PickOptions { player: p, source: Some(src), purpose: Purpose::EvenOdd, options: vec![Opt::Mode(0), Opt::Mode(1)], min: 1, max: 1 })),
                    Some(Action::PickOptions { picks }) => {
                        self.flow3.even_odd.insert(src, picks == [0]);
                        self.refresh();
                    }
                    Some(a) => return Err(EngineError::Illegal(format!("要选奇数还是偶数，不能 {a:?}"))),
                }
            }
            Flow3::ChooseDirection => match answer {
                None => return Ok(NodeResult::Need(Decision::PickOptions { player: item.controller, source: Some(src), purpose: Purpose::Direction, options: vec![Opt::Mode(0), Opt::Mode(1)], min: 1, max: 1 })),
                Some(Action::PickOptions { picks }) => {
                    self.flow3.left.insert(src, picks == [0]);
                }
                Some(a) => return Err(EngineError::Illegal(format!("要选左还是右，不能 {a:?}"))),
            },
            Flow3::ControlVariant { valid, how } if matches!(how, crate::card::effects::flow_rare::ControlHow::YouChooseFromRight | crate::card::effects::flow_rare::ControlHow::EachChoosesFromNext) => {
                use crate::card::effects::flow_rare::ControlHow;
                // 每位牌手（从你开始、按方向）各一次：选出他将得到的那一个；全选完再一起换操控者
                let left = *how == ControlHow::YouChooseFromRight || self.flow3.left.get(&src).copied().unwrap_or(true);
                let you = item.controller;
                let mut order = vec![you];
                while order.len() < self.alive().len() {
                    let last = *order.last().unwrap();
                    let next = if left { self.next_alive_after(last) } else { self.flow3_prev_alive(last) };
                    if order.contains(&next) {
                        break;
                    }
                    order.push(next);
                }
                if self.progress == 0 && answer.is_none() {
                    self.flow3.scratch.clear();
                    self.flow3.groups.clear();
                }
                let mut answer = answer;
                while self.progress < order.len() {
                    let p = order[self.progress];
                    // 他右手边那位（回合顺序的上一位），或选的方向上的下一位
                    let giver = match how {
                        ControlHow::YouChooseFromRight => self.flow3_prev_alive(p),
                        _ if left => self.next_alive_after(p),
                        _ => self.flow3_prev_alive(p),
                    };
                    let chooser = if *how == ControlHow::YouChooseFromRight { you } else { p };
                    let cands: Vec<ObjectId> = self.matching_permanents(valid, item).into_iter().filter(|&c| self.obj(c).controller == giver && giver != p).collect();
                    if !cands.is_empty() {
                        let pick = match answer.take() {
                            Some(Action::PickCards { cards }) if cards.len() == 1 && cands.contains(&cards[0]) => cards[0],
                            Some(a) => return Err(EngineError::Illegal(format!("要选一个永久物，不能 {a:?}"))),
                            None if cands.len() == 1 => cands[0],
                            None => return Ok(NodeResult::Need(Decision::PickCards { player: chooser, source: Some(src), purpose: Purpose::ChooseCard, options: cands, min: 1, max: 1 })),
                        };
                        self.flow3.scratch.push(pick);
                        self.flow3.groups.push(p.index());
                    }
                    self.progress += 1;
                }
                let plan: Vec<(ObjectId, PlayerId)> = self.flow3.scratch.iter().copied().zip(self.flow3.groups.iter().map(|&i| PlayerId(i as u8))).collect();
                for (c, to) in plan {
                    if self.is_on_battlefield(c) && self.obj(c).controller != to {
                        let timestamp = self.next_timestamp();
                        self.fx.control.push(crate::effects::objects::ControlFx { source: self.resolving_source(), timestamp, target: c, controller: to, until: vec![], check: None });
                    }
                }
                self.flow3.scratch.clear();
                self.flow3.groups.clear();
                self.refresh();
            }
            Flow3::ControlVariant { valid, how } => {
                use crate::card::effects::flow_rare::ControlHow;
                let cards = self.matching_permanents(valid, item);
                let players = self.alive();
                let left = self.flow3.left.get(&src).copied();
                let mut plan: Vec<(ObjectId, PlayerId)> = Vec::new();
                for c in cards {
                    let to = match how {
                        ControlHow::Owner => self.obj(c).owner,
                        ControlHow::Random => players[self.rng.below(players.len() as u64) as usize],
                        ControlHow::NextInDirection => {
                            let Some(l) = left else { continue };
                            // 往左传：每位牌手得到按那个方向在他之前那位的永久物
                            let ctl = self.obj(c).controller;
                            if l { self.next_alive_after(ctl) } else { self.flow3_prev_alive(ctl) }
                        }
                        // 上面那一支管
                        ControlHow::YouChooseFromRight | ControlHow::EachChoosesFromNext => continue,
                    };
                    plan.push((c, to));
                }
                for (c, to) in plan {
                    if self.is_on_battlefield(c) && self.obj(c).controller != to {
                        let timestamp = self.next_timestamp();
                        self.fx.control.push(crate::effects::objects::ControlFx { source: self.resolving_source(), timestamp, target: c, controller: to, until: vec![], check: None });
                    }
                }
                self.refresh();
            }
            Flow3::BecomesBlocked { who } => {
                for a in self.who_objects(who, item) {
                    if let Some(c) = self.combat.as_mut() {
                        if c.attackers.iter().any(|(x, _)| *x == a) && !c.blocked.contains(&a) {
                            c.blocked.push(a);
                        }
                    }
                }
            }
            Flow3::UnlockDoor { rooms, choices, toggle } => {
                let is_room = |g: &Game, r: ObjectId| g.is_on_battlefield(r) && g.chars(r).types.has_subtype("Room");
                let cands: Vec<ObjectId> = match (rooms, choices) {
                    (Some(w), _) => self.who_objects(w, item).into_iter().filter(|&r| is_room(self, r)).collect(),
                    (None, Some(v)) => self.matching_permanents(v, item).into_iter().filter(|&r| is_room(self, r)).collect(),
                    (None, None) => vec![],
                };
                // 锁或开：选哪扇门都行，锁着的打开、开着的锁上
                if *toggle {
                    let Some(&room) = cands.first() else { return Ok(NodeResult::Done) };
                    let door = match answer {
                        None => return Ok(NodeResult::Need(Decision::PickOptions { player: item.controller, source: Some(room), purpose: Purpose::UnlockDoor, options: vec![Opt::Mode(0), Opt::Mode(1)], min: 1, max: 1 })),
                        Some(Action::PickOptions { picks }) if picks.len() == 1 && picks[0] < 2 => picks[0],
                        Some(a) => return Err(EngineError::Illegal(format!("要选哪扇门，不能 {a:?}"))),
                    };
                    if self.obj(room).form.unlocked[door] {
                        // 锁上：这扇门的特征与异能跟着没了（709.5）
                        let mut doors = self.obj(room).form.unlocked;
                        doors[door] = false;
                        self.set_doors(room, doors);
                    } else {
                        self.unlock_door(room, door);
                    }
                    return Ok(NodeResult::Done);
                }
                let cands: Vec<ObjectId> = cands.into_iter().filter(|&r| !self.obj(r).form.unlocked.iter().all(|&u| u)).collect();
                let mut answer = answer;
                // progress 0：选房间；之后 scratch 里是选好的房间
                if self.progress == 0 {
                    let room = match (cands.len(), answer.take()) {
                        (0, _) => return Ok(NodeResult::Done),
                        (1, a) => {
                            answer = a;
                            cands[0]
                        }
                        (_, None) => return Ok(NodeResult::Need(Decision::PickCards { player: item.controller, source: Some(src), purpose: Purpose::ChooseCard, options: cands, min: 1, max: 1 })),
                        (_, Some(Action::PickCards { cards })) if cards.len() == 1 && cands.contains(&cards[0]) => cards[0],
                        (_, Some(a)) => return Err(EngineError::Illegal(format!("要选一个房间，不能 {a:?}"))),
                    };
                    self.flow3.scratch = vec![room];
                    self.progress = 1;
                }
                let Some(&room) = self.flow3.scratch.first() else { return Ok(NodeResult::Done) };
                let locked: Vec<usize> = (0..2).filter(|&d| !self.obj(room).form.unlocked[d]).collect();
                let door = match (locked.len(), answer) {
                    (0, _) => return Ok(NodeResult::Done),
                    (1, _) => locked[0],
                    (_, None) => return Ok(NodeResult::Need(Decision::PickOptions { player: item.controller, source: Some(room), purpose: Purpose::UnlockDoor, options: locked.iter().map(|&d| Opt::Mode(d)).collect(), min: 1, max: 1 })),
                    (_, Some(Action::PickOptions { picks })) if picks.len() == 1 && picks[0] < locked.len() => locked[picks[0]],
                    (_, Some(a)) => return Err(EngineError::Illegal(format!("要选开哪扇门，不能 {a:?}"))),
                };
                self.flow3.scratch.clear();
                self.unlock_door(room, door);
            }
            Flow3::AssignGroup { players, choices } => {
                let ps = self.who_players(players, item);
                if self.progress == 0 {
                    self.flow3.groups.clear();
                }
                let mut answer = answer;
                while self.progress < ps.len() {
                    let g = match answer.take() {
                        None => return Ok(NodeResult::Need(Decision::PickOptions { player: item.controller, source: Some(src), purpose: Purpose::AssignGroup, options: (0..choices.len()).map(Opt::Mode).collect(), min: 1, max: 1 })),
                        Some(Action::PickOptions { picks }) if picks.len() == 1 && picks[0] < choices.len() => picks[0],
                        Some(a) => return Err(EngineError::Illegal(format!("要为这位牌手选一组，不能 {a:?}"))),
                    };
                    self.flow3.groups.push(g);
                    self.progress += 1;
                }
                let groups = std::mem::take(&mut self.flow3.groups);
                let mut nodes = Vec::new();
                for (i, body) in choices.iter().enumerate() {
                    let members: Vec<Target> = ps.iter().zip(&groups).filter(|(_, g)| **g == i).map(|(p, _)| Target::Player(*p)).collect();
                    if members.is_empty() {
                        continue;
                    }
                    // 这一组的人记为「记住的牌手」，做完清掉
                    nodes.push(crate::card::ability::Node { effect: crate::card::effects::misc::tail(crate::card::effects::misc::TailEffect::SetRemembered(members)), condition: None, optional: false });
                    nodes.extend(body.iter().cloned());
                    nodes.push(crate::card::effects::flow::flow_node(crate::card::effects::flow::FlowEffect::Cleanup(crate::card::effects::flow::CleanupOp { remembered: true, ..Default::default() })));
                }
                self.splice(item, nodes);
            }
            Flow3::Balance { valid } => {
                let ps = self.apnap();
                let owned = |g: &Game, p: PlayerId| -> Vec<ObjectId> {
                    match valid {
                        Some(v) => g.permanents_of(p).into_iter().filter(|&c| g.card_matches(v, c, src, item.controller)).collect(),
                        None => g.player(p).hand.clone(),
                    }
                };
                let least = ps.iter().map(|&p| owned(self, p).len()).min().unwrap_or(0);
                let mut answer = answer;
                while self.progress < ps.len() {
                    let p = ps[self.progress];
                    let mine = owned(self, p);
                    let excess = mine.len().saturating_sub(least);
                    if excess > 0 {
                        let purpose = if valid.is_some() { Purpose::Sacrifice } else { Purpose::Discard };
                        let picked = match answer.take() {
                            None => return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(src), purpose, options: mine, min: excess, max: excess })),
                            Some(Action::PickCards { cards }) if cards.len() == excess && cards.iter().all(|c| mine.contains(c)) => cards,
                            Some(a) => return Err(EngineError::Illegal(format!("要选 {excess} 张，不能 {a:?}"))),
                        };
                        for c in picked {
                            if valid.is_some() {
                                self.sacrifice(c);
                            } else {
                                self.discard_card(p, c);
                            }
                        }
                    }
                    self.progress += 1;
                }
            }
            Flow3::ExchangeLifeWithPt { who, toughness } => {
                if !self.is_on_battlefield(src) || !self.is_creature(src) {
                    return Ok(NodeResult::Done);
                }
                let Some(p) = self.one_player(who, item) else { return Ok(NodeResult::Done) };
                let c = self.chars(src);
                let stat = if *toughness { c.toughness } else { c.power }.unwrap_or(0);
                let life = self.player(p).life;
                self.flow3_set_life(p, stat);
                let timestamp = self.next_timestamp();
                let m = if *toughness { crate::card::Mod::SetToughness(crate::card::Amount::Fixed(life)) } else { crate::card::Mod::SetPower(crate::card::Amount::Fixed(life)) };
                self.effects.push(crate::state::ContinuousEffect { source: self.resolving_source(), timestamp, affected: vec![src], mods: vec![m], until_end_of_turn: false });
                self.refresh();
            }
            Flow3::TapOrUntapAll { player, valid } => {
                let owners: Option<Vec<PlayerId>> = player.as_ref().map(|w| self.who_players(w, item));
                let cards: Vec<ObjectId> = self.matching_permanents(valid, item).into_iter().filter(|&c| owners.as_ref().map_or(true, |o| o.contains(&self.obj(c).controller))).collect();
                let tap = match answer {
                    None => return Ok(NodeResult::Need(Decision::PickOptions { player: item.controller, source: Some(src), purpose: Purpose::TapOrUntap, options: vec![Opt::Mode(0), Opt::Mode(1)], min: 1, max: 1 })),
                    Some(Action::PickOptions { picks }) => picks == [0],
                    Some(a) => return Err(EngineError::Illegal(format!("要选横置还是重置，不能 {a:?}"))),
                };
                for c in cards {
                    if tap {
                        self.tap(c);
                    } else {
                        self.untap(c);
                    }
                }
            }
            Flow3::ChooseEach { spec, types, labels, chosen_types } => return self.flow3_choose_each(spec, types, labels, chosen_types, item, answer),
            Flow3::ForgetImprintedAfter(f) => {
                let r = self.exec_flow(f, item, answer)?;
                if matches!(r, NodeResult::Done) {
                    let imp: Vec<Target> = self.memory(src).map(|m| m.imprinted.iter().map(|&o| Target::Object(o)).collect()).unwrap_or_default();
                    self.memory_mut(src).remembered.retain(|t| !imp.contains(t));
                }
                return Ok(r);
            }
            Flow3::ForgetThen(f) => {
                let r = self.exec_flow(f, item, answer)?;
                if matches!(r, NodeResult::Done) {
                    let chosen: Vec<Target> = self.memory(src).map(|m| m.chosen_cards.iter().copied().map(Target::Object).collect()).unwrap_or_default();
                    self.memory_mut(src).remembered = chosen;
                }
                return Ok(r);
            }
            Flow3::Dice { roller, sides, amount, modifier, more } => {
                let Some(p) = self.one_player(roller, item) else { return Ok(NodeResult::Done) };
                // 重掷存着的结果：选任意几个重掷
                if more.reroll {
                    let mut kept = self.flow3.stored_rolls.get(&src).cloned().unwrap_or_default();
                    let picks = match answer {
                        _ if kept.is_empty() => vec![],
                        Some(Action::PickOptions { picks }) if picks.iter().all(|&i| i < kept.len()) => picks,
                        Some(a) => return Err(EngineError::Illegal(format!("要选重掷哪几个，不能 {a:?}"))),
                        None => {
                            let options = kept.iter().map(|&r| Opt::Mode(r.max(0) as usize)).collect();
                            return Ok(NodeResult::Need(Decision::PickOptions { player: p, source: Some(src), purpose: Purpose::DiceResult, options, min: 0, max: kept.len() }));
                        }
                    };
                    let mut picks = picks;
                    picks.sort();
                    picks.dedup();
                    // 重掷的骰也能改点（keywords/dice_modify.rs，事件中途提问）
                    let rolled: Vec<i32> = picks.iter().map(|_| self.rng.below((*sides).max(1) as u64) as i32 + 1).collect();
                    let rolled = self.modify_rolls_now(p, *sides, rolled);
                    for (i, r) in picks.into_iter().zip(rolled) {
                        kept[i] = r;
                    }
                    self.flow3.stored_rolls.insert(src, kept);
                    self.refresh();
                    return Ok(NodeResult::Done);
                }
                // 掷骰后改点（keywords/dice_modify.rs）：改点问到一半时答案归它；改完了再问选哪个结果
                let mut answer = answer;
                if answer.is_none() || self.kw.die_mod.as_ref().is_some_and(|r| r.src() == src) {
                    let n = self.amount(amount, item).max(0);
                    let sides = *sides;
                    let roll = |g: &mut Game| (0..n).map(|_| g.rng.below(sides.max(1) as u64) as i32 + 1).collect();
                    let rolled = match self.roll_with_modifiers(p, src, sides, roll, answer.take())? {
                        Ok(r) => r,
                        Err(d) => return Ok(NodeResult::Need(d)),
                    };
                    let add = modifier.as_ref().map_or(0, |m| self.amount(m, item));
                    self.flow3.rolls = rolled.into_iter().map(|r| r + add).collect();
                }
                let rolls = self.flow3.rolls.clone();
                let chosen = match (&more.chosen, answer) {
                    (None, _) => None,
                    (Some(_), _) if rolls.is_empty() => None,
                    (Some(_), None) if rolls.len() > 1 => {
                        return Ok(NodeResult::Need(Decision::PickOptions { player: p, source: Some(src), purpose: Purpose::DiceResult, options: rolls.iter().map(|&r| Opt::Mode(r.max(0) as usize)).collect(), min: 1, max: 1 }));
                    }
                    (Some(_), None) => Some(0),
                    (Some(_), Some(Action::PickOptions { picks })) if picks.len() == 1 && picks[0] < rolls.len() => Some(picks[0]),
                    (Some(_), Some(a)) => return Err(EngineError::Illegal(format!("要选一个结果，不能 {a:?}"))),
                };
                let m = self.memory_mut(src);
                if let (Some(name), Some(i)) = (&more.chosen, chosen) {
                    m.stored.insert(name.clone(), rolls[i]);
                    if let Some(o) = &more.other {
                        let rest: i32 = rolls.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, r)| *r).sum();
                        m.stored.insert(o.clone(), rest);
                    }
                }
                if more.even_odd {
                    let even = rolls.iter().filter(|r| *r % 2 == 0).count() as i32;
                    m.stored.insert("EvenResults".into(), even);
                    m.stored.insert("OddResults".into(), rolls.len() as i32 - even);
                }
                let mut u = rolls.clone();
                u.sort();
                u.dedup();
                if more.different {
                    m.stored.insert("DifferentResults".into(), u.len() as i32);
                }
                if more.doubles {
                    m.stored.insert("Doubles".into(), i32::from(u.len() < rolls.len()));
                }
                if more.max_rolls {
                    m.stored.insert("MaxRolls".into(), rolls.iter().filter(|&&r| r == *sides).count() as i32);
                }
                if more.store_results {
                    self.flow3.stored_rolls.insert(src, rolls);
                    self.refresh();
                }
            }
            Flow3::ChooseSector => {
                let who = self.obj(src).controller;
                let pick = match answer {
                    None => return Ok(NodeResult::Need(crate::keywords::sectors::sector_question(who, src))),
                    Some(Action::PickOptions { picks }) if picks.len() == 1 && picks[0] < 3 => picks[0] as u8,
                    Some(a) => return Err(EngineError::Illegal(format!("要选一个扇区，不能 {a:?}"))),
                };
                self.obj_mut(src).ext.chosen_sector = Some(pick);
            }
            Flow3::SetChosenMode(name) => {
                self.flow3.chosen_mode.insert(src, name.clone());
                self.refresh();
            }
            Flow3::Unattach { who } => {
                for id in self.who_objects(who, item) {
                    if self.is_on_battlefield(id) && self.obj(id).attached_to.is_some() {
                        self.obj_mut(id).attached_to = None;
                    }
                }
                self.refresh();
            }
        }
        Ok(NodeResult::Done)
    }

    /// 生命设为某值＝得到或失去差额（119.5）。
    pub(crate) fn flow3_set_life(&mut self, p: PlayerId, to: i32) {
        let d = to - self.player(p).life;
        if d > 0 {
            self.gain_life(p, d);
        } else {
            self.lose_life(p, -d);
        }
    }

    fn endure_spirit(&mut self, src: ObjectId, owner: PlayerId, n: i32) {
        let Some(def) = self.token_def(src, ENDURE_SPIRIT) else { return };
        let def = Arc::new(CardDef { pt: Some((n, n)), ..(*def).clone() });
        let k = self.replace_amount(crate::keywords::ReplQuery::Token { player: owner, def: &def }, 1);
        let batch = self.begin_token_batch();
        for _ in 0..k {
            if self.create_token(owner, def.clone(), false).is_none() { break }
        }
        self.end_token_batch(batch);
    }

    /// 回合开始时，要跳过回合的牌手跳过（每跳一个少记一个）。
    pub(crate) fn flow3_skip_turn(&mut self, mut next: PlayerId) -> PlayerId {
        // 最多绕一圈：全员都要跳过时也要有人来进行这个回合
        // 回合顺序反过来了：本该轮到下家的改成上家
        // 静态能力倒转回合顺序（Topsy Turvy）与效果倒转（Aeon Engine）两次就正回来
        let reversed = self.flow3.reversed != self.stx_statics().iter().any(|(_, st)| matches!(st, crate::card::statics::restrictions::StxStatic::TurnReversed));
        if reversed && next == self.next_alive_after(self.active) && next != self.active {
            next = self.flow3_prev_alive(self.active);
        }
        for _ in 0..self.players.len() * 4 {
            match self.flow3.skip_turns.get_mut(&next) {
                Some(n) if *n > 0 => {
                    *n -= 1;
                    next = if reversed { self.flow3_prev_alive(next) } else { self.next_alive_after(next) };
                }
                _ => break,
            }
        }
        next
    }

    /// 步骤开始时这一块的回合动作。辐射：第一个主阶段开始时，有辐射指示物的主动牌手磨那么多张，
    /// 每磨到一张非地牌就失去 1 点生命并移去一个辐射指示物。
    /// 辐射是触发式异能：这里只把触发排上，结算在 [`Game::flow3_radiation`]。
    pub(crate) fn flow3_step_actions(&mut self, step: Step) {
        self.flow3_timed_due(step);
        // 「在他的下一个回合里……」：他的回合一开始就生效（不上堆叠）
        if step == Step::Untap && !self.flow3.next_turn.is_empty() {
            let (active, turn) = (self.active, self.turn);
            let (due, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut self.flow3.next_turn).into_iter().partition(|e| e.0 == active && turn > e.4);
            self.flow3.next_turn = keep;
            for (p, source, controller, body, _) in due {
                let item = StackItem { card: None, source, controller, ability: Some(Arc::new(crate::card::Ability::default())), targets: vec![], x: 0, kicked: false, ctx: crate::state::TriggerCtx::default(), optional: false };
                self.splice(&item, vec![crate::card::effects::flow::flow_node(crate::card::effects::flow::FlowEffect::Iterate { t: Target::Player(p), imprint: false, body, ask: None })]);
            }
        }
        if step == Step::Cleanup {
            self.text_end_of_turn();
        }
        if step != Step::Main1 {
            return;
        }
        let p = self.active;
        if self.player_counter(p, &CounterKind::Named(RAD.into())) <= 0 {
            return;
        }
        // 辐射是触发式异能（725.1），没有来源：借他的一个永久物（没有就借他的任意一张牌）露面，同君主的做法
        let source = self.battlefield.iter().copied().find(|&c| self.obj(c).controller == p).or_else(|| self.objects.iter().find(|o| o.owner == p).map(|o| o.id));
        let Some(source) = source else { return };
        let ability = crate::card::Ability { slots: vec![], nodes: vec![crate::card::ability::Node { effect: crate::card::Effect::Keyword(crate::card::keyword::additions::KwEffect::Radiation), condition: None, optional: false }], modes: None };
        self.pending_triggers.push(crate::state::PendingTrigger { source, controller: p, ability: Arc::new(ability), optional: false, ctx: crate::state::TriggerCtx::default() });
    }

    /// 辐射触发的结算：磨那么多张，每磨到一张非地牌失去 1 点生命并移去一个辐射指示物。
    pub(crate) fn flow3_radiation(&mut self, p: PlayerId) {
        let kind = CounterKind::Named(RAD.into());
        let n = self.player_counter(p, &kind);
        if n <= 0 {
            return;
        }
        let top: Vec<ObjectId> = self.player(p).library.iter().rev().take(n as usize).copied().collect();
        let mut nonland = 0;
        for c in top {
            if !self.chars(c).is(crate::card::CardType::Land) {
                nonland += 1;
            }
            self.move_object(c, Zone::Graveyard, MoveOpts::default());
        }
        if nonland > 0 {
            // 「辐射改为得到生命」（crate::statics）
            if self.stx_gain_life_radiation(p) {
                self.gain_life(p, nonland);
            } else {
                self.lose_life(p, nonland);
            }
            let left = (self.player_counter(p, &kind) - nonland).max(0);
            self.player_mut(p).counters.insert(kind, left);
        }
    }
}

impl Game {
    /// 「选一个本回合／本盘还没选过的模式」：去掉这个来源选过的。
    pub(crate) fn flow3_mode_filter(&self, m: &crate::card::ability::Modes, src: ObjectId, allowed: Vec<usize>) -> Vec<usize> {
        use crate::card::effects::flow_rare::ModeLimit;
        let Some(limit) = m.ext.as_ref().and_then(|r| r.limit) else { return allowed };
        let past = self.flow3.chosen_modes.get(&src);
        // 上一次战斗：本回合之前最近一个选过模式的回合
        let last = past.and_then(|v| v.iter().map(|(t, _)| *t).filter(|&t| t < self.turn).max());
        let used: Vec<usize> = past
            .map(|v| {
                v.iter()
                    .filter(|(t, _)| match limit {
                        ModeLimit::ThisGame => true,
                        ModeLimit::ThisTurn => *t == self.turn,
                        ModeLimit::YourLastCombat => Some(*t) == last,
                    })
                    .map(|(_, i)| *i)
                    .collect()
            })
            .unwrap_or_default();
        allowed.into_iter().filter(|i| !used.contains(i)).collect()
    }

    /// 随机选模式的：按最少要选的个数从能选的里随机挑。
    pub(crate) fn flow3_random_modes(&mut self, m: &crate::card::ability::Modes, allowed: &[usize], source: ObjectId, you: PlayerId) -> Option<Vec<usize>> {
        let r = m.ext.as_ref().filter(|r| r.random)?;
        if let Some(c) = &r.random_if {
            if !self.condition_at(c, source, you, false, 0, &crate::state::TriggerCtx::default()) {
                return None;
            }
        }
        let mut pool = allowed.to_vec();
        let n = (m.min.max(1) as usize).min(pool.len());
        let mut out = Vec::new();
        for _ in 0..n {
            let i = self.rng.below(pool.len() as u64) as usize;
            out.push(pool.remove(i));
        }
        Some(out)
    }

    /// 记下这个来源选了哪些模式。
    pub(crate) fn flow3_note_modes(&mut self, src: ObjectId, chosen: &[usize]) {
        let turn = self.turn;
        let v = self.flow3.chosen_modes.entry(src).or_default();
        v.extend(chosen.iter().map(|&i| (turn, i)));
    }
}

impl Game {
    /// RepeatEach 从某人开始：牌手的顺序按座次转到那个人打头。
    pub(crate) fn flow3_repeat_start(&self, order: Option<&crate::card::effects::flow_rare::RepeatOrder>, list: Vec<Target>, item: &StackItem) -> Vec<Target> {
        use crate::card::effects::flow_rare::StartAt;
        let Some(start) = order.and_then(|o| o.start) else { return list };
        let first = match start {
            StartAt::You => item.controller,
            StartAt::Opponent => {
                let n = self.players.len();
                match (1..n).map(|k| crate::ids::PlayerId(((item.controller.index() + k) % n) as u8)).find(|p| self.opponents(item.controller).contains(p)) {
                    Some(p) => p,
                    None => return list,
                }
            }
        };
        // 按座次从那人起（crate::order 的 APNAP 做法）
        let seats = self.apnap_from(first);
        let key = |t: &Target| match t {
            Target::Player(p) => seats.iter().position(|q| q == p).unwrap_or(seats.len()),
            Target::Object(_) => seats.len(),
        };
        let mut out = list;
        out.sort_by_key(key);
        out
    }

    /// 由人排顺序的 RepeatEach：先排好先后再逐个做（effects::flow3 的 OrderedRepeat）。
    /// 每一轮都问要不要做的（按牌手重复、可选）不走这里。
    pub(crate) fn flow3_repeat_ordered(&self, order: Option<&crate::card::effects::flow_rare::RepeatOrder>, list: &[Target], body: &[crate::card::ability::Node], imprint: bool, optional_each: bool, item: &StackItem) -> Option<crate::card::ability::Node> {
        let w = order?.chooser.as_ref()?;
        if optional_each || list.len() < 2 || list.iter().any(|t| matches!(t, Target::Player(_))) {
            return None;
        }
        let chooser = self.first_player(w, item).unwrap_or(item.controller);
        Some(crate::card::effects::flow::flow_node(crate::card::effects::flow::FlowEffect::X(Box::new(Flow3::OrderedRepeat { chooser, rest: list.to_vec(), body: body.to_vec(), imprint }))))
    }
}

impl Game {
    /// 从牌库顶一张张亮，直到亮出若干张符合的（或总法术力值够了、亮满上限）。
    /// 找到的去一处，其余亮出的去另一处。每位点名的牌手各做一遍；「你可以」放找到的牌时只问第一位的（progress 记着问过了）。
    pub(crate) fn flow3_dig_until(&mut self, spec: &crate::card::effects::flow::DigUntilSpec, item: &StackItem, answer: Option<Action>) -> Res {
        let src = item.source;
        let you = item.controller;
        let m = &spec.more;
        let players = self.who_players(&spec.who, item);
        let want = self.amount(&spec.amount, item).max(0) as usize;
        if want == 0 && m.min_total_cmc.is_none() {
            return Ok(NodeResult::Done);
        }
        let max_rev = m.max_revealed.as_ref().map(|a| self.amount(a, item).max(0) as usize);
        let min_cmc = m.min_total_cmc.as_ref().map(|a| self.amount(a, item));
        let mut answer = answer;
        // 上一位亮出的牌放进牌库后在等排先后
        if let Some((q, cards)) = self.flow3.dig_order.take() {
            if let crate::order::LibraryOrder::Ask(d) = self.order_library_spot(q, q, src, cards.clone(), answer.take())? {
                self.flow3.dig_order = Some((q, cards));
                return Ok(NodeResult::Need(d));
            }
        }
        while self.progress < players.len() {
            let p = players[self.progress];
            let mut found = Vec::new();
            let mut revealed = Vec::new();
            // 亮出次序（找到的混在里面）：没写 FoundDestination$ 时按这个次序一起走
            let mut seq = Vec::new();
            let mut left_cmc = min_cmc;
            for &c in self.player(p).library.iter().rev() {
                if max_rev.is_some_and(|n| found.len() + revealed.len() >= n) {
                    break;
                }
                if let Some(rest) = left_cmc.as_mut() {
                    // 没写 FoundDestination$ 时按亮出次序搬（mixed），这里也要记进次序，否则一张都不动
                    seq.push(c);
                    revealed.push(c);
                    *rest -= self.mana_value_of(c) as i32;
                    if *rest <= 0 {
                        break;
                    }
                    continue;
                }
                seq.push(c);
                if self.card_matches(&spec.valid, c, src, you) {
                    found.push(c);
                    if found.len() >= want {
                        break;
                    }
                } else {
                    revealed.push(c);
                }
            }
            // 「你可以把它放到……」：不放就跟其余亮出的一起走（或去另写的地方）
            let mut declined = Vec::new();
            if m.optional_found && !found.is_empty() {
                match answer.take() {
                    None => return Ok(NodeResult::Need(Decision::yes_no(p, src))),
                    Some(Action::PickOptions { picks }) if picks == [0] => {}
                    Some(Action::PickOptions { .. }) => declined = std::mem::take(&mut found),
                    Some(a) => return Err(EngineError::Illegal(format!("要回答是否放置，不能 {a:?}"))),
                }
            }
            let mut shown = revealed.clone();
            shown.extend(found.iter().copied());
            shown.extend(declined.iter().copied());
            self.emit(crate::events::Event::Revealed { player: p, cards: shown });
            if m.forget_other && !found.is_empty() {
                self.memory_mut(src).remembered.clear();
            }
            let mut found_new = Vec::new();
            let mixed = m.found_with_revealed && !m.no_move_found && !m.optional_found;
            if mixed {
                revealed = seq.clone();
            } else if !m.no_move_found {
                let controller = if spec.found_to == Zone::Battlefield { Some(if m.gain_control { you } else { p }) } else { None };
                for c in found.iter().copied() {
                    let opts = MoveOpts { controller, tapped: spec.found_tapped, bottom: m.found_bottom, ..MoveOpts::default() };
                    if let Some(n) = self.move_object(c, spec.found_to, opts) {
                        found_new.push(n);
                        if let Some(how) = &m.attacking {
                            self.tail_join_attack(n, how, item);
                        }
                        // 结附到点名的那个（还在战场、结附得上才行）
                        if let Some(t) = m.attach_to.as_ref().and_then(|w| self.who_objects(w, item).into_iter().find(|&t| self.is_on_battlefield(t))) {
                            if self.is_on_battlefield(n) && self.fxp_can_attach(n, t) {
                                self.fxp_attach(n, t);
                            }
                        }
                    }
                }
            } else {
                found_new = found.clone();
            }
            if let Some(z) = m.optional_else {
                for c in std::mem::take(&mut declined) {
                    self.move_object(c, z, MoveOpts::default());
                }
            }
            revealed.extend(declined);
            if spec.revealed_random {
                self.rng.shuffle(&mut revealed);
            }
            // 没找到够数：亮出的改去另一处
            let (rev_to, rev_bottom) = match m.none_found_to {
                Some(z) if (if mixed { found.len() } else { found_new.len() }) < want => z,
                _ => (spec.revealed_to, spec.revealed_bottom),
            };
            let mut revealed_new = Vec::new();
            if m.no_move_revealed {
                revealed_new = revealed.clone();
            } else {
                for c in revealed {
                    if let Some(n) = self.move_object(c, rev_to, MoveOpts { bottom: rev_bottom, ..MoveOpts::default() }) {
                        revealed_new.push(n);
                        if mixed && found.contains(&c) {
                            found_new.push(n);
                        }
                    }
                }
            }
            if mixed && m.no_move_revealed {
                found_new = found.clone();
            }
            let shuffled = spec.shuffle && !(m.shuffle_if_none && !found_new.is_empty());
            if shuffled {
                self.shuffle_library(p);
                self.emit(crate::events::Event::Shuffled { player: p });
            }
            // 亮出的放进牌库顶／底「以任意顺序」：由这位牌手排（随机顺序、随后洗牌的不用排）
            let to_order: Vec<ObjectId> = if rev_to == Zone::Library && !m.no_move_revealed && !spec.revealed_random && !shuffled {
                revealed_new.iter().copied().filter(|&c| self.obj(c).zone == Zone::Library && self.obj(c).owner == p).collect()
            } else {
                Vec::new()
            };
            if let Some(s) = spec.remember_found {
                self.store_objects(src, s, &found_new);
            }
            if m.imprint_found {
                self.imprint(src, found_new.iter().copied());
            }
            if spec.remember_revealed {
                self.remember(src, revealed_new.iter().copied().map(Target::Object));
            }
            if m.imprint_revealed {
                self.imprint(src, revealed_new.iter().copied());
            }
            self.progress += 1;
            if let crate::order::LibraryOrder::Ask(mut d) = self.order_library_spot(p, p, src, to_order.clone(), None)? {
                // 整副亮完时顶底分不出，按效果写的那头标
                if let Decision::Arrange { piles, .. } = &mut d {
                    *piles = vec![if rev_bottom { crate::decision::Pile::LibraryBottom } else { crate::decision::Pile::LibraryTop }];
                }
                self.flow3.dig_order = Some((p, to_order));
                return Ok(NodeResult::Need(d));
            }
        }
        Ok(NodeResult::Done)
    }
}

impl Game {
    /// 到了登记的时间点：处理变成触发（下次有人拿优先权前放上堆叠）。
    /// 登记之后的第一个这种时间点才算；「你的」还要是登记者的回合。
    fn flow3_timed_due(&mut self, step: Step) {
        use crate::card::effects::flow_rare::EotAt;
        use crate::card::effects::variants::EotAction;
        if self.flow3.timed.is_empty() {
            return;
        }
        let at = match step {
            Step::EndCombat => EotAt::EndCombat,
            Step::Upkeep => EotAt::Upkeep,
            Step::End => EotAt::EndStep,
            _ => return,
        };
        let (turn, active) = (self.turn, self.active);
        let (due, keep): (Vec<Timed>, Vec<Timed>) = std::mem::take(&mut self.flow3.timed).into_iter().partition(|t| {
            t.when.at == at && (!t.when.your || t.owner == active) && (t.turn < turn || t.step < step)
        });
        self.flow3.timed = keep;
        for t in due {
            if !self.is_on_battlefield(t.card) {
                continue;
            }
            let me = crate::card::Who::Defined(crate::card::Defined::Itself);
            let effect = match t.action {
                EotAction::Exile => crate::card::Effect::Move { who: me, origin: Some(vec![Zone::Battlefield]), to: Zone::Exile, tapped: false, bottom: false, shuffle: false },
                EotAction::ReturnToHand => crate::card::Effect::Move { who: me, origin: Some(vec![Zone::Battlefield]), to: Zone::Hand, tapped: false, bottom: false, shuffle: false },
                EotAction::ShuffleIntoLibrary => crate::card::Effect::Move { who: me, origin: Some(vec![Zone::Battlefield]), to: Zone::Library, tapped: false, bottom: false, shuffle: true },
                EotAction::Destroy => crate::card::Effect::Destroy { who: me },
                EotAction::Sacrifice => crate::card::Effect::Sacrifice { valid: crate::card::ValidExpr::self_only(), amount: crate::card::Amount::Fixed(1), who: crate::card::Who::Defined(crate::card::Defined::You) },
            };
            let ability = crate::card::Ability { slots: vec![], nodes: vec![crate::card::ability::Node { effect, condition: None, optional: false }], modes: None };
            let controller = self.obj(t.card).controller;
            self.pending_triggers.push(crate::state::PendingTrigger { source: t.card, controller, ability: Arc::new(ability), optional: false, ctx: crate::state::TriggerCtx::default() });
        }
    }
}

impl Game {
    /// 「接下来 n 点将对它造成的伤害改为对……造成」（ReplaceSplitDamage）：转走的部分对新对象造成，
    /// 返回还要照常造成的伤害。护盾用完了效果对象就结束。
    pub(crate) fn flow3_split_damage(&mut self, source: ObjectId, target: Target, amount: i32, combat: bool) -> i32 {
        use crate::card::{ReplAction, ReplEvent};
        let mut found = None;
        'outer: for src in self.ability_sources() {
            if self.chars(src).abilities_removed {
                continue;
            }
            let o = self.obj(src);
            for (i, r) in self.repls(src).iter().enumerate() {
                let (ReplEvent::DamageDone { source: vs, target: vt, combat: c }, ReplAction::SplitRedirect(sp)) = (&r.event, &r.action) else { continue };
                if self.replacing.contains(&(src, i)) || !r.zones.contains(&o.zone) {
                    continue;
                }
                let ctl = o.controller;
                let hit = c.map_or(true, |c| c == combat)
                    && vs.as_ref().map_or(true, |v| self.card_matches(v, source, src, ctl))
                    && vt.as_ref().map_or(true, |v| self.target_matches(v, target, src, ctl))
                    && r.condition.as_ref().map_or(true, |cd| self.condition_at(cd, src, ctl, o.kicked, o.x, &crate::state::TriggerCtx::default()));
                if hit {
                    found = Some((src, i, ctl, sp.clone()));
                    break 'outer;
                }
            }
        }
        let Some((src, i, ctl, sp)) = found else { return amount };
        let ctx = crate::state::TriggerCtx { card: Some(source), target: Some(target), amount, ..crate::state::TriggerCtx::default() };
        let left = match self.flow3.split_left.get(&(src, i)) {
            Some(&n) => n,
            None => self.eval_amount(&sp.shield, src, ctl, self.obj(src).x, &ctx),
        };
        let Some(new) = self.who_at(&sp.to, src, ctl, self.obj(src).x, &ctx).into_iter().next() else { return amount };
        if left <= 0 || new == target {
            return amount;
        }
        let n = amount.min(left);
        self.flow3.split_left.insert((src, i), left - n);
        self.replacing.push((src, i));
        self.deal_damage(source, new, n, combat);
        self.replacing.pop();
        // 用完了：效果对象结束
        if left - n <= 0 && self.mem.effects.contains_key(&src) {
            self.remove_effect_object(src);
        }
        amount - n
    }
}

impl Game {
    /// 卡面「只能在……时施放」：步骤、第一次战斗、条件（602.5b 的咒语版本）。
    pub(crate) fn flow3_spell_timing_ok(&self, player: PlayerId, card: ObjectId) -> bool {
        let Some(r) = self.obj(card).def.spell.as_ref().and_then(crate::card::activated::limits::restriction_of) else { return true };
        if r.steps.as_ref().is_some_and(|s| !s.contains(&self.step)) {
            return false;
        }
        if r.first_combat {
            let in_combat = matches!(self.step, Step::BeginCombat | Step::DeclareAttackers | Step::DeclareBlockers | Step::FirstStrikeDamage | Step::CombatDamage | Step::EndCombat);
            let n = if self.tail.combats.0 == self.turn { self.tail.combats.1 } else { 0 };
            if n > u32::from(in_combat) {
                return false;
            }
        }
        let o = self.obj(card);
        r.condition.as_ref().map_or(true, |c| self.condition_at(c, card, player, o.kicked, o.x, &crate::state::TriggerCtx::default()))
    }

    pub(crate) fn flow3_filter_counter(&self, more: &crate::card::effects::flow_rare::EffectMore, list: &mut Vec<Target>) {
        if let Some(k) = &more.forget_counter {
            list.retain(|t| matches!(t, Target::Object(o) if self.obj(*o).counters.get(k).copied().unwrap_or(0) > 0));
        }
    }

    /// 刚造好一个效果对象：登记它的附加项。
    pub(crate) fn flow3_effect_made(&mut self, id: ObjectId, host: ObjectId, more: &crate::card::effects::flow_rare::EffectMore) {
        if let Some(k) = &more.forget_counter {
            self.flow3.forget_counter.insert(id, k.clone());
        }
        if more.exile_on_lost {
            self.flow3.exile_on_lost.push(id);
        }
        if more.forget_on_phased_in {
            self.flow3.forget_phased_in.push(id);
        }
        if more.boon {
            self.flow3.boons.push(id);
        }
        if let Some(v) = &more.forget_on_cast {
            self.flow3.forget_on_cast.push((id, v.clone()));
        }
        if more.imprint_on_host {
            self.imprint(host, [id]);
        }
        if !more.activated.is_empty() || !more.mana.is_empty() {
            let mut def = (*self.obj(id).def).clone();
            def.activated = more.activated.clone();
            def.mana_abilities = more.mana.clone();
            self.set_face(id, Arc::new(def));
        }
    }

    /// Effect 的 AtEOT$：到时间点处理来源本身。
    pub(crate) fn flow3_effect_host_eot(&mut self, host: ObjectId, more: &crate::card::effects::flow_rare::EffectMore, item: &StackItem) {
        let Some((action, when)) = more.host_at_eot else { return };
        if !self.is_on_battlefield(host) {
            return;
        }
        let when = when.unwrap_or(crate::card::effects::flow_rare::EotWhen { at: crate::card::effects::flow_rare::EotAt::EndStep, your: false });
        // 结束步骤里登记的等下一回合（和 AtEOT 的其他写法一样）
        self.flow3.timed.push(Timed { card: host, source: host, action, when, owner: item.controller, turn: self.turn, step: self.step });
    }

    /// 发事件时看一眼：指示物没了就忘掉、效果的操控者输了就结束效果。
    pub(crate) fn flow3_observe(&mut self, ev: &crate::events::Event) {
        use crate::events::Event;
        match ev {
            Event::CountersRemoved { card, kind, .. } if !self.flow3.forget_counter.is_empty() => {
                if self.obj(*card).counters.get(kind).copied().unwrap_or(0) > 0 {
                    return;
                }
                let hit: Vec<ObjectId> = self.flow3.forget_counter.iter().filter(|(_, k)| *k == kind).map(|(&e, _)| e).collect();
                for e in hit {
                    if !self.mem.effects.contains_key(&e) {
                        self.flow3.forget_counter.remove(&e);
                        continue;
                    }
                    let m = self.memory_mut(e);
                    let before = m.remembered.len();
                    m.remembered.retain(|t| *t != Target::Object(*card));
                    if before > 0 && m.remembered.is_empty() {
                        self.flow3.forget_counter.remove(&e);
                        self.remove_effect_object(e);
                    }
                }
            }
            Event::PhasedIn { card } if !self.flow3.forget_phased_in.is_empty() => {
                for e in self.flow3.forget_phased_in.clone() {
                    if !self.mem.effects.contains_key(&e) {
                        self.flow3.forget_phased_in.retain(|&x| x != e);
                        continue;
                    }
                    let m = self.memory_mut(e);
                    let before = m.remembered.len();
                    m.remembered.retain(|t| *t != Target::Object(*card));
                    if before > 0 && m.remembered.is_empty() {
                        self.flow3.forget_phased_in.retain(|&x| x != e);
                        self.remove_effect_object(e);
                    }
                }
            }
            // 「下一个……咒语不用付费」：用掉一次（或施放了别的合条件的咒语）效果就结束
            Event::SpellCast { card, .. } if !self.flow3.forget_on_cast.is_empty() => {
                self.flow3.forget_on_cast.retain(|(e, _)| self.mem.effects.contains_key(e));
                let hit: Vec<ObjectId> = self.flow3.forget_on_cast.iter().filter(|(e, v)| self.card_matches(v, *card, *e, self.obj(*e).controller)).map(|(e, _)| *e).collect();
                self.flow3.forget_on_cast.retain(|(e, _)| !hit.contains(e));
                for e in hit {
                    self.remove_effect_object(e);
                }
            }
            Event::PlayerLost { player } if !self.flow3.exile_on_lost.is_empty() => {
                let gone: Vec<ObjectId> = self.flow3.exile_on_lost.iter().copied().filter(|&e| self.obj(e).controller == *player).collect();
                self.flow3.exile_on_lost.retain(|e| !gone.contains(e));
                for e in gone {
                    if self.mem.effects.contains_key(&e) {
                        self.remove_effect_object(e);
                    }
                }
            }
            _ => {}
        }
    }
}

impl Game {
    fn flow3_set_day(&mut self, day: bool) {
        if self.day_night.day != Some(day) {
            self.set_day(day);
        }
    }

    /// 结束回合（723）：堆叠上的咒语和异能都放逐／移除，生物移出战斗，直接进入清除步骤。
    /// （已知简化：直接跳到结束步骤之后，结束步骤的「开始时」不触发，之后照常进入清除步骤。）
    fn flow3_end_turn(&mut self, item: &StackItem) {
        let stack = std::mem::take(&mut self.stack);
        for s in stack {
            if let Some(c) = s.card {
                self.move_object(c, Zone::Exile, MoveOpts::default());
            }
        }
        if let Some(c) = item.card {
            self.move_object(c, Zone::Exile, MoveOpts::default());
        }
        self.pending_triggers.clear();
        if self.combat.take().is_some() {
            self.note_combat_ended();
        }
        // 跳过余下的步骤（包括结束步骤，「结束步骤开始时」不触发），直接到清除步骤，其间没人得到优先权（723.1）
        self.step = Step::End;
        self.passes = 0;
        self.flow3.skip_priority = true;
    }

    /// 时间旅行：先挑要动的牌，再逐张问加还是减。
    fn flow3_time_travel(&mut self, times: &crate::card::Amount, item: &StackItem, answer: Option<Action>) -> Res {
        let you = item.controller;
        let src = item.source;
        let time = CounterKind::Named("TIME".into());
        let rounds = self.amount(times, item).max(0) as usize;
        let mut answer = answer;
        // progress：偶数＝这一轮还没挑牌，奇数＝挑好了在逐张问
        while self.progress / 2 < rounds {
            if self.progress % 2 == 0 {
                let mut list: Vec<ObjectId> = self.player(you).exile.iter().copied().filter(|&c| self.obj(c).ext.suspended).collect();
                list.extend(self.permanents_of(you).into_iter().filter(|&c| self.obj(c).counters.get(&time).copied().unwrap_or(0) > 0));
                if list.is_empty() {
                    return Ok(NodeResult::Done);
                }
                match answer.take() {
                    None => return Ok(NodeResult::Need(Decision::PickCards { player: you, source: Some(src), purpose: Purpose::ChooseCard, options: list.clone(), min: 0, max: list.len() })),
                    Some(Action::PickCards { cards }) if cards.iter().all(|c| list.contains(c)) => self.flow3.scratch = cards,
                    Some(a) => return Err(EngineError::Illegal(format!("要选时间旅行的牌，不能 {a:?}"))),
                }
                self.progress += 1;
            }
            while let Some(&c) = self.flow3.scratch.first() {
                let add = match answer.take() {
                    None => return Ok(NodeResult::Need(Decision::PickOptions { player: you, source: Some(c), purpose: Purpose::AddOrRemove, options: vec![Opt::Mode(0), Opt::Mode(1)], min: 1, max: 1 })),
                    Some(Action::PickOptions { picks }) => picks == [0],
                    Some(a) => return Err(EngineError::Illegal(format!("要选加还是减，不能 {a:?}"))),
                };
                self.flow3.scratch.remove(0);
                if add {
                    self.add_counters(c, time.clone(), 1);
                } else {
                    self.remove_counters(c, time.clone(), 1);
                }
            }
            self.progress += 1;
        }
        Ok(NodeResult::Done)
    }

    /// 加或减指示物：没指定种类就先从它身上已有的种类里选一种（EachExistingCounter：每种都来一次），再选加还是减。
    /// `how`：(定好了加还是减（条件决定，不问人）, 由谁选, 减了就记住那个对象)
    #[allow(clippy::type_complexity)]
    fn flow3_add_or_remove(&mut self, who: &crate::card::Who, kind: &Option<CounterKind>, amount: &crate::card::Amount, each: bool, how: (Option<bool>, Option<PlayerId>, bool), item: &StackItem, answer: Option<Action>) -> Res {
        let (decided, chooser, remember_removed) = how;
        let you = chooser.unwrap_or(item.controller);
        let n = self.amount(amount, item);
        if n <= 0 {
            return Ok(NodeResult::Done);
        }
        let list = self.who_objects(who, item);
        let mut answer = answer;
        while self.progress < list.len() {
            let c = list[self.progress];
            if self.obj(c).zone == Zone::Gone {
                self.progress += 1;
                continue;
            }
            let have: Vec<CounterKind> = self.obj(c).counters.iter().filter(|(_, &v)| v > 0).map(|(k, _)| k.clone()).collect();
            // 这张要处理的种类（第一次进来时定下）
            if self.flow3.scratch_kinds.is_empty() && self.flow3.scratch.first() != Some(&c) {
                self.flow3.scratch = vec![c];
                self.flow3.scratch_kinds = match (kind, each) {
                    (_, true) => have.clone(),
                    (Some(k), false) if have.is_empty() && decided != Some(false) => {
                        // 身上没有指示物：直接放
                        self.add_counters(c, k.clone(), n);
                        self.flow3.scratch.clear();
                        self.progress += 1;
                        continue;
                    }
                    (Some(k), false) => vec![k.clone()],
                    (None, false) if have.len() <= 1 => have.clone(),
                    (None, false) => {
                        match answer.take() {
                            None => {
                                self.flow3.scratch.clear();
                                return Ok(NodeResult::Need(Decision::PickOptions { player: you, source: Some(c), purpose: Purpose::CounterKind, options: have.iter().map(crate::effects::extra::variants::counter_opt).collect(), min: 1, max: 1 }));
                            }
                            Some(Action::PickOptions { picks }) if picks.len() == 1 && picks[0] < have.len() => vec![have[picks[0]].clone()],
                            Some(a) => return Err(EngineError::Illegal(format!("要选指示物种类，不能 {a:?}"))),
                        }
                    }
                };
            }
            while let Some(k) = self.flow3.scratch_kinds.first().cloned() {
                let add = match (decided, answer.take()) {
                    (Some(d), _) => d,
                    (None, None) => return Ok(NodeResult::Need(Decision::PickOptions { player: you, source: Some(c), purpose: Purpose::AddOrRemove, options: vec![Opt::Mode(0), Opt::Mode(1)], min: 1, max: 1 })),
                    (None, Some(Action::PickOptions { picks })) => picks == [0],
                    (None, Some(a)) => return Err(EngineError::Illegal(format!("要选加还是减，不能 {a:?}"))),
                };
                self.flow3.scratch_kinds.remove(0);
                if add {
                    self.add_counters(c, k, n);
                } else {
                    let before = self.obj(c).counters.get(&k).copied().unwrap_or(0);
                    self.remove_counters(c, k.clone(), n);
                    if remember_removed && self.obj(c).counters.get(&k).copied().unwrap_or(0) < before {
                        self.remember(item.source, [Target::Object(c)]);
                    }
                }
            }
            self.flow3.scratch.clear();
            self.progress += 1;
        }
        Ok(NodeResult::Done)
    }
}

impl Game {
    /// 用掉了一个重生护盾：它带着「它这样重生时……」就接着做（被重生的当「被替代的牌」）。
    pub(crate) fn flow3_on_regenerated(&mut self, id: ObjectId) {
        let Some(i) = self.flow3.regen_hooks.iter().position(|h| h.0 == id) else { return };
        let (_, source, controller, nodes) = self.flow3.regen_hooks.remove(i);
        let ability = Arc::new(crate::card::Ability { slots: vec![], nodes: vec![], modes: None });
        let item = StackItem { card: None, source, controller, ability: Some(ability), targets: vec![], x: 0, kicked: false, ctx: crate::state::TriggerCtx { card: Some(id), replaced: Some(id), ..Default::default() }, optional: false };
        self.splice(&item, nodes);
    }

    /// 左手边（true，按回合顺序的下一位）／右手边（false）还在局里的牌手。
    pub(crate) fn neighbor_of(&self, p: PlayerId, left: bool) -> PlayerId {
        if left {
            self.next_alive_after(p)
        } else {
            self.flow3_prev_alive(p)
        }
    }

    pub(crate) fn flow3_prev_alive(&self, p: PlayerId) -> PlayerId {
        let n = self.players.len();
        (1..=n).map(|k| PlayerId(((p.index() + n * 2 - k) % n) as u8)).find(|q| !self.player(*q).lost).unwrap_or(p)
    }

    /// 在命令区造一个效果对象（永久、带这些静态能力、记着这些对象；记着的离开放逐区就忘掉）。
    pub(crate) fn flow3_make_effect(&mut self, host: ObjectId, owner: PlayerId, statics: Vec<crate::card::StaticAbility>, remembered: Vec<Target>) {
        use crate::card::{CardDef, TypeLine};
        let host_def = self.obj(host).def.clone();
        let def = Arc::new(CardDef {
            mana_cost: Default::default(),
            types: TypeLine::default(),
            colors: self.chars(host).colors.clone(),
            pt: None,
            keywords: vec![],
            spell: None,
            activated: vec![],
            mana_abilities: vec![],
            triggers: vec![],
            statics,
            replacements: vec![],
            ..(*host_def).clone()
        });
        let id = self.create_card(owner, def, Zone::Command);
        self.mem.command.push(id);
        self.mem.effects.insert(
            id,
            crate::memory::EffectObj { host, until: vec![], exile_on_moved: None, forget_on_moved: Some(vec![Zone::Exile]), follow_moves: false },
        );
        self.memory_mut(id).remembered = remembered;
        self.refresh();
    }

    /// 看牌库顶几张，按条件一种一种挑（每种最多一张、可以不挑），挑中的去一处，其余去另一处。
    fn flow3_dig_multiple(&mut self, d: &crate::card::effects::flow_rare::DigMultipleSpec, item: &StackItem, answer: Option<Action>) -> Res {
        let src = item.source;
        let you = item.controller;
        let players = self.who_players(&d.who, item);
        let n = self.amount(&d.dig, item).max(0) as usize;
        let mut answer = answer;
        // progress = 第几位牌手 * 64 + 第几种条件；scratch 是这位牌手挑好的
        loop {
            let (pi, vi) = (self.progress / 64, self.progress % 64);
            let Some(&p) = players.get(pi) else { return Ok(NodeResult::Done) };
            let top: Vec<ObjectId> = self.player(p).library.iter().rev().take(n).copied().collect();
            if vi == 0 && answer.is_none() {
                self.flow3.scratch.clear();
                self.emit(crate::events::Event::Revealed { player: p, cards: top.clone() });
            }
            if vi < d.valids.len() {
                let options: Vec<ObjectId> = top.iter().copied().filter(|c| !self.flow3.scratch.contains(c) && self.card_matches(&d.valids[vi], *c, src, you)).collect();
                if !options.is_empty() {
                    match answer.take() {
                        None => return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(src), purpose: Purpose::Dig, options, min: 0, max: 1 })),
                        Some(Action::PickCards { cards }) if cards.iter().all(|c| options.contains(c)) => self.flow3.scratch.extend(cards),
                        Some(a) => return Err(EngineError::Illegal(format!("要挑牌，不能 {a:?}"))),
                    }
                }
                self.progress += 1;
                continue;
            }
            let picked = std::mem::take(&mut self.flow3.scratch);
            let mut rest: Vec<ObjectId> = top.into_iter().filter(|c| !picked.contains(c)).collect();
            // 先不动：记住挑中的、烙印其余的，交给后面的效果去放
            if d.later {
                self.remember(src, picked.iter().map(|&c| Target::Object(c)));
                if d.imprint_rest {
                    self.imprint(src, rest.iter().copied());
                }
                self.progress = (pi + 1) * 64;
                continue;
            }
            // 挑中的里再选几张放去另一个区（其余挑中的照原去处）
            let special: Vec<ObjectId> = match &d.chosen_zone {
                None => vec![],
                Some((amt, _)) => {
                    let k = (self.amount(amt, item).max(0) as usize).min(picked.len());
                    if k == picked.len() {
                        picked.clone()
                    } else {
                        match answer.take() {
                            Some(Action::PickCards { cards }) if cards.len() == k && cards.iter().all(|c| picked.contains(c)) => cards,
                            Some(a) => {
                                self.flow3.scratch = picked;
                                return Err(EngineError::Illegal(format!("要挑放去另一处的牌，不能 {a:?}")));
                            }
                            None => {
                                self.flow3.scratch = picked.clone();
                                return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(src), purpose: Purpose::Dig, options: picked, min: k, max: k }));
                            }
                        }
                    }
                }
            };
            for c in picked {
                let to = match &d.chosen_zone {
                    Some((_, z)) if special.contains(&c) => *z,
                    _ => d.to,
                };
                let controller = if to == Zone::Battlefield { Some(p) } else { None };
                self.move_object(c, to, MoveOpts { controller, ..MoveOpts::default() });
            }
            if d.rest_random {
                self.rng.shuffle(&mut rest);
            }
            for c in rest {
                self.move_object(c, d.rest_to, MoveOpts { bottom: d.rest_bottom, ..MoveOpts::default() });
            }
            self.progress = (pi + 1) * 64;
        }
    }
}

impl Game {
    pub(crate) fn flow3_start_players(&self, start: Option<crate::card::effects::flow_rare::StartAt>, players: Vec<PlayerId>, item: &StackItem) -> Vec<PlayerId> {
        let Some(start) = start else { return players };
        let order = crate::card::effects::flow_rare::RepeatOrder { start: Some(start), chooser: None };
        self.flow3_repeat_start(Some(&order), players.into_iter().map(Target::Player).collect(), item)
            .into_iter()
            .filter_map(|t| if let Target::Player(p) = t { Some(p) } else { None })
            .collect()
    }
}

impl Game {
    /// 每位选的人从每种类别里各选一个（不同的牌；选不出就跳过这种），选中的记到来源名下。
    /// 所有组合成一问（crate::group_pick）：选中的几张能一一分到不同的组就合法，一张牌带几种类别只算一组。
    fn flow3_choose_each(&mut self, spec: &crate::card::effects::flow::ChooseCardSpec, types: &[crate::card::ValidExpr], labels: &[String], chosen_types: &[String], item: &StackItem, answer: Option<Action>) -> Res {
        use crate::group_pick::{self, GroupLabel, PickGroup};
        let src = item.source;
        let you = item.controller;
        let players = self.flow3_start_players(spec.start, self.who_players(&spec.chooser, item), item);
        let mut answer = answer;
        loop {
            let Some(&p) = players.get(self.progress) else {
                self.flow3.pick_groups.clear();
                return Ok(NodeResult::Done);
            };
            if self.progress == 0 && answer.is_none() && spec.store == crate::card::effects::flow::Store::Chosen {
                self.memory_mut(src).chosen_cards.clear();
            }
            let mut base: Vec<ObjectId> = match &spec.defined {
                Some(w) => self.who_objects(w, item),
                None => self.cards_in_zones(&spec.zones),
            };
            let side = spec.neighbor.map(|l| self.neighbor_of(p, l));
            // 按选过的类别分组时，筛选里的 ChosenType 每组各算一遍，这里先不筛
            base.retain(|&id| (!spec.controlled_by_chooser || self.obj(id).controller == p) && side.map_or(true, |n| self.obj(id).controller == n));
            let mut groups: Vec<PickGroup> = Vec::new();
            if !chosen_types.is_empty() {
                // 这里的「选过的类别」只是分组用的循环变量，不是这张牌真选了什么：筛完放回原样，
                // 否则最后一种类别会一直留在牌上（亚崔夏进场后挂着「鹏洛客」的签）
                let before = self.memory(src).map(|m| m.chosen_types.clone()).unwrap_or_default();
                for t in chosen_types {
                    self.memory_mut(src).chosen_types = vec![t.clone()];
                    let cards: Vec<ObjectId> = base.iter().copied().filter(|&id| spec.valid.as_ref().map_or(true, |v| self.card_matches(v, id, src, you))).collect();
                    groups.push(PickGroup { label: GroupLabel::Type(t.clone()), cards });
                }
                self.memory_mut(src).chosen_types = before;
            } else {
                base.retain(|&id| spec.valid.as_ref().map_or(true, |v| self.card_matches(v, id, src, you)));
                if types.is_empty() {
                    // 类别表为空＝按力量分组（EachDifferentPower：每种力量各选一个）
                    let mut powers: Vec<i32> = base.iter().map(|&c| self.chars(c).power.unwrap_or(0)).collect();
                    powers.sort();
                    powers.dedup();
                    for pw in powers {
                        let cards = base.iter().copied().filter(|&c| self.chars(c).power.unwrap_or(0) == pw).collect();
                        groups.push(PickGroup { label: GroupLabel::Power(pw), cards });
                    }
                } else {
                    for (i, t) in types.iter().enumerate() {
                        let cards = base.iter().copied().filter(|&id| self.card_matches(t, id, src, you)).collect();
                        groups.push(PickGroup { label: GroupLabel::Type(labels.get(i).cloned().unwrap_or_default()), cards });
                    }
                }
            }
            groups.retain(|g| !g.cards.is_empty());
            let most = group_pick::max_picks(&groups);
            let options = group_pick::candidates(&groups);
            let mandatory = spec.mandatory || (types.is_empty() && chosen_types.is_empty());
            let chosen = if most == 0 {
                vec![]
            } else if mandatory && options.len() == most {
                options
            } else {
                match answer.take() {
                    None => {
                        self.flow3.pick_groups = groups;
                        let min = if mandatory { most } else { 0 };
                        return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(src), purpose: Purpose::ChooseCard, options, min, max: most }));
                    }
                    // 不合约束的（AI、旧客户端）不报错：按先后收成合法的，必须选的补满
                    Some(Action::PickCards { cards }) if cards.iter().all(|c| options.contains(c)) => group_pick::project(&groups, &cards, mandatory),
                    Some(a) => return Err(EngineError::Illegal(format!("要选牌，不能 {a:?}"))),
                }
            };
            self.flow3.pick_groups.clear();
            self.store_objects(src, spec.store, &chosen);
            self.progress += 1;
        }
    }

    /// 正在问的「每组各选一张」的分组；不是这种问题时为空。
    pub fn pick_groups(&self) -> &[crate::group_pick::PickGroup] {
        &self.flow3.pick_groups
    }

    /// 这个对象选的奇偶（true＝奇数）；没选过为 None。
    pub fn chosen_parity(&self, o: ObjectId) -> Option<bool> {
        self.flow3.even_odd.get(&o).copied()
    }
}

impl Game {
    /// 竞价付生命：按回合顺序（从你起）轮流，选比最高价大的数＝加价，选等于最高价＝不加。
    fn flow3_bid(&mut self, start: crate::card::effects::flow_rare::BidStart, only: &Option<crate::card::Who>, then: &[crate::card::ability::Node], item: &StackItem, answer: Option<Action>) -> Res {
        use crate::card::effects::flow_rare::BidStart;
        let src = item.source;
        let you = item.controller;
        let mut bidders = self.apnap_from(you);
        bidders.retain(|p| !self.player(*p).lost);
        if let Some(w) = only {
            let others = self.who_players(w, item);
            bidders.retain(|p| *p == you || others.contains(p));
        }
        let mut answer = answer;
        let (mut high, mut leader, mut next, mut passes) = match self.flow3.bid {
            Some(b) => b,
            None => match start {
                BidStart::Fixed(n) => (n, you, 1, 0),
                BidStart::Any => match answer.take() {
                    None => {
                        let max = self.player(you).life.max(0);
                        return Ok(NodeResult::Need(Decision::PickNumber { player: you, source: Some(src), purpose: Purpose::Bid, min: 0, max }));
                    }
                    Some(Action::PickNumber { n }) => (n, you, 1, 0),
                    Some(a) => return Err(EngineError::Illegal(format!("要出价，不能 {a:?}"))),
                },
            },
        };
        while bidders.len() > 1 && passes + 1 < bidders.len() {
            let p = bidders[next % bidders.len()];
            if p == leader {
                break;
            }
            let max = self.player(p).life.max(high);
            let bid = match answer.take() {
                None => {
                    self.flow3.bid = Some((high, leader, next, passes));
                    return Ok(NodeResult::Need(Decision::PickNumber { player: p, source: Some(src), purpose: Purpose::Bid, min: high, max }));
                }
                Some(Action::PickNumber { n }) => n,
                Some(a) => return Err(EngineError::Illegal(format!("要出价，不能 {a:?}"))),
            };
            if bid > high {
                high = bid;
                leader = p;
                passes = 0;
            } else {
                passes += 1;
            }
            next += 1;
        }
        self.flow3.bid = None;
        let m = self.memory_mut(src);
        m.chosen_number = Some(high);
        self.memory_mut(src).remembered.retain(|t| !matches!(t, Target::Player(_)));
        self.remember(src, [Target::Player(leader)]);
        self.splice(item, then.to_vec());
        Ok(NodeResult::Done)
    }

    /// 重选进攻对象：不在进攻的生物（在战斗中）也加入进攻；每个由其操控者在能攻击的对象里选。
    fn flow3_change_combatants(&mut self, who: &crate::card::Who, to: &Option<crate::card::Who>, optional: bool, item: &StackItem, answer: Option<Action>) -> Res {
        use crate::state::Target as T;
        if self.combat.is_none() {
            return Ok(NodeResult::Done);
        }
        let list: Vec<ObjectId> = self.who_objects(who, item).into_iter().filter(|&c| self.is_on_battlefield(c) && self.is_creature(c)).collect();
        let mut answer = answer;
        while self.progress < list.len() {
            let c = list[self.progress];
            let ctl = self.obj(c).controller;
            let current = self.combat.as_ref().and_then(|cb| cb.attackers.iter().find(|(x, _)| *x == c).map(|(_, d)| *d));
            let mut options: Vec<T> = match to {
                Some(w) => self.who(w, item).into_iter().filter(|t| match t {
                    T::Player(p) => self.opponents(ctl).contains(p),
                    T::Object(o) => self.is_on_battlefield(*o),
                }).collect(),
                None => self.attack_defenders(ctl),
            };
            if optional {
                if let Some(cur) = current {
                    if !options.contains(&cur) {
                        options.push(cur);
                    }
                }
            }
            let pick = match (options.len(), answer.take()) {
                (0, _) => None,
                (1, _) => Some(options[0]),
                (_, None) => return Ok(NodeResult::Need(Decision::PickTargets { player: ctl, source: Some(item.source), purpose: Purpose::Reselect, options, min: 1, max: 1 })),
                (_, Some(Action::PickTargets { targets })) if targets.len() == 1 => Some(targets[0]),
                (_, Some(a)) => return Err(EngineError::Illegal(format!("要选进攻对象，不能 {a:?}"))),
            };
            if let (Some(d), Some(cb)) = (pick, self.combat.as_mut()) {
                match cb.attackers.iter_mut().find(|(x, _)| *x == c) {
                    Some(e) => e.1 = d,
                    None => cb.attackers.push((c, d)),
                }
            }
            self.progress += 1;
        }
        Ok(NodeResult::Done)
    }
}

impl Game {
    fn random_objects(&mut self, mut pool: Vec<ObjectId>, k: usize) -> Vec<ObjectId> {
        self.rng.shuffle(&mut pool);
        pool.truncate(k);
        pool
    }

    /// 改拥有者：在牌手各自的区里的，挪到新拥有者的同一区。
    fn flow3_set_owner(&mut self, c: ObjectId, to: PlayerId) {
        let from = self.obj(c).owner;
        if from == to {
            return;
        }
        self.obj_mut(c).owner = to;
        let zone = self.obj(c).zone;
        let take = |v: &mut Vec<ObjectId>| {
            let had = v.contains(&c);
            v.retain(|&x| x != c);
            had
        };
        let moved = {
            let p = self.player_mut(from);
            match zone {
                Zone::Library => take(&mut p.library),
                Zone::Hand => take(&mut p.hand),
                Zone::Graveyard => take(&mut p.graveyard),
                Zone::Exile => take(&mut p.exile),
                Zone::Sideboard => take(&mut p.sideboard),
                _ => false,
            }
        };
        if moved {
            let p = self.player_mut(to);
            match zone {
                Zone::Library => p.library.push(c),
                Zone::Hand => p.hand.push(c),
                Zone::Graveyard => p.graveyard.push(c),
                Zone::Exile => p.exile.push(c),
                Zone::Sideboard => p.sideboard.push(c),
                _ => {}
            }
        }
    }

    /// 那位牌手起动他每块未横置的地的一条法术力异能（能产任意色的由他选色）。
    fn flow3_activate_land_mana(&mut self, who: &crate::card::Who, item: &StackItem, answer: Option<Action>) -> Res {
        use crate::card::ManaProduce;
        let Some(p) = self.one_player(who, item) else { return Ok(NodeResult::Done) };
        let lands: Vec<ObjectId> = self.permanents_of(p).into_iter().filter(|&l| self.chars(l).is(crate::card::CardType::Land)).collect();
        let mut answer = answer;
        while self.progress < lands.len() {
            let l = lands[self.progress];
            self.progress += 1;
            if self.obj(l).tapped {
                continue;
            }
            let abilities = self.mana_abilities_of(l);
            let Some((i, ma)) = abilities.iter().enumerate().find(|(_, m)| m.cost.is_tap_only() && m.ext.restrict.is_none()) else { continue };
            let color = match &ma.produce {
                ManaProduce::AnyColor | ManaProduce::AnyCombo | ManaProduce::OneOf(_) | ManaProduce::ComboOf(_) | ManaProduce::OneOfOrColorless(_) | ManaProduce::AnyDifferent(_) => {
                    let opts: Vec<Color> = Color::ALL.into_iter().filter(|&c| ma.produce.can_make(Some(c))).collect();
                    match answer.take() {
                        None if opts.len() > 1 => {
                            self.progress -= 1;
                            return Ok(NodeResult::Need(Decision::PickOptions { player: p, source: Some(l), purpose: Purpose::ManaColor, options: opts.iter().map(|&c| Opt::Color(c)).collect(), min: 1, max: 1 }));
                        }
                        None => opts.first().copied(),
                        Some(Action::PickOptions { picks }) => picks.first().and_then(|&k| opts.get(k)).copied(),
                        Some(a) => return Err(EngineError::Illegal(format!("要选颜色，不能 {a:?}"))),
                    }
                }
                _ => None,
            };
            let _ = self.activate_mana(p, l, i, color);
        }
        Ok(NodeResult::Done)
    }

    /// 每位牌手（从你起）把他操控的这些永久物分成 n 堆：依次挑出前 n-1 堆，剩下的是最后一堆；
    /// 都分完后各随机选一堆记住，再做后续。
    fn flow3_piles(&mut self, valid: &crate::card::ValidExpr, piles: usize, then: &[crate::card::ability::Node], item: &StackItem, answer: Option<Action>) -> Res {
        let src = item.source;
        let players = self.apnap_from(item.controller).into_iter().filter(|p| !self.player(*p).lost).collect::<Vec<_>>();
        if self.progress == 0 && answer.is_none() {
            self.flow3.piles.clear();
        }
        let mut answer = answer;
        let piles = piles.max(1);
        while self.progress < players.len() * piles {
            let (pi, k) = (self.progress / piles, self.progress % piles);
            let p = players[pi];
            let used: Vec<ObjectId> = self.flow3.piles[pi * piles..].iter().flatten().copied().collect();
            let rest: Vec<ObjectId> = self.permanents_of(p).into_iter().filter(|&c| self.card_matches(valid, c, src, item.controller) && !used.contains(&c)).collect();
            let pile = if k + 1 == piles || rest.is_empty() {
                if k + 1 == piles { rest } else { vec![] }
            } else {
                match answer.take() {
                    None => return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(src), purpose: Purpose::SeparatePiles, options: rest.clone(), min: 0, max: rest.len() })),
                    Some(Action::PickCards { cards }) if cards.iter().all(|c| rest.contains(c)) => cards,
                    Some(a) => return Err(EngineError::Illegal(format!("要分堆，不能 {a:?}"))),
                }
            };
            self.flow3.piles.push(pile);
            self.progress += 1;
        }
        let all = std::mem::take(&mut self.flow3.piles);
        let mut chosen = Vec::new();
        for pi in 0..players.len() {
            let r = self.rng.below(piles as u64) as usize;
            if let Some(pile) = all.get(pi * piles + r) {
                chosen.extend(pile.iter().copied());
            }
        }
        self.remember(src, chosen.into_iter().map(Target::Object));
        self.splice(item, then.to_vec());
        Ok(NodeResult::Done)
    }

    /// 劫掠：随机看目标对手牌库里的三张非地牌，面朝下放逐其中一张（只有你能看），之后你可以施放它，
    /// 施放时法术力可以当任意类别用（效果对象带的两条静态能力，card/effects/flow_rare.rs）。
    fn flow3_heist(&mut self, who: &crate::card::Who, times: &crate::card::Amount, statics: &[crate::card::StaticAbility], item: &StackItem, answer: Option<Action>) -> Res {
        let src = item.source;
        let you = item.controller;
        let Some(opp) = self.one_player(who, item) else { return Ok(NodeResult::Done) };
        let n = self.amount(times, item).max(0) as usize;
        let mut answer = answer;
        while self.progress < n {
            if self.flow3.scratch.is_empty() {
                let pool: Vec<ObjectId> = self.player(opp).library.iter().copied().filter(|&c| !self.chars(c).is(crate::card::CardType::Land)).collect();
                let seen = self.random_objects(pool, 3);
                if seen.is_empty() {
                    return Ok(NodeResult::Done);
                }
                self.flow3.scratch = seen;
            }
            let seen = self.flow3.scratch.clone();
            let pick = match answer.take() {
                None if seen.len() > 1 => return Ok(NodeResult::Need(Decision::PickCards { player: you, source: Some(src), purpose: Purpose::ChooseCard, options: seen, min: 1, max: 1 })),
                None => seen[0],
                Some(Action::PickCards { cards }) if cards.len() == 1 && seen.contains(&cards[0]) => cards[0],
                Some(a) => return Err(EngineError::Illegal(format!("要选一张，不能 {a:?}"))),
            };
            self.flow3.scratch.clear();
            if let Some(new) = self.move_object(pick, Zone::Exile, MoveOpts::default()) {
                self.tail.face_down.insert(new, vec![you]);
                self.flow3_make_effect(src, you, statics.to_vec(), vec![Target::Object(new)]);
            }
            self.progress += 1;
        }
        Ok(NodeResult::Done)
    }

    /// 加点名对象颜色中的一种法术力，每点各选一次。
    fn flow3_reflect_is(&mut self, who: &crate::card::Who, amount: &crate::card::Amount, item: &StackItem, answer: Option<Action>) -> Res {
        let mut colors: Vec<Color> = self.who_objects(who, item).into_iter().flat_map(|o| self.chars(o).colors.clone()).collect();
        colors.sort_by_key(|c| c.index());
        colors.dedup();
        if colors.is_empty() {
            return Ok(NodeResult::Done);
        }
        let n = self.amount(amount, item).max(0) as usize;
        let you = item.controller;
        let mut answer = answer;
        while self.progress < n {
            let c = if colors.len() == 1 {
                colors[0]
            } else {
                match answer.take() {
                    None => return Ok(NodeResult::Need(Decision::PickOptions { player: you, source: Some(item.source), purpose: Purpose::ManaColor, options: colors.iter().map(|&c| Opt::Color(c)).collect(), min: 1, max: 1 })),
                    Some(Action::PickOptions { picks }) if picks.len() == 1 && picks[0] < colors.len() => colors[picks[0]],
                    Some(a) => return Err(EngineError::Illegal(format!("要选颜色，不能 {a:?}"))),
                }
            };
            self.add_mana(you, c.index(), 1, Some(item.source), crate::mana::ManaVia::Effect);
            self.emit(crate::events::Event::ManaAdded { player: you, colors: 1 << c.index() });
            self.progress += 1;
        }
        Ok(NodeResult::Done)
    }
}

impl Game {
    pub(crate) fn flow3_choose_limits_ok(&self, l: &crate::card::effects::flow_rare::ChooseLimits, cards: &[ObjectId], item: &StackItem) -> bool {
        let pw: Vec<i32> = cards.iter().map(|&c| self.chars(c).power.unwrap_or(0)).collect();
        if l.different_powers {
            let mut u = pw.clone();
            u.sort();
            u.dedup();
            if u.len() != pw.len() {
                return false;
            }
        }
        if l.different_cmc {
            let mut mv: Vec<u32> = cards.iter().map(|&c| self.mana_value_of(c)).collect();
            mv.sort();
            if mv.windows(2).any(|w| w[0] == w[1]) {
                return false;
            }
        }
        if let Some(t) = &l.total_power {
            if pw.iter().sum::<i32>() > self.amount(t, item) {
                return false;
            }
        }
        true
    }
}

impl Game {
    /// 彻底移出对局：不进任何区（不是换区，不触发离场）。
    fn flow3_remove_from_game(&mut self, o: ObjectId) {
        match self.obj(o).zone {
            Zone::Gone => return,
            Zone::Stack => {
                self.note_spell_lki(o);
                self.stack.retain(|s| s.card != Some(o));
            }
            Zone::Command => self.mem.command.retain(|&c| c != o),
            _ => self.remove_from_zone_list(o),
        }
        self.obj_mut(o).zone = Zone::Gone;
        self.refresh();
    }

    /// 两位牌手：先由你从第一位的生物里选任意个，再从第二位的生物里选同样多个，交换操控权。
    fn flow3_exchange_many(&mut self, who: &crate::card::Who, item: &StackItem, answer: Option<Action>) -> Res {
        let src = item.source;
        let ps = self.who_players(who, item);
        let [a, b] = ps[..] else { return Ok(NodeResult::Done) };
        let creatures = |g: &Game, p: PlayerId| -> Vec<ObjectId> { g.permanents_of(p).into_iter().filter(|&c| g.is_creature(c)).collect() };
        let (ca, cb) = (creatures(self, a), creatures(self, b));
        let mut answer = answer;
        if self.progress == 0 {
            let first = match answer.take() {
                None if !ca.is_empty() && !cb.is_empty() => return Ok(NodeResult::Need(Decision::PickCards { player: item.controller, source: Some(src), purpose: Purpose::ChooseCard, options: ca.clone(), min: 0, max: ca.len().min(cb.len()) })),
                None => vec![],
                Some(Action::PickCards { cards }) if cards.iter().all(|c| ca.contains(c)) => cards,
                Some(a) => return Err(EngineError::Illegal(format!("要选生物，不能 {a:?}"))),
            };
            if first.is_empty() {
                return Ok(NodeResult::Done);
            }
            self.flow3.scratch = first;
            self.progress = 1;
        }
        let first = self.flow3.scratch.clone();
        let n = first.len().min(cb.len());
        let second = match answer.take() {
            None => return Ok(NodeResult::Need(Decision::PickCards { player: item.controller, source: Some(src), purpose: Purpose::ChooseCard, options: cb.clone(), min: n, max: n })),
            Some(Action::PickCards { cards }) if cards.len() == n && cards.iter().all(|c| cb.contains(c)) => cards,
            Some(a) => return Err(EngineError::Illegal(format!("要选同样多的生物，不能 {a:?}"))),
        };
        self.flow3.scratch.clear();
        let timestamp = self.next_timestamp();
        for &c in first.iter().take(n) {
            self.fx.control.push(crate::effects::objects::ControlFx { source: self.resolving_source(), timestamp, target: c, controller: b, until: vec![], check: None });
        }
        for &c in &second {
            self.fx.control.push(crate::effects::objects::ControlFx { source: self.resolving_source(), timestamp, target: c, controller: a, until: vec![], check: None });
        }
        self.refresh();
        Ok(NodeResult::Done)
    }
}

impl Game {
    /// 随机选出的那一项自己的目标：逐个目标位问这条异能的操控者，选好的接在这条异能的目标后面。
    pub(crate) fn flow3_own_targets(&mut self, slots: &[crate::card::ability::TargetSlot], item: &StackItem, answer: Option<Action>) -> Res {
        let mut answer = answer;
        loop {
            let k = self.progress;
            let Some(slot) = slots.get(k) else { break };
            let you = item.controller;
            let options = {
                let _aiming = self.targeting_guard(item);
                self.legal_targets(slot, item.source, you)
            };
            let (min, max) = self.slot_bounds(slot, item.source, you, None);
            let max = max.min(options.len());
            let pick: Vec<Target> = if options.len() < min {
                vec![]
            } else {
                match answer.take() {
                    Some(Action::PickTargets { targets }) => {
                        if targets.len() < min || targets.len() > max || targets.iter().any(|t| !options.contains(t)) {
                            return Err(EngineError::Illegal("目标选得不对".into()));
                        }
                        targets
                    }
                    Some(a) => return Err(EngineError::Illegal(format!("要选目标，不能 {a:?}"))),
                    None if options.len() == min && min == max => options,
                    None => return Ok(NodeResult::Need(Decision::PickTargets { player: you, source: Some(item.source), purpose: Purpose::TriggerTargets, options, min, max })),
                }
            };
            if let Some(r) = self.resolving.as_mut() {
                // 结算开头记下的「还合法的目标」也要带上新选的，后面的步骤才找得到它
                if let Some(l) = r.lki_targets.as_mut() {
                    l.push(pick.clone());
                }
                r.item.targets.push(pick);
            }
            self.progress += 1;
        }
        self.progress = 0;
        Ok(NodeResult::Done)
    }
}
