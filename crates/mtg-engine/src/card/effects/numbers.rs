//! 几位牌手各自（秘密地）选一个数，再按结果分支：各自做一遍、最大的、最小的、不是最小的、都一样、不一样，
//! 以及「一人选数、另一人猜」。规则层在 crate::effects::numbers。

use std::collections::BTreeMap;

use serde::Serialize;

use crate::card::ability::{Amount, Node, TargetSlot, Who};
use crate::card::script::Params;
use crate::card::Unsupported;

/// 猜数：选数的人选一位猜的人，他从同样的候选里猜一个。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Guess {
    /// 可以当猜的人的牌手（`Guesser$`）
    pub guessers: Who,
    /// 猜中了（不改选定的数）
    pub correct: Vec<Node>,
    /// 猜错了：选定的数换成猜的数、记住猜的人
    pub wrong: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NumberSpec {
    pub choosers: Who,
    pub min: Amount,
    pub max: Amount,
    /// 候选里去掉来源先前选过的数（`RemoveChoices$ Remembered`）
    pub remove_chosen: bool,
    /// 选定的数记下来，之后不能再选（`RememberChosen$`）
    pub remember_chosen: bool,
    /// 对每位选了数的牌手：记住他、选定的数换成他的，做一遍（`ChooseNumberSubAbility$`）
    pub each: Vec<Node>,
    /// 选得最大的每一位（`Highest$`）；`remember_highest`：之后记住这些牌手
    pub highest: Vec<Node>,
    pub remember_highest: bool,
    pub lowest: Vec<Node>,
    pub not_lowest: Vec<Node>,
    /// 大家选得一样／不一样（`MatchedAbility$`／`UnmatchedAbility$`）
    pub matched: Vec<Node>,
    pub unmatched: Vec<Node>,
    pub guess: Option<Box<Guess>>,
}

impl NumberSpec {
    pub fn branches(&self) -> Vec<&Vec<Node>> {
        let mut v = vec![&self.each, &self.highest, &self.lowest, &self.not_lowest, &self.matched, &self.unmatched];
        if let Some(g) = &self.guess {
            v.push(&g.correct);
            v.push(&g.wrong);
        }
        v
    }

    pub fn shift(&mut self, offset: usize) {
        let fix = |w: &mut Who| {
            if let Who::Slot(i) = w {
                *i += offset;
            }
        };
        fix(&mut self.choosers);
        let shift_all = |ns: &mut Vec<Node>| ns.iter_mut().for_each(|n| *n = n.shifted(offset));
        for ns in [&mut self.each, &mut self.highest, &mut self.lowest, &mut self.not_lowest, &mut self.matched, &mut self.unmatched] {
            shift_all(ns);
        }
        if let Some(g) = self.guess.as_mut() {
            fix(&mut g.guessers);
            shift_all(&mut g.correct);
            shift_all(&mut g.wrong);
        }
    }
}

/// ChooseNumber 带着这些参数时交给这里（只有普通的「选一个数」留在 card/effects/flow.rs）。
pub fn wants(p: &Params) -> bool {
    ["ChooseNumberSubAbility", "Highest", "Lowest", "NotLowest", "MatchedAbility", "UnmatchedAbility", "Guesser", "RemoveChoices"].iter().any(|k| p.peek(k).is_some())
}

pub fn compile(p: &mut Params, svars: &BTreeMap<String, String>, parent: &[TargetSlot], choosers: Who, depth: usize) -> Result<NumberSpec, Unsupported> {
    let sub = |p: &mut Params, key: &str| -> Result<Vec<Node>, Unsupported> {
        match p.take(key) {
            Some(n) => crate::card::effects::flow::nested(&n, svars, parent, depth),
            None => Ok(vec![]),
        }
    };
    let each = sub(p, "ChooseNumberSubAbility")?;
    let highest = sub(p, "Highest")?;
    let lowest = sub(p, "Lowest")?;
    let not_lowest = sub(p, "NotLowest")?;
    let matched = sub(p, "MatchedAbility")?;
    let unmatched = sub(p, "UnmatchedAbility")?;
    let guess = match p.take("Guesser") {
        None => None,
        Some(g) => {
            let guessers = crate::card::ability::parse_defined(&g, parent.len().checked_sub(1))?;
            Some(Box::new(Guess { guessers, correct: sub(p, "GuessCorrect")?, wrong: sub(p, "GuessWrong")? }))
        }
    };
    let remove_chosen = match p.take("RemoveChoices").as_deref() {
        None => false,
        Some("Remembered") => true,
        Some(r) => return Err(Unsupported(format!("RemoveChoices {r}"))),
    };
    let amount = |p: &mut Params, key: &str, d: i32| -> Result<Amount, Unsupported> { p.take(key).map_or(Ok(Amount::Fixed(d)), |v| Amount::parse(&v, svars)) };
    let min = amount(p, "Min", 0)?;
    let max = amount(p, "Max", 99)?;
    // 秘密地选：问的时候本来就只问一人、别人看不到（选定的数不进视图）
    p.take("Secretly");
    p.take("ListTitle");
    Ok(NumberSpec { choosers, min, max, remove_chosen, remember_chosen: p.flag("RememberChosen"), each, highest, remember_highest: p.flag("RememberHighest"), lowest, not_lowest, matched, unmatched, guess })
}
