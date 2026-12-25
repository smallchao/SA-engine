//! 战斗（506–511）及相关关键字：飞行、延势、威慑、恐惧、胁威、地行、保护、守军、敏捷、警戒、
//! 先攻、连击、践踏、死触、系命。

use crate::card::{CardType, Keyword, StaticDef};
use crate::decision::{Decision, EngineError};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::mana::Color;
use crate::state::{Game, Target};

impl Game {
    fn static_hits(&self, pick: impl Fn(&StaticDef) -> Option<&crate::card::ValidExpr>, id: ObjectId) -> bool {
        self.ability_sources().into_iter().any(|s| {
            // 卡面的，加上获得的（「它获得『若能攻击则必须攻击』直到战斗结束」）
            self.live_statics(s).any(|st| pick(&st.def).is_some_and(|v| self.card_matches(v, id, s, self.obj(s).controller))) && !self.stx_ignored(s, self.obj(id).controller)
        })
    }

    fn cant_attack(&self, id: ObjectId) -> bool {
        (self.has_keyword(id, &Keyword::Defender) && !self.can_attack_despite_defender(id) && !self.stx_defender_vs_any(id))
            || self.kw_cant_attack(id)
            || self.static_hits(
                |st| match st {
                    StaticDef::CantAttack { valid } => Some(valid),
                    _ => None,
                },
                id,
            )
    }

    pub fn cant_block(&self, id: ObjectId) -> bool {
        self.static_hits(
            |st| match st {
                StaticDef::CantBlock { valid } => Some(valid),
                _ => None,
            },
            id,
        )
    }

    /// 战场上被别的东西（效果、灵气、别的永久物）限制住的生物：(牌, 不能攻击, 不能阻挡)。界面在牌上挂锁链。
    /// 牌面自己印着的「不能阻挡」和守军不算——那是它本来的样子，不是被锁住。
    pub fn shackled(&self) -> Vec<(ObjectId, bool, bool)> {
        let statics: Vec<(ObjectId, &StaticDef)> = self
            .ability_sources()
            .into_iter()
            .flat_map(|s| self.live_statics(s).map(move |st| (s, &st.def)))
            .filter(|(_, st)| matches!(st, StaticDef::CantAttack { .. } | StaticDef::CantBlock { .. }))
            .collect();
        self.battlefield
            .iter()
            .copied()
            .filter(|&id| self.is_creature(id))
            .filter_map(|id| {
                let controller = self.obj(id).controller;
                let hit = |want_attack: bool| {
                    statics.iter().any(|&(s, st)| {
                        let valid = match st {
                            StaticDef::CantAttack { valid } if want_attack => valid,
                            StaticDef::CantBlock { valid } if !want_attack => valid,
                            _ => return false,
                        };
                        s != id && self.card_matches(valid, id, s, self.obj(s).controller) && !self.stx_ignored(s, controller)
                    })
                };
                let given = |k: &Keyword| self.has_keyword(id, k) && !self.obj(id).def.keywords.contains(k);
                let both = given(&Keyword::CantAttackOrBlock);
                let attack = both || given(&Keyword::CantAttackKw) || hit(true);
                let block = both || given(&Keyword::CantBlock) || hit(false);
                (attack || block).then_some((id, attack, block))
            })
            .collect()
    }

    /// 这只生物已经出不了力（给 AI 估值用，不是规则判定）：横置着又长久不能重置（被「不能重置」的灵气压住），
    /// 或者既不能攻击也不能阻挡（和平主义）。守军只是不能攻击、还能挡，不算；只管这一回合的限制多半只占一头，也不算。
    pub fn sidelined(&self, id: ObjectId) -> bool {
        let o = self.obj(id);
        if o.zone != crate::state::Zone::Battlefield || !self.is_creature(id) {
            return false;
        }
        (o.tapped && self.untap_locked(id)) || (self.cant_attack(id) && self.cant_block(id))
    }

    pub fn must_attack(&self, id: ObjectId) -> bool {
        self.is_goaded(id)
            || self.obj(id).ext.must_attack_turn == Some(self.turn)
            || self.stx_must_attack(id)
            || self.static_hits(
            |st| match st {
                StaticDef::MustAttack { valid } => Some(valid),
                _ => None,
            },
            id,
        )
    }

    /// 能进攻的：主动牌手操控、未横置、从本回合开始就在他操控下（或有敏捷）、不是守军、没被禁止攻击（508.1a）。
    pub fn attack_candidates(&self) -> Vec<ObjectId> {
        self.battlefield
            .iter()
            .copied()
            .filter(|&id| {
                let o = self.obj(id);
                self.is_turn_of(o.controller)
                    && !o.tapped
                    && self.is_creature(id)
                    && (self.controlled_since_turn_began(id) || self.has_keyword(id, &Keyword::Haste) || self.stx_attack_as_if_haste(id) || self.stx_haste_vs_any())
                    && !self.cant_attack(id)
            })
            .collect()
    }

    /// 这个生物能不能攻击这个对象：逐对的限制（「除非防御牌手操控海岛」「不能攻击你和你的鹏洛客」）。
    /// 宣告进攻的候选、校验、AI、默认回答都用这一处；不管要不要付费（见 [`Game::attack_is_free`]）。
    pub fn can_attack(&self, attacker: ObjectId, defender: Target) -> bool {
        self.attack_allowed_against(attacker, self.defending_player(defender)) && !self.tail_cant_attack(attacker, defender)
    }

    /// 这样攻击不用付费（「除非付 {2}，否则不能攻击」一类都没有）。
    pub fn attack_is_free(&self, attacker: ObjectId, defender: Target) -> bool {
        // 法术力以外的进攻费用（crate::casting::combat_costs）也算要付费
        self.tail_attack_tax(attacker, defender).is_free() && self.attack_cost_parts(attacker, defender).is_empty()
    }

    /// 只看限制（508.1c）：逐对能不能攻、不能单独攻击／除非别的也攻击、最多几个能攻击。
    fn attack_restrictions_ok(&self, attackers: &[(ObjectId, Target)]) -> Result<(), String> {
        if let Some((a, d)) = attackers.iter().find(|(a, d)| !self.can_attack(*a, *d)) {
            return Err(format!("{a:?} 不能攻击 {d:?}"));
        }
        self.kw_attackers_ok(attackers)?;
        self.stx_max_attackers_ok(attackers)
    }

    /// 没去攻击的「必须攻击」生物可以免责：让它去攻击（不管攻击谁、要不要付费）都会违反限制（508.1d：要求只在不违反限制时才要满足）。
    /// 再多派一个不用付费的生物就能不违反限制（奥克：有力量更大的一起），就不能免责，那样满足的要求更多。
    pub(crate) fn must_attack_excused(&self, c: ObjectId, candidates: &[ObjectId], defenders: &[Target], attackers: &[(ObjectId, Target)]) -> bool {
        self.must_attack_way(c, candidates, defenders, attackers).is_none()
    }

    /// 让必须攻击的 `c` 去攻击、又不违反限制的加法：它自己，或再带一个不用付费的生物。
    fn must_attack_way(&self, c: ObjectId, candidates: &[ObjectId], defenders: &[Target], attackers: &[(ObjectId, Target)]) -> Option<Vec<(ObjectId, Target)>> {
        let free = |a: ObjectId| defenders.iter().copied().filter(move |&d| self.attack_is_free(a, d));
        let pref = self.stx_default_defender(c, defenders);
        let mut first = vec![pref];
        first.extend(defenders.iter().copied().filter(|d| *d != pref));
        let mine: Vec<Target> = first.into_iter().filter(|&d| self.attack_is_free(c, d)).collect();
        for &d in &mine {
            let mut with = attackers.to_vec();
            with.push((c, d));
            if self.attack_restrictions_ok(&with).is_ok() {
                return Some(vec![(c, d)]);
            }
        }
        for &d in &mine {
            for &h in candidates {
                if h == c || attackers.iter().any(|(a, _)| *a == h) {
                    continue;
                }
                for dh in free(h) {
                    let mut with = attackers.to_vec();
                    with.push((c, d));
                    with.push((h, dh));
                    if self.attack_restrictions_ok(&with).is_ok() {
                        return Some(vec![(c, d), (h, dh)]);
                    }
                }
            }
        }
        // 一个不够（「除非另有两个生物一起攻击」）：再试带两个
        let helpers: Vec<ObjectId> = candidates.iter().copied().filter(|&h| h != c && !attackers.iter().any(|(a, _)| *a == h)).take(8).collect();
        for &d in &mine {
            for (i, &h1) in helpers.iter().enumerate() {
                for &h2 in &helpers[i + 1..] {
                    let (Some(d1), Some(d2)) = (free(h1).next(), free(h2).next()) else { continue };
                    let mut with = attackers.to_vec();
                    with.extend([(c, d), (h1, d1), (h2, d2)]);
                    if self.attack_restrictions_ok(&with).is_ok() {
                        return Some(vec![(c, d), (h1, d1), (h2, d2)]);
                    }
                }
            }
        }
        None
    }

    /// 宣告的进攻合不合法（不改局面）：候选、限制、要求、进攻的费用付不付得起。
    /// 引擎校验、AI 修正、默认回答都用它：「列出来的就收」与「收的就是合法的」是同一个判断。
    pub fn check_attackers(&self, candidates: &[ObjectId], defenders: &[Target], attackers: &[(ObjectId, Target)]) -> Result<(), String> {
        let mut seen = Vec::new();
        for (a, d) in attackers {
            if !candidates.contains(a) || !defenders.contains(d) || seen.contains(a) {
                return Err(format!("{a:?} 不能攻击 {d:?}"));
            }
            seen.push(*a);
        }
        self.attack_restrictions_ok(attackers)?;
        self.stx_attackers_ok(candidates, defenders, attackers)?;
        // 「若……进攻，……也要进攻」、只对某些对象如同有敏捷／没有守军……（crate::statics）
        self.stx_attackers_ok2(candidates, defenders, attackers)?;
        // 必须攻击的能攻就得攻（508.1d）；要付费才能攻击的不强制，攻了就违反限制的也不强制
        if let Some(m) = candidates.iter().find(|c| self.must_attack(**c) && !seen.contains(c) && !self.must_attack_excused(**c, candidates, defenders, attackers)) {
            return Err(format!("{m:?} 必须攻击"));
        }
        // 进攻的费用：各自的操控者付得起（队伍回合里可能有好几位）
        let mut bills: Vec<(PlayerId, crate::mana::ManaCost)> = Vec::new();
        for &(a, d) in attackers {
            let tax = self.tail_attack_tax(a, d);
            if tax.is_free() {
                continue;
            }
            let ctl = self.obj(a).controller;
            match bills.iter_mut().find(|(p, _)| *p == ctl) {
                Some(b) => b.1 = b.1.plus(&tax),
                None => bills.push((ctl, tax)),
            }
        }
        let exclude: Vec<ObjectId> = attackers.iter().map(|(a, _)| *a).filter(|&a| !self.has_keyword(a, &Keyword::Vigilance)).collect();
        if bills.iter().any(|(p, total)| self.plan_tax(*p, total, &exclude).is_none()) {
            return Err("付不起进攻的费用".into());
        }
        // 法术力以外的部分（牺牲、移回、横置、付生命）
        if !self.attack_costs_payable(attackers) {
            return Err("付不起进攻的费用".into());
        }
        Ok(())
    }

    /// 把想要的进攻改成一组合法的：逐对不能攻的去掉、必须攻击的补上，还不合法就一个个撤下（先撤不是必须的）。
    /// `wanted` 为空就是「最保守的进攻」（只派必须攻击的），默认回答用它；AI 用它兜住自己没算到的限制。
    pub fn legal_attack(&self, candidates: &[ObjectId], defenders: &[Target], wanted: &[(ObjectId, Target)]) -> Vec<(ObjectId, Target)> {
        let mut out: Vec<(ObjectId, Target)> = wanted.iter().copied().filter(|&(a, d)| candidates.contains(&a) && defenders.contains(&d) && self.can_attack(a, d)).collect();
        // 有进攻要求的改去满足要求最多的对象（被激怒的不打激怒者，508.1d）
        for (a, d) in out.iter_mut() {
            if self.must_attack(*a) {
                let (best, to) = self.attack_reqs_best(*a, defenders);
                if let Some(to) = to.filter(|_| self.attack_reqs_obeyed(*a, Some(*d)) < best) {
                    *d = to;
                }
            }
        }
        for &c in candidates {
            if self.must_attack(c) && !out.iter().any(|(a, _)| *a == c) {
                // 单独派它会违反限制时，带上能让它合法攻击的那一个（508.1d）
                if let Some(way) = self.must_attack_way(c, candidates, defenders, &out) {
                    out.extend(way);
                    continue;
                }
                let d = self.stx_default_defender(c, defenders);
                let d = if self.can_attack(c, d) && self.attack_is_free(c, d) { Some(d) } else { defenders.iter().copied().find(|&d| self.can_attack(c, d) && self.attack_is_free(c, d)) };
                if let Some(d) = d {
                    out.push((c, d));
                }
            }
        }
        while self.check_attackers(candidates, defenders, &out).is_err() && !out.is_empty() {
            // 先撤不是必须攻击的；同类里先撤要付进攻税的（税高的先），再按宣告顺序从后往前。
            // 每轮只试前几个「撤了就合法」的（以前每轮把每个都整套校验一遍，20 个进攻者带宣导就是几百次付费试算）
            let tax = |i: usize| self.tail_attack_tax(out[i].0, out[i].1).mana_value();
            let mut order: Vec<usize> = (0..out.len()).rev().collect();
            order.sort_by_key(|&i| (self.must_attack(out[i].0), std::cmp::Reverse(tax(i))));
            let pick = order.iter().copied().take(LEGAL_ATTACK_TRIES).find(|&i| {
                let mut t = out.clone();
                t.remove(i);
                self.check_attackers(candidates, defenders, &t).is_ok()
            });
            out.remove(pick.unwrap_or(order[0]));
        }
        out
    }

    pub(crate) fn declare_attackers(
        &mut self,
        candidates: &[ObjectId],
        defenders: &[Target],
        attackers: Vec<(ObjectId, Target)>,
    ) -> Result<(), EngineError> {
        self.check_attackers(candidates, defenders, &attackers).map_err(EngineError::Illegal)?;
        // 队伍回合：队友还要宣告就先记下（crate::seat）
        let mut attackers = attackers;
        if self.team_attack_step(&mut attackers) {
            return Ok(());
        }
        // 进攻的附加费用（效果长尾）
        self.tail_pay_attack_tax(&attackers)?;
        // 先记下进攻者再横置：「成为横置时，若不是因宣告进攻而横置」（真相束环）在横置当下就要认得出它们
        self.combat.get_or_insert_with(Default::default).attackers = attackers.clone();
        for (a, _) in &attackers {
            if !self.has_keyword(*a, &Keyword::Vigilance) && !self.stx_attack_vigilance(*a) && !self.tap_prevented(*a, true) {
                self.tap_unchecked(*a);
            }
        }
        let defenders_to_ask = self.defenders_for(&attackers);
        let had_to: Vec<ObjectId> = attackers.iter().map(|(a, _)| *a).filter(|&a| self.must_attack(a)).collect();
        let combat = self.combat.get_or_insert_with(Default::default);
        combat.attackers = attackers.clone();
        combat.defenders_to_ask = defenders_to_ask;
        combat.had_to_attack = had_to;
        self.awaiting = None;
        self.priority = Some(self.active);
        // 征召（702.154）：「as this creature attacks」，在进攻触发收集之前就问完、做完
        if self.enlist_start(&attackers) {
            return Ok(());
        }
        self.finish_attack_declaration(attackers)
    }

    /// 要问阻挡的防御牌手（APNAP 顺序）。双头巨人：被攻击那一队的每个人都能阻挡（810.7）
    fn defenders_for(&self, attackers: &[(ObjectId, Target)]) -> Vec<PlayerId> {
        self.apnap().into_iter().filter(|p| attackers.iter().any(|(_, d)| self.same_team(self.defending_player(*d), *p))).collect()
    }

    /// 进入宣告阻挡步骤时按此刻的进攻者重算防御牌手名单：
    /// 宣告进攻后才「进入战场且正在攻击」的生物（繁影等）可能攻击名单外的牌手。
    pub(crate) fn refresh_defenders_to_ask(&mut self) {
        let Some(attackers) = self.combat.as_ref().filter(|c| !c.blocks_asked).map(|c| c.attackers.clone()) else { return };
        let ask = self.defenders_for(&attackers);
        if let Some(c) = self.combat.as_mut() {
            c.defenders_to_ask = ask;
        }
    }

    /// 宣告进攻的后半：发「进攻已宣告」，再付进攻费用里法术力以外的部分、问结队。
    pub(crate) fn finish_attack_declaration(&mut self, attackers: Vec<(ObjectId, Target)>) -> Result<(), EngineError> {
        self.emit(Event::AttackersDeclared { attackers: attackers.clone() });
        // 进攻费用里法术力以外的（牺牲、移回、横置……），付完再问结队（crate::casting::combat_costs）
        if !self.attack_costs_start(&attackers)? {
            self.banding_after_attack();
        }
        Ok(())
    }

    /// 这个阻挡者能不能挡这个进攻者（509.1b 的限制部分）。
    /// 它现在不会飞、一进攻就会：「进行攻击的生物具有飞行」这类静态异能（筛选里写了 attacking，其余条件现在就符合）。
    /// `can_block` 只看此刻，估下回合它打过来挡不挡得住要加上这一条。
    pub fn flies_when_attacking(&self, c: ObjectId) -> bool {
        use crate::card::filter::valid::{Alt, Prop};
        use crate::card::{statics::Mod, ValidExpr};
        self.ability_sources().into_iter().any(|s| {
            let ctl = self.obj(s).controller;
            self.live_statics(s).any(|st| {
                let StaticDef::Continuous { affected, mods, .. } = &st.def else { return false };
                if !mods.iter().any(|m| matches!(m, Mod::AddKeyword(Keyword::Flying))) {
                    return false;
                }
                affected.valid.as_ref().is_some_and(|v| v.alts.iter().filter(|a| a.props.contains(&Prop::Attacking)).any(|a| {
                    let rest = Alt { base: a.base.clone(), props: a.props.iter().filter(|p| **p != Prop::Attacking).cloned().collect() };
                    self.card_matches(&ValidExpr { alts: vec![rest] }, c, s, ctl)
                }))
            })
        })
    }

    /// 它进攻时这只挡不挡得了（估下回合的反击用）：比 `can_block` 多认一进攻才有的飞行。
    pub fn can_block_when_attacking(&self, blocker: ObjectId, attacker: ObjectId) -> bool {
        let b = self.chars(blocker);
        self.can_block(blocker, attacker)
            && (b.has(&Keyword::Flying) || b.has(&Keyword::Reach) || self.stx_block_as_if_reach(blocker, attacker) || !self.flies_when_attacking(attacker))
    }

    pub fn can_block(&self, blocker: ObjectId, attacker: ObjectId) -> bool {
        let a = self.chars(attacker);
        let b = self.chars(blocker);
        if a.has(&Keyword::Flying) && !b.has(&Keyword::Flying) && !b.has(&Keyword::Reach) && !self.stx_block_as_if_reach(blocker, attacker) {
            return false;
        }
        let artifact = b.is(CardType::Artifact);
        let shares_color = a.colors.iter().any(|c| b.colors.contains(c));
        // Raging River：只能被有飞行的和所选那一堆里的生物阻挡
        if let Some(allowed) = self.kw.river.get(&attacker) {
            if !b.has(&Keyword::Flying) && !allowed.contains(&blocker) {
                return false;
            }
        }
        if a.has(&Keyword::Fear) && !artifact && !b.has_color(Color::B) {
            return false;
        }
        if a.has(&Keyword::Intimidate) && !artifact && !shares_color {
            return false;
        }
        // 保护、暗影、骑术、潜匿……；魔戒持有者不能被力量更大的生物阻挡
        if !self.kw_block_allowed(blocker, attacker) || !self.ring_block_allowed(blocker, attacker) || self.stx_unblockable_vs(blocker, attacker) || self.stx_cant_block_relative(blocker, attacker) {
            return false;
        }
        let defender = self.obj(blocker).controller;
        for k in &a.keywords {
            if let Keyword::Landwalk(t) = k {
                if !self.stx_ignores_landwalk(blocker, t) && self.permanents_of(defender).iter().any(|&l| self.chars(l).is(CardType::Land) && self.chars(l).types.has_subtype(t)) {
                    return false;
                }
            }
        }
        // 「不能被……阻挡」
        !self.ability_sources().into_iter().any(|s| {
            let ctl = self.obj(s).controller;
            self.live_statics(s).any(|st| match &st.def {
                StaticDef::CantBlockBy { attacker: va, blocker: vb } => {
                    va.as_ref().map_or(true, |v| self.card_matches(v, attacker, s, ctl)) && vb.as_ref().map_or(true, |v| self.card_matches(v, blocker, s, ctl))
                }
                _ => false,
            })
        })
    }

    /// 这位防御牌手此刻的阻挡问题：(能挡的生物, 攻击他这一队的进攻者)；没有能挡的返回 None。
    fn block_question(&self, player: PlayerId) -> Option<(Vec<ObjectId>, Vec<ObjectId>)> {
        let attackers: Vec<ObjectId> = self
            .combat
            .as_ref()
            .map(|c| c.attackers.iter().filter(|(a, d)| self.same_team(self.defending_player(*d), player) && self.is_on_battlefield(*a)).map(|(a, _)| *a).collect())
            .unwrap_or_default();
        let candidates: Vec<ObjectId> = self
            .battlefield
            .iter()
            .copied()
            .filter(|&id| {
                let o = self.obj(id);
                o.controller == player && (!o.tapped || self.stx_block_tapped(id)) && self.is_creature(id) && !self.cant_block(id) && attackers.iter().any(|&a| self.can_block(id, a))
            })
            .collect();
        (!candidates.is_empty()).then_some((candidates, attackers))
    }

    /// 轮到下一位防御牌手宣告阻挡；都问完了就把优先权给主动牌手。
    /// 有两位以上能挡的防御牌手时，一开始就同时问全部（509：各防御牌手同时宣告阻挡，crate::simul），
    /// 收齐后这里照原来的顺序一位位生效，已经答了的直接用。
    pub(crate) fn ask_next_defender(&mut self) {
        if self.combat.as_ref().is_some_and(|c| !c.blocks_asked && c.defenders_to_ask.len() >= 2) {
            if let Some(c) = self.combat.as_mut() {
                c.blocks_asked = true;
            }
            let asking: Vec<PlayerId> = self.combat.as_ref().map(|c| c.defenders_to_ask.clone()).unwrap_or_default();
            let questions: Vec<Decision> = asking
                .iter()
                .filter(|&&p| !self.midway_block_piles_applies(p))
                .filter_map(|&p| self.block_question(p).map(|(candidates, attackers)| Decision::DeclareBlockers { player: p, candidates, attackers }))
                .collect();
            if self.open_batch(crate::simul::BatchKind::Blocks, questions) {
                return;
            }
        }
        let next = self.combat.as_mut().and_then(|c| if c.defenders_to_ask.is_empty() { None } else { Some(c.defenders_to_ask.remove(0)) });
        match next {
            Some(player) => {
                let Some((candidates, attackers)) = self.block_question(player) else {
                    self.ask_next_defender();
                    return;
                };
                // 「改为分堆阻挡」（crate::replacement::midway）
                if self.midway_block_piles(player, &candidates, &attackers) {
                    return;
                }
                // 同时问过了：直接用他先前的回答
                if let Some(blocks) = self.combat.as_mut().and_then(|c| c.prefilled_blocks.remove(&player)) {
                    if self.declare_blockers(player, &candidates, &attackers, blocks).is_err() {
                        self.finish_blockers(player, vec![]);
                    }
                    return;
                }
                self.awaiting = Some(Decision::DeclareBlockers { player, candidates, attackers });
            }
            None => {
                self.awaiting = None;
                self.priority = Some(self.active);
                let unblocked: Vec<ObjectId> = self
                    .combat
                    .as_ref()
                    .map(|c| c.attackers.iter().map(|(a, _)| *a).filter(|a| !c.blocked.contains(a)).collect())
                    .unwrap_or_default();
                if !unblocked.is_empty() {
                    self.emit(Event::AttackersUnblocked { attackers: unblocked });
                }
            }
        }
    }

    /// 宣告的阻挡合不合法（不改局面）：单个防御牌手自己那一部分。
    pub(crate) fn blocks_ok(&self, player: PlayerId, candidates: &[ObjectId], attackers: &[ObjectId], blocks: &[(ObjectId, ObjectId)]) -> Result<(), EngineError> {
        let mut seen = Vec::new();
        for (b, a) in blocks {
            // 能多挡几个的（「可以额外阻挡一个生物」，效果长尾）：同一对不能重复
            let used = seen.iter().filter(|x| *x == b).count() as u32;
            let full = self.tail_block_capacity(*b).is_some_and(|cap| used >= cap);
            if !candidates.contains(b) || !attackers.contains(a) || full || blocks.iter().filter(|p| *p == &(*b, *a)).count() > 1 || !self.can_block(*b, *a) {
                return Err(EngineError::Illegal(format!("{b:?} 不能阻挡 {a:?}")));
            }
            seen.push(*b);
        }
        // 威慑：要么不挡，要么至少两个（702.110b）
        for &a in attackers {
            let n = blocks.iter().filter(|(_, x)| *x == a).count();
            if n == 1 && self.has_keyword(a, &Keyword::Menace) {
                return Err(EngineError::Illegal(format!("{a:?} 有威慑，至少要两个生物来挡")));
            }
        }
        self.blocker_counts_ok(attackers, blocks).map_err(EngineError::Illegal)?;
        self.kw_blocks_ok(candidates, attackers, blocks).map_err(EngineError::Illegal)?;
        self.stx_blocks_ok(player, candidates, attackers, blocks).map_err(EngineError::Illegal)?;
        Ok(())
    }

    pub(crate) fn declare_blockers(
        &mut self,
        player: PlayerId,
        candidates: &[ObjectId],
        attackers: &[ObjectId],
        blocks: Vec<(ObjectId, ObjectId)>,
    ) -> Result<(), EngineError> {
        self.blocks_ok(player, candidates, attackers, &blocks)?;
        // 阻挡的附加费用（crate::statics）
        self.stx_pay_block_tax(player, &blocks)?;
        if let Some(c) = self.combat.as_mut() {
            c.blocks.extend(blocks.iter().copied());
            for (_, a) in &blocks {
                if !c.blocked.contains(a) {
                    c.blocked.push(*a);
                }
            }
        }
        self.band_blocks();
        self.awaiting = None;
        // 阻挡费用里法术力以外的（付生命、横置……），付完再接着走（crate::casting::combat_costs）
        if self.block_costs_start(player, &blocks)? {
            return Ok(());
        }
        self.finish_blockers(player, blocks);
        Ok(())
    }

    /// 阻挡宣告完（费用都付了）：发事件，问下一位防御牌手。
    pub(crate) fn finish_blockers(&mut self, player: PlayerId, blocks: Vec<(ObjectId, ObjectId)>) {
        self.emit(Event::BlockersDeclared { player, blocks });
        self.ask_next_defender();
    }

    fn strikes_first(&self, id: ObjectId) -> bool {
        self.has_keyword(id, &Keyword::FirstStrike) || self.has_keyword(id, &Keyword::DoubleStrike)
    }

    pub(crate) fn any_first_strike(&self) -> bool {
        self.combat.as_ref().is_some_and(|c| {
            c.attackers.iter().map(|(a, _)| *a).chain(c.blocks.iter().map(|(b, _)| *b)).any(|id| self.is_on_battlefield(id) && self.strikes_first(id))
        })
    }

    /// 这一轮战斗伤害里谁出手：先攻步骤是有先攻／连击的；普通步骤是没在先攻步骤出过手的，加上连击的（510.4）。
    fn deals_damage_now(&self, id: ObjectId, first: bool) -> bool {
        if !self.is_on_battlefield(id) {
            return false;
        }
        if first {
            return self.strikes_first(id);
        }
        let dealt = self.combat.as_ref().is_some_and(|c| c.dealt_first_strike.contains(&id));
        !dealt || self.has_keyword(id, &Keyword::DoubleStrike)
    }

    /// 510：这一轮的战斗伤害同时分配、同时造成。
    /// 多个阻挡者时依次分给致命伤害（有死触的 1 点就算致命，702.2c），余量给最后一个；
    /// 有践踏就把余量打到防御牌手身上（702.19）。自由分配以后做成问题。
    pub(crate) fn combat_damage(&mut self, first: bool) {
        let Some(combat) = self.combat.clone() else { return };
        // 面朝下的 Illusionary Mask 生物要分配战斗伤害：先翻回正面（用正面的攻击力）
        if !first && !self.mem.mask_flip.is_empty() {
            for id in combat.attackers.iter().map(|(a, _)| *a).chain(combat.blocks.iter().map(|(b, _)| *b)).collect::<Vec<_>>() {
                self.mask_flip(id);
            }
            self.refresh();
        }
        let Some(combat) = self.combat.clone() else { return };
        let mut hits: Vec<(ObjectId, Target, i32)> = Vec::new();
        for &(atk, def) in &combat.attackers {
            if !self.deals_damage_now(atk, first) {
                continue;
            }
            let power = self.combat_damage_amount(atk);
            if power <= 0 {
                continue;
            }
            let trample = self.has_keyword(atk, &Keyword::Trample) || self.has_keyword(atk, &Keyword::TramplePlaneswalker);
            // 「可以把战斗伤害随意分给防御牌手和／或他操控的任意数量生物」（屠夫奥格）：进攻方分
            if self.has_keyword(atk, &Keyword::AssignAmongDefenders) {
                let dp = self.defending_player(def);
                let mut targets = vec![Target::Player(dp)];
                targets.extend(self.battlefield.iter().copied().filter(|&c| self.obj(c).controller == dp && self.is_creature(c)).map(Target::Object));
                let chooser = self.obj(atk).controller;
                self.kw.combat_reqs.push(crate::keywords::banding::AllocReq { source: atk, chooser, total: power, targets, lethal: vec![], excess_to: None, single: false });
                continue;
            }
            // 「未被阻挡时可以把战斗伤害分给防御牌手操控的一个生物」：进攻方在防御者与那些生物里选一个全给
            if !combat.blocked.contains(&atk) && self.has_keyword(atk, &Keyword::AssignUnblockedToCreature) {
                let dp = self.defending_player(def);
                let creatures: Vec<Target> = self.battlefield.iter().copied().filter(|&c| self.obj(c).controller == dp && self.is_creature(c)).map(Target::Object).collect();
                if !creatures.is_empty() {
                    let mut targets = vec![def];
                    targets.extend(creatures);
                    let chooser = self.obj(atk).controller;
                    self.kw.combat_reqs.push(crate::keywords::banding::AllocReq { source: atk, chooser, total: power, targets, lethal: vec![], excess_to: None, single: true });
                    continue;
                }
            }
            // 「可以如同没被阻挡一般分配战斗伤害」：由进攻方操控者决定（要不要）
            let as_unblocked = combat.blocked.contains(&atk) && self.stx_damage_as_unblocked(atk) && {
                let ctl = self.obj(atk).controller;
                self.mid_yes(ctl, atk)
            };
            if !combat.blocked.contains(&atk) || as_unblocked {
                hits.extend(self.split_pw_trample(atk, def, power).into_iter().map(|(t, n)| (atk, t, n)));
                continue;
            }
            let blockers: Vec<ObjectId> = combat.blocks.iter().filter(|(_, a)| *a == atk).map(|(b, _)| *b).filter(|b| self.is_on_battlefield(*b)).collect();
            if blockers.is_empty() {
                // 被挡过但阻挡者都没了：有践踏才打到牌手（702.19e）
                if trample {
                    hits.push((atk, def, power));
                }
                continue;
            }
            let deathtouch = self.has_keyword(atk, &Keyword::Deathtouch);
            // 多个阻挡者、或践踏且有余量：进攻方自己分（510.1c；践踏先给够致命量才能打过去，702.19c）。
            // 结队的阻挡者由防御方分，交给 banding_allocations
            // 已经受了致命伤害的阻挡者不用再分（702.19c），死触时其余的各 1 点就够
            let lethal: Vec<i32> = blockers.iter().map(|&b| (self.chars(b).toughness.unwrap_or(0) - self.obj(b).damage).max(0)).map(|l| if deathtouch { l.min(1) } else { l }).collect();
            let banded = blockers.len() >= 2 && self.is_valid_band(&blockers, true) && !trample;
            // 「攻击你的生物的战斗伤害由你分配」：防御方随意分给阻挡者（防御阵式）
            let defender_assigns = self.player_has(self.defending_player(def), &Keyword::AssignAttackersDamage);
            if !banded && (blockers.len() >= 2 || (trample && power > lethal.iter().sum::<i32>())) {
                let mut targets: Vec<Target> = blockers.iter().map(|&b| Target::Object(b)).collect();
                let mut lethal = if defender_assigns && !trample { vec![] } else { lethal };
                let excess_to = trample.then(|| {
                    targets.push(def);
                    lethal.push(0);
                    targets.len() - 1
                });
                let chooser = if defender_assigns { self.defending_player(def) } else { self.obj(atk).controller };
                self.kw.combat_reqs.push(crate::keywords::banding::AllocReq { source: atk, chooser, total: power, targets, lethal, excess_to, single: false });
                continue;
            }
            let mut left = power;
            for (i, &b) in blockers.iter().enumerate() {
                let lethal = if deathtouch { 1 } else { (self.chars(b).toughness.unwrap_or(0) - self.obj(b).damage).max(0) };
                let last = i + 1 == blockers.len();
                let amount = if last && !trample { left } else { left.min(lethal) };
                if amount > 0 {
                    hits.push((atk, Target::Object(b), amount));
                    left -= amount;
                }
            }
            if trample && left > 0 {
                hits.extend(self.split_pw_trample(atk, def, left).into_iter().map(|(t, n)| (atk, t, n)));
            }
        }
        let mut dealt_by: Vec<ObjectId> = Vec::new();
        for &(b, _) in &combat.blocks {
            if dealt_by.contains(&b) {
                continue;
            }
            dealt_by.push(b);
            if !self.deals_damage_now(b, first) {
                continue;
            }
            let power = self.combat_damage_amount(b);
            let blocked: Vec<ObjectId> = combat.blocks.iter().filter(|(x, a)| *x == b && self.is_on_battlefield(*a)).map(|(_, a)| *a).collect();
            if power <= 0 || blocked.is_empty() {
                continue;
            }
            if blocked.len() == 1 {
                hits.push((b, Target::Object(blocked[0]), power));
                continue;
            }
            // 挡了几个进攻者：由阻挡方分（510.1d）；进攻方是一队结队的，改由进攻方分（702.22j）
            let chooser = if self.is_valid_band(&blocked, true) { self.active } else { self.obj(b).controller };
            let deathtouch = self.has_keyword(b, &Keyword::Deathtouch);
            let lethal = blocked.iter().map(|&a| if deathtouch { 1 } else { (self.chars(a).toughness.unwrap_or(0) - self.obj(a).damage).max(0) }).collect();
            let targets = blocked.into_iter().map(Target::Object).collect();
            self.kw.combat_reqs.push(crate::keywords::banding::AllocReq { source: b, chooser, total: power, targets, lethal, excess_to: None, single: false });
        }
        if first {
            // 先攻步骤开始时有先攻／连击的，普通步骤就不再出手（510.4）：不看它这一轮实际打没打出去：
            // 伤害交给人分配的（多个阻挡者、践踏余量）不在 hits 里，照样算出过手
            let dealt: Vec<ObjectId> = combat.attackers.iter().map(|(a, _)| *a).chain(combat.blocks.iter().map(|(b, _)| *b)).filter(|&id| self.is_on_battlefield(id) && self.strikes_first(id)).collect();
            if let Some(c) = self.combat.as_mut() {
                c.dealt_first_strike.extend(dealt);
            }
        }
        // 结队让别人来分配的，先问，问完一起造成
        let mut hits = hits;
        if self.banding_allocations(&mut hits) {
            return;
        }
        self.deal_combat_hits(hits);
    }

    /// 一起造成这一轮的战斗伤害（510.2）。系命按来源合并：一个来源同时打到几处，只是一次得生命（119.9），
    /// 「每当你获得生命」只触发一次。
    pub(crate) fn deal_combat_hits(&mut self, hits: Vec<(ObjectId, Target, i32)>) {
        let outer = self.kw.lifelink_batch.replace(Vec::new());
        for (source, target, amount) in hits {
            self.deal_damage(source, target, amount, true);
        }
        let batch = std::mem::replace(&mut self.kw.lifelink_batch, outer).unwrap_or_default();
        for (_, controller, amount) in batch {
            self.gain_life(controller, amount);
        }
    }
}

/// 修正进攻时每轮最多试撤几个（见 `legal_attack`）。
const LEGAL_ATTACK_TRIES: usize = 6;
