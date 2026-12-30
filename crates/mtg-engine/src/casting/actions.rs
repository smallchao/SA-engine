//! 合法动作、施放（601）、起动（602）、法术力异能（605）与付费。
//! 「能不能做」只有这一处答案：界面点亮、AI 候选、提交校验都用它。

use std::sync::Arc;

use crate::card::ability::{Effect, Node, TargetSlot};
use crate::card::filter::valid::ValidExpr;
use crate::card::{Ability, Activated, CardType, Cost, CostPart, Defined, Keyword, ManaAbility, ManaProduce, StaticDef, Who};
use crate::decision::{Action, Choices, Decision, EngineError};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::mana::{Color, ManaPool};
use crate::pipeline::MoveOpts;
use crate::state::{Game, StackItem, Target, TriggerCtx, Zone};

/// 一条法术力异能起动一次最多产几点。规则上可以任意多，但法术力池逐点记、AI 推演要整局复制：
/// 一排翻三倍（Doppelgang 复制 Nyxbloom Ancient）能算出几十亿点，不封顶会把引擎撑死；实战付费用不到这么多
pub const MANA_AMOUNT_CAP: u32 = 1000;

pub use crate::casting::costs::Payment;

/// 枚举合法动作时每张牌最多列这么多种选法（目标组合 × X × 模式……）。提交的动作不受这个限制，单独校验。
const ENUM_CAP_DEFAULT: usize = 48;

thread_local! {
    static ENUM_CAP_NOW: std::cell::Cell<usize> = const { std::cell::Cell::new(ENUM_CAP_DEFAULT) };
}

/// 当前的枚举上限：平时 48；真人点了某张牌、要把这张牌的选法列全时临时放宽（[`Game::legal_actions_of_card`]）。
pub(crate) fn enum_cap() -> usize {
    ENUM_CAP_NOW.with(|c| c.get())
}

/// 真人点了一张牌、正在把它的选法列全（[`Game::legal_actions_of_card`]）：挑牌费用的候选也要列全，
/// 不能只给前几个（同名衍生物一多，后面的就选不到了）。
/// 临时放宽枚举上限，离开作用域还原（中途 panic 被 sidecar 接住也会还原，不然这条线程以后都按 4096 枚举）。
struct CapScope(usize);

impl CapScope {
    fn set(cap: usize) -> CapScope {
        CapScope(ENUM_CAP_NOW.with(|c| c.replace(cap)))
    }
}

impl Drop for CapScope {
    fn drop(&mut self) {
        ENUM_CAP_NOW.with(|c| c.set(self.0));
    }
}

thread_local! {
    static GLANCE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// 正在「扫一眼」（[`Game::legal_actions_glance`]）：每张牌找到第一种合法选法就停。
pub(crate) fn glancing() -> bool {
    GLANCE.with(|g| g.get())
}

/// 一张牌一种施放办法最多列几种选法：扫一眼时一种就够，平时按枚举上限。
pub(crate) fn ways_cap() -> usize {
    if glancing() { 1 } else { enum_cap() }
}

struct GlanceScope(bool);

impl Drop for GlanceScope {
    fn drop(&mut self) {
        GLANCE.with(|g| g.set(self.0));
    }
}

thread_local! {
    /// 列合法动作时刚由 [`Game::target_combos`] 在同一个局面上列出来的那组目标：(来源, 目标, X)。
    static LISTED: std::cell::RefCell<Option<(ObjectId, Vec<Vec<Target>>, u32)>> = const { std::cell::RefCell::new(None) };
}

/// 枚举里「这组目标是刚列出来的」的记号。[`Game::check_targets`] 见到它就不再把每个目标位的合法目标重新找一遍：
/// 那一遍要过全场每个永久物，四十几组目标各找一遍，场上几百个永久物时列一次动作就是几百毫秒。
/// 个数、形状、跨目标位的附加限制照查；真提交时没有这个记号，整套照查。
pub(crate) struct ListedTargets(Option<(ObjectId, Vec<Vec<Target>>, u32)>);

impl ListedTargets {
    pub(crate) fn enter(source: ObjectId, targets: &[Vec<Target>], x: u32) -> ListedTargets {
        ListedTargets(LISTED.with(|l| l.replace(Some((source, targets.to_vec(), x)))))
    }

    fn covers(source: ObjectId, targets: &[Vec<Target>], x: u32) -> bool {
        LISTED.with(|l| l.borrow().as_ref().is_some_and(|(s, t, lx)| *s == source && *lx == x && t == targets))
    }
}

impl Drop for ListedTargets {
    fn drop(&mut self) {
        LISTED.with(|l| *l.borrow_mut() = self.0.take());
    }
}

thread_local! {
    /// 钉住的模式与头几个目标位（[`Game::legal_actions_of_card_pinned`]）
    static PINNED: std::cell::RefCell<Option<(Vec<usize>, Vec<Vec<Target>>)>> = const { std::cell::RefCell::new(None) };
}

struct PinScope(Option<(Vec<usize>, Vec<Vec<Target>>)>);

impl Drop for PinScope {
    fn drop(&mut self) {
        PINNED.with(|p| *p.borrow_mut() = self.0.take());
    }
}

/// 钉住了模式：施放的枚举只列这一组模式。
pub(crate) fn pinned_modes() -> Option<Vec<usize>> {
    PINNED.with(|p| p.borrow().as_ref().map(|(m, _)| m.clone()))
}

/// 第 `si` 个目标位钉住的那组目标（排过序）。
fn pinned_slot(si: usize) -> Option<Vec<Target>> {
    PINNED.with(|p| {
        p.borrow().as_ref().and_then(|(_, t)| t.get(si)).map(|t| {
            let mut t = t.clone();
            t.sort();
            t
        })
    })
}

pub(crate) fn enum_wide() -> bool {
    enum_cap() > ENUM_CAP_DEFAULT
}

/// 起动校验卡在费用上的两句话（[`Game::barred_abilities_of_card`] 靠它们分「费用付不起」与「法术力不够」）
const NO_COST: &str = "费用付不起";
const NO_MANA: &str = "法术力付不起";

/// 一条起动式异能眼下为什么起动不了。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarReason {
    /// 只能在法术时机起动
    SorceryTiming,
    /// 现在这个时点不行（关键字自带的时机、迅速咒语在堆叠上、目标都不合适）
    NotNow,
    /// 每回合限一次、已经用过
    UsedThisTurn,
    /// 有效果不让起动
    Restricted,
    /// 要横置、它已经横置着
    Tapped,
    /// 要横置／重置、它还在召唤失调
    SummoningSick,
    /// 没有合法目标
    NoTarget,
    /// 法术力以外的费用付不起
    Cost,
    /// 法术力不够
    Mana,
}

fn err(s: impl Into<String>) -> EngineError {
    EngineError::Illegal(s.into())
}

thread_local! {
    /// 记着清单的那个局面（地址）和它已经列过的清单：(牌手, 枚举上限) → 清单。见 [`Game::remember_listings`]。
    #[allow(clippy::type_complexity)]
    static LISTINGS: std::cell::RefCell<Option<(*const Game, Vec<((PlayerId, usize), Vec<Action>)>)>> = const { std::cell::RefCell::new(None) };
}

/// [`Game::remember_listings`] 的守卫：借着那个局面，离开作用域时把记下的清单扔掉。
pub struct ListingMemo<'a>(bool, #[allow(dead_code)] ManaMemo, std::marker::PhantomData<&'a Game>);

thread_local! {
    /// 只读期间记下的法术力异能：局面（地址）→ 各对象的 [`Game::mana_abilities_of`]。见 [`Game::mana_memo`]。
    #[allow(clippy::type_complexity)]
    static MANA_MEMO: std::cell::RefCell<Option<(*const Game, std::collections::HashMap<ObjectId, Vec<ManaAbility>>)>> = const { std::cell::RefCell::new(None) };
}

/// [`Game::mana_memo`] 的守卫：最外层那个离开作用域时把记下的扔掉（嵌套的不重开、不清）。
pub(crate) struct ManaMemo(bool);

impl Drop for ManaMemo {
    fn drop(&mut self) {
        if self.0 {
            MANA_MEMO.with(|m| *m.borrow_mut() = None);
        }
    }
}

impl Drop for ListingMemo<'_> {
    fn drop(&mut self) {
        if self.0 {
            LISTINGS.with(|l| *l.borrow_mut() = None);
        }
    }
}

thread_local! {
    static FOLD_SAME: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// 目标候选超过这么多才折叠：小场面的枚举完全不变。
const FOLD_ABOVE: usize = 12;

/// 守卫活着的这一段里列合法动作时，一模一样的永久物算一类（见 `Game::fold_same_targets`）。只给 AI 用。
pub struct FoldSameTargets(bool);

impl Drop for FoldSameTargets {
    fn drop(&mut self) {
        FOLD_SAME.with(|f| f.set(self.0));
    }
}

impl Game {
    /// AI 想决定时开：几百个相同的衍生物不再逐只枚举、逐只打分。真人的合法动作不走这里。
    pub fn fold_same_targets_scope(&self) -> FoldSameTargets {
        FoldSameTargets(FOLD_SAME.with(|f| f.replace(true)))
    }

    /// 剪枝：同一目标位里，对局面而言没有差别的永久物每类只留够选的几个。
    /// 差别包括牌、操控者、横置、伤害、指示物、结附、当前身材与关键字数；有东西贴着的不折。
    /// 返回 None 表示不用折（没开、候选不多或没有重复）。
    fn fold_same_targets(&self, legal: &[Target], max: usize) -> Option<Vec<Target>> {
        if legal.len() <= FOLD_ABOVE || !FOLD_SAME.with(|f| f.get()) {
            return None;
        }
        let keep = max.max(1);
        let carrying: std::collections::HashSet<ObjectId> = self.battlefield.iter().filter_map(|&b| self.obj(b).attached_to).collect();
        let mut seen: std::collections::HashMap<_, usize> = std::collections::HashMap::new();
        let mut out = Vec::with_capacity(legal.len().min(64));
        for &t in legal {
            let Target::Object(id) = t else {
                out.push(t);
                continue;
            };
            let o = self.obj(id);
            if carrying.contains(&id) || o.attached_to.is_some() || o.zone != Zone::Battlefield {
                out.push(t);
                continue;
            }
            let c = self.chars(id);
            let counters = if o.counters.is_empty() { String::new() } else { format!("{:?}", o.counters) };
            let key = ((Arc::as_ptr(&o.def), o.controller, o.owner, o.token, o.tapped), (o.damage, o.deathtouched, o.controlled_since, o.regen_shields), (c.power, c.toughness, c.keywords.len()), counters);
            let n = seen.entry(key).or_insert(0);
            *n += 1;
            if *n <= keep {
                out.push(t);
            }
        }
        (out.len() < legal.len()).then_some(out)
    }

    /// 守卫活着的这一段里，对这个局面反复列全部合法动作只算一遍。
    ///
    /// AI 想一个决定要把同一个局面的合法动作列好几遍（列候选、底座、困难层、打出看结果各列各的），
    /// 手里有带 X 的牌、场上法术力来源一多，每一遍都是几百毫秒。守卫借着局面，这一段里它改不了；
    /// 推演用的副本在别的地址，不受影响、也不走这份记录。嵌套的不重开。
    pub fn remember_listings(&self) -> ListingMemo<'_> {
        let fresh = LISTINGS.with(|l| {
            let mut l = l.borrow_mut();
            let fresh = l.is_none();
            if fresh {
                *l = Some((self as *const Game, Vec::new()));
            }
            fresh
        });
        ListingMemo(fresh, self.mana_memo(), std::marker::PhantomData)
    }

    /// 只读的这一段里（调用方借着局面），同一个对象的法术力异能只算一遍。
    ///
    /// 算一次要把全场的替代效果、静态能力过好几遍（大场面一次十几微秒），而付费规划要对每个来源各问一次、
    /// 列动作时每个动作又规划好几次：合起来是平方级：220 个永久物、16 只 Nyxbloom 的场面列一遍动作要 6 秒
    /// （10-16 史迹对打）。推演、付费搜索用的副本在别的地址，不命中这份记录；嵌套的不重开。
    pub(crate) fn mana_memo(&self) -> ManaMemo {
        let fresh = MANA_MEMO.with(|m| {
            let mut m = m.borrow_mut();
            let fresh = m.is_none();
            if fresh {
                *m = Some((self as *const Game, std::collections::HashMap::new()));
            }
            fresh
        });
        ManaMemo(fresh)
    }

    /// 这位牌手此刻的全部合法动作。没有优先权就是空的。
    pub fn legal_actions(&self, player: PlayerId) -> Vec<Action> {
        let key = (player, enum_cap());
        let known = LISTINGS.with(|l| l.borrow().as_ref().filter(|(g, _)| std::ptr::eq(*g, self)).map(|(_, v)| v.iter().find(|(k, _)| *k == key).map(|(_, a)| a.clone())));
        match known {
            Some(Some(listed)) => listed,
            Some(None) => {
                let listed = self.legal_actions_of(player, &|_| true);
                LISTINGS.with(|l| {
                    if let Some((_, v)) = l.borrow_mut().as_mut() {
                        v.push((key, listed.clone()));
                    }
                });
                listed
            }
            None => self.legal_actions_of(player, &|_| true),
        }
    }

    /// 扫一眼：每张牌（每个来源）只列它的第一种合法动作，法术力异能照常全列。
    /// 真人的「你有优先权」只要知道哪些牌能点、点了叫什么（取第一种）；把每张牌的选法列全，
    /// 带 X 又要挑牌的（旋雾进军：X × 放逐哪几张蓝牌 × 目标）在大场面上一问要十秒，期间点牌全被积压。
    /// 点到某张牌时再用 [`Game::legal_actions_of_card`] 列全。
    pub fn legal_actions_glance(&self, player: PlayerId) -> Vec<Action> {
        self.legal_actions_glance_of(player, &|_| true)
    }

    /// 同上，只看 `keep` 认可的牌／来源。
    pub fn legal_actions_glance_of(&self, player: PlayerId, keep: &dyn Fn(ObjectId) -> bool) -> Vec<Action> {
        let _glance = GlanceScope(GLANCE.with(|g| g.replace(true)));
        self.legal_actions_of(player, keep)
    }

    /// 不改局面地校验一个施放／起动动作（目标、费用、时机……与提交时同一套）。
    /// 枚举只列有限几种目标组合；玩家自己点出来的组合（「至多四个目标永久物」）靠它判合不合法。
    pub fn check_action(&self, player: PlayerId, a: &Action) -> Result<(), EngineError> {
        let player = self.acting_player(player);
        match a {
            Action::Cast { card, choices } => self.check_cast_full(player, *card, choices).map(|_| ()),
            Action::Activate { source, index, choices } => self.check_activate(player, *source, *index, choices).map(|_| ()),
            _ => Ok(()),
        }
    }

    /// 一张牌的全部合法动作，选法不受 48 种上限截断（「目标地 × 目标生物」这种多目标位的笛卡尔积，
    /// 截断后只剩第一块地的组合，别的地点不了）。只给真人点牌用：只列一张牌，列全也不贵。
    pub fn legal_actions_of_card(&self, player: PlayerId, card: ObjectId) -> Vec<Action> {
        let out = {
            let _wide = CapScope::set(4096);
            self.legal_actions_of(player, &|c| c == card)
        };
        out.into_iter().filter(|a| matches!(a, Action::PlayLand { card: c, .. } | Action::Cast { card: c, .. } | Action::Activate { source: c, .. } if *c == card)).collect()
    }

    /// 玩家已经定了模式、点了头几个目标位以后，把剩下的选法重新列全：只列这组模式、头几个目标位就是 `targets` 的。
    /// 整张牌一次列全时名额要在所有模式组合与目标组合之间分：「选五项、可重复」有一百多种模式组合、五个目标位，
    /// 每组只轮得到几十种搭配，靠后的目标位几乎没得选（重结联盟）。定一步、钉一步，后面的目标位才列得全。
    pub fn legal_actions_of_card_pinned(&self, player: PlayerId, card: ObjectId, modes: &[usize], targets: &[Vec<Target>]) -> Vec<Action> {
        let _pin = PinScope(PINNED.with(|p| p.replace(Some((modes.to_vec(), targets.to_vec())))));
        self.legal_actions_of_card(player, card)
    }

    /// 同上，但只列 `keep` 认可的牌／来源的动作（下地、施放、起动、法术力异能都按它筛）；让过总在。
    /// 不要的牌连选法都不枚举：搜索只关心少数几张牌时（组合技的零件），省掉绝大部分开销。
    pub fn legal_actions_of(&self, player: PlayerId, keep: &dyn Fn(ObjectId) -> bool) -> Vec<Action> {
        let _cache = crate::casting::pay_search::FailCacheScope::enter();
        let _mana = self.mana_memo();
        let mut out = self.legal_actions_listed(player, keep);
        // 循环兜底：本步骤里做满上限的那一圈，起手动作不再合法（crate::loops）
        out.retain(|a| !self.loops_blocked(player, a));
        out
    }

    /// 不过循环兜底那道筛的清单（crate::loops 拿它找「被兜底拦下的」）。
    pub(crate) fn listed_actions_of(&self, player: PlayerId, keep: &dyn Fn(ObjectId) -> bool) -> Vec<Action> {
        let _cache = crate::casting::pay_search::FailCacheScope::enter();
        self.legal_actions_listed(player, keep)
    }

    fn legal_actions_listed(&self, player: PlayerId, keep: &dyn Fn(ObjectId) -> bool) -> Vec<Action> {
        mtg_meter::bump(mtg_meter::Work::LegalActions);
        let mut out = Vec::new();
        if self.pending() != (Decision::Priority { player }) {
            return out;
        }
        // 操控者替被操控的牌手行动时，列的是被操控那位的动作
        let player = self.acting_player(player);
        out.push(Action::Pass);
        let p = self.player(player);
        // 手里的，加上允许从坟场、放逐区、牌库顶下的
        let mut land_pool: Vec<ObjectId> = p.hand.iter().chain(p.graveyard.iter()).chain(p.exile.iter()).chain(p.library.last()).copied().collect();
        // 游戏外有许可让他使用的（Wish）
        land_pool.extend(self.outside_playables(player));
        // 别人区里有许可让他使用的
        land_pool.extend(self.stx_foreign_zoned(player).into_iter().map(|(c, _)| c).filter(|&c| self.is_land_card(c)));
        // 施放窗口开着时不能下地（范式这类窗口可能正好开在空堆叠的行动阶段）
        for card in land_pool.into_iter().filter(|&c| self.kw.cast_window.is_none() && keep(c)) {
            if self.can_play_land(player, card) {
                out.push(Action::PlayLand { card, back: false });
                if self.land_back_choosable(card) {
                    out.push(Action::PlayLand { card, back: true });
                }
            }
        }
        let glance = glancing();
        let seen = |out: &[Action], c: ObjectId| out.iter().any(|a| matches!(a, Action::PlayLand { card, .. } | Action::Cast { card, .. } | Action::Activate { source: card, .. } if *card == c));
        for (card, base) in self.cast_candidates(player).into_iter().filter(|(c, _)| keep(*c)) {
            // 扫一眼：这张牌已经有一种动作了，别的施放办法不再列
            if glance && seen(&out, card) {
                continue;
            }
            for choices in self.enumerate_cast(player, card, base) {
                out.push(Action::Cast { card, choices });
            }
        }
        // 施放窗口开着时只能施放那张牌或让过（放弃）
        if self.kw.cast_window.is_some() {
            // 军团翻出来的牌必须施放（crate::seat::horde）
            if self.is_horde(player) && out.len() > 1 {
                out.retain(|a| *a != Action::Pass);
            }
            return out;
        }
        for (source, index) in self.activation_candidates_of(player, keep) {
            if glance && seen(&out, source) {
                continue;
            }
            let Some(act) = self.activated_of(source).into_iter().nth(index) else { continue };
            let mut found = false;
            self.each_activation_try(player, source, index, &act, |choices, r| {
                if r.is_ok() && !(glance && found) {
                    found = true;
                    out.push(Action::Activate { source, index, choices });
                }
                // 扫一眼：有一种就够
                glance && found
            });
        }
        // 手里、坟场里起动的法术力异能（灵魂向导，crate::casting::variable_costs）
        let off_zone = self.off_zone_mana_sources(player);
        let sources: Vec<ObjectId> = self.battlefield.iter().chain(off_zone.iter()).copied().filter(|&s| keep(s)).collect();
        out.extend(self.mana_actions_from(player, &sources));
        out
    }

    /// 合法动作清单里的法术力异能那一段（`keep` 认可的来源）：付费界面只要这些，不必把每张牌的施放选法都枚举一遍。
    /// 与 `legal_actions_of` 列出的法术力动作一致（没有优先权、施放窗口开着时为空）。
    /// 这条法术力异能起动时不用另外挑牌、也不另问（宣告进攻／阻挡途中只收这种，别的会把战斗那一问顶掉）。
    pub fn mana_ability_plain(&self, source: ObjectId, index: usize) -> bool {
        self.mana_abilities_of(source).get(index).is_some_and(|m| !m.cost.parts.iter().any(|p| crate::casting::costs::pick_spec(p).is_some()) && !m.ext.then_asks)
    }

    pub fn legal_mana_actions(&self, player: PlayerId, keep: &dyn Fn(ObjectId) -> bool) -> Vec<Action> {
        // 宣告进攻／阻挡、结算中问付不付时也能点（508.1g、509.1e、605.3a）
        let paying = self.pending().player() == Some(player) && self.mana_question();
        if (!paying && self.pending() != (Decision::Priority { player })) || self.kw.cast_window.is_some() {
            return Vec::new();
        }
        let _cache = crate::casting::pay_search::FailCacheScope::enter();
        let player = self.acting_player(player);
        let off_zone = self.off_zone_mana_sources(player);
        let sources: Vec<ObjectId> = self.battlefield.iter().chain(off_zone.iter()).copied().filter(|&s| keep(s)).collect();
        let mut out = self.mana_actions_from(player, &sources);
        out.retain(|a| !self.loops_blocked(player, a));
        out
    }

    /// 这几个来源此刻能起动的法术力异能（每种颜色各一个动作）。合法动作清单与自动付费的搜索（crate::casting::pay_search）共用。
    pub(crate) fn mana_actions_from(&self, player: PlayerId, sources: &[ObjectId]) -> Vec<Action> {
        let mut out = Vec::new();
        for &source in sources {
            for (index, ma) in self.mana_abilities_of(source).iter().enumerate() {
                // 谁能起动（操控者；任何牌手在自己回合；海盗行为横置别人的地）
                if self.mana_activator(player, source, ma).is_none() {
                    continue;
                }
                // 有用途限制的法术力加进池里另记一份（crate::casting::variable_costs），用途在付费时判
                if !self.mana_usable_any(source, ma) {
                    continue;
                }
                if !self.mana_cost_payable(player, source, ma) || self.plan_payment_opts(player, &ma.cost.mana, &[source], &crate::casting::costs::PayOpts { mana_ability: Some((source, index)), ..Default::default() }).is_none() {
                    continue;
                }
                match &ma.produce {
                    ManaProduce::Color(_) | ManaProduce::Colorless | ManaProduce::Chosen | ManaProduce::ChosenAny | ManaProduce::Circled | ManaProduce::NotedColors | ManaProduce::Noted => out.push(Action::ActivateMana { source, index, color: None }),
                    ManaProduce::AnyColor => out.extend(Color::ALL.into_iter().map(|c| Action::ActivateMana { source, index, color: Some(c) })),
                    // 颜色任意组合：全给一色的五项照旧（自动付费用），多于 1 点时另给一项「起动后再分」排在最后
                    ManaProduce::AnyCombo => {
                        out.extend(Color::ALL.into_iter().map(|c| Action::ActivateMana { source, index, color: Some(c) }));
                        if ma.amount > 1 {
                            out.push(Action::ActivateMana { source, index, color: None });
                        }
                    }
                    ManaProduce::OneOf(list) => out.extend(list.iter().map(|&c| Action::ActivateMana { source, index, color: Some(c) })),
                    // 这几色任意组合（滤色地）：同上，全给一色的几项在前，多于 1 点时另给一项「起动后再分」
                    ManaProduce::ComboOf(list) => {
                        out.extend(list.iter().map(|&c| Action::ActivateMana { source, index, color: Some(c) }));
                        if ma.amount > 1 {
                            out.push(Action::ActivateMana { source, index, color: None });
                        }
                    }
                    ManaProduce::OneOfOrColorless(list) => {
                        out.push(Action::ActivateMana { source, index, color: None });
                        out.extend(list.iter().map(|&c| Action::ActivateMana { source, index, color: Some(c) }));
                    }
                    // 几种各不相同的颜色：起动后再问选哪几种；产什么要付完费用才数的（crate::casting::mana_produce）
                    ManaProduce::AnyDifferent(_) | ManaProduce::Special(_) => out.push(Action::ActivateMana { source, index, color: None }),
                    // mana_abilities_of 已经落成具体的产出
                    ManaProduce::Identity | ManaProduce::Reflected(_) => {}
                }
            }
        }
        out
    }

    pub(crate) fn sorcery_timing(&self, player: PlayerId) -> bool {
        self.is_turn_of(player) && self.step.is_main() && self.stack.is_empty()
    }

    pub(crate) fn can_play_land(&self, player: PlayerId, card: ObjectId) -> bool {
        let o = self.obj(card);
        // 自己的：手里的，或许可让从别的区下的；别人的（手里、坟场……）：要有许可（Sen Triplets「你可以使用该牌手手里的地」）
        let own = o.owner == player && (o.zone == Zone::Hand || self.may_play_land(player, card));
        let foreign = o.owner != player && self.stx_may_play_land(player, card);
        (own || foreign)
            && self.is_land_card(card)
            && self.sorcery_timing(player)
            && self.player(player).lands_played < self.land_plays_allowed(player)
            && !self.tail_cant_play_land(player, card)
    }

    // ---------- 施放 ----------

    pub(crate) fn flashback_cost(&self, card: ObjectId) -> Option<Cost> {
        // 702.34a：一张牌有多个返照异能时（如过往成焰给坟场里另一张过往成焰／暴富赋予等同法术力费用的返照），
        // 施放者可以任选其一，优先给最省费用且附加费用最少的那一条，不被印刷返照遮蔽。
        self.chars(card)
            .keywords
            .iter()
            .filter_map(|k| match k {
                Keyword::Flashback(c) => Some(c.clone()),
                Keyword::FlashbackOwnCost => Some(Cost { mana: self.obj(card).def.mana_cost.clone(), ..Cost::default() }),
                _ => None,
            })
            .min_by_key(|c| (c.parts.len(), c.mana.mana_value()))
    }

    pub(crate) fn kicker_cost(&self, card: ObjectId) -> Option<Cost> {
        self.chars(card).keywords.iter().find_map(|k| match k {
            Keyword::Kicker(c) => Some(c.clone()),
            _ => None,
        })
    }

    fn statics(&self) -> Vec<(ObjectId, StaticDef)> {
        self.active_statics()
    }

    pub(crate) fn cast_timing_ok(&self, player: PlayerId, card: ObjectId, way: &Choices) -> bool {
        if self.sorcery_timing(player) {
            return true;
        }
        let c = self.chars(card);
        // 施放的是另一面（或面朝下）时看那一面的类别与关键字
        let def = self.cast_def(card, way);
        let fast = if Arc::ptr_eq(&def, &self.obj(card).def) {
            c.is(CardType::Instant) || c.has(&Keyword::Flash)
        } else {
            def.types.has(CardType::Instant) || def.keywords.contains(&Keyword::Flash)
        };
        if fast {
            return true;
        }
        // 这张牌自己的「你可以如同它有闪现一般施放」（带条件，在各区起作用）：施放另一面时看那一面自己的
        let own_flash = def.statics.iter().any(|st| {
            st.anywhere && self.static_condition_ok(st, card) && matches!(&st.def, StaticDef::CastWithFlash { valid, spell, caster } if valid.is_self_only() && self.flash_spell_fits(valid, spell.as_ref(), card, card, player) && caster.as_ref().map_or(true, |v| self.player_matches_from(v, player, player, Some(card))))
        });
        if own_flash {
            return true;
        }
        let statics = self.statics();
        if !statics.iter().any(|(_, st)| matches!(st, StaticDef::CastWithFlash { .. })) {
            return false;
        }
        // 「你可以如同有闪现一般施放法术咒语」按施放的那一面判（历险的法术那一半算，「生物咒语有闪现」不管生物带的法术历险）
        if let std::borrow::Cow::Owned(view) = self.cast_view(card, way) {
            return view.cast_timing_ok(player, card, way);
        }
        statics.iter().any(|(s, st)| match st {
            StaticDef::CastWithFlash { valid, spell, caster } => {
                let ctl = self.obj(*s).controller;
                self.flash_spell_fits(valid, spell.as_ref(), card, *s, ctl) && caster.as_ref().map_or(true, |v| self.player_matches_from(v, player, ctl, Some(*s)))
            }
            _ => false,
        })
    }

    /// 「你可以如同有闪现一般施放」管不管得到这次施放：牌要合格，对目标、X、附加费用的要求也要满足。
    /// 选法还没定（列能施放的牌）时那些要求先当成能满足，提交时照选的判。
    fn flash_spell_fits(&self, valid: &crate::card::ValidExpr, spell: Option<&crate::card::ValidExpr>, card: ObjectId, source: ObjectId, you: PlayerId) -> bool {
        let _try = crate::faces::CastingTry::listing(card);
        self.card_matches(valid, card, source, you) && spell.map_or(true, |v| self.card_matches(v, card, source, you))
    }

    /// 按这种施放办法判禁止施放：施放分体牌的一半、历险、模态双面牌背面、面朝下……时，堆叠上的咒语只有那一面的特征
    /// （709.3、715.3、712.11），「不能施放名为 X 的咒语」「不能施放生物咒语」都按那一面判。
    pub(crate) fn cast_forbidden_way(&self, player: PlayerId, card: ObjectId, way: &Choices) -> bool {
        self.cast_view(card, way).cast_forbidden(player, card)
    }

    pub(crate) fn cast_forbidden(&self, player: PlayerId, card: ObjectId) -> bool {
        // 「不能施放不是从手里施放的咒语」（Drannith Magistrate）按这次从哪个区施放判
        let _casting = crate::track::CastingGuard::enter(card, player, self.obj(card).zone);
        if self.epic_forbids(player) || self.partner_cast_locked(card) || self.stx_own_cant_cast(player, card) || self.stx_cant_cast(player, card) {
            return true;
        }
        // 「每回合只能施放一个……」（效果长尾）
        if self.tail_cast_limited(player, card) {
            return true;
        }
        // 卡面「只能在……时施放」（effects::flow3）
        if !self.flow3_spell_timing_ok(player, card) {
            return true;
        }
        self.statics().iter().any(|(s, st)| self.cant_be_cast_hit(*s, st, player, card))
    }

    /// 来源 `s` 的这条「不能施放」管不管得到这位牌手施放这张牌。
    pub(crate) fn cant_be_cast_hit(&self, s: ObjectId, st: &StaticDef, player: PlayerId, card: ObjectId) -> bool {
        let StaticDef::CantBeCast { valid, caster } = st else { return false };
        let ctl = self.obj(s).controller;
        self.card_matches(valid, card, s, ctl) && caster.as_ref().map_or(true, |v| self.player_matches_from(v, player, ctl, Some(s))) && !self.stx_ignored(s, player)
    }

    /// 施放的那一面作为咒语时的异能：瞬间／法术是卡面异能（选模式后），灵气是「结附谁」这个目标位，其他永久物没有。
    pub(crate) fn spell_ability(&self, def: &crate::card::CardDef, modes: &[usize]) -> Option<Ability> {
        if let Some(sp) = &def.spell {
            return Some(sp.with_modes(modes));
        }
        def.enchant().map(|valid| {
            // 「结附坟场里的生物牌」（Animate Dead、Necromancy、Dance of the Dead）：目标在坟场里找，不在战场上
            let zone = if valid.names_zone(Zone::Graveyard) { Zone::Graveyard } else { Zone::Battlefield };
            Ability { slots: vec![TargetSlot { valid: valid.clone(), zone, min: 1, max: 1, count: None }], nodes: vec![], modes: None }
        })
    }

    /// `spell`：施放咒语（否则是起动式异能），「能选就至少要选一个旗手」按它分。
    pub(crate) fn check_targets(&self, ab: &Ability, source: ObjectId, player: PlayerId, targets: &[Vec<Target>], x: u32, spell: bool) -> Result<(), EngineError> {
        if targets.len() != ab.slots.len() {
            return Err(err(format!("要给 {} 个目标位，给了 {} 个", ab.slots.len(), targets.len())));
        }
        let listed = ListedTargets::covers(source, targets, x);
        for (i, (slot, ts)) in ab.slots.iter().zip(targets).enumerate() {
            let deferred = Game::fxp_deferred_slot(ab, i);
            // 枚举刚在这个局面上列出来的目标：不用重找一遍合法目标
            if listed && !deferred {
                continue;
            }
            let legal = {
                let _chosen = crate::track::ChoosingGuard::enter(source, &targets[..i]);
                let mut legal = self.legal_targets_as(slot, source, player, Some(x), !spell);
                if spell {
                    self.drop_self_target(&mut legal, source);
                }
                legal
            };
            // 由别人选、随机选的目标位：施放者留空，放上堆叠后再定（crate::effects::params）
            if deferred {
                let (min, _) = self.slot_bounds(slot, source, player, Some(x));
                if !ts.is_empty() || legal.len() < min {
                    return Err(err("目标不合法"));
                }
                continue;
            }
            let mut u = ts.clone();
            u.sort();
            u.dedup();
            let (min, max) = self.slot_bounds(slot, source, player, Some(x));
            if u.len() != ts.len() || ts.len() < min || ts.len() > max || !ts.iter().all(|t| legal.contains(t)) || !self.slot_shape_ok(slot, ts) {
                return Err(err("目标不合法"));
            }
        }
        if !self.tail_targets_ok(ab, source, player, targets) {
            return Err(err("目标不合法（附加限制）"));
        }
        if !self.fxp_targets_ok(ab, source, player, targets, x) {
            return Err(err("目标不合法（总值、共同类别……）"));
        }
        // 「能选就至少要选一个旗手」（crate::statics）
        if !self.stx_must_target_ok(ab, source, player, targets, x, spell) {
            return Err(err("要选至少一个旗手为目标"));
        }
        Ok(())
    }

    /// 施放中的咒语指不到它自己原来所在区的那张牌：601.2a 先把它移上堆叠、601.2c 才选目标。
    /// 录像：从坟场施放的「返照」（目标坟场里的瞬间或法术牌获得返照）把自己列成了目标。
    pub(crate) fn drop_self_target(&self, legal: &mut Vec<Target>, source: ObjectId) {
        if self.obj(source).zone != Zone::Stack {
            legal.retain(|t| *t != Target::Object(source));
        }
    }

    /// AI 枚举（平时的上限）时候选目标太多、名额装不下：按「谁的东西」轮着排（每位牌手本人和他操控的永久物算一方），
    /// 截断时每一方都有代表。原来的顺序是牌手在前、战场按进场先后：场面一大，新进场的生物整批落在名额外，
    /// AI 想打的、想加力的那只根本不在可选里。真人点牌（放宽上限）照原顺序。
    fn interleave_sides(&self, legal: Vec<Target>) -> Vec<Target> {
        if crate::casting::actions::enum_wide() || legal.len() * 2 <= enum_cap() {
            return legal;
        }
        let side = |t: &Target| match t {
            Target::Player(p) => Some(*p),
            Target::Object(o) => Some(self.obj(*o).controller),
        };
        let mut groups: Vec<(Option<PlayerId>, Vec<Target>)> = Vec::new();
        for t in legal {
            let k = side(&t);
            match groups.iter_mut().find(|(g, _)| *g == k) {
                Some((_, v)) => v.push(t),
                None => groups.push((k, vec![t])),
            }
        }
        let longest = groups.iter().map(|(_, v)| v.len()).max().unwrap_or(0);
        let mut out = Vec::new();
        for i in 0..longest {
            for (_, v) in &groups {
                if let Some(t) = v.get(i) {
                    out.push(*t);
                }
            }
        }
        out
    }

    /// 每个目标位的目标组合的笛卡尔积（上限 enum_cap()）。
    pub(crate) fn target_combos(&self, ab: &Ability, source: ObjectId, player: PlayerId, x: u32, ability: bool) -> Vec<Vec<Vec<Target>>> {
        let mut acc: Vec<Vec<Vec<Target>>> = vec![vec![]];
        for (si, slot) in ab.slots.iter().enumerate() {
            // 候选按前面选好的目标找（「装备在那个生物上的武具」）。筛选读过前面的目标（`follows`）就每组各找一遍
            let legal_after = |a: &[Vec<Target>]| {
                let chosen = crate::track::ChoosingGuard::enter(source, a);
                let mut legal = self.legal_targets_as(slot, source, player, Some(x), ability);
                if !ability {
                    self.drop_self_target(&mut legal, source);
                }
                (legal, chosen.was_read())
            };
            let (legal, follows) = legal_after(acc.first().map_or(&[], |a| a.as_slice()));
            let legal = self.interleave_sides(legal);
            let (min, max) = self.slot_bounds(slot, source, player, Some(x));
            // 这一位玩家已经点好了（legal_actions_of_card_pinned）：只留那一组，名额让给后面的目标位
            let pin = pinned_slot(si);
            let picks_of = |legal: &[Target]| -> Vec<Vec<Target>> {
                if let Some(pin) = &pin {
                    let n = pin.len();
                    let ok = n >= min && n <= max && pin.iter().all(|t| legal.contains(t)) && pin.windows(2).all(|w| w[0] != w[1]) && self.slot_shape_ok(slot, pin);
                    return if ok { vec![pin.clone()] } else { vec![] };
                }
                let folded = self.fold_same_targets(legal, max);
                let legal: &[Target] = folded.as_deref().unwrap_or(legal);
                combos(legal.len(), min, max.min(legal.len()))
                    .into_iter()
                    .map(|ix| ix.into_iter().map(|i| legal[i]).collect::<Vec<_>>())
                    .filter(|ts| self.slot_shape_ok(slot, ts))
                    .collect()
            };
            let picks = picks_of(&legal);
            // 目标要由前面目标位点名的牌手操控（「目标牌手坟场里的目标牌」）：按前面选好的逐组筛
            let cross = self.tail_slot_has_rule(ab, si);
            // 由别人选、随机选的目标位：施放者留空，放上堆叠后再定（crate::effects::params）
            let deferred = Game::fxp_deferred_slot(ab, si);
            let picks = if deferred { if picks.is_empty() { vec![] } else { vec![vec![]] } } else { picks };
            let cross = cross && !deferred;
            // 每组前面的选法各自能接哪些（看前面目标的才各算一遍，其余共用 `picks`）
            let own_rows: Vec<Option<Vec<Vec<Target>>>> = acc
                .iter()
                .map(|a| {
                    (!deferred && (cross || follows)).then(|| {
                        let legal = if follows { legal_after(a).0 } else { legal.clone() };
                        let legal = if cross { self.tail_filter_targets(ab, si, legal, source, player, &crate::state::TriggerCtx::default(), a) } else { legal };
                        picks_of(&legal)
                    })
                })
                .collect();
            let row = |i: usize| -> &[Vec<Target>] { own_rows[i].as_deref().unwrap_or(&picks) };
            let total: usize = (0..acc.len()).map(|i| row(i).len()).sum();
            let cap = enum_cap();
            let mut next = Vec::with_capacity(total.min(cap));
            let join = |a: &Vec<Vec<Target>>, p: &Vec<Target>| {
                let mut v = a.clone();
                v.push(p.clone());
                v
            };
            if total <= cap {
                for (i, a) in acc.iter().enumerate() {
                    next.extend(row(i).iter().map(|p| join(a, p)));
                }
            } else {
                // 列不全：前面目标位的每种选法轮着出，谁也不被挤掉。以前照顺序列到满为止：这一位的组合一多
                //（寇基雷的指命「至多 X 张坟场里的目标牌」），前一位「目标牌手」就只剩排在头里的那位牌手可选，
                // AI 想把衍生物派给自己都没有这一手
                'fill: for k in 0.. {
                    let mut any = false;
                    for (i, a) in acc.iter().enumerate() {
                        if let Some(p) = row(i).get(k) {
                            any = true;
                            next.push(join(a, p));
                            if next.len() >= cap {
                                break 'fill;
                            }
                        }
                    }
                    if !any {
                        break;
                    }
                }
            }
            acc = next;
        }
        acc
    }

    /// 起动式异能的选法：目标组合 × 各项要挑牌的费用（牺牲、弃牌、放逐、横置……）的挑法。
    pub(crate) fn enumerate_choices(&self, ab: &Ability, source: ObjectId, player: PlayerId, cost: &Cost, base: Choices) -> Vec<Choices> {
        // 挑牌的筛选里有 X 的（`cmcEQX`、合计正好是 X）按这次宣告的 X 算
        let x = crate::casting::variable_costs::announces_x(cost).then_some(base.x);
        // 挑牌的筛选读目标的（谢迪西：牺牲法术力值为「目标减一」的生物，601.2b 先选目标再定费用）：每组目标各挑一遍
        let (pick_sets, by_target) = {
            let probe = crate::track::ChoosingGuard::enter(source, &[]);
            let sets = self.enumerate_picks_x(player, source, &cost.parts, x);
            (sets, probe.was_read())
        };
        let mut out = Vec::new();
        for targets in self.target_combos(ab, source, player, base.x, true) {
            let aimed;
            let pick_sets = if by_target {
                let _chosen = crate::track::ChoosingGuard::enter(source, &targets);
                aimed = self.enumerate_picks_x(player, source, &cost.parts, x);
                &aimed
            } else {
                &pick_sets
            };
            for picks in pick_sets {
                let c = crate::casting::costs::picks_into_choices(&cost.parts, picks.clone(), Choices { targets: targets.clone(), ..base.clone() });
                out.push(c);
                if out.len() >= enum_cap() {
                    return out;
                }
            }
        }
        out
    }

    pub(crate) fn play_land(&mut self, player: PlayerId, card: ObjectId, back: bool) {
        // 靠哪条许可下的要在用掉次数、换区之前看：进场那一刻「如果你以此法下地」就要认
        let permit = self.stx_land_permit(player, card).map(|p| if p.source == card { card } else { self.effect_host(p.source) });
        // 靠有次数限制的许可从备牌／放逐区／牌库顶下地时（如愿望术），先消耗许可次数
        self.stx_note_land(player, card);
        self.player_mut(player).lands_played += 1;
        let (from_zone, land_owner) = (self.obj(card).zone, self.obj(card).owner);
        self.mem.turn.lands_played_from.push((player, from_zone, land_owner));
        let face = if back && self.land_back_choosable(card) { crate::faces::EnterAs::Back } else { self.land_face(card) };
        // 换区替代「作为地下出的」（crate::triggers::params）
        self.trx.playing_land = Some(player);
        self.trx.playing_permit = permit;
        let moved = self.move_object(card, Zone::Battlefield, MoveOpts { controller: Some(player), face, ..MoveOpts::default() });
        self.trx.playing_land = None;
        self.trx.playing_permit = None;
        if let Some(id) = moved {
            self.trx.played_lands.push(id);
            self.emit(Event::LandPlayed { player, card: id });
        }
    }

    // ---------- 起动式异能 ----------

    /// 这张牌有没有起动式异能（法术力异能也是，605.1a）。看的是牌上有没有，不是此刻能不能用：
    /// 搭乘、重组、职业升级平时只在战场上才列出来，异域果园此刻一种颜色都映不出来，牌上照样有这条异能——
    /// 晨醒者泽尔达的行侣条件按牌库里的牌查，曾因此把带载具、职业、异域果园的套牌都判成不符合。
    /// 预示、谋划、延缓、拿行侣这些是特殊动作（116.2），虽然借起动的路走，不算。
    pub(crate) fn has_activated_ability(&self, id: ObjectId) -> bool {
        use crate::card::faces::FormEffect::{TurnUpSpecial, UnlockDoor};
        let special = |a: &Activated| {
            crate::keywords::special_action(&a.ability).is_some() || matches!(a.ability.nodes.first().map(|n| &n.effect), Some(Effect::Form(TurnUpSpecial | UnlockDoor(_))))
        };
        if self.activated_of(id).iter().any(|a| !special(a)) || !self.mana_abilities_of(id).is_empty() {
            return true;
        }
        let (o, c) = (self.obj(id), self.chars(id));
        let d = &o.def;
        !c.abilities_removed && (!d.mana_abilities.is_empty() || d.extra.crew.is_some() || d.extra.reconfigure.is_some() || !d.extra.class_levels.is_empty())
    }

    /// 一个来源的全部起动式异能：卡面的在前，关键字给的（装备、循环）在后。
    pub fn activated_of(&self, source: ObjectId) -> Vec<Activated> {
        let o = self.obj(source);
        let c = self.chars(source);
        // 失去了异能：卡面的不算，只剩之后获得的，第 6 层按时间戳算好的 granted，和之后加上的关键字
        // （c.keywords 在「失去所有异能」时已清空，留下的都是后来获得的：伊雷岩变成永焰剑后获得的佩带③）
        let mut out: Vec<Activated> = if c.abilities_removed {
            vec![]
        } else {
            o.def.activated.iter().enumerate().filter(|(i, _)| !c.lost_activated.contains(i)).map(|(_, a)| a.clone()).collect()
        };
        for k in &c.keywords {
            match k {
                Keyword::Equip(cost) => out.push(Activated {
                    cost: cost.clone(),
                    ability: Ability {
                        slots: vec![TargetSlot { valid: ValidExpr::parse("Creature.YouCtrl+Other").expect("固定写法"), zone: Zone::Battlefield, min: 1, max: 1, count: None }],
                        nodes: vec![Node { effect: Effect::Attach { who: Who::Slot(0) }, condition: None, optional: false }],
                        modes: None,
                    },
                    sorcery_speed: true,
                    zone: Zone::Battlefield,
                    once_per_turn: false,
                }),
                Keyword::Cycling(cost) => {
                    let mut cost = cost.clone();
                    cost.parts.push(CostPart::DiscardSelf);
                    out.push(Activated {
                        cost,
                        ability: Ability {
                            slots: vec![],
                            nodes: vec![Node { effect: Effect::Keyword(crate::card::keyword::additions::KwEffect::Cycling), condition: None, optional: false }, Node {
                                effect: Effect::Draw { amount: crate::card::Amount::Fixed(1), who: Who::Defined(Defined::You) },
                                condition: None,
                                optional: false,
                            }],
                            modes: None,
                        },
                        sorcery_speed: false,
                        zone: Zone::Hand,
                        once_per_turn: false,
                    })
                }
                _ => {}
            }
        }
        out.extend(self.keyword_activated(source));
        // 第 6 层赋予的起动式异能
        out.extend(c.granted.iter().filter_map(|g| match g {
            crate::card::activated::Granted::Activated(a) => Some(a.clone()),
            _ => None,
        }));
        out.extend(self.form_activations(source));
        out
    }

    /// 这张牌有没有在 `zone` 起动的起动式异能：牌面印的，或第 6 层赋予的
    fn zone_activatable(&self, card: ObjectId, zone: Zone) -> bool {
        self.obj(card).def.activated.iter().any(|a| a.zone == zone)
            || self.chars(card).granted.iter().any(|g| matches!(g, crate::card::activated::Granted::Activated(a) if a.zone == zone))
    }

    /// 这位牌手眼下能拿来起动的（来源，异能序号），只看 `keep` 认可的来源（不要的连「有哪些异能」都不算）。
    fn activation_candidates_of(&self, player: PlayerId, keep: &dyn Fn(ObjectId) -> bool) -> Vec<(ObjectId, usize)> {
        let p = self.player(player);
        let mut sources: Vec<ObjectId> = self.permanents_of(player);
        sources.extend(p.hand.iter().copied());
        sources.extend(p.graveyard.iter().copied());
        // 牌库顶（从牌库顶谋划，crate::statics）
        sources.extend(p.library.last().copied());
        // 放逐区里起动的：牌面印的（巨型加尔加顿）、别的效果赋予的（暗中做牌的Q）
        sources.extend(p.exile.iter().copied().filter(|&c| self.zone_activatable(c, Zone::Exile)));
        sources.extend(self.command_activation_sources(player));
        // 堆叠上的咒语自己带的、在堆叠上起动的异能（闪电风暴；谁可以起动另看 crate::casting::activator）
        sources.extend(self.stack.iter().filter_map(|s| s.card).filter(|&c| self.zone_activatable(c, Zone::Stack)));
        // 别人的永久物上他也能起动的异能（crate::casting::activator）
        sources.extend(self.foreign_activation_sources(player));
        let mut out = Vec::new();
        for s in sources.into_iter().filter(|&s| keep(s)) {
            for (i, a) in self.activated_of(s).iter().enumerate() {
                if a.zone == self.obj(s).zone {
                    out.push((s, i));
                }
            }
        }
        out
    }

    /// 这条起动式异能的每一种选法（宣告值、X、模式、目标、付费挑牌、菲瑞克西亚付生命的个数）各校验一遍，结果交给 `f`。
    /// 合法动作清单只收校验过的；「为什么不能起动」（[`Game::barred_abilities_of_card`]）看的是没过的那些。
    /// `f` 返回 true 就不再往下试（只问「有没有一种行」的：找到就停，不把几千种挑法全校验一遍）。
    fn each_activation_try(&self, player: PlayerId, source: ObjectId, index: usize, act: &Activated, mut f: impl FnMut(Choices, Result<Activated, EngineError>) -> bool) {
        // 先宣告（crate::casting::announce）：每组宣告值在写好它的局面上各列一遍
        let kinds = self.announce_kinds(&act.ability);
        let sets = if kinds.is_empty() { vec![vec![]] } else { self.announce_sets(player, source, &kinds, &Choices::default()) };
        for set in sets {
            let view = self.announced_view(source, &kinds, &set, &Choices::default());
            let g: &Game = &view;
            for base in g.announce_x_bases(player, source, index, act, g.activation_bases(player, source, index, act)) {
                let base = Choices { announced: set.clone(), ..base };
                let cost = g.concrete_activated(act.clone(), source, player, base.x, &[]).cost;
                // 模式起动式异能：每种模式组合各列一遍
                for modes in g.activation_mode_sets(act, source, player) {
                    let ab = act.ability.with_modes(&modes);
                    for choices in g.enumerate_choices(&ab, source, player, &cost, Choices { modes: modes.clone(), ..base.clone() }) {
                        // 菲瑞克西亚符号改付生命的各种个数各列一份（付法术力的在前）
                        let phyrexian = g.activation_mana(player, source, act, &choices).shards.iter().filter(|s| s.is_phyrexian()).count() as u32;
                        let _listed = ListedTargets::enter(source, &choices.targets, choices.x);
                        for life in 0..=phyrexian {
                            let choices = Choices { phyrexian_life: life, ..choices.clone() };
                            let r = g.check_activate(player, source, index, &choices);
                            if f(choices, r) {
                                return;
                            }
                        }
                    }
                }
            }
        }
    }

    /// 这张牌上眼下起动不了的起动式异能（序号、缘由）：界面照样把它们列在菜单里，划线变灰、写明为什么。
    /// 只看这位牌手本来有资格从这个区起动的；产法术力的异能不在这张表里。循环兜底拦下的另见 crate::loops。
    pub fn barred_abilities_of_card(&self, player: PlayerId, card: ObjectId) -> Vec<(usize, BarReason)> {
        let player = self.acting_player(player);
        if self.kw.cast_window.is_some() {
            return vec![];
        }
        let _cache = crate::casting::pay_search::FailCacheScope::enter();
        let _wide = CapScope::set(4096);
        let mut out = vec![];
        for (source, index) in self.activation_candidates_of(player, &|c| c == card) {
            let Some(act) = self.activated_of(source).into_iter().nth(index) else { continue };
            let o = self.obj(source);
            // 面朝上的时空由时空操控者起动（时空骰）
        let owner_ok = if o.zone == Zone::Battlefield || crate::seat::planechase::is_planar(&o.def) { o.controller == player } else { o.owner == player };
            if !self.activator_ok(player, source, &act).unwrap_or(owner_ok) {
                continue;
            }
            // 时机、次数、限制：和选法无关，先看
            let per_turn = match self.stx_activation_limit(player, source, &act) {
                Some(Some(n)) if act.once_per_turn => n,
                Some(None) if act.once_per_turn => u32::MAX,
                _ => 1,
            };
            let early = if act.sorcery_speed && !self.sorcery_timing(player) && !self.stx_ability_flash(player, source, &act) {
                Some(BarReason::SorceryTiming)
            } else if !self.keyword_timing_ok(player, &act.ability) || self.split_second_active() {
                Some(BarReason::NotNow)
            } else if act.once_per_turn && o.activations.get(&index).copied().unwrap_or(0) >= per_turn {
                Some(BarReason::UsedThisTurn)
            } else if !self.tail_activation_ok(player, source, index, &act) || !self.ability_activation_allowed(player, source) || self.stx_act_kind_blocked(player, source, Some(&act), None) {
                Some(BarReason::Restricted)
            } else if act.cost.tap && o.tapped {
                Some(BarReason::Tapped)
            } else if (act.cost.tap || act.cost.untap) && self.summoning_sick_for_abilities(source) {
                Some(BarReason::SummoningSick)
            } else {
                None
            };
            if let Some(why) = early {
                out.push((index, why));
                continue;
            }
            // 逐种选法校验：有一种过了就不算起动不了；都没过的，看卡在哪一步
            let (mut ok, mut mana, mut cost, mut tried) = (false, false, false, false);
            self.each_activation_try(player, source, index, &act, |_, r| {
                tried = true;
                match r {
                    Ok(_) => ok = true,
                    Err(EngineError::Illegal(m)) if m == NO_MANA => mana = true,
                    Err(EngineError::Illegal(m)) if m == NO_COST => cost = true,
                    Err(_) => {}
                }
                // 有一种过了就起动得了，不用再试（神器一多「牺牲 X 个神器」的挑法上万种，绝情科技冥师点开就卡住）
                ok
            });
            if ok {
                continue;
            }
            let why = if mana {
                BarReason::Mana
            } else if cost || act.ability.slots.is_empty() {
                BarReason::Cost
            } else if tried {
                BarReason::NotNow
            } else {
                BarReason::NoTarget
            };
            out.push((index, why));
        }
        out
    }

    pub(crate) fn check_activate(&self, player: PlayerId, source: ObjectId, index: usize, choices: &Choices) -> Result<Activated, EngineError> {
        let act = self.activated_of(source).into_iter().nth(index).ok_or_else(|| err("没有这条异能"))?;
        // 先宣告（crate::casting::announce）：宣告值写进局面后再算费用、目标数
        let kinds = self.announce_kinds(&act.ability);
        self.announce_ok(player, &kinds, &choices.announced, choices)?;
        if let std::borrow::Cow::Owned(g) = self.announced_view(source, &kinds, &choices.announced, choices) {
            return g.check_activate(player, source, index, choices);
        }
        // 「当作基本地下出」（Dakkon 化身）就是下一块地：要有下地次数、在自己回合、没被禁止下地（305.2）
        if act.ability.nodes.iter().any(|n| matches!(&n.effect, crate::card::Effect::Seat(s) if matches!(**s, crate::card::seat::SeatEffect::PlayAsBasicLand)))
            && !(self.is_turn_of(player) && self.player(player).lands_played < self.land_plays_allowed(player) && !self.tail_cant_play_land(player, source))
        {
            return Err(err("这回合不能再下地"));
        }
        let o = self.obj(source);
        let owner_ok = if o.zone == Zone::Battlefield || crate::seat::planechase::is_planar(&o.def) { o.controller == player } else { o.owner == player };
        // 异能上写明了谁可以起动（crate::casting::activator）
        let owner_ok = self.activator_ok(player, source, &act).unwrap_or(owner_ok);
        if act.zone != o.zone || !owner_ok {
            return Err(err("不能从这里起动"));
        }
        if act.sorcery_speed && !self.sorcery_timing(player) && !self.stx_ability_flash(player, source, &act) {
            return Err(err("只能在法术时机起动"));
        }
        if !self.keyword_timing_ok(player, &act.ability) {
            return Err(err("现在不能起动"));
        }
        // 夸耀每回合能多起动几次（crate::statics）
        let per_turn = match self.stx_activation_limit(player, source, &act) {
            Some(Some(n)) if act.once_per_turn => n,
            Some(None) if act.once_per_turn => u32::MAX,
            _ => 1,
        };
        if act.once_per_turn && o.activations.get(&index).copied().unwrap_or(0) >= per_turn {
            return Err(err("本回合已经起动过"));
        }
        if !self.tail_activation_ok(player, source, index, &act) {
            return Err(err("现在不能起动（起动限制）"));
        }
        // 宣告的 X 有上限、或由别的数决定（crate::casting::announce）
        if !self.x_allowed(&act.ability, source, player, choices.x) {
            return Err(err("X 超过上限或不是规定的数"));
        }
        if (!choices.modes.is_empty() && act.ability.modes.is_none()) || choices.kicked || choices.flashback || choices.x > 0 && !crate::casting::variable_costs::announces_x(&act.cost) {
            return Err(err("起动式异能没有这些选项"));
        }
        if !self.activation_modes_ok(&act, source, player, &choices.modes) {
            return Err(err("模式选得不对"));
        }
        // 数量待定的费用项（`Sac<X/…>`、`PayLife<X>`）按宣告的 X 落成具体数量
        let act = self.concrete_activated(act, source, player, choices.x, &choices.targets);
        if self.split_second_active() {
            return Err(err("迅速：堆叠上有迅速咒语时不能起动"));
        }
        if !self.ability_activation_allowed(player, source) || self.stx_act_kind_blocked(player, source, Some(&act), None) {
            return Err(err("这个永久物的异能不能起动"));
        }
        self.check_targets(&act.ability.with_modes(&choices.modes), source, player, &choices.targets, choices.x, false)?;
        self.form_activation_check(player, source, &act, choices)?;
        if !self.can_pay_non_mana(player, source, &act.cost, choices) {
            return Err(err(NO_COST));
        }
        let picks = crate::casting::costs::picks_from_choices(&act.cost.parts, choices).unwrap_or_default();
        let (mut exclude, leaving) = self.activation_exclude(source, &act, &picks);
        // 菲瑞克西亚符号（含克里克把 {B} 当成的）里改付 2 点生命的个数由起动者选（107.4f）
        let mut mana = self.activation_due(player, source, &act, choices);
        if choices.phyrexian_life > mana.shards.iter().filter(|s| s.is_phyrexian()).count() as u32 {
            return Err(err("没有那么多菲瑞克西亚符号"));
        }
        let mut opts = crate::casting::costs::PayOpts { activation: Some((source, index)), phyrexian_life: choices.phyrexian_life, pool_only: choices.pool_picks.clone(), ..crate::casting::variable_costs::cost_opts(&act.cost) };
        if !choices.tap_to_pay.is_empty() {
            mana = self.hand_tapped_mana(player, &exclude, &choices.tap_to_pay, mana, &mut opts)?;
            exclude.extend(choices.tap_to_pay.iter().copied());
        }
        if self.plan_payment_leaving(player, &mana, &exclude, &leaving, &opts).is_none() {
            return Err(err(NO_MANA));
        }
        Ok(act)
    }

    /// 起动费用里不能拿来产法术力的永久物，和作费用离场、可以先横置产法术力的永久物（601.2g–h、602.2b）。
    /// 费用里有 {T} 的来源、横置作费用的、离场的来源自己都算前一种。
    pub(crate) fn activation_exclude(&self, source: ObjectId, act: &Activated, picks: &[Vec<ObjectId>]) -> (Vec<ObjectId>, Vec<ObjectId>) {
        let mut exclude = self.picks_on_battlefield(&act.cost.parts, picks);
        if act.cost.tap || act.cost.parts.iter().any(|p| matches!(p, CostPart::SacSelf | CostPart::ReturnSelf | CostPart::ExileSelf)) {
            exclude.push(source);
        }
        let leaving: Vec<ObjectId> = self.picks_leaving_battlefield(&act.cost.parts, picks).into_iter().filter(|&id| id != source).collect();
        exclude.retain(|id| !leaving.contains(id));
        (exclude, leaving)
    }

    pub(crate) fn activate(&mut self, player: PlayerId, source: ObjectId, index: usize, choices: Choices) -> Result<(), EngineError> {
        // 宣告的值先写进来源名下（校验、付费、结算读的都是它）
        let mut announced = None;
        if let Some(a) = self.activated_of(source).into_iter().nth(index) {
            let kinds = self.announce_kinds(&a.ability);
            self.announce_ok(player, &kinds, &choices.announced, &choices)?;
            self.write_announced(source, &kinds, &choices.announced, &choices);
            if !kinds.is_empty() {
                announced = Some(Box::new((kinds, choices.announced.clone(), choices.clone())));
            }
        }
        let act = self.check_activate(player, source, index, &choices)?;
        let picks = crate::casting::costs::picks_from_choices(&act.cost.parts, &choices).unwrap_or_default();
        let (mut exclude, leaving) = self.activation_exclude(source, &act, &picks);
        let mut opts = crate::casting::costs::PayOpts { activation: Some((source, index)), phyrexian_life: choices.phyrexian_life, pool_only: choices.pool_picks.clone(), ..crate::casting::variable_costs::cost_opts(&act.cost) };
        let mut mana = self.activation_due(player, source, &act, &choices);
        if !choices.tap_to_pay.is_empty() {
            mana = self.hand_tapped_mana(player, &exclude, &choices.tap_to_pay, mana, &mut opts)?;
            exclude.extend(choices.tap_to_pay.iter().copied());
        }
        // 能不横置来源自己就不横置（米斯拉工厂付 {1} 变身后还要攻击）
        let mut without_self = exclude.clone();
        without_self.push(source);
        let _best = crate::casting::pay_value::BestPay::enter();
        let mut payment = self
            .plan_payment_leaving(player, &mana, &without_self, &leaving, &opts)
            .or_else(|| self.plan_payment_leaving(player, &mana, &exclude, &leaving, &opts))
            .ok_or_else(|| {
                let _plain = crate::casting::pay_value::BestPay::leave();
                err(if self.plan_payment_leaving(player, &mana, &exclude, &leaving, &opts).is_none() { "付不起" } else { crate::casting::costs::PAIN_KILLS })
            })?;
        payment.tap_for_cost.extend(choices.tap_to_pay.iter().copied());
        *self.obj_mut(source).activations.entry(index).or_insert(0) += 1;
        self.tail_note_activation(source, index, &act);
        let (x, kicked) = (choices.x, self.obj(source).kicked);
        if let Some(special) = crate::keywords::special_action(&act.ability) {
            // 特殊动作（预示、谋划、延缓）：不用堆叠，付完费就做（116.2）
            self.pay_mana(player, &mana, &payment);
            self.pay_non_mana(player, source, &act.cost, &choices);
            self.kw.special_x = x;
            self.do_kw_special_action(player, source, special);
            self.refresh();
            self.priority = Some(player);
            return Ok(());
        }
        // 「付费不受这个效果影响」：特殊动作，不用堆叠（crate::statics）
        if Game::stx_is_ignore_action(&act) {
            self.pay_mana(player, &mana, &payment);
            self.pay_non_mana(player, source, &act.cost, &choices);
            self.stx_ignore(source, player);
            self.refresh();
            self.priority = Some(player);
            return Ok(());
        }
        // 静态异能（ST$）：不用堆叠，付完费就地生效（crate::card::activated）；
        // 「支付……来结束此效果」（触手虫、Licid）是特殊动作，也不用堆叠（116.2c）
        let ends_effect = act.ability.nodes.iter().any(|n| matches!(&n.effect, crate::card::Effect::Tail(t) if matches!(**t, crate::card::effects::misc::TailEffect::EndAnimate)));
        if ends_effect || crate::card::effects::params::act_of(&act.ability).is_some_and(|x| x.no_stack) {
            self.pay_mana(player, &mana, &payment);
            self.pay_non_mana(player, source, &act.cost, &choices);
            // 要问人（选牌、选目标……）就当场问（crate::suspend）
            let item = StackItem { card: None, source, controller: player, ability: Some(Arc::new(act.ability.clone())), targets: vec![], x, kicked, ctx: TriggerCtx::default(), optional: false };
            self.exec_asking_item(item);
            self.refresh();
            self.priority = Some(player);
            return Ok(());
        }
        if Game::is_special_action(&act) {
            // 特殊行动不用堆叠，做完优先权还在自己手里（116.2b）
            self.pay_mana(player, &mana, &payment);
            self.pay_non_mana(player, source, &act.cost, &choices);
            // 翻面费用里的 {X}：记到牌上，「翻成面朝上时……X」的触发读它（欧瑞梨的雪恨使；变身／伪装费用带 X 的牌同理）
            if crate::casting::variable_costs::announces_x(&act.cost) {
                self.obj_mut(source).x = x;
            }
            self.do_special_action(source, &act);
            self.refresh();
            self.priority = Some(player);
            return Ok(());
        }
        let serial = self.next_timestamp();
        self.stack.push(StackItem {
            card: None,
            source,
            controller: player,
            ability: Some(Arc::new(act.ability.with_modes(&choices.modes))),
            targets: choices.targets.clone(),
            x,
            kicked,
            ctx: TriggerCtx { serial, more: Some(Box::new(crate::state::CtxMore { ability_index: Some(index), announced, modes: choices.modes.clone(), ..Default::default() })), ..TriggerCtx::default() },
            optional: false,
        });
        if act.ability.modes.is_some() {
            self.flow3_note_modes(source, &choices.modes);
        }
        // 由别人选、随机选的目标在付费之前定（601.2c）
        self.fxp_choose_deferred_now(serial);
        self.pay_mana(player, &mana, &payment);
        self.cnt_note_activated(player, source, serial, &act, &payment);
        if act.ability.nodes.iter().any(|n| matches!(n.effect, crate::card::Effect::Keyword(crate::card::keyword::additions::KwEffect::CraftReturn))) {
            self.trx.paying = Some(crate::card::trigger::params::PayingFor::Craft);
        } else if crate::keywords::is_cycling(&act.ability) {
            self.trx.paying = Some(crate::card::trigger::params::PayingFor::Cycling);
        }
        self.pay_non_mana(player, source, &act.cost, &choices);
        self.flt_note_item_paid(serial, source);
        self.trx.paying = None;
        self.pay_form_costs(&choices);
        self.trx_after_activation(source, &act, &choices);
        self.flt_note_activation(source, &choices);
        self.kw_after_activate(&act, &choices);
        self.refresh();
        self.emit(Event::AbilityActivated { player, source });
        self.fire_spent_triggers_activation(player, source, serial);
        if crate::casting::variable_costs::waterbend_of(&act.cost.parts) > 0 {
            self.elemental_bend(player, 0);
        }
        if !choices.modes.is_empty() {
            self.trx_mechanic(crate::card::trigger::modes::Mechanic::Dilemma, player, None, 0);
        }
        if crate::keywords::is_cycling(&act.ability) {
            // 循环费用里的 {X}：牌已弃进坟场成了新对象，记到新对象上，「当你循环此牌时……X」的触发读它（聚鲨台风）
            if let Some(moved) = self.obj(source).moved_to {
                self.obj_mut(moved).x = x;
            }
            self.emit(Event::Cycled { player, card: source });
        }
        self.note_targets(player, source, serial, false, &choices.targets);
        self.priority = Some(player);
        self.fxp_defer_targets(serial);
        Ok(())
    }

    // ---------- 法术力 ----------

    /// 法术力异能的非法术力费用付不付得起；要挑牌的看有没有一种挑法付得起。
    fn mana_cost_payable(&self, player: PlayerId, source: ObjectId, ma: &ManaAbility) -> bool {
        if !ma.cost.parts.iter().any(|p| crate::casting::costs::pick_spec(p).is_some()) {
            return self.can_pay_non_mana(player, source, &ma.cost, &Choices::default());
        }
        self.enumerate_picks(player, source, &ma.cost.parts).into_iter().any(|p| self.can_pay_parts(player, source, &ma.cost, &p, 0))
    }

    /// 一个永久物的法术力异能：基本地类别自带的（305.6）在前，卡面的在后。产量封顶 [`MANA_AMOUNT_CAP`]。
    pub fn mana_abilities_of(&self, id: ObjectId) -> Vec<ManaAbility> {
        let hit = MANA_MEMO.with(|m| m.borrow().as_ref().filter(|(g, _)| std::ptr::eq(*g, self)).and_then(|(_, map)| map.get(&id).cloned()));
        if let Some(hit) = hit {
            return hit;
        }
        let out = self.mana_abilities_fresh(id);
        MANA_MEMO.with(|m| {
            if let Some((g, map)) = m.borrow_mut().as_mut() {
                if std::ptr::eq(*g, self) {
                    map.insert(id, out.clone());
                }
            }
        });
        out
    }

    fn mana_abilities_fresh(&self, id: ObjectId) -> Vec<ManaAbility> {
        let c = self.chars(id);
        let mut out: Vec<ManaAbility> = c
            .types
            .subtypes
            .iter()
            .filter_map(|s| Color::of_basic_land_type(s))
            .map(|col| ManaAbility { cost: Cost { tap: true, ..Cost::default() }, produce: ManaProduce::Color(col), amount: 1, ext: Default::default() })
            .collect();
        if !c.abilities_removed || c.keep_mana {
            out.extend(self.obj(id).def.mana_abilities.iter().cloned());
        }
        // 第 6 层赋予的法术力异能（失去异能之后获得的照样有）
        out.extend(c.granted.iter().filter_map(|g| match g {
            crate::card::activated::Granted::Mana(m) => Some(m.clone()),
            _ => None,
        }));
        // 大多数永久物走到这就结束了；下面「能不能起动」要过全场静态能力，几百个衍生物逐个过是平方级
        if out.is_empty() {
            return out;
        }
        // 「连法术力异能也不能起动」
        if self.obj(id).zone == Zone::Battlefield && !self.activation_allowed(self.obj(id).controller, id, true) {
            return vec![];
        }
        // 「改产别的法术力」的替代效果；选过的颜色、变量数量此刻定下；「指挥官颜色标识里的颜色」换成具体颜色；
        // 「能产的那几种」落成具体的颜色（效果长尾）
        // 「某一类（带 {T} 的、非地的）异能不能起动」逐条看
        let ctl = self.obj(id).controller;
        out.retain(|m| !self.stx_act_kind_blocked(ctl, id, None, Some(&m.cost)));
        out.into_iter()
            // 先定下选过的颜色与变量数量，替代效果才看得到「产两点或更多」
            .map(|m| self.finalize_mana(id, m))
            .map(|m| {
                let (amount, produce) = (m.amount, m.produce.clone());
                let mut m = self.replace_mana_ability(id, m);
                // 产量随所选颜色变的：「产两倍」照样按倍数改各色产量；改成产别的就不再按颜色分
                if let Some(n) = m.ext.color_amounts.as_mut() {
                    if m.produce != produce {
                        m.ext.color_amounts = None;
                    } else if amount > 0 && m.amount != amount {
                        n.iter_mut().for_each(|k| *k = (*k as u64 * m.amount as u64 / amount as u64).min(MANA_AMOUNT_CAP as u64) as u32);
                    }
                }
                m
            })
            .map(|m| self.or_chosen_mana(id, m))
            .map(|m| self.identity_mana(id, m))
            // 法术力异能上另加的费用（crate::casting::cost_change）
            .map(|m| self.mana_ability_extra(id, m))
            .filter_map(|m| self.tail_resolve_mana(id, m))
            .map(|mut m| {
                m.amount = m.amount.min(MANA_AMOUNT_CAP);
                m
            })
            .collect()
    }

    pub(crate) fn activate_mana(&mut self, player: PlayerId, source: ObjectId, index: usize, color: Option<Color>) -> Result<(), EngineError> {
        self.activate_mana_with(player, source, index, color, None, None)
    }

    pub(crate) fn activate_mana_pool(&mut self, player: PlayerId, source: ObjectId, index: usize, color: Option<Color>, pool_picks: Vec<usize>) -> Result<(), EngineError> {
        self.activate_mana_with(player, source, index, color, None, Some(pool_picks))
    }

    /// 费用里要挑牌（牺牲、重置……）的法术力异能：候选各项刚好够的直接挑定，否则一项一项问（605.3a 付费时做选择）。
    fn ask_mana_cost_picks(&mut self, pick: ManaPick) -> Result<(), EngineError> {
        let ma = self.mana_abilities_of(pick.source).into_iter().nth(pick.index).ok_or_else(|| err("没有这条法术力异能"))?;
        let specs: Vec<crate::casting::costs::PickSpec> = ma.cost.parts.iter().filter_map(crate::casting::costs::pick_spec).collect();
        let mut pick = pick;
        while let Some(spec) = specs.get(pick.done.len()) {
            let taken: Vec<ObjectId> = pick.done.iter().flatten().chain(&pick.partial).copied().collect();
            let mut options = self.mana_pick_options(&pick, &ma, spec, &taken);
            let (mut min, mut max) = (spec.n, spec.n);
            // 觅食（701.61）：三张坟场牌或一个食物（依格拉变成食物的生物也算），和施放／起动的闸门同一套问法：
            // 只剩一条路照那条路问准张数；两条都行先问 1..=3 张，挑了不到三张坟场牌就算走坟场这条路，接着问够。
            // 曾出错：荆棘穴觅粮者这类法术力异能原来按「正好三张」问，食物献不了、确定点不了
            if spec.more.forage {
                let (grave, food): (Vec<ObjectId>, Vec<ObjectId>) = options.iter().partition(|&&c| self.obj(c).zone == Zone::Graveyard);
                let need = 3usize.saturating_sub(pick.partial.len());
                (options, min, max) = if !pick.partial.is_empty() || food.is_empty() {
                    (grave, need, need)
                } else if grave.len() < 3 {
                    (food, 1, 1)
                } else {
                    let n = options.len().min(3);
                    (options, 1, n)
                };
            } else if self.is_var_pick(spec) {
                // 移去指示物、合计够数：张数不定，挑完按 var_pick_ok 核
                (min, max) = (1, options.len());
            }
            if options.len() < min || options.is_empty() && min > 0 {
                return Err(err("付不起"));
            }
            if min == max && options.len() == min {
                let mut all = std::mem::take(&mut pick.partial);
                all.extend(options);
                pick.done.push(all);
                continue;
            }
            let (player, source) = (pick.player, pick.source);
            self.kw.cost.mana_pick = Some(pick);
            self.awaiting = Some(Decision::PickCards { player, source: Some(source), purpose: crate::decision::Purpose::ManaAbilityCost, options, min, max });
            return Ok(());
        }
        self.activate_mana_with(pick.player, pick.source, pick.index, pick.color, Some(pick.done), pick.pool_picks)
    }

    /// 挑付费牌的候选：去掉已挑的；产的是挑的那张能产的（反射），只留能产所选颜色的。
    fn mana_pick_options(&self, pick: &ManaPick, ma: &ManaAbility, spec: &crate::casting::costs::PickSpec, taken: &[ObjectId]) -> Vec<ObjectId> {
        self.pick_candidates(pick.player, pick.source, spec)
            .into_iter()
            .filter(|c| !taken.contains(c))
            .filter(|&c| {
                !ma.ext.reflect_paid || {
                    let (cols, colorless) = self.producible_types(c);
                    // 候选合起来只产得出一种颜色时（场上的地全是山脉）异能落成固定那一色，起动时不带颜色
                    let fixed = match &ma.produce {
                        ManaProduce::Color(col) => Some(*col),
                        _ => None,
                    };
                    match pick.color.or(fixed) {
                        Some(col) => cols.contains(&col),
                        None => colorless,
                    }
                }
            })
            .collect()
    }

    pub(crate) fn answer_mana_cost_pick(&mut self, options: &[ObjectId], min: usize, max: usize, cards: Vec<ObjectId>) -> Result<(), EngineError> {
        let Some(mut pick) = self.kw.cost.mana_pick.take() else { return Err(err("没有在挑法术力异能的费用")) };
        let spec = self.mana_abilities_of(pick.source).into_iter().nth(pick.index).and_then(|ma| ma.cost.parts.iter().filter_map(crate::casting::costs::pick_spec).nth(pick.done.len()));
        let mut uniq = cards.clone();
        uniq.sort();
        uniq.dedup();
        let shape_ok = (min..=max).contains(&cards.len()) && uniq.len() == cards.len() && cards.iter().all(|c| options.contains(c));
        // 觅食走坟场这条路、还没挑够三张：记下，接着从剩下的坟场牌里问
        let forage = spec.as_ref().is_some_and(|s| s.more.forage);
        if shape_ok && forage && !cards.is_empty() && cards.iter().all(|&c| self.obj(c).zone == Zone::Graveyard) && pick.partial.len() + cards.len() < 3 {
            pick.partial.extend(cards);
            return self.ask_mana_cost_picks(pick);
        }
        let mut all = pick.partial.clone();
        all.extend(cards);
        let var_ok = spec.as_ref().and_then(|s| self.var_pick_ok(s, &all)).unwrap_or(true);
        if !shape_ok || !var_ok {
            let (player, source) = (pick.player, pick.source);
            self.kw.cost.mana_pick = Some(pick);
            self.awaiting = Some(Decision::PickCards { player, source: Some(source), purpose: crate::decision::Purpose::ManaAbilityCost, options: options.to_vec(), min, max });
            return Err(err("挑的牌不对"));
        }
        pick.partial.clear();
        pick.done.push(all);
        self.ask_mana_cost_picks(pick)
    }

    fn activate_mana_with(&mut self, player: PlayerId, source: ObjectId, index: usize, color: Option<Color>, picks: Option<Vec<Vec<ObjectId>>>, pool_picks: Option<Vec<usize>>) -> Result<(), EngineError> {
        let o = self.obj(source);
        // 手里、坟场里起动的（灵魂向导）；命令区里效果对象的（引导）
        let off_zone = (matches!(o.zone, Zone::Hand | Zone::Graveyard) && o.owner == player) || (o.zone == Zone::Command && self.mem.command.contains(&source));
        let ma = self.mana_abilities_of(source).into_iter().nth(index).ok_or_else(|| err("没有这条法术力异能"))?;
        // 谁能起动：缺省是操控者（crate::casting::mana_produce）；产的法术力可能另加用途（海盗行为）
        let Some(foreign_use) = self.mana_activator(player, source, &ma) else { return Err(err("不是你的永久物")) };
        if !(o.zone == Zone::Battlefield || off_zone) {
            return Err(err("不是你的永久物"));
        }
        let produced = match (&ma.produce, color) {
            (ManaProduce::Color(c), None) => Some(*c),
            // 选了颜色、此刻只产得出那一色的（献力只有一色）：选的就是它
            (ManaProduce::Color(c), Some(k)) if *c == k && ma.ext.color_amounts.is_some() => Some(k),
            (ManaProduce::Colorless, None) => None,
            (p @ (ManaProduce::AnyColor | ManaProduce::AnyCombo | ManaProduce::OneOf(_) | ManaProduce::ComboOf(_) | ManaProduce::OneOfOrColorless(_)), Some(c)) if p.can_make(Some(c)) => Some(c),
            (ManaProduce::AnyCombo | ManaProduce::ComboOf(_), None) if ma.amount > 1 => None,
            (ManaProduce::OneOfOrColorless(_) | ManaProduce::AnyDifferent(_) | ManaProduce::Special(_), None) => None,
            _ => return Err(err("产出的颜色不对")),
        };
        let needs_pick = ma.cost.parts.iter().any(|p| crate::casting::costs::pick_spec(p).is_some());
        let choices = match picks {
            Some(p) => crate::casting::costs::picks_into_choices(&ma.cost.parts, p, Choices::default()),
            None if needs_pick => {
                if !self.mana_usable_any(source, &ma) {
                    return Err(err("现在不能起动这条法术力异能"));
                }
                return self.ask_mana_cost_picks(ManaPick { player, source, index, color, done: vec![], partial: vec![], pool_picks });
            }
            None => Choices::default(),
        };
        if !self.can_pay_non_mana(player, source, &ma.cost, &choices) {
            return Err(err("费用付不起"));
        }
        if !self.mana_usable_any(source, &ma) {
            return Err(err("现在不能起动这条法术力异能"));
        }
        let mut exclude = vec![source];
        if let Some(p) = crate::casting::costs::picks_from_choices(&ma.cost.parts, &choices) {
            exclude.extend(self.picks_on_battlefield(&ma.cost.parts, &p));
        }
        let payment = self.plan_payment_opts(player, &ma.cost.mana, &exclude, &crate::casting::costs::PayOpts { mana_ability: Some((source, index)), pool_only: pool_picks, ..Default::default() }).ok_or_else(|| err("付不起"))?;
        // 磨的是牌库顶那张（「按磨掉那张牌的有色符号加」）
        let top = self.player(player).library.last().copied();
        self.pay_mana(player, &ma.cost.mana, &payment);
        self.pay_non_mana(player, source, &ma.cost, &choices);
        self.note_mana_use(source, index);
        // 产量按付费挑的牌算的（食物链：被放逐那张的法术力值＋1）：付完费用再定（法术力异能结算时才数，605.3b）
        let mut ma = ma;
        if needs_pick && self.obj(source).def.mana_abilities.iter().any(|m| m.ext.amount.is_some()) {
            if let Some(after) = self.mana_abilities_of(source).into_iter().nth(index) {
                ma.amount = after.amount;
            }
        }
        // 产量随所选颜色变的（尼克索斯的献力）：按选的颜色取；展示手牌产的（金属工匠）：问展示哪几张（605.3b 起动时就做，不用堆叠）
        ma.amount = crate::casting::mana_produce::amount_for(&ma, produced);
        if let Some((valid, per)) = ma.ext.reveal.clone() {
            ma.amount = per * self.reveal_for_mana(player, source, &valid, None) as u32;
        }
        // 几种各不相同的颜色：先问选哪几种（crate::casting::mana_produce）
        if let ManaProduce::AnyDifferent(each) = ma.produce {
            self.ask_mana_colors(player, source, index, each, ma);
            return Ok(());
        }
        // 颜色任意组合：问怎么分给五色（滤色地：分给它那两色）
        if color.is_none() {
            let among = match &ma.produce {
                ManaProduce::AnyCombo => Some(Color::ALL.to_vec()),
                ManaProduce::ComboOf(list) => Some(list.clone()),
                _ => None,
            };
            if let Some(among) = among {
                self.ask_mana_combo(player, source, index, ma, among);
                return Ok(());
            }
        }
        // 整条异能产的（选牌手、掷骰、掷硬币、除非任一牌手付费……）：当场做完（crate::casting::mana_produce）
        if let Some(script) = ma.ext.script.clone() {
            let amount = self.run_mana_script(player, source, &script);
            if amount > 0 && ma.cost.tap {
                self.emit(Event::TappedForMana { card: source, player });
            }
            self.emit(Event::ManaAbilityResolved { source, player, amount });
            return Ok(());
        }
        let before = self.pool_snapshot();
        let mut colors = 0u8;
        if let ManaProduce::Special(s) = &ma.produce {
            let mut add = self.special_mana(player, source, s, top);
            // 磨掉的牌费用里的两色混血符号：每个由你选加哪色（special_mana 先按第一色数了）
            if let (crate::casting::mana_produce::SpecialMana::MilledSymbols, Some(m)) = (&**s, top) {
                let hybrids: Vec<(crate::mana::Color, crate::mana::Color)> =
                    self.obj(m).def.mana_cost.shards.iter().filter_map(|sh| match sh.colors().as_slice() { [a, b] => Some((*a, *b)), _ => None }).collect();
                for (a, b) in hybrids {
                    let d = Decision::PickOptions { player, source: Some(source), purpose: crate::decision::Purpose::ManaColor, options: vec![crate::decision::Opt::Color(a), crate::decision::Opt::Color(b)], min: 1, max: 1 };
                    if matches!(self.mid_ask(d), Some(Action::PickOptions { picks }) if picks == [1]) && add[a.index()] > 0 {
                        add[a.index()] -= 1;
                        add[b.index()] += 1;
                    }
                }
            }
            for (i, n) in add.into_iter().enumerate() {
                if n > 0 {
                    colors |= 1 << i;
                }
                self.add_ability_mana(player, i, n, source, index, &ma);
            }
        } else {
            let i = produced.map_or(ManaPool::COLORLESS, |c| c.index());
            colors |= 1 << i;
            self.add_ability_mana(player, i, ma.amount, source, index, &ma);
            // 「每位牌手各加」：别的牌手也各加一份
            if ma.ext.each_player {
                for p in self.alive().into_iter().filter(|&p| p != player) {
                    self.add_ability_mana(p, i, ma.amount, source, index, &ma);
                    self.emit(Event::ManaAdded { player: p, colors });
                }
            }
        }
        self.emit(Event::ManaAdded { player, colors });
        if ma.cost.tap {
            self.flow3.produced.insert(source, produced);
            self.emit(Event::TappedForMana { card: source, player });
        }
        // 「选一种颜色，加一点那色」：选的颜色记在来源上，接着做的事按它来
        if ma.ext.note_color {
            if let Some(c) = produced {
                self.memory_mut(source).chosen_colors = vec![c];
            }
        }
        if let Some(then) = &ma.ext.then {
            self.mana_then(then, ma.ext.then_asks, source, player);
        }
        // 这次产了几点：池里在起动前那几点之后、这个来源加的
        let from = before.iter().find(|(p, _)| *p == player).map_or(0, |b| b.1);
        let amount = self.player(player).pool.units().iter().skip(from).filter(|m| m.source == Some(source)).count() as u32;
        // 「加 {R}{R}」第二点起是附带效果加的：照样记成这条异能产的（crate::casting::mana_produce）
        self.stamp_activation_mana(player, from, source, index, &ma);
        self.emit(Event::ManaAbilityResolved { source, player, amount });
        // 有用途限制的：加进来的那几点记上用途
        if let Some(v) = ma.ext.restrict.as_ref().or(foreign_use.as_ref()) {
            self.pool_into_restricted(before, v);
        }
        Ok(())
    }

}

/// 起动了费用里要挑牌的法术力异能、正在挑的那一次。
#[derive(Clone, Debug)]
pub(crate) struct ManaPick {
    player: PlayerId,
    source: ObjectId,
    index: usize,
    color: Option<Color>,
    /// 已挑好的各项
    done: Vec<Vec<ObjectId>>,
    /// 觅食走坟场这条路、还没挑够三张时已挑的
    partial: Vec<ObjectId>,
    /// 起动者亲手点名用池里的哪几点法术力付起动费用
    pool_picks: Option<Vec<usize>>,
}

/// 从 n 个里选 min..=max 个的所有组合（下标，升序）。
pub(crate) fn combos(n: usize, min: usize, max: usize) -> Vec<Vec<usize>> {
    let mut out = Vec::new();
    fn rec(start: usize, n: usize, k: usize, cur: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
        if cur.len() == k {
            out.push(cur.clone());
            return;
        }
        for i in start..n {
            cur.push(i);
            rec(i + 1, n, k, cur, out);
            cur.pop();
            if out.len() > 256 {
                return;
            }
        }
    }
    for k in min..=max.min(n) {
        let from = out.len();
        rec(0, n, k, &mut Vec::new(), &mut out);
        // 截断了：补几组首尾相接的连号，保证每个下标都出现在某组 k 个里：
        // 界面拿各组的并集当「可点的目标」，截掉的那些不补就永远点不到（泰菲力 −1 至多四个目标永久物）
        if k > 0 {
            let mut seen = vec![false; n];
            for c in &out[from..] {
                c.iter().for_each(|&i| seen[i] = true);
            }
            for i in (0..n).filter(|&i| !seen[i]) {
                let mut c: Vec<usize> = (0..k).map(|d| (i + d) % n).collect();
                c.sort_unstable();
                out.push(c);
            }
        }
    }
    out
}
