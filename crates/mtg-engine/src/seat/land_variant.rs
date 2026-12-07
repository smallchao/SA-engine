//! 先锋化身 Dakkon Blackblade Avatar：「你可以把手里任何有色的牌当作随机一张能产它某色法术力的基本地的复制品来下」。
//! 这算下地（占本回合的下地次数、「作为地下出」）；牌进战场时就是那张基本地的复制品（第 1 层），进场的触发看到的是地。

use std::sync::Arc;

use crate::card::CardDef;
use crate::ids::{ObjectId, PlayerId};
use crate::mana::Color;
use crate::pipeline::MoveOpts;
use crate::state::{Game, Zone};

impl Game {
    /// 把手里这张有色的牌当作随机一张基本地的复制品下出（下不了就什么也不做）。
    pub(crate) fn seat_play_as_basic_land(&mut self, card: ObjectId, player: PlayerId) {
        if self.obj(card).zone != Zone::Hand
            || self.obj(card).owner != player
            || !self.sorcery_timing(player)
            || self.player(player).lands_played >= self.land_plays_allowed(player)
            || self.tail_cant_play_land(player, card)
        {
            return;
        }
        let names: Vec<&str> = self
            .chars(card)
            .colors
            .iter()
            .map(|c| match c {
                Color::W => "Plains",
                Color::U => "Island",
                Color::B => "Swamp",
                Color::R => "Mountain",
                Color::G => "Forest",
            })
            .collect();
        if names.is_empty() {
            return;
        }
        let name = names[self.rng.below(names.len() as u64) as usize];
        let Ok(def) = CardDef::parse(&format!("Name:{name}\nManaCost:no cost\nTypes:Basic Land {name}\nOracle:")) else { return };
        self.player_mut(player).lands_played += 1;
        self.seat.enter_as_copy = Some((card, Arc::new(def)));
        self.trx.playing_land = Some(player);
        let moved = self.move_object(card, Zone::Battlefield, MoveOpts { controller: Some(player), ..MoveOpts::default() });
        self.trx.playing_land = None;
        self.seat.enter_as_copy = None;
        if let Some(id) = moved {
            self.trx.played_lands.push(id);
            self.emit(crate::events::Event::LandPlayed { player, card: id });
        }
    }

    /// 进战场的这张牌要以某张牌的复制品进场（上面那种下地）：换区时就换上定义。
    pub(crate) fn seat_enter_as_copy(&mut self, old: ObjectId, new: ObjectId) {
        let Some((card, def)) = self.seat.enter_as_copy.clone() else { return };
        if card == old {
            let looks = def.name.clone();
            self.become_copy(new, def, looks, vec![]);
            self.refresh();
        }
    }
}
