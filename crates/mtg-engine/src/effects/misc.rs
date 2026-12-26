//! 亮牌、洗牌、挖到为止、集结、探险、密谋、增殖、指示物倍增与移去、设定生命、胜负。

use crate::card::effects::flow::{army_script, FlowEffect, Store};
use crate::card::{CardType, CounterKind};
use crate::decision::{Action, Decision, EngineError, Pile, Purpose};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::pipeline::MoveOpts;
use crate::resolve::NodeResult;
use crate::state::{Game, StackItem, Target, Zone};

use crate::effects::Res;

impl Game {
    fn store_revealed(&mut self, src: ObjectId, store: Option<Store>, cards: &[ObjectId]) {
        if let Some(s) = store {
            self.store_objects(src, s, cards);
        }
    }

    pub(crate) fn exec_misc(&mut self, f: &FlowEffect, item: &StackItem, answer: Option<Action>) -> Res {
        let src = item.source;
        let you = item.controller;
        match f {
            FlowEffect::Reveal { who, valid, count, random, any_number, defined, remember, starting } => {
                // 第 1 回合还没开始才算数（起手牌效果都在这之前做完）
                if *starting && self.turn <= 1 && self.priority.is_none() {
                    self.first_player = you;
                    self.active = you;
                }
                // 「每位牌手展示其牌库顶牌」：各亮各的牌库顶。按来源操控者取的话，亮来亮去只有他自己那一张
                // （斗法、林藤元素；12-25 玩家报告「斗法没法玩」）
                if matches!(defined, Some(crate::card::Who::Defined(crate::card::Defined::Mem(m))) if matches!(m, crate::card::effects::flow::MemRef::TopOfLibrary)) {
                    for p in self.who_players(who, item) {
                        let cards: Vec<ObjectId> = self.player(p).library.last().copied().into_iter().collect();
                        self.emit(Event::Revealed { player: p, cards: cards.clone() });
                        self.store_revealed(src, *remember, &cards);
                    }
                    return Ok(NodeResult::Done);
                }
                if let Some(d) = defined {
                    let cards = self.who_objects(d, item);
                    self.emit(Event::Revealed { player: you, cards: cards.clone() });
                    self.store_revealed(src, *remember, &cards);
                    return Ok(NodeResult::Done);
                }
                let players = self.who_players(who, item);
                let mut answer = answer;
                while self.progress < players.len() {
                    let p = players[self.progress];
                    let hand: Vec<ObjectId> = self.player(p).hand.iter().copied().filter(|&c| valid.as_ref().map_or(true, |v| self.card_matches(v, c, src, you))).collect();
                    let n = (self.amount(count, item).max(0) as usize).min(hand.len());
                    let cards = if *random {
                        let mut h = hand;
                        self.rng.shuffle(&mut h);
                        h.truncate(n);
                        h
                    } else if !*any_number && n == hand.len() {
                        hand
                    } else {
                        let (min, max) = if *any_number { (0, hand.len()) } else { (n, n) };
                        match answer.take() {
                            Some(Action::PickCards { cards }) => cards,
                            Some(a) => return Err(EngineError::Illegal(format!("要选亮出的牌，不能 {a:?}"))),
                            None => return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(src), purpose: Purpose::Reveal, options: hand, min, max })),
                        }
                    };
                    self.emit(Event::Revealed { player: p, cards: cards.clone() });
                    self.store_revealed(src, *remember, &cards);
                    self.progress += 1;
                }
            }
            FlowEffect::RevealHand { who, remember, look, remember_player, only } => {
                for p in self.who_players(who, item) {
                    if *remember_player {
                        self.remember(src, [Target::Player(p)]);
                    }
                    let hand: Vec<ObjectId> = self.player(p).hand.iter().copied().filter(|&c| only.as_ref().map_or(true, |v| self.card_matches(v, c, src, you))).collect();
                    if *look {
                        self.note_seen(you, &hand);
                        self.emit(Event::LookedAtHand { viewer: you, player: p, cards: hand.clone() });
                    } else {
                        self.emit(Event::Revealed { player: p, cards: hand.clone() });
                    }
                    self.store_revealed(src, *remember, &hand);
                }
            }
            FlowEffect::Peek { who, amount, reveal_valid, no_reveal, optional, remember_revealed, remember_peeked, looker, no_peek } => {
                // 「你和目标对手各亮出牌库顶」：各看各的；「你可以亮出」每一份都问（事件中途提问）
                let players = self.who_players(who, item);
                let viewer = match looker {
                    Some(w) => self.one_player(w, item),
                    None if *no_peek => None,
                    None => Some(you),
                };
                let n = self.amount(amount, item).max(0) as usize;
                for p in players {
                    let peeked: Vec<ObjectId> = self.player(p).library.iter().rev().take(n).copied().collect();
                    let revealable: Vec<ObjectId> = peeked.iter().copied().filter(|&c| reveal_valid.as_ref().map_or(true, |v| self.card_matches(v, c, src, you))).collect();
                    // 先看后问（掘密师「检视……你可以展示」、诞生仪式「看牌库顶七张，然后你可以牺牲一个生物」）：
                    // 问之前看的人已经认得这几张，留到本条异能结算结束，供随后的确认／选牌提问摆出来
                    if let Some(v) = viewer {
                        self.note_seen(v, &peeked);
                        if !peeked.is_empty() {
                            self.tail.peek_subjects = peeked.clone();
                        }
                    }
                    let mut reveal = !*no_reveal && !revealable.is_empty();
                    if reveal && *optional {
                        reveal = self.mid_yes(you, src);
                    }
                    if reveal {
                        self.emit(Event::Revealed { player: p, cards: revealable.clone() });
                        self.store_revealed(src, *remember_revealed, &revealable);
                    } else if let Some(v) = viewer.filter(|_| !peeked.is_empty() && (*no_reveal || revealable.is_empty())) {
                        // 只看不展示：只给看的人摆出来（诞生仪式先看七张再问牺牲，不摆出来就像是先牺牲后看）
                        self.emit(Event::LookedAtLibrary { viewer: v, player: p, cards: peeked.clone() });
                    }
                    if *remember_peeked {
                        self.remember(src, peeked.into_iter().map(Target::Object));
                    }
                }
            }
            FlowEffect::Shuffle { who } => {
                for p in self.who_players(who, item) {
                    self.shuffle_library(p);
                    self.emit(Event::Shuffled { player: p });
                }
            }
            // 挖到为止（连同第三轮补的附加项，effects/flow_rare.rs）
            FlowEffect::DigUntil(spec) => return self.flow3_dig_until(spec, item, answer),
            FlowEffect::Amass { subtype, amount, remember } => {
                let is_army = |g: &Game, id: ObjectId| g.chars(id).types.has_subtype("Army");
                // 第一步：没有军队就先造一个（progress 记着造过了，问完人回来不再造）
                if self.progress == 0 {
                    if !self.permanents_of(you).into_iter().any(|id| is_army(self, id)) {
                        if let Some(def) = self.token_def(src, army_script(subtype)) {
                            for _ in 0..self.token_count(you, &def, 1) {
                                if self.create_token(you, def.clone(), false).is_none() { break }
                            }
                        }
                    }
                    self.progress = 1;
                }
                let armies: Vec<ObjectId> = self.permanents_of(you).into_iter().filter(|&id| is_army(self, id)).collect();
                let target = match armies.as_slice() {
                    [] => return Ok(NodeResult::Done),
                    [one] => *one,
                    _ => match answer {
                        Some(Action::PickCards { cards }) => cards[0],
                        Some(a) => return Err(EngineError::Illegal(format!("要选军队，不能 {a:?}"))),
                        None => return Ok(NodeResult::Need(Decision::PickCards { player: you, source: Some(src), purpose: Purpose::Army, options: armies, min: 1, max: 1 })),
                    },
                };
                let n = self.amount(amount, item);
                self.add_counters(target, CounterKind::P1P1, n);
                // 已有的军队不是这个类别的，额外成为这个类别（701.44a）
                if !self.chars(target).types.has_subtype(subtype) {
                    self.add_timed(vec![target], vec![crate::card::Mod::AddSubtype(subtype.clone())], vec![]);
                    self.refresh();
                }
                if *remember {
                    self.remember(src, [Target::Object(target)]);
                }
            }
            FlowEffect::Explore { who } => {
                let creatures: Vec<ObjectId> = self.who_objects(who, item);
                let mut answer = answer;
                // progress 两位一组：偶数＝还没亮，奇数＝亮了非地、等回答
                while self.progress / 2 < creatures.len() {
                    let c = creatures[self.progress / 2];
                    let ctl = self.obj(c).controller;
                    // 「如果将探险，改为……」（crate::triggers::params）
                    if self.progress % 2 == 0 && self.trx_replace_explore(c) {
                        self.progress += 2;
                        continue;
                    }
                    let Some(&top) = self.player(ctl).library.last() else {
                        self.progress += 2;
                        self.emit(Event::Explored { card: c, revealed: None });
                        continue;
                    };
                    if self.progress % 2 == 0 {
                        self.emit(Event::Revealed { player: ctl, cards: vec![top] });
                        if self.chars(top).is(CardType::Land) {
                            self.move_object(top, Zone::Hand, MoveOpts::default());
                            self.progress += 2;
                            self.emit(Event::Explored { card: c, revealed: Some(top) });
                            continue;
                        }
                        if self.is_on_battlefield(c) {
                            self.add_counters(c, CounterKind::P1P1, 1);
                        }
                        self.progress += 1;
                    }
                    // 和刺探一张同一种问法（牌库面板）：第一堆留在牌库顶，第二堆进坟场
                    match answer.take() {
                        Some(Action::Arrange { piles }) => {
                            if piles.get(1).is_some_and(|p| p.contains(&top)) {
                                self.move_object(top, Zone::Graveyard, MoveOpts::default());
                            } else {
                                self.emit_library_placed(top, false);
                            }
                        }
                        Some(a) => return Err(EngineError::Illegal(format!("要回答留在牌库顶还是放进坟场，不能 {a:?}"))),
                        None => {
                            return Ok(NodeResult::Need(Decision::Arrange {
                                player: ctl,
                                source: Some(src),
                                purpose: Purpose::Explore,
                                cards: vec![top],
                                piles: vec![Pile::LibraryTop, Pile::Graveyard],
                            }))
                        }
                    }
                    self.progress += 1;
                    self.emit(Event::Explored { card: c, revealed: Some(top) });
                }
            }
            FlowEffect::Connive { who, amount } => {
                let Some(&c) = self.who_objects(who, item).first() else { return Ok(NodeResult::Done) };
                let ctl = self.obj(c).controller;
                let n = self.amount(amount, item).max(0) as usize;
                // 「谋略改为……」（crate::replacement::events）
                if self.progress == 0 && answer.is_none() && self.trx_replace_connive(c) {
                    return Ok(NodeResult::Done);
                }
                if self.progress == 0 {
                    self.draw_cards(ctl, n as i32);
                    self.progress = 1;
                }
                let hand = self.player(ctl).hand.clone();
                let discard = if hand.len() <= n {
                    hand
                } else {
                    match answer {
                        Some(Action::PickCards { cards }) => cards,
                        Some(a) => return Err(EngineError::Illegal(format!("要选弃哪几张，不能 {a:?}"))),
                        None => return Ok(NodeResult::Need(Decision::PickCards { player: ctl, source: Some(src), purpose: Purpose::Discard, options: hand, min: n, max: n })),
                    }
                };
                let mut nonland = 0;
                for d in discard {
                    let land = self.chars(d).is(CardType::Land);
                    if let Some(new_id) = self.move_object(d, Zone::Graveyard, MoveOpts { discard: true, ..MoveOpts::default() }) {
                        self.emit(Event::Discarded { player: ctl, card: new_id });
                        if !land {
                            nonland += 1;
                        }
                    }
                }
                // 密谋（701.50）：每弃一张非地牌放一个 +1/+1 指示物
                if self.is_on_battlefield(c) {
                    self.add_counters(c, CounterKind::P1P1, nonland);
                }
                self.emit(Event::Connived { card: c });
            }
            FlowEffect::Proliferate { amount } => {
                let times = self.amount(amount, item).max(0);
                // 「增殖时改为增殖两次」（crate::replacement::events）
                let times = self.trx_proliferate_times(you, times) as usize;
                let mut answer = answer;
                while self.progress < times {
                    // 701.27a：有指示物的永久物和牌手（毒性、经验、能量……）都能选
                    let mut options: Vec<Target> = self.battlefield.iter().copied().filter(|&id| self.obj(id).counters.values().any(|&n| n > 0)).map(Target::Object).collect();
                    options.extend(self.players.iter().filter(|p| !p.lost && p.counters.values().any(|&n| n > 0)).map(|p| Target::Player(p.id)));
                    if options.is_empty() {
                        break;
                    }
                    let chosen: Vec<Target> = match answer.take() {
                        Some(Action::PickTargets { targets }) => targets,
                        Some(Action::PickCards { cards }) => cards.into_iter().map(Target::Object).collect(),
                        Some(a) => return Err(EngineError::Illegal(format!("要选增殖的永久物与牌手，不能 {a:?}"))),
                        None => return Ok(NodeResult::Need(Decision::PickTargets { player: you, source: Some(src), purpose: Purpose::Proliferate, options: options.clone(), min: 0, max: options.len() })),
                    };
                    for t in chosen.into_iter().filter(|t| options.contains(t)) {
                        match t {
                            Target::Object(id) => {
                                let kinds: Vec<CounterKind> = self.obj(id).counters.iter().filter(|(_, &n)| n > 0).map(|(k, _)| k.clone()).collect();
                                for k in kinds {
                                    self.add_counters(id, k, 1);
                                }
                            }
                            Target::Player(p) => {
                                let kinds: Vec<CounterKind> = self.player(p).counters.iter().filter(|(_, &n)| n > 0).map(|(k, _)| k.clone()).collect();
                                for k in kinds {
                                    self.add_player_counter(p, k, 1);
                                }
                            }
                        }
                    }
                    self.progress += 1;
                    self.emit(Event::Proliferated { player: you });
                }
            }
            FlowEffect::MultiplyCounter { who, kind, factor } => {
                let f = self.amount(factor, item);
                for id in self.who_objects(who, item) {
                    let kinds: Vec<(CounterKind, i32)> = self.obj(id).counters.iter().filter(|(k, _)| kind.as_ref().map_or(true, |x| x == *k)).map(|(k, &n)| (k.clone(), n)).collect();
                    for (k, n) in kinds {
                        self.add_counters(id, k, n * (f - 1));
                    }
                }
            }
            FlowEffect::RemoveCounter { who, kind, all_kinds, amount } => {
                let ids: Vec<ObjectId> = self.who_objects(who, item).into_iter().filter(|&id| self.obj(id).zone != Zone::Gone).collect();
                let mut answer = answer;
                // 牌手身上的指示物（Raiders' Allegiance「移去每位牌手的点数指示物」）
                if let (0, Some(k)) = (self.progress, kind) {
                    for p in self.who_players(who, item) {
                        let have = self.player_counter(p, k);
                        let n = amount.as_ref().map_or(have, |a| self.amount(a, item).max(0).min(have));
                        if n > 0 {
                            self.add_player_counter(p, k.clone(), -n);
                        }
                    }
                }
                while self.progress < ids.len() {
                    let id = ids[self.progress];
                    let have: Vec<(CounterKind, i32)> = self.obj(id).counters.iter().filter(|(_, &n)| n > 0).map(|(k, &n)| (k.clone(), n)).collect();
                    if *all_kinds {
                        for (k, n) in have {
                            self.remove_counters(id, k, n);
                        }
                        self.progress += 1;
                        continue;
                    }
                    let k = match (kind, have.as_slice()) {
                        (Some(k), _) => k.clone(),
                        (None, []) => {
                            self.progress += 1;
                            continue;
                        }
                        (None, [(k, _)]) => k.clone(),
                        (None, _) => match answer.take() {
                            Some(Action::PickOptions { picks }) => have[picks[0]].0.clone(),
                            Some(a) => return Err(EngineError::Illegal(format!("要选指示物种类，不能 {a:?}"))),
                            None => {
                                let options = have.iter().map(|(k, _)| crate::effects::extra::variants::counter_opt(k)).collect();
                                return Ok(NodeResult::Need(Decision::PickOptions { player: you, source: Some(src), purpose: Purpose::CounterKind, options, min: 1, max: 1 }));
                            }
                        },
                    };
                    let count = self.obj(id).counters.get(&k).copied().unwrap_or(0);
                    let n = amount.as_ref().map_or(count, |a| self.amount(a, item).max(0).min(count));
                    self.remove_counters(id, k, n);
                    self.progress += 1;
                }
            }
            FlowEffect::SetLife { who, amount } => {
                let n = self.amount(amount, item);
                for p in self.who_players(who, item) {
                    let d = n - self.player(p).life;
                    // 设定生命＝得到或失去差额（119.5）
                    if d > 0 {
                        self.gain_life(p, d);
                    } else {
                        self.lose_life(p, -d);
                    }
                }
            }
            FlowEffect::LosesGame { who } => {
                for p in self.who_players(who, item) {
                    // 「你不会输掉这盘游戏」对效果判的输也管（104.3e 的输同样被「不能输」挡下）：
                    // 原来只有状态动作（生命归零、牌库抓空、中毒）和指挥官伤害查它，「你输掉这盘游戏」的效果直接判负：
                    // 云钢麒麟结附着、白金天使在场，照样被成仁拼搏、终极好运的延迟触发判输（11-10 玩家报告）
                    if !self.player(p).lost && self.game_over.is_none() && !self.loss_prevented(p, crate::card::replacement::LossReason::Other) {
                        self.track.outcome_source = self.resolving_source().or(Some(item.source));
                        self.lose(p);
                    }
                }
            }
            FlowEffect::WinsGame { who } => {
                // 「不能赢得这盘游戏」的赢不了（crate::triggers::params）
                let winners: Vec<PlayerId> = self.who_players(who, item).into_iter().filter(|&p| !self.trx_win_prevented(p)).collect();
                if winners.is_empty() {
                    return Ok(NodeResult::Done);
                }
                self.track.outcome_source = self.resolving_source().or(Some(item.source));
                for p in self.alive() {
                    if !winners.contains(&p) && self.game_over.is_none() {
                        self.lose(p);
                    }
                }
            }
            _ => unreachable!("exec_misc 管其余"),
        }
        Ok(NodeResult::Done)
    }
}
