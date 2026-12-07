//! 计数器、快照、虚拟时钟（测量模式）的行为。
//!
//! 测量模式是整个进程的开关：这个文件里只开不关（各测试并行跑，谁关了会让别人读到真时间）；
//! 关掉／读环境变量的那条路在 tests/modes.rs（单独一个进程）。

use std::collections::BTreeMap;
use std::time::Duration;

use mtg_meter::{bump, now, set_measurement, since, snapshot, HashMap, HashSet, Snapshot, Work, KINDS, NAMES};

const ALL: [Work; KINDS] = [Work::Submit, Work::LegalActions, Work::Refresh, Work::Sba, Work::Fork];

#[test]
fn names_line_up_with_work_kinds() {
    assert_eq!(NAMES.len(), KINDS);
    let named: Vec<&str> = ALL.iter().map(|w| NAMES[*w as usize]).collect();
    assert_eq!(named, ["submit", "legal_actions", "refresh", "sba", "fork"]);
}

#[test]
fn each_kind_has_its_own_virtual_cost() {
    // 每种工作各记一笔，虚拟耗时就是它的单价（微秒）
    let expected_us = [(Work::Submit, 40), (Work::LegalActions, 25), (Work::Refresh, 15), (Work::Sba, 5), (Work::Fork, 60)];
    for (work, us) in expected_us {
        let before = snapshot();
        bump(work);
        let delta = snapshot().since(before);
        assert_eq!(delta.get(work), 1, "{work:?}");
        assert_eq!(delta.0.iter().sum::<u64>(), 1, "只记了这一种：{work:?}");
        assert_eq!(delta.virtual_time(), Duration::from_micros(us), "{work:?}");
    }
}

#[test]
fn snapshot_difference_saturates_and_add_accumulates() {
    let early = Snapshot([1, 2, 3, 4, 5]);
    let late = Snapshot([3, 2, 10, 4, 6]);
    assert_eq!(late.since(early), Snapshot([2, 0, 7, 0, 1]));
    // 反着减不会下溢：拿后面的当「之前」也只给 0
    assert_eq!(early.since(late), Snapshot([0, 0, 0, 0, 0]));

    let mut total = Snapshot::default();
    total.add(late.since(early));
    total.add(Snapshot([1, 1, 1, 1, 1]));
    assert_eq!(total, Snapshot([3, 1, 8, 1, 2]));
    assert_eq!(total.get(Work::Refresh), 8);
    // 3×40 + 1×25 + 8×15 + 1×5 + 2×60
    assert_eq!(total.virtual_time(), Duration::from_micros(120 + 25 + 120 + 5 + 120));
}

#[test]
fn counts_are_per_thread() {
    let before = snapshot();
    let other = std::thread::spawn(|| {
        let start = snapshot();
        for _ in 0..7 {
            bump(Work::Fork);
        }
        snapshot().since(start)
    })
    .join()
    .unwrap();
    assert_eq!(other.get(Work::Fork), 7);
    assert_eq!(snapshot().since(before).get(Work::Fork), 0, "别的线程的工作不记在这条线程上");
}

#[test]
fn measured_clock_moves_only_with_work_and_is_reproducible() {
    set_measurement(true);
    // 两条线程做同样的工作，各自的虚拟时钟走得一模一样（与机器快慢、忙闲无关）
    let run = || {
        std::thread::spawn(|| {
            let t = now();
            let idle = since(t);
            std::thread::sleep(Duration::from_millis(3));
            let after_sleep = since(t);
            for _ in 0..3 {
                bump(Work::Submit);
            }
            bump(Work::LegalActions);
            (idle, after_sleep, since(t))
        })
        .join()
        .unwrap()
    };
    let a = run();
    let b = run();
    assert_eq!(a.0, Duration::ZERO);
    assert_eq!(a.1, Duration::ZERO, "测量模式下睡觉不算时间");
    assert_eq!(a.2, Duration::from_micros(3 * 40 + 25));
    assert_eq!(a, b);
}

#[test]
fn since_never_goes_negative() {
    set_measurement(true);
    let later = now() + Duration::from_secs(5);
    assert_eq!(since(later), Duration::ZERO);
}

#[test]
fn wall_start_is_fixed_for_the_process() {
    let a = mtg_meter::wall_start();
    std::thread::sleep(Duration::from_millis(1));
    let b = std::thread::spawn(mtg_meter::wall_start).join().unwrap();
    assert_eq!(a, b);
}

#[test]
fn fixed_seed_maps_iterate_in_the_same_order_every_time() {
    // 标准库的 HashMap 每个实例随机播种；这里的两份同样插入，遍历顺序必须一致（同种子逐字节复现靠它）
    let keys: Vec<String> = (0..200).map(|i| format!("card-{i}")).collect();
    let build = |order: &[String]| {
        let mut m: HashMap<String, usize> = HashMap::default();
        for (i, k) in order.iter().enumerate() {
            m.insert(k.clone(), i);
        }
        m.keys().cloned().collect::<Vec<_>>()
    };
    let first = build(&keys);
    assert_eq!(first, build(&keys));
    // 别的线程里建的也一样（不是线程局部的种子）
    let keys2 = keys.clone();
    let elsewhere = std::thread::spawn(move || {
        let s: HashSet<String> = keys2.iter().cloned().collect();
        s.into_iter().collect::<Vec<_>>()
    })
    .join()
    .unwrap();
    let here: HashSet<String> = keys.iter().cloned().collect();
    assert_eq!(here.into_iter().collect::<Vec<_>>(), elsewhere);
    // 和随机播种的标准 HashMap 对照：同一份数据，标准库的两个实例几乎总是顺序不同——说明上面的一致不是巧合
    let std_order = |seed_salt: usize| {
        let mut m: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        for (i, k) in keys.iter().enumerate() {
            m.insert(k.clone(), i + seed_salt);
        }
        m.into_keys().collect::<Vec<_>>()
    };
    let differs = (0..4).any(|i| std_order(i) != std_order(i + 10));
    let sorted: BTreeMap<String, ()> = first.iter().map(|k| (k.clone(), ())).collect();
    assert_eq!(sorted.len(), 200, "内容不丢");
    assert!(differs, "标准 HashMap 应当随机播种（对照组）");
}
