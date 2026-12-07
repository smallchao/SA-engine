//! 613.7／613.8 同一层里持续效果的先后：A 依赖 B（先套 B 会改变 A 作用于谁、做什么）就 B 先套；
//! 没有依赖按时间戳；依赖成环时环里的按时间戳（613.8b）。
//!
//! 「依不依赖」要看具体效果，由 statics/layers.rs 给出判断；这里只管排。每对只判一次（判断要试套效果，代价不小）。

/// `items` 是这一层的效果，`timestamp` 取时间戳，`can_depend(a)` ＝ a 有可能依赖别的效果（作用于固定一组对象的不会），
/// `depends(a, b)` ＝ a 依赖 b。返回套用顺序。
///
/// 只对「有可能依赖」的效果判依赖：同一层堆了几百条固定对象的效果（反复起动「攻防互换」）时，
/// 排序是 n log n、判依赖是（可能依赖的条数 × n），不再是 n² 次试套外加 n³ 次查位置。
pub(crate) fn layer_order(items: &[usize], timestamp: impl Fn(usize) -> u64, can_depend: impl Fn(usize) -> bool, depends: impl Fn(usize, usize) -> bool) -> Vec<usize> {
    let mut left: Vec<usize> = items.to_vec();
    left.sort_by_key(|&i| timestamp(i));
    let maybe: mtg_meter::HashSet<usize> = left.iter().copied().filter(|&a| can_depend(a)).collect();
    if left.len() < 2 || maybe.is_empty() {
        return left;
    }
    // memo[(a, b)]：a 依赖 b
    let mut memo: mtg_meter::HashMap<(usize, usize), bool> = mtg_meter::HashMap::default();
    let mut out = Vec::with_capacity(left.len());
    while !left.is_empty() {
        // 找一个不依赖剩下任何效果的、时间戳最早的；找不到（成环）就取时间戳最早的
        let mut pick = 0;
        'outer: for (k, &a) in left.iter().enumerate() {
            if maybe.contains(&a) {
                for &b in &left {
                    if a != b && *memo.entry((a, b)).or_insert_with(|| depends(a, b)) {
                        continue 'outer;
                    }
                }
            }
            pick = k;
            break;
        }
        out.push(left.remove(pick));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::layer_order;

    #[test]
    fn timestamp_when_independent() {
        assert_eq!(layer_order(&[0, 1, 2], |i| [30, 10, 20][i], |_| true, |_, _| false), vec![1, 2, 0]);
    }

    #[test]
    fn dependency_goes_after_what_it_depends_on() {
        // 0 最早，但 0 依赖 2：2 先套
        assert_eq!(layer_order(&[0, 1, 2], |i| i as u64, |_| true, |a, b| (a, b) == (0, 2)), vec![1, 2, 0]);
    }

    #[test]
    fn fixed_effects_are_not_asked() {
        // 只有 0 可能依赖别的：别的不去判；0 依赖 1，排在 1 后面
        assert_eq!(
            layer_order(&[0, 1, 2], |i| i as u64, |a| a == 0, |a, b| {
                assert_eq!(a, 0);
                b == 1
            }),
            vec![1, 0, 2]
        );
    }

    #[test]
    fn cycle_falls_back_to_timestamp() {
        assert_eq!(layer_order(&[0, 1], |i| i as u64, |_| true, |_, _| true), vec![0, 1]);
    }
}
