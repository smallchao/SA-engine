//! 子游戏（715，Shahrazad）与重开对局（727，Karn Liberated）。
//!
//! 引擎是纯状态机：子游戏就是另一局 `Game`。开始时把外层整局换下来存进子游戏的 `flow3.outer`，
//! 之后所有提问、合法动作、视图都自然是子游戏的；子游戏分出胜负就换回外层，把结果交给还停在
//! 「子游戏」那个节点上的结算接着走。交互仍然只有那十一种模式：子游戏里问的就是普通的问题。
//! 换局发生在 `run()` 每一轮的开头（结算里只登记），免得在结算的调用栈里把局面整个换掉。

use std::sync::Arc;

use crate::card::CardDef;
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, Zone};

/// 等着开始的子游戏／重开。
#[derive(Clone, Debug)]
pub(crate) enum GameSwitch {
    Subgame { first: PlayerId, life: i32 },
    Restart { first: PlayerId, keep: Vec<ObjectId> },
}

impl Game {
    /// `run()` 每一轮开头调：有要开的子游戏／重开就开，子游戏结束就回到外层。换了局返回 true。
    pub(crate) fn flow3_game_switch(&mut self) -> bool {
        if let Some(sw) = self.flow3.switch.take() {
            match sw {
                GameSwitch::Subgame { first, life } => self.enter_subgame(first, life),
                GameSwitch::Restart { first, keep } => self.restart_game(first, keep),
            }
            return true;
        }
        if self.game_over.is_some() && self.flow3.outer.is_some() {
            let winners = self.game_over.clone().unwrap_or_default();
            let events = std::mem::take(&mut self.events);
            let outer = self.flow3.outer.take().expect("有外层");
            *self = *outer;
            self.events.extend(events);
            // 子游戏里的牌都回到各自主游戏的牌库，洗牌（715.4）：主游戏里它们本来就还在牌库
            for p in 0..self.players.len() {
                self.shuffle_library(PlayerId(p as u8));
            }
            self.flow3.sub_result = Some(winners);
            self.awaiting = None;
            return true;
        }
        false
    }

    /// 新开一局的底子：同样的牌手数、名字索引，随机种子从本局随机数取。
    fn fresh_game(&mut self) -> Game {
        let seed = self.rng.below(1 << 62);
        let mut g = Game::new(self.players.len(), seed);
        g.name_index = self.name_index.clone();
        g.card_library = self.card_library.clone();
        for p in &self.players {
            g.player_mut(p.id).lost = p.lost;
        }
        g
    }

    fn enter_subgame(&mut self, first: PlayerId, life: i32) {
        self.awaiting = None;
        let mut sub = self.fresh_game();
        // 以各自的牌库当套牌（715.2）
        for p in 0..self.players.len() {
            let pid = PlayerId(p as u8);
            sub.player_mut(pid).life = life;
            let lib: Vec<Arc<CardDef>> = self.player(pid).library.iter().map(|&c| self.obj(c).card.clone()).collect();
            for def in lib {
                sub.create_card(pid, def, Zone::Library);
            }
        }
        let events = std::mem::take(&mut self.events);
        let outer = std::mem::replace(self, sub);
        self.flow3.outer = Some(Box::new(outer));
        let first = if self.player(first).lost { self.next_alive_after(first) } else { first };
        let evs = self.start(first, 7);
        self.events = events;
        self.events.extend(evs);
    }

    /// 重开对局（727）：所有牌回到拥有者的牌库重新开始；留在放逐区的那些之后在起动者操控下进战场。
    /// 衍生物与效果都没了；外层（若在子游戏里）照旧保留。
    fn restart_game(&mut self, first: PlayerId, keep: Vec<ObjectId>) {
        self.awaiting = None;
        let mut g = self.fresh_game();
        g.flow3.outer = self.flow3.outer.take();
        let commanders: Vec<(PlayerId, ObjectId)> = self.seat.commanders.clone();
        // 指挥官现在的那个对象（换过区就跟着编号走）
        let current = |g0: &Game, root: ObjectId| {
            let mut cur = root;
            while let Some(n) = g0.obj(cur).moved_to {
                cur = n;
            }
            cur
        };
        // 以它放逐的牌里有指挥官（拥有者没把它挪回命令区）：照牌面进战场、仍是指挥官，命令区里不再另放一份
        let kept: Vec<(PlayerId, Arc<CardDef>, bool)> = keep.iter().map(|&c| (self.obj(c).owner, self.obj(c).card.clone(), self.is_commander(c))).collect();
        // 对局设定照旧（赛制、队伍、双头巨人共用生命、起始生命、先锋的手牌修正）；
        // 指挥官回到命令区重新算（税清零），先锋化身留在命令区
        g.seat.rules = self.seat.rules.clone();
        g.seat.free_mulligans = self.seat.free_mulligans;
        g.seat.smooth_opening_hands = self.seat.smooth_opening_hands;
        g.seat.teams = self.seat.teams.clone();
        g.seat.shared_life = self.seat.shared_life;
        g.seat.hand_mod = self.seat.hand_mod.clone();
        for (&pid, &life) in &self.seat.starting_life {
            g.player_mut(pid).life = life;
        }
        let is_cmd = |g0: &Game, c: ObjectId| g0.is_commander(c);
        let vanguards: Vec<ObjectId> = self.seat_sources();
        for (owner, root) in &commanders {
            let cur = current(self, *root);
            if keep.contains(&cur) {
                continue;
            }
            let sub_root = g.add_commander(*owner, self.obj(cur).card.clone());
            // 开局前选的颜色跟着进子游戏，不重问
            if let Some(&col) = self.seat.commander_colors.get(root) {
                g.seat.commander_colors.insert(sub_root, col);
            }
        }
        for &v in &vanguards {
            g.put_in_command(self.obj(v).owner, self.obj(v).card.clone());
        }
        for p in 0..self.players.len() {
            let pid = PlayerId(p as u8);
            let pl = self.player(pid);
            let mut owned: Vec<ObjectId> = Vec::new();
            owned.extend(pl.library.iter().copied());
            owned.extend(pl.hand.iter().copied());
            owned.extend(pl.graveyard.iter().copied());
            owned.extend(pl.exile.iter().copied().filter(|c| !keep.contains(c)));
            owned.extend(self.battlefield.iter().copied().filter(|&c| self.obj(c).owner == pid && !self.obj(c).token));
            owned.extend(self.stack.iter().filter_map(|s| s.card).filter(|&c| self.obj(c).owner == pid && !self.obj(c).token));
            owned.extend(self.mem.command.iter().copied().filter(|&c| self.obj(c).owner == pid && !self.mem.effects.contains_key(&c)));
            for c in owned.into_iter().filter(|&c| !is_cmd(self, c) && !vanguards.contains(&c)) {
                g.create_card(pid, self.obj(c).card.clone(), Zone::Library);
            }
            // 备牌区原样带过去
            for &c in &self.player(pid).sideboard {
                g.create_card(pid, self.obj(c).card.clone(), Zone::Sideboard);
            }
        }
        let events = std::mem::take(&mut self.events);
        *self = g;
        for (owner, def, commander) in kept {
            let id = self.create_card(owner, def, Zone::Battlefield);
            if commander {
                self.seat.commanders.push((owner, id));
            }
            if owner != first {
                let timestamp = self.next_timestamp();
                self.fx.control.push(crate::effects::objects::ControlFx { source: self.resolving_source(), timestamp, target: id, controller: first, until: vec![], check: None });
            }
        }
        let evs = self.start(first, 7);
        self.events = events;
        self.events.extend(evs);
    }
}
