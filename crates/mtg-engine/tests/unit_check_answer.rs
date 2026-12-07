//! 回答的形状检查 `decision::check_answer`：张数上下限、不重复、都在候选里、选项下标、数的范围、
//! 分堆每张恰好一次、分配走 AllocSpec、牌名不能空、调度放底张数，以及问的和答的种类对不上。

use mtg_engine::allocate::AllocSpec;
use mtg_engine::decision::{check_answer, Opt, Pile, Purpose};
use mtg_engine::{Action, Decision, EngineError, ObjectId, PlayerId, Target};

const P0: PlayerId = PlayerId(0);

fn ids(v: &[u32]) -> Vec<ObjectId> {
    v.iter().map(|&n| ObjectId(n)).collect()
}

fn ok(d: &Decision, a: Action) -> bool {
    check_answer(d, &a).is_ok()
}

#[test]
fn pick_cards_bounds_uniqueness_and_membership() {
    let d = Decision::PickCards { player: P0, source: None, purpose: Purpose::Discard, options: ids(&[1, 2, 3]), min: 1, max: 2 };
    let pick = |v: &[u32]| Action::PickCards { cards: ids(v) };
    assert!(ok(&d, pick(&[1])));
    assert!(ok(&d, pick(&[3, 1])));
    assert!(!ok(&d, pick(&[])), "少于下限");
    assert!(!ok(&d, pick(&[1, 2, 3])), "多于上限");
    assert!(!ok(&d, pick(&[2, 2])), "重复");
    assert!(!ok(&d, pick(&[9])), "不在候选里");
    match check_answer(&d, &pick(&[9])) {
        Err(EngineError::Illegal(why)) => assert!(why.contains("1..=2"), "{why}"),
        x => panic!("{x:?}"),
    }
    let optional = Decision::PickCards { player: P0, source: None, purpose: Purpose::Discard, options: ids(&[1]), min: 0, max: 1 };
    assert!(ok(&optional, pick(&[])), "下限 0 可以不选");
}

#[test]
fn pick_targets_and_options() {
    let d = Decision::PickTargets { player: P0, source: None, purpose: Purpose::Discard, options: vec![Target::Player(PlayerId(1)), Target::Object(ObjectId(4))], min: 1, max: 1 };
    assert!(ok(&d, Action::PickTargets { targets: vec![Target::Object(ObjectId(4))] }));
    assert!(!ok(&d, Action::PickTargets { targets: vec![Target::Player(P0)] }), "自己不在候选里");
    assert!(!ok(&d, Action::PickTargets { targets: vec![] }));

    let o = Decision::PickOptions { player: P0, source: None, purpose: Purpose::Discard, options: vec![Opt::Yes, Opt::No, Opt::Mode(2)], min: 1, max: 2 };
    let picks = |v: &[usize]| Action::PickOptions { picks: v.to_vec() };
    assert!(ok(&o, picks(&[0])));
    assert!(ok(&o, picks(&[2, 1])));
    assert!(!ok(&o, picks(&[3])), "下标越界");
    assert!(!ok(&o, picks(&[1, 1])), "重复");
    assert!(!ok(&o, picks(&[0, 1, 2])), "多于上限");
    assert!(ok(&o, Action::yes(true)) && ok(&o, Action::yes(false)), "是／否是第 0／1 项");
}

#[test]
fn pick_number_range() {
    let d = Decision::PickNumber { player: P0, source: None, purpose: Purpose::Discard, min: -2, max: 3 };
    for (n, want) in [(-3, false), (-2, true), (0, true), (3, true), (4, false)] {
        assert_eq!(ok(&d, Action::PickNumber { n }), want, "{n}");
    }
}

/// 分堆：堆数对得上，每张牌恰好进一堆一次
#[test]
fn arrange_needs_every_card_exactly_once() {
    let d = Decision::Arrange { player: P0, source: None, purpose: Purpose::Discard, cards: ids(&[1, 2, 3]), piles: vec![Pile::LibraryTop, Pile::LibraryBottom] };
    let arr = |a: &[u32], b: &[u32]| Action::Arrange { piles: vec![ids(a), ids(b)] };
    assert!(ok(&d, arr(&[3, 1], &[2])));
    assert!(ok(&d, arr(&[], &[1, 2, 3])), "可以全放一堆");
    assert!(!ok(&d, arr(&[1], &[2])), "漏了一张");
    assert!(!ok(&d, arr(&[1, 2], &[2, 3])), "一张进了两堆");
    assert!(!ok(&d, arr(&[1, 2, 9], &[3])), "多出不在其中的牌");
    assert!(!ok(&d, Action::Arrange { piles: vec![ids(&[1, 2, 3])] }), "堆数不对");
}

#[test]
fn allocate_name_and_mulligan_shapes() {
    let spec = AllocSpec::new(3, vec![Target::Object(ObjectId(1)), Target::Object(ObjectId(2))], 1);
    let d = Decision::Allocate { player: P0, source: None, purpose: Purpose::Discard, suggested: spec.suggest(), spec };
    assert!(ok(&d, Action::Allocate { amounts: vec![2, 1] }));
    assert!(!ok(&d, Action::Allocate { amounts: vec![3, 0] }), "每个至少 1");

    let n = Decision::NameCard { player: P0, source: None, purpose: Purpose::Discard, filter: None };
    assert!(ok(&n, Action::NameCard { name: "Lightning Bolt".into() }));
    assert!(!ok(&n, Action::NameCard { name: "   ".into() }), "要说出一个牌名");

    let m = Decision::Mulligan { player: P0, hand: ids(&[1, 2, 3, 4]), taken: 1, bottom: 1, peers: vec![], exile_hand: ids(&[4]) };
    assert!(ok(&m, Action::Mulligan { keep: true, bottom: ids(&[2]) }));
    assert!(ok(&m, Action::Mulligan { keep: false, bottom: vec![] }));
    assert!(!ok(&m, Action::Mulligan { keep: false, bottom: ids(&[2]) }), "再调度时不放底");
    assert!(!ok(&m, Action::Mulligan { keep: true, bottom: ids(&[9]) }), "不是手里的");
    assert!(ok(&m, Action::MulliganExile { card: ObjectId(4) }));
    assert!(!ok(&m, Action::MulliganExile { card: ObjectId(1) }), "这张不能放逐整手");
}

/// 问的和答的种类对不上：拒收并说清现在要回答什么
#[test]
fn mismatched_kinds_are_refused() {
    let d = Decision::PickNumber { player: P0, source: None, purpose: Purpose::Discard, min: 0, max: 3 };
    match check_answer(&d, &Action::PickCards { cards: vec![] }) {
        Err(EngineError::Illegal(why)) => assert!(why.contains("PickNumber"), "{why}"),
        x => panic!("{x:?}"),
    }
    let m = Decision::Mulligan { player: P0, hand: vec![], taken: 0, bottom: 0, peers: vec![], exile_hand: vec![] };
    assert!(!ok(&m, Action::Pass));
}

#[test]
fn engine_errors_read_in_chinese() {
    assert_eq!(EngineError::NotYourDecision.to_string(), "现在不该你做决定");
    assert_eq!(EngineError::GameOver.to_string(), "对局已结束");
    assert_eq!(EngineError::Illegal("x".into()).to_string(), "不合法：x");
}
