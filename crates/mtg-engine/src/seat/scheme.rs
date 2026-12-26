//! 魔王（904）：一位魔王对一队英雄；魔王带一叠阴谋牌（阴谋牌库），每个自己的行动阶段开始时启动一张（904.9）。
//!
//! 阴谋牌库只在这里记牌的定义（面朝下、按顺序，0 是顶）；启动时才在命令区造出面朝上的对象（701.31）。
//! 非持续阴谋：启动时的触发离开堆叠后翻面放到牌库底（904.8 / 704 那一条按状态动作做）；
//! 持续阴谋：一直面朝上，直到被放弃（701.32）才放到牌库底。
//! 阴谋的异能都在命令区起作用：它的对象跟先锋化身一样算进异能来源（seat_sources）。

use std::sync::Arc;

use crate::card::CardDef;
use crate::decision::EngineError;
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::resolve::NodeResult;
use crate::state::{Game, StackItem, Step, Target, Zone};

/// 魔王比英雄多的起始生命：经典魔王 40 对 20（904.5）；魔王指挥官照这个差，60 对 40
pub const ARCHENEMY_BONUS_LIFE: i32 = 20;

pub fn is_scheme(def: &CardDef) -> bool {
    def.types.has_subtype("Scheme")
}

pub fn is_ongoing(def: &CardDef) -> bool {
    def.types.has_subtype("Ongoing")
}

impl Game {
    /// 设成魔王对局：`archenemy` 一个人一队、40 生命，其余牌手是一队（共用回合、各自 20 生命，904.4–904.6）。
    /// 先设了指挥官规则就是魔王指挥官：英雄按指挥官起始生命（40），魔王多 20（60）。
    /// 魔王总是先开始（`start` 里照办，904.7）；英雄各输各的。阴谋牌库另用 [`Game::set_scheme_deck`] 给。在 `start` 之前调。
    pub fn set_archenemy(&mut self, archenemy: PlayerId) {
        let n = self.players.len();
        self.seat.teams = (0..n).map(|i| if i == archenemy.index() { 0 } else { 1 }).collect();
        self.seat.shared_life = false;
        self.seat.archenemy = Some(archenemy);
        let hero = self.seat.rules.map_or(crate::state::STARTING_LIFE, |r| r.starting_life);
        for p in &mut self.players {
            p.life = if p.id == archenemy { hero + ARCHENEMY_BONUS_LIFE } else { hero };
        }
    }

    /// 魔王是谁；不是魔王对局为空。
    pub fn archenemy(&self) -> Option<PlayerId> {
        self.seat.archenemy
    }

    /// 谁照魔王的规矩先开始：魔王局是魔王；不是魔王局、但只有一位带邪计牌库（冒险多周目首领）就是他（904.7）。
    pub fn scheme_lead(&self) -> Option<PlayerId> {
        self.seat.archenemy.or_else(|| match self.seat.scheme_decks.keys().collect::<Vec<_>>()[..] {
            [&p] => Some(p),
            _ => None,
        })
    }

    /// 给这位牌手一叠阴谋牌，洗好（904.3）。
    pub fn set_scheme_deck(&mut self, p: PlayerId, mut defs: Vec<Arc<CardDef>>) {
        self.rng.shuffle(&mut defs);
        self.seat.scheme_decks.insert(p, defs);
    }

    /// 阴谋牌库还剩几张（面朝下的）。
    pub fn scheme_deck_len(&self, p: PlayerId) -> usize {
        self.seat.scheme_decks.get(&p).map_or(0, |d| d.len())
    }

    /// 此刻面朝上的阴谋（命令区里）。
    pub fn face_up_schemes(&self) -> Vec<ObjectId> {
        self.command_cards().into_iter().filter(|&id| is_scheme(&self.obj(id).def)).collect()
    }

    /// 行动阶段开始时的回合动作：魔王启动阴谋牌库顶那张（904.9）。
    pub(crate) fn scheme_step_actions(&mut self, step: Step) {
        if step != Step::Main1 || self.seat.main1_set_in_motion == Some(self.turn) {
            return;
        }
        let p = self.active;
        if self.seat.scheme_decks.contains_key(&p) {
            // 同一回合多出来的「行动阶段」（额外的战斗之后）不再启动：只有战斗前的那个才是（904.9）
            self.seat.main1_set_in_motion = Some(self.turn);
            self.set_in_motion(p);
        }
    }

    /// 启动阴谋（701.31）：阴谋牌库顶那张翻成面朝上放进命令区，发「启动了阴谋」。牌库空了就什么都不做。
    pub(crate) fn set_in_motion(&mut self, p: PlayerId) -> Option<ObjectId> {
        if self.trx_replace_set_in_motion(p) {
            return None;
        }
        let deck = self.seat.scheme_decks.get_mut(&p)?;
        if deck.is_empty() {
            return None;
        }
        let def = deck.remove(0);
        let id = self.put_in_command(p, def);
        self.emit(Event::SchemeSetInMotion { player: p, scheme: id });
        Some(id)
    }

    /// 再启动一次（「把那个阴谋再启动一次」）：它还面朝上就原地再发一次；已经放回牌库底就从底下拿回来。
    fn set_in_motion_again(&mut self, scheme: ObjectId) {
        let o = self.obj(scheme);
        let (owner, name) = (o.owner, o.def.name.clone());
        if o.zone == Zone::Command {
            self.emit(Event::SchemeSetInMotion { player: owner, scheme });
            return;
        }
        let Some(deck) = self.seat.scheme_decks.get_mut(&owner) else { return };
        let Some(i) = deck.iter().rposition(|d| d.name == name) else { return };
        let def = deck.remove(i);
        let id = self.put_in_command(owner, def);
        self.emit(Event::SchemeSetInMotion { player: owner, scheme: id });
    }

    /// 阴谋翻成面朝下放到拥有者的阴谋牌库底（编号作废，下次启动是新对象）。
    fn scheme_to_bottom(&mut self, id: ObjectId) {
        let (owner, def) = (self.obj(id).owner, self.obj(id).def.clone());
        self.obj_mut(id).zone = Zone::Gone;
        self.seat.scheme_decks.entry(owner).or_default().push(def);
    }

    /// 放弃阴谋（701.32）：持续阴谋翻面放到牌库底，发「放弃了」（这时它还按面朝上的样子触发「当它被放弃时」）。
    fn abandon(&mut self, id: ObjectId) -> bool {
        let o = self.obj(id);
        if o.zone != Zone::Command || !is_scheme(&o.def) || !is_ongoing(&o.def) {
            return false;
        }
        let player = o.owner;
        self.emit(Event::SchemeAbandoned { player, scheme: id });
        self.scheme_to_bottom(id);
        true
    }

    pub(crate) fn exec_abandon(&mut self, item: &StackItem, remember: bool) -> Result<NodeResult, EngineError> {
        let scheme = self.effect_host(item.source);
        if self.abandon(scheme) && remember {
            self.remember(item.source, [Target::Object(scheme)]);
        }
        Ok(NodeResult::Done)
    }

    pub(crate) fn exec_set_in_motion(&mut self, item: &StackItem, again: bool, times: i32) -> Result<NodeResult, EngineError> {
        if again {
            if let Some(s) = item.ctx.card {
                self.set_in_motion_again(s);
            }
        } else {
            for _ in 0..times.max(0) {
                self.set_in_motion(item.controller);
            }
        }
        Ok(NodeResult::Done)
    }

    /// 状态动作：面朝上的非持续阴谋，它触发的异能都离开堆叠了，就翻面放到牌库底（704.5w 一类，904.8）。
    pub(crate) fn scheme_state_actions(&mut self) -> bool {
        if self.seat.scheme_decks.is_empty() {
            return false;
        }
        let busy = |g: &Game, id: ObjectId| {
            g.pending_triggers.iter().any(|t| t.source == id)
                || g.placing.as_ref().is_some_and(|p| p.trigger.source == id)
                || g.stack.iter().any(|s| s.source == id)
                || g.resolving.as_ref().is_some_and(|r| r.item.source == id)
        };
        let done: Vec<ObjectId> = self.face_up_schemes().into_iter().filter(|&id| !is_ongoing(&self.obj(id).def) && !busy(self, id)).collect();
        for &id in &done {
            self.scheme_to_bottom(id);
        }
        !done.is_empty()
    }

    /// 视图：这位牌手面朝上的阴谋与阴谋牌库剩几张。
    pub fn scheme_view(&self, p: PlayerId) -> Option<(Vec<ObjectId>, usize)> {
        if !self.seat.scheme_decks.contains_key(&p) {
            return None;
        }
        let up = self.face_up_schemes().into_iter().filter(|&id| self.obj(id).owner == p).collect();
        Some((up, self.scheme_deck_len(p)))
    }
}
