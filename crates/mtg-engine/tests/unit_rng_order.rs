//! 随机数（rng.rs）：种子确定、取值范围、派生流不动本体、洗牌是置换且大致均匀；
//! 牌手顺序（APNAP）：从主动牌手起按座次、出局的不算；对手与队友（双头巨人／混战）。

use mtg_engine::rng::Rng;
use mtg_engine::{Game, PlayerId};

#[test]
fn same_seed_same_stream_different_seed_different_stream() {
    let take = |seed: u64| -> Vec<u64> {
        let mut r = Rng::new(seed);
        (0..16).map(|_| r.next_u64()).collect()
    };
    assert_eq!(take(1), take(1));
    assert_ne!(take(1), take(2));
    let mut r = Rng::new(0);
    let first = r.next_u64();
    assert_ne!(first, 0, "种子 0 也有正常的输出");
    let mut c = r.clone();
    assert_eq!(c.next_u64(), r.next_u64(), "克隆连同状态一起克隆");
}

#[test]
fn below_stays_in_range_and_covers_it() {
    let mut r = Rng::new(7);
    for n in [1u64, 2, 3, 7, 10, 1000] {
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..2000 {
            let x = r.below(n);
            assert!(x < n, "{x} < {n}");
            seen.insert(x);
        }
        if n <= 10 {
            assert_eq!(seen.len() as u64, n, "{n} 个值都出现过");
        }
    }
}

/// 大致均匀：6 面骰掷 6000 次，每面都在 1000±200 以内
#[test]
fn below_is_roughly_uniform() {
    let mut r = Rng::new(99);
    let mut counts = [0u32; 6];
    for _ in 0..6000 {
        counts[r.below(6) as usize] += 1;
    }
    assert!(counts.iter().all(|&c| (800..=1200).contains(&c)), "{counts:?}");
}

#[test]
#[should_panic]
fn below_zero_is_a_bug() {
    Rng::new(1).below(0);
}

/// 派生流：同状态同 salt 同一条流；不推进本体；不同 salt 不同
#[test]
fn fork_does_not_move_the_parent() {
    let r = Rng::new(5);
    let before = r.clone();
    let mut a = r.fork(1);
    let mut b = r.fork(1);
    let mut c = r.fork(2);
    assert_eq!(r, before, "fork 不动本体");
    let (xa, xb, xc) = (a.next_u64(), b.next_u64(), c.next_u64());
    assert_eq!(xa, xb);
    assert_ne!(xa, xc);
    let mut parent = r.clone();
    assert_ne!(parent.next_u64(), xa, "派生流和本体的下一位不同");
}

#[test]
fn shuffle_is_a_deterministic_permutation() {
    let base: Vec<u32> = (0..52).collect();
    let mut a = base.clone();
    let mut b = base.clone();
    Rng::new(3).shuffle(&mut a);
    Rng::new(3).shuffle(&mut b);
    assert_eq!(a, b, "同种子同结果");
    assert_ne!(a, base, "52 张洗完还原样的概率可以忽略");
    let mut sorted = a.clone();
    sorted.sort();
    assert_eq!(sorted, base, "是置换：一张不多一张不少");
    let mut empty: Vec<u32> = vec![];
    Rng::new(3).shuffle(&mut empty);
    let mut one = vec![9];
    Rng::new(3).shuffle(&mut one);
    assert_eq!(one, vec![9]);
}

/// 洗三张牌，六种顺序都会出现、频率接近
#[test]
fn shuffle_hits_every_ordering() {
    let mut r = Rng::new(11);
    let mut counts = std::collections::BTreeMap::new();
    for _ in 0..6000 {
        let mut v = [0, 1, 2];
        r.shuffle(&mut v);
        *counts.entry(v).or_insert(0u32) += 1;
    }
    assert_eq!(counts.len(), 6);
    assert!(counts.values().all(|&c| (800..=1200).contains(&c)), "{counts:?}");
}

fn table(n: usize, active: u8) -> Game {
    let mut g = Game::new(n, 1);
    g.start_at(3, PlayerId(active), mtg_engine::Step::Main1);
    g
}

#[test]
fn apnap_starts_at_the_active_player() {
    let ids = |v: Vec<PlayerId>| v.into_iter().map(|p| p.0).collect::<Vec<_>>();
    assert_eq!(ids(table(4, 0).apnap()), vec![0, 1, 2, 3]);
    assert_eq!(ids(table(4, 2).apnap()), vec![2, 3, 0, 1]);
    assert_eq!(ids(table(2, 1).apnap()), vec![1, 0]);
    let mut g = table(4, 1);
    g.concede(PlayerId(3)).unwrap();
    assert_eq!(ids(g.apnap()), vec![1, 2, 0], "出局的不算");
}

#[test]
fn opponents_and_teams() {
    let ids = |v: Vec<PlayerId>| v.into_iter().map(|p| p.0).collect::<Vec<_>>();
    let ffa = table(4, 0);
    assert_eq!(ids(ffa.opponents(PlayerId(1))), vec![0, 2, 3], "混战：其余都是对手");
    assert!(ffa.same_team(PlayerId(2), PlayerId(2)));
    assert!(!ffa.same_team(PlayerId(0), PlayerId(1)));
    let mut thg = table(4, 0);
    thg.set_two_headed_giant();
    assert!(thg.same_team(PlayerId(0), PlayerId(1)) && thg.same_team(PlayerId(2), PlayerId(3)));
    assert!(!thg.same_team(PlayerId(1), PlayerId(2)));
    assert_eq!(ids(thg.opponents(PlayerId(0))), vec![2, 3], "双头巨人：队友不是对手");
}
