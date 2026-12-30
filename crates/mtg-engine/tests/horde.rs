//! 军团：准备回合、翻牌到非衍生物、免费施放、伤害变磨牌、胜负（seat/horde.rs）。

use mtg_engine::{scenario, Action, CardDb, Decision, DevOp, Game, PlayerId, Step, Target, Zone};

const YOU: PlayerId = PlayerId(0);
const HORDE: PlayerId = PlayerId(1);

const CARDS: &[&str] = &[
    "Name:Forest\nManaCost:no cost\nTypes:Basic Land Forest\nOracle:",
    "Name:Grizzly Bears\nManaCost:1 G\nTypes:Creature Bear\nPT:2/2\nOracle:",
    "Name:Infecter\nManaCost:1 G\nTypes:Creature Insect\nPT:3/3\nK:Infect\nOracle:",
    "Name:Big Token\nManaCost:no cost\nTypes:Creature Zombie\nPT:3/3\nOracle:",
    "Name:Bolt You\nManaCost:R\nTypes:Sorcery\nA:SP$ DealDamage | ValidTgts$ Opponent | NumDmg$ 3 | SpellDescription$ x\nOracle:",
    "Name:Rules\nManaCost:no cost\nTypes:Vanguard\nHandLifeModifier:+0/+0\n\
     S:Mode$ Continuous | EffectZone$ Command | Affected$ Creature.YouCtrl | AddKeyword$ Haste | Description$ x\n\
     S:Mode$ MustAttack | EffectZone$ Command | ValidCreature$ Creature.YouCtrl | Description$ x\n\
     S:Mode$ CantBlock | EffectZone$ Command | ValidCard$ Creature.YouCtrl | Description$ x\nOracle:",
];

/// 军团牌库从底到顶照给的来；「T」开头的是衍生物
fn game(setup: u32, library: &[&str]) -> Game {
    let mut db = CardDb::from_texts(CARDS.iter().copied());
    let mut g = Game::new(2, 5);
    for _ in 0..40 {
        g.create_card(YOU, db.get("Forest").unwrap(), Zone::Library);
    }
    let cards = library.iter().map(|n| match *n {
        "T" => (db.get("Big Token").unwrap(), true),
        n => (db.get(n).unwrap(), false),
    });
    g.set_horde(HORDE, setup, cards.collect());
    g.add_relic(HORDE, db.get("Rules").unwrap()).unwrap();
    g
}

fn step_until(g: &mut Game, done: impl Fn(&Game) -> bool) {
    for _ in 0..4000 {
        if done(g) {
            return;
        }
        let (p, a) = scenario::default_answer(g).expect("对局没结束");
        g.submit(p, a).unwrap();
    }
    panic!("走不到");
}

fn quiet(g: &Game) -> bool {
    g.stack.is_empty() && g.resolving.is_none() && matches!(g.pending(), Decision::Priority { .. })
}

fn mine(g: &Game, p: PlayerId, name: &str) -> usize {
    g.battlefield.iter().filter(|&&id| g.obj(id).controller == p && g.obj(id).def.name == name).count()
}

#[test]
fn it_waits_out_the_setup_turns_and_draws_nothing() {
    let mut g = game(3, &["T"; 30]);
    g.start(YOU, 7);
    step_until(&mut g, |g| g.turn == 1 && g.step == Step::Main1 && quiet(g));
    assert_eq!((g.player(HORDE).hand.len(), g.player(HORDE).library.len(), g.player(HORDE).life), (0, 30, 30));
    assert_eq!(g.horde_setup_left(), 3);
    // 你连着三个回合，第四次换人才轮到军团
    let mut mine_turns = vec![g.turn];
    for _ in 0..4000 {
        if g.active == HORDE {
            break;
        }
        if *mine_turns.last().unwrap() != g.turn {
            mine_turns.push(g.turn);
            assert_eq!(g.horde_setup_left() as usize, 4 - mine_turns.len());
        }
        let (p, a) = scenario::default_answer(&g).unwrap();
        g.submit(p, a).unwrap();
    }
    assert_eq!(mine_turns.len(), 3);
    assert_eq!(g.horde_setup_left(), 0);
}

#[test]
fn it_reveals_until_a_nontoken_and_casts_it_free() {
    // 洗牌之后不管怎么排：两张衍生物、其余全是熊，翻到第一张熊为止
    let mut lib = vec!["Grizzly Bears"; 20];
    lib.extend(["T"; 20]);
    let mut g = game(1, &lib);
    g.start(YOU, 7);
    let expect = {
        let top: Vec<bool> = g.player(HORDE).library.iter().rev().map(|&c| g.obj(c).token).collect();
        top.iter().position(|t| !t).unwrap()
    };
    step_until(&mut g, |g| g.active == HORDE && g.step >= Step::Main1 && quiet(g) && mine(g, HORDE, "Grizzly Bears") == 1);
    assert_eq!(mine(&g, HORDE, "Big Token"), expect);
    assert_eq!(g.player(HORDE).library.len(), 40 - expect - 1);
    assert_eq!(g.player(HORDE).life, 40 - expect as i32 - 1);
}

#[test]
fn a_sorcery_is_cast_at_the_player() {
    let mut g = game(1, &["Bolt You"; 10]);
    g.start(YOU, 7);
    step_until(&mut g, |g| g.active == HORDE && g.step > Step::Main1);
    assert_eq!(g.player(YOU).life, 17);
    assert_eq!(g.player(HORDE).graveyard.len(), 1);
}

#[test]
fn everything_attacks_the_turn_it_arrives_and_never_blocks() {
    let mut g = game(1, &["Grizzly Bears"; 10]);
    g.start(YOU, 7);
    step_until(&mut g, |g| g.active == HORDE && g.step >= Step::EndCombat);
    assert_eq!(g.player(YOU).life, 18, "刚进场的熊当回合就得进攻");
    // 重置之后也不能阻挡：你进攻时没人被问怎么挡
    let mut db = CardDb::from_texts(CARDS.iter().copied());
    step_until(&mut g, |g| g.active == YOU && g.step == Step::Main1 && quiet(g));
    g.dev(DevOp::Put { owner: YOU, def: db.get("Grizzly Bears").unwrap(), zone: Zone::Battlefield, count: 1, ready: true, bottom: false }).unwrap();
    let before = g.player(HORDE).library.len();
    let turn = g.turn;
    while g.turn == turn {
        let (p, a) = match g.pending() {
            Decision::DeclareBlockers { candidates, .. } => panic!("军团不能阻挡：{candidates:?}"),
            Decision::DeclareAttackers { player, candidates, .. } if player == YOU => (YOU, Action::DeclareAttackers { attackers: candidates.into_iter().map(|c| (c, Target::Player(HORDE))).collect() }),
            _ => scenario::default_answer(&g).unwrap(),
        };
        g.submit(p, a).unwrap();
    }
    assert_eq!(g.player(HORDE).library.len(), before - 2);
}

#[test]
fn damage_and_poison_mill_and_an_empty_board_loses() {
    let mut db = CardDb::from_texts(CARDS.iter().copied());
    let mut g = game(3, &["T"; 9]);
    g.start(YOU, 7);
    step_until(&mut g, |g| g.turn == 1 && g.step == Step::Main1 && quiet(g));
    for name in ["Grizzly Bears", "Infecter"] {
        g.dev(DevOp::Put { owner: YOU, def: db.get(name).unwrap(), zone: Zone::Battlefield, count: 1, ready: true, bottom: false }).unwrap();
    }
    let mut swing = |g: &mut Game, turn: u32| {
        while g.turn <= turn && g.game_over.is_none() {
            let (p, a) = match g.pending() {
                Decision::DeclareAttackers { player, candidates, .. } if player == YOU => (YOU, Action::DeclareAttackers { attackers: candidates.into_iter().map(|c| (c, Target::Player(HORDE))).collect() }),
                _ => scenario::default_answer(g).unwrap(),
            };
            g.submit(p, a).unwrap();
        }
    };
    // 普通伤害 2、侵染伤害 3（毒性指示物）：都是磨牌
    swing(&mut g, 1);
    assert_eq!((g.player(HORDE).library.len(), g.player(HORDE).life), (4, 4));
    assert!(g.game_over.is_none());
    swing(&mut g, 2);
    assert_eq!(g.game_over, Some(vec![YOU]), "牌库空了、场上没有生物");
}

#[test]
fn an_empty_library_with_creatures_left_is_not_a_loss() {
    let mut g = game(1, &["T"; 2]);
    g.start(YOU, 7);
    step_until(&mut g, |g| g.active == HORDE && g.step >= Step::Main1 && quiet(g));
    assert_eq!((mine(&g, HORDE, "Big Token"), g.player(HORDE).library.len()), (2, 0));
    // 空牌库、0 生命也不输，场上还有生物
    step_until(&mut g, |g| g.active == YOU && g.step == Step::Main1 && quiet(g));
    assert!(g.game_over.is_none());
}
