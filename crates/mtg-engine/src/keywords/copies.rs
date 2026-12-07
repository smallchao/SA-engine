//! 关键字长尾带出的触发与它们的结算：复制咒语（风暴、坟暴、复制、伤亡、共谋、示范）、
//! 衍生物复制品（子嗣、班组）、赠礼。
//!
//! 触发都是施放或进场那一刻按当时的局面定下的（风暴数「在它之前」施放过的咒语），放上堆叠后照常可以被回应。
//! 新的长尾关键字触发也从 [`Game::collect_long_tail_triggers`] 这一个入口接进去。

use std::sync::Arc;

use crate::card::ability::{Amount, Defined, Effect, Node, Who};
use crate::card::keyword::additions::KwEffect;
use crate::card::{Ability, Keyword};
use crate::decision::{Action, Decision, EngineError};
use crate::events::Event;
use crate::ids::ObjectId;
use crate::effects::objects::{CopyMods, CopySpellSpec, ObjEffect};
use crate::state::{Game, PendingTrigger, StackItem, TriggerCtx, Zone};

use crate::keywords::paid;

fn node(effect: Effect) -> Node {
    Node { effect, condition: None, optional: false }
}

/// 复制触发它的那个咒语 n 次，可以选新目标（707.10）。
fn copy_spell(n: u32, controller: Option<Who>) -> Node {
    node(Effect::Obj(Box::new(ObjEffect::CopySpell { who: Who::Defined(Defined::TriggeredCard), amount: Amount::Fixed(n as i32), new_targets: true, controller, spec: Default::default() })))
}

impl Game {
    /// 关键字长尾的触发都从这里收（在一般触发、关键字触发之后）。
    pub(crate) fn collect_long_tail_triggers(&mut self, ev: &Event, sources: &[ObjectId], found: &mut Vec<PendingTrigger>) {
        self.collect_copy_triggers(ev, found);
        self.collect_runtime_kw_triggers(ev, found);
        self.collect_etb_kw_triggers(ev, sources, found);
        self.collect_soulbond_triggers(ev, found);
        self.collect_end_triggers(ev, found);
        self.note_alt_stats(ev);
        self.collect_misc_triggers(ev, found);
        self.collect_alt_end_triggers(ev, found);
    }

    fn collect_copy_triggers(&mut self, ev: &Event, found: &mut Vec<PendingTrigger>) {
        let Event::SpellCast { player, card, .. } = ev else { return };
        let (player, card) = (*player, *card);
        let c = self.chars(card).clone();
        let o = self.obj(card);
        let mut push = |nodes: Vec<Node>, optional: bool| {
            found.push(PendingTrigger {
                source: card,
                controller: player,
                ability: Arc::new(Ability { slots: vec![], nodes, modes: None }),
                optional,
                ctx: TriggerCtx { card: Some(card), player: Some(player), ..TriggerCtx::default() },
            });
        };
        for k in &c.keywords {
            match k {
                // 本回合在它之前施放的咒语（本回合统计先记账，这一个已经在里面）
                Keyword::Storm => {
                    let n = self.mem.turn.cast.iter().filter(|&&c| c != card).count() as u32;
                    if n > 0 {
                        push(vec![copy_spell(n, None)], false);
                    }
                }
                Keyword::Gravestorm => {
                    let n = self.mem.turn.to_graveyard.len() as u32;
                    if n > 0 {
                        push(vec![copy_spell(n, None)], false);
                    }
                }
                Keyword::Casualty(_) if o.ext.kw_paid & paid::CASUALTY != 0 => push(vec![copy_spell(1, None)], false),
                // 伤亡 X：复制品不是传奇，起始忠诚是牺牲的那个生物的力量
                Keyword::CasualtyX if o.ext.kw_paid & paid::CASUALTY != 0 => {
                    let power = self.memory(card).and_then(|m| m.paid_sacrificed.first().copied()).and_then(|s| self.chars(s).power).unwrap_or(0).max(0);
                    let mods = CopyMods { non_legendary: true, loyalty: Some(power), ..CopyMods::default() };
                    push(
                        vec![node(Effect::Obj(Box::new(ObjEffect::CopySpell {
                            who: Who::Defined(Defined::TriggeredCard),
                            amount: Amount::Fixed(1),
                            new_targets: true,
                            controller: None,
                            spec: Box::new(CopySpellSpec { mods, ..Default::default() }),
                        })))],
                        false,
                    )
                }
                Keyword::Conspire if o.ext.kw_paid & paid::CONSPIRE != 0 => push(vec![copy_spell(1, None)], false),
                // 示范：你可以复制它；复制了，就由一位对手也复制一份
                Keyword::Demonstrate => push(vec![copy_spell(1, None), copy_spell(1, Some(Who::Defined(Defined::Opponents)))], true),
                Keyword::Ripple(n) => push(vec![node(Effect::Keyword(KwEffect::Ripple(*n)))], true),
                _ => {}
            }
        }
        // 复制按施放时记的位算：赋予复制的静态（Hugh「你施放的神器咒语具有复制」）只管手上等区，咒语上了堆叠就看不到关键字了
        if o.ext.times > 0 && o.ext.kw_paid & paid::REPLICATE != 0 {
            push(vec![copy_spell(o.ext.times, None)], false);
        }
        // 付了伤亡、此刻却没有伤亡关键字：是施放时才有、施放完就不再成立的赋予（Anhelo「每回合施放的第一个……」，
        // 这一个已经记进本回合施放数）。付了就复制（702.153a）
        if o.ext.kw_paid & paid::CASUALTY != 0 && !c.keywords.iter().any(|k| matches!(k, Keyword::Casualty(_) | Keyword::CasualtyX)) {
            push(vec![copy_spell(1, None)], false);
        }
    }

    /// 按特征值里的关键字触发的：御火（进攻时）、利用（进场时）。效果给的也算。混战在 crate::seat。
    fn collect_runtime_kw_triggers(&mut self, ev: &Event, found: &mut Vec<PendingTrigger>) {
        let mut push = |g: &Game, src: ObjectId, k: KwEffect| {
            found.push(PendingTrigger {
                source: src,
                controller: g.obj(src).controller,
                ability: Arc::new(Ability { slots: vec![], nodes: vec![node(Effect::Keyword(k))], modes: None }),
                optional: false,
                ctx: TriggerCtx { card: Some(src), ..TriggerCtx::default() },
            })
        };
        match ev {
            Event::AttackersDeclared { attackers } => {
                for &(a, _) in attackers {
                    let c = self.characteristics(a);
                    if c.abilities_removed {
                        continue;
                    }
                    for k in &c.keywords {
                        match k {
                            Keyword::Firebending(n) => push(self, a, KwEffect::CombatMana(n.clone())),
                            _ => {}
                        }
                    }
                }
            }
            Event::ZoneChanged { to, to_zone: Zone::Battlefield, .. } => {
                let c = self.characteristics(*to);
                // 每份剥削各触发一次
                for _ in 0..if c.abilities_removed { 0 } else { c.count(&Keyword::Exploit) } {
                    push(self, *to, KwEffect::Exploit);
                }
            }
            _ => {}
        }
    }

    /// 付了子嗣、班组、许了赠礼的永久物进场时的触发。
    fn collect_etb_kw_triggers(&mut self, ev: &Event, _sources: &[ObjectId], found: &mut Vec<PendingTrigger>) {
        let Event::ZoneChanged { to, to_zone: Zone::Battlefield, .. } = ev else { return };
        if self.chars(*to).abilities_removed {
            return;
        }
        let nodes = self.kw_cast_etb_triggers(*to);
        let ctl = self.obj(*to).controller;
        for n in nodes {
            found.push(PendingTrigger {
                source: *to,
                controller: ctl,
                ability: Arc::new(Ability { slots: vec![], nodes: vec![n], modes: None }),
                optional: false,
                ctx: TriggerCtx { card: Some(*to), ..TriggerCtx::default() },
            });
        }
    }

    /// 长尾关键字效果的结算。要问人时返回问题。
    pub(crate) fn exec_kw_more(&mut self, k: &KwEffect, item: &StackItem, _answer: Option<Action>) -> Result<Option<Decision>, EngineError> {
        let src = item.source;
        match k {
            KwEffect::Gift => {
                let Some(to) = self.obj(src).ext.gift_to else { return Ok(None) };
                let Some(gift) = self.obj(src).def.ext.gift.clone() else { return Ok(None) };
                if !self.player(to).lost {
                    self.exec_sync(&gift, src, to, TriggerCtx { player: Some(to), ..TriggerCtx::default() });
                    let giver = self.obj(src).controller;
                    self.trx_mechanic(crate::card::trigger::modes::Mechanic::GiftGiven, giver, Some(src), 0);
                }
            }
            KwEffect::TokenCopies { times, one_one } => {
                // 复制品照来源现在（或离场前）的样子；子嗣的是 1/1
                let mods = if *one_one { CopyMods { power: Some(1), toughness: Some(1), ..CopyMods::default() } } else { CopyMods::default() };
                let def = self.copiable(src, &mods);
                let batch = self.begin_token_batch();
                for _ in 0..self.token_count(item.controller, &def, *times as i32) {
                    if self.create_token_copy(item.controller, def.clone(), false, src).is_none() { break }
                }
                self.end_token_batch(batch);
            }
            other => return self.exec_etb_more(other, item, _answer),
        }
        Ok(None)
    }
}
