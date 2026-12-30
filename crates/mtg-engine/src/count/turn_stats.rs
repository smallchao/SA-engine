//! 计数长尾（card/count/turn_stats.rs）取值：大多读对局史（crate::track）。

use crate::card::count::turn_stats::{Flag, MoreCount, MorePQty};
use crate::card::{CardType, CounterKind};
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, Target, TriggerCtx, Zone};

const PARTY: [&str; 4] = ["Cleric", "Rogue", "Warrior", "Wizard"];

impl Game {
    pub(crate) fn eval_more(&self, m: &MoreCount, source: ObjectId, you: PlayerId, x: u32, ctx: &TriggerCtx) -> i32 {
        match m {
            MoreCount::AttackersDeclared => self.attackers_declared_by(you),
            MoreCount::Entered { to, from, valid } => self
                .entered_this_turn_ids()
                .filter(|&id| self.last_zone(id) == *to && from.map_or(true, |f| self.track.came_from.get(&id) == Some(&f)))
                .filter(|&id| self.card_matches(valid, id, source, you))
                .count() as i32,
            MoreCount::LeftBattlefield(v) => self.track.left_battlefield.iter().filter(|&&id| self.card_matches(v, id, source, you)).count() as i32,
            MoreCount::LeftGraveyard(v) => self.track.left_graveyard.iter().filter(|&&id| self.card_matches(v, id, source, you)).count() as i32,
            MoreCount::If { flag, then, els } => {
                let e = if self.flag(flag, source, you) { then } else { els };
                self.eval_expr(e, source, you, x, ctx)
            }
            MoreCount::Party => self.party_size(you),
            MoreCount::ResolvedThisTurn => self.resolved_this_turn(source),
            MoreCount::YourCounters(k) => self.player_counter_count(you, k),
            MoreCount::OppPoison => self.opponents(you).into_iter().map(|p| self.player_counter(p, &CounterKind::Named("POISON".into()))).sum(),
            MoreCount::PiledGuessed => self.mem.turn.piled_guessed as i32,
            MoreCount::NotedNumber => self.mem.noted_numbers.get(&source).copied().unwrap_or(0),
            MoreCount::Intensity => self.intensity(source).unwrap_or(0),
            MoreCount::DraftNotesHighest(name) => self.deck_note_highest(you, name),
            MoreCount::DraftNotesCount(name) => self.deck_note_count(you, name),
            MoreCount::YourTurns => self.track.turns_taken.get(&you).copied().unwrap_or(0) as i32,
            MoreCount::ActivePlayerTurns => self.track.turns_taken.get(&self.active).copied().unwrap_or(0) as i32,
            MoreCount::TurnsSinceForetold => self.cnt_turns_since_foretold(source, you),
            MoreCount::StartingSideboardSize => self.cnt_starting_side(you),
            MoreCount::DamageDoneByThisTurn => self.track.damage.iter().filter(|(s, ..)| *s == source).map(|(_, _, n, _)| *n).sum(),
            MoreCount::SourceColors => self.chars(source).colors.len() as i32,
            MoreCount::TopOfLibraryCmc => self.player(you).library.last().map_or(0, |&c| self.mana_value_of(c) as i32),
            MoreCount::TimesKicked => {
                let kicked = self.resolving.as_ref().filter(|r| r.item.source == source).map_or(self.obj(source).kicked, |r| r.item.kicked);
                self.kw_count(&crate::card::keyword::rare::KwCount::TimesKicked, source).max(kicked as i32)
            }
            // 只在逐个对象取值的地方有意义（见 Game::own_amount）
            MoreCount::OwnPower | MoreCount::OwnToughness => 0,
            MoreCount::Converge => self.converge_of(source),
            MoreCount::ManaColorsProducible { untapped_only } => {
                let abilities: Vec<crate::card::ManaAbility> = self
                    .permanents_of(you)
                    .into_iter()
                    .filter(|&p| !*untapped_only || !self.obj(p).tapped)
                    .flat_map(|p| self.mana_abilities_of(p))
                    .collect();
                crate::mana::Color::ALL.iter().filter(|&&c| abilities.iter().any(|m| m.produce.can_make(Some(c)))).count() as i32
            }
            MoreCount::DamageReceivedThisTurn => self.track.damage.iter().filter(|(_, t, ..)| *t == Target::Object(source)).map(|(_, _, n, _)| *n).sum(),
            MoreCount::ManaSpent(v) => self.mana_spent_of(source, v.as_ref(), you),
            MoreCount::XColorPaid(cols) => self.track.spent.get(&source).map_or(0, |s| {
                let x = s.x_colors();
                cols.iter().map(|&i| x[i]).sum::<u32>() as i32
            }),
            MoreCount::InAllHands => self.players.iter().map(|p| p.hand.len() as i32).sum(),
            MoreCount::DomainActive => {
                let basics = ["Plains", "Island", "Swamp", "Mountain", "Forest"];
                let lands: Vec<ObjectId> = self.permanents_of(self.active).into_iter().filter(|&p| self.chars(p).is(CardType::Land)).collect();
                basics.iter().filter(|b| lands.iter().any(|&l| crate::filter::valid::has_subtype(&self.chars(l), b))).count() as i32
            }
        }
    }

    /// 编号不小于本回合起点的对象：本回合进入所在区（或离开前所在区）的。
    fn entered_this_turn_ids(&self) -> impl Iterator<Item = ObjectId> + '_ {
        (self.track.turn_first..self.objects.len() as u32).map(ObjectId)
    }

    fn attackers_declared_by(&self, p: PlayerId) -> i32 {
        let mut v: Vec<ObjectId> = self.track.attacks.iter().map(|(a, _)| *a).filter(|&a| self.obj(a).controller == p).collect();
        v.sort();
        v.dedup();
        v.len() as i32
    }

    fn flag(&self, f: &Flag, source: ObjectId, you: PlayerId) -> bool {
        match f {
            Flag::Morbid => self.mem.turn.to_graveyard.iter().any(|&id| self.chars(id).is(CardType::Creature)),
            // 空洞：本回合有非地永久物离场，或有咒语以跃迁施放（施放时堆叠上那个对象记着跃迁）
            Flag::Void => {
                self.track.left_battlefield.iter().any(|&id| !self.chars(id).is(CardType::Land))
                    || self.mem.turn.cast.iter().any(|&c| self.obj(c).ext.alt == Some(crate::decision::AltCast::Warp))
            }
            Flag::StartingPlayer => self.first_player == you,
            Flag::Landfall => self.entered_this_turn_ids().any(|id| self.last_zone(id) == Zone::Battlefield && self.obj(id).controller == you && self.chars(id).is(CardType::Land)),
            Flag::CastFrom { zone, your, by_you } => match self.cast_info(source) {
                Some((caster, Some(z))) => z == *zone && (!*by_you || caster == you) && (!*your || self.obj(source).owner == you),
                _ => false,
            },
            Flag::CommittedCrime => self.track.crimes.get(&you).copied().unwrap_or(0) > 0,
            Flag::Revolt => self.track.left_battlefield.iter().any(|&id| self.obj(id).controller == you),
            Flag::CastWith(alt) => self.obj(source).ext.alt.map(crate::decision::AltCast::kind) == Some(*alt),
            Flag::Night => self.day_night.day == Some(false),
            Flag::AllFourBend => self.mem.turn.bends.get(&you).copied().unwrap_or(0) == 0b1111,
            Flag::OptionalPaid => self.obj(source).ext.optional_paid || crate::track::casting_optional_paid(source),
            // 「若付了它的潜行／潜伏费用」：付的是牌自己写的那种替代费用。卡面静态写的（「你可以改付 {1}{B}」）只认那一条，
            // 别的办法（别人给的闪击……）不算
            Flag::AltCost => {
                let o = self.obj(source);
                let printed = o.def.statics.iter().any(|s| matches!(s.def, crate::card::StaticDef::AlternativeCost { .. }));
                o.ext.alt.is_some_and(|a| matches!(a, crate::decision::AltCast::Static(_)) || !printed && a.any_zone())
            }
            Flag::UrzaLands => ["Mine", "Power-Plant", "Tower"].iter().all(|t| self.permanents_of(you).into_iter().any(|p| self.chars(p).is(CardType::Land) && self.chars(p).types.has_subtype(t))),
            Flag::Adamant(c, n) => self.track.spent.get(&source).is_some_and(|s| s.colors[c.index()] >= *n),
            // 进战场后不再记得施放的时机：只认还在堆叠上的
            Flag::CastInOwnMain => self.cast_info(source).is_some() && self.active == you && self.step.is_main(),
        }
    }

    /// 队伍（700.8）：僧侣、浪客、战士、法术师各至多一个，一个生物只能占一个位置。
    fn party_size(&self, you: PlayerId) -> i32 {
        let roles: Vec<u8> = self
            .permanents_of(you)
            .into_iter()
            .filter(|&p| self.chars(p).is(CardType::Creature))
            .map(|p| {
                let c = self.chars(p);
                PARTY.iter().enumerate().filter(|(_, r)| crate::filter::valid::has_subtype(&c, r)).fold(0u8, |m, (i, _)| m | (1 << i))
            })
            .filter(|&m| m != 0)
            .collect();
        // 每个生物至多占一个位置：枚举 4 个位置的子集，看能不能一一对上（二分匹配，规模很小）
        let mut best = 0;
        for set in 0u8..16 {
            let need: Vec<usize> = (0..4).filter(|i| set & (1 << i) != 0).collect();
            if need.len() <= best {
                continue;
            }
            if assign(&need, &roles, &mut vec![false; roles.len()]) {
                best = need.len();
            }
        }
        best as i32
    }

    pub(crate) fn eval_more_pqty(&self, q: &MorePQty, p: PlayerId, source: ObjectId) -> i32 {
        let t = &self.mem.turn;
        match q {
            MorePQty::Counters(k) => self.player_counter_count(p, k),
            MorePQty::DiscardedThisTurn => self.track.discarded.iter().filter(|(who, _)| *who == p).count() as i32,
            MorePQty::SacrificedThisTurn(v) => self.track.sacrificed.iter().filter(|(who, c)| *who == p && self.card_matches(v, *c, source, p)).count() as i32,
            MorePQty::LifeLostThisTurn => t.life_lost.get(&p).copied().unwrap_or(0),
            MorePQty::LifeGainedThisTurn => t.life_gained.get(&p).copied().unwrap_or(0),
            MorePQty::AttackersDeclared => self.attackers_declared_by(p),
            MorePQty::LandsPlayed => self.player(p).lands_played as i32,
            MorePQty::LandsPlayedFromExile => t.lands_played_from.iter().filter(|(who, z, _)| *who == p && *z == Zone::Exile).count() as i32,
            MorePQty::LandsPlayedNotFromOwnHand => t.lands_played_from.iter().filter(|(who, z, owner)| *who == p && (*z != Zone::Hand || *owner != p)).count() as i32,
            MorePQty::DamageThisTurn => self.track.damage.iter().filter(|(_, tg, ..)| *tg == Target::Player(p)).map(|(_, _, n, _)| *n).sum(),
            MorePQty::CardsDrawnThisTurn => t.drew.get(&p).copied().unwrap_or(0),
        }
    }
}

impl Game {
    /// 数值里有「它自己的攻击力」这种要逐个对象取值的写法吗。
    pub(crate) fn is_own_amount(a: &crate::card::Amount) -> bool {
        matches!(a, crate::card::Amount::Expr(e) if own_part(e).is_some())
    }

    /// 对某个受影响的对象取值：「它自己的攻击力」取它的（「变成三倍」＝加上它的两倍），其余照常。
    pub(crate) fn own_amount(&self, a: &crate::card::Amount, id: ObjectId, item: &crate::state::StackItem) -> i32 {
        if let crate::card::Amount::Expr(e) = a {
            if let Some((power, times)) = own_part(e) {
                let c = self.chars(id);
                return times * if power { c.power } else { c.toughness }.unwrap_or(0);
            }
        }
        self.amount(a, item)
    }
}

/// 「它自己的攻防」（可以再乘 2）：返回（是不是攻击力, 乘几）。
fn own_part(e: &crate::card::count::CountExpr) -> Option<(bool, i32)> {
    use crate::card::count::{CountExpr, MathOp};
    match e {
        CountExpr::More(m) => match **m {
            MoreCount::OwnPower => Some((true, 1)),
            MoreCount::OwnToughness => Some((false, 1)),
            _ => None,
        },
        CountExpr::Math(inner, MathOp::Twice) => own_part(inner).map(|(p, k)| (p, k * 2)),
        _ => None,
    }
}

impl Game {
    /// 施放它时付的法术力有几种颜色。
    pub(crate) fn converge_of(&self, card: ObjectId) -> i32 {
        self.track.spent.get(&card).map_or(0, |s| s.colors[..5].iter().filter(|&&n| n > 0).count() as i32)
    }

    /// 施放它时付了几点法术力；带筛选时只数来源符合的那几点。
    pub(crate) fn mana_spent_of(&self, card: ObjectId, valid: Option<&crate::card::ValidExpr>, you: PlayerId) -> i32 {
        let Some(s) = self.track.spent.get(&card) else { return 0 };
        match valid {
            None => s.colors.iter().sum::<u32>() as i32,
            Some(v) => s.sources.iter().filter(|&&src| self.card_matches(v, src, card, you)).count() as i32,
        }
    }
}

fn assign(need: &[usize], roles: &[u8], used: &mut Vec<bool>) -> bool {
    let Some((&first, rest)) = need.split_first() else { return true };
    for i in 0..roles.len() {
        if !used[i] && roles[i] & (1 << first) != 0 {
            used[i] = true;
            if assign(rest, roles, used) {
                return true;
            }
            used[i] = false;
        }
    }
    false
}
