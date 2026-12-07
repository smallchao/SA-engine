//! 牌面数据层：类别行、指示物种类（大小写统一、攻防改变量、占位词）、关键字行、步骤顺序，
//! 以及脚本编译「全有或全无」：不认识的行／参数整张判不支持并写明原因。

use mtg_engine::card::{CardDef, CardType, CounterKind, Keyword, Supertype, TypeLine};
use mtg_engine::{CardDb, Step};

#[test]
fn type_lines_split_into_super_card_and_subtypes() {
    let t = TypeLine::parse("Legendary Snow Artifact Creature Golem Wizard");
    assert_eq!(t.supertypes, vec![Supertype::Legendary, Supertype::Snow]);
    assert_eq!(t.types, vec![CardType::Artifact, CardType::Creature]);
    assert_eq!(t.subtypes, vec!["Golem".to_string(), "Wizard".to_string()]);
    assert!(t.is_permanent() && t.has(CardType::Creature) && t.has_subtype("Golem") && t.has_supertype(Supertype::Snow));
    assert!(!TypeLine::parse("Tribal Instant Elf").is_permanent());
    assert_eq!(TypeLine::parse("Tribal Instant Elf").types, vec![CardType::Kindred, CardType::Instant], "部族旧写法");
    assert_eq!(TypeLine::parse("Kindred Sorcery").types[0], CardType::Kindred);
    assert_eq!(TypeLine::parse(""), TypeLine::default());
    assert!(TypeLine::parse("Basic Land Forest").has_supertype(Supertype::Basic));
}

#[test]
fn counter_kinds_normalize_case_and_know_pt_changes() {
    assert_eq!(CounterKind::parse("P1P1"), CounterKind::P1P1);
    assert_eq!(CounterKind::parse("m1m1"), CounterKind::M1M1);
    assert_eq!(CounterKind::parse("Stun"), CounterKind::parse("STUN"), "具名的一律大写");
    assert_eq!(CounterKind::parse(" quest "), CounterKind::Named("QUEST".into()));
    let table = [("P1P1", Some((1, 1))), ("M1M1", Some((-1, -1))), ("P1P0", Some((1, 0))), ("M0M1", Some((0, -1))), ("P2P2", Some((2, 2))), ("LOYALTY", None), ("P1X1", None)];
    for (k, want) in table {
        assert_eq!(CounterKind::parse(k).pt_delta(), want, "{k}");
    }
    assert!(CounterKind::parse_count("ALL").is_total());
    assert!(!CounterKind::parse("CHARGE").is_total());
    assert!(CounterKind::parse("ExistingCounter").is_placeholder(), "脚本占位词不是一种指示物");
    assert!(!CounterKind::parse("CHARGE").is_placeholder());
}

#[test]
fn keyword_lines() {
    for (k, want) in [("Flying", Keyword::Flying), ("Trample", Keyword::Trample), ("Vigilance", Keyword::Vigilance), ("Reach", Keyword::Reach)] {
        assert_eq!(Keyword::parse_simple(k), Some(want.clone()), "{k}");
        assert_eq!(Keyword::parse(k).unwrap(), want);
    }
    assert_eq!(Keyword::parse("HIDDEN Flying").unwrap(), Keyword::Flying, "HIDDEN 只是不显示");
    assert!(matches!(Keyword::parse("Equip:2").unwrap(), Keyword::Equip(c) if c.mana.generic == 2));
    assert!(matches!(Keyword::parse("Enchant:Creature").unwrap(), Keyword::Enchant(_)));
    assert!(Keyword::parse("Enchant:Creature,Player").is_err(), "结附牌或牌手的灵气不支持");
    assert!(Keyword::parse("Frobnicate").is_err());
    assert!(Keyword::parse("Equip").is_err(), "装备没写费用");
    assert_eq!(Keyword::parse_simple("Flying, Vigilance"), None, "一行一个关键字");
}

#[test]
fn steps_run_in_turn_order() {
    let mut s = Step::Untap;
    let mut seen = vec![s];
    while let Some(n) = s.next() {
        seen.push(n);
        s = n;
    }
    assert_eq!(seen.len(), 13);
    assert_eq!(*seen.last().unwrap(), Step::Cleanup);
    assert_eq!(Step::Cleanup.next(), None);
    assert_eq!(Step::Main1.next(), Some(Step::BeginCombat));
    assert!(Step::Main1.is_main() && Step::Main2.is_main() && !Step::End.is_main());
    assert_eq!(Step::parse("main1"), Some(Step::Main1));
    assert_eq!(Step::parse("declareBlockers"), Some(Step::DeclareBlockers));
    assert_eq!(Step::parse("lunch"), None);
}

/// 编译全有或全无：一行不认识就整张不支持，原因里写出是哪一行
#[test]
fn compiling_is_all_or_nothing() {
    let ok = CardDef::parse("Name:Bear\nManaCost:1 G\nTypes:Creature Bear\nPT:2/2\nOracle:").unwrap();
    assert_eq!(ok.name, "Bear");
    assert_eq!(ok.pt, Some((2, 2)));
    assert_eq!(ok.mana_cost.mana_value(), 2);
    let bad = [
        ("Name:X\nManaCost:1\nTypes:Creature\nPT:1/1\nK:Frobnicate\nOracle:", "Frobnicate"),
        ("Name:X\nManaCost:Q Q\nTypes:Instant\nOracle:", "Q"),
        ("Name:X\nManaCost:R\nTypes:Instant\nA:SP$ Frobnicate | ValidTgts$ Any\nOracle:", "Frobnicate"),
        ("Name:X\nManaCost:R\nTypes:Instant\nA:SP$ DealDamage | ValidTgts$ Creature.IsFrobnicated | NumDmg$ 1\nOracle:", "IsFrobnicated"),
    ];
    for (text, why) in bad {
        let e = CardDef::parse(text).err().unwrap_or_else(|| panic!("该判不支持：{text}"));
        assert!(format!("{e:?}").contains(why), "原因要写出 {why}：{e:?}");
    }
}

#[test]
fn card_db_reports_missing_and_unsupported_cards() {
    let mut db = CardDb::from_texts([
        "Name:Bear\nManaCost:1 G\nTypes:Creature Bear\nPT:2/2\nOracle:",
        "Name:Weird\nManaCost:1\nTypes:Creature\nPT:1/1\nK:Frobnicate\nOracle:",
    ]);
    let a = db.get("Bear").unwrap();
    let b = db.get("Bear").unwrap();
    assert!(std::sync::Arc::ptr_eq(&a, &b), "读过的定义缓存着");
    assert!(db.get("Weird").is_err());
    assert!(db.get("Nobody").is_err());
    assert!(db.script_text("Bear").is_some_and(|t| t.contains("PT:2/2")));
    assert!(db.script_text("Nobody").is_none());
}
