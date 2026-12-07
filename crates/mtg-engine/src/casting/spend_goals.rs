//! 「施放它时花了什么法术力」的条件（坚毅 Adamant、「若支付过 {W}{W}」、ConditionManaSpent、汇流 Converge、日光 Sunburst）：
//! 自动付费在总量不变的前提下，把花掉的颜色往这些条件上凑（crate::casting::costs）。
//!
//! 只看脚本写法、不认牌名。空虚（Emptiness，{4}{W/B}{W/B}）池里有 W W B B 时要把四点全花掉，两条进场异能才都触发；
//! 原来的方案先按首个合适的单位配混血、通用随手用，结果 W、B 各一点，一条都不触发。

use crate::ids::ObjectId;
use crate::mana::Color;
use crate::state::Game;

/// 一个花色目标。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpendGoal {
    /// 这种颜色至少花 n 点（坚毅 Adamant_n、「若支付过 {X}{X}」、「若支付过 {X}」）
    AtLeast(Color, u32),
    /// 任一颜色至少 n 点（`Adamant$ Any`）
    AnyAtLeast(u32),
    /// 颜色种类越多越好（汇流、日光）
    Distinct,
}

impl Game {
    /// 这张咒语在乎花了什么颜色的法术力吗：从脚本原文里认（多面牌看各面）。
    pub(crate) fn spend_goals(&self, card: ObjectId) -> Vec<SpendGoal> {
        let def = &self.obj(card).def;
        let mut out = Vec::new();
        let texts = def.source.iter().chain(def.faces.iter().filter_map(|f| f.source.as_ref()));
        for text in texts {
            parse_goals(text, &mut out);
        }
        if def.keywords.iter().any(|k| matches!(k, crate::card::Keyword::Sunburst)) && !out.contains(&SpendGoal::Distinct) {
            out.push(SpendGoal::Distinct);
        }
        out
    }
}

fn color_word(w: &str) -> Option<Color> {
    match w {
        "White" | "W" => Some(Color::W),
        "Blue" | "U" => Some(Color::U),
        "Black" | "B" => Some(Color::B),
        "Red" | "R" => Some(Color::R),
        "Green" | "G" => Some(Color::G),
        _ => None,
    }
}

fn push(out: &mut Vec<SpendGoal>, g: SpendGoal) {
    if !out.contains(&g) {
        out.push(g);
    }
}

/// 参数值：`Key$ 值` 里的值（到 `|`、行尾为止；关键字行 `K:etbCounter:P1P1:1:Adamant$ Red:说明` 里到 `:` 为止）。
fn values<'a>(text: &'a str, key: &str) -> Vec<&'a str> {
    text.match_indices(key).map(|(i, _)| text[i + key.len()..].split(['|', '\n', ':']).next().unwrap_or("").trim()).collect()
}

pub(crate) fn parse_goals(text: &str, out: &mut Vec<SpendGoal>) {
    // Count$Adamant[_n].<颜色>.<真>.<假>
    for (i, _) in text.match_indices("Adamant") {
        let rest = &text[i + "Adamant".len()..];
        let (n, rest) = match rest.strip_prefix('_') {
            Some(r) => {
                let digits: String = r.chars().take_while(|c| c.is_ascii_digit()).collect();
                (digits.parse().unwrap_or(3), &r[digits.len()..])
            }
            None => (3, rest),
        };
        if let Some(r) = rest.strip_prefix('.') {
            if let Some(c) = color_word(r.split('.').next().unwrap_or("")) {
                push(out, SpendGoal::AtLeast(c, n));
            }
        }
    }
    // `Adamant$ <颜色>|Any`（进场指示物的条件）
    for v in values(text, "Adamant$") {
        match color_word(v) {
            Some(c) => push(out, SpendGoal::AtLeast(c, 3)),
            None if v == "Any" => push(out, SpendGoal::AnyAtLeast(3)),
            None => {}
        }
    }
    // 「若支付过 {R}」：效果上的 ConditionManaSpent$、触发上的 ManaSpent$
    for key in ["ConditionManaSpent$", " ManaSpent$"] {
        for v in values(text, key) {
            let mut need = [0u32; 5];
            for w in v.split([' ', ',']) {
                if let Some(c) = color_word(w) {
                    need[c.index()] += 1;
                }
            }
            for c in Color::ALL {
                if need[c.index()] > 0 {
                    push(out, SpendGoal::AtLeast(c, need[c.index()]));
                }
            }
        }
    }
    if text.contains("$Converge") {
        push(out, SpendGoal::Distinct);
    }
}

/// 花掉的各色点数对这些目标的得分：达成一个目标 1000，未达成的按进度给一点（只用来在同样达成数里挑）。
pub(crate) fn spend_score(goals: &[SpendGoal], spent: &[u32; 5]) -> i64 {
    goals
        .iter()
        .map(|g| match *g {
            SpendGoal::AtLeast(c, n) => {
                let k = spent[c.index()];
                if k >= n { 1000 } else { k as i64 * 10 }
            }
            SpendGoal::AnyAtLeast(n) => {
                let k = spent.iter().copied().max().unwrap_or(0);
                if k >= n { 1000 } else { k as i64 * 10 }
            }
            SpendGoal::Distinct => spent.iter().filter(|&&k| k > 0).count() as i64 * 1000,
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_adamant_and_spent_conditions() {
        let mut g = Vec::new();
        parse_goals("T:Mode$ ChangesZone | CheckSVar$ CastSA>Count$Adamant_2.White.2.0 | x\nT:Mode$ ChangesZone | CheckSVar$ CastSA>Count$Adamant_2.Black.2.0", &mut g);
        assert_eq!(g, vec![SpendGoal::AtLeast(Color::W, 2), SpendGoal::AtLeast(Color::B, 2)]);
        let mut g = Vec::new();
        parse_goals("SVar:X:Count$Adamant.Red.1.0", &mut g);
        assert_eq!(g, vec![SpendGoal::AtLeast(Color::R, 3)]);
        let mut g = Vec::new();
        parse_goals("A:SP$ Pump | ConditionManaSpent$ G | x", &mut g);
        assert_eq!(g, vec![SpendGoal::AtLeast(Color::G, 1)]);
    }

    #[test]
    fn two_full_goals_beat_two_halves() {
        let goals = [SpendGoal::AtLeast(Color::W, 2), SpendGoal::AtLeast(Color::B, 2)];
        let wb = spend_score(&goals, &[1, 0, 1, 0, 0]);
        let ww = spend_score(&goals, &[2, 0, 0, 0, 0]);
        let both = spend_score(&goals, &[2, 0, 2, 0, 0]);
        assert!(ww > wb && both > ww);
    }
}
