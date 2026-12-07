//! 太空雕塑家与扇区（Un 系列：Space Beleren）。
//!
//! 战场上有带太空雕塑家的永久物时，战场分成阿尔法、贝塔、伽马三个扇区；没分扇区的生物由它的操控者分，
//! 太空雕塑家操控者的对手先分（状态动作）。扇区记在对象上，离开战场就没了（新对象）。
//! 筛选 `ChosenSector`（在来源选过的扇区里）、`DifferentSector`（和来源不在同一扇区）在 filter/props.rs。

use crate::card::{CardType, Keyword};
use crate::decision::{Decision, Opt, Purpose};
use crate::ids::{ObjectId, PlayerId};
use crate::state::Game;

/// 选扇区的问题：`source` 是要分扇区的生物，或选扇区的那个永久物。
pub(crate) fn sector_question(player: PlayerId, source: ObjectId) -> Decision {
    Decision::PickOptions { player, source: Some(source), purpose: Purpose::Sector, options: (0..3).map(Opt::Mode).collect(), min: 1, max: 1 }
}

impl Game {
    /// 有太空雕塑家时，找下一个没分扇区的生物问它的操控者；问了返回 true。
    pub(crate) fn sector_state_actions(&mut self) -> bool {
        if self.kw.sector_asking.is_some() {
            return false;
        }
        let mut owners: Vec<PlayerId> = self.battlefield.iter().copied().filter(|&id| self.chars(id).has(&Keyword::SpaceSculptor)).map(|id| self.obj(id).controller).collect();
        owners.sort();
        owners.dedup();
        let Some(&owner) = owners.first() else { return false };
        // 对手先分，太空雕塑家的操控者最后；几位牌手都有太空雕塑家时人人都是某一位的对手，按 APNAP 从主动牌手起分
        let order = if owners.len() == 1 {
            let mut o = self.apnap_from(owner);
            o.rotate_left(1);
            o
        } else {
            self.apnap()
        };
        for p in order {
            let next = self.battlefield.iter().copied().find(|&id| self.obj(id).controller == p && self.obj(id).ext.sector.is_none() && self.chars(id).is(CardType::Creature));
            if let Some(c) = next {
                self.kw.sector_asking = Some(c);
                self.awaiting = Some(sector_question(p, c));
                return true;
            }
        }
        false
    }

    /// 分好了一个生物的扇区。
    pub(crate) fn answer_sector(&mut self, picks: &[usize]) {
        if let (Some(c), Some(&i)) = (self.kw.sector_asking.take(), picks.first()) {
            if self.is_on_battlefield(c) {
                self.obj_mut(c).ext.sector = Some(i.min(2) as u8);
            }
        }
    }
}
