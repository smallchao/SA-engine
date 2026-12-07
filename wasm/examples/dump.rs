//! 开发用：开一局，在人面前出现几种不同问题时，把引擎给的 JSON 打印出来，方便写网页。
use sa_engine_wasm::session::Session;

fn main() {
    let pack = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../demo/public/cards.txt")).unwrap();
    let decks: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../demo/src/decks.json")).unwrap()).unwrap();
    let list = |i: usize| -> Vec<String> { decks[i]["cards"].as_array().unwrap().iter().flat_map(|c| std::iter::repeat_n(c[0].as_str().unwrap().to_string(), c[1].as_u64().unwrap() as usize)).collect() };
    let mut s = Session::default();
    s.load(&pack);
    s.new_game(&serde_json::json!({ "decks": [list(0), list(1)], "seed": 7 }).to_string()).unwrap();
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..400 {
        let st = s.state();
        let kind = st["view"]["pending"]["kind"].as_str().unwrap_or("").to_string();
        if st["over"] != serde_json::Value::Null { break; }
        if seen.insert(kind.clone()) {
            let mut v = st.clone();
            v["log"] = serde_json::json!(st["log"].as_array().map(|a| a.iter().rev().take(3).cloned().collect::<Vec<_>>()));
            let b = v["view"]["battlefield"].as_array().map(|a| a.len()).unwrap_or(0);
            println!("=== {kind} (battlefield {b}) ===\n{}\n", serde_json::to_string(&v["view"]["pending"]).unwrap());
            println!("ACTIONS {}\n", serde_json::to_string(&v["view"]["legalActions"]).unwrap().chars().take(900).collect::<String>());
            println!("SEAT0 {}\n", serde_json::to_string(&v["view"]["seats"][0]).unwrap().chars().take(700).collect::<String>());
            println!("LOG {}\n", v["log"]);
        }
        s.auto().unwrap();
    }
}
