//! 已有效果扩展写法的结算：分配伤害、死了改放逐、放指示物的各种写法、看顶挑牌、衍生物、变身、
//! 亮出手牌你来挑的弃牌、回合结束时处理。

use std::sync::Arc;

use crate::card::ability::{Ability, Node};
use crate::card::statics::Mod;
use crate::card::effects::misc::EotWhat;
use crate::card::effects::variants::{AnimateSpec, AttackAs, CounterHow, CounterSpec, DamageSpec, DigSpec, DiscardSpec, EotAction, TokenSpec};
use crate::card::{Amount, CardDef, CounterKind, Defined, Effect, ValidExpr, Who};
use crate::decision::{Action, Decision, EngineError, Purpose};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::duration::Until;
use crate::pipeline::MoveOpts;
use crate::resolve::NodeResult;
use crate::state::{Game, PendingTrigger, StackItem, Step, Target, TriggerCtx, Zone};

type Res = Result<NodeResult, EngineError>;

/// 登记着、下一个结束步骤开始时要处理的对象。
#[derive(Clone, Debug)]
pub(crate) struct EotEntry {
    /// 结算出它的那个咒语或异能的来源（只给界面标「谁给的」，规则不读）
    pub source: Option<ObjectId>,
    pub card: ObjectId,
    pub action: EotAction,
    /// 在这个回合的结束步骤或之后登记的，等下一回合
    pub turn: u32,
    pub late: bool,
    /// 到时要成立的条件（按那个对象和它的操控者算）
    pub cond: Option<crate::card::ability::Condition>,
}

/// 指示物种类的选项：关键字指示物给关键字（界面认得），别的给指示物种类。
pub(crate) fn counter_opt(k: &CounterKind) -> crate::decision::Opt {
    match k {
        _ if k.keyword_name().is_some() => crate::decision::Opt::Keyword(k.keyword_name().unwrap_or_default().into()),
        _ => crate::decision::Opt::Counter(k.clone()),
    }
}

impl Game {
    /// 这个永久物已经蜕变成巨（701.37）：再起动蜕变成巨什么也不放（AI 据此不再空付）。
    pub fn is_monstrous(&self, id: ObjectId) -> bool {
        self.tail.monstrous.contains(&id)
    }

    /// 牌的颜色组合（排好序，比较「同一种双色组合」用）。
    fn color_pair_of(&self, c: ObjectId) -> Vec<crate::mana::Color> {
        let mut cs = self.chars(c).colors.clone();
        cs.sort();
        cs
    }
}

fn check_pick(cards: &[ObjectId], options: &[ObjectId], min: usize, max: usize) -> Result<(), EngineError> {
    let mut u = cards.to_vec();
    u.sort();
    u.dedup();
    if u.len() != cards.len() || cards.len() < min || cards.len() > max || !cards.iter().all(|c| options.contains(c)) {
        return Err(EngineError::Illegal(format!("要从候选里选 {min}..={max} 张不同的牌")));
    }
    Ok(())
}

impl Game {
    /// 「一个生物或牌手」的候选（不取目标，结算时选或随机选）：战场上符合的永久物与符合的牌手。
    pub(crate) fn choose_options(&self, c: &crate::card::effects::variants::DamageChoose, item: &StackItem) -> Vec<Target> {
        let mut options: Vec<Target> = match &c.cards {
            Some(v) => self.matching_permanents(v, item).into_iter().map(Target::Object).collect(),
            None => vec![],
        };
        if let Some(v) = &c.players {
            options.extend(self.alive().into_iter().filter(|&p| self.player_matches_from(v, p, item.controller, Some(item.source))).map(Target::Player));
        }
        options
    }

    pub(crate) fn tail_damage(&mut self, d: &DamageSpec, item: &StackItem, answer: Option<Action>) -> Res {
        let n = self.amount(&d.amount, item);
        let src = d
            .source
            .as_ref()
            .and_then(|s| self.defined(s, item).into_iter().find_map(|t| if let Target::Object(o) = t { Some(o) } else { None }))
            .unwrap_or(item.source);
        let targets = match &d.choose {
            None => self.who(&d.to, item),
            Some(c) => {
                let options = self.choose_options(c, item);
                if options.is_empty() {
                    return Ok(NodeResult::Done);
                }
                let pick = match answer.clone() {
                    _ if c.random => options[self.rng.below(options.len() as u64) as usize],
                    Some(Action::PickTargets { targets }) if targets.len() == 1 && options.contains(&targets[0]) => targets[0],
                    Some(a) => return Err(EngineError::Illegal(format!("要选受到伤害的一方，不能 {a:?}"))),
                    None if options.len() == 1 => options[0],
                    None => return Ok(NodeResult::Need(Decision::PickTargets { player: item.controller, source: Some(item.source), purpose: Purpose::DamageRecipient, options, min: 1, max: 1 })),
                };
                vec![pick]
            }
        };
        let answer = if d.choose.is_some() { None } else { answer };
        // 结算时分配的：由点名的牌手分，可以分给其中任意几个（只有一个也要问，可以一点不给）
        let divider = match &d.divider {
            Some(w) => self.one_player(w, item),
            None => None,
        };
        let cast_split = match (&d.to, d.divided && divider.is_none() && d.choose.is_none()) {
            (crate::card::Who::Slot(s), true) => self.cast_division(item, *s, &targets),
            _ => None,
        };
        let amounts: Vec<i32> = if let Some(a) = cast_split {
            // 施放时就分好了（601.2d）
            a
        } else if d.divided && (targets.len() > 1 || divider.is_some()) {
            let min_each = if divider.is_none() && n >= targets.len() as i32 { 1 } else { 0 };
            let spec = crate::allocate::AllocSpec::new(n, targets.clone(), min_each);
            match (answer, spec.forced()) {
                (_, Some(f)) => f,
                (Some(Action::Allocate { amounts }), None) => {
                    spec.validate(&amounts).map_err(EngineError::Illegal)?;
                    amounts
                }
                (Some(a), None) => return Err(EngineError::Illegal(format!("要分配伤害，不能 {a:?}"))),
                (None, None) => {
                    let suggested = spec.suggest();
                    return Ok(NodeResult::Need(Decision::Allocate { player: divider.unwrap_or(item.controller), source: Some(item.source), purpose: Purpose::DivideDamage, spec, suggested }));
                }
            }
        } else if d.evenly && !targets.is_empty() {
            vec![n / targets.len() as i32; targets.len()]
        } else {
            vec![n; targets.len()]
        };
        for (&t, &a) in targets.iter().zip(&amounts) {
            self.deal_damage(src, t, a, false);
        }
        let exile_ok = !d.exile_if_kicked || item.kicked;
        if let Some((who, filter)) = d.exile_if_dies.as_ref().filter(|_| exile_ok) {
            let objs: Vec<ObjectId> = match who {
                Some(w) => self.who_objects(w, item),
                None => targets.iter().zip(&amounts).filter(|(_, a)| **a > 0).filter_map(|(t, _)| if let Target::Object(o) = t { Some(*o) } else { None }).collect(),
            };
            for o in objs {
                if self.is_on_battlefield(o) && filter.as_ref().map_or(true, |v| self.card_matches(v, o, item.source, item.controller)) {
                    let turn = self.turn;
                    self.tail.exile_if_dies.push((o, turn));
                }
            }
        }
        Ok(NodeResult::Done)
    }

    /// 离开战场进坟场的要不要改为放逐（「这回合如果它将死去，改为放逐」）。
    pub(crate) fn tail_exile_instead(&self, id: ObjectId) -> bool {
        self.tail.exile_if_dies.iter().any(|&(o, turn)| o == id && turn == self.turn)
    }

    pub(crate) fn tail_counters(&mut self, c: &CounterSpec, item: &StackItem, answer: Option<Action>) -> Res {
        match &c.how {
            CounterHow::Bolster => {
                let Some(you) = self.who_players(&c.who, item).into_iter().next() else { return Ok(NodeResult::Done) };
                let mine: Vec<ObjectId> = self.permanents_of(you).into_iter().filter(|&id| self.is_creature(id)).collect();
                let Some(least) = mine.iter().map(|&id| self.chars(id).toughness.unwrap_or(0)).min() else { return Ok(NodeResult::Done) };
                let tied: Vec<ObjectId> = mine.into_iter().filter(|&id| self.chars(id).toughness.unwrap_or(0) == least).collect();
                let pick = match answer {
                    Some(Action::PickCards { cards }) => {
                        check_pick(&cards, &tied, 1, 1)?;
                        cards[0]
                    }
                    Some(a) => return Err(EngineError::Illegal(format!("要选增援的生物，不能 {a:?}"))),
                    None if tied.len() == 1 => tied[0],
                    None => return Ok(NodeResult::Need(Decision::PickCards { player: you, source: Some(item.source), purpose: Purpose::Bolster, options: tied, min: 1, max: 1 })),
                };
                for (kind, n) in &c.kinds {
                    let n = self.amount(n, item);
                    self.add_counters(pick, kind.clone(), n);
                }
            }
            CounterHow::Choose(v, may) => {
                let options = self.matching_permanents(v, item);
                // 选的人是 who 点名的牌手（Chooser$），默认是你
                let chooser = self.one_player(&c.who, item).unwrap_or(item.controller);
                let min = if *may { 0 } else { 1 };
                let pick = match answer {
                    Some(Action::PickCards { cards }) if cards.is_empty() && *may => return Ok(NodeResult::Done),
                    Some(Action::PickCards { cards }) => {
                        check_pick(&cards, &options, 1, 1)?;
                        cards[0]
                    }
                    Some(a) => return Err(EngineError::Illegal(format!("要选放在谁身上，不能 {a:?}"))),
                    None if options.is_empty() => return Ok(NodeResult::Done),
                    None if options.len() == 1 && !*may => options[0],
                    None => return Ok(NodeResult::Need(Decision::PickCards { player: chooser, source: Some(item.source), purpose: Purpose::ChooseCard, options, min, max: 1 })),
                };
                for (kind, n) in &c.kinds {
                    let n = self.amount(n, item);
                    self.add_counters(pick, kind.clone(), n);
                }
            }
            CounterHow::CopyFrom(from, each) => {
                let each = each.as_ref().map(|a| self.amount(a, item));
                let Some(src) = self.who_objects(from, item).into_iter().next() else { return Ok(NodeResult::Done) };
                let have: Vec<(CounterKind, i32)> = self.obj(src).counters.iter().filter(|(_, &n)| n > 0).map(|(k, &n)| (k.clone(), n)).collect();
                for id in self.who_objects(&c.who, item) {
                    if self.is_on_battlefield(id) {
                        for (k, n) in &have {
                            self.add_counters(id, k.clone(), each.unwrap_or(*n));
                        }
                    }
                }
            }
            CounterHow::SharedKeywords(s) => {
                // 共有的关键字在开始时数好（progress 是做到第几种）
                if (self.progress == 0 && answer.is_none()) || self.tail.each_kinds.is_none() {
                    let cards: Vec<ObjectId> = match &s.from {
                        Ok(w) => self.who_objects(w, item),
                        Err((zones, v)) => self.cards_in_zones(zones).into_iter().filter(|&id| self.card_matches(v, id, item.source, item.controller)).collect(),
                    };
                    let kinds: Vec<CounterKind> = s
                        .keywords
                        .iter()
                        .filter(|k| crate::card::Keyword::parse_simple(k).is_some_and(|kw| cards.iter().any(|&id| self.chars(id).keywords.iter().any(|h| shared_keyword_counts(&kw, h)))))
                        .map(|k| CounterKind::parse(k))
                        .collect();
                    self.tail.each_kinds = Some(kinds);
                }
                let kinds = self.tail.each_kinds.clone().unwrap_or_default();
                let n = self.amount(&s.amount, item);
                let mut answer = answer;
                while self.progress < kinds.len() {
                    let kind = kinds[self.progress].clone();
                    let on: Vec<ObjectId> = match &s.onto {
                        None => self.who_objects(&c.who, item).into_iter().filter(|&id| self.is_on_battlefield(id)).collect(),
                        Some(v) => {
                            let options = self.matching_permanents(v, item);
                            match answer.take() {
                                Some(Action::PickCards { cards }) => {
                                    check_pick(&cards, &options, 1, 1)?;
                                    vec![cards[0]]
                                }
                                Some(a) => return Err(EngineError::Illegal(format!("要选放在谁身上，不能 {a:?}"))),
                                None if options.len() <= 1 => options,
                                None => return Ok(NodeResult::Need(Decision::PickCards { player: item.controller, source: Some(item.source), purpose: Purpose::ChooseCard, options, min: 1, max: 1 })),
                            }
                        }
                    };
                    for id in on {
                        self.add_counters(id, kind.clone(), n);
                    }
                    self.progress += 1;
                }
                self.tail.each_kinds = None;
            }
            CounterHow::ExistingKind { from, each_other, only_new } => {
                let mut answer = answer;
                // 先选永久物（progress 0），再选它身上的一种（progress 1）
                if self.progress == 0 {
                    let options: Vec<ObjectId> = self.matching_permanents(from, item).into_iter().filter(|&o| self.obj(o).counters.values().any(|&n| n > 0)).collect();
                    let pick = match answer.take() {
                        Some(Action::PickCards { cards }) => {
                            check_pick(&cards, &options, 1, 1)?;
                            cards[0]
                        }
                        Some(a) => return Err(EngineError::Illegal(format!("要选一个有指示物的永久物，不能 {a:?}"))),
                        None if options.is_empty() => return Ok(NodeResult::Done),
                        None if options.len() == 1 => options[0],
                        None => return Ok(NodeResult::Need(Decision::PickCards { player: item.controller, source: Some(item.source), purpose: Purpose::ChooseCard, options, min: 1, max: 1 })),
                    };
                    self.tail.picked_obj = Some(pick);
                    self.progress = 1;
                }
                let Some(picked) = self.tail.picked_obj else { return Ok(NodeResult::Done) };
                let kinds: Vec<CounterKind> = self.obj(picked).counters.iter().filter(|(_, &n)| n > 0).map(|(k, _)| k.clone()).collect();
                let kind = match (kinds.len(), answer.take()) {
                    (0, _) => None,
                    (1, _) => Some(kinds[0].clone()),
                    (_, Some(Action::PickOptions { picks })) if picks.len() == 1 && picks[0] < kinds.len() => Some(kinds[picks[0]].clone()),
                    (_, Some(a)) => return Err(EngineError::Illegal(format!("要选指示物种类，不能 {a:?}"))),
                    (_, None) => {
                        let options = kinds.iter().map(counter_opt).collect();
                        return Ok(NodeResult::Need(Decision::PickOptions { player: item.controller, source: Some(picked), purpose: Purpose::CounterKind, options, min: 1, max: 1 }));
                    }
                };
                self.tail.picked_obj = None;
                let Some(kind) = kind else { return Ok(NodeResult::Done) };
                let onto: Vec<ObjectId> = match each_other {
                    Some(v) => self.matching_permanents(v, item).into_iter().filter(|&o| o != picked).collect(),
                    None => self.who_objects(&c.who, item).into_iter().filter(|&o| self.is_on_battlefield(o)).collect(),
                };
                for o in onto {
                    if *only_new && self.obj(o).counters.get(&kind).copied().unwrap_or(0) > 0 {
                        continue;
                    }
                    self.add_counters(o, kind.clone(), 1);
                }
            }
            CounterHow::ChooseEach(list) => {
                let chooser = self.one_player(&c.who, item).unwrap_or(item.controller);
                let mut answer = answer;
                while self.progress < list.len() {
                    let options = self.matching_permanents(&list[self.progress], item);
                    let pick = match answer.take() {
                        Some(Action::PickCards { cards }) => {
                            check_pick(&cards, &options, 1, 1)?;
                            Some(cards[0])
                        }
                        Some(a) => return Err(EngineError::Illegal(format!("要选放在谁身上，不能 {a:?}"))),
                        None if options.len() <= 1 => options.first().copied(),
                        None => return Ok(NodeResult::Need(Decision::PickCards { player: chooser, source: Some(item.source), purpose: Purpose::ChooseCard, options, min: 1, max: 1 })),
                    };
                    if let Some(o) = pick {
                        for (kind, n) in &c.kinds {
                            let n = self.amount(n, item);
                            self.add_counters(o, kind.clone(), n);
                        }
                    }
                    self.progress += 1;
                }
            }
            CounterHow::Divided(m) => {
                let objs: Vec<ObjectId> = self.who_objects(&c.who, item).into_iter().filter(|&id| self.is_on_battlefield(id)).collect();
                let Some((kind, total)) = c.kinds.first().cloned() else { return Ok(NodeResult::Done) };
                if objs.is_empty() {
                    return Ok(NodeResult::Done);
                }
                let mut answer = answer;
                let mut total = self.amount(&total, item).max(0);
                // 分至多 n 个：先选分几个（每个目标至少一个，601.2d）
                if m.up_to {
                    if self.progress == 0 {
                        let min = (objs.len() as i32).min(total);
                        let n = match answer.take() {
                            _ if min == total => total,
                            Some(Action::PickNumber { n }) if (min..=total).contains(&n) => n,
                            Some(a) => return Err(EngineError::Illegal(format!("要选分几个，不能 {a:?}"))),
                            None => return Ok(NodeResult::Need(Decision::PickNumber { player: item.controller, source: Some(item.source), purpose: Purpose::CounterAmount, min, max: total })),
                        };
                        self.tail.move_total = Some(n);
                        self.progress = 1;
                    }
                    total = self.tail.move_total.unwrap_or(0);
                }
                let targets: Vec<Target> = objs.iter().map(|&o| Target::Object(o)).collect();
                let min_each = if total >= objs.len() as i32 { 1 } else { 0 };
                let spec = crate::allocate::AllocSpec::new(total, targets, min_each);
                let amounts = match (answer, spec.forced()) {
                    (_, Some(f)) => f,
                    (Some(Action::Allocate { amounts }), None) => {
                        spec.validate(&amounts).map_err(EngineError::Illegal)?;
                        amounts
                    }
                    (Some(a), None) => return Err(EngineError::Illegal(format!("要分配指示物，不能 {a:?}"))),
                    (None, None) => {
                        let suggested = spec.suggest();
                        return Ok(NodeResult::Need(Decision::Allocate { player: item.controller, source: Some(item.source), purpose: Purpose::DivideCounters, spec, suggested }));
                    }
                };
                self.tail.move_total = None;
                for (&o, a) in objs.iter().zip(amounts) {
                    let before = self.obj(o).counters.get(&kind).copied().unwrap_or(0);
                    self.add_counters(o, kind.clone(), a);
                    let put = self.obj(o).counters.get(&kind).copied().unwrap_or(0) - before;
                    // 每放上一个就登记一条「到时移去一个」（照 Forge：一个指示物一条）
                    if let Some(t) = &m.remove_at {
                        for _ in 0..put.max(0) {
                            self.mem.delayed.push(crate::memory::Delayed {
                                source: item.source,
                                controller: item.controller,
                                trigger: Arc::new((**t).clone()),
                                remembered: vec![Target::Object(o)],
                                turn: self.turn,
                                this_turn: false,
                                next_turn: false,
                                spawn: item.ctx.clone(),
                                players: None,
                                amount: None,
                                created: self.timestamp,
                            });
                        }
                    }
                }
            }
            CounterHow::TriggeredMap(each) => {
                let each = each.as_ref().map(|a| self.amount(a, item));
                let objs: Vec<ObjectId> = self.who_objects(&c.who, item).into_iter().filter(|&id| self.is_on_battlefield(id)).collect();
                for &id in &objs {
                    for (k, n) in &item.ctx.counters {
                        self.add_counters(id, k.clone(), each.unwrap_or(*n));
                    }
                }
            }
            CounterHow::DividedRandomly => {
                let objs: Vec<ObjectId> = self.who_objects(&c.who, item).into_iter().filter(|&id| self.is_on_battlefield(id)).collect();
                let Some((kind, total)) = c.kinds.first().cloned() else { return Ok(NodeResult::Done) };
                if objs.is_empty() {
                    return Ok(NodeResult::Done);
                }
                let total = self.amount(&total, item).max(0);
                let mut counts = vec![0; objs.len()];
                for _ in 0..total {
                    counts[self.rng.below(objs.len() as u64) as usize] += 1;
                }
                for (&o, n) in objs.iter().zip(counts) {
                    if n > 0 {
                        self.add_counters(o, kind.clone(), n);
                    }
                }
            }
            CounterHow::PickKind(s) => {
                let mut answer = answer;
                // 先从符合的里选放在谁身上（选好的记在 picked_obj，接着问种类）
                let objs: Vec<ObjectId> = match &s.onto {
                    Some(v) => {
                        if self.tail.picked_obj.is_none() {
                            let options = self.matching_permanents(v, item);
                            let pick = match answer.take() {
                                Some(Action::PickCards { cards }) => {
                                    check_pick(&cards, &options, 1, 1)?;
                                    cards[0]
                                }
                                Some(a) => return Err(EngineError::Illegal(format!("要选放在谁身上，不能 {a:?}"))),
                                None if options.is_empty() => return Ok(NodeResult::Done),
                                None if options.len() == 1 => options[0],
                                None => return Ok(NodeResult::Need(Decision::PickCards { player: item.controller, source: Some(item.source), purpose: Purpose::ChooseCard, options, min: 1, max: 1 })),
                            };
                            self.tail.picked_obj = Some(pick);
                        }
                        self.tail.picked_obj.into_iter().collect()
                    }
                    None => self.who_objects(&c.who, item).into_iter().filter(|&id| self.is_on_battlefield(id)).collect(),
                };
                if objs.is_empty() {
                    return Ok(NodeResult::Done);
                }
                // 固定的那几种先放（只放一次）
                if self.progress == 0 && answer.is_none() {
                    for &id in &objs {
                        for (kind, n) in &c.kinds {
                            let n = self.amount(n, item);
                            self.add_counters(id, kind.clone(), n);
                        }
                    }
                }
                let groups: Vec<Vec<ObjectId>> = if s.per_object { objs.iter().map(|&o| vec![o]).collect() } else { vec![objs.clone()] };
                let n = self.amount(&s.count, item).max(0) as usize;
                // 每组要问几次：互不相同的一次问完，否则一次一个
                let steps = if s.different { 1 } else { n };
                let each = self.amount(&s.each, item);
                while self.progress < groups.len() * steps {
                    let g = groups[self.progress / steps.max(1)].clone();
                    let avail: Vec<CounterKind> = s.options.iter().filter(|k| !s.unique || g.iter().all(|&o| self.obj(o).counters.get(*k).copied().unwrap_or(0) == 0)).cloned().collect();
                    let want = if s.different { n.min(avail.len()) } else { 1.min(avail.len()) };
                    let picks: Vec<CounterKind> = if want == 0 {
                        vec![]
                    } else if s.random {
                        let mut pool = avail.clone();
                        self.rng.shuffle(&mut pool);
                        pool.truncate(want);
                        pool
                    } else if avail.len() == want {
                        avail.clone()
                    } else {
                        match answer.take() {
                            Some(Action::PickOptions { picks }) => {
                                let mut u = picks.clone();
                                u.sort_unstable();
                                u.dedup();
                                if u.len() != want || u.iter().any(|&i| i >= avail.len()) {
                                    return Err(EngineError::Illegal(format!("要选 {want} 种不同的指示物")));
                                }
                                u.into_iter().map(|i| avail[i].clone()).collect()
                            }
                            Some(a) => return Err(EngineError::Illegal(format!("要选指示物种类，不能 {a:?}"))),
                            None => {
                                let options = avail.iter().map(counter_opt).collect();
                                return Ok(NodeResult::Need(Decision::PickOptions { player: item.controller, source: Some(g[0]), purpose: Purpose::CounterKind, options, min: want, max: want }));
                            }
                        }
                    };
                    for &id in &g {
                        for k in &picks {
                            self.add_counters(id, k.clone(), each);
                        }
                    }
                    self.progress += 1;
                }
                self.tail.picked_obj = None;
            }
            CounterHow::EachKindAmong { among, onto, alt } => {
                // 种类在开始时数好，放的过程中新出现的种类不算
                if (self.progress == 0 && answer.is_none()) || self.tail.each_kinds.is_none() {
                    let mut kinds: Vec<CounterKind> = Vec::new();
                    for id in self.matching_permanents(among, item) {
                        for (k, &n) in &self.obj(id).counters {
                            if n > 0 && !kinds.contains(k) {
                                kinds.push(k.clone());
                            }
                        }
                    }
                    self.tail.each_kinds = Some(kinds);
                }
                let kinds = self.tail.each_kinds.clone().unwrap_or_default();
                let mut answer = answer;
                while self.progress < kinds.len() {
                    let kind = kinds[self.progress].clone();
                    match onto {
                        Some(v) => {
                            let options: Vec<ObjectId> = self.matching_permanents(v, item);
                            let pick = match answer.take() {
                                Some(Action::PickCards { cards }) => {
                                    check_pick(&cards, &options, 1, 1)?;
                                    Some(cards[0])
                                }
                                Some(a) => return Err(EngineError::Illegal(format!("要选放在谁身上，不能 {a:?}"))),
                                None if options.len() <= 1 => options.first().copied(),
                                None => return Ok(NodeResult::Need(Decision::PickCards { player: item.controller, source: Some(item.source), purpose: Purpose::ChooseCard, options, min: 1, max: 1 })),
                            };
                            if let Some(o) = pick {
                                self.add_counters(o, kind, 1);
                            }
                        }
                        None => {
                            let put = match alt {
                                Some(a) if *a != kind => match answer.take() {
                                    // 选项 0＝这一种，1＝改放 alt；不选＝不放（「你可以」）
                                    Some(Action::PickOptions { picks }) => match picks.as_slice() {
                                        [] => None,
                                        [0] => Some(kind),
                                        [1] => Some(a.clone()),
                                        _ => return Err(EngineError::Illegal("指示物种类选项越界".into())),
                                    },
                                    Some(x) => return Err(EngineError::Illegal(format!("要选指示物种类，不能 {x:?}"))),
                                    None => {
                                        let opts = vec![counter_opt(&kind), counter_opt(a)];
                                        return Ok(NodeResult::Need(Decision::PickOptions { player: item.controller, source: Some(item.source), purpose: Purpose::CounterKind, options: opts, min: 0, max: 1 }));
                                    }
                                },
                                _ => Some(kind),
                            };
                            if let Some(k) = put {
                                let objs: Vec<ObjectId> = self.who_objects(&c.who, item).into_iter().filter(|&id| self.is_on_battlefield(id)).collect();
                                for id in objs {
                                    self.add_counters(id, k.clone(), 1);
                                }
                            }
                        }
                    }
                    self.progress += 1;
                }
                self.tail.each_kinds = None;
            }
            CounterHow::Adapt | CounterHow::Monstrosity => {
                for id in self.who_objects(&c.who, item) {
                    if !self.is_on_battlefield(id) {
                        continue;
                    }
                    if c.how == CounterHow::Adapt && self.obj(id).counters.get(&CounterKind::P1P1).copied().unwrap_or(0) > 0 && !self.stx_can_adapt(id) {
                        continue;
                    }
                    if c.how == CounterHow::Monstrosity && self.tail.monstrous.contains(&id) {
                        continue;
                    }
                    let mut amount = 0;
                    for (kind, n) in &c.kinds {
                        let n = self.amount(n, item);
                        amount = n;
                        self.add_counters(id, kind.clone(), n);
                    }
                    if c.how == CounterHow::Monstrosity {
                        self.tail.monstrous.push(id);
                        self.emit(Event::BecameMonstrous { card: id, amount });
                    } else {
                        let player = self.obj(id).controller;
                        self.trx_mechanic(crate::card::trigger::modes::Mechanic::Adapted, player, Some(id), 0);
                    }
                }
            }
            CounterHow::Plain => {
                let objs: Vec<ObjectId> = self.who_objects(&c.who, item).into_iter().filter(|&id| self.is_on_battlefield(id)).collect();
                if c.divided && objs.len() > 1 {
                    let Some((kind, total)) = c.kinds.first().cloned() else { return Ok(NodeResult::Done) };
                    let total = self.amount(&total, item);
                    let targets: Vec<Target> = objs.iter().map(|&o| Target::Object(o)).collect();
                    let min_each = if total >= objs.len() as i32 { 1 } else { 0 };
                    let spec = crate::allocate::AllocSpec::new(total, targets, min_each);
                    let amounts = match (answer, spec.forced()) {
                        (_, Some(f)) => f,
                        (Some(Action::Allocate { amounts }), None) => {
                            spec.validate(&amounts).map_err(EngineError::Illegal)?;
                            amounts
                        }
                        (Some(a), None) => return Err(EngineError::Illegal(format!("要分配指示物，不能 {a:?}"))),
                        (None, None) => {
                            let suggested = spec.suggest();
                            return Ok(NodeResult::Need(Decision::Allocate { player: item.controller, source: Some(item.source), purpose: Purpose::DivideCounters, spec, suggested }));
                        }
                    };
                    for (&o, a) in objs.iter().zip(amounts) {
                        self.add_counters(o, kind.clone(), a);
                    }
                    return Ok(NodeResult::Done);
                }
                for &id in &objs {
                    for (kind, n) in &c.kinds {
                        let n = self.amount(n, item);
                        self.add_counters(id, kind.clone(), n);
                    }
                }
                for p in self.who_players(&c.who, item) {
                    for (kind, n) in &c.kinds {
                        let n = self.amount(n, item);
                        self.add_player_counter(p, kind.clone(), n);
                    }
                }
            }
        }
        Ok(NodeResult::Done)
    }

    /// 把一个进战场的永久物直接放进战斗（不算宣告进攻，508.4）。
    pub(crate) fn tail_join_attack(&mut self, id: ObjectId, how: &AttackAs, item: &StackItem) {
        if self.combat.is_none() || !self.is_on_battlefield(id) || !self.is_creature(id) {
            return;
        }
        let ctl = self.obj(id).controller;
        let defender = match how {
            // 508.4：未点名进攻对象（Attacking$ True，如通天晓、猪神、阿列莎）由操控者自由选防御者，不强绑触发源
            AttackAs::Auto => self.mid_pick_defender(ctl, Some(id)),
            AttackAs::Defined(w) => self.who(w, item).into_iter().find(|t| match t {
                Target::Player(p) => *p != ctl && !self.player(*p).lost,
                Target::Object(o) => self.is_on_battlefield(*o) && self.obj(*o).controller != ctl,
            }),
        };
        if let (Some(d), Some(c)) = (defender, self.combat.as_mut()) {
            if !c.attackers.iter().any(|(a, _)| *a == id) {
                c.attackers.push((id, d));
            }
        }
    }

    /// 「每位牌手各看/放逐其牌库顶」：轮流做，前一位要回答的问完了才轮到下一位（Forge DigEffect 对每位 Defined 牌手各做一遍）
    pub(crate) fn tail_dig(&mut self, d: &DigSpec, item: &StackItem, answer: Option<Action>) -> Res {
        let mut queue = match self.dig_players.take() {
            Some((src, q)) if src == item.source && !q.is_empty() => q,
            _ => {
                self.dig_chosen.clear();
                self.who_players(&d.who, item)
            }
        };
        let mut answer = answer;
        while let Some(&p) = queue.first() {
            match self.tail_dig_for(d, item, answer.take(), p) {
                Ok(NodeResult::Done) => {
                    queue.remove(0);
                }
                other => {
                    self.dig_players = Some((item.source, queue));
                    return other;
                }
            }
        }
        Ok(NodeResult::Done)
    }

    fn tail_dig_for(&mut self, d: &DigSpec, item: &StackItem, answer: Option<Action>, p: PlayerId) -> Res {
        // 第二段：挑完了，剩下的等牌手排好顺序放底（order::library）
        if !self.dig_rest.is_empty() {
            let rest = std::mem::take(&mut self.dig_rest);
            return match self.put_on_bottom_in_order(p, item.source, rest.clone(), answer)? {
                crate::order::LibraryOrder::Done => Ok(NodeResult::Done),
                crate::order::LibraryOrder::Ask(q) => {
                    self.dig_rest = rest;
                    Ok(NodeResult::Need(q))
                }
            };
        }
        let n = self.amount(&d.dig, item).max(0) as usize;
        let looked: Vec<ObjectId> = if d.from_bottom { self.player(p).library.iter().take(n).copied().collect() } else { self.player(p).library.iter().rev().take(n).copied().collect() };
        let mut fits: Vec<ObjectId> = looked.iter().copied().filter(|&c| d.valid.as_ref().map_or(true, |v| self.card_matches(v, c, item.source, item.controller))).collect();
        // 没写 Choser$ 就是效果的操控者看、挑（Forge DigEffect 默认 activator）：「看目标对手牌库顶五张，把一张置入其坟场」挑的是你
        let chooser = match &d.chooser {
            Some(w) => self.one_player(w, item).unwrap_or(item.controller),
            None => item.controller,
        };
        // 看过的牌：亮出的所有人都知道，不然是看的那个人知道
        let viewer = match &d.looker {
            Some(w) => self.one_player(w, item).unwrap_or(chooser),
            None => chooser,
        };
        if answer.is_none() {
            if d.reveal {
                self.emit(Event::Revealed { player: p, cards: looked.clone() });
            } else if !(d.change.is_none() && d.valid.is_none() && d.to == Zone::Exile && d.opts.face_down && !d.opts.may_look) {
                // 「将你的牌库顶牌面朝下放逐」没让任何人看（博默区讯使）：整叠直接放逐、没有挑的，不算看过
                self.note_seen(viewer, &looked);
            }
        }
        self.dig_looked.clear();
        // 每种双色组合各一张：只挑正好两色的，每种组合的第一张排前面（下限按有几种组合算）
        let mut pairs = 0;
        if d.color_pairs {
            fits.retain(|&c| self.chars(c).colors.len() == 2);
            let mut seen: Vec<Vec<crate::mana::Color>> = Vec::new();
            let (first, rest): (Vec<ObjectId>, Vec<ObjectId>) = fits.iter().partition(|&&c| {
                let cs = self.color_pair_of(c);
                let fresh = !seen.contains(&cs);
                if fresh {
                    seen.push(cs);
                }
                fresh
            });
            pairs = seen.len();
            fits = first.into_iter().chain(rest).collect();
        }
        let k = match &d.change {
            None => fits.len(),
            Some(a) => (self.amount(a, item).max(0) as usize).min(fits.len()),
        };
        let min = if d.color_pairs {
            pairs.min(k)
        } else if d.optional || !d.rules.is_empty() {
            0
        } else {
            k
        };
        // 看了几张是公开的。整叠直接翻到公开区（「放逐牌库顶三张」）、随机挑的不算看
        let all_public = min == k && k == looked.len() && matches!(d.to, Zone::Exile | Zone::Graveyard | Zone::Battlefield) && !d.opts.face_down;
        let blind = d.change.is_none() && d.valid.is_none() && d.to == Zone::Exile && d.opts.face_down && !d.opts.may_look;
        if answer.is_none() && !d.reveal && !d.random && !looked.is_empty() && !all_public && !blind {
            self.emit(Event::LookedAtLibrary { viewer, player: p, cards: looked.clone() });
        }
        let chosen: Vec<ObjectId> = if d.random {
            let mut o = fits.clone();
            self.rng.shuffle(&mut o);
            o.into_iter().take(k).collect()
        } else {
            match answer.clone() {
                Some(Action::PickCards { cards }) => {
                    check_pick(&cards, &fits, min, k)?;
                    if !d.rules.iter().all(|r| self.pick_rule_ok(r, &cards, item)) {
                        return Err(EngineError::Illegal("挑的这组牌不合卡面的搭配要求".into()));
                    }
                    let mut ps: Vec<Vec<crate::mana::Color>> = cards.iter().map(|&c| self.color_pair_of(c)).collect();
                    ps.sort();
                    ps.dedup();
                    if d.color_pairs && ps.len() != cards.len() {
                        return Err(EngineError::Illegal("每种双色组合只能挑一张".into()));
                    }
                    cards
                }
                Some(Action::PickOptions { .. }) if d.rest_optional => fits.clone(),
                Some(a) => return Err(EngineError::Illegal(format!("要选牌，不能 {a:?}"))),
                // 有条件、可一张都不符合：照样问一次（候选是空的），让他看到这几张（已亮给所有人的不用）
                None if min == k && k == fits.len() && (d.rules.is_empty() || k == 0) && !(fits.is_empty() && d.valid.is_some() && !looked.is_empty() && !d.reveal && viewer == chooser) => fits.clone(),
                None => {
                    // 挑的人自己也看了这几张（或已亮给所有人）：整叠一起摊给他，挑不了的也看得到
                    if d.reveal || viewer == chooser {
                        self.dig_looked = looked;
                    }
                    return Ok(NodeResult::Need(Decision::PickCards { player: chooser, source: Some(item.source), purpose: Purpose::Dig, options: fits, min, max: k }));
                }
            }
        };
        let rest_preview: Vec<ObjectId> = looked.iter().copied().filter(|c| !chosen.contains(c)).collect();
        // 剩下的「可以」放去第二个地方：先问（挑的那部分是定死的，不用问）
        let mut rest_stays = false;
        if d.rest_optional && !rest_preview.is_empty() {
            match &answer {
                Some(Action::PickOptions { picks }) => rest_stays = picks != &[0],
                _ => {
                    let here = self.obj(rest_preview[0]).zone;
                    let options = vec![
                        crate::decision::Opt::Destination { zone: d.rest_to, pos: if d.rest_top { 0 } else { -1 }, keep: false },
                        crate::decision::Opt::Destination { zone: here, pos: 0, keep: true },
                    ];
                    self.tail.dest_subjects = rest_preview.clone();
                    return Ok(NodeResult::Need(Decision::PickOptions { player: chooser, source: Some(item.source), purpose: Purpose::ChooseDestination, options, min: 1, max: 1 }));
                }
            }
        }
        self.tail.dest_subjects.clear();
        // 挑中的牌亮给所有人（Forge DigEffect：有 ChangeValid 且没写 NoReveal$）；已经把看的牌全亮过的不重复
        if d.reveal_chosen && !d.reveal && !d.random && !chosen.is_empty() {
            self.emit(Event::Revealed { player: chooser, cards: chosen.clone() });
        }
        let exiler = match &d.exiler {
            Some(w) => self.one_player(w, item),
            None => None,
        };
        let mut moved: Vec<ObjectId> = Vec::new();
        for &c in &chosen {
            if d.to == Zone::Library {
                if let Some(new) = self.move_object(c, Zone::Library, MoveOpts { bottom: !d.to_top, ..MoveOpts::default() }) {
                    self.dig_chosen.push(new);
                }
            } else if let Some(new) = self.tail_enter(c, d.to, &d.opts, item) {
                self.dig_chosen.push(new);
                moved.push(new);
                if let (Some(x), true) = (exiler, self.tail.face_down.contains_key(&new)) {
                    self.tail.face_down.insert(new, vec![x]);
                }
                if let Some(how) = &d.opts.attacking {
                    self.tail_join_attack(new, how, item);
                }
            }
        }
        if d.imprint_looked {
            self.imprint(item.source, moved.iter().copied().chain(rest_preview.iter().copied()));
        }
        if rest_stays {
            for c in rest_preview {
                self.emit_library_placed(c, false);
            }
            return Ok(NodeResult::Done);
        }
        let mut rest: Vec<ObjectId> = looked.into_iter().filter(|c| !chosen.contains(c)).collect();
        // 放底的顺序由牌手排（order::library）；随机放底的不问
        if d.rest_to == Zone::Library && !d.rest_top && !d.rest_random && rest.len() > 1 {
            return match self.put_on_bottom_in_order(p, item.source, rest.clone(), None)? {
                crate::order::LibraryOrder::Done => Ok(NodeResult::Done),
                crate::order::LibraryOrder::Ask(q) => {
                    self.dig_rest = rest;
                    Ok(NodeResult::Need(q))
                }
            };
        }
        if d.rest_random {
            self.rng.shuffle(&mut rest);
        }
        if d.rest_to == Zone::Library && d.rest_top {
            // 放回顶上：倒着放，原来最上面的仍在最上面
            rest.reverse();
        }
        for c in rest {
            if self.obj(c).zone == Zone::Library && d.rest_to == Zone::Library && d.rest_top {
                // 本来就在顶上几张里，挪到最上面即可
                let lib = &mut self.player_mut(p).library;
                lib.retain(|&x| x != c);
                lib.push(c);
                self.emit_library_placed(c, false);
                continue;
            }
            self.move_object(c, d.rest_to, MoveOpts { bottom: !d.rest_top, ..MoveOpts::default() });
        }
        Ok(NodeResult::Done)
    }

    pub(crate) fn tail_token(&mut self, t: &TokenSpec, item: &StackItem) -> Res {
        if t.extra.is_empty() {
            return self.tail_token_one(t, item);
        }
        // 一次产生几种：每种各来一遍，但算同一批（同一件事，「另外再产生一个」只多给一次）
        let batch = self.begin_token_batch();
        let mut res = Ok(NodeResult::Done);
        for s in t.extra.iter().chain(std::iter::once(&t.script)) {
            let one = TokenSpec { script: s.clone(), extra: vec![], ..t.clone() };
            res = self.tail_token_one(&one, item);
            if res.is_err() {
                break;
            }
        }
        self.end_token_batch(batch);
        res
    }

    fn tail_token_one(&mut self, t: &TokenSpec, item: &StackItem) -> Res {
        let Some(def) = self.token_def(item.source, &t.script) else { return Ok(NodeResult::Done) };
        let def = if t.power.is_some() || t.toughness.is_some() {
            let base = def.pt.unwrap_or((0, 0));
            let p = t.power.as_ref().map_or(base.0, |a| self.amount(a, item));
            let tough = t.toughness.as_ref().map_or(base.1, |a| self.amount(a, item));
            Arc::new(CardDef { pt: Some((p, tough)), ..(*def).clone() })
        } else {
            def
        };
        let paid_exiled: Vec<ObjectId> = self.cnt_paid_exiled(item.source);
        let def = match t.more.as_deref() {
            None => def,
            Some(m) => {
                let mut d = (*def).clone();
                let mem = self.memory(item.source).cloned().unwrap_or_default();
                if m.chosen_colors {
                    d.colors = mem.chosen_colors.clone();
                }
                if m.chosen_type {
                    if let Some(ty) = mem.chosen_types.first() {
                        d.types.subtypes.push(ty.clone());
                        d.name = ty.clone();
                    }
                }
                if m.triggers_from_paid_exiled {
                    for &c in &paid_exiled {
                        d.triggers.extend(self.obj(c).def.triggers.iter().cloned());
                    }
                }
                Arc::new(d)
            }
        };
        let n = self.amount(&t.amount, item);
        let mut owners: Vec<PlayerId> = Vec::new();
        for tg in self.who(&t.owner, item) {
            let p = match tg {
                Target::Player(p) => p,
                Target::Object(o) => self.obj(o).controller,
            };
            if !owners.contains(&p) && !self.player(p).lost {
                owners.push(p);
            }
        }
        let attach = t.attach_to.as_ref().and_then(|w| self.who_objects(w, item).into_iter().find(|&o| self.is_on_battlefield(o)));
        let mut made = Vec::new();
        let batch = self.begin_token_batch();
        for owner in owners {
            let n = self.replace_amount(crate::keywords::ReplQuery::Token { player: owner, def: &def }, n);
            for _ in 0..n {
                let Some(id) = self.create_token(owner, def.clone(), t.tapped) else { break };
                made.push(id);
            }
        }
        self.end_token_batch(batch);
        for &id in &made {
            if let Some(how) = &t.attacking {
                self.tail_join_attack(id, how, item);
            }
            if let Some(a) = attach {
                if self.is_on_battlefield(a) && self.is_on_battlefield(id) {
                    self.obj_mut(id).attached_to = Some(a);
                    self.emit(Event::Attached { card: id, to: a });
                }
            }
        }
        // 记住付费时放逐的牌（跟到它现在的样子）
        if t.more.as_ref().is_some_and(|m| m.remember_paid_exiled) {
            let now: Vec<Target> = paid_exiled
                .iter()
                .map(|&c| {
                    let mut id = c;
                    while let Some(n) = self.obj(id).moved_to {
                        id = n;
                    }
                    Target::Object(id)
                })
                .collect();
            for &id in &made {
                self.remember(id, now.clone());
            }
        }
        if !t.pump_keywords.is_empty() && !made.is_empty() {
            self.add_timed(made, t.pump_keywords.iter().cloned().map(Mod::AddKeyword).collect(), vec![Until::EndOfTurn]);
        }
        Ok(NodeResult::Done)
    }

    pub(crate) fn tail_animate(&mut self, a: &AnimateSpec, item: &StackItem) -> Res {
        let src = item.source;
        let affected: Vec<ObjectId> = match (&a.all, &a.who) {
            (Some(v), _) => self.matching_permanents(v, item),
            (None, Some(w)) => {
                // 点名「某区里符合条件的牌」的（未动盛宴案、奇希斯：「你坟墓场中的……牌获得『……』」）就是给那个区里的牌；
                // 别的写法指的是永久物，离了战场的不跟过去
                // 永久改动作用于那张牌，不论它在哪个区（crate::digital）
                let zoned = matches!(w, Who::Defined(Defined::ValidIn { zones, .. }) if !zones.contains(&Zone::Battlefield)) || a.duration == crate::card::duration::Duration::Perpetual;
                // 刚放逐的那张牌「获得……」（先知阿兰多、泰甘：给放逐区里的牌加触发／延缓）：它就在放逐区里，照给；
                // 堆叠上的咒语「获得……」（撒拉模范、利爪里瓦兹：从坟墓场施放的咒语获得「死去时放逐」）也照给，成为永久物后跟过去
                self.who_objects(w, item).into_iter().filter(|&id| zoned || self.is_on_battlefield(id) || matches!(self.obj(id).zone, Zone::Exile | Zone::Stack)).collect()
            }
            (None, None) => vec![],
        };
        // 只改这些牌手拥有的（AnimateAll 的 Defined$）
        let affected: Vec<ObjectId> = match a.more.as_ref().and_then(|m| m.owner.as_ref()) {
            Some(w) => {
                let owners = self.who_players(w, item);
                affected.into_iter().filter(|&id| owners.contains(&self.obj(id).owner)).collect()
            }
            None => affected,
        };
        if affected.is_empty() {
            return Ok(NodeResult::Done);
        }
        let _ = src;
        let Some(until) = self.until_for(a.duration, item) else { return Ok(NodeResult::Done) };
        let mut mods = Vec::new();
        // 又给出它自己的获得异能：此刻编这一层（card/effects/variants.rs 的 LazyGrant）
        for l in a.more.iter().flat_map(|m| m.lazy.iter()) {
            use crate::card::activated::{AbilityLine, Granted};
            let g = if l.trigger {
                crate::card::TriggerDef::compile(&l.body, &l.svars).ok().map(Granted::Trigger)
            } else {
                match crate::card::activated::compile_ability_line(&l.body, &l.svars) {
                    Ok(AbilityLine::Activated(x)) => Some(Granted::Activated(x)),
                    Ok(AbilityLine::Mana(m)) => Some(Granted::Mana(m)),
                    Err(_) => None,
                }
            };
            if let Some(g) = g {
                mods.push(Mod::Grant(Box::new(g)));
            }
        }
        if let Some(p) = &a.power {
            mods.push(Mod::SetPower(Amount::Fixed(self.amount(p, item))));
        }
        if let Some(t) = &a.toughness {
            mods.push(Mod::SetToughness(Amount::Fixed(self.amount(t, item))));
        }
        // 有时限的效果不记来源：来源选的类别在结算这一刻换成真类别
        for md in &a.mods {
            match md {
                Mod::Tail(t) => match **t {
                    crate::card::effects::misc::TailMod::AddChosenType(i) => mods.extend(self.chosen_type_mod(i, src)),
                    _ => mods.push(md.clone()),
                },
                _ => mods.push(md.clone()),
            }
        }
        if let Some(m) = &a.more {
            // 「只有你可以起动这个异能」：获得的起动式异能只归这个效果的操控者起动
            if m.transfer_activator {
                for md in mods.iter_mut() {
                    if let Mod::Grant(g) = md {
                        if let crate::card::activated::Granted::Activated(act) = g.as_mut() {
                            act.ability = crate::card::activated::limits::only_activator(act.ability.clone(), item.controller);
                        }
                    }
                }
            }
            // 失去起动这个效果的那条卡面异能：按异能内容找它是第几条
            if m.lose_this {
                if let Some(i) = item.ability.as_ref().and_then(|ab| self.obj(src).def.activated.iter().position(|x| x.ability == **ab)) {
                    mods.push(Mod::Tail(Box::new(crate::card::effects::misc::TailMod::LoseActivated(i))));
                }
            }
            if let Some(cost) = &m.revert {
                let ability = Ability { slots: vec![], nodes: vec![Node { effect: crate::card::effects::misc::tail(crate::card::effects::misc::TailEffect::EndAnimate), condition: None, optional: false }], modes: None };
                let act = crate::card::Activated { cost: cost.clone(), ability, sorcery_speed: false, zone: Zone::Battlefield, once_per_turn: false };
                mods.push(Mod::Grant(Box::new(crate::card::activated::Granted::Activated(act))));
            }
        }
        let on_stack = !mods.is_empty() && affected.iter().any(|&id| self.obj(id).zone == Zone::Stack);
        if a.duration == crate::card::duration::Duration::UntilFaceUp {
            for id in affected {
                self.add_timed(vec![id], mods.clone(), vec![Until::FaceUp(id)]);
            }
            self.refresh();
            return Ok(NodeResult::Done);
        }
        self.add_timed(affected, mods, until);
        // 永久物咒语作为咒语获得的，成为永久物后还在（crate::statics::zone_chars::stx_carry_from_stack）
        if on_stack {
            let ts = self.effects.last().map(|e| e.timestamp).unwrap_or(0);
            self.stx.carry.push(ts);
        }
        if let Some(spec) = a.more.as_ref().and_then(|m| m.replacements.as_ref()) {
            let f = crate::card::effects::flow::FlowEffect::CreateEffect(spec.clone());
            self.exec_flow(&f, item, None)?;
        }
        self.refresh();
        Ok(NodeResult::Done)
    }

    /// 触手虫：结束给了来源这条「结束此效果」异能的那个持续效果（它不再是灵气，结附随状态动作解除）。
    pub(crate) fn tail_end_animate(&mut self, item: &StackItem) -> Res {
        let Some(ab) = item.ability.clone() else { return Ok(NodeResult::Done) };
        let src = item.source;
        let hit = |m: &Mod| matches!(m, Mod::Grant(g) if matches!(g.as_ref(), crate::card::activated::Granted::Activated(a) if a.ability == *ab));
        let ended: Vec<u64> = self.effects.iter().filter(|e| e.affected.contains(&src) && e.mods.iter().any(hit)).map(|e| e.timestamp).collect();
        if ended.is_empty() {
            return Ok(NodeResult::Done);
        }
        self.effects.retain(|e| !ended.contains(&e.timestamp));
        self.fx.timed.retain(|(t, _)| !ended.contains(t));
        self.refresh();
        Ok(NodeResult::Done)
    }

    pub(crate) fn tail_discard(&mut self, d: &DiscardSpec, item: &StackItem, answer: Option<Action>) -> Res {
        if self.progress == 0 && answer.is_none() {
            self.tail.revealed = None;
        }
        let players = self.who_players(&d.who, item);
        let mut answer = answer;
        while self.progress < players.len() {
            let p = players[self.progress];
            let hand = self.player(p).hand.clone();
            // 先由他亮出几张
            if let (Some(k), None) = (&d.reveal, &self.tail.revealed) {
                let k = (self.amount(k, item).max(0) as usize).min(hand.len());
                let shown = match answer.take() {
                    Some(Action::PickCards { cards }) => {
                        check_pick(&cards, &hand, k, k)?;
                        cards
                    }
                    Some(a) => return Err(EngineError::Illegal(format!("要选亮出的牌，不能 {a:?}"))),
                    None if k == hand.len() => hand.clone(),
                    None => return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(item.source), purpose: Purpose::Reveal, options: hand, min: k, max: k })),
                };
                self.emit(Event::Revealed { player: p, cards: shown.clone() });
                self.tail.revealed = Some(shown);
            } else if d.reveal.is_none() && d.you_choose && self.tail.revealed.is_none() {
                self.emit(Event::Revealed { player: p, cards: hand.clone() });
                self.tail.revealed = Some(hand.clone());
            }
            let pool = self.tail.revealed.clone().unwrap_or(hand);
            let options: Vec<ObjectId> = pool.into_iter().filter(|&c| d.valid.as_ref().map_or(true, |v| self.card_matches(v, c, item.source, item.controller))).collect();
            let n = self.amount(&d.amount, item).max(0) as usize;
            let k = if d.any_number { options.len() } else { n.min(options.len()) };
            let min = if d.any_number || d.up_to { 0 } else { k };
            let chooser = match &d.chooser {
                Some(w) => self.one_player(w, item).unwrap_or(item.controller),
                None if d.you_choose => item.controller,
                None => p,
            };
            // 亮给别人挑（思绪掠夺、强取）：没得挑（全是地）或只能挑那一张时也照样问一次，
            // 挑的人借这一问看到亮出的整手牌（Game::pending_revealed）；不然直接跳过，他什么都没看到
            let shown_to_chooser = chooser != p && self.tail.revealed.is_some();
            let cards = match answer.take() {
                // 随机弃：从符合的里随机挑
                _ if d.random => {
                    let mut o = options;
                    self.rng.shuffle(&mut o);
                    o.truncate(k);
                    o
                }
                Some(Action::PickCards { cards }) => {
                    check_pick(&cards, &options, min, k)?;
                    cards
                }
                Some(a) => return Err(EngineError::Illegal(format!("要选弃哪几张，不能 {a:?}"))),
                None if min == k && k == options.len() && !shown_to_chooser => options,
                None => return Ok(NodeResult::Need(Decision::PickCards { player: chooser, source: Some(item.source), purpose: Purpose::Discard, options, min, max: k })),
            };
            for c in cards {
                self.discard_card(p, c);
            }
            self.tail.revealed = None;
            self.progress += 1;
        }
        Ok(NodeResult::Done)
    }

    pub(crate) fn tail_at_eot(&mut self, action: EotAction, what: &EotWhat, own_mark: bool, cond: Option<&crate::card::ability::Condition>, item: &StackItem) -> Res {
        let events = if own_mark { self.mem.capture.take().unwrap_or_default() } else { self.mem.capture.clone().unwrap_or_default() };
        let objs: Vec<ObjectId> = match what {
            EotWhat::Objects(w) => self.who_objects(w, item),
            EotWhat::Changed => events.iter().filter_map(|e| if let Event::ZoneChanged { to, to_zone: Zone::Battlefield, .. } = e { Some(*to) } else { None }).collect(),
            EotWhat::Tokens => events.iter().filter_map(|e| if let Event::TokenCreated { card, .. } = e { Some(*card) } else { None }).collect(),
        };
        let late = self.step >= Step::End;
        for card in objs {
            if self.is_on_battlefield(card) {
                self.tail.at_eot.push(EotEntry { source: self.resolving_source(), card, action, turn: self.turn, late, cond: cond.cloned() });
            }
        }
        Ok(NodeResult::Done)
    }

    /// 结束步骤开始：到期的「回合结束时处理」变成触发。
    pub(crate) fn tail_end_step(&mut self, turn: u32) {
        if self.tail.at_eot.is_empty() {
            return;
        }
        let (due, keep): (Vec<EotEntry>, Vec<EotEntry>) = std::mem::take(&mut self.tail.at_eot).into_iter().partition(|e| !(e.late && e.turn == turn));
        self.tail.at_eot = keep;
        for e in due {
            if !self.is_on_battlefield(e.card) {
                continue;
            }
            let me = Who::Defined(Defined::Itself);
            let effect = match e.action {
                EotAction::Exile => Effect::Move { who: me, origin: Some(vec![Zone::Battlefield]), to: Zone::Exile, tapped: false, bottom: false, shuffle: false },
                EotAction::ReturnToHand => Effect::Move { who: me, origin: Some(vec![Zone::Battlefield]), to: Zone::Hand, tapped: false, bottom: false, shuffle: false },
                EotAction::ShuffleIntoLibrary => Effect::Move { who: me, origin: Some(vec![Zone::Battlefield]), to: Zone::Library, tapped: false, bottom: false, shuffle: true },
                EotAction::Destroy => Effect::Destroy { who: me },
                EotAction::Sacrifice => Effect::Sacrifice { valid: ValidExpr::self_only(), amount: Amount::Fixed(1), who: Who::Defined(Defined::You) },
            };
            let ability = Ability { slots: vec![], nodes: vec![Node { effect, condition: e.cond.clone(), optional: false }], modes: None };
            let controller = self.obj(e.card).controller;
            self.pending_triggers.push(PendingTrigger { source: e.card, controller, ability: Arc::new(ability), optional: false, ctx: TriggerCtx::default() });
        }
    }
}

impl Game {
    /// Plague of Vermin：从来源的操控者开始，每位牌手可以付任意点生命；一整轮都没人付就结束。
    /// 之后每位牌手每付 1 点生命得到一个衍生物。进度：`progress` 是已问的步数（轮次×人数＋第几位），
    /// 本轮付的总数、每人累计的数记在来源的记忆里。
    pub(crate) fn tail_pay_life_tokens(&mut self, script: &str, item: &StackItem, answer: Option<Action>) -> Res {
        const ROUND: &str = "VerminRound";
        let order: Vec<PlayerId> = self.apnap_from(item.controller).into_iter().filter(|&p| !self.player(p).lost).collect();
        if order.is_empty() {
            return Ok(NodeResult::Done);
        }
        let n = order.len();
        let total_key = |p: PlayerId| format!("VerminTotal{}", p.0);
        if self.progress == 0 && answer.is_none() {
            let m = self.memory_mut(item.source);
            m.stored.retain(|k, _| !k.starts_with("VerminTotal") && k != ROUND);
        }
        let mut answer = answer;
        loop {
            let step = self.progress;
            if let Some(a) = answer.take() {
                let Action::PickNumber { n: paid } = a else { return Err(EngineError::Illegal("要选付多少点生命".into())) };
                let p = order[step % n];
                let paid = paid.clamp(0, self.player(p).life.max(0));
                if paid > 0 {
                    self.lose_life(p, paid);
                    let m = self.memory_mut(item.source);
                    *m.stored.entry(total_key(p)).or_insert(0) += paid;
                    *m.stored.entry(ROUND.into()).or_insert(0) += paid;
                }
                self.progress += 1;
                continue;
            }
            // 一整轮问完：这一轮有人付就再来一轮，没人付就结束
            if step > 0 && step % n == 0 {
                let paid_round = self.memory(item.source).and_then(|m| m.stored.get(ROUND).copied()).unwrap_or(0);
                if paid_round == 0 {
                    break;
                }
                self.memory_mut(item.source).stored.insert(ROUND.into(), 0);
            }
            let p = order[step % n];
            let life = self.player(p).life.max(0);
            if life == 0 {
                self.progress += 1;
                continue;
            }
            return Ok(NodeResult::Need(Decision::PickNumber { player: p, source: Some(item.source), purpose: Purpose::ChooseNumber, min: 0, max: life }));
        }
        // 结算：每人按付的生命得到衍生物
        let Some(def) = self.token_def(item.source, script) else { return Ok(NodeResult::Done) };
        let batch = self.begin_token_batch();
        for p in order {
            let k = self.memory(item.source).and_then(|m| m.stored.get(&total_key(p)).copied()).unwrap_or(0);
            for _ in 0..self.token_count(p, &def, k as i32) {
                if self.create_token(p, def.clone(), false).is_none() { break }
            }
        }
        self.end_token_batch(batch);
        self.progress = 0;
        Ok(NodeResult::Done)
    }
}

impl Game {
    /// Raging River：先由每位防御牌手把自己没有飞行的生物分成左右两堆（选出的是左堆，其余是右堆），
    /// 再由进攻牌手为每个进攻生物选左或右。进度：`progress` 先走过每位防御牌手，再走过每个进攻生物。
    pub(crate) fn tail_raging_river(&mut self, item: &StackItem, answer: Option<Action>) -> Res {
        let you = item.controller;
        let Some(combat) = self.combat.clone() else { return Ok(NodeResult::Done) };
        let attackers: Vec<(ObjectId, Target)> = combat.attackers.iter().copied().filter(|(a, _)| self.obj(*a).controller == you).collect();
        let mut defenders: Vec<PlayerId> = Vec::new();
        for (_, d) in &attackers {
            let p = self.defending_player(*d);
            if !defenders.contains(&p) {
                defenders.push(p);
            }
        }
        let mut answer = answer;
        if self.progress == 0 && answer.is_none() {
            self.kw.river_left.clear();
            self.kw.river_all.clear();
        }
        loop {
            let step = self.progress;
            if step < defenders.len() {
                let p = defenders[step];
                let pool: Vec<ObjectId> = self.permanents_of(p).into_iter().filter(|&c| self.is_creature(c) && !self.chars(c).has(&crate::card::Keyword::Flying)).collect();
                if pool.is_empty() {
                    self.progress += 1;
                    continue;
                }
                match answer.take() {
                    Some(Action::PickCards { cards }) if cards.iter().all(|c| pool.contains(c)) => {
                        self.kw.river_left.insert(p, cards);
                        self.kw.river_all.insert(p, pool);
                        self.progress += 1;
                    }
                    Some(a) => return Err(EngineError::Illegal(format!("要把生物分成左右两堆，不能 {a:?}"))),
                    None => {
                        let n = pool.len();
                        return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(item.source), purpose: Purpose::SeparatePiles, options: pool, min: 0, max: n }));
                    }
                }
                continue;
            }
            let Some(&(a, d)) = attackers.get(step - defenders.len()) else { break };
            let p = self.defending_player(d);
            let Some(all) = self.kw.river_all.get(&p).cloned() else {
                // 对方没有没飞行的生物：没有别的限制
                self.progress += 1;
                continue;
            };
            let left = self.kw.river_left.get(&p).cloned().unwrap_or_default();
            let right: Vec<ObjectId> = all.iter().copied().filter(|c| !left.contains(c)).collect();
            let picked_left = match answer.take() {
                Some(Action::PickOptions { picks }) if picks.len() == 1 => picks[0] == 0,
                Some(a) => return Err(EngineError::Illegal(format!("要选左或右，不能 {a:?}"))),
                None => {
                    self.tail.pile_question = Some([left.clone(), right.clone()]);
                    return Ok(NodeResult::Need(Decision::PickOptions { player: you, source: Some(a), purpose: Purpose::ChoosePile, options: vec![crate::decision::Opt::Mode(0), crate::decision::Opt::Mode(1)], min: 1, max: 1 }));
                }
            };
            self.tail.pile_question = None;
            self.kw.river.insert(a, if picked_left { left } else { right });
            self.progress += 1;
        }
        self.kw.river_left.clear();
        self.kw.river_all.clear();
        self.progress = 0;
        Ok(NodeResult::Done)
    }
}

/// 「被弃的牌有辟邪／践踏」按关键字家族认：辟邪于某色是辟邪的变体（702.11d），践踏越过鹏洛客也是践踏；
/// 指示物只有基本那一种（122.1b），照 Forge 的 getSharedKeywords。
fn shared_keyword_counts(wanted: &crate::card::Keyword, has: &crate::card::Keyword) -> bool {
    use crate::card::Keyword as K;
    wanted == has
        || match wanted {
            K::Hexproof => matches!(has, K::HexproofFrom(_)),
            K::Trample => matches!(has, K::TramplePlaneswalker),
            _ => false,
        }
}
