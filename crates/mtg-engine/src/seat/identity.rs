//! 身份局（社区玩法 Treachery）：开局每人暗发一个身份，主公、忠臣、反贼、内奸。主公亮明、先开始；
//! 其余人身份暗着，随时可以亮出（特殊动作，不用堆叠）；出局时身份自动翻开。
//!
//! 阵营只管胜负，不管规则上的敌我：同阵营的人照样是对手（不分队、不共用回合，「每位对手」照算），
//! 所以这里不碰 `seat.teams`。胜负：
//! - 主公方（主公＋忠臣）：反贼与内奸全部出局；
//! - 反贼：主公出局时还有反贼在场；
//! - 内奸：最后只剩他一个。
//!
//! 同阵营一起赢，已经出局的队友也算赢。第一阶段只有身份、没有身份牌异能。

use std::sync::{Arc, OnceLock};

use serde::Serialize;

use crate::card::{CardDef, Cost};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, Zone};

/// 身份牌（类别里有 Identity）：待在命令区，面朝上时异能起作用。
pub fn is_identity(def: &CardDef) -> bool {
    def.types.has_subtype("Identity")
}

/// 暗着的身份牌：没有名字、没有异能（拥有者看得到真身，见 `Obj::card`）。
fn veiled_def() -> Arc<CardDef> {
    static DEF: OnceLock<Arc<CardDef>> = OnceLock::new();
    DEF.get_or_init(|| Arc::new(CardDef::parse_face("Name:
ManaCost:no cost
Types:Identity").expect("固定写法"))).clone()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    /// 主公
    Leader,
    /// 忠臣
    Guardian,
    /// 反贼
    Assassin,
    /// 内奸
    Traitor,
}

impl Role {
    pub fn key(self) -> &'static str {
        match self {
            Role::Leader => "leader",
            Role::Guardian => "guardian",
            Role::Assassin => "assassin",
            Role::Traitor => "traitor",
        }
    }

    pub fn zh(self) -> &'static str {
        match self {
            Role::Leader => "主公",
            Role::Guardian => "忠臣",
            Role::Assassin => "反贼",
            Role::Traitor => "内奸",
        }
    }
}

/// 几个人打时的身份配置（Treachery 官方表）：4 人 1 主 0 忠 2 反 1 内，5 人加一忠，6 人加一反，7 人再加一忠，8 人再加一内。
pub fn roles_for(seats: usize) -> Vec<Role> {
    let (g, a, t) = match seats {
        0..=4 => (0, 2, 1),
        5 => (1, 2, 1),
        6 => (1, 3, 1),
        7 => (2, 3, 1),
        _ => (2, 3, 2),
    };
    let mut out = vec![Role::Leader];
    out.extend(std::iter::repeat(Role::Guardian).take(g));
    out.extend(std::iter::repeat(Role::Assassin).take(a));
    out.extend(std::iter::repeat(Role::Traitor).take(t));
    out.truncate(seats.max(1));
    out
}

#[derive(Clone, Debug, Default)]
pub struct Identities {
    /// 第 i 位牌手的身份
    pub roles: Vec<Role>,
    /// 第 i 位牌手的身份是否已经亮出（主公开局就亮）
    pub unveiled: Vec<bool>,
    /// 各牌手对主公下过多少手（公开信息，AI 起疑用）：宣告进攻主公记 2、对主公造成的伤害按点数记
    pub hostility: Vec<i32>,
    /// 各座位的身份牌（命令区里的对象）；不带身份牌的身份局为空
    pub cards: Vec<Option<ObjectId>>,
    /// 卧底的条件：主公以外的牌手攻击过主公
    pub leader_attacked: bool,
    /// 卧底的条件：有非主公的身份翻开过（亮出或出局翻开）
    pub non_leader_revealed: bool,
    /// 状态动作一次判掉几个人时先不判胜负，等这一批都出局了再判（同时出局：主公和最后一个反贼一起倒，反贼不算「还在场」）
    pub(crate) batch: bool,
}

impl Game {
    /// 设成身份局：`roles[i]` 是第 i 位牌手的身份，正好一个主公。主公亮明，开局由他先开始。在 `start` 之前调。
    pub fn set_treachery(&mut self, roles: Vec<Role>) {
        let unveiled = roles.iter().map(|r| *r == Role::Leader).collect();
        let hostility = vec![0; roles.len()];
        self.seat.identity = Some(Box::new(Identities { roles, unveiled, hostility, ..Identities::default() }));
    }

    /// 发身份牌：`defs[i]` 是第 i 位牌手的身份牌（身份要和 [`Game::set_treachery`] 发的一致）。
    /// 主公的面朝上放进命令区，其余面朝下（只有拥有者看得到）。在 `set_treachery` 之后、`start` 之前调。
    pub fn set_identity_cards(&mut self, defs: Vec<Arc<CardDef>>) {
        let mut cards = Vec::new();
        for (i, def) in defs.into_iter().enumerate() {
            let p = PlayerId(i as u8);
            // 开局带的指示物（「人数个种子指示物」）
            let start = def.extra.start_counters.clone();
            let id = self.put_in_command(p, def);
            if let Some((kind, per)) = start {
                let n = self.players.len() as i32 / per as i32;
                if n > 0 {
                    self.add_counters(id, crate::card::CounterKind::parse(&kind), n);
                }
            }
            if self.identity_of(p) != Some(Role::Leader) {
                self.set_face(id, veiled_def());
                self.obj_mut(id).form.face_down = true;
            }
            cards.push(Some(id));
        }
        if let Some(idt) = self.seat.identity.as_mut() {
            idt.cards = cards;
        }
    }

    /// 这位牌手的身份牌（命令区里的对象）。
    pub fn identity_card(&self, p: PlayerId) -> Option<ObjectId> {
        self.seat.identity.as_ref()?.cards.get(p.index()).copied().flatten()
    }

    /// 暗着的身份牌的亮出费用（不是暗着的身份牌、或没有亮出费用的为空）。
    pub(crate) fn veiled_identity_cost(&self, source: ObjectId) -> Option<Cost> {
        let o = self.obj(source);
        if o.zone != Zone::Command || !o.form.face_down || !is_identity(&o.card) || self.identity_card(o.owner) != Some(source) {
            return None;
        }
        o.card.extra.unveil.clone()
    }

    /// 这位牌手现在能不能亮出自己的身份牌：不是卧底随时能；卧底要有主公以外的牌手攻击过主公，或有非主公的身份翻开过。
    pub(crate) fn unveil_timing_ok(&self, player: PlayerId) -> bool {
        let Some(id) = self.seat.identity.as_ref() else { return false };
        let undercover = self.identity_card(player).is_some_and(|c| self.obj(c).card.extra.undercover);
        !undercover || id.leader_attacked || id.non_leader_revealed
    }

    /// 自己暗着的身份牌是卡在「卧底」时机上（不是付不起）：界面拿它说清楚为什么亮不了。
    pub fn unveil_held_by_undercover(&self, player: PlayerId) -> bool {
        self.identity_card(player).is_some() && !self.identity_revealed(player) && !self.unveil_timing_ok(player)
    }

    /// 亮出身份牌（付完亮出费用之后的特殊动作）：翻成面朝上，发「亮出了」（「当此牌亮出时」由它触发）。
    pub(crate) fn turn_identity_up(&mut self, id: ObjectId) {
        let o = self.obj(id);
        if !o.form.face_down || !is_identity(&o.card) {
            return;
        }
        let (owner, card) = (o.owner, o.card.clone());
        self.set_face(id, card);
        self.obj_mut(id).form.face_down = false;
        self.refresh();
        let role = self.identity_of(owner);
        if let Some(idt) = self.seat.identity.as_mut() {
            if let Some(u) = idt.unveiled.get_mut(owner.index()) {
                *u = true;
            }
            if role != Some(Role::Leader) {
                idt.non_leader_revealed = true;
            }
        }
        if let Some(role) = role {
            self.emit(Event::IdentityUnveiled { player: owner, role, card: Some(id) });
        }
    }

    pub fn is_treachery(&self) -> bool {
        self.seat.identity.is_some()
    }

    /// 这位牌手的身份（真身份，上帝视角）。
    pub fn identity_of(&self, p: PlayerId) -> Option<Role> {
        self.seat.identity.as_ref()?.roles.get(p.index()).copied()
    }

    /// 主公是谁。
    pub fn treachery_leader(&self) -> Option<PlayerId> {
        let id = self.seat.identity.as_ref()?;
        id.roles.iter().position(|r| *r == Role::Leader).map(|i| PlayerId(i as u8))
    }

    /// 身份已经翻开：自己亮了、已经出局，或对局结束（结算时人人亮牌）。
    pub fn identity_revealed(&self, p: PlayerId) -> bool {
        self.seat.identity.as_ref().is_some_and(|id| id.unveiled.get(p.index()).copied().unwrap_or(false)) || self.player(p).lost || self.game_over.is_some()
    }

    /// `viewer` 看得到的 `p` 的身份：自己的、翻开了的；别人暗着的看不到。
    pub fn role_seen_by(&self, p: PlayerId, viewer: Option<PlayerId>) -> Option<Role> {
        let role = self.identity_of(p)?;
        (viewer == Some(p) || self.identity_revealed(p)).then_some(role)
    }

    /// 亮出身份（特殊动作，不用堆叠）：没出局、还暗着才行。
    pub fn unveil_identity(&mut self, p: PlayerId) -> Result<Vec<Event>, crate::decision::EngineError> {
        use crate::decision::EngineError;
        if self.game_over.is_some() {
            return Err(EngineError::GameOver);
        }
        if self.player(p).lost {
            return Err(EngineError::Illegal("已经出局".into()));
        }
        // 已经亮过的先报「已经亮出」（不然带身份牌的局里重复点会被说成「要付费用」）
        if self.identity_revealed(p) {
            return Err(EngineError::Illegal("身份已经亮出".into()));
        }
        if self.identity_card(p).is_some() {
            return Err(EngineError::Illegal("要付身份牌的亮出费用".into()));
        }
        let Some(id) = self.seat.identity.as_mut() else { return Err(EngineError::Illegal("不是身份局".into())) };
        match id.unveiled.get_mut(p.index()) {
            Some(u) if !*u => *u = true,
            Some(_) => return Err(EngineError::Illegal("身份已经亮出".into())),
            None => return Err(EngineError::Illegal("没有这个座位".into())),
        }
        let role = id.roles[p.index()];
        if role != Role::Leader {
            id.non_leader_revealed = true;
        }
        self.emit(Event::IdentityUnveiled { player: p, role, card: None });
        Ok(std::mem::take(&mut self.events))
    }

    /// 出局时翻开身份（主动亮过的不再发）。
    pub(crate) fn treachery_on_lost(&mut self, p: PlayerId) {
        let Some(id) = self.seat.identity.as_mut() else { return };
        if let Some(u) = id.unveiled.get_mut(p.index()) {
            if !*u {
                *u = true;
                let role = id.roles[p.index()];
                if role != Role::Leader {
                    id.non_leader_revealed = true;
                }
                // 出局翻开只是公开身份，不算亮出：不触发「当此牌亮出时」
                self.emit(Event::IdentityUnveiled { player: p, role, card: None });
            }
        }
    }

    /// 记下谁对主公下手（进攻主公、伤害主公）：大家都看得见，AI 拿来猜谁是反贼。
    pub(crate) fn treachery_observe(&mut self, ev: &Event) {
        let Some(leader) = self.treachery_leader() else { return };
        let mut add: Vec<(PlayerId, i32)> = Vec::new();
        match ev {
            Event::AttackersDeclared { attackers } => {
                let mut by: Vec<PlayerId> = attackers.iter().filter(|(_, t)| *t == crate::state::Target::Player(leader)).map(|(a, _)| self.obj(*a).controller).filter(|&p| p != leader).collect();
                if !by.is_empty() {
                    if let Some(id) = self.seat.identity.as_mut() {
                        id.leader_attacked = true;
                    }
                }
                by.sort();
                by.dedup();
                add.extend(by.into_iter().map(|p| (p, 2)));
            }
            Event::Damage { source, target: crate::state::Target::Player(p), amount, .. } if *p == leader && *amount > 0 => add.push((self.obj(*source).controller, *amount)),
            _ => {}
        }
        let Some(id) = self.seat.identity.as_mut() else { return };
        for (p, n) in add {
            if p != leader {
                if let Some(h) = id.hostility.get_mut(p.index()) {
                    *h += n;
                }
            }
        }
    }

    /// 这位牌手对主公下过多少手（公开信息）。
    pub fn leader_hostility(&self, p: PlayerId) -> i32 {
        self.seat.identity.as_ref().and_then(|id| id.hostility.get(p.index()).copied()).unwrap_or(0)
    }

    /// AI 的敌我（只按 `me` 知道的算，不偷看）：主公与亮明的忠臣互为友方，亮明的反贼之间互为友方；
    /// 内奸谁都不认，暗着的人一律当敌人。不是身份局就照规则上的对手算。
    pub fn ai_hostile(&self, me: PlayerId, p: PlayerId) -> bool {
        if me == p {
            return false;
        }
        let (Some(mine), true) = (self.identity_of(me), self.is_treachery()) else { return self.is_opponent(me, p) };
        let Some(theirs) = self.role_seen_by(p, Some(me)) else { return true };
        let side = |r: Role| match r {
            Role::Leader | Role::Guardian => 0,
            Role::Assassin => 1,
            Role::Traitor => 2,
        };
        mine == Role::Traitor || side(mine) != side(theirs)
    }

    /// 一批人同时出局：开始与结束（状态动作那一批）。
    pub(crate) fn treachery_batch(&mut self, on: bool) {
        if let Some(id) = self.seat.identity.as_mut() {
            id.batch = on;
        }
    }

    pub(crate) fn treachery_batching(&self) -> bool {
        self.seat.identity.as_ref().is_some_and(|id| id.batch)
    }

    /// 身份局的胜负：对局结束返回赢家（可能含已出局的同阵营队友；没人赢是空表）；还没完返回 None。
    pub(crate) fn treachery_winners(&self) -> Option<Vec<PlayerId>> {
        let id = self.seat.identity.as_ref()?;
        let seats: Vec<PlayerId> = (0..id.roles.len()).map(|i| PlayerId(i as u8)).collect();
        let alive = self.alive();
        let role = |p: PlayerId| id.roles[p.index()];
        let alive_with = |r: Role| alive.iter().filter(|&&p| role(p) == r).count();
        let all_with = |rs: &[Role]| seats.iter().copied().filter(|&p| rs.contains(&role(p))).collect::<Vec<_>>();
        if alive.is_empty() {
            return Some(vec![]);
        }
        let leader_alive = alive_with(Role::Leader) > 0;
        if leader_alive {
            // 反贼与内奸都出局：主公方赢
            if alive_with(Role::Assassin) == 0 && alive_with(Role::Traitor) == 0 {
                return Some(all_with(&[Role::Leader, Role::Guardian]));
            }
            return None;
        }
        // 主公倒了：还有反贼在场就是反贼赢
        if alive_with(Role::Assassin) > 0 {
            return Some(all_with(&[Role::Assassin]));
        }
        // 只剩一个内奸：内奸赢
        if alive.len() == 1 && role(alive[0]) == Role::Traitor {
            return Some(alive);
        }
        // 剩下的没有内奸（只剩忠臣）：谁也赢不了
        if alive_with(Role::Traitor) == 0 {
            return Some(vec![]);
        }
        None
    }
}
