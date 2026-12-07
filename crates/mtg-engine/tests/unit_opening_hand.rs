//! 起手平滑（opening_hand.rs）：60 张 24 地，起手与调度重抓的异常率（0 地或 4 地以上）要从纯随机的 30.08% 压到 ≈0.8%；
//! 同一个种子照样复现；双面地背面算地；默认关着时就是普通洗牌。

use mtg_engine::{Action, CardDb, Decision, Game, PlayerId, Zone};

const P0: PlayerId = PlayerId(0);

fn db() -> CardDb {
    CardDb::from_texts([
        "Name:Mountain\nManaCost:no cost\nTypes:Basic Land Mountain\nOracle:",
        "Name:Bear\nManaCost:1 G\nTypes:Creature Bear\nPT:2/2\nOracle:",
    ])
}

fn game(db: &mut CardDb, seed: u64) -> Game {
    game_with(db, seed, true)
}

fn game_with(db: &mut CardDb, seed: u64, smooth: bool) -> Game {
    let mut g = Game::new(2, seed);
    g.set_smooth_opening_hands(smooth);
    for p in 0..2u8 {
        for i in 0..60 {
            g.create_card(PlayerId(p), db.get(if i < 24 { "Mountain" } else { "Bear" }).unwrap(), Zone::Library);
        }
    }
    g.start(P0, 7);
    g
}

fn lands_in_hand(g: &Game, p: PlayerId) -> usize {
    g.player(p).hand.iter().filter(|&&c| g.obj(c).def.name == "Mountain").count()
}

fn abnormal(k: usize) -> bool {
    k == 0 || k >= 4
}

/// 4000 副起手（2000 个种子 × 两个座位）：异常率 < 2.5%（期望 ≈0.82%，纯随机 30.08%）；1 地也要少见
#[test]
fn opening_hands_are_smoothed() {
    let mut db = db();
    let (mut bad, mut one, mut total) = (0, 0, 0);
    for seed in 1..=2000 {
        let g = game(&mut db, seed);
        for p in [P0, PlayerId(1)] {
            let k = lands_in_hand(&g, p);
            assert_eq!(g.player(p).hand.len(), 7);
            bad += usize::from(abnormal(k));
            one += usize::from(k == 1);
            total += 1;
        }
    }
    let rate = bad as f64 / total as f64;
    eprintln!("起手异常 {bad}/{total} = {:.2}%，1 地 {one}/{total}", rate * 100.0);
    assert!(rate < 0.025, "异常起手 {bad}/{total} = {:.2}%", rate * 100.0);
    assert!((one as f64 / total as f64) < 0.05, "1 地起手 {one}/{total}");
}

/// 调度重抓同样平滑：1000 次调度，重抓那手异常率 < 2.5%
#[test]
fn mulligan_hands_are_smoothed() {
    let mut db = db();
    let mut bad = 0;
    for seed in 1..=1000 {
        let mut g = game(&mut db, seed);
        g.submit(P0, Action::Mulligan { keep: false, bottom: vec![] }).unwrap();
        g.submit(PlayerId(1), Action::Mulligan { keep: true, bottom: vec![] }).unwrap();
        match g.pending() {
            Decision::Mulligan { player, hand, taken, .. } => {
                assert_eq!((player, hand.len(), taken), (P0, 7, 1));
            }
            d => panic!("该再问 P0 留不留：{d:?}"),
        }
        bad += usize::from(abnormal(lands_in_hand(&g, P0)));
        assert_eq!(g.player(P0).library.len() + g.player(P0).hand.len(), 60, "牌没丢没多");
    }
    eprintln!("调度重抓异常 {bad}/1000");
    assert!(bad < 25, "调度重抓异常 {bad}/1000");
}

/// 同一个种子同一副起手（对局记录、续局靠这个）
#[test]
fn same_seed_same_hand() {
    let mut db = db();
    let a = game(&mut db, 42);
    let b = game(&mut db, 42);
    assert_eq!(a.player(P0).hand, b.player(P0).hand);
    assert_eq!(a.player(P0).library, b.player(P0).library);
}

/// 模态双面牌背面是地的算地：全是这种牌加非地时也照样平滑（不会被当成「一张地没有」直接跳过）
#[test]
fn modal_land_backs_count_as_lands() {
    let mut db = CardDb::from_texts([
        "Name:Spell Side\nManaCost:1 R\nTypes:Sorcery\nA:SP$ DealDamage | ValidTgts$ Player | NumDmg$ 3\nAlternateMode:Modal\nOracle:\n\nALTERNATE\n\nName:Land Side\nManaCost:no cost\nTypes:Land\nA:AB$ Mana | Cost$ T | Produced$ R\nOracle:",
        "Name:Bear\nManaCost:1 G\nTypes:Creature Bear\nPT:2/2\nOracle:",
    ]);
    let mut bad = 0;
    for seed in 1..=500 {
        let mut g = Game::new(2, seed);
        g.set_smooth_opening_hands(true);
        for p in 0..2u8 {
            for i in 0..60 {
                g.create_card(PlayerId(p), db.get(if i < 24 { "Spell Side" } else { "Bear" }).unwrap(), Zone::Library);
            }
        }
        g.start(P0, 7);
        let k = g.player(P0).hand.iter().filter(|&&c| g.obj(c).def.name == "Spell Side").count();
        bad += usize::from(abnormal(k));
    }
    assert!(bad < 15, "双面地起手异常 {bad}/500");
}

/// 默认关：就是一次普通洗牌，异常率回到纯随机的 30% 上下（2000 副里 25%–35%）
#[test]
fn off_by_default_is_plain_random() {
    assert!(!Game::new(2, 1).seat.smooth_opening_hands, "默认关");
    let mut db = db();
    let mut bad = 0;
    for seed in 1..=1000 {
        let g = game_with(&mut db, seed, false);
        for p in [P0, PlayerId(1)] {
            bad += usize::from(abnormal(lands_in_hand(&g, p)));
        }
    }
    eprintln!("不平滑异常 {bad}/2000");
    assert!((500..700).contains(&bad), "不平滑异常 {bad}/2000");
}
