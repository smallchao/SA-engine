use super::*;
use crate::db::CardDb;
use crate::decision::Action;
use crate::dev::DevOp;
use crate::state::{Step, Zone};
use serde_json::json;

const BEAR: &str = "Name:Grizzly Bears\nManaCost:1 G\nTypes:Creature Bear\nPT:2/2\nOracle:\n";
const FOREST: &str = "Name:Forest\nManaCost:no cost\nTypes:Basic Land Forest\nOracle:\n";
const YOU: PlayerId = PlayerId(0);
const FOE: PlayerId = PlayerId(1);

fn game(goals: Value) -> (Game, CardDb) {
    let mut db = CardDb::from_texts([BEAR, FOREST]);
    let mut g = Game::new(2, 7);
    for _ in 0..10 {
        g.create_card(YOU, db.get("Forest").unwrap(), Zone::Library);
        g.create_card(FOE, db.get("Forest").unwrap(), Zone::Library);
    }
    let (objectives, wrong) = Objectives::parse(&goals);
    assert!(wrong.is_empty(), "{wrong:?}");
    g.set_objectives(Some(objectives));
    g.start_at(3, YOU, Step::Main1);
    (g, db)
}

fn put_bear(g: &mut Game, db: &mut CardDb, owner: PlayerId) {
    g.dev(DevOp::Put { owner, def: db.get("Grizzly Bears").unwrap(), zone: Zone::Battlefield, count: 1, ready: true, bottom: false }).unwrap();
}

fn outcome(g: &Game) -> Option<Outcome> {
    g.objectives.as_ref().and_then(|o| o.outcome)
}

#[test]
fn reads_the_story_json_shapes_and_flags_the_wrong_ones() {
    let (o, wrong) = Objectives::parse(&json!({
        "win": [
            { "control": "塞拉天使" },
            { "control": { "type": "planeswalker" } },
            { "control": { "type": "creature", "count": 5 } },
            { "cast": "Approach of the Second Sun" },
            { "life": { "atLeast": 40 } },
            { "opponentLife": { "below": 6 } },
            { "turn": 8 },
            { "yourTurns": 5 },
            { "control": { "type": "goblin" } },
            { "life": 40 },
            { "turn": 1, "life": { "atLeast": 1 } }
        ],
        "lose": { "opponentControls": "Platinum Angel" },
        "require": [{ "life": { "above": 10 } }],
        "onlyGoals": true,
        "typo": 1
    }));
    assert_eq!(o.win.len(), 8);
    assert_eq!(o.win[0], Goal::Control { side: Side::You, card: Some("塞拉天使".into()), card_type: None, count: 1, at_most: None });
    assert_eq!(o.win[2], Goal::Control { side: Side::You, card: None, card_type: Some(Kind::Creature), count: 5, at_most: None });
    assert_eq!(o.win[5], Goal::Life { side: Side::Opponent, at_least: None, at_most: Some(5) });
    assert_eq!(o.win[6], Goal::AfterTurn { turn: 8 });
    assert_eq!(o.lose, vec![Goal::Control { side: Side::Opponent, card: Some("Platinum Angel".into()), card_type: None, count: 1, at_most: None }]);
    assert_eq!(o.require, vec![Goal::Life { side: Side::You, at_least: Some(11), at_most: None }]);
    assert!(o.only_goals);
    assert_eq!(wrong, ["win[8]", "win[9]", "win[10]", "typo"]);
    // 只认目标胜却没有胜法：赢不了，当没写
    let (o, wrong) = Objectives::parse(&json!({ "onlyGoals": true }));
    assert!(!o.only_goals && o.is_empty());
    assert_eq!(wrong, ["onlyGoals"]);
    // 规范写法来回一趟不变
    let (o, _) = Objectives::parse(&json!({ "win": [{ "control": { "card": "Grizzly Bears", "count": 2 } }, { "yourTurns": 3 }], "winAll": true }));
    let back: Objectives = serde_json::from_value(serde_json::to_value(&o).unwrap()).unwrap();
    assert_eq!(back, o);
}

#[test]
fn controlling_the_named_creature_wins_on_the_spot() {
    let (mut g, mut db) = game(json!({ "win": [{ "control": { "card": "grizzly bears", "count": 2 } }] }));
    put_bear(&mut g, &mut db, YOU);
    assert_eq!(g.game_over, None);
    // 对手的熊不算你的
    put_bear(&mut g, &mut db, FOE);
    assert_eq!(g.game_over, None);
    put_bear(&mut g, &mut db, YOU);
    assert_eq!(g.game_over, Some(vec![YOU]));
    assert_eq!(outcome(&g), Some(Outcome::Won(0)));
}

#[test]
fn win_all_waits_for_every_goal() {
    let (mut g, mut db) = game(json!({ "win": [{ "control": { "type": "creature" } }, { "life": { "atLeast": 25 } }], "winAll": true }));
    put_bear(&mut g, &mut db, YOU);
    assert_eq!(g.game_over, None);
    g.dev(DevOp::Life { player: YOU, life: 25 }).unwrap();
    assert_eq!(g.game_over, Some(vec![YOU]));
}

#[test]
fn a_lose_condition_ends_it_for_you() {
    let (mut g, _) = game(json!({ "lose": [{ "life": { "atMost": 5 } }] }));
    g.dev(DevOp::Life { player: YOU, life: 6 }).unwrap();
    assert_eq!(g.game_over, None);
    g.dev(DevOp::Life { player: YOU, life: 5 }).unwrap();
    assert_eq!(g.game_over, Some(vec![FOE]));
    assert_eq!(outcome(&g), Some(Outcome::Lost(0)));
}

#[test]
fn surviving_past_the_turn_wins_when_the_next_turn_starts() {
    let (mut g, _) = game(json!({ "win": [{ "turn": 3 }] }));
    for _ in 0..40 {
        if g.game_over.is_some() {
            break;
        }
        let Some(p) = g.pending().player() else { break };
        if g.submit(p, Action::Pass).is_err() {
            break;
        }
    }
    assert_eq!(g.game_over, Some(vec![YOU]));
    assert_eq!(g.turn, 4);
}

#[test]
fn winning_below_the_required_life_counts_as_a_loss() {
    let (mut g, _) = game(json!({ "require": [{ "life": { "above": 10 } }] }));
    g.dev(DevOp::Life { player: YOU, life: 8 }).unwrap();
    g.dev(DevOp::Life { player: FOE, life: 0 }).unwrap();
    assert_eq!(g.game_over, Some(vec![FOE]));
    assert_eq!(outcome(&g), Some(Outcome::Unmet(0)));
}

#[test]
fn winning_with_enough_life_still_counts() {
    let (mut g, _) = game(json!({ "require": [{ "life": { "above": 10 } }] }));
    g.dev(DevOp::Life { player: FOE, life: 0 }).unwrap();
    assert_eq!(g.game_over, Some(vec![YOU]));
    assert_eq!(outcome(&g), None);
}

#[test]
fn only_goals_does_not_accept_a_plain_kill() {
    let (mut g, _) = game(json!({ "win": [{ "turn": 9 }], "onlyGoals": true }));
    g.dev(DevOp::Life { player: FOE, life: 0 }).unwrap();
    assert_eq!(g.game_over, Some(vec![FOE]));
    assert_eq!(outcome(&g), Some(Outcome::NotByGoal));
}

#[test]
fn at_most_counts_down_to_none() {
    let (o, wrong) = Objectives::parse(&json!({ "win": [{ "opponentControls": { "card": "Grizzly Bears", "atMost": 0 } }], "lose": [{ "control": { "atMost": 1, "count": 2 } }] }));
    assert_eq!(o.win, vec![Goal::Control { side: Side::Opponent, card: Some("Grizzly Bears".into()), card_type: None, count: 0, at_most: Some(0) }]);
    // 下限比上限大：写错了
    assert_eq!(wrong, ["lose[0]"]);
    // 已经开打（第 3 回合主阶段）、对手场上本来就没有熊：马上算赢
    let (g, _) = game(json!({ "win": [{ "opponentControls": { "card": "Grizzly Bears", "atMost": 0 } }] }));
    assert_eq!(g.game_over, Some(vec![YOU]));
    // 至少两只：摆到第二只才算
    let (mut g, mut db) = game(json!({ "win": [{ "opponentControls": { "card": "Grizzly Bears", "count": 2 } }] }));
    put_bear(&mut g, &mut db, FOE);
    assert_eq!(g.game_over, None);
    put_bear(&mut g, &mut db, FOE);
    assert_eq!(g.game_over, Some(vec![YOU]));
}

#[test]
fn goals_wait_until_the_opening_board_is_placed() {
    // 第 1 回合维持、还没人让过优先权：铺场还没摆，「对手场上没有熊」不能算数
    let mut db = CardDb::from_texts([BEAR, FOREST]);
    let mut g = Game::new(2, 7);
    for _ in 0..10 {
        g.create_card(YOU, db.get("Forest").unwrap(), Zone::Library);
        g.create_card(FOE, db.get("Forest").unwrap(), Zone::Library);
    }
    let (objectives, _) = Objectives::parse(&json!({ "win": [{ "opponentControls": { "card": "Grizzly Bears", "atMost": 0 } }] }));
    g.set_objectives(Some(objectives));
    g.start_at(1, YOU, Step::Upkeep);
    assert_eq!(g.game_over, None);
    // 铺场摆上对手的熊（加摆不算让过优先权）
    put_bear(&mut g, &mut db, FOE);
    assert_eq!(g.game_over, None);
    // 开打以后熊离场：达成
    let bear = g.battlefield.iter().copied().find(|&o| g.obj(o).controller == FOE).unwrap();
    g.submit(YOU, Action::Pass).unwrap();
    assert_eq!(g.game_over, None, "熊还在");
    g.dev(DevOp::Move { card: bear, zone: Zone::Graveyard, bottom: false }).unwrap();
    assert_eq!(g.game_over, Some(vec![YOU]));
}

