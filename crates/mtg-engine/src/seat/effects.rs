//! 这一块效果的结算：以别人的名义做事、别人决定的「你可以」、中毒、比点、投票、魔戒、驻站；
//! 以及这一块的触发匹配。

use crate::card::effects::flow::FlowEffect;
use crate::card::seat::{SeatEffect, SeatTrigger};
use crate::card::ability::Node;
use crate::card::{Amount, CounterKind, Effect, TriggerMode};
use crate::decision::{Action, Decision, EngineError, Opt, Pile, Purpose};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::resolve::NodeResult;
use crate::state::{Game, StackItem, Target, TriggerCtx};

type Res = Result<NodeResult, EngineError>;

impl Game {
    pub(crate) fn exec_seat(&mut self, e: &SeatEffect, item: &StackItem, answer: Option<Action>) -> Res {
        let src = item.source;
        match e {
            SeatEffect::As { who, node } => {
                let players = self.who_players(who, item);
                let mut answer = answer;
                while self.seat.as_idx < players.len() {
                    let as_item = StackItem { controller: players[self.seat.as_idx], ..item.clone() };
                    match self.exec_node(node, &as_item, answer.take())? {
                        NodeResult::Done => {
                            self.seat.as_idx += 1;
                            self.progress = 0;
                        }
                        need => return Ok(need),
                    }
                }
                self.seat.as_idx = 0;
            }
            SeatEffect::AskOptional { who } => {
                let Some(p) = self.who_players(who, item).into_iter().find(|&p| !self.player(p).lost) else {
                    self.skip_rest();
                    return Ok(NodeResult::Done);
                };
                match answer {
                    Some(Action::PickOptions { picks }) => {
                        if picks != [0] {
                            self.skip_rest();
                        }
                    }
                    Some(a) => return Err(EngineError::Illegal(format!("要回答是否执行，不能 {a:?}"))),
                    None => return Ok(NodeResult::Need(Decision::yes_no(p, src))),
                }
            }
            SeatEffect::Poison { who, amount } => {
                let n = self.amount(amount, item);
                for p in self.who_players(who, item) {
                    self.give_poison(p, n);
                }
            }
            SeatEffect::Clash { win, lose, with, remember } => return self.clash(item, win, lose, with.as_ref(), *remember, answer),
            SeatEffect::Vote(v) => return self.vote(item, v, answer),
            SeatEffect::Venture { .. } | SeatEffect::TakeInitiative { .. } => return self.exec_venture(e, item, answer),
            SeatEffect::RingTempts => return self.ring_tempts(item.controller, src, answer),
            SeatEffect::Abandon { remember } => return self.exec_abandon(item, *remember),
            SeatEffect::SetInMotion { again, amount } => {
                let n = self.amount(amount, item);
                return self.exec_set_in_motion(item, *again, n);
            }
            SeatEffect::Planeswalk => return self.exec_planeswalk(item),
            SeatEffect::ChaosEnsues => return self.exec_chaos_ensues(item),
            SeatEffect::PlanarOp(op) => return self.exec_planar_op(item, *op, answer),
            SeatEffect::OpenAttraction { amount } => {
                let n = self.amount(amount, item);
                self.open_attraction(item.controller, n);
            }
            SeatEffect::ClaimThePrize => return self.exec_claim_the_prize(item),
            SeatEffect::AssembleContraption { amount, reassemble, target } => {
                return self.exec_assemble_contraption(item, amount, *reassemble, target.as_ref(), answer);
            }
            SeatEffect::AdvanceCrank => return self.exec_advance_crank(item, answer),
            SeatEffect::PutSticker(spec) => return self.exec_put_sticker(item, spec, answer),
            SeatEffect::CombineAugment { host, augment, search_zones } => {
                return self.exec_combine_augment(item, host, augment.as_ref(), search_zones, answer);
            }
            SeatEffect::SpeedUp => {
                let p = item.controller;
                let s = self.speed(p);
                if s < 4 {
                    self.seat.speed.insert(p, s + 1);
                }
            }
            SeatEffect::ChangeSpeed { who, up, start } => {
                for p in self.who_players(who, item) {
                    let s = self.speed(p);
                    if *start && s > 0 {
                        continue;
                    }
                    let n = if *up { (s + 1).min(4) } else if s > 1 { s - 1 } else { s };
                    self.seat.speed.insert(p, n);
                }
            }
            SeatEffect::MayEach { who, node, remember } => {
                let players = self.who_players(who, item);
                let mut answer = answer;
                while self.seat.as_idx < players.len() {
                    let p = players[self.seat.as_idx];
                    // 答了「是」：以他的名义做，那一步自己还要问人（搜牌挑牌、弃哪张）就把回答交给它
                    if self.seat.may_yes {
                        let as_item = StackItem { controller: p, ..item.clone() };
                        match self.exec_node(node, &as_item, answer.take())? {
                            NodeResult::Done => {}
                            need => return Ok(need),
                        }
                        if *remember {
                            self.remember(src, [Target::Player(p)]);
                        }
                        self.seat.may_yes = false;
                        self.seat.as_idx += 1;
                        self.progress = 0;
                        continue;
                    }
                    match answer.take() {
                        Some(Action::PickOptions { picks }) => {
                            if picks == [0] {
                                self.seat.may_yes = true;
                                self.progress = 0;
                                continue;
                            }
                            self.seat.as_idx += 1;
                        }
                        Some(a) => return Err(EngineError::Illegal(format!("要回答是否执行，不能 {a:?}"))),
                        None if self.player(p).lost => self.seat.as_idx += 1,
                        None => return Ok(NodeResult::Need(Decision::yes_no(p, src))),
                    }
                }
                self.seat.as_idx = 0;
            }
            SeatEffect::MayBy { who, node } => {
                // 答了「是」之后的回答都交给里面那一步（它自己可能还要问人）
                if self.node_confirmed {
                    return self.exec_node(node, item, answer);
                }
                let Some(p) = self.who_players(who, item).into_iter().find(|&p| !self.player(p).lost) else { return Ok(NodeResult::Done) };
                match answer {
                    Some(Action::PickOptions { picks }) => {
                        if picks == [0] {
                            self.node_confirmed = true;
                            return self.exec_node(node, item, None);
                        }
                    }
                    Some(a) => return Err(EngineError::Illegal(format!("要回答是否执行，不能 {a:?}"))),
                    None => return Ok(NodeResult::Need(Decision::yes_no(p, src))),
                }
            }
            SeatEffect::ControlPlayer { who, controller, combat } => {
                let Some(ctl) = self.who_players(controller, item).into_iter().next() else { return Ok(NodeResult::Done) };
                for p in self.who_players(who, item) {
                    if *combat {
                        self.seat.control_combat.push((p, ctl, self.turn));
                    } else {
                        self.seat.control_next.push((p, ctl, self.turn));
                    }
                }
            }
            SeatEffect::Melee => {
                let you = item.controller;
                let mut attacked: Vec<PlayerId> = Vec::new();
                if let Some(c) = self.combat.as_ref() {
                    for (a, d) in &c.attackers {
                        if let Target::Player(p) = d {
                            if self.obj(*a).controller == you && self.is_opponent(you, *p) && !attacked.contains(p) {
                                attacked.push(*p);
                            }
                        }
                    }
                }
                let n = attacked.len() as i32;
                if n > 0 && self.is_on_battlefield(src) {
                    let timestamp = self.next_timestamp();
                    let mods = vec![crate::card::Mod::AddPower(Amount::Fixed(n)), crate::card::Mod::AddToughness(Amount::Fixed(n))];
                    self.effects.push(crate::state::ContinuousEffect { source: self.resolving_source(), timestamp, affected: vec![src], mods, until_end_of_turn: true });
                }
            }
            SeatEffect::PlayAsBasicLand => self.seat_play_as_basic_land(src, item.controller),
            SeatEffect::Myriad => {
                // 防御牌手以外的每位对手：问要不要造一个横置并攻击该牌手或其鹏洛客的复制品（702.116a）。
                // progress＝2×第几位对手＋步骤：步骤 0 问要不要，步骤 1 问打牌手还是打哪个鹏洛客（没有鹏洛客就不问）。
                // 本体在结算前离场照样做：复制的是它的最后已知信息（旧编号留着离场时的定义）
                let you = item.controller;
                let others = self.myriad_opponents(item);
                let mut answer = answer;
                while self.progress / 2 < others.len() {
                    let p = others[self.progress / 2];
                    let choices: Vec<Target> = std::iter::once(Target::Player(p))
                        .chain(self.attack_defenders(you).into_iter().filter(|t| matches!(t, Target::Object(o) if self.chars(*o).is(crate::card::CardType::Planeswalker) && self.obj(*o).controller == p)))
                        .collect();
                    let pick = match (self.progress % 2, answer.take()) {
                        (0, Some(Action::PickOptions { picks })) => {
                            if picks != [0] {
                                self.progress += 2;
                                continue;
                            }
                            if choices.len() > 1 {
                                self.progress += 1;
                                continue;
                            }
                            Target::Player(p)
                        }
                        (1, Some(Action::PickTargets { targets })) if targets.len() == 1 && choices.contains(&targets[0]) => targets[0],
                        (0, None) => return Ok(NodeResult::Need(Decision::yes_no(you, src))),
                        (_, None) => return Ok(NodeResult::Need(Decision::PickTargets { player: you, source: Some(src), purpose: Purpose::Reselect, options: choices, min: 1, max: 1 })),
                        (_, Some(a)) => return Err(EngineError::Illegal(format!("要回答繁影，不能 {a:?}"))),
                    };
                    self.progress += 2 - self.progress % 2;
                    if self.combat.is_none() || !self.is_turn_of(you) {
                        continue;
                    }
                    let def = self.copiable(src, &Default::default());
                    let looks = self.look_of(src);
                    for _ in 0..self.token_count(you, &def, 1) {
                        let Some(t) = self.create_token_copy(you, def.clone(), true, src) else { break };
                        if looks != def.name {
                            self.kw.token_look.insert(t, looks.clone());
                        }
                        if let Some(c) = self.combat.as_mut() {
                            c.attackers.push((t, pick));
                        }
                        // 战斗结束时放逐是延迟触发（702.116a/603.7），走 collect_end_triggers：
                        // 「你的触发式异能不能放逐衍生生物」（无万大千法师）才挡得住
                        self.obj_mut(t).ext.exile_end_combat = true;
                    }
                }
            }
            SeatEffect::Station => {
                let tapped = self.seat.station_tapped.remove(&src).unwrap_or_default();
                let n: i32 = tapped.iter().map(|&c| self.station_power(c)).sum();
                if self.is_on_battlefield(src) {
                    self.add_counters(src, CounterKind::Named("CHARGE".into()), n);
                    // 「每当一个生物为这艘飞船驻站」：每只横置的生物各发一次（TriggeredCrew 认它）
                    let ctl = self.obj(src).controller;
                    for &c in &tapped {
                        self.flt.tapped_for.push((src, c, false));
                        self.kw.stationed_by = Some(c);
                        self.trx_mechanic(crate::card::trigger::modes::Mechanic::Stationed, ctl, Some(src), 0);
                        self.kw.stationed_by = None;
                    }
                }
            }
        }
        Ok(NodeResult::Done)
    }

    /// 付费时横置的生物记下来（驻站按它的力量放指示物）。
    pub(crate) fn note_cost_tapped(&mut self, source: ObjectId, tapped: &[ObjectId]) {
        if !tapped.is_empty() {
            self.seat.station_tapped.insert(source, tapped.to_vec());
        }
    }

    /// 繁影要问的对手：防御牌手（触发时记在 ctx.player）以外、还没输的每位对手。
    fn myriad_opponents(&self, item: &StackItem) -> Vec<PlayerId> {
        let Some(defender) = item.ctx.player else { return vec![] };
        self.opponents(item.controller).into_iter().filter(|&p| p != defender && !self.player(p).lost).collect()
    }

    /// 正在结算繁影、问到第几位对手时：(这位对手, 第几位, 共几位)，界面据此写明复制品去打谁；别的问题为 None。
    pub fn myriad_subject(&self) -> Option<(PlayerId, usize, usize)> {
        let r = self.resolving.as_ref()?;
        let node = r.item.ability.as_ref()?.nodes.get(r.next)?;
        if !matches!(&node.effect, crate::card::Effect::Seat(e) if matches!(**e, SeatEffect::Myriad)) {
            return None;
        }
        if !matches!(self.pending_raw(), Decision::PickOptions { purpose: Purpose::Optional, .. } | Decision::PickTargets { purpose: Purpose::Reselect, .. }) {
            return None;
        }
        let others = self.myriad_opponents(&r.item);
        let i = self.progress / 2;
        others.get(i).map(|&p| (p, i + 1, others.len()))
    }

    /// 跳过正在结算的这一项余下的节点。
    fn skip_rest(&mut self) {
        if let Some(r) = self.resolving.as_mut() {
            r.next = r.item.ability.as_ref().map_or(0, |a| a.nodes.len());
        }
    }

    /// 比点（701.23）：选一位对手 → 各亮牌库顶 → 各自决定放顶还是放底 → 你的法术力值较大就赢。
    fn clash(&mut self, item: &StackItem, win: &[Node], lose: &[Node], with: Option<&crate::card::Who>, remember: bool, answer: Option<Action>) -> Res {
        let you = item.controller;
        let src = item.source;
        let mut answer = answer;
        loop {
            match self.progress {
                0 => {
                    let opps: Vec<PlayerId> = match with {
                        Some(w) => self.who_players(w, item).into_iter().filter(|&p| p != you && !self.player(p).lost).take(1).collect(),
                        None => self.opponents(you),
                    };
                    let opp = match (answer.take(), opps.len()) {
                        (_, 0) => {
                            self.seat.clash = None;
                            return Ok(NodeResult::Done);
                        }
                        (_, 1) => opps[0],
                        (Some(Action::PickOptions { picks }), _) if picks.len() == 1 && picks[0] < opps.len() => opps[picks[0]],
                        (Some(a), _) => return Err(EngineError::Illegal(format!("要选比点的对手，不能 {a:?}"))),
                        (None, _) => {
                            let options = opps.iter().map(|&p| Opt::Player(p)).collect();
                            return Ok(NodeResult::Need(Decision::PickOptions { player: you, source: Some(src), purpose: Purpose::Clash, options, min: 1, max: 1 }));
                        }
                    };
                    let mine = self.player(you).library.last().copied();
                    let theirs = self.player(opp).library.last().copied();
                    for (p, c) in [(you, mine), (opp, theirs)] {
                        if let Some(c) = c {
                            self.emit(Event::Revealed { player: p, cards: vec![c] });
                        }
                    }
                    self.seat.clash = Some((opp, mine, theirs));
                    if remember {
                        self.remember(src, [Target::Player(opp)]);
                    }
                    self.progress = 1;
                }
                1 | 2 => {
                    let Some((opp, mine, theirs)) = self.seat.clash else { return Ok(NodeResult::Done) };
                    let (p, card) = if self.progress == 1 { (you, mine) } else { (opp, theirs) };
                    if let Some(c) = card.filter(|c| self.player(p).library.last() == Some(c)) {
                        match answer.take() {
                            Some(Action::Arrange { piles }) => {
                                let bottom = piles.get(1).is_some_and(|b| b.contains(&c));
                                if bottom {
                                    let lib = &mut self.player_mut(p).library;
                                    lib.retain(|x| *x != c);
                                    lib.insert(0, c);
                                }
                                self.emit_library_placed(c, bottom);
                            }
                            Some(a) => return Err(EngineError::Illegal(format!("要决定放顶还是放底，不能 {a:?}"))),
                            None => return Ok(NodeResult::Need(Decision::Arrange { player: p, source: Some(src), purpose: Purpose::Clash, cards: vec![c], piles: vec![Pile::LibraryTop, Pile::LibraryBottom] })),
                        }
                    }
                    self.progress += 1;
                }
                _ => {
                    let Some((_, mine, theirs)) = self.seat.clash.take() else { return Ok(NodeResult::Done) };
                    let mv = |g: &Game, c: Option<ObjectId>| c.map(|c| g.mana_value_of(c) as i32);
                    let won = match (mv(self, mine), mv(self, theirs)) {
                        (Some(a), Some(b)) => a > b,
                        (Some(_), None) => true,
                        _ => false,
                    };
                    self.emit(Event::Clashed { player: you, won });
                    self.splice(item, if won { win.to_vec() } else { lose.to_vec() });
                    return Ok(NodeResult::Done);
                }
            }
        }
    }

    /// 投票（701.38）：从你开始按座次，每位投给一个选项；得票最多的那项（平票另有规定）执行。
    fn vote(&mut self, item: &StackItem, v: &crate::card::seat::VoteSpec, answer: Option<Action>) -> Res {
        let you = item.controller;
        let mut voters: Vec<PlayerId> = self.who_players(&v.voters, item).into_iter().filter(|p| !self.player(*p).lost).collect();
        // 从你开始，按座次
        let order: Vec<PlayerId> = {
            let mut o = vec![you];
            let mut p = you;
            for _ in 1..self.players.len() {
                p = self.next_alive_after(p);
                if !o.contains(&p) {
                    o.push(p);
                }
            }
            o
        };
        voters.sort_by_key(|p| order.iter().position(|q| q == p).unwrap_or(99));
        if self.progress == 0 && answer.is_none() {
            self.seat.vote.votes.clear();
        }
        let mut answer = answer;
        if let Some((valid, zone, up_to)) = &v.cards {
            return self.vote_cards(item, v, &voters, valid, *zone, *up_to, answer);
        }
        if let Some(other) = v.vote_player {
            return self.vote_players(item, &voters, other, answer);
        }
        // 多投几票、替所有人投（crate::statics）
        let ballots = self.stx_ballots(&voters);
        let decider = self.stx_vote_controller();
        while self.progress < ballots.len() {
            let (p, optional) = ballots[self.progress];
            match answer.take() {
                Some(Action::PickOptions { picks }) if picks.len() == 1 && picks[0] < v.choices.len() => {
                    self.seat.vote.votes.push((p, picks[0]));
                    self.emit(Event::Voted { player: p, choice: picks[0] });
                    self.progress += 1;
                }
                Some(Action::PickOptions { picks }) if picks.is_empty() && optional => self.progress += 1,
                Some(a) => return Err(EngineError::Illegal(format!("要投票，不能 {a:?}"))),
                None => {
                    let options = (0..v.choices.len()).map(Opt::Mode).collect();
                    let min = if optional { 0 } else { 1 };
                    return Ok(NodeResult::Need(Decision::PickOptions { player: decider.unwrap_or(p), source: Some(item.source), purpose: Purpose::Vote, options, min, max: 1 }));
                }
            }
        }
        let votes = std::mem::take(&mut self.seat.vote.votes);
        self.seat.vote.last = votes.clone();
        self.emit(Event::VotingDone { player: you });
        let count = |i: usize| votes.iter().filter(|(_, c)| *c == i).count() as i32;
        let mut nodes: Vec<Node> = Vec::new();
        if v.each {
            // 每一票各做一次（选择与流程第三轮），做的时候记住投这一票的牌手：
            // 「每有一票金钱，选择一个由投票者拥有的永久物」（征用）、「投票者选择一个他操控的生物」（埃尔隆德）
            for (i, ch) in v.choices.iter().enumerate() {
                for (voter, _) in votes.iter().filter(|(_, c)| *c == i) {
                    nodes.push(Node { effect: Effect::Flow(Box::new(FlowEffect::Iterate { t: Target::Player(*voter), imprint: false, body: ch.clone(), ask: None })), condition: None, optional: false });
                }
            }
        } else if v.store_num {
            for (i, ch) in v.choices.iter().enumerate() {
                nodes.push(Node { effect: Effect::Flow(Box::new(FlowEffect::StoreSVar { name: "VoteNum".into(), value: Amount::Fixed(count(i)) })), condition: None, optional: false });
                nodes.extend(ch.iter().cloned());
            }
        } else {
            let best = (0..v.choices.len()).map(count).max().unwrap_or(0);
            let most: Vec<usize> = (0..v.choices.len()).filter(|&i| count(i) == best && best > 0).collect();
            match (&v.tied, most.len()) {
                (Some(t), n) if n > 1 => nodes.extend(t.iter().cloned()),
                _ => {
                    for i in most {
                        nodes.extend(v.choices[i].iter().cloned());
                    }
                }
            }
        }
        self.splice(item, nodes);
        Ok(NodeResult::Done)
    }

    /// 投给牌手：每人投一位（`other`：不能投自己），记下每位牌手得了几票。
    fn vote_players(&mut self, item: &StackItem, voters: &[PlayerId], other: bool, answer: Option<Action>) -> Res {
        let mut answer = answer;
        // 多投几票、替所有人投（crate::statics）
        let ballots = self.stx_ballots(voters);
        let decider = self.stx_vote_controller();
        while self.progress < ballots.len() {
            let (p, optional) = ballots[self.progress];
            let options: Vec<PlayerId> = self.alive().into_iter().filter(|&q| !(other && q == p)).collect();
            match answer.take() {
                Some(Action::PickOptions { picks }) if picks.len() == 1 && picks[0] < options.len() => {
                    let q = options[picks[0]];
                    self.seat.vote.votes.push((p, q.index()));
                    self.emit(Event::Voted { player: p, choice: q.index() });
                    self.progress += 1;
                }
                Some(Action::PickOptions { picks }) if picks.is_empty() && optional => self.progress += 1,
                Some(a) => return Err(EngineError::Illegal(format!("要投票，不能 {a:?}"))),
                None if options.is_empty() => self.progress += 1,
                None => {
                    let min = if optional { 0 } else { 1 };
                    return Ok(NodeResult::Need(Decision::PickOptions { player: decider.unwrap_or(p), source: Some(item.source), purpose: Purpose::Vote, options: options.into_iter().map(Opt::Player).collect(), min, max: 1 }));
                }
            }
        }
        let votes = std::mem::take(&mut self.seat.vote.votes);
        self.emit(Event::VotingDone { player: item.controller });
        let tally: Vec<(Target, i32)> = votes.iter().map(|&(_, q)| (Target::Player(PlayerId(q as u8)), 1)).collect();
        self.store_vote_tally(item.source, &tally);
        Ok(NodeResult::Done)
    }

    /// 票数记到来源名下（先清掉上次的）：RepeatEach 的 AmountFromVotes$ 按 `Votes` 取。
    fn store_vote_tally(&mut self, source: ObjectId, tally: &[(Target, i32)]) {
        let m = self.memory_mut(source);
        m.stored.retain(|k, _| !k.starts_with(crate::card::seat::VOTES_KEY));
        for (t, n) in tally {
            *m.stored.entry(crate::card::seat::votes_key(*t)).or_default() += n;
        }
    }

    /// 投给牌：每人选一张（可以不选时可以不投），得票最多（并列也算）的记到来源名下再做后续。
    #[allow(clippy::too_many_arguments)]
    fn vote_cards(&mut self, item: &StackItem, v: &crate::card::seat::VoteSpec, voters: &[PlayerId], valid: &crate::card::ValidExpr, zone: crate::state::Zone, up_to: bool, answer: Option<Action>) -> Res {
        let options: Vec<ObjectId> = self.cards_in_zones(&[zone]).into_iter().filter(|&c| self.card_matches(valid, c, item.source, item.controller)).collect();
        let mut answer = answer;
        let ballots = self.stx_ballots(voters);
        let decider = self.stx_vote_controller();
        while self.progress < ballots.len() && !options.is_empty() {
            let (p, optional) = ballots[self.progress];
            let up_to = up_to || optional;
            match answer.take() {
                Some(Action::PickCards { cards }) if cards.len() <= 1 && cards.iter().all(|c| options.contains(c)) && (up_to || cards.len() == 1) => {
                    if let Some(&c) = cards.first() {
                        self.seat.vote.votes.push((p, c.0 as usize));
                        self.emit(Event::Voted { player: p, choice: c.0 as usize });
                    }
                    self.progress += 1;
                }
                Some(a) => return Err(EngineError::Illegal(format!("要投票，不能 {a:?}"))),
                None => {
                    let min = if up_to { 0 } else { 1 };
                    return Ok(NodeResult::Need(Decision::PickCards { player: decider.unwrap_or(p), source: Some(item.source), purpose: Purpose::Vote, options, min, max: 1 }));
                }
            }
        }
        let votes = std::mem::take(&mut self.seat.vote.votes);
        self.seat.vote.last = votes.clone();
        self.emit(Event::VotingDone { player: item.controller });
        if v.tally {
            let tally: Vec<(Target, i32)> = votes.iter().map(|&(_, c)| (Target::Object(ObjectId(c as u32)), 1)).collect();
            self.store_vote_tally(item.source, &tally);
            if v.remember_voted {
                self.remember(item.source, votes.iter().map(|&(_, c)| Target::Object(ObjectId(c as u32))));
            }
            return Ok(NodeResult::Done);
        }
        let count = |c: usize| votes.iter().filter(|(_, x)| *x == c).count();
        let best = votes.iter().map(|(_, c)| count(*c)).max().unwrap_or(0);
        let mut most: Vec<ObjectId> = votes.iter().filter(|(_, c)| count(*c) == best).map(|(_, c)| ObjectId(*c as u32)).collect();
        most.sort();
        most.dedup();
        let mut nodes = Vec::new();
        if !most.is_empty() {
            self.remember(item.source, most.into_iter().map(Target::Object));
            nodes.extend(v.sub.iter().cloned());
            // 做完忘掉（Forge 的 VoteSubAbility 之后清掉记住的）
            let clean = crate::card::effects::flow::CleanupOp { remembered: true, ..Default::default() };
            nodes.push(Node { effect: Effect::Flow(Box::new(FlowEffect::Cleanup(clean))), condition: None, optional: false });
        }
        self.splice(item, nodes);
        Ok(NodeResult::Done)
    }

    /// 这一块的触发匹配。
    pub(crate) fn seat_trigger_matches(&self, mode: &TriggerMode, ev: &Event, src: ObjectId, you: PlayerId) -> Vec<TriggerCtx> {
        let TriggerMode::Seat(t) = mode else { return vec![] };
        let pm = |v: &Option<crate::card::ValidExpr>, p: PlayerId| v.as_ref().map_or(true, |v| self.player_matches_from(v, p, you, Some(src)));
        let one = |ctx: TriggerCtx| vec![ctx];
        match (t, ev) {
            (SeatTrigger::RingTempted { bearer, player }, Event::RingTempted { player: p, bearer: b }) => {
                let bearer_ok = match (bearer, b) {
                    (None, _) => true,
                    (Some(v), Some(b)) => self.card_matches(v, *b, src, you),
                    (Some(_), None) => false,
                };
                // 没写牌手就是「魔戒诱惑你」
                let player_ok = if player.is_some() { pm(player, *p) } else { *p == you };
                if bearer_ok && player_ok {
                    one(TriggerCtx { player: Some(*p), card: *b, ..TriggerCtx::default() })
                } else {
                    vec![]
                }
            }
            (SeatTrigger::TookInitiative { player }, Event::InitiativeTaken { player: p }) if pm(player, *p) => one(TriggerCtx { player: Some(*p), ..TriggerCtx::default() }),
            (SeatTrigger::RoomEntered { player }, Event::RoomEntered { player: p, dungeon, .. }) if pm(player, *p) => one(TriggerCtx { player: Some(*p), card: Some(*dungeon), ..TriggerCtx::default() }),
            (SeatTrigger::DungeonCompleted { player }, Event::DungeonCompleted { player: p, dungeon }) if pm(player, *p) => one(TriggerCtx { player: Some(*p), card: Some(*dungeon), ..TriggerCtx::default() }),
            (SeatTrigger::Clashed { player, won }, Event::Clashed { player: p, won: w }) if pm(player, *p) && won.map_or(true, |x| x == *w) => one(TriggerCtx { player: Some(*p), ..TriggerCtx::default() }),
            (SeatTrigger::Voted, Event::VotingDone { player }) => one(TriggerCtx { player: Some(*player), ..TriggerCtx::default() }),
            // 「当你启动（这个）阴谋时」：只算你启动的
            (SeatTrigger::SetInMotion { scheme }, Event::SchemeSetInMotion { player: p, scheme: s }) if *p == you && scheme.as_ref().map_or(true, |v| self.card_matches(v, *s, src, you)) => {
                one(TriggerCtx { player: Some(*p), card: Some(*s), ..TriggerCtx::default() })
            }
            // 「当此牌亮出时」：付费亮出的那一下（出局翻开的 card 为空，不触发）
            (SeatTrigger::Unveiled { card }, Event::IdentityUnveiled { player: p, card: Some(c), .. }) if card.as_ref().map_or(true, |v| self.card_matches(v, *c, src, you)) => {
                one(TriggerCtx { player: Some(*p), card: Some(*c), ..TriggerCtx::default() })
            }
            (SeatTrigger::Abandoned { scheme }, Event::SchemeAbandoned { player: p, scheme: s }) if scheme.as_ref().map_or(true, |v| self.card_matches(v, *s, src, you)) => {
                one(TriggerCtx { player: Some(*p), card: Some(*s), ..TriggerCtx::default() })
            }
            // 时空上的「你」是时空操控者：触发只看事件，不另限牌手（混沌降临、时空行走都由时空操控者做）
            // 「在那张时空上引发混沌」（沃土、悟道池）：只触发那一张
            (SeatTrigger::ChaosEnsues, Event::ChaosEnsued { player: p, plane }) if plane.is_none_or(|x| x == src) => one(TriggerCtx { player: Some(*p), ..TriggerCtx::default() }),
            (SeatTrigger::PlaneswalkedTo { plane }, Event::PlaneswalkedTo { player: p, plane: c }) if plane.as_ref().map_or(true, |v| self.card_matches(v, *c, src, you)) => {
                one(TriggerCtx { player: Some(*p), card: Some(*c), ..TriggerCtx::default() })
            }
            (SeatTrigger::PlaneswalkedFrom { plane }, Event::PlaneswalkedFrom { player: p, plane: c }) if plane.as_ref().map_or(true, |v| self.card_matches(v, *c, src, you)) => {
                one(TriggerCtx { player: Some(*p), card: Some(*c), ..TriggerCtx::default() })
            }
            (SeatTrigger::PlanarDice { face, player }, Event::PlanarDieRolled { player: p, face: f }) if face.map_or(true, |x| x == *f) && (if player.is_some() { pm(player, *p) } else { *p == you }) => {
                one(TriggerCtx { player: Some(*p), ..TriggerCtx::default() })
            }
            (SeatTrigger::OpenAttraction { card, player }, Event::AttractionOpened { player: p, card: c })
            | (SeatTrigger::VisitAttraction { card, player }, Event::AttractionVisited { player: p, card: c })
                if pm(player, *p) && card.as_ref().map_or(true, |v| self.card_matches(v, *c, src, you)) =>
            {
                one(TriggerCtx { player: Some(*p), card: Some(*c), ..TriggerCtx::default() })
            }
            (SeatTrigger::ClaimPrize { card }, Event::PrizeClaimed { player: p, card: c })
                if card.as_ref().map_or(true, |v| self.card_matches(v, *c, src, you)) =>
            {
                one(TriggerCtx { player: Some(*p), card: Some(*c), ..TriggerCtx::default() })
            }
            (SeatTrigger::CrankContraption { card }, Event::ContraptionCranked { player: p, card: c })
                if *p == you && card.as_ref().map_or(true, |v| self.card_matches(v, *c, src, you)) =>
            {
                one(TriggerCtx { player: Some(*p), card: Some(*c), ..TriggerCtx::default() })
            }
            (SeatTrigger::StickerPlaced { player, card, kinds }, Event::StickerPlaced { player: p, card: c, kind })
                if pm(player, *p)
                    && card.as_ref().map_or(true, |v| self.card_matches(v, *c, src, you))
                    && (kinds.is_empty() || kinds.contains(kind)) =>
            {
                one(TriggerCtx { player: Some(*p), card: Some(*c), ..TriggerCtx::default() })
            }
            (SeatTrigger::Augmented { player, card }, Event::Augmented { player: p, host: c })
                if pm(player, *p) && card.as_ref().map_or(true, |v| self.card_matches(v, *c, src, you)) =>
            {
                one(TriggerCtx { player: Some(*p), card: Some(*c), ..TriggerCtx::default() })
            }
            (SeatTrigger::AttackedOneTarget { attackers: va, target, attacking, amount }, Event::AttackersDeclared { attackers }) => {
                if attackers.is_empty() {
                    return vec![];
                }
                let mut out = Vec::new();
                for (p, group) in self.attack_groups(attackers, attacking.is_some()) {
                    if !pm(attacking, p) {
                        continue;
                    }
                    let mut targets: Vec<Target> = Vec::new();
                    for (_, d) in &group {
                        if !targets.contains(d) {
                            targets.push(*d);
                        }
                    }
                    out.extend(targets.into_iter().filter(|t| target.as_ref().map_or(true, |v| self.target_matches(v, *t, src, you))).filter_map(|t| {
                        let n = group.iter().filter(|(a, d)| *d == t && va.as_ref().map_or(true, |v| self.card_matches(v, *a, src, you))).count() as i32;
                        let ok = match amount {
                            Some((cmp, k)) => cmp.test(n, *k),
                            None => n >= 1,
                        };
                        ok.then(|| TriggerCtx { player: Some(self.defending_player(t)), target: Some(t), amount: n, ..TriggerCtx::default() })
                    }));
                }
                out
            }
            _ => vec![],
        }
    }
}

