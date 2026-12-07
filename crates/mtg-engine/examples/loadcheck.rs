//! 真正加载一遍（连同衍生物、地城等附带脚本）：覆盖统计只编译牌本身，这里验的是开局时能不能读进来。
//! cargo run --release --example loadcheck -- <cardsfolder> [牌名…]；不给牌名就把能编译的牌全部加载一遍。

use mtg_engine::{CardDb, CardDef};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let root = args.get(1).expect("用法：loadcheck <cardsfolder> [牌名…]");
    let mut db = CardDb::from_dir(root);
    let names: Vec<String> = if args.len() > 2 {
        args[2..].to_vec()
    } else {
        let mut out = Vec::new();
        let mut stack = vec![std::path::PathBuf::from(root)];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if let Ok(t) = std::fs::read_to_string(&p) {
                    if CardDef::parse(&t).is_ok() {
                        if let Some(n) = t.lines().find_map(|l| l.strip_prefix("Name:")) {
                            out.push(n.trim().to_string());
                        }
                    }
                }
            }
        }
        out
    };
    let mut bad = 0;
    for n in &names {
        if let Err(e) = db.get(n) {
            bad += 1;
            if bad <= 20 {
                println!("✗ {e}");
            }
        }
    }
    println!("能编译的牌 {} 张，加载失败 {bad} 张", names.len());
}
