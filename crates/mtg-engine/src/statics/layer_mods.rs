//! 持续效果长尾的规则判断：层里的附加改动、关键字指示物、手牌上限、额外下地、看牌库顶。

use mtg_meter::HashMap;

use crate::card::effects::misc::{TailMod, TailStatic};
use crate::card::{CounterKind, Keyword, StaticDef};
use crate::ids::{ObjectId, PlayerId};
use crate::statics::layers::Characteristics;
#[allow(unused_imports)]
use crate::state::Target;
use crate::state::{Game, MAX_HAND_SIZE};

/// 关键字指示物（122.1b）的名字 → 关键字。
fn counter_keyword(k: &CounterKind) -> Option<Keyword> {
    k.keyword()
}

impl Game {
    /// 来源记下的第 i 个选定类别，换成「加这个类别」的改动；没选过就什么也不加。
    pub(crate) fn chosen_type_mod(&self, i: usize, src: ObjectId) -> Option<crate::card::Mod> {
        let t = self.memory(src).and_then(|m| m.chosen_types.get(i)).cloned()?;
        Some(match crate::memory::type_named(&t) {
            Some(ct) => crate::card::Mod::AddType(ct),
            None => crate::card::Mod::AddSubtype(t),
        })
    }

    pub(crate) fn apply_tail_mod(&self, t: &TailMod, c: &mut Characteristics, _src: Option<ObjectId>, _ctl: PlayerId, cur: Option<&HashMap<ObjectId, Characteristics>>) {
        match t {
            // 失去所有卡牌类别，跟着它们的副类别也一并没了（205.3d；歌咏树妖、月中囚禁的裁定：「失去生物类别」）；
            // 同一条效果接着加回的类别与副类别照加（先去后加）
            TailMod::RemoveCardTypes => {
                c.types.types.clear();
                c.types.subtypes.clear();
            }
            TailMod::AddChosenType(i) => {
                let t = _src.and_then(|s| self.memory(s)).and_then(|m| m.chosen_types.get(*i)).cloned();
                if let Some(t) = t {
                    match crate::memory::type_named(&t) {
                        Some(ct) if !c.types.types.contains(&ct) => c.types.types.push(ct),
                        Some(_) => {}
                        None if !c.types.subtypes.contains(&t) => c.types.subtypes.push(t),
                        None => {}
                    }
                }
            }
            TailMod::AddImprintedCreatureTypes => {
                let last = _src.and_then(|s| self.memory(s)).and_then(|m| m.imprinted.iter().rev().find(|&&id| self.obj(id).def.types.types.contains(&crate::card::CardType::Creature)).copied());
                if let Some(id) = last {
                    for t in self.obj(id).def.types.subtypes.iter().filter(|s| crate::filter::valid::is_creature_type(s)) {
                        if !c.types.subtypes.contains(t) {
                            c.types.subtypes.push(t.clone());
                        }
                    }
                }
            }
            // 去掉一种牌类别，只属于它的副类别也跟着没了（205.1b：持久好奇不再是生物，也就不再是猫）；部族牌仍可以有生物类别
            TailMod::RemoveTypes(list) => {
                c.types.types.retain(|x| !list.contains(x));
                if list.contains(&crate::card::CardType::Creature) && !c.types.types.contains(&crate::card::CardType::Creature) && !c.types.types.contains(&crate::card::CardType::Kindred) {
                    c.types.subtypes.retain(|s| !crate::filter::valid::is_creature_type(s));
                }
            }
            TailMod::RemoveSupertypes(list) => c.types.supertypes.retain(|x| !list.contains(x)),
            TailMod::RemoveNamedSubtypes(list) => c.types.subtypes.retain(|x| !list.contains(x)),
            TailMod::SetChosenName => {
                if let Some(n) = _src.and_then(|s| self.memory(s)).and_then(|m| m.named.first()).cloned() {
                    c.name = n;
                }
            }
            TailMod::AddChosenColor => {
                for col in _src.and_then(|s| self.memory(s)).map(|m| m.chosen_colors.clone()).unwrap_or_default() {
                    if !c.colors.contains(&col) {
                        c.colors.push(col);
                    }
                }
            }
            TailMod::RemoveSubtypes => c.types.subtypes.clear(),
            TailMod::RemoveEnchantmentTypes => c.types.subtypes.retain(|s| !crate::card::statics::layer_mods::is_enchantment_type(s)),
            TailMod::RemoveLandTypes => c.types.subtypes.retain(|s| !crate::card::statics::layer_mods::is_land_type(s)),
            TailMod::SetCreatureTypes(list) => {
                c.types.subtypes.retain(|s| !crate::filter::valid::is_creature_type(s));
                c.types.subtypes.extend(list.iter().cloned());
            }
            TailMod::AddColors(cols) => {
                for col in cols {
                    if !c.colors.contains(col) {
                        c.colors.push(*col);
                    }
                }
            }
            TailMod::CantHaveKeyword(k) => c.keywords.retain(|x| x != k),
            // 共有的关键字（族展开成那些牌有的全部实例，crate::keywords::dynamic）
            TailMod::SharedKeywords { keywords, zones, valid } => {
                for k in self.shared_keywords(keywords, zones, valid, _src, _ctl) {
                    if !c.keywords.contains(&k) {
                        c.keywords.push(k);
                    }
                }
            }
            TailMod::LoseActivated(i) => c.lost_activated.push(*i),
            TailMod::GainAbilitiesOf { valid, zones, mana, loyalty, more } => {
                let Some(src) = _src else { return };
                let mut cards: Vec<ObjectId> = Vec::new();
                // 点名的（自己、选过的、记住的）
                if let Some(d) = &more.defined {
                    let who = crate::card::Who::Defined(d.clone());
                    cards.extend(self.who_at(&who, src, _ctl, 0, &crate::state::TriggerCtx::default()).into_iter().filter_map(|t| match t {
                        crate::state::Target::Object(o) => Some(o),
                        _ => None,
                    }));
                }
                for z in zones.iter().filter(|_| more.defined.is_none()) {
                    match z {
                        crate::state::Zone::Battlefield => cards.extend(self.battlefield.iter().copied()),
                        z => {
                            for p in &self.players {
                                let list = match z {
                                    crate::state::Zone::Graveyard => &p.graveyard,
                                    crate::state::Zone::Exile => &p.exile,
                                    crate::state::Zone::Hand => &p.hand,
                                    crate::state::Zone::Library => &p.library,
                                    _ => continue,
                                };
                                cards.extend(list.iter().copied());
                            }
                        }
                    }
                }
                // 613.1f / 613.8：同时读取印刷异能（未失去异能时）以及该对象在第 6 层已获得的异能
                // （如伪装者梅西尔通过囚笼指示物获得的起动式异能、装备／灵气／持续效果赋予的起动式异能）。
                // 若对象已离开战场（RememberedLKI，如水银元素），退回读其 LKI 特征 `self.chars(o)`。
                for o in cards.into_iter().filter(|&o| (o != src || more.defined.is_some()) && self.card_matches_with(valid, o, src, _ctl, cur.and_then(|m| m.get(&o)))) {
                    if more.sticker_only {
                        self.copy_sticker_abilities_to(o, c);
                        continue;
                    }
                    let oc = cur.and_then(|m| m.get(&o)).or_else(|| (self.obj(o).zone == crate::state::Zone::Gone).then(|| self.chars(o)));
                    let removed = oc.is_some_and(|ch| ch.abilities_removed);
                    let keep_mana = oc.is_some_and(|ch| ch.keep_mana);
                    let lost_act: &[usize] = oc.map(|ch| ch.lost_activated.as_slice()).unwrap_or(&[]);
                    let def = self.obj(o).def.clone();
                    if !removed {
                        for (i, a) in def.activated.iter().enumerate() {
                            if lost_act.contains(&i) {
                                continue;
                            }
                            if loyalty.map_or(true, |l| a.is_loyalty() == l) {
                                let mut a = a.clone();
                                a.once_per_turn |= more.once_per_turn;
                                let g = crate::card::activated::Granted::Activated(a.clone());
                                // 忠诚异能（每回合只能起动一个）与非「每回合限一次」的起动式异能去重，
                                // 防止多个龙神尼可波拉斯互相借用时异能列表呈指数膨胀
                                if (!a.once_per_turn || a.is_loyalty()) && c.granted.contains(&g) {
                                    continue;
                                }
                                c.gained_from.push((a, src, (o, i)));
                                c.granted.push(g);
                            }
                        }
                        if more.triggers {
                            for t in &def.triggers {
                                c.granted.push(crate::card::activated::Granted::Trigger(t.clone()));
                            }
                        }
                    }
                    if *mana && (!removed || keep_mana) {
                        for m in &def.mana_abilities {
                            let g = crate::card::activated::Granted::Mana(m.clone());
                            if !c.granted.contains(&g) {
                                c.granted.push(g);
                            }
                        }
                    }
                    if let Some(ch) = oc {
                        for g in &ch.granted {
                            match g {
                                crate::card::activated::Granted::Activated(a) if loyalty.map_or(true, |l| a.is_loyalty() == l) => {
                                    let mut a = a.clone();
                                    // 梅西尔官方裁定：「每个此类异能每回合只能起动一次」只约束梅西尔自身静态能力给它的实例；
                                    // 水银元素／残暴拟偶马文从梅西尔处获得时，还原原卡印刷的 once_per_turn，再叠加新获得者自己的限制。
                                    if let Some((_, _, (orig_card, orig_idx))) = ch.gained_from.iter().find(|(ga, _, _)| ga == &a) {
                                        if let Some(orig_a) = self.obj(*orig_card).def.activated.get(*orig_idx) {
                                            a.once_per_turn = orig_a.once_per_turn;
                                        }
                                    }
                                    a.once_per_turn |= more.once_per_turn;
                                    let granted = crate::card::activated::Granted::Activated(a);
                                    if !c.granted.contains(&granted) {
                                        c.granted.push(granted);
                                    }
                                }
                                crate::card::activated::Granted::Trigger(t) if more.triggers => {
                                    let granted = crate::card::activated::Granted::Trigger(t.clone());
                                    if !c.granted.contains(&granted) {
                                        c.granted.push(granted);
                                    }
                                }
                                crate::card::activated::Granted::Mana(m) if *mana => {
                                    let granted = crate::card::activated::Granted::Mana(m.clone());
                                    if !c.granted.contains(&granted) {
                                        c.granted.push(granted);
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
        }
    }

    /// 第 6 层开头：永久物身上的关键字指示物给它那个关键字；被怀疑的有威慑、不能阻挡（701.60c）。
    pub(crate) fn tail_keyword_counters(&self, cur: &mut HashMap<ObjectId, Characteristics>) {
        for id in &self.tail.suspected {
            if let Some(c) = cur.get_mut(id) {
                for kw in [Keyword::Menace, Keyword::CantBlock] {
                    if !c.keywords.contains(&kw) {
                        c.keywords.push(kw);
                    }
                }
            }
        }
        for (id, c) in cur.iter_mut() {
            for (k, n) in &self.obj(*id).counters {
                if *n <= 0 {
                    continue;
                }
                if let Some(kw) = counter_keyword(k) {
                    if !c.keywords.contains(&kw) {
                        c.keywords.push(kw);
                    }
                }
            }
        }
    }

    /// 索拉弗洛拉身上的指示物也算在你操控的其他生物身上：关键字（`pt` 为假，第 6 层）或攻防（7c 层）。
    pub(crate) fn shared_counters(&self, cur: &mut HashMap<ObjectId, Characteristics>, pt: bool) {
        for host in self.worn_sharers() {
            let counters: Vec<(CounterKind, i32)> = self.obj(host).counters.iter().filter(|(_, &n)| n > 0).map(|(k, &n)| (k.clone(), n)).collect();
            for (&id, c) in cur.iter_mut() {
                if !c.is(crate::card::CardType::Creature) || !self.worn_shared_with(host, id) {
                    continue;
                }
                for (k, n) in &counters {
                    if pt {
                        if let (Some((dp, dt)), Some(p), Some(t)) = (k.pt_delta(), c.power.as_mut(), c.toughness.as_mut()) {
                            *p = p.saturating_add(dp.saturating_mul(*n));
                            *t = t.saturating_add(dt.saturating_mul(*n));
                        }
                    } else if let Some(kw) = counter_keyword(k) {
                        if !c.keywords.contains(&kw) {
                            c.keywords.push(kw);
                        }
                    }
                }
            }
        }
    }

    /// 第 6 层末尾：比「失去所有异能」「失去某关键字」更晚放上的关键字指示物，给的关键字照样有（613.7：以放上指示物时为时间戳）。
    /// 先变麋鹿、再由导灵僧放飞行指示物：它有飞行。
    pub(crate) fn tail_late_keyword_counters(&self, cur: &mut HashMap<ObjectId, Characteristics>, stripped_at: &HashMap<ObjectId, u64>) {
        for (&id, &at) in stripped_at {
            let Some(c) = cur.get_mut(&id) else { continue };
            for (k, n) in &self.obj(id).counters {
                if *n <= 0 {
                    continue;
                }
                let Some(kw) = counter_keyword(k) else { continue };
                let stamp = self.tail.counter_stamps.get(&(id, k.clone())).copied().unwrap_or(0);
                if stamp > at && !c.keywords.contains(&kw) {
                    c.keywords.push(kw);
                }
            }
        }
    }

    pub(crate) fn tail_statics(&self) -> Vec<(ObjectId, TailStatic)> {
        self.active_statics()
            .into_iter()
            .filter_map(|(s, st)| match st {
                StaticDef::Tail(t) => Some((s, *t)),
                _ => None,
            })
            .collect()
    }

    /// 手牌上限；None＝没有上限（402.2）。
    pub(crate) fn max_hand_size(&self, p: PlayerId) -> Option<usize> {
        let mut size: Option<i32> = Some(MAX_HAND_SIZE as i32);
        let mut raise = 0;
        let mut hits: Vec<(u64, ObjectId, TailStatic)> = self.tail_statics().into_iter().map(|(s, t)| (self.obj(s).timestamp, s, t)).collect();
        hits.sort_by_key(|h| h.0);
        for (_, s, t) in hits {
            let TailStatic::HandSize { players, set, raise: r } = t else { continue };
            let ctl = self.obj(s).controller;
            if !self.player_matches_from(&players, p, ctl, Some(s)) {
                continue;
            }
            if let Some(v) = set {
                size = v.map(|a| self.eval_static_amount(&a, Some(s), ctl));
            }
            if let Some(a) = r {
                raise += self.eval_static_amount(&a, Some(s), ctl);
            }
        }
        size.map(|n| (n + raise).max(0) as usize)
    }

    /// 本回合一共可以下几块地（305.2）。
    pub(crate) fn land_plays_allowed(&self, p: PlayerId) -> u32 {
        // 开发者模式「放地不限次数」（crate::dev）
        if self.dev_unlimited_lands(p) {
            return u32::MAX / 2;
        }
        let mut n: u32 = 1;
        for (s, t) in self.tail_statics() {
            let TailStatic::LandPlays { players, extra } = t else { continue };
            let ctl = self.obj(s).controller;
            if !self.player_matches_from(&players, p, ctl, Some(s)) {
                continue;
            }
            match extra {
                None => return u32::MAX,
                Some(a) => n = n.saturating_add(self.eval_static_amount(&a, Some(s), ctl).max(0) as u32),
            }
        }
        n
    }

    /// 给这位牌手多下地（或不限次数）的静态能力的来源，界面在「下地」提示里写明是谁给的。
    pub fn land_plays_sources(&self, p: PlayerId) -> Vec<ObjectId> {
        let mut out = Vec::new();
        for (s, t) in self.tail_statics() {
            let TailStatic::LandPlays { players, .. } = t else { continue };
            if self.player_matches_from(&players, p, self.obj(s).controller, Some(s)) && !out.contains(&s) {
                out.push(s);
            }
        }
        out
    }

    /// 这张牌作为这位牌手的咒语时获得的关键字（`AffectedZone$ Stack` 的静态能力）。
    pub(crate) fn tail_spell_keywords(&self, card: ObjectId, player: PlayerId) -> Vec<Keyword> {
        let mut out = Vec::new();
        for (s, t) in self.tail_statics() {
            let TailStatic::SpellKeywords { cards, keywords } = t else { continue };
            let ctl = self.obj(s).controller;
            if (crate::track::casting_player(card).unwrap_or(self.obj(card).controller) == player) && self.card_matches(&cards, card, s, ctl) {
                out.extend(keywords);
            }
        }
        out
    }

    /// 堆叠上的咒语：特征值＝印刷值＋作为咒语获得的关键字（层系统只管战场）。
    pub(crate) fn tail_stack_chars(&mut self) {
        let cards: Vec<ObjectId> = self.stack.iter().filter_map(|s| s.card).collect();
        if cards.is_empty() || !self.tail_statics().iter().any(|(_, t)| matches!(t, TailStatic::SpellKeywords { .. })) {
            return;
        }
        for card in cards {
            let extra = self.tail_spell_keywords(card, self.obj(card).controller);
            if extra.is_empty() {
                continue;
            }
            let mut c = Characteristics::printed(&self.obj(card).def);
            if self.obj(card).form.face_down {
                c = (*self.chars[card.index()]).clone();
            }
            // 不去重：瀑击这类触发式关键字每个实例各触发一次（702.85c）；每次都从印刷值重算，不会越叠越多
            c.keywords.extend(extra);
            self.chars[card.index()] = std::sync::Arc::new(c);
        }
    }

    /// 这个生物不能攻击这个对象（「生物不能攻击你」「不能攻击它的主人」）。
    pub(crate) fn tail_cant_attack(&self, attacker: ObjectId, defender: crate::state::Target) -> bool {
        self.tail_statics().into_iter().any(|(s, t)| {
            let TailStatic::CantAttackTarget { valid, target } = t else { return false };
            let ctl = self.obj(s).controller;
            self.card_matches(&valid, attacker, s, ctl) && self.target_matches(&target, defender, s, ctl)
        })
    }

    /// 宣告进攻之后：可以 exert 的进攻生物各得一个「你可以横置不重置它」的触发（701.43；已知简化：用堆叠问）。
    pub(crate) fn tail_exert_offers(&mut self, attackers: &[(ObjectId, crate::state::Target)]) {
        let offers: Vec<(ObjectId, Option<crate::card::Ability>)> = attackers
            .iter()
            .filter_map(|&(a, _)| {
                self.tail_statics().into_iter().find_map(|(s, t)| {
                    let TailStatic::Exert { valid, then } = t else { return None };
                    self.card_matches(&valid, a, s, self.obj(s).controller).then_some((a, then))
                })
            })
            .collect();
        for (a, then) in offers {
            let mut nodes = vec![crate::card::ability::Node { effect: crate::card::effects::misc::tail(crate::card::effects::misc::TailEffect::Exert), condition: None, optional: false }];
            // 「施压时……」带目标（荣耀使者打一个非龙生物）：目标位跟着节点一起搬过来，不然效果找不到目标
            let mut slots = Vec::new();
            if let Some(t) = then {
                slots = t.slots;
                nodes.extend(t.nodes);
            }
            let ability = crate::card::Ability { slots, nodes, modes: None };
            let controller = self.obj(a).controller;
            self.pending_triggers.push(crate::state::PendingTrigger { source: a, controller, ability: std::sync::Arc::new(ability), optional: true, ctx: crate::state::TriggerCtx { card: Some(a), ..Default::default() } });
        }
    }

    /// 这次伤害不能被防止。
    pub(crate) fn tail_cant_prevent(&self, source: ObjectId, target: crate::state::Target, combat: bool) -> bool {
        self.tail_statics().into_iter().any(|(s, t)| {
            let TailStatic::CantPreventDamage { source: vs, combat: c, target: vt } = t else { return false };
            let ctl = self.obj(s).controller;
            let hit = vt.as_ref().map_or(true, |v| match target {
                crate::state::Target::Object(o) => self.card_matches(v, o, s, ctl),
                crate::state::Target::Player(p) => self.player_matches_from(v, p, ctl, Some(s)),
            });
            hit && c.map_or(true, |c| c == combat) && vs.as_ref().map_or(true, |v| self.card_matches(v, source, s, ctl))
        })
    }

    /// 这位牌手本回合已经施放够了这类咒语（「每回合只能施放一个咒语」）。
    pub(crate) fn tail_cast_limited(&self, player: PlayerId, card: ObjectId) -> bool {
        self.tail_statics().into_iter().any(|(s, t)| self.tail_cast_limited_hit(s, &t, player, card))
    }

    pub(crate) fn tail_cast_limited_hit(&self, s: ObjectId, t: &TailStatic, player: PlayerId, card: ObjectId) -> bool {
        let TailStatic::CastLimit { valid, caster, limit } = t else { return false };
        let ctl = self.obj(s).controller;
        if !self.card_matches(valid, card, s, ctl) || !caster.as_ref().map_or(true, |v| self.player_matches_from(v, player, ctl, Some(s))) {
            return false;
        }
        let n = self.mem.turn.cast.iter().filter(|&&c| self.obj(c).controller == player && self.card_matches(valid, c, s, ctl)).count() as u32;
        n >= *limit
    }

    /// 别的牌手的重置步骤：带「也在别人的重置步骤重置」的永久物重置（502.3 之外的效果）。
    pub(crate) fn tail_untap_others(&mut self, active: PlayerId) {
        let mut ids = Vec::new();
        for (s, t) in self.tail_statics() {
            let TailStatic::UntapOthersTurn { valid, player } = t else { continue };
            let ctl = self.obj(s).controller;
            if ctl == active || player.as_ref().is_some_and(|v| !self.player_matches_from(v, active, ctl, Some(s))) {
                continue;
            }
            for &id in &self.battlefield {
                if self.obj(id).controller == ctl && self.obj(id).tapped && self.card_matches(&valid, id, s, ctl) && !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        for id in ids {
            if !self.untap_prevented(id, false) {
                self.untap(id);
            }
        }
    }

    /// 这个生物总共能挡几个进攻者；None＝任意多个。
    pub fn tail_block_capacity(&self, id: ObjectId) -> Option<u32> {
        let mut n = 1u32;
        for (s, t) in self.tail_statics() {
            let TailStatic::ExtraBlocks { affected, amount } = t else { continue };
            let base_ok = match &affected.defined {
                Some(crate::card::Defined::Itself) => id == s,
                Some(crate::card::Defined::Enchanted) | Some(crate::card::Defined::Equipped) => self.obj(s).attached_to == Some(id),
                _ => true,
            };
            if base_ok && affected.valid.as_ref().map_or(true, |v| self.card_matches(v, id, s, self.obj(s).controller)) {
                match amount {
                    None => return None,
                    Some(k) => n += self.eval_static_amount(&k, Some(s), self.obj(s).controller).max(0) as u32,
                }
            }
        }
        // 效果给的「本回合还能多挡几个」（card::fxp）
        self.fxp_block_capacity(id, n)
    }

    /// 这个生物攻击这个对象要付的附加费用（508.1h）。
    pub(crate) fn tail_attack_tax(&self, attacker: ObjectId, defender: crate::state::Target) -> crate::mana::ManaCost {
        let mut total = crate::mana::ManaCost::default();
        for (s, t) in self.tail_statics() {
            let TailStatic::AttackTax { valid, target, cost, x, per_attacker, .. } = t else { continue };
            let ctl = self.obj(s).controller;
            if !self.card_matches(&valid, attacker, s, ctl) || !target.as_ref().map_or(true, |v| self.target_matches(v, defender, s, ctl)) {
                continue;
            }
            let xv = if per_attacker {
                self.obj(attacker).counters.values().map(|&n| n.max(0) as u32).sum()
            } else {
                x.as_ref().map_or(0, |a| self.eval_static_amount(a, Some(s), ctl).max(0) as u32)
            };
            total = total.plus(&cost.with_x(xv));
        }
        total
    }

    /// 宣告进攻时付掉全部进攻费用（自动挑法术力来源，横置去进攻的不算）。付不起就不能这样进攻。
    pub(crate) fn tail_pay_attack_tax(&mut self, attackers: &[(ObjectId, crate::state::Target)]) -> Result<(), crate::decision::EngineError> {
        // 各自的操控者为自己的进攻生物付（队伍回合里可能有好几位）
        let mut bills: Vec<(PlayerId, crate::mana::ManaCost)> = Vec::new();
        for &(a, d) in attackers {
            let tax = self.tail_attack_tax(a, d);
            if tax.is_free() {
                continue;
            }
            let ctl = self.obj(a).controller;
            match bills.iter_mut().find(|(p, _)| *p == ctl) {
                Some(b) => b.1 = b.1.plus(&tax),
                None => bills.push((ctl, tax)),
            }
        }
        let exclude: Vec<ObjectId> = attackers.iter().map(|(a, _)| *a).filter(|&a| !self.has_keyword(a, &Keyword::Vigilance)).collect();
        let mut plans = Vec::new();
        for (p, total) in &bills {
            let payment = self.plan_tax(*p, total, &exclude).ok_or_else(|| crate::decision::EngineError::Illegal("付不起进攻的费用".into()))?;
            plans.push((*p, total.clone(), payment));
        }
        for (p, total, payment) in plans {
            self.pay_mana(p, &total, &payment);
        }
        Ok(())
    }

    pub(crate) fn tail_cant_regenerate(&self, id: ObjectId) -> bool {
        self.tail_statics().into_iter().any(|(s, t)| matches!(&t, TailStatic::CantRegenerate { valid } if self.card_matches(valid, id, s, self.obj(s).controller)))
    }

    pub(crate) fn tail_no_combat_damage(&self, id: ObjectId) -> bool {
        self.tail_statics().into_iter().any(|(s, t)| matches!(&t, TailStatic::NoCombatDamage { valid } if self.card_matches(valid, id, s, self.obj(s).controller)))
    }

    pub(crate) fn tail_cant_play_land(&self, player: PlayerId, card: ObjectId) -> bool {
        self.tail_statics().into_iter().any(|(s, t)| self.tail_cant_play_land_hit(s, &t, player, card))
    }

    pub(crate) fn tail_cant_play_land_hit(&self, s: ObjectId, t: &TailStatic, player: PlayerId, card: ObjectId) -> bool {
        let TailStatic::CantPlayLand { player: vp, card: vc } = t else { return false };
        let ctl = self.obj(s).controller;
        !self.stx_ignored(s, player)
            && vp.as_ref().map_or(true, |v| self.player_matches_from(v, player, ctl, Some(s))) && vc.as_ref().map_or(true, |v| self.card_matches(v, card, s, ctl))
    }

    /// 这位牌手能不能看某人的牌库顶（「你可以随时检视你的牌库顶」「展示着牌库顶进行对局」）。
    pub fn may_look_at_top(&self, owner: PlayerId, viewer: PlayerId) -> bool {
        let Some(&top) = self.player(owner).library.last() else { return false };
        self.tail_statics().into_iter().any(|(s, t)| {
            let TailStatic::LookAt { cards, viewers } = t else { return false };
            let ctl = self.obj(s).controller;
            self.card_matches(&cards, top, s, ctl) && self.player_matches_from(&viewers, viewer, ctl, Some(s))
        })
    }
}
