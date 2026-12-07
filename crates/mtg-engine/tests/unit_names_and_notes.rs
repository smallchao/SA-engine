//! 牌名索引（interact::NameFacts / CardDb::name_index）、模拟器范围（db::outside_simulator / whole_card_name）、
//! 轮抓笔记（deck_notes：NoteProp 解析、开局时按抓牌顺序落成牌名与类别、按笔记筛选）。

use std::sync::Arc;

use mtg_engine::card::filter::valid::ValidExpr;
use mtg_engine::card::CardType;
use mtg_engine::db::{outside_simulator, whole_card_name, CardLibrary};
use mtg_engine::deck_notes::{DeckNote, NoteProp};
use mtg_engine::interact::NameFacts;
use mtg_engine::mana::Color;
use mtg_engine::{CardDb, Game, PlayerId, Zone};

const P0: PlayerId = PlayerId(0);

fn facts(text: &str) -> Vec<(String, NameFacts)> {
    NameFacts::from_script(text)
}

#[test]
fn name_facts_read_types_cost_and_colors() {
    let f = facts("Name:Kitchen Finks\nManaCost:1 GW GW\nTypes:Creature Ouphe\nPT:3/2\nK:Persist\nK:Ward:2\nDeckHas:Ability$LifeGain\nOracle:");
    assert_eq!(f.len(), 1);
    let (name, k) = &f[0];
    assert_eq!(name, "Kitchen Finks");
    assert!(k.types.has(CardType::Creature) && k.types.has_subtype("Ouphe"));
    assert_eq!(k.mana_value, 3, "混血符号各算 1");
    let mut colors = k.colors.clone();
    colors.sort();
    assert_eq!(colors, vec![Color::W, Color::G]);
    assert_eq!(k.draft.keywords, vec!["Persist".to_string(), "Ward".to_string()], "关键字只取名字");
    assert_eq!(k.draft.has, vec!["Ability$LifeGain".to_string()]);
    assert!(!k.dfc && !k.draft.remove_deck);

    let f = facts("Name:Pact\nManaCost:0\nTypes:Instant\nColors:green\nAI:RemoveDeck:All\nOracle:");
    assert_eq!(f[0].1.colors, vec![Color::G], "色标覆盖费用的颜色（0 费的绿牌）");
    assert!(f[0].1.draft.remove_deck);
}

/// 双面牌每一面一条且都标 dfc；分割牌另有整张「左 // 右」一条，类别合并、颜色并集、法术力值相加
#[test]
fn multi_faced_cards() {
    let dfc = facts("Name:Delver\nManaCost:U\nTypes:Creature Human Wizard\nAlternateMode:DoubleFaced\nALTERNATE\nName:Aberration\nManaCost:no cost\nTypes:Creature Human Insect\nColors:blue\n");
    assert_eq!(dfc.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), vec!["Delver", "Aberration"]);
    assert!(dfc.iter().all(|(_, f)| f.dfc));
    assert_eq!(dfc[1].1.mana_value, 0);

    let split = facts("Name:Fire\nManaCost:1 R\nTypes:Instant\nAlternateMode:Split\nALTERNATE\nName:Ice\nManaCost:1 U\nTypes:Instant\n");
    assert_eq!(split.len(), 3);
    let (name, whole) = &split[2];
    assert_eq!(name, "Fire // Ice");
    assert_eq!(whole.mana_value, 4);
    assert_eq!(whole.colors, vec![Color::U, Color::R]);
    assert!(whole.types.has(CardType::Instant));
    assert!(!split[0].1.dfc, "分割牌不是双面牌");
}

#[test]
fn simulator_scope_and_whole_names() {
    let table = [
        ("Name:Bear\nTypes:Creature Bear\n", false),
        ("Name:A-Bear\nTypes:Creature Bear\n", true),
        ("Name:Plane X\nTypes:Plane Dominaria\n", true),
        ("Name:Evil Plan\nTypes:Ongoing Scheme\n", true),
        // 寻获、召现、轮抓、各人选定的（ChosenMap）已支持（crate::digital、effects::objects 的 MakeCard）；开补充包不收
        ("Name:Seeker\nTypes:Creature\nA:SP$ Seek | Type$ Card\n", false),
        ("Name:Maker\nTypes:Creature\nA:SP$ MakeCard | Name$ Bear\n", false),
        ("Name:Maker\nTypes:Creature\nA:SP$ MakeCard | Name$ Calim, Djinn Emperor\n", false),
        ("Name:Maker\nTypes:Creature\nA:SP$ MakeCard | Name$ ChosenName\n", false),
        ("Name:Maker\nTypes:Creature\nA:SP$ MakeCard | Names$ Bear,Wolf\n", false),
        ("Name:Maker\nTypes:Creature\nA:SP$ MakeCard | Spellbook$ Bear,Wolf | AtRandom$ True\n", false),
        ("Name:Maker\nTypes:Creature\nA:SP$ Draft | Spellbook$ Bear,Wolf,Elk\n", false),
        ("Name:Maker\nTypes:Creature\nA:SP$ MakeCard | Booster$ True | Zone$ Hand\n", true),
        ("Name:Maker\nTypes:Creature\nA:SP$ MakeCard | DefinedName$ TriggeredCard\n", false),
        ("Name:Maker\nTypes:Creature\nA:SP$ MakeCard | DefinedName$ ChosenMap\n", false),
        ("Name:Dungeon\nTypes:Dungeon\n", false),
    ];
    for (text, out) in table {
        assert_eq!(outside_simulator(text), out, "{text}");
    }
    assert_eq!(whole_card_name("Name:Fire\nAlternateMode:Split\nALTERNATE\nName:Ice\n").as_deref(), Some("Fire // Ice"));
    assert_eq!(whole_card_name("Name:Delver\nAlternateMode:DoubleFaced\nALTERNATE\nName:Aberration\n").as_deref(), Some("Delver"));
    assert_eq!(whole_card_name("Types:Instant\n"), None);
}

/// 全卡池索引：每一面都查得到；随机造牌的候选池排好序、只收模拟器范围内的整牌名
#[test]
fn name_index_pool_is_sorted_and_scoped() {
    let db = CardDb::from_texts([
        "Name:Zebra\nManaCost:1 G\nTypes:Creature Zebra\nPT:2/2\nOracle:",
        "Name:Ant\nManaCost:G\nTypes:Creature Insect\nPT:1/1\nOracle:",
        "Name:A-Ant\nManaCost:G\nTypes:Creature Insect\nPT:1/1\nOracle:",
        "Name:Fire\nManaCost:1 R\nTypes:Instant\nAlternateMode:Split\nA:SP$ DealDamage | ValidTgts$ Any | NumDmg$ 2\nOracle:\nALTERNATE\nName:Ice\nManaCost:1 U\nTypes:Instant\nA:SP$ Draw | NumCards$ 1\nOracle:",
    ]);
    let idx = db.name_index();
    assert_eq!(idx.pool, vec!["Ant".to_string(), "Fire // Ice".to_string(), "Zebra".to_string()], "A- 重平衡版不进候选池");
    for n in ["Zebra", "Ant", "A-Ant", "Fire", "Ice", "Fire // Ice"] {
        assert!(idx.faces.contains_key(n), "{n} 查得到");
    }
}

#[test]
fn note_props_parse() {
    let table = [
        ("NotedNameNobleBanneret", Some(NoteProp::Name("NobleBanneret".into()))),
        ("NotedGuessSpirePhantasm", Some(NoteProp::Guess("SpirePhantasm".into()))),
        ("NotedTypes", Some(NoteProp::Types)),
        ("NotedColor", Some(NoteProp::Color)),
        ("NotedColors", Some(NoteProp::Color)),
        ("NotedDefender", Some(NoteProp::Defender)),
        ("NotedName", Some(NoteProp::Other)),
        ("NotedSomethingElse", Some(NoteProp::Other)),
        ("Noted", Some(NoteProp::Other)),
        ("Named", None),
    ];
    for (p, want) in table {
        assert_eq!(NoteProp::parse(p), want, "{p}");
    }
}

fn library() -> Arc<CardLibrary> {
    Arc::new(CardLibrary::new(CardDb::from_texts([
        "Name:Aether Searcher\nManaCost:7\nTypes:Artifact Creature Construct\nPT:6/4\nOracle:",
        "Name:Noble Banneret\nManaCost:1 W\nTypes:Creature Human Knight\nPT:2/2\nOracle:",
        "Name:Paliano Vanguard\nManaCost:1 W\nTypes:Creature Human Soldier\nPT:2/2\nOracle:",
        "Name:Opt\nManaCost:U\nTypes:Instant\nA:SP$ Draw | NumCards$ 1\nOracle:",
        "Name:Elvish Mystic\nManaCost:G\nTypes:Creature Elf Druid\nPT:1/1\nOracle:",
    ])))
}

/// 轮抓只记了抓牌顺序（next）：开局按每张牌的说法落成名字或类别；已经写了的不覆盖；别的牌不动
#[test]
fn draft_notes_resolve_from_pick_order() {
    let mut g = Game::new(2, 1);
    g.set_card_library(library());
    let next = |v: &[&str]| DeckNote { next: v.iter().map(|s| s.to_string()).collect(), ..Default::default() };
    g.set_deck_note(P0, "Aether Searcher", next(&["Opt", "Elvish Mystic"]));
    g.set_deck_note(P0, "Noble Banneret", next(&["Opt", "Elvish Mystic"]));
    g.set_deck_note(P0, "Paliano Vanguard", next(&["Opt", "Elvish Mystic"]));
    g.set_deck_note(P0, "Opt", next(&["Elvish Mystic"]));
    g.set_deck_note(P0, "Smuggler Captain", DeckNote { names: vec!["Already".into()], ..next(&["Opt"]) });
    assert_eq!(g.deck_note(P0, "Aether Searcher").unwrap().names, vec!["Opt".to_string()], "下一张抓的牌，不管是不是生物");
    assert_eq!(g.deck_note(P0, "Noble Banneret").unwrap().names, vec!["Elvish Mystic".to_string()], "抓的生物牌");
    assert_eq!(g.deck_note(P0, "Paliano Vanguard").unwrap().types, vec!["Elf".to_string(), "Druid".to_string()], "那张生物的类别");
    assert!(g.deck_note(P0, "Opt").unwrap().names.is_empty(), "不读笔记的牌不落");
    assert_eq!(g.deck_note(P0, "Smuggler Captain").unwrap().names, vec!["Already".to_string()], "写好了的不覆盖");
    assert!(g.deck_note(PlayerId(1), "Aether Searcher").is_none(), "按拥有者分开记");
}

/// 按笔记筛选：`Card.NotedName<牌名去空格>` 认为这张牌记下的名字
#[test]
fn noted_name_filter_matches_recorded_names() {
    let lib = library();
    let mut g = Game::new(2, 1);
    g.set_card_library(lib.clone());
    g.set_deck_note(P0, "Noble Banneret", DeckNote { names: vec!["Elvish Mystic".into()], ..Default::default() });
    let banneret = g.create_card(P0, lib.get("Noble Banneret").unwrap(), Zone::Battlefield);
    let mystic = g.create_card(P0, lib.get("Elvish Mystic").unwrap(), Zone::Battlefield);
    let opt = g.create_card(P0, lib.get("Opt").unwrap(), Zone::Hand);
    let v = ValidExpr::parse("Card.NotedNameNobleBanneret").expect("笔记属性能解析");
    assert!(g.card_matches(&v, mystic, banneret, P0));
    assert!(!g.card_matches(&v, opt, banneret, P0));
    assert!(!g.card_matches(&v, mystic, banneret, PlayerId(1)), "别人的笔记不算");
}

/// 套路角色（interact::role）：从异能行粗读磨牌、反击、解牌、抓牌、地落、施法触发、衍生物、献祭；摘要里的 `Roles:` 行原样读回
#[test]
fn draft_roles_read_from_ability_lines() {
    use mtg_engine::interact::role;
    let roles = |text: &str| facts(text)[0].1.draft.roles;
    assert_eq!(roles("Name:A\nTypes:Sorcery\nA:SP$ Mill | ValidTgts$ Player | NumCards$ 8"), role::MILL);
    assert_eq!(roles("Name:A\nTypes:Sorcery\nA:SP$ Mill | Defined$ You | NumCards$ 3"), role::SELF_MILL, "磨自己不算磨对手，算填自己坟场");
    assert_eq!(roles("Name:A\nTypes:Creature\nT:Mode$ ChangesZone | Destination$ Battlefield | ValidCard$ Card.Self | Execute$ S\nSVar:S:DB$ Surveil | Amount$ 1"), role::SELF_MILL, "刺探");
    assert_eq!(roles("Name:A\nTypes:Instant\nA:SP$ Counter | TargetType$ Spell | ValidTgts$ Card"), role::COUNTER);
    assert_eq!(roles("Name:A\nTypes:Instant\nA:SP$ DealDamage | ValidTgts$ Any | NumDmg$ 3\nA:SP$ PutCounter | CounterType$ P1P1"), role::REMOVAL | role::COUNTERS, "放指示物是 COUNTERS，不是反击");
    assert_eq!(roles("Name:A\nTypes:Sorcery\nA:SP$ Draw | NumCards$ 2"), role::DRAW);
    assert_eq!(roles("Name:A\nTypes:Creature\nT:Mode$ ChangesZone | Origin$ Any | Destination$ Battlefield | ValidCard$ Land.YouCtrl | Execute$ X"), role::LANDFALL);
    assert_eq!(roles("Name:A\nTypes:Creature\nT:Mode$ SpellCast | ValidCard$ Instant,Sorcery | ValidActivatingPlayer$ You | Execute$ X"), role::SPELLS);
    assert_eq!(roles("Name:A\nTypes:Creature\nA:AB$ Token | Cost$ 2 | TokenScript$ w_1_1_soldier"), role::TOKEN);
    assert_eq!(roles("Name:A\nTypes:Creature\nA:AB$ Draw | Cost$ Sac<1/Creature> | NumCards$ 1"), role::SACRIFICE | role::DRAW);
    assert_eq!(roles("Name:A\nTypes:Instant\nRoles:5"), role::MILL | role::REMOVAL, "索引摘要里的角色行");
}

/// 招牌词（interact::marks）：能力词从 Oracle 段首读、关键字动作从效果类别和开关参数读，跟 K 行关键字记在一起
#[test]
fn draft_marks_read_ability_words_and_actions() {
    let kw = |text: &str| facts(text)[0].1.draft.keywords.clone();
    assert_eq!(kw("Name:A\nTypes:Creature\nT:Mode$ Attacks | Execute$ X\nOracle:Battalion — Whenever A and at least two other creatures attack, draw a card."), ["Battalion"]);
    assert_eq!(kw("Name:A\nTypes:Creature\nK:Flying\nOracle:Flying\\nHellbent — A gets +2/+0 as long as you have no cards in hand."), ["Flying", "Hellbent"]);
    assert_eq!(kw("Name:A\nTypes:Sorcery\nA:SP$ CopyPermanent | Populate$ True"), ["Populate"]);
    assert_eq!(kw("Name:A\nTypes:Creature\nA:AB$ PutCounter | Cost$ 1 G | Adapt$ 1"), ["Adapt"]);
    assert_eq!(kw("Name:A\nTypes:Creature\nSVar:D:DB$ Detain | ValidTgts$ Creature"), ["Detain"]);
    assert!(kw("Name:A\nTypes:Instant\nA:SP$ Draw | NumCards$ 2\nOracle:Draw two cards. Battalion means nothing here.").is_empty(), "不在段首、不是招牌写法的不算");
    assert_eq!(kw("Name:A\nTypes:Instant\nMarks:Addendum,Radiance"), ["Addendum", "Radiance"], "索引摘要里的招牌词行");
    assert_eq!(kw("Name:A\nTypes:Creature\nOracle:Flying\\nOpus — Whenever you cast an instant or sorcery spell, draw a card."), ["Opus"]);
    assert_eq!(kw("Name:A\nTypes:Creature\nOracle:Repartee — Whenever you cast a spell that targets a creature, scry 1."), ["Repartee"]);
    assert_eq!(kw("Name:A\nTypes:Creature\nOracle:Infusion — A gets +2/+0 as long as you gained life this turn."), ["Infusion"]);
    assert_eq!(kw("Name:A\nTypes:Sorcery\nA:SP$ Token | TokenScript$ wb_2_1_inkling_flying | TokenAmount$ 2"), ["token:inkling"], "做衍生物的记 token:");
    assert_eq!(kw("Name:A\nTypes:Sorcery\nA:SP$ Token | TokenScript$ c_a_treasure_sac"), Vec::<String>::new(), "宝物不收");
}
