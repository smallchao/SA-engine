//! 场景：摆一个局面、做一串动作、按综合规则断言结果。格式见 docs/开发者/引擎/场景格式.md，
//! 规格里的场景、单元测试、差分测试都用这一套。

use mtg_meter::HashMap;

use serde::{Deserialize, Serialize};

use crate::db::CardDb;
use crate::decision::{Action, Choices, Decision};
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, Step, Target, Zone};

#[derive(Clone, Debug, Deserialize)]
pub struct Scenario {
    pub name: String,
    pub players: Vec<ScenarioPlayer>,
    pub start: ScenarioStart,
    #[serde(default)]
    pub actions: Vec<ScenarioAction>,
    #[serde(default)]
    pub expect: Vec<Expect>,
    #[serde(default)]
    pub seed: u64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ScenarioPlayer {
    pub life: Option<i32>,
    /// 第一张是牌库顶。
    pub library: Vec<String>,
    pub hand: Vec<String>,
    pub battlefield: Vec<String>,
    pub graveyard: Vec<String>,
    pub exile: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ScenarioStart {
    pub turn: u32,
    pub active: u8,
    pub phase: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum ScenarioAction {
    Cast {
        seat: u8,
        cast: String,
        #[serde(default)]
        targets: Vec<TargetRef>,
        #[serde(default)]
        x: u32,
        #[serde(default)]
        modes: Vec<usize>,
        #[serde(default)]
        kicked: bool,
        #[serde(default)]
        flashback: bool,
        /// 牺牲费用选的永久物（牌名）
        #[serde(default)]
        sacrifice: Vec<String>,
    },
    Activate {
        seat: u8,
        activate: String,
        #[serde(default)]
        index: usize,
        #[serde(default)]
        targets: Vec<TargetRef>,
        #[serde(default)]
        x: u32,
        #[serde(default)]
        sacrifice: Vec<String>,
    },
    Play {
        seat: u8,
        play: String,
    },
    /// 攻击下一位对手。
    Attack {
        seat: u8,
        attack: Vec<String>,
    },
    /// [阻挡者, 进攻者] 按牌名配对。
    Block {
        seat: u8,
        block: Vec<(String, String)>,
    },
    /// 回答「选牌」：按牌名从候选里挑
    Choose {
        seat: u8,
        choose: Vec<String>,
    },
    /// 回答触发的选目标
    ChooseTargets {
        seat: u8,
        #[serde(rename = "chooseTargets")]
        choose_targets: Vec<TargetRef>,
    },
    /// 回答「你可以」
    YesNo {
        seat: u8,
        yes: bool,
    },
    Pass {
        seat: u8,
        pass: bool,
    },
    /// `stackEmpty`，或一个步骤名（如 `main2`）。途中要人回答的问题按默认答：
    /// 不攻击、不阻挡、选最前面的、你可以＝是、占卜全留顶上。
    PassUntil {
        #[serde(rename = "passUntil")]
        pass_until: String,
    },
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum TargetRef {
    Player {
        player: u8,
    },
    Card {
        card: String,
        seat: u8,
        /// 同名第几张，从 1 数。
        #[serde(default)]
        nth: Option<usize>,
        /// battlefield（默认）、graveyard、stack
        #[serde(default)]
        zone: Option<String>,
    },
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum Expect {
    Life {
        player: u8,
        life: i32,
    },
    Zone {
        seat: u8,
        zone: String,
        #[serde(default)]
        contains: Vec<String>,
        #[serde(default)]
        count: Option<usize>,
    },
    Permanent {
        seat: u8,
        permanent: String,
        #[serde(default)]
        power: Option<i32>,
        #[serde(default)]
        toughness: Option<i32>,
        #[serde(default)]
        tapped: Option<bool>,
        #[serde(default)]
        damage: Option<i32>,
    },
    GameOver {
        #[serde(rename = "gameOver")]
        game_over: bool,
        #[serde(default)]
        winner: Option<u8>,
    },
}

pub fn build(db: &mut CardDb, sc: &Scenario) -> Result<Game, String> {
    let mut g = Game::new(sc.players.len(), sc.seed);
    for (i, sp) in sc.players.iter().enumerate() {
        let p = PlayerId(i as u8);
        if let Some(life) = sp.life {
            g.player_mut(p).life = life;
        }
        for name in sp.library.iter().rev() {
            g.create_card(p, db.get(name)?, Zone::Library);
        }
        for (names, zone) in [(&sp.hand, Zone::Hand), (&sp.battlefield, Zone::Battlefield), (&sp.graveyard, Zone::Graveyard), (&sp.exile, Zone::Exile)] {
            for name in names {
                g.create_card(p, db.get(name)?, zone);
            }
        }
    }
    let step = Step::parse(&sc.start.phase).ok_or_else(|| format!("不认识的步骤 {}", sc.start.phase))?;
    g.first_player = PlayerId(sc.start.active);
    // 摆好的局面是「这一刻之前就在」的：不算本回合进场／进区（地落、本回合进场过的……）
    g.track.turn_first = g.objects.len() as u32;
    g.start_at(sc.start.turn, PlayerId(sc.start.active), step);
    Ok(g)
}

/// 摆局面并执行全部动作。
pub fn run(db: &mut CardDb, sc: &Scenario) -> Result<Game, String> {
    run_with(db, sc, &HashMap::default(), |_, _| {})
}

/// 同 [`run`]，另外：
/// - `blocks`：第 i 个动作途中遇到宣告阻挡时照这份 [阻挡者, 进攻者] 牌名表宣告（差分测试把 Forge AI 实际的阻挡搬过来）；
/// - `checkpoint(i, 局面)`：摆好局面后（i = 0）与每个动作做完后（i = 动作序号，从 1 数）各调一次。
pub fn run_with(
    db: &mut CardDb,
    sc: &Scenario,
    blocks: &HashMap<usize, Vec<(String, String)>>,
    mut checkpoint: impl FnMut(usize, &Game),
) -> Result<Game, String> {
    let mut g = build(db, sc)?;
    checkpoint(0, &g);
    for (i, a) in sc.actions.iter().enumerate() {
        let plan = blocks.get(&(i + 1)).map(Vec::as_slice);
        apply(&mut g, a, plan).map_err(|e| format!("第 {} 个动作 {a:?}：{e}", i + 1))?;
        checkpoint(i + 1, &g);
    }
    Ok(g)
}

/// 在已经摆好的局面上执行场景的全部动作（摆好后还要装卡牌库之类的测试用：先 [`build`]，装好再调这个）。
pub fn play(g: &mut Game, sc: &Scenario) -> Result<(), String> {
    for (i, a) in sc.actions.iter().enumerate() {
        apply(g, a, None).map_err(|e| format!("第 {} 个动作 {a:?}：{e}", i + 1))?;
    }
    Ok(())
}

fn named(g: &Game, ids: &[ObjectId], name: &str, nth: usize) -> Result<ObjectId, String> {
    ids.iter()
        .copied()
        .filter(|&id| g.obj(id).def.name == name)
        .nth(nth.saturating_sub(1))
        .ok_or_else(|| format!("找不到第 {nth} 张 {name}"))
}

fn resolve_target(g: &Game, t: &TargetRef) -> Result<Target, String> {
    match t {
        TargetRef::Player { player } => Ok(Target::Player(PlayerId(*player))),
        TargetRef::Card { card, seat, nth, zone } => {
            let p = PlayerId(*seat);
            let pool: Vec<ObjectId> = match zone.as_deref() {
                None | Some("battlefield") => g.permanents_of(p),
                Some("graveyard") => g.player(p).graveyard.clone(),
                Some("stack") => g.stack.iter().filter(|s| s.controller == p).filter_map(|s| s.card).collect(),
                Some(z) => return Err(format!("不认识的区域 {z}")),
            };
            named(g, &pool, card, nth.unwrap_or(1)).map(Target::Object)
        }
    }
}

/// 平铺的目标表分到各目标位：一个目标位就全给它，多个就一个位一个。
fn split_targets(targets: Vec<Target>, slots: usize) -> Vec<Vec<Target>> {
    match slots {
        0 => vec![],
        1 => vec![targets],
        _ => targets.into_iter().map(|t| vec![t]).collect(),
    }
}

fn apply(g: &mut Game, a: &ScenarioAction, block_plan: Option<&[(String, String)]>) -> Result<(), String> {
    let err = |e: crate::EngineError| e.to_string();
    match a {
        ScenarioAction::Cast { seat, cast, targets, x, modes, kicked, flashback, sacrifice } => {
            let p = PlayerId(*seat);
            let pool = if *flashback { g.player(p).graveyard.clone() } else { g.player(p).hand.clone() };
            let card = named(g, &pool, cast, 1)?;
            let slots = g.obj(card).def.spell.as_ref().map(|s| s.with_modes(modes).slots.len()).unwrap_or(usize::from(g.obj(card).def.is_aura()));
            let ts = targets.iter().map(|t| resolve_target(g, t)).collect::<Result<Vec<_>, _>>()?;
            let sac = sacrifice.iter().map(|n| named(g, &g.permanents_of(p), n, 1)).collect::<Result<Vec<_>, _>>()?;
            let choices = Choices { targets: split_targets(ts, slots), x: *x, modes: modes.clone(), kicked: *kicked, flashback: *flashback, sacrifice: sac, discard: vec![], ..Choices::default() };
            g.submit(p, Action::Cast { card, choices }).map_err(err)?;
        }
        ScenarioAction::Activate { seat, activate, index, targets, x, sacrifice } => {
            let p = PlayerId(*seat);
            let mut pool = g.permanents_of(p);
            pool.extend(g.player(p).hand.iter().copied());
            pool.extend(g.player(p).graveyard.iter().copied());
            let source = named(g, &pool, activate, 1)?;
            let slots = g.activated_of(source).get(*index).map(|a| a.ability.slots.len()).unwrap_or(0);
            let ts = targets.iter().map(|t| resolve_target(g, t)).collect::<Result<Vec<_>, _>>()?;
            let sac = sacrifice.iter().map(|n| named(g, &g.permanents_of(p), n, 1)).collect::<Result<Vec<_>, _>>()?;
            let choices = Choices { targets: split_targets(ts, slots), x: *x, sacrifice: sac, ..Choices::default() };
            g.submit(p, Action::Activate { source, index: *index, choices }).map_err(err)?;
        }
        ScenarioAction::Play { seat, play } => {
            let p = PlayerId(*seat);
            let card = named(g, &g.player(p).hand, play, 1)?;
            g.submit(p, Action::PlayLand { card, back: false }).map_err(err)?;
        }
        ScenarioAction::Attack { seat, attack } => {
            let Decision::DeclareAttackers { candidates, defenders, .. } = g.pending() else {
                return Err(format!("现在不是宣告进攻：{:?}", g.pending()));
            };
            let mut left = candidates.clone();
            let mut attackers = Vec::new();
            for name in attack {
                let id = named(g, &left, name, 1)?;
                left.retain(|x| *x != id);
                attackers.push((id, defenders[0]));
            }
            g.submit(PlayerId(*seat), Action::DeclareAttackers { attackers }).map_err(err)?;
        }
        ScenarioAction::Block { seat, block } => declare_blocks(g, PlayerId(*seat), block)?,
        ScenarioAction::Choose { seat, choose } => {
            let Decision::PickCards { options, .. } = g.pending() else {
                return Err(format!("现在不是选牌：{:?}", g.pending()));
            };
            let mut left = options.clone();
            let mut cards = Vec::new();
            for name in choose {
                let id = named(g, &left, name, 1)?;
                left.retain(|x| *x != id);
                cards.push(id);
            }
            g.submit(PlayerId(*seat), Action::PickCards { cards }).map_err(err)?;
        }
        ScenarioAction::ChooseTargets { seat, choose_targets } => {
            let targets = choose_targets.iter().map(|t| resolve_target(g, t)).collect::<Result<Vec<_>, _>>()?;
            g.submit(PlayerId(*seat), Action::PickTargets { targets }).map_err(err)?;
        }
        ScenarioAction::YesNo { seat, yes } => {
            g.submit(PlayerId(*seat), Action::yes(*yes)).map_err(err)?;
        }
        ScenarioAction::Pass { seat, .. } => {
            g.submit(PlayerId(*seat), Action::Pass).map_err(err)?;
        }
        ScenarioAction::PassUntil { pass_until } => pass_until_cond(g, pass_until, block_plan)?,
    }
    Ok(())
}

fn declare_blocks(g: &mut Game, seat: PlayerId, block: &[(String, String)]) -> Result<(), String> {
    let Decision::DeclareBlockers { candidates, attackers, .. } = g.pending() else {
        return Err(format!("现在不是宣告阻挡：{:?}", g.pending()));
    };
    let mut left = candidates.clone();
    let mut blocks = Vec::new();
    for (b, a) in block {
        let bid = named(g, &left, b, 1)?;
        left.retain(|x| *x != bid);
        blocks.push((bid, named(g, &attackers, a, 1)?));
    }
    g.submit(seat, Action::DeclareBlockers { blocks }).map(|_| ()).map_err(|e| e.to_string())
}

/// 途中遇到的问题的默认回答。
pub fn default_answer(g: &Game) -> Option<(PlayerId, Action)> {
    let d = g.pending();
    let who = d.player()?;
    let a = match d {
        Decision::Priority { .. } => Action::Pass,
        // 不攻击；必须攻击的照攻（508.1d），攻了会违反限制的（奥克：要有力量更大的一起）不派；
        // 「若……进攻，……也要进攻」「至少用一个生物进攻」补上
        Decision::DeclareAttackers { candidates, defenders, .. } => {
            let mut attackers = g.legal_attack(&candidates, &defenders, &[]);
            g.stx_complete_attack(&candidates, &defenders, &mut attackers);
            Action::DeclareAttackers { attackers }
        }
        // 不阻挡；有「必须被阻挡」一类要求的照要求挡
        Decision::DeclareBlockers { candidates, attackers, .. } => Action::DeclareBlockers { blocks: g.required_blocks(&candidates, &attackers) },
        Decision::PickCards { options, min, .. } => Action::PickCards { cards: options[..min].to_vec() },
        // 有搭配要求（每位牌手各一个……）的凑一组合要求的；凑不出、而这是「你可以」的触发：不用
        Decision::PickTargets { options, min, .. } => match g.pending_targets_pick(&options, min) {
            Some(targets) => Action::PickTargets { targets },
            None if g.trigger_declinable() => Action::Pass,
            None => Action::PickTargets { targets: options[..min].to_vec() },
        },
        // 「你可以」选是（选项 0）；其他选最前面几项
        Decision::PickOptions { min, .. } => Action::PickOptions { picks: (0..min.max(1)).collect() },
        Decision::PickNumber { min, .. } => Action::PickNumber { n: min },
        // 全放第一堆（占卜＝全留顶上）
        Decision::Arrange { cards, piles, .. } => {
            let mut out = vec![vec![]; piles.len()];
            out[0] = cards;
            Action::Arrange { piles: out }
        }
        // 分配：用 allocate 模块的推荐分法
        Decision::Allocate { suggested, .. } => Action::Allocate { amounts: suggested },
        // 说出牌名：符合约束的第一个；起手：留，最前面几张放底
        Decision::NameCard { filter, source, player, .. } => Action::NameCard { name: g.some_fitting_name(filter.as_ref(), source.map(|s| (s, player))).unwrap_or_else(|| "Island".into()) },
        Decision::Mulligan { hand, bottom, .. } => Action::Mulligan { keep: true, bottom: hand[..bottom].to_vec() },
        Decision::GameOver { .. } => return None,
    };
    Some((who, a))
}

fn pass_until_cond(g: &mut Game, until: &str, mut block_plan: Option<&[(String, String)]>) -> Result<(), String> {
    let target_step = if until == "stackEmpty" { None } else { Some(Step::parse(until).ok_or_else(|| format!("不认识的步骤 {until}"))?) };
    // 已经在目标步骤上时，要走到下一次到达它（下一回合的同一步骤）
    let start = (g.turn, g.step);
    for _ in 0..10_000 {
        let done = match target_step {
            None => g.stack.is_empty() && g.resolving.is_none() && matches!(g.pending(), Decision::Priority { .. } | Decision::GameOver { .. }),
            Some(s) => g.step == s && (g.turn, g.step) != start,
        };
        if done || g.game_over.is_some() {
            return Ok(());
        }
        if let (Decision::DeclareBlockers { player, .. }, Some(plan)) = (g.pending(), block_plan) {
            block_plan = None;
            declare_blocks(g, player, plan)?;
            continue;
        }
        let (p, action) = default_answer(g).ok_or("对局已结束")?;
        g.submit(p, action).map_err(|e| e.to_string())?;
    }
    Err("一路让过一万步还没到".into())
}

/// 两个引擎都能给出的规范化局面：差分测试逐个比它。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub turn: u32,
    pub active: u8,
    pub stack: usize,
    pub seats: Vec<SeatSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SeatSnapshot {
    pub life: i32,
    pub hand: Vec<String>,
    pub library: usize,
    pub graveyard: Vec<String>,
    pub battlefield: Vec<PermanentSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PermanentSnapshot {
    pub name: String,
    pub tapped: bool,
    pub damage: i32,
    pub power: Option<i32>,
    pub toughness: Option<i32>,
}

pub fn snapshot(g: &Game) -> Snapshot {
    let names = |ids: &[ObjectId]| {
        let mut v: Vec<String> = ids.iter().map(|&id| g.obj(id).def.name.clone()).collect();
        v.sort();
        v
    };
    let seats = g
        .players
        .iter()
        .map(|p| {
            let mut battlefield: Vec<PermanentSnapshot> = g
                .permanents_of(p.id)
                .into_iter()
                .map(|id| {
                    let c = g.chars(id);
                    let o = g.obj(id);
                    PermanentSnapshot { name: c.name.clone(), tapped: o.tapped, damage: o.damage, power: c.power, toughness: c.toughness }
                })
                .collect();
            battlefield.sort();
            SeatSnapshot { life: p.life, hand: names(&p.hand), library: p.library.len(), graveyard: names(&p.graveyard), battlefield }
        })
        .collect();
    Snapshot { turn: g.turn, active: g.active.0, stack: g.stack.len(), seats }
}

/// 按综合规则断言结果，返回没过的条目。
pub fn check(g: &Game, sc: &Scenario) -> Vec<String> {
    let mut fails = Vec::new();
    for e in &sc.expect {
        match e {
            Expect::Life { player, life } => {
                let actual = g.player(PlayerId(*player)).life;
                if actual != *life {
                    fails.push(format!("牌手 {player} 生命应为 {life}，实际 {actual}"));
                }
            }
            Expect::Zone { seat, zone, contains, count } => {
                let p = PlayerId(*seat);
                let pl = g.player(p);
                let ids: Vec<ObjectId> = match zone.as_str() {
                    "hand" => pl.hand.clone(),
                    "library" => pl.library.clone(),
                    "graveyard" => pl.graveyard.clone(),
                    "exile" => pl.exile.clone(),
                    "battlefield" => g.permanents_of(p),
                    other => {
                        fails.push(format!("不认识的区域 {other}"));
                        continue;
                    }
                };
                let mut names: Vec<String> = ids.iter().map(|&id| g.obj(id).def.name.clone()).collect();
                for want in contains {
                    match names.iter().position(|n| n == want) {
                        Some(i) => {
                            names.remove(i);
                        }
                        None => fails.push(format!("牌手 {seat} 的 {zone} 里应有 {want}")),
                    }
                }
                if let Some(n) = count {
                    if ids.len() != *n {
                        fails.push(format!("牌手 {seat} 的 {zone} 应有 {n} 张，实际 {}", ids.len()));
                    }
                }
            }
            Expect::Permanent { seat, permanent, power, toughness, tapped, damage } => {
                let p = PlayerId(*seat);
                match g.permanents_of(p).into_iter().find(|&id| g.obj(id).def.name == *permanent) {
                    None => fails.push(format!("牌手 {seat} 场上应有 {permanent}")),
                    Some(id) => {
                        let c = g.chars(id);
                        let o = g.obj(id);
                        if power.is_some_and(|x| Some(x) != c.power) || toughness.is_some_and(|x| Some(x) != c.toughness) {
                            fails.push(format!("{permanent} 攻防应为 {power:?}/{toughness:?}，实际 {:?}/{:?}", c.power, c.toughness));
                        }
                        if tapped.is_some_and(|x| x != o.tapped) {
                            fails.push(format!("{permanent} 横置应为 {tapped:?}"));
                        }
                        if damage.is_some_and(|x| x != o.damage) {
                            fails.push(format!("{permanent} 伤害应为 {damage:?}，实际 {}", o.damage));
                        }
                    }
                }
            }
            Expect::GameOver { game_over, winner } => {
                if g.game_over.is_some() != *game_over {
                    fails.push(format!("对局结束应为 {game_over}"));
                }
                if let (Some(w), Some(ws)) = (winner, &g.game_over) {
                    if ws != &vec![PlayerId(*w)] {
                        fails.push(format!("赢家应为 {w}，实际 {ws:?}"));
                    }
                }
            }
        }
    }
    fails
}
