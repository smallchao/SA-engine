//! 关键字与「不会发生」一类替代效果在规则上的判断：保护、辟邪、暗影一类阻挡限制、不能被反击、不重置、不会输、跳过步骤。

use crate::card::{Keyword, ReplAction, ReplEvent, StaticDef};
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, Step, Zone};

impl Game {
    /// 战场上（以及指定对象自己）起作用的替代效果。
    pub(crate) fn repl_sources(&self, extra: Option<ObjectId>) -> Vec<ObjectId> {
        let mut out: Vec<ObjectId> = self.ability_sources().into_iter().filter(|&s| !self.chars(s).abilities_removed).collect();
        if let Some(e) = extra {
            if !out.contains(&e) {
                out.push(e);
            }
        }
        out
    }

    /// 这个咒语不能被反击（「不能被反击」的替代效果）。
    pub(crate) fn counter_prevented(&self, card: ObjectId) -> bool {
        self.repl_sources(Some(card)).into_iter().any(|src| {
            let o = self.obj(src);
            self.repls(src).iter().any(|r| {
                let ReplEvent::Counter { valid } = &r.event else { return false };
                // 自己的「不能被反击」在堆叠上起作用；别的来源要在战场上
                let active = if src == card { true } else { r.zones.contains(&o.zone) };
                active
                    && r.action == ReplAction::Prevent
                    && valid.as_ref().map_or(true, |v| self.card_matches(v, card, src, o.controller))
                    && r.condition.as_ref().map_or(true, |c| self.condition_at(c, src, o.controller, o.kicked, o.x, &crate::state::TriggerCtx { card: Some(card), ..Default::default() }))
            })
        })
    }

    /// 这个永久物长久地不会在它操控者的重置步骤重置（「所结附的生物于其操控者的重置步骤中不能重置」）。
    /// 只管一次的（「下一个重置步骤不重置」）不算。
    pub(crate) fn untap_locked(&self, id: ObjectId) -> bool {
        self.repl_sources(None).into_iter().any(|src| {
            let o = self.obj(src);
            self.repls(src).iter().any(|r| {
                let ReplEvent::Untap { valid, step_player: None, .. } = &r.event else { return false };
                r.zones.contains(&o.zone)
                    && r.condition.as_ref().map_or(true, |c| self.condition_at(c, src, o.controller, o.kicked, o.x, &crate::state::TriggerCtx { card: Some(id), ..Default::default() }))
                    && valid.as_ref().map_or(true, |v| self.card_matches(v, id, src, o.controller))
            })
        })
    }

    /// 这个永久物不能成为横置（「不能成为横置，除非是宣告为进攻者」）。`as_attacker`：这次横置是宣告进攻。
    pub(crate) fn tap_prevented(&self, id: ObjectId, as_attacker: bool) -> bool {
        self.repl_sources(None).into_iter().any(|src| {
            let o = self.obj(src);
            self.repls(src).iter().any(|r| {
                let ReplEvent::Tap { valid, attacker } = &r.event else { return false };
                r.action == ReplAction::Prevent
                    && attacker.map_or(true, |a| a == as_attacker)
                    && r.zones.contains(&o.zone)
                    && r.condition.as_ref().map_or(true, |c| self.condition_at(c, src, o.controller, o.kicked, o.x, &crate::state::TriggerCtx { card: Some(id), ..Default::default() }))
                    && valid.as_ref().map_or(true, |v| self.card_matches(v, id, src, o.controller))
            })
        })
    }

    /// 在重置步骤里这个永久物不重置。
    pub(crate) fn untap_prevented(&self, id: ObjectId, in_untap_step: bool) -> bool {
        if in_untap_step && self.obj(id).ext.skip_untap {
            return true;
        }
        self.repl_sources(None).into_iter().any(|src| {
            let o = self.obj(src);
            self.repls(src).iter().any(|r| {
                let ReplEvent::Untap { valid, own_step, step_player } = &r.event else { return false };
                (in_untap_step || !own_step)
                    && step_player.as_ref().map_or(true, |v| in_untap_step && self.player_matches_from(v, self.active, o.controller, Some(src)))
                    && r.zones.contains(&o.zone)
                    && r.condition.as_ref().map_or(true, |c| self.condition_at(c, src, o.controller, o.kicked, o.x, &crate::state::TriggerCtx { card: Some(id), ..Default::default() }))
                    && valid.as_ref().map_or(true, |v| self.card_matches(v, id, src, o.controller))
            })
        })
    }

    /// 这位牌手不会输（「你不会输掉这盘游戏」）。
    pub(crate) fn loss_prevented(&self, p: PlayerId, why: crate::card::replacement::LossReason) -> bool {
        self.trx_loss_prevented(p) || self.repl_sources(None).into_iter().any(|src| {
            let o = self.obj(src);
            self.repls(src).iter().any(|r| {
                let ReplEvent::GameLoss { player, reason } = &r.event else { return false };
                reason.map_or(true, |x| x == why) && r.zones.contains(&o.zone) && player.as_ref().map_or(true, |v| self.player_matches_from(v, p, o.controller, Some(src)))
                    // 带条件的（Gideon of the Trials 的徽记：只要你操控一个 Gideon 鹏洛客）
                    && r.condition.as_ref().map_or(true, |c| self.condition_at(c, src, o.controller, o.kicked, o.x, &crate::state::TriggerCtx::default()))
            })
        })
    }

    /// 主动牌手这个步骤被跳过。
    pub(crate) fn step_skipped(&self, step: Step, active: PlayerId) -> bool {
        self.repl_sources(None).into_iter().any(|src| {
            let o = self.obj(src);
            self.repls(src).iter().any(|r| {
                let ReplEvent::BeginPhase { steps, player } = &r.event else { return false };
                // 改成别的事的在 crate::replacement::turn_structure
                r.action == crate::card::ReplAction::Prevent
                    && steps.contains(&step) && r.zones.contains(&o.zone) && player.as_ref().map_or(true, |v| self.player_matches_from(v, active, o.controller, Some(src)))
                    // 带条件的跳过（Gibbering Descent：地狱狂才跳过维持）
                    && r.condition.as_ref().map_or(true, |c| self.condition_at(c, src, o.controller, o.kicked, o.x, &crate::state::TriggerCtx::default()))
            })
        })
    }

    /// 这个来源的起动式异能此刻能不能起动（「……的起动式异能不能起动」）。
    pub(crate) fn ability_activation_allowed(&self, player: PlayerId, source: ObjectId) -> bool {
        self.activation_allowed(player, source, false)
    }

    /// 同上；`mana` 为真时问的是法术力异能。
    pub(crate) fn activation_allowed(&self, player: PlayerId, source: ObjectId, mana: bool) -> bool {
        !self.stx_cant_activate(source, mana) && !self.active_statics().iter().any(|(s, st)| self.cant_be_activated_hit(*s, st, player, source, mana))
    }

    /// 来源 `s` 的这条「不能起动」（不分类别的那种）管不管得到 `source` 上的异能。
    pub(crate) fn cant_be_activated_hit(&self, s: ObjectId, st: &StaticDef, player: PlayerId, source: ObjectId, mana: bool) -> bool {
        let StaticDef::CantBeActivated { valid, activator, mana: m, kind } = st else { return false };
        // 只管某一类异能的另按具体异能判（crate::statics::restrictions）
        if kind.is_some() || mana && !m {
            return false;
        }
        let ctl = self.obj(s).controller;
        self.card_matches(valid, source, s, ctl) && activator.as_ref().map_or(true, |v| self.player_matches_from(v, player, ctl, Some(s))) && !self.stx_ignored(s, self.obj(source).controller)
    }

    /// 这个对象有来自 `source` 的保护（702.16）：反色保护与「来自某类」的保护。
    pub(crate) fn protected_from(&self, id: ObjectId, source: ObjectId) -> bool {
        self.protected_from_as(id, source, false)
    }

    /// 同上；`ability`：明知来源这回是在起动异能（「反咒语保护」不挡，哪怕来源牌还在手上）。
    pub(crate) fn protected_from_as(&self, id: ObjectId, source: ObjectId, ability: bool) -> bool {
        self.protected_from_inner(id, source, ability, false)
    }

    /// 状态动作问「挂在上面的灵气／武具 `att` 会不会因为保护掉下来」（704.5m／704.5n）：
    /// 写了「这个效果不移除……」的保护（Spectra Ward、White Ward、Benevolent Blessing）放过它点名的贴附物。
    pub(crate) fn protection_removes(&self, id: ObjectId, att: ObjectId) -> bool {
        self.protected_from_inner(id, att, false, true)
    }

    fn protected_from_inner(&self, id: ObjectId, source: ObjectId, ability: bool, removal: bool) -> bool {
        let c = self.chars(id);
        let src_colors: &[crate::mana::Color] = if self.colorless_as_damage_source(source) { &[] } else { &self.chars(source).colors };
        let ctl = self.obj(id).controller;
        c.keywords.iter().any(|k| match k {
            Keyword::Protection(col) => src_colors.contains(col),
            Keyword::ProtectionFrom(_, Some(spare)) if removal && self.protection_spares(spare, id, source) => false,
            // 别的牌赋予的保护，筛选按给出它的那张牌来读（记忆里的所选颜色在它身上）
            Keyword::ProtectionFrom(v, spare) => !(ability && v.spells_only()) && self.protection_quality_hits(v, source, spare.as_ref().and_then(|s| s.host).unwrap_or(id), ctl),
            Keyword::ProtectionFromPlayer(p) => self.obj(source).controller == *p,
            _ => false,
        })
    }

    /// 这条保护的例外点不点到贴附物 `att`（`id`：保护长在谁身上，例外没记来源时就当是它自己印的）。
    fn protection_spares(&self, spare: &crate::card::keyword::ProtSpare, id: ObjectId, att: ObjectId) -> bool {
        let host = spare.host.unwrap_or(id);
        match &spare.what {
            crate::card::keyword::SpareWhat::Host => att == host,
            crate::card::keyword::SpareWhat::Valid(v) => self.card_matches(v, att, host, self.obj(host).controller),
            crate::card::keyword::SpareWhat::Nothing => false,
        }
    }

    /// 「来自某类」的保护挡不挡这个来源。写成牌手的（`Protection:Player.Opponent`、真名宿敌的
    /// `Player.PlayerUID_ChosenPlayerUID`）是「来自那位牌手」＝挡那位牌手操控的一切（702.16），
    /// 拿来源的操控者去比，不能把来源当牌比（牌永远不是牌手，等于从来不挡）。
    /// `host`：保护长在谁身上（「所选牌手」记在它那里），`you`：从谁的角度看「对手」。
    pub(crate) fn protection_quality_hits(&self, v: &crate::card::ValidExpr, source: ObjectId, host: ObjectId, you: PlayerId) -> bool {
        self.card_matches(v, source, host, you) || (v.allows_players() && self.player_matches_from(v, self.obj(source).controller, you, Some(host)))
    }

    /// 「来自某类的辟邪」挡不挡这个来源（只挡对手的，702.11d）。
    pub(crate) fn hexproof_from_blocks(&self, id: ObjectId, source: ObjectId, you: PlayerId) -> bool {
        let ctl = self.obj(id).controller;
        self.is_opponent(ctl, you)
            && self.chars(id).keywords.iter().any(|k| matches!(k, Keyword::HexproofFrom(v) if self.card_matches(v, source, id, ctl)))
            // 它也是辟邪异能：「如同没有辟邪」一样管它
            && !self.stx_ignores_hexproof(crate::state::Target::Object(id), you)
    }

    /// 关键字带来的阻挡限制：暗影、骑术、潜匿、不能阻挡、来自某类的保护。
    pub(crate) fn kw_block_allowed(&self, blocker: ObjectId, attacker: ObjectId) -> bool {
        let a = self.chars(attacker);
        let b = self.chars(blocker);
        if b.has(&Keyword::CantBlock) || b.has(&Keyword::CantAttackOrBlock) || b.has(&Keyword::Decayed) || self.landwalk_valid_blocks(blocker, attacker) {
            return false;
        }
        // 释放：有 +1/+1 指示物时不能阻挡（702.98a）
        if b.has(&Keyword::Unleash) && self.obj(blocker).counters.get(&crate::card::CounterKind::P1P1).copied().unwrap_or(0) > 0 {
            return false;
        }
        // 暗影：只能挡有暗影的，也只能被有暗影的挡（702.28b）
        if a.has(&Keyword::Shadow) != b.has(&Keyword::Shadow) && !self.stx_blocks_shadow(blocker, attacker) {
            return false;
        }
        if a.has(&Keyword::Horsemanship) && !b.has(&Keyword::Horsemanship) {
            return false;
        }
        if a.has(&Keyword::Skulk) && b.power.unwrap_or(0) > a.power.unwrap_or(0) {
            return false;
        }
        !self.protected_from(attacker, blocker)
    }

    /// 这张牌此刻能不能由这位牌手从它所在的区使用（「你可以施放／使用……」）：返回是否免付法术力费用。
    pub(crate) fn may_play(&self, player: PlayerId, card: ObjectId) -> Option<bool> {
        // 次数、谁能用、只给费用办法的……见 crate::statics
        self.stx_may_play(player, card, false)
    }

    /// 守军也能攻击（「可以如同没有守军一般攻击」）。
    pub(crate) fn can_attack_despite_defender(&self, id: ObjectId) -> bool {
        self.active_statics().iter().any(|(s, st)| matches!(st, StaticDef::CanAttackDefender { valid } if self.card_matches(valid, id, *s, self.obj(*s).controller)))
    }

    /// 这个生物能不能攻击这位牌手（「除非防御牌手操控海岛，否则不能攻击」）。
    pub(crate) fn attack_allowed_against(&self, id: ObjectId, defender: PlayerId) -> bool {
        !self.active_statics().iter().any(|(s, st)| match st {
            StaticDef::CantAttackUnless { valid, cond, negate } => {
                let ctl = self.obj(*s).controller;
                if !self.card_matches(valid, id, *s, ctl) {
                    return false;
                }
                let has = self.permanents_of(defender).into_iter().any(|p| self.card_matches(cond, p, *s, ctl));
                has == *negate
            }
            StaticDef::CantAttackUnlessDefender { valid, test } => {
                let ctl = self.obj(*s).controller;
                if !self.card_matches(valid, id, *s, ctl) {
                    return false;
                }
                use crate::card::statics::DefenderTest;
                let ok = match test {
                    DefenderTest::Poisoned => self.poison(defender) > 0,
                    DefenderTest::Monarch => self.fx.monarch == Some(defender),
                    DefenderTest::GraveyardAtLeast(n) => self.player(defender).graveyard.len() as u32 >= *n,
                    DefenderTest::FewerThanYou(creatures) => {
                        let count = |p: PlayerId| self.permanents_of(p).into_iter().filter(|&o| if *creatures { self.is_creature(o) } else { self.chars(o).is(crate::card::CardType::Land) }).count();
                        count(defender) < count(ctl)
                    }
                };
                !ok
            }
            _ => false,
        })
    }

    /// 阻挡数目的限制（「只能被一个生物阻挡」「要三个以上生物才能阻挡」）。
    pub(crate) fn blocker_counts_ok(&self, attackers: &[ObjectId], blocks: &[(ObjectId, ObjectId)]) -> Result<(), String> {
        for &a in attackers {
            let n = blocks.iter().filter(|(_, x)| *x == a).count() as u32;
            if n == 0 {
                continue;
            }
            for (s, st) in self.active_statics() {
                if let StaticDef::MinMaxBlocker { valid, min, max } = st {
                    if !self.card_matches(&valid, a, s, self.obj(s).controller) {
                        continue;
                    }
                    // 「要防御牌手的所有生物来阻挡」：按阻挡者的操控者现有的生物数算
                    let min = min.map(|m| {
                        if m != u32::MAX {
                            return m;
                        }
                        let Some(&(b, _)) = blocks.iter().find(|(_, x)| *x == a) else { return 0 };
                        let p = self.obj(b).controller;
                        self.permanents_of(p).into_iter().filter(|&c| self.chars(c).is(crate::card::CardType::Creature)).count() as u32
                    });
                    if min.is_some_and(|m| n < m) || max.is_some_and(|m| n > m) {
                        return Err(format!("{a:?} 的阻挡数目不对"));
                    }
                }
            }
        }
        Ok(())
    }

    /// 战斗伤害按什么算：一般是力量，「以防御力而非力量分配战斗伤害」的用防御力。
    pub(crate) fn combat_damage_amount(&self, id: ObjectId) -> i32 {
        // 「不分配战斗伤害」（效果长尾）
        if self.tail_no_combat_damage(id) {
            return 0;
        }
        let c = self.chars(id);
        let by_toughness = self.active_statics().iter().any(|(s, st)| matches!(st, StaticDef::CombatDamageToughness { valid } if self.card_matches(valid, id, *s, self.obj(*s).controller)));
        let amount = if by_toughness { c.toughness.unwrap_or(0) } else { c.power.unwrap_or(0) };
        if amount < 0 && self.active_statics().iter().any(|(s, st)| matches!(st, StaticDef::CombatDamageNegatePower { valid } if self.card_matches(valid, id, *s, self.obj(*s).controller))) {
            return -amount;
        }
        amount
    }

    /// 这位牌手不能得到生命。
    pub(crate) fn cant_gain_life(&self, p: PlayerId) -> bool {
        self.active_statics().iter().any(|(s, st)| matches!(st, StaticDef::CantGainLife { player } if self.player_matches_from(player, p, self.obj(*s).controller, Some(*s))))
            // 「改为不获得生命」写成防止式替代（Sulfuric Vortex 的 `R:Event$ GainLife | Prevent$ True`）：
            // 改数量的替代表里不收 Prevent，要在这里认
            || self.ability_sources().into_iter().any(|src| {
                let o = self.obj(src);
                !self.chars(src).abilities_removed
                    && self.repls(src).iter().any(|r| {
                        r.action == crate::card::ReplAction::Prevent
                            && (o.zone != Zone::Battlefield || r.zones.contains(&Zone::Battlefield))
                            && matches!(&r.event, crate::card::ReplEvent::GainLife { player } if player.as_ref().map_or(true, |v| self.player_matches_from(v, p, o.controller, Some(src))))
                            && r.condition.as_ref().map_or(true, |c| self.condition_at(c, src, o.controller, o.kicked, o.x, &crate::state::TriggerCtx { player: Some(p), ..Default::default() }))
                    })
            })
    }

    /// 「不能成为……的目标」的静态能力。
    pub(crate) fn cant_target_static(&self, target: crate::state::Target, source: ObjectId, you: PlayerId) -> bool {
        let spell = self.obj(source).zone == Zone::Stack;
        self.active_statics().iter().any(|(s, st)| match st {
            StaticDef::CantTarget { target: vt, source: vs, activator, spell_only, ability_only } => {
                let ctl = self.obj(*s).controller;
                (!*spell_only || spell)
                    && (!*ability_only || !spell)
                    && vt.as_ref().map_or(true, |v| self.target_matches(v, target, *s, ctl))
                    && vs.as_ref().map_or(true, |v| self.card_matches(v, source, *s, ctl))
                    && activator.as_ref().map_or(true, |v| self.player_matches_from(v, you, ctl, Some(*s)))
            }
            _ => false,
        })
    }

    /// 「同类触发多触发一次」（Panharmonicon）：这件事让这个来源的触发多触发几次。
    pub(crate) fn extra_trigger_times(&self, source: ObjectId, ev: &crate::events::Event) -> usize {
        self.extra_trigger_times_in(source, ev, &[])
    }

    /// 同上；成批换区（「一个或多个……进场」）只看 `hits` 里那几张（触发数进去的），空的就整批都看。
    pub(crate) fn extra_trigger_times_in(&self, source: ObjectId, ev: &crate::events::Event, hits: &[crate::state::Target]) -> usize {
        let moves: Vec<(ObjectId, ObjectId, Zone, Zone)> = match ev {
            crate::events::Event::ZoneChanged { from, to, from_zone, to_zone, .. } => vec![(*from, *to, *from_zone, *to_zone)],
            crate::events::Event::ZoneBatch { moves } => moves.clone(),
            _ => return 0,
        };
        // 离场触发回头看：和它同时离场的「多触发一次」来源也算（603.10a，特莎·卡尔洛夫和生物一起死）
        self.active_statics_with(&crate::state::TriggerCtx::default(), &self.lookback_static_sources(ev))
            .iter()
            .filter(|(s, st)| match st {
                StaticDef::Panharmonicon { card, cause, origin, destination, zones } => {
                    let ctl = self.obj(*s).controller;
                    let src_zone = if self.obj(source).zone == Zone::Gone { Zone::Battlefield } else { self.obj(source).zone };
                    zones.as_ref().map_or(src_zone == Zone::Battlefield, |z| z.contains(&src_zone))
                        && card.as_ref().map_or(true, |v| self.card_matches(v, source, *s, ctl))
                        && moves.iter().any(|(from, to, from_zone, to_zone)| {
                            let subject = if *from_zone == Zone::Battlefield { *from } else { *to };
                            (hits.is_empty() || hits.contains(&crate::state::Target::Object(subject)))
                                && origin.as_ref().map_or(true, |z| z.contains(from_zone))
                                && destination.as_ref().map_or(true, |z| z.contains(to_zone))
                                && cause.as_ref().map_or(true, |v| self.card_matches(v, subject, *s, ctl))
                        })
                }
                _ => false,
            })
            .count()
    }

    /// 可以从别的区下的地。
    pub(crate) fn may_play_land(&self, player: PlayerId, card: ObjectId) -> bool {
        let o = self.obj(card);
        // 乱斗：本回合弃掉的地可以从坟场下
        let mayhem = o.zone == Zone::Graveyard && self.kw.discarded_turn.contains(&card) && self.chars(card).keywords.contains(&Keyword::Mayhem(None));
        o.zone != Zone::Hand && (self.stx_may_play_land(player, card) || mayhem || self.adventure_land_playable(player, card))
    }

    /// 带历险的地历险结算后待在放逐区：主人以后可以把它当地下（715.4，吉多尔，贵族之都）。
    pub(crate) fn adventure_land_playable(&self, player: PlayerId, card: ObjectId) -> bool {
        let o = self.obj(card);
        o.zone == Zone::Exile && o.form.on_adventure && o.owner == player
    }
}
