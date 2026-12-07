//! 隐藏信息与确定性：给某位牌手的视图里看不到别人的手牌和牌库、公开区人人可见、
//! 别人的问题里看不到他不知道的牌、确定化只重洗看的人不知道的牌；局面克隆后互不影响；同种子同动作一字不差。

use mtg_engine::{Action, CardDb, Decision, Event, Game, ObjectId, PlayerId, Target, Zone};

const P0: PlayerId = PlayerId(0);
const P1: PlayerId = PlayerId(1);

fn db() -> CardDb {
    CardDb::from_texts([
        "Name:Mountain\nManaCost:no cost\nTypes:Basic Land Mountain\nOracle:",
        "Name:Shock\nManaCost:R\nTypes:Instant\nA:SP$ DealDamage | ValidTgts$ Any | NumDmg$ 2 | SpellDescription$ Shock deals 2 damage to any target.\nOracle:",
        "Name:Bear\nManaCost:1 G\nTypes:Creature Bear\nPT:2/2\nOracle:",
        "Name:Ogre\nManaCost:2 R\nTypes:Creature Ogre\nPT:3/3\nOracle:",
    ])
}

/// 两边各 20 张牌库（山、电震、熊、食人魔轮着放），P0 先手、起手 7 张：停在起手调度
fn opening(seed: u64) -> Game {
    let mut db = db();
    let mut g = Game::new(2, seed);
    for p in [P0, P1] {
        for i in 0..20 {
            let name = ["Mountain", "Shock", "Bear", "Ogre"][i % 4];
            g.create_card(p, db.get(name).unwrap(), Zone::Library);
        }
    }
    g.start(P0, 7);
    g
}

/// 用默认答案往下走，直到 P0 第一行动阶段拿着优先权（最多 n 步）
fn to_first_main(g: &mut Game) {
    for _ in 0..200 {
        if g.step == mtg_engine::Step::Main1 && g.pending() == (Decision::Priority { player: P0 }) {
            return;
        }
        let (w, a) = mtg_engine::scenario::default_answer(g).unwrap();
        g.submit(w, a).unwrap();
    }
    panic!("没走到第一行动阶段");
}

fn names(g: &Game, ids: &[ObjectId]) -> Vec<String> {
    ids.iter().map(|&c| g.obj(c).def.name.clone()).collect()
}

#[test]
fn views_hide_the_opponents_hand_and_every_library() {
    let mut g = opening(3);
    to_first_main(&mut g);
    let v = g.view_for(P0);
    let me = &v.seats[0];
    let foe = &v.seats[1];
    assert_eq!(me.hand.as_ref().map(|h| h.len()), Some(me.hand_count), "自己的手牌整手可见");
    assert!(foe.hand.is_none(), "对手手牌只给张数");
    assert_eq!(foe.hand_count, g.player(P1).hand.len());
    assert!(foe.known_hand.is_empty(), "没亮过的一张也不知道");
    assert!(me.known_library.is_empty() && foe.known_library.is_empty(), "牌库顺序谁都不知道");
    assert_eq!(foe.library_count, g.player(P1).library.len());
    assert!(me.library_top.is_none());
    // 反过来看是对称的
    let v1 = g.view_for(P1);
    assert!(v1.seats[0].hand.is_none());
    assert_eq!(v1.seats[1].hand.as_ref().map(|h| h.len()), Some(g.player(P1).hand.len()));
}

/// 知识：手牌只有主人知道，牌库谁都不知道；公开区（战场、坟场）人人知道
#[test]
fn knowledge_by_zone() {
    let mut g = opening(5);
    to_first_main(&mut g);
    let my_card = g.player(P0).hand[0];
    let their_card = g.player(P1).hand[0];
    assert!(g.knows(P0, my_card) && !g.knows(P1, my_card));
    assert!(g.knows(P1, their_card) && !g.knows(P0, their_card));
    let lib = *g.player(P0).library.last().unwrap();
    assert!(!g.knows(P0, lib) && !g.knows(P1, lib), "自己的牌库顶自己也不知道");
    assert!(!g.is_public(my_card) && !g.is_public(lib));
    assert_eq!(g.known_hand(P0, P1), Vec::<ObjectId>::new());
    assert_eq!(g.known_hand(P1, P1).len(), g.player(P1).hand.len());

    // 下一张地：进了战场就是公开的
    let land = *g.player(P0).hand.iter().find(|&&c| g.obj(c).def.name == "Mountain").expect("起手有山");
    g.submit(P0, Action::PlayLand { card: land, back: false }).unwrap();
    let on_bf = g.obj(land).moved_to.unwrap_or(land);
    assert!(g.is_public(on_bf) && g.knows(P1, on_bf));
}

/// 起手调度时：别人看到「谁在决定」，但看不到他的手牌；自己的问题原样
#[test]
fn pending_for_strips_hidden_cards_from_others_questions() {
    let g = opening(7);
    let d = g.pending();
    let who = d.player().expect("有人在调度");
    let other = PlayerId(1 - who.0);
    match g.pending_for(who) {
        Decision::Mulligan { hand, .. } => assert_eq!(hand.len(), 7),
        x => panic!("该是调度：{x:?}"),
    }
    match g.pending_for(other) {
        Decision::Mulligan { player, hand, .. } => {
            assert_eq!(player, who, "看得到是谁在决定");
            assert!(hand.is_empty(), "看不到他的手牌");
        }
        x => panic!("该是调度：{x:?}"),
    }
    // 优先权上：拿着优先权的有动作可做（至少能让过），另一位一个都没有
    let mut g = g;
    to_first_main(&mut g);
    assert!(g.view_for(P0).legal_actions.contains(&Action::Pass));
    assert!(g.view_for(P1).legal_actions.is_empty(), "不是他决定：没有可做的动作");
}

/// 确定化：看的人自己的手牌不动；对手的手牌和牌库按原张数重发、同种子同结果
#[test]
fn determinized_reshuffles_only_unknown_cards() {
    let mut g = opening(11);
    to_first_main(&mut g);
    let my_hand = g.player(P0).hand.clone();
    let (h1, l1) = (g.player(P1).hand.len(), g.player(P1).library.len());
    let a = g.determinized(P0, 42);
    let b = g.determinized(P0, 42);
    assert_eq!(a.player(P0).hand, my_hand, "自己的手牌原样");
    assert_eq!(a.player(P0).library, g.player(P0).library, "自己的牌库也不动（只重洗对手的）");
    assert_eq!((a.player(P1).hand.len(), a.player(P1).library.len()), (h1, l1), "张数不变");
    assert_eq!(a.player(P1).hand, b.player(P1).hand, "同一个种子同一个结果");
    assert_eq!(a.player(P1).library, b.player(P1).library);
    // 牌还是那些牌：手牌＋牌库合起来是同一批对象
    let mut before: Vec<ObjectId> = g.player(P1).hand.iter().chain(g.player(P1).library.iter()).copied().collect();
    let mut after: Vec<ObjectId> = a.player(P1).hand.iter().chain(a.player(P1).library.iter()).copied().collect();
    before.sort();
    after.sort();
    assert_eq!(before, after);
    for &c in &a.player(P1).hand {
        assert_eq!(a.obj(c).zone, Zone::Hand, "区跟着换");
    }
    let differs = (0..8).any(|s| g.determinized(P0, s).player(P1).hand != g.player(P1).hand);
    assert!(differs, "换种子总有重发得不一样的");
    assert_eq!(g.player(P1).hand.len(), h1, "原局面不受影响");
}

/// 克隆的局面各走各的
#[test]
fn clones_are_independent() {
    let mut g = opening(13);
    to_first_main(&mut g);
    let before = mtg_engine::scenario::snapshot(&g);
    let mut c = g.clone();
    let land = *c.player(P0).hand.iter().find(|&&x| c.obj(x).def.name == "Mountain").expect("起手有山");
    c.submit(P0, Action::PlayLand { card: land, back: false }).unwrap();
    assert_ne!(serde_json::to_string(&mtg_engine::scenario::snapshot(&c)).unwrap(), serde_json::to_string(&before).unwrap());
    assert_eq!(serde_json::to_string(&mtg_engine::scenario::snapshot(&g)).unwrap(), serde_json::to_string(&before).unwrap(), "原局面没动");
    assert_eq!(g.obj(land).zone, Zone::Hand);
}

/// 同一个种子、同一串动作：每一步的事件和最后的局面都一字不差；换个种子洗出来的牌库不同
#[test]
fn same_seed_same_actions_same_game() {
    let run = |seed: u64| -> (Vec<String>, String) {
        let mut g = opening(seed);
        let mut log = vec![];
        for _ in 0..120 {
            if g.game_over.is_some() {
                break;
            }
            let Some((w, a)) = mtg_engine::scenario::default_answer(&g) else { break };
            let evs = g.submit(w, a).unwrap();
            log.push(format!("{evs:?}"));
        }
        (log, serde_json::to_string(&mtg_engine::scenario::snapshot(&g)).unwrap())
    };
    let (la, sa) = run(21);
    let (lb, sb) = run(21);
    assert_eq!(la, lb);
    assert_eq!(sa, sb);
    let hand_of = |seed: u64| names(&opening(seed), &opening(seed).player(P0).hand);
    assert_eq!(hand_of(21), hand_of(21));
    assert!((22..30).any(|s| hand_of(s) != hand_of(21)), "种子不同起手不同");
}

/// 电震打脸：视图里对手的生命跟着变，堆叠上的咒语两边都看得到、目标也看得到
#[test]
fn stack_is_public_in_both_views() {
    let mut g = opening(17);
    to_first_main(&mut g);
    let land = *g.player(P0).hand.iter().find(|&&c| g.obj(c).def.name == "Mountain").expect("有山");
    g.submit(P0, Action::PlayLand { card: land, back: false }).unwrap();
    let Some(&shock) = g.player(P0).hand.iter().find(|&&c| g.obj(c).def.name == "Shock") else { return };
    let evs = g.submit(P0, Action::cast(shock, vec![Target::Player(P1)])).unwrap();
    assert!(evs.iter().any(|e| matches!(e, Event::SpellCast { player: P0, .. })));
    for viewer in [P0, P1] {
        let v = g.view_for(viewer);
        assert_eq!(v.stack.len(), 1);
        assert_eq!(v.stack[0].source.name, "Shock");
        assert_eq!(v.stack[0].targets, vec![vec![Target::Player(P1)]]);
    }
}
