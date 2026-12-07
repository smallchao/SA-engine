//! 同时触发的「智能排序」：显然有利的先后直接排好，拿不准就返回 None 照问。
//! 真人（会话层的「智能排序」设置）与 AI 共用这一份。
//!
//! 只认把握大的几类，按「谁先结算」分档：
//! 0 占卜／刺探（先看牌库顶再抓）
//! 1 只加东西、数量固定的：抓牌、得命、让对手失命、造衍生物、在单个对象上加 +1/+1 指示物、单体增益、重置
//! 2 作用于「每个……」的：全体加指示物、全体增益（让先造出来的衍生物也吃到）
//! 3 数量读局面的：按力量、手牌数、生命、计数算的增益／伤害／抓牌／衍生物／指示物（前面加的都算进去）
//! 有插入式「如果」、结算条件、减益指示物、去除、换区、法术力……任何一条认不出就不排。

use crate::card::ability::{Amount, Defined, Effect, Who};
use crate::card::CounterKind;
use crate::ids::PlayerId;
use crate::state::{Game, PendingTrigger};

impl Game {
    /// 这位牌手同时触发的几条（按 pending_triggers 里的先后编号）该怎么放上堆叠：
    /// 返回的是放上堆叠的先后（先放的后结算），可直接当 TriggerOrder 的回答。拿不准时 None。
    pub fn smart_trigger_order(&self, player: PlayerId) -> Option<Vec<usize>> {
        let mine = self.trigger_order_candidates(player);
        if mine.len() < 2 {
            return None;
        }
        let mut ranked: Vec<(u8, usize)> = Vec::with_capacity(mine.len());
        for (i, t) in mine.iter().enumerate() {
            if self.has_intervening_if(t) {
                return None;
            }
            ranked.push((trigger_rank(t)?, i));
        }
        // 先结算的在前；同档维持原来的先后
        ranked.sort();
        Some(ranked.into_iter().rev().map(|(_, i)| i).collect())
    }

    /// 排序框的预排（不替人排）：同一批里一条触发记着某张牌（立即／延迟触发「放逐那张牌」），
    /// 而另一条现在就能指那张牌当目标：让能指它的先结算，免得先被挪走、后一条目标不合法。
    /// （究极蜘蛛侠复制坟场里的乌达洛论析：反身放逐先结算，那张乌达洛论析就施放不了。）
    /// 返回放上堆叠的先后（先放的后结算）；这一批没有这种牵连时 None。
    pub fn trigger_order_hint(&self, player: PlayerId) -> Option<Vec<usize>> {
        let mine = self.trigger_order_candidates(player);
        if mine.len() < 2 {
            return None;
        }
        let aimable: Vec<Vec<crate::Target>> = mine
            .iter()
            .map(|t| if t.ability.modes.is_some() { vec![] } else { t.ability.slots.iter().flat_map(|s| self.legal_targets(s, t.source, t.controller)).collect() })
            .collect();
        // 记着的牌被别的触发能指到的那几条：放到最后结算
        let taker: Vec<bool> = mine
            .iter()
            .enumerate()
            .map(|(i, t)| t.ctx.remembered.iter().any(|r| matches!(r, crate::Target::Object(_)) && aimable.iter().enumerate().any(|(j, a)| j != i && a.contains(r))))
            .collect();
        if !taker.iter().any(|&b| b) || taker.iter().all(|&b| b) {
            return None;
        }
        // 先结算的：其余照原先后，再接记着牌的那几条；放上堆叠的先后正好反过来
        let resolve: Vec<usize> = (0..mine.len()).filter(|&i| !taker[i]).chain((0..mine.len()).filter(|&i| taker[i])).collect();
        Some(resolve.into_iter().rev().collect())
    }

    /// 印着或被赋予的那条触发带插入式「如果」（603.4）：结算时要再查，先后会改结果。
    fn has_intervening_if(&self, t: &PendingTrigger) -> bool {
        let Some(ti) = t.ctx.more.as_ref().and_then(|m| m.trigger_index) else { return false };
        let printed = &self.obj(t.source).def.triggers;
        match printed.get(ti) {
            Some(tr) => tr.ext.condition.is_some(),
            None => self
                .chars(t.source)
                .granted
                .iter()
                .filter_map(|g| match g {
                    crate::card::activated::Granted::Trigger(tr) => Some(tr),
                    _ => None,
                })
                .nth(ti - printed.len())
                .is_none_or(|tr| tr.ext.condition.is_some()),
        }
    }
}

/// 一条触发的档位：各步取最高档；有一步认不出就整条认不出。
fn trigger_rank(t: &PendingTrigger) -> Option<u8> {
    let a = &t.ability;
    if a.modes.is_some() || a.nodes.is_empty() {
        return None;
    }
    let mut rank = 0;
    for n in &a.nodes {
        if n.condition.is_some() {
            return None;
        }
        rank = rank.max(effect_rank(&n.effect)?);
    }
    Some(rank)
}

fn effect_rank(e: &Effect) -> Option<u8> {
    let you = |w: &Who| matches!(w, Who::Defined(Defined::You));
    let mine = |w: &Who| matches!(w, Who::Defined(Defined::Itself)) || matches!(w, Who::Slot(_));
    // 固定量在 1 档，读局面的量在 3 档
    let by = |base: u8, a: &Amount| amount_kind(a).map(|reads| if reads { 3 } else { base });
    match e {
        Effect::Scry { amount, who } | Effect::Surveil { amount, who } if you(who) && amount_kind(amount) == Some(false) => Some(0),
        Effect::Draw { amount, who } if you(who) => by(1, amount),
        Effect::GainLife { amount, who } if you(who) => by(1, amount),
        Effect::LoseLife { amount, who: Who::Defined(Defined::Opponents) } => by(1, amount),
        Effect::DealDamage { amount, to: Who::Defined(Defined::Opponents), .. } => by(1, amount),
        Effect::Token { amount, .. } => by(1, amount),
        Effect::PutCounter { kind: CounterKind::P1P1, amount, who } if mine(who) => by(1, amount),
        Effect::Pump { power, toughness, who, .. } if mine(who) && boost(power) && boost(toughness) => Some(by(1, power)?.max(by(1, toughness)?)),
        Effect::Untap { who } if mine(who) => Some(1),
        Effect::PutCounterAll { kind: CounterKind::P1P1, amount, .. } => by(2, amount),
        Effect::PumpAll { power, toughness, .. } if boost(power) && boost(toughness) => Some(by(2, power)?.max(by(2, toughness)?)),
        _ => None,
    }
}

/// 不是减益（减益可能打在自己东西上，先后要人看）
fn boost(a: &Amount) -> bool {
    !matches!(a, Amount::Neg(_)) && !matches!(a, Amount::Fixed(n) if *n < 0)
}

/// Some(false)＝固定量（含触发事件带来的量）；Some(true)＝结算时读局面；None＝拿不准（X 之类）。
fn amount_kind(a: &Amount) -> Option<bool> {
    match a {
        Amount::Fixed(_) | Amount::TriggeredAmount => Some(false),
        Amount::CardsInYourHand | Amount::YourLife | Amount::CountValid(_) | Amount::SourcePower | Amount::SourceToughness | Amount::Expr(_) => Some(true),
        _ => None,
    }
}
