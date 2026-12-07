//! 掷骰后改点（Un 系列：Night Shift of the Living Dead、Xenosquirrels）。
//!
//! 照 Forge：掷完、查结果之前，掷骰的牌手可以用他操控的改点永久物付费，把某颗骰子的结果加 1 或减 1；
//! 逐颗骰子问，同一颗骰子每个永久物至多用一次，「每回合一次」按回合记。改完才发「掷了骰」事件，
//! 触发（掷出 6……）与结果表看的都是改过的点数。

use crate::card::{Cost, Keyword};
use crate::decision::{Action, Decision, EngineError, Opt, Purpose};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::state::Game;

/// 正在问的一轮改点：结算中途存着，答案回来接着走（骰子不重掷）。
#[derive(Clone, Debug)]
pub struct DieModRun {
    /// 掷骰的那个效果的来源
    src: ObjectId,
    player: PlayerId,
    sides: i32,
    results: Vec<i32>,
    /// 正在问第几颗
    die: usize,
    /// 这一颗已经问过（用了或不用）的改点永久物
    used: Vec<ObjectId>,
}

impl DieModRun {
    pub(crate) fn src(&self) -> ObjectId {
        self.src
    }
}

impl Game {
    /// 掷骰并让掷骰的牌手改点。`roll` 掷出要查结果的那几颗（不发事件）；中途要问人时返回问题，
    /// 答案回来再调一次（`roll` 不会再掷）。改完发每颗的「掷了骰」事件，返回改好的结果。
    pub(crate) fn roll_with_modifiers(&mut self, player: PlayerId, src: ObjectId, sides: i32, roll: impl FnOnce(&mut Game) -> Vec<i32>, answer: Option<Action>) -> Result<Result<Vec<i32>, Decision>, EngineError> {
        let mut answer = answer;
        if !self.kw.die_mod.as_ref().is_some_and(|r| r.src == src && r.player == player) {
            let results = roll(self);
            // 结算中途按结算的提问来问；同步执行的（替代效果里）用事件中途提问
            let can_ask = self.resolving.as_ref().is_some_and(|r| r.item.source == src);
            if !can_ask {
                return Ok(Ok(self.modify_rolls_now(player, sides, results)));
            }
            if results.is_empty() || !self.permanents_of(player).into_iter().any(|c| self.die_modify_cost(c).is_some()) {
                return Ok(Ok(self.finish_rolls(player, sides, results)));
            }
            self.kw.die_mod = Some(DieModRun { src, player, sides, results, die: 0, used: vec![] });
            answer = None;
        }
        loop {
            let run = self.kw.die_mod.clone().expect("在改点");
            if run.die >= run.results.len() {
                self.kw.die_mod = None;
                return Ok(Ok(self.finish_rolls(player, run.sides, run.results)));
            }
            let r = run.results[run.die];
            let Some(c) = self.permanents_of(player).into_iter().find(|&c| !run.used.contains(&c) && self.die_modify_usable(player, c)) else {
                let st = self.kw.die_mod.as_mut().unwrap();
                st.die += 1;
                st.used.clear();
                continue;
            };
            let values: Vec<i32> = [r + 1, r - 1].into_iter().filter(|&v| v >= 0).collect();
            match answer.take() {
                None => {
                    let options = values.iter().map(|&v| Opt::Mode(v as usize)).collect();
                    return Ok(Err(Decision::PickOptions { player, source: Some(c), purpose: Purpose::DieModify, options, min: 0, max: 1 }));
                }
                Some(Action::PickOptions { picks }) if picks.len() <= 1 && picks.iter().all(|&i| i < values.len()) => {
                    self.kw.die_mod.as_mut().unwrap().used.push(c);
                    if let Some(&i) = picks.first() {
                        let (cost, _) = self.die_modify_cost(c).expect("能改点");
                        self.pay_parts(player, c, &cost, &[], 0);
                        let turn = self.turn;
                        let e = self.kw.die_mod_uses.entry(c).or_insert((turn, 0));
                        if e.0 != turn {
                            *e = (turn, 0);
                        }
                        e.1 += 1;
                        self.kw.die_mod.as_mut().unwrap().results[run.die] = values[i];
                    }
                }
                Some(a) => return Err(EngineError::Illegal(format!("要选改不改点，不能 {a:?}"))),
            }
        }
    }

    /// 同步执行的路径里掷的骰（替代效果里、各掷一次比大小、重掷）也能改点：用事件中途提问（crate::suspend）逐颗问。
    /// 改完发每颗的「掷了骰」事件，返回改好的结果。
    pub(crate) fn modify_rolls_now(&mut self, player: PlayerId, sides: i32, mut results: Vec<i32>) -> Vec<i32> {
        if results.is_empty() || !self.permanents_of(player).into_iter().any(|c| self.die_modify_cost(c).is_some()) {
            return self.finish_rolls(player, sides, results);
        }
        for die in 0..results.len() {
            let mut used: Vec<ObjectId> = Vec::new();
            while let Some(c) = self.permanents_of(player).into_iter().find(|&c| !used.contains(&c) && self.die_modify_usable(player, c)) {
                used.push(c);
                let r = results[die];
                let values: Vec<i32> = [r + 1, r - 1].into_iter().filter(|&v| v >= 0).collect();
                let options = values.iter().map(|&v| Opt::Mode(v as usize)).collect();
                let d = Decision::PickOptions { player, source: Some(c), purpose: Purpose::DieModify, options, min: 0, max: 1 };
                // 要停下来问时先按不改往下走（这一遍会被丢掉）
                let Some(Action::PickOptions { picks }) = self.mid_ask(d) else { continue };
                let Some(&i) = picks.first().filter(|&&i| i < values.len()) else { continue };
                let (cost, _) = self.die_modify_cost(c).expect("能改点");
                self.pay_parts(player, c, &cost, &[], 0);
                let turn = self.turn;
                let e = self.kw.die_mod_uses.entry(c).or_insert((turn, 0));
                if e.0 != turn {
                    *e = (turn, 0);
                }
                e.1 += 1;
                results[die] = values[i];
            }
        }
        self.finish_rolls(player, sides, results)
    }

    /// 这个永久物的改点费用与每回合次数（没有改点异能返回 None）。
    fn die_modify_cost(&self, c: ObjectId) -> Option<(Cost, Option<u32>)> {
        self.chars(c).keywords.iter().find_map(|k| if let Keyword::DieModify { cost, limit } = k { Some((cost.clone(), *limit)) } else { None })
    }

    /// 此刻能不能用它改点：本回合次数没用完、付得起。
    fn die_modify_usable(&self, player: PlayerId, c: ObjectId) -> bool {
        let Some((cost, limit)) = self.die_modify_cost(c) else { return false };
        let used = self.kw.die_mod_uses.get(&c).filter(|(t, _)| *t == self.turn).map_or(0, |(_, n)| *n);
        limit.map_or(true, |l| used < l) && self.can_pay_parts(player, c, &cost, &[], 0)
    }

    fn finish_rolls(&mut self, player: PlayerId, sides: i32, results: Vec<i32>) -> Vec<i32> {
        for &r in &results {
            self.emit(Event::DiceRolled { player, sides, result: r });
        }
        if !results.is_empty() {
            self.emit(Event::DiceBatch { player, sides, results: results.clone() });
        }
        results
    }
}
