//! 关卡目标（故事模式）：把对手打死以外的胜负法。
//!
//! - `win`：达成就立刻获胜（`win_all` 时要全部达成，否则任意一条）；
//! - `lose`：任意一条成立就立刻判负（「第 10 回合打完还没赢」「对手操控了某张牌」）；
//! - `require`：你赢下这一局的那一刻必须全部成立（「获胜时生命须高于 10」），不成立改判你输；
//! - `only_goals`：只认 `win` 里的胜法，把对手打死也不算赢（改判你输）。
//!
//! 在状态动作里判（[`Game::objective_state_actions`]），不走开发者动作：动作日志照样能续局，
//! AI 推演的副本也看得见这些胜负。每一局重新开始算（三局两胜每局各算各的）。
//!
//! 两种写法：story.json 里给人写的宽松写法（[`Objectives::parse`]，牌名中英文都行），
//! 和桌面端、引擎之间传的规范写法（serde，牌名已换成英文正式名）。

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::card::CardType;
use crate::events::Event;
use crate::ids::PlayerId;
use crate::state::Game;

/// 条件说的是哪一方
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Side {
    #[default]
    You,
    Opponent,
}

/// 「操控」类条件数哪种永久物；不写就是任何永久物
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Creature,
    Planeswalker,
    Artifact,
    Enchantment,
    Land,
    Battle,
}

impl Kind {
    fn card_type(self) -> CardType {
        match self {
            Kind::Creature => CardType::Creature,
            Kind::Planeswalker => CardType::Planeswalker,
            Kind::Artifact => CardType::Artifact,
            Kind::Enchantment => CardType::Enchantment,
            Kind::Land => CardType::Land,
            Kind::Battle => CardType::Battle,
        }
    }

    fn from_key(key: &str) -> Option<Kind> {
        Some(match key.to_ascii_lowercase().as_str() {
            "creature" => Kind::Creature,
            "planeswalker" => Kind::Planeswalker,
            "artifact" => Kind::Artifact,
            "enchantment" => Kind::Enchantment,
            "land" => Kind::Land,
            "battle" => Kind::Battle,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Goal {
    /// 这一方操控至少 count 个、至多 at_most 个符合的永久物（牌名、类别都可以不写，都不写就是任何永久物）。
    /// at_most 0 就是「一个也没有」：「对手场上不再有禁锢于月」
    #[serde(rename_all = "camelCase")]
    Control {
        side: Side,
        card: Option<String>,
        card_type: Option<Kind>,
        count: u32,
        #[serde(default)]
        at_most: Option<u32>,
    },
    /// 这一方这一局施放过这张牌
    Cast { side: Side, card: String },
    /// 这一方的生命在这个范围里（两头都含）
    #[serde(rename_all = "camelCase")]
    Life { side: Side, at_least: Option<i32>, at_most: Option<i32> },
    /// 第 turn 回合打完了（回合按双方合计数）
    AfterTurn { turn: u32 },
    /// 你自己的第 turns 个回合打完了
    YourTurns { turns: u32 },
}

/// 这一局是按哪条目标定的胜负（下标指进对应的那一串）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "result", content = "index", rename_all = "camelCase")]
pub enum Outcome {
    /// 达成了 win 里的第几条（win_all 时是 0）
    Won(usize),
    /// lose 里的第几条成立了
    Lost(usize),
    /// 赢的那一刻 require 里的第几条不成立
    Unmet(usize),
    /// only_goals：把对手打死赢的，不算
    NotByGoal,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Objectives {
    #[serde(default)]
    pub win: Vec<Goal>,
    #[serde(default)]
    pub win_all: bool,
    #[serde(default)]
    pub lose: Vec<Goal>,
    #[serde(default)]
    pub require: Vec<Goal>,
    #[serde(default)]
    pub only_goals: bool,
    /// 关卡主角坐几号（故事模式恒为 0）
    #[serde(skip)]
    pub player: u8,
    /// 这一局谁施放过什么（英文正式名、小写）
    #[serde(skip)]
    cast: BTreeSet<(PlayerId, String)>,
    #[serde(skip)]
    pub outcome: Option<Outcome>,
    /// 开始判了没有：开局铺场在第一次有人拿到优先权时才摆上，那之前判「对手场上没有某某」会凭空成立。
    /// 有人让过一次优先权（或者已经过了第 1 回合的维持）才开始判
    #[serde(skip)]
    armed: bool,
}

fn same_name(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

impl Objectives {
    pub fn is_empty(&self) -> bool {
        self.win.is_empty() && self.lose.is_empty() && self.require.is_empty() && !self.only_goals
    }

    /// 条件里写的牌名（要换成正式名的那些）
    pub fn card_names_mut(&mut self) -> impl Iterator<Item = &mut String> {
        self.win.iter_mut().chain(self.lose.iter_mut()).chain(self.require.iter_mut()).filter_map(|goal| match goal {
            Goal::Control { card: Some(card), .. } | Goal::Cast { card, .. } => Some(card),
            _ => None,
        })
    }

    /// 读 story.json 里的 goals。写法不对的条目丢掉，返回它们的位置（如 `win[2]`、`onlyGoals`），由调用方报给作者。
    pub fn parse(value: &Value) -> (Objectives, Vec<String>) {
        let mut wrong = Vec::new();
        let mut out = Objectives::default();
        let Some(map) = value.as_object() else {
            if !value.is_null() {
                wrong.push("goals".to_string());
            }
            return (out, wrong);
        };
        for (key, slot) in [("win", &mut out.win), ("lose", &mut out.lose), ("require", &mut out.require)] {
            match map.get(key) {
                None | Some(Value::Null) => {}
                Some(Value::Array(items)) => {
                    for (i, item) in items.iter().enumerate() {
                        match parse_goal(item) {
                            Some(goal) => slot.push(goal),
                            None => wrong.push(format!("{key}[{i}]")),
                        }
                    }
                }
                // 只有一条时可以不写成数组
                Some(item) => match parse_goal(item) {
                    Some(goal) => slot.push(goal),
                    None => wrong.push(key.to_string()),
                },
            }
        }
        for (key, slot) in [("winAll", &mut out.win_all), ("onlyGoals", &mut out.only_goals)] {
            match map.get(key) {
                None | Some(Value::Null) => {}
                Some(Value::Bool(b)) => *slot = *b,
                Some(_) => wrong.push(key.to_string()),
            }
        }
        for key in map.keys().filter(|k| !matches!(k.as_str(), "win" | "lose" | "require" | "winAll" | "onlyGoals")) {
            wrong.push(key.clone());
        }
        if out.only_goals && out.win.is_empty() {
            // 只认目标胜、却一条胜法都没有：这一关赢不了，当没写
            out.only_goals = false;
            wrong.push("onlyGoals".to_string());
        }
        (out, wrong)
    }

    fn holds(&self, g: &Game, goal: &Goal) -> bool {
        let you = PlayerId(self.player);
        let sides = |side: Side| -> Vec<PlayerId> {
            match side {
                Side::You => vec![you],
                Side::Opponent => g.opponents(you),
            }
        };
        match goal {
            Goal::Control { side, card, card_type, count, at_most } => {
                let who = sides(*side);
                let n = g
                    .battlefield
                    .iter()
                    .filter(|&&o| who.contains(&g.obj(o).controller) && !g.is_phased_out(o))
                    .filter(|&&o| {
                        let c = g.chars(o);
                        card.as_deref().is_none_or(|name| same_name(&c.name, name)) && card_type.is_none_or(|k| c.is(k.card_type()))
                    })
                    .count();
                let n = n as u32;
                n >= *count && at_most.is_none_or(|most| n <= most)
            }
            Goal::Cast { side, card } => {
                let who = sides(*side);
                let card = card.trim().to_lowercase();
                self.cast.iter().any(|(p, name)| who.contains(p) && *name == card)
            }
            Goal::Life { side, at_least, at_most } => sides(*side).iter().any(|&p| {
                let life = g.player(p).life;
                at_least.is_none_or(|n| life >= n) && at_most.is_none_or(|n| life <= n)
            }),
            Goal::AfterTurn { turn } => g.turn > *turn,
            Goal::YourTurns { turns } => {
                let taken = g.track.turns_taken.get(&you).copied().unwrap_or(0);
                taken > *turns || (taken == *turns && g.active != you)
            }
        }
    }

    /// 赢的那一刻 require 里第一条不成立的
    fn unmet(&self, g: &Game) -> Option<usize> {
        self.require.iter().position(|goal| !self.holds(g, goal))
    }
}

impl Game {
    /// 开这一局时装上关卡目标（每局一份新的，施放记录从头记）
    pub fn set_objectives(&mut self, objectives: Option<Objectives>) {
        self.objectives = objectives.filter(|o| !o.is_empty()).map(|o| Objectives { cast: BTreeSet::new(), outcome: None, armed: false, player: 0, ..o });
    }

    /// 施放记下来：施放类目标按它判（crate::pipeline::emit）
    pub(crate) fn objectives_observe(&mut self, ev: &Event) {
        let Event::SpellCast { player, card, .. } = ev else { return };
        if self.objectives.is_none() {
            return;
        }
        let name = self.chars(*card).name.trim().to_lowercase();
        if let Some(o) = self.objectives.as_mut() {
            o.cast.insert((*player, name));
        }
    }

    /// 状态动作：失败条件先看，再看胜利条件。定了胜负返回 true。
    pub(crate) fn objective_state_actions(&mut self) -> bool {
        let Some(o) = self.objectives.as_ref() else { return false };
        if o.outcome.is_some() || self.game_over.is_some() {
            return false;
        }
        if !o.armed {
            let started = self.mulligan.is_none() && (self.turn > 1 || self.passes > 0 || !matches!(self.step, crate::state::Step::Untap | crate::state::Step::Upkeep));
            if !started {
                return false;
            }
            if let Some(o) = self.objectives.as_mut() {
                o.armed = true;
            }
        }
        let Some(o) = self.objectives.as_ref() else { return false };
        let you = PlayerId(o.player);
        let lost = o.lose.iter().position(|goal| o.holds(self, goal));
        let won = if lost.is_some() || o.win.is_empty() {
            None
        } else if o.win_all {
            o.win.iter().all(|goal| o.holds(self, goal)).then_some(0)
        } else {
            o.win.iter().position(|goal| o.holds(self, goal))
        };
        let (outcome, losers) = match (lost, won) {
            (Some(i), _) => (Outcome::Lost(i), vec![you]),
            (None, Some(i)) => (Outcome::Won(i), self.opponents(you)),
            (None, None) => return false,
        };
        if let Some(o) = self.objectives.as_mut() {
            o.outcome = Some(outcome);
        }
        for p in losers {
            self.lose(p);
        }
        true
    }

    /// 一局要结束了（crate::sba 的 lose）：赢家里有关卡主角时再过一遍 require／only_goals，不过就改判主角输。
    pub(crate) fn objectives_gate(&mut self, winners: Vec<PlayerId>) -> Vec<PlayerId> {
        let Some(o) = self.objectives.as_ref() else { return winners };
        let you = PlayerId(o.player);
        if !winners.contains(&you) {
            return winners;
        }
        let failed = match o.unmet(self) {
            Some(i) => Outcome::Unmet(i),
            None if o.only_goals && !matches!(o.outcome, Some(Outcome::Won(_))) => Outcome::NotByGoal,
            None => return winners,
        };
        if let Some(o) = self.objectives.as_mut() {
            o.outcome = Some(failed);
        }
        self.player_mut(you).lost = true;
        // 对手这时已经输了（opponents 只数还在场的），这里按座位取
        self.players.iter().map(|p| p.id).filter(|&p| p != you && !self.same_team(you, p)).collect()
    }
}

fn number(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64))
}

fn count(v: Option<&Value>) -> Option<u32> {
    match v {
        None => Some(1),
        Some(v) => number(v).filter(|&n| (1..=1000).contains(&n)).map(|n| n as u32),
    }
}

/// 一条目标：`{ "control": … }`、`{ "life": { "atLeast": 30 } }`、`{ "turn": 8 }`……只许写一个键
fn parse_goal(item: &Value) -> Option<Goal> {
    let map = item.as_object()?;
    if map.len() != 1 {
        return None;
    }
    let (key, v) = map.iter().next()?;
    let side = |opponent: bool| if opponent { Side::Opponent } else { Side::You };
    Some(match key.as_str() {
        "control" | "opponentControls" => {
            let side = side(key == "opponentControls");
            match v {
                Value::String(card) if !card.trim().is_empty() => Goal::Control { side, card: Some(card.trim().to_string()), card_type: None, count: 1, at_most: None },
                Value::Object(m) => {
                    let card = match m.get("card") {
                        None => None,
                        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
                        Some(_) => return None,
                    };
                    let card_type = match m.get("type") {
                        None => None,
                        Some(Value::String(s)) => Some(Kind::from_key(s)?),
                        Some(_) => return None,
                    };
                    if m.keys().any(|k| !matches!(k.as_str(), "card" | "type" | "count" | "atMost")) {
                        return None;
                    }
                    let at_most = match m.get("atMost") {
                        None => None,
                        Some(v) => Some(number(v).filter(|&n| (0..=1000).contains(&n))? as u32),
                    };
                    // 只写了 atMost：下限是 0（「最多 N 个」）
                    let count = match (m.get("count"), at_most) {
                        (None, Some(_)) => 0,
                        (c, _) => count(c)?,
                    };
                    if at_most.is_some_and(|most| most < count) {
                        return None;
                    }
                    Goal::Control { side, card, card_type, count, at_most }
                }
                _ => return None,
            }
        }
        "cast" | "opponentCasts" => Goal::Cast { side: side(key == "opponentCasts"), card: v.as_str().map(str::trim).filter(|s| !s.is_empty())?.to_string() },
        "life" | "opponentLife" => {
            let m = v.as_object()?;
            let mut at_least = None;
            let mut at_most = None;
            for (k, n) in m {
                let n = i32::try_from(number(n)?).ok()?;
                match k.as_str() {
                    "atLeast" => at_least = Some(n),
                    "above" => at_least = Some(n.checked_add(1)?),
                    "atMost" => at_most = Some(n),
                    "below" => at_most = Some(n.checked_sub(1)?),
                    _ => return None,
                }
            }
            if at_least.is_none() && at_most.is_none() {
                return None;
            }
            Goal::Life { side: side(key == "opponentLife"), at_least, at_most }
        }
        // survive：「撑过第 N 回合」，和 turn 一回事
        "turn" | "survive" => Goal::AfterTurn { turn: number(v).filter(|&n| (1..=1000).contains(&n))? as u32 },
        "yourTurns" => Goal::YourTurns { turns: number(v).filter(|&n| (1..=500).contains(&n))? as u32 },
        _ => return None,
    })
}

#[cfg(test)]
#[path = "objectives_tests.rs"]
mod tests;
