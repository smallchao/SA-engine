//! 「每组各选一张」的二分匹配（group_pick.rs 的纯函数）：用小规模随机实例对照穷举，
//! 验 fits／assign／max_picks 与真正的最大匹配一致，project／toggle 的结果总是合法、并保持各自承诺的性质。

use mtg_engine::group_pick::{assign, candidates, fits, max_picks, project, toggle, GroupLabel, PickGroup};
use mtg_engine::ObjectId;

/// 线性同余：测试里自带，免得依赖引擎的随机数
struct Lcg(u64);
impl Lcg {
    fn next(&mut self, m: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) % m
    }
}

/// 随机实例：2–4 组，牌编号 1–6，每组 0–4 张
fn random_groups(r: &mut Lcg) -> Vec<PickGroup> {
    let n = 2 + r.next(3) as usize;
    (0..n)
        .map(|i| {
            let mut cards: Vec<ObjectId> = (0..r.next(5)).map(|_| ObjectId(1 + r.next(6) as u32)).collect();
            cards.sort();
            cards.dedup();
            PickGroup { label: if i % 2 == 0 { GroupLabel::Type(format!("T{i}")) } else { GroupLabel::Power(i as i32) }, cards }
        })
        .collect()
}

/// 穷举：这几张能不能分到互不相同的组
fn brute_fits(groups: &[PickGroup], picks: &[ObjectId]) -> bool {
    fn go(groups: &[PickGroup], picks: &[ObjectId], used: &mut Vec<bool>) -> bool {
        let Some((&c, rest)) = picks.split_first() else { return true };
        for g in 0..groups.len() {
            if !used[g] && groups[g].cards.contains(&c) {
                used[g] = true;
                if go(groups, rest, used) {
                    return true;
                }
                used[g] = false;
            }
        }
        false
    }
    let mut seen = picks.to_vec();
    seen.sort();
    seen.dedup();
    seen.len() == picks.len() && go(groups, picks, &mut vec![false; groups.len()])
}

/// 穷举：所有子集里分得开的最大张数
fn brute_max(groups: &[PickGroup]) -> usize {
    let cands = candidates(groups);
    (0..1u32 << cands.len())
        .filter_map(|mask| {
            let picks: Vec<ObjectId> = cands.iter().enumerate().filter(|(i, _)| mask >> i & 1 == 1).map(|(_, &c)| c).collect();
            brute_fits(groups, &picks).then_some(picks.len())
        })
        .max()
        .unwrap_or(0)
}

fn random_picks(r: &mut Lcg) -> Vec<ObjectId> {
    (0..r.next(5)).map(|_| ObjectId(1 + r.next(7) as u32)).collect()
}

#[test]
fn fits_and_max_picks_agree_with_brute_force() {
    let mut r = Lcg(1);
    for _ in 0..400 {
        let groups = random_groups(&mut r);
        assert_eq!(max_picks(&groups), brute_max(&groups), "{groups:?}");
        for _ in 0..5 {
            let picks = random_picks(&mut r);
            assert_eq!(fits(&groups, &picks), brute_fits(&groups, &picks), "{groups:?} {picks:?}");
        }
    }
}

/// assign：合法时每张分到一组、组互不相同、组里确实有这张；不合法时 None
#[test]
fn assign_returns_a_valid_matching() {
    let mut r = Lcg(2);
    for _ in 0..400 {
        let groups = random_groups(&mut r);
        let picks = random_picks(&mut r);
        match assign(&groups, &picks) {
            Some(slots) => {
                assert!(brute_fits(&groups, &picks));
                assert_eq!(slots.len(), picks.len());
                let mut uniq = slots.clone();
                uniq.sort();
                uniq.dedup();
                assert_eq!(uniq.len(), slots.len(), "组互不相同：{slots:?}");
                for (c, g) in picks.iter().zip(&slots) {
                    assert!(groups[*g].cards.contains(c), "{c:?} 不在第 {g} 组");
                }
            }
            None => assert!(!brute_fits(&groups, &picks), "{groups:?} {picks:?}"),
        }
    }
}

/// project：结果总是合法、是原选择按先后能留下的那些（保序）；fill 时补到最大匹配
#[test]
fn project_is_legal_order_preserving_and_fills_to_max() {
    let mut r = Lcg(3);
    for _ in 0..400 {
        let groups = random_groups(&mut r);
        let picks = random_picks(&mut r);
        let kept = project(&groups, &picks, false);
        assert!(fits(&groups, &kept));
        let mut it = picks.iter();
        assert!(kept.iter().all(|k| it.any(|p| p == k)), "保序子序列：{picks:?} → {kept:?}");
        // 贪心按先后留：每一张被丢的，加进来都会分不开
        for p in &picks {
            if !kept.contains(p) {
                let prefix: Vec<ObjectId> = kept.iter().copied().take_while(|k| picks.iter().position(|x| x == k) < picks.iter().position(|x| x == p)).collect();
                let mut with = prefix.clone();
                with.push(*p);
                assert!(!fits(&groups, &with) || prefix.contains(p), "{p:?} 本可以留下：{picks:?} → {kept:?}");
            }
        }
        let filled = project(&groups, &picks, true);
        assert!(fits(&groups, &filled));
        assert_eq!(filled.len(), max_picks(&groups), "补满到最大匹配");
        assert!(filled.starts_with(&kept), "补的在后面");
    }
}

/// toggle：点已选的取消；点新的结果仍合法且含它（放得下时）；完全不在任何组里的点了不变
#[test]
fn toggle_keeps_the_selection_legal() {
    let mut r = Lcg(4);
    for _ in 0..400 {
        let groups = random_groups(&mut r);
        let current = project(&groups, &random_picks(&mut r), false);
        let c = ObjectId(1 + r.next(7) as u32);
        let next = toggle(&groups, &current, c);
        assert!(fits(&groups, &next), "{groups:?} {current:?} 点 {c:?} → {next:?}");
        if current.contains(&c) {
            assert!(!next.contains(&c) && next.len() + 1 == current.len(), "再点取消");
        } else if groups.iter().any(|g| g.cards.contains(&c)) {
            assert!(next.contains(&c), "在某组里的牌点了就选上（必要时换掉一张）");
            assert!(next.len() >= current.len() && next.len() <= current.len() + 1);
        } else {
            assert_eq!(next, current, "不在任何组里：点了不变");
        }
    }
}

#[test]
fn candidates_dedup_in_group_order() {
    let g = |cards: &[u32]| PickGroup { label: GroupLabel::Type("X".into()), cards: cards.iter().map(|&c| ObjectId(c)).collect() };
    let groups = [g(&[3, 1]), g(&[1, 2]), g(&[]), g(&[3, 4])];
    assert_eq!(candidates(&groups), vec![ObjectId(3), ObjectId(1), ObjectId(2), ObjectId(4)]);
    assert!(candidates(&[]).is_empty());
    assert_eq!(max_picks(&[g(&[]), g(&[])]), 0, "空组选不了");
    assert!(fits(&groups, &[]), "什么都不选总是合法");
}
