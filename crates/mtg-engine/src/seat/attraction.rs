//! 游乐设施（Unfinity，CR 717）：游乐设施副牌库、打开游乐设施（701.49）、战斗前行动阶段掷 d6 拜访、
//! 领奖（Claim the Prize）、废品堆（Junkyard，717.6）。

use std::sync::Arc;

use crate::card::CardDef;
use crate::decision::EngineError;
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::resolve::NodeResult;
use crate::state::{Game, StackItem, Step, Zone};

pub fn is_attraction(def: &CardDef) -> bool {
    def.types.has_subtype("Attraction")
}

impl Game {
    /// 给这位牌手一叠游乐设施副牌库并洗牌（103.2 / 717）。
    pub fn set_attraction_deck(&mut self, p: PlayerId, mut defs: Vec<Arc<CardDef>>) {
        self.rng.shuffle(&mut defs);
        self.seat.attraction_decks.insert(p, defs);
    }

    /// 游乐设施副牌库还剩几张。
    pub fn attraction_deck_len(&self, p: PlayerId) -> usize {
        self.seat.attraction_decks.get(&p).map_or(0, |d| d.len())
    }

    /// 废品堆里的游乐设施张数。
    pub fn junkyard_len(&self, p: PlayerId) -> usize {
        self.seat.junkyard.get(&p).map_or(0, |d| d.len())
    }

    /// 战场上某个游乐设施的亮灯数字（2–6）。
    pub fn attraction_lights(&self, id: ObjectId) -> &[u8] {
        self.seat.attraction_lights.get(&id).map_or(&[], |v| v.as_slice())
    }

    /// 没专门配 `[Attractions]` 副牌库时，从卡牌库随机抽 10 张不同游乐设施自动补齐，开局就能直接玩。
    fn ensure_attraction_deck(&mut self, p: PlayerId) {
        if self.seat.attraction_decks.contains_key(&p) {
            return;
        }
        let Some(lib) = self.card_library.clone() else { return };
        let mut names: Vec<String> = lib
            .index
            .faces
            .iter()
            .filter(|(_, f)| f.types.has_subtype("Attraction"))
            .map(|(n, _)| n.clone())
            .collect();
        names.sort();
        self.rng.shuffle(&mut names);
        let mut defs = Vec::new();
        for n in names {
            if let Some(d) = lib.get(&n) {
                defs.push(d);
                if defs.len() >= 10 {
                    break;
                }
            }
        }
        self.seat.attraction_decks.insert(p, defs);
    }

    /// 选定一张游乐设施的亮灯数字：写死 Lights 就照它；有多个变体（A–F）就按 rng 挑一个；默认 2、6。
    fn pick_attraction_lights(&mut self, def: &CardDef) -> Vec<u8> {
        if !def.seat.attraction_lights.is_empty() {
            return def.seat.attraction_lights.clone();
        }
        if !def.seat.attraction_variants.is_empty() {
            let idx = self.rng.below(def.seat.attraction_variants.len() as u64) as usize;
            return def.seat.attraction_variants[idx].clone();
        }
        vec![2, 6]
    }

    /// 打开游乐设施（701.49）：从游乐设施副牌库顶翻开 `amount` 张放进战场。
    pub(crate) fn open_attraction(&mut self, p: PlayerId, amount: i32) {
        if amount <= 0 {
            return;
        }
        self.ensure_attraction_deck(p);
        for _ in 0..amount {
            let def = match self.seat.attraction_decks.get_mut(&p) {
                Some(deck) if !deck.is_empty() => deck.remove(0),
                _ => break,
            };
            let lights = self.pick_attraction_lights(&def);
            let name = def.name.clone();
            let id = self.create_card(p, def, Zone::Battlefield);
            self.seat.attraction_lights.insert(id, lights);
            self.refresh();
            self.emit(Event::ZoneChanged { from: id, to: id, card: name, from_zone: Zone::Command, to_zone: Zone::Battlefield });
            self.emit(Event::AttractionOpened { player: p, card: id });
        }
    }

    /// 按掷出的点数拜访你操控的所有对应亮灯的游乐设施。
    pub(crate) fn visit_attractions_for_roll(&mut self, p: PlayerId, result: i32) {
        let num = u8::try_from(result).ok();
        let Some(num) = num else { return };
        let matching: Vec<ObjectId> = self
            .battlefield
            .iter()
            .copied()
            .filter(|&id| {
                let o = self.obj(id);
                o.controller == p
                    && self.chars[id.index()].types.has_subtype("Attraction")
                    && self.seat.attraction_lights.get(&id).is_some_and(|ls| ls.contains(&num))
            })
            .collect();
        for att in matching {
            *self.seat.attractions_visited_turn.entry(p).or_insert(0) += 1;
            self.emit(Event::AttractionVisited { player: p, card: att });
        }
    }

    /// 战斗前行动阶段开始的回合动作（CR 505.5）：若主动牌手操控游乐设施，掷一颗 d6 拜访亮灯匹配的。
    pub(crate) fn attraction_step_actions(&mut self, step: Step) {
        if step != Step::Main1 || self.seat.main1_visited_attractions == Some(self.turn) {
            return;
        }
        let p = self.active;
        let has_attraction = self.battlefield.iter().any(|&id| {
            self.obj(id).controller == p && self.chars[id.index()].types.has_subtype("Attraction")
        });
        if !has_attraction {
            return;
        }
        self.seat.main1_visited_attractions = Some(self.turn);
        let adv = self.trx_dice_advantage(p);
        let mut rolls: Vec<i32> = (0..(1 + adv)).map(|_| self.dev_roll(6)).collect();
        rolls.sort_unstable();
        let kept = rolls.split_off(adv.min(rolls.len()));
        self.seat.rolling_to_visit = true;
        for d in rolls {
            self.emit(Event::DiceRolled { player: p, sides: 6, result: d });
        }
        let kept = self.modify_rolls_now(p, 6, kept);
        for &r in &kept {
            self.emit(Event::DiceRolled { player: p, sides: 6, result: r });
        }
        self.emit(Event::DiceBatch { player: p, sides: 6, results: kept.clone() });
        self.seat.rolling_to_visit = false;
        for r in kept {
            self.visit_attractions_for_roll(p, r);
        }
    }

    /// 领取游乐设施的奖品（Claim the Prize）：发 PrizeClaimed 并执行 K:Prize 异能。
    pub(crate) fn exec_claim_the_prize(&mut self, item: &StackItem) -> Result<NodeResult, EngineError> {
        let src = item.source;
        let prize = self.obj(src).def.seat.prize.clone();
        self.emit(Event::PrizeClaimed { player: item.controller, card: src });
        if let Some(ab) = prize {
            self.splice(item, ab.nodes);
        }
        Ok(NodeResult::Done)
    }

    /// 717.6 废品堆替代：游乐设施牌将进坟场、手牌或牌库时，改为放进拥有者的废品堆。
    pub(crate) fn attraction_to_junkyard(&mut self, id: ObjectId, from: Zone, to: Zone) -> Option<ObjectId> {
        if !self.obj(id).card.types.has_subtype("Attraction") || !matches!(to, Zone::Graveyard | Zone::Hand | Zone::Library) {
            return None;
        }
        let o = self.obj(id);
        let owner = o.owner;
        let def = o.card.clone();
        let name = def.name.clone();
        self.remove_from_zone_list(id);
        self.obj_mut(id).zone = Zone::Gone;
        self.seat.attraction_lights.remove(&id);
        self.seat.junkyard.entry(owner).or_default().push(def);
        self.refresh();
        self.emit(Event::ZoneChanged { from: id, to: id, card: name, from_zone: from, to_zone: Zone::Command });
        Some(id)
    }
}
