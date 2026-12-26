//! 换区的附加项：进场带指示物、在谁的操控下、结附着、以转化状态、面朝下放逐、进牌库第几张、
//! 直到来源离场、进场后套上的持续效果；以及从指定牌手的区里挑牌、随机挑、群体换区后洗牌。

use crate::card::effects::misc::{EntryOpts, FetchSpec, MoveAllSpec, MoveSpec};
use crate::card::Who;
use crate::decision::{Action, Decision, EngineError, Purpose};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::pipeline::MoveOpts;
use crate::resolve::NodeResult;
use crate::state::{Game, StackItem, Target, Zone};

impl Game {
    fn tail_first_player(&mut self, w: &Who, item: &StackItem) -> Option<PlayerId> {
        self.one_player(w, item)
    }

    /// 按附加项把一张牌换到 `to`。返回新对象（真的到了 `to` 才算）。
    pub(crate) fn tail_enter(&mut self, id: ObjectId, to: Zone, opts: &EntryOpts, item: &StackItem) -> Option<ObjectId> {
        let o = self.obj(id);
        let owner = o.owner;
        let mut face = crate::faces::EnterAs::Front;
        if opts.transformed {
            // 不能转化的牌不换区（712.14a）
            if o.card.layout != crate::card::Layout::Transform {
                return None;
            }
            face = crate::faces::EnterAs::Back;
        }
        let controller = if to == Zone::Battlefield {
            Some(match &opts.controller {
                Some(w) => self.tail_first_player(w, item).unwrap_or(item.controller),
                None => self.fx.enter_controller.unwrap_or(owner),
            })
        } else {
            None
        };
        // 结附着进场：先找好要结附的对象，找不到的灵气不进场
        let attach = match &opts.attach_to {
            Some(w) => {
                // 灵气只挑它能结附的（写成筛选时可能有好几个）
                let enchant = self.obj(id).def.enchant().cloned();
                let ctl = controller.unwrap_or(item.controller);
                let mut hosts: Vec<ObjectId> = Vec::new();
                for t in self.who_objects(w, item) {
                    if !hosts.contains(&t) && self.is_on_battlefield(t) && t != id && enchant.as_ref().map_or(true, |v| self.card_matches(v, t, id, ctl)) {
                        hosts.push(t);
                    }
                }
                // 灵气不能结附有保护的、被禁止结附的（303.4f 只许合法的对象）
                if self.obj(id).def.is_aura() && hosts.len() > 1 {
                    let legal: Vec<ObjectId> = hosts.iter().copied().filter(|&t| !self.protected_from(t, id) && !self.stx_cant_attach(id, t)).collect();
                    if !legal.is_empty() {
                        hosts = legal;
                    }
                }
                // 合格的有好几个（AttachedTo$ 写成筛选：重缚、风暴使者……）：由进场后的操控者逐张选（303.4f）
                let t = if hosts.len() > 1 {
                    let d = Decision::PickCards { player: ctl, source: Some(id), purpose: Purpose::AuraHost, options: hosts.clone(), min: 1, max: 1 };
                    match self.mid_ask(d) {
                        Some(Action::PickCards { cards }) if cards.len() == 1 && hosts.contains(&cards[0]) => Some(cards[0]),
                        _ => hosts.first().copied(),
                    }
                } else {
                    hosts.first().copied()
                };
                if t.is_none() && self.obj(id).def.is_aura() {
                    return None;
                }
                t
            }
            None => None,
        };
        // 回场后才成为灵气的（StaticEffect$ 给它灵气类别和「结附于……」：原生林巨魔、青铜皮狮）：
        // 没有能结附的就留在原处不动（303.4g）
        let late_enchant = if to == Zone::Battlefield && attach.is_none() { self.tail_late_enchant(opts, item) } else { None };
        if let Some(v) = &late_enchant {
            if self.aura_hosts(id, v, controller.unwrap_or(item.controller)).is_empty() {
                return None;
            }
        }
        let lib_pos = opts.lib_pos.as_ref().map(|a| self.amount(a, item));
        let bottom = lib_pos == Some(-1);
        if opts.face_down_as.is_some() && to == Zone::Battlefield {
            face = crate::faces::EnterAs::FaceDown;
        }
        // 进战场的「带着指示物」、StaticEffect$（611.2e）、自定义面朝下、预设结附都在进场触发前就位（pipeline::move_object）
        let with: Vec<(crate::card::CounterKind, i32)> = if to == Zone::Battlefield { opts.counters.iter().map(|(k, n)| (k.clone(), self.entry_counter_amount(n, item, id))).collect() } else { vec![] };
        let pending_static = if to == Zone::Battlefield {
            opts.static_effect
                .as_ref()
                .filter(|_| opts.static_if.as_ref().map_or(true, |c| self.condition_holds(c, item)))
                .map(|st| (item.clone(), (**st).clone(), late_enchant.clone()))
        } else {
            None
        };
        let saved = std::mem::replace(&mut self.tail.enter_with, with);
        let saved_static = std::mem::replace(&mut self.tail.enter_static, pending_static);
        let saved_fd = std::mem::replace(&mut self.tail.enter_face_down_as, if to == Zone::Battlefield { opts.face_down_as.clone() } else { None });
        let saved_attach = std::mem::replace(&mut self.tail.enter_attach, if to == Zone::Battlefield { attach } else { None });
        let new = self.move_object(id, to, MoveOpts { tapped: opts.tapped, bottom, controller, face, attach_planned: attach.is_some(), ..MoveOpts::default() });
        self.tail.enter_with = saved;
        let static_unconsumed = self.tail.enter_static.is_some();
        self.tail.enter_static = saved_static;
        let fd_unconsumed = self.tail.enter_face_down_as.is_some();
        self.tail.enter_face_down_as = saved_fd;
        let attach_unconsumed = self.tail.enter_attach.is_some();
        self.tail.enter_attach = saved_attach;
        let entered_with = self.tail.entered_with.contains(&new.unwrap_or(id));
        self.tail.entered_with.clear();
        let new = new?;
        // 这个异能自己移走它记住的牌：记忆改记换区后的那张（crate::memory）
        self.remembered_moved_by(item.source, id, new);
        if self.obj(new).zone != to {
            return Some(new);
        }
        if fd_unconsumed {
            if let (Some((types, pt)), true) = (&opts.face_down_as, self.obj(new).form.face_down) {
                let def = crate::card::effects::misc::face_down_def(types, *pt).expect("编译时验过");
                self.set_face(new, std::sync::Arc::new(def));
            }
        }
        if let Some(n) = lib_pos.filter(|&n| n > 0 && !self.token_left_battlefield(new)) {
            // 牌库末尾是顶：从顶数第 n+1 张
            let lib = &mut self.player_mut(owner).library;
            lib.retain(|&c| c != new);
            let at = lib.len().saturating_sub(n as usize);
            lib.insert(at, new);
            self.emit_library_placed(new, false);
        }
        for (kind, n) in opts.counters.iter().filter(|_| !entered_with) {
            let n = self.entry_counter_amount(n, item, new);
            self.add_counters(new, kind.clone(), n);
        }
        if opts.noted_counters {
            let noted = self.memory(item.source).map(|m| m.noted_counters.clone()).unwrap_or_default();
            for (kind, n) in noted {
                self.add_counters(new, kind, n);
            }
        }
        if attach_unconsumed {
            if let Some(t) = attach {
                if self.is_on_battlefield(t) {
                    self.obj_mut(new).attached_to = Some(t);
                    self.emit(Event::Attached { card: new, to: t });
                }
            }
        }
        if opts.face_down {
            let who = if opts.may_look || opts.foretold.is_some() { vec![item.controller] } else { vec![] };
            self.tail.face_down.insert(new, who);
        }
        // 突变合成的永久物换区：其余各张跟着一起认（keywords::merge::split_siblings）
        let parts: Vec<ObjectId> = std::iter::once(new).chain(self.split_siblings(new).iter().copied()).collect();
        if opts.no_exiled_with {
            for &c in &parts {
                self.track.exiled_with.remove(&c);
            }
        }
        if opts.exiled_with_host {
            let host = self.effect_host(item.source);
            for &c in &parts {
                self.track.exiled_with.insert(c, host);
            }
        }
        if let Some(by_effect) = opts.foretold {
            let turn = self.turn;
            let e = &mut self.obj_mut(new).ext;
            e.foretold_turn = Some(turn);
            e.foretold_by_effect = by_effect;
            // 效果把牌预示了也算「你预示了一张牌」（702.143）
            self.trx_mechanic(crate::card::trigger::modes::Mechanic::Foretold, item.controller, Some(new), 0);
        }
        if static_unconsumed {
            if let Some(st) = opts.static_effect.as_ref().filter(|_| opts.static_if.as_ref().map_or(true, |c| self.condition_holds(c, item))) {
                self.tail_static_effect(item, st, new);
                // 套上之后它才是灵气：这时选结附什么（303.4f），不然状态动作马上把它送回坟场
                if let Some(v) = late_enchant.as_ref().filter(|_| self.is_on_battlefield(new) && self.obj(new).attached_to.is_none() && self.chars(new).types.has_subtype("Aura")) {
                    self.aura_host_pick(new, v);
                    self.refresh();
                }
            }
        }
        Some(new)
    }

    /// 进场后套上的持续效果里赋予的「结附于……」（这张牌回场后成为灵气）。
    /// 换区附带的指示物数。数里说的「记住的牌」就是正在换区的这张（先知阿兰多「放逐一张，放置等同其法术力值的计时指示物」
    /// 写成 RememberChanged＋Remembered$CardManaCost）：「记住换过区的」要等换区结束才记，这里先当它已记住再算。
    fn entry_counter_amount(&mut self, n: &crate::card::Amount, item: &StackItem, card: ObjectId) -> i32 {
        let t = Target::Object(card);
        let fresh = !self.memory(item.source).is_some_and(|m| m.remembered.contains(&t));
        if fresh {
            self.memory_mut(item.source).remembered.push(t);
        }
        let v = self.amount(n, item);
        if fresh {
            let r = &mut self.memory_mut(item.source).remembered;
            if let Some(i) = r.iter().rposition(|x| *x == t) {
                r.remove(i);
            }
        }
        v
    }

    fn tail_late_enchant(&self, opts: &EntryOpts, item: &StackItem) -> Option<crate::card::filter::valid::ValidExpr> {
        use crate::card::statics::{Mod, StaticDef};
        let st = opts.static_effect.as_ref().filter(|_| opts.static_if.as_ref().map_or(true, |c| self.condition_holds(c, item)))?;
        let StaticDef::Continuous { mods, .. } = &st.def else { return None };
        mods.iter().find_map(|m| match m {
            Mod::AddKeyword(crate::card::Keyword::Enchant(v)) => Some(v.clone()),
            _ => None,
        })
    }

    /// 进场后套上的持续效果（StaticEffect$）：一个命令区的效果对象，记住这张牌，它离场就结束。
    pub(crate) fn tail_static_effect(&mut self, item: &StackItem, st: &crate::card::StaticAbility, card: ObjectId) {
        self.tail_create_effect(item, vec![st.clone()], vec![], crate::card::duration::Duration::Permanent, vec![Target::Object(card)], Some(vec![Zone::Battlefield]));
    }

    pub(crate) fn tail_move(&mut self, m: &MoveSpec, item: &StackItem, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        let src = item.source;
        let mut answer = answer;
        // 可以改去别处（「由它的主人决定放在牌库顶或底」）
        let gate = self.alt_gate(&m.alt_if, item);
        let (to, opts) = match &m.alt {
            None => (m.to, std::borrow::Cow::Borrowed(&m.opts)),
            Some(_) if gate == Some(false) => (m.to, std::borrow::Cow::Borrowed(&m.opts)),
            Some((alt_zone, alt_pos, _)) if gate == Some(true) => {
                let mut o = m.opts.clone();
                o.lib_pos = alt_pos.clone().or(Some(crate::card::Amount::Fixed(0)));
                (*alt_zone, std::borrow::Cow::Owned(o))
            }
            Some((alt_zone, alt_pos, decider)) => {
                let who = decider.as_ref().and_then(|w| self.tail_first_player(w, item)).unwrap_or(item.controller);
                let primary = match answer.take() {
                    Some(Action::PickOptions { picks }) => picks == [0],
                    Some(a) => return Err(EngineError::Illegal(format!("要选去处，不能 {a:?}"))),
                    None => {
                        let moving: Vec<ObjectId> = self.who_to_move(&m.who, item, m.origin.as_deref()).into_iter().filter(|&o| self.obj(o).zone != Zone::Gone).collect();
                        if moving.is_empty() {
                            return Ok(NodeResult::Done);
                        }
                        self.tail.dest_subjects = moving;
                        let pos = |a: &Option<crate::card::Amount>| a.as_ref().map_or(0, |a| self.amount(a, item));
                        let options = crate::decision::Opt::destinations((m.to, pos(&m.opts.lib_pos)), (*alt_zone, pos(alt_pos)));
                        return Ok(NodeResult::Need(Decision::PickOptions { player: who, source: Some(src), purpose: Purpose::ChooseDestination, options, min: 1, max: 1 }));
                    }
                };
                if primary {
                    (m.to, std::borrow::Cow::Borrowed(&m.opts))
                } else {
                    let mut o = m.opts.clone();
                    o.lib_pos = alt_pos.clone().or(Some(crate::card::Amount::Fixed(0)));
                    (*alt_zone, std::borrow::Cow::Owned(o))
                }
            }
        };
        self.tail.dest_subjects.clear();
        let m = &MoveSpec { to, opts: opts.into_owned(), ..m.clone() };
        // 「直到来源离场」：结算时来源已经不在，什么也不做（610.3c）
        if m.opts.until_host_leaves && !self.is_on_battlefield(src) && !self.is_phased_out(src) {
            return Ok(NodeResult::Done);
        }
        let mut shuffle: Vec<PlayerId> = Vec::new();
        let mut objs = self.who_to_move(&m.who, item, m.origin.as_deref());
        if let Some(w) = &m.also {
            for o in self.who_to_move(w, item, m.origin.as_deref()) {
                if !objs.contains(&o) {
                    objs.push(o);
                }
            }
        }
        // 放到牌库顶的先后由人排：先问好顺序，排在最前的最后放（最上面）
        if let Some(w) = &m.order_by {
            let live: Vec<ObjectId> = objs.iter().copied().filter(|&o| self.obj(o).zone != Zone::Gone && m.origin.as_ref().map_or(true, |z| z.contains(&self.obj(o).zone))).collect();
            if live.len() > 1 {
                match answer {
                    Some(Action::Arrange { mut piles }) if piles.len() == 1 => objs = piles.pop().unwrap().into_iter().rev().collect(),
                    Some(a) => return Err(EngineError::Illegal(format!("要排牌库顶的顺序，不能 {a:?}"))),
                    None => {
                        let who = self.tail_first_player(w, item).unwrap_or(item.controller);
                        return Ok(NodeResult::Need(Decision::Arrange { player: who, source: Some(src), purpose: Purpose::LibraryOrder, cards: live, piles: vec![crate::decision::Pile::LibraryTop] }));
                    }
                }
            }
        }
        if m.random_order {
            self.rng.shuffle(&mut objs);
        }
        if m.searched {
            let mut owners: Vec<PlayerId> = objs.iter().filter(|&&o| self.obj(o).zone == Zone::Library).map(|&o| self.obj(o).owner).collect();
            owners.dedup();
            for owner in owners {
                self.emit(Event::LibrarySearched { player: item.controller, owner });
            }
        }
        let placed_at = m.to == Zone::Library && !m.random_order;
        let single = objs.len() == 1;
        for id in objs {
            let zone = self.obj(id).zone;
            if zone == Zone::Gone {
                continue;
            }
            let was_public = self.is_public(id);
            // 已知对象换区：不在说好的区就不动它
            if m.origin.as_ref().is_some_and(|z| !z.contains(&zone)) {
                continue;
            }
            // 命令区的效果对象「放逐自己」就是效果结束。统帅区里的指挥官是牌，照常换区
            //（穹光策士德蕾薇「从统帅区放进战场」：以前一律跳过，结算完还在统帅区）
            if zone == Zone::Command && !self.command_cards_of(self.obj(id).owner).contains(&id) {
                if self.mem.effects.contains_key(&id) {
                    self.remove_effect_object(id);
                }
                continue;
            }
            let owner = self.obj(id).owner;
            if let Some(new) = self.tail_enter(id, m.to, &m.opts, item) {
                if m.random_order && m.to == Zone::Library {
                    self.forget_card(new);
                } else if placed_at && was_public {
                    self.note_placed_in_library(new, single);
                }
                if m.opts.until_host_leaves && self.obj(new).zone == Zone::Exile {
                    let ret = m.opts.return_ability.as_ref().map(|ab| (std::sync::Arc::new((**ab).clone()), item.controller));
                    // 从手里、坟场放逐的，来源离场后回原来的区（610.3c），不是回战场
                    self.tail_link(src, new, ret, (zone != Zone::Battlefield).then_some(zone));
                }
                if let Some(how) = &m.opts.attacking {
                    self.tail_join_attack(new, how, item);
                }
            }
            if m.to == Zone::Library && m.shuffle && !shuffle.contains(&owner) {
                shuffle.push(owner);
            }
        }
        for p in shuffle {
            self.shuffle_library(p);
            self.emit(Event::Shuffled { player: p });
        }
        Ok(NodeResult::Done)
    }

    /// 搜寻挑出的这组牌合不合搭配要求。
    pub(crate) fn pick_rule_ok(&self, r: &crate::card::effects::misc::PickRule, cards: &[ObjectId], item: &StackItem) -> bool {
        use crate::card::effects::misc::PickRule;
        let distinct = |v: Vec<Option<i64>>| {
            let n = v.len();
            let mut v = v;
            v.sort();
            v.dedup();
            v.len() == n
        };
        match r {
            PickRule::DifferentCmc => distinct(cards.iter().map(|&c| Some(self.mana_value_of(c) as i64)).collect()),
            PickRule::DifferentPower => distinct(cards.iter().map(|&c| self.chars(c).power.map(i64::from)).collect()),
            PickRule::ShareLandType => {
                cards.len() < 2 || self.chars(cards[0]).types.subtypes.iter().any(|s| cards.iter().all(|&c| self.chars(c).types.has_subtype(s)))
            }
            PickRule::TotalCmcAtMost(a) => cards.iter().map(|&c| self.mana_value_of(c) as i32).sum::<i32>() <= self.amount(a, item),
            PickRule::TotalPowerAtMost(a) => cards.iter().map(|&c| self.chars(c).power.unwrap_or(0).max(0)).sum::<i32>() <= self.amount(a, item),
            PickRule::TotalTypesAtLeast(a) => {
                let mut types: Vec<crate::card::CardType> = Vec::new();
                for t in cards.iter().flat_map(|&c| self.chars(c).types.types.clone()) {
                    if !types.contains(&t) {
                        types.push(t);
                    }
                }
                cards.is_empty() || types.len() as i32 >= self.amount(a, item)
            }
        }
    }

    /// 改去别处的前提：None＝要问，Some(true)＝必须改，Some(false)＝不能改。
    fn alt_gate(&self, alt_if: &Option<(Box<crate::card::ability::Condition>, bool)>, item: &StackItem) -> Option<bool> {
        match alt_if {
            None => None,
            Some((c, _)) if !self.condition_holds(c, item) => Some(false),
            Some((_, true)) => Some(true),
            Some((_, false)) => None,
        }
    }

    fn zone_cards(&self, p: PlayerId, z: Zone) -> Vec<ObjectId> {
        let pl = self.player(p);
        match z {
            Zone::Library => pl.library.clone(),
            Zone::Hand => pl.hand.clone(),
            Zone::Graveyard => pl.graveyard.clone(),
            Zone::Exile => pl.exile.clone(),
            Zone::Sideboard => pl.sideboard.clone(),
            Zone::Battlefield => self.permanents_of(p),
            // 统帅区（「把你拥有的指挥官从统帅区放进战场」：龙骑残虐者）：按主人分
            Zone::Command => self.command_zone_of(p),
            // 堆叠上的咒语按操控者分
            Zone::Stack => self.cards_in_zones(&[Zone::Stack]).into_iter().filter(|&c| self.obj(c).controller == p).collect(),
            _ => vec![],
        }
    }

    pub(crate) fn tail_fetch(&mut self, f: &FetchSpec, item: &StackItem, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        let src = item.source;
        // 「直到来源离场」：结算时来源已经不在，什么也不做（610.3c）
        if f.opts.until_host_leaves && !self.is_on_battlefield(src) && !self.is_phased_out(src) {
            return Ok(NodeResult::Done);
        }
        let players: Vec<PlayerId> = match (&f.players, f.all_players) {
            (_, true) => vec![item.controller],
            (Some(w), _) => {
                let mut v: Vec<PlayerId> = Vec::new();
                for t in self.who(w, item) {
                    let p = match t {
                        Target::Player(p) => p,
                        Target::Object(o) => self.obj(o).controller,
                    };
                    if !v.contains(&p) && !self.player(p).lost {
                        v.push(p);
                    }
                }
                v
            }
            (None, false) => vec![item.controller],
        };
        // 从点名的牌里挑：只挑一回
        let players: Vec<PlayerId> = if f.pool.is_some() { players.into_iter().take(1).collect() } else { players };
        let mut answer = answer;
        // 改去别处（「可以改为放进战场」）：先问好，整次搜寻都按这个去处
        let (to, opts) = match &f.alt {
            None => (f.to, std::borrow::Cow::Borrowed(&f.opts)),
            Some((alt_zone, alt_pos, decider)) => {
                let use_alt = match self.alt_gate(&f.alt_if, item) {
                    Some(g) => g,
                    None => match self.tail.fetch_alt {
                        Some(g) => g,
                        None => match answer.take() {
                            Some(Action::PickOptions { picks }) => {
                                self.tail.fetch_alt = Some(picks == [1]);
                                picks == [1]
                            }
                            Some(a) => return Err(EngineError::Illegal(format!("要选去处，不能 {a:?}"))),
                            None => {
                                let who = decider.as_ref().and_then(|w| self.tail_first_player(w, item)).unwrap_or(item.controller);
                                let pos = |a: &Option<crate::card::Amount>| a.as_ref().map_or(0, |a| self.amount(a, item));
                                let options = crate::decision::Opt::destinations((f.to, pos(&f.opts.lib_pos)), (*alt_zone, pos(&alt_pos.clone().or(f.opts.lib_pos.clone()))));
                                return Ok(NodeResult::Need(Decision::PickOptions { player: who, source: Some(src), purpose: Purpose::ChooseDestination, options, min: 1, max: 1 }));
                            }
                        },
                    },
                };
                if use_alt {
                    let mut o = f.opts.clone();
                    o.lib_pos = alt_pos.clone().or(o.lib_pos.clone());
                    (*alt_zone, std::borrow::Cow::Owned(o))
                } else {
                    (f.to, std::borrow::Cow::Borrowed(&f.opts))
                }
            }
        };
        // 搜寻途中可以施放的牌（crate::keywords::cast_while_searching）：搜自己牌库时先给施放的机会，这次搜寻随后重来
        if let (Some(&p), 0, None, None) = (players.first(), self.progress, &answer, &f.pool) {
            let decider = f.chooser.as_ref().and_then(|w| self.tail_first_player(w, item)).unwrap_or(p);
            if f.from.contains(&Zone::Library) && decider == p {
                let again = crate::card::ability::Effect::Tail(Box::new(crate::card::effects::misc::TailEffect::Fetch(Box::new(f.clone()))));
                if self.offer_cast_while_searching(p, again, item) {
                    return Ok(NodeResult::Done);
                }
            }
        }
        let f = &FetchSpec { to, opts: opts.into_owned(), alt: None, ..f.clone() };
        while self.progress < players.len() {
            let p = players[self.progress];
            let decider = f.chooser.as_ref().and_then(|w| self.tail_first_player(w, item)).unwrap_or(p);
            let owners: Vec<PlayerId> = if f.all_players { self.alive() } else { vec![p] };
            let mut options: Vec<ObjectId> = Vec::new();
            if let Some(w) = &f.pool {
                options = self.who_objects(w, item).into_iter().filter(|&o| f.from.contains(&self.obj(o).zone)).collect();
            }
            for &z in f.from.iter().filter(|_| f.pool.is_none()) {
                for &o in &owners {
                    // 「不能搜寻牌库」（crate::casting::variable_costs）
                    if z == Zone::Library {
                        // 「只搜寻牌库顶四张」也在这里
                        options.extend(self.searchable_library(decider, o));
                        continue;
                    }
                    options.extend(self.zone_cards(o, z));
                }
            }
            // 搜寻／翻找别人的手牌、牌库：找的人看到的是整手、整个牌库，不只是符合条件的那几张，找不到也看过了。
            // 借 dig_looked 摊给他（能点的仍只有候选）；已经都认得的不再摊一遍（先亮手牌再挑的脑蛆、双头巨人队友的手牌）
            self.dig_looked.clear();
            let mut looked: Vec<ObjectId> = Vec::new();
            if !f.random && f.pool.is_none() {
                for &o in owners.iter().filter(|&&o| o != decider) {
                    if f.from.contains(&Zone::Hand) {
                        looked.extend(self.player(o).hand.iter().copied());
                    }
                    if f.from.contains(&Zone::Library) {
                        looked.extend(self.searchable_library(decider, o));
                    }
                }
            }
            let first_look = answer.is_none() && looked.iter().any(|&c| !self.knows(decider, c));
            if first_look {
                if f.from.contains(&Zone::Hand) {
                    for &o in owners.iter().filter(|&&o| o != decider) {
                        let hand = self.player(o).hand.clone();
                        if hand.iter().any(|&c| !self.knows(decider, c)) {
                            self.emit(Event::LookedAtHand { viewer: decider, player: o, cards: hand });
                        }
                    }
                }
                self.note_seen(decider, &looked);
            }
            options.retain(|&c| self.card_matches(&f.valid, c, src, item.controller));
            let n = match &f.count {
                Some(a) => self.amount(a, item).max(0) as usize,
                None => options.len(),
            };
            // 「各找一张」（EACH A & B）：每类各 n 张，挑的牌要能一一对上各类（见 filter_x）
            let each = crate::filter::players_defined::each_groups(&f.valid);
            let n = if each > 0 { n * each } else { n };
            // 名字要各不相同：每个名字的第一张排在前面，下限按不同名字数算（找不满照能找的算）
            if f.different_names {
                let mut seen: Vec<String> = Vec::new();
                let (first, rest): (Vec<ObjectId>, Vec<ObjectId>) = options.iter().partition(|&&c| {
                    let name = self.obj(c).card.name.clone();
                    let fresh = !seen.contains(&name);
                    if fresh {
                        seen.push(name);
                    }
                    fresh
                });
                options = first.into_iter().chain(rest).collect();
            }
            let distinct = if f.different_names { options.iter().map(|&c| self.obj(c).card.name.as_str()).collect::<std::collections::BTreeSet<_>>().len() } else { options.len() };
            let k = n.min(options.len());
            let min = if (f.mandatory || f.count.is_none()) && each == 0 && f.rules.is_empty() { k.min(distinct) } else { 0 };
            let chosen: Vec<ObjectId> = if f.random {
                let mut o = options.clone();
                self.rng.shuffle(&mut o);
                o.into_iter().take(k).collect()
            } else {
                match answer.take() {
                    Some(Action::PickCards { cards }) => {
                        let mut u = cards.clone();
                        u.sort();
                        u.dedup();
                        if u.len() != cards.len() || cards.len() < min || cards.len() > k || !cards.iter().all(|c| options.contains(c)) {
                            return Err(EngineError::Illegal(format!("要从候选里选 {min}..={k} 张不同的牌")));
                        }
                        let mut names: Vec<&str> = cards.iter().map(|&c| self.obj(c).card.name.as_str()).collect();
                        names.sort();
                        names.dedup();
                        if f.different_names && names.len() != cards.len() {
                            return Err(EngineError::Illegal("挑的牌名字要各不相同".into()));
                        }
                        if each > 0 && !self.each_assign_ok(&f.valid, &cards, n / each, src, item.controller) {
                            return Err(EngineError::Illegal("挑的牌要各属一类".into()));
                        }
                        if !f.rules.iter().all(|r| self.pick_rule_ok(r, &cards, item)) {
                            return Err(EngineError::Illegal("挑的这组牌不合卡面的搭配要求".into()));
                        }
                        cards
                    }
                    Some(a) => return Err(EngineError::Illegal(format!("要选牌，不能 {a:?}"))),
                    None if k == 0 && !first_look => vec![],
                    None if min == k && k == options.len() && !f.different_names && each == 0 && f.rules.is_empty() && !first_look => options.clone(),
                    // 头一回看：一张都拿不了也问一次（候选是空的），摊开给他看，按确定继续
                    None => {
                        // 自己的牌库也整副摊开。不记进「看过的牌」（note_seen）：那会把每张牌的位置也一起露出来
                        if f.pool.is_none() && f.from.contains(&Zone::Library) && owners.contains(&decider) {
                            looked.extend(self.searchable_library(decider, decider));
                        }
                        self.dig_looked = looked;
                        let options = if k == 0 { vec![] } else { options };
                        return Ok(NodeResult::Need(Decision::PickCards { player: decider, source: Some(src), purpose: Purpose::Search, options, min, max: k }));
                    }
                }
            };
            let searched_library = f.shuffle && f.from.contains(&Zone::Library);
            if f.pool.is_none() && f.from.contains(&Zone::Library) && !self.player_has(decider, &crate::card::Keyword::CantSearchLibrary) {
                self.emit(Event::LibrarySearched { player: decider, owner: p });
            }
            if f.pool.is_none() && f.from.contains(&Zone::Library) && chosen.is_empty() && (n > 0 || f.count.is_none()) {
                self.emit(Event::SearchFoundNothing { player: decider, source: src, empty: options.is_empty() });
            }
            // 「搜寻……洗牌，再把那张牌放在顶上」：放回牌库的先洗
            if searched_library && f.to == Zone::Library {
                self.shuffle_library(p);
                self.emit(Event::Shuffled { player: p });
            }
            if f.reveal_only {
                if !chosen.is_empty() {
                    self.emit(Event::Revealed { player: p, cards: chosen.clone() });
                    self.remember(src, chosen.iter().map(|&c| Target::Object(c)));
                }
                self.progress += 1;
                continue;
            }
            // 找到的牌亮给大家（Forge ChangeZoneEffect：去的不是战场且点了具体筛选，或明写 Reveal$）
            if f.reveal_found && !chosen.is_empty() {
                self.emit(Event::Revealed { player: decider, cards: chosen.clone() });
            }
            let mut chosen = chosen;
            if f.shuffle_pile {
                self.rng.shuffle(&mut chosen);
            }
            for c in chosen {
                let was = self.obj(c).zone;
                // 搜寻牌库找到的牌（换区替代「搜寻时找到的」看它，crate::triggers::params）
                let outer = std::mem::replace(&mut self.trx.found_searching, f.pool.is_none() && was == Zone::Library && f.from.contains(&Zone::Library));
                // 「可以改放到另一个地方」：这张放原处还是另一处，挑好之后、放之前问（事件中途提问）
                let alt = self.fxp.alt_ask.filter(|&(zone, bottom)| {
                    let pos = f.opts.lib_pos.as_ref().map_or(0, |a| self.amount(a, item));
                    let options = crate::decision::Opt::destinations((f.to, pos), (zone, if bottom { -1 } else { 0 }));
                    let d = Decision::PickOptions { player: item.controller, source: Some(c), purpose: Purpose::ChooseDestination, options, min: 1, max: 1 };
                    matches!(self.mid_ask(d), Some(Action::PickOptions { picks }) if picks == [1])
                });
                let entered = match alt {
                    Some((zone, bottom)) => {
                        let controller = (zone == Zone::Battlefield).then_some(item.controller);
                        self.move_object(c, zone, crate::pipeline::MoveOpts { bottom, controller, ..Default::default() })
                    }
                    None => self.tail_enter(c, f.to, &f.opts, item),
                };
                self.trx.found_searching = outer;
                let Some(new) = entered else { continue };
                if f.attach_after.is_some() && self.is_on_battlefield(new) {
                    self.tail.fetch_attach.push(new);
                }
                if f.opts.until_host_leaves && self.obj(new).zone == Zone::Exile {
                    let ret = f.opts.return_ability.as_ref().map(|ab| (std::sync::Arc::new((**ab).clone()), item.controller));
                    self.tail_link(src, new, ret, (was != Zone::Battlefield).then_some(was));
                }
                if let Some(how) = &f.opts.attacking {
                    self.tail_join_attack(new, how, item);
                }
            }
            if searched_library && f.to != Zone::Library {
                self.shuffle_library(p);
                self.emit(Event::Shuffled { player: p });
            }
            // 从坟墓场等别处「洗入」牌库：放进去之后再洗
            if f.shuffle && !f.from.contains(&Zone::Library) && f.to == Zone::Library {
                self.shuffle_library(p);
                self.emit(Event::Shuffled { player: p });
            }
            self.progress += 1;
        }
        // 放进战场的逐个结附到选中的永久物上
        if let Some(v) = &f.attach_after {
            while let Some(&obj) = self.tail.fetch_attach.first() {
                let options: Vec<ObjectId> = if self.is_on_battlefield(obj) { self.battlefield.iter().copied().filter(|&o| o != obj && self.card_matches(v, o, src, item.controller) && self.fxp_can_attach(obj, o)).collect() } else { vec![] };
                let to = match answer.take() {
                    Some(Action::PickCards { cards }) if cards.len() == 1 && options.contains(&cards[0]) => Some(cards[0]),
                    Some(a) => return Err(EngineError::Illegal(format!("要选结附到哪个，不能 {a:?}"))),
                    None if options.len() <= 1 => options.first().copied(),
                    // 来源报被结附的那张（AuraHost）：AI 按它是削弱还是增益挑敌我
                    None => return Ok(NodeResult::Need(Decision::PickCards { player: item.controller, source: Some(obj), purpose: Purpose::AuraHost, options, min: 1, max: 1 })),
                };
                if let Some(t) = to {
                    self.fxp_attach(obj, t);
                }
                self.tail.fetch_attach.remove(0);
            }
        }
        self.tail.fetch_alt = None;
        Ok(NodeResult::Done)
    }

    pub(crate) fn tail_move_all(&mut self, m: &MoveAllSpec, item: &StackItem) -> Result<NodeResult, EngineError> {
        let src = item.source;
        let players: Vec<PlayerId> = match &m.players {
            Some(w) => {
                let mut v = Vec::new();
                for t in self.who(w, item) {
                    let p = match t {
                        Target::Player(p) => p,
                        Target::Object(o) => self.obj(o).controller,
                    };
                    if !v.contains(&p) {
                        v.push(p);
                    }
                }
                v
            }
            None => self.alive(),
        };
        let mut ids: Vec<ObjectId> = Vec::new();
        for &z in &m.from {
            for &p in &players {
                let mut cards = self.zone_cards(p, z);
                // 有张数上限时从牌库顶数起（牌库末尾是顶）
                if m.limit.is_some() && z == Zone::Library {
                    cards.reverse();
                }
                ids.extend(cards.into_iter().filter(|&c| self.card_matches(&m.valid, c, src, item.controller)));
            }
        }
        if let Some(n) = &m.limit {
            let n = self.amount(n, item).max(0) as usize;
            ids.truncate(n);
        }
        // 洗的是指明的那几位的牌库，没指明就是牌进了牌库的那几位
        let mut shuffle: Vec<PlayerId> = if m.shuffle && m.to == Zone::Library && m.players.is_some() { players.clone() } else { vec![] };
        if m.random_order {
            self.rng.shuffle(&mut ids);
        }
        let from_library = m.from.contains(&Zone::Library);
        let placed_at = m.to == Zone::Library && !m.random_order;
        let single = ids.len() == 1;
        for id in ids {
            let owner = self.obj(id).owner;
            let was_public = self.is_public(id);
            let new = self.tail_enter(id, m.to, &m.opts, item);
            if let (true, true, Some(new)) = (m.random_order, m.to == Zone::Library, new) {
                self.forget_card(new);
            } else if let (true, true, Some(new)) = (placed_at, was_public, new) {
                self.note_placed_in_library(new, single);
            }
            if m.shuffle && (m.to == Zone::Library || from_library) && !shuffle.contains(&owner) {
                shuffle.push(owner);
            }
        }
        // 从牌库里拿走后的「然后洗牌」（直觉）：一张没拿走也照洗，没指明牌手就是操控者
        if m.shuffle && from_library && shuffle.is_empty() {
            shuffle = if m.players.is_some() { players } else { vec![item.controller] };
        }
        for p in shuffle {
            self.shuffle_library(p);
            self.emit(Event::Shuffled { player: p });
        }
        Ok(NodeResult::Done)
    }
}
