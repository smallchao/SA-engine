//! 选择、记忆、控制流一族效果的执行（定义在 card/effects/flow.rs）。
//!
//! 控制流（分支、重复、选项、掷骰）不自己跑子异能，而是把子节点「就地展开」进正在结算的那串节点，
//! 插在当前节点后面，交还给结算状态机一个个走：中途要问人、答案回来接着走都不用另写一套。

/// 游戏外的牌：按牌名拿定义、从全卡池随机造牌
pub(crate) mod card_pool;
pub(crate) mod choice;
pub(crate) mod control;
pub(crate) mod extra;
pub(crate) mod flow_rare;
pub(crate) mod memo;
pub(crate) mod misc;
pub(crate) mod numbers;
pub mod objects;
pub(crate) mod params;
pub(crate) mod subgame;
pub(crate) mod text_change;



use std::sync::Arc;

use crate::card::ability::Node;
use crate::card::effects::flow::FlowEffect;
use crate::decision::{Action, EngineError};
use crate::ids::{ObjectId, PlayerId};
use crate::resolve::NodeResult;
use crate::state::{Game, StackItem, Target};

type Res = Result<NodeResult, EngineError>;

pub(crate) use crate::effects::flow_rare::Flow3State;
pub(crate) use crate::effects::text_change::TextState;

impl Game {
    pub(crate) fn exec_flow(&mut self, f: &FlowEffect, item: &StackItem, answer: Option<Action>) -> Res {
        use FlowEffect::*;
        match f {
            Mark | Remember(_) | Cleanup(_) | CreateEffect(_) | Delayed(_) | Immediate { .. } | IterEnd { .. } | StoreSVar { .. } => self.exec_memo(f, item),
            Branch { .. } | GenericChoice { .. } | ChoiceFor { .. } | RepeatEach { .. } | Repeat { .. } | RepeatAgain { .. } | Iterate { .. } | FlipCoin { .. } | RollDice { .. } => {
                self.exec_control(f, item, answer)
            }
            ChooseCard(_) | ChooseType { .. } | ChooseColor { .. } | ChoosePlayer { .. } | ChooseNumber { .. } | ChooseSource { .. } | NameCard { .. } | TapOrUntap { .. } => {
                self.exec_choice(f, item, answer)
            }
            X(x) => self.exec_flow3(x, item, answer),
            _ => self.exec_misc(f, item, answer),
        }
    }

    /// `item` 就是正在结算的那一项：插进来的节点会排在当前节点之后、照常一节节结算（能提问、能等批次）。
    pub(crate) fn splices_into_resolution(&self, item: &StackItem) -> bool {
        self.resolving.as_ref().is_some_and(|r| match (&r.item.ability, &item.ability) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        })
    }

    /// 把节点插到正在结算的这一项的当前节点之后。替代效果里同步执行时（没有这一项在结算）就地做完。
    pub(crate) fn splice(&mut self, item: &StackItem, nodes: Vec<Node>) {
        if nodes.is_empty() {
            return;
        }
        if self.splices_into_resolution(item) {
            if let Some(r) = self.resolving.as_mut() {
                let mut ab = (**r.item.ability.as_ref().unwrap()).clone();
                let at = (r.next + 1).min(ab.nodes.len());
                ab.nodes.splice(at..at, nodes);
                r.item.ability = Some(Arc::new(ab));
                return;
            }
        }
        let saved = self.progress;
        let mut item = item.clone();
        item.ability = Some(Arc::new(crate::card::Ability { slots: item.ability.as_ref().map(|a| a.slots.clone()).unwrap_or_default(), nodes: nodes.clone(), modes: None }));
        for n in &nodes {
            if n.condition.as_ref().is_some_and(|c| !self.condition_holds(c, &item)) {
                continue;
            }
            self.progress = 0;
            let _ = self.exec_node(n, &item, None);
            self.refresh();
        }
        self.progress = saved;
    }

    pub(crate) fn first_player(&self, who: &crate::card::Who, item: &StackItem) -> Option<PlayerId> {
        self.who_players(who, item).into_iter().next()
    }

    /// 「一位对手来选／来分堆／获得操控权」：牌面只说一位、符合的却不止一位时，由效果的操控者挑定是哪一位
    /// （多人局才问；两人局、点名本来就一位的照旧不问）。同一次结算里同一批人选只问一次，后面几步用的是同一位。
    /// 点到永久物就算它的操控者。
    pub(crate) fn one_player(&mut self, who: &crate::card::Who, item: &StackItem) -> Option<PlayerId> {
        let mut ps: Vec<PlayerId> = Vec::new();
        for t in self.who(who, item) {
            let p = match t {
                Target::Player(p) => p,
                Target::Object(o) if self.obj(o).zone != crate::state::Zone::Gone => self.obj(o).controller,
                Target::Object(_) => continue,
            };
            if !ps.contains(&p) {
                ps.push(p);
            }
        }
        if ps.len() <= 1 {
            return ps.first().copied();
        }
        if let Some((_, p)) = self.fx.one_of.iter().find(|(among, _)| *among == ps) {
            return Some(*p);
        }
        let p = self.mid_pick_player(item.controller, Some(item.source), ps.clone())?;
        // 停下来问的那一遍是按第一位凑合走的，不记
        if !self.mid_halted() {
            self.fx.one_of.push((ps, p));
        }
        Some(p)
    }

    /// 把对象／牌手记到来源名下（不重复）。
    pub(crate) fn remember(&mut self, source: ObjectId, ts: impl IntoIterator<Item = Target>) {
        // 换了区的合成永久物：记住的是组成它的每一张牌（keywords::merge::split_siblings）
        let mut all: Vec<Target> = Vec::new();
        for t in ts {
            all.push(t);
            if let Target::Object(o) = t {
                all.extend(self.split_siblings(o).iter().map(|&s| Target::Object(s)));
            }
        }
        let m = self.memory_mut(source);
        for t in all {
            if !m.remembered.contains(&t) {
                m.remembered.push(t);
            }
        }
    }

    pub(crate) fn imprint(&mut self, source: ObjectId, ids: impl IntoIterator<Item = ObjectId>) {
        let m = self.memory_mut(source);
        for id in ids {
            if !m.imprinted.contains(&id) {
                m.imprinted.push(id);
            }
        }
    }

    /// 按存放方式记下选中的对象。
    pub(crate) fn store_objects(&mut self, source: ObjectId, store: crate::card::effects::flow::Store, ids: &[ObjectId]) {
        use crate::card::effects::flow::Store;
        match store {
            Store::Chosen => self.memory_mut(source).chosen_cards.extend(ids.iter().copied()),
            Store::Remember => self.remember(source, ids.iter().copied().map(Target::Object)),
            Store::Imprint => self.imprint(source, ids.iter().copied()),
            Store::Forget => {
                let m = self.memory_mut(source);
                m.remembered.retain(|t| !matches!(t, Target::Object(o) if ids.contains(o)));
            }
        }
    }
}
