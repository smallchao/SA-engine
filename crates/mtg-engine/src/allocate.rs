//! 分配：把一个总数分给几个对象，战斗伤害（多阻挡、践踏、一个阻挡者挡几个进攻者）、「分配伤害」的咒语、分配指示物。
//!
//! 约束只在这里写一份（[`AllocSpec`]），合不合法只在这里判；另外负责两件自动化的事：
//! 只有一种合法分法就直接分、不问人（[`AllocSpec::forced`]）；每次问人都附一份推荐分法（[`AllocSpec::suggest`]），
//! 界面预先填好、可以直接确认或设成自动采用，AI 也直接用它。

use serde::Serialize;

use crate::state::Target;

/// 一次分配的全部约束。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AllocSpec {
    pub total: i32,
    pub targets: Vec<Target>,
    /// 每个目标至少分几点（分配伤害的咒语是 1，战斗伤害是 0）
    pub min_each: i32,
    /// 每个目标的致命量（战斗伤害用；空＝不适用）。有死触的来源 1 点就算致命（702.2c）
    pub lethal: Vec<i32>,
    /// 践踏：这个下标（被攻击的牌手或鹏洛客）只有在其余每个都分够致命量后才能分到（702.19c）
    pub excess_to: Option<usize>,
    /// 只能全部分给其中一个（「可以把战斗伤害分给防御牌手操控的一个生物」）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub single: bool,
    /// 分给几种颜色（「加 X 点法术力，颜色任意组合」）：这时 `targets` 为空，每种颜色一格
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub colors: Vec<crate::mana::Color>,
}

impl AllocSpec {
    pub fn new(total: i32, targets: Vec<Target>, min_each: i32) -> AllocSpec {
        AllocSpec { total, targets, min_each, lethal: vec![], excess_to: None, single: false, colors: vec![] }
    }

    /// 把 `total` 点法术力分给这几种颜色（每种可以是 0）。
    pub fn mana(total: i32, colors: Vec<crate::mana::Color>) -> AllocSpec {
        AllocSpec { total, targets: vec![], min_each: 0, lethal: vec![], excess_to: None, single: false, colors }
    }

    /// 一共几格：对象／牌手，或颜色。
    pub fn len(&self) -> usize {
        if self.colors.is_empty() { self.targets.len() } else { self.colors.len() }
    }

    fn lethal_of(&self, i: usize) -> i32 {
        self.lethal.get(i).copied().unwrap_or(0)
    }

    /// 回答合不合法。
    pub fn validate(&self, amounts: &[i32]) -> Result<(), String> {
        if amounts.len() != self.len() || amounts.iter().sum::<i32>() != self.total {
            return Err(format!("要把 {} 全部分完，每个目标给一个数", self.total));
        }
        if amounts.iter().any(|a| *a < self.min_each) {
            return Err(format!("每个目标至少分 {}", self.min_each));
        }
        if self.single && amounts.iter().filter(|&&a| a > 0).count() > 1 {
            return Err("只能全部分给其中一个".into());
        }
        if let Some(ex) = self.excess_to {
            let short = (0..self.len()).any(|i| i != ex && amounts[i] < self.lethal_of(i));
            if short && amounts[ex] > 0 {
                return Err("践踏：每个阻挡者都分够致命量后，余量才能分给被攻击的一方".into());
            }
        }
        Ok(())
    }

    /// 只有一种合法分法时返回它（不必问人）。
    pub fn forced(&self) -> Option<Vec<i32>> {
        let n = self.len();
        if n == 0 {
            return Some(vec![]);
        }
        if n == 1 {
            return Some(vec![self.total]);
        }
        // 每个都只能给最低：没得选
        if self.total == self.min_each * n as i32 {
            return Some(vec![self.min_each; n]);
        }
        // 践踏且总数刚好只够（或不够）给阻挡者分致命量：只有阻挡者之间还能挪，不算唯一
        None
    }

    /// 推荐分法。
    /// - 有致命量（战斗伤害）：按致命量从小到大给够，杀掉尽量多的；践踏的余量打给被攻击的一方，
    ///   不践踏的余量压在最后一个给够的上（没有能给够的，就压在致命量最小的那个上）。
    /// - 没有致命量（分配伤害、指示物）：每个先给最低，余量从第一个开始逐个平摊。
    pub fn suggest(&self) -> Vec<i32> {
        let n = self.len();
        if let Some(f) = self.forced() {
            return f;
        }
        // 只能给一个：默认照常给第一个（未被阻挡的进攻生物打防御者）
        if self.single {
            let mut out = vec![0; n];
            out[0] = self.total;
            return out;
        }
        let mut out = vec![self.min_each; n];
        let mut left = self.total - self.min_each * n as i32;
        if !self.lethal.is_empty() {
            let mut order: Vec<usize> = (0..n).filter(|&i| Some(i) != self.excess_to).collect();
            order.sort_by_key(|&i| (self.lethal_of(i), i));
            let mut last_filled = None;
            for &i in &order {
                let need = (self.lethal_of(i) - out[i]).max(0);
                if need <= left {
                    out[i] += need;
                    left -= need;
                    last_filled = Some(i);
                } else {
                    break;
                }
            }
            if left > 0 {
                let to = self.excess_to.or(last_filled).or_else(|| order.first().copied()).unwrap_or(0);
                // 践踏时若还有阻挡者没给够，余量只能继续压在阻挡者上
                let to = match self.excess_to {
                    Some(ex) if order.iter().any(|&i| out[i] < self.lethal_of(i)) => order.iter().copied().find(|&i| out[i] < self.lethal_of(i)).unwrap_or(ex),
                    _ => to,
                };
                out[to] += left;
            }
            return out;
        }
        let mut i = 0;
        while left > 0 && n > 0 {
            out[i % n] += 1;
            left -= 1;
            i += 1;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{ObjectId, PlayerId};

    fn obj(n: u32) -> Target {
        Target::Object(ObjectId(n))
    }

    #[test]
    fn combat_suggestion_kills_the_most_and_tramples_over() {
        // 6 点践踏，挡的是 3/3 和 2/2：先杀 2/2 再杀 3/3，余 1 打牌手
        let spec = AllocSpec { total: 6, targets: vec![obj(1), obj(2), Target::Player(PlayerId(1))], min_each: 0, lethal: vec![3, 2, 0], excess_to: Some(2), single: false, colors: vec![] };
        assert_eq!(spec.suggest(), vec![3, 2, 1]);
        assert!(spec.validate(&[3, 2, 1]).is_ok());
        assert!(spec.validate(&[2, 2, 2]).is_err());
        // 不够全杀：只杀得了 2/2，剩下压在没杀死的那个上，不能打过去
        let spec = AllocSpec { total: 4, ..spec };
        assert_eq!(spec.suggest(), vec![2, 2, 0]);
    }

    #[test]
    fn forced_and_even_split() {
        assert_eq!(AllocSpec::new(5, vec![obj(1)], 1).forced(), Some(vec![5]));
        assert_eq!(AllocSpec::new(2, vec![obj(1), obj(2)], 1).forced(), Some(vec![1, 1]));
        assert_eq!(AllocSpec::new(5, vec![obj(1), obj(2)], 1).suggest(), vec![3, 2]);
    }
}
