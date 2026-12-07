//! 地城（309）、冒险进入地城（701.49）与主动权（725）。
//!
//! 地城是命令区里的牌，房间异能是「你把冒险标记移进这个房间时」的触发式异能：移进去就触发，照常放上堆叠。
//! 地城定义来自衍生物脚本，由产生冒险、主动权的那张牌带着（卡牌库读牌时一并读好），用到时记进局面。

use std::sync::Arc;

use crate::card::seat::{SeatEffect, DUNGEONS, UNDERCITY};
use crate::card::ability::Node;
use crate::card::{Ability, Defined, Effect, Who};
use crate::decision::{Action, Decision, EngineError, Opt, Purpose};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::resolve::NodeResult;
use crate::state::{Game, PendingTrigger, Step, Target, TriggerCtx, Zone};

use crate::seat::DungeonRun;

impl Game {
    /// 来源带着的地城定义记进局面（主动权之后的冒险没有来源牌可查）。
    pub(crate) fn cache_dungeons(&mut self, src: ObjectId) {
        let tokens = self.obj(src).def.tokens.clone();
        for name in DUNGEONS.iter().chain(std::iter::once(&UNDERCITY)) {
            if let Some(def) = tokens.get(*name) {
                self.seat.dungeon_defs.entry(name.to_string()).or_insert_with(|| def.clone());
            }
        }
    }

    /// 冒险进入地城一步。要选地城或下一个房间时返回问题。
    pub(crate) fn venture(&mut self, p: PlayerId, undercity: bool, src: ObjectId, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        if self.player(p).lost || answer.is_none() && self.stx_cant_venture(p) {
            return Ok(NodeResult::Done);
        }
        if answer.is_none() {
            let t = self.turn;
            self.stx.ventured.push((p, t));
        }
        // 已经在最后一个房间：先完成这个地城，再进新的（701.49b）
        if let Some(run) = self.seat.dungeons.get(&p).cloned() {
            let rooms = &self.obj(run.dungeon).def.seat.rooms;
            if rooms.get(run.room).map_or(true, |r| r.next.is_empty()) {
                self.complete_dungeon(p);
            }
        }
        match self.seat.dungeons.get(&p).cloned() {
            None => {
                let keys: Vec<&str> = if undercity { vec![UNDERCITY] } else { DUNGEONS.to_vec() };
                let defs: Vec<Arc<crate::card::CardDef>> = keys.iter().filter_map(|k| self.seat.dungeon_defs.get(*k).cloned()).collect();
                if defs.is_empty() {
                    return Ok(NodeResult::Done);
                }
                let def = match (answer, defs.len()) {
                    (_, 1) => defs[0].clone(),
                    (Some(Action::PickOptions { picks }), _) if picks.len() == 1 && picks[0] < defs.len() => defs[picks[0]].clone(),
                    (Some(a), _) => return Err(EngineError::Illegal(format!("要选地城，不能 {a:?}"))),
                    (None, _) => {
                        let options = defs.iter().map(|d| Opt::CardName(d.name.clone())).collect();
                        return Ok(NodeResult::Need(Decision::PickOptions { player: p, source: Some(src), purpose: Purpose::ChooseDungeon, options, min: 1, max: 1 }));
                    }
                };
                let dungeon = self.put_in_command(p, def);
                self.seat.dungeons.insert(p, DungeonRun { dungeon, room: 0 });
                self.enter_room(p);
            }
            Some(run) => {
                let next = self.obj(run.dungeon).def.seat.rooms[run.room].next.clone();
                let room = match (answer, next.len()) {
                    (_, 1) => next[0],
                    (Some(Action::PickOptions { picks }), _) if picks.len() == 1 && picks[0] < next.len() => next[picks[0]],
                    (Some(a), _) => return Err(EngineError::Illegal(format!("要选下一个房间，不能 {a:?}"))),
                    (None, _) => {
                        let rooms = &self.obj(run.dungeon).def.seat.rooms;
                        let options = next.iter().map(|&i| Opt::CardName(rooms[i].name.clone())).collect();
                        return Ok(NodeResult::Need(Decision::PickOptions { player: p, source: Some(run.dungeon), purpose: Purpose::DungeonRoom, options, min: 1, max: 1 }));
                    }
                };
                self.seat.dungeons.insert(p, DungeonRun { dungeon: run.dungeon, room });
                self.enter_room(p);
            }
        }
        Ok(NodeResult::Done)
    }

    /// 冒险标记移进房间：房间异能触发（309.4c）。
    fn enter_room(&mut self, p: PlayerId) {
        let Some(run) = self.seat.dungeons.get(&p).cloned() else { return };
        let room = self.obj(run.dungeon).def.seat.rooms[run.room].clone();
        // 「房间异能多触发一次」（crate::statics）
        for _ in 0..=self.stx_extra_room_triggers(run.dungeon) {
            self.pending_triggers.push(PendingTrigger { source: run.dungeon, controller: p, ability: Arc::new(room.ability.clone()), optional: false, ctx: TriggerCtx { player: Some(p), ..TriggerCtx::default() } });
        }
        self.emit(Event::RoomEntered { player: p, dungeon: run.dungeon, room: run.room });
    }

    /// 完成地城：从命令区移走（309.7）。
    fn complete_dungeon(&mut self, p: PlayerId) {
        let Some(run) = self.seat.dungeons.remove(&p) else { return };
        let name = self.obj(run.dungeon).def.name.clone();
        self.seat.completed.entry(p).or_default().push(name);
        if self.obj(run.dungeon).zone == Zone::Command {
            self.obj_mut(run.dungeon).zone = Zone::Gone;
        }
        self.emit(Event::DungeonCompleted { player: p, dungeon: run.dungeon });
    }

    /// 状态动作 704.5t：冒险标记在最后一个房间、那个房间的异能不在堆叠上也不等着上堆叠，地城就完成了。
    pub(crate) fn dungeon_state_actions(&mut self) -> bool {
        let done: Vec<PlayerId> = self
            .seat
            .dungeons
            .iter()
            .filter(|(_, run)| {
                let last = self.obj(run.dungeon).def.seat.rooms.get(run.room).map_or(true, |r| r.next.is_empty());
                last && !self.stack.iter().any(|s| s.source == run.dungeon)
                    && !self.pending_triggers.iter().any(|t| t.source == run.dungeon)
                    && self.placing.as_ref().map_or(true, |pl| pl.trigger.source != run.dungeon)
                    && self.resolving.as_ref().map_or(true, |r| r.item.source != run.dungeon)
            })
            .map(|(p, _)| *p)
            .collect();
        for p in &done {
            self.complete_dungeon(*p);
        }
        !done.is_empty()
    }

    /// 完成过几个地城（「DungeonsCompleted」）。
    pub fn dungeons_completed(&self, p: PlayerId) -> usize {
        self.seat.completed.get(&p).map_or(0, |v| v.len())
    }

    /// 取得主动权（725.2）：然后冒险进入地下城（放上堆叠的触发）。`src`：给主动权的那张牌。
    pub(crate) fn take_initiative(&mut self, p: PlayerId, src: Option<ObjectId>) {
        if let Some(s) = src {
            self.cache_dungeons(s);
        }
        self.seat.initiative = Some(p);
        self.emit(Event::InitiativeTaken { player: p });
        self.initiative_venture(p, src);
    }

    /// 主动权带来的「冒险进入地下城」：以给主动权的牌（没有就用他的地城或任一永久物）为来源放上堆叠。
    fn initiative_venture(&mut self, p: PlayerId, src: Option<ObjectId>) {
        let source = src
            .or_else(|| self.seat.dungeons.get(&p).map(|d| d.dungeon))
            .or_else(|| self.battlefield.first().copied())
            .or_else(|| self.command_cards().first().copied());
        let Some(source) = source else { return };
        let ability = Ability { slots: vec![], nodes: vec![Node { effect: Effect::Seat(Box::new(SeatEffect::Venture { who: Who::Defined(Defined::You), undercity: true })), condition: None, optional: false }], modes: None };
        self.pending_triggers.push(PendingTrigger { source, controller: p, ability: Arc::new(ability), optional: false, ctx: TriggerCtx { player: Some(p), ..TriggerCtx::default() } });
    }

    pub(crate) fn dungeon_observe(&mut self, ev: &Event) {
        let Some(holder) = self.seat.initiative else { return };
        match ev {
            // 有主动权的牌手维持开始时冒险进入地下城（725.2）
            Event::StepBegan { step: Step::Upkeep, active, .. } if self.same_team(*active, holder) => self.initiative_venture(holder, None),
            // 一个或数个生物对有主动权的牌手造成战斗伤害：它们的操控者取得主动权
            Event::Damage { source, target: Target::Player(p), combat: true, .. } if *p == holder => {
                let taker = self.obj(*source).controller;
                if taker != holder {
                    self.take_initiative(taker, Some(*source));
                }
            }
            _ => {}
        }
    }

    pub(crate) fn exec_venture(&mut self, e: &SeatEffect, item: &crate::state::StackItem, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        match e {
            SeatEffect::Venture { who, undercity } => {
                self.cache_dungeons(item.source);
                let players = self.who_players(who, item);
                let mut answer = answer;
                while self.progress < players.len() {
                    match self.venture(players[self.progress], *undercity, item.source, answer.take())? {
                        NodeResult::Done => self.progress += 1,
                        need => return Ok(need),
                    }
                }
                Ok(NodeResult::Done)
            }
            SeatEffect::TakeInitiative { who } => {
                for p in self.who_players(who, item) {
                    self.take_initiative(p, Some(item.source));
                }
                Ok(NodeResult::Done)
            }
            _ => Ok(NodeResult::Done),
        }
    }
}
