//! 几位牌手各自秘密选数再按结果分支、一人选数另一人猜（定义在 card/effects/numbers.rs）。
//! 依次问每位牌手（问题只给他一人，选定的数不进视图，等同于秘密地选），全选完再一起按结果展开分支。

use crate::card::ability::Node;
use crate::card::effects::flow::{flow_node, FlowEffect};
use crate::card::effects::numbers::NumberSpec;
use crate::decision::{Action, Decision, EngineError, Opt, Purpose};
use crate::ids::PlayerId;
use crate::resolve::NodeResult;
use crate::state::{Game, StackItem, Target};

use crate::effects::Res;

/// 来源选过的数记在 stored 里的名字前缀（RememberChosen$，给 RemoveChoices$ 用）。
const CHOSEN_KEY: &str = "\u{1}ChosenNumber:";

impl Game {
    /// 正在结算的那一步是不是「几位牌手各自选数」：它的规格、后面还要做的各步、一共几位在选（AI 出数要看）。
    pub fn numbers_pending(&self) -> Option<(&NumberSpec, &[Node], usize)> {
        let r = self.resolving.as_ref()?;
        let nodes = &r.item.ability.as_deref()?.nodes;
        let crate::card::ability::Effect::Flow(f) = &nodes.get(r.next)?.effect else { return None };
        let FlowEffect::X(x) = &**f else { return None };
        let crate::card::effects::flow_rare::Flow3::Numbers(s) = &**x else { return None };
        let choosers = self.who_players(&s.choosers, &r.item).into_iter().filter(|&p| !self.player(p).lost).count();
        Some((s, &nodes[r.next + 1..], choosers))
    }

    pub(crate) fn exec_numbers(&mut self, s: &NumberSpec, item: &StackItem, answer: Option<Action>) -> Res {
        let src = item.source;
        let lo = self.amount(&s.min, item);
        let hi = self.amount(&s.max, item).max(lo);
        let taken: Vec<i32> = self.memory(src).map(|m| m.stored.keys().filter_map(|k| k.strip_prefix(CHOSEN_KEY)?.parse().ok()).collect()).unwrap_or_default();
        let options: Vec<i32> = (lo..=hi).filter(|n| !(s.remove_chosen && taken.contains(n))).collect();
        let choosers: Vec<PlayerId> = self.who_players(&s.choosers, item).into_iter().filter(|&p| !self.player(p).lost).collect();
        if self.progress == 0 && answer.is_none() {
            self.flow3.numbers.clear();
        }
        let mut answer = answer;
        // 一位一位问
        while self.progress < choosers.len() {
            let p = choosers[self.progress];
            if options.is_empty() {
                self.progress = choosers.len();
                break;
            }
            let n = match answer.take() {
                Some(Action::PickNumber { n }) if options.contains(&n) => n,
                Some(Action::PickNumber { n }) => return Err(EngineError::Illegal(format!("{n} 不能选"))),
                Some(a) => return Err(EngineError::Illegal(format!("要选一个数，不能 {a:?}"))),
                None if options.len() == 1 => options[0],
                None => return Ok(NodeResult::Need(Decision::PickNumber { player: p, source: Some(src), purpose: Purpose::ChooseNumber, min: options[0], max: *options.last().unwrap() })),
            };
            self.flow3.numbers.push((p, n));
            self.progress += 1;
        }
        let chosen = self.flow3.numbers.clone();
        // 猜数：选数的人（只有一位）挑一位猜的人，他猜一个
        let mut guessed: Option<(PlayerId, i32)> = None;
        if let (Some(g), Some(&(p, _))) = (&s.guess, chosen.first()) {
            let cands: Vec<PlayerId> = self.who_players(&g.guessers, item).into_iter().filter(|&q| !self.player(q).lost).collect();
            if !cands.is_empty() {
                let step = self.progress - choosers.len();
                if step == 0 {
                    let guesser = match answer.take() {
                        Some(Action::PickOptions { picks }) if picks.len() == 1 && picks[0] < cands.len() => cands[picks[0]],
                        Some(a) => return Err(EngineError::Illegal(format!("要选猜的人，不能 {a:?}"))),
                        None if cands.len() == 1 => cands[0],
                        None => return Ok(NodeResult::Need(Decision::PickOptions { player: p, source: Some(src), purpose: Purpose::ChoosePlayer, options: cands.iter().copied().map(Opt::Player).collect(), min: 1, max: 1 })),
                    };
                    self.flow3.scratch_player = Some(guesser);
                    self.progress += 1;
                }
                let guesser = self.flow3.scratch_player.unwrap_or(cands[0]);
                let n = match answer.take() {
                    Some(Action::PickNumber { n }) if options.contains(&n) => n,
                    Some(a) => return Err(EngineError::Illegal(format!("要猜一个数，不能 {a:?}"))),
                    None => return Ok(NodeResult::Need(Decision::PickNumber { player: guesser, source: Some(src), purpose: Purpose::ChooseNumber, min: options[0], max: *options.last().unwrap() })),
                };
                guessed = Some((guesser, n));
            }
        }
        self.flow3.numbers.clear();
        self.flow3.scratch_player = None;
        if chosen.is_empty() {
            return Ok(NodeResult::Done);
        }
        if s.remember_chosen {
            for &(_, n) in &chosen {
                self.memory_mut(src).stored.insert(format!("{CHOSEN_KEY}{n}"), 1);
            }
        }
        // 只有一位选的就是选定的数；几位一起选的，分支里各自换成相应的数
        let top = chosen.iter().map(|c| c.1).max().unwrap_or(0);
        let bottom = chosen.iter().map(|c| c.1).min().unwrap_or(0);
        self.memory_mut(src).chosen_number = Some(chosen[0].1);
        let mut nodes: Vec<Node> = Vec::new();
        // 「记住这位、选定的数换成 n、做一遍、再忘掉」
        let per_player = |nodes: &mut Vec<Node>, p: PlayerId, n: Option<i32>, body: &[Node]| {
            if body.is_empty() {
                return;
            }
            if let Some(n) = n {
                nodes.push(flow_node(FlowEffect::X(Box::new(crate::card::effects::flow_rare::Flow3::SetChosenNumber(n)))));
            }
            nodes.push(flow_node(FlowEffect::Iterate { t: Target::Player(p), imprint: false, body: body.to_vec(), ask: None }));
        };
        for &(p, n) in &chosen {
            per_player(&mut nodes, p, Some(n), &s.each);
        }
        for &(p, n) in chosen.iter().filter(|c| c.1 == bottom) {
            per_player(&mut nodes, p, Some(n), &s.lowest);
        }
        for &(p, _) in chosen.iter().filter(|c| c.1 != bottom) {
            per_player(&mut nodes, p, None, &s.not_lowest);
        }
        let highest: Vec<PlayerId> = chosen.iter().filter(|c| c.1 == top).map(|c| c.0).collect();
        for &p in &highest {
            per_player(&mut nodes, p, Some(top), &s.highest);
        }
        if s.remember_highest {
            nodes.push(flow_node(FlowEffect::X(Box::new(crate::card::effects::flow_rare::Flow3::RememberPlayers(highest.clone())))));
        }
        if let (Some(g), Some((guesser, n))) = (&s.guess, guessed) {
            if chosen.iter().any(|c| c.1 == n) {
                nodes.extend(g.correct.iter().cloned());
            } else {
                // 猜错了：选定的数换成猜的数、记住猜的人（结算完之后 Cleanup 自己清）
                per_player(&mut nodes, guesser, Some(n), &g.wrong);
            }
        }
        let all_same = chosen.iter().all(|c| c.1 == top);
        nodes.extend(if all_same { s.matched.iter().cloned() } else { s.unmatched.iter().cloned() });
        self.splice(item, nodes);
        Ok(NodeResult::Done)
    }
}
