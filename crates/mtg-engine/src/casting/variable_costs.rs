//! 费用这一块的长尾在规则层的做法：数量到付费时才定的项（落成具体数量）、宣告 X 的起动式异能列几个 X，
//! 以及主表之外的费用项（凋零、注视、从任意坟场放逐、移去任意指示物、放回牌库……）的挑牌与支付。
//! 编译层见 card/cost/parts.rs。

use crate::card::cost::parts::MorePart;
use crate::card::{Activated, Amount, CounterKind, Cost, CostPart};
use crate::casting::costs::PickSpec;
use crate::decision::{Choices, Purpose};
use crate::ids::{ObjectId, PlayerId};
use crate::pipeline::MoveOpts;
use crate::state::{Game, TriggerCtx, Zone};

/// 挑牌项的长尾挑法。
#[derive(Clone, Debug, Default)]
pub(crate) struct PickMore {
    /// 从所有牌手的这个区里挑（任意坟场、任意放逐区、任意永久物）
    pub any_owner: bool,
    /// 只挑已横置的
    pub tapped: bool,
    /// 战场之外也可以从手里挑（注视）
    pub also_hand: bool,
    /// 挑的牌都得出自同一位牌手的区
    pub same_owner: bool,
    /// 移去指示物：候选身上要有这种（None＝任意）指示物；张数 1..=n，指示物合计至少 n
    pub counters: Option<Option<CounterKind>>,
    /// 觅食：你坟场里的三张牌，或你的一个食物
    pub forage: bool,
    /// 任意张数、合计至少这么多（按什么加）
    pub total: Option<(crate::card::cost::parts::TotalStat, u32)>,
    /// 合计要正好等于宣告的 X（不是「至少」）
    pub total_exact: bool,
    /// 战场之外也从你放逐区里挑（暂停的牌、跃迁的牌）
    pub also_exile: bool,
    /// 往挑的牌上放这种指示物：放不上的（「指示物不能放在……上」，肃然致哀）不能挑，这笔费用就付不了（118.3）
    pub put: Option<CounterKind>,
}

/// 费用里有没有要宣告的 X（法术力里的 X、忠诚 −X、数量是 X 的项）。
pub(crate) fn announces_x(cost: &Cost) -> bool {
    cost.mana.x > 0 || cost.parts.iter().any(|p| matches!(p, CostPart::SubCounterX { .. } | CostPart::MinX(_) | CostPart::Scaled { n: Some(Amount::X), .. }))
}

/// 主表之外的挑牌项。
pub(crate) fn more_pick_spec(m: &MorePart) -> Option<PickSpec> {
    let spec = |zone: Zone, n: u32, valid: &crate::card::ValidExpr, purpose: Purpose, more: PickMore| PickSpec {
        zone,
        n: n as usize,
        valid: valid.clone(),
        purpose,
        untapped: false,
        evidence: false,
        also_graveyard: false,
        more,
        x: None,
    };
    Some(match m {
        MorePart::PutCounter { valid, kind, .. } => spec(Zone::Battlefield, 1, valid, Purpose::CostCounter, PickMore { any_owner: true, put: Some(kind.clone()), ..PickMore::default() }),
        MorePart::ExileAnyGrave { n, valid, same } => spec(Zone::Graveyard, *n, valid, Purpose::CostExile, PickMore { any_owner: true, same_owner: *same, ..PickMore::default() }),
        MorePart::RevealFromExile { n, valid } => spec(Zone::Exile, *n, valid, Purpose::CostReveal, PickMore::default()),
        MorePart::ExiledToGrave { n, valid } => spec(Zone::Exile, *n, valid, Purpose::CostMove, PickMore { any_owner: true, ..PickMore::default() }),
        MorePart::Behold { n, valid, exile } => spec(Zone::Battlefield, *n, valid, if *exile { Purpose::CostExile } else { Purpose::CostReveal }, PickMore { also_hand: true, ..PickMore::default() }),
        MorePart::RemoveAnyCounter { n, kind, valid } => spec(Zone::Battlefield, *n, valid, Purpose::CostCounter, PickMore { counters: Some(kind.clone()), ..PickMore::default() }),
        MorePart::ToLibrary { n, from, valid, same, .. } => spec(*from, *n, valid, Purpose::CostMove, PickMore { same_owner: *same, any_owner: *same, ..PickMore::default() }),
        MorePart::UntapType { n, valid } => spec(Zone::Battlefield, *n, valid, Purpose::CostUntap, PickMore { any_owner: true, tapped: true, ..PickMore::default() }),
        MorePart::Forage => spec(Zone::Graveyard, 3, &crate::card::ValidExpr::parse("Card").expect("固定写法"), Purpose::CostExile, PickMore { forage: true, ..PickMore::default() }),
        MorePart::OpponentGainsLife(_) | MorePart::OthersGainLife(_) | MorePart::YouGetCounters { .. } | MorePart::Waterbend(_) | MorePart::Waterbent(_) | MorePart::CardManaCost | MorePart::ReduceGeneric(_) | MorePart::RaiseGeneric(_) | MorePart::TapCreatures | MorePart::OnlyChosenColor | MorePart::UnattachHost(_) | MorePart::UnattachSelf | MorePart::CardManaValue => {
            return None
        }
        MorePart::DrawBy { .. } | MorePart::PlayerDraws { .. } | MorePart::FlipCoin(_) | MorePart::AddMana { .. } | MorePart::HalfLife | MorePart::CounterOnTarget { .. } | MorePart::CounterOn { .. } => return None,
        MorePart::ManaCostOf { .. } | MorePart::ManaTimes { .. } | MorePart::WaterbendCardValue | MorePart::ExileSelfFromStack | MorePart::SubCounterHost { .. } | MorePart::RevealChosen { .. } | MorePart::ChooseCreatureType => return None,
        MorePart::AnnounceCreatureType | MorePart::RollDice { .. } | MorePart::PickedManaCost => return None,
        MorePart::Unattach { valid } => spec(Zone::Battlefield, 1, valid, Purpose::CostUnattach, PickMore { any_owner: true, ..PickMore::default() }),
        MorePart::ChooseCard { valid } => spec(Zone::Battlefield, 1, valid, Purpose::CostChoose, PickMore { also_exile: true, ..PickMore::default() }),
        MorePart::RemoveCounterAnywhere { n, kind, valid } => spec(Zone::Battlefield, *n, valid, Purpose::CostCounter, PickMore { counters: Some(Some(kind.clone())), also_exile: true, ..PickMore::default() }),
        MorePart::ExileFromStack { n, valid } => spec(Zone::Stack, *n, valid, Purpose::CostExile, PickMore::default()),
        MorePart::Total { tap, valid, stat, min, from, exact_x } => {
            let zone = if *tap { Zone::Battlefield } else { *from };
            let purpose = if *tap { Purpose::CostTap } else { Purpose::CostExile };
            PickSpec { untapped: *tap, ..spec(zone, (*min).max(1), valid, purpose, PickMore { total: Some((*stat, *min)), total_exact: *exact_x, ..PickMore::default() }) }
        }
        MorePart::GainControl { n, valid } => spec(Zone::Battlefield, *n, valid, Purpose::CostGainControl, PickMore { any_owner: true, ..PickMore::default() }),
    })
}

impl Game {
    /// 把费用里数量待定的项落成具体数量（`x` 是宣告的 X；数量用到触发信息的，`ctx` 是那次触发）。
    pub(crate) fn concrete_cost(&self, cost: &Cost, source: ObjectId, player: PlayerId, x: u32, ctx: &TriggerCtx) -> Cost {
        self.concrete_cost_as(cost, source, player, player, x, ctx)
    }

    /// 同 `concrete_cost`，但费用里的数量（SVar）按 `you` 的视角算：结算中途「除非某牌手付……」的费用是这张牌的，
    /// 里面的「你」是异能的操控者，不是付费的人（野心宫廷：你不是君主时对手只弃一张，哪怕对手是君主）。
    /// 付费者自己的东西（全部牺牲、一半生命）仍按 `player` 算。
    pub(crate) fn concrete_cost_as(&self, cost: &Cost, source: ObjectId, player: PlayerId, you: PlayerId, x: u32, ctx: &TriggerCtx) -> Cost {
        if !cost.parts.iter().any(|p| matches!(p, CostPart::Scaled { .. } | CostPart::SubCounterX { .. } | CostPart::More(MorePart::Waterbend(_) | MorePart::CardManaCost | MorePart::CardManaValue | MorePart::ReduceGeneric(_) | MorePart::RaiseGeneric(_) | MorePart::OnlyChosenColor | MorePart::HalfLife | MorePart::ManaCostOf { .. } | MorePart::ManaTimes { .. } | MorePart::WaterbendCardValue | MorePart::SubCounterHost { n: None, .. }))) {
            return cost.clone();
        }
        let mut out = Cost { parts: vec![], ..cost.clone() };
        for p in &cost.parts {
            match p {
                CostPart::SubCounterX { kind } => {
                    out.parts.push(CostPart::SubCounter { n: x, kind: kind.clone() });
                }
                CostPart::Scaled { base, n } => {
                    let k = match n {
                        Some(a) => self.eval_amount(a, source, you, x, ctx).max(0) as u32,
                        None => self.all_count(base, source, player),
                    };
                    if k > 0 {
                        out.parts.extend(Cost { parts: vec![(**base).clone()], ..Cost::default() }.times(k).parts);
                    }
                }
                _ => out.parts.push(p.clone()),
            }
        }
        // 「等于它的法术力费用」：换成来源（这张牌）的法术力费用
        let n_card = out.parts.iter().filter(|p| matches!(p, CostPart::More(MorePart::CardManaCost))).count();
        out.parts.retain(|p| !matches!(p, CostPart::More(MorePart::CardManaCost)));
        for _ in 0..n_card {
            out.mana = out.mana.plus(&self.obj(source).def.mana_cost.with_x(0));
        }
        // 「点名的那张牌的法术力费用」「这笔法术力付若干次」「水弯 {它的法术力值}」落成法术力
        let mut kept = Vec::new();
        for p in std::mem::take(&mut out.parts) {
            match &p {
                CostPart::More(MorePart::ManaCostOf { who, less }) => {
                    let of = self.who_at(who, source, you, x, ctx).into_iter().find_map(|t| if let crate::state::Target::Object(o) = t { Some(o) } else { None });
                    if let Some(o) = of {
                        out.mana = out.mana.plus(&self.obj(o).def.mana_cost.with_x(0).reduce_generic(*less));
                    }
                }
                CostPart::More(MorePart::ManaTimes { mana, times }) => {
                    for _ in 0..self.eval_amount(times, source, you, x, ctx).max(0) {
                        out.mana = out.mana.plus(mana);
                    }
                }
                CostPart::More(MorePart::WaterbendCardValue) => kept.push(CostPart::More(MorePart::Waterbend(self.mana_value_of(source)))),
                // 「移去全部」落成此刻的数
                CostPart::More(MorePart::SubCounterHost { n: None, kind, name }) => {
                    let have = self.unattach_host(source, name).map_or(0, |h| self.obj(h).counters.get(kind).copied().unwrap_or(0).max(0) as u32);
                    kept.push(CostPart::More(MorePart::SubCounterHost { n: Some(have), kind: kind.clone(), name: name.clone() }));
                }
                _ => kept.push(p),
            }
        }
        out.parts = kept;
        // 「一半生命，向上取整」按付费者此刻的生命
        for p in &mut out.parts {
            if matches!(p, CostPart::More(MorePart::HalfLife)) {
                *p = CostPart::PayLife(((self.player(player).life.max(0) + 1) / 2) as u32);
            }
        }
        // 「X 是它的法术力值」
        let n_value = out.parts.iter().filter(|p| matches!(p, CostPart::More(MorePart::CardManaValue))).count() as u32;
        out.parts.retain(|p| !matches!(p, CostPart::More(MorePart::CardManaValue)));
        out.mana.generic += n_value * self.mana_value_of(source);
        // 「少付 {N}」
        let reduce: u32 = out.parts.iter().map(|p| if let CostPart::More(MorePart::ReduceGeneric(a)) = p { self.eval_amount(a, source, you, x, ctx).max(0) as u32 } else { 0 }).sum();
        out.parts.retain(|p| !matches!(p, CostPart::More(MorePart::ReduceGeneric(_))));
        out.mana = out.mana.reduce_generic(reduce);
        // 「多付 {N}」
        let raise: u32 = out.parts.iter().map(|p| if let CostPart::More(MorePart::RaiseGeneric(a)) = p { self.eval_amount(a, source, you, x, ctx).max(0) as u32 } else { 0 }).sum();
        out.parts.retain(|p| !matches!(p, CostPart::More(MorePart::RaiseGeneric(_))));
        out.mana.generic += raise;
        // 「只能用选定颜色的法术力付」：通用部分换成那种颜色（还没选颜色就付不了）
        if out.parts.contains(&CostPart::More(MorePart::OnlyChosenColor)) {
            out.parts.retain(|p| *p != CostPart::More(MorePart::OnlyChosenColor));
            match self.memory(source).and_then(|m| m.chosen_colors.first().copied()) {
                Some(c) => {
                    out.mana.colored[c.index()] += out.mana.generic;
                    out.mana.generic = 0;
                }
                None => out.mana.generic += 1000,
            }
        }
        // 水弯并进通用法术力，留个记号给付法术力时用
        for p in &mut out.parts {
            if let CostPart::More(MorePart::Waterbend(n)) = p {
                out.mana.generic += *n;
                *p = CostPart::More(MorePart::Waterbent(*n));
            }
        }
        out
    }

    /// 起动式异能落成具体数量、加上费用改变另加的费用之后的样子（通用点数的增减在 activation_mana 里套）。
    /// `targets`：起动时选的目标（「按它指定为目标的生物有几种颜色少付」，龙火剑佩带）；还没选目标时给空。
    pub(crate) fn concrete_activated(&self, mut act: Activated, source: ObjectId, player: PlayerId, x: u32, targets: &[Vec<crate::state::Target>]) -> Activated {
        let ctx = if targets.is_empty() { TriggerCtx::default() } else { TriggerCtx { remembered: targets.iter().flatten().copied().collect(), ..TriggerCtx::for_cost(targets, None) } };
        act.cost = self.concrete_cost(&act.cost, source, player, x, &ctx);
        self.ability_extra_costs(player, source, &mut act);
        act
    }

    /// 「全部」是多少：挑牌的项是全部候选，自己身上的指示物是全部那种指示物。
    fn all_count(&self, base: &CostPart, source: ObjectId, player: PlayerId) -> u32 {
        match base {
            CostPart::SubCounter { kind, .. } => self.obj(source).counters.get(kind).copied().unwrap_or(0).max(0) as u32,
            other => match crate::casting::costs::pick_spec(other) {
                Some(spec) => self.pick_candidates(player, source, &spec).len() as u32,
                None => 0,
            },
        }
    }

    /// 宣告 X 的起动式异能：列几个付得起的 X（法术力里的 X、数量是 X 的项）。
    /// 忠诚 −X 与 X 有下限的另有列法；没有要宣告的 X 返回 None。
    pub(crate) fn cost_x_bases(&self, player: PlayerId, source: ObjectId, index: usize, act: &Activated) -> Option<Vec<Choices>> {
        let scaled_x = act.cost.parts.iter().any(|p| matches!(p, CostPart::Scaled { n: Some(Amount::X), .. }));
        if !scaled_x || act.cost.parts.iter().any(|p| matches!(p, CostPart::SubCounterX { .. } | CostPart::MinX(_))) {
            return None;
        }
        let mut out = Vec::new();
        for x in 0..=20u32 {
            let cost = self.concrete_cost(&act.cost, source, player, x, &TriggerCtx::default());
            let picks_ok = cost.parts.iter().filter_map(crate::casting::costs::pick_spec).all(|s| self.pick_affordable(player, source, &s));
            let simple = Cost { parts: cost.parts.iter().filter(|p| crate::casting::costs::pick_spec(p).is_none()).cloned().collect(), tap: false, untap: false, ..cost.clone() };
            if !picks_ok || !self.can_pay_parts(player, source, &simple, &[], x) || self.plan_payment_opts(player, &cost.mana.with_x(x), &self.activation_exclude(source, act, &[]).0, &activation_opts(source, index, &cost)).is_none() {
                break;
            }
            out.push(Choices { x, ..Choices::default() });
            if out.len() >= 6 {
                break;
            }
        }
        Some(out)
    }

    /// 长尾挑牌项的候选池；不是长尾的返回 None。
    pub(crate) fn more_pick_pool(&self, player: PlayerId, spec: &PickSpec) -> Option<Vec<ObjectId>> {
        let m = &spec.more;
        if m.forage {
            let mut pool: Vec<ObjectId> = self.player(player).graveyard.clone();
            pool.extend(self.permanents_of(player).into_iter().filter(|&id| self.chars(id).types.has_subtype("Food")));
            return Some(pool);
        }
        if !m.any_owner && !m.also_hand && !m.also_exile && !m.same_owner && m.counters.is_none() && !m.tapped && spec.zone != Zone::Exile && spec.zone != Zone::Stack {
            return None;
        }
        // 堆叠上你操控的咒语（是牌的；复制品不是牌，放逐不了）
        if spec.zone == Zone::Stack {
            return Some(self.stack.iter().filter(|s| s.controller == player).filter_map(|s| s.card).collect());
        }
        let owners: Vec<PlayerId> = if m.any_owner { self.players.iter().map(|p| p.id).collect() } else { vec![player] };
        let mut pool: Vec<ObjectId> = Vec::new();
        for p in owners {
            let pl = self.player(p);
            match spec.zone {
                Zone::Battlefield => pool.extend(self.permanents_of(p)),
                Zone::Graveyard => pool.extend(pl.graveyard.iter().copied()),
                Zone::Exile => pool.extend(pl.exile.iter().copied()),
                Zone::Hand => pool.extend(pl.hand.iter().copied()),
                _ => {}
            }
        }
        if m.also_hand {
            pool.extend(self.player(player).hand.iter().copied());
        }
        if m.also_exile {
            pool.extend(self.player(player).exile.iter().copied());
        }
        Some(pool)
    }

    /// 长尾挑牌项：这张候选合不合条件。
    pub(crate) fn more_pick_ok(&self, spec: &PickSpec, id: ObjectId, source: ObjectId, player: PlayerId) -> bool {
        let o = self.obj(id);
        if id == source && o.zone != Zone::Battlefield && !spec.valid.is_self_only() && !self.paying_mid_resolution(source) {
            return false;
        }
        if spec.more.tapped && !o.tapped || spec.untapped && o.tapped {
            return false;
        }
        if spec.more.put.as_ref().is_some_and(|k| self.stx_cant_put_counter(id, k)) {
            return false;
        }
        if let Some(kind) = &spec.more.counters {
            if self.counters_for_cost(id, kind) == 0 {
                return false;
            }
        }
        // 筛选里的 X（「卸下一件法术力值为 X 的武具」）按宣告的 X 算
        self.card_matches_x(&spec.valid, id, source, player, spec.x)
    }

    pub(crate) fn counters_for_cost(&self, id: ObjectId, kind: &Option<CounterKind>) -> u32 {
        let c = &self.obj(id).counters;
        match kind {
            Some(k) => c.get(k).copied().unwrap_or(0).max(0) as u32,
            None => c.values().map(|&n| n.max(0) as u32).sum(),
        }
    }

    /// 张数不定的挑牌项（移去指示物：挑 1..=n 个永久物，合计至少 n 个）。
    pub(crate) fn is_var_pick(&self, spec: &PickSpec) -> bool {
        spec.more.counters.is_some() || spec.more.forage || spec.more.total.is_some()
    }

    /// 「合计」里这张牌算几。
    fn total_of(&self, id: ObjectId, stat: crate::card::cost::parts::TotalStat) -> u32 {
        use crate::card::cost::parts::TotalStat;
        match stat {
            TotalStat::ManaValue => self.mana_value_of(id),
            TotalStat::Power => self.chars(id).power.unwrap_or(0).max(0) as u32,
            TotalStat::Symbols(c) => {
                let m = &self.obj(id).def.mana_cost;
                m.colored[c.index()] + m.shards.iter().filter(|s| s.colors().contains(&c)).count() as u32
            }
            TotalStat::CardTypes => self.chars(id).types.types.len() as u32,
        }
    }

    /// 这一组牌的「合计」（界面报进度也用它）：类别数是合起来去重，其余逐张相加。
    pub fn cost_total(&self, pick: &[ObjectId], stat: crate::card::cost::parts::TotalStat) -> u32 {
        if stat == crate::card::cost::parts::TotalStat::CardTypes {
            let mut all: Vec<crate::card::CardType> = pick.iter().flat_map(|&c| self.chars(c).types.types.clone()).collect();
            all.sort();
            all.dedup();
            return all.len() as u32;
        }
        pick.iter().map(|&c| self.total_of(c, stat)).sum()
    }

    /// 张数不定的挑牌项的一种挑法（不是这种返回 None）。
    pub(crate) fn var_pick(&self, spec: &PickSpec, opts: &[ObjectId]) -> Option<Option<Vec<ObjectId>>> {
        // 合计正好等于 X：挑张数最少的一组
        if let (Some((stat, _)), true) = (spec.more.total, spec.more.total_exact) {
            let want = spec.x.unwrap_or(0);
            let values: Vec<u32> = opts.iter().map(|&c| self.total_of(c, stat)).collect();
            return Some(fewest_summing_to(&values, want).map(|ix| ix.into_iter().map(|i| opts[i]).collect()));
        }
        // 凑够类别数：每次挑添类别最多的；一样多取排在前面的（坟场牌已是留着最不值钱的在前）
        if let Some((stat @ crate::card::cost::parts::TotalStat::CardTypes, min)) = spec.more.total {
            let mut out: Vec<ObjectId> = Vec::new();
            let mut have = 0;
            while have < min {
                let best = opts.iter().copied().filter(|c| !out.contains(c)).map(|c| {
                    let mut with = out.clone();
                    with.push(c);
                    (self.cost_total(&with, stat), c)
                });
                // max_by_key 同分取最后一个，所以比较时把先后反过来
                let best = best.enumerate().max_by_key(|&(i, (n, _))| (n, std::cmp::Reverse(i))).map(|(_, b)| b);
                match best {
                    Some((n, c)) if n > have => {
                        have = n;
                        out.push(c);
                    }
                    _ => return Some(None),
                }
            }
            return Some(Some(out));
        }
        // 合计够数：先挑大的
        if let Some((stat, min)) = spec.more.total {
            let mut sorted = opts.to_vec();
            sorted.sort_by_key(|&c| std::cmp::Reverse(self.total_of(c, stat)));
            let mut sum = 0;
            let mut out = Vec::new();
            for c in sorted {
                if sum >= min {
                    break;
                }
                sum += self.total_of(c, stat);
                out.push(c);
            }
            return Some((sum >= min && !out.is_empty()).then_some(out));
        }
        if spec.more.forage {
            // 优先放逐坟场的牌，不够才牺牲食物
            let (grave, food): (Vec<ObjectId>, Vec<ObjectId>) = opts.iter().partition(|&&c| self.obj(c).zone == Zone::Graveyard);
            return Some(if grave.len() >= 3 { Some(grave[..3].to_vec()) } else { food.first().map(|&f| vec![f]) });
        }
        let kind = spec.more.counters.as_ref()?;
        let mut out = Vec::new();
        let mut sum = 0u32;
        for &c in opts {
            if sum as usize >= spec.n {
                break;
            }
            sum += self.counters_for_cost(c, kind);
            out.push(c);
        }
        Some((sum as usize >= spec.n).then_some(out))
    }

    /// 张数不定的挑牌项挑得合不合规（不是这种返回 None）。
    pub(crate) fn var_pick_ok(&self, spec: &PickSpec, pick: &[ObjectId]) -> Option<bool> {
        if let Some((stat, min)) = spec.more.total {
            let sum = self.cost_total(pick, stat);
            if spec.more.total_exact {
                return Some(!pick.is_empty() && sum == spec.x.unwrap_or(0));
            }
            return Some(!pick.is_empty() && sum >= min);
        }
        if spec.more.forage {
            let grave = pick.iter().all(|&c| self.obj(c).zone == Zone::Graveyard);
            let food = pick.len() == 1 && self.obj(pick[0]).zone == Zone::Battlefield;
            return Some((grave && pick.len() == 3) || food);
        }
        let kind = spec.more.counters.as_ref()?;
        let sum: u32 = pick.iter().map(|&c| self.counters_for_cost(c, kind)).sum();
        Some(!pick.is_empty() && pick.len() <= spec.n && sum as usize >= spec.n)
    }

    /// 「让某人抓牌」的费用按这次结算落定：抓牌的就是付费者时是普通的抓牌。
    pub(crate) fn resolve_draw_by(&self, mut cost: Cost, payer: PlayerId, item: &crate::state::StackItem) -> Cost {
        for part in &mut cost.parts {
            if let CostPart::More(MorePart::DrawBy { n, who }) = part {
                let n = *n;
                *part = match self.who_players(who, item).first() {
                    Some(&p) if p != payer => CostPart::More(MorePart::PlayerDraws { n, player: p }),
                    _ => CostPart::Draw(n),
                };
            } else if let CostPart::More(MorePart::CounterOnTarget { n, kind, who }) = part {
                // 目标不在了就留着不落定：没落定的付不起
                if let Some(target) = self.who_objects(who, item).into_iter().find(|&t| self.is_on_battlefield(t)) {
                    *part = CostPart::More(MorePart::CounterOn { n: *n, kind: kind.clone(), target });
                }
            }
        }
        cost
    }

    /// 赋予 `source` 这条异能、要作费用解下的那件装备：装备在它身上的、名字对得上的那件。
    fn unattach_host(&self, source: ObjectId, name: &str) -> Option<ObjectId> {
        let on: Vec<ObjectId> = self.battlefield.iter().copied().filter(|&e| e != source && self.obj(e).attached_to == Some(source)).collect();
        on.iter().copied().find(|&e| self.chars(e).name == name).or_else(|| on.first().copied())
    }

    /// 长尾挑牌项对整组的限制（都出自同一个坟场……）。
    pub(crate) fn more_set_ok(&self, spec: &PickSpec, set: &[ObjectId]) -> bool {
        !spec.more.same_owner || set.windows(2).all(|w| self.obj(w[0]).owner == self.obj(w[1]).owner)
    }

    /// 不挑牌的长尾项付不付得起。
    pub(crate) fn can_pay_more(&self, player: PlayerId, source: ObjectId, m: &MorePart) -> bool {
        match m {
            MorePart::UnattachHost(name) => self.unattach_host(source, name).is_some(),
            // 抓牌、掷硬币、加法术力总付得起（抓空了由状态动作判负）
            MorePart::PlayerDraws { .. } | MorePart::FlipCoin(_) | MorePart::AddMana { .. } | MorePart::ChooseCreatureType => true,
            MorePart::ExileSelfFromStack => self.obj(source).zone == Zone::Stack,
            MorePart::RevealChosen { player } => self.memory(source).is_some_and(|m| if *player { m.chosen_player.is_some() } else { !m.chosen_types.is_empty() }),
            MorePart::SubCounterHost { n, kind, name } => self.unattach_host(source, name).is_some_and(|h| n.map_or(true, |n| self.obj(h).counters.get(kind).copied().unwrap_or(0) >= n as i32)),
            MorePart::CounterOn { target, kind, .. } => self.is_on_battlefield(*target) && !self.stx_cant_put_counter(*target, kind),
            MorePart::UnattachSelf => self.is_on_battlefield(source) && self.obj(source).attached_to.is_some(),
            MorePart::OpponentGainsLife(_) => self.opponents(player).iter().any(|&o| !self.player(o).lost),
            // 宣告类别只是记下，掷骰总付得起
            MorePart::AnnounceCreatureType | MorePart::RollDice { .. } | MorePart::PickedManaCost => true,
            MorePart::YouGetCounters { kind, .. } => !self.stx_cant_put_player_counter(player, kind),
            MorePart::Waterbent(_) | MorePart::OthersGainLife(_) => true,
            // 「每点法术力都可以改为横置一个生物」只是多一种付法，付不付得起看法术力那边（cost_opts）。
            // 原来落到下面的 false：家传史诗这类整条异能永远起动不了
            MorePart::TapCreatures => true,
            _ => false,
        }
    }

    /// 施放者定的「从哪只移哪种几个」合不合这项费用：合计正好 n、只从挑的永久物上移、种类合要求、身上够数。
    pub(crate) fn counter_takes_fit(&self, takes: &[crate::decision::CounterTake], n: u32, kind: Option<&CounterKind>, pick: &[ObjectId]) -> bool {
        if takes.is_empty() || takes.iter().map(|t| t.n).sum::<u32>() != n || takes.iter().any(|t| t.n == 0 || !pick.contains(&t.card) || kind.is_some_and(|k| *k != t.kind)) {
            return false;
        }
        // 同一只同一种分几笔写的合起来算
        takes.iter().all(|t| {
            let want: u32 = takes.iter().filter(|u| u.card == t.card && u.kind == t.kind).map(|u| u.n).sum();
            self.obj(t.card).counters.get(&t.kind).copied().unwrap_or(0) >= want as i32
        })
    }

    /// 作为费用放逐的牌也算「随它放逐」（406.6）：结算时「那些放逐的牌」要找得到（泽莫男爵的炫威）。
    fn exile_for_cost(&mut self, c: ObjectId, source: ObjectId) {
        if let Some(new) = self.move_object(c, Zone::Exile, MoveOpts::default()) {
            self.track.exiled_with.insert(new, self.effect_host(source));
        }
    }

    /// 付一项长尾费用；`pick` 是这一项挑的牌。
    pub(crate) fn pay_more(&mut self, player: PlayerId, source: ObjectId, m: &MorePart, pick: &[ObjectId]) {
        match m {
            MorePart::PutCounter { n, kind, .. } => {
                for &c in pick {
                    self.add_counters(c, kind.clone(), *n as i32);
                }
            }
            MorePart::ExileAnyGrave { .. } => {
                for &c in pick {
                    self.exile_for_cost(c, source);
                }
            }
            MorePart::RevealFromExile { .. } => {
                self.memory_mut(source).paid_beheld = pick.to_vec();
                if !pick.is_empty() {
                    self.emit(crate::events::Event::Revealed { player, cards: pick.to_vec() });
                }
            }
            MorePart::ExiledToGrave { .. } => {
                for &c in pick {
                    self.move_object(c, Zone::Graveyard, MoveOpts::default());
                }
            }
            MorePart::Behold { exile, .. } => {
                // 注视只是指认或展示；带放逐的才动牌。从手里挑的那张要亮给所有人看（701.16a）
                let shown: Vec<ObjectId> = pick.iter().copied().filter(|&c| self.obj(c).zone == Zone::Hand).collect();
                if !*exile {
                    self.memory_mut(source).paid_beheld = pick.to_vec();
                }
                if !*exile && !shown.is_empty() {
                    self.emit(crate::events::Event::Revealed { player, cards: shown });
                }
                if *exile {
                    for &c in pick {
                        self.exile_for_cost(c, source);
                    }
                }
            }
            MorePart::RemoveCounterAnywhere { n, kind, .. } => {
                // 从挑的依次移，移够为止
                let mut left = *n as i32;
                for &c in pick {
                    let k = self.obj(c).counters.get(kind).copied().unwrap_or(0).min(left);
                    if k > 0 {
                        self.remove_counters(c, kind.clone(), k);
                        left -= k;
                    }
                }
            }
            MorePart::RemoveAnyCounter { n, kind, .. } => {
                // 施放者逐只点生物时已经定好从哪只移哪种几个（Choices::counter_takes）：对得上就照办
                let takes = std::mem::take(&mut self.counter_takes);
                if self.counter_takes_fit(&takes, *n, kind.as_ref(), pick) {
                    for t in takes {
                        self.remove_counters(t.card, t.kind, t.n as i32);
                    }
                    return;
                }
                // 一个一个移：从哪个永久物、移哪种由付费者定（只有一种可能就不问，事件中途提问）
                for _ in 0..*n {
                    let has = |g: &Game, c: ObjectId| match kind {
                        Some(k) => g.obj(c).counters.get(k).copied().unwrap_or(0) > 0,
                        None => g.obj(c).counters.values().any(|&v| v > 0),
                    };
                    let avail: Vec<ObjectId> = pick.iter().copied().filter(|&c| has(self, c)).collect();
                    let Some(&first) = avail.first() else { break };
                    let c = if avail.len() == 1 {
                        first
                    } else {
                        let d = crate::decision::Decision::PickCards { player, source: Some(source), purpose: crate::decision::Purpose::PayCost, options: avail.clone(), min: 1, max: 1 };
                        match self.mid_ask(d) {
                            Some(crate::decision::Action::PickCards { cards }) => cards.first().copied().filter(|c| avail.contains(c)).unwrap_or(first),
                            _ => first,
                        }
                    };
                    let k = match kind {
                        Some(k) => k.clone(),
                        None => {
                            let mut kinds: Vec<crate::card::CounterKind> = self.obj(c).counters.iter().filter(|(_, &v)| v > 0).map(|(k, _)| k.clone()).collect();
                            kinds.sort();
                            if kinds.len() == 1 {
                                kinds.remove(0)
                            } else {
                                let options = kinds.iter().cloned().map(crate::decision::Opt::Counter).collect();
                                let d = crate::decision::Decision::PickOptions { player, source: Some(source), purpose: crate::decision::Purpose::CounterKind, options, min: 1, max: 1 };
                                match self.mid_ask(d) {
                                    Some(crate::decision::Action::PickOptions { picks }) => picks.first().and_then(|&i| kinds.get(i)).cloned().unwrap_or_else(|| kinds[0].clone()),
                                    _ => kinds[0].clone(),
                                }
                            }
                        }
                    };
                    self.remove_counters(c, k, 1);
                }
            }
            MorePart::ToLibrary { top, .. } => {
                for &c in pick {
                    self.move_object(c, Zone::Library, MoveOpts { bottom: !*top, ..MoveOpts::default() });
                }
            }
            MorePart::UntapType { .. } => {
                for &c in pick {
                    self.untap(c);
                }
            }
            MorePart::OpponentGainsLife(n) => {
                // 付费的人选哪位对手得到（多人局才问）
                let opps = self.opponents(player);
                if let Some(o) = self.mid_pick_player(player, Some(source), opps) {
                    self.gain_life(o, *n as i32);
                }
            }
            MorePart::YouGetCounters { n, kind } => self.add_player_counter(player, kind.clone(), *n as i32),
            MorePart::OthersGainLife(n) => {
                let others: Vec<PlayerId> = self.apnap().into_iter().filter(|&p| p != player && !self.player(p).lost).collect();
                for p in others {
                    self.gain_life(p, *n as i32);
                }
            }
            // 水弯的法术力（连同横置的神器、生物）已经随法术力付了；法术力费用已并进法术力
            MorePart::Waterbend(_) | MorePart::Waterbent(_) | MorePart::CardManaCost | MorePart::CardManaValue | MorePart::ReduceGeneric(_) | MorePart::RaiseGeneric(_) | MorePart::TapCreatures | MorePart::OnlyChosenColor => {}
            MorePart::ManaCostOf { .. } | MorePart::ManaTimes { .. } | MorePart::WaterbendCardValue => {}
            MorePart::ExileFromStack { .. } => {
                for &c in pick {
                    self.exile_for_cost(c, source);
                }
            }
            MorePart::ExileSelfFromStack => {
                self.move_object(source, Zone::Exile, MoveOpts::default());
            }
            // 秘密选的此刻公开（选择本来只在来源的记忆里、不进任何人的视图）
            MorePart::RevealChosen { player: by_player } => {
                let m = self.memory(source).cloned().unwrap_or_default();
                let (chosen_player, types) = if *by_player { (m.chosen_player, vec![]) } else { (None, m.chosen_types.clone()) };
                self.emit(crate::events::Event::ChoiceRevealed { player, source, chosen_player, types });
            }
            // 施放完、有人拿优先权之前问（和「进场时选」一样排着，crate::memory）
            // 施放时已宣告过（casting/announce.rs 的 AnyCreatureType）就不再问
            MorePart::ChooseCreatureType if self.memory(source).is_some_and(|m| !m.chosen_types.is_empty()) => {}
            MorePart::ChooseCreatureType => {
                let ab = crate::card::ability::compile("DB$ ChooseType | Defined$ You | Type$ Creature", &Default::default()).expect("固定写法");
                self.mem.pending_etb.push((source, player, std::sync::Arc::new(ab), TriggerCtx::default()));
            }
            MorePart::SubCounterHost { n, kind, name } => {
                if let (Some(h), Some(n)) = (self.unattach_host(source, name), n) {
                    self.remove_counters(h, kind.clone(), *n as i32);
                }
            }
            MorePart::Total { tap, .. } => {
                for &c in pick {
                    if *tap {
                        self.tap(c);
                    } else {
                        self.exile_for_cost(c, source);
                    }
                }
            }
            MorePart::UnattachHost(name) => {
                if let Some(h) = self.unattach_host(source, name) {
                    self.obj_mut(h).attached_to = None;
                    // 结算时「它」（OriginalHost）指解下来的这件：它已不再赋予这条异能
                    if let Some(top) = self.stack.last_mut().filter(|s| s.source == source && s.card.is_none()) {
                        top.ctx.cost_host = Some(h);
                    }
                }
            }
            MorePart::UnattachSelf => self.obj_mut(source).attached_to = None,
            MorePart::Unattach { .. } => {
                for &c in pick {
                    self.obj_mut(c).attached_to = None;
                }
            }
            // 选的牌记成「展示的」（付费记录里，crate::filter::players_defined）；宣告类别、法术力早已并进去
            MorePart::ChooseCard { .. } | MorePart::AnnounceCreatureType | MorePart::PickedManaCost => {}
            MorePart::RollDice { sides } => {
                // 掷骰优势（多掷几颗、留最大的）对当费用掷的骰也适用；去掉的也算掷过
                let adv = self.trx_dice_advantage(player);
                let mut rolls: Vec<i32> = (0..=adv).map(|_| self.dev_roll((*sides).max(1))).collect();
                rolls.sort_unstable();
                let r = rolls.pop().unwrap_or(1);
                for d in rolls {
                    self.emit(crate::events::Event::DiceRolled { player, sides: *sides as i32, result: d });
                }
                self.emit(crate::events::Event::DiceRolled { player, sides: *sides as i32, result: r });
                self.emit(crate::events::Event::DiceBatch { player, sides: *sides as i32, results: vec![r] });
                // 掷出的数就是这条异能的 X
                if let Some(top) = self.stack.last_mut().filter(|s| s.source == source && s.card.is_none()) {
                    top.x = r as u32;
                }
            }
            MorePart::PlayerDraws { n, player } => self.draw_cards(*player, *n as i32),
            MorePart::FlipCoin(n) => {
                for _ in 0..*n {
                    let won = self.rng.below(2) == 0;
                    self.emit(crate::events::Event::CoinFlipped { player, won, heads: won, call: None });
                }
            }
            MorePart::AddMana { n, color } => {
                self.add_mana(player, color.index(), *n, Some(source), crate::mana::ManaVia::Effect);
                self.emit(crate::events::Event::ManaAdded { player, colors: 1 << color.index() });
            }
            MorePart::GainControl { .. } => {
                // 永久得到操控权（没有期限）
                for &c in pick {
                    let timestamp = self.next_timestamp();
                    self.fx.control.push(crate::effects::objects::state::ControlFx { source: self.resolving_source(), timestamp, target: c, controller: player, until: vec![], check: None });
                }
                self.refresh();
            }
            MorePart::CounterOn { n, kind, target } => self.add_counters(*target, kind.clone(), *n as i32),
            // 结算中途的闸门里已落定成上面那几种；一半生命付费前已落成付生命
            MorePart::DrawBy { .. } | MorePart::CounterOnTarget { .. } | MorePart::HalfLife => {}
            MorePart::Forage => {
                for &c in pick {
                    if self.obj(c).zone == Zone::Battlefield {
                        self.sacrifice(c);
                    } else {
                        self.move_object(c, Zone::Exile, MoveOpts::default());
                    }
                }
                self.trx_mechanic(crate::card::trigger::modes::Mechanic::Foraged, player, None, 0);
            }
        }
        let _ = source;
    }
}
// ---------- 法术力池的长尾：到回合结束前不消失、只能用来施放某些咒语（记在池里每一点上，见 crate::mana） ----------

/// 费用、法术力这一块的局面状态。
#[derive(Clone, Debug, Default)]
pub struct CostState {
    /// 本回合起动过的法术力异能（来源, 第几条），起动一次记一次
    pub mana_uses: Vec<(ObjectId, usize)>,
    /// 整局起动过的法术力异能（用尽；换区后是新对象，自然重来）
    pub exhausted: Vec<(ObjectId, usize)>,
    /// 用带附带好处的法术力施放的咒语：(堆叠上的咒语, 法术力来源, 好处)
    pub riders: Vec<(ObjectId, ObjectId, crate::card::cost::parts::ManaRider)>,
    /// 正在付的进攻、阻挡的非法术力费用（crate::casting::combat_costs）
    pub combat: Option<crate::casting::combat_costs::CombatCostRun>,
    /// 起动了「几种各不相同的颜色」的法术力异能，正等他选颜色（crate::casting::mana_produce）
    pub(crate) mana_choice: Option<crate::casting::mana_produce::ManaChoice>,
    /// 宣告进攻／阻挡途中点的法术力异能要问颜色：问完接回战斗那一问
    pub(crate) resume_combat: Option<crate::decision::Decision>,
    /// 正在付累积维持（只能付累积维持的法术力这时才能用）
    pub(crate) paying_cumulative: bool,
    /// 起动法术力异能、正在挑付费用的牌（crate::casting::actions）
    pub(crate) mana_pick: Option<crate::casting::actions::ManaPick>,
}

impl Game {
    /// 加法术力（带附加规矩）：照常加进池，再把加进去的那部分记成不消失的或有用途限制的。
    pub(crate) fn exec_cost_more(&mut self, k: &crate::card::keyword::additions::KwEffect, item: &crate::state::StackItem, answer: Option<crate::decision::Action>) -> Result<Option<crate::decision::Decision>, crate::decision::EngineError> {
        use crate::card::keyword::additions::KwEffect;
        let KwEffect::ManaMore(m) = k else { return Ok(None) };
        let before = self.pool_snapshot();
        let node = crate::card::ability::Node { effect: m.effect.clone(), condition: None, optional: false };
        if let crate::resolve::NodeResult::Need(d) = self.exec_node(&node, item, answer)? {
            return Ok(Some(d));
        }
        self.pool_added_with_rules(before.clone(), m.restrict.as_ref(), m.persist);
        if let Some(perks) = &m.perks {
            for (p, from) in before {
                for u in self.player_mut(p).pool.units_mut().iter_mut().skip(from) {
                    u.perks = Some(perks.clone());
                }
            }
        }
        Ok(None)
    }

    /// 各牌手池里此刻有几点（之后加的都接在后面）。
    pub(crate) fn pool_snapshot(&self) -> Vec<(PlayerId, usize)> {
        self.players.iter().map(|p| (p.id, p.pool.total() as usize)).collect()
    }

    /// 有用途限制的法术力异能加的：加进来的那几点记上用途（这一步结束就没了）。
    pub(crate) fn pool_into_restricted(&mut self, before: Vec<(PlayerId, usize)>, v: &crate::card::ValidExpr) {
        self.pool_added_with_rules(before, Some(v), false);
    }

    /// 池里在 `before` 之后加进来的：记上用途、记成到回合结束前不消失。
    fn pool_added_with_rules(&mut self, before: Vec<(PlayerId, usize)>, restrict: Option<&crate::card::ValidExpr>, persist: bool) {
        let turn = self.turn;
        for (p, from) in before {
            for m in self.player_mut(p).pool.units_mut().iter_mut().skip(from) {
                if let Some(v) = restrict {
                    m.restrict = Some(Box::new(v.clone()));
                }
                if persist {
                    m.keep = crate::mana::ManaKeep::EndOfTurn(turn);
                }
            }
        }
    }

    pub(crate) fn note_mana_use(&mut self, source: ObjectId, index: usize) {
        self.kw.cost.mana_uses.push((source, index));
        self.kw.cost.exhausted.push((source, index));
    }

    /// 这条有次数限制的法术力异能用满了没有（每回合几次；用尽的整局一次）。
    /// 同一条异能被几个效果分别赋予（水银元素两次获得比比的异能）是几条各自计次的异能，
    /// 所以一模一样的几条合起来算：总共用了几次对比「几条 × 每条几次」，记在哪一条上都一样。
    pub(crate) fn mana_use_spent(&self, source: ObjectId, m: &crate::card::ManaAbility) -> bool {
        // 调用方为了查「不看用途」会把用途限制去掉再问，比对时也不看它
        let same = |x: &crate::card::ManaAbility| x == m || (m.ext.restrict.is_none() && x.ext.restrict.is_some() && {
            let mut y = x.clone();
            y.ext.restrict = None;
            &y == m
        });
        let idxs: Vec<usize> = self.mana_abilities_of(source).iter().enumerate().filter(|(_, x)| same(x)).map(|(i, _)| i).collect();
        if idxs.is_empty() {
            return false;
        }
        let copies = idxs.len() as u32;
        let count = |uses: &[(ObjectId, usize)]| uses.iter().filter(|(s, i)| *s == source && idxs.contains(i)).count() as u32;
        if m.ext.exhaust && count(&self.kw.cost.exhausted) >= copies {
            return true;
        }
        m.ext.per_turn.is_some_and(|n| count(&self.kw.cost.mana_uses) >= n * copies)
    }
}
// ---------- 模式起动式异能 ----------

impl Game {
    /// 起动式异能能选的模式组合；没有模式的是一份空的。
    pub(crate) fn activation_mode_sets(&self, act: &Activated, source: ObjectId, player: PlayerId) -> Vec<Vec<usize>> {
        let Some(m) = &act.ability.modes else { return vec![vec![]] };
        let (min, max) = self.mode_bounds(m, source, player);
        // 「选一个本回合／本盘还没选过的」（三碗粥）：去掉这个来源选过的
        let allowed = self.flow3_mode_filter(m, source, (0..m.choices.len()).collect());
        crate::casting::actions::combos(m.choices.len(), min.max(1), max).into_iter().filter(|c| c.iter().all(|i| allowed.contains(i))).collect()
    }

    /// 起动时选的模式合不合规（数目、不重复、都有这个模式）。
    pub(crate) fn activation_modes_ok(&self, act: &Activated, source: ObjectId, player: PlayerId, modes: &[usize]) -> bool {
        let Some(m) = &act.ability.modes else { return modes.is_empty() };
        let (min, max) = self.mode_bounds(m, source, player);
        let mut u = modes.to_vec();
        u.sort();
        u.dedup();
        let allowed = self.flow3_mode_filter(m, source, (0..m.choices.len()).collect());
        u.len() == modes.len() && modes.len() >= min.max(1) && modes.len() <= max && modes.iter().all(|i| allowed.contains(i))
    }
}
/// 这笔费用付法术力时的额外手段（水弯）。
pub(crate) fn cost_opts(cost: &Cost) -> crate::casting::costs::PayOpts {
    // 「每点都可以改为横置一个生物来付」：和水弯同一种付法，只是只能横置生物、通用部分全都可以
    if cost.parts.contains(&CostPart::More(MorePart::TapCreatures)) {
        return crate::casting::costs::PayOpts { waterbend: cost.mana.generic, waterbend_creatures_only: true, other_life: part_life(&cost.parts), ..Default::default() };
    }
    crate::casting::costs::PayOpts { waterbend: waterbend_of(&cost.parts), other_life: part_life(&cost.parts), ..Default::default() }
}

/// 费用里写明要付的生命总数（`PayLife<n>`各项相加）。
pub(crate) fn part_life(parts: &[CostPart]) -> u32 {
    parts.iter().map(|p| if let CostPart::PayLife(n) = p { *n } else { 0 }).sum()
}

/// 列某条起动式异能付得起的选法时用：和真付时一样带上「在为哪条异能付」，
/// 不然只能用来起动异能的法术力（池里的、来源产的）全算不可用，X 只列得出 0。
pub(crate) fn activation_opts(source: ObjectId, index: usize, cost: &Cost) -> crate::casting::costs::PayOpts {
    crate::casting::costs::PayOpts { activation: Some((source, index)), ..cost_opts(cost) }
}

/// 已并进法术力的水弯点数。
pub(crate) fn waterbend_of(parts: &[CostPart]) -> u32 {
    parts.iter().map(|p| if let CostPart::More(MorePart::Waterbent(n)) = p { *n } else { 0 }).sum()
}

// ---------- 给牌手的关键字：最多重置几个、不能搜寻牌库 ----------

impl Game {
    /// 某位牌手身上的关键字（「牌手获得……」的持续效果）。
    pub(crate) fn player_keywords(&self, p: PlayerId) -> Vec<crate::card::Keyword> {
        let mut out = Vec::new();
        for (s, st) in self.active_statics() {
            let crate::card::StaticDef::Continuous { affected, mods, .. } = st else { continue };
            // 「你和你操控的生物有……」：牌手那一半也算
            let Some(v) = affected.valid.as_ref().filter(|v| v.allows_players()) else { continue };
            let ctl = self.obj(s).controller;
            // 付过费本回合不受它影响（crate::statics）
            if !self.player_matches_from(v, p, ctl, Some(s)) || self.stx_ignored(s, p) {
                continue;
            }
            for m in mods {
                match m {
                    // 用时才定的（来自说出的牌名的保护）按来源此刻的记忆落成普通关键字
                    crate::card::Mod::AddKeyword(crate::card::Keyword::Dyn(d)) => out.extend(self.dyn_expand(&d, Some(s), self.obj(s).controller, &[])),
                    crate::card::Mod::AddKeyword(k) => out.push(k),
                    _ => {}
                }
            }
        }
        out
    }


    /// `searcher` 搜寻 `owner` 的牌库时能看到的牌：不能搜寻就没有；「只搜寻牌库顶四张」就只有那四张。
    pub(crate) fn searchable_library(&self, searcher: PlayerId, owner: PlayerId) -> Vec<ObjectId> {
        let kws = self.player_keywords(searcher);
        if kws.contains(&crate::card::Keyword::CantSearchLibrary) {
            return vec![];
        }
        let lib = &self.player(owner).library;
        if kws.contains(&crate::card::Keyword::LimitSearchLibrary) {
            // 牌库顶在末尾
            return lib.iter().rev().take(4).copied().collect();
        }
        lib.clone()
    }

    /// 某位牌手有没有这个给牌手的关键字。
    pub(crate) fn player_has(&self, p: PlayerId, k: &crate::card::Keyword) -> bool {
        self.player_keywords(p).contains(k)
    }

    /// 这位牌手重置步骤里的「最多重置 n 个……」：(筛选, n, 给它的来源)。
    pub(crate) fn untap_limits(&self, p: PlayerId) -> Vec<(crate::card::ValidExpr, u32, ObjectId)> {
        let mut out = Vec::new();
        for (s, st) in self.active_statics() {
            let crate::card::StaticDef::Continuous { affected, mods, .. } = st else { continue };
            let Some(v) = affected.valid.as_ref().filter(|v| v.is_players_only()) else { continue };
            if !self.player_matches_from(v, p, self.obj(s).controller, Some(s)) {
                continue;
            }
            for m in mods {
                if let crate::card::Mod::AddKeyword(crate::card::Keyword::UntapLimit(valid, n)) = m {
                    out.push((valid, n, s));
                }
            }
        }
        out
    }

    pub(crate) fn untap_limited(&self, limits: &[(crate::card::ValidExpr, u32, ObjectId)], id: ObjectId) -> bool {
        limits.iter().any(|(v, _, s)| self.card_matches(v, id, *s, self.obj(*s).controller))
    }

    /// 选的这些一起重置合不合每条限制。
    fn untap_set_ok(&self, limits: &[(crate::card::ValidExpr, u32, ObjectId)], set: &[ObjectId]) -> bool {
        limits.iter().all(|(v, n, s)| set.iter().filter(|&&id| self.card_matches(v, id, *s, self.obj(*s).controller)).count() as u32 <= *n)
    }

    /// 重置步骤里挑出来的这批永久物是否满足所有重置上限（冬之球、静止球等，给 AI 与界面校验用）。
    pub fn untap_pick_ok(&self, player: PlayerId, set: &[ObjectId]) -> bool {
        let limits = self.untap_limits(player);
        self.untap_set_ok(&limits, set)
    }

    /// 重置受限候选中允许挑选的紧上界：若全部候选都落入同一条限制（如冬之球对所有地限 1），直接收紧为该上限。
    fn untap_pick_max(&self, limits: &[(crate::card::ValidExpr, u32, ObjectId)], held: &[ObjectId]) -> usize {
        limits
            .iter()
            .filter(|(v, _, s)| held.iter().all(|&id| self.card_matches(v, id, *s, self.obj(*s).controller)))
            .map(|(_, n, _)| *n as usize)
            .min()
            .unwrap_or(held.len())
            .min(held.len())
    }

    /// 受限的永久物：全重置也不超限就直接重置；否则问重置哪些（「可以不重置」的先用事件中途提问问保持横置哪些）。问了返回 true。
    pub(crate) fn ask_untap_limited(&mut self, active: PlayerId, limits: Vec<(crate::card::ValidExpr, u32, ObjectId)>, held: Vec<ObjectId>, ask: &mut Vec<ObjectId>) -> bool {
        if held.is_empty() {
            return false;
        }
        if self.untap_set_ok(&limits, &held) {
            for id in held {
                self.untap(id);
            }
            return false;
        }
        // 「可以不重置」的：这时也问保持横置哪些（事件中途提问；要停下来问时先按全重置）
        let may: Vec<ObjectId> = std::mem::take(ask);
        if !may.is_empty() {
            let n = may.len();
            let d = crate::decision::Decision::PickCards { player: active, source: None, purpose: Purpose::KeepTapped, options: may.clone(), min: 0, max: n };
            let keep: Vec<ObjectId> = match self.mid_ask(d) {
                Some(crate::decision::Action::PickCards { cards }) => cards,
                _ => vec![],
            };
            for id in may.into_iter().filter(|id| !keep.contains(id)) {
                self.untap(id);
            }
        }
        let max = self.untap_pick_max(&limits, &held);
        self.awaiting = Some(crate::decision::Decision::PickCards { player: active, source: None, purpose: Purpose::UntapLimited, options: held, min: 0, max });
        true
    }

    pub(crate) fn answer_untap_limited(&mut self, player: PlayerId, options: &[ObjectId], cards: &[ObjectId]) -> Result<(), crate::decision::EngineError> {
        let limits = self.untap_limits(player);
        if !self.untap_set_ok(&limits, cards) {
            // 答不对就把问题放回去
            let max = self.untap_pick_max(&limits, options);
            self.awaiting = Some(crate::decision::Decision::PickCards { player, source: None, purpose: Purpose::UntapLimited, options: options.to_vec(), min: 0, max });
            return Err(crate::decision::EngineError::Illegal("重置的超过了限制".into()));
        }
        for &id in cards {
            self.untap(id);
        }
        Ok(())
    }

    /// 「加 {W} 或一点所选颜色的法术力」：并进选过的颜色（还没选过就只产写明的那几种）。
    pub(crate) fn or_chosen_mana(&self, source: ObjectId, mut m: crate::card::ManaAbility) -> crate::card::ManaAbility {
        use crate::card::ManaProduce;
        if !m.ext.or_chosen {
            return m;
        }
        let ManaProduce::Color(chosen) = self.finalize_produce(source, &ManaProduce::Chosen) else { return m };
        let mut list = match &m.produce {
            ManaProduce::Color(c) => vec![*c],
            ManaProduce::OneOf(l) => l.clone(),
            _ => return m,
        };
        if !list.contains(&chosen) {
            list.push(chosen);
        }
        m.produce = if list.len() == 1 { ManaProduce::Color(list[0]) } else { ManaProduce::OneOf(list) };
        m
    }
}
// ---------- 法术力异能的起动区域与时机 ----------

impl Game {
    /// 这条法术力异能此刻所在的区、时机对不对。
    pub(crate) fn mana_zone_ok(&self, source: ObjectId, m: &crate::card::ManaAbility) -> bool {
        let o = self.obj(source);
        let zone_ok = match m.ext.zone {
            None => o.zone == Zone::Battlefield,
            Some(z) => o.zone == z,
        };
        zone_ok && (!m.ext.sorcery || self.sorcery_timing(o.controller))
    }

    /// 手里、坟场里有法术力异能能在那里起动的牌；命令区里带法术力异能的效果对象（引导）。
    pub(crate) fn off_zone_mana_sources(&self, player: PlayerId) -> Vec<ObjectId> {
        let p = self.player(player);
        p.hand
            .iter()
            .chain(p.graveyard.iter())
            .copied()
            .chain(self.mem.command.iter().copied().filter(|&c| self.obj(c).controller == player))
            // 面朝上的时空归时空操控者（crate::seat::planechase）
            .chain(self.face_up_planes().into_iter().filter(|&c| self.obj(c).controller == player))
            .filter(|&c| self.obj(c).def.mana_abilities.iter().any(|m| m.ext.zone == Some(self.obj(c).zone)))
            .collect()
    }
}
// ---------- 用这份法术力施放咒语时的触发 ----------

impl Game {
    /// 施放后：付这个咒语的法术力里带「用它施放……时」触发的，就触发；带附带好处的记到这个咒语上。
    /// 同一来源同一条异能产的几点只算一次（一次起动的法术力）。
    pub(crate) fn fire_spent_triggers(&mut self, player: PlayerId, card: ObjectId, targets: &[Vec<crate::state::Target>]) {
        let Some(spent) = self.track.spent.get(&card) else { return };
        let ev = crate::events::Event::SpellCast { player, card, targets: targets.to_vec() };
        self.fire_perks(spent.paid.clone(), ev, player, Some(card));
    }

    /// 起动异能后：付它的法术力里带「用它起动……时」触发的，就触发（Sunken Palace 复制这条异能）。
    pub(crate) fn fire_spent_triggers_activation(&mut self, player: PlayerId, source: ObjectId, serial: u64) {
        let Some(spent) = self.cnt_spent_by_serial(serial) else { return };
        self.fire_perks(spent.paid, crate::events::Event::AbilityActivated { player, source }, player, None);
    }

    /// 付掉的法术力里带用时好处与触发的：触发对得上 `ev` 的排进待处理；`card` 是施放的咒语（好处只给咒语）。
    fn fire_perks(&mut self, paid: Vec<crate::mana::PaidMana>, ev: crate::events::Event, player: PlayerId, card: Option<ObjectId>) {
        let mut perked: Vec<(ObjectId, crate::mana::ManaVia, crate::mana::ManaPerks)> = Vec::new();
        for p in &paid {
            let (Some(src), Some(perks)) = (p.mana.source, p.mana.perks.as_deref()) else { continue };
            if !perked.iter().any(|(s, v, _)| *s == src && *v == p.mana.via) {
                perked.push((src, p.mana.via, perks.clone()));
            }
        }
        let mut found = Vec::new();
        let mut riders = Vec::new();
        for (src, _, perks) in perked {
            // 效果产的（忠诚异能）：触发与好处归产它时的操控者
            let ctl = if self.obj(src).zone == crate::state::Zone::Battlefield { self.obj(src).controller } else { player };
            for r in perks.riders.iter().filter(|_| card.is_some()) {
                let card = card.expect("刚判过");
                let valid = match r {
                    crate::card::cost::parts::ManaRider::Counters { valid, .. } | crate::card::cost::parts::ManaRider::Keywords { valid, .. } => Some(valid),
                    crate::card::cost::parts::ManaRider::Uncounterable { valid } => valid.as_ref(),
                };
                if valid.map_or(true, |v| self.card_matches(v, card, src, ctl)) {
                    riders.push((card, src, r.clone()));
                }
            }
            let Some(t) = &perks.spent_trigger else { continue };
            for ctx in self.trigger_matches(&t.mode, &ev, src, ctl) {
                found.push(crate::state::PendingTrigger { source: src, controller: ctl, ability: std::sync::Arc::new(t.ability.clone()), optional: t.optional, ctx });
            }
        }
        self.kw.cost.riders.extend(riders);
        self.pending_triggers.extend(found);
    }

    /// 这个咒语有「不能被反击」的附带好处。
    pub(crate) fn rider_uncounterable(&self, card: ObjectId) -> bool {
        self.kw.cost.riders.iter().any(|(c, _, r)| *c == card && matches!(r, crate::card::cost::parts::ManaRider::Uncounterable { .. }))
    }

    /// 带附带好处的咒语进场：额外的指示物、关键字。
    pub(crate) fn rider_entering(&mut self, id: ObjectId) {
        use crate::card::cost::parts::ManaRider;
        let mine: Vec<(ObjectId, ObjectId, ManaRider)> = self.kw.cost.riders.iter().filter(|(c, _, _)| self.obj(*c).moved_to == Some(id)).cloned().collect();
        if mine.is_empty() {
            return;
        }
        let used: Vec<ObjectId> = mine.iter().map(|(c, _, _)| *c).collect();
        self.kw.cost.riders.retain(|(c, _, _)| !used.contains(c));
        let ctl = self.obj(id).controller;
        for (_, _, r) in mine {
            match r {
                ManaRider::Counters { kind, amount, .. } => {
                    // 数量说的是进场的这个永久物（清辉宫殿「等同于它从统帅区施放过的次数」），不是产法术力的那块地
                    let n = self.eval_amount(&amount, id, ctl, 0, &TriggerCtx::default());
                    self.add_entering_counters(id, kind, n);
                }
                ManaRider::Keywords { keywords, until_eot, .. } => {
                    let timestamp = self.next_timestamp();
                    // 给的是进场时要选的关键字（致乱多密的法术力：暴动）：这里就问，另外给的、自带的各问各的
                    self.riot_unleash_ask(id, &keywords);
                    self.effects.push(crate::state::ContinuousEffect { source: self.resolving_source(), timestamp, affected: vec![id], mods: keywords.into_iter().map(crate::card::Mod::AddKeyword).collect(), until_end_of_turn: until_eot });
                }
                ManaRider::Uncounterable { .. } => {}
            }
        }
    }
}
// ---------- 刚进场的永久物由持续效果获得的触发 ----------

impl Game {
    /// 换区事件发出时层系统还没重算：进场的这个永久物从持续效果获得的触发（「你的生物有制造 1」）在这里补上。
    pub(crate) fn granted_entering_triggers(&self, ev: &crate::events::Event) -> Vec<crate::state::PendingTrigger> {
        use crate::card::activated::Granted;
        let crate::events::Event::ZoneChanged { to, to_zone: Zone::Battlefield, .. } = ev else { return vec![] };
        let id = *to;
        if self.obj(id).zone != Zone::Battlefield {
            return vec![];
        }
        let have = self.chars(id).granted.clone();
        let ctl = self.obj(id).controller;
        let mut out = Vec::new();
        for (s, st) in self.active_statics() {
            let crate::card::StaticDef::Continuous { affected, mods, .. } = st else { continue };
            if affected.defined.is_some() {
                continue;
            }
            let Some(v) = &affected.valid else { continue };
            if !self.card_matches(v, id, s, self.obj(s).controller) {
                continue;
            }
            for m in mods {
                let crate::card::Mod::Grant(g) = m else { continue };
                let Granted::Trigger(t) = *g else { continue };
                if have.iter().any(|h| matches!(h, Granted::Trigger(x) if *x == t)) || !t.zones.contains(&Zone::Battlefield) || self.stx_trigger_disabled(id, &t.mode, ev) {
                    continue;
                }
                for ctx in self.trigger_matches(&t.mode, ev, id, ctl) {
                    out.push(crate::state::PendingTrigger { source: id, controller: ctl, ability: std::sync::Arc::new(t.ability.clone()), optional: t.optional, ctx });
                }
            }
        }
        out
    }
}
// ---------- 持续效果给的搭乘 ----------

impl Game {
    /// 搭乘要的总力量：卡面的与持续效果给的取最小（有几条搭乘就能用哪条，取最便宜的）。
    pub fn crew_need(&self, source: ObjectId) -> Option<u32> {
        let own = self.obj(source).def.extra.crew;
        let granted = self.chars(source).keywords.iter().filter_map(|k| if let crate::card::Keyword::Crew(n) = k { Some(*n) } else { None }).min();
        match (own, granted) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }
}

/// 和正好是 `want`、张数最少的一组下标（升序）；凑不出是 None。子集和动态规划，O(张数 × want)：
/// 以前按张数逐个试组合，每个张数截在几百组、最多 6 张，凑得出也可能找不到。
pub(crate) fn fewest_summing_to(values: &[u32], want: u32) -> Option<Vec<usize>> {
    if want == 0 {
        // 至少挑一张：拿一张算 0 的
        return values.iter().position(|&v| v == 0).map(|i| vec![i]);
    }
    let w = want.min(4096) as usize;
    if w != want as usize {
        return None;
    }
    let mut best: Vec<Option<Vec<usize>>> = vec![None; w + 1];
    best[0] = Some(Vec::new());
    for (i, &v) in values.iter().enumerate() {
        let v = v as usize;
        if v == 0 || v > w {
            continue;
        }
        for s in (v..=w).rev() {
            let Some(prev) = &best[s - v] else { continue };
            if best[s].as_ref().is_none_or(|cur| prev.len() + 1 < cur.len()) {
                let mut next = prev.clone();
                next.push(i);
                best[s] = Some(next);
            }
        }
    }
    best[w].take()
}

#[cfg(test)]
mod fewest_tests {
    use super::fewest_summing_to;

    #[test]
    fn finds_fewest_exact_subset() {
        let v = [1, 2, 3, 4];
        let got = fewest_summing_to(&v, 5).unwrap();
        assert_eq!((got.len(), got.iter().map(|&i| v[i]).sum::<u32>()), (2, 5));
        assert_eq!(fewest_summing_to(&[5, 1, 1, 1, 1, 1], 5), Some(vec![0]));
        assert_eq!(fewest_summing_to(&[2, 4, 6], 5), None);
        assert_eq!(fewest_summing_to(&[3, 0, 2], 0), Some(vec![1]));
        // 以前最多试 6 张：七个 1 凑 7 找不到
        assert_eq!(fewest_summing_to(&[1; 7], 7).map(|v| v.len()), Some(7));
    }
}
