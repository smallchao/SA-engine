//! 奇械（Unstable）：奇械副牌库、三个曲柄槽（Sprocket 1–3）、曲柄指示物（CRANK!）维持步骤推进、
//! 组装与重新组装奇械、摇动触发（CrankContraption）、废料堆（Scrapyard）。

use std::sync::Arc;

use crate::card::replacement::events::TrxReplEvent;
use crate::card::{Amount, CardDef, ReplAction, Who};
use crate::decision::{Action, Decision, EngineError, Opt, Purpose};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::resolve::NodeResult;
use crate::state::{Game, StackItem, Step, Target, Zone};

pub fn is_contraption(def: &CardDef) -> bool {
    def.types.has_subtype("Contraption")
}

fn sprocket_options() -> Vec<Opt> {
    vec![Opt::Mode(0), Opt::Mode(1), Opt::Mode(2)]
}

impl Game {
    /// 给这位牌手一叠奇械副牌库并洗牌。
    pub fn set_contraption_deck(&mut self, p: PlayerId, mut defs: Vec<Arc<CardDef>>) {
        self.rng.shuffle(&mut defs);
        self.seat.contraption_decks.insert(p, defs);
    }

    /// 奇械副牌库还剩几张。
    pub fn contraption_deck_len(&self, p: PlayerId) -> usize {
        self.seat.contraption_decks.get(&p).map_or(0, |d| d.len())
    }

    /// 废料堆里的奇械张数。
    pub fn scrapyard_len(&self, p: PlayerId) -> usize {
        self.seat.scrapyard.get(&p).map_or(0, |d| d.len())
    }

    /// 某个奇械在几号曲柄槽（1–3）。
    pub fn contraption_sprocket(&self, id: ObjectId) -> Option<u8> {
        self.seat.sprockets.get(&id).copied()
    }

    /// 牌手当前的曲柄指示物在几号槽（0＝尚未开启，1–3＝对应曲柄槽）。
    pub fn crank_counter(&self, p: PlayerId) -> u8 {
        self.seat.crank_counter.get(&p).copied().unwrap_or(0)
    }

    /// 没专门配 `[Contraptions]` 副牌库时，从卡牌库随机抽 15 张不同奇械自动补齐。
    fn ensure_contraption_deck(&mut self, p: PlayerId) {
        if self.seat.contraption_decks.contains_key(&p) {
            return;
        }
        let Some(lib) = self.card_library.clone() else { return };
        let mut names: Vec<String> = lib
            .index
            .faces
            .iter()
            .filter(|(_, f)| f.types.has_subtype("Contraption"))
            .map(|(n, _)| n.clone())
            .collect();
        names.sort();
        self.rng.shuffle(&mut names);
        let mut defs = Vec::new();
        for n in names {
            if let Some(d) = lib.get(&n) {
                defs.push(d);
                if defs.len() >= 15 {
                    break;
                }
            }
        }
        self.seat.contraption_decks.insert(p, defs);
    }

    /// Steamflogger Boss 等组装奇械替代效果的倍增系数。
    fn contraption_assemble_multiplier(&self, assembler: ObjectId) -> i32 {
        let mut mult = 1i32;
        for (src, _, r) in self.trx_repls(None, |e, src, you| {
            matches!(e, TrxReplEvent::AssembleContraption { cause } if cause.as_ref().map_or(true, |v| self.card_matches(v, assembler, src, you)))
        }) {
            if let ReplAction::Modify(Amount::Fixed(n)) = r {
                let _ = src;
                mult = mult.saturating_mul(n.max(1));
            }
        }
        mult
    }

    /// 结算组装／重新组装奇械：每次选一个曲柄槽（1–3），把奇械牌库顶翻开放到该槽位。
    pub(crate) fn exec_assemble_contraption(
        &mut self,
        item: &StackItem,
        amount: &Amount,
        reassemble: bool,
        target: Option<&Who>,
        mut answer: Option<Action>,
    ) -> Result<NodeResult, EngineError> {
        let you = item.controller;
        let src = item.source;
        if reassemble {
            let Some(who) = target else { return Ok(NodeResult::Done) };
            let Some(&Target::Object(cid)) = self.who(who, item).first() else {
                return Ok(NodeResult::Done);
            };
            if !self.is_on_battlefield(cid) {
                return Ok(NodeResult::Done);
            }
            let sprocket = match answer {
                None => {
                    return Ok(NodeResult::Need(Decision::PickOptions {
                        player: you,
                        source: Some(src),
                        purpose: Purpose::ChooseSprocket,
                        options: sprocket_options(),
                        min: 1,
                        max: 1,
                    }));
                }
                Some(Action::PickOptions { picks }) => (picks.first().copied().unwrap_or(0) as u8).min(2) + 1,
                Some(a) => return Err(EngineError::Illegal(format!("要选择曲柄槽，不能 {a:?}"))),
            };
            self.seat.sprockets.insert(cid, sprocket);
            self.emit(Event::ContraptionAssembled { player: you, card: cid, sprocket });
            return Ok(NodeResult::Done);
        }

        // 首次进入这个节点时计算总共要组装几张（吃 Steamflogger Boss 替代）
        if self.seat.assemble_left.is_none() {
            let base = self.amount(amount, item).max(0);
            let total = if base > 0 {
                base.saturating_mul(self.contraption_assemble_multiplier(src))
            } else {
                0
            };
            self.ensure_contraption_deck(you);
            self.seat.assemble_left = Some(total);
        }

        loop {
            let left = self.seat.assemble_left.unwrap_or(0);
            if left <= 0 || self.contraption_deck_len(you) == 0 {
                self.seat.assemble_left = None;
                return Ok(NodeResult::Done);
            }
            let sprocket = match answer.take() {
                None => {
                    return Ok(NodeResult::Need(Decision::PickOptions {
                        player: you,
                        source: Some(src),
                        purpose: Purpose::ChooseSprocket,
                        options: sprocket_options(),
                        min: 1,
                        max: 1,
                    }));
                }
                Some(Action::PickOptions { picks }) => (picks.first().copied().unwrap_or(0) as u8).min(2) + 1,
                Some(a) => return Err(EngineError::Illegal(format!("要选择曲柄槽，不能 {a:?}"))),
            };
            let def = match self.seat.contraption_decks.get_mut(&you) {
                Some(deck) if !deck.is_empty() => deck.remove(0),
                _ => {
                    self.seat.assemble_left = None;
                    return Ok(NodeResult::Done);
                }
            };
            let name = def.name.clone();
            let id = self.create_card(you, def, Zone::Battlefield);
            self.seat.sprockets.insert(id, sprocket);
            self.refresh();
            self.emit(Event::ZoneChanged { from: id, to: id, card: name, from_zone: Zone::Command, to_zone: Zone::Battlefield });
            self.emit(Event::ContraptionAssembled { player: you, card: id, sprocket });
            self.seat.assemble_left = Some(left - 1);
        }
    }

    /// 把 `p` 的曲柄指示物推进到下一槽（0→1→2→3→1），返回该槽上由 `p` 操控的奇械列表。
    pub(crate) fn advance_crank_for(&mut self, p: PlayerId) -> Vec<ObjectId> {
        let cur = self.crank_counter(p);
        let next = if cur >= 3 || cur == 0 { 1 } else { cur + 1 };
        self.seat.crank_counter.insert(p, next);
        self.emit(Event::CrankAdvanced { player: p, sprocket: next });
        self.battlefield
            .iter()
            .copied()
            .filter(|&id| {
                self.obj(id).controller == p
                    && self.chars[id.index()].types.has_subtype("Contraption")
                    && self.seat.sprockets.get(&id).copied() == Some(next)
            })
            .collect()
    }

    /// 摇动选中的奇械：每张发一次 ContraptionCranked 事件。
    pub(crate) fn crank_contraptions(&mut self, p: PlayerId, cards: Vec<ObjectId>) {
        for c in cards {
            if self.is_on_battlefield(c) && self.obj(c).controller == p {
                self.emit(Event::ContraptionCranked { player: p, card: c });
            }
        }
    }

    /// 维持步骤开始的回合动作：若主动牌手操控奇械，推进曲柄指示物并询问摇动该槽哪些奇械。
    pub(crate) fn contraption_step_actions(&mut self, step: Step) {
        if step != Step::Upkeep || self.seat.upkeep_cranked == Some(self.turn) {
            return;
        }
        let p = self.active;
        let has_contraption = self.battlefield.iter().any(|&id| {
            self.obj(id).controller == p && self.chars[id.index()].types.has_subtype("Contraption")
        });
        if !has_contraption {
            return;
        }
        self.seat.upkeep_cranked = Some(self.turn);
        let on_sprocket = self.advance_crank_for(p);
        if !on_sprocket.is_empty() {
            let max = on_sprocket.len();
            self.awaiting = Some(Decision::PickCards {
                player: p,
                source: None,
                purpose: Purpose::CrankContraptions,
                options: on_sprocket,
                min: 0,
                max,
            });
        }
    }

    pub(crate) fn answer_upkeep_crank(&mut self, p: PlayerId, cards: Vec<ObjectId>) {
        self.crank_contraptions(p, cards);
        if self.priority.is_none() {
            self.priority = Some(self.active);
        }
    }

    /// 结算 `AB$ AdvanceCrank`（Clock of DOOOOOOOOOOOOM!）。
    pub(crate) fn exec_advance_crank(&mut self, item: &StackItem, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        let p = item.controller;
        match answer {
            None => {
                let on_sprocket = self.advance_crank_for(p);
                if on_sprocket.is_empty() {
                    Ok(NodeResult::Done)
                } else {
                    let max = on_sprocket.len();
                    Ok(NodeResult::Need(Decision::PickCards {
                        player: p,
                        source: Some(item.source),
                        purpose: Purpose::CrankContraptions,
                        options: on_sprocket,
                        min: 0,
                        max,
                    }))
                }
            }
            Some(Action::PickCards { cards }) => {
                self.crank_contraptions(p, cards);
                Ok(NodeResult::Done)
            }
            Some(a) => Err(EngineError::Illegal(format!("要选择要摇动的奇械，不能 {a:?}"))),
        }
    }

    /// 废料堆替代：奇械将进坟场、手牌或牌库时，改为放进拥有者的废料堆。
    pub(crate) fn contraption_to_scrapyard(&mut self, id: ObjectId, from: Zone, to: Zone) -> Option<ObjectId> {
        if !self.obj(id).card.types.has_subtype("Contraption") || !matches!(to, Zone::Graveyard | Zone::Hand | Zone::Library) {
            return None;
        }
        let o = self.obj(id);
        let owner = o.owner;
        let def = o.card.clone();
        let name = def.name.clone();
        self.remove_from_zone_list(id);
        self.obj_mut(id).zone = Zone::Gone;
        self.seat.sprockets.remove(&id);
        self.seat.scrapyard.entry(owner).or_default().push(def);
        self.refresh();
        self.emit(Event::ZoneChanged { from: id, to: id, card: name, from_zone: from, to_zone: Zone::Command });
        Some(id)
    }
}
