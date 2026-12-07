//! 分配约束 `AllocSpec`：合法性（总数、每格下限、只能给一个、践踏余量）、唯一分法免问、推荐分法
//! （战斗伤害先杀小的、践踏余量打过去、分配伤害平摊、法术力颜色），以及推荐分法总是合法。

use mtg_engine::allocate::AllocSpec;
use mtg_engine::mana::Color;
use mtg_engine::{ObjectId, PlayerId, Target};

fn obj(n: u32) -> Target {
    Target::Object(ObjectId(n))
}

fn face() -> Target {
    Target::Player(PlayerId(1))
}

/// 战斗伤害：挡的几个按致命量；`trample` 时最后一格是被攻击的牌手
fn combat(total: i32, lethal: &[i32], trample: bool) -> AllocSpec {
    let mut targets: Vec<Target> = (0..lethal.len() as u32).map(|i| obj(i + 1)).collect();
    let mut lethal = lethal.to_vec();
    let mut spec = AllocSpec::new(total, vec![], 0);
    if trample {
        targets.push(face());
        lethal.push(0);
        spec.excess_to = Some(targets.len() - 1);
    }
    spec.targets = targets;
    spec.lethal = lethal;
    spec
}

#[test]
fn validate_requires_full_total_and_one_entry_per_target() {
    let spec = AllocSpec::new(5, vec![obj(1), obj(2)], 0);
    assert!(spec.validate(&[3, 2]).is_ok());
    assert!(spec.validate(&[5, 0]).is_ok());
    assert!(spec.validate(&[3, 1]).is_err(), "没分完");
    assert!(spec.validate(&[3, 3]).is_err(), "分多了");
    assert!(spec.validate(&[5]).is_err(), "格数不对");
    assert!(spec.validate(&[6, -1]).is_err(), "负数低于下限 0");
}

#[test]
fn validate_min_each_and_single() {
    let spec = AllocSpec::new(4, vec![obj(1), obj(2), obj(3)], 1);
    assert!(spec.validate(&[2, 1, 1]).is_ok());
    assert!(spec.validate(&[3, 1, 0]).is_err(), "分配伤害每个目标至少 1");
    let mut single = AllocSpec::new(3, vec![obj(1), obj(2)], 0);
    single.single = true;
    assert!(single.validate(&[0, 3]).is_ok());
    assert!(single.validate(&[1, 2]).is_err(), "只能全部给一个");
}

/// 践踏：每个阻挡者都分够致命量之前，被攻击的一方一点都拿不到
#[test]
fn validate_trample_lethal_first() {
    let spec = combat(6, &[3, 2], true);
    assert!(spec.validate(&[3, 2, 1]).is_ok());
    assert!(spec.validate(&[4, 2, 0]).is_ok(), "多给阻挡者也行");
    assert!(spec.validate(&[2, 2, 2]).is_err(), "3/3 没给够就打脸");
    assert!(spec.validate(&[6, 0, 0]).is_ok(), "不打脸时阻挡者之间随便分");
    let dt = AllocSpec { lethal: vec![1, 1, 0], ..combat(6, &[1, 1], true) };
    assert!(dt.validate(&[1, 1, 4]).is_ok(), "死触：1 点就算致命");
}

#[test]
fn forced_when_there_is_no_choice() {
    assert_eq!(AllocSpec::new(7, vec![], 0).forced(), Some(vec![]));
    assert_eq!(AllocSpec::new(7, vec![obj(1)], 0).forced(), Some(vec![7]));
    assert_eq!(AllocSpec::new(3, vec![obj(1), obj(2), obj(3)], 1).forced(), Some(vec![1, 1, 1]), "每个只能给最低");
    assert_eq!(AllocSpec::new(4, vec![obj(1), obj(2), obj(3)], 1).forced(), None);
    assert_eq!(combat(5, &[3, 2], true).forced(), None, "践踏刚好够也还能在阻挡者之间挪");
    assert_eq!(AllocSpec::mana(3, vec![Color::R]).forced(), Some(vec![3]), "一种颜色就全给它");
}

/// 战斗推荐：先杀致命量小的、杀得越多越好；不践踏的余量压在最后一个杀死的上（4 点打 3/3＋2/2：杀 2/2、余量也压它）；
/// 一个都杀不死压在致命量最小的上；践踏的余量打过去，但还有没杀死的阻挡者时先压那个
#[test]
fn combat_suggestions() {
    let table: [(i32, &[i32], bool, &[i32]); 6] = [
        (5, &[3, 2], false, &[3, 2]),
        (6, &[3, 2], false, &[4, 2]),
        (4, &[3, 2], false, &[0, 4]),
        (1, &[3, 2], false, &[0, 1]),
        (7, &[3, 2], true, &[3, 2, 2]),
        (4, &[3, 2], true, &[2, 2, 0]),
    ];
    for (total, lethal, trample, want) in table {
        let spec = combat(total, lethal, trample);
        let got = spec.suggest();
        assert_eq!(got, want.to_vec(), "{total} 点分给 {lethal:?} 践踏={trample}");
        assert!(spec.validate(&got).is_ok(), "推荐的分法本身要合法：{got:?}");
    }
}

/// 致命量一样时按原来的顺序（先挡的先分）
#[test]
fn combat_ties_keep_declared_order() {
    assert_eq!(combat(2, &[2, 2], false).suggest(), vec![2, 0]);
    assert_eq!(combat(3, &[2, 2, 2], true).suggest(), vec![2, 1, 0, 0]);
}

#[test]
fn spread_suggestions_without_lethal() {
    assert_eq!(AllocSpec::new(5, vec![obj(1), obj(2)], 1).suggest(), vec![3, 2]);
    assert_eq!(AllocSpec::new(7, vec![obj(1), obj(2), obj(3)], 1).suggest(), vec![3, 2, 2]);
    assert_eq!(AllocSpec::new(2, vec![obj(1), obj(2), obj(3)], 0).suggest(), vec![1, 1, 0]);
    let mut single = AllocSpec::new(4, vec![obj(1), obj(2)], 0);
    single.single = true;
    assert_eq!(single.suggest(), vec![4, 0], "只能给一个：给第一个");
}

/// 法术力按颜色分：格子是颜色，不是目标
#[test]
fn mana_color_allocation() {
    let spec = AllocSpec::mana(5, vec![Color::W, Color::U, Color::B]);
    assert_eq!(spec.len(), 3);
    let s = spec.suggest();
    assert_eq!(s, vec![2, 2, 1]);
    assert!(spec.validate(&s).is_ok());
    assert!(spec.validate(&[5, 0, 0]).is_ok(), "颜色可以是 0");
    assert!(spec.validate(&[5, 0]).is_err());
}

/// 一批随机约束：推荐分法总是合法、forced 给出的也合法
#[test]
fn suggestions_are_always_legal() {
    let mut seed = 12345u64;
    let mut next = |m: u64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) % m
    };
    for _ in 0..500 {
        let n = 1 + next(4) as usize;
        let lethal: Vec<i32> = (0..n).map(|_| 1 + next(5) as i32).collect();
        let trample = next(2) == 0;
        let total = next(15) as i32;
        let spec = combat(total, &lethal, trample);
        let s = spec.suggest();
        assert!(spec.validate(&s).is_ok(), "{spec:?} → {s:?}");
        if let Some(f) = spec.forced() {
            assert!(spec.validate(&f).is_ok(), "{spec:?} forced {f:?}");
        }
        let min_each = next(2) as i32;
        let k = 1 + next(4) as usize;
        let spread = AllocSpec::new(min_each * k as i32 + next(10) as i32, (0..k as u32).map(obj).collect(), min_each);
        let s = spread.suggest();
        assert!(spread.validate(&s).is_ok(), "{spread:?} → {s:?}");
    }
}
