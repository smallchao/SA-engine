//! 魔戒诱惑你（701.52）：选一个你操控的生物当魔戒持有者，魔戒的异能逐级解锁。
//!
//! 持有者的异能（第几次被诱惑后有）：
//! 1. 是传奇，不能被力量更大的生物阻挡；
//! 2. 进攻时抓一张牌再弃一张；
//! 3. 被生物阻挡时，战斗结束时那个生物的操控者牺牲它；
//! 4. 对牌手造成战斗伤害时每位对手失去 3 点生命。

use std::sync::Arc;

use crate::card::ability::DiscardMode;
use crate::card::ability::Node;
use crate::card::{Ability, Amount, Defined, Effect, Who};
use crate::decision::{Action, Decision, EngineError, Purpose};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::resolve::NodeResult;
use crate::state::{Game, PendingTrigger, Target, TriggerCtx, Zone};

fn node(effect: Effect) -> Node {
    Node { effect, condition: None, optional: false }
}

impl Game {
    /// 持有者还算数：在战场上、还由这位牌手操控。
    pub(crate) fn ring_bearer_ok(&self, p: PlayerId, b: ObjectId) -> bool {
        self.obj(b).zone == Zone::Battlefield && self.obj(b).controller == p && self.is_creature(b)
    }

    fn ring_of(&self, p: PlayerId) -> Option<(u32, ObjectId)> {
        let r = self.seat.ring.get(&p)?;
        let b = r.bearer.filter(|&b| self.ring_bearer_ok(p, b))?;
        Some((r.level, b))
    }

    /// 是魔戒持有者（等级 ≥1，第一项异能：不能被力量更大的生物阻挡）。
    pub(crate) fn ring_block_allowed(&self, blocker: ObjectId, attacker: ObjectId) -> bool {
        let p = self.obj(attacker).controller;
        match self.ring_of(p) {
            Some((_, b)) if b == attacker => self.chars(blocker).power.unwrap_or(0) <= self.chars(attacker).power.unwrap_or(0),
            _ => true,
        }
    }

    /// 魔戒诱惑结算：选持有者（没有生物也算被诱惑过），等级加一。
    pub(crate) fn ring_tempts(&mut self, p: PlayerId, src: ObjectId, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        let creatures: Vec<ObjectId> = self.permanents_of(p).into_iter().filter(|&c| self.is_creature(c)).collect();
        let bearer = match (answer, creatures.len()) {
            (_, 0) => None,
            (_, 1) => Some(creatures[0]),
            (Some(Action::PickCards { cards }), _) if cards.len() == 1 && creatures.contains(&cards[0]) => Some(cards[0]),
            (Some(a), _) => return Err(EngineError::Illegal(format!("要选魔戒持有者，不能 {a:?}"))),
            (None, _) => return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(src), purpose: Purpose::RingBearer, options: creatures, min: 1, max: 1 })),
        };
        let r = self.seat.ring.entry(p).or_default();
        r.level = (r.level + 1).min(4);
        r.bearer = bearer;
        self.emit(Event::RingTempted { player: p, bearer });
        Ok(NodeResult::Done)
    }

    pub(crate) fn ring_observe(&mut self, ev: &Event) {
        if self.seat.ring.is_empty() {
            return;
        }
        match ev {
            Event::AttackersDeclared { attackers } => {
                for &(a, _) in attackers {
                    let p = self.obj(a).controller;
                    if self.ring_of(p).is_some_and(|(lv, b)| lv >= 2 && b == a) {
                        let ab = Ability {
                            slots: vec![],
                            nodes: vec![
                                node(Effect::Draw { amount: Amount::Fixed(1), who: Who::Defined(Defined::You) }),
                                node(Effect::Discard { amount: Amount::Fixed(1), who: Who::Defined(Defined::You), mode: DiscardMode::Choose }),
                            ],
                            modes: None,
                        };
                        self.pending_triggers.push(PendingTrigger { source: a, controller: p, ability: Arc::new(ab), optional: false, ctx: TriggerCtx { card: Some(a), attacker: Some(a), ..TriggerCtx::default() } });
                    }
                }
            }
            Event::BlockersDeclared { blocks, .. } => {
                for &(b, a) in blocks {
                    let p = self.obj(a).controller;
                    // 战斗结束时牺牲是延迟触发：记在阻挡者身上，到时候上堆叠、能回应（collect_end_triggers，和衰朽同一条路）。
                    // 原来到点直接牺牲，不上堆叠
                    if self.ring_of(p).is_some_and(|(lv, bearer)| lv >= 3 && bearer == a) {
                        self.obj_mut(b).ext.sac_end_combat = true;
                    }
                }
            }
            Event::Damage { source, target: Target::Player(_), combat: true, .. } => {
                let p = self.obj(*source).controller;
                if self.ring_of(p).is_some_and(|(lv, b)| lv >= 4 && b == *source) {
                    let ab = Ability { slots: vec![], nodes: vec![node(Effect::LoseLife { amount: Amount::Fixed(3), who: Who::Defined(Defined::Opponents) })], modes: None };
                    self.pending_triggers.push(PendingTrigger { source: *source, controller: p, ability: Arc::new(ab), optional: false, ctx: TriggerCtx { card: Some(*source), ..TriggerCtx::default() } });
                }
            }
            _ => {}
        }
    }
}
