//! 堆叠上的异能也能当目标（「反击目标起动式或触发式异能」「复制目标异能」「改变目标咒语或异能的目标」）。
//!
//! 异能不是对象，但目标只能是对象或牌手：每条在堆叠上的异能配一个「替身」对象（在堆叠区，特征抄来源的名字、
//! 类别、颜色，没有任何异能），目标选它、筛选看它。替身随异能进出堆叠：刷新局面时补上新的、把离开的标成已换区。

use crate::card::slot::{StackKind, StackProp, StackWhat};
use crate::card::TargetSlot;
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, StackItem, Target, Zone};

impl Game {
    /// 堆叠上的异能与替身一一对上（刷新局面时调用）。
    pub(crate) fn sync_stack_objects(&mut self) {
        // 每次重算层都走一遍：按集合比，几百条触发排在堆叠上时不再是平方级
        let live: std::collections::BTreeSet<u64> = self.stack.iter().filter(|s| s.card.is_none()).map(|s| s.ctx.serial).collect();
        // 离开堆叠的异能：替身作废
        let gone: Vec<ObjectId> = self.cnt.stack_objs.iter().filter(|(s, _)| !live.contains(s)).map(|&(_, o)| o).collect();
        for o in gone {
            self.obj_mut(o).zone = Zone::Gone;
        }
        self.cnt.stack_objs.retain(|(s, _)| live.contains(s));
        if self.cnt.stack_objs.len() == live.len() {
            return;
        }
        let have: std::collections::BTreeSet<u64> = self.cnt.stack_objs.iter().map(|&(s, _)| s).collect();
        let missing: Vec<StackItem> = self.stack.iter().filter(|s| s.card.is_none() && !have.contains(&s.ctx.serial)).cloned().collect();
        for item in missing {
            let src = item.source;
            let mut def = (*self.obj(src).def).clone();
            let c = self.chars(src).clone();
            def.name = c.name;
            def.types = c.types;
            def.colors = c.colors;
            def.pt = None;
            def.keywords.clear();
            def.spell = None;
            def.activated.clear();
            def.mana_abilities.clear();
            def.triggers.clear();
            def.statics.clear();
            def.replacements.clear();
            def.tokens.clear();
            def.faces.clear();
            def.ext = Default::default();
            def.extra = Default::default();
            def.seat = Default::default();
            def.loyalty = None;
            def.defense = None;
            let id = self.create_card(self.obj(src).owner, std::sync::Arc::new(def), Zone::Stack);
            self.obj_mut(id).controller = item.controller;
            self.cnt.stack_objs.push((item.ctx.serial, id));
        }
    }

    /// 这个对象对应的堆叠位置：咒语的牌，或异能的替身。
    pub(crate) fn stack_pos(&self, id: ObjectId) -> Option<usize> {
        match self.cnt.stack_objs.iter().find(|&&(_, o)| o == id) {
            Some(&(serial, _)) => self.stack.iter().position(|s| s.card.is_none() && s.ctx.serial == serial),
            None => self.stack.iter().position(|s| s.card == Some(id)),
        }
    }

    /// 堆叠第 `i` 项被选作目标时用的对象：咒语是它的牌，异能是它的替身。界面点堆叠项选目标要拿这个对上合法目标，
    /// 不能拿来源那张牌（托诸记忆指自己的斐拉革触发）。
    pub fn stack_item_object(&self, i: usize) -> Option<ObjectId> {
        let s = self.stack.get(i)?;
        s.card.or_else(|| self.cnt.stack_objs.iter().find(|(x, _)| *x == s.ctx.serial).map(|&(_, o)| o))
    }

    /// 这个对象（咒语的牌或异能的替身）在堆叠第几项。
    pub fn stack_index_of(&self, id: ObjectId) -> Option<usize> {
        self.stack_pos(id)
    }

    /// 是堆叠上某条异能的替身。
    pub(crate) fn is_stack_ability(&self, id: ObjectId) -> bool {
        self.cnt.stack_objs.iter().any(|&(_, o)| o == id) && self.stack_pos(id).is_some()
    }

    /// 某目标位此刻在堆叠上的候选：咒语的牌，以及（允许时）异能的替身。
    pub(crate) fn stack_candidates(&self, slot: &TargetSlot, you: PlayerId, source: ObjectId) -> Vec<ObjectId> {
        let kinds = slot.count.as_ref().and_then(|c| c.stack.as_ref());
        let mut out: Vec<ObjectId> = Vec::new();
        for s in &self.stack {
            let id = match s.card {
                Some(c) => c,
                None if kinds.is_some() => match self.cnt.stack_objs.iter().find(|(x, _)| *x == s.ctx.serial) {
                    Some(&(_, o)) => o,
                    None => continue,
                },
                None => continue,
            };
            if kinds.map_or(true, |ks| ks.iter().any(|k| self.stack_kind_ok(k, s, id, you, source))) {
                out.push(id);
            }
        }
        out
    }

    /// 堆叠上符合这些种类的咒语（它的牌）与异能（它的替身），从顶往下。
    pub(crate) fn stack_objects_matching(&self, kinds: &[StackKind], you: PlayerId, source: ObjectId) -> Vec<ObjectId> {
        let mut out = Vec::new();
        for s in self.stack.iter().rev() {
            let id = match s.card {
                Some(c) => c,
                None => match self.cnt.stack_objs.iter().find(|(x, _)| *x == s.ctx.serial) {
                    Some(&(_, o)) => o,
                    None => continue,
                },
            };
            if kinds.iter().any(|k| self.stack_kind_ok(k, s, id, you, source)) {
                out.push(id);
            }
        }
        out
    }

    /// 选好的这个目标此刻还合不合目标位的「堆叠上的种类」要求。
    pub(crate) fn stack_target_ok(&self, slot: &TargetSlot, id: ObjectId, you: PlayerId, source: ObjectId) -> bool {
        let Some(pos) = self.stack_pos(id) else { return false };
        match slot.count.as_ref().and_then(|c| c.stack.as_ref()) {
            None => self.stack[pos].card.is_some(),
            Some(ks) => ks.iter().any(|k| self.stack_kind_ok(k, &self.stack[pos], id, you, source)),
        }
    }

    fn stack_kind_ok(&self, k: &StackKind, s: &StackItem, id: ObjectId, you: PlayerId, source: ObjectId) -> bool {
        let activated = self.cnt.activated_serials.contains(&s.ctx.serial);
        let kind_ok = match k.what {
            StackWhat::Spell => s.card.is_some(),
            StackWhat::Activated => s.card.is_none() && activated,
            StackWhat::Triggered => s.card.is_none() && !activated,
            StackWhat::Any => true,
            StackWhat::Ability => s.card.is_none(),
        };
        if !kind_ok {
            return false;
        }
        let mut ts: Vec<Target> = s.targets.iter().flatten().copied().collect();
        ts.sort();
        ts.dedup();
        k.props.iter().all(|p| match p {
            StackProp::YouCtrl => s.controller == you,
            StackProp::NotYouCtrl => s.controller != you,
            StackProp::SingleTarget => ts.len() == 1,
            StackProp::NumTargets(cmp, n) => cmp.test(ts.len() as i32, *n),
            StackProp::TargetingYou => ts.contains(&Target::Player(you)),
            StackProp::TargetingSelf => ts.contains(&Target::Object(source)),
            StackProp::Card(v) => self.card_matches(v, id, source, you),
            StackProp::Backup => s.card.is_none() && s.ability.as_ref().is_some_and(|a| self.obj(s.source).def.triggers.iter().any(|t| t.ext.backup && t.ability == **a)),
        })
    }

    /// 让什么成为目标的那一项（堆叠编号 `serial`）合不合「成为目标的来源」的要求（`ValidSource$ Spell.Aura`、`Ability.YouCtrl`……）。
    /// 筛选看来源那张牌（异能看它的来源）。
    pub(crate) fn targeting_item_is(&self, kinds: &[StackKind], serial: u64, you: PlayerId, source: ObjectId) -> bool {
        let Some(s) = self.stack.iter().find(|s| s.ctx.serial == serial) else { return false };
        let id = s.card.unwrap_or(s.source);
        kinds.iter().any(|k| self.stack_kind_ok(k, s, id, you, source))
    }

    /// 反击一条异能（替身指着的那条）。
    pub(crate) fn counter_stack_ability(&mut self, id: ObjectId) {
        if let Some(pos) = self.stack_pos(id) {
            if self.stack[pos].card.is_none() {
                let source = self.stack.remove(pos).source;
                self.emit(Event::AbilityCountered { source });
            }
        }
    }

    /// 复制一条堆叠上的异能（707.10）：同一个来源、同样的选择，由新的操控者操控；可以换目标。
    pub(crate) fn copy_stack_ability(&mut self, id: ObjectId, controller: PlayerId, targets: Option<Vec<Vec<Target>>>) {
        let Some(pos) = self.stack_pos(id) else { return };
        let item = self.stack[pos].clone();
        self.push_ability_copy(item, controller, targets);
    }

    /// 照这一份异能再放一条上堆叠。
    pub(crate) fn push_ability_copy(&mut self, mut item: StackItem, controller: PlayerId, targets: Option<Vec<Vec<Target>>>) {
        let activated = self.cnt.activated_serials.contains(&item.ctx.serial);
        let serial = self.next_timestamp();
        self.cnt_copy_activation(item.ctx.serial, serial);
        item.ctx.serial = serial;
        item.controller = controller;
        if let Some(t) = targets {
            item.targets = t;
        }
        if activated {
            self.cnt.activated_serials.push(serial);
        }
        let (source, targets) = (item.source, item.targets.clone());
        self.stack.push(item);
        self.emit(Event::AbilityCopied { player: controller, source, serial });
        // 复制品的目标照样「成为异能的目标」
        self.note_targets(controller, source, serial, false, &targets);
    }
}
