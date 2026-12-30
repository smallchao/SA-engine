//! 主循环：提交动作 → 推进到下一个待决问题。回合结构（500–514）、优先权（117）、触发上堆叠（603.3）都在这里。

use crate::decision::{check_answer, Action, Decision, EngineError, Purpose};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Combat, Game, Step};

impl Game {
    /// 当前在等谁、等什么。被别人操控的牌手（「操控他的下一个回合」）的问题由操控者回答（crate::seat）。
    pub fn pending(&self) -> Decision {
        self.for_decider(self.pending_raw())
    }

    /// 正在问的「看牌库顶 N 张、从中挑」里看的全部牌（挑不了的也在内）；没在问这种题就是空的。
    pub fn pending_looked(&self) -> &[ObjectId] {
        &self.dig_looked
    }

    /// 正在问的「亮出手牌、由你挑一张弃」里亮出的全部牌（挑不了的地也在内）；没在问这种题就是空的。
    pub fn pending_revealed(&self) -> &[ObjectId] {
        match (self.pending_raw(), &self.tail.revealed) {
            (Decision::PickCards { purpose: Purpose::Discard, .. }, Some(shown)) => shown,
            _ => &[],
        }
    }

    /// 按规则该谁做的决定（不管有没有被操控）。
    pub(crate) fn pending_raw(&self) -> Decision {
        // 事件进行到一半要问人（crate::suspend）
        if let Some(d) = self.mid_question() {
            return d.clone();
        }
        if let Some(winners) = &self.game_over {
            return Decision::GameOver { winners: winners.clone() };
        }
        // 同时询问：排最前的没答的那个（crate::simul）
        if let Some(d) = self.batch_first() {
            return d;
        }
        if let Some(d) = &self.awaiting {
            return d.clone();
        }
        // 施放窗口：那位牌手可以施放那张牌，或让过放弃
        if let Some(w) = &self.kw.cast_window {
            return Decision::Priority { player: w.player };
        }
        match self.priority {
            Some(player) => Decision::Priority { player },
            // run() 结束时一定停在某个问题上；走到这里说明局面没经过 run()
            None => Decision::GameOver { winners: vec![] },
        }
    }

    /// 正常开局：洗牌、抓起手，从第 1 回合的重置步骤开始。
    pub fn start(&mut self, first: PlayerId, opening_hand: usize) -> Vec<Event> {
        let base = self.clone();
        self.start_inner(first, opening_hand);
        self.mid_settle(base, crate::suspend::Op::Start(first, opening_hand))
    }

    pub(crate) fn start_inner(&mut self, first: PlayerId, opening_hand: usize) {
        self.kw.pregame = false;
        self.kw.dealing = true;
        self.note_starting_life();
        // 开局的套牌张数：抓起手、起手里的牌放进战场之前（重置步骤那处只在没记过时补）
        self.cnt_note_starting_library();
        self.seat_remove_ante_cards();
        // 魔王对局总是魔王先开始（904.7）；冒险里带邪计的首领也照这条
        let first = self.scheme_lead().unwrap_or(first);
        // 诡局「你是先手」
        let first = self.conspiracy_first_player().unwrap_or(first);
        // 身份局主公先开始
        let first = self.treachery_leader().unwrap_or(first);
        self.first_player = first;
        self.turn = 1;
        self.active = first;
        for p in self.turn_team() {
            self.note_turn_began(p);
        }
        // 「如果它是你的指挥官，开局前选一种颜色」
        self.choose_commander_colors();
        // 隐秘议程：秘密说出牌名
        self.choose_agendas();
        // 洗牌之前先展示行侣（103.2b，keywords/companion.rs），再做「从牌库里展示这张牌」的效果，然后洗牌抓起手
        if !self.begin_companions(opening_hand) {
            self.after_companions(opening_hand);
        }
        self.run();
    }

    /// 洗牌、抓起手，然后起手调度（103.5）、问「如果它在你的起手牌中……」，再开始第 1 回合。
    pub(crate) fn deal_opening_hands(&mut self, opening_hand: usize) {
        for p in 0..self.players.len() {
            let p = PlayerId(p as u8);
            // 先锋化身改起手张数
            let n = if self.is_horde(p) { 0 } else { self.opening_hand_of(p, opening_hand) };
            self.shuffle_for_opening_hand(p, n);
            for _ in 0..n {
                self.draw(p);
            }
            self.deal_backup_hands(p, n);
        }
        self.pending_triggers.clear();
        if !self.begin_mulligans(opening_hand) {
            self.after_mulligans();
        }
    }

    /// 从指定回合、步骤直接开始（场景用）：不做该步骤的回合动作，优先权给主动牌手。
    pub fn start_at(&mut self, turn: u32, active: PlayerId, step: Step) -> Vec<Event> {
        let base = self.clone();
        self.start_at_inner(turn, active, step);
        self.mid_settle(base, crate::suspend::Op::StartAt(turn, active, step))
    }

    pub(crate) fn start_at_inner(&mut self, turn: u32, active: PlayerId, step: Step) {
        self.turn = turn;
        self.active = active;
        self.step = step;
        self.track_turn_of(active);
        for p in self.turn_team() {
            self.note_turn_began(p);
        }
        if matches!(step, Step::BeginCombat | Step::DeclareAttackers) {
            self.combat = Some(Combat::default());
        }
        self.pending_triggers.clear();
        // 时空竞逐：先设了时空牌库就翻开第一张（crate::seat::planechase）
        self.planar_start();
        self.pending_triggers.clear();
        self.priority = Some(active);
        self.passes = 0;
        self.refresh();
        self.run();
    }

    /// 回答当前问题。不合法就原样退回，局面不动。
    pub fn submit(&mut self, player: PlayerId, action: Action) -> Result<Vec<Event>, EngineError> {
        mtg_meter::bump(mtg_meter::Work::Submit);
        // 外部传进来的对象编号先核：不在本局对象表里（别的局面、副本推演里新建的）就退回，不能往下走到取对象时越界
        if let Some(bad) = action.object_ids().into_iter().find(|o| o.index() >= self.objects.len()) {
            return Err(EngineError::Illegal(format!("本局没有对象 {}", bad.0)));
        }
        // 事件进行到一半的问题：带着回答回放（crate::suspend）
        if self.mid_question().is_some() {
            return self.mid_answer(player, action);
        }
        // 循环兜底：本步骤里做满上限的那一圈不能再起手（crate::loops）
        if self.loops_blocked(player, &action) {
            return Err(EngineError::Illegal(format!("这一圈本步骤里已经做满 {} 次，循环到此结束", crate::loops::LOOP_MAX)));
        }
        // 循环（crate::loops）：提交前按角色录下这一步
        let rec = self.loops_record(player, &action);
        let handoff = self.plain_handoff(player, &action);
        let backup = {
            let _t = mtg_meter::span("收一步·备份");
            self.clone()
        };
        let applied = {
            let _t = mtg_meter::span("收一步·照做");
            self.apply(player, action.clone())
        };
        match applied {
            Ok(()) => {
                // 只是把优先权交给下一位：局面上一步已经推进到头（层算过、状态动作查过、触发都上了堆叠），
                // 让过没改任何东西，不用再推进一遍
                if !handoff {
                    let _t = mtg_meter::span("收一步·推进");
                    self.run();
                }
                let mut events = self.mid_settle(backup, crate::suspend::Op::Submit(player, action));
                if self.mid_question().is_none() {
                    self.loops_after(rec, &mut events);
                }
                Ok(events)
            }
            Err(e) => {
                *self = backup;
                Err(e)
            }
        }
    }

    /// 这一步是不是「有优先权的人让过、下一位接着拿优先权」：不是最后一个让过的（那要结算或进下一步），
    /// 不在施放窗口、同时询问里，并且局面是上一步推进到头留下的（`settled`，之后没人在提交之外动过）。
    /// 这种让过只动优先权在谁手里。
    fn plain_handoff(&self, player: PlayerId, action: &Action) -> bool {
        *action == Action::Pass
            && self.settled
            && self.awaiting.is_none()
            && self.batch.is_none()
            && self.kw.cast_window.is_none()
            && self.resolving.is_none()
            && self.pending_triggers.is_empty()
            && self.placing.is_none()
            && self.game_over.is_none()
            // 军团对局：交出去的优先权要引擎接着替它让过（crate::seat::horde）
            && self.seat.horde.is_none()
            && self.priority.is_some()
            && self.pending() == (Decision::Priority { player })
            && (self.passes as usize + 1) < self.alive().len()
    }

    pub(crate) fn apply(&mut self, player: PlayerId, action: Action) -> Result<(), EngineError> {
        let pending = self.pending();
        if let Decision::GameOver { .. } = pending {
            return Err(EngineError::GameOver);
        }
        // 同时询问：谁没答谁就能答，不必排队（crate::simul）
        if self.batch.is_some() {
            return self.batch_apply(player, action);
        }
        if pending.player() != Some(player) {
            return Err(EngineError::NotYourDecision);
        }
        // 操控者替被操控的牌手做决定：以被操控的那位的身份做
        let player = self.acting_player(player);
        let pending = self.pending_raw();
        self.knowledge_on_answer(&pending);
        match (pending, action) {
            (Decision::Priority { .. }, action) if self.kw.cast_window.is_some() => match action {
                Action::Pass => match self.horde_must_cast(player) {
                    Some(Action::Cast { card, choices }) => self.cast(player, card, choices)?,
                    _ => self.decline_cast_window(),
                },
                Action::Cast { card, choices } => self.cast(player, card, choices)?,
                other => return Err(EngineError::Illegal(format!("施放窗口里只能施放那张牌或让过，不能 {other:?}"))),
            },
            (Decision::Priority { .. }, action) => match action {
                Action::Pass => self.pass_priority(player),
                Action::PlayLand { card, back } => {
                    if !self.can_play_land(player, card) || (back && !self.land_back_choosable(card)) {
                        return Err(EngineError::Illegal("现在不能下这块地".into()));
                    }
                    self.play_land(player, card, back);
                    self.passes = 0;
                }
                Action::Cast { card, choices } => {
                    self.cast(player, card, choices)?;
                    self.passes = 0;
                }
                Action::Activate { source, index, choices } => {
                    self.activate(player, source, index, choices)?;
                    self.passes = 0;
                }
                // 法术力异能不用堆叠，也不改变优先权（605.3）
                Action::ActivateMana { source, index, color } => self.activate_mana(player, source, index, color)?,
                Action::ActivateManaPool { source, index, color, pool_picks } => self.activate_mana_pool(player, source, index, color, pool_picks)?,
                other => return Err(EngineError::Illegal(format!("有优先权时不能 {other:?}"))),
            },
            // 问着付费用的时候可以起动法术力异能：宣告进攻／阻挡的税（508.1g、509.1e），以及结算中「要不要付这笔费用」（605.3a）。
            // 只许不用另外挑牌、不用另问的（那些会把正在问的这一问顶掉）
            (_, a @ (Action::ActivateMana { .. } | Action::ActivateManaPool { .. })) if self.mana_question() => {
                let (Action::ActivateMana { source, index, .. } | Action::ActivateManaPool { source, index, .. }) = &a else { unreachable!() };
                if !self.mana_ability_plain(*source, *index) {
                    return Err(EngineError::Illegal("付这笔费用时只能起动不用另外选择的法术力异能".into()));
                }
                let saved = self.awaiting.clone();
                match a {
                    Action::ActivateManaPool { source, index, color, pool_picks } => self.activate_mana_pool(player, source, index, color, pool_picks)?,
                    Action::ActivateMana { source, index, color } => self.activate_mana(player, source, index, color)?,
                    _ => unreachable!(),
                }
                // 问颜色怎么分（滤色地、任意颜色组合）：问完再接回原来那一问；其余情况那一问原样挂着
                if self.awaiting.is_none() {
                    self.awaiting = saved;
                } else if self.mana_choice_pending() {
                    self.kw.cost.resume_combat = saved;
                }
            }
            (Decision::DeclareAttackers { candidates, defenders, .. }, Action::DeclareAttackers { attackers }) => {
                self.declare_attackers(&candidates, &defenders, attackers)?
            }
            (Decision::DeclareBlockers { candidates, attackers, .. }, Action::DeclareBlockers { blocks }) => {
                self.declare_blockers(player, &candidates, &attackers, blocks)?
            }
            (d @ Decision::Mulligan { .. }, a @ Action::Mulligan { .. }) => {
                check_answer(&d, &a)?;
                let Action::Mulligan { keep, bottom } = a else { unreachable!() };
                self.answer_mulligan(player, keep, bottom)?
            }
            (d @ Decision::Mulligan { .. }, a @ Action::MulliganExile { .. }) => {
                check_answer(&d, &a)?;
                self.answer_mulligan_exile(player)
            }
            // 「你可以」的触发选目标时就说不用：不放上堆叠（crate::triggers）
            (Decision::PickTargets { purpose: Purpose::TriggerTargets, .. }, Action::Pass) if self.trigger_declinable() => {
                self.awaiting = None;
                self.placing = None;
            }
            // 法术力异能挑付费牌时反悔：挑满才付费（crate::casting::actions），这时什么都还没付，收回这次起动
            (Decision::PickCards { purpose: Purpose::ManaAbilityCost, .. }, Action::Pass) => {
                self.awaiting = None;
                self.kw.cost.mana_pick = None;
            }
            // 其余都是那几种通用模式：先按模式查形状，再按用途交给提问的那处
            (d, a) => {
                check_answer(&d, &a)?;
                self.awaiting = None;
                match (d, a) {
                    (Decision::PickCards { purpose: Purpose::CleanupDiscard, .. }, Action::PickCards { cards }) => self.discard_to_hand_size(player, cards),
                    // 没有正在放的触发：是结算中途补选的目标（随机选出的那项自己的目标，克撒学院校长），交回结算
                    (Decision::PickTargets { purpose: Purpose::TriggerTargets, .. }, Action::PickTargets { targets }) if self.placing.is_some() => self.answer_trigger_targets(targets)?,
                    (Decision::PickTargets { purpose: Purpose::TargetsForOther, .. }, Action::PickTargets { targets }) => self.fxp_answer_deferred(targets)?,
                    (Decision::PickTargets { purpose: Purpose::SpellTargets, .. }, Action::PickTargets { targets }) if self.fxp.deferred.is_some() => self.fxp_answer_deferred(targets)?,
                    (Decision::PickOptions { purpose: Purpose::ModeForOther, .. }, Action::PickOptions { picks }) => self.fxp_answer_mode(player, picks)?,
                    (Decision::PickOptions { purpose: Purpose::TriggerOrder, .. }, Action::PickOptions { picks }) => self.answer_trigger_order(player, picks),
                    (Decision::PickOptions { purpose: Purpose::TriggerMode, options, .. }, Action::PickOptions { picks }) => self.answer_trigger_modes(&options, picks),
                    (Decision::PickCards { purpose: Purpose::LegendKeep, options, .. }, Action::PickCards { cards }) => self.answer_legend_rule(&options, cards)?,
                    (Decision::PickCards { purpose: Purpose::KeepTapped, options, .. }, Action::PickCards { cards }) => self.answer_keep_tapped(&options, &cards),
                    (Decision::PickCards { purpose: Purpose::CrankContraptions, .. }, Action::PickCards { cards }) if self.resolving.is_none() => self.answer_upkeep_crank(player, cards),
                    (Decision::PickOptions { purpose: Purpose::UntapType, options, .. }, Action::PickOptions { picks }) => self.answer_untap_type(&options, &picks),
                    (Decision::PickCards { purpose: Purpose::Enlist, .. }, Action::PickCards { cards }) => self.answer_enlist(&cards)?,
                    (Decision::PickCards { purpose: Purpose::UntapLimited, options, .. }, Action::PickCards { cards }) => self.answer_untap_limited(player, &options, &cards)?,
                    (Decision::PickCards { purpose: Purpose::OpeningHand, .. }, Action::PickCards { cards }) => self.answer_opening_hand(player, cards),
                    (Decision::PickCards { purpose: Purpose::Companion, .. }, Action::PickCards { cards }) => self.answer_companion(player, cards),
                    (Decision::PickCards { purpose: Purpose::Dredge, .. }, Action::PickCards { cards }) => self.answer_dredge(player, cards),
                    (Decision::PickCards { purpose: Purpose::Band, .. }, Action::PickCards { cards }) => self.answer_band(cards)?,
                    (Decision::PickCards { purpose: Purpose::CombatCost, .. }, Action::PickCards { cards }) => self.answer_combat_cost(cards)?,
                    (Decision::Allocate { purpose: Purpose::CombatDamage, .. }, a) => self.answer_combat_alloc(a)?,
                    (Decision::PickNumber { purpose: Purpose::Assist, .. }, Action::PickNumber { n }) => self.answer_assist(n),
                    (Decision::PickNumber { purpose: Purpose::LoopRepeat, .. }, Action::PickNumber { n }) => self.loops_answer(n),
                    (Decision::PickOptions { purpose: Purpose::CommandZone, .. }, Action::PickOptions { picks }) => self.answer_command_zone(&picks)?,
                    (Decision::PickOptions { purpose: Purpose::Sector, .. }, Action::PickOptions { picks }) if self.kw.sector_asking.is_some() => self.answer_sector(&picks),
                    // 法术力异能「几种各不相同的颜色」（crate::casting::mana_produce）
                    (Decision::PickOptions { purpose: Purpose::ManaColor, .. }, Action::PickOptions { picks }) if self.mana_choice_pending() => self.answer_mana_colors(picks)?,
                    (Decision::Allocate { purpose: Purpose::ManaCombination, spec, .. }, Action::Allocate { amounts }) if self.mana_choice_pending() => self.answer_mana_combo(&spec, amounts)?,
                    (Decision::PickCards { purpose: Purpose::ManaAbilityCost, options, min, max, .. }, Action::PickCards { cards }) => self.answer_mana_cost_pick(&options, min, max, cards)?,
                    (_, a) => self.continue_resolution(Some(a))?,
                }
            }
        }
        Ok(())
    }

    /// 一直推进，直到出现需要有人回答的问题。
    pub(crate) fn run(&mut self) {
        // 还没开局、只是定先后手之前问行侣：答完停住，不推进回合
        if self.kw.pregame {
            return;
        }
        self.settled = false;
        for _ in 0..100_000 {
            // 事件中途要问人：这一遍到此为止，停在提问那一刻（crate::suspend）
            if self.mid_halted() {
                return;
            }
            // 子游戏、重开对局：换局（effects/subgame.rs）
            if self.flow3_game_switch() {
                continue;
            }
            // 军团受到的伤害换成磨牌（crate::seat::horde）
            self.horde_settle();
            // 同时发生的一批伤害、换区、弃牌，发一个「一批」事件（「一个或数个……时」的触发）
            {
                let _t = mtg_meter::span("推进·发一批事件");
                self.flush_batches();
            }
            {
                let _t = mtg_meter::span("推进·重算层");
                self.refresh();
            }
            {
                let _t = mtg_meter::span("推进·状态动作");
                self.check_state_based_actions();
            }
            // 状态动作里死去／放逐的一批也要在有人拿优先权之前发出去（「一个或数个……死去时」，603.2、704.3）
            self.flush_batches();
            // 子游戏分出胜负：回到外层接着走（effects/subgame.rs）
            if self.game_over.is_some() && self.flow3_game_switch() {
                continue;
            }
            if self.game_over.is_some() {
                self.awaiting = None;
                self.priority = None;
                return;
            }
            if self.batch.is_some() {
                // 同时询问：等收齐
                return;
            }
            if self.awaiting.is_some() {
                // 摆出来给他挑、给他排的牌，问的时候他就看到了（操控者替人做决定时是操控者看到）
                let d = self.pending();
                self.knowledge_on_answer(&d);
                return;
            }
            // 替代效果里要问人的那段（crate::triggers::params）
            if self.resolving.is_none() && self.trx_start_deferred() {
                continue;
            }
            if self.resolving.is_none() && self.start_pending_etb() {
                continue;
            }
            if self.resolving.is_some() {
                let _t = mtg_meter::span("推进·接着结算");
                if self.continue_resolution(None).is_err() {
                    self.resolving = None;
                    self.tail.peek_subjects.clear();
                }
                continue;
            }
            // 有人要拿优先权之前，先把触发放上堆叠（117.5）
            if self.priority.is_some() && (self.placing.is_some() || !self.pending_triggers.is_empty()) {
                {
                    let _t = mtg_meter::span("推进·触发上堆叠");
                    self.place_triggers();
                }
                if self.awaiting.is_none() {
                    self.priority = Some(self.priority.unwrap());
                    self.passes = 0;
                }
                continue;
            }
            // 已离开对局的牌手（多人局里认输、输掉的主动牌手，回合照常走完）不再拿优先权，轮给下一位还在的（800.4a）
            if let Some(p) = self.priority.filter(|&p| self.player(p).lost) {
                let next = self.next_alive_after(p);
                self.priority = (next != p).then_some(next);
                if self.priority.is_none() {
                    continue;
                }
            }
            if self.priority.is_some() {
                // 有人要拿优先权了：状态触发照此刻的局面查一遍（603.8）。它平时在重算层的开头查，读的是上一遍算好的特征，
                // 刚成立的条件要到下一遍才看得见：以前靠「每收一步都再算一遍」补上，现在单纯交出优先权不再重算，这里查实
                self.tail_state_triggers();
                if !self.pending_triggers.is_empty() {
                    continue;
                }
                if self.horde_priority() {
                    continue;
                }
                self.settled = true;
                return;
            }
            self.advance_step();
        }
        panic!("引擎推进十万步还没停下来");
    }

    pub(crate) fn pass_priority(&mut self, player: PlayerId) {
        self.passes += 1;
        if self.passes as usize >= self.alive().len() {
            // 全员连续让过：堆叠空就进下一步，否则结算顶上那个，结算完优先权回到主动牌手（117.4）
            self.passes = 0;
            self.priority = None;
            if !self.stack.is_empty() {
                let _t = mtg_meter::span("照做·结算堆叠顶");
                self.resolve_top();
            }
        } else {
            self.priority = Some(self.next_in_turn_order(player));
        }
    }

    fn advance_step(&mut self) {
        // 每个步骤结束时法术力池清空（500.4）
        self.empty_mana_pools();
        if self.step == Step::EndCombat {
            self.combat = None;
            self.kw.river.clear();
            self.note_combat_ended();
        }
        // 清理步骤里又有事发生：再来一次清理步骤（514.3a）
        if self.step == Step::Cleanup && self.take_cleanup_again() {
            self.enter_step(Step::Cleanup);
            return;
        }
        let next = match self.step_after(self.step) {
            Some(s) => s,
            None => {
                self.begin_turn();
                return;
            }
        };
        let next = self.fx_next_step(next);
        // 没人进攻就跳过阻挡与战斗伤害步骤（508.8）
        let no_attackers = self.combat.as_ref().map_or(true, |c| c.attackers.is_empty());
        let next = if no_attackers && matches!(next, Step::DeclareBlockers | Step::FirstStrikeDamage | Step::CombatDamage) { Step::EndCombat } else { next };
        // 没有先攻／连击的生物就没有先攻伤害步骤（510.4）
        let next = if next == Step::FirstStrikeDamage && !self.any_first_strike() { Step::CombatDamage } else { next };
        self.enter_step(next);
    }

    fn begin_turn(&mut self) {
        self.turn += 1;
        let prev = self.active;
        let next = self.fx_next_turn_player();
        let mut next = self.flow3_skip_turn(next);
        // 「如果你将开始你的回合，你可以改为跳过那个回合」（crate::replacement::turn_structure）：跳过就轮到再下一个
        for _ in 0..self.players.len() * 4 {
            if !self.turn_replaced(next) {
                break;
            }
            let prev_active = std::mem::replace(&mut self.active, next);
            let after = self.fx_next_turn_player();
            next = self.flow3_skip_turn(after);
            self.active = prev_active;
        }
        // 队伍共用回合：下一回合是下一队的（crate::seat）
        self.active = self.team_next_turn(prev, next);
        // 面朝上的时空归新的主动牌手操控（crate::seat::planechase）
        self.planar_new_turn();
        // 队伍共用回合：队友的这个回合也是他们的回合（805.4、810.6）
        for p in self.turn_team() {
            self.note_turn_began(p);
        }
        for p in &mut self.players {
            p.lands_played = 0;
        }
        // 只碰起动过的：写时复制，别把全部对象都复制一遍
        for o in &mut self.objects {
            if !o.activations.is_empty() {
                std::sync::Arc::make_mut(o).activations.clear();
            }
        }
        self.kw.new_turn();
        self.seat.attractions_visited_turn.clear();
        let first = if self.phases_reversed() { REVERSED_STEPS[0] } else { Step::Untap };
        self.enter_step(first);
    }

    /// 这个回合的各阶段倒着进行（Topsy Turvy）：阶段倒序，阶段里的步骤照常。
    fn phases_reversed(&self) -> bool {
        let active = self.active;
        self.stx_statics().iter().any(|(s, st)| matches!(st, crate::card::statics::restrictions::StxStatic::PhaseReversed { player } if self.player_matches_from(player, active, self.obj(*s).controller, Some(*s))))
    }

    /// 下一个步骤（没有了就是回合结束）。
    fn step_after(&self, s: Step) -> Option<Step> {
        if !self.phases_reversed() {
            return s.next();
        }
        let i = REVERSED_STEPS.iter().position(|x| *x == s)?;
        REVERSED_STEPS.get(i + 1).copied()
    }

    /// 进入某步骤：做回合动作，然后给优先权或提出问题；两者都没有就由 run() 继续往下走。
    pub(crate) fn enter_step(&mut self, step: Step) {
        self.step = step;
        self.passes = 0;
        self.priority = None;
        let active = self.active;
        // 「跳过你的抓牌步骤」一类（614.1b）；「跳过你的下一个……」（效果长尾）
        if self.tail_take_skip(step, active) || self.step_skipped(step, active) || self.step_replaced(step, active) {
            if step == Step::Untap && !self.fx_in_extra_phase() {
                self.turn_began_without_untap();
            }
            return;
        }
        self.form_step_actions(step);
        self.flow3_step_actions(step);
        // 魔王启动阴谋（crate::seat::scheme）
        self.scheme_step_actions(step);
        // 军团翻牌（crate::seat::horde）
        self.horde_step_actions(step);
        // 游乐设施拜访（crate::seat::attraction）
        self.attraction_step_actions(step);
        // 奇械维持步骤推进曲柄（crate::seat::contraption）
        self.contraption_step_actions(step);
        match step {
            // 重置步骤没有优先权（502.4）；这一步里的触发等到维持再放
            Step::Untap => {
                // 队友的永久物一起重置；队友「你可以不重置」的这里按重置处理
                for m in self.teammates(active) {
                    self.untap_step(m);
                    if let Some(Decision::PickCards { purpose: Purpose::KeepTapped, options, .. }) = self.awaiting.take() {
                        self.answer_keep_tapped(&options, &[]);
                    }
                }
                self.untap_step(active);
                // 「在每位其他牌手的重置步骤重置」（crate::seat）
                self.untap_during_others(active);
            }
            Step::Draw => {
                // 双人对局先手第一回合不抓（103.8a）；双头巨人是先手的整队（103.8b）
                for p in self.turn_team() {
                    // 军团不抓牌
                    if self.is_horde(p) {
                        continue;
                    }
                    // 抓牌步骤这一张也是「抓牌」事件：先套「一次抓几张」的替代（量子设谜者改成抓两张，
                    // 那两张各自走 draw() 照样能挖掘）；没被改掉才问挖掘、照常抓（同 Pipeline::draw_cards）
                    if !self.skips_first_draw(p) && self.trx_draw_cards(p, 1) == 1 && !self.dredge_prompt(p) {
                        self.draw(p);
                    }
                }
                self.priority = Some(active);
            }
            Step::BeginCombat => {
                self.combat = Some(Combat::default());
                self.priority = Some(active);
            }
            Step::DeclareAttackers => {
                // 队伍回合里队长、队友依次宣告（crate::seat）
                match self.first_attack_decision() {
                    None => self.priority = Some(active),
                    // 同时询问已经开了：问题在批里
                    Some(_) if self.batch.is_some() => {}
                    Some(d) => self.awaiting = Some(d),
                }
            }
            Step::DeclareBlockers => {
                // 宣告进攻之后才进场即攻击的（繁影衍生物、「进入战场且正在攻击」）可能打的是别的牌手：
                // 按此刻全部进攻者重算要问阻挡的防御牌手，不然那些牌手没人问、挡不了（509.1）
                self.refresh_defenders_to_ask();
                self.ask_next_defender()
            }
            Step::FirstStrikeDamage => {
                self.combat_damage(true);
                self.priority = Some(active);
            }
            Step::CombatDamage => {
                self.combat_damage(false);
                self.priority = Some(active);
            }
            Step::Cleanup => self.begin_cleanup(),
            _ => self.priority = Some(active),
        }
        self.emit(crate::events::Event::StepBegan { turn: self.turn, step, active });
    }

    pub(crate) fn begin_cleanup(&mut self) {
        self.cleanup_sacrifices();
        // 队伍回合里每个人都弃到手牌上限；手牌上限可能被效果改掉或取消（402.2，效果长尾）
        let mut questions: Vec<Decision> = Vec::new();
        for p in self.turn_team() {
            let Some(max) = self.max_hand_size(p) else { continue };
            let limit = (max as i32 + self.hand_size_mod(p)).max(0) as usize;
            let excess = self.player(p).hand.len().saturating_sub(limit);
            if excess > 0 {
                let hand = self.player(p).hand.clone();
                questions.push(Decision::PickCards { player: p, source: None, purpose: Purpose::CleanupDiscard, options: hand, min: excess, max: excess });
            }
        }
        // 队友同时弃牌（crate::simul）；只有一位就照常问
        if self.open_batch(crate::simul::BatchKind::CleanupDiscard, questions.clone()) {
            return;
        }
        if let Some(q) = questions.into_iter().next() {
            self.awaiting = Some(q);
            return;
        }
        self.finish_cleanup();
    }

    /// 伤害移除、「直到回合结束」的效果结束（514.2）。这时有触发就给优先权（514.3a）。
    fn finish_cleanup(&mut self) {
        for id in self.battlefield.clone() {
            // 「清除步骤不移除伤害」（crate::statics）
            let keep = self.stx_keeps_damage(id);
            let o = self.obj_mut(id);
            if !keep {
                o.damage = 0;
            }
            o.deathtouched = false;
            o.regen_shields = 0;
        }
        self.flow3.regen_hooks.clear();
        self.effects.retain(|e| !e.until_end_of_turn);
        // 到回合结束的操控权、复制在这一步一起结束（第 2 层重算会发换操控者事件）：先重算，
        // 「失去操控时」之类的触发才赶得上本步给优先权（命令射线），不会拖到下个回合的维持步骤
        self.refresh();
        if !self.pending_triggers.is_empty() {
            self.priority = Some(self.active);
            self.note_cleanup_priority();
        }
    }

    fn discard_to_hand_size(&mut self, player: PlayerId, cards: Vec<ObjectId>) {
        for c in cards {
            self.discard_card(player, c);
        }
        self.begin_cleanup();
    }
}

/// 阶段倒序时的步骤顺序：结束、战斗后主、战斗、战斗前主、开始（每个阶段里的步骤不倒）。
const REVERSED_STEPS: [Step; 13] = [
    Step::End,
    Step::Cleanup,
    Step::Main2,
    Step::BeginCombat,
    Step::DeclareAttackers,
    Step::DeclareBlockers,
    Step::FirstStrikeDamage,
    Step::CombatDamage,
    Step::EndCombat,
    Step::Main1,
    Step::Untap,
    Step::Upkeep,
    Step::Draw,
];
