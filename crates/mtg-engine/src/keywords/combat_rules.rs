//! 攻防上的关键字长尾：不能单独攻击／阻挡、只能单独攻击、「必须被阻挡」一类的阻挡要求（509.1c），
//! 以及写在关键字里的防止伤害。
//!
//! 阻挡要求按「能满足就得满足」判：一个没去阻挡别人的生物明明能挡，却没人挡有要求的进攻者，就不合法。
//! 规则要的是「在不违反限制的前提下满足最多的要求」；这里按每个进攻者单独看，冲突时以默认阻挡方案为准。

use crate::card::{CardType, Keyword};
use crate::ids::ObjectId;
use crate::state::{Game, Target};

impl Game {
    /// 关键字带来的「不能攻击」。
    pub(crate) fn kw_cant_attack(&self, id: ObjectId) -> bool {
        self.has_keyword(id, &Keyword::CantAttackOrBlock) || self.has_keyword(id, &Keyword::CantAttackKw)
    }

    /// 宣告的进攻合不合关键字的限制（不能单独攻击、只能单独攻击、除非别的也进攻）。
    pub(crate) fn kw_attackers_ok(&self, attackers: &[(ObjectId, Target)]) -> Result<(), String> {
        let n = attackers.len();
        let all: Vec<ObjectId> = attackers.iter().map(|(a, _)| *a).collect();
        for &a in &all {
            if !self.unless_ok(a, &all, true) {
                return Err(format!("{a:?} 要有别的生物一起进攻"));
            }
        }
        for &(a, _) in attackers {
            let c = self.chars(a);
            if n == 1 && c.keywords.iter().any(|k| matches!(k, Keyword::CantAttackAlone { .. })) {
                return Err(format!("{a:?} 不能单独攻击"));
            }
            if n > 1 && c.has(&Keyword::AttackOnlyAlone) {
                return Err(format!("{a:?} 只能单独攻击"));
            }
        }
        Ok(())
    }

    /// 「能的话必须被某类生物阻挡」（至少一个符合的去挡它）。
    fn must_be_blocked_by(&self, attacker: ObjectId) -> Option<crate::card::ValidExpr> {
        self.chars(attacker).keywords.iter().find_map(|k| if let Keyword::MustBeBlockedBy(v) = k { Some(v.clone()) } else { None })
    }

    /// 能不能「单独」阻挡：有「不能单独阻挡」的，要有别的生物一起阻挡。
    fn blocks_alone_forbidden(&self, id: ObjectId) -> bool {
        let c = self.chars(id);
        c.has(&Keyword::CantBlockAlone) || c.has(&Keyword::CantAttackAlone { block: true })
    }

    /// 点名「这次战斗能挡就必须挡它」（挑衅一类）做不做得到：进攻者要几个阻挡者（威慑），候选里就得有这么多能挡它的。
    /// 做不到的要求不算要求（509.1c），只剩一个能挡威慑生物时可以不挡。
    pub(crate) fn must_block_feasible(&self, candidates: &[ObjectId], blocker: ObjectId, attacker: ObjectId) -> bool {
        self.can_block(blocker, attacker) && candidates.iter().filter(|&&x| self.can_block(x, attacker)).count() >= self.min_blockers(attacker)
    }

    /// 要挡住这个进攻者至少要几个生物（威慑、「要两个以上」）。
    fn min_blockers(&self, attacker: ObjectId) -> usize {
        let c = self.chars(attacker);
        if c.has(&Keyword::Menace) || c.has(&Keyword::BlockedByTwoOrMore) {
            2
        } else {
            1
        }
    }

    /// 进攻者身上「必须被阻挡」一类的要求：(全都得挡的筛选, 至少被几个挡)。
    fn block_requirement(&self, attacker: ObjectId) -> (Option<Option<crate::card::ValidExpr>>, bool) {
        let c = self.chars(attacker);
        let all = c.keywords.iter().find_map(|k| if let Keyword::AllMustBlock(v) = k { Some(v.clone()) } else { None });
        let must = c.has(&Keyword::MustBeBlocked) || c.has(&Keyword::BlockedByExactlyOne) || c.has(&Keyword::BlockedByTwoOrMore);
        (all, must)
    }

    /// 能挡这个进攻者、又没被别的事占着的候选。
    fn free_able(&self, candidates: &[ObjectId], attacker: ObjectId, busy: &[ObjectId]) -> Vec<ObjectId> {
        candidates.iter().copied().filter(|&b| !busy.contains(&b) && self.can_block(b, attacker) && !self.blocks_alone_forbidden(b)).collect()
    }

    /// 满足全部阻挡要求的最少阻挡（默认回答、AI 兜底都用它）。
    pub fn required_blocks(&self, candidates: &[ObjectId], attackers: &[ObjectId]) -> Vec<(ObjectId, ObjectId)> {
        let mut blocks: Vec<(ObjectId, ObjectId)> = Vec::new();
        let busy = |b: &Vec<(ObjectId, ObjectId)>| b.iter().map(|(x, _)| *x).collect::<Vec<_>>();
        // 挑衅：被点名的先去挡；进攻者有威慑就再拉够人一起挡
        for &(b, a) in &self.kw.must_block {
            if candidates.contains(&b) && attackers.contains(&a) && self.must_block_feasible(candidates, b, a) && !busy(&blocks).contains(&b) {
                let need = self.min_blockers(a).saturating_sub(blocks.iter().filter(|(_, x)| *x == a).count() + 1);
                let mut used = busy(&blocks);
                used.push(b);
                let helpers: Vec<ObjectId> = candidates.iter().copied().filter(|&x| !used.contains(&x) && self.can_block(x, a)).take(need).collect();
                if helpers.len() == need {
                    blocks.push((b, a));
                    blocks.extend(helpers.into_iter().map(|x| (x, a)));
                }
            }
        }
        for &a in attackers {
            if let (Some(v), _) = self.block_requirement(a) {
                let ctl = self.obj(a).controller;
                let q: Vec<ObjectId> = self.free_able(candidates, a, &busy(&blocks)).into_iter().filter(|&b| v.as_ref().map_or(true, |v| self.card_matches(v, b, a, ctl))).collect();
                if q.len() >= self.min_blockers(a) {
                    blocks.extend(q.into_iter().map(|b| (b, a)));
                }
            }
        }
        // 「必须被某类生物阻挡」：挑一个符合的去挡
        for &a in attackers {
            let Some(v) = self.must_be_blocked_by(a) else { continue };
            let ctl = self.obj(a).controller;
            if blocks.iter().any(|&(b, x)| x == a && self.card_matches(&v, b, a, ctl)) {
                continue;
            }
            if let Some(b) = self.free_able(candidates, a, &busy(&blocks)).into_iter().find(|&b| self.card_matches(&v, b, a, ctl)) {
                blocks.push((b, a));
            }
        }
        for &a in attackers {
            if !self.block_requirement(a).1 || blocks.iter().any(|(_, x)| *x == a) {
                continue;
            }
            let need = self.min_blockers(a);
            let q = self.free_able(candidates, a, &busy(&blocks));
            if q.len() >= need {
                blocks.extend(q.into_iter().take(need).map(|b| (b, a)));
            }
        }
        self.stx_required_blocks(candidates, attackers, &mut blocks);
        blocks
    }

    /// 宣告的阻挡合不合关键字的限制与要求。
    pub(crate) fn kw_blocks_ok(&self, candidates: &[ObjectId], attackers: &[ObjectId], blocks: &[(ObjectId, ObjectId)]) -> Result<(), String> {
        if let Some((b, a)) = self.must_block_violations(candidates, blocks) {
            return Err(format!("{b:?} 这次战斗能挡 {a:?} 就必须挡它"));
        }
        let mut blockers: Vec<ObjectId> = blocks.iter().map(|(b, _)| *b).collect();
        blockers.sort();
        blockers.dedup();
        if blockers.len() == 1 && self.blocks_alone_forbidden(blockers[0]) {
            return Err(format!("{:?} 不能单独阻挡", blockers[0]));
        }
        for &b in &blockers {
            if !self.unless_ok(b, &blockers, false) {
                return Err(format!("{b:?} 要有别的生物一起阻挡"));
            }
        }
        for &a in attackers {
            let n = blocks.iter().filter(|(_, x)| *x == a).count();
            if n > 1 && self.has_keyword(a, &Keyword::BlockedByExactlyOne) {
                return Err(format!("{a:?} 只能被一个生物阻挡"));
            }
            let (all, must) = self.block_requirement(a);
            if let Some(v) = all {
                let ctl = self.obj(a).controller;
                // 符合的候选没去挡别的、却没挡它
                let q: Vec<ObjectId> = self.free_able(candidates, a, &[]).into_iter().filter(|&b| v.as_ref().map_or(true, |v| self.card_matches(v, b, a, ctl))).collect();
                if q.len() >= self.min_blockers(a) {
                    if let Some(b) = q.iter().find(|&&b| !blockers.contains(&b)) {
                        return Err(format!("{b:?} 能阻挡 {a:?} 就必须阻挡它"));
                    }
                    // 去挡了别的进攻者、而那个进攻者对它没有任何阻挡要求：改挡 a 能多满足一条要求，不合法（509.1c）
                    if let Some(b) = q.iter().find(|&&b| !blocks.contains(&(b, a)) && blocks.iter().filter(|(x, _)| *x == b).all(|&(_, other)| !self.has_block_requirement_on(other, b))) {
                        return Err(format!("{b:?} 能阻挡 {a:?} 就必须阻挡它，挡别的生物满足不了更多要求"));
                    }
                }
            }
            if let Some(v) = self.must_be_blocked_by(a) {
                let ctl = self.obj(a).controller;
                let by_one = blocks.iter().any(|&(b, x)| x == a && self.card_matches(&v, b, a, ctl));
                if !by_one && self.free_able(candidates, a, &blockers).into_iter().any(|b| self.card_matches(&v, b, a, ctl)) {
                    return Err(format!("{a:?} 能被符合的生物阻挡就必须被阻挡"));
                }
            }
            if must {
                let need = self.min_blockers(a);
                let free = self.free_able(candidates, a, &blockers);
                if n < need && n + free.len() >= need {
                    return Err(format!("{a:?} 能被阻挡就必须被阻挡"));
                }
            }
        }
        Ok(())
    }

    /// 进攻者 `attacker` 对阻挡者 `blocker` 有没有阻挡要求（「能挡的都要挡」「必须被某类生物阻挡」「必须被阻挡」、挑衅）。
    fn has_block_requirement_on(&self, attacker: ObjectId, blocker: ObjectId) -> bool {
        let ctl = self.obj(attacker).controller;
        let (all, must) = self.block_requirement(attacker);
        must || all.is_some_and(|v| v.as_ref().map_or(true, |v| self.card_matches(v, blocker, attacker, ctl)))
            || self.must_be_blocked_by(attacker).is_some_and(|v| self.card_matches(&v, blocker, attacker, ctl))
            || self.kw.must_block.contains(&(blocker, attacker))
    }

    /// 「除非……也进攻／阻挡」：`group` 是一起进攻（或阻挡）的全部生物。
    fn unless_ok(&self, id: ObjectId, group: &[ObjectId], attacking: bool) -> bool {
        use crate::card::keyword::CombatUnless as U;
        let power = |x: ObjectId| self.chars(x).power.unwrap_or(0);
        let others: Vec<ObjectId> = group.iter().copied().filter(|&x| x != id).collect();
        self.chars(id).keywords.iter().all(|k| match k {
            Keyword::CombatUnless(u) => match (u, attacking) {
                (U::AttackWith(v), true) => others.iter().any(|&x| self.card_matches(v, x, id, self.obj(id).controller)),
                (U::AttackGreaterPower, true) | (U::BlockGreaterPower, false) => others.iter().any(|&x| power(x) > power(id)),
                (U::AttackTwoOthers, true) | (U::BlockTwoOthers, false) => others.len() >= 2,
                _ => true,
            },
            _ => true,
        })
    }

    /// 关键字写的防止伤害（「防止将对它造成的所有伤害」）。
    pub(crate) fn kw_prevents_damage(&self, source: ObjectId, target: Target, combat: bool) -> bool {
        let hit = |id: ObjectId, by: bool| {
            self.chars(id).keywords.iter().any(|k| match k {
                Keyword::PreventDamageTo { combat_only, also_by } => (!combat_only || combat) && (!by || *also_by),
                _ => false,
            })
        };
        let to = matches!(target, Target::Object(t) if self.is_on_battlefield(t) && hit(t, false));
        let by = self.is_on_battlefield(source) && hit(source, true);
        let by2 = self.chars(source).keywords.iter().any(|k| matches!(k, Keyword::PreventDamageBy { combat_only } if !combat_only || combat));
        to || by || by2
    }

    /// 本回合单一来源对它造成的伤害最多是多少（伤害到清除步骤才去掉，本回合的伤害就是标记着的）。
    pub(crate) fn single_source_damage(&self, id: ObjectId) -> i32 {
        let mut by: Vec<(ObjectId, i32)> = Vec::new();
        for &(s, t, n, _) in &self.track.damage {
            if t != Target::Object(id) {
                continue;
            }
            match by.iter_mut().find(|(x, _)| *x == s) {
                Some(e) => e.1 += n,
                None => by.push((s, n)),
            }
        }
        by.into_iter().map(|(_, n)| n).max().unwrap_or(0)
    }

    /// 吸收（702.64）：来源将对它造成的伤害中防止这么多点（几个吸收相加）。返回防止后的伤害。
    pub(crate) fn absorb(&self, target: Target, amount: i32) -> i32 {
        let Target::Object(t) = target else { return amount };
        let n: u32 = self.chars(t).keywords.iter().map(|k| if let Keyword::Absorb(n) = k { *n } else { 0 }).sum();
        (amount - n as i32).max(0)
    }

    /// 地行写成筛选的：防御牌手操控符合的地，就不能被阻挡。
    pub(crate) fn landwalk_valid_blocks(&self, blocker: ObjectId, attacker: ObjectId) -> bool {
        let defender = self.obj(blocker).controller;
        let ctl = self.obj(attacker).controller;
        self.chars(attacker).keywords.iter().any(|k| match k {
            Keyword::LandwalkValid(v) => self.permanents_of(defender).into_iter().any(|l| self.chars(l).is(CardType::Land) && self.card_matches(v, l, attacker, ctl)),
            _ => false,
        })
    }
}
