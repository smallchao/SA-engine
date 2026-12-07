//! 持续时间在规则层（611.2、514.2）：结算时把 `card::duration::Duration` 落成到期条件 [`Until`]，
//! 之后按局面随时判断到期了没有。增益、变成生物、复制、控制权、效果对象……所有「持续一段时间」的都只用这里。

use crate::card::duration::Duration;
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, StackItem, Step, Target, Zone};

/// 到期条件。一个效果带一串，任一成立就结束；空的＝一直持续。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Until {
    EndOfTurn,
    /// 到下次查状态动作为止（`checks` 是产生时查过的次数）：那一轮里死去的照样触发，之后的刷新就到期
    SbaChecked { checks: u64 },
    /// 某回合之后的某个回合结束时（「本回合和下一个回合」）
    EndOfTurnAfter { turn: u32 },
    /// 这位牌手的下一个回合开始时（`turn` 是效果产生的回合）
    NextTurnOf { player: PlayerId, turn: u32 },
    /// 这位牌手的下一个回合结束时
    EndOfNextTurnOf { player: PlayerId, turn: u32 },
    SourceLeaves(ObjectId),
    ControlLost(ObjectId, PlayerId),
    /// 这个永久物重置了（或离场）
    Untaps(ObjectId),
    /// 战斗阶段结束时：`ended` 是产生时本回合已结束的战斗阶段数，再结束一次就到期（511.3）
    EndOfCombat { turn: u32, ended: u32 },
    UpkeepOf { player: PlayerId, turn: u32 },
    AfterUpkeepOf { player: PlayerId, turn: u32 },
    AfterUntapOf { player: PlayerId, turn: u32 },
    AfterCombatOf { player: PlayerId, turn: u32 },
    /// 这一步过去了
    StepOver { turn: u32, step: Step },
    /// 下一个结束步骤（`player` 有值时只算他的）
    NextEndStep { player: Option<PlayerId>, turn: u32, step: Step },
    Unattached(ObjectId, ObjectId),
    FaceDown(ObjectId),
    /// 这个对象翻成面朝上（或离开）就结束
    FaceUp(ObjectId),
    /// 永久（perpetually）：从不到期，作用对象换区后照样作用于它（crate::digital）
    Perpetual,
}

impl Game {
    /// 结算时把持续时间落成到期条件；None＝此刻就不成立（来源已不在、不再操控、没横置着……），什么也不做（610.3c）。
    pub(crate) fn until_for(&self, d: Duration, item: &StackItem) -> Option<Vec<Until>> {
        self.until_with(d, Some(self.effect_host(item.source)), item.controller, &item.targets)
    }

    /// `src` 为空＝没有来源（不在结算里）：跟来源有关的持续时间此刻不成立。
    fn until_with(&self, d: Duration, src: Option<ObjectId>, you: PlayerId, targets: &[Vec<Target>]) -> Option<Vec<Until>> {
        use Duration as D;
        let (turn, step) = (self.turn, self.step);
        let on_bf = src.is_some_and(|s| self.is_on_battlefield(s));
        let src = src.unwrap_or(ObjectId(0));
        Some(match d {
            D::EndOfTurn => vec![Until::EndOfTurn],
            D::Permanent => vec![],
            D::UntilYourNextTurn => vec![Until::NextTurnOf { player: you, turn }],
            D::UntilEndOfYourNextTurn => vec![Until::EndOfNextTurnOf { player: you, turn }],
            D::ThisTurnAndNextTurn => vec![Until::EndOfTurnAfter { turn }],
            D::UntilHostLeavesPlay => {
                if !on_bf {
                    return None;
                }
                vec![Until::SourceLeaves(src)]
            }
            D::UntilHostLeavesPlayOrEot => {
                if !on_bf {
                    return None;
                }
                vec![Until::SourceLeaves(src), Until::EndOfTurn]
            }
            D::UntilHostLeavesPlayOrEndOfCombat => {
                if !on_bf {
                    return None;
                }
                vec![Until::SourceLeaves(src), Until::EndOfCombat { turn, ended: self.combats_ended() }]
            }
            D::AsLongAsControl => {
                if !on_bf || self.obj(src).controller != you {
                    return None;
                }
                vec![Until::ControlLost(src, you)]
            }
            D::UntilUntaps => {
                if !on_bf || !self.obj(src).tapped {
                    return None;
                }
                vec![Until::Untaps(src)]
            }
            D::UntilTargetedUntaps => {
                let t = targets.iter().flatten().find_map(|t| if let Target::Object(o) = t { Some(*o) } else { None })?;
                if !self.is_on_battlefield(t) || !self.obj(t).tapped {
                    return None;
                }
                vec![Until::Untaps(t)]
            }
            D::UntilEndOfCombat => vec![Until::EndOfCombat { turn, ended: self.combats_ended() }],
            D::UntilYourNextUpkeep => vec![Until::UpkeepOf { player: you, turn }],
            D::UntilEndOfYourNextUpkeep => vec![Until::AfterUpkeepOf { player: you, turn }],
            D::UntilEndOfYourNextUntap => vec![Until::AfterUntapOf { player: you, turn }],
            D::UntilEndOfCombatYourNextTurn => vec![Until::AfterCombatOf { player: you, turn }],
            D::UntilYourNextEndStep => vec![Until::NextEndStep { player: Some(you), turn, step }],
            D::UntilNextEndStep => vec![Until::NextEndStep { player: None, turn, step }],
            D::UntilStateBasedActionChecked => vec![Until::SbaChecked { checks: self.track.sba_checks }],
            D::UntilUnattached => {
                if !on_bf {
                    return None;
                }
                let to = self.obj(src).attached_to?;
                vec![Until::Unattached(src, to)]
            }
            D::UntilFacedown => {
                if !on_bf {
                    return None;
                }
                vec![Until::FaceDown(src)]
            }
            D::Perpetual => vec![Until::Perpetual],
            // 作用对象各自翻上来就结束（变身效果里按对象换掉，见 effects/extra/variants.rs 的 tail_animate）
            D::UntilFaceUp => vec![Until::FaceUp(src)],
        })
    }

    /// 只拿得到持续时间与操控者的地方（复制、控制权）：按正在结算的那一项落成；不成立就只到这一步结束。
    pub(crate) fn until_now(&self, d: Duration, you: PlayerId) -> Vec<Until> {
        match self.resolving.as_ref() {
            Some(r) => self.until_for(d, &r.item).unwrap_or_else(|| vec![Until::StepOver { turn: self.turn, step: self.step }]),
            // 没在结算（状态动作、特殊动作里产生的）：来源相关的按「一直」处理，回合相关的照常
            None => self.until_with(d, None, you, &[]).unwrap_or_default(),
        }
    }

    /// 本回合已经结束了几个战斗阶段（额外战斗阶段各算一个）。AI 拿它区分同一回合的几场战斗。
    pub fn combats_ended(&self) -> u32 {
        let (t, n) = self.tail.combats_ended;
        if t == self.turn { n } else { 0 }
    }

    pub(crate) fn note_combat_ended(&mut self) {
        let n = self.combats_ended() + 1;
        self.tail.combats_ended = (self.turn, n);
    }

    /// 到期了没有：任一条件成立就到期。
    pub(crate) fn expired(&self, list: &[Until]) -> bool {
        let gone = |o: ObjectId| self.obj(o).zone != Zone::Battlefield;
        list.iter().any(|u| match *u {
            Until::EndOfTurn => self.step == Step::Cleanup,
            Until::SbaChecked { checks } => self.track.sba_checks > checks,
            Until::EndOfTurnAfter { turn } => self.turn > turn && self.step == Step::Cleanup,
            Until::NextTurnOf { player, turn } => self.turn > turn && self.active == player,
            Until::EndOfNextTurnOf { player, turn } => self.turn > turn && self.active == player && self.step == Step::Cleanup,
            Until::SourceLeaves(s) => gone(s),
            Until::ControlLost(s, p) => gone(s) || self.obj(s).controller != p,
            Until::Untaps(o) => gone(o) || !self.obj(o).tapped,
            Until::EndOfCombat { turn, ended } => self.turn > turn || self.combats_ended() > ended || self.step == Step::Cleanup,
            Until::UpkeepOf { player, turn } => self.turn > turn && self.active == player && self.step >= Step::Upkeep,
            Until::AfterUpkeepOf { player, turn } => self.turn > turn && self.active == player && self.step > Step::Upkeep,
            Until::AfterUntapOf { player, turn } => self.turn > turn && self.active == player && self.step > Step::Untap,
            Until::AfterCombatOf { player, turn } => self.turn > turn && self.active == player && self.combats_ended() > 0,
            Until::StepOver { turn, step } => self.turn != turn || self.step != step,
            Until::NextEndStep { player, turn, step } => {
                self.step >= Step::End && (self.turn > turn || step < Step::End) && player.map_or(true, |p| self.active == p)
            }
            Until::Unattached(s, to) => gone(s) || self.obj(s).attached_to != Some(to),
            Until::FaceDown(s) => gone(s) || self.obj(s).form.face_down,
            Until::FaceUp(s) => gone(s) || !self.obj(s).form.face_down,
            Until::Perpetual => false,
        })
    }
}
