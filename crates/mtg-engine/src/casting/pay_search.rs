//! 自动付费的第二层。快速方案（`costs::plan_once` 的二分匹配）只认「横置（外加付几点生命）产一点、
//! 或一次产几点固定颜色」的来源；付不出来时在局面副本上先起动别的法术力异能：珍宝、莲花瓣这类献祭自己的，
//! 印记、滤色地这类要先投法术力的，一次产几点任选一色的（镀金莲花），双色 karoo……：把法术力放进池，
//! 再用快速方案付剩下的。找到的那几步记在 [`Payment::pre`]，真付费时照样先起动（引擎是确定性的，池子一模一样）。
//!
//! 搜索只在快速方案失败、且场上有快速方案用不上的来源、且粗算的法术力上限够时才做；深度、节点都有上限。

use std::cell::Cell;

use crate::card::{CostPart, ManaAbility, ManaProduce};
use crate::casting::costs::{PayOpts, Payment};
use crate::casting::spend_goals::{spend_score, SpendGoal};
use crate::mana::{Color, ManaCost};
use crate::{Action, Game, ObjectId, PlayerId};

/// 最多先起动几种（同一种来源连着起动好几个：一排奥札奇孽物、珍宝，祭坛连献几次，只算一种）
const MAX_DEPTH: usize = 4;
/// 连同重复的在内，最多先起动几条
const MAX_STEPS: usize = 24;
/// 最多试几个局面副本
const MAX_NODES: u32 = 32;

thread_local! {
    /// 这一轮列合法动作里搜索失败过的费用：(局面与付法的指纹, 费用)。None＝没在列（不缓存）。
    static FAILED: std::cell::RefCell<Option<Vec<(u64, ManaCost)>>> = const { std::cell::RefCell::new(None) };
    /// 这一轮列合法动作里整套规划（快速方案＋搜索）算过的：(局面与付法的指纹, 一模一样的费用, 结果)。
    /// 同一张牌换个目标再校验，费用、付法都没变，不用把全场的来源再数一遍（[`Game::plan_known`]）。
    static PLANNED: std::cell::RefCell<Vec<(u64, ManaCost, Option<Payment>)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// 这一轮列合法动作里列过的「能先起动的来源」：(局面指纹＋费用要的颜色, 结果)。
    /// 每次规划都要在同一个局面上列一遍，场上一排要搜的来源时（Kinnan 让每个非地来源都多产一点）一轮列动作要列几百遍
    static OPTIONS: std::cell::RefCell<Vec<(u64, Vec<(ObjectId, usize, Option<Color>)>)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// 搜索里起动异能时，它自己的费用（印记的 {1}）只用快速方案付，不再套一层搜索
    static SEARCHING: Cell<bool> = const { Cell::new(false) };
}

struct SearchGuard;
impl SearchGuard {
    fn enter() -> Option<SearchGuard> {
        // 不能写 then_some(SearchGuard)：参数先构造，嵌套时那个守卫立刻析构、把标记清掉，搜索就一层套一层成了指数级
        SEARCHING.with(|s| (!s.replace(true)).then(|| SearchGuard))
    }
}
impl Drop for SearchGuard {
    fn drop(&mut self) {
        SEARCHING.with(|s| s.set(false));
    }
}

/// 这一段里的付费规划只走快速方案，不搜「先起动哪些来源」（也不查、不记本轮算过的结果）。
/// 已经在搜索里时照旧。
/// 现在是不是在搜索里（副本上的规划只走快速方案）。
pub(crate) fn searching() -> bool {
    SEARCHING.with(|s| s.get())
}

pub(crate) fn fast_only<T>(f: impl FnOnce() -> T) -> T {
    let _guard = SearchGuard::enter();
    f()
}

/// 一轮列合法动作期间开着付费失败缓存（嵌套的不重开，最外层结束时清掉）。
pub(crate) struct FailCacheScope(bool);

impl FailCacheScope {
    pub(crate) fn enter() -> FailCacheScope {
        FailCacheScope(FAILED.with(|f| {
            let mut f = f.borrow_mut();
            let fresh = f.is_none();
            if fresh {
                *f = Some(Vec::new());
            }
            fresh
        }))
    }
}

impl Drop for FailCacheScope {
    fn drop(&mut self) {
        if self.0 {
            FAILED.with(|f| *f.borrow_mut() = None);
            PLANNED.with(|f| f.borrow_mut().clear());
            OPTIONS.with(|f| f.borrow_mut().clear());
        }
    }
}

/// `big` 的要求不少于 `small`（每种颜色、无色、雪、总数都不少）：付不起 `small` 就一定付不起 `big`。
/// 只比没有混血／菲瑞克西亚符号、没有 X 的费用。
fn dominates(big: &ManaCost, small: &ManaCost) -> bool {
    let plain = |c: &ManaCost| c.shards.is_empty() && c.x == 0 && c.x_colors.is_empty() && !c.snow_any;
    plain(big) && plain(small)
        && (0..5).all(|i| big.colored[i] >= small.colored[i])
        && big.colorless >= small.colorless
        && big.snow >= small.snow
        && big.mana_value() >= small.mana_value()
}

/// 一份方案对花色目标的得分，和「定量的目标（某色至少几点）都凑齐了」：汇流这类越多越好的不算进凑齐，
/// 免得每次都搜满上限。花的颜色＝池里用的（先起动进池的那几点也在里面）加横置来源产的。
fn goal_score(goals: &[SpendGoal], p: &Payment) -> (i64, bool) {
    if goals.is_empty() {
        return (0, true);
    }
    let mut spent = [0u32; 5];
    for (i, n) in spent.iter_mut().enumerate() {
        *n = p.from_pool[i];
    }
    for (_, _, c) in &p.tap {
        if let Some(c) = c {
            spent[c.index()] += 1;
        }
    }
    let met = goals.iter().all(|g| match *g {
        SpendGoal::AtLeast(c, n) => spent[c.index()] >= n,
        SpendGoal::AnyAtLeast(n) => spent.iter().any(|&k| k >= n),
        SpendGoal::Distinct => true,
    });
    (spend_score(goals, &spent), met)
}

/// 快速方案直接用得上的法术力异能（和 `plan_once` 收来源的条件一致）。「加 {G}{W}」这种一串符号的每一点它都数得到
/// （[`ManaAbility::symbols`]）；另写的附带加法术力（「……再加一点」）要用时得先起动，不算。
pub(crate) fn fast_plan_handles(m: &ManaAbility) -> bool {
    let own = if m.symbols().is_some() { m.ext.extra_symbols as usize } else { 0 };
    let adds_more = m.ext.then.as_ref().is_some_and(|t| t.nodes.iter().skip(own).any(|n| matches!(n.effect, crate::card::Effect::AddMana { .. })));
    !adds_more
        && m.cost.tap_and_life().is_some()
        && match m.amount {
            0 => false,
            1 => matches!(m.produce, ManaProduce::Color(_) | ManaProduce::Colorless | ManaProduce::AnyColor | ManaProduce::AnyCombo | ManaProduce::OneOf(_) | ManaProduce::ComboOf(_) | ManaProduce::OneOfOrColorless(_)),
            _ => matches!(m.produce, ManaProduce::Color(_) | ManaProduce::Colorless),
        }
}

impl Game {
    pub(crate) fn plan_by_search(&self, player: PlayerId, cost: &ManaCost, exclude: &[ObjectId], opts: &PayOpts) -> Option<Payment> {
        // 「只能用某种来源的法术力」不搜（池里先起动的那几点来历对不上）。召集、即兴、掘穴、水弯照搜：
        // 先起动珍宝之类，剩下的再由快速方案连同召集／即兴／掘穴一起付
        // 宣告进攻／阻挡那一问挂着时付进攻、阻挡税（宣导、幽灵监狱）照样搜：副本上先把那一问撤了再起动
        let combat_question = matches!(self.awaiting, Some(crate::decision::Decision::DeclareAttackers { .. } | crate::decision::Decision::DeclareBlockers { .. }));
        if opts.mana_from.is_some() || (self.awaiting.is_some() && !combat_question) {
            return None;
        }
        // 已经在搜索里（副本上那一步只走快速方案）：别先把全场的上限粗算一遍再发现不用搜
        if SEARCHING.with(|s| s.get()) {
            return None;
        }
        if self.mana_upper_bound(player, exclude) + self.alt_payment_upper_bound(player, exclude, opts) < cost.min_mana(opts.phyrexian_life) {
            return None;
        }
        // 费用要的颜色场上根本产不出（手里的蓝咒语、桌上只有无色和绿）：不用开局面副本去试
        let needs = cost.colored.iter().enumerate().filter(|(_, &n)| n > 0).fold(0u8, |m, (i, _)| m | 1 << i);
        if needs != 0 && !opts.convoke && !cost.snow_any && needs & !self.reachable_colors(player) != 0 {
            return None;
        }
        let _guard = SearchGuard::enter()?;
        // 咒语在乎花了什么颜色（坚毅、「若支付过 {G}{G}」、汇流……，crate::casting::spend_goals）：先起动的那几点也往条件上凑
        let goals = opts.spell.map(|s| self.spend_goals(s)).unwrap_or_default();
        if self.search_options(self, player, exclude, cost, &goals, opts).is_empty() {
            return None;
        }
        // 同一轮列合法动作、同一局面同一付法下，更少的要求已经搜不出来：不用再开副本
        let key = FAILED.with(|f| f.borrow().is_some()).then(|| self.pay_fingerprint(player, exclude, opts));
        if let Some(k) = key {
            if FAILED.with(|f| f.borrow().as_ref().is_some_and(|v| v.iter().any(|(fk, c)| *fk == k && dominates(cost, c)))) {
                return None;
            }
        }
        let mut start = self.clone();
        start.mid = Default::default();
        start.awaiting = None;
        let mut nodes = 0;
        let mut best: Option<(i64, Payment)> = None;
        self.search_from(&start, player, cost, exclude, opts, &goals, &mut Vec::new(), &mut Vec::new(), &mut Vec::new(), &mut nodes, &mut best);
        let found = best.map(|(_, p)| p);
        if let (None, Some(k)) = (&found, key) {
            FAILED.with(|f| {
                if let Some(v) = f.borrow_mut().as_mut() {
                    if v.len() < 512 {
                        v.push((k, cost.clone()));
                    }
                }
            });
        }
        found
    }

    /// 快速方案付得起，但它按「横一个来源出它自己那几点」数：法术力闪光、春之心跳、野性成长这类横置时额外加的
    /// （[`Game::tap_mana_extras`]）它数不到，照着付就多横地、池里白多出几点。
    ///
    /// 这里在局面副本上把方案里会额外加的来源一个个先起动：每起动一个就按池里现有的重排一次快速方案，
    /// 直到剩下的不再用得到这类来源。先起动的记进 `pre`，真付费时照样先起动。不分叉，只开一个副本；
    /// 中途有任何一步要问人、起动不了或重排失败，就退回原方案。
    pub(crate) fn trim_with_tap_extras(&self, player: PlayerId, cost: &ManaCost, exclude: &[ObjectId], opts: &PayOpts, plan: Payment) -> Payment {
        let _s = mtg_meter::span("方案·额外加的少横");
        let combat_question = matches!(self.awaiting, Some(crate::decision::Decision::DeclareAttackers { .. } | crate::decision::Decision::DeclareBlockers { .. }));
        if plan.tap.len() < 2 || opts.mana_from.is_some() || (self.awaiting.is_some() && !combat_question) {
            return plan;
        }
        let boosted = |g: &Game, p: &Payment| p.tap.iter().copied().find(|&(s, _, _)| g.tap_mana_extras(player, s) > 0);
        if boosted(self, &plan).is_none() {
            return plan;
        }
        let Some(_guard) = SearchGuard::enter() else { return plan };
        let mut g = self.clone();
        g.mid = Default::default();
        g.awaiting = None;
        let mut cur = plan.clone();
        while let Some((source, index, color)) = boosted(&g, &cur) {
            // 方案里记的是「这一点算什么颜色」；只产固定一色的来源起动时不带颜色（activate_mana 的写法）
            let color = match g.mana_abilities_of(source).get(index).map(|m| &m.produce) {
                Some(ManaProduce::Color(_) | ManaProduce::Colorless) => None,
                _ => color,
            };
            if g.activate_mana(player, source, index, color).is_err() {
                return plan;
            }
            let Some(answers) = g.auto_pick_mana_cost(player, exclude) else { return plan };
            let split = g.auto_split_mana_combo(player, cost, None);
            if g.awaiting.is_some() || g.mid_pending() {
                return plan;
            }
            // 守卫开着：副本上这次重排只走快速方案，不会再套一层
            let Some(mut next) = g.plan_payment_opts(player, cost, exclude, opts) else { return plan };
            next.pre = cur.pre.clone();
            next.pre_picks = cur.pre_picks.clone();
            next.pre_splits = cur.pre_splits.clone();
            next.pre.push((source, index, color));
            next.pre_picks.push(answers);
            next.pre_splits.push(split);
            cur = next;
        }
        cur
    }

    /// 列合法动作期间，这笔费用在这个局面、这种付法下整套规划算没算过。返回 (算过的结果, 记账用的指纹)；
    /// 不在列合法动作、或正在搜索里（那里只走快速方案，付不出不等于真付不出）时不查也不记。
    ///
    /// 「{1}{W}：另一个目标生物获得系命」、手里一张「目标永久物」的戏法：四十几个目标各校验一遍，
    /// 每遍都把全场的法术力来源数一遍：场上几百个永久物、堆叠上几百个触发逐个结算时，每拿一次优先权都这样白算。
    pub(crate) fn plan_known(&self, player: PlayerId, cost: &ManaCost, exclude: &[ObjectId], opts: &PayOpts) -> (Option<Option<Payment>>, Option<u64>) {
        if SEARCHING.with(|s| s.get()) || !FAILED.with(|f| f.borrow().is_some()) {
            return (None, None);
        }
        let k = self.pay_fingerprint(player, exclude, opts) ^ self.awaiting.is_some() as u64;
        (PLANNED.with(|f| f.borrow().iter().find(|(fk, c, _)| *fk == k && c == cost).map(|(_, _, p)| p.clone())), Some(k))
    }

    pub(crate) fn note_plan(key: Option<u64>, cost: &ManaCost, plan: &Option<Payment>) {
        let Some(k) = key else { return };
        PLANNED.with(|f| {
            let mut v = f.borrow_mut();
            if v.len() < 512 {
                v.push((k, cost.clone(), plan.clone()));
            }
        });
    }

    /// 付费可行性取决于的那部分局面＋付法：战场上谁横着、归谁，池子，生命，坟场与手牌张数；排除的来源与付费选项。
    /// 列合法动作时各种宣告值的局面视图、协奏横过生物的视图各算各的。
    fn pay_fingerprint(&self, player: PlayerId, exclude: &[ObjectId], opts: &PayOpts) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        player.0.hash(&mut h);
        for &id in &self.battlefield {
            let o = self.obj(id);
            (id.0, o.tapped, o.controller.0).hash(&mut h);
        }
        let p = self.player(player);
        p.pool.counts().hash(&mut h);
        p.life.hash(&mut h);
        p.graveyard.len().hash(&mut h);
        p.hand.len().hash(&mut h);
        let mut ex: Vec<u32> = exclude.iter().map(|o| o.0).collect();
        ex.sort_unstable();
        ex.hash(&mut h);
        format!("{opts:?}").hash(&mut h);
        h.finish()
    }

    /// 深度优先找先起动哪几条。付得起的方案记进 `best`（花色目标得分高的留下）；花色目标都凑齐了（没有目标时第一个付得起的）
    /// 就停，返回 true。凑不齐就在节点上限内接着找（换一种颜色起动、再多起动一条），上限到了用找到的最好那个。
    #[allow(clippy::too_many_arguments)]
    fn search_from(&self, g: &Game, player: PlayerId, cost: &ManaCost, exclude: &[ObjectId], opts: &PayOpts, goals: &[SpendGoal], path: &mut Vec<(ObjectId, usize, Option<Color>)>, picks: &mut Vec<Vec<Vec<ObjectId>>>, splits: &mut Vec<Option<Vec<i32>>>, nodes: &mut u32, best: &mut Option<(i64, Payment)>) -> bool {
        for (source, index, color) in self.search_options(g, player, exclude, cost, goals, opts) {
            if *nodes >= MAX_NODES {
                return false;
            }
            // 已经起动满几种了：只许接着起动同一种
            path.push((source, index, color));
            let too_deep = self.search_kinds(path) > MAX_DEPTH;
            path.pop();
            if too_deep {
                continue;
            }
            *nodes += 1;
            // 起动它之前先横置进池的那几步：要池里先有法术力才划算的（末日立方），见 float_for_pool
            let mut floats = {
                let _s = mtg_meter::span("搜索·先横进池");
                self.float_for_pool(g, player, source, index, cost, exclude, opts)
            };
            if self.search_step(g, player, cost, exclude, opts, goals, path, picks, splits, nodes, best, (source, index, color), std::mem::take(&mut floats)) {
                return true;
            }
            // 起动费用（棱镜、印记的 {1}）默认由快速方案挑谁付，它按手牌保颜色，可能正好挑走这笔费用要的那块地。
            // 这条路付不出时换别的来源先横进池去付：记进 path，真付费时照样先横
            if best.is_none() {
                for alt in self.cost_float_choices(g, player, source, index, cost, exclude) {
                    if *nodes >= MAX_NODES {
                        return false;
                    }
                    *nodes += 1;
                    if self.search_step(g, player, cost, exclude, opts, goals, path, picks, splits, nodes, best, (source, index, color), alt) {
                        return true;
                    }
                    if best.is_some() {
                        break;
                    }
                }
            }
        }
        false
    }

    /// 起动费用要法术力的来源，换谁先横进池去付这笔起动费用的几种候选。不用费用要的颜色的来源排前面；
    /// 只要一点的一种来源试一个，要几点的只试最不碍事的那几个（搜索节点有上限）。
    fn cost_float_choices(&self, g: &Game, player: PlayerId, source: ObjectId, index: usize, cost: &ManaCost, exclude: &[ObjectId]) -> Vec<Vec<(ObjectId, usize, Option<Color>)>> {
        let n = g.mana_abilities_of(source).get(index).map_or(0, |m| m.cost.mana.mana_value()) as usize;
        if n == 0 {
            return Vec::new();
        }
        let wanted = |c: Color| cost.colored[c.index()] > 0 || cost.shards.iter().any(|s| s.colors().contains(&c));
        let mut steps: Vec<(bool, (ObjectId, usize, Option<Color>))> = g
            .battlefield
            .iter()
            .filter(|&&id| id != source && !exclude.contains(&id))
            .filter_map(|&id| g.float_step(player, id, cost))
            .map(|step| {
                let fixed = g.mana_abilities_of(step.0).get(step.1).and_then(|m| match m.produce {
                    ManaProduce::Color(c) => Some(c),
                    _ => None,
                });
                (step.2.or(fixed).is_some_and(wanted), step)
            })
            .collect();
        steps.sort_by_key(|s| s.0);
        let steps: Vec<_> = steps.into_iter().map(|s| s.1).collect();
        if n > 1 {
            return if steps.len() >= n { vec![steps[..n].to_vec()] } else { Vec::new() };
        }
        let mut seen: Vec<&str> = Vec::new();
        let mut out = Vec::new();
        for step in steps {
            let name = g.obj(step.0).def.name.as_str();
            if !seen.contains(&name) {
                seen.push(name);
                out.push(vec![step]);
            }
        }
        out
    }

    /// 搜索的一步：先横 `floats`，再起动 `option`，付得起就记下，付不起再往下找。找齐了返回 true。
    #[allow(clippy::too_many_arguments)]
    fn search_step(&self, g: &Game, player: PlayerId, cost: &ManaCost, exclude: &[ObjectId], opts: &PayOpts, goals: &[SpendGoal], path: &mut Vec<(ObjectId, usize, Option<Color>)>, picks: &mut Vec<Vec<Vec<ObjectId>>>, splits: &mut Vec<Option<Vec<i32>>>, nodes: &mut u32, best: &mut Option<(i64, Payment)>, option: (ObjectId, usize, Option<Color>), mut floats: Vec<(ObjectId, usize, Option<Color>)>) -> bool {
        let (source, index, color) = option;
        let Some((mut next, mut answers, mut split)) = Self::activate_after(g, player, &floats, source, index, color, cost, exclude) else { return false };
        if floats.is_empty() {
            // 费用里献掉／放逐掉的那张自己还能横置产法术力（挥霍资源献地、祭坛献法术力生物）：先横它拿一点再献。
            // 换成先横之后挑的还得是同一批，不然照原样
            let spent: Vec<_> = answers.iter().flatten().copied().filter(|&c| !next.is_on_battlefield(c)).filter_map(|c| g.float_step(player, c, cost)).collect();
            if !spent.is_empty() {
                if let Some((n2, a2, s2)) = Self::activate_after(g, player, &spent, source, index, color, cost, exclude).filter(|(_, a2, _)| *a2 == answers) {
                    (next, answers, split, floats) = (n2, a2, s2, spent);
                }
            }
        }
        let steps = floats.len() + 1;
        for &f in &floats {
            path.push(f);
            picks.push(Vec::new());
            splits.push(None);
        }
        path.push((source, index, color));
        picks.push(answers);
        splits.push(split);
        let mut done = false;
        if let Some(mut p) = next.plan_payment_opts(player, cost, exclude, opts) {
            p.pre = path.clone();
            p.pre_picks = picks.clone();
            p.pre_splits = splits.clone();
            let (score, met) = goal_score(goals, &p);
            if best.as_ref().is_none_or(|(s, _)| score > *s) {
                *best = Some((score, p));
            }
            done = met;
        }
        if !done && path.len() < MAX_STEPS {
            done = self.search_from(&next, player, cost, exclude, opts, goals, path, picks, splits, nodes, best);
        }
        for _ in 0..steps {
            path.pop();
            picks.pop();
            splits.pop();
        }
        done
    }

    /// 在 `g` 的副本上先照 `floats` 横置进池，再起动 `source` 的这条，费用里要挑的、起动后要分的都自动答掉。
    /// 中途有一步起动不了或要问人就返回 None。
    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    pub(crate) fn activate_after(g: &Game, player: PlayerId, floats: &[(ObjectId, usize, Option<Color>)], source: ObjectId, index: usize, color: Option<Color>, cost: &ManaCost, exclude: &[ObjectId]) -> Option<(Game, Vec<Vec<ObjectId>>, Option<Vec<i32>>)> {
        let _s = mtg_meter::span("搜索·副本上起动");
        let mut next = g.clone();
        for &(s, i, c) in floats {
            next.activate_mana(player, s, i, c).ok()?;
            if next.awaiting.is_some() || next.mid_pending() {
                return None;
            }
        }
        next.activate_mana(player, source, index, color).ok()?;
        let answers = next.auto_pick_mana_cost(player, exclude)?;
        // 「起动后再分」（滤色地、颜色任意组合）：按这次费用还缺的颜色分
        let split = next.auto_split_mana_combo(player, cost, None);
        (next.awaiting.is_none() && !next.mid_pending()).then_some((next, answers, split))
    }

    /// `c` 现在只要横置就能白拿一点法术力（不疼、不限用途、不用再付别的）：返回起动它的那一步，任选颜色的挑费用要的。
    fn float_step(&self, player: PlayerId, c: ObjectId, cost: &ManaCost) -> Option<(ObjectId, usize, Option<Color>)> {
        let o = self.obj(c);
        if !self.is_on_battlefield(c) || o.controller != player || o.tapped || self.summoning_sick_for_abilities(c) {
            return None;
        }
        let wanted = |col: &Color| cost.colored[col.index()] > 0 || cost.shards.iter().any(|s| s.colors().contains(col));
        let (i, m) = self.mana_abilities_of(c).into_iter().enumerate().find(|(_, m)| fast_plan_handles(m) && m.cost.tap_and_life() == Some(0) && m.ext.restrict.is_none())?;
        let color = match &m.produce {
            ManaProduce::AnyColor | ManaProduce::AnyCombo => Some(Color::ALL.into_iter().find(wanted).unwrap_or(Color::W)),
            ManaProduce::OneOf(l) | ManaProduce::ComboOf(l) | ManaProduce::OneOfOrColorless(l) => l.iter().find(|col| wanted(col)).or(l.first()).copied(),
            _ => None,
        };
        Some((c, i, color))
    }

    /// 「池里每种没用掉的法术力翻倍」（末日立方）：空着池起动等于白付 {3}。起动前先把别的来源横进池：
    /// 照快速方案的先后一个个横，横到「再起动它就付得起」为止，返回要先横的那几步；凑不出返回空。
    #[allow(clippy::too_many_arguments)]
    fn float_for_pool(&self, g: &Game, player: PlayerId, source: ObjectId, index: usize, cost: &ManaCost, exclude: &[ObjectId], opts: &PayOpts) -> Vec<(ObjectId, usize, Option<Color>)> {
        let doubles = g.mana_abilities_of(source).get(index).is_some_and(|m| matches!(&m.produce, ManaProduce::Special(s) if **s == crate::casting::mana_produce::SpecialMana::DoublePool));
        if !doubles {
            return Vec::new();
        }
        let mut ex = exclude.to_vec();
        ex.push(source);
        let cap = g.mana_upper_bound(player, &ex).min(MAX_STEPS as u32 - 1);
        // 别的来源最多横得出几点：点数越多越难付，二分（从前从 23 往下一个个试，每搜一个节点白算十来遍）
        let plain = |m: u32| g.plan_payment_opts(player, &ManaCost { generic: m, ..ManaCost::default() }, &ex, &PayOpts::default());
        let (mut most, mut hi) = (0u32, cap);
        while most < hi {
            let mid = most + (hi - most).div_ceil(2);
            if plain(mid).is_some() {
                most = mid;
            } else {
                hi = mid - 1;
            }
        }
        let Some(all) = (most > 0).then(|| plain(most)).flatten() else { return Vec::new() };
        let mut taps: Vec<(ObjectId, usize, Option<Color>)> = Vec::new();
        for &(s, _, _) in &all.tap {
            if !taps.iter().any(|t| t.0 == s) {
                taps.extend(g.float_step(player, s, cost));
            }
        }
        let pays = |k: usize, cost: &ManaCost, opts: &PayOpts| Self::activate_after(g, player, &taps[..k], source, index, None, cost, exclude).is_some_and(|(t, _, _)| t.plan_payment_opts(player, cost, exclude, opts).is_some());
        // 先看全横进池再翻倍够不够。横进池的越多、翻倍后总数越多：全横了连「同样点数、不挑颜色」都付不出，
        // 少横几个更付不出：不用一个个试（付不起的费用以前每次都把这一排地从一个试到全部，每试一个开一个局面副本）
        if taps.is_empty() {
            return Vec::new();
        }
        if !pays(taps.len(), cost, opts) {
            let any_color = ManaCost { generic: cost.min_mana(opts.phyrexian_life), ..ManaCost::default() };
            let any_opts = PayOpts { phyrexian_life: 0, ..opts.clone() };
            if !pays(taps.len(), &any_color, &any_opts) {
                return Vec::new();
            }
            // 点数够、颜色不对（任选颜色的来源全横成了同一色）：少横几个也许行，照旧一个个试
            return (1..taps.len()).find(|&k| pays(k, cost, opts)).map_or(Vec::new(), |k| taps[..k].to_vec());
        }
        // 全横付得起：二分找最少要横几个
        let (mut lo, mut hi) = (1usize, taps.len());
        while lo < hi {
            let mid = (lo + hi) / 2;
            if pays(mid, cost, opts) {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        taps[..lo].to_vec()
    }

    /// 这条路上起动了几种来源。同名同一条异能连着起动的算一种：
    /// 它们一模一样，接着起动下一个不分叉，深度上限只该管「换一种来源」。
    fn search_kinds(&self, path: &[(ObjectId, usize, Option<Color>)]) -> usize {
        let kind = |&(s, i, _): &(ObjectId, usize, Option<Color>)| (&self.obj(s).def.name, i);
        // 先横进池的普通来源（float_step）不算一种：它们只是把本来就要横的地提前横了
        let plain = |&(s, i, _): &(ObjectId, usize, Option<Color>)| self.mana_abilities_of(s).get(i).is_some_and(|m| fast_plan_handles(m) && m.cost.tap_and_life() == Some(0));
        let slow: Vec<(ObjectId, usize, Option<Color>)> = path.iter().copied().filter(|p| !plain(p)).collect();
        1 + slow.windows(2).filter(|w| kind(&w[0]) != kind(&w[1])).count()
    }

    /// 先起动的法术力异能费用里要挑牌牺牲（「牺牲一个珍宝：……」、祭坛）：先拿非生物衍生物（珍宝、线索、食物），
    /// 再拿衍生生物（奥札奇子嗣、幼生），再是非衍生物（已横置的先、法术力值低的先），异能来源自己最后。献自己的生物来源照样起动：
    /// 搜索把要牺牲的来源排在最后，横地付得起就不会动它们。返回每一问挑了哪几张（记进 `Payment::pre_picks`，pay_mana 照着答）；挑不出来返回 None。
    pub(crate) fn auto_pick_mana_cost(&mut self, player: PlayerId, exclude: &[ObjectId]) -> Option<Vec<Vec<ObjectId>>> {
        let mut answers = Vec::new();
        for _ in 0..8 {
            let Some(crate::decision::Decision::PickCards { player: who, source, purpose: crate::decision::Purpose::ManaAbilityCost, options, min, max, .. }) = self.awaiting.clone() else { return Some(answers) };
            if who != player {
                return None;
            }
            let mut tokens: Vec<ObjectId> = options.iter().copied().filter(|c| !exclude.contains(c)).collect();
            // 异能来源自己（探矿者、祭坛上的出口）排最后
            // 同一类里已经横置的先拿：它这回合的用处已经用掉了
            tokens.sort_by_key(|&c| (Some(c) == source, !self.obj(c).token, self.is_creature(c), !self.obj(c).tapped, self.mana_value_of(c), c));
            if tokens.len() < min {
                return None;
            }
            tokens.truncate(min);
            self.awaiting = None;
            if self.answer_mana_cost_pick(&options, min, max, tokens.clone()).is_err() {
                return None;
            }
            answers.push(tokens);
        }
        self.awaiting.is_none().then_some(answers)
    }

    /// 真付费时重放搜索记下的挑法（`Payment::pre_picks`）。
    pub(crate) fn replay_mana_cost_picks(&mut self, answers: &[Vec<ObjectId>]) {
        for cards in answers {
            let Some(crate::decision::Decision::PickCards { purpose: crate::decision::Purpose::ManaAbilityCost, options, min, max, .. }) = self.awaiting.clone() else { return };
            self.awaiting = None;
            let _ = self.answer_mana_cost_pick(&options, min, max, cards.clone());
        }
    }

    /// 在局面 `g` 上能先起动的、快速方案用不上的法术力异能。任选颜色的只留费用要的颜色（只要通用的留一种）；
    /// 一模一样的来源（两个珍宝）只试一个；不献祭的排在前面；同样代价的，花色目标要的颜色（`goals`）排在前面。
    fn search_options(&self, g: &Game, player: PlayerId, exclude: &[ObjectId], cost: &ManaCost, goals: &[SpendGoal], opts: &PayOpts) -> Vec<(ObjectId, usize, Option<Color>)> {
        // 结果只随局面、排除的来源、费用要哪几色（有没有有色）、花色目标变：同一轮列动作里算过就照用
        let key = FAILED.with(|f| f.borrow().is_some()).then(|| {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            // 付法要带上：给谁付（咒语／异能）决定限用途的来源列不列
            g.pay_fingerprint(player, exclude, opts).hash(&mut h);
            for &id in &g.battlefield {
                g.obj(id).counters.iter().collect::<Vec<_>>().hash(&mut h);
            }
            let wanted: Vec<bool> = Color::ALL.into_iter().map(|c| cost.colored[c.index()] > 0 || cost.shards.iter().any(|s| s.colors().contains(&c))).collect();
            (wanted, cost.colored.iter().any(|&n| n > 0), format!("{goals:?}")).hash(&mut h);
            h.finish()
        });
        if let Some(k) = key {
            if let Some(hit) = OPTIONS.with(|o| o.borrow().iter().find(|(ok, _)| *ok == k).map(|(_, v)| v.clone())) {
                return hit;
            }
        }
        let out = self.search_options_fresh(g, player, exclude, cost, goals, opts);
        if let Some(k) = key {
            OPTIONS.with(|o| {
                let mut o = o.borrow_mut();
                if o.len() < 512 {
                    o.push((k, out.clone()));
                }
            });
        }
        out
    }

    fn search_options_fresh(&self, g: &Game, player: PlayerId, exclude: &[ObjectId], cost: &ManaCost, goals: &[SpendGoal], opts: &PayOpts) -> Vec<(ObjectId, usize, Option<Color>)> {
        let _s = mtg_meter::span("搜索·列可先起动的");
        // 只留有「快速方案用不上的法术力异能」的来源，再去问它们起动得了哪几条：一排基本地、法术力妖精不用逐个查
        // 谁能起动、费用付不付得起（每搜一个节点都要列一遍）。场上没有「横置时额外加法术力」的触发时也不用逐个去数
        let extras_exist = g.any_tap_mana_extras();
        let needs_search = |s: ObjectId| g.mana_abilities_of(s).iter().any(|ma| ma.ext.script.is_none() && !(fast_plan_handles(ma) && !(ma.cost.tap && extras_exist && g.tap_mana_extras(player, s) > 0)));
        // 别的区起动的（手里放逐灵魂向导出一点）也列：只在快速方案付不起时才搜到这里，所以只有不放逐它就付不起时才会用掉
        let off_zone = g.off_zone_mana_sources(player);
        let sources: Vec<ObjectId> = g.battlefield.iter().chain(off_zone.iter()).copied().filter(|s| !exclude.contains(s) && needs_search(*s)).collect();
        let wanted = |c: Color| cost.colored[c.index()] > 0 || cost.shards.iter().any(|s| s.colors().contains(&c));
        let mut out: Vec<(ObjectId, usize, Option<Color>, u32)> = Vec::new();
        let mut seen: Vec<(String, usize, Option<Color>)> = Vec::new();
        let mut first_color: Vec<(ObjectId, usize)> = Vec::new();
        for a in g.mana_actions_from(player, &sources) {
            let Action::ActivateMana { source, index, color } = a else { continue };
            let Some(ma) = g.mana_abilities_of(source).into_iter().nth(index) else { continue };
            // 产多少事先不知道的（掷骰、掷硬币、看别人付不付）：在副本上试等于偷看结果，不拿来付费
            // 只能如同瞬间般起动的（狮眼钻）：付费途中没有优先权，不能起动
            if ma.ext.script.is_some() || ma.ext.instant_speed {
                continue;
            }
            // 产出的法术力付不了这笔（食物链「只能用来施放生物咒语」给鹏洛客付费）：起动了只是白献白放逐，
            // 和珍宝同档时还排在它前面，会把一排生物放逐掉再去横珍宝
            if !g.mana_usable_opts(source, &ma, opts) {
                continue;
            }
            // 横置它会再额外加法术力的（野性成长贴着的地）：快速方案只数得到它自己那一点，要先起动
            if fast_plan_handles(&ma) && !(ma.cost.tap && extras_exist && g.tap_mana_extras(player, source) > 0) {
                continue;
            }
            if let Some(c) = color {
                // 产量随所选颜色变的（尼索斯献力）：产量最高的那一色即使不在费用有色符号里也要保留，否则用高献力色付通用或异色咒语会被剪枝掉
                let best_amount = ma.ext.color_amounts.is_some_and(|n| {
                    n[c.index()] > 0 && Color::ALL.into_iter().max_by_key(|k| (n[k.index()], std::cmp::Reverse(k.index()))) == Some(c)
                });
                if !wanted(c) && !best_amount {
                    if first_color.contains(&(source, index)) || cost.colored.iter().any(|&n| n > 0) {
                        continue;
                    }
                    first_color.push((source, index));
                }
            }
            let key = (g.obj(source).def.name.clone(), index, color);
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            let consumes = ma.cost.parts.iter().filter(|p| !matches!(p, CostPart::PayLife(_))).count() as u32;
            out.push((source, index, color, consumes * 10 + ma.cost.mana.mana_value()));
        }
        let goal_color = |c: Option<Color>| c.is_some_and(|c| goals.iter().any(|g| match *g {
            SpendGoal::AtLeast(x, _) => x == c,
            SpendGoal::AnyAtLeast(_) | SpendGoal::Distinct => true,
        }));
        out.sort_by_key(|o| (o.3, !goal_color(o.2)));
        out.into_iter().map(|(s, i, c, _)| (s, i, c)).collect()
    }

    /// 这位牌手横置 `source` 产法术力时，有几条「额外加法术力」的触发会跟着立即结算（605.1b）：
    /// 野性成长、乌托邦蔓生这类贴在地上的，春之花这类管一类地的，法术力之焰这类管所有地的。
    /// 产两倍那种是替代效果，已经改在法术力异能本身上（replace_mana_ability），不在这里数。
    /// 场上有没有「横置产法术力时额外加」的触发（不看管不管得到哪个来源）。没有时 [`Game::tap_mana_extras`] 一律是 0。
    pub(crate) fn any_tap_mana_extras(&self) -> bool {
        self.ability_sources().into_iter().any(|src| {
            let taps = |t: &crate::card::TriggerDef| t.is_mana_trigger();
            self.obj(src).def.triggers.iter().any(taps) || self.chars(src).granted.iter().any(|g| matches!(g, crate::card::activated::Granted::Trigger(t) if taps(t)))
        })
    }

    pub(crate) fn tap_mana_extras(&self, player: PlayerId, source: ObjectId) -> u32 {
        use crate::card::trigger::TriggerMode;
        let mut n = 0;
        for src in self.ability_sources() {
            let removed = self.chars(src).abilities_removed;
            let printed = self.obj(src).def.triggers.len();
            let granted: Vec<crate::card::TriggerDef> = self
                .chars(src)
                .granted
                .iter()
                .filter_map(|g| match g {
                    crate::card::activated::Granted::Trigger(t) => Some(t.clone()),
                    _ => None,
                })
                .collect();
            let you = self.obj(src).controller;
            for (i, t) in self.obj(src).def.triggers.iter().chain(granted.iter()).enumerate() {
                if (removed && i < printed) || !t.is_mana_trigger() || !t.zones.contains(&self.obj(src).zone) {
                    continue;
                }
                let TriggerMode::TapsForMana { valid, activator } = &t.mode else { continue };
                if valid.as_ref().map_or(true, |v| self.card_matches(v, source, src, you)) && activator.as_ref().map_or(true, |v| self.player_matches_from(v, player, you, Some(src))) {
                    // 「多触发一次」也管触发式法术力异能（永恒回响），和 collect_triggers 里立即结算的那几次对齐
                    let ctx = crate::state::TriggerCtx { card: Some(source), player: Some(player), ..Default::default() };
                    n += 1 + self.stx_extra_triggers(src, &t.mode, &ctx, &crate::events::Event::TappedForMana { card: source, player }) as u32;
                }
            }
        }
        n
    }

    /// 搜索最多可能弄到哪几色（五色位掩码）：池里的、这位牌手战场上法术力异能（连附带加的）、横置时额外加法术力的触发。
    /// 只用来跳过明显付不出的颜色；颜色要到起动时才定的（任选、选过的色、反射……）一律算五色全有。
    fn reachable_colors(&self, player: PlayerId) -> u8 {
        const ALL: u8 = 0b1_1111;
        let of = |p: &ManaProduce| -> u8 {
            match p {
                ManaProduce::Color(c) => 1 << c.index(),
                ManaProduce::Colorless => 0,
                ManaProduce::OneOf(l) | ManaProduce::ComboOf(l) | ManaProduce::OneOfOrColorless(l) => l.iter().fold(0, |m, c| m | 1 << c.index()),
                _ => ALL,
            }
        };
        let of_effect = |e: &crate::card::Effect| match e {
            crate::card::Effect::AddMana { produce, .. } => of(produce),
            _ => ALL,
        };
        let pool = self.player(player).pool.counts();
        let mut mask = (0..5).filter(|&i| pool[i] > 0).fold(0u8, |m, i| m | 1 << i);
        // 海盗行为能横别人的地：不剪
        if self.player_has(player, &crate::card::Keyword::Piracy) {
            return ALL;
        }
        let off_zone = self.off_zone_mana_sources(player);
        for &id in self.battlefield.iter().filter(|&&id| self.obj(id).controller == player).chain(off_zone.iter()) {
            for m in self.mana_abilities_of(id).into_iter().filter(|m| m.ext.zone.is_none_or(|z| z == self.obj(id).zone)) {
                mask |= of(&m.produce);
                if let Some(t) = &m.ext.then {
                    mask |= t.nodes.iter().filter(|n| matches!(n.effect, crate::card::Effect::AddMana { .. })).fold(0, |a, n| a | of_effect(&n.effect));
                }
            }
        }
        for src in self.ability_sources() {
            let granted = self.chars(src).granted.iter().filter_map(|g| match g {
                crate::card::activated::Granted::Trigger(t) => Some(t.clone()),
                _ => None,
            });
            for t in self.obj(src).def.triggers.iter().cloned().chain(granted) {
                if t.ext.immediate {
                    mask |= t.ability.nodes.iter().fold(0, |a, n| a | of_effect(&n.effect));
                }
            }
        }
        mask
    }

    /// 召集、即兴、掘穴、水弯最多能顶几点（粗算：未横置的生物／神器、坟场张数）。
    fn alt_payment_upper_bound(&self, player: PlayerId, exclude: &[ObjectId], opts: &PayOpts) -> u32 {
        let untapped = |f: &dyn Fn(ObjectId) -> bool| {
            self.battlefield.iter().filter(|&&id| !exclude.contains(&id) && self.obj(id).controller == player && !self.obj(id).tapped && f(id)).count() as u32
        };
        let mut n = 0;
        if opts.convoke {
            n += untapped(&|id| self.is_creature(id));
        }
        if opts.improvise {
            n += untapped(&|id| self.chars(id).is(crate::card::CardType::Artifact));
        }
        if opts.waterbend > 0 {
            n += opts.waterbend.min(untapped(&|id| self.is_creature(id) || (!opts.waterbend_creatures_only && self.chars(id).is(crate::card::CardType::Artifact))));
        }
        if opts.delve {
            n += self.player(player).graveyard.len() as u32;
        }
        n
    }

    /// 粗算最多能弄到几点法术力（池里的＋每个来源产得最多的那条）。只用来跳过明显付不起的。
    pub(crate) fn mana_upper_bound(&self, player: PlayerId, exclude: &[ObjectId]) -> u32 {
        let _s = mtg_meter::span("法术力上限粗算");
        let mut n = self.player(player).pool.total();
        // 别人的来源不算（海盗行为能横别人的地：照旧全算）
        let piracy = self.player_has(player, &crate::card::Keyword::Piracy);
        for &id in self.battlefield.iter().filter(|&&id| !exclude.contains(&id) && (piracy || self.obj(id).controller == player)) {
            let tapped = self.obj(id).tapped;
            // 横置产法术力时额外加的（每条触发按至少一点算）
            let extras = if tapped { 0 } else { self.tap_mana_extras(player, id) };
            n += extras;
            n += self
                .mana_abilities_of(id)
                .iter()
                .filter(|m| !(m.cost.tap && tapped) && m.ext.script.is_none())
                .map(|m| {
                    // 附带再加的（karoo 的第二点）：每条按至多 amount 点粗算
                    let more = m.ext.then.as_ref().map_or(0, |t| t.nodes.iter().filter(|n| matches!(n.effect, crate::card::Effect::AddMana { .. })).count() as u32);
                    let base = match &m.produce {
                        ManaProduce::Special(_) => 99,
                        ManaProduce::AnyDifferent(k) => m.amount.max(1) * k * 5,
                        _ => m.amount.max(1),
                    };
                    // 不用横置、牺牲别的永久物的（「牺牲一个鬼怪：加 {R}」、祭坛）能起动好几次：有几份可献的就算几次。
                    // 原来只数衍生物：场上是三个非衍生物生物时祭坛只算一次，费用超过两点的牌一律判成付不起
                    let times = if !m.cost.tap && !m.cost.untap && m.cost.parts.iter().any(|p| matches!(p, CostPart::Sacrifice { .. })) {
                        m.cost
                            .parts
                            .iter()
                            .filter_map(crate::casting::costs::pick_spec)
                            .map(|spec| self.pick_candidates(player, id, &spec).iter().filter(|t| !exclude.contains(t)).count() / spec.n.max(1))
                            .min()
                            .unwrap_or(1)
                            .max(1) as u32
                    } else {
                        1
                    };
                    (base + more * m.amount.max(1)) * times
                })
                .max()
                .unwrap_or(0);
        }
        // 别的区起动的（手里的灵魂向导）：每条按它产的点数算
        for id in self.off_zone_mana_sources(player).into_iter().filter(|id| !exclude.contains(id)) {
            let zone = self.obj(id).zone;
            let life = self.player(player).life.max(0) as u32;
            n += self
                .obj(id)
                .def
                .mana_abilities
                .iter()
                .filter(|m| m.ext.zone == Some(zone) && m.ext.script.is_none())
                .map(|m| {
                    // 只付生命、不横置的（魔力通道留下的效果「付 1 点生命：加 {C}」）能反复起动：付得起几次算几次（留 1 点不自杀）
                    let only_life: Option<u32> = (!m.cost.tap && !m.cost.untap && m.cost.mana.is_free() && !m.cost.parts.is_empty())
                        .then(|| m.cost.parts.iter().map(|p| if let CostPart::PayLife(k) = p { Some(*k) } else { None }).sum::<Option<u32>>())
                        .flatten();
                    let times = match only_life {
                        Some(k) if k > 0 && !self.stx_cant_pay_life(player) => (life.saturating_sub(1) / k).max(1),
                        _ => 1,
                    };
                    m.amount.max(1) * times
                })
                .max()
                .unwrap_or(0);
        }
        n
    }
}
