//! 长尾筛选条件（card::filter 编译出来的 [`FProp`]）对着局面判断。

use crate::card::filter::props::{DamageFrom, DealtTo, FProp, Stat};
use crate::card::{Amount, CardType, Keyword, Supertype, Who};
use crate::ids::{ObjectId, PlayerId};
use crate::statics::layers::Characteristics;
use crate::state::{Game, Target, TriggerCtx, Zone};

impl Game {
    /// 筛选里的数值、点名在哪个「现场」取值：正在结算（或正在放上堆叠）的那一项是这个来源的就用它，
    /// 否则用来源对象身上的 X。`x` 给了就用它（施放、起动时还没上堆叠的 X）。
    pub(crate) fn filter_frame(&self, source: ObjectId, x: Option<u32>) -> (u32, TriggerCtx) {
        if let Some((gx, ctx)) = crate::track::filter_ctx(source) {
            return (x.unwrap_or(gx), ctx);
        }
        if let Some(r) = self.resolving.as_ref().filter(|r| r.item.source == source) {
            return (x.unwrap_or(r.item.x), r.item.ctx.clone());
        }
        if let Some(p) = self.placing.as_ref().filter(|p| p.trigger.source == source) {
            return (x.unwrap_or_else(|| self.trigger_x(&p.trigger.ctx, source)), p.trigger.ctx.clone());
        }
        (x.unwrap_or(self.obj(source).x), TriggerCtx::default())
    }

    pub(crate) fn filter_amount(&self, a: &Amount, source: ObjectId, you: PlayerId, x: Option<u32>) -> i32 {
        if let Amount::Fixed(n) = a {
            return *n;
        }
        let (x, ctx) = self.filter_frame(source, x);
        self.eval_amount(a, source, you, x, &ctx)
    }

    fn filter_who(&self, w: &Who, source: ObjectId, you: PlayerId, x: Option<u32>) -> Vec<ObjectId> {
        let (x, ctx) = self.filter_frame(source, x);
        self.who_at(w, source, you, x, &ctx).into_iter().filter_map(|t| if let Target::Object(o) = t { Some(o) } else { None }).collect()
    }

    fn stat(&self, id: ObjectId, c: &Characteristics, s: Stat) -> i32 {
        match s {
            Stat::Power => c.power.unwrap_or(0),
            Stat::Toughness => c.toughness.unwrap_or(0),
            // 转化双面牌背面朝上按正面算（crate::faces）
            Stat::Cmc => self.mana_value_of(id) as i32,
            Stat::TotalPT => c.power.unwrap_or(0) + c.toughness.unwrap_or(0),
            Stat::NumColors => c.colors.len() as i32,
            Stat::NumTypes => c.types.types.len() as i32,
        }
    }

    fn attached_things(&self, id: ObjectId) -> impl Iterator<Item = ObjectId> + '_ {
        self.attachers_of_or_were(id).into_iter()
    }

    fn is_aura_obj(&self, a: ObjectId) -> bool {
        self.chars(a).types.has_subtype("Aura")
    }

    fn is_equipment_obj(&self, a: ObjectId) -> bool {
        self.chars(a).types.has_subtype("Equipment")
    }

    pub(crate) fn fprop_card(&self, f: &FProp, id: ObjectId, c: &Characteristics, source: ObjectId, you: PlayerId, x: Option<u32>) -> bool {
        let o = self.obj(id);
        let in_combat = |f: &dyn Fn(&crate::state::Combat) -> bool| self.combat.as_ref().is_some_and(f);
        match f {
            // 正在施放、还没放上堆叠的那张照咒语看：「反咒语保护」列目标时就得挡住它
            FProp::InZone(z) => self.last_zone(id) == *z || (*z == Zone::Stack && crate::track::casting_player(id).is_some()),
            // 问的是这张实体牌此刻在哪：点名的是换区前的旧对象（记住的目标）时顺着换区链看现在那个
            FProp::InRealZone(z) => self.obj(self.latest(id)).zone == *z,
            FProp::Stat { stat, cmp, rhs } => {
                if matches!(stat, Stat::Power | Stat::Toughness) && c.power.is_none() {
                    return false;
                }
                cmp.test(self.stat(id, c, *stat), self.filter_amount(rhs, source, you, x))
            }
            FProp::StatVs(a, cmp, b) => c.power.is_some() && cmp.test(self.stat(id, c, *a), self.stat(id, c, *b)),
            FProp::Odd(s, odd) => (self.stat(id, c, *s).rem_euclid(2) == 1) == *odd,
            FProp::Counters { kind, cmp, n } => cmp.test(o.counters.get(kind).copied().unwrap_or(0), self.filter_amount(n, source, you, x)),
            FProp::HasCounters => o.counters.values().any(|&n| n > 0),
            FProp::Historic => c.is(CardType::Artifact) || c.types.has_supertype(Supertype::Legendary) || c.types.has_subtype("Saga"),
            FProp::StartYourEngines => o.def.seat.engines && !c.abilities_removed,
            FProp::MostProminentTypeInLibrary => {
                let mut counts: std::collections::BTreeMap<&str, i32> = Default::default();
                for &x in &self.player(you).library {
                    let ch = self.chars(x);
                    if !ch.is(CardType::Creature) {
                        continue;
                    }
                    let mut seen: Vec<&str> = ch.types.subtypes.iter().map(String::as_str).filter(|s| crate::filter::valid::is_creature_type(s)).collect();
                    seen.sort();
                    seen.dedup();
                    for s in seen {
                        *counts.entry(s).or_insert(0) += 1;
                    }
                }
                let Some(&most) = counts.values().max() else { return false };
                c.has(&crate::card::Keyword::Changeling) || c.types.subtypes.iter().any(|s| counts.get(s.as_str()) == Some(&most))
            }
            FProp::TopOfLibrary(v) => o.zone == crate::state::Zone::Library && self.player(o.owner).library.iter().rev().find(|&&x| self.card_matches(v, x, source, you)) == Some(&id),
            FProp::Permanent => c.types.is_permanent(),
            FProp::Border(b) => o.def.border == *b,
            FProp::ChosenSector => self.obj(source).ext.chosen_sector.is_some_and(|s| o.ext.sector == Some(s)),
            FProp::DifferentSector => self.obj(source).ext.sector != o.ext.sector,
            FProp::Outlaw => ["Assassin", "Mercenary", "Pirate", "Rogue", "Warlock"].iter().any(|s| crate::filter::valid::has_subtype(c, s)),
            FProp::Party => ["Cleric", "Rogue", "Warrior", "Wizard"].iter().any(|s| crate::filter::valid::has_subtype(c, s)),
            FProp::MonoColor => c.colors.len() == 1,
            FProp::CouldCastTiming => !self.split_second_active() && self.cast_timing_ok(you, id, &crate::decision::Choices::default()),
            FProp::AllColors => c.colors.len() == 5,
            FProp::Enchanted => self.attached_things(id).any(|a| self.is_aura_obj(a)),
            FProp::Equipped => self.attached_things(id).any(|a| self.is_equipment_obj(a)),
            FProp::Enchanting => self.attached_to_or_was(id).is_some() && self.is_aura_obj(id),
            FProp::Equipping => self.attached_to_or_was(id).is_some() && self.is_equipment_obj(id),
            FProp::Modified => {
                o.counters.values().any(|&n| n > 0)
                    || self.attached_things(id).any(|a| self.is_equipment_obj(a) || (self.is_aura_obj(a) && self.obj(a).controller == o.controller))
            }
            FProp::AttachedToSource => self.attached_or_was(id, source),
            // 结附在牌手身上的（诅咒）看那位牌手：「结附于该牌手的诅咒数量」
            FProp::AttachedTo(v) => match self.seat.curses.get(&id) {
                Some(&p) => self.player_matches_from(v, p, you, Some(source)),
                None => self.attached_to_or_was(id).is_some_and(|t| self.card_matches_x(v, t, source, you, x)),
            },
            FProp::EnteredThisTurn(z) => self.entered_this_turn(id) && z.map_or(true, |z| self.last_zone(id) == z),
            FProp::EnteredFrom(z) => self.entered_this_turn(id) && self.track.came_from.get(&id) == Some(z),
            FProp::WasCast { from, by_you, whose } => match self.cast_info(id) {
                None => false,
                Some((caster, zone)) => {
                    (!*by_you || caster == you)
                        && from.map_or(true, |f| zone == Some(f))
                        // 区的主人就是牌的主人：Your＝来源操控者的区；Their＝施放者自己的区（谁的咒语都算，不是「别人的区」）
                        && whose.map_or(true, |mine| o.owner == if mine { you } else { caster })
                }
            },
            FProp::FromStartingDeck => !self.outside_starting_deck(id, o.controller),
            FProp::WasDealtDamage => self.track.damage.iter().any(|(_, t, n, _)| *t == Target::Object(id) && *n > 0),
            FProp::DamagedBy(from) => {
                let sources: Vec<ObjectId> = self.track.damage.iter().filter(|(_, t, n, _)| *t == Target::Object(id) && *n > 0).map(|(s, ..)| *s).collect();
                match from {
                    None => sources.contains(&source),
                    Some(DamageFrom::Who(w)) => self.filter_who(w, source, you, x).iter().any(|d| sources.contains(d)),
                    Some(DamageFrom::Valid(v)) => sources.iter().any(|&s| self.card_matches_x(v, s, source, you, x)),
                }
            }
            FProp::DamagedSource => self.track.damage.iter().any(|(s, t, n, _)| *s == id && *t == Target::Object(source) && *n > 0),
            FProp::DealtDamage(to) => self.track.damage.iter().any(|(s, t, n, _)| {
                *s == id
                    && *n > 0
                    && match to {
                        DealtTo::Any => true,
                        DealtTo::You => *t == Target::Player(you),
                        DealtTo::Opponent => matches!(t, Target::Player(p) if *p != you),
                    }
            }),
            // 放逐记在做事的来源名下（效果对象记它的来源），两种写法都对着来源的宿主比；掘穴放逐的（暗流摄政龙）也算随它放逐的。
            // 咒语正在进场（进场指示物的替代效果里）时记录还挂在堆叠上那个旧对象名下：旧对象换成了来源也认
            FProp::ExiledWithSource { .. } => {
                let host = self.effect_host(source);
                o.zone == Zone::Exile
                    && (self.track.exiled_with.get(&id).is_some_and(|&v| self.exiled_with_linked(id, v, host))
                        || self.track.delved.get(&id).is_some_and(|&v| v == host || self.obj(v).moved_to == Some(host)))
            }
            FProp::FaceDown => o.form.face_down,
            FProp::FaceUp => !o.form.face_down,
            FProp::BlockingSource => in_combat(&|cb| cb.blocks.iter().any(|&(b, a)| b == id && a == source)),
            FProp::BlockedBySource => in_combat(&|cb| cb.blocks.iter().any(|&(b, a)| b == source && a == id)),
            FProp::Blocked => in_combat(&|cb| cb.blocked.contains(&id)),
            FProp::AttackingYou => in_combat(&|cb| cb.attackers.iter().any(|&(a, t)| a == id && t == Target::Player(you))),
            FProp::AttackingAlone => in_combat(&|cb| cb.attackers.len() == 1 && cb.attackers[0].0 == id),
            FProp::CanBeTargetedByTriggeredSpell => {
                let item = self.seat_ctx_item(source, you);
                item.ctx.card.and_then(|c| self.stack_pos(c)).map(|p| self.stack[p].clone()).is_some_and(|sp| {
                    let ctl = sp.controller;
                    sp.ability.as_ref().is_some_and(|a| a.slots.iter().any(|s| self.legal_targets(s, sp.source, ctl).contains(&Target::Object(id))))
                })
            }
            FProp::CanPayManaCost => {
                let serial = self.seat_ctx_item(source, you).ctx.serial;
                self.ability_mana_can_pay(serial, &self.obj(id).def.mana_cost)
            }
            FProp::EnlistedThisCombat => self.track.enlisted.contains(&id),
            FProp::AttackedThisTurn => self.track.attacks.iter().any(|(a, _)| *a == id),
            FProp::CounterPutByYouThisTurn => self.counter_put_by_this_turn(id, you),
            FProp::StartedTurnUntapped => self.track.started_untapped.contains(&id),
            FProp::FoughtSinceYourUpkeep => self.fought_since_upkeep(id, you),
            FProp::Boon => self.flow3.boons.contains(&id),
            FProp::Delved => o.zone == Zone::Exile && self.track.delved.get(&id) == Some(&source),
            FProp::AttackedLastTurn => self.track.attacked_last_turn.get(&o.controller).is_some_and(|v| v.contains(&id)),
            FProp::BlockedThisTurn => self.track.blocks.iter().any(|(b, _)| *b == id),
            FProp::HasXCost => o.def.mana_cost.x > 0,
            FProp::SharesCreatureType(w) => {
                let others: Vec<ObjectId> = match w {
                    None => vec![source],
                    Some(w) => self.filter_who(w, source, you, x),
                };
                others.iter().any(|&other| {
                    let oc = self.chars(other);
                    c.types.subtypes.iter().any(|s| crate::filter::valid::is_creature_type(s) && crate::filter::valid::has_subtype(&oc, s))
                        || (c.has(&Keyword::Changeling) && oc.types.subtypes.iter().any(|s| crate::filter::valid::is_creature_type(s)))
                        || (oc.has(&Keyword::Changeling) && c.types.subtypes.iter().any(|s| crate::filter::valid::is_creature_type(s)))
                        || (c.has(&Keyword::Changeling) && oc.has(&Keyword::Changeling))
                })
            }
            FProp::SameName(w) => {
                let others: Vec<ObjectId> = match w {
                    None => vec![source],
                    Some(w) => self.filter_who(w, source, you, x),
                };
                others.iter().any(|&other| self.share_name(self.chars(other), c))
            }
            FProp::SharesCardType(w) => self.filter_who(w, source, you, x).iter().any(|&other| c.types.types.iter().any(|t| self.chars(other).is(*t))),
            FProp::SharesCardTypeWithTopOfLibraries => self.players.iter().filter_map(|p| p.library.last().copied()).any(|top| c.types.types.iter().any(|t| self.chars(top).is(*t))),
            FProp::SharesColor(w) => self.filter_who(w, source, you, x).iter().any(|&other| c.colors.iter().any(|col| self.chars(other).has_color(*col))),
            FProp::NoAbilities => {
                c.abilities_removed
                    || (c.keywords.is_empty()
                        && c.granted.is_empty()
                        && o.def.activated.is_empty()
                        && o.def.mana_abilities.is_empty()
                        && o.def.triggers.is_empty()
                        && o.def.statics.is_empty()
                        && o.def.replacements.is_empty()
                        && o.def.spell.as_ref().map_or(true, |s| s.nodes.is_empty() && s.slots.is_empty()))
            }
            FProp::HasKind(k) => c.keywords.iter().any(|x| x.same_kind(k)),
            FProp::Extreme { stat, least, among } => {
                if !c.is(CardType::Creature) {
                    return false;
                }
                let players: Option<Vec<PlayerId>> = among.as_ref().map(|w| {
                    let (xx, ctx) = self.filter_frame(source, x);
                    self.who_at(w, source, you, xx, &ctx)
                        .into_iter()
                        .map(|t| match t {
                            Target::Player(p) => p,
                            Target::Object(o) => self.obj(o).controller,
                        })
                        .collect()
                });
                if players.as_ref().is_some_and(|ps| !ps.contains(&o.controller)) {
                    return false;
                }
                let mine = self.stat(id, c, *stat);
                self.battlefield.iter().filter(|&&b| b != id && self.chars(b).is(CardType::Creature) && players.as_ref().map_or(true, |ps| ps.contains(&self.obj(b).controller))).all(|&b| {
                    let v = self.stat(b, &self.chars(b), *stat);
                    if *least {
                        v >= mine
                    } else {
                        v <= mine
                    }
                })
            }
            FProp::TopGraveyard => o.zone == Zone::Graveyard && self.player(o.owner).graveyard.last() == Some(&id),
            FProp::BottomGraveyard => o.zone == Zone::Graveyard && self.player(o.owner).graveyard.first() == Some(&id),
            FProp::TopGraveyardCreature => {
                o.zone == Zone::Graveyard && self.player(o.owner).graveyard.iter().rev().find(|&&g| self.chars(g).is(CardType::Creature)) == Some(&id)
            }
            FProp::TargetedBy => self.resolving.as_ref().is_some_and(|r| r.item.targets.iter().flatten().any(|t| *t == Target::Object(id))),
            FProp::Renowned => o.ext.renowned,
            FProp::Named(n) => self.has_name(c, n),
            FProp::NotChosenCard => !self.memory(source).is_some_and(|m| m.chosen_cards.contains(&id)),
            FProp::AdventureCard => o.card.layout == crate::card::Layout::Adventure,
            // 光有点名、后面没有属性（`AttachedTo ParentTarget`）：就是那个对象本身，不是「点名的有东西就行」
            FProp::Rel { who, props } if props.is_empty() => self.filter_who(who, source, you, x).contains(&id),
            FProp::Rel { who, props } => self.filter_who(who, source, you, x).into_iter().any(|r| props.iter().all(|p| self.prop_matches_card(p, id, c, r, you, x))),
            FProp::DefinedTargeted => {
                let (_, _) = (source, you);
                self.resolving.as_ref().is_some_and(|r| r.item.targets.iter().flatten().any(|t| *t == Target::Object(id)))
                    || self.placing.as_ref().is_some_and(|p| p.targets.iter().flatten().any(|t| *t == Target::Object(id)))
            }
            FProp::BlockingTriggeredAttacker => {
                let (_, ctx) = self.filter_frame(source, x);
                ctx.attacker.is_some_and(|a| self.combat.as_ref().is_some_and(|cb| cb.blocks.iter().any(|&(b, t)| b == id && t == a)))
            }
            FProp::Suspended => o.ext.suspended,
            FProp::Warped => o.zone == crate::state::Zone::Exile && o.ext.warped_turn.is_some(),
            FProp::CastWith(alt) => o.ext.alt.map(crate::decision::AltCast::kind) == Some(*alt),
            FProp::Goaded => self.is_goaded(id),
            FProp::HasBasicLandType => ["Plains", "Island", "Swamp", "Mountain", "Forest"].iter().any(|b| c.types.has_subtype(b)),
            FProp::HasManaAbility => !self.mana_abilities_of(id).is_empty(),
            FProp::DrawnThisTurn => self.track.drawn.contains(&id),
            FProp::DiscardedThisTurn => self.track.discarded.iter().any(|(_, d)| *d == id),
            FProp::AttackedThisCombat => in_combat(&|cb| cb.attackers.iter().any(|(a, _)| *a == id)),
            FProp::BlockingWho(w) => {
                let who = self.filter_who(w, source, you, x);
                self.track.blocks.iter().any(|(b, a)| *b == id && who.contains(a))
            }
            FProp::BlockedByWho(w) => {
                let who = self.filter_who(w, source, you, x);
                self.track.blocks.iter().any(|(b, a)| *a == id && who.contains(b))
            }
            FProp::SameNameIn { zones, yours } => self
                .cards_in_zones(zones)
                .into_iter()
                .any(|g| g != id && (!*yours || self.obj(g).owner == you) && self.share_name(self.chars(g), c)),
            FProp::FirstTurnControlled => self.first_turn_controlled(id),
            FProp::ThisTurnCast => self.cast_info(id).is_some() && self.entered_this_turn(id),
            FProp::Foretold => o.ext.foretold_turn.is_some() || o.ext.alt == Some(crate::decision::AltCast::Foretold),
            FProp::DoubleFaced => matches!(o.card.layout, crate::card::Layout::Transform | crate::card::Layout::Modal),
            FProp::AttackedYouThisTurn => self.track.attacks.iter().any(|&(a, t)| a == id && self.defending_player(t) == you),
            FProp::AttackingYouOrYourPw => in_combat(&|cb| cb.attackers.iter().any(|&(a, t)| a == id && match t {
                Target::Player(p) => p == you,
                Target::Object(pw) => self.chars(pw).is(CardType::Planeswalker) && self.obj(pw).controller == you,
            })),
            FProp::GotBlockedThisTurn => self.track.blocks.iter().any(|&(_, a)| a == id),
            FProp::BlockedBySourceThisTurn => self.track.blocks.iter().any(|&(b, a)| a == id && b == source),
            FProp::HasNonManaActivated => !self.activated_of(id).is_empty(),
            FProp::AttachedByValid(v) => self.attached_things(id).any(|a| self.card_matches_x(v, a, source, you, x)),
            FProp::EnchantedByValid(v) => self.attached_things(id).any(|a| self.is_aura_obj(a) && self.card_matches_x(v, a, source, you, x)),
            FProp::AttackingPlayer(v) => in_combat(&|cb| cb.attackers.iter().any(|&(a, t)| a == id && self.player_matches_from(v, self.defending_player(t), you, Some(source)))),
            FProp::IsWho(w) => self.filter_who(w, source, you, x).contains(&id),
            FProp::Fxp(f) => self.fxp_prop(f, id, source, you),
        }
    }
}
