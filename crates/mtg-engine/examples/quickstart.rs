//! 最小例子：两副简单套牌，双方都按「先下地、再施放、能打就全打」的笨办法打一局，打印每回合的生命和终局。
//! 用来看引擎怎么接：读牌 → 建局放牌 → start → 循环「看待决问题 pending() → 交答案 submit()」。
//!
//! `cargo run --example quickstart -- [cardsfolder 目录] [种子]`
//! 不给目录就找仓库旁边的 Forge 克隆（./cards/cardsfolder）。

use std::sync::Arc;

use mtg_engine::db::CardLibrary;
use mtg_engine::{Action, CardDb, Decision, Game, PlayerId, Zone};

const RED: &[(&str, usize)] = &[("Mountain", 17), ("Lightning Bolt", 4), ("Shock", 4), ("Raging Goblin", 4), ("Gray Ogre", 4), ("Hill Giant", 4)];
const GREEN: &[(&str, usize)] = &[("Forest", 17), ("Llanowar Elves", 4), ("Grizzly Bears", 4), ("Giant Growth", 4), ("Centaur Courser", 4), ("Craw Wurm", 4)];

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let root = args.get(1).cloned().unwrap_or_else(|| concat!(env!("CARGO_MANIFEST_DIR"), "/../../cards/cardsfolder").to_string());
    let seed: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1);
    assert!(std::path::Path::new(&root).is_dir(), "找不到 cardsfolder：{root}（把目录作为第一个参数传进来）");

    // 牌名 → 编译好的牌定义；读不懂的牌在这里就报错，绝不带着半懂的牌上桌
    let mut db = CardDb::from_dir(&root);
    let mut deck = |list: &[(&str, usize)]| -> Vec<Arc<mtg_engine::CardDef>> {
        list.iter().flat_map(|&(name, n)| std::iter::repeat_n(db.get(name).unwrap_or_else(|e| panic!("{name}：{e}")), n)).collect()
    };
    let decks = [deck(RED), deck(GREEN)];

    let mut g = Game::new(2, seed);
    // 整个卡牌库交给这一局：衍生物、按说出的牌名取牌都从这里找
    g.set_card_library(Arc::new(CardLibrary::new(db)));
    for (p, cards) in decks.into_iter().enumerate() {
        for def in cards {
            g.create_card(PlayerId(p as _), def, Zone::Library);
        }
    }
    g.start(PlayerId(0), 7);

    let mut turn = 0;
    let mut steps = 0;
    while g.game_over.is_none() && g.turn <= 30 && steps < 20_000 {
        if g.turn != turn {
            turn = g.turn;
            println!("第 {turn} 回合（座位 {} 的回合）  生命 {} : {}", g.active.0, g.player(PlayerId(0)).life, g.player(PlayerId(1)).life);
        }
        let Some((who, action)) = choose(&g) else { break };
        // submit 返回这一步产生的事件（Vec<Event>），界面拿它做动画、写记录
        if g.submit(who, action).is_err() {
            // 笨办法选出的答案不合法（比如没有合法目标）：交给引擎给的缺省答案
            let (who, action) = mtg_engine::scenario::default_answer(&g).expect("缺省答案");
            g.submit(who, action).expect("缺省答案被拒");
        }
        steps += 1;
    }
    match &g.game_over {
        Some(winners) => println!("终局：胜者 {winners:?}，共 {steps} 步"),
        None => println!("到回合上限没分出胜负，共 {steps} 步"),
    }
    // 每个座位只看得到自己该看到的：view_for 给的是这一位的视图（可直接序列化成 JSON 发给界面）
    let view = serde_json::to_string(&g.view_for(PlayerId(0))).unwrap();
    println!("座位 0 的视图 JSON {} 字节", view.len());
}

/// 一个很笨的玩家：下地 → 施放 → 起动，什么都做不了就让过；能攻击的全上，不阻挡；其余问题用缺省答案。
fn choose(g: &Game) -> Option<(PlayerId, Action)> {
    let d = g.pending();
    let who = d.player()?;
    let action = match d {
        Decision::Priority { player } => {
            let acts = g.legal_actions(player);
            let rank = |a: &Action| match a {
                Action::PlayLand { .. } => 0,
                Action::Cast { .. } => 1,
                _ => 9,
            };
            acts.into_iter().filter(|a| rank(a) < 9).min_by_key(rank).unwrap_or(Action::Pass)
        }
        Decision::DeclareAttackers { candidates, defenders, .. } => Action::DeclareAttackers { attackers: candidates.iter().map(|&c| (c, defenders[0])).collect() },
        Decision::DeclareBlockers { .. } => Action::DeclareBlockers { blocks: vec![] },
        _ => return mtg_engine::scenario::default_answer(g),
    };
    Some((who, action))
}
