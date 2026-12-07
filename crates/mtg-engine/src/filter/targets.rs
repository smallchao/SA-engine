//! 目标位的数量（变量的结算前取值）与几个目标之间的搭配约束（card::slot）。

use crate::card::slot::Shape;
use crate::card::{CardType, TargetSlot};
use crate::decision::EngineError;
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, Target, Zone};

/// 目标位上的目标可以在哪些区。
pub(crate) fn slot_zones(slot: &TargetSlot) -> Vec<Zone> {
    let mut zs = vec![slot.zone];
    if let Some(c) = &slot.count {
        zs.extend(c.zones.iter().copied());
    }
    zs
}

impl Game {
    /// 这个目标位此刻要选几个：(最少, 最多)。`x` 是施放、起动时宣告的 X。
    pub(crate) fn slot_bounds(&self, slot: &TargetSlot, source: ObjectId, you: PlayerId, x: Option<u32>) -> (usize, usize) {
        let eval = |a: &crate::card::Amount| self.filter_amount(a, source, you, x).max(0) as usize;
        let min = slot.count.as_ref().and_then(|c| c.min.as_ref()).map_or(slot.min as usize, eval);
        let max = slot.count.as_ref().and_then(|c| c.max.as_ref()).map_or(slot.max as usize, eval);
        // 「每位牌手各选一个目标」（`TargetMin$ OneEach`＋`TargetsForEachPlayer$`）：没有合法目标的牌手就不选（601.2c），
        // 最少个数只算有候选的牌手。古夫修史遇到对手只有地和结界，被要求凑满人数，免费施放时卡死在选目标
        let min = if min > 0 && slot.count.as_ref().is_some_and(|c| c.shapes.contains(&Shape::OnePerPlayer)) {
            let mut ps: Vec<PlayerId> = self.legal_targets_as(slot, source, you, x, false).into_iter().map(|t| self.player_of_target(t)).collect();
            ps.sort();
            ps.dedup();
            min.min(ps.len())
        } else {
            min
        };
        (min, max.max(min))
    }

    /// 模式咒语此刻要选几个模式：(最少, 最多)，不超过模式数。
    pub(crate) fn mode_bounds(&self, m: &crate::card::ability::Modes, source: ObjectId, you: PlayerId) -> (usize, usize) {
        self.mode_bounds_x(m, source, you, None)
    }

    /// 选几个模式随宣告的 X 变（「选择 X 项」，施放时 X 与模式一起定）。
    pub(crate) fn modes_follow_x(&self, m: &crate::card::ability::Modes, source: ObjectId, you: PlayerId) -> bool {
        m.count.is_some() && self.mode_bounds_x(m, source, you, Some(0)) != self.mode_bounds_x(m, source, you, Some(1))
    }

    /// 模式数的上下限；`x`：按这个 X 算（施放时宣告的）。
    pub(crate) fn mode_bounds_x(&self, m: &crate::card::ability::Modes, source: ObjectId, you: PlayerId, x: Option<u32>) -> (usize, usize) {
        let n = m.choices.len();
        let eval = |a: &Option<crate::card::Amount>, fixed: u32| a.as_ref().map_or(fixed as usize, |a| self.filter_amount(a, source, you, x).max(0) as usize);
        let (min, max) = match m.count.as_deref() {
            None => (m.min as usize, m.max as usize),
            Some((lo, hi)) => (eval(lo, m.min), eval(hi, m.max)),
        };
        // 可重复选的模式不受模式数限制（700.2d）
        let max = if m.ext.as_ref().is_some_and(|r| r.repeat) { max } else { max.min(n) };
        (min.min(max), max)
    }

    /// 选的这组目标合不合卡面的搭配要求。
    pub(crate) fn slot_shape_ok(&self, slot: &TargetSlot, targets: &[Target]) -> bool {
        let Some(c) = slot.count.as_ref() else { return true };
        let objs: Vec<ObjectId> = targets.iter().filter_map(|t| if let Target::Object(o) = t { Some(*o) } else { None }).collect();
        c.shapes.iter().all(|s| match s {
            Shape::OnePerPlayer => {
                let mut ps: Vec<PlayerId> = targets.iter().map(|t| self.player_of_target(*t)).collect();
                let n = ps.len();
                ps.sort();
                ps.dedup();
                ps.len() == n
            }
            Shape::SameController => {
                let ps: Vec<PlayerId> = targets.iter().map(|t| self.player_of_target(*t)).collect();
                ps.windows(2).all(|w| w[0] == w[1])
            }
            Shape::DifferentCmc => {
                let mut v: Vec<u32> = objs.iter().map(|&o| self.mana_value_of(o)).collect();
                let n = v.len();
                v.sort();
                v.dedup();
                v.len() == n
            }
            Shape::DifferentNames => {
                let mut v: Vec<String> = objs.iter().map(|&o| self.chars(o).name.clone()).collect();
                let n = v.len();
                v.sort();
                v.dedup();
                v.len() == n
            }
            Shape::SharedCardType => {
                objs.len() < 2 || self.chars(objs[0]).types.types.iter().any(|t: &CardType| objs.iter().all(|&o| self.chars(o).is(*t)))
            }
            Shape::SharedCreatureType => {
                // 候选类别取自不是千变的那些；全是千变的自然共有
                let fixed: Vec<ObjectId> = objs.iter().copied().filter(|&o| !self.chars(o).has(&crate::card::Keyword::Changeling)).collect();
                fixed.is_empty()
                    || self.chars(fixed[0]).types.subtypes.iter().any(|s| crate::filter::valid::is_creature_type(s) && objs.iter().all(|&o| crate::filter::valid::has_subtype(&self.chars(o), s)))
            }
        })
    }

    /// 从候选里凑一组 `n` 个、合卡面搭配要求的目标（每位牌手各一个……）；凑不出来 None。
    /// `ok` 查一组（可以只选了一部分）合不合；按候选顺序回溯，试到上限还没找到就当没有。
    pub(crate) fn shaped_pick(options: &[Target], n: usize, ok: impl Fn(&[Target]) -> bool) -> Option<Vec<Target>> {
        fn go(options: &[Target], from: usize, n: usize, acc: &mut Vec<Target>, ok: &dyn Fn(&[Target]) -> bool, budget: &mut u32) -> bool {
            if acc.len() == n {
                return true;
            }
            for i in from..options.len() {
                if *budget == 0 || options.len() - i < n - acc.len() {
                    return false;
                }
                *budget -= 1;
                acc.push(options[i]);
                if ok(acc) && go(options, i + 1, n, acc, ok, budget) {
                    return true;
                }
                acc.pop();
            }
            false
        }
        let mut acc = Vec::with_capacity(n);
        let mut budget = 20_000;
        go(options, 0, n, &mut acc, &ok, &mut budget).then_some(acc)
    }

    /// 待答的选目标问题：从候选里凑一组最少个数、合搭配要求的目标（默认答案、AI 兜底用）。凑不出来 None。
    pub fn pending_targets_pick(&self, options: &[Target], min: usize) -> Option<Vec<Target>> {
        Self::shaped_pick(options, min, |ts| self.pending_targets_ok(ts))
    }

    /// 目标归属的牌手：牌手就是自己；战场上的看操控者，别的区看拥有者。
    fn player_of_target(&self, t: Target) -> PlayerId {
        match t {
            Target::Player(p) => p,
            Target::Object(o) if self.obj(o).zone == Zone::Battlefield => self.obj(o).controller,
            Target::Object(o) => self.obj(o).owner,
        }
    }

    /// 待答的选目标问题：这组目标（可以只选了一部分）合不合那个目标位的搭配要求（每位牌手一个、同一操控者……）与附加规则（总值……）。
    /// 只读，给 AI 选目标时先筛；张数、每个是否合法不在这里查。找不到对应目标位的（中途问题等）一律当合。
    pub fn pending_targets_ok(&self, targets: &[Target]) -> bool {
        use crate::decision::{Decision, Purpose};
        if self.mid_question().is_some() {
            return true;
        }
        let Some(Decision::PickTargets { purpose, source, .. }) = &self.awaiting else { return true };
        let check = |ab: &crate::card::Ability, i: usize, src: ObjectId, you: PlayerId, x: Option<u32>| {
            ab.slots.get(i).is_none_or(|slot| self.slot_shape_ok(slot, targets)) && self.fxp_slot_ok(ab, i, targets, src, you, x)
        };
        match purpose {
            // 替咒语、异能选的（或对手选完模式后施放者自己选的）目标
            Purpose::TargetsForOther | Purpose::SpellTargets if self.fxp.deferred.is_some() => {
                let Some((serial, i)) = self.fxp.deferred else { return true };
                let Some(item) = self.stack.iter().find(|s| s.ctx.serial == serial) else { return true };
                item.ability.as_ref().is_none_or(|ab| check(ab, i, item.source, item.controller, Some(item.x)))
            }
            // 触发放上堆叠
            Purpose::TriggerTargets if self.resolving.is_none() => {
                let Some(p) = &self.placing else { return true };
                check(&p.trigger.ability, p.targets.len(), p.trigger.source, p.trigger.controller, None)
            }
            // 结算中施放一张牌（effects/objects/play.rs）
            Purpose::CastTargets => {
                let (Some(card), Some(r)) = (*source, &self.resolving) else { return true };
                let modes = self.fx.scratch.modes.clone().unwrap_or_default();
                let Some(ab) = self.spell_ability(&self.obj(card).def, &modes) else { return true };
                let you = self.fx.scratch.player.unwrap_or(r.item.controller);
                check(&ab, self.fx.scratch.targets.len(), card, you, None)
            }
            // 结算中施放背面（faces.rs）
            Purpose::SpellTargets => {
                let (Some(card), Some(r)) = (*source, &self.resolving) else { return true };
                let Some(back) = self.back_of(card) else { return true };
                let Some(ab) = self.spell_ability(&back, &[]) else { return true };
                check(&ab, 0, card, r.item.controller, None)
            }
            _ => true,
        }
    }

    /// 结算中途、放上堆叠时回答的目标：检查搭配约束。
    pub(crate) fn check_slot_shape(&self, slot: &TargetSlot, targets: &[Target]) -> Result<(), EngineError> {
        if self.slot_shape_ok(slot, targets) {
            Ok(())
        } else {
            Err(EngineError::Illegal("这组目标不合卡面的搭配要求".into()))
        }
    }
}
