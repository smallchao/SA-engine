//! 冒烟：读演示牌包，开一局，人这边一直用缺省答案，看对局能走到终局（电脑和引擎都不卡死）。
//! 牌包由 `demo/tools/pack-cards.mjs` 生成；没生成就跳过。

use sa_engine_wasm::session::Session;

#[test]
fn demo_game_runs_to_the_end() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../demo/public/cards.txt");
    let Ok(pack) = std::fs::read_to_string(path) else { return };
    let decks: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../demo/src/decks.json")).unwrap()).unwrap();
    let list = |i: usize| -> Vec<String> {
        decks[i]["cards"].as_array().unwrap().iter().flat_map(|c| std::iter::repeat_n(c[0].as_str().unwrap().to_string(), c[1].as_u64().unwrap() as usize)).collect()
    };
    let mut s = Session::default();
    assert!(s.load(&pack) >= 20);
    s.new_game(&serde_json::json!({ "decks": [list(0), list(1)], "seed": 7 }).to_string()).unwrap();
    for _ in 0..3000 {
        if s.state()["over"] != serde_json::Value::Null {
            return;
        }
        s.auto().unwrap();
    }
    let st = s.state();
    let v = &st["view"];
    panic!("3000 步还没分出胜负：回合 {} 生命 {} : {}", v["turn"], v["seats"][0]["life"], v["seats"][1]["life"]);
}
