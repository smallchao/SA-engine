//! 起动式异能实际要付的法术力（602.2b）：X 代入、法术力当任意颜色用，再套费用改变（crate::casting::cost_change）。

use crate::card::Activated;
use crate::decision::Choices;
use crate::ids::{ObjectId, PlayerId};
use crate::mana::ManaCost;
use crate::state::Game;

impl Game {
    /// 起动这条异能实际要付的法术力：宣告的 X 代入后，套上场上改起动费用的静态能力。
    pub(crate) fn activation_mana(&self, player: PlayerId, source: ObjectId, act: &Activated, choices: &Choices) -> ManaCost {
        let mut mana = self.activation_mana_base(player, source, act, choices);
        self.life_for_colors(player, &mut mana);
        mana
    }

    /// 起动这条异能应付的法术力，付费时算的就是这个数：场上的增减之外，再套异能自带的减免
    /// （「指定两个由你操控的生物为目标就少付 {2}」）、强化与亲手横置抵费（水弯）。界面上的付费环节也读它，两边不许各算各的。
    pub fn activation_cost(&self, player: PlayerId, source: ObjectId, index: usize, choices: &Choices) -> Option<ManaCost> {
        let act = self.activated_of(source).into_iter().nth(index)?;
        let act = self.concrete_activated(act, source, player, choices.x, &choices.targets);
        let mana = self.activation_due(player, source, &act, choices);
        if choices.tap_to_pay.is_empty() {
            return Some(mana);
        }
        let picks = crate::casting::costs::picks_from_choices(&act.cost.parts, choices).unwrap_or_default();
        let (exclude, _) = self.activation_exclude(source, &act, &picks);
        let mut opts = crate::casting::costs::PayOpts { activation: Some((source, index)), phyrexian_life: choices.phyrexian_life, pool_only: choices.pool_picks.clone(), ..crate::casting::variable_costs::cost_opts(&act.cost) };
        self.hand_tapped_mana(player, &exclude, &choices.tap_to_pay, mana, &mut opts).ok()
    }

    /// 付费环节里还能再亲手横一个来抵费的永久物（水弯的神器与生物）：横了也合法的那些。
    pub fn activation_tap_to_pay_candidates(&self, player: PlayerId, source: ObjectId, index: usize, choices: &Choices) -> Vec<ObjectId> {
        let Some(act) = self.activated_of(source).into_iter().nth(index) else { return Vec::new() };
        let act = self.concrete_activated(act, source, player, choices.x, &choices.targets);
        let picks = crate::casting::costs::picks_from_choices(&act.cost.parts, choices).unwrap_or_default();
        let (exclude, _) = self.activation_exclude(source, &act, &picks);
        let mut opts = crate::casting::costs::PayOpts { activation: Some((source, index)), phyrexian_life: choices.phyrexian_life, pool_only: choices.pool_picks.clone(), ..crate::casting::variable_costs::cost_opts(&act.cost) };
        let mut mana = self.activation_due(player, source, &act, choices);
        if !choices.tap_to_pay.is_empty() {
            let Ok(m) = self.hand_tapped_mana(player, &exclude, &choices.tap_to_pay, mana, &mut opts) else { return Vec::new() };
            mana = m;
        }
        if !opts.convoke && !opts.improvise && opts.waterbend == 0 {
            return Vec::new();
        }
        self.battlefield
            .iter()
            .copied()
            .filter(|&id| !exclude.contains(&id) && !choices.tap_to_pay.contains(&id) && self.obj(id).controller == player && !self.obj(id).tapped)
            .filter(|&id| {
                let c = self.chars(id);
                c.is(crate::card::CardType::Creature) || c.is(crate::card::CardType::Artifact)
            })
            .filter(|&id| {
                let mut o2 = opts.clone();
                self.hand_tapped_mana(player, &exclude, &[id], mana.clone(), &mut o2).is_ok()
            })
            .collect()
    }

    pub(crate) fn activation_due(&self, player: PlayerId, source: ObjectId, act: &Activated, choices: &Choices) -> ManaCost {
        self.tail_activation_mana(source, act, &choices.targets, self.activation_mana(player, source, act, choices))
    }

    /// 「费用里这种颜色的每个符号可以改付 2 点生命」（克里克）：咒语、起动式异能、结算中途付的费用都算，当作菲瑞克西亚符号。
    pub(crate) fn life_for_colors(&self, player: PlayerId, mana: &mut ManaCost) {
        for k in self.player_keywords(player) {
            if let crate::card::Keyword::PayLifeFor(c) = k {
                let n = std::mem::take(&mut mana.colored[c.index()]);
                mana.shards.extend((0..n).map(|_| crate::mana::Shard::Phyrexian(c)));
            }
        }
    }

    fn activation_mana_base(&self, player: PlayerId, source: ObjectId, act: &Activated, choices: &Choices) -> ManaCost {
        // 「付 {0} 而不付……费用」（crate::casting::cost_change）
        if self.ability_mana_free(player, source, act, choices) {
            return ManaCost::default();
        }
        let mut mana = act.cost.mana.with_x(choices.x);
        // 「付它的法术力费用」：这笔费用里挑出来放逐的那张牌的
        if act.cost.parts.contains(&crate::card::CostPart::More(crate::card::cost::parts::MorePart::PickedManaCost)) {
            let picks = crate::casting::costs::picks_from_choices(&act.cost.parts, choices).unwrap_or_default();
            let exiled = act.cost.parts.iter().filter(|p| crate::casting::costs::pick_spec(p).is_some()).zip(&picks).find(|(p, _)| matches!(p, crate::card::CostPart::ExileFromGrave { .. })).and_then(|(_, pick)| pick.first().copied());
            if let Some(c) = exiled {
                mana = mana.plus(&self.obj(c).def.mana_cost.with_x(0));
            }
        }
        // 「如同任意颜色的法术力一般使用」（crate::statics）
        let gained = self.chars(source).gained_from.iter().find(|(a, ..)| a == act).map(|(_, s, _)| *s);
        if let Some(any_type) = self.stx_mana_convert(player, source, false, gained) {
            crate::statics::stx_any_mana(&mut mana, any_type);
        }
        self.stx_color_convert(player, source, false, gained, &mut mana);
        let (delta, floor) = self.ability_cost_delta(player, source, act, choices);
        if delta >= 0 {
            return ManaCost { generic: mana.generic + delta as u32, ..mana };
        }
        // 「最少还要付一点」：减到总量不低于下限为止
        let room = mana.mana_value().saturating_sub(floor);
        mana.reduce_generic(((-delta) as u32).min(room))
    }
}
