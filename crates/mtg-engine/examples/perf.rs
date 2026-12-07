//! 粗量性能：克隆一个中局局面要多久、一整局随机对打多快。
//! cargo run --release --example perf -- <cardsfolder 目录>

use std::time::Instant;

use mtg_engine::{Action, CardDb, Decision, Game, PlayerId, Zone};

fn main() {
    let root = std::env::args().nth(1).expect("用法：perf <cardsfolder 目录>");
    let mut db = CardDb::from_dir(root);
    let deck: Vec<(&str, usize)> =
        vec![("Mountain", 17), ("Forest", 7), ("Grizzly Bears", 8), ("Hill Giant", 8), ("Lightning Bolt", 8), ("Shock", 6), ("Giant Growth", 6)];
    let defs: Vec<_> = deck.iter().map(|(n, k)| (db.get(n).unwrap(), *k)).collect();

    let new_game = |seed: u64| {
        let mut g = Game::new(2, seed);
        for p in [PlayerId(0), PlayerId(1)] {
            for (def, k) in &defs {
                for _ in 0..*k {
                    g.create_card(p, def.clone(), Zone::Library);
                }
            }
        }
        g.start(PlayerId(0), 7);
        g
    };

    // 随机对打：每个问题从合法动作里随便挑（进攻就全体进攻、阻挡不挡）
    let playout = |g: &mut Game, seed: u64| {
        let mut rng = seed | 1;
        let mut steps = 0u64;
        loop {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            let (who, action) = match g.pending() {
                Decision::GameOver { .. } => return steps,
                Decision::Priority { player } => {
                    let acts = g.legal_actions(player);
                    (player, acts[(rng as usize) % acts.len()].clone())
                }
                Decision::DeclareAttackers { player, candidates, defenders } => {
                    (player, Action::DeclareAttackers { attackers: candidates.iter().map(|c| (*c, defenders[0])).collect() })
                }
                _ => mtg_engine::scenario::default_answer(g).unwrap(),
            };
            g.submit(who, action).unwrap();
            steps += 1;
        }
    };

    let started = Instant::now();
    let games = 2000u64;
    let mut steps = 0;
    let mut mid = None;
    for seed in 0..games {
        let mut g = new_game(seed);
        steps += playout(&mut g, seed);
        if mid.is_none() {
            let mut h = new_game(seed + 99);
            for _ in 0..60 {
                if let Decision::Priority { player } = h.pending() {
                    let a = h.legal_actions(player).last().cloned().unwrap();
                    h.submit(player, a).unwrap();
                } else {
                    break;
                }
            }
            mid = Some(h);
        }
    }
    let elapsed = started.elapsed().as_secs_f64();
    println!("随机对打 {games} 局，共 {steps} 个决定，{:.2} 秒：每秒 {:.0} 局、{:.0} 个决定", elapsed, games as f64 / elapsed, steps as f64 / elapsed);

    let g = mid.unwrap();
    let n = 100_000;
    let started = Instant::now();
    let mut keep = 0usize;
    for _ in 0..n {
        let c = g.clone();
        keep += c.objects.len();
    }
    let per = started.elapsed().as_secs_f64() / n as f64 * 1e6;
    println!("克隆局面（{} 个对象）：每次 {:.2} 微秒（{keep}）", g.objects.len(), per);
}
