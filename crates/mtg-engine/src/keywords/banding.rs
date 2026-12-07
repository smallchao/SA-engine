//! 结队（702.22）。
//!
//! - 宣告进攻之后，进攻牌手为每个有结队的进攻生物选要和它组成一队的生物（攻击同一对象；没有结队的至多一个）。
//! - 一队里有一个被阻挡，那个阻挡者也阻挡了队里的每一个（702.22h）。
//! - 一个阻挡者阻挡好几个进攻生物（只会因结队发生）：它的战斗伤害由进攻牌手分配（702.22k）。
//! - 阻挡者里有结队的：进攻生物的战斗伤害由防御牌手在阻挡者之间分配（702.22j）；有践踏的仍自动分配（简化）。
//!
//! 战斗伤害本是自动分配，这里只在结队要求别人分配时停下来问（Allocate），问完再一起造成。

use crate::card::Keyword;
use crate::decision::{Action, Decision, EngineError, Purpose};
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, Target};

/// 一笔要由某位牌手分配的战斗伤害。
#[derive(Clone, Debug)]
pub struct AllocReq {
    pub source: ObjectId,
    pub chooser: PlayerId,
    pub total: i32,
    pub targets: Vec<Target>,
    /// 每个目标的致命量；空＝不限
    pub lethal: Vec<i32>,
    /// 践踏：这个下标（防御者）只有在其余每个都给够致命量后才能分到（702.19c）
    pub excess_to: Option<usize>,
    /// 只能全部给其中一个（见 AllocSpec::single）
    pub single: bool,
}

impl AllocReq {
    pub fn spec(&self) -> crate::allocate::AllocSpec {
        crate::allocate::AllocSpec { total: self.total, targets: self.targets.clone(), min_each: 0, lethal: self.lethal.clone(), excess_to: self.excess_to, single: self.single, colors: vec![] }
    }
}

/// 等人分配的这一轮战斗伤害。
#[derive(Clone, Debug, Default)]
pub struct PendingCombat {
    pub hits: Vec<(ObjectId, Target, i32)>,
    pub reqs: Vec<AllocReq>,
    pub idx: usize,
}

impl Game {
    /// 这几个生物能不能算一队（Forge 的 isValidBand）：`share` 为真是「分伤害」，有一个结队的就行；
    /// 否则是「组队」：没有结队的至多一个。不够时，队里有个「与其他……结队」的、而全队都符合它的条件也行（702.22c）。
    pub(crate) fn is_valid_band(&self, band: &[ObjectId], share: bool) -> bool {
        if band.is_empty() {
            return false;
        }
        let banding = band.iter().filter(|&&c| self.has_keyword(c, &Keyword::Banding)).count();
        let need = if share { 1 } else { band.len() - 1 };
        if banding >= need {
            return true;
        }
        band.iter().any(|&c| {
            let ctl = self.obj(c).controller;
            self.chars(c).keywords.iter().any(|k| matches!(k, Keyword::BandsWithOther(v) if band.iter().all(|&m| self.card_matches(v, m, c, ctl))))
        })
    }

    /// 有结队或「与其他……结队」。
    fn can_band(&self, c: ObjectId) -> bool {
        self.chars(c).keywords.iter().any(|k| matches!(k, Keyword::Banding | Keyword::BandsWithOther(_)))
    }

    fn band_of(&self, a: ObjectId) -> Option<&Vec<ObjectId>> {
        self.kw.bands.iter().find(|b| b.contains(&a))
    }

    /// 宣告进攻之后：有结队的进攻生物，问进攻牌手要不要组队。要问返回 true。
    pub(crate) fn banding_after_attack(&mut self) -> bool {
        self.kw.bands.clear();
        let Some(c) = &self.combat else { return false };
        self.kw.band_queue = c.attackers.iter().map(|(a, _)| *a).filter(|&a| self.can_band(a)).collect();
        self.ask_next_band()
    }

    fn ask_next_band(&mut self) -> bool {
        while !self.kw.band_queue.is_empty() {
            let a = self.kw.band_queue.remove(0);
            if self.band_of(a).is_some() {
                continue;
            }
            let Some(c) = &self.combat else { return false };
            let Some(d) = c.attackers.iter().find(|(x, _)| *x == a).map(|(_, d)| *d) else { continue };
            let options: Vec<ObjectId> = c.attackers.iter().filter(|(x, y)| *x != a && *y == d && self.band_of(*x).is_none() && self.is_valid_band(&[a, *x], false)).map(|(x, _)| *x).collect();
            if options.is_empty() {
                continue;
            }
            self.kw.band_current = Some(a);
            let max = options.len();
            self.awaiting = Some(Decision::PickCards { player: self.active, source: Some(a), purpose: Purpose::Band, options, min: 0, max });
            return true;
        }
        self.kw.band_current = None;
        false
    }

    /// 回答组队：没有结队的至多一个（702.22c）。
    pub(crate) fn answer_band(&mut self, cards: Vec<ObjectId>) -> Result<(), EngineError> {
        let Some(a) = self.kw.band_current else { return Ok(()) };
        if !cards.is_empty() {
            let mut band = vec![a];
            band.extend(cards);
            if !self.is_valid_band(&band, false) {
                return Err(EngineError::Illegal("一队里没有结队的生物至多一个（与其他……结队的，全队都要符合）".into()));
            }
            self.kw.bands.push(band);
        }
        self.awaiting = None;
        self.ask_next_band();
        Ok(())
    }

    /// 阻挡宣告之后：挡住队里一个的，也挡住了队里的每一个（702.22h）。
    pub(crate) fn band_blocks(&mut self) {
        if self.kw.bands.is_empty() {
            return;
        }
        let Some(c) = self.combat.as_ref() else { return };
        let mut extra: Vec<(ObjectId, ObjectId)> = Vec::new();
        for &(b, a) in &c.blocks {
            if let Some(band) = self.band_of(a) {
                for &m in band {
                    if m != a && !c.blocks.contains(&(b, m)) && !extra.contains(&(b, m)) {
                        extra.push((b, m));
                    }
                }
            }
        }
        if let Some(c) = self.combat.as_mut() {
            for (b, m) in extra {
                c.blocks.push((b, m));
                if !c.blocked.contains(&m) {
                    c.blocked.push(m);
                }
            }
        }
    }

    /// 这一轮战斗伤害里要由别人分配的部分拿出来，问人；要问返回 true（伤害先存着，问完再造成）。
    pub(crate) fn banding_allocations(&mut self, hits: &mut Vec<(ObjectId, Target, i32)>) -> bool {
        let Some(combat) = self.combat.clone() else { return false };
        let mut reqs: Vec<AllocReq> = Vec::new();
        // 阻挡好几个进攻生物的：进攻牌手分配它的伤害
        let blockers: Vec<ObjectId> = {
            let mut v: Vec<ObjectId> = combat.blocks.iter().map(|(b, _)| *b).collect();
            v.sort();
            v.dedup();
            v
        };
        for b in blockers {
            let targets: Vec<Target> = hits.iter().filter(|(s, t, _)| *s == b && matches!(t, Target::Object(_))).map(|(_, t, _)| *t).collect();
            if targets.len() < 2 {
                continue;
            }
            let total = self.combat_damage_amount(b);
            hits.retain(|(s, _, _)| *s != b);
            reqs.push(AllocReq { source: b, chooser: self.active, total, targets, lethal: vec![], excess_to: None, single: false });
        }
        // 被结队生物阻挡的：防御牌手分配进攻生物的伤害
        for &(atk, def) in &combat.attackers {
            let blockers: Vec<ObjectId> = combat.blocks.iter().filter(|(_, a)| *a == atk).map(|(b, _)| *b).filter(|&b| self.is_on_battlefield(b)).collect();
            if blockers.len() < 2 || !self.is_valid_band(&blockers, true) || self.has_keyword(atk, &Keyword::Trample) {
                continue;
            }
            let total: i32 = hits.iter().filter(|(s, t, _)| *s == atk && matches!(t, Target::Object(o) if blockers.contains(o))).map(|(_, _, n)| *n).sum();
            if total <= 0 {
                continue;
            }
            hits.retain(|(s, t, _)| !(*s == atk && matches!(t, Target::Object(o) if blockers.contains(o))));
            reqs.push(AllocReq { source: atk, chooser: self.defending_player(def), total, targets: blockers.into_iter().map(Target::Object).collect(), lethal: vec![], excess_to: None, single: false });
        }
        // 普通的多阻挡、践踏、一个阻挡者挡几个进攻者：由人分配（510.1c–d）
        reqs.extend(std::mem::take(&mut self.kw.combat_reqs));
        if reqs.is_empty() {
            return false;
        }
        self.kw.pending_combat = Some(PendingCombat { hits: std::mem::take(hits), reqs, idx: 0 });
        self.ask_combat_alloc();
        true
    }

    /// 问下一笔；只有一种分法的直接分（allocate::forced）。都分完了一起造成（510.2）。
    fn ask_combat_alloc(&mut self) {
        loop {
            let Some(p) = self.kw.pending_combat.as_mut() else { return };
            if p.idx >= p.reqs.len() {
                let p = self.kw.pending_combat.take().unwrap();
                self.deal_combat_hits(p.hits);
                return;
            }
            let r = p.reqs[p.idx].clone();
            let spec = r.spec();
            if let Some(amounts) = spec.forced() {
                for (t, n) in r.targets.iter().zip(amounts) {
                    if n > 0 {
                        p.hits.push((r.source, *t, n));
                    }
                }
                p.idx += 1;
                continue;
            }
            let suggested = spec.suggest();
            self.awaiting = Some(Decision::Allocate { player: r.chooser, source: Some(r.source), purpose: Purpose::CombatDamage, spec, suggested });
            return;
        }
    }

    /// 回答分配（形状与约束已由 check_answer 按 AllocSpec 查过）：记下，接着问下一笔。
    pub(crate) fn answer_combat_alloc(&mut self, action: Action) -> Result<(), EngineError> {
        let Action::Allocate { amounts } = action else { return Err(EngineError::Illegal("要分配战斗伤害".into())) };
        let Some(p) = self.kw.pending_combat.as_mut() else { return Ok(()) };
        let r = p.reqs[p.idx].clone();
        for (t, n) in r.targets.iter().zip(amounts) {
            if n > 0 {
                p.hits.push((r.source, *t, n));
            }
        }
        p.idx += 1;
        self.awaiting = None;
        self.ask_combat_alloc();
        Ok(())
    }
}
