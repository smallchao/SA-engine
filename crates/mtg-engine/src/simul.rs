//! 同时询问：规则里「同时」做的决定（队友各自宣告进攻 810、各防御牌手宣告阻挡 509、
//! 队友各自弃牌 514），一次发给所有该答的人，收齐了再一起生效。
//! 起手调度不在这里：103.5 要求先手先宣告、其余按座次宣告且公开（见 interact.rs 的 MulliganState）。
//!
//! 做法：局面上挂一个 [`Batch`]，里面是每人一个问题。每收到一个回答只做合法性检查、先存着，谁先答都一样；
//! 全部收齐才按固定顺序（问题的排列顺序）一起生效，所以结果只取决于大家答了什么，和谁先答、什么时候答无关
//! （确定性）。别人答了什么，到生效之前没有任何人看得到（隐藏信息）。
//!
//! 对外：
//! - [`Game::pending_all`]：现在还没答的全部问题，各给不同的人。联机房主给每位真人各发一条，不用一个个等。
//! - [`Game::pending`]（老接口）：返回其中排最前的一个，所以一个个问的老调用方照旧能用，只是不再有「谁先答」的差别。
//! - [`Game::submit`]：照常带上提交者；批里没答的人才收，答过的再答算「不该你」。
//!
//! 被操控的回合（Mindslaver）、替代效果要中途问人这些少见情形不开批，退回一个个问。

use std::collections::BTreeMap;

use crate::decision::{check_answer, Action, Decision, EngineError};
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, Target};

/// 一批同时询问是为了什么（决定收齐之后怎么生效）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchKind {
    /// 队友各自宣告进攻
    TeamAttack,
    /// 各防御牌手各自宣告阻挡
    Blocks,
    /// 清除步骤各人弃到手牌上限
    CleanupDiscard,
    /// 结算中「每位牌手各自选」（各弃一张、各牺牲一个、各选一项）：收齐后让结算中的那个节点重新走一遍，它从 `simul_answers` 取回答
    Resolution,
}

/// 结算中「每位牌手各自选」收到的回答，或还要等谁。
pub(crate) enum Gathered {
    /// 全收齐了（按问题的顺序，一人一个）
    Ready(BTreeMap<PlayerId, Action>),
    /// 还要等：交回结算（同时问了一批，或一个个问下一位）
    Wait(crate::resolve::NodeResult),
}

/// 一批同时询问：每人一个问题，答案先存着。
#[derive(Clone, Debug)]
pub struct Batch {
    pub kind: BatchKind,
    /// 全部问题，按生效顺序排
    pub questions: Vec<Decision>,
    pub answers: BTreeMap<PlayerId, Action>,
}

impl Batch {
    fn unanswered(&self) -> Vec<Decision> {
        self.questions.iter().filter(|d| d.player().is_some_and(|p| !self.answers.contains_key(&p))).cloned().collect()
    }
}

impl Game {
    /// 现在还没答的全部问题。没有同时询问时就是 `[pending()]`。
    pub fn pending_all(&self) -> Vec<Decision> {
        match &self.batch {
            Some(b) if self.mid_question().is_none() && self.game_over.is_none() => b.unanswered().into_iter().map(|d| self.for_decider(d)).collect(),
            _ => vec![self.pending()],
        }
    }

    /// 在这个问题上开一批同时询问。一个人以下、有人在操控别人的回合时不开（返回 false，由调用方一个个问）。
    pub(crate) fn open_batch(&mut self, kind: BatchKind, questions: Vec<Decision>) -> bool {
        if questions.len() < 2 || self.seat.controlling.is_some() || self.batch.is_some() {
            return false;
        }
        // 摆出来给他挑、给他排的牌：问的时候他就看到了（run() 对单个问题也这样做）
        for q in &questions {
            self.knowledge_on_answer(q);
        }
        self.batch = Some(Batch { kind, questions, answers: BTreeMap::new() });
        self.awaiting = None;
        true
    }

    /// 同时询问里排最前的没答的那个（`pending_raw` 用）。
    pub(crate) fn batch_first(&self) -> Option<Decision> {
        self.batch.as_ref().and_then(|b| b.unanswered().into_iter().next())
    }

    /// 同时询问里收一个回答：只查合法、先存着；收齐了就一起生效。
    pub(crate) fn batch_apply(&mut self, player: PlayerId, action: Action) -> Result<(), EngineError> {
        let (kind, question) = {
            let b = self.batch.as_ref().ok_or(EngineError::NotYourDecision)?;
            let q = b.unanswered().into_iter().find(|d| d.player() == Some(player)).ok_or(EngineError::NotYourDecision)?;
            (b.kind, q)
        };
        self.check_batch_answer(kind, player, &question, &action)?;
        let done = {
            let b = self.batch.as_mut().expect("有批");
            b.answers.insert(player, action);
            b.unanswered().is_empty()
        };
        if done {
            self.batch_complete();
        }
        Ok(())
    }

    /// 回答合不合法（不改局面）。别人的回答看不到，所以只查他自己那一部分；合起来才会出现的限制在生效时兜底。
    fn check_batch_answer(&self, kind: BatchKind, player: PlayerId, q: &Decision, a: &Action) -> Result<(), EngineError> {
        match (kind, q, a) {
            (BatchKind::TeamAttack, Decision::DeclareAttackers { candidates, defenders, .. }, Action::DeclareAttackers { attackers }) => {
                let mut seen = Vec::new();
                for (c, d) in attackers {
                    if !candidates.contains(c) || !defenders.contains(d) || seen.contains(c) || !self.can_attack(*c, *d) {
                        return Err(EngineError::Illegal(format!("{c:?} 不能攻击 {d:?}")));
                    }
                    seen.push(*c);
                }
                Ok(())
            }
            (BatchKind::Blocks, Decision::DeclareBlockers { candidates, attackers, .. }, Action::DeclareBlockers { blocks }) => self.blocks_ok(player, candidates, attackers, blocks),
            (_, q, a) => check_answer(q, a),
        }
    }

    /// 收齐了：按问题的排列顺序一起生效。
    fn batch_complete(&mut self) {
        let Some(b) = self.batch.take() else { return };
        let ordered: Vec<(PlayerId, Decision, Action)> = b
            .questions
            .iter()
            .filter_map(|q| {
                let p = q.player()?;
                Some((p, q.clone(), b.answers.get(&p)?.clone()))
            })
            .collect();
        match b.kind {
            BatchKind::TeamAttack => self.team_attack_complete(ordered),
            BatchKind::Blocks => {
                let answers: BTreeMap<PlayerId, Vec<(ObjectId, ObjectId)>> = ordered
                    .into_iter()
                    .filter_map(|(p, _, a)| if let Action::DeclareBlockers { blocks } = a { Some((p, blocks)) } else { None })
                    .collect();
                if let Some(c) = self.combat.as_mut() {
                    c.prefilled_blocks = answers;
                }
                self.ask_next_defender();
            }
            BatchKind::Resolution => {
                self.simul_answers = ordered.into_iter().map(|(p, _, a)| (p, a)).collect();
                if self.continue_resolution(None).is_err() {
                    self.resolving = None;
                    self.tail.peek_subjects.clear();
                }
            }
            BatchKind::CleanupDiscard => {
                for (p, _, a) in ordered {
                    if let Action::PickCards { cards } = a {
                        for c in cards {
                            self.discard_card(p, c);
                        }
                    }
                }
                self.begin_cleanup();
            }
        }
    }

    /// 队友的进攻都收齐了：合起来宣告。合起来才违反的限制（「不能单独攻击」）去掉违规的，不退回。
    fn team_attack_complete(&mut self, ordered: Vec<(PlayerId, Decision, Action)>) {
        let mut candidates: Vec<ObjectId> = Vec::new();
        let mut defenders: Vec<Target> = Vec::new();
        let mut wanted: Vec<(ObjectId, Target)> = Vec::new();
        for (_, q, a) in ordered {
            if let (Decision::DeclareAttackers { candidates: c, defenders: d, .. }, Action::DeclareAttackers { attackers }) = (q, a) {
                candidates.extend(c);
                for x in d {
                    if !defenders.contains(&x) {
                        defenders.push(x);
                    }
                }
                wanted.extend(attackers);
            }
        }
        self.seat.attack_queue.clear();
        self.seat.attack_so_far.clear();
        let attackers = if self.check_attackers(&candidates, &defenders, &wanted).is_ok() { wanted } else { self.legal_attack(&candidates, &defenders, &wanted) };
        // 合法性已查过；declare_attackers 里还会再查一遍同一个判断
        if self.declare_attackers(&candidates, &defenders, attackers).is_err() {
            let safe = self.legal_attack(&candidates, &defenders, &[]);
            let _ = self.declare_attackers(&candidates, &defenders, safe);
        }
    }
}

impl Game {
    /// 结算中几位牌手各自独立做选择（各弃一张、各牺牲一个）：把这些问题一次问出去，收齐了再交回全部回答。
    ///
    /// 节点这样用：算好每位要问的 `questions`，调 `gather_answers(questions, answer)`；
    /// 返回 `Wait(r)` 就把 `r` 原样交回结算；返回 `Ready(map)` 就按牌手取回答、一起生效。
    /// 不能同时问（被操控的回合、中途要停下来的当场执行）时退回一个个问：每答一个，节点重进一次，这里记下它、再问下一位。
    pub(crate) fn gather_answers(&mut self, questions: Vec<Decision>, answer: Option<Action>) -> Result<Gathered, EngineError> {
        // 一个个问时的回答：记给当时排最前没答的那位
        if let Some(a) = answer {
            let first = questions.iter().find(|q| q.player().is_some_and(|p| !self.simul_answers.contains_key(&p))).cloned();
            let Some(q) = first else { return Err(EngineError::Illegal("没有要回答的问题".into())) };
            check_answer(&q, &a)?;
            if let Some(p) = q.player() {
                self.simul_answers.insert(p, a);
            }
        }
        let todo: Vec<Decision> = questions.iter().filter(|q| q.player().is_some_and(|p| !self.simul_answers.contains_key(&p))).cloned().collect();
        if todo.is_empty() {
            let mut out = BTreeMap::new();
            for q in &questions {
                if let Some(p) = q.player() {
                    if let Some(a) = self.simul_answers.remove(&p) {
                        out.insert(p, a);
                    }
                }
            }
            self.simul_answers.clear();
            return Ok(Gathered::Ready(out));
        }
        let can_batch = self.resolving.is_some() && !self.mid_inline() && self.mid_question().is_none();
        if todo.len() >= 2 && can_batch && self.open_batch(BatchKind::Resolution, todo.clone()) {
            return Ok(Gathered::Wait(crate::resolve::NodeResult::Waiting));
        }
        Ok(Gathered::Wait(crate::resolve::NodeResult::Need(todo[0].clone())))
    }
}
