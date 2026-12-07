//! 进攻、阻挡的附加费用里法术力以外的部分（508.1h、509.1d）：付生命、牺牲、移回手上、横置。
//! 法术力部分照旧在宣告时自动付（crate::statics）；这里在宣告之后、有人拿到优先权之前付：
//! 付生命直接付，要挑牌的一项一项问（用途 CombatCost），问完再接着走宣告之后的流程。
//! 宣告时就查过付得起（候选够挑、生命够付），付不起的宣告不收。

use crate::card::{Cost, CostPart};
use crate::casting::costs::{pick_spec, PickSpec};
use crate::decision::{Decision, EngineError, Purpose};
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, Target};

/// 编译层：进攻、阻挡费用里能付的项（没有横置符号；法术力以外只认付生命与在战场上挑的牌）。
pub(crate) fn parts_ok(cost: &Cost) -> bool {
    !cost.tap && !cost.untap && cost.parts.iter().all(|p| matches!(p, CostPart::PayLife(_) | CostPart::Sacrifice { .. } | CostPart::Return { .. } | CostPart::TapType { .. }))
}

/// 付完之后接着做什么。
#[derive(Clone, Debug)]
pub enum AfterCombatCost {
    /// 进攻：接着问结队
    Attack,
    /// 阻挡：发「阻挡已宣告」、问下一位防御牌手
    Block { player: PlayerId, blocks: Vec<(ObjectId, ObjectId)> },
}

/// 正在付的一批：(付费者, 为哪个生物付, 挑什么)，挑好的牌。
#[derive(Clone, Debug)]
pub struct CombatCostRun {
    pub queue: Vec<(PlayerId, ObjectId, CostPart)>,
    pub picked: Vec<ObjectId>,
    pub then: AfterCombatCost,
}

impl Game {
    /// 这个生物攻击这个对象要付的非法术力费用。
    pub(crate) fn attack_cost_parts(&self, attacker: ObjectId, defender: Target) -> Vec<CostPart> {
        use crate::card::effects::misc::TailStatic;
        let mut out = Vec::new();
        for (s, t) in self.tail_statics() {
            let TailStatic::AttackTax { valid, target, parts, .. } = t else { continue };
            let ctl = self.obj(s).controller;
            if parts.is_empty() || !self.card_matches(&valid, attacker, s, ctl) || !target.as_ref().map_or(true, |v| self.target_matches(v, defender, s, ctl)) {
                continue;
            }
            out.extend(parts);
        }
        out
    }

    /// 这个生物阻挡这个进攻者要付的非法术力费用。
    fn block_cost_parts(&self, blocker: ObjectId, attacker: ObjectId) -> Vec<CostPart> {
        use crate::card::statics::restrictions::StxStatic;
        let mut out = Vec::new();
        for (s, st) in self.stx_statics() {
            let StxStatic::BlockTax { valid, attacker: va, parts, .. } = st else { continue };
            let ctl = self.obj(s).controller;
            if parts.is_empty() || !valid.as_ref().map_or(true, |v| self.card_matches(v, blocker, s, ctl)) || !va.as_ref().map_or(true, |v| self.card_matches(v, attacker, s, ctl)) {
                continue;
            }
            out.extend(parts);
        }
        out
    }

    /// 一批费用付不付得起：生命够付；挑牌的逐项按顺序挑得出来（同一张不付两项）。
    fn combat_costs_payable(&self, bills: &[(PlayerId, ObjectId, CostPart)]) -> bool {
        self.combat_costs_payable_besides(bills, &[])
    }

    /// 同上；`declaring` 是这次一起宣告的进攻者：宣告之前查时它们还没算「进攻中」，
    /// 但「横置一个没进攻的生物」不能横它们（空洞战士不能横自己付自己的进攻费用）。
    fn combat_costs_payable_besides(&self, bills: &[(PlayerId, ObjectId, CostPart)], declaring: &[ObjectId]) -> bool {
        let mut life: Vec<(PlayerId, i32)> = Vec::new();
        let mut taken: Vec<ObjectId> = declaring.to_vec();
        for (p, src, part) in bills {
            match part {
                CostPart::PayLife(n) => match life.iter_mut().find(|(q, _)| q == p) {
                    Some(e) => e.1 += *n as i32,
                    None => life.push((*p, *n as i32)),
                },
                part => {
                    let Some(spec) = pick_spec(part) else { return false };
                    let cands: Vec<ObjectId> = self.combat_cost_candidates(*p, *src, &spec).into_iter().filter(|c| !taken.contains(c)).collect();
                    if cands.len() < spec.n {
                        return false;
                    }
                    taken.extend(cands.into_iter().take(spec.n));
                }
            }
        }
        life.iter().all(|&(p, n)| self.player(p).life >= n && (n == 0 || !self.stx_cant_pay_life(p)))
    }

    fn combat_cost_candidates(&self, player: PlayerId, source: ObjectId, spec: &PickSpec) -> Vec<ObjectId> {
        self.pick_candidates(player, source, spec)
    }

    fn attack_bills(&self, attackers: &[(ObjectId, Target)]) -> Vec<(PlayerId, ObjectId, CostPart)> {
        attackers.iter().flat_map(|&(a, d)| self.attack_cost_parts(a, d).into_iter().map(move |p| (a, p))).map(|(a, p)| (self.obj(a).controller, a, p)).collect()
    }

    /// 这样进攻要付的法术力（508.1h）。AI 定进攻时先算值不值、付不付得起（phase-rs 的「先定付不付，再宣告」）。
    pub fn attack_tax(&self, attacker: ObjectId, defender: Target) -> crate::mana::ManaCost {
        self.tail_attack_tax(attacker, defender)
    }

    /// 这一组进攻的全部费用（法术力按各自操控者合计、去攻击的不横置；付生命、牺牲……）付不付得起。
    /// 和宣告时引擎实际付费走同一套（tail_pay_attack_tax、combat_costs_run），付得起的宣告引擎一定收。
    pub fn attack_taxes_payable(&self, attackers: &[(ObjectId, Target)]) -> bool {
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
        let exclude: Vec<ObjectId> = attackers.iter().map(|(a, _)| *a).filter(|&a| !self.has_keyword(a, &crate::card::Keyword::Vigilance)).collect();
        bills.iter().all(|(p, total)| self.plan_tax(*p, total, &exclude).is_some()) && self.attack_costs_payable(attackers)
    }

    /// 战斗税的付费规划：先只用法术力；付不起再把菲瑞克西亚符号逐个改付 2 点生命（107.4f，诺恩附所的 {W/P}）。
    pub(crate) fn plan_tax(&self, player: PlayerId, tax: &crate::mana::ManaCost, exclude: &[ObjectId]) -> Option<crate::casting::costs::Payment> {
        let phyrexian = tax.shards.iter().filter(|s| s.is_phyrexian()).count() as u32;
        (0..=phyrexian).find_map(|k| self.plan_payment_opts(player, tax, exclude, &crate::casting::costs::PayOpts { phyrexian_life: k, ..Default::default() }))
    }

    /// 这一组阻挡要付的法术力（509.1d）。
    pub fn block_tax(&self, blocks: &[(ObjectId, ObjectId)]) -> crate::mana::ManaCost {
        self.stx_block_tax(blocks)
    }

    /// 这一组阻挡的法术力费用 `player` 付不付得起（非法术力部分宣告时另问）。
    pub fn block_taxes_payable(&self, player: PlayerId, blocks: &[(ObjectId, ObjectId)]) -> bool {
        let tax = self.stx_block_tax(blocks);
        tax.is_free() || self.plan_block_tax(player, &tax, blocks).is_some()
    }

    /// 阻挡税的付法：去阻挡的先不动（自动付费会献生物，别把去阻挡的献了）；不用它们付不起，再许横置去阻挡的法术力生物。
    pub(crate) fn plan_block_tax(&self, player: PlayerId, tax: &crate::mana::ManaCost, blocks: &[(ObjectId, ObjectId)]) -> Option<crate::casting::costs::Payment> {
        let blockers: Vec<ObjectId> = blocks.iter().map(|(b, _)| *b).collect();
        self.plan_tax(player, tax, &blockers).or_else(|| self.plan_tax(player, tax, &[]))
    }

    /// 这组进攻的非法术力费用付不付得起（宣告的校验用）。
    pub(crate) fn attack_costs_payable(&self, attackers: &[(ObjectId, Target)]) -> bool {
        let declaring: Vec<ObjectId> = attackers.iter().map(|(a, _)| *a).collect();
        self.combat_costs_payable_besides(&self.attack_bills(attackers), &declaring)
    }

    /// 宣告进攻之后：付进攻的非法术力费用。付不起返回错误；要问人返回 true。
    pub(crate) fn attack_costs_start(&mut self, attackers: &[(ObjectId, Target)]) -> Result<bool, EngineError> {
        let bills = self.attack_bills(attackers);
        self.combat_costs_run(bills, AfterCombatCost::Attack)
    }

    /// 宣告阻挡（阻挡已记进战斗）之后：付阻挡的非法术力费用。付不起返回错误；要问人返回 true。
    pub(crate) fn block_costs_start(&mut self, player: PlayerId, blocks: &[(ObjectId, ObjectId)]) -> Result<bool, EngineError> {
        let bills: Vec<(PlayerId, ObjectId, CostPart)> = blocks.iter().flat_map(|&(b, a)| self.block_cost_parts(b, a).into_iter().map(move |p| (player, b, p))).collect();
        self.combat_costs_run(bills, AfterCombatCost::Block { player, blocks: blocks.to_vec() })
    }

    fn combat_costs_run(&mut self, bills: Vec<(PlayerId, ObjectId, CostPart)>, then: AfterCombatCost) -> Result<bool, EngineError> {
        if bills.is_empty() {
            return Ok(false);
        }
        if !self.combat_costs_payable(&bills) {
            return Err(EngineError::Illegal("付不起进攻或阻挡的费用".into()));
        }
        let mut queue = Vec::new();
        for (p, src, part) in bills {
            if let CostPart::PayLife(n) = part {
                self.lose_life(p, n as i32);
                self.trx_mechanic(crate::card::trigger::modes::Mechanic::LifePaid, p, None, n as i32);
            } else {
                queue.push((p, src, part));
            }
        }
        self.kw.cost.combat = Some(CombatCostRun { queue, picked: vec![], then });
        Ok(self.combat_cost_next())
    }

    /// 问下一项；只有刚好够的就直接付。都付完了接着走，返回 false。
    fn combat_cost_next(&mut self) -> bool {
        loop {
            let Some(run) = self.kw.cost.combat.as_mut() else { return false };
            let Some((p, src, part)) = run.queue.first().cloned() else {
                let run = self.kw.cost.combat.take().expect("刚看过");
                self.combat_costs_done(run.then);
                return false;
            };
            let spec = pick_spec(&part).expect("编译时查过");
            let taken = run.picked.clone();
            let options: Vec<ObjectId> = self.combat_cost_candidates(p, src, &spec).into_iter().filter(|c| !taken.contains(c)).collect();
            if options.len() <= spec.n {
                self.combat_cost_pay(p, src, &part, options);
                continue;
            }
            self.awaiting = Some(Decision::PickCards { player: p, source: Some(src), purpose: Purpose::CombatCost, options, min: spec.n, max: spec.n });
            return true;
        }
    }

    fn combat_cost_pay(&mut self, player: PlayerId, source: ObjectId, part: &CostPart, pick: Vec<ObjectId>) {
        if let Some(run) = self.kw.cost.combat.as_mut() {
            run.queue.remove(0);
            run.picked.extend(pick.iter().copied());
        }
        let cost = Cost { parts: vec![part.clone()], ..Cost::default() };
        self.pay_parts(player, source, &cost, &[pick], 0);
    }

    /// 回答挑的牌（形状已由 check_answer 按问题查过）。
    pub(crate) fn answer_combat_cost(&mut self, cards: Vec<ObjectId>) -> Result<(), EngineError> {
        let Some((p, src, part)) = self.kw.cost.combat.as_ref().and_then(|r| r.queue.first().cloned()) else { return Ok(()) };
        self.combat_cost_pay(p, src, &part, cards);
        self.combat_cost_next();
        Ok(())
    }

    fn combat_costs_done(&mut self, then: AfterCombatCost) {
        self.refresh();
        match then {
            AfterCombatCost::Attack => {
                self.banding_after_attack();
            }
            AfterCombatCost::Block { player, blocks } => self.finish_blockers(player, blocks),
        }
    }
}
