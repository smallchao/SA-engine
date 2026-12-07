//! 差分测试的 Rust 一侧：从标准输入读 {scenario, blocks}，跑场景，把每个检查点的规范化局面写成一行 JSON。
//! 用法：scenario-run <cardsfolder 目录>  < 输入.json

use mtg_meter::HashMap;
use std::io::Read;

use mtg_engine::scenario::{self, Scenario, Snapshot};
use mtg_engine::CardDb;
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
struct Input {
    scenario: Scenario,
    /// 动作序号（从 1 数）→ 这个动作途中照搬的阻挡。
    #[serde(default)]
    blocks: HashMap<String, Vec<(String, String)>>,
}

#[derive(Serialize)]
struct Output {
    ok: bool,
    error: Option<String>,
    checkpoints: Vec<Snapshot>,
}

fn main() {
    let root = std::env::args().nth(1).expect("用法：scenario-run <cardsfolder 目录>");
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).expect("读标准输入");
    let input: Input = match serde_json::from_str(&text) {
        Ok(i) => i,
        Err(e) => {
            println!("{}", serde_json::to_string(&Output { ok: false, error: Some(format!("输入读不懂：{e}")), checkpoints: vec![] }).unwrap());
            return;
        }
    };
    let blocks: HashMap<usize, Vec<(String, String)>> =
        input.blocks.into_iter().filter_map(|(k, v)| k.parse().ok().map(|k| (k, v))).collect();
    let mut db = CardDb::from_dir(root);
    let mut checkpoints = Vec::new();
    let result = scenario::run_with(&mut db, &input.scenario, &blocks, |_, g| checkpoints.push(scenario::snapshot(g)));
    let out = Output { ok: result.is_ok(), error: result.err(), checkpoints };
    println!("{}", serde_json::to_string(&out).unwrap());
}
