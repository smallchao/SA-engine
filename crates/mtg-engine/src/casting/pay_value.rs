//! 最优付法：自动付费的第三层。快速方案（`costs::plan_once`）只保证付得起、按偏好顺序挑单位；
//! 这里在同一个摊子（[`Layout`]）上换单位重配，按「付完以后亏多少」打分，挑代价最小的一份。
//!
//! 只在真付费时做（施放、起动、施放前的付费预览，见 [`BestPay`]）：列合法动作、问「付不付得起」照旧只走快速方案，
//! 换单位不会改变付不付得起。
//!
//! 代价（越小越好）：
//! - 付完会死：绝对不行；
//! - 疼的点数：按付完剩的血和对手场上的总力量算账，血健康时疼一点换颜色划算，逼近斩杀线就很贵；
//! - 横掉的生物：自己回合横了既不能进攻、也挡不了对手下个回合；对手回合在宣告阻挡之前横了就少一个阻挡者，之后横几乎不亏；
//!   带别的 {T} 异能的另加；
//! - 横掉的功能地（变身地、鬼魂区）、正在起动的那个来源自己；
//! - 付完剩下的来源还施放得了手里哪些牌、起动得了场上哪些异能：只算这回合还能用的
//!   （自己的主阶段是所有牌，别的时候只算瞬间、闪现、非法术速度的异能），贵的牌更值得保住；
//! - 剩下的来源能产几种颜色、非基本地留着；
//! - 这次用得上的条件型来源（灵魂洞窟、只能施放生物的法术力）用掉是赚的，不用就白白浪费。

use std::cell::Cell;
use std::collections::{HashMap, HashSet};

use crate::casting::costs::{rough_reqs, unit_colors, Layout, PayOpts, Payment, Req, Unit};
use crate::card::{CardType, Keyword, Supertype};
use crate::ids::{ObjectId, PlayerId};
use crate::mana::{ManaCost, Shard};
use crate::state::{Game, Step, Zone};

thread_local! {
    static BEST: Cell<bool> = const { Cell::new(false) };
}

/// 这一段里的付费规划挑最优付法（真施放、真起动、付费预览）；离开作用域恢复原样。
pub(crate) struct BestPay(bool);

impl BestPay {
    pub(crate) fn enter() -> BestPay {
        BestPay(BEST.with(|b| b.replace(true)))
    }

    /// 临时退出：照列合法动作那样只问付不付得起（自动付费拒付时分辨「付不起」还是「付了会死」）。
    pub(crate) fn leave() -> BestPay {
        BestPay(BEST.with(|b| b.replace(false)))
    }
}

impl Drop for BestPay {
    fn drop(&mut self) {
        BEST.with(|b| b.set(self.0));
    }
}

/// 现在要不要挑最优付法。
pub(crate) fn wanted() -> bool {
    BEST.with(|b| b.get())
}

/// 一次搜索最多重配这么多次（每次是一回二分匹配加打分）
const SOLVE_BUDGET: usize = 600;

/// 付完以后想留着施放／起动的东西：需求、通用点数、留不住亏多少。
struct Want {
    reqs: Vec<Req>,
    generic: u32,
    weight: i64,
}

/// 给方案打分要的局面信息（每次付费算一遍）。
struct Value {
    life: i32,
    /// 对手里场上生物总力量最大的那位的总力量（下回合可能打过来的量）
    threat: i32,
    /// 横掉生物的代价
    creature_cost: i64,
    paying_for: Option<ObjectId>,
    conditional_ok: bool,
    wants: Vec<Want>,
}

/// 几个单位能不能付这些需求（有色需求逐个二分匹配，通用用剩下的）。
fn covers(units: &[&Unit], reqs: &[Req], generic: u32) -> bool {
    if (units.len() as u32) < reqs.len() as u32 + generic {
        return false;
    }
    let able: Vec<Vec<bool>> = units.iter().map(|u| reqs.iter().map(|&r| u.fits(r).is_some()).collect()).collect();
    let mut owner: Vec<Option<usize>> = vec![None; units.len()];
    fn augment(r: usize, able: &[Vec<bool>], seen: &mut [bool], owner: &mut [Option<usize>]) -> bool {
        for u in 0..able.len() {
            if able[u][r] && !seen[u] {
                seen[u] = true;
                if owner[u].is_none() || augment(owner[u].unwrap(), able, seen, owner) {
                    owner[u] = Some(r);
                    return true;
                }
            }
        }
        false
    }
    for r in 0..reqs.len() {
        let mut seen = vec![false; units.len()];
        if !augment(r, &able, &mut seen, &mut owner) {
            return false;
        }
    }
    true
}

impl Game {
    /// 在快速方案 `base` 的基础上挑代价最小的付法（同一笔费用、同样的排除与选项）。挑不出更好的就原样返回。
    pub(crate) fn best_payment(&self, player: PlayerId, cost: &ManaCost, exclude: &[ObjectId], opts: &PayOpts, base: Payment) -> Payment {
        // 先起动复杂来源的方案（pay_search）、亲手点了池里哪几点的，不动
        if !base.pre.is_empty() || opts.pool_only.is_some() {
            return base;
        }
        // 咒语在乎花了什么颜色（坚毅、汇流）：方案已往条件上凑，别动
        if opts.spell.is_some_and(|c| !self.spend_goals(c).is_empty()) {
            return base;
        }
        let _s = mtg_meter::span("付费规划·最优");
        let two_or: Vec<usize> = cost.shards.iter().enumerate().filter(|(_, s)| matches!(s, Shard::TwoOr(_))).map(|(i, _)| i).collect();
        let mut variants: Vec<u32> = (0..(1u32 << two_or.len().min(3))).collect();
        variants.sort_by_key(|m| m.count_ones());
        let layouts: Vec<Layout> = variants.iter().filter_map(|&v| self.pay_layout(player, cost, exclude, opts, &two_or, v, None)).collect();
        // 所有能用的单位（各变体的单位都一样，只是需求不同）：算「付完剩下什么」用
        let Some(universe) = layouts.first().map(|l| l.units.clone()) else { return base };
        let value = self.pay_value(player, opts, &universe);
        let base_score = value.score(self, player, opts, &universe, &base);
        // 池里够付就不动牌手的来源（{2/W} 的另一种摊法也一样：不拿横山换留两点白在池里）
        let pool_covers = base.tap.is_empty() && base.tap_for_cost.is_empty();
        let mut best = (base_score, base);
        let mut budget = SOLVE_BUDGET;
        for lay in &layouts {
            let Some((p0, used0)) = self.solve_layout(player, cost, opts, lay, None, true).or_else(|| self.solve_layout(player, cost, opts, lay, None, false)) else { continue };
            let mut cur = (value.score(self, player, opts, &universe, &p0), used0, p0);
            // 换一个单位：拿掉一个用了的、换上一个没用的（同样的单位只试一个，避免池里有几百点相同法术力或一排同名衍生物时退化成 O(n^2)）
            loop {
                let mut step: Option<(i64, Vec<bool>, Payment)> = None;
                let used_rep = self.unit_classes(&lay.units, &cur.1, true);
                let unused = self.unit_classes(&lay.units, &cur.1, false);
                for &out in &used_rep {
                    for &inn in &unused {
                        if budget == 0 {
                            break;
                        }
                        // 池里的法术力不拿去换横永久物：池里够付就不动牌手的来源。原来为了「付完还留着 {W}」
                        // 把手动浮好的 {W}{B} 换成横法术力穹窿付通用（灌木丛林地＋苔原付邪魔导师）
                        if matches!(lay.units[out], Unit::Pool(..)) && !matches!(lay.units[inn], Unit::Pool(..)) {
                            continue;
                        }
                        budget -= 1;
                        let mut only = cur.1.clone();
                        only[out] = false;
                        only[inn] = true;
                        let Some((p, used)) = self.solve_layout(player, cost, opts, lay, Some(&only), true).or_else(|| self.solve_layout(player, cost, opts, lay, Some(&only), false)) else { continue };
                        let s = value.score(self, player, opts, &universe, &p);
                        if s < step.as_ref().map_or(cur.0, |x| x.0) {
                            step = Some((s, used, p));
                        }
                    }
                }
                match step {
                    Some(next) => cur = next,
                    None => break,
                }
            }
            if cur.0 < best.0 && !(pool_covers && !cur.2.tap.is_empty()) {
                best = (cur.0, cur.2);
            }
        }
        // 横置时额外加法术力的来源（法术力闪光）：少横几个
        self.trim_with_tap_extras(player, cost, exclude, opts, best.1)
    }

    /// 用过或没用上的单位按「换上去效果一样」归类，每类取一个下标（五块树林或几百点同色池法术力只试一个）。
    fn unit_classes(&self, units: &[Unit], used: &[bool], want_used: bool) -> Vec<usize> {
        let mut seen: HashSet<String> = HashSet::new();
        let mut out = Vec::new();
        for (u, unit) in units.iter().enumerate() {
            if used[u] != want_used {
                continue;
            }
            let key = match unit {
                Unit::Pool(_, i, snow) => format!("pool{i}{snow}"),
                Unit::Tap { id, abilities, snow, .. } => {
                    let o = self.obj(*id);
                    format!("tap{}|{:?}|{snow}|{}|{}", o.def.name, abilities, self.is_creature(*id), o.def.activated.len())
                }
                Unit::Convoke { id, .. } | Unit::Improvise(id) | Unit::Waterbend(id) => format!("body{}|{}", self.obj(*id).def.name, self.is_creature(*id)),
                Unit::Delve(id) => format!("delve{}", id.0),
            };
            if seen.insert(key) {
                out.push(u);
            }
        }
        out
    }

    fn pay_value(&self, player: PlayerId, opts: &PayOpts, universe: &[Unit]) -> Value {
        let threat = self
            .opponents(player)
            .into_iter()
            .map(|o| self.battlefield.iter().filter(|&&c| self.obj(c).controller == o && self.is_creature(c)).map(|&c| self.chars(c).power.unwrap_or(0).max(0)).sum::<i32>())
            .max()
            .unwrap_or(0);
        let ours = self.is_turn_of(player);
        // 自己回合横了：这回合打不了，对手回合也挡不了；对手回合宣告阻挡前横了：少一个阻挡者
        let creature_cost = if ours {
            if self.step < Step::DeclareAttackers { 60 } else { 45 }
        } else if self.step < Step::DeclareBlockers {
            45
        } else {
            6
        };
        let sorcery_time = ours && matches!(self.step, Step::Main1 | Step::Main2);
        // 想留着用的：付费前用全部来源付得起的才算（本来就付不起的，怎么付都一样）
        let all: Vec<&Unit> = universe.iter().filter(|u| matches!(u, Unit::Pool(..) | Unit::Tap { .. })).collect();
        let mut wants = Vec::new();
        // 同样费用的牌已经算过几张：第 n 张要留够 n 份（手里两张闪电击，只留一座山只放得了一发）
        let mut same_cost: Vec<(Vec<Req>, u32, u32)> = Vec::new();
        let p = self.player(player);
        let command = self.command_zone_of(player);
        for &c in p.hand.iter().chain(command.iter()) {
            if Some(c) == opts.spell {
                continue;
            }
            let ch = self.chars(c);
            if ch.is(CardType::Land) {
                continue;
            }
            let instant = ch.is(CardType::Instant) || ch.has(&Keyword::Flash);
            if !sorcery_time && !instant {
                continue;
            }
            let cost = &self.obj(c).def.mana_cost;
            let (reqs, generic) = rough_reqs(cost);
            if reqs.is_empty() && generic == 0 {
                continue;
            }
            let n = match same_cost.iter_mut().find(|(r, g, _)| *r == reqs && *g == generic) {
                Some(e) => {
                    e.2 += 1;
                    e.2
                }
                None => {
                    same_cost.push((reqs.clone(), generic, 1));
                    1
                }
            };
            if n > 3 {
                continue;
            }
            let reqs: Vec<Req> = reqs.iter().copied().cycle().take(reqs.len() * n as usize).collect();
            let generic = generic * n;
            if covers(&all, &reqs, generic) {
                wants.push(Want { reqs, generic, weight: 25 + 6 * cost.mana_value() as i64 });
            }
        }
        // 场上自己永久物要付法术力的起动式异能（佩带、变身地、加力）
        let mut abilities = 0;
        for &id in &self.battlefield {
            if abilities >= 6 || self.obj(id).controller != player {
                continue;
            }
            for a in self.activated_of(id) {
                if a.zone != Zone::Battlefield || (a.sorcery_speed && !sorcery_time) || a.cost.mana.is_free() {
                    continue;
                }
                let (reqs, generic) = rough_reqs(&a.cost.mana);
                if covers(&all, &reqs, generic) {
                    wants.push(Want { reqs, generic, weight: 10 + 4 * a.cost.mana.mana_value() as i64 });
                    abilities += 1;
                }
            }
        }
        Value { life: p.life, threat, creature_cost, paying_for: opts.activation.map(|(s, _)| s), conditional_ok: opts.spell.is_some(), wants }
    }
}

impl Value {
    fn score(&self, g: &Game, _player: PlayerId, opts: &PayOpts, universe: &[Unit], p: &Payment) -> i64 {
        let mut s: i64 = 0;
        // 疼的：横置另付的生命、痛苦地的伤害、菲瑞克西亚符号付的生命
        let pain = (g.payment_pain(p) + p.life + opts.other_life) as i32;
        let after = self.life - pain;
        if pain > 0 && after <= 0 {
            s += 1_000_000_000;
        }
        let per = if after <= self.threat { 300 } else if after <= self.threat + 4 { 50 } else { 10 };
        s += per * pain as i64;
        // 横掉了什么
        let mut tapped: Vec<ObjectId> = p.tap.iter().map(|t| t.0).chain(p.tap_for_cost.iter().copied()).collect();
        tapped.sort();
        tapped.dedup();
        // 一样好的付法少横一个是一个：虚空天梯一张出二十点红付得了 {1}{R}，别再把山也横了（多出来的照样进池）
        s += tapped.len() as i64;
        for &id in &tapped {
            let o = g.obj(id);
            let other_tap = o.def.activated.iter().any(|a| a.zone == Zone::Battlefield && a.cost.tap);
            if g.is_creature(id) {
                s += self.creature_cost + if other_tap { 15 } else { 0 };
            } else if g.chars(id).is(CardType::Land) {
                if o.def.activated.iter().any(|a| a.zone == Zone::Battlefield) {
                    s += 15;
                }
                if !g.chars(id).types.has_supertype(Supertype::Basic) {
                    s += 1;
                }
            } else if other_tap {
                s += 10;
            }
            if Some(id) == self.paying_for {
                s += 80;
            }
        }
        // 用上了这次用得上的条件型来源
        if self.conditional_ok {
            for &(src, idx, _) in &p.tap {
                if g.mana_abilities_of(src).get(idx).is_some_and(|m| !m.ext.riders.is_empty() || m.ext.restrict.is_some()) {
                    s -= 25;
                }
            }
        }
        s += 2 * p.delve.len() as i64;
        // 付完剩下的来源：一次产几点的来源用了几点，剩下的几份照样能用（进池）；召集横置掉的生物也要扣掉
        let mut used: HashMap<ObjectId, usize> = HashMap::new();
        for t in &p.tap {
            *used.entry(t.0).or_insert(0) += 1;
        }
        for &id in &p.tap_for_cost {
            *used.entry(id).or_insert(0) += 1;
        }
        let spent_pool: HashSet<usize> = p.pool.iter().copied().collect();
        let mut left: Vec<&Unit> = Vec::new();
        for u in universe {
            match u {
                Unit::Pool(k, ..) if !spent_pool.contains(k) => left.push(u),
                Unit::Tap { id, .. } => match used.get_mut(id) {
                    Some(n) if *n > 0 => *n -= 1,
                    _ => left.push(u),
                },
                _ => {}
            }
        }
        for w in &self.wants {
            if !covers(&left, &w.reqs, w.generic) {
                s += w.weight;
            }
        }
        let colors = left.iter().fold(0u8, |m, u| m | unit_colors(u));
        s -= 3 * colors.count_ones() as i64;
        s
    }
}
