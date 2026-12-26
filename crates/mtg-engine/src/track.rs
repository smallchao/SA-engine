//! 对局史：筛选条件与计数要回头看的事，这张牌本回合才进来吗、是怎么施放的、受过谁的伤、被谁放逐的、
//! 本回合谁进攻过、哪条异能结算了几次。
//!
//! 只从事件流里记（发事件时最先记，触发判断时就已看得到），不参与别的规则。对象换区就是新编号（400.7），
//! 按编号记天然就「离开再回来是新的一张」；旧编号的记录留着当最后已知信息。

use std::collections::BTreeMap;

use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, Step, Target, Zone};

thread_local! {
    /// 正在算施放费用的那张牌：(牌, 施放者, 从哪个区)。
    static CASTING: std::cell::Cell<Option<(ObjectId, PlayerId, Zone)>> = const { std::cell::Cell::new(None) };
}

/// 算施放费用期间，`wasCastFrom…` 把这张牌当成「这次从 from 被施放」（601.2f：费用在咒语上了堆叠之后才定）。
/// 不然还没施放的牌一律算「不是从手施放的」：比尔博从手施放也减、返照反而不减。
pub(crate) struct CastingGuard(Option<(ObjectId, PlayerId, Zone)>);
impl CastingGuard {
    pub(crate) fn enter(card: ObjectId, player: PlayerId, from: Zone) -> CastingGuard {
        CastingGuard(CASTING.with(|c| c.replace(Some((card, player, from)))))
    }
}
/// 正在算施放（费用、可选费用、赋予的关键字）的那张牌由谁施放；不在算这张牌时为 None。
pub(crate) fn casting_player(card: ObjectId) -> Option<PlayerId> {
    CASTING.with(|c| c.get()).filter(|&(c, _, _)| c == card).map(|(_, p, _)| p)
}
impl Drop for CastingGuard {
    fn drop(&mut self) {
        CASTING.with(|c| c.set(self.0));
    }
}

thread_local! {
    /// 正在算费用的这张牌靠哪条许可施放：(牌, 许可的来源)。
    static CAST_PERMIT: std::cell::Cell<Option<(ObjectId, ObjectId)>> = const { std::cell::Cell::new(None) };
}

/// 算施放费用期间记下「这张牌靠这条许可施放」：牌还没上堆叠，`Spell.MayPlaySource` 查不到上堆叠时才记的来源。
/// 「若你如此作，它具有神器共鸣」（熔炉暴君齐歌利）这类要在算费用时就生效。
pub(crate) struct CastPermitGuard(Option<(ObjectId, ObjectId)>);
impl CastPermitGuard {
    pub(crate) fn enter(card: ObjectId, source: ObjectId) -> CastPermitGuard {
        CastPermitGuard(CAST_PERMIT.with(|c| c.replace(Some((card, source)))))
    }
}
impl Drop for CastPermitGuard {
    fn drop(&mut self) {
        CAST_PERMIT.with(|c| c.set(self.0));
    }
}

/// 这张牌正在算费用、靠的那条许可的来源。
pub(crate) fn casting_permit_of(card: ObjectId) -> Option<ObjectId> {
    CAST_PERMIT.with(|c| c.get()).filter(|&(c, _)| c == card).map(|(_, s)| s)
}

thread_local! {
    /// 正在替这个来源的异能判目标：(来源, 是起动式)。咒语不设。
    static TARGETING_ABILITY: std::cell::Cell<Option<(ObjectId, bool)>> = const { std::cell::Cell::new(None) };
}

/// 判目标期间记下「指的是这个来源的哪种异能」：来源是牌，光看牌分不出咒语、起动和触发，
/// 「反起动式／反触发式异能的辟邪」（Volatile Stormdrake）要靠它。
pub(crate) struct TargetingAbilityGuard(Option<(ObjectId, bool)>);
impl TargetingAbilityGuard {
    pub(crate) fn enter(source: ObjectId, activated: bool) -> TargetingAbilityGuard {
        TargetingAbilityGuard(TARGETING_ABILITY.with(|c| c.replace(Some((source, activated)))))
    }
}
impl Drop for TargetingAbilityGuard {
    fn drop(&mut self) {
        TARGETING_ABILITY.with(|c| c.set(self.0));
    }
}

/// `id` 正以某种异能的身份指定目标时，那条异能是不是起动式。
pub(crate) fn targeting_ability(id: ObjectId) -> Option<bool> {
    TARGETING_ABILITY.with(|c| c.get()).filter(|&(s, _)| s == id).map(|(_, activated)| activated)
}

thread_local! {
    /// 正在判定触发条件时，事件携带的触发牌手（如 `OwnedBy TriggeredActivator`）：(触发来源, 牌手)。
    static TRIGGER_MATCH_PLAYER: std::cell::Cell<Option<(ObjectId, PlayerId)>> = const { std::cell::Cell::new(None) };
}

/// 判定触发条件期间把事件牌手暴露给 `seat_ctx_item`，让 `ValidCard$ Card.!OwnedBy TriggeredActivator`
/// 这类引用触发者的条件能读到当前事件的施放者，而不是空上下文或堆叠上旧触发的上下文。
pub(crate) struct TriggerMatchPlayerGuard(Option<(ObjectId, PlayerId)>);
impl TriggerMatchPlayerGuard {
    pub(crate) fn enter(source: ObjectId, player: PlayerId) -> TriggerMatchPlayerGuard {
        TriggerMatchPlayerGuard(TRIGGER_MATCH_PLAYER.with(|c| c.replace(Some((source, player)))))
    }
}
impl Drop for TriggerMatchPlayerGuard {
    fn drop(&mut self) {
        TRIGGER_MATCH_PLAYER.with(|c| c.set(self.0));
    }
}

pub(crate) fn trigger_match_player(source: ObjectId) -> Option<PlayerId> {
    TRIGGER_MATCH_PLAYER.with(|c| c.get()).filter(|&(s, _)| s == source).map(|(_, p)| p)
}

thread_local! {
    /// 判定条件或算计数期间的现场 `(source, x, ctx)`：让筛选里的 `TriggeredCard`、
    /// `TriggeredCard$CardPower` 等在触发判定期（尚未放上堆叠或结算）也能读到当前事件上下文。
    static FILTER_CTX: std::cell::RefCell<Vec<(ObjectId, u32, crate::state::TriggerCtx)>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub(crate) struct FilterCtxGuard(bool);
impl FilterCtxGuard {
    pub(crate) fn enter_if_nonempty(source: ObjectId, x: u32, ctx: &crate::state::TriggerCtx) -> FilterCtxGuard {
        let active = ctx.card.is_some()
            || ctx.new_card.is_some()
            || ctx.player.is_some()
            || ctx.replaced.is_some()
            || ctx.attacker.is_some()
            || ctx.blocker.is_some()
            || ctx.target.is_some()
            || !ctx.remembered.is_empty();
        if active {
            FILTER_CTX.with(|c| c.borrow_mut().push((source, x, ctx.clone())));
        }
        FilterCtxGuard(active)
    }
}
impl Drop for FilterCtxGuard {
    fn drop(&mut self) {
        if self.0 {
            FILTER_CTX.with(|c| {
                c.borrow_mut().pop();
            });
        }
    }
}

pub(crate) fn filter_ctx(source: ObjectId) -> Option<(u32, crate::state::TriggerCtx)> {
    FILTER_CTX.with(|c| c.borrow().iter().rev().find(|(s, _, _)| *s == source).map(|(_, x, ctx)| (*x, ctx.clone())))
}

thread_local! {
    /// 正在给这个来源依次选目标（601.2c）：前面的目标位已经选好的目标。
    static CHOOSING: std::cell::RefCell<Option<(ObjectId, Vec<Vec<Target>>)>> = const { std::cell::RefCell::new(None) };
    /// 上面这份有没有被筛选读过（读过＝这个目标位的候选跟着前面的目标变）。
    static CHOOSING_READ: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// 施放、起动时给第 N 个目标位找候选期间，筛选里提到「前面的目标」（`TargetedPlayerCtrl`、`AttachedTo ParentTarget`……）
/// 就照前 N-1 个目标位已选的取：咒语还没上堆叠，别处取不到，候选会是空的（「至多一个目标」就被悄悄跳过）。
pub(crate) struct ChoosingGuard(Option<(ObjectId, Vec<Vec<Target>>)>);
impl ChoosingGuard {
    pub(crate) fn enter(source: ObjectId, chosen: &[Vec<Target>]) -> ChoosingGuard {
        CHOOSING_READ.with(|r| r.set(false));
        ChoosingGuard(CHOOSING.with(|c| c.replace(Some((source, chosen.to_vec())))))
    }

    /// 进来之后筛选有没有读过已选的目标。
    pub(crate) fn was_read(&self) -> bool {
        CHOOSING_READ.with(|r| r.get())
    }
}
impl Drop for ChoosingGuard {
    fn drop(&mut self) {
        CHOOSING.with(|c| *c.borrow_mut() = self.0.take());
    }
}

/// 正在给 `source` 依次选目标时，前面已选好的目标。
pub(crate) fn choosing_targets(source: ObjectId) -> Option<Vec<Vec<Target>>> {
    CHOOSING.with(|c| {
        let c = c.borrow();
        let (s, chosen) = c.as_ref()?;
        (*s == source).then(|| {
            CHOOSING_READ.with(|r| r.set(true));
            chosen.clone()
        })
    })
}

thread_local! {
    /// 正在算施放费用的那张牌这次选了付「可选附加费用」（搜集证据……）：(牌, 付了没)。
    static CASTING_OPTIONAL: std::cell::Cell<Option<(ObjectId, bool)>> = const { std::cell::Cell::new(None) };
}

/// 算施放费用期间，「若付了可选费用则减费」（啃咬罪行：搜集了证据就少 {2}）要看这次的选择，
/// 牌还没上堆叠，它身上的 optional_paid 还没记。
pub(crate) struct CastingOptionalGuard(Option<(ObjectId, bool)>);
impl CastingOptionalGuard {
    pub(crate) fn enter(card: ObjectId, paid: bool) -> CastingOptionalGuard {
        CastingOptionalGuard(CASTING_OPTIONAL.with(|c| c.replace(Some((card, paid)))))
    }
}
impl Drop for CastingOptionalGuard {
    fn drop(&mut self) {
        CASTING_OPTIONAL.with(|c| c.set(self.0));
    }
}

/// 正在算施放费用的那张牌。601.2a 先把它移上堆叠、601.2f 才定费用，所以这期间计数不该在原来的区（坟场、手牌）里数到它
/// （绝望终局伊莫库从坟场施放，不把自己算成坟场里的生物牌）。
pub(crate) fn costing_spell() -> Option<ObjectId> {
    CASTING_OPTIONAL.with(|c| c.get()).map(|(id, _)| id)
}

/// 这张牌正在算费用、且这次选了付可选费用。
pub(crate) fn casting_optional_paid(card: ObjectId) -> bool {
    CASTING_OPTIONAL.with(|c| c.get()).is_some_and(|(id, paid)| id == card && paid)
}

#[derive(Clone, Debug, Default)]
pub struct Track {
    /// 查过几次状态动作（「到下次查状态动作为止」按它判到期）
    pub sba_checks: u64,
    /// 本回合开始时的对象编号：编号不小于它的对象都是本回合进入所在区的（换区、产生都拿新编号）
    pub turn_first: u32,
    /// 离开某区的旧对象 → 离开前在哪个区（最后已知的区）
    pub left_from: BTreeMap<ObjectId, Zone>,
    /// 换区得到的新对象 → 从哪个区来
    pub came_from: BTreeMap<ObjectId, Zone>,
    /// 施放出来的永久物（进战场后的对象）→ (施放者, 从哪个区施放)
    pub cast: BTreeMap<ObjectId, (PlayerId, Option<Zone>)>,
    /// 放逐区里的牌 → 放逐它的那个来源（效果对象记它的来源）
    pub exiled_with: BTreeMap<ObjectId, ObjectId>,
    /// 本回合的每一笔伤害：(来源, 受伤者, 数量, 是否战斗伤害)
    pub damage: Vec<(ObjectId, Target, i32, bool)>,
    /// 本回合宣告过的进攻：(生物, 被攻击者)
    pub attacks: Vec<(ObjectId, Target)>,
    /// 本回合征召过的进攻者（`enlistedThisCombat`）
    pub enlisted: Vec<ObjectId>,
    /// 本回合宣告过的阻挡：(阻挡者, 进攻者)
    pub blocks: Vec<(ObjectId, ObjectId)>,
    /// 每位牌手上一个自己的回合里进攻过的生物
    pub attacked_last_turn: BTreeMap<PlayerId, Vec<ObjectId>>,
    /// 本回合各来源的咒语／异能结算了几次
    pub resolved: BTreeMap<ObjectId, u32>,
    /// 本回合各条触发式异能结算了几次：(来源, 第几条触发)
    pub resolved_triggers: BTreeMap<(ObjectId, usize), u32>,
    /// 本回合各条起动式异能结算了几次：(来源, 第几条起动式异能)
    pub resolved_activated: BTreeMap<(ObjectId, usize), u32>,
    /// 本回合各牌手牺牲过的永久物（离场前的对象）
    pub sacrificed: Vec<(PlayerId, ObjectId)>,
    /// 本回合离开坟场、战场的牌（离开前的对象）
    pub left_graveyard: Vec<ObjectId>,
    pub left_battlefield: Vec<ObjectId>,
    /// 本回合各牌手犯罪的次数（700.13：指定对手或对手的东西为目标）
    pub crimes: BTreeMap<PlayerId, u32>,
    /// 本回合弃掉的牌（进坟场后的对象）
    pub discarded: Vec<(PlayerId, ObjectId)>,
    /// 本回合抓的牌（手上的对象）
    pub drawn: Vec<ObjectId>,
    /// 同步执行（替代效果、进场附带）时正在做事的来源，放逐记到它名下
    pub(crate) acting: Vec<ObjectId>,
    /// 本局已经过的回合数（每位牌手各自）
    pub turns_taken: BTreeMap<PlayerId, u32>,
    /// 当前回合的主动牌手
    active: Option<PlayerId>,
    /// 施放咒语时付的法术力（堆叠上的对象，结算进场后抄给新对象）
    pub spent: BTreeMap<ObjectId, Spent>,
    /// 最近一次付费付掉的每一点（crate::casting::costs 的 pay_mana 写，记到咒语、异能名下时读）
    pub(crate) last_paid: Vec<crate::mana::PaidMana>,
    /// 本回合开始时（重置之前）未横置的永久物；上一回合清除步骤时先记在 `untapped_pending`
    pub started_untapped: Vec<ObjectId>,
    untapped_pending: Vec<ObjectId>,
    /// 步骤计数（每开始一个步骤加一），给「自你上一个维持步骤以来」定先后
    step_stamp: u64,
    /// 各牌手最近两个维持步骤开始时的步骤计数
    upkeep_stamps: BTreeMap<PlayerId, Vec<u64>>,
    /// 进攻或阻挡过的生物：(生物, 步骤计数)
    fought: Vec<(ObjectId, u64)>,
    /// 以掘穴放逐的牌 → 掘穴的那个咒语（进场后换成永久物）
    pub delved: BTreeMap<ObjectId, ObjectId>,
    /// 咒语施放完成（费用付清、在堆叠上了）那一刻的对象编号界线：此前随它放逐的才是施放时付费放逐的
    pub cast_sealed: BTreeMap<ObjectId, u32>,
    /// 「你赢得这盘游戏」「目标牌手输掉这盘游戏」最近一次是哪个来源结算出来的（界面的特殊胜利成就读它，规则不读）
    pub outcome_source: Option<ObjectId>,
}

/// 施放一个咒语（或起动一条异能）付的法术力。
#[derive(Clone, Debug, Default)]
pub struct Spent {
    /// 各颜色（W U B R G 无色）付了几点
    pub colors: [u32; 6],
    /// 每一点的来源（能认出来的）
    pub sources: Vec<ObjectId>,
    /// 每一点的全部来历：谁付的、怎么产的、是不是替 X 付的
    pub paid: Vec<crate::mana::PaidMana>,
}

impl Spent {
    /// 从一笔付费记下来（召集、即兴横置的不算法术力）。
    pub(crate) fn of(paid: &[crate::mana::PaidMana]) -> Spent {
        let mut s = Spent { paid: paid.to_vec(), ..Spent::default() };
        for p in paid {
            s.colors[p.mana.color] += 1;
            s.sources.extend(p.mana.source);
        }
        s
    }

    /// 替 X 付的各颜色点数。
    pub fn x_colors(&self) -> [u32; 6] {
        let mut out = [0u32; 6];
        for p in self.paid.iter().filter(|p| p.x) {
            out[p.mana.color] += 1;
        }
        out
    }

    /// 付过法术力的牌手（协力：别人也可能付）。
    pub fn payers(&self) -> Vec<PlayerId> {
        let mut out: Vec<PlayerId> = self.paid.iter().map(|p| p.payer).collect();
        out.sort();
        out.dedup();
        out
    }
}

impl Game {
    /// 放逐区里的 `card` 算不算「随 `host` 放逐」：记录挂在 host 名下，或挂在换区成了 host 的旧对象名下
    /// （作为费用献祭的命运之币、正在进场的咒语）。旧对象是堆叠上的咒语时只认施放时付费放逐的：
    /// 施放完成后它自己的触发放逐的不算（新生宗师的「夺体」，607.2），和进场后转记录的规矩一样。
    pub(crate) fn exiled_with_linked(&self, card: ObjectId, recorded: ObjectId, host: ObjectId) -> bool {
        if recorded == host {
            return true;
        }
        if self.obj(recorded).moved_to != Some(host) {
            return false;
        }
        match self.track.cast_sealed.get(&recorded) {
            Some(&m) if self.track.left_from.get(&recorded) == Some(&Zone::Stack) => card.0 < m,
            _ => true,
        }
    }

    /// 发事件时最先调用：记下筛选、计数要回头看的事。
    pub(crate) fn track_event(&mut self, ev: &Event) {
        if let Event::StepBegan { step, active, .. } = ev {
            self.track.step_stamp += 1;
            match step {
                Step::Cleanup => self.track.untapped_pending = self.battlefield.iter().copied().filter(|&id| !self.obj(id).tapped).collect(),
                Step::Untap if !self.fx_in_extra_phase() => self.track.started_untapped = std::mem::take(&mut self.track.untapped_pending),
                Step::Upkeep => {
                    // 队伍共用回合：这也是队友的维持（810.6）
                    let team = if *active == self.active { self.turn_team() } else { vec![*active] };
                    let t = &mut self.track;
                    for p in team {
                        let ups = t.upkeep_stamps.entry(p).or_default();
                        ups.push(t.step_stamp);
                        if ups.len() > 2 {
                            ups.remove(0);
                        }
                    }
                    // 只留还可能被「自上一个维持以来」看到的
                    if let Some(oldest) = t.upkeep_stamps.values().map(|u| u[0]).min() {
                        if t.upkeep_stamps.len() >= self.players.len() {
                            t.fought.retain(|&(_, s)| s >= oldest);
                        }
                    }
                }
                _ => {}
            }
        }
        match ev {
            Event::StepBegan { step: Step::Untap, active, .. } if !self.fx_in_extra_phase() => {
                // 队伍共用回合：这个回合也是队友的回合（810.6），「你的第 N 个回合」队友一起数。
                // 只记主动牌手的话，二打一座位［你、首领、队友］第一回合后主动牌手一直是队友，你的回合数永远停在 1
                let team = if *active == self.active { self.turn_team() } else { vec![*active] };
                let t = &mut self.track;
                if let Some(prev) = t.active {
                    t.attacked_last_turn.insert(prev, t.attacks.iter().map(|(a, _)| *a).collect());
                }
                t.active = Some(*active);
                t.turn_first = self.objects.len() as u32;
                t.damage.clear();
                t.attacks.clear();
                t.enlisted.clear();
                t.blocks.clear();
                t.resolved.clear();
                t.resolved_triggers.clear();
                t.resolved_activated.clear();
                t.sacrificed.clear();
                t.left_graveyard.clear();
                t.left_battlefield.clear();
                t.crimes.clear();
                t.discarded.clear();
                t.drawn.clear();
                for p in team {
                    *t.turns_taken.entry(p).or_insert(0) += 1;
                }
            }
            Event::ZoneChanged { from, to, from_zone, to_zone, .. } => {
                self.track.left_from.insert(*from, *from_zone);
                self.track.came_from.insert(*to, *from_zone);
                if *to_zone == Zone::Exile {
                    if let Some(host) = self.acting_source() {
                        self.track.exiled_with.insert(*to, host);
                        // 放逐的是突变合成的永久物：组成它的每一张都「由它放逐」（O 环的「放逐的那张牌」指它们全部）
                        for s in self.split_siblings(*to).to_vec() {
                            self.track.exiled_with.insert(s, host);
                        }
                    }
                }
                match from_zone {
                    Zone::Graveyard => self.track.left_graveyard.push(*from),
                    Zone::Battlefield => self.track.left_battlefield.push(*from),
                    _ => {}
                }
                if *from_zone == Zone::Stack && *to_zone == Zone::Battlefield {
                    // 施放时选的类别（「作为附加费用，选一个生物类别」）：永久物接着认
                    if let Some(types) = self.memory(*from).map(|m| m.chosen_types.clone()).filter(|t| !t.is_empty()) {
                        if self.memory(*to).map_or(true, |m| m.chosen_types.is_empty()) {
                            self.memory_mut(*to).chosen_types = types;
                        }
                    }
                    // 施放时作费用放逐的牌（注视并放逐）：咒语成了永久物，由永久物接着认。
                    // 施放完成后它自己的触发放逐的不算（新生宗师的「夺体」）：那不是和永久物上哪条异能关联的放逐（607.2）
                    let sealed = self.track.cast_sealed.get(from).copied();
                    for (card, h) in self.track.exiled_with.iter_mut() {
                        if *h == *from && sealed.map_or(true, |m| card.0 < m) {
                            *h = *to;
                        }
                    }
                    for h in self.track.delved.values_mut() {
                        if *h == *from {
                            *h = *to;
                        }
                    }
                    if let Some(s) = self.track.spent.get(from).cloned() {
                        self.track.spent.insert(*to, s);
                    }
                    if let Some(z) = self.obj(*from).ext.cast_from {
                        let caster = self.obj(*from).controller;
                        self.track.cast.insert(*to, (caster, Some(z)));
                    }
                }
            }
            Event::Damage { source, target, amount, combat } => self.track.damage.push((*source, *target, *amount, *combat)),
            Event::AttackersDeclared { attackers } => {
                self.track.attacks.extend(attackers.iter().copied());
                let s = self.track.step_stamp;
                self.track.fought.extend(attackers.iter().map(|&(a, _)| (a, s)));
            }
            Event::BlockersDeclared { blocks, .. } => {
                self.track.blocks.extend(blocks.iter().copied());
                let s = self.track.step_stamp;
                self.track.fought.extend(blocks.iter().map(|&(b, _)| (b, s)));
            }
            Event::Resolved { source } => *self.track.resolved.entry(*source).or_insert(0) += 1,
            Event::Sacrificed { card, player } => self.track.sacrificed.push((*player, *card)),
            Event::Discarded { player, card } => self.track.discarded.push((*player, *card)),
            Event::Drew { player, card } => {
                self.track.drawn.push(*card);
                // 触发收集之前就算上这一张：「每回合抓第二张牌时」（Drawn | Number$ 2）抓第二张时要看到 2
                *self.kw.draws.entry(*player).or_insert(0) += 1;
            }
            Event::BecameTarget { target, controller, .. } => {
                let victim = match *target {
                    Target::Player(p) => Some(p),
                    Target::Object(o) => match self.obj(o).zone {
                        Zone::Battlefield | Zone::Stack => Some(self.obj(o).controller),
                        Zone::Graveyard => Some(self.obj(o).owner),
                        _ => None,
                    },
                };
                if victim.is_some_and(|v| v != *controller) {
                    *self.track.crimes.entry(*controller).or_insert(0) += 1;
                }
            }
            _ => {}
        }
    }

    /// 施放咒语付完法术力：记下付掉的每一点（刚付的在 last_paid，协助的那份已并进去）。
    pub(crate) fn note_spent(&mut self, card: ObjectId, _player: PlayerId, payment: &crate::casting::costs::Payment) {
        let paid = std::mem::take(&mut self.track.last_paid);
        self.track.spent.insert(card, Spent::of(&paid));
        self.flt_note_convoke(card, &payment.tap_for_cost);
        for &g in &payment.delve {
            if let Some(now) = self.obj(g).moved_to {
                self.track.delved.insert(now, card);
            }
        }
    }


    /// 此刻在做事的来源：同步执行的，或正在结算的那一项（效果对象算它的来源）。
    fn acting_source(&self) -> Option<ObjectId> {
        let s = self.track.acting.last().copied().or_else(|| self.resolving.as_ref().map(|r| r.item.source))?;
        Some(self.effect_host(s))
    }

    /// 自这位牌手上一个维持步骤开始以来进攻或阻挡过（正在他的维持步骤里时，看的是再前一个）。
    pub(crate) fn fought_since_upkeep(&self, id: ObjectId, player: PlayerId) -> bool {
        let ups = self.track.upkeep_stamps.get(&player).map(Vec::as_slice).unwrap_or(&[]);
        let in_his_upkeep = self.step == Step::Upkeep && ups.last() == Some(&self.track.step_stamp);
        let since = match (in_his_upkeep, ups) {
            (true, [a, _]) | (false, [.., a]) => *a,
            _ => 0,
        };
        self.track.fought.iter().any(|&(c, s)| c == id && s >= since)
    }

    /// 从某回合中途开局（场景、续局）：记下这回合的主动牌手，到下一回合的重置步骤才知道「上一回合」是谁的
    /// （「上一个自己的回合进攻过」靠它，crate::engine 的 start_at）。
    pub(crate) fn track_turn_of(&mut self, active: PlayerId) {
        self.track.active = Some(active);
    }

    /// 最后已知的区：还在就是现在的区，已换区的是离开前那个区。
    pub fn last_zone(&self, id: ObjectId) -> Zone {
        match self.obj(id).zone {
            Zone::Gone => self.track.left_from.get(&id).copied().unwrap_or(Zone::Gone),
            z => z,
        }
    }

    /// 「这条异能本回合是第几次结算」（`Count$ResolvedThisTurn`）：正在结算的这一次也算。按异能各自计数
    /// （同一来源的另一条触发、起动式异能结算过不算，Forge getResolvedThisTurn 也是每条异能各自的）；
    /// 认不出是哪一条的（不在结算中、没记编号）按来源合计。
    pub(crate) fn resolved_this_turn(&self, source: ObjectId) -> i32 {
        let cur = self.resolving.as_ref().filter(|r| r.item.source == source);
        let more = cur.and_then(|r| r.item.ctx.more.as_ref());
        let done = match (more.and_then(|m| m.trigger_index), more.and_then(|m| m.ability_index)) {
            (Some(ti), _) => self.track.resolved_triggers.get(&(source, ti)).copied().unwrap_or(0),
            (None, Some(ai)) => self.track.resolved_activated.get(&(source, ai)).copied().unwrap_or(0),
            _ => self.track.resolved.get(&source).copied().unwrap_or(0),
        };
        done as i32 + cur.is_some() as i32
    }

    /// 本回合进入它现在（或离开前）所在的区。
    pub fn entered_this_turn(&self, id: ObjectId) -> bool {
        id.0 >= self.track.turn_first
    }

    /// 以咒语施放出来的：(施放者, 从哪个区)。堆叠上的咒语看它自己；正在算施放费用的那张按这次施放算（[`CastingGuard`]）。
    pub fn cast_info(&self, id: ObjectId) -> Option<(PlayerId, Option<Zone>)> {
        if let Some((c, p, z)) = CASTING.with(|c| c.get()) {
            if c == id {
                return Some((p, Some(z)));
            }
        }
        let o = self.obj(id);
        match (o.zone, o.ext.cast_from) {
            (Zone::Stack, Some(z)) => Some((o.controller, Some(z))),
            _ => self.track.cast.get(&id).copied().or_else(|| {
                // 本回合施放记录里存的是堆叠上那个对象：结算离开堆叠后照最后已知的算
                // （「若你本回合未从手上施放过咒语」数 ThisTurnCast 时，结算完的咒语原来全被当成没施放过）
                o.ext.cast_from.filter(|_| self.mem.turn.cast.contains(&id)).map(|z| (o.controller, Some(z)))
            }),
        }
    }
}
