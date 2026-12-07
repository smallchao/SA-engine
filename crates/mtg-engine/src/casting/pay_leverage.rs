//! 借力：自动付费的第四层。快速方案付得起时照样看一眼「先起动一个投几点、产一把的来源再付」：
//! 阴谋团保险库、尼克索斯、印记、karoo 这类快速方案用不上的来源（[`fast_plan_handles`] 不认的），
//! 以前只有付不起时才由搜索层（crate::casting::pay_search）动用：六块地带保险库付五费，会把五块地全横了、
//! 只剩保险库干站着；牌手自己会横两块起动保险库，付完还剩三块地和一点浮着的黑。
//!
//! 判法不看来源是哪一种，只比两种付法付完以后的局面（各在副本上真付一遍）：
//! - 实力＝池清空后剩下的来源最多还能出几点（剩着的保险库照样算它起动后的产量）；
//! - 总量＝连池里浮着的一起最多几点。
//! 借力的付法要「实力不低于原方案、总量更多」才换：浮着的法术力过了这一步就没了，不拿留着的地去换；
//! 也不许多疼、多横生物。所以三费咒语不会去动保险库（留着它和两块地以后照样能起动），五费才会。
//!
//! 只在真付费（[`crate::casting::pay_value::BestPay`]）时做；消耗资源的来源（献祭、放逐、付生命）不在这里先起动。

use crate::card::{ManaAbility, ManaProduce};
use crate::casting::costs::{PayOpts, Payment};
use crate::casting::mana_produce::SpecialMana;
use crate::casting::pay_search::{fast_only, fast_plan_handles, searching};
use crate::mana::{Color, ManaCost};
use crate::{Game, ObjectId, PlayerId};

/// 一次付费最多试几种先起动的来源
const MAX_TRIES: usize = 6;
/// 「最多还能出几点」数到这里为止
const REACH_CAP: u32 = 60;

type Step = (ObjectId, usize, Option<Color>);

/// 付完以后的局面：(实力, 总量, 生命, 没横的生物数)
type Outcome = (u32, u32, i32, usize);

/// 不消耗资源、快速方案又用不上的法术力异能：横置（或不横）加一笔法术力费用，别的什么都不付。
fn is_lever(m: &ManaAbility) -> bool {
    !fast_plan_handles(m)
        && m.cost.parts.is_empty()
        && !m.cost.untap
        && m.ext.script.is_none()
        && !m.ext.instant_speed
        // 「池里的翻倍」要先把别的来源横进池才划算，搜索层另有一套（float_for_pool）
        && !matches!(&m.produce, ManaProduce::Special(s) if **s == SpecialMana::DoublePool)
}

impl Game {
    /// 在付得起的方案 `base` 上看借力划不划算，划算就换成先起动那个来源的方案（记在 [`Payment::pre`]）。
    pub(crate) fn leverage_payment(&self, player: PlayerId, cost: &ManaCost, exclude: &[ObjectId], opts: &PayOpts, base: Payment) -> Payment {
        let combat_question = matches!(self.awaiting, Some(crate::decision::Decision::DeclareAttackers { .. } | crate::decision::Decision::DeclareBlockers { .. }));
        if !base.pre.is_empty() || opts.mana_from.is_some() || opts.pool_only.is_some() || searching() || (self.awaiting.is_some() && !combat_question) {
            return base;
        }
        // 场上没有这类来源（绝大多数局面）：到此为止，不开副本
        if !self.battlefield.iter().any(|&id| self.obj(id).controller == player && !exclude.contains(&id) && self.mana_abilities_of(id).iter().any(is_lever)) {
            return base;
        }
        // 咒语在乎花了什么颜色（坚毅、汇流）：方案已往条件上凑，别动
        if opts.spell.is_some_and(|c| !self.spend_goals(c).is_empty()) {
            return base;
        }
        let _s = mtg_meter::span("付费规划·借力");
        fast_only(|| {
            let mut start = self.clone();
            start.mid = Default::default();
            start.awaiting = None;
            let levers = start.lever_steps(player, exclude, opts, Some(cost));
            if levers.is_empty() {
                return base;
            }
            let mut plain_end = start.clone();
            plain_end.pay_mana(player, cost, &base);
            let (plain, still_usable) = plain_end.pay_outcome(player, exclude);
            let mut best: Option<(Outcome, Payment)> = None;
            let mut base_taps: Vec<ObjectId> = base.tap.iter().map(|t| t.0).chain(base.tap_for_cost.iter().copied()).collect();
            base_taps.sort();
            base_taps.dedup();
            // 原方案付完它还起动得了、还有赚头的来源不用试：先起动后起动弄到的总数一样，留着不动更灵活
            for (source, index, color) in levers.into_iter().filter(|l| !still_usable.contains(&l.0)).take(MAX_TRIES) {
                // 起动它自己就要动「费用点数＋它自己」这么多来源：原方案动的来源不比这多，换过去不会剩得更多
                let stake = start.mana_abilities_of(source).get(index).map_or(0, |m| m.cost.mana.mana_value() as usize + m.cost.tap as usize);
                if base_taps.len() < stake {
                    continue;
                }
                let Some((next, answers, split)) = Game::activate_after(&start, player, &[], source, index, color, cost, exclude) else { continue };
                let Some(rest) = next.plan_payment_opts(player, cost, exclude, opts) else { continue };
                let mut end = next.clone();
                end.pay_mana(player, cost, &rest);
                let (got, _) = end.pay_outcome(player, exclude);
                // 实力不低、总量更多，不多疼、不多横生物
                let better = got.0 >= plain.0 && got.1 > plain.1 && got.2 >= plain.2 && got.3 >= plain.3;
                if better && best.as_ref().is_none_or(|(b, _)| (got.1, got.0) > (b.1, b.0)) {
                    let mut p = rest;
                    p.pre = vec![(source, index, color)];
                    p.pre_picks = vec![answers];
                    p.pre_splits = vec![split];
                    best = Some((got, p));
                }
            }
            best.map_or(base, |(_, p)| p)
        })
    }

    /// 能先起动的借力来源。给了 `cost`（挑付法时）：任选颜色的只留费用要的颜色，费用不挑颜色就都留；
    /// 没给（数产量时）：各种颜色都留。一模一样的来源只留一个。
    fn lever_steps(&self, player: PlayerId, exclude: &[ObjectId], opts: &PayOpts, cost: Option<&ManaCost>) -> Vec<Step> {
        let sources: Vec<ObjectId> = self
            .battlefield
            .iter()
            .copied()
            .filter(|&id| self.obj(id).controller == player && !exclude.contains(&id) && self.mana_abilities_of(id).iter().any(is_lever))
            .collect();
        if sources.is_empty() {
            return Vec::new();
        }
        let wanted = |c: Color| cost.is_none_or(|k| k.colored.iter().all(|&n| n == 0) && k.shards.is_empty() || k.colored[c.index()] > 0 || k.shards.iter().any(|s| s.colors().contains(&c)));
        let mut seen: Vec<(String, usize, Option<Color>)> = Vec::new();
        let mut out = Vec::new();
        // 不走 mana_actions_from：它逐条去规划「起动费用付不付得起」，这里每个副本都要列一遍；付不起的起动时自然失败
        for source in sources {
            let stuck = self.obj(source).tapped || self.summoning_sick_for_abilities(source);
            for (index, m) in self.mana_abilities_of(source).into_iter().enumerate() {
                if !is_lever(&m) || (m.cost.tap && stuck) || !self.mana_usable_opts(source, &m, opts) {
                    continue;
                }
                let colors: Vec<Option<Color>> = match &m.produce {
                    ManaProduce::AnyColor | ManaProduce::AnyCombo => Color::ALL.into_iter().map(Some).collect(),
                    ManaProduce::OneOf(l) | ManaProduce::ComboOf(l) | ManaProduce::OneOfOrColorless(l) => l.iter().copied().map(Some).collect(),
                    _ => vec![None],
                };
                let best_amount = m.ext.color_amounts.and_then(|n| {
                    Color::ALL.into_iter().filter(|k| n[k.index()] > 0).max_by_key(|k| (n[k.index()], std::cmp::Reverse(k.index())))
                });
                for color in colors.into_iter().filter(|c| c.is_none_or(|col| wanted(col) || Some(col) == best_amount)) {
                    let key = (self.obj(source).def.name.clone(), index, color);
                    if !seen.contains(&key) {
                        seen.push(key);
                        out.push((source, index, color));
                    }
                }
            }
        }
        out
    }

    /// 付完以后的局面值多少（见模块说明），以及这个局面上还起动得了、起动了有赚头的借力来源。
    fn pay_outcome(&self, player: PlayerId, exclude: &[ObjectId]) -> (Outcome, Vec<ObjectId>) {
        // 最多能弄到几点：池里的加横置来源的，再看先起动一个借力来源会不会更多
        let plain = self.fast_reach(player, exclude);
        let mut total = plain;
        let mut usable = Vec::new();
        for (source, index, color) in self.lever_steps(player, exclude, &PayOpts::default(), None).into_iter().take(MAX_TRIES) {
            if let Some((next, _, _)) = Game::activate_after(self, player, &[], source, index, color, &ManaCost::default(), exclude) {
                let reach = next.fast_reach(player, exclude);
                if reach > plain {
                    usable.push(source);
                }
                total = total.max(reach);
            }
        }
        // 实力按「总量减掉现在浮着的」算：浮着的拿去付了别的借力来源的起动费用时会多算一两点，
        // 那几点这一步里确实用得上，不为它再开一轮副本
        let strength = total.saturating_sub(self.player(player).pool.total());
        let bodies = self.battlefield.iter().filter(|&&id| self.obj(id).controller == player && !self.obj(id).tapped && self.is_creature(id)).count();
        ((strength, total, self.player(player).life, bodies), usable)
    }

    /// 快速方案最多数得到几点：池里的加只要横置的来源（一次产几点的算几点），就是它那个摊子上的单位数。
    fn fast_reach(&self, player: PlayerId, exclude: &[ObjectId]) -> u32 {
        let all = ManaCost { generic: REACH_CAP, ..ManaCost::default() };
        self.pay_layout(player, &all, exclude, &PayOpts::default(), &[], 0, None).map_or(0, |l| l.units.len() as u32).min(REACH_CAP)
    }
}
