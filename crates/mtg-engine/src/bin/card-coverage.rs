//! 卡牌覆盖统计：把 Forge 的整个 cardsfolder 编译一遍，报告能跑多少张、卡在哪些积木上。
//! 能跑＝编译通过且真实加载成功（连同衍生物、地城等附带脚本）。
//! 用法：card-coverage <cardsfolder 目录> [--all] [--cards]（--all 列出全部卡点，不只前 150；--cards 逐张列出不能跑的牌与卡点）

use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

use mtg_engine::{CardDb, CardDef};

fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.extension().is_some_and(|x| x == "txt") {
            out.push(p);
        }
    }
}

fn main() {
    let Some(root) = std::env::args().nth(1) else {
        eprintln!("用法：card-coverage <cardsfolder 目录>");
        std::process::exit(2);
    };
    let mut files = Vec::new();
    walk(Path::new(&root), &mut files);
    let texts: Vec<String> = files.iter().filter_map(|f| std::fs::read_to_string(f).ok()).collect();

    // 模拟器不支持的赛制（奇械、游乐、阴谋、开补充包等）单独计，不算进覆盖率；
    // 时空/现象、魔王（Scheme）、贴纸（Stickers）与炼金重平衡（A-）在引擎支持范围内，计入覆盖（随机造牌仍不从里面抽）
    let casual = |t: &str| !mtg_engine::db::supported_in_coverage(t);
    let casual_count = texts.iter().filter(|t| casual(t)).count();
    let texts: Vec<String> = texts.into_iter().filter(|t| !casual(t)).collect();
    println!("非正式赛制与炼金的牌 {casual_count} 张，不计入");

    let started = Instant::now();
    let mut ok = 0usize;
    let mut reasons: HashMap<String, usize> = HashMap::new();
    // 不能跑的牌：(牌名, 卡点)
    let mut stuck: Vec<(String, String)> = Vec::new();
    let card_name = |t: &str| t.lines().find_map(|l| l.strip_prefix("Name:")).unwrap_or("").trim().to_string();
    let mut db = CardDb::from_dir(&root);
    for t in &texts {
        // 和对局里一样按勘误表改正后再编（db::card_text）
        let t = &mtg_engine::card::script::errata::apply(&card_name(t), t.clone());
        match CardDef::parse(t) {
            Ok(_) => {
                let name = t.lines().find_map(|l| l.strip_prefix("Name:")).unwrap_or("").trim().to_string();
                // 两面都是照抄别的牌拼成的（没有 Name: 行）：按「左 // 右」认牌名
                let name = if name.is_empty() { t.lines().filter_map(|l| l.trim().strip_prefix("CopyFaceFrom:")).map(str::trim).collect::<Vec<_>>().join(" // ") } else { name };
                match db.get(&name) {
                    Ok(_) => ok += 1,
                    // 「某牌 暂不支持：衍生物 x：原因」→ 按原因归类
                    Err(e) => {
                        let why = e.split_once("暂不支持：").map(|(_, w)| w.to_string()).unwrap_or(e);
                        let why = match why.strip_prefix("衍生物 ").and_then(|w| w.split_once('：')) {
                            Some((_, r)) => format!("衍生物里的 {r}"),
                            None => why,
                        };
                        stuck.push((name.clone(), why.clone()));
                        *reasons.entry(why).or_default() += 1;
                    }
                }
            }
            Err(u) => {
                stuck.push((card_name(t), u.0.clone()));
                *reasons.entry(u.0).or_default() += 1;
            }
        }
    }
    let elapsed = started.elapsed();

    let total = texts.len();
    println!("脚本 {total} 张，能跑 {ok} 张（{:.1}%），编译耗时 {:.0} ms", ok as f64 * 100.0 / total.max(1) as f64, elapsed.as_secs_f64() * 1000.0);
    let mut sorted: Vec<_> = reasons.into_iter().collect();
    sorted.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let all = std::env::args().any(|a| a == "--all");
    println!("\n卡住最多的积木（{}）：", if all { "全部" } else { "前 150" });
    for (why, n) in sorted.iter().take(if all { usize::MAX } else { 150 }) {
        println!("{n:>7}  {why}");
    }
    if std::env::args().any(|a| a == "--cards") {
        stuck.sort();
        println!("
不能跑的牌（{} 张）：", stuck.len());
        for (name, why) in &stuck {
            println!("{name}	{why}");
        }
    }
}
