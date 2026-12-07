//! 事件序列（events.rs）：`submit` 返回的事件对一次下地、施放、结算、伤害、死亡、失效、战斗、回合推进
//! 是否完整，先后顺序对不对（伤害在死亡之前、结算的咒语最后才进坟场、步骤按顺序开始……）。

use mtg_engine::{Action, CardDb, Decision, Event, Game, ObjectId, PlayerId, Step, Target, Zone};
use serde_json::{json, Value};

const P0: PlayerId = PlayerId(0);
const P1: PlayerId = PlayerId(1);

fn db() -> CardDb {
    CardDb::from_texts([
        "Name:Mountain\nManaCost:no cost\nTypes:Basic Land Mountain\nOracle:",
        "Name:Shock\nManaCost:R\nTypes:Instant\nA:SP$ DealDamage | ValidTgts$ Any | NumDmg$ 2 | SpellDescription$ Shock deals 2 damage to any target.\nOracle:",
        "Name:Bear\nManaCost:1 G\nTypes:Creature Bear\nPT:2/2\nOracle:",
    ])
}

fn build(players: [Value; 2], phase: &str) -> Game {
    let sc: mtg_engine::scenario::Scenario = serde_json::from_value(json!({ "name": "事件", "players": players, "start": { "turn": 2, "active": 0, "phase": phase } })).unwrap();
    mtg_engine::scenario::build(&mut db(), &sc).unwrap()
}

fn find(g: &Game, name: &str, owner: PlayerId, zone: Zone) -> ObjectId {
    g.objects.iter().find(|o| o.def.name == name && o.owner == owner && o.zone == zone).map(|o| o.id).unwrap_or_else(|| panic!("{name} 在 {zone:?}"))
}

/// 双方让过直到堆叠清空，收下这一路的全部事件
fn resolve_all(g: &mut Game) -> Vec<Event> {
    let mut out = vec![];
    for _ in 0..20 {
        if g.stack.is_empty() {
            break;
        }
        let Decision::Priority { player } = g.pending() else { panic!("{:?}", g.pending()) };
        out.extend(g.submit(player, Action::Pass).unwrap());
    }
    out
}

fn pos(evs: &[Event], what: &str, pred: impl Fn(&Event) -> bool) -> usize {
    evs.iter().position(pred).unwrap_or_else(|| panic!("少了 {what}：{evs:#?}"))
}

#[test]
fn playing_a_land_reports_the_move() {
    let mut g = build([json!({ "hand": ["Mountain"], "library": ["Mountain"] }), json!({ "library": ["Mountain"] })], "main1");
    let land = find(&g, "Mountain", P0, Zone::Hand);
    let evs = g.submit(P0, Action::PlayLand { card: land, back: false }).unwrap();
    pos(&evs, "下地", |e| matches!(e, Event::LandPlayed { player: P0, .. }));
    pos(&evs, "换区", |e| matches!(e, Event::ZoneChanged { from_zone: Zone::Hand, to_zone: Zone::Battlefield, card, .. } if card == "Mountain"));
    assert!(!evs.iter().any(|e| matches!(e, Event::SpellCast { .. })), "下地不是施放");
}

/// 电震打熊：施放（指定目标）→ 双方让过 → 结算、伤害、熊死、电震进坟场，顺序不乱
#[test]
fn cast_resolve_damage_and_death_in_order() {
    let mut g = build([json!({ "hand": ["Shock"], "battlefield": ["Mountain"], "library": ["Mountain"] }), json!({ "battlefield": ["Bear"], "library": ["Mountain"] })], "main1");
    let shock = find(&g, "Shock", P0, Zone::Hand);
    let bear = find(&g, "Bear", P1, Zone::Battlefield);
    let cast = g.submit(P0, Action::cast(shock, vec![Target::Object(bear)])).unwrap();
    // 自动付费：先横地产法术力（601.2g–h），付完才算施放了（601.2i）；手→堆叠由「施放」这一条代表，不另发换区
    let paid = pos(&cast, "横地产法术力", |e| matches!(e, Event::TappedForMana { player: P0, .. }));
    let cast_at = pos(&cast, "施放", |e| matches!(e, Event::SpellCast { player: P0, targets, .. } if *targets == vec![vec![Target::Object(bear)]]));
    assert!(paid < cast_at, "付费在施放完成之前");
    pos(&cast, "成为目标", |e| matches!(e, Event::BecameTarget { target: Target::Object(t), spell: true, .. } if *t == bear));
    assert_eq!(g.stack.len(), 1);

    let evs = resolve_all(&mut g);
    let damage = pos(&evs, "伤害", |e| matches!(e, Event::Damage { target: Target::Object(t), amount: 2, combat: false, .. } if *t == bear));
    let died = pos(&evs, "死亡", |e| matches!(e, Event::Died { card } if *card == bear));
    pos(&evs, "结算", |e| matches!(e, Event::Resolved { .. }));
    let shock_to_gy = pos(&evs, "电震进坟场", |e| matches!(e, Event::ZoneChanged { from_zone: Zone::Stack, to_zone: Zone::Graveyard, card, .. } if card == "Shock"));
    assert!(damage < died, "先受伤害、再因状态动作死");
    assert!(damage < shock_to_gy, "咒语做完效果才进坟场（608.2n）");
    let bear_to_gy = pos(&evs, "熊进坟场", |e| matches!(e, Event::ZoneChanged { from_zone: Zone::Battlefield, to_zone: Zone::Graveyard, card, .. } if card == "Bear"));
    assert!(damage < bear_to_gy);
    assert_eq!(evs.iter().filter(|e| matches!(e, Event::Died { .. })).count(), 1, "只死一次");
}

/// 两张电震打同一只熊：后放的先结算杀死熊，先放的那张目标没了、失效（608.2b），不再造成伤害
#[test]
fn second_spell_fizzles_when_its_target_is_gone() {
    let mut g = build([json!({ "hand": ["Shock", "Shock"], "battlefield": ["Mountain", "Mountain"], "library": ["Mountain"] }), json!({ "battlefield": ["Bear"], "library": ["Mountain"] })], "main1");
    let bear = find(&g, "Bear", P1, Zone::Battlefield);
    let hand = g.player(P0).hand.clone();
    g.submit(P0, Action::cast(hand[0], vec![Target::Object(bear)])).unwrap();
    assert_eq!(g.pending(), Decision::Priority { player: P0 }, "施放后自己还拿着优先权");
    g.submit(P0, Action::cast(hand[1], vec![Target::Object(bear)])).unwrap();
    let evs = resolve_all(&mut g);
    assert_eq!(evs.iter().filter(|e| matches!(e, Event::Damage { .. })).count(), 1, "只有一张造成了伤害");
    let died = pos(&evs, "死亡", |e| matches!(e, Event::Died { .. }));
    let fizzled = pos(&evs, "失效", |e| matches!(e, Event::Fizzled { .. }));
    assert!(died < fizzled);
    assert_eq!(g.player(P0).graveyard.len(), 2, "两张电震都进了坟场");
}

/// 打脸：伤害、生命变化成对出现，生命值写的是变化之后的
#[test]
fn burn_to_face_reports_life_change() {
    let mut g = build([json!({ "hand": ["Shock"], "battlefield": ["Mountain"], "library": ["Mountain"] }), json!({ "life": 9, "library": ["Mountain"] })], "main1");
    let shock = find(&g, "Shock", P0, Zone::Hand);
    g.submit(P0, Action::cast(shock, vec![Target::Player(P1)])).unwrap();
    let evs = resolve_all(&mut g);
    let dmg = pos(&evs, "伤害", |e| matches!(e, Event::Damage { target: Target::Player(P1), amount: 2, .. }));
    let life = pos(&evs, "生命", |e| matches!(e, Event::LifeChanged { player: P1, delta: -2, life: 7 }));
    assert!(dmg < life, "先伤害、后生命变化");
    assert_eq!(g.player(P1).life, 7);
}

/// 战斗：宣告进攻、战斗伤害（标 combat）、生命变化；步骤按顺序开始
#[test]
fn combat_reports_attack_damage_and_steps_in_order() {
    let mut g = build([json!({ "battlefield": ["Bear"], "library": ["Mountain", "Mountain"] }), json!({ "library": ["Mountain", "Mountain"] })], "main1");
    let bear = find(&g, "Bear", P0, Zone::Battlefield);
    let mut evs: Vec<Event> = vec![];
    for _ in 0..30 {
        match g.pending() {
            Decision::DeclareAttackers { .. } => evs.extend(g.submit(P0, Action::DeclareAttackers { attackers: vec![(bear, Target::Player(P1))] }).unwrap()),
            Decision::DeclareBlockers { player, .. } => evs.extend(g.submit(player, Action::DeclareBlockers { blocks: vec![] }).unwrap()),
            d => {
                if g.step == Step::Main2 {
                    break;
                }
                evs.extend(g.submit(d.player().unwrap(), Action::Pass).unwrap());
            }
        }
    }
    let declared = pos(&evs, "宣告进攻", |e| matches!(e, Event::AttackersDeclared { attackers } if attackers == &vec![(bear, Target::Player(P1))]));
    let hit = pos(&evs, "战斗伤害", |e| matches!(e, Event::Damage { combat: true, amount: 2, target: Target::Player(P1), .. }) || matches!(e, Event::DamageBatch { hits } if hits.iter().any(|h| h.1 == Target::Player(P1) && h.2 == 2 && h.3)));
    assert!(declared < hit);
    assert_eq!(g.player(P1).life, 18);
    let steps: Vec<Step> = evs.iter().filter_map(|e| if let Event::StepBegan { step, .. } = e { Some(*step) } else { None }).collect();
    let order = [Step::BeginCombat, Step::DeclareAttackers, Step::DeclareBlockers, Step::CombatDamage, Step::EndCombat, Step::Main2];
    let idx: Vec<usize> = order.iter().filter_map(|s| steps.iter().position(|x| x == s)).collect();
    assert!(idx.windows(2).all(|w| w[0] < w[1]), "步骤按顺序：{steps:?}");
    assert!(steps.contains(&Step::CombatDamage) && steps.contains(&Step::Main2), "{steps:?}");
}

/// 一个回合推进到对手的回合：抓牌事件属于对手、回合数加一
#[test]
fn passing_the_turn_reports_the_next_draw() {
    let mut g = build([json!({ "library": ["Mountain", "Mountain"] }), json!({ "library": ["Bear", "Mountain"] })], "main2");
    let mut evs = vec![];
    for _ in 0..40 {
        if g.active == P1 && g.step == Step::Main1 {
            break;
        }
        let (w, a) = mtg_engine::scenario::default_answer(&g).unwrap();
        evs.extend(g.submit(w, a).unwrap());
    }
    assert_eq!(g.turn, 3);
    let began = pos(&evs, "新回合开始", |e| matches!(e, Event::StepBegan { turn: 3, active: P1, .. }));
    let drew = pos(&evs, "抓牌", |e| matches!(e, Event::Drew { player: P1, .. }));
    assert!(began < drew);
    assert!(!evs.iter().any(|e| matches!(e, Event::Drew { player: P0, .. })), "不是 P0 抓");
}
