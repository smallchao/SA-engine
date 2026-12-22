//! 控制流：分支、选一项、对每个……重复、重复、掷硬币、掷骰。都是算出要走哪些节点，再展开进结算。

use crate::card::ability::Node;
use crate::card::effects::flow::{flow_node, FlowEffect, RepeatOver};
use crate::decision::{Action, Decision, EngineError, Opt, Purpose};
use crate::events::Event;
use crate::ids::ObjectId;
use crate::resolve::NodeResult;
use crate::state::{Game, StackItem, Target, Zone};

use crate::effects::Res;

/// Repeat 最多转这么多圈（脚本写出死循环时别卡住引擎）。
const REPEAT_CAP: u32 = 100;

impl Game {
    pub(crate) fn exec_control(&mut self, f: &FlowEffect, item: &StackItem, answer: Option<Action>) -> Res {
        let src = item.source;
        match f {
            FlowEffect::Branch { cond, then, els } => {
                let nodes = if self.condition_holds(cond, item) { then } else { els };
                self.splice(item, nodes.clone());
            }
            FlowEffect::GenericChoice { chooser, choices, random, remember_chooser, offer } => {
                let players = self.who_players(chooser, item);
                // 几位牌手各自选一项（「每位牌手选一个」）：同时问（crate::simul），收齐后各自那一项一起展开
                if !*random && offer.is_none() && !choices.is_empty() && (players.len() >= 2 || !self.simul_answers.is_empty()) {
                    let questions: Vec<Decision> = players
                        .iter()
                        .map(|&p| Decision::PickOptions { player: p, source: Some(src), purpose: Purpose::ChooseEffect, options: (0..choices.len()).map(Opt::Mode).collect(), min: 1, max: 1 })
                        .collect();
                    let map = match self.gather_answers(questions, answer)? {
                        crate::simul::Gathered::Ready(map) => map,
                        crate::simul::Gathered::Wait(r) => return Ok(r),
                    };
                    let mut nodes: Vec<Node> = Vec::new();
                    for &p in &players {
                        let pick = match map.get(&p) {
                            Some(Action::PickOptions { picks }) if picks.len() == 1 && picks[0] < choices.len() => picks[0],
                            _ => 0,
                        };
                        let body = choices[pick].clone();
                        if *remember_chooser {
                            nodes.push(flow_node(FlowEffect::Iterate { t: Target::Player(p), imprint: false, body, ask: None }));
                        } else {
                            nodes.extend(body);
                        }
                    }
                    self.splice(item, nodes);
                    return Ok(NodeResult::Done);
                }
                let mut nodes: Vec<Node> = Vec::new();
                for player in players {
                    // 随机亮出几项：抽定了写进节点，回来交答案时不重抽
                    let allowed = offer.filter(|&n| (n as usize) < choices.len()).map(|n| {
                        let mut all: Vec<usize> = (0..choices.len()).collect();
                        self.rng.shuffle(&mut all);
                        all.truncate(n as usize);
                        all.sort();
                        all
                    });
                    nodes.push(flow_node(FlowEffect::ChoiceFor { player, choices: choices.clone(), random: *random, remember_chooser: *remember_chooser, allowed }));
                }
                self.splice(item, nodes);
            }
            FlowEffect::ChoiceFor { player, choices, random, remember_chooser, allowed } => {
                if choices.is_empty() {
                    return Ok(NodeResult::Done);
                }
                let open: Vec<usize> = allowed.clone().unwrap_or_else(|| (0..choices.len()).collect());
                let pick = if *random {
                    open[self.rng.below(open.len() as u64) as usize]
                } else {
                    match answer {
                        Some(Action::PickOptions { picks }) if picks.len() == 1 && picks[0] < open.len() => open[picks[0]],
                        Some(a) => return Err(EngineError::Illegal(format!("要选一项，不能 {a:?}"))),
                        None => {
                            let options = open.iter().map(|&i| Opt::Mode(i)).collect();
                            return Ok(NodeResult::Need(Decision::PickOptions { player: *player, source: Some(src), purpose: Purpose::ChooseEffect, options, min: 1, max: 1 }));
                        }
                    }
                };
                let body = choices[pick].clone();
                if *remember_chooser {
                    self.splice(item, vec![flow_node(FlowEffect::Iterate { t: Target::Player(*player), imprint: false, body, ask: None })]);
                } else {
                    self.splice(item, body);
                }
            }
            FlowEffect::RepeatEach { over, body, imprint, optional_each, clear_first, order, from_votes } => {
                let list: Vec<Target> = match over {
                    RepeatOver::Players(v) => self.apnap().into_iter().filter(|&p| self.player_matches_from(v, p, item.controller, Some(src))).map(Target::Player).collect(),
                    RepeatOver::Cards { valid, zones } => self.cards_in_zones(zones).into_iter().filter(|&id| self.card_matches(valid, id, src, item.controller)).map(Target::Object).collect(),
                    // 「对每个目标……」：前面的步骤已经把目标挪走（撼地象先消灭、再按进了坟场的给象）也照样每个一轮，
                    // 名单取开始结算时合法的目标；还在不在、去了哪由身体自己的条件说
                    RepeatOver::Defined(w @ crate::card::Who::Slot(_)) => self.who_at(w, src, item.controller, item.x, &item.ctx).into_iter().filter(|t| !matches!(t, Target::Player(p) if self.player(*p).lost)).collect(),
                    RepeatOver::Defined(w) => self.who(w, item),
                    RepeatOver::Stack(kinds) => self.stack_objects_matching(kinds, item.controller, src).into_iter().map(Target::Object).collect(),
                    RepeatOver::Types(w) => {
                        // 每种牌类别一轮：先把类别记成「选过的类别」，再做身体（effects::flow3）
                        let mut types: Vec<crate::card::CardType> = self.who_objects(w, item).into_iter().flat_map(|o| self.chars(o).types.types.clone()).collect();
                        types.sort();
                        types.dedup();
                        // 身体只是「从这种类别里选一张」（亚崔夏、肮脏饕客……）：合成一问「每种类别各选一张」，
                        // 不再一类一问（crate::group_pick）
                        if let [Node { effect: crate::card::Effect::Flow(f), condition: None, optional: false }] = body.as_slice() {
                            use crate::card::effects::flow_rare::Flow3;
                            // 烙印选中的又把它从记住的里去掉（赫基尔）：外面照样包一层
                            let (inner, forget) = match f.as_ref() {
                                FlowEffect::X(x) => match x.as_ref() {
                                    Flow3::ForgetImprintedAfter(i) => (i.as_ref(), true),
                                    _ => (f.as_ref(), false),
                                },
                                _ => (f.as_ref(), false),
                            };
                            if let FlowEffect::ChooseCard(spec) = inner {
                                if spec.amount == crate::card::Amount::Fixed(1) && !spec.random && spec.defined.is_none() && spec.start.is_none() && spec.limits == Default::default() {
                                    let chosen_types = types.iter().map(|t| format!("{t:?}")).collect();
                                    let each = FlowEffect::X(Box::new(Flow3::ChooseEach { spec: spec.clone(), types: vec![], labels: vec![], chosen_types }));
                                    let node = if forget { FlowEffect::X(Box::new(Flow3::ForgetImprintedAfter(Box::new(each)))) } else { each };
                                    self.splice(item, vec![flow_node(node)]);
                                    return Ok(NodeResult::Done);
                                }
                            }
                        }
                        let mut nodes = Vec::new();
                        for t in types {
                            nodes.push(flow_node(FlowEffect::X(Box::new(crate::card::effects::flow_rare::Flow3::SetChosenType(format!("{t:?}"))))));
                            nodes.extend(body.iter().cloned());
                        }
                        // 类别只是循环变量：轮完放回循环前的样子，别留在牌上
                        let before = self.memory(src).map(|m| m.chosen_types.clone()).unwrap_or_default();
                        nodes.push(flow_node(FlowEffect::X(Box::new(crate::card::effects::flow_rare::Flow3::RestoreChosenTypes(before)))));
                        self.splice(item, nodes);
                        return Ok(NodeResult::Done);
                    }
                };
                if *clear_first {
                    self.memory_mut(src).remembered.clear();
                }
                // 从某人开始、由人排顺序（effects/flow_rare.rs）
                let list = self.flow3_repeat_start(order.as_deref(), list, item);
                if let Some(n) = self.flow3_repeat_ordered(order.as_deref(), &list, body, *imprint, *optional_each, item) {
                    self.splice(item, vec![n]);
                    return Ok(NodeResult::Done);
                }
                let mut nodes = Vec::new();
                for t in list {
                    let ask = match t {
                        Target::Player(p) if *optional_each => Some(p),
                        _ => None,
                    };
                    // 这一个得了几票（投票时记在来源名下，card/seat.rs 的 votes_key）
                    if *from_votes {
                        let n = self.memory(src).and_then(|m| m.stored.get(&crate::card::seat::votes_key(t)).copied()).unwrap_or(0);
                        nodes.push(flow_node(FlowEffect::StoreSVar { name: "Votes".into(), value: crate::card::Amount::Fixed(n) }));
                    }
                    nodes.push(flow_node(FlowEffect::Iterate { t, imprint: *imprint, body: body.clone(), ask }));
                }
                self.splice(item, nodes);
            }
            FlowEffect::Iterate { t, imprint, body, ask } => {
                if let Some(p) = ask {
                    match answer {
                        Some(Action::PickOptions { picks }) if picks == [0] => {}
                        Some(Action::PickOptions { .. }) => return Ok(NodeResult::Done),
                        Some(a) => return Err(EngineError::Illegal(format!("要回答是否执行，不能 {a:?}"))),
                        None => return Ok(NodeResult::Need(Decision::yes_no(*p, src))),
                    }
                }
                // 这一轮的对象放进记忆；先把别的「记住的牌手」（轮到牌手时）或「记住的牌」（轮到牌时）拿开，免得混在一起：
                // 「对每张这样施放的牌，其拥有者失去等同于它法术力值的生命」里「记住的牌」只是这一张（凯夫卡），
                // 「对每个这样派出的衍生物……」只动这一个
                match (t, imprint) {
                    (Target::Object(o), true) => self.imprint(src, [*o]),
                    (_, false) => {
                        let same = |x: &Target| matches!(x, Target::Player(_)) == matches!(t, Target::Player(_));
                        let m = self.memory_mut(src);
                        let others: Vec<Target> = m.remembered.iter().copied().filter(|x| same(x) && x != t).collect();
                        m.remembered.retain(|x| !same(x));
                        self.mem.iter_stash.push(others);
                        self.remember(src, [*t]);
                    }
                    (Target::Player(_), true) => self.remember(src, [*t]),
                }
                let mut nodes = body.clone();
                nodes.push(flow_node(FlowEffect::IterEnd { t: *t, imprint: *imprint }));
                self.splice(item, nodes);
            }
            FlowEffect::Repeat { count, body, optional, until, decider } => {
                let max = count.as_ref().map(|a| self.amount(a, item));
                if max == Some(0) {
                    return Ok(NodeResult::Done);
                }
                let mut nodes = body.clone();
                nodes.push(flow_node(FlowEffect::RepeatAgain { max, done: 1, body: body.clone(), optional: *optional, until: until.clone(), decider: decider.clone() }));
                self.splice(item, nodes);
            }
            FlowEffect::RepeatAgain { max, done, body, optional, until, decider } => {
                if max.is_some_and(|m| *done as i32 >= m) || *done >= REPEAT_CAP {
                    return Ok(NodeResult::Done);
                }
                if !until.iter().all(|c| self.condition_holds(c, item)) {
                    return Ok(NodeResult::Done);
                }
                if *optional {
                    match answer {
                        Some(Action::PickOptions { picks }) if picks == [0] => {}
                        Some(Action::PickOptions { .. }) => return Ok(NodeResult::Done),
                        Some(a) => return Err(EngineError::Illegal(format!("要回答是否再来一次，不能 {a:?}"))),
                        None => {
                            let who = match decider {
                                Some(d) => self.one_player(d, item).unwrap_or(item.controller),
                                None => item.controller,
                            };
                            return Ok(NodeResult::Need(Decision::yes_no(who, src)));
                        }
                    }
                }
                let mut nodes = body.clone();
                nodes.push(flow_node(FlowEffect::RepeatAgain { max: *max, done: done + 1, body: body.clone(), optional: *optional, until: until.clone(), decider: decider.clone() }));
                self.splice(item, nodes);
            }
            FlowEffect::FlipCoin { flipper, win, lose, more } => {
                let n = more.amount.as_ref().map_or(1, |a| self.amount(a, item)).max(0);
                let mut nodes = Vec::new();
                // 每位掷硬币的牌手各掷一轮；赢（正）的一支、输（反）的一支各最多走一次，次数交给子异能
                for p in self.who_players(flipper, item) {
                    let (mut wins, mut losses) = (0, 0);
                    // 掷两枚忽略一枚、总是赢（crate::statics）
                    let (twice, sure) = self.stx_coin_mods(p);
                    for _ in 0..REPEAT_CAP {
                        let mut last_won = false;
                        for _ in 0..n {
                            // 先由掷的人猜正反面（705.2）；没人答（要停下来问）时先按正面往下走，这一遍会被丢掉
                            let call = more.call.then(|| {
                                let d = Decision::PickOptions { player: p, source: Some(item.source), purpose: crate::decision::Purpose::CoinCall, options: vec![crate::decision::Opt::Mode(0), crate::decision::Opt::Mode(1)], min: 1, max: 1 };
                                !matches!(self.mid_ask(d), Some(Action::PickOptions { picks }) if picks == [1])
                            });
                            // 猜中才算赢；不猜的掷硬币，正面当赢
                            let is_win = |heads: bool| call.map_or(heads, |c| c == heads);
                            let mut heads = if sure { call.unwrap_or(true) } else { self.rng.below(2) == 0 };
                            // 掷两枚无视一枚：一赢一输时由掷的人选留哪枚（想输的时候也能留输的）
                            if twice && !sure {
                                let other = self.rng.below(2) == 0;
                                if is_win(heads) != is_win(other) {
                                    let (win_h, lose_h) = if is_win(heads) { (heads, other) } else { (other, heads) };
                                    let d = Decision::PickOptions { player: p, source: Some(item.source), purpose: crate::decision::Purpose::CoinKeep, options: vec![crate::decision::Opt::Mode(0), crate::decision::Opt::Mode(1)], min: 1, max: 1 };
                                    heads = if matches!(self.mid_ask(d), Some(Action::PickOptions { picks }) if picks == [1]) { lose_h } else { win_h };
                                }
                            }
                            let won = is_win(heads);
                            self.emit(Event::CoinFlipped { player: p, won, heads, call });
                            if won {
                                wins += 1;
                            } else {
                                losses += 1;
                            }
                            last_won = won;
                        }
                        if !(more.until_lose && last_won) {
                            break;
                        }
                    }
                    if more.note_tails && losses > 0 {
                        self.fxp.notes.push((p, crate::card::effects::flow_rare::FLIPPED_TAILS.to_string()));
                    }
                    if let Some(w) = more.remember_number {
                        *self.memory_mut(src).stored.entry(crate::card::effects::params::REM_NUMBER.to_string()).or_default() += if w { wins } else { losses };
                    }
                    for (k, branch, name) in [(wins, win, more.counts.as_ref().map(|c| &c.0)), (losses, lose, more.counts.as_ref().map(|c| &c.1))] {
                        if k == 0 {
                            continue;
                        }
                        if let Some(name) = name {
                            nodes.push(flow_node(FlowEffect::StoreSVar { name: name.clone(), value: crate::card::Amount::Fixed(k) }));
                        }
                        nodes.extend(branch.iter().cloned());
                    }
                }
                self.splice(item, nodes);
            }
            FlowEffect::RollDice { roller, sides, amount, results, store, modifier, more } => {
                // 每位牌手各掷一次，记住掷得最高的（可能并列）
                if more.remember_highest_player {
                    let mut best = (i32::MIN, Vec::new());
                    for p in self.who_players(roller, item) {
                        let r = self.dev_roll((*sides).max(1) as u32);
                        // 各掷一次比大小：每人掷完都能改点（keywords/dice_modify.rs）
                        let r = self.modify_rolls_now(p, *sides, vec![r]).first().copied().unwrap_or(r);
                        if r > best.0 {
                            best = (r, vec![p]);
                        } else if r == best.0 {
                            best.1.push(p);
                        }
                    }
                    self.remember(src, best.1.into_iter().map(Target::Player));
                    return Ok(NodeResult::Done);
                }
                let Some(p) = self.one_player(roller, item) else { return Ok(NodeResult::Done) };
                let n = self.amount(amount, item).max(0);
                let sides = *sides;
                let visit_roll = more.to_visit_attractions;
                let roll = |g: &mut Game| {
                    // 优势：多掷几颗、去掉最小的（crate::triggers::params）；去掉的当场发事件，留下的改完点再发
                    let adv = if n > 0 { g.trx_dice_advantage(p) } else { 0 };
                    let mut rolls: Vec<i32> = (0..(n as usize + adv)).map(|_| g.dev_roll(sides.max(1) as u32)).collect();
                    rolls.sort_unstable();
                    let kept = rolls.split_off(adv.min(rolls.len()));
                    let prev_visit = g.seat.rolling_to_visit;
                    if visit_roll {
                        g.seat.rolling_to_visit = true;
                    }
                    for r in rolls {
                        g.emit(Event::DiceRolled { player: p, sides, result: r });
                    }
                    g.seat.rolling_to_visit = prev_visit;
                    kept
                };
                // 掷骰后改点（keywords/dice_modify.rs）
                let prev_visit = self.seat.rolling_to_visit;
                if visit_roll {
                    self.seat.rolling_to_visit = true;
                }
                let roll_res = self.roll_with_modifiers(p, src, sides, roll, answer);
                self.seat.rolling_to_visit = prev_visit;
                let mut kept = match roll_res? {
                    Ok(k) => k,
                    Err(d) => return Ok(NodeResult::Need(d)),
                };
                // 改完点、用结果之前：「可以拿一个结果换这个生物的基础力量或防御力」（crate::replacement::midway）
                self.midway_dice(p, sides, &mut kept);
                if visit_roll {
                    for &r in &kept {
                        self.visit_attractions_for_roll(p, r);
                    }
                }
                let kept = &kept[..];
                if more.doubles {
                    let doubles = kept.windows(2).any(|w| w[0] == w[1]);
                    self.memory_mut(src).stored.insert("Doubles".into(), i32::from(doubles));
                }
                // 每颗骰子各按自己的点数查一次结果
                if more.each {
                    let mut nodes = Vec::new();
                    for &r in kept {
                        if let Some((_, _, ns)) = results.iter().find(|(lo, hi, _)| *lo <= r && r <= *hi) {
                            nodes.extend(ns.iter().cloned());
                        }
                    }
                    self.splice(item, nodes);
                    return Ok(NodeResult::Done);
                }
                let mut total: i32 = kept.iter().sum();
                // 按最高的那一个骰查结果（UseHighestRoll）
                if more.highest {
                    total = kept.iter().copied().max().unwrap_or(0);
                }
                // 两颗骰子点数之差（UseDifferenceBetweenRolls$，Hard Hat Area）
                if more.use_difference {
                    let hi = kept.iter().copied().max().unwrap_or(0);
                    let lo = kept.iter().copied().min().unwrap_or(0);
                    total = (hi - lo).abs();
                }
                total += modifier.as_ref().map_or(0, |m| self.amount(m, item));
                if let Some(name) = store {
                    self.memory_mut(src).stored.insert(name.clone(), total);
                }
                if let Some((_, _, nodes)) = results.iter().find(|(lo, hi, _)| *lo <= total && total <= *hi) {
                    self.splice(item, nodes.clone());
                }
            }
            _ => unreachable!("exec_control 只管控制流"),
        }
        Ok(NodeResult::Done)
    }

    pub(crate) fn cards_in_zones(&self, zones: &[Zone]) -> Vec<ObjectId> {
        let mut out = Vec::new();
        for z in zones {
            match z {
                Zone::Battlefield => out.extend(self.battlefield.iter().copied()),
                Zone::Stack => {
                    out.extend(self.stack.iter().filter_map(|s| s.card));
                    // 正在结算的咒语直到结算完才离开堆叠（608.2、608.2n）：
                    // 「堆叠上的牌」照样数它，除非结算途中已被挪走
                    if let Some(c) = self.resolving.as_ref().and_then(|r| r.item.card) {
                        if self.obj(c).zone == Zone::Stack && !out.contains(&c) {
                            out.push(c);
                        }
                    }
                }
                Zone::Command => {
                    out.extend(self.mem.command.iter().copied());
                    // 命令区里的牌（指挥官、地城……）也在
                    out.extend(self.command_cards());
                }
                Zone::Gone => {}
                z => {
                    for p in &self.players {
                        let list = match z {
                            Zone::Graveyard => &p.graveyard,
                            Zone::Hand => &p.hand,
                            Zone::Library => &p.library,
                            Zone::Sideboard => &p.sideboard,
                            _ => &p.exile,
                        };
                        out.extend(list.iter().copied());
                    }
                }
            }
        }
        // 正在算施放费用的牌已当作在堆叠上（601.2a）
        if let Some(c) = crate::track::costing_spell().filter(|&c| self.obj(c).zone != Zone::Stack) {
            out.retain(|&id| id != c);
            if zones.contains(&Zone::Stack) {
                out.push(c);
            }
        }
        out
    }
}
