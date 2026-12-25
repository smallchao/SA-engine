//! 「不能……」一类的长尾静态能力：放指示物、牺牲、抓牌、触发、清除伤害、法术力池、生命。

use crate::card::statics::restrictions::StxStatic;
use crate::card::StaticDef;
use crate::card::{CounterKind, TriggerMode};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, Zone};

impl Game {
    fn stx_any(&self, f: impl Fn(ObjectId, PlayerId, &StxStatic) -> bool) -> bool {
        self.stx_statics().iter().any(|(s, st)| f(*s, self.obj(*s).controller, st))
    }

    /// 进场时带上的指示物：和它同时进场的那些这时还不在战场上（614.12），它们的「不能放指示物」管不到
    pub(crate) fn stx_cant_put_counter(&self, id: ObjectId, kind: &CounterKind) -> bool {
        self.stx_any(|s, ctl, st| {
            !self.tail.entry_peers.contains(&s) && matches!(st, StxStatic::CantPutCounter { card: Some(v), kind: k, .. } if k.as_ref().map_or(true, |k| k == kind) && self.card_matches(v, id, s, ctl))
        })
    }

    pub(crate) fn stx_cant_put_player_counter(&self, p: PlayerId, kind: &CounterKind) -> bool {
        self.stx_any(|s, ctl, st| matches!(st, StxStatic::CantPutCounter { player: Some(v), kind: k, .. } if k.as_ref().map_or(true, |k| k == kind) && self.player_matches_from(v, p, ctl, Some(s))))
    }

    /// 进场这一刻：操控者有进攻生物、又有「改为横置且进攻地进场」的静态能力，就按 508.4 选防御者进场进攻。
    pub(crate) fn stx_enter_attacking(&mut self, id: ObjectId) {
        if self.combat.is_none() || !self.is_creature(id) || !self.stx_any(|s, ctl, st| matches!(st, StxStatic::EntersAttacking { valid } if self.card_matches(valid, id, s, ctl))) {
            return;
        }
        let ctl = self.obj(id).controller;
        if !self.combat.as_ref().is_some_and(|c| c.attackers.iter().any(|(a, _)| self.obj(*a).controller == ctl)) {
            return;
        }
        let defender = self.mid_pick_defender(ctl, Some(id));
        if let (Some(d), Some(c)) = (defender, self.combat.as_mut()) {
            if !c.attackers.iter().any(|(a, _)| *a == id) {
                c.attackers.push((id, d));
            }
            self.obj_mut(id).tapped = true;
        }
    }

    pub(crate) fn stx_cant_sacrifice(&self, id: ObjectId) -> bool {
        self.stx_any(|s, ctl, st| matches!(st, StxStatic::CantSacrifice { valid } if self.card_matches(valid, id, s, ctl)))
    }

    /// 这位牌手此刻不能抓牌（或本回合已经抓到上限）。
    /// 「每回合至多抓 N 张」只管回合里：抓起手与调度在第 1 回合开始之前（kw.dealing），不受限。
    pub(crate) fn stx_cant_draw(&self, p: PlayerId) -> bool {
        let drawn = || self.track.drawn.iter().filter(|&&c| self.obj(c).owner == p).count() as u32;
        self.stx_any(|s, ctl, st| match st {
            StxStatic::CantDraw { player, limit } => {
                self.player_matches_from(player, p, ctl, Some(s)) && limit.map_or(true, |n| !self.kw.dealing && drawn() >= n)
            }
            _ => false,
        })
    }

    /// 换区触发被「不会让异能触发」挡住了（Torpor Orb）。
    pub(crate) fn stx_trigger_disabled(&self, src: ObjectId, mode: &TriggerMode, ev: &Event) -> bool {
        matches!(mode, TriggerMode::ChangesZone { .. } | TriggerMode::ChangesZoneAll { .. }) && self.stx_zone_trigger_disabled(src, ev)
    }

    /// 同上，给不带 TriggerMode 的换区触发（关键字：呼魂的牺牲、进化、利用、结缘、不死……）。
    pub(crate) fn stx_zone_trigger_disabled(&self, src: ObjectId, ev: &Event) -> bool {
        matches!(ev, Event::ZoneChanged { .. }) && self.stx_any(|s, _, st| self.stx_mutes_zone_trigger(s, st, src, ev))
    }

    /// 来源 `s` 的这条「不会让异能触发」压不压得住 `src` 因这次换区的触发。
    pub(crate) fn stx_mutes_zone_trigger(&self, s: ObjectId, st: &StxStatic, src: ObjectId, ev: &Event) -> bool {
        let Event::ZoneChanged { from, to, from_zone, to_zone, .. } = ev else { return false };
        let StxStatic::DisableTriggers { cause, origin, destination, source } = st else { return false };
        let subject = if *from_zone == Zone::Battlefield { *from } else { *to };
        let ctl = self.obj(s).controller;
        origin.as_ref().map_or(true, |z| z.contains(from_zone))
            && destination.as_ref().map_or(true, |z| z.contains(to_zone))
            && self.card_matches(cause, subject, s, ctl)
            && source.as_ref().map_or(true, |v| self.card_matches(v, src, s, ctl))
    }

    /// 这张牌现在从手上进场，「进场不会让异能触发」（Torpor Orb、索尔兽门卫）挡不挡得住它：给 AI 判进场牌下不下用。
    pub fn entering_triggers_disabled(&self, card: ObjectId) -> bool {
        self.stx_any(|s, ctl, st| match st {
            StxStatic::DisableTriggers { cause, origin, destination, source } => {
                origin.as_ref().map_or(true, |z| z.contains(&Zone::Hand))
                    && destination.as_ref().map_or(true, |z| z.contains(&Zone::Battlefield))
                    && self.card_matches(cause, card, s, ctl)
                    && source.as_ref().map_or(true, |v| self.card_matches(v, card, s, ctl))
            }
            _ => false,
        })
    }

    /// 这个永久物的结界守护不触发。
    pub(crate) fn stx_ward_disabled(&self, src: ObjectId) -> bool {
        self.stx_any(|s, ctl, st| matches!(st, StxStatic::WardDisabled { source } if source.as_ref().map_or(true, |v| self.card_matches(v, src, s, ctl))))
    }

    /// 清除步骤不移除它身上的伤害。
    pub(crate) fn stx_keeps_damage(&self, id: ObjectId) -> bool {
        self.stx_any(|s, ctl, st| matches!(st, StxStatic::NoCleanupDamage { valid } if self.card_matches(valid, id, s, ctl)))
    }

    /// 清空法术力池时各牌手不失去的法术力：(牌手, 只留这一色；None＝全留)。
    pub(crate) fn stx_unspent_mana(&self) -> Vec<(PlayerId, Option<crate::mana::Color>)> {
        let mut out = Vec::new();
        for (s, st) in self.stx_statics() {
            let StxStatic::UnspentMana { player, color } = st else { continue };
            let ctl = self.obj(s).controller;
            for p in &self.players {
                if self.player_matches_from(&player, p.id, ctl, Some(s)) {
                    out.push((p.id, color));
                }
            }
        }
        out
    }

    /// 生命总数不能改变；`gain`：问的是得到生命（否则是失去）。
    pub(crate) fn stx_life_locked(&self, p: PlayerId, gain: bool) -> bool {
        self.stx_any(|s, ctl, st| matches!(st, StxStatic::LifeLocked { player, loss_only } if (!gain || !loss_only) && self.player_matches_from(player, p, ctl, Some(s))))
    }

    pub(crate) fn stx_cant_pay_life(&self, p: PlayerId) -> bool {
        self.stx_life_locked(p, false) || self.stx_any(|s, ctl, st| matches!(st, StxStatic::CantPayLife { player } if self.player_matches_from(player, p, ctl, Some(s))))
    }

    /// 不让这位牌手付生命的那个效果的来源（卡恩的同兆、白金王……），界面写缘由用。
    pub(crate) fn stx_cant_pay_life_source(&self, p: PlayerId) -> Option<ObjectId> {
        self.stx_statics().iter().find_map(|(s, st)| {
            let ctl = self.obj(*s).controller;
            let hit = match st {
                StxStatic::CantPayLife { player } => self.player_matches_from(player, p, ctl, Some(*s)),
                StxStatic::LifeLocked { player, .. } => self.player_matches_from(player, p, ctl, Some(*s)),
                _ => false,
            };
            hit.then_some(*s)
        })
    }
}

impl Game {
    /// 「不能施放」的长尾：步骤、来源区、只能在法术时机。
    pub(crate) fn stx_cant_cast(&self, player: PlayerId, card: ObjectId) -> bool {
        if self.stx_cast_above_cap(player, card) {
            return true;
        }
        self.stx_any(|s, _, st| self.stx_cant_cast_hit(s, st, player, card))
    }

    pub(crate) fn stx_cant_cast_hit(&self, s: ObjectId, st: &StxStatic, player: PlayerId, card: ObjectId) -> bool {
        let StxStatic::CantCast { valid, caster, steps, origin, sorcery_only } = st else { return false };
        let ctl = self.obj(s).controller;
        caster.as_ref().map_or(true, |v| self.player_matches_from(v, player, ctl, Some(s)))
            && self.card_matches(valid, card, s, ctl)
            && (steps.is_empty() || steps.contains(&self.step))
            && origin.as_ref().map_or(true, |z| z.contains(&self.obj(card).zone))
            && (!sorcery_only || !self.sorcery_timing(player))
    }

    /// 起动式异能可以在瞬间时机起动（忠诚异能、装备）。
    pub(crate) fn stx_ability_flash(&self, player: PlayerId, source: ObjectId, act: &crate::card::Activated) -> bool {
        let equip = matches!(act.ability.nodes.first().map(|n| &n.effect), Some(crate::card::Effect::Attach { .. })) && self.chars(source).types.has_subtype("Equipment");
        self.stx_any(|s, ctl, st| match st {
            StxStatic::AbilityFlash { valid, equip: e, caster } => {
                (if *e { equip } else { act.is_loyalty() })
                    && valid.as_ref().map_or(true, |v| self.card_matches(v, source, s, ctl))
                    && caster.as_ref().map_or(true, |v| self.player_matches_from(v, player, ctl, Some(s)))
            }
            _ => false,
        })
    }

    /// 这个对象的辟邪对 `you` 不算数。
    pub(crate) fn stx_ignores_hexproof(&self, t: crate::state::Target, you: PlayerId) -> bool {
        self.stx_any(|s, ctl, st| match st {
            StxStatic::IgnoreHexproof { entity, activator } => activator.as_ref().map_or(true, |v| self.player_matches_from(v, you, ctl, Some(s))) && self.target_matches(entity, t, s, ctl),
            _ => false,
        })
    }

    pub(crate) fn stx_abilities_as_if_haste(&self, id: ObjectId) -> bool {
        self.stx_any(|s, ctl, st| matches!(st, StxStatic::AbilitiesAsIfHaste { valid } if self.card_matches(valid, id, s, ctl)))
    }

    pub(crate) fn stx_attack_as_if_haste(&self, id: ObjectId) -> bool {
        self.stx_any(|s, ctl, st| matches!(st, StxStatic::AttackAsIfHaste { valid } if self.card_matches(valid, id, s, ctl)))
    }

    /// 没有暗影也可以挡有暗影的。
    pub(crate) fn stx_blocks_shadow(&self, blocker: ObjectId, attacker: ObjectId) -> bool {
        self.chars(attacker).has(&crate::card::Keyword::Shadow)
            && self.stx_any(|s, ctl, st| match st {
                StxStatic::BlockShadow { attacker: va, blocker: vb } => va.as_ref().map_or(true, |v| self.card_matches(v, attacker, s, ctl)) && vb.as_ref().map_or(true, |v| self.card_matches(v, blocker, s, ctl)),
                _ => false,
            })
    }
}

impl Game {
    /// 搭乘（`crew`）或驭乘时这个生物算多少力量：「如同力量大 n」逐条相加；「按防御力算」是另一种算法，取较大的。
    pub(crate) fn tap_power(&self, id: ObjectId, crew: bool) -> i32 {
        self.tap_power_for(id, if crew { 0 } else { 1 })
    }

    /// 驻站时这个生物算多少力量（同上）。
    pub(crate) fn station_power(&self, id: ObjectId) -> i32 {
        self.tap_power_for(id, 2)
    }

    /// `kind`：0 搭乘、1 驭乘、2 驻站。
    fn tap_power_for(&self, id: ObjectId, kind: u8) -> i32 {
        let c = self.chars(id);
        let mut power = c.power.unwrap_or(0);
        let mut by_toughness = false;
        for (s, st) in self.stx_statics() {
            let StxStatic::TapPowerValue { valid, crew: cr, saddle, value, station } = st else { continue };
            if [cr, saddle, station][kind as usize] && self.card_matches(&valid, id, s, self.obj(s).controller) {
                match value {
                    Some(crate::card::statics::restrictions::TAP_POWER_TWICE) => power += 2 * c.power.unwrap_or(0),
                    Some(n) => power += n,
                    None => by_toughness = true,
                }
            }
        }
        let t = if by_toughness { c.toughness.unwrap_or(0) } else { 0 };
        power.max(t).max(0)
    }
}

impl Game {
    /// 这位牌手施放这张牌（`spell`）或起动它的异能时，法术力可以当任意颜色用：Some(是否连无色也行)。
    /// `gained`：付的是它获得的异能（只管获得的异能的那种转换才算）。
    /// 不限用途的「法术力可以当任意颜色（类别）用」（Mycosynth Lattice）：结算中途付的费用也算。
    pub(crate) fn stx_mana_convert_any_cost(&self, player: PlayerId) -> Option<bool> {
        let mut out: Option<bool> = None;
        for (s, st) in self.stx_statics() {
            let StxStatic::ManaConvert { player: vp, card: None, spells: true, abilities: true, any_type, color: None, gained_only: false, via_permit: false } = st else { continue };
            if vp.as_ref().map_or(true, |v| self.player_matches_from(v, player, self.obj(s).controller, Some(s))) {
                out = Some(out.unwrap_or(false) || any_type);
            }
        }
        out
    }

    /// `via`：起动的是获得的异能时，给它这条异能的来源；施放靠的是许可时，那条许可的来源。
    pub(crate) fn stx_mana_convert(&self, player: PlayerId, card: ObjectId, spell: bool, via: Option<ObjectId>) -> Option<bool> {
        let mut out: Option<bool> = None;
        // 棱彩（炼金）：施放这个咒语时，法术力（连无色）都可以当任意颜色用；永久获得的也算
        if spell && self.chars(card).has(&crate::card::Keyword::Prismatic) {
            out = Some(true);
        }
        for (s, st) in self.stx_statics() {
            let StxStatic::ManaConvert { player: vp, card: vc, spells, abilities, any_type, color: None, gained_only, via_permit } = st else { continue };
            let ctl = self.obj(s).controller;
            if (if spell { spells } else { abilities })
                && (!(gained_only || via_permit) || via == Some(s))
                && vp.as_ref().map_or(true, |v| self.player_matches_from(v, player, ctl, Some(s)))
                && vc.as_ref().map_or(true, |v| self.card_matches(v, card, s, ctl))
            {
                out = Some(out.unwrap_or(false) || any_type);
            }
        }
        out
    }
}

impl Game {
    /// 「某一色的法术力可以当别的颜色用」：按规则把费用里的有色要求改成可以用那一色付（混血），
    /// 「其余只能当无色用」的把有色要求全改成那一色。
    pub(crate) fn stx_color_convert(&self, player: PlayerId, card: ObjectId, spell: bool, via: Option<ObjectId>, mana: &mut crate::mana::ManaCost) {
        use crate::mana::{Color, Shard};
        for (s, st) in self.stx_statics() {
            let StxStatic::ManaConvert { player: vp, card: vc, spells, abilities, color: Some(c), gained_only, via_permit, .. } = st else { continue };
            let ctl = self.obj(s).controller;
            if (gained_only || via_permit) && via != Some(s) {
                continue;
            }
            if !((if spell { spells } else { abilities }) && vp.as_ref().map_or(true, |v| self.player_matches_from(v, player, ctl, Some(s))) && vc.as_ref().map_or(true, |v| self.card_matches(v, card, s, ctl))) {
                continue;
            }
            if c.colorless {
                // 有色要求都成了「那色或无色」（{C/W} 同一种付法）
                for col in Color::ALL.into_iter().filter(|&col| c.to.map_or(true, |t| t == col)) {
                    let n = std::mem::take(&mut mana.colored[col.index()]);
                    mana.shards.extend(std::iter::repeat(Shard::ColorlessOr(col)).take(n as usize));
                }
                continue;
            }
            if c.only {
                // 只有这一色能付有色要求
                let n: u32 = mana.colored.iter().sum::<u32>() + mana.shards.iter().filter(|s| !s.is_phyrexian()).count() as u32;
                mana.colored = [0; 5];
                mana.colored[c.from.index()] = n;
                mana.shards.retain(|s| s.is_phyrexian());
                continue;
            }
            for col in Color::ALL {
                if col == c.from || c.to.is_some_and(|t| t != col) {
                    continue;
                }
                let n = std::mem::take(&mut mana.colored[col.index()]);
                mana.shards.extend(std::iter::repeat(Shard::Hybrid(col, c.from)).take(n as usize));
            }
        }
    }

    /// 此刻的步骤里这个来源的起动式异能被禁（`mana`：问的是法术力异能）。
    pub(crate) fn stx_cant_activate(&self, source: ObjectId, mana: bool) -> bool {
        self.stx_any(|s, _, st| self.stx_cant_activate_hit(s, st, source, mana))
    }

    pub(crate) fn stx_cant_activate_hit(&self, s: ObjectId, st: &StxStatic, source: ObjectId, mana: bool) -> bool {
        matches!(st, StxStatic::CantActivateDuring { valid, steps, mana: m } if (!mana || *m) && steps.contains(&self.step) && self.card_matches(valid, source, s, self.obj(s).controller))
    }

    pub(crate) fn stx_cant_sacrifice_for_cost(&self, id: ObjectId) -> bool {
        self.stx_any(|s, ctl, st| matches!(st, StxStatic::CantSacrificeForCost { valid } if self.card_matches(valid, id, s, ctl)))
    }

    pub(crate) fn stx_cant_transform(&self, id: ObjectId) -> bool {
        self.stx_any(|s, ctl, st| matches!(st, StxStatic::CantTransform { valid } if self.card_matches(valid, id, s, ctl)))
    }

    pub(crate) fn stx_cant_phase_out(&self, id: ObjectId) -> bool {
        self.stx_any(|s, ctl, st| matches!(st, StxStatic::CantPhaseOut { valid } if self.card_matches(valid, id, s, ctl)))
    }

    pub(crate) fn stx_cant_phase_in(&self, id: ObjectId) -> bool {
        self.stx_any(|s, ctl, st| matches!(st, StxStatic::CantPhaseIn { valid } if self.card_matches(valid, id, s, ctl)))
    }

    /// 这个鹏洛客本回合比一次多起动几次忠诚异能。
    pub(crate) fn stx_extra_loyalty_acts(&self, source: ObjectId) -> u32 {
        self.stx_statics()
            .iter()
            .filter_map(|(s, st)| match st {
                StxStatic::ExtraLoyaltyActs { valid, extra } if self.card_matches(valid, source, *s, self.obj(*s).controller) => Some(*extra),
                _ => None,
            })
            .sum()
    }
}

impl Game {
    pub(crate) fn stx_cant_crew(&self, id: ObjectId) -> bool {
        self.stx_any(|s, ctl, st| matches!(st, StxStatic::CantCrew { valid } if self.card_matches(valid, id, s, ctl)))
    }

    pub(crate) fn stx_block_as_if_reach(&self, blocker: ObjectId, attacker: ObjectId) -> bool {
        self.stx_any(|s, ctl, st| match st {
            StxStatic::BlockAsIfReach { attacker: va, blocker: vb } => va.as_ref().map_or(true, |v| self.card_matches(v, attacker, s, ctl)) && vb.as_ref().map_or(true, |v| self.card_matches(v, blocker, s, ctl)),
            _ => false,
        })
    }
}

impl Game {
    /// 场上「致命伤害按力量判定」的静态能力（状态动作一轮取一次，逐个生物用 [`Game::stx_lethal_by_power_in`] 判）。
    pub(crate) fn stx_lethal_by_power_statics(&self) -> Vec<(ObjectId, StxStatic)> {
        self.stx_statics().into_iter().filter(|(_, st)| matches!(st, StxStatic::LethalByPower { .. })).collect()
    }

    pub(crate) fn stx_lethal_by_power_in(&self, statics: &[(ObjectId, StxStatic)], id: ObjectId) -> bool {
        statics.iter().any(|(s, st)| matches!(st, StxStatic::LethalByPower { valid } if self.card_matches(valid, id, *s, self.obj(*s).controller)))
    }
}

impl Game {
    /// 这个灵气、装备不能贴在这个对象上（704.5m、704.5n 按不合法处理）。
    pub(crate) fn stx_cant_attach(&self, card: ObjectId, to: ObjectId) -> bool {
        self.stx_any(|s, ctl, st| matches!(st, StxStatic::CantAttach { valid, target } if self.card_matches(valid, card, s, ctl) && self.card_matches(target, to, s, ctl)))
    }
}

impl Game {
    /// 「某一类起动式异能不能起动」：`act` 是起动式异能，`mana_cost` 是法术力异能的费用（二选一）。
    pub(crate) fn stx_act_kind_blocked(&self, player: PlayerId, source: ObjectId, act: Option<&crate::card::Activated>, mana_cost: Option<&crate::card::Cost>) -> bool {
        self.active_statics().iter().any(|(s, st)| self.stx_act_kind_hit(*s, st, player, source, act, mana_cost))
    }

    /// 来源 `s` 的这条「某一类起动式异能不能起动」管不管得到这一条异能。
    pub(crate) fn stx_act_kind_hit(&self, s: ObjectId, st: &StaticDef, player: PlayerId, source: ObjectId, act: Option<&crate::card::Activated>, mana_cost: Option<&crate::card::Cost>) -> bool {
        use crate::card::statics::restrictions::ActKind;
        let StaticDef::CantBeActivated { valid, activator, mana, kind: Some(k) } = st else { return false };
        if mana_cost.is_some() && !mana {
            return false;
        }
        let hit = match k {
            ActKind::Loyalty => act.is_some_and(|a| a.is_loyalty()),
            ActKind::NotLoyalty => act.is_some_and(|a| !a.is_loyalty()),
            ActKind::TapCost => act.map(|a| a.cost.tap).or(mana_cost.map(|c| c.tap)).unwrap_or(false),
            ActKind::Cycling => act.is_some_and(|a| crate::keywords::is_cycling(&a.ability)),
            ActKind::PowerUp => act.is_some_and(|a| crate::card::activated::limits::restriction_of(&a.ability).is_some_and(|r| r.power_up)),
            ActKind::NonLand => !self.chars(source).is(crate::card::CardType::Land),
        };
        let ctl = self.obj(s).controller;
        hit && self.card_matches(valid, source, s, ctl) && activator.as_ref().map_or(true, |v| self.player_matches_from(v, player, ctl, Some(s)))
    }
}

impl Game {
    /// 「只能起动地的法术力异能，产的法术力只能用来起动地的法术力异能或使用那张牌」（Word of Command）正管着这位牌手。
    pub(crate) fn stx_land_mana_only(&self, player: PlayerId) -> bool {
        use crate::card::statics::restrictions::ActKind;
        self.active_statics().iter().any(|(s, st)| {
            let crate::card::StaticDef::CantBeActivated { activator, kind: Some(ActKind::NonLand), .. } = st else { return false };
            activator.as_ref().map_or(true, |v| self.player_matches_from(v, player, self.obj(*s).controller, Some(*s)))
        })
    }
}

impl Game {
    pub(crate) fn stx_cant_be_copied(&self, spell: ObjectId) -> bool {
        self.stx_any(|s, ctl, st| matches!(st, StxStatic::CantBeCopied { valid } if self.card_matches(valid, spell, s, ctl)))
    }

    /// 咒语自己的「不能以……为目标」（Dream Leash）：施放时它还没到堆叠上，也要算。
    pub(crate) fn stx_own_cant_target(&self, target: crate::state::Target, source: ObjectId, you: PlayerId) -> bool {
        self.obj(source).def.statics.iter().any(|st| {
            let StaticDef::Stx(b) = &st.def else { return false };
            let StxStatic::OnStack(inner) = &**b else { return false };
            let StaticDef::CantTarget { target: vt, activator, .. } = &inner.def else { return false };
            vt.as_ref().map_or(true, |v| self.target_matches(v, target, source, you)) && activator.as_ref().map_or(true, |v| self.player_matches_from(v, you, you, Some(source)))
        })
    }
}

impl Game {
    /// 正在结算的那一项是不是这类原因（相对静态能力的操控者 `ctl`）。
    fn stx_cause_is(&self, cause: crate::card::statics::restrictions::CauseKind, ctl: PlayerId) -> bool {
        use crate::card::statics::restrictions::CauseKind;
        let Some(r) = &self.resolving else { return false };
        let item = &r.item;
        match cause {
            CauseKind::OppSpellAbility => self.is_opponent(ctl, item.controller),
            CauseKind::YourTriggered => item.controller == ctl && item.card.is_none() && !self.cnt.activated_serials.contains(&item.ctx.serial),
        }
    }

    /// 正在结算的咒语或异能不能让这张牌被牺牲／放逐（`card`），或让这位牌手弃牌（`player`）。
    pub(crate) fn stx_cause_blocks(&self, what: crate::card::statics::restrictions::ByCause, card: Option<ObjectId>, player: Option<PlayerId>) -> bool {
        self.stx_any(|s, ctl, st| match st {
            StxStatic::CantByCause { what: w, card: vc, player: vp, cause } => {
                *w == what
                    && self.stx_cause_is(*cause, ctl)
                    // 静态能力没写的那一维不设限（无万大千法师只写 ValidCard、Sigarda 只写 ValidCard、
                    // 弃牌那几张只写 ValidPlayer）；写了却没问到的那一维不算命中
                    && match (card, vc) {
                        (Some(c), Some(v)) => self.card_matches(v, c, s, ctl),
                        (_, None) => true,
                        (None, Some(_)) => false,
                    }
                    && match (player, vp) {
                        (Some(p), Some(v)) => self.player_matches_from(v, p, ctl, Some(s)),
                        (_, None) => true,
                        (None, Some(_)) => false,
                    }
            }
            _ => false,
        })
    }

    pub(crate) fn stx_cant_be_suspected(&self, id: ObjectId) -> bool {
        self.stx_any(|s, ctl, st| matches!(st, StxStatic::CantBeSuspected { valid } if self.card_matches(valid, id, s, ctl)))
    }

    /// 这位牌手能不能成为君主。
    pub(crate) fn stx_can_become_monarch(&self, p: PlayerId) -> bool {
        !self.stx_any(|s, ctl, st| matches!(st, StxStatic::CantBecomeMonarch { player } if self.player_matches_from(player, p, ctl, Some(s))))
    }

    pub(crate) fn stx_cant_venture(&self, p: PlayerId) -> bool {
        let ventured = self.stx.ventured.iter().any(|&(q, t)| q == p && t == self.turn);
        self.stx_any(|s, ctl, st| matches!(st, StxStatic::CantVenture { player, once } if (!once || ventured) && self.player_matches_from(player, p, ctl, Some(s))))
    }

    /// 不能变成夜晚（`night`）或白昼。
    pub(crate) fn stx_cant_become_time(&self, night: bool) -> bool {
        self.stx_any(|_, _, st| matches!(st, StxStatic::CantBecomeTime { night: n } if *n == night))
    }

    /// 别的牌手（`to`）不能得到这个永久物的控制权。
    pub(crate) fn stx_cant_gain_control(&self, id: ObjectId, to: PlayerId) -> bool {
        self.stx_any(|s, ctl, st| matches!(st, StxStatic::CantGainControl { valid } if to != ctl && self.card_matches(valid, id, s, ctl)))
    }
}

impl Game {
    /// 这张牌的法术力值超过了「不能施放法术力值大于……的咒语」的上限。
    pub(crate) fn stx_cast_above_cap(&self, player: PlayerId, card: ObjectId) -> bool {
        self.stx_any(|s, _, st| self.stx_cast_above_cap_hit(s, st, player, card))
    }

    pub(crate) fn stx_cast_above_cap_hit(&self, s: ObjectId, st: &StxStatic, player: PlayerId, card: ObjectId) -> bool {
        use crate::card::statics::restrictions::MvCap;
        let StxStatic::CantCastAbove { valid, caster, cap } = st else { return false };
        let ctl = self.obj(s).controller;
        let limit = match cap {
            MvCap::Turns => self.track.turns_taken.get(&player).copied().unwrap_or(0) as i32,
            MvCap::Count(v) => self.permanents_of(player).into_iter().filter(|&p| self.card_matches(v, p, s, ctl)).count() as i32,
        };
        self.mana_value_of(card) as i32 > limit && caster.as_ref().map_or(true, |v| self.player_matches_from(v, player, ctl, Some(s))) && self.card_matches(valid, card, s, ctl)
    }

    pub(crate) fn stx_wither_all(&self) -> bool {
        self.stx_any(|_, _, st| matches!(st, StxStatic::WitherDamage))
    }

    pub(crate) fn stx_infect_to(&self, p: PlayerId) -> bool {
        self.stx_any(|s, ctl, st| matches!(st, StxStatic::InfectDamage { player } if self.player_matches_from(player, p, ctl, Some(s))))
    }

    /// 这个永久物身上这种指示物最多还能放几个（None＝不限）。
    pub(crate) fn stx_counter_room(&self, id: ObjectId, kind: &crate::card::CounterKind) -> Option<i32> {
        let have = self.obj(id).counters.get(kind).copied().unwrap_or(0);
        self.stx_statics()
            .iter()
            .filter_map(|(s, st)| match st {
                StxStatic::MaxCounter { valid, kind: k, max } if k == kind && self.card_matches(valid, id, *s, self.obj(*s).controller) => Some((*max - have).max(0)),
                _ => None,
            })
            .min()
    }

    /// 献身额外加几。
    pub(crate) fn stx_devotion_bonus(&self, p: PlayerId) -> i32 {
        self.stx_statics().iter().filter(|(s, st)| matches!(st, StxStatic::DevotionBonus { player } if self.player_matches_from(player, p, self.obj(*s).controller, Some(*s)))).count() as i32
    }

    /// 掷硬币：(掷两枚挑一枚, 必定赢)。
    pub(crate) fn stx_coin_mods(&self, p: PlayerId) -> (bool, bool) {
        let twice = self.stx_any(|s, ctl, st| matches!(st, StxStatic::FlipCoinTwice { player } if self.player_matches_from(player, p, ctl, Some(s))));
        let win = self.stx_any(|s, ctl, st| matches!(st, StxStatic::FlipCoinWin { player } if self.player_matches_from(player, p, ctl, Some(s))));
        (twice, win)
    }

    pub(crate) fn stx_gain_life_radiation(&self, p: PlayerId) -> bool {
        self.stx_any(|s, ctl, st| matches!(st, StxStatic::GainLifeRadiation { player } if self.player_matches_from(player, p, ctl, Some(s))))
    }

    pub(crate) fn stx_ignores_zero_loyalty(&self, id: ObjectId) -> bool {
        self.stx_any(|s, ctl, st| matches!(st, StxStatic::IgnoreZeroLoyalty { valid } if self.card_matches(valid, id, s, ctl)))
    }

    /// 这个对象的帷幕对 `you` 不算数。
    pub(crate) fn stx_ignores_shroud(&self, t: crate::state::Target, you: PlayerId) -> bool {
        self.stx_any(|s, ctl, st| match st {
            StxStatic::IgnoreShroud { entity, activator } => activator.as_ref().map_or(true, |v| self.player_matches_from(v, you, ctl, Some(s))) && self.target_matches(entity, t, s, ctl),
            _ => false,
        })
    }

    pub(crate) fn stx_mana_burn(&self) -> bool {
        self.stx_any(|_, _, st| matches!(st, StxStatic::ManaBurn))
    }

    /// 咒语费用的下限（Trinisphere）：不足的补通用（X 按宣告的值算）。
    pub(crate) fn stx_min_cost(&self, card: ObjectId, x: u32, mana: &mut crate::mana::ManaCost) {
        let mut min = 0;
        for (s, st) in self.stx_statics() {
            if let StxStatic::SetCostMin { valid, min: m } = st {
                if self.card_matches(&valid, card, s, self.obj(s).controller) {
                    min = min.max(m);
                }
            }
        }
        let total = mana.mana_value() + mana.x * x;
        if total < min {
            mana.generic += min - total;
        }
    }

    pub(crate) fn stx_surveil_extra(&self, p: PlayerId) -> u32 {
        self.stx_statics()
            .iter()
            .filter_map(|(s, st)| match st {
                StxStatic::SurveilExtra { player, extra } if self.player_matches_from(player, p, self.obj(*s).controller, Some(*s)) => Some(*extra),
                _ => None,
            })
            .sum()
    }

    /// 选的目标合不合「能选就至少要选一个旗手」（`spell`：施放咒语；否则是起动异能）。
    pub(crate) fn stx_must_target_ok(&self, ab: &crate::card::Ability, source: ObjectId, player: PlayerId, targets: &[Vec<crate::state::Target>], x: u32, spell: bool) -> bool {
        for (s, st) in self.stx_statics() {
            let StxStatic::MustTarget { player: vp, spells, abilities, target } = st else { continue };
            let ctl = self.obj(s).controller;
            if !(if spell { spells } else { abilities }) || !self.player_matches_from(&vp, player, ctl, Some(s)) {
                continue;
            }
            let fits = |t: &crate::state::Target| matches!(t, crate::state::Target::Object(o) if self.is_on_battlefield(*o) && self.card_matches(&target, *o, s, ctl));
            if targets.iter().flatten().any(fits) {
                continue;
            }
            // 能选却没选
            if ab.slots.iter().any(|slot| self.legal_targets_as(slot, source, player, Some(x), !spell).iter().any(fits)) {
                return false;
            }
        }
        true
    }
}

impl Game {
    /// 换区后指示物留着（「指示物留在 Skullbriar 身上」）：去手牌、牌库的不算。
    pub(crate) fn stx_carry_counters(&mut self, old: ObjectId, new: ObjectId, to: crate::state::Zone) {
        use crate::state::Zone;
        if matches!(to, Zone::Hand | Zone::Library | Zone::Gone) || old == new {
            return;
        }
        let keep = self.obj(old).def.statics.iter().any(|st| matches!(&st.def, StaticDef::Stx(b) if matches!(&**b, StxStatic::CountersRemain { valid } if self.card_matches(valid, old, old, self.obj(old).owner))));
        if keep && !self.obj(old).counters.is_empty() {
            let counters = self.obj(old).counters.clone();
            let o = self.obj_mut(new);
            for (k, n) in counters {
                let e = o.counters.entry(k).or_insert(0);
                *e = e.saturating_add(n);
            }
        }
    }

    pub(crate) fn stx_can_adapt(&self, id: ObjectId) -> bool {
        self.stx_any(|s, ctl, st| matches!(st, StxStatic::CanAdapt { valid } if self.card_matches(valid, id, s, ctl)))
    }

    /// 这类异能此刻最多能起动几次（夸耀按回合，竭力、强化按盘）：Some(Some(n))＝n 次，Some(None)＝不限，None＝没有改变。
    pub(crate) fn stx_activation_limit(&self, player: PlayerId, source: ObjectId, act: &crate::card::Activated) -> Option<Option<u32>> {
        use crate::card::statics::restrictions::ActWay;
        let r = crate::card::activated::limits::restriction_of(&act.ability)?;
        let way = if r.boast {
            ActWay::Boast
        } else if r.power_up {
            ActWay::PowerUp
        } else if r.exhaust {
            ActWay::Exhaust
        } else {
            return None;
        };
        let mut best: Option<Option<u32>> = None;
        for (s, st) in self.stx_statics() {
            let StxStatic::Activations { valid, way: w, player: vp, your_turn, limit } = st else { continue };
            let ctl = self.obj(s).controller;
            if w != way || your_turn && self.active != player || vp.as_ref().is_some_and(|v| !self.player_matches_from(v, player, ctl, Some(s))) || valid.as_ref().is_some_and(|v| !self.card_matches(v, source, s, ctl)) {
                continue;
            }
            best = Some(match (best, limit) {
                (Some(None), _) | (_, None) => None,
                (Some(Some(a)), Some(b)) => Some(a.max(b)),
                (None, Some(b)) => Some(b),
            });
        }
        best
    }
}

impl Game {
    /// 施放这个咒语能用哪些来源的法术力：None＝不限；Some(None)＝一点也不能用；Some(Some(v))＝只能用符合 v 的来源产的。
    pub(crate) fn stx_spend_only(&self, spell: ObjectId) -> Option<Option<crate::card::ValidExpr>> {
        self.obj(spell).def.statics.iter().filter(|st| st.anywhere && self.static_condition_ok(st, spell)).find_map(|st| match &st.def {
            StaticDef::Stx(b) => match &**b {
                StxStatic::SpendOnlyFrom { sources } => Some(sources.clone()),
                _ => None,
            },
            _ => None,
        })
    }
}

impl Game {
    /// 这位牌手本回合付过费，不受这个来源的静态能力影响。
    pub(crate) fn stx_ignored(&self, source: ObjectId, p: PlayerId) -> bool {
        self.stx.ignored.iter().any(|&(s, q, t)| s == source && q == p && t == self.turn)
    }

    /// 这条起动式异能是「付费不受影响」的特殊动作。
    pub(crate) fn stx_is_ignore_action(act: &crate::card::Activated) -> bool {
        act.ability.nodes.iter().any(|n| matches!(&n.effect, crate::card::Effect::Stx(e) if matches!(**e, crate::card::effects::zone_grant::StxEffect::IgnoreStatic)))
    }

    pub(crate) fn stx_ignore(&mut self, source: ObjectId, p: PlayerId) {
        let t = self.turn;
        self.stx.ignored.retain(|u| u.2 == t);
        self.stx.ignored.push((source, p, t));
    }
}

impl Game {
    /// 静态能力给的文字改变（第 3 层）：(对象, 时间戳, 换掉的颜色词, 换成的颜色)。每次重算，不存。
    pub(crate) fn stx_color_word_changes(&self) -> Vec<(ObjectId, u64, crate::mana::Color, crate::mana::Color)> {
        let mut out = Vec::new();
        for (s, st) in self.stx_statics() {
            let StxStatic::ColorWordsToChosen { affected } = st else { continue };
            let Some(&to) = self.memory(s).and_then(|m| m.chosen_colors.first()) else { continue };
            let ctl = self.obj(s).controller;
            let ts = self.obj(s).timestamp;
            let objs: Vec<ObjectId> = self.battlefield.iter().copied().chain(self.stack.iter().filter_map(|i| i.card)).collect();
            for o in objs {
                if self.card_matches(&affected, o, s, ctl) {
                    for from in crate::mana::Color::ALL.into_iter().filter(|&c| c != to) {
                        out.push((o, ts, from, to));
                    }
                }
            }
        }
        out
    }
}

impl Game {
    /// 「有你坟场顶那张牌的全部文字」：(对象, 时间戳, 那张牌, 另加的异能)。按对象套文字改变之前的定义看（换了文字它自己的这条也还在）。
    pub(crate) fn stx_full_text_changes(&self, bases: &dyn Fn(ObjectId) -> std::sync::Arc<crate::card::CardDef>) -> Vec<(ObjectId, u64, ObjectId, Vec<crate::card::Activated>)> {
        let mut out = Vec::new();
        for &id in &self.battlefield {
            let base = bases(id);
            for st in &base.statics {
                let StaticDef::Stx(b) = &st.def else { continue };
                let StxStatic::GainTextOfTop { valid, extra } = &**b else { continue };
                if self.chars(id).abilities_removed || !st.condition.as_ref().map_or(true, |c| { let o = self.obj(id); self.condition_at(c, id, o.controller, o.kicked, o.x, &crate::state::TriggerCtx::default()) }) {
                    continue;
                }
                let ctl = self.obj(id).controller;
                let Some(&top) = self.player(ctl).graveyard.last() else { continue };
                if self.card_matches(valid, top, id, ctl) {
                    out.push((id, self.obj(id).timestamp, top, extra.clone()));
                }
            }
        }
        out
    }
}

impl Game {
    /// 用这种替代费用施放时只能用哪些来源的法术力。
    pub(crate) fn stx_alt_mana_from(&self, card: ObjectId, alt: Option<crate::decision::AltCast>) -> Option<crate::card::ValidExpr> {
        let Some(crate::decision::AltCast::Static(i)) = alt else { return None };
        match &self.obj(card).def.statics.get(i)?.def {
            StaticDef::AlternativeCost { mana_from, .. } => mana_from.clone(),
            _ => None,
        }
    }
}

impl Game {
    /// 有写明了这张牌所在区的「不能成为目标」（「坟场里的牌不能成为目标」）。
    pub(crate) fn stx_cant_target_names_zone(&self, id: ObjectId) -> bool {
        let zone = self.obj(id).zone;
        let names = |v: &crate::card::ValidExpr| {
            v.alts.iter().any(|a| a.props.iter().any(|p| matches!(p, crate::card::filter::valid::Prop::F(f) if matches!(**f, crate::card::filter::props::FProp::InZone(z) if z == zone))))
        };
        self.active_statics().iter().any(|(_, st)| matches!(st, StaticDef::CantTarget { target: Some(v), .. } if names(v)))
    }
}

impl Game {
    /// 牌库里这张牌可以谋划时的谋划费用（Fblthp：牌库顶的非地牌可以谋划；没有谋划的由它给、费用＝法术力费用）。
    pub(crate) fn stx_library_plot_cost(&self, card: ObjectId) -> Option<crate::card::Cost> {
        if self.obj(card).zone != Zone::Library {
            return None;
        }
        let hit = |want: fn(&StxStatic) -> Option<&crate::card::ValidExpr>| self.stx_statics().iter().any(|(s, st)| want(st).is_some_and(|v| self.card_matches(v, card, *s, self.obj(*s).controller)));
        if !hit(|st| if let StxStatic::PlotFromLibrary { valid } = st { Some(valid) } else { None }) {
            return None;
        }
        if let Some(c) = self.chars(card).keywords.iter().find_map(|k| if let crate::card::Keyword::Plot(c) = k { Some(c.clone()) } else { None }) {
            return Some(c);
        }
        hit(|st| if let StxStatic::LibraryPlot { valid } = st { Some(valid) } else { None }).then(|| crate::card::Cost { mana: self.obj(card).def.mana_cost.clone(), ..crate::card::Cost::default() })
    }
}
