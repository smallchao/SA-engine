//! 宿主与拼装（Unstable Host & Augment）：把一张拼装牌合到战场上的宿主生物上，
//! 复用突变合成永久物的拆离机制（`self.kw.merged`）：离场时两张牌各自去同一个区。

use std::sync::Arc;

use crate::card::{Activated, CardDef, TriggerDef, TriggerMode, Who};
use crate::decision::{Action, Decision, EngineError, Purpose};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::keywords::merge::MergedCard;
use crate::resolve::NodeResult;
use crate::state::{Game, StackItem, Target, Zone};

/// 把拼装牌 `aug` 与宿主牌 `host` 拼成一张新的组合定义：
/// - 名称拼合、颜色与类别取并集、攻防叠加拼装修正、关键字合并；
/// - 宿主的进场触发效果（ETB）改接到拼装牌的新触发条件（或起动式异能费用）上。
fn build_augmented_def(host: &CardDef, aug: &CardDef) -> Arc<CardDef> {
    let mut d = host.clone();
    d.name = format!("{} {}", aug.name, host.name);
    for col in &aug.colors {
        if !d.colors.contains(col) {
            d.colors.push(*col);
        }
    }
    for t in &aug.types.types {
        if !d.types.types.contains(t) {
            d.types.types.push(*t);
        }
    }
    for st in &aug.types.subtypes {
        if !d.types.subtypes.contains(st) {
            d.types.subtypes.push(st.clone());
        }
    }
    for kw in &aug.keywords {
        if !d.keywords.contains(kw) {
            d.keywords.push(kw.clone());
        }
    }
    for (k, v) in &aug.tokens {
        d.tokens.entry(k.clone()).or_insert_with(|| v.clone());
    }
    if let Some(spec) = &aug.seat.augment {
        if let Some((hp, ht)) = d.pt {
            d.pt = Some((hp + spec.power_mod, ht + spec.toughness_mod));
        }
        // 找宿主的进场触发（When this creature enters, <EFFECT>）
        let etb_idx = d.triggers.iter().position(|t| {
            matches!(
                &t.mode,
                TriggerMode::ChangesZone { destination: Some(dest), valid: Some(v), .. }
                    if dest.contains(&Zone::Battlefield) && crate::card::keyword::additions::valid_is_self(v)
            )
        });
        if let Some(idx) = etb_idx {
            let host_etb = d.triggers[idx].clone();
            if let Some(aug_trig) = &spec.trigger {
                let mut spliced = TriggerDef {
                    mode: aug_trig.mode.clone(),
                    zones: vec![Zone::Battlefield],
                    ability: host_etb.ability,
                    optional: host_etb.optional,
                    ext: aug_trig.ext.clone(),
                };
                if spliced.ext.condition.is_none() {
                    spliced.ext.condition = host_etb.ext.condition;
                }
                d.triggers[idx] = spliced;
            } else if let Some(act_cost) = &spec.activated_cost {
                d.triggers.remove(idx);
                d.activated.push(Activated {
                    cost: act_cost.clone(),
                    ability: host_etb.ability,
                    sorcery_speed: false,
                    zone: Zone::Battlefield,
                    once_per_turn: false,
                });
            }
        }
    }
    Arc::new(d)
}

impl Game {
    /// 把拼装牌 `aug_id` 合到战场上的宿主 `host_id` 上。
    pub(crate) fn combine_augment_onto_host(&mut self, player: PlayerId, aug_id: ObjectId, host_id: ObjectId) {
        if !self.is_on_battlefield(host_id) || aug_id == host_id {
            return;
        }
        let aug_obj = self.obj(aug_id);
        let aug_def = aug_obj.card.clone();
        let aug_part = MergedCard {
            def: aug_def.clone(),
            owner: aug_obj.owner,
            token: aug_obj.token,
            origin: Some(aug_id),
        };
        let host_def = self.obj(host_id).def.clone();
        let combined = build_augmented_def(&host_def, &aug_def);

        let mut parts = self.kw.merged.remove(&host_id).unwrap_or_else(|| {
            let h = self.obj(host_id);
            vec![MergedCard { def: h.card.clone(), owner: h.owner, token: h.token, origin: Some(host_id) }]
        });
        parts.push(aug_part);
        self.kw.merged.insert(host_id, parts);

        self.remove_from_zone_list(aug_id);
        self.obj_mut(aug_id).zone = Zone::Gone;
        self.obj_mut(aug_id).moved_to = Some(host_id);
        self.set_face(host_id, combined);
        self.refresh();
        self.emit(Event::Augmented { player, host: host_id });
    }

    /// 结算 `CombineAugment`（直接拼装，或先从牌库／坟场搜寻拼装牌再合到宿主上）。
    pub(crate) fn exec_combine_augment(
        &mut self,
        item: &StackItem,
        host: &Who,
        augment: Option<&Who>,
        search_zones: &[Zone],
        answer: Option<Action>,
    ) -> Result<NodeResult, EngineError> {
        let you = item.controller;
        let src = item.source;
        let Some(&Target::Object(host_id)) = self.who(host, item).first() else {
            return Ok(NodeResult::Done);
        };
        if !self.is_on_battlefield(host_id) {
            return Ok(NodeResult::Done);
        }
        if !search_zones.is_empty() {
            let mut candidates: Vec<ObjectId> = Vec::new();
            for &z in search_zones {
                let list = match z {
                    Zone::Library => &self.player(you).library,
                    Zone::Graveyard => &self.player(you).graveyard,
                    Zone::Hand => &self.player(you).hand,
                    _ => continue,
                };
                for &id in list {
                    if self.obj(id).card.seat.augment.is_some() {
                        candidates.push(id);
                    }
                }
            }
            let chosen = match answer {
                None => {
                    if candidates.is_empty() {
                        if search_zones.contains(&Zone::Library) {
                            self.shuffle_library(you);
                        }
                        return Ok(NodeResult::Done);
                    }
                    return Ok(NodeResult::Need(Decision::PickCards {
                        player: you,
                        source: Some(src),
                        purpose: Purpose::ChooseCard,
                        options: candidates,
                        min: 0,
                        max: 1,
                    }));
                }
                Some(Action::PickCards { cards }) => cards.first().copied(),
                Some(a) => return Err(EngineError::Illegal(format!("要选择拼装牌，不能 {a:?}"))),
            };
            let from_lib = chosen.is_some_and(|id| self.obj(id).zone == Zone::Library);
            if let Some(aug_id) = chosen {
                self.combine_augment_onto_host(you, aug_id, host_id);
            }
            if from_lib || search_zones.contains(&Zone::Library) {
                self.shuffle_library(you);
            }
            return Ok(NodeResult::Done);
        }

        let aug_id = match augment {
            Some(w) => match self.who(w, item).first() {
                Some(&Target::Object(id)) => id,
                _ => return Ok(NodeResult::Done),
            },
            None => src,
        };
        if self.obj(aug_id).zone == Zone::Gone {
            return Ok(NodeResult::Done);
        }
        self.combine_augment_onto_host(you, aug_id, host_id);
        Ok(NodeResult::Done)
    }
}
