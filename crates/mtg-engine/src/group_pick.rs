//! 「每组各选一张」合成一问：每种牌类别（大一统飞将亚崔夏）、每种基本地类别、
//! 队伍、每种力量……以前一组一问，每问都要「点牌＋确定」；现在所有候选一次摆出来，
//! 选中的几张只要能一一分到不同的组就合法（一张牌带几种类别也只算其中一组）。
//!
//! 合法性是二分匹配：选中的牌 ↔ 组。引擎结算时、界面换选时都用这里的同一套算法。

use serde::Serialize;

use crate::ids::ObjectId;

/// 组名：牌类别／子类别（脚本写法，`Creature`、`Plains`、`Creature.Cleric`），或力量值。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum GroupLabel {
    Type(String),
    Power(i32),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PickGroup {
    pub label: GroupLabel,
    pub cards: Vec<ObjectId>,
}

/// 增量匹配：`owner[g]`＝第 g 组现在分给了哪张牌。
struct Matching<'a> {
    groups: &'a [PickGroup],
    owner: Vec<Option<ObjectId>>,
}

impl<'a> Matching<'a> {
    fn new(groups: &'a [PickGroup]) -> Self {
        Matching { groups, owner: vec![None; groups.len()] }
    }

    /// 给 c 找一组（必要时让已分好的牌挪到别组）；找不到就原样不动、返回 false。
    fn add(&mut self, c: ObjectId) -> bool {
        let mut seen = vec![false; self.groups.len()];
        let saved = self.owner.clone();
        if self.augment(c, &mut seen) {
            true
        } else {
            self.owner = saved;
            false
        }
    }

    fn augment(&mut self, c: ObjectId, seen: &mut [bool]) -> bool {
        for g in 0..self.groups.len() {
            if seen[g] || !self.groups[g].cards.contains(&c) {
                continue;
            }
            seen[g] = true;
            let free = match self.owner[g] {
                None => true,
                Some(o) => self.augment(o, seen),
            };
            if free {
                self.owner[g] = Some(c);
                return true;
            }
        }
        false
    }
}

/// 所有组里出现过的牌（按组的先后、去重）。
pub fn candidates(groups: &[PickGroup]) -> Vec<ObjectId> {
    let mut out = Vec::new();
    for g in groups {
        for &c in &g.cards {
            if !out.contains(&c) {
                out.push(c);
            }
        }
    }
    out
}

/// 这几张能不能一一分到不同的组。
pub fn fits(groups: &[PickGroup], picks: &[ObjectId]) -> bool {
    let mut m = Matching::new(groups);
    picks.iter().enumerate().all(|(i, &c)| !picks[..i].contains(&c) && m.add(c))
}

/// 每张选中的牌分到第几组（`fits` 不成立时 None）。
pub fn assign(groups: &[PickGroup], picks: &[ObjectId]) -> Option<Vec<usize>> {
    let mut m = Matching::new(groups);
    for (i, &c) in picks.iter().enumerate() {
        if picks[..i].contains(&c) || !m.add(c) {
            return None;
        }
    }
    Some(picks.iter().map(|c| m.owner.iter().position(|o| o.as_ref() == Some(c)).unwrap_or(0)).collect())
}

/// 把一份选择收成合法的：按先后留下还分得开的；`fill` 时再按组的先后补到最多能选几张为止。
/// AI 或旧客户端交来的不合约束的选择不报错，照这个收。
pub fn project(groups: &[PickGroup], picks: &[ObjectId], fill: bool) -> Vec<ObjectId> {
    let mut m = Matching::new(groups);
    let mut out = Vec::new();
    for &c in picks {
        if !out.contains(&c) && m.add(c) {
            out.push(c);
        }
    }
    if fill {
        for c in candidates(groups) {
            if !out.contains(&c) && m.add(c) {
                out.push(c);
            }
        }
    }
    out
}

/// 最多能选几张（最大匹配）。
pub fn max_picks(groups: &[PickGroup]) -> usize {
    project(groups, &[], true).len()
}

/// 界面上点了 c：已选就取消；放得下就加；放不下就换掉一张和它抢组的（先换最早选的）。
pub fn toggle(groups: &[PickGroup], current: &[ObjectId], c: ObjectId) -> Vec<ObjectId> {
    if let Some(i) = current.iter().position(|&x| x == c) {
        let mut v = current.to_vec();
        v.remove(i);
        return v;
    }
    let mut v = current.to_vec();
    v.push(c);
    if fits(groups, &v) {
        return v;
    }
    let shares = |x: ObjectId| groups.iter().any(|g| g.cards.contains(&x) && g.cards.contains(&c));
    // 先试和它同组的，再试别的
    let order: Vec<usize> = (0..current.len()).filter(|&i| shares(current[i])).chain((0..current.len()).filter(|&i| !shares(current[i]))).collect();
    for i in order {
        let mut w = current.to_vec();
        w.remove(i);
        w.push(c);
        if fits(groups, &w) {
            return w;
        }
    }
    current.to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(label: &str, cards: &[u32]) -> PickGroup {
        PickGroup { label: GroupLabel::Type(label.into()), cards: cards.iter().map(|&c| ObjectId(c)).collect() }
    }
    fn ids(v: &[u32]) -> Vec<ObjectId> {
        v.iter().map(|&c| ObjectId(c)).collect()
    }

    /// 神器生物（1）既能当神器也能当生物，但只能算一组
    #[test]
    fn multi_type_card_counts_once() {
        let groups = [g("Artifact", &[1, 2]), g("Creature", &[1]), g("Land", &[3])];
        assert!(fits(&groups, &ids(&[1, 2, 3])), "1 当生物、2 当神器");
        assert!(!fits(&groups, &ids(&[1, 1])));
        let only = [g("Artifact", &[1]), g("Creature", &[1])];
        assert!(!fits(&only, &ids(&[1, 1])));
        assert_eq!(max_picks(&only), 1);
        assert_eq!(max_picks(&groups), 3);
    }

    #[test]
    fn project_keeps_order_and_fills() {
        let groups = [g("Creature", &[1, 2]), g("Land", &[3, 4])];
        assert_eq!(project(&groups, &ids(&[2, 1]), false), ids(&[2]), "1 和 2 抢同一组，留先选的");
        assert_eq!(project(&groups, &ids(&[2]), true), ids(&[2, 3]));
    }

    #[test]
    fn toggle_swaps_within_group() {
        let groups = [g("Creature", &[1, 2]), g("Land", &[3, 4])];
        assert_eq!(toggle(&groups, &ids(&[1, 3]), ObjectId(2)), ids(&[3, 2]), "换掉同组的 1");
        assert_eq!(toggle(&groups, &ids(&[1, 3]), ObjectId(3)), ids(&[1]), "再点取消");
        assert_eq!(toggle(&groups, &ids(&[1]), ObjectId(4)), ids(&[1, 4]));
    }

    /// 换的时候能让多类别的牌挪到别组
    #[test]
    fn toggle_reroutes_multi_type() {
        let groups = [g("Artifact", &[1, 2]), g("Creature", &[1, 5])];
        // 1 先占了神器，再点 2：1 挪去当生物
        assert!(fits(&groups, &ids(&[1, 2])));
        assert_eq!(toggle(&groups, &ids(&[1]), ObjectId(2)), ids(&[1, 2]));
        assert_eq!(assign(&groups, &ids(&[1, 2])), Some(vec![1, 0]));
    }
}
