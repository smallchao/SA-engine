//! 这一块的持续状态：复制效果（第 1 层）、控制权效果（第 2 层）、到期条件、防止伤害护盾、君主、逼战、
//! 额外回合与额外战斗。每次 refresh 先在这里把第 1、2 层套好，再由 statics/layers.rs 从第 4 层往下算。

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::card::ability::{Ability, Effect, Node};
use crate::card::statics::Mod;
use crate::card::{Amount, CardDef, Defined, Keyword, StaticDef, ValidExpr, Who};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, PendingTrigger, Step, Target, TriggerCtx, Zone};

use crate::effects::objects::{AtEot, ObjEffect};
use crate::duration::Until;


#[derive(Clone, Debug)]
pub(crate) struct CopyFx {
    /// 结算出它的那个咒语或异能的来源（只给界面标「谁给的」，规则不读）
    pub source: Option<ObjectId>,
    pub timestamp: u64,
    pub target: ObjectId,
    pub def: Arc<CardDef>,
    /// 照着谁的样子：被复制的那张牌的名字（「但名称仍是……」的复制品，定义里的名字不是它）
    pub looks: String,
    pub until: Vec<Until>,
    /// 被复制的是衍生物时，那个衍生物本来的定义（界面按它找衍生物卡图；DIY 衍生物也靠它，名字查不到图）
    pub token_card: Option<Arc<CardDef>>,
    /// 复制的是房间：门都锁着时的那份定义（crate::faces 的 room_base）。`def` 是按这个永久物自己开着的门算出来的
    pub room: Option<Arc<CardDef>>,
}

#[derive(Clone, Debug)]
pub(crate) struct ControlFx {
    /// 结算出它的那个咒语或异能的来源（只给界面标「谁给的」，规则不读）
    pub source: Option<ObjectId>,
    pub timestamp: u64,
    pub target: ObjectId,
    pub controller: PlayerId,
    pub until: Vec<Until>,
    /// 「只要……」的状态检查（来源, 检查）：成立就结束
    pub check: Option<(ObjectId, Box<crate::effects::objects::ControlCheck>)>,
}

/// 防止接下来 N 点伤害的护盾（615.7），本回合有效。
#[derive(Clone, Debug)]
pub(crate) struct Shield {
    /// 结算出它的那个咒语或异能的来源（只给界面标「谁给的」，规则不读）
    pub source: Option<ObjectId>,
    pub target: Target,
    pub left: i32,
    /// 只防战斗伤害
    pub combat_only: bool,
    /// 防止了伤害接着做的事：(异能, 来源, 操控者, 「那个对象」)
    pub then: Option<(Arc<Ability>, ObjectId, PlayerId, Vec<Target>)>,
}

#[derive(Clone, Debug)]
pub(crate) struct Goaded {
    /// 结算出它的那个咒语或异能的来源（只给界面标「谁给的」，规则不读）
    pub source: Option<ObjectId>,
    pub target: ObjectId,
    /// 激怒它的牌手（701.15b：如果可能，要攻击他以外的牌手）
    pub by: PlayerId,
    pub until: Vec<Until>,
}

/// 「下一个结束步骤开始时」处理的复制品。
#[derive(Clone, Debug)]
pub(crate) struct EotAction {
    /// 结算出它的那个咒语或异能的来源（只给界面标「谁给的」，规则不读）
    pub source: Option<ObjectId>,
    pub card: ObjectId,
    pub action: AtEot,
    /// 在这个回合的结束步骤或之后产生的，要等下一回合
    pub turn: u32,
    pub late: bool,
    /// 到时这个数（按来源与其操控者算）不大于 0 就不处理
    pub cond: Option<(ObjectId, crate::ids::PlayerId, Amount)>,
}

/// 结算到一半的多步选择（复制咒语逐个选新目标之类）存在这里。
#[derive(Clone, Debug, Default)]
pub(crate) struct Scratch {
    pub objects: Vec<ObjectId>,
    pub modes: Option<Vec<usize>>,
    pub targets: Vec<Vec<Target>>,
    /// 结算中施放：施放者
    pub player: Option<crate::ids::PlayerId>,
    /// 结算中施放：游戏外随机造出、供挑选施放的复制品
    pub offered: Vec<ObjectId>,
    /// 结算中施放时暂时由别人操控施放者（Word of Command）：施放前原来的操控关系，做完还原
    pub saved_control: Option<Option<(crate::ids::PlayerId, crate::ids::PlayerId)>>,
    /// 复制咒语逐份问新目标：正在问的那个咒语、连这一份在内还有几份没定目标（只有一个目标的咒语才记）
    pub copies_left: Option<(ObjectId, usize)>,
    /// 结算中施放：本身的费用已经付过（付了的 X），接着问增幅
    pub paid: Option<u32>,
    /// 结算中施放：付掉的法术力（主费用＋增幅＋可选附加费用），放上堆叠时记到咒语上
    pub paid_mana: Vec<crate::mana::PaidMana>,
    /// 结算中施放：增幅问过了（付没付）
    pub kicked: Option<bool>,
    /// 结算中施放：关键字可选费用（加码、伤亡、子嗣……）问到第几项、付了的记号位
    pub kw_opts: (usize, u16),
    /// 结算中施放：付了哪几笔可选费用（[`Game::optional_costs_by`] 的下标）、可重复的附加费用（多重增幅、复诵……）付了几次、问完没有
    pub opt_paid: Vec<usize>,
    pub times: u32,
    pub times_done: bool,
    /// 结算中施放：选定施放的那一面（`Some(None)` 正面；分体牌的一半、双面牌背面、冒险……是 `Some(Some(i))`）
    pub face: Option<Option<usize>>,
    /// 召现挑牌：这次亮出供挑的牌名、已经挑定的牌名（问人前记下，回答时不重抽）
    pub conjure_offer: Vec<String>,
    pub conjure_picked: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ObjFx {
    pub(crate) copies: Vec<CopyFx>,
    /// 被复制效果盖住的原本定义；离场时换回它（复制效果只在战场上起作用）
    pub(crate) printed: BTreeMap<ObjectId, Arc<CardDef>>,
    pub(crate) control: Vec<ControlFx>,
    /// 有控制权效果时记下它原本的操控者，效果全部结束就还回去
    pub(crate) base_controller: BTreeMap<ObjectId, PlayerId>,
    /// 结算出来、有特殊期限的持续效果：(时间戳, 到期条件)
    pub(crate) timed: Vec<(u64, Vec<Until>)>,
    /// 永久（perpetually）改动的持续效果的时间戳：作用对象换区时跟过去（crate::digital）
    pub(crate) perpetual: Vec<u64>,
    /// 法术力费用被永久改动改过的对象：(改之前的定义, 换进去的定义)，见 Game::cost_refresh
    pub(crate) cost_base: BTreeMap<ObjectId, (Arc<CardDef>, Arc<CardDef>)>,
    pub(crate) shields: Vec<Shield>,
    pub(crate) goaded: Vec<Goaded>,
    /// 这次结算里「一位对手来选」已经挑定的是谁：(几位人选, 挑中的)。结算完清掉（Game::one_player）
    pub(crate) one_of: Vec<(Vec<PlayerId>, PlayerId)>,
    /// 牌手获得的保护（「你获得来自你选的颜色的保护」）：(牌手, 保护, 到期条件)
    pub(crate) player_prot: Vec<(PlayerId, Keyword, Vec<Until>, Option<ObjectId>)>,
    pub(crate) at_eot: Vec<EotAction>,
    pub(crate) monarch: Option<PlayerId>,
    /// 给出君主的那张牌：君主的固有触发没有来源（724.2），堆叠上借它露面
    pub(crate) monarch_source: Option<ObjectId>,
    /// 额外回合（后加的先进行，500.7）
    pub(crate) extra_turns: Vec<PlayerId>,
    /// 与 extra_turns 一一对应：那个额外回合开始时要做的（设定、来源、操控者）
    pub(crate) extra_turn_setup: Vec<Option<(Arc<crate::effects::objects::ExtraTurnSetup>, ObjectId, PlayerId)>>,
    /// 额外回合打完后，从谁的下一位接着轮
    pub(crate) resume_after: Option<PlayerId>,
    /// 本回合登记着、还没轮到的额外阶段与步骤，以及正在走的（crate::effects::objects::extra_phase）
    pub(crate) phases: crate::effects::objects::extra_phase::PhaseState,
    /// 现在这个回合是额外回合
    pub(crate) in_extra_turn: bool,
    /// 本局各牌手开始过的额外回合数（H.M.S. Bounty「本局没有开始过额外回合」）
    pub(crate) extra_turns_begun: std::collections::BTreeMap<PlayerId, i32>,
    pub(crate) turn_seen: u32,
    /// 进场复制：进场前选好的「复制谁」（None＝不复制）
    pub(crate) entry_choice: Option<(ObjectId, Option<ObjectId>)>,
    /// 「在你的操控下放进战场」正在执行时的操控者
    pub(crate) enter_controller: Option<PlayerId>,
    pub(crate) scratch: Scratch,
}

impl ObjFx {
    fn idle(&self) -> bool {
        self.copies.is_empty()
            && self.printed.is_empty()
            && self.control.is_empty()
            && self.base_controller.is_empty()
            && self.timed.is_empty()
            && self.shields.is_empty()
            && self.goaded.is_empty()
            && self.player_prot.is_empty()
    }
}

impl Game {

    /// 「只要……」的控制权期限到了没有：左边拿被控制的永久物算、右边拿来源算，比较成立就结束。
    fn control_check_ends(&self, source: ObjectId, target: ObjectId, k: &crate::effects::objects::ControlCheck) -> bool {
        let ctx = crate::state::TriggerCtx::default();
        let left = self.eval_amount(&k.left, target, self.obj(target).controller, 0, &ctx);
        let right = self.eval_amount(&k.right, source, self.obj(source).controller, 0, &ctx);
        k.cmp.test(left, right)
    }

    /// refresh 的第一步：到期清理，然后套第 1 层（复制）与第 2 层（控制权）。
    pub(crate) fn fx_refresh(&mut self) {
        if self.fx.turn_seen != self.turn {
            self.fx.turn_seen = self.turn;
            self.fx.phases = Default::default();
        }
        let static_control = self.static_control_claims();
        if self.fx.idle() && static_control.is_empty() {
            return;
        }
        if self.step == Step::Cleanup {
            self.fx.shields.clear();
        }
        // 到期：先借出来判断，再放回去
        let mut fx = std::mem::take(&mut self.fx);
        // 相位离开的还是同一个永久物（702.26d）：身上的复制、操控权、煽动留着照常到期，回来时按剩下的重算
        let on_bf = |g: &Game, id: ObjectId| matches!(g.obj(id).zone, Zone::Battlefield | Zone::PhasedOut);
        fx.copies.retain(|c| on_bf(self, c.target) && !self.expired(&c.until));
        fx.control.retain(|c| on_bf(self, c.target) && !self.expired(&c.until) && !c.check.as_ref().is_some_and(|(s, k)| self.control_check_ends(*s, c.target, k)));
        fx.goaded.retain(|g| on_bf(self, g.target) && !self.expired(&g.until));
        fx.player_prot.retain(|(_, _, u, _)| !self.expired(u));
        let ended: Vec<u64> = fx.timed.iter().filter(|(_, u)| self.expired(u)).map(|(t, _)| *t).collect();
        fx.timed.retain(|(t, _)| !ended.contains(t));
        fx.printed.retain(|id, _| on_bf(self, *id));
        fx.base_controller.retain(|id, _| on_bf(self, *id));
        self.fx = fx;
        if !ended.is_empty() {
            self.effects.retain(|e| !ended.contains(&e.timestamp));
        }

        // 第 1 层：同一对象上时间戳最新的复制效果说了算（613.2）
        for id in self.battlefield.clone() {
            // 面朝下的特征值在第 1 层里排在复制之后（613.2b）：面朝下时它就是那张 2/2，不套复制、也不还原印刷的牌面
            if self.obj(id).form.face_down {
                self.fx.printed.remove(&id);
                continue;
            }
            let want = self.fx.copies.iter().filter(|c| c.target == id).max_by_key(|c| c.timestamp).map(|c| c.def.clone());
            match want {
                Some(def) => {
                    if !Arc::ptr_eq(&def, &self.obj(id).def) {
                        let cur = self.obj(id).def.clone();
                        self.fx.printed.entry(id).or_insert(cur);
                        self.obj_mut(id).def = def;
                    }
                }
                None => {
                    if let Some(orig) = self.fx.printed.remove(&id) {
                        // 不再是房间的复制品：开过的门不留着
                        if self.obj(id).form.unlocked != [false, false] && self.room_base(id).is_none() {
                            self.obj_mut(id).form.unlocked = [false, false];
                        }
                        self.obj_mut(id).def = orig;
                    }
                }
            }
        }

        // 第 2 层：结算出来的与静态能力给的控制权，时间戳最新的说了算
        let mut claims: Vec<(u64, ObjectId, PlayerId)> = self.fx.control.iter().map(|c| (c.timestamp, c.target, c.controller)).collect();
        claims.extend(static_control);
        for id in self.battlefield.clone() {
            let winner = claims.iter().filter(|c| c.1 == id && !self.player(c.2).lost).max_by_key(|c| c.0).map(|c| c.2);
            let want = match winner {
                Some(p) => {
                    let cur = self.obj(id).controller;
                    self.fx.base_controller.entry(id).or_insert(cur);
                    p
                }
                None => match self.fx.base_controller.remove(&id) {
                    Some(p) => p,
                    None => continue,
                },
            };
            if want != self.obj(id).controller {
                self.set_controller(id, want);
            }
        }
    }

    /// 静态能力给的控制权：(时间戳, 对象, 新操控者)。
    fn static_control_claims(&self) -> Vec<(u64, ObjectId, PlayerId)> {
        let mut out = self.static_mod_hits(&Mod::GainControl);
        // 「君主操控它」：换成此刻的君主
        if let Some(m) = self.fx.monarch {
            out.extend(self.static_mod_hits(&Mod::GainControlMonarch).into_iter().map(|(t, id, _)| (t, id, m)));
        }
        out
    }

    /// 带某种改动的持续性静态能力此刻作用于哪些对象：(来源时间戳, 对象, 来源操控者)。
    /// 来源取 `ability_sources`＋`live_statics`：命令区的效果对象（王族绑匪加兰德「只要那位牌手是君主」的夺控）、
    /// 获得来的静态能力都算，不能只扫战场上印着的。
    fn static_mod_hits(&self, want: &Mod) -> Vec<(u64, ObjectId, PlayerId)> {
        let mut out = Vec::new();
        for src in self.ability_sources() {
            let o = self.obj(src);
            for s in self.live_statics(src) {
                let StaticDef::Continuous { affected, mods, .. } = &s.def else { continue };
                if !mods.contains(want) {
                    continue;
                }
                let base: Vec<ObjectId> = match &affected.defined {
                    Some(Defined::Itself) => vec![src],
                    Some(Defined::Enchanted) | Some(Defined::Equipped) => o.attached_to.into_iter().collect(),
                    _ => self.battlefield.clone(),
                };
                for id in base {
                    if self.is_on_battlefield(id) && affected.valid.as_ref().map_or(true, |v| self.card_matches(v, id, src, o.controller)) {
                        out.push((o.timestamp, id, o.controller));
                    }
                }
            }
        }
        out
    }

    /// 换操控者：召唤失调重新算（302.6），移出战斗（506.4）。
    fn set_controller(&mut self, id: ObjectId, p: PlayerId) {
        let turn = self.turn;
        let o = self.obj_mut(id);
        o.controller = p;
        o.controlled_since = turn;
        if let Some(c) = self.combat.as_mut() {
            c.attackers.retain(|(a, _)| *a != id);
            c.blocks.retain(|(b, a)| *b != id && *a != id);
        }
        self.emit(Event::ControlChanged { card: id, controller: p });
    }

    /// 发事件时看一眼：君主抓牌、夺走君主、复制品的回合结束处理。
    pub(crate) fn fx_observe(&mut self, ev: &Event) {
        match ev {
            Event::StepBegan { step: Step::End, active, turn } => {
                if let Some(m) = self.fx.monarch.filter(|&m| self.same_team(m, *active)) {
                    let draw = Effect::Draw { amount: Amount::Fixed(1), who: Who::Defined(Defined::You) };
                    self.monarch_trigger(m, None, draw, None);
                }
                if self.fx.at_eot.is_empty() {
                    return;
                }
                let (due, keep): (Vec<EotAction>, Vec<EotAction>) = std::mem::take(&mut self.fx.at_eot).into_iter().partition(|a| !(a.late && a.turn == *turn));
                self.fx.at_eot = keep;
                for a in due {
                    if !self.is_on_battlefield(a.card) {
                        continue;
                    }
                    if let Some((src, you, n)) = &a.cond {
                        if self.eval_amount(n, *src, *you, 0, &TriggerCtx::default()) <= 0 {
                            continue;
                        }
                    }
                    let effect = match a.action {
                        AtEot::Exile => Effect::Move { who: Who::Defined(Defined::Itself), origin: None, to: Zone::Exile, tapped: false, bottom: false, shuffle: false },
                        AtEot::Sacrifice => Effect::Sacrifice { valid: ValidExpr::self_only(), amount: Amount::Fixed(1), who: Who::Defined(Defined::You) },
                    };
                    let ability = Ability { slots: vec![], nodes: vec![Node { effect, condition: None, optional: false }], modes: None };
                    let controller = self.obj(a.card).controller;
                    self.pending_triggers.push(PendingTrigger { source: a.card, controller, ability: Arc::new(ability), optional: false, ctx: TriggerCtx::default() });
                }
            }
            // 对君主造成战斗伤害的生物，其操控者成为君主（724.2：君主操控的触发，要上堆叠、能回应）。
            // 同一位牌手的几只生物同时打到只放一条：多放的结算出来一模一样
            Event::Damage { source, target: Target::Player(p), combat: true, .. } if self.fx.monarch == Some(*p) => {
                let taker = self.obj(*source).controller;
                let queued = self.pending_triggers.iter().any(|t| t.ctx.player == Some(taker) && t.ctx.more.as_deref().is_some_and(|m| m.monarch));
                if taker != *p && !queued && self.stx_can_become_monarch(taker) {
                    let become_monarch = Effect::Obj(Box::new(ObjEffect::BecomeMonarch { who: Who::Defined(Defined::TriggeredPlayer) }));
                    self.monarch_trigger(*p, Some(*source), become_monarch, Some(taker));
                }
            }
            // 君主离开对局：主动牌手成为君主；君主在自己的回合离开，按回合顺序的下一位成为君主（724.4）
            Event::PlayerLost { player } if self.fx.monarch == Some(*player) => {
                let heir = if self.active == *player { self.next_alive_after(*player) } else { self.active };
                self.fx.monarch = Some(heir).filter(|a| a != player && self.stx_can_become_monarch(*a));
            }
            _ => {}
        }
    }

    /// 君主的固有触发（724.2）：由当时的君主操控，放上堆叠。没有来源，堆叠上借打到他的生物、给出君主的牌露面；
    /// 那张牌没有了就用他场上的永久物，场上什么都没有也不能少抓这张牌，退到他名下的任一对象。
    fn monarch_trigger(&mut self, monarch: PlayerId, source: Option<ObjectId>, effect: Effect, player: Option<PlayerId>) {
        let source = source
            .or(self.fx.monarch_source)
            .or_else(|| self.battlefield.iter().copied().find(|&c| self.obj(c).controller == monarch))
            .or_else(|| self.battlefield.first().copied())
            .or_else(|| self.objects.iter().find(|o| o.owner == monarch).map(|o| o.id));
        let Some(source) = source else { return };
        let ability = Ability { slots: vec![], nodes: vec![Node { effect, condition: None, optional: false }], modes: None };
        let ctx = TriggerCtx { player, more: Some(Box::new(crate::state::CtxMore { monarch: true, ..Default::default() })), ..TriggerCtx::default() };
        self.pending_triggers.push(PendingTrigger { source, controller: monarch, ability: Arc::new(ability), optional: false, ctx });
    }

    /// 护盾吃掉的伤害。返回还剩多少要造成。护盾带的「防止了就……」在这之后马上执行（不用堆叠，同 Forge）。
    pub(crate) fn fx_prevent(&mut self, target: Target, amount: i32, combat: bool) -> i32 {
        let mut left = amount;
        let mut then = Vec::new();
        for s in self.fx.shields.iter_mut().filter(|s| s.target == target && (combat || !s.combat_only)) {
            let used = s.left.min(left);
            s.left -= used;
            left -= used;
            if used > 0 {
                if let Some(t) = &s.then {
                    then.push((t.clone(), used));
                }
            }
        }
        self.fx.shields.retain(|s| s.left > 0);
        for ((ab, source, controller, on), n) in then {
            for t in on {
                let ctx = TriggerCtx { target: Some(t), amount: n, ..TriggerCtx::default() };
                self.exec_sync(&ab, source, controller, ctx);
            }
        }
        left
    }

    /// 牌手有来自这个来源的保护（702.16：不能成为它的目标，它造成的伤害被防止）。
    pub(crate) fn player_protected_from(&self, p: PlayerId, source: ObjectId) -> bool {
        // Ghostly Flame 这类：伤害场合把来源当无色
        let src_colors: &[crate::mana::Color] = if self.colorless_as_damage_source(source) { &[] } else { &self.chars(source).colors };
        let blocks = |k: &crate::card::Keyword| match k {
            crate::card::Keyword::Protection(col) => src_colors.contains(col),
            crate::card::Keyword::ProtectionFrom(v, _) => self.protection_quality_hits(v, source, source, p),
            crate::card::Keyword::ProtectionFromPlayer(q) => self.obj(source).controller == *q,
            _ => false,
        };
        // 效果给的，与持续效果给的（「你具有来自所选牌名的保护」）
        self.fx.player_prot.iter().filter(|(q, ..)| *q == p).any(|(_, k, ..)| blocks(k)) || self.player_keywords(p).iter().any(blocks)
    }

    pub(crate) fn is_goaded(&self, id: ObjectId) -> bool {
        self.fx.goaded.iter().any(|g| g.target == id) || self.static_mod_hits(&Mod::Goad).iter().any(|h| h.1 == id)
    }

    /// 激怒这个生物的各位牌手（一位激怒几次只算一次，701.15c）。
    pub(crate) fn goaders(&self, id: ObjectId) -> Vec<PlayerId> {
        let mut out: Vec<PlayerId> = self.fx.goaded.iter().filter(|g| g.target == id).map(|g| g.by).collect();
        out.extend(self.static_mod_hits(&Mod::Goad).into_iter().filter(|h| h.1 == id).map(|h| h.2));
        out.sort();
        out.dedup();
        out
    }

    /// 眼下这个回合是不是额外回合（界面在当前回合牌手头像旁标出来）。
    pub fn in_extra_turn(&self) -> bool {
        self.fx.in_extra_turn
    }

    /// 这位牌手还排着几个没打的额外回合。
    pub fn queued_extra_turns(&self, p: PlayerId) -> usize {
        self.fx.extra_turns.iter().filter(|&&q| q == p).count()
    }

    /// 下一个回合轮到谁：先打额外回合（后加的先打），打完从原来的顺序接着轮。
    pub(crate) fn fx_next_turn_player(&mut self) -> PlayerId {
        while let Some(p) = self.fx.extra_turns.pop() {
            let setup = self.fx.extra_turn_setup.pop().flatten();
            // 「跳过额外回合」（crate::triggers::params）
            if !self.player(p).lost && !self.trx_extra_turn_skipped(p) {
                if self.fx.resume_after.is_none() {
                    self.fx.resume_after = Some(self.active);
                }
                if let Some((s, source, controller)) = setup {
                    self.fx_extra_turn_begins(p, &s, source, controller);
                }
                self.fx.in_extra_turn = true;
                *self.fx.extra_turns_begun.entry(p).or_insert(0) += 1;
                return p;
            }
        }
        self.fx.in_extra_turn = false;
        let base = self.fx.resume_after.take().unwrap_or(self.active);
        self.next_alive_after(base)
    }

    /// 额外回合开始（回合数已加一）：登记「那个回合里……」的延迟触发、跳过重置步骤。
    fn fx_extra_turn_begins(&mut self, p: PlayerId, s: &crate::effects::objects::ExtraTurnSetup, source: ObjectId, controller: PlayerId) {
        if s.skip_untap {
            let turn = self.turn;
            let window = crate::card::effects::misc::SkipWindow::NextThisTurn;
            self.tail.skips.push(crate::effects::extra::SkipEntry { source: Some(source), player: p, steps: vec![Step::Untap], window, turn, which: None });
        }
        if s.no_schemes {
            self.seat.main1_set_in_motion = Some(self.turn);
        }
        if let Some(ab) = &s.delayed {
            self.exec_sync(ab, source, controller, TriggerCtx::default());
        }
    }

}
