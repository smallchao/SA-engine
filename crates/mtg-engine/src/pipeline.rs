//! 事件管线：换区、伤害、生命、抓牌、指示物、衍生物都从这里走。
//! 每件事先过替代效果（614），真的发生了再发事件；发事件时顺带收集触发（603.2）。

use std::sync::Arc;

use crate::card::{Ability, CardDef, CounterKind, Keyword, ReplAction, ReplEvent};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, StackItem, Target, TriggerCtx, Zone};

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct MoveOpts {
    pub tapped: bool,
    pub bottom: bool,
    pub controller: Option<PlayerId>,
    pub kicked: bool,
    pub x: u32,
    /// 要带到新对象上的关键字状态（以什么方式施放的……）
    pub carry: Option<crate::keywords::ObjExt>,
    /// 这次换区是弃牌（疯狂的替代效果只管弃牌）
    pub discard: bool,
    /// 进战场时哪一面朝上（背面、面朝下、神授……）
    pub face: crate::faces::EnterAs,
    /// 调用处进场后自己结附（「放进战场并结附在……上」）：灵气不用按 303.4f 再选宿主
    pub attach_planned: bool,
}

impl Game {
    /// 先记账、后触发：本回合统计（施放、抓牌、得失生命、进坟场……）在收集触发之前记上，
    /// 「本回合第二个咒语」「第一次失去生命」这类条件数得到正在发生的这一件（Forge 同样先记后触发）。
    /// 关系类状态（记住的牌、效果到期）在触发之后改：离场触发要按改之前的样子回头看。
    /// 重置步骤被跳过：新的回合照样开始了，各处按回合清的统计（本回合攻击过、施放过、异能用过几次……）照清，
    /// 「本回合第一次」之类才数得对。步骤没有发生，所以不收集触发，也不进事件流。
    pub(crate) fn turn_began_without_untap(&mut self) {
        let ev = Event::StepBegan { turn: self.turn, step: crate::state::Step::Untap, active: self.active };
        self.flt_observe(&ev);
        self.cnt_observe(&ev);
        self.track_event(&ev);
        self.log_turn(&ev);
        self.fx_observe(&ev);
        self.memory_on_event(&ev);
        self.tail_observe(&ev);
        self.seat_observe(&ev);
        self.trx_observe(&ev);
        self.flow3_observe(&ev);
        self.roll_day_night_counts();
    }

    pub(crate) fn emit(&mut self, ev: Event) {
        // 有重配的武具不管被什么挂上去（佩带、席嘉妲的援助、亚德恩），都不再是生物（301.5c、702.151b）
        if let Event::Attached { card, to } = ev {
            self.reconfigure_on_attach(card, to);
        }
        self.flt_observe(&ev);
        self.cnt_observe(&ev);
        self.track_event(&ev);
        self.log_turn(&ev);
        {
            let _t = mtg_meter::span("事件·collect_triggers");
            self.collect_triggers(&ev);
        }
        self.fx_observe(&ev);
        self.memory_on_event(&ev);
        self.tail_observe(&ev);
        self.seat_observe(&ev);
        self.trx_observe(&ev);
        self.flow3_observe(&ev);
        self.knowledge_observe(&ev);
        self.objectives_observe(&ev);
        self.events.push(ev);
    }

    /// 这张牌刚放进牌库：说一声它落在哪（战报要分得清顶、底、第几张）。
    pub(crate) fn emit_library_placed(&mut self, card: ObjectId, bottom: bool) {
        let lib = &self.player(self.obj(card).owner).library;
        if let Some(i) = lib.iter().position(|&c| c == card) {
            let from_top = (lib.len() - 1 - i) as u32;
            self.emit(Event::LibraryPlaced { card, from_top, bottom });
        }
    }

    /// 已经离开过战场的衍生物（111.8）。直接造在别的区里的（放逐区里待施放的复制品）不算。
    pub(crate) fn token_left_battlefield(&self, id: ObjectId) -> bool {
        let o = self.obj(id);
        o.token && o.zone != Zone::Battlefield && o.moved_from.is_some_and(|prev| self.track.left_from.get(&prev) == Some(&Zone::Battlefield))
    }

    /// 换区。被替代掉（比如改为放逐）时返回替代后它去了哪；没发生返回 None。
    pub(crate) fn move_object(&mut self, id: ObjectId, to: Zone, opts: MoveOpts) -> Option<ObjectId> {
        let _t = mtg_meter::span("换区");
        let from = self.obj(id).zone;
        if from == Zone::Gone {
            return None;
        }
        // 离开过战场的衍生物不能再换区、也不能回到战场，留在原地等状态动作清掉（111.8）：
        // 云移、太空转移这类「放逐再放回」放回的是衍生物时什么也不发生
        if self.token_left_battlefield(id) {
            return None;
        }
        // 「你操控的触发式异能不能让你放逐衍生生物」（crate::statics）
        if from == Zone::Battlefield && to == Zone::Exile && self.stx_cause_blocks(crate::card::statics::restrictions::ByCause::Exile, Some(id), Some(self.obj(id).controller)) {
            return None;
        }
        let to = self.redirect_move(id, from, to, opts.discard);
        // 指挥官进牌库／手里可以改进命令区（903.9b）；合成永久物里的其余牌照原来的去处
        let split_to = to;
        let to = self.commander_redirect(id, from, to, opts.bottom);
        // 游乐设施将进坟场／手牌／牌库时改为进拥有者的废品堆（717.6）；奇械进废料堆
        if let Some(res) = self.attraction_to_junkyard(id, from, to).or_else(|| self.contraption_to_scrapyard(id, from, to)) {
            return Some(res);
        }
        // 同区移动不是换区（400.7/400.8，仅牌库内重排顶/底除外）：已在放逐区的牌不能再次被放逐并触发 RememberChanged
        if from == to && to != Zone::Library {
            return None;
        }
        // 瞬间、法术牌不能进战场，留在原区（304.4、307.4）。按进场朝上的那一面看：
        // 正面是法术的转化双面牌（幻兽起源）被云移放回，正面朝上回不来，留在放逐区；转化着放回的照常进场
        if to == Zone::Battlefield && matches!(opts.face, crate::faces::EnterAs::Front) && {
            let t = &self.obj(id).card.types;
            t.has(crate::card::CardType::Instant) || t.has(crate::card::CardType::Sorcery)
        } {
            return None;
        }
        let mut applied: Vec<(ObjectId, usize)> = Vec::new();
        let mut updates: Vec<(ObjectId, Ability)> = Vec::new();
        // 「改为」的替代做完说原来的换区照常（TrxEffect::Proceed）：替代里放上的指示物随它进场
        let mut proceeded = false;
        while let Some((src, idx, action)) = self.next_move_replacement(id, from, to, &applied, opts.discard, opts.face) {
            applied.push((src, idx));
            match action {
                ReplAction::Instead(ab) => {
                    let ctx = TriggerCtx { replaced: Some(id), card: Some(id), ..TriggerCtx::default() };
                    let controller = self.obj(src).controller;
                    let outer = std::mem::replace(&mut self.trx.proceed, false);
                    self.trx_run_replacement(&ab, src, idx, controller, ctx);
                    let go_on = std::mem::replace(&mut self.trx.proceed, outer);
                    if !go_on || self.obj(id).zone != from {
                        return self.obj(id).moved_to;
                    }
                    proceeded = true;
                }
                ReplAction::Updated(ab) => updates.push((src, ab)),
                // 「……不能进战场」（crate::triggers::params）
                ReplAction::Prevent => return None,
                _ => {}
            }
        }

        // 被效果移出堆叠的咒语（「把目标咒语移回手上」）不再在堆叠上
        if from == Zone::Stack {
            self.note_spell_lki(id);
            self.stack.retain(|s| s.card != Some(id));
        }
        // 面朝下放逐的牌回到手上、牌库：没人看见过，事件里不带牌名
        let unseen = from == Zone::Exile && matches!(to, Zone::Library | Zone::Hand) && !self.is_public(id);
        let new_id = self.move_card_raw(id, to);
        // 「改为放逐」放逐的算被那个来源放逐的（Gut, Fanatical Priestess）
        if from == Zone::Battlefield && to == Zone::Exile {
            if let Some(&(_, host)) = self.tail.exile_if_dies_with.iter().find(|(o, _)| *o == id) {
                self.track.exiled_with.insert(new_id, host);
            }
        }
        // 「指示物留在它身上」（crate::statics）
        self.stx_carry_counters(id, new_id, to);
        // 123.5 贴纸：公开区域保留、隐藏区域退回贴纸页
        self.carry_stickers(id, new_id, to);
        if proceeded && to == Zone::Battlefield {
            for (k, n) in self.obj(id).counters.clone() {
                let e = self.obj_mut(new_id).counters.entry(k).or_insert(0);
                *e = e.saturating_add(n);
            }
        }
        // 突变合成的永久物：其余的牌各自进同一个区
        self.mutate_split(id, split_to);
        if to == Zone::Library && opts.bottom && !self.token_left_battlefield(new_id) {
            let lib = &mut self.player_mut(self.obj(new_id).owner).library;
            lib.retain(|x| *x != new_id);
            lib.insert(0, new_id);
        }
        {
            let o = self.obj_mut(new_id);
            if let Some(c) = opts.controller {
                o.controller = c;
            }
            o.kicked = opts.kicked;
            o.x = opts.x;
            o.tapped = opts.tapped && to == Zone::Battlefield;
        }
        if let Some(c) = &opts.carry {
            self.carry_ext(new_id, c);
        }
        // 永久物咒语作为咒语获得的关键字，成为永久物后还在（crate::statics::zone_chars）
        if from == Zone::Stack && to == Zone::Battlefield {
            self.stx_carry_from_stack(id, new_id);
        }
        if to == Zone::Battlefield {
            // 施放时付的法术力先跟到新对象上：进场替代（坚毅）就要看它，换区事件在进场之后才发
            if from == Zone::Stack {
                if let Some(s) = self.track.spent.get(&id).cloned() {
                    self.track.spent.insert(new_id, s);
                }
                // 谁从哪施放的也先跟上：「如果你施放了它，它进场时带……」（九命佣兽 wasCastByYou）
                if let Some(z) = self.obj(id).ext.cast_from {
                    let caster = self.obj(id).controller;
                    self.track.cast.insert(new_id, (caster, Some(z)));
                }
            }
            self.apply_enter_as(new_id, opts.face);
            if let Some((types, pt)) = self.tail.enter_face_down_as.take() {
                if self.obj(new_id).form.face_down {
                    let def = crate::card::effects::misc::face_down_def(&types, pt).expect("编译时验过");
                    self.set_face(new_id, std::sync::Arc::new(def));
                }
            }
            let mut attached_on_entry = None;
            if let Some(t) = self.tail.enter_attach.take() {
                if self.is_on_battlefield(t) {
                    self.obj_mut(new_id).attached_to = Some(t);
                    attached_on_entry = Some(t);
                }
            }
            // 611.2e / 603.6b：进场同时附带的 StaticEffect$（月公主变为名为月亮的地、永存系列变为非生物结界）
            // 必须在进场替代与进场触发前生效并重算层，这样地落等进场触发才能看到它进场后的真实类别。
            let mut late_enchant = None;
            if let Some((st_item, st_ab, le)) = self.tail.enter_static.take() {
                self.tail_static_effect(&st_item, &st_ab, new_id);
                late_enchant = le;
            }
            // 不是施放进场的灵气：进场时选它结附什么（303.4f）
            if from != Zone::Stack && !opts.attach_planned {
                self.aura_host_on_entry(new_id);
            }
            // 当作别的牌的复制品下出（crate::seat::land_variant）
            self.seat_enter_as_copy(id, new_id);
            // 同一个效果节点里先进场的那几张是它的同批（crate::effects::extra 的 entry_frames）
            let peers = match self.tail.entry_frames.last_mut() {
                Some(f) => {
                    let peers = f.clone();
                    f.push(new_id);
                    peers
                }
                None => Vec::new(),
            };
            let outer = std::mem::replace(&mut self.tail.entry_peers, peers);
            self.entering(new_id, updates);
            self.tail.entry_peers = outer;
            // 进场触发按它在战场上的样子判断（603.6d）：先按层重算。不重算，新对象还是堆叠／手里那份特征，
            // 卸下伪装、谦卑这类「失去所有异能」管不到进场那一刻（呼魂照样牺牲、进场抽牌照抽）
            self.refresh();
            if let Some(v) = late_enchant.as_ref().filter(|_| self.is_on_battlefield(new_id) && self.obj(new_id).attached_to.is_none() && self.chars(new_id).types.has_subtype("Aura")) {
                self.aura_host_pick(new_id, v);
                self.refresh();
            }
            if let Some(t) = attached_on_entry {
                self.emit(Event::Attached { card: new_id, to: t });
            }
        } else {
            self.stx_offzone_chars_on_entry(to);
        }
        if to == Zone::Battlefield {
            self.stx_enter_attacking(new_id);
        }
        let name = if unseen { String::new() } else { self.visible_name(id, new_id) };
        let ev = Event::ZoneChanged { from: id, to: new_id, card: name, from_zone: from, to_zone: to };
        self.emit(ev.clone());
        if to == Zone::Battlefield {
            self.see_entering_peers(new_id, ev);
        }
        if to == Zone::Library {
            self.emit_library_placed(new_id, opts.bottom);
        }
        Some(new_id)
    }

    /// 同时进场（603.6a）：牌是逐张移动的，先进场那张的进场事件发出来时后进的还不在战场上。
    /// 后进的 `id` 补看同一帧里先进场那几张的进场：只收它自己的触发（先进的那几张已经看见过 `id` 进场），
    /// 两只库生暴霸龙一起进场各触发两次。然后把自己的进场记进这一帧，留给更后进的补看。
    fn see_entering_peers(&mut self, id: ObjectId, ev: Event) {
        let Some(earlier) = self.tail.entry_events.last().cloned() else { return };
        if self.tail.entry_frames.last().is_some_and(|f| f.contains(&id)) {
            for peer in earlier {
                self.collect_triggers_of(&peer, id);
            }
            if let Some(f) = self.tail.entry_events.last_mut() {
                f.push(ev);
            }
        }
    }

    /// 303.4f：灵气不是以咒语结算进场（回到战场、从牌库放进战场……）时，由它的操控者选一个它能结附的对象或牌手，
    /// 结附着进场；不用取目标，所以辟邪也挡不住，保护挡得住。只有一个就不问；一个都没有就照常进场（状态动作送它进坟场）。
    /// 「结附坟场里的生物牌」（Animate Dead）在坟场里找。
    pub(crate) fn aura_host_on_entry(&mut self, id: ObjectId) {
        let o = self.obj(id);
        if !o.def.is_aura() || o.attached_to.is_some() {
            return;
        }
        let Some(enchant) = o.def.enchant().cloned() else { return };
        self.aura_host_pick(id, &enchant);
    }

    /// 灵气 `id` 按「结附于 `enchant`」能结附的永久物（或坟场里的牌）：保护、禁止结附的不算。
    pub(crate) fn aura_hosts(&self, id: ObjectId, enchant: &crate::card::filter::valid::ValidExpr, ctl: PlayerId) -> Vec<ObjectId> {
        let pool: Vec<ObjectId> = if enchant.names_zone(Zone::Graveyard) {
            self.players.iter().flat_map(|p| p.graveyard.iter().copied()).collect()
        } else {
            self.battlefield.clone()
        };
        pool.into_iter().filter(|&t| t != id && self.card_matches(enchant, t, id, ctl) && !self.protected_from(t, id) && !self.stx_cant_attach(id, t)).collect()
    }

    /// 给刚进场、还没结附的灵气挑结附对象并结附上（303.4f）。`enchant` 由调用方给：
    /// 卡面自带的，或回场后才被效果赋予的（原生林巨魔、青铜皮狮）。
    pub(crate) fn aura_host_pick(&mut self, id: ObjectId, enchant: &crate::card::filter::valid::ValidExpr) {
        let ctl = self.obj(id).controller;
        let hosts = self.aura_hosts(id, enchant, ctl);
        if hosts.is_empty() {
            // 结附牌手的（诅咒）
            let players: Vec<PlayerId> = self.alive().into_iter().filter(|&p| self.player_matches_from(enchant, p, ctl, Some(id))).collect();
            if let Some(p) = self.mid_pick_player(ctl, Some(id), players) {
                self.attach_to_player(id, p);
            }
            return;
        }
        let host = if hosts.len() == 1 {
            hosts[0]
        } else {
            let d = crate::decision::Decision::PickCards { player: ctl, source: Some(id), purpose: crate::decision::Purpose::AuraHost, options: hosts.clone(), min: 1, max: 1 };
            match self.mid_ask(d) {
                Some(crate::decision::Action::PickCards { cards }) if cards.len() == 1 && hosts.contains(&cards[0]) => cards[0],
                _ => hosts[0],
            }
        };
        self.obj_mut(id).attached_to = Some(host);
        self.emit(Event::Attached { card: id, to: host });
    }

    /// 刚摆上战场、层还没重算的这张牌，按它朝上的那一面看会不会失去异能（crate::statics::view）。
    /// 面朝下的本来就没有卡面异能，不在这里管。
    pub(crate) fn entry_lost_now(&self, id: ObjectId) -> bool {
        let o = self.obj(id);
        !o.form.face_down && self.entry_abilities_lost(id, Some(&o.def))
    }

    /// 进场时生效的替代（带指示物、横置进场……）在它被看见之前就套上（614.1c、614.12）。
    fn entering(&mut self, id: ObjectId, updates: Vec<(ObjectId, Ability)>) {
        // 在战场上会失去异能的（谦卑下的生物）：「进场时带指示物」同样没等生效就没了（614.12）
        // 关键字给的进场时选（暴动、释放、消逝、嗜血……）也一样
        let lost = self.entry_lost_now(id);
        let etb_counters: Vec<(CounterKind, crate::card::Amount)> = self
            .obj(id)
            .def
            .keywords
            .iter()
            .filter_map(|k| match k {
                Keyword::EtbCounter(kind, n) if !lost => Some((kind.clone(), n.clone())),
                _ => None,
            })
            .collect();
        let controller = self.obj(id).controller;
        // 进场替代在它进场之前生效（614.12）：算「其他地」「你操控的生物数」时不数它自己
        self.tail.entering_now.push(id);
        for (kind, n) in etb_counters {
            let n = self.eval_amount(&n, id, controller, self.obj(id).x, &TriggerCtx::default());
            self.add_entering_counters(id, kind, n);
        }
        self.tail.entering_now.retain(|&x| x != id);
        // 效果说「带着指示物进场」的（衍生物、回到战场）：在进场事件之前放上
        if !self.tail.enter_with.is_empty() && self.obj(id).zone == Zone::Battlefield {
            for (kind, n) in self.tail.enter_with.clone() {
                self.add_counters(id, kind, n);
            }
            self.tail.entered_with.push(id);
            // 进场触发按带上指示物后的攻防判断
            self.refresh();
        }
        self.keyword_entering(id, lost);
        // 几条进场替代套哪条在先由它的操控者定（616.1）。替他照最有利的排：它自己的先套，
        // 别处来的「不横置进场」（Spelunking）最后套：不然刚抓上来、弹回手再打出的地比那张结界新，
        // 先套「不横置」再套自己的「横置进场」，反而横置着进来
        let mut updates = updates;
        updates.sort_by_key(|(src, ab)| {
            let own = *src == id || self.obj(*src).moved_to == Some(id);
            let untaps = ab.nodes.iter().any(|n| matches!(n.effect, crate::card::Effect::Untap { .. }));
            match (own, untaps) {
                (true, _) => 0,
                (false, false) => 1,
                (false, true) => 2,
            }
        });
        let updates = self.entry_tap_order(id, controller, updates);
        let mut updates: std::collections::VecDeque<(ObjectId, Ability)> = updates.into();
        let mut cur_def = self.obj(id).def.clone();
        while let Some((src, ab)) = updates.pop_front() {
            // 以复制品进场（克隆类）：复制完它就有了被复制牌的进场替代（「当……进场时，你可以……」、横置进场、
            // 进场时选……），这些也要在它进场的这一刻套上（614.12、707.9）。进场复制本身不再套一次
            if !Arc::ptr_eq(&self.obj(id).def, &cur_def) {
                cur_def = self.obj(id).def.clone();
                // 复制成的那张在战场上会失去异能（血月下复制一块横置地）：复制来的进场替代同样不生效
                if !self.entry_lost_now(id) {
                    // 复制来的也是它自己的，照上面的排法插在别处来的前头：回响深渊复制莲花田野，
                    // 「横置进场」要先于探查洞穴的「不横置进场」套，不然最后反而横置着进来
                    let own = entry_self_updates(&cur_def);
                    if !own.is_empty() {
                        updates.push_front((src, ab));
                        for a in own.into_iter().rev() {
                            updates.push_front((id, a));
                        }
                        continue;
                    }
                }
            }
            // 替代的来源若是进场的这张牌自己，换区后它的编号变了
            let src = if self.obj(src).moved_to.is_some() { id } else { src };
            let ctx = TriggerCtx { replaced: Some(id), card: Some(id), ..TriggerCtx::default() };
            // 「进场时选……」要问人：进场途中就问（crate::suspend），选定了才算进场（614.12）
            self.tail.entering_now.push(id);
            if ab.needs_decisions() {
                self.exec_asking(Arc::new(ab), src, controller, ctx, false);
                self.tail.entering_now.retain(|&x| x != id);
                continue;
            }
            let before = self.ability_sources();
            // 「你可以让它以……的复制品进场」选了不复制：这条替代整个不做，后面接的「另带指示物」也不做
            let entry_clone = matches!(ab.nodes.first().map(|n| &n.effect), Some(crate::card::Effect::Obj(e)) if matches!(e.as_ref(), crate::effects::objects::ObjEffect::Clone { on_entry: true, .. }));
            if entry_clone && ab.nodes.len() > 1 {
                let def_before = self.obj(id).def.clone();
                let mut head = ab.clone();
                let rest = head.nodes.split_off(1);
                self.exec_sync(&head, src, controller, ctx.clone());
                if !Arc::ptr_eq(&def_before, &self.obj(id).def) {
                    let mut tail = ab.clone();
                    tail.nodes = rest;
                    self.exec_sync(&tail, src, controller, ctx);
                }
            } else {
                self.exec_sync(&ab, src, controller, ctx);
            }
            self.tail.entering_now.retain(|&x| x != id);
            updates.extend(self.entry_repls_created_since(&before, id));
            if updates.is_empty() && !Arc::ptr_eq(&self.obj(id).def, &cur_def) {
                cur_def = self.obj(id).def.clone();
                if !self.entry_lost_now(id) {
                    updates.extend(entry_self_updates(&cur_def).into_iter().map(|ab| (id, ab)));
                }
            }
        }
        self.form_entered(id);
        self.choose_battle_protector(id);
        self.compleated_entered(id);
    }

    /// 「横置进场」和别处来的「不横置进场」（Spelunking）同时适用：横不横置由操控者排先后定（616.1）。
    /// 场上有看「横置进场」的触发（Amulet of Vigor：横置进场就重置，两张护身符能多产一轮法术力）时才有得选，
    /// 这时问他（事件当下问，crate::suspend）；选项按默认顺序摆（照选项顺序答＝不横置进场），没有就照默认排。
    fn entry_tap_order(&mut self, id: ObjectId, controller: PlayerId, updates: Vec<(ObjectId, Ability)>) -> Vec<(ObjectId, Ability)> {
        use crate::card::Effect;
        let has = |ab: &Ability, untap: bool| ab.nodes.iter().any(|n| if untap { matches!(n.effect, Effect::Untap { .. }) } else { matches!(n.effect, Effect::Tap { .. }) });
        let tapper = updates.iter().find(|(_, ab)| has(ab, false)).map(|(s, _)| *s);
        let untapper = updates.iter().find(|(s, ab)| has(ab, true) && Some(*s) != tapper).map(|(s, _)| *s);
        let (Some(tapper), Some(untapper)) = (tapper, untapper) else { return updates };
        if !self.entering_tapped_watched() {
            return updates;
        }
        let srcs: Vec<ObjectId> = updates.iter().map(|(s, _)| *s).filter(|s| *s == tapper || *s == untapper).fold(Vec::new(), |mut v, s| {
            if !v.contains(&s) {
                v.push(s);
            }
            v
        });
        let n = srcs.len();
        let d = crate::decision::Decision::PickOptions {
            player: controller,
            source: Some(id),
            purpose: crate::decision::Purpose::ReplacementOrder,
            options: srcs.iter().map(|&s| crate::decision::Opt::Source(s)).collect(),
            min: n,
            max: n,
        };
        let Some(crate::decision::Action::PickOptions { picks }) = self.mid_ask(d) else { return updates };
        let order: Vec<ObjectId> = picks.iter().filter_map(|&i| srcs.get(i).copied()).collect();
        let mut updates = updates;
        // 只调这两条的先后，其余替代原地不动
        let slots: Vec<usize> = (0..updates.len()).filter(|&i| order.contains(&updates[i].0)).collect();
        let mut picked: Vec<(ObjectId, Ability)> = slots.iter().map(|&i| updates[i].clone()).collect();
        picked.sort_by_key(|(s, _)| order.iter().position(|o| o == s));
        for (slot, u) in slots.into_iter().zip(picked) {
            updates[slot] = u;
        }
        updates
    }

    /// 场上有没有「永久物横置进场时」的触发（Amulet of Vigor、Tiller Engine）。
    fn entering_tapped_watched(&self) -> bool {
        use crate::card::filter::valid::Prop;
        self.ability_sources().into_iter().filter(|&s| self.obj(s).zone == Zone::Battlefield).any(|s| {
            self.obj(s).def.triggers.iter().any(|t| match &t.mode {
                crate::card::TriggerMode::ChangesZone { destination: Some(d), valid: Some(v), .. } | crate::card::TriggerMode::ChangesZoneAll { destination: Some(d), valid: Some(v), .. } => {
                    d.contains(&Zone::Battlefield) && v.alts.iter().any(|a| a.props.contains(&Prop::Tapped))
                }
                _ => false,
            })
        })
    }

    /// 进场替代执行途中新造出来的效果，若带着作用于这同一次进场的替代（火花复本「复制之外另带一个指示物进场」），
    /// 也套在这次进场上（614.12）：它们在这张牌进场之前就存在了。
    fn entry_repls_created_since(&self, before: &[ObjectId], id: ObjectId) -> Vec<(ObjectId, Ability)> {
        let mut out = Vec::new();
        for s in self.ability_sources() {
            if s == id || before.contains(&s) {
                continue;
            }
            let ctl = self.obj(s).controller;
            for r in self.repls(s).iter() {
                let (ReplEvent::Moved { destination: Some(d), valid, .. }, ReplAction::Updated(ab)) = (&r.event, &r.action) else { continue };
                if d.contains(&Zone::Battlefield) && r.condition.is_none() && valid.as_ref().is_some_and(|v| self.card_matches(v, id, s, ctl)) {
                    out.push((s, ab.clone()));
                }
            }
        }
        out
    }

    /// 下一条要套的换区替代。几个不同来源的「改为……」都适用时（Rest in Peace 与 Kalitas、Leyline of the Void 与
    /// Wheel of Sun and Moon），按 616.1 由受影响的牌的操控者（不在战场上的是拥有者）选先套哪一条：事件当下问（crate::suspend）。
    fn next_move_replacement(&mut self, id: ObjectId, from: Zone, to: Zone, applied: &[(ObjectId, usize)], discard: bool, face: crate::faces::EnterAs) -> Option<(ObjectId, usize, ReplAction)> {
        let all = self.move_replacements(id, from, to, applied, discard, face);
        let first = all.first()?.clone();
        let mut srcs: Vec<ObjectId> = Vec::new();
        for (s, _, a) in &all {
            if *s != id && matches!(a, ReplAction::Instead(_)) && !srcs.contains(s) {
                srcs.push(*s);
            }
        }
        if srcs.len() < 2 || !matches!(first.2, ReplAction::Instead(_)) || first.0 == id {
            return Some(first);
        }
        let o = self.obj(id);
        let chooser = if from == Zone::Battlefield { o.controller } else { o.owner };
        let n = srcs.len();
        let d = crate::decision::Decision::PickOptions {
            player: chooser,
            source: Some(id),
            purpose: crate::decision::Purpose::ReplacementOrder,
            options: srcs.iter().map(|&s| crate::decision::Opt::Source(s)).collect(),
            min: n,
            max: n,
        };
        let pick = match self.mid_ask(d) {
            Some(crate::decision::Action::PickOptions { picks }) => picks.first().and_then(|&i| srcs.get(i)).copied(),
            _ => None,
        };
        let Some(src) = pick else { return Some(first) };
        all.into_iter().find(|(s, _, a)| *s == src && matches!(a, ReplAction::Instead(_))).or(Some(first))
    }

    /// 此刻适用的换区替代，按来源的时间戳排。
    fn move_replacements(&self, id: ObjectId, from: Zone, to: Zone, applied: &[(ObjectId, usize)], discard: bool, face: crate::faces::EnterAs) -> Vec<(ObjectId, usize, ReplAction)> {
        let mut out = Vec::new();
        // 以背面进场（双面牌下地面、转化牌背面朝上放进来）：它自己的进场替代看进场那一面（614.12），
        // 不看还在手里/坟场时的正面：碎颅关隘「可付 3 点生命，否则横置进场」写在背面上
        let entering_back = (to == Zone::Battlefield && face == crate::faces::EnterAs::Back)
            .then(|| self.back_of(id))
            .flatten()
            .filter(|b| !Arc::ptr_eq(b, &self.obj(id).def));
        let mut sources: Vec<ObjectId> = self.ability_sources().into_iter().filter(|&s| !self.chars(s).abilities_removed).collect();
        // 在坟场里起作用的（crate::triggers::params）
        sources.extend(self.trx_graveyard_repl_sources());
        // 自己的进场替代：牌还没进场就要生效（614.12）
        if !sources.contains(&id) {
            sources.push(id);
        }
        sources.sort_by_key(|&s| self.obj(s).timestamp);
        // 它在战场上会失去异能（血月下的非基本地、谦卑下的生物）：自己的进场替代没等生效就没了（614.12），
        // 横置进场的地照常未横置进场、不用付生命
        // 以背面进场的按背面看（模态双面地的地面）
        // 面朝下进场（显化、斗篷、Ixidron 之类放面朝下的）：进场那一份是没有异能的 2/2，正面的进场替代不适用（708.3、614.12）
        let own_lost = to == Zone::Battlefield
            && from != Zone::Battlefield
            && (face == crate::faces::EnterAs::FaceDown || self.entry_abilities_lost(id, entering_back.as_deref()));
        // 别的来源的「某类牌将进场时」也按进场那一面判（围护僧侣不放逐转化进场的阿耶尼背面：进场的是鹏洛客不是生物）
        let back_chars = entering_back.as_deref().map(crate::statics::layers::Characteristics::printed);
        for src in sources {
            let o = self.obj(src);
            let mut list = match &entering_back {
                Some(b) if src == id => std::borrow::Cow::Owned(b.replacements.clone()),
                _ => self.repls(src),
            };
            // 编号照旧排（替代记账按编号），只是自己那几条不再适用；战场上的静态能力另外赋予的照样算
            let own_dead = if src == id && own_lost { list.len() } else { 0 };
            // 进场的牌自己：战场上的静态能力会赋予它的进场替代也算（614.12）
            if src == id && to == Zone::Battlefield {
                let extra = self.repls_prospective(id);
                if !extra.is_empty() {
                    list.to_mut().extend(extra);
                }
            }
            for (idx, r) in list.iter().enumerate() {
                if idx < own_dead || applied.contains(&(src, idx)) || self.replacing.contains(&(src, idx)) {
                    continue;
                }
                let ReplEvent::Moved { origin, destination, valid } = &r.event else { continue };
                let self_only = valid.as_ref().is_some_and(|v| v.is_self_only());
                // 「此牌从任何地方进坟场时，改为……」（Blightsteel Colossus、Progenitus：没写来处的自身进坟场替代）在哪个区都起作用
                let anywhere_to_grave = self_only && to == Zone::Graveyard && origin.is_none();
                if src == id && !(self_only && to == Zone::Battlefield) && !anywhere_to_grave && !r.zones.contains(&o.zone) {
                    continue;
                }
                if src != id && !r.zones.contains(&o.zone) {
                    continue;
                }
                if origin.as_ref().is_some_and(|z| !z.contains(&from)) || destination.as_ref().is_some_and(|z| !z.contains(&to)) {
                    continue;
                }
                if let Some(v) = valid {
                    if !self.card_matches_with(v, id, src, o.controller, back_chars.as_ref()) {
                        continue;
                    }
                }
                // 替代的条件（弃牌、咒语结算、做这件事的是谁……，crate::triggers::params）
                if r.condition.as_ref().is_some_and(|c| !self.trx_move_repl_ok(c, src, id, discard)) {
                    continue;
                }
                out.push((src, idx, r.action.clone()));
            }
        }
        out
    }

    /// 造成伤害（120）。保护与防止在这里；系命、死触随伤害一起生效（702.15、702.2）。
    pub(crate) fn deal_damage(&mut self, source: ObjectId, target: Target, amount: i32, combat: bool) {
        if amount <= 0 {
            return;
        }
        self.mask_flip(source);
        if let Target::Object(t) = target {
            self.mask_flip(t);
        }
        // 这一段里来源按「伤害来源」的颜色看（Ghostly Flame，crate::statics）
        let prev = self.enter_damage_source(source);
        self.deal_damage_as_source(source, target, amount, combat);
        self.stx.damage_colorless = prev;
    }

    fn deal_damage_as_source(&mut self, source: ObjectId, target: Target, amount: i32, combat: bool) {
        // 「改为对……造成」的转移（效果长尾，crate::effects::extra）；「不能被转移」的伤害不适用（效果给的，或它有「伤害不能被转移」）
        let fixed = matches!(target, Target::Object(t) if self.is_on_battlefield(t) && self.has_keyword(t, &Keyword::NoRedirect));
        let redirectable = !self.fxp.no_redirect && !fixed;
        if redirectable && self.tail_redirect_damage(source, target, amount, combat) {
            return;
        }
        // 「接下来 n 点改为对……造成」（选择与流程第三轮，effects::flow3）
        // 几条「接下来 1 点」各套一次（Shaman en-Kor 起动两次转走 2 点）：每次套掉一条，剩下的再找下一条
        let mut amount = amount;
        while redirectable && amount > 0 {
            let left = self.flow3_split_damage(source, target, amount, combat);
            if left == amount {
                break;
            }
            amount = left;
        }
        if amount <= 0 {
            return;
        }
        // 「伤害不能被防止」（效果长尾）
        let preventable = !self.tail_cant_prevent(source, target, combat) && !self.fxp_cant_prevent();
        if let Target::Object(id) = target {
            if !self.is_on_battlefield(id) {
                return;
            }
            if preventable && self.protected_from(id, source) {
                self.emit(Event::DamagePrevented { source, target, amount });
                return;
            }
        }
        if let Target::Player(p) = target {
            if preventable && self.player_protected_from(p, source) {
                self.emit(Event::DamagePrevented { source, target, amount });
                return;
            }
        }
        if preventable && (self.damage_prevented(source, target, combat, amount) || self.kw_prevents_damage(source, target, combat)) {
            self.emit(Event::DamagePrevented { source, target, amount });
            return;
        }
        // 防止伤害的护盾（615.7）、吸收（702.64）
        let amount = if preventable {
            let left = self.fx_prevent(target, amount, combat);
            self.absorb(target, left)
        } else {
            amount
        };
        if amount <= 0 {
            return;
        }
        // 改伤害数量、改成别的事的替代效果
        let amount = self.replace_amount(crate::keywords::ReplQuery::Damage { source, target, combat }, amount);
        if amount <= 0 {
            return;
        }
        if let Target::Player(p) = target {
            if self.player(p).lost {
                return;
            }
        }
        // 护盾指示物（crate::rule_counters）：防止都过了，这笔伤害改为移去一个护盾
        if matches!(target, Target::Object(id) if self.rc_shield_instead_of_damage(id)) {
            return;
        }
        // 侵染、凋零改成指示物；下毒另给毒性指示物
        let handled = self.keyword_damage(source, target, amount, combat);
        match target {
            _ if handled => {}
            Target::Player(p) => {
                // 伤害造成的失去生命也过替代（「伤害不会让你的生命低于 1」，crate::triggers::params）
                // 生命不能改变（白金帝王）：伤害照样造成（系命等照常），只是不失去生命（119.7）
                let loss = if self.stx_life_locked(p, false) { 0 } else { self.trx_life_loss(p, amount, true) };
                self.player_mut(p).life = self.player(p).life.saturating_sub(loss);
                let life = self.player(p).life;
                self.emit(Event::Damage { source, target, amount, combat });
                if loss > 0 {
                    self.emit(Event::LifeChanged { player: p, delta: -loss, life });
                }
            }
            Target::Object(id) => {
                if self.is_creature(id) {
                    self.obj_mut(id).damage = self.obj(id).damage.saturating_add(amount);
                    if self.has_keyword(source, &Keyword::Deathtouch) {
                        self.obj_mut(id).deathtouched = true;
                    }
                }
                self.damage_to_form(id, amount);
                self.emit(Event::Damage { source, target, amount, combat });
            }
        }
        if self.has_keyword(source, &Keyword::Lifelink) {
            let controller = self.obj(source).controller;
            // 战斗伤害同时造成：同一来源的系命攒成一次得生命（crate::combat）
            if let Some(batch) = self.kw.lifelink_batch.as_mut() {
                match batch.iter_mut().find(|(s, _, _)| *s == source) {
                    Some(e) => e.2 = e.2.saturating_add(amount),
                    None => batch.push((source, controller, amount)),
                }
            } else {
                self.gain_life(controller, amount);
            }
        }
    }

    fn damage_prevented(&self, source: ObjectId, target: Target, combat: bool, amount: i32) -> bool {
        // 替代的条件（出现条件、伤害量……）按这笔伤害判断（crate::triggers::params）
        let ctx = TriggerCtx { card: Some(source), target: Some(target), amount, ..TriggerCtx::default() };
        self.ability_sources().into_iter().any(|src| {
            let o = self.obj(src);
            !self.chars(src).abilities_removed
                && self.repls(src).iter().any(|r| {
                    let ReplEvent::DamageDone { source: vs, target: vt, combat: c } = &r.event else { return false };
                    r.action == ReplAction::Prevent
                        && r.condition.as_ref().map_or(true, |cd| self.condition_at(cd, src, o.controller, o.kicked, o.x, &ctx))
                        && c.map_or(true, |c| c == combat)
                        && vs.as_ref().map_or(true, |v| self.card_matches(v, source, src, o.controller))
                        && vt.as_ref().map_or(true, |v| self.target_matches(v, target, src, o.controller))
                })
        })
    }

    /// AI 推演用：`source` 对 `target` 造成的伤害会不会整笔被防止，保护（702.16e）、「防止……造成的伤害」的替代、
    /// 关键字带的防伤。和 [`Self::deal_damage_as_source`] 走同一组判断；只挡一部分的护盾、转移不算。
    pub fn damage_would_be_prevented(&self, source: ObjectId, target: Target, combat: bool) -> bool {
        if self.tail_cant_prevent(source, target, combat) {
            return false;
        }
        let protected = match target {
            Target::Object(id) => self.protected_from(id, source),
            Target::Player(p) => self.player_protected_from(p, source),
        };
        protected || self.damage_prevented(source, target, combat, 1) || self.kw_prevents_damage(source, target, combat)
    }

    pub(crate) fn gain_life(&mut self, p: PlayerId, n: i32) {
        // 军团没有生命可加（crate::seat::horde）
        if n <= 0 || self.player(p).lost || self.is_horde(p) || self.cant_gain_life(p) || self.stx_life_locked(p, true) {
            return;
        }
        let n = self.replace_amount(crate::keywords::ReplQuery::Life { player: p }, n);
        if n <= 0 {
            return;
        }
        self.player_mut(p).life = self.player(p).life.saturating_add(n);
        let life = self.player(p).life;
        self.emit(Event::LifeChanged { player: p, delta: n, life });
    }

    pub(crate) fn lose_life(&mut self, p: PlayerId, n: i32) {
        let lost = self.lose_life_quiet(p, n);
        self.harm_note_life_loss(p, lost);
    }

    /// 失去生命、不记到谁名下（付生命当费用走这里，见 [`Game::harm_dealt`]）。返回实际失去多少。
    pub(crate) fn lose_life_quiet(&mut self, p: PlayerId, n: i32) -> i32 {
        if n <= 0 || self.player(p).lost || self.stx_life_locked(p, false) {
            return 0;
        }
        let n = self.trx_life_loss(p, n, false);
        if n <= 0 {
            return 0;
        }
        self.player_mut(p).life = self.player(p).life.saturating_sub(n);
        let life = self.player(p).life;
        self.emit(Event::LifeChanged { player: p, delta: -n, life });
        n
    }

    /// 抓一张；牌库空了就记下，下一次状态动作检查时判负（704.5b）。
    /// 抓 n 张：对局中所有「抓牌」都从这里进（抓牌步骤、效果、费用、谋略、征募、学习……）。
    /// 「一次抓几张」的替代（量子设谜者多抓一张、施舍收集者各抓一张）在这里套；单张的替代与挖掘在 [`Self::draw`] 里套。
    /// 别在别处直接循环调 draw()：那样会绕过整批替代（11-08 抓牌步骤少抓的根因）。开局与调度的抓牌不是对局中的抓牌，不走这里。
    pub(crate) fn draw_cards(&mut self, p: PlayerId, n: i32) {
        for _ in 0..self.trx_draw_cards(p, n) {
            self.draw(p);
        }
    }

    pub(crate) fn draw(&mut self, p: PlayerId) {
        // 挖掘：每次要抓牌都可以改为挖掘（702.52a），效果让你抓的也算（crate::keywords）
        if !self.stx_cant_draw(p) && self.dredge_instead_of_draw(p) {
            return;
        }
        self.draw_undredged(p);
    }

    /// 不再问挖掘的抓牌（抓牌步骤那一抓已经问过、选了不挖）。
    pub(crate) fn draw_undredged(&mut self, p: PlayerId) {
        if self.stx_cant_draw(p) || self.replace_draw(p) {
            return;
        }
        // 「从牌库底抓牌」（给牌手的关键字）
        let from_bottom = self.player_has(p, &crate::card::Keyword::DrawFromBottom);
        let next = if from_bottom { self.player(p).library.first().copied() } else { self.player(p).library.last().copied() };
        match next {
            Some(top) => {
                if let Some(new_id) = self.move_object(top, Zone::Hand, MoveOpts::default()) {
                    self.emit(Event::Drew { player: p, card: new_id });
                }
            }
            None => self.player_mut(p).drew_from_empty = true,
        }
    }

    pub(crate) fn add_counters(&mut self, id: ObjectId, kind: CounterKind, n: i32) {
        // 脚本占位词（ExistingCounter……）不是指示物：读牌时已经拦下，这里是最后一道闸
        debug_assert!(!kind.is_placeholder(), "占位词 {kind:?} 被当成指示物放置");
        if n <= 0 || kind.is_placeholder() || self.obj(id).zone == Zone::Gone || self.stx_cant_put_counter(id, &kind) {
            return;
        }
        let n = if self.obj(id).zone == Zone::Battlefield { self.replace_amount(crate::keywords::ReplQuery::Counter { card: id, kind: &kind }, n) } else { n };
        // 「这种指示物不能多于 n 个」（crate::statics）
        let n = self.stx_counter_room(id, &kind).map_or(n, |room| n.min(room));
        if n <= 0 {
            return;
        }
        // 饱和加：衔尾蔓蛇一类指数叠法会冲过 i32 上限，绕成负数后防御力为负、整排生物被状态动作送进坟场
        let e = self.obj_mut(id).counters.entry(kind.clone()).or_insert(0);
        *e = e.saturating_add(n);
        if kind.keyword().is_some() && self.obj(id).zone == Zone::Battlefield {
            let ts = self.next_timestamp();
            self.tail.counter_stamps.insert((id, kind.clone()), ts);
        }
        // 放逐区里有延缓的牌放上计时指示物就是延缓中（702.62b）：不管是延缓放逐的、带着指示物放逐的还是事后放上的（第十博士）
        if self.obj(id).zone == Zone::Exile && kind == CounterKind::Named("TIME".into()) && self.chars(id).keywords.iter().any(|k| matches!(k, Keyword::Suspend(..))) {
            self.obj_mut(id).ext.suspended = true;
        }
        self.emit(Event::CountersAdded { card: id, kind, amount: n });
    }

    /// 进场时带上的指示物也是「放上」（122.6）：照样过替代（硬化鳞片、倍产季）、禁令与触发。
    /// 没有正在结算的咒语或异能时，以进场的这张牌自己的进场替代为起因，「只限效果」的替代照样适用。
    pub(crate) fn add_entering_counters(&mut self, id: ObjectId, kind: CounterKind, n: i32) {
        let own = self.current_cause().is_none();
        if own {
            self.track.acting.push(id);
        }
        self.add_counters(id, kind, n);
        if own {
            self.track.acting.pop();
        }
    }

    pub(crate) fn remove_counters(&mut self, id: ObjectId, kind: CounterKind, n: i32) {
        if self.obj(id).zone == Zone::Battlefield && self.trx_counter_removal_prevented(id, &kind) {
            return;
        }
        let have = self.obj(id).counters.get(&kind).copied().unwrap_or(0);
        let n = n.min(have);
        if n <= 0 {
            return;
        }
        let left = have - n;
        if left == 0 {
            self.obj_mut(id).counters.remove(&kind);
        } else {
            self.obj_mut(id).counters.insert(kind.clone(), left);
        }
        self.emit(Event::CountersRemoved { card: id, kind, amount: n });
    }

    /// 重生（701.15）：横置、移除伤害、移出战斗。
    pub(crate) fn regenerate_in_place(&mut self, id: ObjectId) {
        self.cnt_note_regenerated(id);
        let o = self.obj_mut(id);
        o.damage = 0;
        o.deathtouched = false;
        self.tap(id);
        if let Some(c) = self.combat.as_mut() {
            c.attackers.retain(|(a, _)| *a != id);
            c.blocks.retain(|(b, a)| *b != id && *a != id);
        }
    }

    /// 消灭（701.8）：不灭的不理会；有重生护盾就改为重生（横置、移除伤害、移出战斗，701.15）。
    pub(crate) fn destroy(&mut self, id: ObjectId) {
        if !self.is_on_battlefield(id) || self.has_keyword(id, &Keyword::Indestructible) {
            return;
        }
        // 「如果将被消灭，改为……」（crate::triggers::params）
        if self.trx_replace_destroy(id) {
            return;
        }
        // 护盾指示物（crate::rule_counters）
        if self.rc_shield_instead_of_destroy(id) {
            return;
        }
        if self.umbra_armor_saves(id) {
            return;
        }
        if self.obj(id).regen_shields > 0 && !self.tail_cant_regenerate(id) && !self.fxp_no_regen(id) {
            self.obj_mut(id).regen_shields -= 1;
            self.regenerate_in_place(id);
            // 「它这样重生时……」（重生护盾带的附加效果，effects/flow_rare.rs）
            self.flow3_on_regenerated(id);
            return;
        }
        let was_creature = self.is_creature(id);
        let by = self.trx_cause_controller();
        if let Some(new_id) = self.move_object(id, Zone::Graveyard, MoveOpts::default()) {
            self.emit(Event::Destroyed { card: id, by });
            if was_creature && self.obj(new_id).zone == Zone::Graveyard {
                self.emit(Event::Died { card: id });
            }
        }
    }

    /// 牺牲（701.17）：不灭也挡不住。
    pub(crate) fn sacrifice(&mut self, id: ObjectId) {
        if !self.is_on_battlefield(id) || self.stx_cant_sacrifice(id) || self.stx_cause_blocks(crate::card::statics::restrictions::ByCause::Sacrifice, Some(id), Some(self.obj(id).controller)) {
            return;
        }
        let was_creature = self.is_creature(id);
        let player = self.obj(id).controller;
        if let Some(new_id) = self.move_object(id, Zone::Graveyard, MoveOpts::default()) {
            self.emit(Event::Sacrificed { card: id, player });
            if was_creature && self.obj(new_id).zone == Zone::Graveyard {
                self.emit(Event::Died { card: id });
            }
        }
    }

    /// 异能要产的衍生物定义。衍生物脚本是随牌编译的（`CardDef::tokens`），先看来源自己的；
    /// 来源的这条异能是借来的（「具有那张牌的所有起动式异能」的张扬嗅探客借牌库顶克仑可、复制品获得的异能、
    /// 「获得目标生物的起动式异能」）时，来源自己的牌上没有那个脚本：到本局别的牌（异能原本那张）上找。
    pub(crate) fn token_def(&self, src: ObjectId, script: impl AsRef<str>) -> Option<Arc<CardDef>> {
        let script = script.as_ref();
        let o = self.obj(src);
        o.def
            .tokens
            .get(script)
            .or_else(|| o.card.tokens.get(script))
            .or_else(|| self.objects.iter().find_map(|x| x.def.tokens.get(script).or_else(|| x.card.tokens.get(script))))
            .cloned()
    }

    /// 将产生 `n` 个这种衍生物：套上产生衍生物的替代（翻倍、「另外再产生一个……」）后实际产生几个。
    /// 每条产生衍生物的路径（含复制品、孵化、集群……）都先过这里，再逐个 create_token。
    pub(crate) fn token_count(&mut self, owner: PlayerId, def: &CardDef, n: i32) -> i32 {
        self.replace_amount(crate::keywords::ReplQuery::Token { player: owner, def }, n)
    }

    /// 产生衍生复制品（复制某个对象或某张牌而来的衍生物）：记下造出它的那张牌（[`Game::clone_origin`]）。
    /// 各条复制路径（复制永久物、按牌名复制、子嗣／多重、涂油保存／永生、安可、群聚……）都走这里，别直接调 create_token。
    pub(crate) fn create_token_copy(&mut self, owner: PlayerId, def: Arc<CardDef>, tapped: bool, creator: ObjectId) -> Option<ObjectId> {
        let id = self.create_token(owner, def, tapped)?;
        self.kw.clone_origin.insert(id, creator);
        Some(id)
    }

    /// 战场上还放得下衍生物吗（[`crate::state::PERMANENT_CAP`]；推演副本更低，见 [`crate::state::PermanentCap`]）。放不下时每步记一次 [`Event::TokenCapReached`]。
    fn token_room(&mut self, owner: PlayerId) -> bool {
        let cap = self.permanent_cap.0;
        if self.battlefield.len() < cap {
            return true;
        }
        let here = (self.turn, self.step);
        if self.kw.token_cap_noted != Some(here) {
            self.kw.token_cap_noted = Some(here);
            self.emit(Event::TokenCapReached { player: owner, cap: cap as u32 });
        }
        false
    }

    /// 这个衍生复制品是哪张牌造出来的（不是「它复制了谁」）；普通衍生物、非衍生物为空。
    pub fn clone_origin(&self, token: ObjectId) -> Option<ObjectId> {
        self.kw.clone_origin.get(&token).copied()
    }

    /// 产生一个衍生物。战场已满上限（[`crate::state::PERMANENT_CAP`]）个永久物时不产生，返回 `None`（触发、同一效果的其余部分照常）。
    pub(crate) fn create_token(&mut self, owner: PlayerId, def: Arc<CardDef>, tapped: bool) -> Option<ObjectId> {
        let _t = mtg_meter::span("造衍生物");
        if !self.token_room(owner) {
            return None;
        }
        let id = self.create_token_object(owner, def);
        self.obj_mut(id).tapped = tapped;
        // 「改为在你的操控下产生」（crate::replacement）
        if let Some(p) = self.token_control_swap(id) {
            self.obj_mut(id).controller = p;
        }
        // 在战场上会失去异能的衍生物（血月下横置地的衍生复制品）：自己的进场替代不生效（614.12）
        let own_lost = self.entry_lost_now(id);
        let mut updates: Vec<(ObjectId, Ability)> = self
            .obj(id)
            .def
            .replacements
            .iter()
            .filter_map(|r| match (&r.event, &r.action) {
                (ReplEvent::Moved { destination: Some(d), .. }, ReplAction::Updated(ab)) if !own_lost && d.contains(&Zone::Battlefield) => Some((id, ab.clone())),
                _ => None,
            })
            .collect();
        // 别的永久物的进场替代（横置进场……）也管衍生物（crate::replacement）
        updates.extend(self.token_entry_updates(id));
        self.entering(id, updates);
        // 一批里的：等整批摆好再算层、发事件（end_token_batch）
        if let Some(batch) = self.token_batch.as_mut() {
            batch.push(id);
            return Some(id);
        }
        // 同 move_object：进场触发看层算过的样子（603.6d）
        self.refresh();
        self.announce_token(id);
        Some(id)
    }

    fn announce_token(&mut self, id: ObjectId) {
        let name = self.obj(id).def.name.clone();
        self.emit(Event::TokenCreated { card: id, name: name.clone() });
        self.emit(Event::ZoneChanged { from: id, to: id, card: name, from_zone: Zone::Gone, to_zone: Zone::Battlefield });
    }

    /// 同一个效果一次造好几个衍生物（同时进场，603.6a）：范围里造的先全部摆上战场，结束时按层只算一遍，
    /// 再逐个发进场事件：每个都看得见同批的其余几个进场。以前每造一个就整套重算一遍层（几百个是平方级），
    /// 先造的看得见后造的、后造的看不见先造的。可以嵌套，最外层的 end 才发。返回值原样交给 [`Game::end_token_batch`]。
    pub(crate) fn begin_token_batch(&mut self) -> bool {
        if self.token_batch.is_some() {
            return false;
        }
        self.token_batch = Some(Vec::new());
        self.kw.token_extra_done.clear();
        true
    }

    pub(crate) fn end_token_batch(&mut self, opened: bool) {
        if !opened {
            return;
        }
        let made = self.token_batch.take().unwrap_or_default();
        self.kw.token_extra_done.clear();
        if made.is_empty() {
            return;
        }
        self.refresh();
        for id in made {
            if self.obj(id).zone == Zone::Battlefield {
                self.announce_token(id);
            }
        }
    }

    /// Illusionary Mask：没翻回正面前，横置、造成或受到伤害时改为先翻回正面。
    pub(crate) fn mask_flip(&mut self, id: ObjectId) {
        if !self.mem.mask_flip.is_empty() && self.mem.mask_flip.remove(&id) {
            self.turn_face_up(id);
        }
    }

    pub(crate) fn tap(&mut self, id: ObjectId) {
        // 「不能成为横置」的替代效果（Ood Sphere）
        if self.tap_prevented(id, false) {
            return;
        }
        self.tap_unchecked(id);
    }

    /// 不查「不能成为横置」直接横置（宣告进攻者那一步先自己按「是宣告进攻」查过）。
    pub(crate) fn tap_unchecked(&mut self, id: ObjectId) {
        if self.is_on_battlefield(id) && !self.obj(id).tapped {
            self.mask_flip(id);
            self.obj_mut(id).tapped = true;
            // 进场替代的「横置进场」是带着横置状态进场，不是「成为横置」（不会触发「每当一个生物成为横置时」：
            // 盲目服从下对手的生物进场被别动消灭、真相束环抓牌，都是这里多发了事件）
            if self.tail.entering_now.contains(&id) {
                return;
            }
            self.emit(Event::Tapped { card: id });
        }
    }

    pub(crate) fn untap(&mut self, id: ObjectId) {
        if self.is_on_battlefield(id) && self.obj(id).tapped {
            // 眩晕指示物（crate::rule_counters）：重置步骤、效果、费用的重置都算
            if self.rc_stun_instead_of_untap(id) {
                return;
            }
            self.obj_mut(id).tapped = false;
            self.emit(Event::Untapped { card: id });
        }
    }

    /// 同步执行一条不需要问人的异能（替代效果里的 ReplaceWith）。
    pub(crate) fn exec_sync(&mut self, ab: &Ability, source: ObjectId, controller: PlayerId, ctx: TriggerCtx) {
        let item = StackItem {
            card: None,
            source,
            controller,
            ability: Some(Arc::new(ab.clone())),
            targets: vec![],
            x: self.obj(source).x,
            kicked: self.obj(source).kicked,
            ctx,
            optional: false,
        };
        // 可能发生在另一次结算中途：别动那次结算的进度
        let saved = self.progress;
        self.track.acting.push(source);
        for node in &ab.nodes {
            if node.condition.as_ref().is_some_and(|c| !self.condition_holds(c, &item)) {
                continue;
            }
            self.progress = 0;
            let _ = self.exec_node(node, &item, None);
            self.refresh();
        }
        self.track.acting.pop();
        self.progress = saved;
    }
}

/// 牌自己的进场替代（`ETBReplacement:Other`、「横置进场」、进场时选……）：以复制品进场后按复制来的定义再套一遍用。
/// 「以……的复制品进场」本身不算（707.9 复制完不再复制）。
fn entry_self_updates(def: &CardDef) -> Vec<Ability> {
    def.replacements
        .iter()
        .filter_map(|r| match (&r.event, &r.action) {
            (ReplEvent::Moved { destination: Some(d), valid, .. }, ReplAction::Updated(ab))
                if d.contains(&Zone::Battlefield) && valid.as_ref().map_or(true, |v| v.is_self_only()) && r.condition.is_none() && !ab.nodes.iter().any(|n| matches!(&n.effect, crate::card::Effect::Obj(e) if matches!(e.as_ref(), crate::effects::objects::ObjEffect::Clone { on_entry: true, .. }))) =>
            {
                Some(ab.clone())
            }
            _ => None,
        })
        .collect()
}
