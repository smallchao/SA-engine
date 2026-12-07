//! 改变堆叠上咒语或异能的目标（115.7）：全部重选、只改一个目标到「磁石」（法术反射镜那种）、
//! 新目标要符合限制、随机选、由别人选；以及「只有一个目标且它是……时才改」的前提。

use std::collections::BTreeMap;

use crate::card::script::Params;
use crate::card::{Unsupported, ValidExpr, Who};
use crate::decision::{Action, Decision, EngineError, Purpose};
use crate::ids::{ObjectId, PlayerId};
use crate::resolve::NodeResult;
use crate::state::{Game, StackItem, Target};

/// 怎么改目标。
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct TargetChange {
    /// 改成这个对象（`DefinedMagnet$`）：只改一个它能当的目标
    pub magnet: Option<Who>,
    /// 新目标还要符合（`TargetRestriction$`，相对这个效果的来源）；给了就不能改回原来的目标
    pub restrict: Option<ValidExpr>,
    /// 只在它只有一个目标、而且那个目标符合时才改（`ConditionTargetValidTargeting$`＋`ConditionTargetsSingleTarget$`）
    pub only_if: Option<ValidExpr>,
    /// 没写 `ConditionTargetsSingleTarget$`：只要它有一个目标符合就改
    pub only_if_any: bool,
    /// 新目标随机选（`RandomTarget$`）
    pub random: bool,
    /// 由这位牌手选新目标（`Chooser$`）；空＝效果的操控者
    pub chooser: Option<Who>,
}

impl TargetChange {
    pub fn shift(&mut self, offset: usize) {
        for w in [&mut self.magnet, &mut self.chooser].into_iter().flatten() {
            if let Who::Slot(i) = w {
                *i += offset;
            }
        }
    }
}

pub(super) fn compile(p: &mut Params, _svars: &BTreeMap<String, String>, last_slot: Option<usize>) -> Result<TargetChange, Unsupported> {
    // 不取目标时的 TargetType$ 只是说明改的是咒语（目标位会先把它拿走）
    p.take("TargetType");
    let magnet = p.take("DefinedMagnet").map(|d| super::defined(&d, last_slot)).transpose()?;
    // 有磁石时本来就只改一个目标（改成磁石能当的那个）
    if p.flag("ChangeSingleTarget") && magnet.is_none() {
        return Err(Unsupported("ChangeSingleTarget 没有 DefinedMagnet".into()));
    }
    let (only_if, only_if_any) = match (p.take("ConditionTargetValidTargeting"), p.flag("ConditionTargetsSingleTarget")) {
        (None, false) => (None, false),
        (Some(v), single) => (Some(ValidExpr::parse(&v)?), !single),
        _ => return Err(Unsupported("ConditionTargetValidTargeting 的写法".into())),
    };
    let random = p.flag("RandomTarget");
    let mut restrict = p.take("TargetRestriction").map(|v| ValidExpr::parse(&v)).transpose()?;
    if let Some(v) = p.take("RandomTargetRestriction") {
        if !random || restrict.is_some() {
            return Err(Unsupported("RandomTargetRestriction 的写法".into()));
        }
        restrict = Some(ValidExpr::parse(&v)?);
    }
    Ok(TargetChange {
        magnet,
        restrict,
        only_if,
        only_if_any,
        random,
        chooser: p.take("Chooser").map(|d| super::defined(&d, last_slot)).transpose()?,
    })
}

impl Game {
    pub(crate) fn exec_retarget(&mut self, who: &Who, spec: &TargetChange, item: &StackItem, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        let src = item.source;
        let you = item.controller;
        let spells: Vec<ObjectId> = self
            .who_objects(who, item)
            .into_iter()
            .filter(|&s| self.stack_pos(s).is_some())
            .filter(|&s| {
                let Some(v) = &spec.only_if else { return true };
                let ts: Vec<Target> = self.stack[self.stack_pos(s).unwrap()].targets.concat();
                if spec.only_if_any {
                    return ts.iter().any(|t| self.target_matches(v, *t, src, you));
                }
                matches!(ts.as_slice(), [t] if self.target_matches(v, *t, src, you))
            })
            .collect();
        if let Some(m) = &spec.magnet {
            let Some(magnet) = self.who_objects(m, item).into_iter().next() else { return Ok(NodeResult::Done) };
            for s in spells {
                self.retarget_to_magnet(s, magnet, you);
            }
            return Ok(NodeResult::Done);
        }
        let chooser = match &spec.chooser {
            Some(w) => self.one_player(w, item).unwrap_or(you),
            None => you,
        };
        self.change_targets_step(&spells, chooser, spec, item, answer)
    }

    /// 把一个目标换成磁石：磁石能当、又还没指向它的那些目标里换一个；能换的不止一个时由 `chooser` 选换哪个（事件中途提问）。
    fn retarget_to_magnet(&mut self, spell: ObjectId, magnet: ObjectId, chooser: PlayerId) {
        let Some(pos) = self.stack_pos(spell) else { return };
        let item = self.stack[pos].clone();
        let Some(ab) = item.ability.as_ref() else { return };
        let m = Target::Object(magnet);
        let aiming = self.targeting_guard(&item);
        // (目标位, 位里第几个)
        let mut spots: Vec<(usize, usize)> = Vec::new();
        for i in 0..ab.slots.len() {
            let old = item.targets.get(i).cloned().unwrap_or_default();
            if old.is_empty() || old.contains(&m) || !self.legal_targets_after(ab, i, item.source, item.controller, Some(item.x), &item.targets).contains(&m) {
                continue;
            }
            spots.extend((0..old.len()).map(|j| (i, j)));
        }
        drop(aiming);
        let pick = match spots.len() {
            0 => return,
            1 => spots[0],
            _ => {
                let options: Vec<Target> = spots.iter().map(|&(i, j)| item.targets[i][j]).collect();
                let d = Decision::PickTargets { player: chooser, source: Some(magnet), purpose: Purpose::MagnetSwap, options: options.clone(), min: 1, max: 1 };
                match self.mid_ask(d) {
                    Some(Action::PickTargets { targets }) => targets.first().and_then(|t| options.iter().position(|o| o == t)).map_or(spots[0], |k| spots[k]),
                    _ => spots[0],
                }
            }
        };
        self.stack[pos].targets[pick.0][pick.1] = m;
        self.trx.retargeting += 1;
        self.note_targets(item.controller, item.source, item.ctx.serial, item.card.is_some(), &[vec![m]]);
        self.trx.retargeting -= 1;
    }

    /// 给咒语逐个目标位换目标（目标数不变）。
    fn change_targets_step(&mut self, spells: &[ObjectId], chooser: PlayerId, spec: &TargetChange, effect: &StackItem, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        let mut answer = answer;
        loop {
            let (spell_i, slot_i) = (self.progress / 64, self.progress % 64);
            let Some(&spell) = spells.get(spell_i) else { return Ok(NodeResult::Done) };
            let Some(pos) = self.stack_pos(spell) else {
                self.progress = (spell_i + 1) * 64;
                continue;
            };
            let item = self.stack[pos].clone();
            let Some(slot) = item.ability.as_ref().and_then(|a| a.slots.get(slot_i)).cloned() else {
                self.progress = (spell_i + 1) * 64;
                continue;
            };
            let old = item.targets.get(slot_i).cloned().unwrap_or_default();
            // 前面的目标位刚换好的也算数（堆叠上那一项逐位更新）
            let mut options = {
                let _aiming = self.targeting_guard(&item);
                match item.ability.as_ref() {
                    Some(ab) => self.legal_targets_after(ab, slot_i, item.source, item.controller, Some(item.x), &item.targets),
                    None => self.legal_targets(&slot, item.source, item.controller),
                }
            };
            if let Some(v) = &spec.restrict {
                options.retain(|t| !old.contains(t) && self.target_matches(v, *t, effect.source, effect.controller));
            }
            let n = old.len().min(options.len());
            if n == 0 {
                // 没有能换成的：保持原样
                self.progress += 1;
                continue;
            }
            let pick = match answer.take() {
                Some(Action::PickTargets { targets }) => {
                    if targets.len() != n || targets.iter().any(|t| !options.contains(t)) {
                        return Err(EngineError::Illegal("新目标选得不对".into()));
                    }
                    targets
                }
                Some(a) => return Err(EngineError::Illegal(format!("要选新目标，不能 {a:?}"))),
                None if spec.random => {
                    let mut o = options.clone();
                    self.rng.shuffle(&mut o);
                    o.truncate(n);
                    o
                }
                None if options.len() <= n => options,
                None => return Ok(NodeResult::Need(Decision::PickTargets { player: chooser, source: Some(spell), purpose: Purpose::NewTargets, options, min: n, max: n })),
            };
            // 能换成的比原来的少：换不了的那几个保持原样（115.7d），目标数不变，分好的分配（divisions 按位置）才对得上
            let mut pick = pick;
            for t in &old {
                if pick.len() >= old.len() {
                    break;
                }
                if !pick.contains(t) {
                    pick.push(*t);
                }
            }
            if let Some(ts) = self.stack[pos].targets.get_mut(slot_i) {
                *ts = pick.clone();
            }
            let fresh: Vec<Target> = pick.into_iter().filter(|t| !old.contains(t)).collect();
            if !fresh.is_empty() {
                self.trx.retargeting += 1;
                self.trx.random += spec.random as u32;
                self.note_targets(item.controller, item.source, item.ctx.serial, item.card.is_some(), &[fresh]);
                self.trx.random -= spec.random as u32;
                self.trx.retargeting -= 1;
            }
            self.progress += 1;
        }
    }
}
