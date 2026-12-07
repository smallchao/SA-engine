//! 战斗上的长尾静态能力：必须阻挡、必须攻击某些牌手、如同没被阻挡、无视地行、攻击／阻挡数目上限，
//! 以及不受传奇规则约束。

use crate::card::statics::restrictions::StxStatic;
use crate::card::{Keyword, StaticDef, ValidExpr};
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, Target};

impl Game {
    /// 此刻起作用的这一块长尾静态能力。
    /// 和 active_statics 同一批来源，只是先挑出这一块的再克隆（这些查询很频繁）。
    pub(crate) fn stx_statics(&self) -> Vec<(ObjectId, StxStatic)> {
        self.stx_statics_with(&[])
    }

    /// 同上，再加上 `extra` 这几个来源（离场事件回头看：crate::lki 的 lookback_static_sources）。
    pub(crate) fn stx_statics_with(&self, extra: &[ObjectId]) -> Vec<(ObjectId, StxStatic)> {
        let mut out = Vec::new();
        let mut sources = self.ability_sources();
        sources.extend(extra.iter().copied().filter(|x| !sources.contains(x)).collect::<Vec<_>>());
        for s in sources {
            let granted = self.chars(s).granted.iter().filter_map(|g| match g {
                crate::card::activated::Granted::Static(st) => Some(st),
                _ => None,
            });
            for st in self.obj(s).def.statics.iter().chain(granted) {
                if let StaticDef::Stx(b) = &st.def {
                    if self.static_condition_ok(st, s) {
                        out.push((s, (**b).clone()));
                    }
                }
            }
        }
        for (s, def) in self.stx_stack_statics() {
            if let StaticDef::Stx(b) = def {
                out.push((s, *b));
            }
        }
        out
    }

    fn stx_card_hit(&self, pick: impl Fn(&StxStatic) -> Option<&ValidExpr>, id: ObjectId) -> bool {
        self.stx_statics().iter().any(|(s, st)| pick(st).is_some_and(|v| self.card_matches(v, id, *s, self.obj(*s).controller)))
    }

    pub(crate) fn stx_must_block(&self, id: ObjectId) -> bool {
        self.stx_card_hit(|st| if let StxStatic::MustBlock { valid } = st { Some(valid) } else { None }, id)
    }

    /// 不能被传送上去（Marooned）：Beam me up 的费用不能把它移回手上。
    pub(crate) fn stx_cant_be_beamed_up(&self, id: ObjectId) -> bool {
        self.stx_card_hit(|st| if let StxStatic::CantBeBeamedUp { valid } = st { Some(valid) } else { None }, id)
    }

    pub(crate) fn stx_damage_as_unblocked(&self, id: ObjectId) -> bool {
        self.stx_card_hit(|st| if let StxStatic::DamageAsUnblocked { valid } = st { Some(valid) } else { None }, id)
    }

    /// 这个生物身上「要攻击这些牌手」的要求：(来源, 牌手筛选)。
    fn stx_attack_reqs(&self, id: ObjectId) -> Vec<(ObjectId, ValidExpr)> {
        self.stx_statics()
            .into_iter()
            .filter_map(|(s, st)| match st {
                StxStatic::MustAttackDefender { valid, defender } if self.card_matches(&valid, id, s, self.obj(s).controller) => Some((s, defender)),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn stx_must_attack(&self, id: ObjectId) -> bool {
        !self.stx_attack_reqs(id).is_empty()
    }

    fn stx_can_attack(&self, a: ObjectId, d: Target) -> bool {
        self.attack_allowed_against(a, self.defending_player(d)) && !self.tail_cant_attack(a, d) && self.tail_attack_tax(a, d).is_free()
    }

    /// 这个生物这样攻击（`None`＝不攻击）满足了几条进攻要求（508.1d 数要求）：
    /// 「如果可能就攻击」一条；每位激怒者各一条「攻击他以外的牌手」（701.15b、c）；每条「要攻击某某」一条。
    pub(crate) fn attack_reqs_obeyed(&self, a: ObjectId, d: Option<Target>) -> u32 {
        let Some(d) = d else { return 0 };
        let mut n = u32::from(self.must_attack(a));
        if let Target::Player(p) = d {
            n += self.goaders(a).into_iter().filter(|g| *g != p).count() as u32;
        }
        n += self
            .stx_attack_reqs(a)
            .iter()
            .filter(|(s, v)| match d {
                Target::Player(p) => self.player_matches_from(v, p, self.obj(*s).controller, Some(*s)),
                Target::Object(o) => !v.is_players_only() && self.card_matches(v, o, *s, self.obj(*s).controller),
            })
            .count() as u32;
        n
    }

    /// 这个生物在不违反限制、不用付费的前提下最多能满足几条要求，以及满足最多的第一个攻击对象。
    pub(crate) fn attack_reqs_best(&self, a: ObjectId, defenders: &[Target]) -> (u32, Option<Target>) {
        let mut best = (0, None);
        for &d in defenders {
            if !self.stx_can_attack(a, d) {
                continue;
            }
            let n = self.attack_reqs_obeyed(a, Some(d));
            if best.1.is_none() || n > best.0 {
                best = (n, Some(d));
            }
        }
        best
    }

    /// 界面里想让 `a` 攻击 `chosen`：若换个对象能多满足进攻要求（被激怒不能打激怒者、有「要攻击某某」），就改去那个对象（508.1d）。
    pub fn attack_target_for(&self, a: ObjectId, chosen: Target, defenders: &[Target]) -> Target {
        if !self.must_attack(a) {
            return chosen;
        }
        let (best, to) = self.attack_reqs_best(a, defenders);
        match to {
            Some(to) if self.attack_reqs_obeyed(a, Some(chosen)) < best => to,
            _ => chosen,
        }
    }

    /// 默认回答里必须攻击的生物攻击谁：满足要求最多的第一个，不然是第一个。
    pub fn stx_default_defender(&self, a: ObjectId, defenders: &[Target]) -> Target {
        self.attack_reqs_best(a, defenders).1.unwrap_or(defenders[0])
    }

    /// 宣告的进攻合不合这一块的要求与限制。
    pub(crate) fn stx_attackers_ok(&self, candidates: &[ObjectId], defenders: &[Target], attackers: &[(ObjectId, Target)]) -> Result<(), String> {
        for &c in candidates {
            if !self.must_attack(c) {
                continue;
            }
            let attacked = attackers.iter().find(|(a, _)| *a == c).map(|(_, d)| *d);
            let (best, _) = self.attack_reqs_best(c, defenders);
            match attacked {
                None if best > 0 && !self.must_attack_excused(c, candidates, defenders, attackers) => return Err(format!("{c:?} 必须攻击")),
                // 攻了，但换个对象能多满足几条要求（被激怒却去打激怒者、有「要攻击某某」却打了别人）：508.1d 要满足得最多
                Some(d) if self.stx_can_attack(c, d) && self.attack_reqs_obeyed(c, Some(d)) < best => return Err(format!("{c:?} 要攻击能满足更多要求的对象")),
                _ => {}
            }
        }
        Ok(())
    }

    /// 「最多 n 个生物能攻击（你）」。
    pub(crate) fn stx_max_attackers_ok(&self, attackers: &[(ObjectId, Target)]) -> Result<(), String> {
        for (s, st) in self.stx_statics() {
            let StxStatic::MaxAttackers { max, defender } = st else { continue };
            let ctl = self.obj(s).controller;
            let n = attackers.iter().filter(|(_, d)| defender.as_ref().map_or(true, |v| self.target_matches(v, *d, s, ctl))).count() as u32;
            if n > max {
                return Err(format!("最多 {max} 个生物能这样攻击"));
            }
        }
        Ok(())
    }

    fn stx_single_blockable(&self, b: ObjectId, a: ObjectId) -> bool {
        let c = self.chars(a);
        self.can_block(b, a) && !c.has(&Keyword::Menace) && !c.has(&Keyword::BlockedByTwoOrMore)
    }

    /// 宣告的阻挡合不合这一块的要求与限制。
    pub(crate) fn stx_blocks_ok(&self, player: PlayerId, candidates: &[ObjectId], attackers: &[ObjectId], blocks: &[(ObjectId, ObjectId)]) -> Result<(), String> {
        let mut blockers: Vec<ObjectId> = blocks.iter().map(|(b, _)| *b).collect();
        blockers.sort();
        blockers.dedup();
        for &b in candidates {
            if !blockers.contains(&b) && self.stx_must_block(b) && attackers.iter().any(|&a| self.stx_single_blockable(b, a)) {
                return Err(format!("{b:?} 能阻挡就必须阻挡"));
            }
        }
        for (s, st) in self.stx_statics() {
            let StxStatic::MaxBlockers { max, defender } = st else { continue };
            let ctl = self.obj(s).controller;
            if defender.as_ref().map_or(true, |v| self.player_matches_from(v, player, ctl, Some(s))) && blockers.len() as u32 > max {
                return Err(format!("最多 {max} 个生物能阻挡"));
            }
        }
        Ok(())
    }

    /// 默认阻挡方案补上「必须阻挡」的。
    pub(crate) fn stx_required_blocks(&self, candidates: &[ObjectId], attackers: &[ObjectId], blocks: &mut Vec<(ObjectId, ObjectId)>) {
        for &b in candidates {
            if blocks.iter().any(|(x, _)| *x == b) || !self.stx_must_block(b) {
                continue;
            }
            if let Some(&a) = attackers.iter().find(|&&a| self.stx_single_blockable(b, a)) {
                blocks.push((b, a));
            }
        }
    }

    /// 这种地行对这个阻挡者不算数。
    pub(crate) fn stx_ignores_landwalk(&self, blocker: ObjectId, land: &str) -> bool {
        self.stx_statics().iter().any(|(s, st)| match st {
            StxStatic::IgnoreLandwalk { land: l, blocker: vb } => {
                l.as_deref().map_or(true, |l| l == land) && vb.as_ref().map_or(true, |v| self.card_matches(v, blocker, *s, self.obj(*s).controller))
            }
            _ => false,
        })
    }

    /// 不受传奇规则约束（704.5j）。
    pub(crate) fn stx_ignores_legend_rule(&self, id: ObjectId) -> bool {
        self.stx_statics().iter().any(|(s, st)| match st {
            StxStatic::IgnoreLegendRule { valid } => valid.as_ref().map_or(true, |v| self.card_matches(v, id, *s, self.obj(*s).controller)),
            _ => false,
        })
    }
}

impl Game {
    /// 这个来源的这条触发要多触发几次（一般形式的 Panharmonicon）。
    pub(crate) fn stx_extra_triggers(&self, src: ObjectId, mode: &crate::card::TriggerMode, ctx: &crate::state::TriggerCtx, ev: &crate::events::Event) -> usize {
        use crate::card::statics::restrictions::TrigKind;
        use crate::card::trigger::params::{TrxMode, TrxTrigger};
        use crate::card::TriggerMode as M;
        self.stx_extra_triggers_of(src, ctx, ev, &|kind| match kind {
            TrigKind::Any => true,
            // 「单独进攻」「攻击某牌手」「每个被攻击的对象各一次」编译成长尾触发，同样是进攻触发（风暴利刃雷游、境井仁）
            TrigKind::Attacks => {
                use crate::card::trigger::combat_state::TailTrigger;
                matches!(mode, M::Attacks { .. } | M::AttackersDeclared { .. })
                    || matches!(mode, M::Tail(t) if matches!(**t, TailTrigger::Attacks { .. } | TailTrigger::AttackersDeclared { .. }))
            }
            TrigKind::LifeGained => matches!(mode, M::LifeGained { .. }),
            TrigKind::Drawn => matches!(mode, M::Drawn { .. }),
            TrigKind::Damage => {
                matches!(mode, M::DamageDone { .. } | M::DamageDoneOnce { .. } | M::DamageDealtOnce { .. })
                    || matches!(mode, M::Trx(t) if matches!(**t, TrxTrigger::DamageAll { .. }))
            }
            // 房间异能不是触发定义，在 seat::dungeon 进房间时另数
            TrigKind::RoomEntered => false,
            TrigKind::SpellCast => matches!(mode, M::SpellCast { .. }) || matches!(mode, M::Trx(t) if matches!(&**t, TrxTrigger::More(m) if matches!(**m, TrxMode::SpellCopy { .. }))),
            TrigKind::TurnFaceUp => matches!(mode, M::Form(crate::card::faces::FormTrigger::TurnFaceUp { .. })),
            TrigKind::BecomesTarget => matches!(mode, M::BecomesTarget { .. }) || matches!(mode, M::Trx(t) if matches!(&**t, TrxTrigger::More(m) if matches!(**m, TrxMode::BecomesTargetOnce { .. }))),
        })
    }

    /// 同上，触发属于哪一类由调用方说（关键字带出的触发没有触发定义可看，crate::triggers::modes）。
    pub(crate) fn stx_extra_triggers_of(&self, src: ObjectId, ctx: &crate::state::TriggerCtx, ev: &crate::events::Event, kind_ok: &dyn Fn(&crate::card::statics::restrictions::TrigKind) -> bool) -> usize {
        let src_zone = match self.obj(src).zone {
            crate::state::Zone::Gone => crate::state::Zone::Battlefield,
            z => z,
        };
        // 关键字带出的施放触发（勇武、灵技）上下文是空的：起因和施放者从这件事本身取（二元之声薇兰）
        let (ev_card, ev_player) = match ev {
            crate::events::Event::SpellCast { player, card, .. } | crate::events::Event::SpellCopied { player, card } => (Some(*card), Some(*player)),
            _ => (None, None),
        };
        // 离场触发回头看：和它同时离场的「多触发一次」来源也算（603.10a）
        self.stx_statics_with(&self.lookback_static_sources(ev))
            .iter()
            .filter(|(s, st)| {
                let StxStatic::TriggerTwice { card, kind, cause, player, target, combat, zones } = st else { return false };
                let ctl = self.obj(*s).controller;
                let kind_ok = kind_ok(kind);
                // 伤害：受伤的对象、是否战斗伤害按这件事看
                let hit_ok = || {
                    if target.is_none() && combat.is_none() {
                        return true;
                    }
                    // 成为目标：看成为目标的那个（Valiant Emberkin「你操控的生物成为目标」）
                    if let crate::events::Event::BecameTarget { target: t, .. } = ev {
                        return target.as_ref().map_or(true, |v| self.target_matches(v, *t, *s, ctl));
                    }
                    let hits: Vec<(ObjectId, crate::state::Target, bool)> = match ev {
                        crate::events::Event::Damage { source, target, combat, .. } => vec![(*source, *target, *combat)],
                        crate::events::Event::DamageBatch { hits } => hits.iter().map(|&(s, t, _, c)| (s, t, c)).collect(),
                        _ => vec![],
                    };
                    hits.iter().any(|&(hs, t, c)| {
                        ctx.card.map_or(true, |x| x == hs)
                            && ctx.target.map_or(true, |x| x == t)
                            && combat.map_or(true, |want| want == c)
                            && target.as_ref().map_or(true, |v| self.target_matches(v, t, *s, ctl))
                    })
                };
                kind_ok
                    && zones.as_ref().map_or(src_zone == crate::state::Zone::Battlefield, |z| z.contains(&src_zone))
                    && hit_ok()
                    && self.card_matches(card, src, *s, ctl)
                    && cause.as_ref().map_or(true, |v| match ctx.attacker.or(ctx.card).or(ev_card) {
                        Some(c) => self.card_matches(v, c, *s, ctl),
                        // 「宣告进攻者」「每个被攻击的对象各一次」的触发不记是哪只：这次宣告里攻击这个对象的生物都算起因
                        None => match ev {
                            crate::events::Event::AttackersDeclared { attackers } => {
                                attackers.iter().any(|&(a, d)| ctx.target.map_or(true, |t| t == d) && self.card_matches(v, a, *s, ctl))
                            }
                            _ => false,
                        },
                    })
                    && player.as_ref().map_or(true, |v| ctx.player.or(ev_player).is_some_and(|p| self.player_matches_from(v, p, ctl, Some(*s))))
            })
            .count()
    }
}

impl Game {
    /// 这一组阻挡要付的法术力。
    pub(crate) fn stx_block_tax(&self, blocks: &[(ObjectId, ObjectId)]) -> crate::mana::ManaCost {
        let mut total = crate::mana::ManaCost::default();
        for (s, st) in self.stx_statics() {
            let StxStatic::BlockTax { valid, attacker, cost, x, .. } = st else { continue };
            let ctl = self.obj(s).controller;
            let xv = x.as_ref().map_or(0, |a| self.eval_static_amount(a, Some(s), ctl).max(0) as u32);
            for &(b, a) in blocks {
                if valid.as_ref().map_or(true, |v| self.card_matches(v, b, s, ctl)) && attacker.as_ref().map_or(true, |v| self.card_matches(v, a, s, ctl)) {
                    total = total.plus(&cost.with_x(xv));
                }
            }
        }
        total
    }

    /// 宣告阻挡时付掉阻挡的费用（自动挑法术力来源）；付不起就不能这样阻挡。
    pub(crate) fn stx_pay_block_tax(&mut self, player: PlayerId, blocks: &[(ObjectId, ObjectId)]) -> Result<(), crate::decision::EngineError> {
        let tax = self.stx_block_tax(blocks);
        if tax.is_free() {
            return Ok(());
        }
        let payment = self.plan_block_tax(player, &tax, blocks).ok_or_else(|| crate::decision::EngineError::Illegal("付不起阻挡的费用".into()))?;
        self.pay_mana(player, &tax, &payment);
        Ok(())
    }
}

impl Game {
    /// 这个地城的房间异能要多触发几次。
    pub(crate) fn stx_extra_room_triggers(&self, dungeon: ObjectId) -> usize {
        use crate::card::statics::restrictions::TrigKind;
        self.stx_statics()
            .iter()
            .filter(|(s, st)| matches!(st, StxStatic::TriggerTwice { card, kind: TrigKind::RoomEntered, .. } if self.card_matches(card, dungeon, *s, self.obj(*s).controller)))
            .count()
    }
}

impl Game {
    /// 替 `p` 宣告进攻（`attack`）或阻挡的牌手；没有这类效果是 None。后来的效果说了算。
    pub(crate) fn stx_combat_decider(&self, p: PlayerId, attack: bool) -> Option<PlayerId> {
        use crate::card::statics::restrictions::Decider;
        let mut out = None;
        for (s, st) in self.stx_statics() {
            let StxStatic::Declares { players, attack: a, block: b } = st else { continue };
            let ctl = self.obj(s).controller;
            let Some(d) = (if attack { a } else { b }) else { continue };
            if self.player_matches_from(&players, p, ctl, Some(s)) {
                out = Some(match d {
                    Decider::You => ctl,
                    Decider::AttackingPlayer => self.active,
                });
            }
        }
        out.filter(|&q| q != p && !self.player(q).lost)
    }

    /// 宣告进攻、阻挡的问题交给替他宣告的人回答。
    pub(crate) fn stx_redirect_combat(&self, d: crate::decision::Decision) -> crate::decision::Decision {
        use crate::decision::Decision;
        let mut d = d;
        match &mut d {
            Decision::DeclareAttackers { player, .. } => {
                if let Some(q) = self.stx_combat_decider(*player, true) {
                    *player = q;
                }
            }
            Decision::DeclareBlockers { player, .. } => {
                if let Some(q) = self.stx_combat_decider(*player, false) {
                    *player = q;
                }
            }
            Decision::PickCards { player, purpose: crate::decision::Purpose::Search, options, .. } => {
                if let Some(q) = self.stx_search_controller(*player, options) {
                    *player = q;
                }
            }
            _ => {}
        }
        d
    }

    /// 替 `p` 搜寻他自己牌库的牌手（「对手搜寻牌库时由你操控他们」）。
    fn stx_search_controller(&self, p: PlayerId, options: &[ObjectId]) -> Option<PlayerId> {
        let own_library = options.first().is_some_and(|&c| self.obj(c).zone == crate::state::Zone::Library && self.obj(c).owner == p);
        if !own_library {
            return None;
        }
        let mut out = None;
        for (s, st) in self.stx_statics() {
            let StxStatic::ControlSearch { players } = st else { continue };
            let ctl = self.obj(s).controller;
            if ctl != p && self.player_matches_from(&players, p, ctl, Some(s)) {
                out = Some(ctl);
            }
        }
        out.filter(|&q| !self.player(q).lost)
    }

    /// 替别人宣告战斗的人提交的动作，以那位牌手的身份做。
    pub(crate) fn stx_combat_actor(&self, submitter: PlayerId) -> Option<PlayerId> {
        use crate::decision::Decision;
        match self.pending_raw() {
            Decision::DeclareAttackers { player, .. } if self.stx_combat_decider(player, true) == Some(submitter) => Some(player),
            Decision::DeclareBlockers { player, .. } if self.stx_combat_decider(player, false) == Some(submitter) => Some(player),
            Decision::PickCards { player, purpose: crate::decision::Purpose::Search, options, .. } if self.stx_search_controller(player, &options) == Some(submitter) => Some(player),
            _ => None,
        }
    }

    pub(crate) fn stx_block_tapped(&self, id: ObjectId) -> bool {
        self.stx_card_hit(|st| if let StxStatic::BlockTapped { valid } = st { Some(valid) } else { None }, id)
    }

    pub(crate) fn stx_attack_vigilance(&self, id: ObjectId) -> bool {
        self.stx_card_hit(|st| if let StxStatic::AttackVigilance { valid } = st { Some(valid) } else { None }, id)
    }

    /// 防御牌手使它不能被阻挡（「防御牌手有辐射指示物时不能被阻挡」）。
    pub(crate) fn stx_unblockable_vs(&self, blocker: ObjectId, attacker: ObjectId) -> bool {
        let defender = self.obj(blocker).controller;
        self.stx_statics().iter().any(|(s, st)| match st {
            StxStatic::UnblockableVs { attacker: va, defender: vd } => {
                let ctl = self.obj(*s).controller;
                self.card_matches(va, attacker, *s, ctl) && self.player_matches_from(vd, defender, ctl, Some(*s))
            }
            _ => false,
        })
    }

    /// 只凭「对某些对象如同有敏捷」才能进攻的生物，能不能进攻这个对象。
    fn stx_haste_vs_ok(&self, a: ObjectId, d: Target) -> bool {
        if self.controlled_since_turn_began(a) || self.has_keyword(a, &Keyword::Haste) || self.stx_any_attack_as_if_haste(a) {
            return true;
        }
        self.stx_statics().iter().any(|(s, st)| matches!(st, StxStatic::AttackAsIfHasteVs { target } if self.target_matches(target, d, *s, self.obj(*s).controller)))
    }

    fn stx_any_attack_as_if_haste(&self, a: ObjectId) -> bool {
        self.stx_statics().iter().any(|(s, st)| matches!(st, StxStatic::AttackAsIfHaste { valid } if self.card_matches(valid, a, *s, self.obj(*s).controller)))
    }

    /// 有「对某些对象如同有敏捷」的效果（候选进攻者先放进来，宣告时再按对象查）。
    pub(crate) fn stx_haste_vs_any(&self) -> bool {
        self.stx_statics().iter().any(|(_, st)| matches!(st, StxStatic::AttackAsIfHasteVs { .. }))
    }

    /// 「只能进攻所选方向上最近的对手」：这位牌手此刻被限定只能进攻的那位。
    fn stx_nearest_only(&self, attacker_ctl: PlayerId) -> Option<PlayerId> {
        let mut out = None;
        for (s, st) in self.stx_statics() {
            if !matches!(st, StxStatic::AttackNearestInDirection) {
                continue;
            }
            let host = self.effect_host(s);
            let Some(left) = self.flow3.left.get(&s).or_else(|| self.flow3.left.get(&host)).copied() else { continue };
            let mut q = attacker_ctl;
            for _ in 0..self.players.len() {
                q = if left { self.next_alive_after(q) } else { self.flow3_prev_alive(q) };
                if q != attacker_ctl && !self.same_team(q, attacker_ctl) {
                    out = Some(q);
                    break;
                }
            }
        }
        out
    }

    /// 能进攻的生物里，受「若……进攻，……也要进攻」牵连而必须进攻、却没进攻的。
    fn stx_missing_required(&self, candidates: &[ObjectId], defenders: &[Target], attackers: &[(ObjectId, Target)]) -> Option<ObjectId> {
        for (s, st) in self.stx_statics() {
            let StxStatic::AttackRequirement { trigger, required } = st else { continue };
            let ctl = self.obj(s).controller;
            for &(a, _) in attackers {
                if !self.card_matches(&trigger, a, s, ctl) {
                    continue;
                }
                if let Some(&c) = candidates.iter().find(|&&c| {
                    c != a && !attackers.iter().any(|(x, _)| *x == c) && self.card_matches(&required, c, s, ctl) && defenders.iter().any(|&d| self.stx_can_attack(c, d) && self.stx_haste_vs_ok(c, d))
                }) {
                    return Some(c);
                }
            }
        }
        None
    }

    /// 这一块对进攻宣告的要求与限制（接在 stx_attackers_ok 之后）。
    pub(crate) fn stx_attackers_ok2(&self, candidates: &[ObjectId], defenders: &[Target], attackers: &[(ObjectId, Target)]) -> Result<(), String> {
        for &(a, d) in attackers {
            if !self.stx_defender_vs_ok(a, d) {
                return Err(format!("{a:?} 有守军，不能进攻 {d:?}"));
            }
            if !self.stx_haste_vs_ok(a, d) {
                return Err(format!("{a:?} 不能进攻 {d:?}（只对某些对象如同有敏捷）"));
            }
            if let Some(only) = self.stx_nearest_only(self.obj(a).controller) {
                if self.defending_player(d) != only {
                    return Err(format!("{a:?} 只能进攻所选方向上最近的对手"));
                }
            }
        }
        if let Some(c) = self.stx_missing_required(candidates, defenders, attackers) {
            return Err(format!("{c:?} 也要进攻"));
        }
        if let Some(d) = self.stx_player_must_attack_unmet(candidates, defenders, attackers) {
            return Err(format!("至少要有一个生物进攻 {d:?}"));
        }
        Ok(())
    }

    /// 「每次战斗至少要用一个生物进攻（你）」没满足时，能满足它的一个进攻对象。
    fn stx_player_must_attack_unmet(&self, candidates: &[ObjectId], defenders: &[Target], attackers: &[(ObjectId, Target)]) -> Option<Target> {
        let me = candidates.first().map(|&c| self.obj(c).controller)?;
        for (s, st) in self.stx_statics() {
            let StxStatic::PlayerMustAttack { player, defender } = st else { continue };
            let ctl = self.obj(s).controller;
            if !self.player_matches_from(&player, me, ctl, Some(s)) {
                continue;
            }
            let fits = |d: Target| defender.as_ref().map_or(true, |v| self.target_matches(v, d, s, ctl));
            if attackers.iter().any(|&(_, d)| fits(d)) {
                continue;
            }
            if let Some(&d) = defenders.iter().find(|&&d| fits(d) && candidates.iter().any(|&c| self.stx_can_attack(c, d) && self.stx_haste_vs_ok(c, d))) {
                return Some(d);
            }
        }
        None
    }

    /// 默认进攻方案补上这一块的要求（被牵连的、至少一个的）。
    pub fn stx_complete_attack(&self, candidates: &[ObjectId], defenders: &[Target], attackers: &mut Vec<(ObjectId, Target)>) {
        for _ in 0..candidates.len() + 1 {
            if let Some(d) = self.stx_player_must_attack_unmet(candidates, defenders, attackers) {
                if let Some(&c) = candidates.iter().find(|&&c| !attackers.iter().any(|(x, _)| *x == c) && self.stx_can_attack(c, d) && self.stx_haste_vs_ok(c, d)) {
                    attackers.push((c, d));
                    continue;
                }
            }
            match self.stx_missing_required(candidates, defenders, attackers) {
                Some(c) => {
                    let d = defenders.iter().copied().find(|&d| self.stx_can_attack(c, d) && self.stx_haste_vs_ok(c, d)).unwrap_or(defenders[0]);
                    attackers.push((c, d));
                }
                None => break,
            }
        }
        // 只对某些对象如同有敏捷的，换到能进攻的对象上
        for (a, d) in attackers.iter_mut() {
            if !self.stx_haste_vs_ok(*a, *d) {
                if let Some(&nd) = defenders.iter().find(|&&x| self.stx_haste_vs_ok(*a, x) && self.stx_can_attack(*a, x)) {
                    *d = nd;
                }
            }
        }
    }
}

impl Game {
    /// 一次投票的全部选票：(投票人, 可以不投)。每人先投一票，再按「多投几票」的效果补上。
    pub(crate) fn stx_ballots(&self, voters: &[PlayerId]) -> Vec<(PlayerId, bool)> {
        let mut out = Vec::new();
        for &p in voters {
            out.push((p, false));
            for (s, st) in self.stx_statics() {
                let StxStatic::VoteMod { player, extra, optional, .. } = st else { continue };
                if self.player_matches_from(&player, p, self.obj(s).controller, Some(s)) {
                    out.extend(std::iter::repeat((p, false)).take(extra as usize));
                    out.extend(std::iter::repeat((p, true)).take(optional as usize));
                }
            }
        }
        out
    }

    /// 替所有人投票的牌手（「本回合由你决定每位牌手怎么投」）。
    pub(crate) fn stx_vote_controller(&self) -> Option<PlayerId> {
        let mut out = None;
        for (s, st) in self.stx_statics() {
            let StxStatic::VoteMod { player, control: true, .. } = st else { continue };
            let ctl = self.obj(s).controller;
            if let Some(p) = self.players.iter().map(|p| p.id).find(|&p| !self.player(p).lost && self.player_matches_from(&player, p, ctl, Some(s))) {
                out = Some(p);
            }
        }
        out
    }
}

impl Game {
    /// 有守军，但对某些牌手如同没有（先当作能进攻，宣告时再按对象查）。
    pub(crate) fn stx_defender_vs_any(&self, id: ObjectId) -> bool {
        self.stx_card_hit(|st| if let StxStatic::DefenderVs { valid, .. } = st { Some(valid) } else { None }, id)
    }

    /// 只凭「对某些牌手如同没有守军」进攻的，能不能进攻这个对象。
    pub(crate) fn stx_defender_vs_ok(&self, a: ObjectId, d: Target) -> bool {
        if !self.has_keyword(a, &Keyword::Defender) || self.can_attack_despite_defender(a) {
            return true;
        }
        let p = self.defending_player(d);
        self.stx_statics().iter().any(|(s, st)| match st {
            StxStatic::DefenderVs { valid, attacked } => {
                let ctl = self.obj(*s).controller;
                self.card_matches(valid, a, *s, ctl) && self.player_matches_from(attacked, p, ctl, Some(*s))
            }
            _ => false,
        })
    }

    /// 相对这个阻挡者而言，挡不了这个进攻生物。
    pub(crate) fn stx_cant_block_relative(&self, blocker: ObjectId, attacker: ObjectId) -> bool {
        self.stx_statics().iter().any(|(s, st)| match st {
            StxStatic::CantBlockRelative { blocker: vb, attacker: va } => {
                let ctl = self.obj(*s).controller;
                self.card_matches(vb, blocker, *s, ctl) && self.card_matches(va, attacker, blocker, ctl)
            }
            StxStatic::CantBeBlockedRelative { attacker: va, blocker: vb } => {
                let ctl = self.obj(*s).controller;
                self.card_matches(va, attacker, *s, ctl) && self.card_matches(vb, blocker, attacker, ctl)
            }
            _ => false,
        })
    }

    /// 「不能成为只能以城墙为目标的咒语或异能的目标」：正在选的这个目标位只收这种子类别。
    pub(crate) fn stx_cant_target_only_by(&self, id: ObjectId, slot: &crate::card::TargetSlot) -> bool {
        let only = |sub: &str| !slot.valid.alts.is_empty() && slot.valid.alts.iter().all(|a| a.base == crate::card::filter::valid::Base::Subtype(sub.to_string()));
        self.stx_statics().iter().any(|(s, st)| match st {
            StxStatic::CantTargetOnlyBy { valid, subtype } => only(subtype) && self.card_matches(valid, id, *s, self.obj(*s).controller),
            _ => false,
        })
    }
}
