//! 可复现的性能测试：随机对打每核每秒多少局、多线程扩展、克隆／列合法动作／出视图各要多久。
//!
//! `cargo run --release --example bench -- [--cards 目录] [--seconds 每项秒数] [--threads 1,4,8] [--decks N] [--json 文件]`
//!
//! 口径：
//! - 随机牌手：优先权上从 `legal_actions()` 里等概率挑一个；攻击、阻挡每个生物各抛一次硬币；其余问题随机选或用缺省答案。
//! - 每一步都走完整的公开接口（pending → legal_actions → submit），没有跳过合法性检查，也没有合并「只能让过」的步骤。
//! - 建局、洗牌、起手算在内；读牌脚本、编译牌不算。
//! - 到步数或回合上限仍没分出胜负的局单独报数，不藏起来。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use mtg_engine::card::CardType;
use mtg_engine::db::CardLibrary;
use mtg_engine::{CardDb, CardDef, Decision, Game, PlayerId, Zone};

/// 每收一步都要复制局面，分配很密：mimalloc 比系统自带的分配器快（Python 接口用的也是它）。
#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[path = "support/random_player.rs"]
mod random_player;
use random_player::{step, Rand};

const MAX_STEPS: u64 = 20_000;
const MAX_TURNS: u32 = 200;

const RED: &[(&str, usize)] = &[("Mountain", 17), ("Lightning Bolt", 4), ("Shock", 4), ("Raging Goblin", 5), ("Gray Ogre", 5), ("Hill Giant", 5)];
const GREEN: &[(&str, usize)] = &[("Forest", 17), ("Llanowar Elves", 4), ("Grizzly Bears", 5), ("Giant Growth", 4), ("Centaur Courser", 5), ("Craw Wurm", 5)];

type Deck = Vec<Arc<CardDef>>;

#[derive(Default, Clone, Copy)]
struct Tally {
    games: u64,
    steps: u64,
    turns: u64,
    capped: u64,
    faults: u64,
}

fn new_game(lib: &Arc<CardLibrary>, decks: [&Deck; 2], seed: u64) -> Game {
    let mut g = Game::new(2, seed);
    g.set_card_library(lib.clone());
    for (p, deck) in decks.into_iter().enumerate() {
        for def in deck {
            g.create_card(PlayerId(p as _), def.clone(), Zone::Library);
        }
    }
    g.start(PlayerId((seed % 2) as _), 7);
    g
}

fn play(lib: &Arc<CardLibrary>, decks: [&Deck; 2], seed: u64, t: &mut Tally) {
    let mut g = new_game(lib, decks, seed);
    let mut r = Rand::new(seed);
    let mut steps = 0;
    while g.game_over.is_none() {
        if steps >= MAX_STEPS || g.turn > MAX_TURNS {
            t.capped += 1;
            break;
        }
        if !step(&mut g, &mut r) {
            t.faults += 1;
            break;
        }
        steps += 1;
    }
    t.games += 1;
    t.steps += steps;
    t.turns += g.turn as u64;
}

/// 在 `threads` 条线程上跑满 `secs` 秒。种子从 0 往上取，每局只由种子决定。
fn run(lib: &Arc<CardLibrary>, decks: &[Deck], threads: usize, secs: f64) -> (Tally, f64) {
    let next = AtomicU64::new(0);
    let started = Instant::now();
    let limit = Duration::from_secs_f64(secs);
    let parts: Vec<Tally> = std::thread::scope(|s| {
        let hs: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    let mut t = Tally::default();
                    while started.elapsed() < limit {
                        let seed = next.fetch_add(1, Ordering::Relaxed);
                        let i = seed as usize * 2 % decks.len();
                        play(lib, [&decks[i], &decks[i + 1]], seed, &mut t);
                    }
                    t
                })
            })
            .collect();
        hs.into_iter().map(|h| h.join().expect("对局线程崩溃")).collect()
    });
    let el = started.elapsed().as_secs_f64();
    let mut sum = Tally::default();
    for p in parts {
        sum.games += p.games;
        sum.steps += p.steps;
        sum.turns += p.turns;
        sum.capped += p.capped;
        sum.faults += p.faults;
    }
    (sum, el)
}

fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    let mut es: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    es.sort();
    for p in es {
        if p.is_dir() {
            walk(&p, out);
        } else if p.extension().is_some_and(|x| x == "txt") {
            out.push(p);
        }
    }
}

/// 从整个牌库随机组双色套牌：17 张基本地＋23 张颜色落在这两色里的非地牌。只由 `seed` 决定。
fn random_decks(db: &mut CardDb, root: &str, n: usize, seed: u64) -> Vec<Deck> {
    let mut files = Vec::new();
    walk(std::path::Path::new(root), &mut files);
    let basics: Vec<_> = ["Plains", "Island", "Swamp", "Mountain", "Forest"].iter().map(|n| db.get(n).unwrap()).collect();
    let colors: Vec<_> = ["Savannah Lions", "Merfolk of the Pearl Trident", "Scathe Zombies", "Hill Giant", "Grizzly Bears"].iter().map(|n| db.get(n).unwrap().colors[0]).collect();
    let mut r = Rand::new(seed);
    (0..n)
        .map(|_| {
            let a = r.below(5);
            let b = (a + 1 + r.below(4)) % 5;
            let mut deck: Deck = (0..17).map(|i| basics[if i % 2 == 0 { a } else { b }].clone()).collect();
            while deck.len() < 40 {
                let Ok(text) = std::fs::read_to_string(&files[r.below(files.len())]) else { continue };
                let Some(name) = text.lines().find_map(|l| l.strip_prefix("Name:")) else { continue };
                let Ok(def) = db.get(name.trim()) else { continue };
                if !def.types.has(CardType::Land) && def.colors.iter().all(|c| *c == colors[a] || *c == colors[b]) {
                    deck.push(def);
                }
            }
            deck
        })
        .collect()
}

/// 反复跑 `f` 约半秒，返回每次多少微秒。
fn micros<T>(mut f: impl FnMut() -> T) -> f64 {
    let started = Instant::now();
    let mut n = 0u64;
    while started.elapsed() < Duration::from_millis(500) {
        for _ in 0..16 {
            std::hint::black_box(f());
        }
        n += 16;
    }
    started.elapsed().as_secs_f64() * 1e6 / n as f64
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let opt = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let root = opt("--cards").unwrap_or_else(|| concat!(env!("CARGO_MANIFEST_DIR"), "/../../cards/cardsfolder").to_string());
    let secs: f64 = opt("--seconds").and_then(|s| s.parse().ok()).unwrap_or(8.0);
    let threads: Vec<usize> = opt("--threads").map(|s| s.split(',').filter_map(|x| x.parse().ok()).collect()).unwrap_or_else(|| vec![1]);
    let n_decks: usize = opt("--decks").and_then(|s| s.parse().ok()).unwrap_or(200usize).max(2) / 2 * 2;

    let mut db = CardDb::from_dir(&root);
    let list = |db: &mut CardDb, l: &[(&str, usize)]| -> Deck { l.iter().flat_map(|&(n, k)| std::iter::repeat_n(db.get(n).unwrap(), k)).collect() };
    let simple = vec![list(&mut db, RED), list(&mut db, GREEN)];
    let random = random_decks(&mut db, &root, n_decks, 2026);
    let lib = Arc::new(CardLibrary::new(db));

    let mut rows = Vec::new();
    for (name, decks) in [("simple", &simple), ("random-two-colour", &random)] {
        for &t in &threads {
            let (s, el) = run(&lib, decks, t, secs);
            let (gps, dps) = (s.games as f64 / el, s.steps as f64 / el);
            println!(
                "{name:<18} threads={t:<2} {gps:>8.1} games/s  {dps:>10.0} decisions/s  {:>5.1} turns/game  {:>6.1} decisions/game  games={} capped={} faults={}",
                s.turns as f64 / s.games as f64,
                s.steps as f64 / s.games as f64,
                s.games,
                s.capped,
                s.faults
            );
            rows.push(serde_json::json!({ "case": name, "threads": t, "games": s.games, "seconds": el, "games_per_sec": gps, "decisions_per_sec": dps,
                "turns_per_game": s.turns as f64 / s.games as f64, "decisions_per_game": s.steps as f64 / s.games as f64, "capped": s.capped, "faults": s.faults }));
        }
    }

    // 单项耗时：随机套牌走 150 步后的一个真实中局
    let (mut g, mut seed) = (new_game(&lib, [&random[0], &random[1]], 0), 0);
    loop {
        let mut r = Rand::new(seed);
        let ok = (0..150).all(|_| g.game_over.is_none() && step(&mut g, &mut r));
        if ok && matches!(g.pending(), Decision::Priority { .. }) {
            break;
        }
        seed += 1;
        g = new_game(&lib, [&random[0], &random[1]], seed);
    }
    let who = g.pending().player().unwrap();
    let ops = [("clone", micros(|| g.clone())), ("legal_actions", micros(|| g.legal_actions(who))), ("view_for", micros(|| g.view_for(who)))];
    for (n, us) in ops {
        println!("{n:<18} {us:>8.2} us  ({} objects, turn {})", g.objects.len(), g.turn);
    }
    // --spans：引擎内部各段的耗时（段会套段，外层含里层），找瓶颈用
    if args.iter().any(|a| a == "--spans") {
        mtg_meter::spans_on();
        let (mut t, started) = (Tally::default(), Instant::now());
        for seed in 0..n_decks as u64 / 2 {
            let i = seed as usize * 2;
            play(&lib, [&random[i], &random[i + 1]], seed, &mut t);
            if started.elapsed().as_secs_f64() > secs {
                break;
            }
        }
        println!("--- {} games, {:.2} s", t.games, started.elapsed().as_secs_f64());
        for (name, took, n) in mtg_meter::spans_take() {
            println!("{:>9.1} ms {n:>9}  {name}", took.as_secs_f64() * 1e3);
        }
    }
    if let Some(p) = opt("--json") {
        let ops: serde_json::Map<_, _> = ops.iter().map(|(n, u)| (n.to_string(), serde_json::json!(u))).collect();
        std::fs::write(p, serde_json::to_string_pretty(&serde_json::json!({ "runs": rows, "micros": ops, "objects": g.objects.len() })).unwrap()).unwrap();
    }
}
