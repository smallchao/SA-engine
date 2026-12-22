//! 由别人决定要不要做、带特殊持续时间的增益、结附指定的结附物、转移伤害。

use crate::card::statics::Mod;
use crate::card::effects::variants::PumpSpec;
use crate::card::{Amount, ReplAction, ReplEvent, Who};
use crate::decision::{Action, Decision, EngineError};
use crate::ids::{ObjectId, PlayerId};
use crate::resolve::NodeResult;
use crate::state::{Game, StackItem, Target, TriggerCtx};

type Res = Result<NodeResult, EngineError>;

impl Game {

    pub(crate) fn tail_decide(&mut self, who: &Who, skip: Option<usize>, item: &StackItem, answer: Option<Action>) -> Res {
        let Some(p) = self.who(who, item).into_iter().find_map(|t| match t {
            Target::Player(p) => Some(p),
            Target::Object(o) => Some(self.obj(o).controller),
        }) else {
            return Ok(NodeResult::Done);
        };
        let yes = match answer {
            Some(Action::PickOptions { picks }) => picks == [0],
            Some(a) => return Err(EngineError::Illegal(format!("要回答是否执行，不能 {a:?}"))),
            None => return Ok(NodeResult::Need(Decision::yes_no(p, item.source))),
        };
        if !yes {
            if let Some(r) = self.resolving.as_mut() {
                let total = r.item.ability.as_ref().map_or(0, |a| a.nodes.len());
                // 结算器执行完这个节点会再加一
                r.next = match skip {
                    Some(k) => (r.next + k).min(total),
                    None => total,
                };
            }
        }
        Ok(NodeResult::Done)
    }

    pub(crate) fn tail_pump(&mut self, pm: &PumpSpec, item: &StackItem) -> Res {
        // 永久改动作用于那张牌，不论它在哪个区（crate::digital）
        let perpetual = pm.duration == crate::card::duration::Duration::Perpetual;
        let affected: Vec<ObjectId> = self.who_objects(&pm.who, item).into_iter().filter(|&id| perpetual || self.is_on_battlefield(id)).collect();
        if affected.is_empty() {
            return Ok(NodeResult::Done);
        }
        let Some(until) = self.until_for(pm.duration, item) else { return Ok(NodeResult::Done) };
        // 「加倍」这类逐个对象取值的：每个对象各一条
        if Game::is_own_amount(&pm.power) || Game::is_own_amount(&pm.toughness) {
            for id in affected {
                let (p, t) = (self.own_amount(&pm.power, id, item), self.own_amount(&pm.toughness, id, item));
                let mut mods = Vec::new();
                if p != 0 {
                    mods.push(Mod::AddPower(Amount::Fixed(p)));
                }
                if t != 0 {
                    mods.push(Mod::AddToughness(Amount::Fixed(t)));
                }
                mods.extend(pm.keywords.iter().cloned().map(Mod::AddKeyword));
                self.add_timed(vec![id], mods, until.clone());
            }
            return Ok(NodeResult::Done);
        }
        let (p, t) = (self.amount(&pm.power, item), self.amount(&pm.toughness, item));
        let mut mods = Vec::new();
        if p != 0 {
            mods.push(Mod::AddPower(Amount::Fixed(p)));
        }
        if t != 0 {
            mods.push(Mod::AddToughness(Amount::Fixed(t)));
        }
        mods.extend(pm.keywords.iter().cloned().map(Mod::AddKeyword));
        self.add_timed(affected, mods, until);
        Ok(NodeResult::Done)
    }

    pub(crate) fn tail_attach_object(&mut self, object: &Who, to: &Who, item: &StackItem) -> Res {
        // 「将任意数量目标武具贴附在……」：点名几件就贴几件，不只第一件
        let objects: Vec<ObjectId> = self.who_objects(object, item).into_iter().filter(|&o| self.is_on_battlefield(o)).collect();
        let Some(t) = self.who_objects(to, item).into_iter().find(|&t| self.is_on_battlefield(t) && !objects.contains(&t)) else { return Ok(NodeResult::Done) };
        for obj in objects {
            // 灵气只能结附在它能结附的东西上（303.4），装备只能装备生物（301.5）
            let def = self.obj(obj).def.clone();
            if let Some(v) = def.enchant() {
                if !self.card_matches(v, t, obj, self.obj(obj).controller) {
                    continue;
                }
            } else if self.chars(obj).types.has_subtype("Equipment") && !self.is_creature(t) {
                continue;
            }
            self.obj_mut(obj).attached_to = Some(t);
            let ts = self.next_timestamp();
            self.obj_mut(obj).timestamp = ts;
            self.emit(crate::events::Event::Attached { card: obj, to: t });
        }
        Ok(NodeResult::Done)
    }

    /// 转移伤害的替代效果（「将对你造成的伤害改为对它造成」）。转移了返回 true。
    pub(crate) fn tail_redirect_damage(&mut self, source: ObjectId, target: Target, amount: i32, combat: bool) -> bool {
        let mut found = None;
        let mut hits = Vec::new();
        for src in self.ability_sources() {
            if self.chars(src).abilities_removed {
                continue;
            }
            let o = self.obj(src);
            for (i, r) in self.repls(src).iter().enumerate() {
                // 「你可以改为对……造成」（ReplAction::Optional）：事件当下问
                let (action, optional) = match &r.action {
                    ReplAction::Optional(inner) => (&**inner, true),
                    a => (a, false),
                };
                let (ReplEvent::DamageDone { source: vs, target: vt, combat: c }, ReplAction::Redirect { to, then }) = (&r.event, action) else { continue };
                if self.replacing.contains(&(src, i)) || !r.zones.contains(&o.zone) {
                    continue;
                }
                let ctl = o.controller;
                let hit = c.map_or(true, |c| c == combat)
                    && vs.as_ref().map_or(true, |v| self.card_matches(v, source, src, ctl))
                    && vt.as_ref().map_or(true, |v| self.target_matches(v, target, src, ctl))
                    && r.condition.as_ref().map_or(true, |cd| self.condition_at(cd, src, ctl, o.kicked, o.x, &TriggerCtx::default()));
                if hit {
                    hits.push((src, i, ctl, to.clone(), then.clone(), optional));
                }
            }
        }
        for (src, i, ctl, to, then, optional) in hits {
            if !optional || self.mid_yes(ctl, src) {
                found = Some((src, i, ctl, to, then));
                break;
            }
        }
        let Some((src, i, ctl, to, then)) = found else { return false };
        let player_of = |g: &Game, t: Target| -> PlayerId {
            match t {
                Target::Player(p) => p,
                Target::Object(o) => g.obj(o).controller,
            }
        };
        let ctx = TriggerCtx { card: Some(source), target: Some(target), player: Some(player_of(self, target)), amount, ..TriggerCtx::default() };
        let Some(new) = self.who_at(&to, src, ctl, self.obj(src).x, &ctx).into_iter().next() else { return false };
        if new == target {
            return false;
        }
        self.replacing.push((src, i));
        self.deal_damage(source, new, amount, combat);
        if !then.nodes.is_empty() {
            self.exec_sync(&then, src, ctl, ctx);
        }
        self.replacing.pop();
        true
    }
}
