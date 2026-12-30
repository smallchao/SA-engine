//! 军团（社区玩法 Horde Magic）：一位牌手对一副自己会出牌的牌库。
//!
//! - 军团没有手牌、没有生命：牌库就是它的生命。它每受到 1 点伤害（或失去 1 点生命、得到 1 个毒性指示物）就磨一张牌；
//!   它不会得到生命，也不会因为 0 生命、空牌库抓牌、中毒、指挥官伤害输掉。
//! - 开局先给对手几个准备回合，这段时间军团的回合整个跳过。
//! - 军团的回合：不抓牌；战斗前行动阶段开始时从牌库顶展示牌，直到展示出一张非衍生物的牌（或牌库空了）：
//!   展示出来的衍生物进场，那张牌免费施放。手里有牌（被弹回手的）也在这时免费施放，地直接进场。
//! - 平时军团不拿优先权：不起动异能、不响应。目标、模式、怎么进攻这些仍由坐在这一座的 AI 回答。
//! - 牌库没有牌、场上没有生物、也没有还没结算完的东西时，军团输。
//!
//! 「它的生物具有敏捷、每次战斗都要进攻、不能阻挡」写成一张放在它命令区里的规则牌（mtg-match 的 horde 模块），走普通的静态能力。
//!
//! 牌库里的衍生物是 `token` 为真、待在牌库区的对象：状态动作不清它（crate::sba），离开牌库就照衍生物的规矩消失（704.5d）。
//! 生命栏一直对齐成牌库张数：界面、AI、「生命总值」的效果看到的都是它。

use std::sync::Arc;

use crate::card::{CardDef, CardType, CounterKind};
use crate::decision::{Action, AltCast};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::keywords::CastWindow;
use crate::pipeline::MoveOpts;
use crate::state::{Game, Step, Zone};

#[derive(Clone, Debug)]
pub struct Horde {
    pub player: PlayerId,
    /// 还没换成磨牌的伤害
    owed: i32,
    /// 这回合翻出来、还没轮到施放的牌
    to_cast: Vec<ObjectId>,
    /// 上一次翻牌是哪个回合（额外的行动阶段不再翻）
    revealed_turn: Option<u32>,
}

impl Game {
    /// 设成军团对局：`p` 是军团，`cards` 是它的牌库（牌的定义、是不是衍生物），`setup_turns` 是对手先走几个回合。
    /// 对手先开始由调用方在 `start` 时给。在 `start` 之前调；起始生命不用另设，跟着牌库走。
    pub fn set_horde(&mut self, p: PlayerId, setup_turns: u32, cards: Vec<(Arc<CardDef>, bool)>) {
        for (def, token) in cards {
            let id = self.create_card(p, def, Zone::Library);
            self.obj_mut(id).token = token;
        }
        // 对手先走，轮到军团时跳过：对手的第 n 个回合之后军团才动
        if setup_turns > 1 {
            self.flow3.skip_turns.insert(p, setup_turns - 1);
        }
        self.seat.horde = Some(Horde { player: p, owed: 0, to_cast: vec![], revealed_turn: None });
        self.player_mut(p).life = self.player(p).library.len() as i32;
    }

    /// 军团是谁；不是军团对局为空。
    pub fn horde(&self) -> Option<PlayerId> {
        self.seat.horde.as_ref().map(|h| h.player)
    }

    pub(crate) fn is_horde(&self, p: PlayerId) -> bool {
        self.horde() == Some(p)
    }

    /// 牌库里的军团衍生物（状态动作不清它们）。
    pub(crate) fn horde_library_token(&self, id: ObjectId) -> bool {
        self.seat.horde.is_some() && self.obj(id).zone == Zone::Library && self.is_horde(self.obj(id).owner)
    }

    /// 军团动手之前对手还有几个回合（正在进行的这个也算）；军团已经动过就是 0。
    pub fn horde_setup_left(&self) -> u32 {
        let Some(h) = &self.seat.horde else { return 0 };
        if h.revealed_turn.is_some() || self.active == h.player {
            return 0;
        }
        self.flow3.skip_turns.get(&h.player).map_or(0, |&n| n) + 1
    }

    /// 受到的伤害、失去的生命、得到的毒性指示物都记成要磨的张数。伤害事件正发到一半，磨牌等推进时再做（[`Self::horde_settle`]）。
    pub(crate) fn horde_observe(&mut self, ev: &Event) {
        let Some(h) = self.seat.horde.as_mut() else { return };
        match ev {
            Event::LifeChanged { player, delta, .. } if *player == h.player && *delta < 0 => h.owed = h.owed.saturating_sub(*delta),
            Event::PlayerCountersAdded { player, kind, amount } if *player == h.player && *amount > 0 && *kind == CounterKind::Named("POISON".into()) => h.owed = h.owed.saturating_add(*amount),
            _ => {}
        }
    }

    /// 把欠着的伤害换成磨牌，生命对齐成牌库张数。磨了牌返回 true（要重新走一遍推进）。
    pub(crate) fn horde_settle(&mut self) -> bool {
        let Some(h) = self.seat.horde.as_mut() else { return false };
        let (p, n) = (h.player, std::mem::take(&mut h.owed).max(0) as usize);
        let top: Vec<ObjectId> = self.player(p).library.iter().rev().take(n).copied().collect();
        for &c in &top {
            let moved = self.move_object(c, Zone::Graveyard, MoveOpts::default());
            self.flt_note_milled(moved, false);
        }
        self.horde_sync_life();
        !top.is_empty()
    }

    fn horde_sync_life(&mut self) {
        let Some(p) = self.horde() else { return };
        let n = self.player(p).library.len() as i32;
        if self.player(p).life != n {
            self.player_mut(p).life = n;
        }
    }

    /// 战斗前行动阶段开始：翻牌。衍生物一起进场；非衍生物的那张先放逐，等着施放（[`Self::horde_priority`]）。
    pub(crate) fn horde_step_actions(&mut self, step: Step) {
        let Some(h) = self.seat.horde.as_mut() else { return };
        let p = h.player;
        if step != Step::Main1 || self.active != p || h.revealed_turn == Some(self.turn) {
            return;
        }
        h.revealed_turn = Some(self.turn);
        // 先把手里的（被弹回来的）排进去
        let mut to_cast = self.player(p).hand.clone();
        let mut defs: Vec<Arc<CardDef>> = Vec::new();
        let mut hit = None;
        while let Some(top) = self.player(p).library.last().copied() {
            if self.obj(top).token {
                defs.push(self.obj(top).def.clone());
                self.remove_from_zone_list(top);
                self.obj_mut(top).zone = Zone::Gone;
                continue;
            }
            hit = self.move_object(top, Zone::Exile, MoveOpts::default());
            break;
        }
        let mut shown: Vec<ObjectId> = Vec::new();
        let batch = self.begin_token_batch();
        for def in defs {
            // 照样过「产生衍生物」的替代（翻倍……）
            for _ in 0..self.token_count(p, &def, 1) {
                shown.extend(self.create_token(p, def.clone(), false));
            }
        }
        self.end_token_batch(batch);
        shown.extend(hit);
        to_cast.extend(hit);
        self.horde_sync_life();
        if !shown.is_empty() {
            self.emit(Event::Revealed { player: p, cards: shown });
        }
        if let Some(h) = self.seat.horde.as_mut() {
            h.to_cast = to_cast;
        }
    }

    /// 轮到军团拿优先权：自己的行动阶段、堆叠空着、还有翻出来没施放的牌就打开施放窗口，否则让过。
    /// 做了什么返回 true；窗口已经开着（在等 AI 答怎么施放）返回 false。
    pub(crate) fn horde_priority(&mut self) -> bool {
        let Some(p) = self.horde().filter(|&p| self.priority == Some(p) && self.kw.cast_window.is_none()) else { return false };
        if self.active == p && self.step == Step::Main1 && self.stack.is_empty() {
            while let Some(card) = self.seat.horde.as_mut().and_then(|h| (!h.to_cast.is_empty()).then(|| h.to_cast.remove(0))) {
                if !matches!(self.obj(card).zone, Zone::Exile | Zone::Hand) {
                    continue;
                }
                if self.is_land_card(card) {
                    self.move_object(card, Zone::Battlefield, MoveOpts::default());
                    return true;
                }
                // 施放不了（没有合法目标）就进坟场
                self.open_cast_window(CastWindow { player: p, card, alt: AltCast::Free, decline_to: Some(Zone::Graveyard), face: None });
                return true;
            }
        }
        self.pass_priority(p);
        true
    }

    /// 军团的施放窗口里不能放弃：答了让过就照第一种合法的办法施放。
    pub(crate) fn horde_must_cast(&mut self, p: PlayerId) -> Option<Action> {
        if !self.is_horde(p) {
            return None;
        }
        self.legal_actions(p).into_iter().find(|a| matches!(a, Action::Cast { .. }))
    }

    /// 军团的状态动作：牌库没有牌、场上没有生物、没有还没做完的东西，它就输了。
    pub(crate) fn horde_state_actions(&mut self) -> bool {
        let Some(h) = &self.seat.horde else { return false };
        let p = h.player;
        // 还没发牌库（开局途中）不判
        if self.turn == 0 || self.player(p).lost || !self.player(p).library.is_empty() || !h.to_cast.is_empty() || self.kw.cast_window.as_ref().is_some_and(|w| w.player == p) {
            return false;
        }
        let busy = self.stack.iter().any(|s| s.controller == p) || self.pending_triggers.iter().any(|t| t.controller == p) || self.resolving.as_ref().is_some_and(|r| r.item.controller == p) || self.placing.as_ref().is_some_and(|x| x.trigger.controller == p);
        if busy || self.permanents_of(p).into_iter().any(|c| self.chars(c).is(CardType::Creature)) {
            return false;
        }
        self.lose(p);
        true
    }
}
