//! 谁可以起动（602.2、`Activator$`）：缺省是操控者（不在战场上的是拥有者）；异能写明的按它来：
//! 任何牌手、对手、拥有者、被结附者的操控者、「只在别人的回合」。规则只在这里判，定义在 card::activated::limits。

use crate::card::activated::limits::{restriction_of, ActivatorRule};
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, Zone};

impl Game {
    /// 写明了谁能起动的异能：这位牌手能不能起动（None＝没写，照常由操控者起动）。
    pub(crate) fn activator_ok(&self, player: PlayerId, source: ObjectId, act: &crate::card::Activated) -> Option<bool> {
        let rule = restriction_of(&act.ability).and_then(|r| r.activator.clone())?;
        let o = self.obj(source);
        Some(match rule {
            ActivatorRule::AnyPlayer => true,
            ActivatorRule::Opponent => self.opponents(o.controller).contains(&player),
            ActivatorRule::Owner => o.owner == player,
            ActivatorRule::EnchantedController => o.attached_to.is_some_and(|t| self.obj(t).controller == player),
            ActivatorRule::YouNotActive => o.controller == player && self.active != player,
            ActivatorRule::Remembered { or_controller } => {
                (or_controller && o.controller == player) || self.memory(source).is_some_and(|m| m.remembered.contains(&crate::state::Target::Player(player)))
            }
            ActivatorRule::Player(q) => q == player,
            ActivatorRule::Matching(v) => self.player_matches_from(&v, player, o.controller, Some(source)),
            ActivatorRule::RememberedOwner => self
                .memory(source)
                .is_some_and(|m| m.remembered.iter().any(|t| matches!(t, crate::state::Target::Object(c) if self.obj(*c).owner == player))),
        })
    }

    /// 不归这位牌手操控、但他也能起动其上异能的来源：别人的永久物，命令区效果对象自带的异能（Effect 的 `Abilities$`）。
    pub(crate) fn foreign_activation_sources(&self, player: PlayerId) -> Vec<ObjectId> {
        let mut out: Vec<ObjectId> = self
            .battlefield
            .iter()
            .copied()
            .filter(|&s| self.obj(s).controller != player)
            .filter(|&s| self.activated_of(s).iter().any(|a| a.zone == Zone::Battlefield && self.activator_ok(player, s, a) == Some(true)))
            .collect();
        out.extend(self.mem.command.iter().copied().filter(|&e| self.mem.effects.contains_key(&e) && !self.obj(e).def.activated.is_empty()).filter(|&e| {
            self.obj(e).owner == player || self.activated_of(e).iter().any(|a| self.activator_ok(player, e, a) == Some(true))
        }));
        out
    }
}
