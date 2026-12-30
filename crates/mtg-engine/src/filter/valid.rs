//! 对着局面判断筛选条件、算数值。

use crate::card::ability::Amount;
use crate::card::filter::valid::{Alt, Base, Prop, ValidExpr};
use crate::card::{CardType, Keyword, TargetSlot};
use crate::ids::{ObjectId, PlayerId};
use crate::statics::layers::Characteristics;
use crate::state::{Game, Target, TriggerCtx, Zone};

pub fn is_creature_type(s: &str) -> bool {
    static CREATURE_TYPES: std::sync::OnceLock<mtg_meter::HashSet<&'static str>> = std::sync::OnceLock::new();
    CREATURE_TYPES.get_or_init(|| include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/data/creature_types.txt")).lines().map(str::trim).collect()).contains(s) || crate::card::diy_types::is_creature_type(s)
}

/// 有这个子类别；千变（702.73）的生物算有所有生物类别。
pub fn has_subtype(c: &Characteristics, s: &str) -> bool {
    c.types.has_subtype(s) || (c.has(&Keyword::Changeling) && is_creature_type(s))
}

impl Game {
    /// 牌（对象）符不符合筛选。`source`／`controller` 是「你」和「自己」的参照。
    pub fn card_matches(&self, v: &ValidExpr, id: ObjectId, source: ObjectId, controller: PlayerId) -> bool {
        self.card_matches_with(v, id, source, controller, None)
    }

    /// 同上，特征值可以由调用方给（层系统算到一半时用）。
    pub(crate) fn card_matches_with(&self, v: &ValidExpr, id: ObjectId, source: ObjectId, controller: PlayerId, chars: Option<&Characteristics>) -> bool {
        let c = chars.unwrap_or_else(|| self.chars(id));
        v.alts.iter().any(|a| self.alt_matches_card(a, id, c, source, controller, None))
    }

    /// 同上；`x` 是还没上堆叠的咒语或异能宣告的 X（施放、起动时校验目标用）。
    pub fn card_matches_x(&self, v: &ValidExpr, id: ObjectId, source: ObjectId, controller: PlayerId, x: Option<u32>) -> bool {
        let c = self.chars(id);
        v.alts.iter().any(|a| self.alt_matches_card(a, id, c, source, controller, x))
    }

    fn alt_matches_card(&self, a: &Alt, id: ObjectId, c: &Characteristics, source: ObjectId, you: PlayerId, x: Option<u32>) -> bool {
        let o = self.obj(id);
        let base_ok = match &a.base {
            Base::Card => true,
            // 不在战场上的就是「永久物牌」（110.4a）：恶意隆响从亮出的牌里挑永久物牌
            Base::Permanent => match o.zone {
                Zone::Battlefield => true,
                Zone::Gone => self.was_on_battlefield(id),
                _ => c.types.is_permanent(),
            },
            Base::Type(t) => c.is(*t),
            Base::Subtype(s) => has_subtype(c, s),
            Base::Player => false,
            Base::Any => c.is(CardType::Creature) || c.is(CardType::Planeswalker) || c.is(CardType::Battle),
        };
        base_ok && a.props.iter().all(|p| self.prop_matches_card(p, id, c, source, you, x))
    }

    fn was_on_battlefield(&self, id: ObjectId) -> bool {
        // 离场对象：换区底层记着它离开前在哪（state::move_card_raw）
        self.last_zone(id) == Zone::Battlefield
    }

    fn controller_or_caster(o: &crate::state::Obj) -> PlayerId {
        if matches!(o.zone, Zone::Battlefield | Zone::Stack) {
            return o.controller;
        }
        crate::track::casting_player(o.id).unwrap_or(o.controller)
    }

    pub(crate) fn prop_matches_card(&self, p: &Prop, id: ObjectId, c: &Characteristics, source: ObjectId, you: PlayerId, x: Option<u32>) -> bool {
        let o = self.obj(id);
        let src = self.obj(source);
        match p {
            // 正要施放的牌（还没上堆叠）按施放者算：从别人的坟场、放逐区施放时，咒语是施放者操控的（601.2a）
            Prop::YouCtrl => Self::controller_or_caster(o) == you,
            Prop::OppCtrl => self.is_opponent(you, Self::controller_or_caster(o)),
            Prop::YouOwn => o.owner == you,
            Prop::OppOwn => self.is_opponent(you, o.owner),
            Prop::Itself => id == source,
            // 来源已离场（死去触发记的是旧编号）：它换区成的那张牌仍是「它自己」，
            // 回收秘耳「另一张神器牌」不含坟场里的自己
            Prop::Other => id != source && !(src.zone == Zone::Gone && src.moved_to == Some(id)),
            Prop::Type(t) => c.is(*t),
            Prop::NonType(t) => !c.is(*t),
            Prop::Subtype(s) => has_subtype(c, s),
            Prop::NonSubtype(s) => !has_subtype(c, s),
            Prop::Supertype(s) => c.types.has_supertype(*s),
            Prop::NonSupertype(s) => !c.types.has_supertype(*s),
            // 作为伤害来源算无色的（crate::statics::colorless_as_damage_source）
            Prop::Color(col) => c.has_color(*col) && !self.colorless_as_damage_source(id),
            Prop::NonColor(col) => !c.has_color(*col) || self.colorless_as_damage_source(id),
            Prop::Colorless => c.colors.is_empty() || self.colorless_as_damage_source(id),
            Prop::Multicolor => c.colors.len() > 1 && !self.colorless_as_damage_source(id),
            Prop::Attacking => self.combat.as_ref().is_some_and(|cb| cb.attackers.iter().any(|(a, _)| *a == id)),
            Prop::Blocking => self.combat.as_ref().is_some_and(|cb| cb.blocks.iter().any(|(b, _)| *b == id)),
            Prop::Tapped => o.tapped,
            Prop::Untapped => !o.tapped,
            Prop::Token => o.token || o.token_card,
            Prop::NonToken => !(o.token || o.token_card),
            Prop::With(k) => c.has(k),
            Prop::Without(k) => !c.has(k),
            Prop::Power(cmp, n) => c.power.is_some_and(|x| cmp.test(x, *n)),
            Prop::Toughness(cmp, n) => c.toughness.is_some_and(|x| cmp.test(x, *n)),
            // 与筛选里其余的法术力值同一个口（转化双面牌背面、堆叠上的 X，crate::faces）
            Prop::Cmc(cmp, n) => cmp.test(self.mana_value_of(id) as i32, *n),
            // 效果变成的灵气（触手虫、云之形）也算
            Prop::EnchantedBy => (src.def.is_aura() || self.chars(source).types.has_subtype("Aura")) && self.worn_by(source, id),
            // 不看来源印刷的是不是武具：中途变成武具的（伊雷岩变成永炽剑）照样佩带着它、加成照给；
            // 不再是武具的会自己解开（301.5c），结附着就说明它是
            Prop::EquippedBy => self.worn_by(source, id),
            Prop::AttachedBy => self.worn_by(source, id),
            Prop::Kicked => o.kicked,
            Prop::TopLibrary => o.zone == Zone::Library && self.player(o.owner).library.last() == Some(&id),
            Prop::Unblocked => {
                // 511.1 / 511.3 / 702.49a：战斗结束步骤期间进攻生物仍处于「进攻且未受阻挡」状态，直到该步骤结束，忍术／潜袭合法
                matches!(self.step, crate::state::Step::DeclareBlockers | crate::state::Step::FirstStrikeDamage | crate::state::Step::CombatDamage | crate::state::Step::EndCombat)
                    && self.combat.as_ref().is_some_and(|cb| cb.attackers.iter().any(|(a, _)| *a == id) && !cb.blocked.contains(&id))
            }
            Prop::Beamable => !self.stx_cant_be_beamed_up(id),
            Prop::Not(inner) => !self.prop_matches_card(inner, id, c, source, you, x),
            Prop::Mem(m) => self.mem_prop_card(m, id, c, source, you),
            Prop::Kw(k) => self.kw_prop(k, id, source),
            Prop::Seat(s) => self.seat_prop_card(s, id, c, source, you),
            Prop::F(f) => self.fprop_card(f, id, c, source, you, x),
            Prop::X(xp) => self.xprop_card(xp, id, c, source, you, x),
            Prop::You | Prop::Opponent => false,
        }
    }

    pub fn player_matches(&self, v: &ValidExpr, p: PlayerId, you: PlayerId) -> bool {
        self.player_matches_from(v, p, you, None)
    }

    /// 同上；`source` 给了就能判「来源记住的牌手」这类属性。
    pub fn player_matches_from(&self, v: &ValidExpr, p: PlayerId, you: PlayerId, source: Option<ObjectId>) -> bool {
        v.alts.iter().any(|a| {
            matches!(a.base, Base::Player | Base::Any)
                && a.props.iter().all(|prop| self.player_prop(prop, p, you, source))
        })
    }

    /// 在场条件、`Count$Valid` 里写的牌手筛选（`Player.Opponent+HasCardsInGraveyard_Card_GE8`）：数符合的牌手。
    /// 只认写明是牌手的那几项，牌的那几项照旧数战场
    pub(crate) fn count_valid_players(&self, v: &ValidExpr, source: ObjectId, you: PlayerId) -> i32 {
        if !v.alts.iter().any(|a| a.base == Base::Player) {
            return 0;
        }
        self.players
            .iter()
            .filter(|pl| !pl.lost && v.alts.iter().any(|a| a.base == Base::Player && a.props.iter().all(|prop| self.player_prop(prop, pl.id, you, Some(source)))))
            .count() as i32
    }

    fn player_prop(&self, prop: &Prop, p: PlayerId, you: PlayerId, source: Option<ObjectId>) -> bool {
        match prop {
            Prop::You => p == you,
            Prop::Opponent => self.is_opponent(you, p),
            Prop::Mem(m) => source.is_some_and(|s| self.mem_prop_player(m, p, s)),
            Prop::Seat(s) => self.seat_prop_player(s, p, you, source),
            Prop::X(xp) => self.xprop_player(xp, p, you, source),
            Prop::Not(inner) => !self.player_prop(inner, p, you, source),
            Prop::F(f) => self.fxp_player_prop(f, p),
            // 来源是永久物或咒语，牌手总是「另一个」（「任意一个其他目标」）
            Prop::Other => true,
            // 牌手没有类别、颜色，也不是衍生物：「不是龙／恐龙的任意一个目标」照样能指牌手（怨怒迅猛龙）
            Prop::NonSubtype(_) | Prop::NonType(_) | Prop::NonSupertype(_) | Prop::NonColor(_) | Prop::NonToken => true,
            _ => false,
        }
    }

    pub fn target_matches(&self, v: &ValidExpr, t: Target, source: ObjectId, you: PlayerId) -> bool {
        match t {
            Target::Player(p) => !self.player(p).lost && self.player_matches_from(v, p, you, Some(source)),
            Target::Object(id) => self.card_matches(v, id, source, you),
        }
    }

    /// 某目标位此刻所有合法目标（115、702.11 辟邪、702.18 帷幕、702.16 保护）。
    pub fn legal_targets(&self, slot: &TargetSlot, source: ObjectId, you: PlayerId) -> Vec<Target> {
        self.legal_targets_x(slot, source, you, None)
    }

    /// 同上；`x` 是施放、起动时宣告的 X（目标条件里带 X 的要用它）。
    pub fn legal_targets_x(&self, slot: &TargetSlot, source: ObjectId, you: PlayerId, x: Option<u32>) -> Vec<Target> {
        self.legal_targets_as(slot, source, you, x, false)
    }

    /// 依次选目标（601.2c）时某目标位的候选：`chosen` 是前面的目标位已经选好的，筛选里提到「前面的目标」
    /// （「装备在那个生物上的武具」「那位牌手操控的生物」）照它取；再过目标位的附加限制（由前面目标点名的牌手操控……）。
    /// 逐位问目标的地方都走这里，别直接用 [`Game::legal_targets`]，那样第二个目标会悄悄选不到。
    pub(crate) fn legal_targets_after(&self, ab: &crate::card::Ability, si: usize, source: ObjectId, you: PlayerId, x: Option<u32>, chosen: &[Vec<Target>]) -> Vec<Target> {
        let Some(slot) = ab.slots.get(si) else { return vec![] };
        let chosen = &chosen[..si.min(chosen.len())];
        let legal = {
            let _chosen = crate::track::ChoosingGuard::enter(source, chosen);
            self.legal_targets_x(slot, source, you, x)
        };
        if self.tail_slot_has_rule(ab, si) {
            self.tail_filter_targets(ab, si, legal, source, you, &self.filter_frame(source, x).1, chosen)
        } else {
            legal
        }
    }

    /// 同上；`ability`：这是在给起动式异能选目标。来源牌可能还在手上（通联、循环），
    /// 光看它在哪个区分不出是施放还是起动，「反咒语保护」要靠这一位。
    pub(crate) fn legal_targets_as(&self, slot: &TargetSlot, source: ObjectId, you: PlayerId, x: Option<u32>, ability: bool) -> Vec<Target> {
        let _aiming = ability.then(|| crate::track::TargetingAbilityGuard::enter(source, true));
        let mut out = Vec::new();
        if slot.valid.allows_players() {
            for p in self.alive() {
                if self.player_matches_from(&slot.valid, p, you, Some(source)) && !self.cant_target_static(Target::Player(p), source, you) && !self.player_protected_from(p, source) && !self.player_untargetable(p, source, you) {
                    out.push(Target::Player(p));
                }
            }
        }
        if slot.valid.allows_cards() || slot.valid.alts.iter().any(|a| a.base == Base::Any) {
            let pool: Vec<ObjectId> = crate::filter::targets::slot_zones(slot)
                .into_iter()
                .flat_map(|z| match z {
                    Zone::Battlefield => self.battlefield.clone(),
                    Zone::Graveyard => self.players.iter().flat_map(|p| p.graveyard.iter().copied()).collect(),
                    Zone::Exile => self.players.iter().flat_map(|p| p.exile.iter().copied()).collect(),
                    Zone::Stack => self.stack_candidates(slot, you, source),
                    _ => vec![],
                })
                .collect();
            for id in pool {
                if self.card_matches_x(&slot.valid, id, source, you, x) && self.can_be_targeted_by(id, source, you, ability) && !self.stx_cant_target_only_by(id, slot) {
                    out.push(Target::Object(id));
                }
            }
        }
        out
    }

    pub fn target_still_legal(&self, slot: &TargetSlot, t: Target, source: ObjectId, you: PlayerId) -> bool {
        match t {
            Target::Player(p) => !self.player(p).lost && self.player_matches_from(&slot.valid, p, you, Some(source)) && !self.player_protected_from(p, source) && !self.player_untargetable(p, source, you),
            Target::Object(id) => {
                let in_zone = crate::filter::targets::slot_zones(slot).into_iter().any(|z| match z {
                    Zone::Stack => self.stack_target_ok(slot, id, you, source),
                    z => self.obj(id).zone == z,
                });
                in_zone && self.card_matches(&slot.valid, id, source, you) && self.can_be_targeted_by(id, source, you, false) && !self.stx_cant_target_only_by(id, slot)
            }
        }
    }

    /// 堆叠上这一项的目标判定期间要记下的身份（咒语没有）：反起动式／反触发式的辟邪看它。
    pub(crate) fn targeting_guard(&self, item: &crate::state::StackItem) -> Option<crate::track::TargetingAbilityGuard> {
        (!item.is_spell()).then(|| crate::track::TargetingAbilityGuard::enter(item.source, self.cnt.activated_serials.contains(&item.ctx.serial)))
    }

    /// 堆叠上这一项的目标此刻还合不合法（结算时复查，608.2b）。
    pub(crate) fn target_still_legal_for(&self, slot: &TargetSlot, t: Target, item: &crate::state::StackItem) -> bool {
        let _aiming = self.targeting_guard(item);
        self.target_still_legal(slot, t, item.source, item.controller)
    }

    /// 牌手的帷幕、辟邪（「你具有辟邪」：圣域地脉、神之庇护……702.11b、702.18b），
    /// 以及「来自某类的辟邪」（夏色幕帘的反蓝反黑，702.11d：只挡对手的、按来源比）。
    fn player_untargetable(&self, p: PlayerId, source: ObjectId, you: PlayerId) -> bool {
        let kws = self.player_keywords(p);
        if kws.is_empty() {
            return false;
        }
        if kws.contains(&Keyword::Shroud) && !self.stx_ignores_shroud(Target::Player(p), you) {
            return true;
        }
        if !self.is_opponent(p, you) {
            return false;
        }
        (kws.contains(&Keyword::Hexproof) || kws.iter().any(|k| matches!(k, Keyword::HexproofFrom(v) if self.card_matches(v, source, source, p)))) && !self.stx_ignores_hexproof(Target::Player(p), you)
    }

    fn can_be_targeted_by(&self, id: ObjectId, source: ObjectId, you: PlayerId, ability: bool) -> bool {
        // 别的区的牌只受写明了那个区的「不能成为目标」管（「坟场里的地牌」，crate::statics）
        let on_bf = self.obj(id).zone == Zone::Battlefield;
        if (self.cant_target_static(Target::Object(id), source, you) && (on_bf || self.stx_cant_target_names_zone(id))) || self.stx_own_cant_target(Target::Object(id), source, you) {
            return false;
        }
        if !on_bf {
            return true;
        }
        let c = self.chars(id);
        if c.has(&Keyword::Shroud) && !self.stx_ignores_shroud(Target::Object(id), you) {
            return false;
        }
        // 只挡对手：双头巨人的队友照样能指（702.11b）
        if c.has(&Keyword::Hexproof) && self.is_opponent(self.obj(id).controller, you) && !self.stx_ignores_hexproof(Target::Object(id), you) {
            return false;
        }
        !self.protected_from_as(id, source, ability) && !self.hexproof_from_blocks(id, source, you)
    }

    /// 结算时取值（608.2h）。
    pub fn eval_amount(&self, a: &Amount, source: ObjectId, you: PlayerId, x: u32, ctx: &TriggerCtx) -> i32 {
        match a {
            Amount::Fixed(n) => *n,
            Amount::X => x as i32,
            Amount::Neg(inner) => -self.eval_amount(inner, source, you, x, ctx),
            Amount::CardsInYourHand => self.player(you).hand.len() as i32,
            Amount::YourLife => self.player(you).life,
            Amount::CountValid(v) => self.battlefield.iter().filter(|&&id| !self.tail.entering_now.contains(&id) && !self.tail.entry_peers.contains(&id) && self.card_matches(v, id, source, you)).count() as i32 + self.count_valid_players(v, source, you),
            Amount::TriggeredAmount => ctx.amount,
            Amount::SourcePower => self.chars(source).power.unwrap_or(0),
            Amount::SourceToughness => self.chars(source).toughness.unwrap_or(0),
            Amount::Expr(e) => self.eval_expr(e, source, you, x, ctx),
            // 没有「被影响的对象」可指时按来源算（层系统里取值走 eval_layer_amount）
            Amount::OfAffected(inner) => self.eval_amount(inner, source, you, x, ctx),
        }
    }

    /// 层系统里给 `affected` 套持续效果时的数值：`AffectedX` 那类按被影响的对象算（它是「自己」、它的操控者是「你」，
    /// 蛋白石光辉的「法术力值」才会每个永久物各算各的），其余照旧按效果来源算。
    pub(crate) fn eval_layer_amount(&self, a: &Amount, source: Option<ObjectId>, you: PlayerId, affected: ObjectId) -> i32 {
        match a {
            Amount::OfAffected(inner) => {
                let o = self.obj(affected);
                self.eval_amount(inner, affected, o.controller, o.x, &TriggerCtx::default())
            }
            Amount::Neg(inner) => -self.eval_layer_amount(inner, source, you, affected),
            _ => self.eval_static_amount(a, source, you),
        }
    }

    /// 静态能力里的数值（没有 X、没有触发上下文）。
    pub(crate) fn eval_static_amount(&self, a: &Amount, source: Option<ObjectId>, you: PlayerId) -> i32 {
        match (a, source) {
            (Amount::Fixed(n), _) => *n,
            (_, Some(src)) => self.eval_amount(a, src, you, self.obj(src).x, &TriggerCtx::default()),
            (_, None) => 0,
        }
    }
}
