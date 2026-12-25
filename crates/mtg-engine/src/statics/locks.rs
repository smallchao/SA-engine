//! 「这张牌为什么用不了、这条触发为什么没触发」是哪个永久物造成的：给界面指出来源（让它亮一下），不参与规则判断。
//! 合不合条件用的就是规则那边的同一份判断（`*_hit`），两边不会说两套话。

use crate::card::statics::layer_mods::TailStatic;
use crate::card::statics::restrictions::StxStatic;
use crate::card::{CardType, StaticDef};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, Zone};

/// 被锁住的是哪一样
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockKind {
    /// 不能施放
    Cast,
    /// 不能下地
    Land,
    /// 起动式异能（含法术力异能）不能起动
    Activate,
}

impl Game {
    /// 这几张牌里被战场上的永久物锁住的：牌、锁住的是哪一样、是哪几个永久物。
    /// 手牌看施放与下地，战场上的看起动。来源不在战场上的（一次性咒语留下的效果）不报。
    pub fn play_locks(&self, player: PlayerId, cards: &[ObjectId]) -> Vec<(ObjectId, LockKind, Vec<ObjectId>)> {
        let player = self.acting_player(player);
        let statics: Vec<(ObjectId, StaticDef)> = self
            .active_statics()
            .into_iter()
            .filter(|(_, st)| match st {
                StaticDef::CantBeCast { .. } | StaticDef::CantBeActivated { .. } => true,
                StaticDef::Stx(b) => matches!(**b, StxStatic::CantCast { .. } | StxStatic::CantCastAbove { .. } | StxStatic::CantActivateDuring { .. }),
                StaticDef::Tail(t) => matches!(**t, TailStatic::CastLimit { .. } | TailStatic::CantPlayLand { .. }),
                _ => false,
            })
            .collect();
        // 绝大多数局面一条都没有：不往下逐张算
        if statics.is_empty() {
            return vec![];
        }
        cards
            .iter()
            .filter_map(|&card| {
                let zone = self.obj(card).zone;
                let kind = match zone {
                    Zone::Battlefield => LockKind::Activate,
                    _ if self.chars(card).is(CardType::Land) => LockKind::Land,
                    _ => LockKind::Cast,
                };
                let hits: Vec<ObjectId> = match kind {
                    LockKind::Cast => {
                        let _casting = crate::track::CastingGuard::enter(card, player, zone);
                        statics.iter().filter(|(s, st)| self.cast_static_hit(*s, st, player, card)).map(|(s, _)| *s).collect()
                    }
                    LockKind::Land => statics.iter().filter(|(s, st)| matches!(st, StaticDef::Tail(t) if self.tail_cant_play_land_hit(*s, t, player, card))).map(|(s, _)| *s).collect(),
                    LockKind::Activate => self.activation_lock_sources(&statics, player, card),
                };
                let mut by: Vec<ObjectId> = vec![];
                for s in hits.into_iter().map(|s| self.effect_host(s)) {
                    if self.obj(s).zone == Zone::Battlefield && !by.contains(&s) {
                        by.push(s);
                    }
                }
                (!by.is_empty()).then_some((card, kind, by))
            })
            .collect()
    }

    fn cast_static_hit(&self, s: ObjectId, st: &StaticDef, player: PlayerId, card: ObjectId) -> bool {
        match st {
            StaticDef::Stx(b) => self.stx_cant_cast_hit(s, b, player, card) || self.stx_cast_above_cap_hit(s, b, player, card),
            StaticDef::Tail(t) => self.tail_cast_limited_hit(s, t, player, card),
            _ => self.cant_be_cast_hit(s, st, player, card),
        }
    }

    fn activation_lock_sources(&self, statics: &[(ObjectId, StaticDef)], player: PlayerId, card: ObjectId) -> Vec<ObjectId> {
        let acts = self.activated_of(card);
        let manas = self.mana_abilities_of(card);
        if acts.is_empty() && manas.is_empty() {
            return vec![];
        }
        statics
            .iter()
            .filter(|(s, st)| {
                let s = *s;
                let whole = |mana: bool| self.cant_be_activated_hit(s, st, player, card, mana) || matches!(st, StaticDef::Stx(b) if self.stx_cant_activate_hit(s, b, card, mana));
                !acts.is_empty() && whole(false)
                    || !manas.is_empty() && whole(true)
                    || acts.iter().any(|a| self.stx_act_kind_hit(s, st, player, card, Some(a), None))
                    || manas.iter().any(|m| self.stx_act_kind_hit(s, st, player, card, None, Some(&m.cost)))
            })
            .map(|(s, _)| *s)
            .collect()
    }

    /// 这张牌自己的进场（离场）触发本该触发、却被「不会让异能触发」压住了（迟钝法球）：压住它的那几个永久物。
    pub fn muted_trigger_sources(&self, ev: &Event) -> Vec<ObjectId> {
        let Event::ZoneChanged { from, to, from_zone, .. } = ev else { return vec![] };
        let subject = if *from_zone == Zone::Battlefield { *from } else { *to };
        let by: Vec<ObjectId> = self
            .stx_statics()
            .iter()
            .filter(|(s, st)| self.obj(*s).zone == Zone::Battlefield && self.stx_mutes_zone_trigger(*s, st, subject, ev))
            .map(|(s, _)| *s)
            .collect();
        if by.is_empty() || self.chars(subject).abilities_removed {
            return vec![];
        }
        let o = self.obj(subject);
        let muted = o.def.triggers.iter().any(|t| t.zones.contains(&Zone::Battlefield) && self.stx_trigger_disabled(subject, &t.mode, ev) && !self.trigger_matches(&t.mode, ev, subject, o.controller).is_empty());
        if muted { by } else { vec![] }
    }
}
