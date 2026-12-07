//! 费用写法 `Cost::parse`（法术力、{T}/{Q}、尖括号费用项、尖括号里的空格、X 下限）、
//! `Cost::times`（累积维持付 n 次）、`is_tap_only`／`tap_and_life`，以及数值 `Amount::parse`。

use std::collections::BTreeMap;

use mtg_engine::card::{Amount, CounterKind, Cost, CostPart};

fn parts(s: &str) -> Vec<CostPart> {
    Cost::parse(s).unwrap_or_else(|e| panic!("{s}: {e:?}")).parts
}

fn one(s: &str) -> CostPart {
    let p = parts(s);
    assert_eq!(p.len(), 1, "{s} 该只有一项：{p:?}");
    p.into_iter().next().unwrap()
}

#[test]
fn mana_tap_and_untap_symbols() {
    let c = Cost::parse("2 W U T").unwrap();
    assert_eq!(c.mana.generic, 2);
    assert_eq!(c.mana.colored, [1, 1, 0, 0, 0]);
    assert!(c.tap && !c.untap && c.parts.is_empty());
    let q = Cost::parse("Q").unwrap();
    assert!(q.untap && !q.tap);
    let x = Cost::parse("X X R").unwrap();
    assert_eq!(x.mana.x, 2);
    let c = Cost::parse("C C").unwrap();
    assert_eq!(c.mana.colorless, 2);
    assert_eq!(Cost::parse("").unwrap(), Cost::default());
}

/// 自己身上的费用项：牺牲／放逐／弃掉／移回／展示自己
#[test]
fn self_referencing_parts() {
    let table = [
        ("Sac<1/CARDNAME>", CostPart::SacSelf),
        ("Sac<1/NICKNAME>", CostPart::SacSelf),
        ("Exile<1/CARDNAME>", CostPart::ExileSelf),
        ("ExileFromGrave<1/CARDNAME>", CostPart::ExileSelf),
        ("Discard<1/CARDNAME>", CostPart::DiscardSelf),
        ("Return<1/CARDNAME>", CostPart::ReturnSelf),
        ("Reveal<1/CARDNAME>", CostPart::RevealSelf),
        ("Exert<1/CARDNAME>", CostPart::Exert),
    ];
    for (text, want) in table {
        assert_eq!(one(text), want, "{text}");
    }
}

/// 带数量的费用项
#[test]
fn counted_parts() {
    let table = [
        ("PayLife<2>", CostPart::PayLife(2)),
        ("PayEnergy<3>", CostPart::PayEnergy(3)),
        ("Mill<4>", CostPart::Mill(4)),
        ("DamageYou<1>", CostPart::DamageYou(1)),
        ("ExileFromTop<2>", CostPart::ExileFromTop(2)),
        ("CollectEvidence<6>", CostPart::CollectEvidence(6)),
        ("Discard<1/Hand>", CostPart::DiscardHand),
        ("Discard<2/Random>", CostPart::DiscardRandom(2)),
        ("Draw<1/You>", CostPart::Draw(1)),
        ("SubCounter<2/P1P1>", CostPart::SubCounter { n: 2, kind: CounterKind::P1P1 }),
        ("AddCounter<1/M1M1>", CostPart::AddCounter { n: 1, kind: CounterKind::M1M1 }),
        ("AddCounter<1/LOYALTY>", CostPart::AddCounter { n: 1, kind: CounterKind::loyalty() }),
        ("SubCounter<X/LOYALTY>", CostPart::SubCounterX { kind: CounterKind::loyalty() }),
    ];
    for (text, want) in table {
        assert_eq!(one(text), want, "{text}");
    }
}

/// 挑牌的费用项带筛选条件；费用里的「或」用分号写；尖括号里有空格（描述）也整块读
#[test]
fn chosen_parts_carry_their_filter() {
    match one("Sac<1/Artifact;Creature/artifact or creature>") {
        CostPart::Sacrifice { n: 1, valid } => assert_eq!(valid.alts.len(), 2, "分号就是或"),
        p => panic!("{p:?}"),
    }
    match one("Discard<2/Card>") {
        CostPart::Discard { n: 2, .. } => {}
        p => panic!("{p:?}"),
    }
    match one("ExileFromGrave<3/Instant;Sorcery/instant or sorcery cards>") {
        CostPart::ExileFromGrave { n: 3, valid } => assert_eq!(valid.alts.len(), 2),
        p => panic!("{p:?}"),
    }
    match one("tapXType<2/Creature.untapped+YouCtrl/untapped creatures you control>") {
        CostPart::TapType { n: 2, valid } => assert_eq!(valid.alts[0].props.len(), 2),
        p => panic!("{p:?}"),
    }
    assert!(matches!(one("Return<1/Land>"), CostPart::Return { n: 1, .. }));
    assert!(matches!(one("Reveal<1/Creature>"), CostPart::Reveal { n: 1, .. }));
    assert!(matches!(one("Exile<1/Creature.Other>"), CostPart::Exile { n: 1, .. }));
    assert!(matches!(one("ExileFromHand<1/Card.Blue>"), CostPart::ExileFromHand { n: 1, .. }));
}

/// 尖括号外的空格分开各项，里面的不算
#[test]
fn several_parts_in_one_cost() {
    let c = Cost::parse("1 B T PayLife<1> Sac<1/Creature.Other/another creature>").unwrap();
    assert_eq!(c.mana.generic, 1);
    assert_eq!(c.mana.colored[2], 1);
    assert!(c.tap);
    assert_eq!(c.parts.len(), 2);
    assert_eq!(c.parts[0], CostPart::PayLife(1));
    assert!(matches!(c.parts[1], CostPart::Sacrifice { n: 1, .. }));
}

/// 数量到付费时才定的（All；X 要挂着牌的 SVar 才认）：编成 Scaled，底子是数量为 1 的那一项
#[test]
fn variable_quantities_become_scaled() {
    match one("Sac<All/Land>") {
        CostPart::Scaled { base, n: None } => assert!(matches!(*base, CostPart::Sacrifice { n: 1, .. })),
        p => panic!("{p:?}"),
    }
    match one("SubCounter<All/P1P1>") {
        CostPart::Scaled { base, n: None } => assert_eq!(*base, CostPart::SubCounter { n: 1, kind: CounterKind::P1P1 }),
        p => panic!("{p:?}"),
    }
    assert!(Cost::parse("PayLife<All>").is_err(), "全部只给挑牌和自己身上的指示物");
    assert_eq!(parts("XMin2 X R")[0], CostPart::MinX(2));
}

/// `SubCounter<X1+/…/NICKNAME>`：X 是牌上的 SVar，单独解析不认，编进一张牌就认；先记下 X 至少是 1
#[test]
fn x_quantity_inside_a_card_uses_its_svar() {
    let text = "Name:Dream Engine\nManaCost:2\nTypes:Artifact\nA:AB$ Draw | Cost$ T SubCounter<X1+/DREAM/NICKNAME> | XMin$ 1 | NumCards$ X | SpellDescription$ Draw that many.\nSVar:X:Count$xPaid\nOracle:";
    assert!(Cost::parse("SubCounter<X1+/DREAM/NICKNAME>").is_err(), "没有 SVar 时 X 不认");
    let mut db = mtg_engine::CardDb::from_texts([text]);
    let def = db.get("Dream Engine").expect("编进牌里认得");
    let cost = &def.activated[0].cost;
    assert!(cost.tap);
    assert_eq!(cost.parts[0], CostPart::MinX(1));
    assert!(cost.parts.iter().any(|p| matches!(p, CostPart::Scaled { base, n: Some(_) } if matches!(**base, CostPart::SubCounter { n: 1, .. }))), "{:?}", cost.parts);
}

#[test]
fn malformed_costs_are_unsupported() {
    for bad in ["Sac<1/Creature", "Frobnicate<1>", "Discard<1>", "PayLife<abc>", "Sac<1/IsFrobnicated>"] {
        assert!(Cost::parse(bad).is_err(), "{bad} 应判不支持");
    }
}

/// 累积维持：同一笔费用付 n 次
#[test]
fn times_multiplies_every_part() {
    let c = Cost::parse("1 G PayLife<2> Sac<1/Land>").unwrap();
    let c3 = c.times(3);
    assert_eq!(c3.mana.generic, 3);
    assert_eq!(c3.mana.colored[4], 3);
    assert_eq!(c3.parts[0], CostPart::PayLife(6));
    assert!(matches!(c3.parts[1], CostPart::Sacrifice { n: 3, .. }));
    let zero = c.times(0);
    assert_eq!(zero.mana.generic, 0);
    assert!(zero.parts.is_empty(), "付 0 次什么都不用付：{:?}", zero.parts);
    // 不能按数量放大的项（牺牲自己）照抄 n 份
    let s = Cost::parse("Sac<1/CARDNAME>").unwrap().times(2);
    assert_eq!(s.parts, vec![CostPart::SacSelf, CostPart::SacSelf]);
    assert_eq!(Cost::parse("UP").unwrap().times(2).mana.shards.len(), 2, "混血／非瑞克西亚符号也翻倍");
}

#[test]
fn tap_only_and_tap_with_life() {
    assert!(Cost::parse("T").unwrap().is_tap_only());
    assert!(!Cost::parse("T PayLife<1>").unwrap().is_tap_only());
    assert!(!Cost::parse("1 T").unwrap().is_tap_only());
    assert_eq!(Cost::parse("T").unwrap().tap_and_life(), Some(0));
    assert_eq!(Cost::parse("T PayLife<1>").unwrap().tap_and_life(), Some(1));
    assert_eq!(Cost::parse("T PayLife<1> PayLife<2>").unwrap().tap_and_life(), Some(3));
    assert_eq!(Cost::parse("1 T").unwrap().tap_and_life(), None, "要法术力的不算");
    assert_eq!(Cost::parse("PayLife<1>").unwrap().tap_and_life(), None, "不横置的不算");
    assert_eq!(Cost::parse("T Sac<1/CARDNAME>").unwrap().tap_and_life(), None);
}

/// 数值：固定数、正负号、X 查 SVar、常见计数
#[test]
fn amounts_parse_numbers_signs_and_svars() {
    let none = BTreeMap::new();
    assert_eq!(Amount::parse("3", &none).unwrap(), Amount::Fixed(3));
    assert_eq!(Amount::parse("+2", &none).unwrap(), Amount::Fixed(2));
    assert_eq!(Amount::parse("-2", &none).unwrap(), Amount::Fixed(-2));
    assert_eq!(Amount::parse(" 7 ", &none).unwrap(), Amount::Fixed(7));
    let svars: BTreeMap<String, String> = [
        ("X", "Count$xPaid"),
        ("Hand", "Count$CardsInYourHand"),
        ("Life", "Count$YourLifeTotal"),
        ("Pow", "Count$CardPower"),
        ("Dmg", "TriggerCount$DamageAmount"),
        ("Bears", "Count$Valid Creature.YouCtrl"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    assert_eq!(Amount::parse("X", &svars).unwrap(), Amount::X);
    assert_eq!(Amount::parse("-X", &svars).unwrap(), Amount::Neg(Box::new(Amount::X)));
    assert_eq!(Amount::parse("Hand", &svars).unwrap(), Amount::CardsInYourHand);
    assert_eq!(Amount::parse("Life", &svars).unwrap(), Amount::YourLife);
    assert_eq!(Amount::parse("Pow", &svars).unwrap(), Amount::SourcePower);
    assert_eq!(Amount::parse("Dmg", &svars).unwrap(), Amount::TriggeredAmount);
    assert!(matches!(Amount::parse("Bears", &svars).unwrap(), Amount::CountValid(_)));
    assert!(Amount::parse("Missing", &svars).is_err(), "SVar 不存在");
}
