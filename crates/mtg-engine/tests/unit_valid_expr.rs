//! 筛选条件 `ValidExpr`：解析出的结构（逗号是或、+ 是且、non 取反、比较写法），以及对着小局面的匹配
//! （谁操控、是不是来源自己、攻防与法术力值比较、颜色／类别／子类别／超类别、牌手条件（X 比较要挂着牌的 SVar 才解析，见 tests/filters.rs））。

use mtg_engine::card::filter::valid::{Base, Cmp, Prop, ValidExpr};
use mtg_engine::card::{CardType, Keyword, Supertype};
use mtg_engine::mana::Color;
use mtg_engine::{CardDb, Game, ObjectId, PlayerId};
use serde_json::json;

const P0: PlayerId = PlayerId(0);
const P1: PlayerId = PlayerId(1);

fn db() -> CardDb {
    CardDb::from_texts([
        "Name:Forest\nManaCost:no cost\nTypes:Basic Land Forest\nOracle:",
        "Name:Bear\nManaCost:1 G\nTypes:Creature Bear\nPT:2/2\nOracle:",
        "Name:Ogre\nManaCost:2 R\nTypes:Creature Ogre\nPT:3/3\nOracle:",
        "Name:Angel\nManaCost:3 W W\nTypes:Creature Angel\nPT:4/4\nK:Flying\nOracle:",
        "Name:Sage\nManaCost:U R\nTypes:Legendary Creature Human Wizard\nPT:1/1\nOracle:",
        "Name:Relic\nManaCost:3\nTypes:Artifact\nOracle:",
        "Name:Ring\nManaCost:1\nTypes:Artifact Equipment\nOracle:",
    ])
}

/// P0：熊、食人魔、天使、贤者、遗物、树林；P1：熊、天使、戒指
fn game() -> Game {
    let sc: mtg_engine::scenario::Scenario = serde_json::from_value(json!({
        "name": "筛选", "start": { "turn": 2, "active": 0, "phase": "main1" },
        "players": [
            { "battlefield": ["Bear", "Ogre", "Angel", "Sage", "Relic", "Forest"], "library": ["Forest"] },
            { "battlefield": ["Bear", "Angel", "Ring"], "library": ["Forest"] }
        ]
    }))
    .unwrap();
    mtg_engine::scenario::build(&mut db(), &sc).unwrap()
}

fn id(g: &Game, name: &str, owner: PlayerId) -> ObjectId {
    *g.battlefield.iter().find(|&&o| g.obj(o).def.name == name && g.obj(o).owner == owner).unwrap_or_else(|| panic!("{name}"))
}

/// 以 P0 的熊为来源、P0 为操控者，战场上符合的牌（"牌名@座位"，按战场顺序）
fn matching(g: &Game, expr: &str) -> Vec<String> {
    let v = ValidExpr::parse(expr).unwrap_or_else(|e| panic!("{expr}: {e:?}"));
    let src = id(g, "Bear", P0);
    g.battlefield.iter().filter(|&&o| g.card_matches(&v, o, src, P0)).map(|&o| format!("{}@{}", g.obj(o).def.name, g.obj(o).owner.0)).collect()
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

#[test]
fn structure_of_alternatives_and_conjunctions() {
    let v = ValidExpr::parse("Creature.YouCtrl+powerGE3,Artifact.nonCreature,Planeswalker").unwrap();
    assert_eq!(v.alts.len(), 3, "逗号分出三种写法");
    assert_eq!(v.alts[0].base, Base::Type(CardType::Creature));
    assert_eq!(v.alts[0].props, vec![Prop::YouCtrl, Prop::Power(Cmp::Ge, 3)]);
    assert_eq!(v.alts[1].props, vec![Prop::NonType(CardType::Creature)]);
    assert!(v.alts[2].props.is_empty());
    assert!(v.allows_cards() && !v.allows_players());
}

/// 一个词一个词的属性：取反、超类别、颜色、子类别、关键字、比较
#[test]
fn single_props_parse_to_the_right_variant() {
    let table: Vec<(&str, Prop)> = vec![
        ("Card.nonLegendary", Prop::NonSupertype(Supertype::Legendary)),
        ("Card.Legendary", Prop::Supertype(Supertype::Legendary)),
        ("Card.nonBlack", Prop::NonColor(Color::B)),
        ("Card.Green", Prop::Color(Color::G)),
        ("Card.Wizard", Prop::Subtype("Wizard".into())),
        ("Card.nonHuman", Prop::NonSubtype("Human".into())),
        ("Card.withoutFlying", Prop::Without(Keyword::Flying)),
        ("Card.toughnessLT2", Prop::Toughness(Cmp::Lt, 2)),
        ("Card.cmcEQ0", Prop::Cmc(Cmp::Eq, 0)),
        ("Card.YouDontCtrl", Prop::Not(Box::new(Prop::YouCtrl))),
        ("Card.!token", Prop::Not(Box::new(Prop::Token))),
        ("Card.Other", Prop::Other),
        ("Card.Self", Prop::Itself),
        ("Card.MultiColor", Prop::Multicolor),
    ];
    for (expr, want) in table {
        assert_eq!(ValidExpr::parse(expr).unwrap().alts[0].props, vec![want], "{expr}");
    }
}

#[test]
fn heads_and_player_expressions() {
    assert_eq!(ValidExpr::parse("Elf").unwrap().alts[0].base, Base::Subtype("Elf".into()));
    assert_eq!(ValidExpr::parse("Tribal").unwrap().alts[0].base, Base::Type(CardType::Kindred), "部族的旧写法");
    assert_eq!(ValidExpr::parse("Spell").unwrap().alts[0].base, Base::Card);
    let any = ValidExpr::parse("Any").unwrap();
    assert!(any.allows_players() && any.allows_cards());
    let you = ValidExpr::parse("You").unwrap();
    assert!(you.is_players_only());
    assert_eq!(you.alts[0].props, vec![Prop::You]);
    let mixed = ValidExpr::parse("Creature,Player").unwrap();
    assert!(mixed.allows_players() && mixed.allows_cards() && !mixed.is_players_only());
    assert!(ValidExpr::self_only().is_self_only());
    assert!(ValidExpr::parse("Card.Self").unwrap().is_self_only());
    assert!(ValidExpr::parse("Card.Self+YouCtrl").unwrap().is_self_only());
    assert!(!ValidExpr::parse("Card.YouCtrl").unwrap().is_self_only());
}

#[test]
fn malformed_filters_are_unsupported() {
    for bad in ["Creature.IsFrobnicated", "Gizmo", "Creature.powerGE", "Creature.powerXX3", "Creature.nonFrob"] {
        assert!(ValidExpr::parse(bad).is_err(), "{bad} 应判不支持");
    }
}

#[test]
fn cmp_parsing_and_tests() {
    assert_eq!(Cmp::parse_with_number("GE10"), Some((Cmp::Ge, 10)));
    assert_eq!(Cmp::parse_with_number("NE-1"), Some((Cmp::Ne, -1)));
    assert_eq!(Cmp::parse_with_number("GE"), None);
    assert_eq!(Cmp::parse_with_number("ZZ3"), None);
    let table = [(Cmp::Lt, [true, false, false]), (Cmp::Le, [true, true, false]), (Cmp::Eq, [false, true, false]), (Cmp::Ge, [false, true, true]), (Cmp::Gt, [false, false, true]), (Cmp::Ne, [true, false, true])];
    for (c, want) in table {
        assert_eq!([c.test(1, 2), c.test(2, 2), c.test(3, 2)], want, "{c:?}");
    }
}

/// 匹配表：以 P0 的熊为来源
#[test]
fn matching_against_a_small_board() {
    let g = game();
    let table: [(&str, &[&str]); 14] = [
        ("Creature.YouCtrl+powerGE3", &["Ogre@0", "Angel@0"]),
        ("Creature.OppCtrl", &["Bear@1", "Angel@1"]),
        ("Creature.Other+YouCtrl", &["Ogre@0", "Angel@0", "Sage@0"]),
        ("Card.Self", &["Bear@0"]),
        ("Creature.cmcLE2", &["Bear@0", "Sage@0", "Bear@1"]),
        ("Creature.withFlying", &["Angel@0", "Angel@1"]),
        ("Creature.withoutFlying+YouCtrl", &["Bear@0", "Ogre@0", "Sage@0"]),
        ("Creature.Red", &["Ogre@0", "Sage@0"]),
        ("Creature.MultiColor", &["Sage@0"]),
        ("Artifact.Colorless+YouCtrl", &["Relic@0"]),
        ("Permanent.Legendary,Equipment", &["Sage@0", "Ring@1"]),
        ("Bear,Ogre", &["Bear@0", "Ogre@0", "Bear@1"]),
        ("Land.Basic", &["Forest@0"]),
        ("Creature.nonHuman+toughnessLT3", &["Bear@0", "Bear@1"]),
    ];
    for (expr, want) in table {
        assert_eq!(matching(&g, expr), s(want), "{expr}");
    }
}

/// 换一位操控者看：YouCtrl／OppCtrl 跟着翻过来
#[test]
fn controller_relative_props_follow_the_viewer() {
    let g = game();
    let v = ValidExpr::parse("Creature.YouCtrl").unwrap();
    let src = id(&g, "Bear", P1);
    let names: Vec<String> = g.battlefield.iter().filter(|&&o| g.card_matches(&v, o, src, P1)).map(|&o| g.obj(o).def.name.clone()).collect();
    assert_eq!(names, s(&["Bear", "Angel"]));
}

#[test]
fn player_expressions_match_seats() {
    let g = game();
    let opp = ValidExpr::parse("Opponent").unwrap();
    let you = ValidExpr::parse("You").unwrap();
    let anyone = ValidExpr::parse("Player").unwrap();
    assert!(g.player_matches(&opp, P1, P0) && !g.player_matches(&opp, P0, P0));
    assert!(g.player_matches(&you, P0, P0) && !g.player_matches(&you, P1, P0));
    assert!(g.player_matches(&anyone, P0, P0) && g.player_matches(&anyone, P1, P0));
    let creature = ValidExpr::parse("Creature").unwrap();
    assert!(!g.player_matches(&creature, P1, P0), "只收牌的条件不认牌手");
}
