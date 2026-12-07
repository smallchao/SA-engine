//! 「管到什么时候、到时会怎样」的总览，只给界面读，规则不读它。
//!
//! 限时的东西在引擎里分好几处记：结算出来的持续效果、操控权、复制、煽动、防止伤害护盾、牌手获得的保护、
//! 命令区的效果对象、延迟触发、到点处理的对象（三张表）、下回合开始时要做的、要跳过的步骤。
//! 对玩家是同一件事：这张牌／这个人身上现在挂着什么、谁给的、到什么时候。这里收成两张表：
//! 挂在永久物上的 [`CardMark`] 与挂在牌手上的 [`SeatMark`]。新添一种限时机制时在这里登记一次，界面不用跟着改。

use crate::card::effects::flow_rare::EotAt;
use crate::card::effects::misc::SkipWindow;
use crate::card::effects::variants::EotAction;
use crate::card::statics::Mod;
use crate::card::Keyword;
use crate::duration::Until;
use crate::effects::objects::AtEot;
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, Step, Target, Zone};

/// 什么时候结束（界面用的归纳；到期判断仍在 crate::duration）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ends {
    Turn,
    Combat,
    /// 本回合和下一个回合
    TurnAfter,
    NextTurn(PlayerId),
    EndOfNextTurn(PlayerId),
    Upkeep(PlayerId),
    AfterUpkeep(PlayerId),
    AfterUntap(PlayerId),
    AfterCombat(PlayerId),
    EndStep(Option<PlayerId>),
    /// 随来源在场（或仍由你操控）
    SourceStays,
    SourceStaysOrTurn,
    SourceStaysOrCombat,
    Untaps,
    Unattached,
    FaceDown,
    /// 没有期限
    Never,
}

/// 到点要对一个永久物做的事。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    Exile,
    Sacrifice,
    Destroy,
    ReturnToHand,
    ShuffleIntoLibrary,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CardWhat {
    /// 结算出来的持续效果：加减攻防、给关键字、变类别……
    Mods(Vec<Mod>),
    /// 暂时由这位牌手操控
    Control(PlayerId),
    /// 暂时是这张牌的复制品
    Copy(String),
    /// 被这位牌手煽动
    Goaded(PlayerId),
    /// 防止接下来对它造成的这么多点伤害
    Shield(i32),
    /// 命令区的效果对象记着它（「它本回合不能阻挡」这类写成效果的）
    Effect(ObjectId),
    /// 到这一步时处理它；`whose`＝只在这位牌手的回合
    Fate { fate: Fate, step: Step, whose: Option<PlayerId>, next_turn: bool },
    /// 第几条延迟触发记着它（`Game::mem.delayed` 的下标）
    Delayed(usize),
}

#[derive(Clone, Debug)]
pub struct CardMark {
    pub card: ObjectId,
    /// 谁给的；不知道，或就是它自己，为空
    pub source: Option<ObjectId>,
    pub what: CardWhat,
    pub ends: Ends,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SeatWhat {
    /// 命令区的效果对象（徽记除外）
    Effect(ObjectId),
    Protection(Keyword),
    /// 防止接下来对他造成的这么多点伤害
    Shield(i32),
    /// 他的下一个回合开始时有事要做
    NextTurn,
    /// 要跳过的步骤（空＝整个回合）
    Skip { steps: Vec<Step>, window: SkipWindow },
    SkipTurns(u32),
}

#[derive(Clone, Debug)]
pub struct SeatMark {
    pub player: PlayerId,
    pub source: Option<ObjectId>,
    pub what: SeatWhat,
    pub ends: Ends,
}

fn ends_of(list: &[Until]) -> Ends {
    let has = |f: fn(&Until) -> bool| list.iter().any(f);
    let stays = has(|u| matches!(u, Until::SourceLeaves(_) | Until::ControlLost(..)));
    if stays {
        return if has(|u| matches!(u, Until::EndOfTurn)) {
            Ends::SourceStaysOrTurn
        } else if has(|u| matches!(u, Until::EndOfCombat { .. })) {
            Ends::SourceStaysOrCombat
        } else {
            Ends::SourceStays
        };
    }
    match list.first() {
        None => Ends::Never,
        Some(u) => match *u {
            Until::EndOfTurn | Until::SbaChecked { .. } | Until::StepOver { .. } => Ends::Turn,
            Until::EndOfTurnAfter { .. } => Ends::TurnAfter,
            Until::NextTurnOf { player, .. } => Ends::NextTurn(player),
            Until::EndOfNextTurnOf { player, .. } => Ends::EndOfNextTurn(player),
            Until::SourceLeaves(_) | Until::ControlLost(..) => Ends::SourceStays,
            Until::Untaps(_) => Ends::Untaps,
            Until::EndOfCombat { .. } => Ends::Combat,
            Until::UpkeepOf { player, .. } => Ends::Upkeep(player),
            Until::AfterUpkeepOf { player, .. } => Ends::AfterUpkeep(player),
            Until::AfterUntapOf { player, .. } => Ends::AfterUntap(player),
            Until::AfterCombatOf { player, .. } => Ends::AfterCombat(player),
            Until::NextEndStep { player, .. } => Ends::EndStep(player),
            Until::Unattached(..) => Ends::Unattached,
            Until::FaceDown(_) | Until::FaceUp(_) => Ends::FaceDown,
            Until::Perpetual => Ends::Never,
        },
    }
}

impl Game {
    /// 正在结算的那一项的来源（效果对象算它的宿主）；不在结算里为空。
    pub(crate) fn resolving_source(&self) -> Option<ObjectId> {
        self.resolving.as_ref().map(|r| self.effect_host(r.item.source))
    }

    /// 命令区这个效果对象什么时候结束；不是效果对象为 None。
    pub fn effect_ends(&self, effect: ObjectId) -> Option<Ends> {
        self.mem.effects.get(&effect).map(|e| ends_of(&e.until))
    }

    /// 战场上（含相位离开的）各永久物身上挂着的限时效果与待办。
    pub fn card_marks(&self) -> Vec<CardMark> {
        self.marks_on(None)
    }

    /// 这张永久物到本回合的结束步骤（或这场战斗结束）就要走：放逐、牺牲、消灭、回手、洗回。
    /// 给 AI 用的：不把它当常驻的估值，要献祭时先献它。只翻那几张到点处理的表，不走 [`Game::card_marks_of`]
    /// （那边每张牌都把全部持续效果过一遍，AI 推演里每个局面每张牌都问，太贵）。
    /// 延迟触发（`mem.delayed`）记着的牌不算：到时做什么要看脚本，这里不猜。
    pub fn leaves_this_turn(&self, id: ObjectId) -> bool {
        let o = self.obj(id);
        if o.zone != Zone::Battlefield {
            return false;
        }
        if o.ext.exile_end_combat || o.ext.sac_end_combat {
            return true;
        }
        // 结束步骤已经开始：还挂着的都是这一步里才登记的，等的是下一回合
        if self.step >= Step::End {
            return false;
        }
        let turn = self.turn;
        o.ext.end_due.is_some()
            || self.fx.at_eot.iter().any(|a| a.card == id && !(a.late && a.turn == turn))
            || self.tail.at_eot.iter().any(|a| a.card == id && !(a.late && a.turn == turn))
            || self.flow3.timed.iter().any(|t| {
                t.card == id && (!t.when.your || self.same_team(t.owner, self.active)) && match t.when.at {
                    EotAt::EndStep => true,
                    EotAt::EndCombat => self.step < Step::EndCombat,
                    EotAt::Upkeep => false,
                }
            })
    }

    /// 只要这一张永久物身上的（建帧逐张问，不为别的牌白抄一遍）。
    pub fn card_marks_of(&self, card: ObjectId) -> Vec<CardMark> {
        self.marks_on(Some(card))
    }

    fn marks_on(&self, only: Option<ObjectId>) -> Vec<CardMark> {
        let here = |o: ObjectId| only.map_or(true, |c| c == o) && matches!(self.obj(o).zone, Zone::Battlefield | Zone::PhasedOut);
        let mut out: Vec<CardMark> = Vec::new();
        let mut push = |card: ObjectId, source: Option<ObjectId>, what: &dyn Fn() -> CardWhat, ends: Ends| {
            if here(card) {
                out.push(CardMark { card, source: source.filter(|s| *s != card), what: what(), ends });
            }
        };
        for e in &self.effects {
            let ends = if e.until_end_of_turn {
                Ends::Turn
            } else {
                match self.fx.timed.iter().find(|(t, _)| *t == e.timestamp) {
                    Some((_, u)) => ends_of(u),
                    None => continue,
                }
            };
            for &card in &e.affected {
                push(card, e.source, &|| CardWhat::Mods(e.mods.clone()), ends);
            }
        }
        for c in self.fx.control.iter().filter(|c| !c.until.is_empty()) {
            push(c.target, c.source, &|| CardWhat::Control(c.controller), ends_of(&c.until));
        }
        for c in self.fx.copies.iter().filter(|c| !c.until.is_empty()) {
            push(c.target, c.source, &|| CardWhat::Copy(c.looks.clone()), ends_of(&c.until));
        }
        for g in &self.fx.goaded {
            push(g.target, g.source, &|| CardWhat::Goaded(g.by), ends_of(&g.until));
        }
        for s in &self.fx.shields {
            if let Target::Object(o) = s.target {
                push(o, s.source, &|| CardWhat::Shield(s.left), Ends::Turn);
            }
        }
        for (&id, e) in &self.mem.effects {
            if self.obj(id).zone != Zone::Command {
                continue;
            }
            let ends = ends_of(&e.until);
            for t in self.memory(id).map(|m| m.remembered.as_slice()).unwrap_or_default() {
                if let Target::Object(o) = *t {
                    push(o, Some(e.host), &|| CardWhat::Effect(id), ends);
                }
            }
        }
        let end_step = |late: bool, turn: u32| CardWhat::Fate { fate: Fate::Exile, step: Step::End, whose: None, next_turn: late && turn == self.turn };
        for a in &self.fx.at_eot {
            let CardWhat::Fate { step, whose, next_turn, .. } = end_step(a.late, a.turn) else { continue };
            let fate = match a.action {
                AtEot::Exile => Fate::Exile,
                AtEot::Sacrifice => Fate::Sacrifice,
            };
            push(a.card, a.source, &|| CardWhat::Fate { fate, step, whose, next_turn }, Ends::Never);
        }
        for a in &self.tail.at_eot {
            let CardWhat::Fate { step, whose, next_turn, .. } = end_step(a.late, a.turn) else { continue };
            push(a.card, a.source, &|| CardWhat::Fate { fate: fate_of(a.action), step, whose, next_turn }, Ends::Never);
        }
        // 关键字自带的「下一个结束步骤」：冲锋、闪击、跃迁、发掘、动员与再演的衍生物（ObjExt::end_due）。
        // 记号触发即清，所以触发一上堆叠（或被反击）沙漏就没了：还挂着沙漏的才是真的还要走
        for &id in self.battlefield.iter().chain(self.tail.phased.iter().map(|(o, _)| o)) {
            use crate::card::keyword::additions::EndAction;
            let Some(due) = self.obj(id).ext.end_due else { continue };
            let fate = match Some(due) {
                Some(EndAction::ReturnToHand) => Fate::ReturnToHand,
                Some(EndAction::Sacrifice) => Fate::Sacrifice,
                _ => Fate::Exile,
            };
            // 结束步骤里（或之后）才记上的，等的是下一回合的结束步骤
            push(id, None, &|| CardWhat::Fate { fate, step: Step::End, whose: None, next_turn: self.step >= Step::End }, Ends::Never);
        }
        for t in &self.flow3.timed {
            let step = match t.when.at {
                EotAt::EndStep => Step::End,
                EotAt::EndCombat => Step::EndCombat,
                EotAt::Upkeep => Step::Upkeep,
            };
            // 登记之后的第一个这种时间点才算：本回合这一步已经到了或过了，就是下一回合的
            let next_turn = t.turn == self.turn && t.step >= step;
            push(t.card, Some(t.source), &|| CardWhat::Fate { fate: fate_of(t.action), step, whose: t.when.your.then_some(t.owner), next_turn }, Ends::Never);
        }
        for (i, d) in self.mem.delayed.iter().enumerate() {
            for t in &d.remembered {
                if let Target::Object(o) = *t {
                    push(o, Some(self.effect_host(d.source)), &|| CardWhat::Delayed(i), Ends::Never);
                }
            }
        }
        out
    }

    /// 各位牌手身上挂着的限时效果与待办（延迟触发在 `mem.delayed`，徽记不算）。
    pub fn seat_marks(&self) -> Vec<SeatMark> {
        let mut out: Vec<SeatMark> = Vec::new();
        for &id in &self.mem.command {
            let o = self.obj(id);
            let Some(e) = self.mem.effects.get(&id) else { continue };
            if o.zone != Zone::Command || o.def.name.starts_with("Emblem") {
                continue;
            }
            // 什么也不管的效果对象是记账用的（「这张是从手上施放的」），不给人看
            if o.def.statics.is_empty() && o.def.triggers.is_empty() && o.def.replacements.is_empty() {
                continue;
            }
            out.push(SeatMark { player: o.owner, source: Some(e.host), what: SeatWhat::Effect(id), ends: ends_of(&e.until) });
        }
        for (p, k, u, source) in &self.fx.player_prot {
            out.push(SeatMark { player: *p, source: *source, what: SeatWhat::Protection(k.clone()), ends: ends_of(u) });
        }
        for s in &self.fx.shields {
            if let Target::Player(p) = s.target {
                out.push(SeatMark { player: p, source: s.source, what: SeatWhat::Shield(s.left), ends: Ends::Turn });
            }
        }
        for (p, source, ..) in &self.flow3.next_turn {
            out.push(SeatMark { player: *p, source: Some(self.effect_host(*source)), what: SeatWhat::NextTurn, ends: Ends::NextTurn(*p) });
        }
        for s in &self.tail.skips {
            let ends = match s.window {
                SkipWindow::NextThisTurn | SkipWindow::ThisTurn => Ends::Turn,
                SkipWindow::Next => Ends::Never,
                SkipWindow::TheirNextTurn => Ends::EndOfNextTurn(s.player),
            };
            out.push(SeatMark { player: s.player, source: s.source, what: SeatWhat::Skip { steps: s.steps.clone(), window: s.window }, ends });
        }
        for (&p, &n) in &self.flow3.skip_turns {
            if n > 0 {
                out.push(SeatMark { player: p, source: None, what: SeatWhat::SkipTurns(n), ends: Ends::Never });
            }
        }
        out
    }
}

fn fate_of(a: EotAction) -> Fate {
    match a {
        EotAction::Exile => Fate::Exile,
        EotAction::Sacrifice => Fate::Sacrifice,
        EotAction::Destroy => Fate::Destroy,
        EotAction::ReturnToHand => Fate::ReturnToHand,
        EotAction::ShuffleIntoLibrary => Fate::ShuffleIntoLibrary,
    }
}
