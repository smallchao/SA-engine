//! 征召（702.154）：这个生物攻击时（宣告进攻的一部分，不是触发），你可以横置一个你操控的、没有进攻、
//! 没有召唤失调的生物，把它的攻击力加给这个生物直到回合结束。
//!
//! 在进攻触发收集之前问完，所以「它征召过」（`enlistedThisCombat`）对同一次宣告的进攻触发已经成立。

use crate::card::{Keyword, Mod};
use crate::decision::{Decision, EngineError, Purpose};
use crate::ids::ObjectId;
use crate::state::{ContinuousEffect, Game, Target};

impl Game {
    /// 这个进攻者可以征召谁。
    fn enlist_options(&self, attacker: ObjectId) -> Vec<ObjectId> {
        let you = self.obj(attacker).controller;
        let attacking: Vec<ObjectId> = self.combat.as_ref().map(|c| c.attackers.iter().map(|(a, _)| *a).collect()).unwrap_or_default();
        self.permanents_of(you)
            .into_iter()
            .filter(|&id| {
                let o = self.obj(id);
                id != attacker && self.is_creature(id) && !o.tapped && !attacking.contains(&id) && (self.controlled_since_turn_began(id) || self.has_keyword(id, &Keyword::Haste))
            })
            .collect()
    }

    /// 宣告进攻后、发「进攻已宣告」之前：每个有征召的进攻者依次问。要问就返回 true（问题已排好）。
    pub(crate) fn enlist_start(&mut self, attackers: &[(ObjectId, Target)]) -> bool {
        self.kw.enlist_attackers = attackers.to_vec();
        self.kw.enlist_queue = attackers.iter().map(|(a, _)| *a).filter(|&a| self.has_keyword(a, &Keyword::Enlist)).collect();
        self.enlist_ask_next()
    }

    fn enlist_ask_next(&mut self) -> bool {
        while !self.kw.enlist_queue.is_empty() {
            let a = self.kw.enlist_queue.remove(0);
            let options = self.enlist_options(a);
            if options.is_empty() {
                continue;
            }
            self.kw.enlist_current = Some(a);
            let player = self.obj(a).controller;
            self.awaiting = Some(Decision::PickCards { player, source: Some(a), purpose: Purpose::Enlist, options, min: 0, max: 1 });
            return true;
        }
        self.kw.enlist_current = None;
        false
    }

    /// 回答征召：选了就横置它、攻击力加给进攻者。
    pub(crate) fn answer_enlist(&mut self, cards: &[ObjectId]) -> Result<(), EngineError> {
        let Some(a) = self.kw.enlist_current.take() else { return Ok(()) };
        if let Some(&c) = cards.first() {
            let you = self.obj(a).controller;
            self.tap(c);
            self.track.enlisted.push(a);
            self.kw.enlisted_with.insert(a, c);
            let p = self.chars(c).power.unwrap_or(0);
            if p != 0 {
                let timestamp = self.next_timestamp();
                self.effects.push(ContinuousEffect { source: self.resolving_source(), timestamp, affected: vec![a], mods: vec![Mod::AddPower(crate::card::Amount::Fixed(p))], until_end_of_turn: true });
            }
            self.trx_mechanic(crate::card::trigger::modes::Mechanic::Enlisted, you, Some(a), 0);
        }
        if !self.enlist_ask_next() {
            let attackers = std::mem::take(&mut self.kw.enlist_attackers);
            self.finish_attack_declaration(attackers)?;
        }
        Ok(())
    }
}
