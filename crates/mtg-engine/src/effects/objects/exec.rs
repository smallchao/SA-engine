//! 这一块效果的结算。

use crate::card::ability::AnimateMod;
use crate::card::statics::Mod;
use crate::card::{Amount, Keyword, Who};
use crate::decision::{Action, Decision, EngineError, Purpose};
use crate::ids::{ObjectId, PlayerId};
use crate::mana::Color;
use crate::resolve::NodeResult;
use crate::state::{ContinuousEffect, Game, StackItem, Target, Zone};

use crate::duration::Until;
use crate::effects::objects::state::{ControlFx, Goaded, Shield};
use crate::effects::objects::{LoseControl, ObjEffect, ProtectionFrom};

impl Game {
    pub(crate) fn exec_obj(&mut self, e: &ObjEffect, item: &StackItem, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        let src = item.source;
        let you = item.controller;
        match e {
            ObjEffect::GainControl { who, all, new_controller, lose, untap, keywords, check } => {
                let targets: Vec<ObjectId> = match all {
                    Some(v) => self.matching_permanents(v, item),
                    None => self.who_objects(who, item),
                };
                let newc = match new_controller {
                    Some(w) => match self.one_player(w, item) {
                        Some(p) => p,
                        None => return Ok(NodeResult::Done),
                    },
                    None => you,
                };
                // 「只要……」的期限在结算时已经结束，效果什么也不做（611.2b）
                let src_here = self.is_on_battlefield(src);
                if !src_here && lose.iter().any(|l| matches!(l, LoseControl::SourceLeaves | LoseControl::SourceControlLost | LoseControl::SourceUntaps)) {
                    return Ok(NodeResult::Done);
                }
                let until: Vec<Until> = lose
                    .iter()
                    .filter_map(|l| match l {
                        LoseControl::EndOfTurn => Some(Until::EndOfTurn),
                        LoseControl::EndOfYourNextTurn => Some(Until::EndOfNextTurnOf { player: you, turn: self.turn }),
                        LoseControl::SourceLeaves => Some(Until::SourceLeaves(src)),
                        LoseControl::SourceControlLost => Some(Until::ControlLost(src, self.obj(src).controller)),
                        LoseControl::SourceUntaps => Some(Until::Untaps(src)),
                        LoseControl::EndOfCombat => Some(Until::EndOfCombat { turn: self.turn, ended: self.combats_ended() }),
                        // 结附关系每个目标各落一次（见下）；状态检查另存
                        LoseControl::AuraUnattached | LoseControl::Check => None,
                    })
                    .collect();
                let aura = if lose.contains(&LoseControl::AuraUnattached) {
                    match self.who_objects(&Who::Defined(crate::card::Defined::TriggeredSource), item).into_iter().next() {
                        Some(a) => Some(a),
                        None => return Ok(NodeResult::Done),
                    }
                } else {
                    None
                };
                // 「别的牌手不能得到它们的控制权」（crate::statics）
                let targets: Vec<ObjectId> = targets.into_iter().filter(|&t| self.is_on_battlefield(t) && !self.stx_cant_gain_control(t, newc)).collect();
                for &t in &targets {
                    let timestamp = self.next_timestamp();
                    let mut until = until.clone();
                    if let Some(a) = aura {
                        // 灵气此刻已经不结附在它上面了：期限已过，什么也不做
                        if self.obj(a).attached_to != Some(t) {
                            continue;
                        }
                        until.push(Until::Unattached(a, t));
                    }
                    self.fx.control.push(ControlFx { source: self.resolving_source(), timestamp, target: t, controller: newc, until, check: check.clone().map(|c| (src, c)) });
                }
                // 先让控制权生效，再重置、加关键字
                self.refresh();
                for &t in &targets {
                    if *untap {
                        self.untap(t);
                    }
                }
                if !keywords.is_empty() && !targets.is_empty() {
                    self.add_timed(targets, keywords.iter().cloned().map(Mod::AddKeyword).collect(), until);
                }
            }
            ObjEffect::ExchangeControl { first, second, remember } => {
                let mut objs: Vec<ObjectId> = first.iter().flat_map(|w| self.who_objects(w, item)).collect();
                objs.extend(self.who_objects(second, item));
                objs.retain(|&o| self.is_on_battlefield(o));
                objs.dedup();
                if let [a, b] = objs[..] {
                    let (ca, cb) = (self.obj(a).controller, self.obj(b).controller);
                    if ca != cb {
                        for (t, c) in [(a, cb), (b, ca)] {
                            let timestamp = self.next_timestamp();
                            self.fx.control.push(ControlFx { source: self.resolving_source(), timestamp, target: t, controller: c, until: vec![], check: None });
                        }
                        if *remember {
                            self.remember(src, [Target::Object(a), Target::Object(b)]);
                        }
                    }
                }
            }
            ObjEffect::CopyPermanent { .. } => return self.exec_copy_permanent(e, item, answer),
            ObjEffect::Play(pl) => return self.exec_play(pl, item, answer),
            ObjEffect::MakeCard { names, dup_of, amount, zone, owner, pos, tapped, remember, imprint, token_card, counters, face_down, attach } => {
                // 「每位牌手各召现」：点到几位就各造一份；点到永久物取它的操控者
                let mut owners: Vec<PlayerId> = Vec::new();
                for t in self.who(owner, item) {
                    let p = match t {
                        Target::Player(p) => p,
                        Target::Object(o) if self.obj(o).zone != Zone::Gone => self.obj(o).controller,
                        Target::Object(_) => continue,
                    };
                    if !owners.contains(&p) {
                        owners.push(p);
                    }
                }
                if owners.is_empty() {
                    return Ok(NodeResult::Done);
                }
                // 每位牌手召他自己选定的那些（ChooseMap 记在来源上）：复制品照实体牌造，进非战场的区
                if matches!(names, crate::effects::objects::MakeNames::ChosenMap) {
                    let map = self.memory(src).map(|m| m.chosen_map.clone()).unwrap_or_default();
                    let mut made = Vec::new();
                    for owner in owners {
                        let defs: Vec<std::sync::Arc<crate::card::CardDef>> = map.get(&owner).into_iter().flatten().filter(|&&o| !self.obj(o).token).map(|&o| self.obj(o).card.clone()).collect();
                        for def in defs {
                            let id = self.create_card(owner, def, *zone);
                            self.obj_mut(id).ext.outsider = true;
                            made.push(id);
                        }
                        if *zone == Zone::Library && !made.is_empty() {
                            self.shuffle_library(owner);
                        }
                    }
                    if *remember {
                        self.remember(src, made.iter().map(|&id| Target::Object(id)));
                    }
                    return Ok(NodeResult::Done);
                }
                let name_list: Vec<String> = match names {
                    crate::effects::objects::MakeNames::Fixed(v) => v.clone(),
                    crate::effects::objects::MakeNames::Chosen => self.memory(src).map(|m| m.named.clone()).unwrap_or_default(),
                    crate::effects::objects::MakeNames::ChosenMap => vec![],
                    crate::effects::objects::MakeNames::Pick { pool, offer, count, random, filter } => {
                        match self.conjure_pick(pool, *offer, count, *random, filter.as_ref(), item, answer)? {
                            Some(v) => v,
                            None => return Ok(NodeResult::Need(self.conjure_question(owners[0], src))),
                        }
                    }
                    crate::effects::objects::MakeNames::Random { valid, offer } => match self.conjure_random(valid, *offer, item, answer)? {
                        Some(v) => v,
                        None => return Ok(NodeResult::Need(self.conjure_question(owners[0], src))),
                    },
                };
                // 轮抓亮出的是重平衡版（有 A- 版就用它，照 Forge 的 Draft）
                let rebalanced = matches!(names, crate::effects::objects::MakeNames::Pick { offer, .. } if *offer > 0);
                let defs: Vec<std::sync::Arc<crate::card::CardDef>> = match dup_of {
                    // 复制品照实体牌造（多面牌是正面）：不带永久改动、复制效果；衍生物不是牌，没有复制品可召
                    Some(w) => self
                        .who(w, item)
                        .into_iter()
                        .filter_map(|t| match t {
                            Target::Object(o) if !self.obj(o).token => Some(self.obj(o).card.clone()),
                            _ => None,
                        })
                        .collect(),
                    // 卡牌库里没有这张牌（没装卡牌库、DIY 牌被删了）就什么也不造
                    None => name_list
                        .iter()
                        .filter_map(|n| {
                            let a = if rebalanced { self.outside_card(src, &format!("A-{n}")) } else { None };
                            a.or_else(|| self.outside_card(src, n))
                        })
                        .collect(),
                };
                if defs.is_empty() {
                    return Ok(NodeResult::Done);
                }
                let n = self.amount(amount, item).max(0);
                let mut made = Vec::new();
                // 结附在符合的永久物上：每个宿主各一张，宿主一个都没有就不造
                let hosts: Vec<ObjectId> = match attach {
                    Some(v) => self.battlefield.iter().copied().filter(|&h| self.card_matches(v, h, src, you)).collect(),
                    None => vec![],
                };
                if attach.is_some() && hosts.is_empty() {
                    return Ok(NodeResult::Done);
                }
                for owner in owners {
                    let mut here = Vec::new();
                    for (def, host) in defs.iter().flat_map(|d| std::iter::repeat_n(d, n as usize)).flat_map(|d| {
                        let hs: Vec<Option<ObjectId>> = if hosts.is_empty() { vec![None] } else { hosts.iter().copied().map(Some).collect() };
                        hs.into_iter().map(move |h| (d, h))
                    }) {
                        let id = if let Some(h) = host {
                            // 先定好宿主再进场（灵气不用再按 303.4f 选）
                            let id = self.create_card(owner, def.clone(), Zone::Exile);
                            let opts = crate::pipeline::MoveOpts { tapped: *tapped, controller: Some(owner), attach_planned: true, ..Default::default() };
                            match self.move_object(id, Zone::Battlefield, opts) {
                                Some(new) => {
                                    if self.is_on_battlefield(h) && self.is_on_battlefield(new) {
                                        self.obj_mut(new).attached_to = Some(h);
                                        self.emit(crate::events::Event::Attached { card: new, to: h });
                                    }
                                    new
                                }
                                None => continue,
                            }
                        } else if *zone == Zone::Battlefield {
                            // 进战场走换区：进场触发、进场替代、横置进场都照常
                            let id = self.create_card(owner, def.clone(), Zone::Exile);
                            self.obj_mut(id).token_card = *token_card;
                            let opts = crate::pipeline::MoveOpts { tapped: *tapped, controller: Some(owner), ..Default::default() };
                            match self.move_object(id, Zone::Battlefield, opts) {
                                Some(new) => new,
                                None => continue,
                            }
                        } else {
                            let id = self.create_card(owner, def.clone(), *zone);
                            self.obj_mut(id).token_card = *token_card;
                            id
                        };
                        // 造出来的牌不在起始套牌里（Actualize）
                        self.obj_mut(id).ext.outsider = true;
                        // 放到从顶数第 k 张（牌库末尾是顶；刚造的在顶上）；每张各算一次，随机位置各掷各的
                        if let (Zone::Library, Some(k)) = (*zone, pos) {
                            let k = self.amount(k, item).max(0) as usize;
                            let lib = &mut self.player_mut(owner).library;
                            if lib.last() == Some(&id) {
                                lib.pop();
                                let at = lib.len().saturating_sub(k);
                                lib.insert(at, id);
                            }
                        }
                        here.push(id);
                    }
                    // 带指示物（WithCounter$）、面朝下放逐（FaceDown$，只有拥有者能看）
                    for &id in &here {
                        if let Some((k, n)) = counters {
                            let n = self.amount(n, item).max(0);
                            if n > 0 {
                                self.add_counters(id, k.clone(), n);
                            }
                        }
                        if *face_down {
                            self.tail.face_down.insert(id, vec![owner]);
                        }
                        // 直接召进放逐区的也算这个来源放逐的（「放逐的牌移回手上」认得它）
                        if *zone == Zone::Exile {
                            let host = self.effect_host(src);
                            self.track.exiled_with.insert(id, host);
                        }
                    }
                    if *zone == Zone::Library && pos.is_none() && !here.is_empty() {
                        self.shuffle_library(owner);
                        self.emit(crate::events::Event::Shuffled { player: owner });
                    }
                    made.extend(here);
                }
                if *remember {
                    self.remember(src, made.iter().map(|&id| Target::Object(id)));
                }
                if *imprint {
                    self.imprint(src, made.iter().copied());
                }
            }
            ObjEffect::ChangeTargets { who, spec } => return self.exec_retarget(who, spec, item, answer),
            ObjEffect::ChooseMap { who, amount, right } => {
                let n = self.amount(amount, item).max(0) as usize;
                let alive = self.alive();
                let mut map = std::collections::BTreeMap::new();
                for p in self.who_players(who, item) {
                    // 右手边：按回合顺序的上一位（左手边是下一位）
                    let from = if *right {
                        match alive.iter().position(|&q| q == p) {
                            Some(i) => alive[(i + alive.len() - 1) % alive.len()],
                            None => continue,
                        }
                    } else {
                        p
                    };
                    let mut pool = self.player(from).library.clone();
                    self.rng.shuffle(&mut pool);
                    pool.truncate(n);
                    map.insert(p, pool);
                }
                self.memory_mut(src).chosen_map = map;
            }
            ObjEffect::CountersByMap { kind, valid, index } => {
                let map = self.memory(src).map(|m| m.chosen_map.clone()).unwrap_or_default();
                let targets: Vec<ObjectId> = self.battlefield.iter().copied().filter(|&c| self.card_matches(valid, c, src, you)).collect();
                for t in targets {
                    let owner = self.obj(t).controller;
                    let n = map.get(&owner).and_then(|v| v.get(*index)).map_or(0, |&c| self.chars(c).power.unwrap_or(0));
                    if n > 0 {
                        self.add_counters(t, kind.clone(), n);
                    }
                }
            }
            ObjEffect::MoveUnderYourControl { who, tapped } => {
                let node = crate::card::ability::Node {
                    effect: crate::card::Effect::Move { who: who.clone(), origin: None, to: Zone::Battlefield, tapped: *tapped, bottom: false, shuffle: false },
                    condition: None,
                    optional: false,
                };
                self.fx.enter_controller = Some(you);
                let r = self.exec_node(&node, item, answer);
                self.fx.enter_controller = None;
                return r;
            }
            ObjEffect::Clone { copy_of, choose, target, mods, duration, on_entry, entry_optional, tapped, pump_keywords, gain_this, opts } => {
                // 游戏外的牌（说出的牌名）：没有对象可复制，可复制值就是那张牌本身（707.2）
                let named = if opts.from_chosen_name {
                    let name = self.memory(src).and_then(|m| m.named.last().cloned());
                    match name.and_then(|n| self.outside_card(src, &n)) {
                        Some(d) => Some(d),
                        None => return Ok(NodeResult::Done),
                    }
                } else {
                    None
                };
                let original = if named.is_some() {
                    src
                } else if *on_entry {
                    let (valid, zone) = choose.clone().expect("进场复制有候选");
                    match self.entry_copy_target(src, &valid, zone, *entry_optional) {
                        Some(o) => o,
                        None => return Ok(NodeResult::Done),
                    }
                } else if let Some((valid, zone)) = choose {
                    // 进场时选复制谁：正在进场的它自己还不在战场上（614.12）
                    let options: Vec<ObjectId> = self.copy_candidates(valid, *zone, src, you).into_iter().filter(|c| !self.tail.entering_now.contains(c) && !self.tail.entry_peers.contains(c)).collect();
                    match answer {
                        Some(Action::PickCards { cards }) => match cards.first() {
                            Some(&c) => c,
                            None => return Ok(NodeResult::Done),
                        },
                        Some(a) => return Err(EngineError::Illegal(format!("要选复制谁，不能 {a:?}"))),
                        None if options.is_empty() => return Ok(NodeResult::Done),
                        None => {
                            let min = if opts.choice_optional { 0 } else { 1 };
                            return Ok(NodeResult::Need(Decision::PickCards { player: you, source: Some(src), purpose: Purpose::CopyChoice, options, min, max: 1 }));
                        }
                    }
                } else {
                    match copy_of.as_ref().and_then(|w| self.who_objects(w, item).into_iter().next()) {
                        Some(o) => o,
                        None => return Ok(NodeResult::Done),
                    }
                };
                let looks = named.as_ref().map(|d| d.name.clone()).unwrap_or_else(|| self.look_of(original));
                let by_name = named.is_some();
                let mut def = match named {
                    Some(d) => {
                        let m = self.concrete_copy_mods(mods, item);
                        if m.is_empty() {
                            d
                        } else {
                            std::sync::Arc::new(m.apply(&d))
                        }
                    }
                    None => self.copiable(original, &self.concrete_copy_mods(mods, item)),
                };
                // 防腐做出来的衍生物另加的「除了……以外」
                if let (Some(e), true) = (&opts.embalm, self.kw.embalming) {
                    def = std::sync::Arc::new(e.apply(&def));
                }
                let targets: Vec<ObjectId> = self.who_objects(target, item).into_iter().filter(|&t| self.is_on_battlefield(t) && !(opts.exclude_chosen && t == original)).collect();
                // 603.2：成为复制品前先把此前同条异能已发生的换区/伤害/弃牌批次发出去，
                // 避免「把某张牌置入坟场后变成它的复制品」（太初龙后裔 + 裂坟庞巨龙）反过来看到刚刚那次进坟。
                if !*on_entry && !targets.is_empty() {
                    self.flush_batches();
                }
                let until = self.until_now(*duration, you);
                for &t in &targets {
                    let mut def = if *gain_this { self.keep_this_ability(t, &def) } else { def.clone() };
                    if opts.keep_name {
                        let mut d = (*def).clone();
                        d.name = self.obj(t).def.name.clone();
                        def = std::sync::Arc::new(d);
                    }
                    // 「直到它翻成面朝下」看的是变成复制品的那个（进场、翻面时它还不是来源的旧编号）
                    let until = if *duration == crate::card::duration::Duration::UntilFacedown { vec![Until::FaceDown(t)] } else { until.clone() };
                    self.become_copy(t, def.clone(), looks.clone(), until);
                    if !by_name {
                        self.note_copied_token(t, original);
                    }
                    // 成为复制品就清掉它以前记住／烙印的牌（Forge CloneEffect 同样处理）：不清的话，太初龙后裔第二次起动
                    // 「复制被记住的那张」取到的是上一次搜进坟场的龙。别人临时变成复制品的，到期没法还原它的记忆，先不清
                    if !opts.keep_memory && (t == src || *duration == crate::card::duration::Duration::Permanent) {
                        let m = self.memory_mut(t);
                        m.remembered.clear();
                        m.imprinted.clear();
                    }
                    if *tapped {
                        self.tap(t);
                    }
                    if *on_entry {
                        // 被复制的牌自带的「进场带指示物」在复制之后才看得到
                        for k in def.keywords.clone() {
                            if let Keyword::EtbCounter(kind, n) = k {
                                let n = match n {
                                    Amount::Fixed(n) => n,
                                    _ => self.obj(t).x as i32,
                                };
                                self.add_counters(t, kind, n);
                            }
                        }
                    }
                }
                if opts.remember_origin {
                    self.remember(src, [Target::Object(original)]);
                }
                if !pump_keywords.is_empty() && !targets.is_empty() {
                    let until = self.until_now(opts.pump_until.unwrap_or(crate::card::duration::Duration::EndOfTurn), you);
                    self.add_timed(targets, pump_keywords.iter().cloned().map(Mod::AddKeyword).collect(), until);
                }
            }
            ObjEffect::CopySpell { who, amount, new_targets, controller, spec } => {
                let you = match controller {
                    Some(w) => match self.one_player(w, item) {
                        Some(p) => p,
                        None => return Ok(NodeResult::Done),
                    },
                    None => you,
                };
                if spec.original_host {
                    self.put_remembered_spell(item, you);
                    return Ok(NodeResult::Done);
                }
                if self.progress == 0 && answer.is_none() {
                    self.fx.scratch = Default::default();
                }
                // 堆叠上的咒语，或者正在结算的这一个（「复制这个咒语」）；
                // 不是以它为目标的（「复制那个咒语」）它离开了堆叠也照样复制
                let spells: Vec<ObjectId> = self
                    .who_objects(who, item)
                    .into_iter()
                    .filter(|&s| if item.targets.iter().flatten().any(|t| *t == Target::Object(s)) { self.spell_item(s).is_some() } else { self.spell_item_or_lki(s).is_some() })
                    .collect();
                let times = self.amount(amount, item).max(0);
                // 「复制时多复制一次」（crate::triggers::params）
                let times = if times > 0 { self.trx_copy_times(you, times) } else { 0 } as usize;
                if times == 0 {
                    return Ok(NodeResult::Done);
                }
                if spec.retarget.is_some() {
                    return self.copy_spell_retarget(&spells, you, spec, item, answer);
                }
                return self.copy_spell_step(&spells, times, you, *new_targets, &spec.mods, answer);
            }
            ObjEffect::MakeCommander { who, replace } => {
                let picked: Vec<ObjectId> = self.who_objects(who, item);
                for c in picked {
                    self.make_commander(c, *replace);
                }
            }
            ObjEffect::Fight { first, second, winner } => {
                let mut objs: Vec<ObjectId> = first.iter().flat_map(|w| self.who_objects(w, item)).collect();
                objs.extend(second.iter().flat_map(|w| self.who_objects(w, item)));
                objs.retain(|&o| self.is_on_battlefield(o) && self.is_creature(o));
                objs.dedup();
                // 有一方不在场或不是生物就都不造成伤害（701.12b）
                if let [a, b, ..] = objs[..] {
                    if a != b {
                        self.flt.fought.extend([a, b]);
                        let (pa, pb) = (self.chars(a).power.unwrap_or(0), self.chars(b).power.unwrap_or(0));
                        self.deal_damage(a, Target::Object(b), pa, false);
                        self.deal_damage(b, Target::Object(a), pb, false);
                        self.emit(crate::events::Event::Fought { a, b });
                        if *winner {
                            // 赢＝对方受到致命伤害而自己没有
                            match (self.lethally_damaged(a), self.lethally_damaged(b)) {
                                (false, true) => self.remember(src, [Target::Object(a)]),
                                (true, false) => self.remember(src, [Target::Object(b)]),
                                _ => {}
                            }
                        }
                    }
                }
            }
            ObjEffect::Protection { who, all, players, from, duration } => {
                let affected: Vec<ObjectId> = match all {
                    Some(v) => self.matching_permanents(v, item),
                    None => self.who_objects(who, item).into_iter().filter(|&t| self.is_on_battlefield(t)).collect(),
                };
                let protected_players: Vec<PlayerId> = match players {
                    Some(v) => self.alive().into_iter().filter(|&p| self.player_matches_from(v, p, you, Some(item.source))).collect(),
                    None => vec![],
                };
                if affected.is_empty() && protected_players.is_empty() {
                    return Ok(NodeResult::Done);
                }
                let keywords: Vec<Keyword> = match from {
                    ProtectionFrom::Colors(c) => c.iter().map(|&c| Keyword::Protection(c)).collect(),
                    ProtectionFrom::Quality(v) => vec![Keyword::ProtectionFrom(v.clone(), None)],
                    ProtectionFrom::Choice { options, by_controller } => match answer {
                        Some(Action::PickOptions { picks }) => picks.iter().filter_map(|&i| options.get(i)).map(|o| o.keyword()).collect(),
                        Some(a) => return Err(EngineError::Illegal(format!("要选保护，不能 {a:?}"))),
                        None => {
                            let chooser = match affected.first() {
                                Some(&a) if *by_controller => self.obj(a).controller,
                                _ => you,
                            };
                            let options = options.iter().map(|o| o.opt()).collect();
                            return Ok(NodeResult::Need(Decision::PickOptions { player: chooser, source: Some(src), purpose: Purpose::ProtectionColor, options, min: 1, max: 1 }));
                        }
                    },
                    ProtectionFrom::Remembered => self.memory(src).map(|m| m.chosen_colors.iter().map(|&c| Keyword::Protection(c)).collect()).unwrap_or_default(),
                    ProtectionFrom::ColorsOf(w) => {
                        let mut cols: Vec<Color> = self.who_objects(w, item).into_iter().flat_map(|o| self.chars(o).colors.clone()).collect();
                        cols.sort_by_key(|c| c.index());
                        cols.dedup();
                        cols.into_iter().map(Keyword::Protection).collect()
                    }
                };
                let until = self.until_now(*duration, you);
                for &p in &protected_players {
                    for k in &keywords {
                        self.fx.player_prot.push((p, k.clone(), until.clone(), self.resolving_source()));
                    }
                }
                self.add_timed(affected, keywords.into_iter().map(Mod::AddKeyword).collect(), until);
            }
            ObjEffect::PreventDamage { who, amount, divided, combat, then, random_among } => {
                let n = self.amount(amount, item);
                let targets = match random_among {
                    Some(c) => {
                        let options = self.choose_options(c, item);
                        if options.is_empty() {
                            return Ok(NodeResult::Done);
                        }
                        vec![options[self.rng.below(options.len() as u64) as usize]]
                    }
                    None => self.who(who, item),
                };
                // 分配：每个目标至少 1 点（601.2d），总数由你分（crate::allocate）；施放时分好的照用
                let cast_split = match (who, *divided && random_among.is_none()) {
                    (crate::card::Who::Slot(s), true) => self.cast_division(item, *s, &targets),
                    _ => None,
                };
                let amounts: Vec<i32> = if let Some(a) = cast_split {
                    a
                } else if *divided && targets.len() > 1 {
                    let min_each = if n >= targets.len() as i32 { 1 } else { 0 };
                    let spec = crate::allocate::AllocSpec::new(n, targets.clone(), min_each);
                    match (answer, spec.forced()) {
                        (_, Some(f)) => f,
                        (Some(Action::Allocate { amounts }), None) => {
                            spec.validate(&amounts).map_err(EngineError::Illegal)?;
                            amounts
                        }
                        (Some(a), None) => return Err(EngineError::Illegal(format!("要分配防止的伤害，不能 {a:?}"))),
                        (None, None) => {
                            let suggested = spec.suggest();
                            return Ok(NodeResult::Need(Decision::Allocate { player: you, source: Some(src), purpose: Purpose::DividePrevention, spec, suggested }));
                        }
                    }
                } else {
                    vec![n; targets.len()]
                };
                let then = then.as_ref().map(|t| (std::sync::Arc::new(t.ability.clone()), src, you, self.who(&t.on, item)));
                for (t, a) in targets.into_iter().zip(amounts) {
                    if a > 0 {
                        self.fx.shields.push(Shield { source: self.resolving_source(), target: t, left: a, combat_only: *combat, then: then.clone() });
                    }
                }
            }
            ObjEffect::AnimateAll { valid, mods, duration } => {
                let affected = self.matching_permanents(valid, item);
                if !affected.is_empty() {
                    let mods: Vec<Mod> = mods
                        .iter()
                        .filter_map(|m| {
                            #[allow(unreachable_patterns)]
                            Some(match m {
                                AnimateMod::Power(a) => Mod::SetPower(Amount::Fixed(self.amount(a, item))),
                                AnimateMod::Toughness(a) => Mod::SetToughness(Amount::Fixed(self.amount(a, item))),
                                AnimateMod::Type(t) => Mod::AddType(*t),
                                AnimateMod::Subtype(s) => Mod::AddSubtype(s.clone()),
                                AnimateMod::Keyword(k) => Mod::AddKeyword(k.clone()),
                                AnimateMod::SetColors(c) => Mod::SetColor(c.clone()),
                                AnimateMod::ChosenColors => Mod::SetColor(self.memory(item.source).map(|m| m.chosen_colors.clone()).unwrap_or_default()),
                                AnimateMod::ChosenType(i) => self.chosen_type_mod(*i, item.source)?,
                                AnimateMod::RemoveCreatureTypes => Mod::RemoveCreatureTypes,
                                _ => return None,
                            })
                        })
                        .collect();
                    let until = self.until_now(*duration, you);
                    self.add_timed(affected, mods, until);
                }
            }
            ObjEffect::SacrificeAll { valid, who, controller } => {
                let mut ids: Vec<ObjectId> = match (valid, who) {
                    (Some(v), _) => self.matching_permanents(v, item),
                    (None, Some(w)) => self.who_objects(w, item),
                    (None, None) => vec![],
                };
                if let Some(c) = controller {
                    let players = self.who_players(c, item);
                    ids.retain(|&id| players.contains(&self.obj(id).controller));
                }
                for id in ids {
                    self.sacrifice(id);
                }
            }
            ObjEffect::Debuff { who, keywords, landwalk, duration } => {
                let affected: Vec<ObjectId> = self.who_objects(who, item).into_iter().filter(|&t| self.is_on_battlefield(t)).collect();
                let until = self.until_now(*duration, you);
                for t in affected {
                    let mut lose = keywords.clone();
                    if *landwalk {
                        lose.extend(self.chars(t).keywords.iter().filter(|k| matches!(k, Keyword::Landwalk(_) | Keyword::LandwalkValid(_))).cloned());
                    }
                    self.add_timed(vec![t], lose.into_iter().map(Mod::RemoveKeyword).collect(), until.clone());
                }
            }
            ObjEffect::Goad { who, stop: true, .. } => {
                let ids = self.who_objects(who, item);
                self.fx.goaded.retain(|g| !ids.contains(&g.target));
            }
            ObjEffect::Goad { who, duration, .. } => {
                let until = self.until_now(*duration, you);
                // 自己的生物也能激怒（701.15a 没限制）：仁援妙手戴克费登先激怒翻出来的、再送给对手
                for t in self.who_objects(who, item) {
                    if self.is_on_battlefield(t) {
                        self.fx.goaded.push(Goaded { source: self.resolving_source(), target: t, by: you, until: until.clone() });
                    }
                }
            }
            ObjEffect::BecomeMonarch { who } => {
                if let Some(p) = self.fx_first_player(who, item).filter(|&p| self.stx_can_become_monarch(p)) {
                    self.fx.monarch = Some(p);
                    self.fx.monarch_source = Some(item.source);
                }
            }
            ObjEffect::AddTurn { who, num, setup } => {
                let n = self.amount(num, item).max(0);
                for p in self.who_players(who, item) {
                    for _ in 0..n {
                        self.fx.extra_turns.push(p);
                        self.fx.extra_turn_setup.push(setup.as_ref().map(|s| (std::sync::Arc::new((**s).clone()), src, you)));
                    }
                }
            }
            ObjEffect::AddPhase(spec) => self.fx_add_phase(spec, item),
        }
        Ok(NodeResult::Done)
    }

    /// 「除了它还有这条异能」：把变身者身上带着这个复制效果的触发、起动异能加进复制值。
    fn keep_this_ability(&self, t: ObjectId, def: &std::sync::Arc<crate::card::CardDef>) -> std::sync::Arc<crate::card::CardDef> {
        fn has_it(ab: &crate::card::Ability) -> bool {
            ab.nodes.iter().any(|n| matches!(&n.effect, crate::card::Effect::Obj(e) if matches!(e.as_ref(), ObjEffect::Clone { gain_this: true, .. })))
        }
        let old = self.obj(t).def.clone();
        let mut d = (**def).clone();
        // 被复制的对象若已带着同一条异能（复制了另一个变形者），不再叠一份：
        // 规则上是两份，但反复互相复制会指数膨胀，这里按一份算（已知简化）
        for tr in old.triggers.iter().filter(|tr| has_it(&tr.ability)) {
            if !d.triggers.contains(tr) {
                d.triggers.push(tr.clone());
            }
        }
        for a in old.activated.iter().filter(|a| has_it(&a.ability)) {
            if !d.activated.contains(a) {
                d.activated.push(a.clone());
            }
        }
        std::sync::Arc::new(d)
    }

    /// 点名里的第一位牌手；点到永久物就取它的操控者。
    fn fx_first_player(&self, w: &Who, item: &StackItem) -> Option<PlayerId> {
        self.who(w, item).into_iter().find_map(|t| match t {
            Target::Player(p) => Some(p),
            Target::Object(o) if self.obj(o).zone != Zone::Gone => Some(self.obj(o).controller),
            Target::Object(_) => None,
        })
    }

    /// 结算出一条持续效果；「直到回合结束」以外的期限记进 fx，到期时移除。
    pub(crate) fn add_timed(&mut self, affected: Vec<ObjectId>, mods: Vec<Mod>, until: Vec<Until>) {
        if mods.is_empty() {
            return;
        }
        let timestamp = self.next_timestamp();
        let eot = until == [Until::EndOfTurn];
        self.effects.push(ContinuousEffect { source: self.resolving_source(), timestamp, affected, mods, until_end_of_turn: eot });
        if until.contains(&Until::Perpetual) {
            self.fx.perpetual.push(timestamp);
            return;
        }
        if !eot && !until.is_empty() {
            self.fx.timed.push((timestamp, until));
        }
    }
}

impl Game {
    /// 召现挑牌（`Spellbook$`／`Choices$`／轮抓）：挑满 `count` 张返回 `Some(牌名)`；要问人时返回 `None`，
    /// 亮出的牌名先记进 scratch（[`Game::conjure_question`] 照它问），回答时不重抽。
    fn conjure_pick(
        &mut self,
        pool: &[String],
        offer: usize,
        count: &Amount,
        random: bool,
        filter: Option<&crate::card::ValidExpr>,
        item: &StackItem,
        answer: Option<Action>,
    ) -> Result<Option<Vec<String>>, EngineError> {
        let mut answer = answer;
        // 新的一次结算（不是回来交答案）：清掉上回的
        if answer.is_none() {
            self.fx.scratch.conjure_offer.clear();
            self.fx.scratch.conjure_picked.clear();
        }
        let want = self.amount(count, item).max(0) as usize;
        loop {
            let picked = self.fx.scratch.conjure_picked.clone();
            if picked.len() >= want {
                self.fx.scratch.conjure_picked.clear();
                return Ok(Some(picked));
            }
            if self.fx.scratch.conjure_offer.is_empty() {
                // 还能挑的：不重复、符合 Filter$、卡牌库里有
                let mut left: Vec<String> = pool.iter().filter(|n| !picked.contains(n) && self.conjure_fits(n, filter, item)).cloned().collect();
                if left.is_empty() {
                    self.fx.scratch.conjure_picked.clear();
                    return Ok(Some(picked));
                }
                if random {
                    let i = self.rng.below(left.len() as u64) as usize;
                    self.fx.scratch.conjure_picked.push(left.swap_remove(i));
                    continue;
                }
                if offer > 0 && left.len() > offer {
                    self.rng.shuffle(&mut left);
                    left.truncate(offer);
                }
                if left.len() == 1 {
                    self.fx.scratch.conjure_picked.push(left.remove(0));
                    continue;
                }
                self.fx.scratch.conjure_offer = left;
            }
            let offered = self.fx.scratch.conjure_offer.clone();
            match answer.take() {
                None => return Ok(None),
                Some(Action::PickOptions { picks }) if picks.len() == 1 && picks[0] < offered.len() => {
                    self.fx.scratch.conjure_picked.push(offered[picks[0]].clone());
                    self.fx.scratch.conjure_offer.clear();
                }
                Some(a) => return Err(EngineError::Illegal(format!("要挑一张召现的牌，不能 {a:?}"))),
            }
        }
    }

    /// 从全卡池随机一张（或亮出 `offer` 张挑一张）：亮出的牌名记在 scratch，回答时不重抽。
    fn conjure_random(&mut self, valid: &crate::card::ValidExpr, offer: usize, item: &StackItem, answer: Option<Action>) -> Result<Option<Vec<String>>, EngineError> {
        match answer {
            None => {
                let names: Vec<String> = self.random_outside_cards(valid, offer.max(1), item.source, item.controller).iter().map(|d| d.name.clone()).collect();
                if names.len() <= 1 {
                    return Ok(Some(names));
                }
                self.fx.scratch.conjure_offer = names;
                Ok(None)
            }
            Some(Action::PickOptions { picks }) if picks.len() == 1 && picks[0] < self.fx.scratch.conjure_offer.len() => {
                let name = self.fx.scratch.conjure_offer.swap_remove(picks[0]);
                self.fx.scratch.conjure_offer.clear();
                Ok(Some(vec![name]))
            }
            Some(a) => Err(EngineError::Illegal(format!("要挑一张牌，不能 {a:?}"))),
        }
    }

    /// 打完之后按伤害算输了没有：受到致命伤害、或受到死触伤害、或已经不在场。
    fn lethally_damaged(&self, id: ObjectId) -> bool {
        let o = self.obj(id);
        !self.is_on_battlefield(id) || o.damage > 0 && (o.deathtouched || o.damage >= self.chars(id).toughness.unwrap_or(0))
    }

    /// 召现挑牌的问题：亮出的牌名（scratch 里记着）挑一个。
    fn conjure_question(&self, chooser: PlayerId, src: ObjectId) -> Decision {
        let options = self.fx.scratch.conjure_offer.iter().map(|n| crate::decision::Opt::CardName(n.clone())).collect();
        Decision::PickOptions { player: chooser, source: Some(src), purpose: Purpose::Conjure, options, min: 1, max: 1 }
    }

    /// 牌表里这个牌名能不能召：卡牌库里有，且符合 `Filter$`（「法术力值等于 X」按来源算）。
    fn conjure_fits(&self, name: &str, filter: Option<&crate::card::ValidExpr>, item: &StackItem) -> bool {
        let Some(def) = self.outside_card(item.source, name) else { return false };
        filter.map_or(true, |v| self.def_fits(v, &def, (item.source, item.controller)))
    }
}
