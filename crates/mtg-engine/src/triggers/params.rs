//! 触发、替代、持续时间、阶段这一块的规则层（编译在 card/trx.rs）：新触发模式的匹配、
//! 通用触发参数的检查（只触发一次、本回合第一次、每回合结算一次……）、这一块的条件，以及本回合的统计。

use std::collections::{BTreeMap, BTreeSet};


use crate::card::trigger::params::{SpellFilter, SpellProp, TrxCond, TrxTrigger};
use crate::card::{CardType, TriggerDef, ValidExpr};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, Step, Target, TriggerCtx, Zone};

/// 本回合统计的种类（「本回合第一次」要回头看的事）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Tally {
    LifeGained,
    LifeLost,
    Cycled,
    Scried,
    Surveiled,
    DiceRolled,
    Combats,
    /// 成为目标：(对象, 0)；成为某位牌手的咒语或异能的目标：(对象, 牌手+1)
    Targeted,
    Tapped,
    CountersOn,
    DamagedObj,
    Expended,
}

#[derive(Clone, Debug, Default)]
pub struct TrxState {
    /// 已经用掉的「只触发一次」（来源, 第几条）
    pub(crate) spent: BTreeSet<(ObjectId, usize)>,
    /// 整盘游戏触发过的次数（GameActivationLimit）
    pub(crate) game_counts: BTreeMap<(ObjectId, usize), u32>,
    /// 各来源的触发整盘触发过几次（`Count$ActivatedThisGame`）
    pub(crate) fired_game: BTreeMap<ObjectId, u32>,
    /// 本回合的统计：(种类, 甲, 乙) → 次数
    pub(crate) tally: BTreeMap<(Tally, u32, u32), u32>,
    /// 用这一块持续时间的效果对象 → 到期条件
    /// 被「你可以改为产生……」替代掉、还没问完的衍生物：(替代效果, 为谁产生, 衍生物, 数量)
    pub(crate) replaced_tokens: Vec<((ObjectId, usize), PlayerId, std::sync::Arc<crate::card::CardDef>, i32)>,
    /// 换区的「改为」替代做完说原来的换区照常（TrxEffect::Proceed）
    pub(crate) proceed: bool,
    /// 正在把搜寻牌库找到的牌移出牌库（「对手搜寻时找到的牌改为放逐」）
    pub(crate) found_searching: bool,
    /// 正在作为地下出的那位牌手（换区替代「被下出来的」看它）
    pub(crate) playing_land: Option<PlayerId>,
    /// 这张地靠谁给的许可从手以外的区下（效果对象算到它的来源上）；从手里下的是 None
    pub(crate) playing_permit: Option<ObjectId>,
    /// 本回合作为地下出来的（进场后的对象）
    pub(crate) played_lands: Vec<ObjectId>,
    /// 正在付的费用（「付突现／工艺／协力费用时」的触发看它）
    pub(crate) paying: Option<crate::card::trigger::params::PayingFor>,
    /// 排着等问人的替代异能；正在结算的那一条（来源, 第几条）
    pub(crate) deferred: Vec<crate::replacement::ask::Deferred>,
    pub(crate) active_repl: Option<(ObjectId, usize)>,
    /// 攒着的一批事件
    pub(crate) batch: crate::triggers::modes::TrxBatch,
    /// 上次看到的君主、结附关系（比对出「成为君主」「卸下」）
    pub(crate) last_monarch: Option<PlayerId>,
    pub(crate) attached: Vec<(ObjectId, ObjectId)>,
    /// 本回合被搭乘过的载具（每次一条）
    pub(crate) crewed_turn: Vec<ObjectId>,
    /// 换过操控者的永久物 → 最近一次换到谁（下次换时就是「原操控者」）
    pub(crate) prev_ctl: BTreeMap<ObjectId, PlayerId>,
    /// 本回合开始时的君主
    pub(crate) monarch_at_turn_start: Option<PlayerId>,
    /// 正在随机做事（随机弃牌、随机选目标、随机选模式）：大于 0 时发的事件记成随机的（triggers::cause）
    pub(crate) random: u32,
    /// 正在改变堆叠上咒语或异能的目标：这时的「成为目标」起因是改目标的那一项
    pub(crate) retargeting: u32,
    /// 随机弃掉的牌（坟场里的新对象），发完这一批弃牌就清
    pub(crate) random_discards: Vec<ObjectId>,
}

impl Game {
    pub(crate) fn tally(&self, k: Tally, a: u32, b: u32) -> u32 {
        self.trx.tally.get(&(k, a, b)).copied().unwrap_or(0)
    }

    fn bump(&mut self, k: Tally, a: u32, b: u32, n: u32) {
        *self.trx.tally.entry((k, a, b)).or_insert(0) += n;
    }

    /// 发事件的最后一步：记本回合的统计（触发已经判断完，统计里还不含这一件）。
    pub(crate) fn trx_observe(&mut self, ev: &Event) {
        self.trx_batch_note(ev);
        match ev {
            Event::StepBegan { step: Step::Untap, .. } if !self.fx_in_extra_phase() => {
                self.trx.tally.clear();
                self.trx.played_lands.clear();
                self.trx.crewed_turn.clear();
                self.trx.monarch_at_turn_start = self.fx.monarch;
            }
            Event::BecameCrewed { vehicle } => self.trx.crewed_turn.push(*vehicle),
            // 「成为贴附时……」的替代（crate::replacement::events）：贴附的各处都发这个事件，在这里统一接
            Event::Attached { card, to } => self.trx_attach_updates(*card, *to),
            Event::ControlChanged { card, controller } => {
                self.trx.prev_ctl.insert(*card, *controller);
            }
            Event::StepBegan { step: Step::BeginCombat, .. } => self.bump(Tally::Combats, 0, 0, 1),
            Event::LifeChanged { player, delta, .. } if *delta > 0 => self.bump(Tally::LifeGained, player.0 as u32, 0, 1),
            Event::LifeChanged { player, delta, .. } if *delta < 0 => self.bump(Tally::LifeLost, player.0 as u32, 0, 1),
            Event::Cycled { player, .. } => self.bump(Tally::Cycled, player.0 as u32, 0, 1),
            Event::Scried { player, surveil, .. } => self.bump(if *surveil { Tally::Surveiled } else { Tally::Scried }, player.0 as u32, 0, 1),
            Event::DiceRolled { player, .. } => self.bump(Tally::DiceRolled, player.0 as u32, 0, 1),
            Event::BecameTarget { target: Target::Object(o), controller, .. } => {
                self.bump(Tally::Targeted, o.0, 0, 1);
                self.bump(Tally::Targeted, o.0, controller.0 as u32 + 1, 1);
            }
            Event::Tapped { card } => self.bump(Tally::Tapped, card.0, 0, 1),
            Event::CountersAdded { card, .. } => self.bump(Tally::CountersOn, card.0, 0, 1),
            Event::Damage { target: Target::Object(o), .. } => self.bump(Tally::DamagedObj, o.0, 0, 1),
            _ => {}
        }
    }

    /// 触发了之后：「只触发一次」的记为用掉，整盘次数加一。
    pub(crate) fn trx_note_fired(&mut self, fired: &[(ObjectId, usize)]) {
        for &(src, i) in fired {
            *self.trx.fired_game.entry(src).or_insert(0) += 1;
            let Some(x) = self.obj(src).def.triggers.get(i).and_then(|t| t.ext.trx.clone()) else { continue };
            if x.one_off {
                self.trx.spent.insert((src, i));
            }
            if x.game_limit.is_some() {
                *self.trx.game_counts.entry((src, i)).or_insert(0) += 1;
            }
        }
        // 恩惠触发过就从命令区消失（已经触发的那一次照常结算）；BoonAmount 给了次数的用完才消失
        for &(src, i) in fired {
            if !self.flow3.boons.contains(&src) {
                continue;
            }
            let limit = self.obj(src).def.triggers.get(i).and_then(|t| t.ext.trx.as_ref()).and_then(|x| x.game_limit);
            let used = self.trx.game_counts.get(&(src, i)).copied().unwrap_or(1);
            if limit.map_or(true, |n| used >= n) {
                self.flow3.boons.retain(|&b| b != src);
                self.remove_effect_object(src);
            }
        }
    }

    /// 此刻在做这件事的咒语或异能的操控者（同步执行的替代、正在结算的那一项）。
    /// 放指示物的人：效果写明了的（Placer$），否则是正在做这件事的那一项的操控者，都没有（进场带指示物、付费）就是 `fallback`。
    pub(crate) fn counter_placer(&self, fallback: PlayerId) -> PlayerId {
        match self.tail.placer {
            Some(p) => p.unwrap_or(fallback),
            None => self.trx_cause_controller().unwrap_or(fallback),
        }
    }

    pub(crate) fn trx_cause_controller(&self) -> Option<PlayerId> {
        self.current_cause().map(|c| c.controller)
    }

    /// 通用触发参数的检查（在 trigger_ext_ok 里最先调用）。
    pub(crate) fn trx_trigger_ok(&self, src: ObjectId, index: usize, t: &TriggerDef, ctx: &TriggerCtx, ev: &Event) -> bool {
        let Some(x) = t.ext.trx.as_deref() else { return true };
        let you = self.obj(src).controller;
        if x.one_off && self.trx.spent.contains(&(src, index)) {
            return false;
        }
        if let Some(n) = x.game_limit {
            if self.trx.game_counts.get(&(src, index)).copied().unwrap_or(0) >= n {
                return false;
            }
        }
        // 「这条异能本回合已结算 n 次就不再触发」：按这一条数，不是整张牌（ResolvedLimit$）
        if let Some(n) = x.resolved_limit {
            if self.track.resolved_triggers.get(&(src, index)).copied().unwrap_or(0) >= n {
                return false;
            }
        }
        if x.first_time && !self.trx_first_time(src, index, ctx, ev) {
            return false;
        }
        if let Some(v) = &x.player {
            // 横置、移去指示物：做这件事的牌手；其余是抓牌、弃牌的牌手
            let p = match ev {
                Event::Tapped { .. } | Event::CountersRemoved { .. } => self.trx_cause_controller(),
                _ => ctx.player,
            };
            if !p.is_some_and(|p| self.player_matches_from(v, p, you, Some(src))) {
                return false;
            }
        }
        if let Some((cmp, rhs)) = &x.amount {
            let o = self.obj(src);
            if !cmp.test(ctx.amount, self.eval_amount(rhs, src, you, o.x, ctx)) {
                return false;
            }
        }
        if x.random && !ctx.random() {
            return false;
        }
        if let Some(v) = &x.cause_card {
            if !ctx.cause().is_some_and(|c| self.card_matches(v, c.source, src, you)) {
                return false;
            }
        }
        if let Some(v) = &x.cause_player {
            let p = match ev {
                // 放指示物：没有咒语或异能在做就算那个永久物的操控者放的（进场带指示物之类）
                Event::CountersAdded { card, .. } => Some(self.counter_placer(self.obj(*card).controller)),
                Event::PlayerCountersAdded { player, .. } => Some(self.counter_placer(*player)),
                // 一批换区在 run() 里才发：起因按这批换区发生时记下的（疯帽小丑）
                Event::ZoneBatch { .. } => self.event_cause(ev).map(|c| c.controller),
                _ => self.trx_cause_controller(),
            };
            if !p.is_some_and(|p| self.player_matches_from(v, p, you, Some(src))) {
                return false;
            }
        }
        if let Some(v) = &x.blocked {
            if !ctx.attacker.is_some_and(|a| self.card_matches(v, a, src, you)) {
                return false;
            }
        }
        if let Some(f) = &x.spell {
            let Some(card) = ctx.card else { return false };
            if !self.trx_spell_ok(f, card, src, you, ctx) {
                return false;
            }
        }
        if let Some((cmp, n)) = x.counter_amount {
            let Event::CountersAdded { card, kind, .. } = ev else { return false };
            if !cmp.test(self.obj(*card).counters.get(kind).copied().unwrap_or(0), n) {
                return false;
            }
        }
        if let Some(first) = x.first_in_draw_step {
            let p = ctx.player.unwrap_or(you);
            let is_first = self.step == Step::Draw && self.is_turn_of(p) && self.kw.draws.get(&p).copied().unwrap_or(0) == 1;
            if is_first != first {
                return false;
            }
        }
        if x.valiant {
            let Some(card) = ctx.card else { return false };
            if self.tally(Tally::Targeted, card.0, you.0 as u32 + 1) > 0 {
                return false;
            }
        }
        if x.while_paying.is_some() && self.trx.paying != x.while_paying {
            return false;
        }
        if x.attack_different {
            let Some(card) = ctx.card else { return false };
            let Some(c) = self.combat.as_ref() else { return false };
            let Some(&(_, mine)) = c.attackers.iter().find(|(a, _)| *a == card) else { return false };
            let me = self.defending_player(mine);
            if !c.attackers.iter().any(|&(a, t)| a != card && self.defending_player(t) != me) {
                return false;
            }
        }
        if let Some((cmp, n)) = x.instance_amount {
            let (Event::DamageBatch { hits }, Some(s)) = (ev, ctx.card) else { return false };
            if !hits.iter().any(|&(h, _, amt, _)| h == s && cmp.test(amt, n)) {
                return false;
            }
        }
        if let Some(v) = &x.first_of_each {
            let (Event::SpellCast { player, card, .. }, true) = (ev, true) else { return false };
            let first = v.alts.iter().any(|a| {
                let one = ValidExpr { alts: vec![a.clone()] };
                self.card_matches(&one, *card, src, you)
                    && self.stx.cast_this_turn.iter().filter(|&&(p, c, t)| p == *player && t == self.turn && self.card_matches(&one, c, src, you)).count() == 1
            });
            if !first {
                return false;
            }
        }
        if x.not_played && !ctx.remembered.iter().any(|t| matches!(t, Target::Object(o) if !self.trx.played_lands.contains(o))) {
            return false;
        }
        if x.scry_to_bottom && self.cnt_last_scry().1 == 0 {
            return false;
        }
        if x.snow_color_spent {
            let Some(card) = ctx.card else { return false };
            let colors = self.chars(card).colors.clone();
            let snow = |m: ObjectId| self.chars(m).types.has_supertype(crate::card::Supertype::Snow);
            let hit = self.track.spent.get(&card).is_some_and(|s| s.sources.iter().any(|&m| snow(m) && self.flow3.produced.get(&m).copied().flatten().is_some_and(|c| colors.contains(&c))));
            if !hit {
                return false;
            }
        }
        if x.single_target_hit {
            let Some(r) = self.resolving.as_ref() else { return false };
            let flat: Vec<Target> = r.item.targets.iter().flatten().copied().collect();
            if !r.item.is_spell() || flat.len() != 1 || ctx.target != Some(flat[0]) {
                return false;
            }
        }
        if x.not_attacking_tap {
            let Some(card) = ctx.card else { return false };
            if self.step == Step::DeclareAttackers && self.combat.as_ref().is_some_and(|c| c.attackers.iter().any(|(a, _)| *a == card)) {
                return false;
            }
        }
        if x.target_is_source_owner {
            let (Some(s), Some(Target::Player(p))) = (ctx.card, ctx.target) else { return false };
            if self.obj(s).owner != p {
                return false;
            }
        }
        if let Some(zs) = &x.origin {
            let Some(c) = ctx.card else { return false };
            if !self.track.came_from.get(&c).is_some_and(|z| zs.contains(z)) {
                return false;
            }
        }
        if x.not_first_land && self.player(ctx.player.unwrap_or(you)).lands_played < 2 {
            return false;
        }
        if let Some(v) = &x.original_controller {
            let Some(c) = ctx.card else { return false };
            let prev = self.trx.prev_ctl.get(&c).copied().unwrap_or(self.obj(c).owner);
            if !self.player_matches_from(v, prev, you, Some(src)) {
                return false;
            }
        }
        if let Some(n) = x.new_counter_amount {
            let Event::CountersRemoved { card, kind, .. } = ev else { return false };
            if self.obj(*card).counters.get(kind).copied().unwrap_or(0) != n {
                return false;
            }
        }
        if x.first_attack {
            let Some(a) = ctx.attacker.or(ctx.card) else { return false };
            if self.track.attacks.iter().filter(|(c, _)| *c == a).count() != 1 {
                return false;
            }
        }
        if x.single_target {
            let Event::SpellCast { targets, .. } = ev else { return false };
            if targets.iter().flatten().count() != 1 {
                return false;
            }
        }
        if let Some(v) = &x.can_target_other {
            let Event::SpellCast { card, targets, .. } = ev else { return false };
            let Some(item) = self.stack.iter().find(|s| s.card == Some(*card)) else { return false };
            let Some(si) = targets.iter().position(|t| t.len() == 1) else { return false };
            let Some(slot) = item.ability.as_ref().and_then(|a| a.slots.get(si)) else { return false };
            let old = targets[si][0];
            let ok = self.legal_targets(slot, item.source, item.controller).into_iter().any(|t| {
                t != old
                    && match t {
                        Target::Object(o) => self.card_matches(v, o, src, you),
                        Target::Player(p) => self.player_matches_from(v, p, you, Some(src)),
                    }
            });
            if !ok {
                return false;
            }
        }
        if let Some(v) = &x.defender {
            let Some(a) = ctx.attacker.or(ctx.card) else { return false };
            if !self.defender_of(a).is_some_and(|d| self.player_matches_from(v, d, you, Some(src))) {
                return false;
            }
        }
        if let Some(v) = &x.blocker {
            if !ctx.blocker.is_some_and(|b| self.card_matches(v, b, src, you)) {
                return false;
            }
        }
        if let Some((cmp, n)) = x.blocker_amount {
            let Some(a) = ctx.attacker.or(ctx.card) else { return false };
            let k = self.combat.as_ref().map_or(0, |c| c.blocks.iter().filter(|(_, x)| *x == a).count()) as i32;
            if !cmp.test(k, n) {
                return false;
            }
        }
        if x.produced_colorless {
            let Event::TappedForMana { card, .. } = ev else { return false };
            if self.flow3.produced.get(card) != Some(&None) {
                return false;
            }
        }
        if x.produced_chosen {
            let Event::TappedForMana { card, .. } = ev else { return false };
            let chosen = self.memory(src).and_then(|m| m.chosen_colors.first().copied());
            if chosen.is_none() || self.flow3.produced.get(card) != Some(&chosen) {
                return false;
            }
        }
        if x.not_this_ability {
            let acting = self.track.acting.last().copied().or_else(|| self.resolving.as_ref().map(|r| r.item.source));
            if acting.is_some_and(|a| self.effect_host(a) == src) {
                return false;
            }
        }
        if let Some(v) = &x.life_from_spell {
            let spell = self.resolving.as_ref().and_then(|r| r.item.card);
            if !spell.is_some_and(|c| self.card_matches(v, c, src, you)) {
                return false;
            }
        }
        if x.from_effect || x.by_self {
            let Some(c) = self.trx_cause_controller() else { return false };
            if x.by_self && ctx.player != Some(c) {
                return false;
            }
        }
        true
    }

    /// 触发由谁操控（`TriggerController$`）；None＝来源的操控者。
    pub(crate) fn trx_trigger_controller(&self, t: &TriggerDef, ctx: &TriggerCtx) -> Option<PlayerId> {
        use crate::card::trigger::params::CtlFrom;
        match t.ext.trx.as_ref()?.controller_from? {
            CtlFrom::TriggeredCard => ctx.card.map(|c| self.obj(c).controller),
            CtlFrom::TriggeredPlayer => ctx.player,
            CtlFrom::OriginalController => ctx.card.map(|c| self.trx.prev_ctl.get(&c).copied().unwrap_or(self.obj(c).owner)),
        }
    }

    /// 「本回合第一次」：按统计看这件事此前本回合有没有发生过；没有专门统计的看这条触发本回合触发过没有。
    fn trx_first_time(&self, src: ObjectId, index: usize, ctx: &TriggerCtx, ev: &Event) -> bool {
        match ev {
            Event::LifeChanged { player, delta, .. } if *delta > 0 => self.tally(Tally::LifeGained, player.0 as u32, 0) == 0,
            Event::LifeChanged { player, .. } => self.tally(Tally::LifeLost, player.0 as u32, 0) == 0,
            Event::Cycled { player, .. } => self.tally(Tally::Cycled, player.0 as u32, 0) == 0,
            Event::Scried { player, surveil, .. } => self.tally(if *surveil { Tally::Surveiled } else { Tally::Scried }, player.0 as u32, 0) == 0,
            Event::BecameTarget { target: Target::Object(o), .. } => self.tally(Tally::Targeted, o.0, 0) == 0,
            Event::Tapped { card } => self.tally(Tally::Tapped, card.0, 0) == 0,
            Event::CountersAdded { card, .. } => self.tally(Tally::CountersOn, card.0, 0) == 0,
            _ => {
                let _ = ctx;
                self.kw.trigger_counts.get(&(src, index)).copied().unwrap_or(0) == 0
            }
        }
    }

    /// 施放的咒语符不符合 `ValidSA$` 一类的条件。
    fn trx_spell_ok(&self, f: &SpellFilter, card: ObjectId, src: ObjectId, you: PlayerId, ctx: &TriggerCtx) -> bool {
        let spent = self.track.spent.get(&card);
        f.alts.iter().any(|alt| {
            alt.iter().all(|p| match p {
                SpellProp::ManaSpent(cmp, rhs) => {
                    let n = spent.map_or(0, |s| s.colors.iter().sum::<u32>()) as i32;
                    cmp.test(n, self.eval_amount(rhs, src, you, self.obj(src).x, ctx))
                }
                SpellProp::ManaFromTreasure => spent.is_some_and(|s| s.sources.iter().any(|&m| self.chars(m).types.has_subtype("Treasure"))),
                SpellProp::ManaFromCreature(n) => spent.map_or(0, |s| s.sources.iter().filter(|&&m| self.chars(m).types.has(CardType::Creature)).count()) as u32 >= *n,
                SpellProp::ManaFromSelf => spent.is_some_and(|s| s.sources.contains(&src)),
                SpellProp::ManaSpentByOther => spent.is_some_and(|s| s.payers().iter().any(|&p| p != self.obj(card).controller)),
                SpellProp::Kicked => self.obj(card).kicked,
                SpellProp::Teamwork => self.kw_condition(&crate::card::keyword::rare::KwCond::Teamwork, card, ctx),
                SpellProp::NoColoredMana => spent.map_or(true, |s| s.colors[..5].iter().all(|&c| c == 0)),
                SpellProp::Card(v) => self.card_matches(v, card, src, you),
                SpellProp::HasX => self.obj(card).def.mana_cost.x > 0,
                SpellProp::NumTargets(cmp, n) => {
                    let mut ts: Vec<Target> = self.stack.iter().filter(|s| s.card == Some(card)).flat_map(|s| s.targets.iter().flatten().copied()).collect();
                    ts.sort();
                    ts.dedup();
                    cmp.test(ts.len() as i32, *n)
                }
                SpellProp::Modal => self.obj(card).def.spell.as_ref().is_some_and(|s| s.modes.is_some()),
                SpellProp::CasterDoesntOwn => self.obj(card).owner != self.obj(card).controller,
            })
        })
    }

    /// 这一块补的触发模式的匹配。
    pub(crate) fn trx_trigger_matches(&self, t: &TrxTrigger, ev: &Event, src: ObjectId, you: PlayerId) -> Vec<TriggerCtx> {
        let vm = |v: &Option<ValidExpr>, id: ObjectId| v.as_ref().map_or(true, |v| self.card_matches(v, id, src, you));
        let pm = |v: &Option<ValidExpr>, p: PlayerId| v.as_ref().map_or(true, |v| self.player_matches_from(v, p, you, Some(src)));
        let tm = |v: &Option<ValidExpr>, t: Target| v.as_ref().map_or(true, |v| self.target_matches(v, t, src, you));
        match (t, ev) {
            (TrxTrigger::CommitCrime { player }, Event::BecameTarget { target, controller, serial, .. }) => {
                if !self.trx_is_crime(*target, *controller) || !pm(player, *controller) {
                    return vec![];
                }
                // 同一个咒语或异能指定了好几个对手的东西：只算一次犯罪
                let earlier = self.events.iter().rev().take_while(|e| matches!(e, Event::BecameTarget { serial: s, .. } if s == serial));
                for e in earlier {
                    if let Event::BecameTarget { target: t2, controller: c2, .. } = e {
                        if self.trx_is_crime(*t2, *c2) {
                            return vec![];
                        }
                    }
                }
                vec![TriggerCtx { player: Some(*controller), stack_ref: *serial, ..TriggerCtx::default() }]
            }
            (TrxTrigger::RolledDie { player, result, sides, number, once, visit_attractions, sa_only, non_sa_only }, Event::DiceRolled { player: p, sides: s, result: r }) => {
                if !pm(player, *p) || sides.is_some_and(|x| x != *s) || result.as_ref().is_some_and(|x| !x.test(*r, *s)) {
                    return vec![];
                }
                if *visit_attractions && !self.seat.rolling_to_visit {
                    return vec![];
                }
                if *sa_only && self.resolving.is_none() {
                    return vec![];
                }
                if *non_sa_only && self.resolving.is_some() {
                    return vec![];
                }
                if number.is_some_and(|n| self.tally(Tally::DiceRolled, p.0 as u32, 0) + 1 != n) {
                    return vec![];
                }
                // 「一个或多个骰子」只在一批掷完时触发一次（看下面的 DiceBatch）
                if *once {
                    return vec![];
                }
                vec![TriggerCtx { player: Some(*p), amount: *r, ..TriggerCtx::default() }]
            }
            (TrxTrigger::RolledDie { player, result, sides, once: true, visit_attractions, sa_only, non_sa_only, .. }, Event::DiceBatch { player: p, sides: s, results }) => {
                if !pm(player, *p) || sides.is_some_and(|x| x != *s) || !results.iter().any(|r| result.as_ref().map_or(true, |x| x.test(*r, *s))) {
                    return vec![];
                }
                if *visit_attractions && !self.seat.rolling_to_visit {
                    return vec![];
                }
                if *sa_only && self.resolving.is_none() {
                    return vec![];
                }
                if *non_sa_only && self.resolving.is_some() {
                    return vec![];
                }
                // 「等于结果」取这一批的总和，「任一结果」看最大值（Cnt::TriggerMax）
                let more = Some(Box::new(crate::state::CtxMore { dice: results.clone(), ..Default::default() }));
                vec![TriggerCtx { player: Some(*p), amount: results.iter().sum(), more, ..TriggerCtx::default() }]
            }
            (TrxTrigger::DayTimeChanges, Event::DayNightChanged { .. }) => vec![TriggerCtx::default()],
            (TrxTrigger::DamageAll { source, target, combat }, Event::DamageBatch { hits }) => {
                let hit: Vec<&(ObjectId, Target, i32, bool)> = hits.iter().filter(|(s, t, _, c)| combat.map_or(true, |x| x == *c) && vm(source, *s) && tm(target, *t)).collect();
                if hit.is_empty() {
                    return vec![];
                }
                let player = hit.iter().find_map(|h| if let Target::Player(p) = h.1 { Some(p) } else { None });
                // 这一批里受伤的全记下（「这样受到伤害的对手数」，crate::count::history）
                let mut remembered: Vec<Target> = Vec::new();
                for h in &hit {
                    if !remembered.contains(&h.1) {
                        remembered.push(h.1);
                    }
                }
                let more = Some(Box::new(crate::state::CtxMore { targets: remembered.clone(), ..Default::default() }));
                vec![TriggerCtx { player, amount: hit.iter().map(|h| h.2).sum(), card: Some(hit[0].0), target: Some(hit[0].1), remembered, more, ..TriggerCtx::default() }]
            }
            (TrxTrigger::ManaExpend { player, amount }, Event::ManaExpended { player: p, from, to }) => {
                if pm(player, *p) && *from < *amount && *to >= *amount {
                    vec![TriggerCtx { player: Some(*p), amount: *amount as i32, ..TriggerCtx::default() }]
                } else {
                    vec![]
                }
            }
            (TrxTrigger::More(m), ev) => self.trx_mode_matches(m, ev, src, you),
            (TrxTrigger::FlippedCoin { player, win, once }, Event::CoinFlipped { player: p, won, .. }) if pm(player, *p) && win.map_or(true, |w| w == *won) => {
                // 一次掷好几枚：紧挨着的前一件事也是这位牌手掷硬币，就是同一批
                if *once && matches!(self.events.last(), Some(Event::CoinFlipped { player: q, .. }) if q == p) {
                    return vec![];
                }
                vec![TriggerCtx { player: Some(*p), ..TriggerCtx::default() }]
            }
            _ => vec![],
        }
    }

    /// 700.13：指定对手、对手的咒语或永久物、对手坟场里的牌为目标就是犯罪。
    fn trx_is_crime(&self, target: Target, by: PlayerId) -> bool {
        let victim = match target {
            Target::Player(p) => Some(p),
            Target::Object(o) => match self.obj(o).zone {
                Zone::Battlefield | Zone::Stack => Some(self.obj(o).controller),
                Zone::Graveyard => Some(self.obj(o).owner),
                _ => None,
            },
        };
        victim.is_some_and(|v| self.is_opponent(by, v))
    }

    /// 付法术力之后：记下本回合耗用了多少（耗用 n，701.?）。
    pub(crate) fn trx_expend(&mut self, player: PlayerId, n: u32) {
        if n == 0 {
            return;
        }
        let from = self.tally(Tally::Expended, player.0 as u32, 0);
        self.bump(Tally::Expended, player.0 as u32, 0, n);
        self.emit(Event::ManaExpended { player, from, to: from + n });
    }

    /// 这一块的条件。
    pub(crate) fn trx_condition(&self, c: &TrxCond, source: ObjectId, you: PlayerId, ctx: &TriggerCtx) -> bool {
        match c {
            TrxCond::Steps(steps) => steps.contains(&self.step),
            TrxCond::FirstCombat => self.tally(Tally::Combats, 0, 0) <= 1,
            TrxCond::FirstUpkeep => self.cnt.upkeeps <= 1,
            TrxCond::FirstUpkeepOfGame => self.turn == 1 && self.cnt.upkeeps <= 1,
            TrxCond::MostLifeUnique => {
                let lives: Vec<i32> = self.alive().iter().map(|&p| self.player(p).life).collect();
                let max = lives.iter().copied().max().unwrap_or(0);
                lives.iter().filter(|&&l| l == max).count() == 1
            }
            TrxCond::ManaSpent { color, spent } => (self.track.spent.get(&source).map_or(0, |s| s.colors[*color]) > 0) == *spent,
            TrxCond::AdamantAny => self.track.spent.get(&source).is_some_and(|s| s.colors[..5].iter().any(|&c| c >= 3)),
            TrxCond::DefendingPoisoned => ctx.player.is_some_and(|p| self.player_counter(p, &crate::card::CounterKind::Named("POISON".into())) > 0),
            TrxCond::Life { active, cmp, rhs } => {
                let p = if *active { self.active } else { you };
                cmp.test(self.player(p).life, self.eval_amount(rhs, source, you, self.obj(source).x, ctx))
            }
            TrxCond::VictimSharesColorWithSource => match (ctx.card, ctx.target) {
                (Some(s), Some(Target::Object(v))) => self.is_creature(v) && self.chars(v).colors.iter().any(|c| self.chars(s).colors.contains(c)),
                _ => false,
            },
            TrxCond::CauseTargetsVictim { spell_only, cause_is_source } => {
                let Some(r) = self.resolving.as_ref() else { return false };
                (!*spell_only || r.item.is_spell())
                    && (!*cause_is_source || r.item.card.is_some() && r.item.card == ctx.card)
                    && ctx.target.is_some_and(|t| r.item.targets.iter().flatten().any(|&x| x == t))
            }
            TrxCond::PlayedBy(alts) => {
                let Some(c) = ctx.card else { return false };
                alts.iter().any(|a| {
                    let by = if a.land && self.trx.playing_land.is_some() {
                        self.trx.playing_land
                    } else if a.spell && self.obj(c).zone == Zone::Stack {
                        Some(self.obj(c).controller)
                    } else {
                        None
                    };
                    // 「如果你以此法施放／下出」：只认靠这个来源的许可下的，照常施放的、别人施放的都不算
                    if a.via_permit {
                        let through = if a.land && self.trx.playing_land.is_some() {
                            self.trx.playing_permit.is_some_and(|s| s == source || s == self.effect_host(source))
                        } else {
                            self.played_through(c, source)
                        };
                        if !through {
                            return false;
                        }
                    }
                    by.is_some_and(|p| a.player.as_ref().map_or(true, |v| self.player_matches_from(v, p, you, Some(source))))
                })
            }
            TrxCond::FirstExtraDraw => {
                let p = ctx.player.unwrap_or(you);
                let drawn = self.kw.draws.get(&p).copied().unwrap_or(0) as i32;
                // 自己回合过了抓牌步骤，那一张算抓牌步骤的
                let step_card = (self.is_turn_of(p) && !matches!(self.step, Step::Untap | Step::Upkeep) && drawn > 0) as i32;
                drawn - step_card == 0
            }
            TrxCond::ByCycling { nonland } => self.resolving.as_ref().is_some_and(|r| {
                !r.item.is_spell() && r.item.ability.as_deref().is_some_and(crate::keywords::is_cycling) && (!*nonland || !self.chars(r.item.source).is(crate::card::CardType::Land))
            }),
            TrxCond::NotCycling => self.trx.paying != Some(crate::card::trigger::params::PayingFor::Cycling),
            TrxCond::CastThisTurn(cmp, n) => cmp.test(self.kw.spells_cast.get(&you).copied().unwrap_or(0) as i32, *n),
            TrxCond::OnTriggered { amount, cmp, rhs } => {
                let Some(card) = ctx.card else { return false };
                cmp.test(self.eval_amount(amount, card, you, self.obj(card).x, ctx), *rhs)
            }
            TrxCond::ReplAmount(cmp, rhs) => ctx.amount == 0 || cmp.test(ctx.amount, self.eval_amount(rhs, source, you, self.obj(source).x, ctx)),
            TrxCond::PlacedBy(v) => {
                let placer = self.trx_cause_controller().or_else(|| ctx.card.map(|c| self.obj(c).controller));
                placer.is_some_and(|p| self.player_matches_from(v, p, you, Some(source)))
            }
            TrxCond::ByEffect => self.trx_cause_controller().is_some(),
            // 只在换区替代里按这次换区判断（trx_move_repl_ok）
            TrxCond::MoveIsDiscard => false,
            TrxCond::SpellResolved => ctx.card.is_some_and(|c| matches!(self.events.last(), Some(Event::Resolved { source }) if *source == c)),
            TrxCond::CauseBy(v) => self.trx_cause_controller().is_some_and(|p| self.player_matches_from(v, p, you, Some(source))),
            TrxCond::CauseIsAffected => ctx.player.is_some() && self.trx_cause_controller() == ctx.player,
            TrxCond::EnduringStory(has) => self.kw.enduring.contains(&you) == *has,
            TrxCond::DayNeither => self.day_night.day.is_none(),
            TrxCond::MostCardsUnique => {
                let hands: Vec<usize> = self.alive().iter().map(|&p| self.player(p).hand.len()).collect();
                let max = hands.iter().copied().max().unwrap_or(0);
                hands.iter().filter(|&&n| n == max).count() == 1
            }
            TrxCond::ByModular => self.midway_by_modular(),
            TrxCond::FoundSearching => self.trx.found_searching,
            TrxCond::CauseSpell(v) => self.resolving.as_ref().and_then(|r| r.item.card).is_some_and(|c| self.card_matches(v, c, source, you)),
        }
    }

    /// 换区替代的条件：「这次是弃牌」按这次换区判断，其余照常。
    pub(crate) fn trx_move_repl_ok(&self, c: &crate::card::ability::Condition, src: ObjectId, id: ObjectId, discard: bool) -> bool {
        use crate::card::ability::Condition as C;
        match c {
            C::Trx(t) if **t == TrxCond::MoveIsDiscard => discard,
            C::All(list) => list.iter().all(|x| self.trx_move_repl_ok(x, src, id, discard)),
            c => {
                let o = self.obj(src);
                self.condition_at(c, src, o.controller, o.kicked, o.x, &TriggerCtx { card: Some(id), ..TriggerCtx::default() })
            }
        }
    }

    /// 改数量类替代判断条件时的上下文（知道要改的是谁）。
    pub(crate) fn trx_query_ctx(&self, q: &crate::keywords::ReplQuery) -> TriggerCtx {
        use crate::keywords::ReplQuery as Q;
        match q {
            Q::Damage { source, target, .. } => TriggerCtx { card: Some(*source), target: Some(*target), ..TriggerCtx::default() },
            Q::Counter { card, .. } => TriggerCtx { card: Some(*card), ..TriggerCtx::default() },
            Q::Life { player } | Q::Token { player, .. } => TriggerCtx { player: Some(*player), ..TriggerCtx::default() },
        }
    }

    /// 改数量类替代：这次（知道数量了）条件还成立吗。
    pub(crate) fn trx_repl_guard(&self, src: ObjectId, index: usize, ctx: &TriggerCtx) -> bool {
        let o = self.obj(src);
        self.repls(src).get(index).and_then(|r| r.condition.as_ref()).map_or(true, |c| self.condition_at(c, src, o.controller, o.kicked, o.x, ctx))
    }
}
