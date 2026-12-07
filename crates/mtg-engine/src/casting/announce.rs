//! 施放／起动时的宣告（601.2b、602.2b）：先宣告，再定费用、目标数，再列举与校验。
//!
//! 宣告的值（`Choices::announced`）写进来源对象名下的记忆，宣告的数记在名字下、选的数、选的对手、选的类别各归其位：
//! 费用、目标数、效果本来就按记忆读（`Stored`、`ChosenNumber`、`ChosenCtrl`、`ChosenType`），所以列举、校验、结算读的是同一个值。
//! 列举与校验不能改局面：先在一份写好了宣告值的副本上算（[`Game::announced_view`]）；施放、起动时再真写进去，
//! 咒语移上堆叠后跟着搬到新对象名下。
//!
//! X 的上限（`XMax$`）与「X 由别的数决定」也只在这里判（[`Game::x_allowed`]），咒语与起动式异能同一处。

use std::borrow::Cow;

use crate::card::activated::limits::restriction_of;
use crate::card::cost::announce::AnnounceKind;
use crate::card::Ability;
use crate::decision::{Choices, EngineError};
use crate::ids::{ObjectId, PlayerId};
use crate::memory::Memory;
use crate::state::{Game, TriggerCtx};

/// 咒语施放时选了几次模式，记在堆叠上那个对象名下（「你为它选择模式的次数」）。
pub(crate) const MODES_CHOSEN: &str = "\u{1}ModesChosen";

/// 宣告的数最多列到几（列举用；提交的动作按费用付不付得起另判）。
const NUMBER_CAP: u32 = 10;
/// 列举时宣告值的组合最多几种。
const SETS_CAP: usize = 24;
/// 真人点牌、要宣告生物类别时的组合上限：放得下整张类别表（含 DIY 类别）。
const SETS_CAP_NAMING_TYPE: usize = 2048;
/// X 最多选到几（咒语、起动式异能同一个数，和循环上限一致）：付得起的超过它就按它算，不然按真付得起的最大值。
pub(crate) const X_MAX: u32 = 999;
/// 真人点牌时 X 最多列几档；平时（AI 的枚举）起动式异能最多列几档。
pub(crate) const X_LISTED_WIDE: usize = 100;
const X_LISTED: usize = 21;

/// 从大到小排好的 X 太多时只留最大的一段和最小的一段：一圈转出几百点法术力，每个 X 各列一种选法、各校验一遍太贵。
/// 没列出来的由外壳在玩家选了以后单独校验（mtg-engine-sidecar 的 Funnel::choose_x）。
/// 小的那头也留一段：X 不花法术力、只用来筛牌的（「牺牲一个法术力值为 X 的」）哪个 X 都「付得起」，真能用的是小的那几个。
pub(crate) fn thin_xs(mut xs: Vec<u32>, keep: usize) -> Vec<u32> {
    const LOW: usize = 21;
    // 档数少（AI 的枚举 21 档）时小的一头留三分之一：圣杯定 0–3、只用来筛牌的 X 要的都是小数
    let low = if keep >= 3 * LOW { LOW } else { (keep / 3).max(1) };
    if xs.len() > keep && keep > low {
        let tail = xs.split_off(xs.len() - low);
        xs.truncate(keep - low);
        xs.extend(tail);
    }
    xs
}

/// 条件 `ok` 随 n 变大只会从成立变成不成立时，成立的最大 n（`from..=hi`，`from` 已知成立）：从 `from` 往上一步步加倍试，
/// 第一次不成立再在中间二分。不从 `hi` 往下二分：上限是 999，头几次试的都是付不起的，而付不起的最贵。
fn climb_max(from: u32, hi: u32, ok: &dyn Fn(u32) -> bool) -> u32 {
    let (mut lo, mut hi, mut step) = (from, hi, 1u32);
    while lo < hi {
        let probe = lo.saturating_add(step).min(hi);
        if ok(probe) {
            lo = probe;
            step = step.saturating_mul(2);
        } else {
            hi = probe - 1;
            break;
        }
    }
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        if ok(mid) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo
}

/// 费用随 n 越来越贵时付得起的最大 n（`from..=hi`，`from` 已知付得起）。X、「付几次」都走这里。
///
/// 付不起的那几次最贵：快速方案付不出，就要在局面副本上把「先起动哪些来源」整轮搜一遍才肯说付不起
/// （crate::casting::pay_search）。所以先只用快速方案找到它付得起的最大值：那一段一次搜索都不做：
/// 再从那里往上试带搜索的：场上没有要先起动的来源时到此为止，有的话也只多搜「差多少」的对数次。
pub(crate) fn max_payable(from: u32, hi: u32, ok: impl Fn(u32) -> bool) -> u32 {
    let fast = crate::casting::pay_search::fast_only(|| climb_max(from, hi, &ok));
    climb_max(fast, hi, &ok)
}

/// 起动式异能的 X 列几档（见 [`thin_xs`]）。
pub(crate) fn x_listed() -> usize {
    if crate::casting::actions::enum_wide() { X_LISTED_WIDE } else { X_LISTED }
}

fn err(s: impl Into<String>) -> EngineError {
    EngineError::Illegal(s.into())
}

/// 宣告的一个值，换成能给人看的内容（界面显示用）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Announced {
    Number(i32),
    Player(PlayerId),
    CreatureType(String),
    Colors(Vec<crate::mana::Color>),
}

impl Game {
    /// 一条异能（咒语异能或起动式异能）上写着的宣告。
    pub(crate) fn announce_kinds(&self, ab: &Ability) -> Vec<AnnounceKind> {
        restriction_of(ab).map(|r| r.announce.clone()).unwrap_or_default()
    }

    /// 这个施放／起动动作宣告的各是什么（界面把 `Choices::announced` 的数换成文字用）。
    pub fn announce_kinds_of(&self, player: PlayerId, a: &crate::decision::Action) -> Vec<AnnounceKind> {
        match a {
            crate::decision::Action::Cast { card, choices } => self.spell_announce(player, *card, choices),
            crate::decision::Action::Activate { source, index, .. } => self.activated_of(*source).into_iter().nth(*index).map(|act| self.announce_kinds(&act.ability)).unwrap_or_default(),
            _ => vec![],
        }
    }

    /// 这个动作宣告的数是什么（脚本 `AnnounceTitle$` 的原话；没写就是 None）。界面写问句用。
    pub fn announce_title_of(&self, a: &crate::decision::Action) -> Option<String> {
        match a {
            crate::decision::Action::Cast { card, choices } => self.cast_def(*card, choices).spell.as_ref().and_then(restriction_of).and_then(|r| r.announce_title.clone()),
            crate::decision::Action::Activate { source, index, .. } => self.activated_of(*source).into_iter().nth(*index).and_then(|act| restriction_of(&act.ability).and_then(|r| r.announce_title.clone())),
            _ => None,
        }
    }

    /// 这个动作宣告的值，换成能给人看的内容（没宣告的项不列）。
    pub fn announced_values(&self, player: PlayerId, a: &crate::decision::Action) -> Vec<Announced> {
        let values = match a {
            crate::decision::Action::Cast { choices, .. } | crate::decision::Action::Activate { choices, .. } => &choices.announced,
            _ => return vec![],
        };
        let names = crate::effects::choice::creature_types();
        self.announce_kinds_of(player, a)
            .iter()
            .zip(values)
            .filter_map(|(k, &v)| match k {
                AnnounceKind::Number(_) | AnnounceKind::ChooseNumber { .. } | AnnounceKind::ExtraMana(_) => Some(Announced::Number(v as i32)),
                AnnounceKind::Opponent => Some(Announced::Player(PlayerId(v as u8))),
                AnnounceKind::CreatureType { optional } => match a {
                    crate::decision::Action::Cast { choices, .. } if choices.optional_costs.contains(optional) => names.get(v as usize).map(|n| Announced::CreatureType(n.to_string())),
                    _ => None,
                },
                AnnounceKind::AnyCreatureType => names.get(v as usize).map(|n| Announced::CreatureType(n.to_string())),
                AnnounceKind::ColorSet => Some(Announced::Colors(crate::mana::Color::ALL.into_iter().filter(|c| v & (1 << c.index()) != 0).collect())),
            })
            .collect()
    }

    /// 施放这张牌要宣告的：卡面的，加上别的永久物给的（合唱团：生物咒语可以多付任意数量的法术力）。
    pub(crate) fn spell_announce(&self, player: PlayerId, card: ObjectId, choices: &Choices) -> Vec<AnnounceKind> {
        let def = self.cast_def(card, choices);
        let mut out = def.spell.as_ref().map(|s| self.announce_kinds(s)).unwrap_or_default();
        // 可选附加费用里「选一个生物类别，再注视两个该类别的生物」：类别在施放时宣告
        let marker = crate::card::CostPart::More(crate::card::cost::parts::MorePart::AnnounceCreatureType);
        for (i, (_, c)) in self.optional_costs(card).iter().enumerate() {
            if c.parts.contains(&marker) {
                out.push(AnnounceKind::CreatureType { optional: i });
            }
        }
        // 「作为附加费用，选一个生物类别」（Caller of the Hunt）：施放时宣告
        let choose = crate::card::CostPart::More(crate::card::cost::parts::MorePart::ChooseCreatureType);
        if def.ext.additional.iter().any(|c| c.parts.contains(&choose)) {
            out.push(AnnounceKind::AnyCreatureType);
        }
        if self.kw_x_distinct_colors(card) && choices.kicked {
            out.push(AnnounceKind::ColorSet);
        }
        let creature = if choices.face_down { true } else { def.types.has(crate::card::CardType::Creature) };
        if creature {
            out.extend(self.extra_mana_givers(player).into_iter().map(AnnounceKind::ExtraMana));
        }
        out
    }

    /// 你操控的、给你的生物咒语「可以多付任意数量的法术力」的永久物。
    pub(crate) fn extra_mana_givers(&self, player: PlayerId) -> Vec<ObjectId> {
        self.permanents_of(player).into_iter().filter(|&id| self.chars(id).keywords.contains(&crate::card::Keyword::PayAnyManaForCounters)).collect()
    }

    /// 这一项宣告能取哪些值（列举用，从小到大）。
    fn announce_range(&self, player: PlayerId, kind: &AnnounceKind, source: ObjectId, choices: &Choices) -> Vec<u32> {
        match kind {
            AnnounceKind::Number(_) | AnnounceKind::ExtraMana(_) => (0..=NUMBER_CAP).collect(),
            AnnounceKind::ColorSet => {
                let mut v: Vec<u32> = (0..32).collect();
                v.sort_by_key(|m| m.count_ones());
                v
            }
            AnnounceKind::ChooseNumber { min, max } => (*min.max(&0)..=*max).map(|n| n as u32).collect(),
            AnnounceKind::Opponent => self.opponents(player).into_iter().map(|p| p.0 as u32).collect(),
            AnnounceKind::CreatureType { optional } => {
                if !choices.optional_costs.contains(optional) {
                    return vec![0];
                }
                self.announce_type_candidates(player, source)
            }
            // 列举时只列战场上、你手里有的类别（多的在前）；提交任何类别都收
            AnnounceKind::AnyCreatureType => {
                let names = crate::effects::choice::creature_types();
                let mut out: Vec<(usize, u32)> = names
                    .iter()
                    .enumerate()
                    .map(|(i, n)| (self.battlefield.iter().chain(self.player(player).hand.iter()).filter(|&&c| c != source && self.is_creature_card(c) && crate::filter::valid::has_subtype(self.chars(c), n)).count(), i as u32))
                    .filter(|(k, _)| *k > 0)
                    .collect();
                out.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
                // 真人点牌时什么类别都能选：场上没有的接在后面（AI 的枚举只看头几个）
                if crate::casting::actions::enum_wide() {
                    let listed: Vec<u32> = out.iter().map(|(_, i)| *i).collect();
                    let rest = (0..names.len() as u32).filter(|i| !listed.contains(i));
                    return listed.iter().copied().chain(rest).collect();
                }
                let v: Vec<u32> = out.into_iter().map(|(_, i)| i).take(8).collect();
                if v.is_empty() { vec![0] } else { v }
            }
        }
    }

    /// 可以宣告的生物类别：你操控的生物与手里的生物牌上有的（注视要挑这类的牌，别的类别付不起）。
    fn announce_type_candidates(&self, player: PlayerId, source: ObjectId) -> Vec<u32> {
        let names = crate::effects::choice::creature_types();
        let mut pool: Vec<ObjectId> = self.permanents_of(player);
        pool.extend(self.player(player).hand.iter().copied().filter(|&c| c != source));
        // 有这个类别的牌越多越靠前（列举名额有限）；不截断，付不付得起由费用判
        let mut out: Vec<(usize, u32)> = names
            .iter()
            .enumerate()
            .map(|(i, n)| (pool.iter().filter(|&&c| self.is_creature_card(c) && crate::filter::valid::has_subtype(self.chars(c), n)).count(), i as u32))
            .filter(|(k, _)| *k > 0)
            .collect();
        out.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        out.into_iter().map(|(_, i)| i).collect()
    }

    fn is_creature_card(&self, c: ObjectId) -> bool {
        self.chars(c).is(crate::card::CardType::Creature)
    }

    /// 宣告的值合不合规（数量、范围）。付不付得起由后面的费用判。
    pub(crate) fn announce_ok(&self, player: PlayerId, kinds: &[AnnounceKind], values: &[u32], choices: &Choices) -> Result<(), EngineError> {
        if kinds.len() != values.len() {
            return Err(err(format!("要宣告 {} 个值，给了 {} 个", kinds.len(), values.len())));
        }
        for (k, &v) in kinds.iter().zip(values) {
            let ok = match k {
                AnnounceKind::Number(_) | AnnounceKind::ExtraMana(_) => v <= 1000,
                AnnounceKind::ColorSet => v < 32,
                AnnounceKind::ChooseNumber { min, max } => (*min..=*max).contains(&(v as i32)),
                AnnounceKind::Opponent => self.opponents(player).iter().any(|p| p.0 as u32 == v),
                AnnounceKind::AnyCreatureType => (v as usize) < crate::effects::choice::creature_types().len(),
                AnnounceKind::CreatureType { optional } => {
                    if choices.optional_costs.contains(optional) {
                        (v as usize) < crate::effects::choice::creature_types().len()
                    } else {
                        v == 0
                    }
                }
            };
            if !ok {
                return Err(err("宣告的值不合规"));
            }
        }
        Ok(())
    }

    /// 宣告的值写进记忆之后的样子。
    fn announced_memory(&self, id: ObjectId, kinds: &[AnnounceKind], values: &[u32], choices: &Choices) -> Memory {
        let mut m = self.memory(id).cloned().unwrap_or_default();
        for (k, &v) in kinds.iter().zip(values) {
            match k {
                AnnounceKind::Number(name) => {
                    m.stored.insert(name.clone(), v as i32);
                }
                AnnounceKind::ChooseNumber { .. } => m.chosen_number = Some(v as i32),
                AnnounceKind::Opponent => m.chosen_player = Some(PlayerId(v as u8)),
                AnnounceKind::CreatureType { optional } => {
                    m.chosen_types = match choices.optional_costs.contains(optional) {
                        true => crate::effects::choice::creature_types().get(v as usize).map(|n| vec![n.to_string()]).unwrap_or_default(),
                        false => vec![],
                    };
                }
                AnnounceKind::AnyCreatureType => m.chosen_types = crate::effects::choice::creature_types().get(v as usize).map(|n| vec![n.to_string()]).unwrap_or_default(),
                AnnounceKind::ExtraMana(_) | AnnounceKind::ColorSet => {}
            }
        }
        m
    }

    /// 写好了宣告值的局面：记忆里已经是这些值就是自己，否则是一份副本（列举、校验不改局面）。
    pub(crate) fn announced_view(&self, id: ObjectId, kinds: &[AnnounceKind], values: &[u32], choices: &Choices) -> Cow<'_, Game> {
        if kinds.is_empty() {
            return Cow::Borrowed(self);
        }
        let m = self.announced_memory(id, kinds, values, choices);
        if self.memory(id).map_or(m == Memory::default(), |old| *old == m) {
            return Cow::Borrowed(self);
        }
        let mut g = self.clone();
        g.mem.objs.insert(id, m);
        Cow::Owned(g)
    }

    /// 施放、起动时把宣告的值真写进来源名下。
    pub(crate) fn write_announced(&mut self, id: ObjectId, kinds: &[AnnounceKind], values: &[u32], choices: &Choices) {
        if kinds.is_empty() {
            return;
        }
        let m = self.announced_memory(id, kinds, values, choices);
        self.mem.objs.insert(id, m);
    }

    /// 列举用：宣告值的各种组合（每项从小到大，总数有上限）。
    /// 每乘一项就按总和截到上限（束搜索）：几项颜色组合（32^k）不先摊成完整笛卡尔积再截；
    /// 值都不小于 0，总和最小的那些组合的前缀也在每一步总和最小的那些里，截出来和先摊开再截一样。
    /// 排序按值在各项候选里的名次（不是值本身）：数字的名次就是数值；生物类别的值是类别表里的编号，
    /// 候选已按「手里、场上有几张」排好，按编号截会把真有的类别截掉（有化形时全部类别都是候选，只剩 Advisor 一类开头的）。
    /// 真人点牌时要宣告生物类别的不按 [`SETS_CAP`] 截：两张化形牌时每个类别都付得起，截了就只剩 A、B 开头的，选不到想要的类别。
    pub(crate) fn announce_sets(&self, player: PlayerId, source: ObjectId, kinds: &[AnnounceKind], choices: &Choices) -> Vec<Vec<u32>> {
        let names_type = kinds.iter().any(|k| matches!(k, AnnounceKind::CreatureType { .. } | AnnounceKind::AnyCreatureType));
        let cap = if names_type && crate::casting::actions::enum_wide() { SETS_CAP_NAMING_TYPE } else { SETS_CAP };
        // (名次总和, 值)
        let mut acc: Vec<(u64, Vec<u32>)> = vec![(0, vec![])];
        for k in kinds {
            let range = self.announce_range(player, k, source, choices);
            let mut next = Vec::new();
            for (rank, a) in &acc {
                for (i, &v) in range.iter().enumerate() {
                    let mut s = a.clone();
                    s.push(v);
                    next.push((rank + i as u64, s));
                }
            }
            next.sort_by_key(|(rank, _)| *rank);
            next.truncate(cap);
            acc = next;
        }
        // 名次靠前的在前：截断时留下的是最常用的
        acc.sort_by_key(|(rank, _)| *rank);
        acc.truncate(cap);
        acc.into_iter().map(|(_, s)| s).collect()
    }

    /// X 的约束：上限（`XMax$`）与定值（X 由宣告的别的值算出来）。在写好宣告值的局面上算。
    pub(crate) fn x_limits(&self, ab: &Ability, source: ObjectId, player: PlayerId) -> (Option<u32>, Option<u32>) {
        let Some(r) = restriction_of(ab) else { return (None, None) };
        let ctx = TriggerCtx::default();
        let max = r.x_max.as_ref().map(|m| self.eval_amount(m, source, player, 0, &ctx).max(0) as u32);
        let fixed = r.x_is.as_ref().map(|m| self.eval_amount(m, source, player, 0, &ctx).max(0) as u32);
        (max, fixed)
    }

    /// 宣告的 X 合不合这条异能的约束。
    pub(crate) fn x_allowed(&self, ab: &Ability, source: ObjectId, player: PlayerId, x: u32) -> bool {
        let (max, fixed) = self.x_limits(ab, source, player);
        max.map_or(true, |m| x <= m) && fixed.map_or(true, |f| x == f)
    }

    /// 起动式异能的选法底子按 X 的约束改：X 是定值就只用它；有上限的补齐 0..=上限、去掉超过的。
    pub(crate) fn announce_x_bases(&self, player: PlayerId, source: ObjectId, index: usize, act: &crate::card::Activated, bases: Vec<Choices>) -> Vec<Choices> {
        let (max, fixed) = self.x_limits(&act.ability, source, player);
        let mut out: Vec<Choices> = Vec::new();
        let mut push = |c: Choices| {
            if !out.contains(&c) {
                out.push(c);
            }
        };
        match (fixed, max) {
            (Some(f), _) => bases.into_iter().for_each(|b| push(Choices { x: f, ..b })),
            (None, Some(m)) if crate::casting::variable_costs::announces_x(&act.cost) => {
                let template = bases.first().cloned().unwrap_or_default();
                for b in bases.into_iter().filter(|b| b.x <= m) {
                    push(b);
                }
                // 从大到小：后面按名额截断时留下大的。法术力里有 X 的只列付得起的（以前 0..=20 全列，
                // 每个付不起的 X 还要乘上各组目标去试付费）
                let top = if act.cost.mana.x > 0 {
                    let opts = crate::casting::variable_costs::activation_opts(source, index, &act.cost);
                    self.max_affordable_x(player, &act.cost.mana, &self.activation_exclude(source, act, &[]).0, &opts, m.min(X_MAX)).unwrap_or(0)
                } else {
                    m.min(X_MAX)
                };
                for x in thin_xs((0..=top).rev().collect(), x_listed()) {
                    push(Choices { x, ..template.clone() });
                }
            }
            // 只宣告 X、法术力里没有 X（X 只用在挑牌的筛选里，「卸下一件法术力值为 X 的武具」）：列 0..=12，
            // 挑不出符合的牌的那些 X 由费用付不付得起筛掉：脚本没写 XMax$ 也不会宣告出付不了的 X。
            // X 是个数的（「移去 X 个指示物」）越大越难付：13 还付得起就二分找到头（最多 X_MAX），一圈攒出几百个指示物也用得上
            (None, None) if act.cost.mana.x == 0 && (act.cost.parts.contains(&crate::card::CostPart::MinX(0)) || crate::casting::variable_costs::announces_x(&act.cost)) => {
                const FEW: u32 = 12;
                let template = bases.first().cloned().unwrap_or_default();
                let ok = |x: u32| {
                    let cost = self.concrete_activated(act.clone(), source, player, x, &[]).cost;
                    self.enumerate_choices(&act.ability, source, player, &cost, Choices { x, ..template.clone() }).iter().any(|c| self.check_activate(player, source, index, c).is_ok())
                };
                let top = if ok(FEW + 1) { max_payable(FEW + 1, X_MAX, ok) } else { FEW };
                let keep = if top > FEW { x_listed() } else { usize::MAX };
                for x in thin_xs((0..=top).rev().collect(), keep) {
                    push(Choices { x, ..template.clone() });
                }
            }
            // 法术力里有 X、没写上限（Momir 化身「{X}，弃一张牌」）：列出付得起的每个 X，从大到小
            (None, None) if act.cost.mana.x > 0 && bases.iter().all(|b| b.x == 0) => {
                let template = bases.first().cloned().unwrap_or_default();
                let opts = crate::casting::variable_costs::activation_opts(source, index, &act.cost);
                let top = self.max_affordable_x(player, &act.cost.mana, &self.activation_exclude(source, act, &[]).0, &opts, X_MAX).unwrap_or(0);
                for x in thin_xs((1..=top).rev().collect(), x_listed()) {
                    push(Choices { x, ..template.clone() });
                }
                for b in bases {
                    push(b);
                }
            }
            _ => return bases,
        }
        out
    }

    /// `cost` 里的 X 最大能付到几（0..=hi，付费随 X 单调）；X=0 都付不起是 None。
    pub(crate) fn max_affordable_x(&self, player: PlayerId, cost: &crate::mana::ManaCost, exclude: &[ObjectId], opts: &crate::casting::costs::PayOpts, hi: u32) -> Option<u32> {
        let ok = |x: u32| self.plan_payment_opts(player, &cost.with_x(x), exclude, opts).is_some();
        if !ok(0) {
            return None;
        }
        Some(max_payable(0, hi, ok))
    }

    /// 宣告的值直接定下了 X（宣告的颜色数）。
    pub(crate) fn announced_x(kinds: &[AnnounceKind], values: &[u32]) -> Option<u32> {
        kinds.iter().zip(values).find(|(k, _)| matches!(k, AnnounceKind::ColorSet)).map(|(_, v)| v.count_ones())
    }

    /// 宣告的颜色（纹章魔像的增幅 X 各付一点这些颜色）。
    pub(crate) fn announced_colors(kinds: &[AnnounceKind], values: &[u32]) -> Option<Vec<crate::mana::Color>> {
        let (_, &v) = kinds.iter().zip(values).find(|(k, _)| matches!(k, AnnounceKind::ColorSet))?;
        Some(crate::mana::Color::ALL.into_iter().enumerate().filter(|(i, _)| v & (1 << i) != 0).map(|(_, c)| c).collect())
    }

    /// 这张牌的增幅 X 只能用各不相同的有色法术力付。
    pub(crate) fn kw_x_distinct_colors(&self, card: ObjectId) -> bool {
        self.chars(card).keywords.contains(&crate::card::Keyword::XDistinctColors)
    }

    /// 合唱团多付的法术力：加进费用的通用部分。
    pub(crate) fn extra_mana_paid(kinds: &[AnnounceKind], values: &[u32]) -> u32 {
        kinds.iter().zip(values).filter(|(k, _)| matches!(k, AnnounceKind::ExtraMana(_))).map(|(_, &v)| v).sum()
    }

    /// 咒语移上堆叠后：宣告值搬到新对象名下，合唱团多付的变成「进场时多带 +1/+1 指示物」。
    pub(crate) fn announce_after_cast(&mut self, on_stack: ObjectId, kinds: &[AnnounceKind], values: &[u32], choices: &Choices) {
        self.write_announced(on_stack, kinds, values, choices);
        if !choices.modes.is_empty() {
            self.memory_mut(on_stack).stored.insert(MODES_CHOSEN.to_string(), choices.modes.len() as i32);
        }
        for (k, &v) in kinds.iter().zip(values) {
            if let (AnnounceKind::ExtraMana(src), true) = (k, v > 0) {
                let rider = crate::card::cost::parts::ManaRider::Counters { valid: crate::card::ValidExpr::parse("Card").expect("固定写法"), kind: crate::card::CounterKind::P1P1, amount: crate::card::Amount::Fixed(v as i32) };
                self.kw.cost.riders.push((on_stack, *src, rider));
            }
        }
    }
}
