//! 复制（707）：可复制值就是对象当前的定义（已套过它自己身上的复制效果与「除了……以外」），
//! 不含其他持续效果、指示物与状态。复制效果在第 1 层起作用，复制时就把值定下来（707.2）。

use std::sync::Arc;

use crate::card::{CardDef, CardType, Supertype};
use crate::decision::{Action, Decision, EngineError, Purpose};
use crate::ids::{ObjectId, PlayerId};
use crate::resolve::NodeResult;
use crate::state::{Game, StackItem, Target, Zone};

use crate::effects::objects::state::CopyFx;
use crate::effects::objects::{CopyMods, CopySpellSpec, ObjEffect, Retarget};

impl CopyMods {
    pub fn apply(&self, def: &CardDef) -> CardDef {
        let mut d = def.clone();
        if let Some(n) = &self.new_name {
            d.name = n.clone();
        }
        if self.remove_card_types {
            d.types.types.clear();
        }
        if self.remove_subtypes {
            d.types.subtypes.clear();
        }
        for t in &self.add_types {
            if !d.types.types.contains(t) {
                d.types.types.push(*t);
            }
        }
        for s in &self.add_supertypes {
            if !d.types.supertypes.contains(s) {
                d.types.supertypes.push(*s);
            }
        }
        if let Some(list) = &self.set_creature_types {
            d.types.subtypes.retain(|s| !crate::filter::valid::is_creature_type(s));
            d.types.subtypes.extend(list.iter().cloned());
        }
        // 先去后加：「改为黑色的死灵」去掉原来的生物类别，再加上死灵
        if self.remove_creature_types {
            d.types.subtypes.retain(|s| !crate::filter::valid::is_creature_type(s));
        }
        for s in &self.add_subtypes {
            if !d.types.has_subtype(s) {
                d.types.subtypes.push(s.clone());
            }
        }
        if self.non_legendary {
            d.types.supertypes.retain(|s| *s != Supertype::Legendary);
        }
        if self.power.is_some() || self.toughness.is_some() {
            let (p, t) = d.pt.unwrap_or((0, 0));
            d.pt = Some((self.power.unwrap_or(p), self.toughness.unwrap_or(t)));
        } else if d.pt.is_none() && d.types.has(CardType::Creature) {
            // 变成生物却没有攻防的（加了生物类别）按 0/0
            d.pt = Some((0, 0));
        }
        d.keywords.extend(self.add_keywords.iter().cloned());
        for k in &self.add_keywords_if_new {
            if !d.keywords.iter().any(|x| x.same_kind(k)) {
                d.keywords.push(k.clone());
            }
        }
        if let Some(c) = &self.set_colors {
            d.colors = c.clone();
        }
        d.triggers.extend(self.add_triggers.iter().cloned());
        d.statics.extend(self.add_statics.iter().cloned());
        d.activated.extend(self.add_activated.iter().cloned());
        d.mana_abilities.extend(self.add_mana.iter().cloned());
        for c in &self.add_colors {
            if !d.colors.contains(c) {
                d.colors.push(*c);
            }
        }
        d.keywords.retain(|k| !self.remove_keywords.contains(k));
        if self.loyalty.is_some() {
            d.loyalty = self.loyalty;
        }
        if self.remove_cost {
            d.mana_cost = crate::mana::ManaCost::default();
        }
        if self.drop_this {
            d.triggers.retain(|t| !drops_this(&t.ability));
            // 「进场时，每位对手可以……没有此异能的复制品」写成进场替代的也算
            d.replacements.retain(|r| !matches!(&r.action, crate::card::replacement::ReplAction::Updated(a) if drops_this(a)));
        }
        d
    }

    pub fn is_empty(&self) -> bool {
        *self == CopyMods::default()
    }
}

impl Game {
    /// 攻防写成变量的：按这一项算出来定下（复制时就定，707.9b）。
    pub(crate) fn concrete_copy_mods(&self, mods: &CopyMods, item: &StackItem) -> CopyMods {
        let mut m = mods.clone();
        if let Some(a) = m.power_of.take() {
            m.power = Some(self.amount(&a, item));
        }
        if let Some(a) = m.toughness_of.take() {
            m.toughness = Some(self.amount(&a, item));
        }
        m
    }
}

impl Game {
    /// 对象的可复制值（707.2）：它当前的定义。
    pub(crate) fn copiable(&self, id: ObjectId, mods: &CopyMods) -> Arc<CardDef> {
        // 文字改变（第 3 层：交换文字栏、改写颜色词……）不是可复制值（707.2）：取套文字改变之前的那份
        let def = self.text_base(id);
        if mods.is_empty() {
            def
        } else {
            Arc::new(mods.apply(&def))
        }
    }

    /// `target` 成为 `def` 的复制品（第 1 层），马上换上定义，好让进场时的触发、替代看到复制后的样子。
    /// `looks`：被复制的那张牌的名字（[`Game::look_of`]），界面按它画。
    pub(crate) fn become_copy(&mut self, target: ObjectId, def: Arc<CardDef>, looks: String, until: Vec<crate::duration::Until>) {
        let timestamp = self.next_timestamp();
        let cur = self.obj(target).def.clone();
        // 复制房间：门锁着还是开着不是可复制值（709.5），按这个永久物自己开着的门算：
        // 变幻林地变成坟场里的房间，两扇门都锁着，之后照样付费开门
        let room = crate::faces::room_shell(&def);
        let def = match &room {
            Some(shell) => crate::faces::room_with_doors(shell, self.obj(target).form.unlocked),
            None => def,
        };
        self.fx.printed.entry(target).or_insert(cur);
        self.obj_mut(target).def = def.clone();
        self.fx.copies.push(CopyFx { source: self.resolving_source(), timestamp, target, def, looks, until, token_card: None, room });
    }

    /// 刚成为 `original` 的复制品：被复制的是衍生物（或本身是复制了衍生物的复制品）就记下那个衍生物的定义，界面按它画卡图。
    pub(crate) fn note_copied_token(&mut self, target: ObjectId, original: ObjectId) {
        let card = if self.obj(original).token { Some(self.obj(original).card.clone()) } else { self.copy_token_card(original).cloned() };
        if let Some(c) = self.fx.copies.iter_mut().rev().find(|c| c.target == target) {
            c.token_card = card;
        }
    }

    /// 这个永久物此刻是衍生物的复制品时，那个衍生物本来的定义（瓯柯变成 DIY 衍生物的复制品：卡图照那个衍生物的找）。只给界面画牌用。
    pub fn copy_token_card(&self, id: ObjectId) -> Option<&Arc<CardDef>> {
        let o = self.obj(id);
        if o.zone != Zone::Battlefield || o.form.face_down {
            return None;
        }
        self.fx.copies.iter().filter(|c| c.target == id).max_by_key(|c| c.timestamp)?.token_card.as_ref()
    }

    /// 这个复制品照着哪张牌的样子，而名字又不是那张牌的（冒名客逆岛、千面拉札夫：「但名称仍是……」）。
    /// 名字跟着被复制的牌走的普通复制品、不是复制品的、面朝下的都是 `None`。只给界面画牌用，不参与规则。
    pub fn copy_look(&self, id: ObjectId) -> Option<&str> {
        let o = self.obj(id);
        if o.zone != Zone::Battlefield || o.form.face_down {
            return None;
        }
        let latest = self.fx.copies.iter().filter(|c| c.target == id).max_by_key(|c| c.timestamp).map(|c| c.looks.as_str());
        let look = latest.or_else(|| self.kw.token_look.get(&id).map(String::as_str))?;
        (look != o.def.name).then_some(look)
    }

    /// 这个永久物此刻是别的牌的复制品时，它本来那张牌（被复制效果盖住的牌面：机械神肖像、仿生妖……）。
    /// 不是复制品、面朝下的、衍生复制品（没有本体）都是 `None`。只给界面说明「它其实是哪张牌」用，不参与规则。
    pub fn copy_base(&self, id: ObjectId) -> Option<&Arc<CardDef>> {
        let o = self.obj(id);
        if o.zone != Zone::Battlefield || o.form.face_down || !self.fx.copies.iter().any(|c| c.target == id) {
            return None;
        }
        self.fx.printed.get(&id)
    }

    /// 复制 `id` 的东西照着谁的样子：它自己就是改了名的复制品时，一路传下去（复制逆岛变的亚龙，画的还是亚龙）。
    pub(crate) fn look_of(&self, id: ObjectId) -> String {
        self.copy_look(id).map(String::from).unwrap_or_else(|| self.obj(id).def.name.clone())
    }

    /// 永久物咒语结算、以复制品进场之前：问复制谁（614.12，进场替代在进场前定下选择）。
    pub(crate) fn clone_entry_choice(&mut self, item: &StackItem, answer: Option<Action>) -> Result<Option<Decision>, EngineError> {
        let Some(card) = item.card else { return Ok(None) };
        if self.fx.entry_choice.is_some_and(|(c, _)| c == card) {
            return Ok(None);
        }
        let def = self.obj(card).def.clone();
        if !def.types.is_permanent() {
            return Ok(None);
        }
        let Some((valid, zone, optional)) = entry_clone_of(&def) else { return Ok(None) };
        // 它在战场上会失去异能（谦卑下的克隆、血月下的维苏瓦）：复制这条进场替代没等生效就没了，不用问
        if self.entry_abilities_lost(card, None) {
            return Ok(None);
        }
        let options = self.copy_candidates(&valid, zone, card, item.controller);
        let chosen = match answer {
            Some(Action::PickCards { cards }) => cards.first().copied(),
            Some(a) => return Err(EngineError::Illegal(format!("要选复制谁，不能 {a:?}"))),
            None if options.is_empty() => None,
            None => {
                let min = if optional { 0 } else { 1 };
                return Ok(Some(Decision::PickCards { player: item.controller, source: Some(card), purpose: Purpose::CopyChoice, options, min, max: 1 }));
            }
        };
        self.fx.entry_choice = Some((card, chosen));
        Ok(None)
    }

    pub(crate) fn copy_candidates(&self, valid: &crate::card::ValidExpr, zone: Zone, source: ObjectId, you: PlayerId) -> Vec<ObjectId> {
        let pool: Vec<ObjectId> = match zone {
            Zone::Graveyard => self.players.iter().flat_map(|p| p.graveyard.iter().copied()).collect(),
            Zone::Exile => self.players.iter().flat_map(|p| p.exile.iter().copied()).collect(),
            _ => self.battlefield.clone(),
        };
        pool.into_iter().filter(|&id| self.card_matches(valid, id, source, you)).collect()
    }

    /// 进场复制在替代里执行：施放进场的用进场前选好的；别的方式进场（复活、闪烁、衍生物）当场问（事件中途提问，614.12），
    /// 要停下来问时先按「不复制」（必须复制的取第一个候选）往下走。
    pub(crate) fn entry_copy_target(&mut self, entering: ObjectId, valid: &crate::card::ValidExpr, zone: Zone, optional: bool) -> Option<ObjectId> {
        let asked = self.fx.entry_choice.take().filter(|(card, _)| self.obj(*card).moved_to == Some(entering));
        if let Some((_, chosen)) = asked {
            return chosen.filter(|&c| self.obj(c).zone != Zone::Gone);
        }
        let you = self.obj(entering).controller;
        // 同时进场的那几张这时还不在战场上，不能选
        let options: Vec<ObjectId> = self.copy_candidates(valid, zone, entering, you).into_iter().filter(|&c| c != entering && !self.tail.entry_peers.contains(&c)).collect();
        if options.is_empty() {
            return None;
        }
        let d = Decision::PickCards { player: you, source: Some(entering), purpose: Purpose::CopyChoice, options: options.clone(), min: usize::from(!optional), max: 1 };
        match self.mid_ask(d) {
            Some(Action::PickCards { cards }) => cards.first().copied().filter(|c| options.contains(c)).or(if optional { None } else { options.first().copied() }),
            _ if optional => None,
            _ => options.first().copied(),
        }
    }

    /// 复制堆叠上的咒语（707.10）：复制品不是施放的，结算后消失；可以选新目标。
    /// 这个咒语那一项：在堆叠上的，或者正在结算的那一项（「复制这个咒语」，Chain of Smog 结算时让目标牌手复制它自己）。
    pub(crate) fn spell_item(&self, spell: ObjectId) -> Option<StackItem> {
        if let Some(p) = self.stack_pos(spell) {
            return Some(self.stack[p].clone());
        }
        self.resolving.as_ref().map(|r| &r.item).filter(|it| it.card == Some(spell)).cloned()
    }

    /// 要复制的那个咒语：不在堆叠上了（被反击、被弹回手）就按它离开堆叠那一刻的样子（608.2h）。
    /// 喀勒克的裁定「抛赢时咒语已不在堆叠，复制品照样产生」，风暴、伤亡这些「施放时复制」同理。
    /// 以咒语为目标的复制不走这条：目标离开堆叠就是不合法目标（608.2b），见 exec.rs。
    pub(crate) fn spell_item_or_lki(&self, spell: ObjectId) -> Option<StackItem> {
        self.spell_item(spell).or_else(|| self.mem.spell_lki.iter().rev().chain(self.mem.dice_causes.iter().rev()).find(|(c, _)| *c == spell).map(|(_, s)| s.clone()))
    }

    /// 看「它指定了什么为目标」用的那一项：在堆叠上的取现在的，离开了的取离开前的。
    pub(crate) fn targeting_item(&self, id: ObjectId) -> Option<&StackItem> {
        let was = |c: ObjectId| c == id || self.obj(c).moved_to == Some(id);
        self.stack_pos(id).map(|i| &self.stack[i]).or_else(|| self.mem.spell_lki.iter().rev().find(|(c, _)| was(*c)).map(|(_, s)| s))
    }

    pub(crate) fn copy_spell(&mut self, original: ObjectId, controller: PlayerId, targets: Option<Vec<Vec<Target>>>, mods: &CopyMods) -> Option<ObjectId> {
        // 堆叠上的异能（替身）：复制那一项（crate::filter::stack）；自己说了不能被复制的不复制
        if self.is_stack_ability(original) {
            let uncopiable = self.stack_pos(original).and_then(|p| self.stack[p].ability.clone()).is_some_and(|ab| {
                ab.nodes.iter().any(|n| matches!(&n.effect, crate::card::Effect::Obj(e) if matches!(e.as_ref(), ObjEffect::CopySpell { spec, .. } if spec.uncopiable)))
            });
            if !uncopiable {
                self.copy_stack_ability(original, controller, targets);
            }
            return None;
        }
        // 让人掷骰的那条异能（已经结算完）：照留下的那一份再放一条上堆叠（[`Game::note_dice_cause`]）
        if let Some(item) = self.mem.dice_causes.iter().find(|(c, s)| *c == original && s.card.is_none()).map(|(_, s)| s.clone()) {
            self.push_ability_copy(item, controller, targets);
            return None;
        }
        // 「这个咒语不能被复制」（crate::statics）
        if self.stx_cant_be_copied(original) {
            return None;
        }
        let item = self.spell_item_or_lki(original)?;
        let def = self.copiable(original, mods);
        let id = self.create_card(self.obj(original).owner, def, Zone::Stack);
        {
            let o = self.obj_mut(id);
            o.token = true;
            o.controller = controller;
            o.x = item.x;
            o.kicked = item.kicked;
        }
        // 707.10：施放时选的替代费用也照抄，超载咒语的复制品照样超载（「目标」换成「每个」）、呼魂的照样呼魂。
        // 「别的效果允许从这个区施放」只是施放许可、不是费用，不抄
        let alt = self.obj(original).ext.alt.filter(|a| *a != crate::decision::AltCast::Permitted);
        self.obj_mut(id).ext.alt = alt;
        // 707.10：付过的附加费用同样照抄，加码、协力、子嗣、多重增幅的次数、赠礼许给了谁、用生命付的菲瑞克西亚符号。
        // （恳求魔镜加码又付催命：复制品也算加码过。）花掉的法术力不抄：没有为复制品花过法术力，日光、递增按 0 算
        let (kw_paid, optional_paid, times, gift_to, phyrexian_life) = {
            let e = &self.obj(original).ext;
            (e.kw_paid, e.optional_paid, e.times, e.gift_to, e.phyrexian_life)
        };
        let e = &mut self.obj_mut(id).ext;
        e.kw_paid = kw_paid;
        e.optional_paid = optional_paid;
        e.times = times;
        e.gift_to = gift_to;
        e.phyrexian_life = phyrexian_life;
        // 707.10：复制品照抄施放时付的费用，「被牺牲的生物的力量」（甩击）、弃掉的牌，都按原咒语付费用时用的那些
        if let Some((sac, dis)) = self.memory(original).map(|m| (m.paid_sacrificed.clone(), m.paid_discarded.clone())) {
            if !sac.is_empty() || !dis.is_empty() {
                let m = self.memory_mut(id);
                m.paid_sacrificed = sac;
                m.paid_discarded = dis;
            }
        }
        // 复制品是堆叠上另一个咒语：自己的序号（结界守护反击的是它、不是原咒语）
        let serial = self.next_timestamp();
        self.obj_mut(id).ext.stack_serial = serial;
        let targets = targets.unwrap_or_else(|| item.targets.clone());
        self.stack.push(StackItem { card: Some(id), source: id, controller, targets: targets.clone(), ctx: crate::state::TriggerCtx { serial, ..item.ctx.clone() }, ..item });
        self.emit(crate::events::Event::SpellCopied { player: controller, card: id });
        // 复制品不是施放的，但它的目标照样「成为咒语的目标」（目标没换也算）
        self.note_targets(controller, id, serial, true, &targets);
        Some(id)
    }

    /// 把效果记住的咒语那张牌（现在在放逐区）照原来的选择放回堆叠（不是施放）：目标、X、模式都照旧，由 `controller` 操控。
    pub(crate) fn put_remembered_spell(&mut self, item: &StackItem, controller: PlayerId) {
        let Some(snap) = self.mem.remembered_spells.get(&item.source).cloned() else { return };
        let Some(mut card) = snap.card else { return };
        while let Some(n) = self.obj(card).moved_to {
            card = n;
        }
        if self.obj(card).zone != Zone::Exile {
            return;
        }
        let name = self.obj(card).def.name.clone();
        let on_stack = self.move_card_raw(card, Zone::Stack);
        let serial = self.next_timestamp();
        {
            let o = self.obj_mut(on_stack);
            o.controller = controller;
            o.x = snap.x;
            o.kicked = snap.kicked;
            o.ext.stack_serial = serial;
        }
        self.stack.push(StackItem { card: Some(on_stack), source: on_stack, controller, ctx: crate::state::TriggerCtx { serial, ..snap.ctx.clone() }, optional: false, ..snap });
        self.emit(crate::events::Event::ZoneChanged { from: card, to: on_stack, card: name, from_zone: Zone::Exile, to_zone: Zone::Stack });
        self.refresh();
    }

    /// 复制咒语时逐个目标位问新目标（707.10c：目标数不变，可以换成别的合法目标）。
    /// 问完了返回 Done，问题交出去返回 Need。
    pub(crate) fn copy_spell_step(&mut self, spells: &[ObjectId], times: usize, controller: PlayerId, new_targets: bool, mods: &CopyMods, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        let mut answer = answer;
        self.fx.scratch.copies_left = None;
        loop {
            let copy_i = self.progress / 64;
            let slot_i = self.progress % 64;
            let Some(&spell) = spells.get(copy_i / times.max(1)) else { return Ok(NodeResult::Done) };
            let Some(item) = self.spell_item_or_lki(spell) else {
                self.progress = (copy_i + 1) * 64;
                continue;
            };
            let slots = item.ability.as_ref().map(|a| a.slots.clone()).unwrap_or_default();
            if !new_targets || slot_i >= slots.len() {
                let targets = if new_targets { Some(std::mem::take(&mut self.fx.scratch.targets)) } else { None };
                self.copy_spell(spell, controller, targets, mods);
                self.progress = (copy_i + 1) * 64;
                continue;
            }
            let slot = &slots[slot_i];
            let old = item.targets.get(slot_i).cloned().unwrap_or_default();
            let options = {
                let _aiming = self.targeting_guard(&item);
                match item.ability.as_ref() {
                    Some(ab) => self.legal_targets_after(ab, slot_i, item.source, controller, Some(item.x), &self.fx.scratch.targets),
                    None => self.legal_targets(slot, item.source, controller),
                }
            };
            let n = old.len().min(options.len());
            let pick = match answer.take() {
                Some(Action::PickTargets { targets }) => targets,
                Some(a) => return Err(EngineError::Illegal(format!("要选新目标，不能 {a:?}"))),
                // 原咒语这一位一个目标都没选（超载、「至多 N 个」选了零个）：复制品也是零个，不用问
                None if n == 0 => Vec::new(),
                None if options.len() <= n => options.clone(),
                None => {
                    if slots.len() == 1 && n == 1 {
                        self.fx.scratch.copies_left = Some((spell, times - copy_i % times));
                    }
                    return Ok(NodeResult::Need(Decision::PickTargets { player: controller, source: Some(spell), purpose: Purpose::NewTargets, options, min: n, max: n }));
                }
            };
            self.fx.scratch.targets.push(pick);
            self.progress += 1;
        }
    }

    /// 正在问的是「给这个咒语的复制品选新目标」、而且同一个咒语后面还有复制品要问同样的一问：连这一份在内还剩几份。
    /// 界面据此把剩下的合成一问（风暴数一百，不必点一百次）；引擎照旧一份一份收回答。
    pub fn copy_targets_left(&self, d: &Decision) -> Option<usize> {
        let Decision::PickTargets { purpose: Purpose::NewTargets, source: Some(spell), min: 1, max: 1, .. } = d else { return None };
        self.fx.scratch.copies_left.filter(|(s, _)| s == spell).map(|(_, n)| n)
    }

    /// 这个咒语（或异能的来源）本身就是「复制目标咒语」。AI 据此不让复制品再指向同类：
    /// 怒火风暴的复制品指着怒火风暴，结算又多一个同样的，永远复制不完。
    pub fn copies_a_spell(&self, id: ObjectId) -> bool {
        self.obj(id).def.spell.as_ref().is_some_and(|ab| ab.nodes.iter().any(|n| matches!(&n.effect, crate::card::Effect::Obj(e) if matches!(e.as_ref(), ObjEffect::CopySpell { .. }))))
    }

    /// 复制品的目标由效果定（咒语只有一个目标）：能指定的其余每一个各一份、从中选一个、或点名的那个。
    pub(crate) fn copy_spell_retarget(&mut self, spells: &[ObjectId], controller: PlayerId, spec: &CopySpellSpec, item: &StackItem, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        let Some(rt) = &spec.retarget else { return Ok(NodeResult::Done) };
        for &spell in spells {
            let Some(orig) = self.stack_pos(spell).map(|p| self.stack[p].clone()).or_else(|| self.spell_item_or_lki(spell)) else { continue };
            let slots = orig.ability.as_ref().map(|a| a.slots.clone()).unwrap_or_default();
            // 唯一的那个目标所在的目标位
            let Some(si) = orig.targets.iter().position(|t| t.len() == 1) else { continue };
            let old = orig.targets[si][0];
            let with = |t: Target| {
                let mut ts = orig.targets.clone();
                ts[si] = vec![t];
                ts
            };
            let picks: Vec<Target> = match rt {
                // 点名的每一个各复制一份（Feather 选的那几个生物）：复制品照样要能合法指定它
                Retarget::Defined(w) => {
                    let legal = slots.get(si).map(|s| self.legal_targets(s, orig.source, controller)).unwrap_or_default();
                    self.who(w, item).into_iter().filter(|t| legal.contains(t)).collect()
                }
                // 每位点名的牌手各一份：从「他，或他操控的永久物」里挑一个当目标
                Retarget::PerPlayer(w) => {
                    let legal = slots.get(si).map(|s| self.legal_targets(s, orig.source, controller)).unwrap_or_default();
                    let players: Vec<PlayerId> = self.who(w, item).into_iter().filter_map(|t| if let Target::Player(p) = t { Some(p) } else { None }).collect();
                    let mut answer = answer.clone();
                    let mut chosen = Vec::new();
                    for (i, p) in players.iter().enumerate() {
                        let cands: Vec<Target> = legal
                            .iter()
                            .copied()
                            .filter(|&t| match t {
                                Target::Player(q) => q == *p,
                                Target::Object(o) => self.obj(o).controller == *p,
                            })
                            .collect();
                        let pick = match cands.len() {
                            0 => continue,
                            1 => cands[0],
                            _ if i < self.progress => self.fx.scratch.targets.get(i).and_then(|v| v.first().copied()).unwrap_or(cands[0]),
                            _ => match answer.take() {
                                Some(Action::PickTargets { targets }) if targets.len() == 1 && cands.contains(&targets[0]) => {
                                    self.fx.scratch.targets.push(targets.clone());
                                    self.progress = i + 1;
                                    targets[0]
                                }
                                Some(a) => return Err(EngineError::Illegal(format!("要选复制品的目标，不能 {a:?}"))),
                                None => return Ok(NodeResult::Need(Decision::PickTargets { player: controller, source: Some(item.source), purpose: Purpose::NewTargets, options: cands, min: 1, max: 1 })),
                            },
                        };
                        chosen.push(pick);
                    }
                    self.progress = 0;
                    self.fx.scratch = Default::default();
                    chosen
                }
                Retarget::ForEach { valid, choose_one } => {
                    let legal = slots.get(si).map(|s| self.legal_targets(s, orig.source, controller)).unwrap_or_default();
                    let cands: Vec<Target> = legal
                        .into_iter()
                        .filter(|&t| t != old)
                        .filter(|&t| match t {
                            Target::Object(o) => self.card_matches(valid, o, item.source, item.controller),
                            Target::Player(p) => self.player_matches_from(valid, p, item.controller, Some(item.source)),
                        })
                        .collect();
                    if !*choose_one || cands.len() <= 1 {
                        cands
                    } else {
                        let objs: Vec<ObjectId> = cands.iter().filter_map(|t| if let Target::Object(o) = t { Some(*o) } else { None }).collect();
                        match &answer {
                            Some(Action::PickCards { cards }) => cards.iter().take(1).map(|&c| Target::Object(c)).collect(),
                            Some(a) => return Err(EngineError::Illegal(format!("要选复制品的目标，不能 {a:?}"))),
                            None => return Ok(NodeResult::Need(Decision::PickCards { player: controller, source: Some(item.source), purpose: Purpose::NewTargets, options: objs, min: 1, max: 1 })),
                        }
                    }
                }
            };
            for t in picks {
                self.copy_spell(spell, controller, Some(with(t)), &spec.mods);
            }
        }
        Ok(NodeResult::Done)
    }

    pub(crate) fn exec_copy_permanent(&mut self, e: &ObjEffect, item: &StackItem, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        let ObjEffect::CopyPermanent { who, choose, num, mods, controller, tapped, attacking, at_eot, pump_keywords, pump_until, counters, token_remembers, at_eot_if, chooser, distinct_names, by_map } = e else { unreachable!() };
        let originals: Vec<ObjectId> = match (who, choose) {
            (Some(w), None) => {
                let mut got = self.who_objects(w, item);
                // 608.2h：同一次结算里前面的步骤把目标换了区（例如完化智者多美代 -X 先从坟场放逐目标，
                // 再 CopyPermanent 派出它的复制品衍生物），目标虽已离开原区但仍可按最后已知信息复制。
                if got.is_empty() {
                    if let crate::card::Who::Slot(i) = w {
                        if let Some(lki) = self
                            .resolving
                            .as_ref()
                            .filter(|r| r.item.source == item.source && r.item.ctx.serial == item.ctx.serial)
                            .and_then(|r| r.lki_targets.as_ref())
                            .and_then(|v| v.get(*i))
                        {
                            got = lki.iter().filter_map(|t| if let Target::Object(o) = *t { Some(o) } else { None }).collect();
                        }
                    }
                }
                got
            }
            (w, Some(valid)) => {
                // 有点名时只从点名的里选
                let options: Vec<ObjectId> = match w {
                    Some(w) => self.who_objects(w, item).into_iter().filter(|&o| self.obj(o).zone != Zone::Gone && self.card_matches(valid, o, item.source, item.controller)).collect(),
                    None => self.copy_candidates(valid, Zone::Battlefield, item.source, item.controller),
                };
                let picker = match chooser {
                    Some(c) => match self.one_player(c, item) {
                        Some(p) => p,
                        None => return Ok(NodeResult::Done),
                    },
                    None => item.controller,
                };
                match answer {
                    // 名字各不相同：同名的只取第一个
                    Some(Action::PickCards { cards }) if *distinct_names => {
                        let mut seen: Vec<String> = Vec::new();
                        cards.into_iter().filter(|&c| {
                            let n = self.chars(c).name.clone();
                            let fresh = !seen.contains(&n);
                            seen.push(n);
                            fresh
                        }).collect()
                    }
                    Some(Action::PickCards { cards }) => cards,
                    Some(a) => return Err(EngineError::Illegal(format!("要选复制谁，不能 {a:?}"))),
                    None if options.is_empty() => options,
                    None if *distinct_names => {
                        let max = options.len();
                        return Ok(NodeResult::Need(Decision::PickCards { player: picker, source: Some(item.source), purpose: Purpose::CopyChoice, options, min: 0, max }));
                    }
                    None if options.len() <= 1 => options,
                    None => return Ok(NodeResult::Need(Decision::PickCards { player: picker, source: Some(item.source), purpose: Purpose::CopyChoice, options, min: 1, max: 1 })),
                }
            }
            (None, None) => vec![],
        };
        // 各牌手复制自己选定的牌（ChosenMap）：（谁，复制哪张）按回合顺序配好，各自操控自己的那份
        let map_pairs: Option<Vec<(PlayerId, ObjectId)>> = by_map.map(|idx| {
            let map = self.memory(item.source).map(|m| m.chosen_map.clone()).unwrap_or_default();
            let mut out = Vec::new();
            for p in self.alive() {
                for (i, &o) in map.get(&p).into_iter().flatten().enumerate() {
                    if idx.map_or(true, |k| k == i) {
                        out.push((p, o));
                    }
                }
            }
            out
        });
        // 「每位对手各派出一个复制品」：点名了几位牌手就各做一份（派对化身），不是只给头一位
        let owners: Vec<PlayerId> = match controller {
            Some(w) => {
                let mut ps = Vec::new();
                for t in self.who(w, item) {
                    let p = match t {
                        Target::Player(p) => p,
                        Target::Object(o) => self.obj(o).controller,
                    };
                    if !ps.contains(&p) {
                        ps.push(p);
                    }
                }
                ps
            }
            None => vec![item.controller],
        };
        if owners.is_empty() {
            return Ok(NodeResult::Done);
        }
        let n = self.amount(num, item).max(0);
        let mut made = Vec::new();
        let mut made_by: Vec<(PlayerId, ObjectId)> = Vec::new();
        let batch = self.begin_token_batch();
        let pairs: Vec<(ObjectId, PlayerId)> = match &map_pairs {
            Some(v) => v.iter().map(|&(p, o)| (o, p)).collect(),
            None => originals.iter().flat_map(|&o| owners.iter().map(move |&p| (o, p))).collect(),
        };
        for (orig, owner) in pairs {
            // 堆叠上的永久物咒语可以做衍生物复制品（「派出一个衍生物，此衍生物为该生物咒语的复制品」）；瞬间法术不行
            if self.obj(orig).zone == Zone::Stack && !self.chars(orig).types.is_permanent() {
                continue;
            }
            let def = self.copiable(orig, &self.concrete_copy_mods(mods, item));
            let looks = self.look_of(orig);
            {
                for _ in 0..self.token_count(owner, &def, n) {
                    // 另外带着进场的指示物：和进场带指示物一样直接放上
                    let Some(t) = self.create_token_copy(owner, def.clone(), *tapped, item.source) else { break };
                    if looks != def.name {
                        self.kw.token_look.insert(t, looks.clone());
                    }
                    if let Some((k, a)) = counters {
                        let n = self.amount(a, item);
                        self.add_counters(t, k.clone(), n);
                    }
                    made.push(t);
                    made_by.push((owner, t));
                }
            }
        }
        self.end_token_batch(batch);
        if made.is_empty() {
            return Ok(NodeResult::Done);
        }
        // 灵气的衍生复制品不是施放进场：由它的操控者选结附什么（303.4f）。不选的话状态动作马上把它送走
        //（赤牙砦摄政叶娜复制遭诅朝臣的倒霉鬼角色）
        let mut attached_any = false;
        for &t in &made {
            if self.is_on_battlefield(t) && self.obj(t).attached_to.is_none() && self.chars(t).types.has_subtype("Aura") {
                if let Some(v) = self.obj(t).def.enchant().cloned() {
                    self.aura_host_pick(t, &v);
                    attached_any = true;
                }
            }
        }
        if attached_any {
            self.refresh();
        }
        if !pump_keywords.is_empty() {
            let until = self.until_now(*pump_until, item.controller);
            self.add_timed(made.clone(), pump_keywords.iter().cloned().map(crate::card::Mod::AddKeyword).collect(), until);
        }
        if let Some(w) = token_remembers {
            let ts = self.who(w, item);
            for &t in &made {
                self.remember(t, ts.iter().copied());
            }
        }
        if let Some(crate::card::effects::variants::AttackAs::Defined(_)) = attacking {
            // 点名攻击谁（玛尔都破阵兵「攻击那位对手」：RepeatEach 里的 RememberedPlayer）
            let how = attacking.clone().unwrap();
            for &t in &made {
                self.tail_join_attack(t, &how, item);
            }
        } else if attacking.is_some() {
            // 进攻哪位防御者由衍生物的操控者自由选（508.4：对手、对手操控的鹏洛客、对手守护的战役；只剩一个不问）
            for &owner in &owners {
                let defender = if self.combat.is_some() && self.active == owner { self.mid_pick_defender(owner, Some(item.source)) } else { None };
                let owner_active = self.active == owner;
                if let (Some(c), Some(def)) = (self.combat.as_mut(), defender) {
                    if owner_active {
                        for &(_, t) in made_by.iter().filter(|(o, _)| *o == owner) {
                            c.attackers.push((t, def));
                        }
                    }
                }
            }
        }
        if let Some(action) = at_eot {
            let late = self.step >= crate::state::Step::End;
            for &t in &made {
                let cond = at_eot_if.clone().map(|a| (item.source, item.controller, a));
                self.fx.at_eot.push(crate::effects::objects::state::EotAction { source: self.resolving_source(), card: t, action: *action, turn: self.turn, late, cond });
            }
        }
        Ok(NodeResult::Done)
    }
}

/// 这条异能里有没有「复制品没有这条异能」的复制效果。
fn drops_this(ab: &crate::card::Ability) -> bool {
    nodes_drop_this(&ab.nodes)
}

/// 同上，连「对每个……重复」的身体里的也看（Reflect：对每位对手，付了费就得到去掉这条触发的复制品）。
fn nodes_drop_this(nodes: &[crate::card::ability::Node]) -> bool {
    use crate::card::effects::flow::FlowEffect;
    nodes.iter().any(|n| match &n.effect {
        crate::card::Effect::Obj(e) => matches!(e.as_ref(), ObjEffect::CopyPermanent { mods, .. } if mods.drop_this),
        crate::card::Effect::Flow(f) => match f.as_ref() {
            FlowEffect::RepeatEach { body, .. } | FlowEffect::Iterate { body, .. } => nodes_drop_this(body),
            _ => false,
        },
        _ => false,
    })
}

/// 这张牌有没有「以……的复制品进场」：返回 (候选条件, 候选区, 可以不复制)。
fn entry_clone_of(def: &CardDef) -> Option<(crate::card::ValidExpr, Zone, bool)> {
    def.replacements.iter().find_map(|r| match &r.action {
        crate::card::ReplAction::Updated(ab) => ab.nodes.iter().find_map(|n| match &n.effect {
            crate::card::Effect::Obj(e) => match e.as_ref() {
                ObjEffect::Clone { on_entry: true, choose: Some((v, z)), entry_optional, .. } => Some((v.clone(), *z, *entry_optional)),
                _ => None,
            },
            _ => None,
        }),
        _ => None,
    })
}
