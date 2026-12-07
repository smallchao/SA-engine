//! 队伍（双头巨人，810）：队友不是对手；同队共用回合、生命与毒性指示物；一人输全队输。
//!
//! 共用回合的做法：`Game.active` 仍是一位（队长），「是不是你的回合」一律问 [`Game::is_turn_of`]：
//! 队友也算。重置、抓牌、清除步骤与宣告进攻按队伍里的人逐个做；阻挡时防守队伍谁都能挡攻击本队的生物。
//! 共用生命：谁的生命变了，同样的量记到队友身上（伤害、失去、得到生命都是个人的事，结果算进全队，810.9）。

use crate::events::Event;
use crate::ids::PlayerId;
use crate::state::Game;

impl Game {
    /// 设队伍：`teams[i]` 是第 i 位牌手所在队伍的编号。在 `start` 之前调。
    pub fn set_teams(&mut self, teams: Vec<u8>) {
        self.seat.teams = teams;
    }

    /// 分队、但同队各输各的（冒险的二打一：你和 AI 队友一队打一个首领）
    pub fn set_allied_teams(&mut self, teams: Vec<u8>) {
        self.seat.teams = teams;
        self.seat.separate_losses = true;
    }

    /// 双头巨人：按座位两两一队（0、1 一队，2、3 一队……），全队 30 点共用生命、15 个毒性指示物判负。
    pub fn set_two_headed_giant(&mut self) {
        let n = self.players.len();
        self.seat.teams = (0..n).map(|i| (i / 2) as u8).collect();
        self.seat.shared_life = true;
        for p in &mut self.players {
            p.life = 30;
        }
    }

    pub fn team_of(&self, p: PlayerId) -> Option<u8> {
        self.seat.teams.get(p.index()).copied()
    }

    /// 同一队（自己跟自己也算）。没设队伍时只有自己。
    pub fn same_team(&self, a: PlayerId, b: PlayerId) -> bool {
        a == b || matches!((self.team_of(a), self.team_of(b)), (Some(x), Some(y)) if x == y)
    }

    pub fn is_opponent(&self, a: PlayerId, b: PlayerId) -> bool {
        !self.same_team(a, b)
    }

    /// 「<名单>的对手」（`Player.OpponentOf <名单>`）：`q` 是名单上每一位的对手才算（Forge PlayerProperty 同此）。
    /// 名单只有一人时与「任一位」相同；多人局、双头巨人里名单两人时有区别。名单为空：谁都不是（没有可对立的牌手）。
    pub(crate) fn opponent_of_each(&self, of: &[PlayerId], q: PlayerId) -> bool {
        !of.is_empty() && of.iter().all(|&o| self.is_opponent(o, q))
    }

    /// 还在对局里的队友（不含自己）。
    pub fn teammates(&self, p: PlayerId) -> Vec<PlayerId> {
        self.alive().into_iter().filter(|&q| q != p && self.same_team(p, q)).collect()
    }

    /// 现在是不是他的回合：主动牌手，或主动牌手的队友（810.6）。
    pub fn is_turn_of(&self, p: PlayerId) -> bool {
        self.same_team(p, self.active)
    }

    /// 这个回合的主动方：主动牌手在前，然后是他的队友。
    pub fn turn_team(&self) -> Vec<PlayerId> {
        let mut out = vec![self.active];
        out.extend(self.teammates(self.active));
        out
    }

    /// 轮到下一个回合时跳过队友：下一个回合是下一队的（810.6）。额外回合不跳。
    pub(crate) fn team_next_turn(&self, prev: PlayerId, next: PlayerId) -> PlayerId {
        if self.seat.teams.is_empty() || next == prev || !self.same_team(prev, next) {
            return next;
        }
        let mut p = next;
        for _ in 0..self.players.len() {
            p = self.next_alive_after(p);
            if !self.same_team(prev, p) {
                return p;
            }
        }
        next
    }

    /// 先手的那一方第一回合不抓牌（103.8a；双头巨人是先手的整队，103.8b）。
    pub(crate) fn skips_first_draw(&self, p: PlayerId) -> bool {
        if self.turn != 1 {
            return false;
        }
        let teams: Vec<u8> = {
            let mut t: Vec<u8> = self.seat.teams.clone();
            t.sort();
            t.dedup();
            t
        };
        if !self.seat.teams.is_empty() && teams.len() == 2 {
            return self.same_team(p, self.first_player);
        }
        p == self.first_player && self.players.len() == 2
    }

    /// 毒性判负的门槛：双头巨人全队 15 个（810.10），其余 10 个。
    pub(crate) fn poison_limit(&self) -> i32 {
        if self.seat.shared_life {
            15
        } else {
            10
        }
    }

    /// 同队的共用生命与毒性：谁的变了，队友跟着变（不另发事件，触发只看本人）。
    pub(crate) fn team_observe(&mut self, ev: &Event) {
        if !self.seat.shared_life {
            return;
        }
        match ev {
            Event::LifeChanged { player, delta, .. } => {
                for m in self.teammates(*player) {
                    self.player_mut(m).life += delta;
                }
            }
            Event::PlayerCountersAdded { player, kind, amount } if *kind == crate::card::CounterKind::Named("POISON".into()) => {
                for m in self.teammates(*player) {
                    let e = self.player_mut(m).counters.entry(kind.clone()).or_insert(0);
                    *e = e.saturating_add(*amount);
                }
            }
            _ => {}
        }
    }

    /// 一人输了全队都输（810.8a）。
    pub(crate) fn team_loses_with(&mut self, p: PlayerId) {
        for m in self.teammates(p) {
            self.player_mut(m).lost = true;
            self.emit(Event::PlayerLost { player: m });
        }
    }

    /// 这位牌手能宣告进攻的生物：他操控的、未横置、没有召唤失调、没被禁止攻击的。
    pub(crate) fn attack_candidates_of(&self, p: PlayerId) -> Vec<crate::ids::ObjectId> {
        // 一个防御对象都攻击不了的（「不能攻击你」而对手只有你）不列：列出来的就得能攻
        let defenders = self.attack_defenders(p);
        self.attack_candidates().into_iter().filter(|&c| self.obj(c).controller == p && defenders.iter().any(|&d| self.can_attack(c, d))).collect()
    }

    /// 宣告进攻步骤开始：队伍回合里按队长、队友的顺序各宣告自己的生物。没人能攻击返回 None。
    pub(crate) fn first_attack_decision(&mut self) -> Option<crate::decision::Decision> {
        let queue: Vec<PlayerId> = self.turn_team().into_iter().filter(|&p| !self.attack_candidates_of(p).is_empty()).collect();
        self.seat.attack_so_far.clear();
        // 队友同时宣告（crate::simul）：合起来才算这次进攻
        if queue.len() >= 2 {
            let questions: Vec<crate::decision::Decision> = queue.iter().map(|&p| self.attack_decision(p)).collect();
            if self.open_batch(crate::simul::BatchKind::TeamAttack, questions) {
                return Some(crate::decision::Decision::Priority { player: self.active });
            }
        }
        let (&first, rest) = queue.split_first()?;
        self.seat.attack_queue = rest.to_vec();
        Some(self.attack_decision(first))
    }

    fn attack_decision(&self, p: PlayerId) -> crate::decision::Decision {
        crate::decision::Decision::DeclareAttackers { player: p, candidates: self.attack_candidates_of(p), defenders: self.attack_defenders(p) }
    }

    /// 一位宣告完：还有队友要宣告就先记下、问下一位（返回 true）；否则把全队的进攻合起来。
    pub(crate) fn team_attack_step(&mut self, attackers: &mut Vec<(crate::ids::ObjectId, crate::state::Target)>) -> bool {
        if self.seat.attack_queue.is_empty() {
            let mut all = std::mem::take(&mut self.seat.attack_so_far);
            all.append(attackers);
            *attackers = all;
            return false;
        }
        self.seat.attack_so_far.append(attackers);
        let next = self.seat.attack_queue.remove(0);
        self.awaiting = Some(self.attack_decision(next));
        true
    }

    /// 「某牌手进攻」要看这批进攻者是谁宣告的：队伍回合里按操控者分开，宣告了的队友才算进攻、队长没派也不算（810.6）。
    /// 非队伍局只有主动牌手一份；`by_player` 为假（触发没限定进攻牌手）也是整批一份。
    pub(crate) fn attack_groups(&self, attackers: &[(crate::ids::ObjectId, crate::state::Target)], by_player: bool) -> Vec<(PlayerId, Vec<(crate::ids::ObjectId, crate::state::Target)>)> {
        if !by_player || self.seat.teams.is_empty() {
            return vec![(self.active, attackers.to_vec())];
        }
        let mut out: Vec<(PlayerId, Vec<(crate::ids::ObjectId, crate::state::Target)>)> = Vec::new();
        for &(a, d) in attackers {
            let ctl = self.obj(a).controller;
            match out.iter_mut().find(|(p, _)| *p == ctl) {
                Some((_, v)) => v.push((a, d)),
                None => out.push((ctl, vec![(a, d)])),
            }
        }
        out
    }

    /// 只剩一队（或一人）时的赢家；对局还没完返回 None。
    pub(crate) fn winners_if_over(&self) -> Option<Vec<PlayerId>> {
        // 身份局按阵营判（crate::seat::identity）
        if self.is_treachery() {
            return self.treachery_winners();
        }
        let alive = self.alive();
        match alive.first() {
            None => Some(vec![]),
            Some(&a) if alive.iter().all(|&q| self.same_team(a, q)) => Some(alive),
            _ => None,
        }
    }
}
