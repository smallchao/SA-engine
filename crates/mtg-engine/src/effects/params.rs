//! 常规效果参数长尾的执行（定义在 card/effects/params.rs）：结算时选关键字、超出的伤害、记下移去／放上的指示物、逼挡，
//! 以及起动式异能的「任何牌手都可以起动」与减费。

use std::collections::BTreeMap;

use crate::card::ability::{Effect, Node};
use crate::card::effects::params::{FxpCond, FxpEffect, MustBlockSpec, RemWhat, TargetRuleKind};
use crate::card::{Keyword, Who};
use crate::decision::{Action, Decision, EngineError, Opt, Purpose};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::resolve::NodeResult;
use crate::state::{Game, StackItem, Target, TriggerCtx, Zone};

/// 这一块的局面状态。
#[derive(Clone, Debug, Default)]
pub struct FxpState {
    /// 来源名下记着的「不是对象」的条目数：移去的指示物每个算一条、记下的数量算一条（RememberedSize 要加上它）。
    /// 记下的数量本身存在来源记忆的 [`crate::card::effects::params::REM_NUMBER`] 下（RememberedNumber 取它）
    pub(crate) counted: BTreeMap<ObjectId, i32>,
    /// 结算到一半：第一问选好的结附物
    pub(crate) picked: Option<ObjectId>,
    /// 结算到一半：「弃一张符合的」（是）还是「弃够张数」（否）
    pub(crate) unless: Option<bool>,
    /// 正在问「弃一张符合的」还是「弃够张数」时，这个张数是几（界面写在按钮上）
    pub(crate) unless_count: usize,
    /// 正在执行「伤害不能被防止」的效果
    pub(crate) no_prevent: bool,
    /// 正在执行「伤害不能被转移」的效果
    pub(crate) no_redirect: bool,
    /// 正在执行「不能重生」的消灭：(筛选，None＝都不能, 来源, 操控者)
    pub(crate) no_regen: Option<(Option<crate::card::ValidExpr>, ObjectId, crate::ids::PlayerId)>,
    /// 正在执行「造成战斗伤害」的效果
    pub(crate) as_combat: bool,
    /// 本回合多挡几个进攻者：(生物, 几个；None＝任意多个, 回合)
    pub(crate) extra_blocks: Vec<(ObjectId, Option<u32>, u32)>,
    /// 结算到一半：移去指示物做到哪
    pub(crate) rc: Option<RcState>,
    /// 离开战场时改为放逐的永久物（LeaveBattlefield$ Exile）
    pub(crate) exile_on_leave: Vec<ObjectId>,
    /// 结算到一半：选好的几个对象
    pub(crate) picked_many: Option<Vec<ObjectId>>,
    /// 结算到一半：复制咒语之前堆叠有几项（之后多出来的就是复制品）
    pub(crate) copy_base: Option<usize>,
    /// 结算到一半：还要问改不改放的牌
    pub(crate) alt_pending: Option<Vec<ObjectId>>,
    /// 搜寻的「可以改放到另一个地方」：搜寻放牌时逐张当场问（effects/extra/zone.rs），不先放再搬
    pub(crate) alt_ask: Option<(Zone, bool)>,
    /// 反击前记下的、要在反击后消灭的来源（DestroyPermanent$）
    pub(crate) noted_sources: Vec<ObjectId>,
    /// 牌手为某件事记下的（选了战争／和平……）
    pub(crate) notes: Vec<(PlayerId, String)>,
    /// 牌为某件事记下的（`NoteCards$ TriggeredSource`，Maelstrom Archangel Avatar）：对象编号照最后已知信息留着
    pub(crate) card_notes: Vec<(ObjectId, String)>,
    /// 放上堆叠后等别人选目标的：(堆叠项的序号, 目标位)
    pub(crate) deferred: Option<(u64, usize)>,
    /// 放上堆叠后等对手选模式的（「由一位对手选一项」且有模式取目标）：堆叠项的序号
    pub(crate) deferred_mode: Option<u64>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct RcState {
    /// 要从哪些对象上移（progress 是做到第几个）
    targets: Vec<ObjectId>,
    /// 这个对象上还要移几个（任意种类分几次移时）
    remaining: Option<i32>,
    /// 这一次移的种类（已经选好）
    kind: Option<crate::card::CounterKind>,
    /// 这个对象上已经移过的种类
    done: Vec<crate::card::CounterKind>,
}

impl Game {
    pub(crate) fn exec_fxp(&mut self, e: &FxpEffect, item: &StackItem, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        let src = item.source;
        match e {
            FxpEffect::KwChoice { inner, choices } => {
                let pick = match answer {
                    Some(Action::PickOptions { picks }) if picks.len() == 1 && picks[0] < choices.len() => picks[0],
                    Some(a) => return Err(EngineError::Illegal(format!("要选一个关键字，不能 {a:?}"))),
                    None if choices.len() == 1 => 0,
                    None => {
                        let options = choices.iter().map(|(n, _)| Opt::Keyword(n.clone())).collect();
                        return Ok(NodeResult::Need(Decision::PickOptions { player: item.controller, source: Some(src), purpose: Purpose::ChooseKeyword, options, min: 1, max: 1 }));
                    }
                };
                let inner = with_keyword((**inner).clone(), choices[pick].1.clone());
                self.exec_node(&Node { effect: inner, condition: None, optional: false }, item, None)
            }
            FxpEffect::ProtectionFromPlayers { inner, who, only_opponents, opponents_of } => {
                let you = item.controller;
                let mut from: Vec<crate::ids::PlayerId> = self.who_players(who, item);
                if *only_opponents {
                    from.retain(|&p| self.opponents(you).contains(&p));
                }
                if *opponents_of {
                    from = from.iter().flat_map(|&p| self.opponents(p)).collect();
                }
                from.sort();
                from.dedup();
                let kws: Vec<Keyword> = from.into_iter().map(Keyword::ProtectionFromPlayer).collect();
                // 增益作用于牌手（「你获得来自那位牌手的保护」）：记成牌手的保护
                let (target, duration) = match inner.as_ref() {
                    Effect::Pump { who, permanent, .. } => (who.clone(), if *permanent { crate::card::duration::Duration::Permanent } else { crate::card::duration::Duration::EndOfTurn }),
                    Effect::Tail(t) => match t.as_ref() {
                        crate::card::effects::misc::TailEffect::Pump(p) => (p.who.clone(), p.duration),
                        _ => return Ok(NodeResult::Done),
                    },
                    _ => return Ok(NodeResult::Done),
                };
                let players = self.who_players(&target, item);
                if !players.is_empty() && self.who_objects(&target, item).is_empty() {
                    let until = self.until_now(duration, you);
                    for p in players {
                        for k in &kws {
                            self.fx.player_prot.push((p, k.clone(), until.clone(), self.resolving_source()));
                        }
                    }
                    return Ok(NodeResult::Done);
                }
                let mut e = (**inner).clone();
                for k in kws {
                    e = with_keyword(e, k);
                }
                self.exec_node(&Node { effect: e, condition: None, optional: false }, item, None)
            }
            FxpEffect::LandwalkOf { inner, from } => {
                // 那块地（已离场的按最后已知信息）的每个地类别
                let mut types: Vec<String> = Vec::new();
                for o in self.who_objects(from, item) {
                    for s in &self.chars(o).types.subtypes {
                        if crate::card::statics::layer_mods::is_land_type(s) && !types.contains(s) {
                            types.push(s.clone());
                        }
                    }
                }
                let mut e = (**inner).clone();
                for t in types {
                    e = with_keyword(e, Keyword::Landwalk(t));
                }
                self.exec_node(&Node { effect: e, condition: None, optional: false }, item, None)
            }
            FxpEffect::KwRandom { inner, choices, n, fresh } => {
                // 「不重复」而作用对象是好几个目标：逐个对象各按自己已有的挑（目标位里每次只放这一个）
                if let (true, Some(crate::card::Who::Slot(slot))) = (*fresh, pump_who(inner)) {
                    let objs: Vec<ObjectId> = self.who_objects(&crate::card::Who::Slot(slot), item);
                    if objs.len() > 1 {
                        for o in objs {
                            let mut one = item.clone();
                            if let Some(ts) = one.targets.get_mut(slot) {
                                *ts = vec![Target::Object(o)];
                            }
                            let have = self.chars(o).keywords.clone();
                            let mut pool: Vec<Keyword> = choices.iter().filter(|k| !have.contains(k)).cloned().collect();
                            let mut e = (**inner).clone();
                            for _ in 0..*n {
                                if pool.is_empty() {
                                    break;
                                }
                                let i = self.rng.below(pool.len() as u64) as usize;
                                e = with_keyword(e, pool.remove(i));
                            }
                            self.exec_node(&Node { effect: e, condition: None, optional: false }, &one, None)?;
                        }
                        return Ok(NodeResult::Done);
                    }
                }
                // 随机挑（只用局面里的随机数）；「不重复」看作用对象此刻已有的
                let have: Vec<Keyword> = match (*fresh, pump_who(inner)) {
                    (true, Some(w)) => self.who_objects(&w, item).into_iter().next().map(|o| self.chars(o).keywords.clone()).unwrap_or_default(),
                    _ => vec![],
                };
                let mut pool: Vec<Keyword> = choices.iter().filter(|k| !have.contains(k)).cloned().collect();
                let mut inner = (**inner).clone();
                for _ in 0..*n {
                    if pool.is_empty() {
                        break;
                    }
                    let i = self.rng.below(pool.len() as u64) as usize;
                    inner = with_keyword(inner, pool.remove(i));
                }
                self.exec_node(&Node { effect: inner, condition: None, optional: false }, item, None)
            }
            FxpEffect::Excess { inner, name, valid } => {
                // 伤害前各永久物还差多少致命伤害（120.4a）
                let lethal: BTreeMap<ObjectId, i32> = self.battlefield.iter().map(|&o| (o, self.lethal_left(o))).collect();
                let own = self.mem.capture.is_none();
                if own {
                    self.mem.capture = Some(Vec::new());
                }
                let start = self.mem.capture.as_ref().map_or(0, Vec::len);
                let r = self.exec_node(&Node { effect: (**inner).clone(), condition: None, optional: false }, item, None);
                let events: Vec<Event> = self.mem.capture.as_ref().map(|c| c[start.min(c.len())..].to_vec()).unwrap_or_default();
                if own {
                    self.mem.capture = None;
                }
                let mut excess = 0;
                for ev in &events {
                    if let Event::Damage { source, target: Target::Object(o), amount, .. } = ev {
                        let Some(&left) = lethal.get(o) else { continue };
                        let left = self.deathtouch_lethal(*source, *o, left);
                        if valid.as_ref().is_some_and(|v| !self.card_matches(v, *o, src, item.controller)) {
                            continue;
                        }
                        excess += (amount - left).max(0);
                    }
                }
                self.memory_mut(src).stored.insert(name.clone(), excess);
                r
            }
            FxpEffect::Remember { what, keep } => {
                self.fxp_remember(what, *keep, item);
                Ok(NodeResult::Done)
            }
            FxpEffect::ForgetImprinted(w) => {
                let gone = self.who_objects(w, item);
                self.memory_mut(src).imprinted.retain(|o| !gone.contains(o));
                Ok(NodeResult::Done)
            }
            FxpEffect::MustBlock(m) => self.fxp_must_block(m, item, answer),
            FxpEffect::Act(_) => Ok(NodeResult::Done),
            FxpEffect::CopyNamed { script, amount, controller, tapped, attach_to, remember } => {
                let def = if script.is_empty() {
                    self.memory(src).and_then(|m| m.named.last().cloned()).and_then(|n| self.outside_card(src, &n))
                } else {
                    self.token_def(src, script)
                };
                let Some(def) = def else { return Ok(NodeResult::Done) };
                let n = self.amount(amount, item);
                let made = self.copy_tokens_of(&[def], n, controller.as_ref(), *tapped, attach_to.as_ref(), item);
                if *remember {
                    self.remember(src, made.into_iter().map(Target::Object));
                }
                Ok(NodeResult::Done)
            }
            FxpEffect::CopyRandom { valid, amount, controller, attach_to } => {
                let n = self.amount(amount, item).max(0) as usize;
                let defs = self.random_outside_cards(valid, n, src, item.controller);
                self.copy_tokens_of(&defs, 1, controller.as_ref(), false, attach_to.as_ref(), item);
                Ok(NodeResult::Done)
            }
            FxpEffect::Attach(a) => self.fxp_attach_effect(a, item, answer),
            FxpEffect::Discard { who, how } => self.fxp_discard(who, how, item, answer),
            FxpEffect::Radiance { inner, slot } => {
                let base: Vec<Target> = self.who(&Who::Slot(*slot), item);
                let mut colors: Vec<crate::mana::Color> = Vec::new();
                for t in &base {
                    if let Target::Object(o) = t {
                        colors.extend(self.chars(*o).colors.iter().copied());
                    }
                }
                let mut all = base.clone();
                for &o in &self.battlefield {
                    let t = Target::Object(o);
                    if !all.contains(&t) && self.is_creature(o) && self.chars(o).colors.iter().any(|c| colors.contains(c)) {
                        all.push(t);
                    }
                }
                // 作用对象已编译成「整项的目标」：换成这一组
                let it = StackItem { targets: vec![all], ..item.clone() };
                self.exec_node(&Node { effect: (**inner).clone(), condition: None, optional: false }, &it, answer)
            }
            FxpEffect::NoPrevent(inner) => {
                let was = self.fxp.no_prevent;
                self.fxp.no_prevent = true;
                let r = self.exec_node(&Node { effect: (**inner).clone(), condition: None, optional: false }, item, answer);
                self.fxp.no_prevent = was;
                r
            }
            FxpEffect::NoRegen { inner, valid } => {
                let was = self.fxp.no_regen.take();
                self.fxp.no_regen = Some((valid.clone(), item.source, item.controller));
                let r = self.exec_node(&Node { effect: (**inner).clone(), condition: None, optional: false }, item, answer);
                self.fxp.no_regen = was;
                r
            }
            FxpEffect::AsCombat(inner) => {
                let was = self.fxp.as_combat;
                self.fxp.as_combat = true;
                let r = self.exec_node(&Node { effect: (**inner).clone(), condition: None, optional: false }, item, answer);
                self.fxp.as_combat = was;
                r
            }
            FxpEffect::Placer { inner, who } => {
                let placer = match who {
                    None => Some(None),
                    Some(w) => self
                        .who(w, item)
                        .into_iter()
                        .next()
                        .map(|t| match t {
                            Target::Player(p) => Some(p),
                            Target::Object(o) => Some(self.obj(o).controller),
                        })
                        .or(self.tail.placer),
                };
                let was = std::mem::replace(&mut self.tail.placer, placer);
                let r = self.exec_node(&Node { effect: (**inner).clone(), condition: None, optional: false }, item, answer);
                self.tail.placer = was;
                r
            }
            FxpEffect::Digital(d) => self.exec_digital(d, item, answer),
            FxpEffect::NoRedirect(inner) => {
                let was = self.fxp.no_redirect;
                self.fxp.no_redirect = true;
                let r = self.exec_node(&Node { effect: (**inner).clone(), condition: None, optional: false }, item, answer);
                self.fxp.no_redirect = was;
                r
            }
            FxpEffect::ExileDying { inner, who, linked } => {
                let (r, events) = self.fxp_capturing(inner, item, answer);
                let hit: Vec<ObjectId> = match who {
                    Some(w) => self.who_objects(w, item),
                    None => events.iter().filter_map(|e| if let Event::Damage { target: Target::Object(o), .. } = e { Some(*o) } else { None }).collect(),
                };
                for o in hit {
                    if self.is_on_battlefield(o) {
                        self.tail.exile_if_dies.push((o, self.turn));
                        if *linked {
                            let host = self.effect_host(src);
                            self.tail.exile_if_dies_with.push((o, host));
                        }
                    }
                }
                r
            }
            FxpEffect::Link(inner) => {
                let (r, events) = self.fxp_capturing(inner, item, answer);
                if self.is_on_battlefield(src) {
                    for e in &events {
                        if let Event::ZoneChanged { to, to_zone: Zone::Exile, .. } = e {
                            self.tail_link(src, *to, None, None);
                        }
                    }
                }
                r
            }
            FxpEffect::ExtraBlocks { who, amount } => {
                for o in self.who_objects(who, item) {
                    if self.is_on_battlefield(o) {
                        self.fxp.extra_blocks.push((o, *amount, self.turn));
                    }
                }
                Ok(NodeResult::Done)
            }
            FxpEffect::TapChoose { valid, amount, any, untap, chooser } => {
                let p = match chooser {
                    Some(w) => self.one_player(w, item).unwrap_or(item.controller),
                    None => item.controller,
                };
                let options: Vec<ObjectId> = self.battlefield.iter().copied().filter(|&o| self.card_matches(valid, o, src, item.controller) && self.obj(o).tapped == *untap).collect();
                let n = (self.amount(amount, item).max(0) as usize).min(options.len());
                let min = if *any { 0 } else { n };
                let chosen = match answer {
                    Some(Action::PickCards { cards }) if cards.len() >= min && cards.len() <= n && cards.iter().all(|c| options.contains(c)) => cards,
                    Some(a) => return Err(EngineError::Illegal(format!("要选横置／重置哪些，不能 {a:?}"))),
                    None if min == n && n == options.len() => options,
                    None => return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(src), purpose: Purpose::ChooseCard, options, min, max: n })),
                };
                for o in chosen {
                    if *untap {
                        self.untap(o);
                    } else {
                        self.tap(o);
                    }
                }
                Ok(NodeResult::Done)
            }
            FxpEffect::SacrificeX { valid, amount, who, destroy, strict, random, any } => {
                let n = self.amount(amount, item).max(0) as usize;
                let players = self.who_players(who, item);
                let mut answer = answer;
                while self.progress < players.len() {
                    let p = players[self.progress];
                    let mut options: Vec<ObjectId> = self.permanents_of(p).into_iter().filter(|&id| self.card_matches(valid, id, src, item.controller)).collect();
                    // 「牺牲两个食物」：不够数就一个也不牺牲
                    let chosen = if *strict && options.len() < n {
                        vec![]
                    } else if options.len() <= n && !*any {
                        options
                    } else if *random {
                        self.rng.shuffle(&mut options);
                        options.truncate(n);
                        options
                    } else {
                        match answer.take() {
                            Some(Action::PickCards { cards }) if (cards.len() == n || (*any && cards.len() <= n)) && cards.iter().all(|c| options.contains(c)) => cards,
                            Some(a) => return Err(EngineError::Illegal(format!("要选哪几个，不能 {a:?}"))),
                            None => {
                                let (min, max) = if *any { (0, n.min(options.len())) } else { (n, n) };
                                return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(src), purpose: if *destroy { Purpose::ChooseCard } else { Purpose::Sacrifice }, options, min, max }));
                            }
                        }
                    };
                    for id in chosen {
                        if *destroy {
                            self.destroy(id);
                        } else {
                            self.sacrifice(id);
                        }
                    }
                    self.progress += 1;
                }
                Ok(NodeResult::Done)
            }
            FxpEffect::WithCounters { inner, counters } => {
                // 衍生物带着指示物进场（122.6）；中途停下来问人再回来的，事后补放
                let with: Vec<(crate::card::CounterKind, i32)> = counters.iter().map(|(k, a)| (k.clone(), self.amount(a, item))).collect();
                let saved = std::mem::replace(&mut self.tail.enter_with, with);
                let (r, events) = self.fxp_capturing(inner, item, answer);
                self.tail.enter_with = saved;
                let done = std::mem::take(&mut self.tail.entered_with);
                for e in &events {
                    if let Event::TokenCreated { card, .. } = e {
                        if done.contains(card) {
                            continue;
                        }
                        for (k, a) in counters {
                            let n = self.amount(a, item);
                            self.add_counters(*card, k.clone(), n);
                        }
                    }
                }
                r
            }
            FxpEffect::DrawUpTo { who, amount } => {
                let n = self.amount(amount, item).max(0);
                let players = self.who_players(who, item);
                let mut answer = answer;
                while self.progress < players.len() {
                    let p = players[self.progress];
                    let k = match answer.take() {
                        Some(Action::PickNumber { n: k }) if (0..=n).contains(&k) => k,
                        Some(a) => return Err(EngineError::Illegal(format!("要选抓几张，不能 {a:?}"))),
                        None if n == 0 => 0,
                        None => return Ok(NodeResult::Need(Decision::PickNumber { player: p, source: Some(src), purpose: Purpose::ChooseNumber, min: 0, max: n })),
                    };
                    self.draw_cards(p, k);
                    self.progress += 1;
                }
                Ok(NodeResult::Done)
            }
            FxpEffect::Seq(list) => {
                // 有一步要提问（含多人同时问的批次，回的是 Waiting）：拆成本项的几节，各自走提问、回答、续接；
                // 就地连做会把 Waiting 当成做完，答案落空（戴立克皇帝三人局两位对手的反派抉择都没生效）
                if self.splices_into_resolution(item) && e.needs_decisions() {
                    self.splice(item, list.iter().map(|e| Node { effect: e.clone(), condition: None, optional: false }).collect());
                    return Ok(NodeResult::Done);
                }
                for e in list {
                    if let NodeResult::Need(d) = self.exec_node(&Node { effect: e.clone(), condition: None, optional: false }, item, None)? {
                        return Ok(NodeResult::Need(d));
                    }
                }
                Ok(NodeResult::Done)
            }
            FxpEffect::DamageAllFrom { amount, cards, players, source } => {
                let n = self.amount(amount, item);
                let Some(from) = self.defined(source, item).into_iter().find_map(|t| if let Target::Object(o) = t { Some(o) } else { None }) else { return Ok(NodeResult::Done) };
                let mut hits: Vec<Target> = Vec::new();
                if let Some(v) = cards {
                    hits.extend(self.matching_permanents(v, item).into_iter().map(Target::Object));
                }
                if let Some(v) = players {
                    hits.extend(self.alive().into_iter().filter(|&p| self.player_matches_from(v, p, item.controller, Some(item.source))).map(Target::Player));
                }
                for t in hits {
                    self.deal_damage(from, t, n, false);
                }
                Ok(NodeResult::Done)
            }
            FxpEffect::DamageEachRelative { valid, amount, to_attached } => {
                let n = self.amount(amount, item);
                // 先定好每一笔（来源、对象），再一起造成
                let hits: Vec<(ObjectId, Target)> = self
                    .matching_permanents(valid, item)
                    .into_iter()
                    .filter_map(|s| {
                        let o = self.obj(s);
                        if *to_attached { o.attached_to.filter(|&a| self.is_on_battlefield(a)).map(|a| (s, Target::Object(a))) } else { Some((s, Target::Player(o.controller))) }
                    })
                    .collect();
                for (s, t) in hits {
                    self.deal_damage(s, t, n, false);
                }
                Ok(NodeResult::Done)
            }
            FxpEffect::TargetRule { .. } => Ok(NodeResult::Done),
            FxpEffect::ChooseFirst { valid, chooser, inner } => {
                let mut answer = answer;
                if self.fxp.picked.is_none() {
                    let p = match chooser {
                    Some(w) => self.one_player(w, item).unwrap_or(item.controller),
                    None => item.controller,
                };
                    let options: Vec<ObjectId> = self.battlefield.iter().copied().filter(|&o| self.card_matches(valid, o, src, item.controller)).collect();
                    let pick = match answer.take() {
                        Some(Action::PickCards { cards }) if cards.len() == 1 && options.contains(&cards[0]) => cards[0],
                        Some(a) => return Err(EngineError::Illegal(format!("要选一个，不能 {a:?}"))),
                        None if options.is_empty() => return Ok(NodeResult::Done),
                        None if options.len() == 1 => options[0],
                        None => return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(src), purpose: Purpose::ChooseCard, options, min: 1, max: 1 })),
                    };
                    self.fxp.picked = Some(pick);
                }
                let pick = self.fxp.picked.expect("刚选好");
                // 里面那个效果点名「选过的牌」：临时换成这一张，做完还原
                let old = std::mem::replace(&mut self.memory_mut(src).chosen_cards, vec![pick]);
                let r = self.exec_node(&Node { effect: (**inner).clone(), condition: None, optional: false }, item, answer);
                self.memory_mut(src).chosen_cards = old;
                if !matches!(r, Ok(NodeResult::Need(_))) {
                    self.fxp.picked = None;
                }
                r
            }
            FxpEffect::AttachNew { inner, to } => {
                let host = self.who_objects(to, item).into_iter().find(|&o| self.is_on_battlefield(o));
                let (r, events) = self.fxp_capturing(inner, item, answer);
                if let Some(h) = host {
                    for e in &events {
                        if let Event::TokenCreated { card, .. } = e {
                            if self.fxp_can_attach(*card, h) {
                                self.fxp_attach(*card, h);
                            }
                        }
                    }
                }
                r
            }
            FxpEffect::BlockingNew { inner, attacker } => {
                let attackers = self.who_objects(attacker, item);
                let (r, events) = self.fxp_capturing(inner, item, answer);
                for e in &events {
                    let card = match e {
                        Event::TokenCreated { card, .. } => card,
                        // 衍生物也发一条从 Gone 来的换区，别算两次
                        Event::ZoneChanged { to, from_zone, to_zone: Zone::Battlefield, .. } if *from_zone != Zone::Gone => to,
                        _ => continue,
                    };
                    let Some(c) = self.combat.as_mut() else { continue };
                    // 进场时就在阻挡（不算宣告阻挡，509.1 之外）
                    for &a in &attackers {
                        if c.attackers.iter().any(|(x, _)| *x == a) {
                            c.blocks.push((*card, a));
                            if !c.blocked.contains(&a) {
                                c.blocked.push(a);
                            }
                        }
                    }
                }
                r
            }
            FxpEffect::NoteCards { cards, keys } => {
                for c in self.who_objects(cards, item) {
                    for k in keys {
                        if !self.fxp.card_notes.iter().any(|(q, x)| *q == c && x == k) {
                            self.fxp.card_notes.push((c, k.clone()));
                        }
                    }
                }
                Ok(NodeResult::Done)
            }
            FxpEffect::Note { who, keys, clear } => {
                // 清掉记录时，记下的牌也一起清
                if *clear {
                    self.fxp.card_notes.retain(|(_, x)| !keys.contains(x));
                }
                for p in self.who_players(who, item) {
                    for k in keys {
                        self.fxp.notes.retain(|(q, x)| !(*q == p && x == k));
                        if !clear {
                            self.fxp.notes.push((p, k.clone()));
                        }
                    }
                }
                Ok(NodeResult::Done)
            }
            FxpEffect::RememberTop { who, amount } => {
                let n = self.amount(amount, item).max(0) as usize;
                if let Some(&p) = self.who_players(who, item).first() {
                    let top: Vec<Target> = self.player(p).library.iter().rev().take(n).map(|&c| Target::Object(c)).collect();
                    self.remember(src, top);
                }
                Ok(NodeResult::Done)
            }
            FxpEffect::FollowRemembered => {
                let follow = |g: &Game, mut id: ObjectId| {
                    while let Some(n) = g.obj(id).moved_to {
                        id = n;
                    }
                    id
                };
                let old = self.memory(src).map(|m| m.remembered.clone()).unwrap_or_default();
                let now: Vec<Target> = old.into_iter().map(|t| if let Target::Object(o) = t { Target::Object(follow(self, o)) } else { t }).collect();
                self.memory_mut(src).remembered = now;
                Ok(NodeResult::Done)
            }
            FxpEffect::AltDest { inner, zone, bottom } => {
                // 搜寻：挑好牌、放之前逐张问放原处还是另一处，一次放到位（只换一次区）
                if matches!(&**inner, Effect::Tail(t) if matches!(**t, crate::card::effects::misc::TailEffect::Fetch(_))) {
                    let was = self.fxp.alt_ask.replace((*zone, *bottom));
                    let r = self.exec_node(&Node { effect: (**inner).clone(), condition: None, optional: false }, item, answer);
                    self.fxp.alt_ask = was;
                    return r;
                }
                // 别的（反击后放牌库顶或底）：放好之后逐张问要不要改放
                if self.fxp.alt_pending.is_none() {
                    let (r, events) = self.fxp_capturing(inner, item, answer);
                    if let NodeResult::Need(d) = r? {
                        return Ok(NodeResult::Need(d));
                    }
                    let moved: Vec<ObjectId> = events.iter().filter_map(|e| if let Event::ZoneChanged { to, from_zone, .. } = e { (*from_zone != Zone::Gone).then_some(*to) } else { None }).collect();
                    self.fxp.alt_pending = Some(moved);
                    return self.fxp_alt_dest_step(*zone, *bottom, item, None);
                }
                self.fxp_alt_dest_step(*zone, *bottom, item, answer)
            }
            FxpEffect::DestroyStackSource(who) => {
                // 反击之前：记下被反击的异能来自哪个永久物（反击之后堆叠上就没有它了）
                self.fxp.noted_sources = self.who_objects(who, item).into_iter().filter(|&o| self.is_stack_ability(o)).filter_map(|o| self.stack_pos(o).map(|p| self.stack[p].source)).collect();
                Ok(NodeResult::Done)
            }
            FxpEffect::DestroyNotedSources => {
                for s in std::mem::take(&mut self.fxp.noted_sources) {
                    if self.is_on_battlefield(s) {
                        self.destroy(s);
                    }
                }
                Ok(NodeResult::Done)
            }
            FxpEffect::IfWouldDestroy { inner, valid } => {
                let targets = crate::card::effects::params::affected(inner).map(|w| self.who_objects(&w, item)).unwrap_or_default();
                if !targets.iter().any(|&t| self.fxp_spell_would_destroy(t, valid, src, item.controller)) {
                    return Ok(NodeResult::Done);
                }
                self.exec_node(&Node { effect: (**inner).clone(), condition: None, optional: false }, item, answer)
            }
            FxpEffect::PumpShared { inner, zones, restrict, keywords } => {
                // 共有的挑出来（族展开成它们有的全部实例，crate::keywords::dynamic）再给增益
                let mut e = (**inner).clone();
                for k in self.shared_keywords(keywords, zones, restrict, Some(src), item.controller) {
                    e = with_keyword(e, k);
                }
                self.exec_node(&Node { effect: e, condition: None, optional: false }, item, answer)
            }
            FxpEffect::CountersAnyZone { who, kind, amount } => {
                let n = self.amount(amount, item);
                for o in self.who_objects(who, item) {
                    self.add_counters(o, kind.clone(), n);
                }
                Ok(NodeResult::Done)
            }
            FxpEffect::CountersAllIn { zone, valid, kind, amount, remove } => {
                let n = self.amount(amount, item);
                for o in self.cards_in_zones(&[*zone]) {
                    if self.card_matches(valid, o, src, item.controller) {
                        if *remove {
                            self.remove_counters(o, kind.clone(), n);
                        } else {
                            self.add_counters(o, kind.clone(), n);
                        }
                    }
                }
                Ok(NodeResult::Done)
            }
            FxpEffect::SetChosenPlayer(w) => {
                if let Some(p) = self.one_player(w, item) {
                    self.memory_mut(src).chosen_player = Some(p);
                }
                Ok(NodeResult::Done)
            }
            FxpEffect::AttachToPlayer { inner, player } => {
                let p = self.who_players(player, item).first().copied();
                let (r, events) = self.fxp_capturing(inner, item, answer);
                if let Some(p) = p {
                    for e in &events {
                        if let Event::ZoneChanged { to, to_zone: Zone::Battlefield, .. } = e {
                            if self.obj(*to).def.is_aura() && self.is_on_battlefield(*to) {
                                self.obj_mut(*to).attached_to = None;
                                self.attach_to_player(*to, p);
                            }
                        }
                    }
                }
                r
            }
            FxpEffect::CopyMod { inner, remember } => {
                let base = *self.fxp.copy_base.get_or_insert(self.stack.len());
                if let NodeResult::Need(d) = self.exec_node(&Node { effect: (**inner).clone(), condition: None, optional: false }, item, answer)? {
                    return Ok(NodeResult::Need(d));
                }
                self.fxp.copy_base = None;
                let copies: Vec<ObjectId> = self.stack.iter().skip(base).filter_map(|s| s.card).collect();
                if *remember {
                    self.remember(src, copies.into_iter().map(Target::Object));
                }
                Ok(NodeResult::Done)
            }
            FxpEffect::Distribute { valid, min, max, kind, total, each } => {
                let total = self.amount(total, item).max(0);
                let mut answer = answer;
                let chosen = match self.fxp.picked_many.clone() {
                    Some(c) => c,
                    None => {
                        let options: Vec<ObjectId> = self.battlefield.iter().copied().filter(|&o| self.card_matches(valid, o, src, item.controller)).collect();
                        let cap = if each.is_some() { usize::MAX } else { total as usize };
                        let hi = (self.amount(max, item).max(0) as usize).min(options.len()).min(cap);
                        let lo = (self.amount(min, item).max(0) as usize).min(hi);
                        match answer.take() {
                            Some(Action::PickCards { cards }) if cards.len() >= lo && cards.len() <= hi && cards.iter().all(|c| options.contains(c)) => cards,
                            Some(a) => return Err(EngineError::Illegal(format!("要选分给哪几个，不能 {a:?}"))),
                            None if lo == hi && hi == options.len() => options,
                            None => {
                                let purpose = if each.is_some() { Purpose::ChooseCard } else { Purpose::DivideCounters };
                                return Ok(NodeResult::Need(Decision::PickCards { player: item.controller, source: Some(src), purpose, options, min: lo, max: hi }));
                            }
                        }
                    }
                };
                // 不分配：选中的每个各放一样多
                if let Some(n) = each {
                    let n = self.amount(n, item);
                    for o in chosen {
                        if self.is_on_battlefield(o) {
                            self.add_counters(o, kind.clone(), n);
                        }
                    }
                    return Ok(NodeResult::Done);
                }
                let spec = crate::allocate::AllocSpec::new(total, chosen.iter().map(|&o| Target::Object(o)).collect(), 1);
                let amounts: Vec<i32> = match (spec.forced(), answer) {
                    (Some(f), _) => f,
                    (None, Some(Action::Allocate { amounts })) => {
                        spec.validate(&amounts).map_err(EngineError::Illegal)?;
                        amounts
                    }
                    (None, None) => {
                        self.fxp.picked_many = Some(chosen.clone());
                        let suggested = spec.suggest();
                        return Ok(NodeResult::Need(Decision::Allocate { player: item.controller, source: Some(src), purpose: Purpose::DivideCounters, spec, suggested }));
                    }
                    (None, Some(a)) => return Err(EngineError::Illegal(format!("要分配指示物，不能 {a:?}"))),
                };
                self.fxp.picked_many = None;
                for (o, n) in chosen.into_iter().zip(amounts) {
                    if self.is_on_battlefield(o) {
                        self.add_counters(o, kind.clone(), n);
                    }
                }
                Ok(NodeResult::Done)
            }
            FxpEffect::ExileOnLeave(w) => {
                let ids: Vec<ObjectId> = w.as_ref().map(|w| self.who_objects(w, item)).unwrap_or_default();
                for o in ids {
                    if self.is_on_battlefield(o) && !self.fxp.exile_on_leave.contains(&o) {
                        self.fxp.exile_on_leave.push(o);
                    }
                }
                Ok(NodeResult::Done)
            }
            FxpEffect::RemoveCounters(r) => self.fxp_remove_counters(r, item, answer),
            FxpEffect::DamageExcessTo { amount, to, excess_to, source, only_if, remember } => {
                let n = self.amount(amount, item);
                let Some(t) = self.who(to, item).into_iter().next() else { return Ok(NodeResult::Done) };
                let from = match source {
                    Some(d) => match self.defined(d, item).into_iter().find_map(|t| if let Target::Object(o) = t { Some(o) } else { None }) {
                        Some(o) => o,
                        None => return Ok(NodeResult::Done),
                    },
                    None => src,
                };
                let redirect = only_if.as_ref().map_or(true, |v| self.card_matches(v, from, item.source, item.controller));
                let (first, rest) = match t {
                    Target::Object(o) if redirect => {
                        let left = self.deathtouch_lethal(from, o, self.lethal_left(o));
                        (n.min(left), (n - left).max(0))
                    }
                    _ => (n, 0),
                };
                // 超出的部分由谁承受在造成伤害前就定下（那个生物此刻的操控者）
                let excess_to: Vec<Target> = self.who(excess_to, item);
                self.deal_damage(from, t, first, false);
                if rest > 0 {
                    for e in excess_to {
                        self.deal_damage(from, e, rest, false);
                    }
                    if *remember {
                        *self.fxp.counted.entry(src).or_default() += 1;
                        *self.memory_mut(src).stored.entry(crate::card::effects::params::REM_NUMBER.to_string()).or_default() += rest;
                    }
                }
                Ok(NodeResult::Done)
            }
            FxpEffect::CountersPer { who, kind, amount } => {
                for o in self.who_objects(who, item) {
                    if self.is_on_battlefield(o) {
                        let n = self.eval_amount(amount, o, item.controller, item.x, &item.ctx);
                        self.add_counters(o, kind.clone(), n);
                    }
                }
                Ok(NodeResult::Done)
            }
            FxpEffect::CountersUpTo { who, kind, amount, max_total } => {
                let Some(o) = self.who_objects(who, item).into_iter().find(|&o| self.is_on_battlefield(o)) else { return Ok(NodeResult::Done) };
                let have = self.obj(o).counters.get(kind).copied().unwrap_or(0);
                let mut n = self.amount(amount, item).max(0);
                if let Some(m) = max_total {
                    n = n.min((m - have).max(0));
                }
                let k = match answer {
                    Some(Action::PickNumber { n: k }) if (0..=n).contains(&k) => k,
                    Some(a) => return Err(EngineError::Illegal(format!("要选放几个，不能 {a:?}"))),
                    None if n == 0 => 0,
                    None => return Ok(NodeResult::Need(Decision::PickNumber { player: item.controller, source: Some(src), purpose: Purpose::CounterAmount, min: 0, max: n })),
                };
                self.add_counters(o, kind.clone(), k);
                Ok(NodeResult::Done)
            }
            FxpEffect::MoreOfExisting { who, amount, each } => {
                let n = self.amount(amount, item);
                let list = self.who(who, item);
                let mut answer = answer;
                while self.progress < list.len() {
                    let t = list[self.progress];
                    let have: Vec<crate::card::CounterKind> = match t {
                        Target::Object(o) if self.is_on_battlefield(o) => self.obj(o).counters.iter().filter(|(_, &c)| c > 0).map(|(k, _)| k.clone()).collect(),
                        Target::Player(p) => self.player(p).counters.iter().filter(|(_, &c)| c > 0).map(|(k, _)| k.clone()).collect(),
                        _ => vec![],
                    };
                    // 每种都放，或者只有一种可选；否则问控制者选哪一种（一个都没有就什么也不放）
                    let kinds = if *each || have.len() <= 1 {
                        have
                    } else {
                        match answer.take() {
                            Some(Action::PickOptions { picks }) if picks.len() == 1 && picks[0] < have.len() => vec![have[picks[0]].clone()],
                            Some(a) => return Err(EngineError::Illegal(format!("要选指示物种类，不能 {a:?}"))),
                            None => {
                                let source = if let Target::Object(o) = t { Some(o) } else { Some(src) };
                                let options = have.iter().map(crate::effects::extra::variants::counter_opt).collect();
                                return Ok(NodeResult::Need(Decision::PickOptions { player: item.controller, source, purpose: Purpose::CounterKind, options, min: 1, max: 1 }));
                            }
                        }
                    };
                    for k in kinds {
                        match t {
                            Target::Object(o) => self.add_counters(o, k, n),
                            Target::Player(p) => self.add_player_counter(p, k, n),
                        }
                    }
                    self.progress += 1;
                }
                Ok(NodeResult::Done)
            }
            FxpEffect::ReorderMoved { keep, by_controller } => {
                let events: Vec<Event> = if *keep { self.mem.capture.clone().unwrap_or_default() } else { self.mem.capture.take().unwrap_or_default() };
                let moved: Vec<ObjectId> = events.iter().filter_map(|e| if let Event::ZoneChanged { to, to_zone: Zone::Library, .. } = e { Some(*to) } else { None }).collect();
                // 按拥有者分；这里只排第一位拥有者的（放回牌库的都是同一位牌手的牌）
                let Some(&first) = moved.first() else { return Ok(NodeResult::Done) };
                let owner = self.obj(first).owner;
                let cards: Vec<ObjectId> = moved.into_iter().filter(|&c| self.obj(c).owner == owner && self.obj(c).zone == Zone::Library).collect();
                if cards.len() < 2 {
                    return Ok(NodeResult::Done);
                }
                // 先后怎么排归 crate::order 管
                let asked = if *by_controller { item.controller } else { owner };
                match self.order_library_spot(asked, owner, src, cards, answer)? {
                    crate::order::LibraryOrder::Done => Ok(NodeResult::Done),
                    crate::order::LibraryOrder::Ask(d) => {
                        // 回答前事件还要用：放回去
                        if !*keep {
                            self.mem.capture = Some(events);
                        }
                        Ok(NodeResult::Need(d))
                    }
                }
            }
        }
    }

    // ---------- 目标位的附加规则 ----------

    pub(crate) fn fxp_rules<'a>(ab: &'a crate::card::Ability, slot: usize) -> impl Iterator<Item = &'a TargetRuleKind> + 'a {
        ab.nodes.iter().filter_map(move |n| match &n.effect {
            Effect::Fxp(f) => match f.as_ref() {
                FxpEffect::TargetRule { slot: s, rule } if *s == slot => Some(rule),
                _ => None,
            },
            _ => None,
        })
    }

    /// 一个目标位选的这组目标合不合附加规则。
    pub(crate) fn fxp_slot_ok(&self, ab: &crate::card::Ability, slot: usize, ts: &[Target], source: ObjectId, you: PlayerId, x: Option<u32>) -> bool {
        let objs: Vec<ObjectId> = ts.iter().filter_map(|t| if let Target::Object(o) = t { Some(*o) } else { None }).collect();
        Game::fxp_rules(ab, slot).all(|r| match r {
            TargetRuleKind::MaxTotal { power, max } => {
                let total: i32 = objs.iter().map(|&o| if *power { self.chars(o).power.unwrap_or(0) } else { self.mana_value_of(o) as i32 }).sum();
                total <= self.filter_amount(max, source, you, x)
            }
            TargetRuleKind::SameCreatureType { not } => {
                let share = |a: ObjectId, b: ObjectId| {
                    let (ca, cb) = (self.chars(a), self.chars(b));
                    let all = |c: &crate::statics::layers::Characteristics| c.has(&Keyword::Changeling);
                    (all(ca) && cb.is(crate::card::CardType::Creature)) || (all(cb) && ca.is(crate::card::CardType::Creature)) || ca.types.subtypes.iter().any(|s| cb.types.has_subtype(s))
                };
                objs.iter().enumerate().all(|(i, &a)| objs[i + 1..].iter().all(|&b| share(a, b) != *not))
            }
            TargetRuleKind::EqualToughness => objs.windows(2).all(|w| self.chars(w[0]).toughness == self.chars(w[1]).toughness),
            TargetRuleKind::StatLeControllerGraveyard { power } => objs.iter().all(|&o| {
                let stat = if *power { self.chars(o).power.unwrap_or(0) } else { self.mana_value_of(o) as i32 };
                stat <= self.player(self.obj(o).controller).graveyard.len() as i32
            }),
            TargetRuleKind::Chooser(_) | TargetRuleKind::Random | TargetRuleKind::RandomNum => true,
        })
    }

    /// 施放、起动时整组目标的附加规则。
    pub(crate) fn fxp_targets_ok(&self, ab: &crate::card::Ability, source: ObjectId, you: PlayerId, targets: &[Vec<Target>], x: u32) -> bool {
        targets.iter().enumerate().all(|(i, ts)| self.fxp_slot_ok(ab, i, ts, source, you, Some(x)))
            // 「另一个目标」：不能与别的目标位重复（Arc Trail 的 1 点要给另一个目标）
            && targets.iter().enumerate().all(|(i, ts)| {
                !ab.slots.get(i).and_then(|s| s.count.as_ref()).is_some_and(|c| c.unique)
                    || ts.iter().all(|t| targets.iter().enumerate().all(|(j, other)| j == i || !other.contains(t)))
            })
    }

    /// 咒语、起动式异能的这个目标位由别人选或随机选：施放、起动时施放者不给（留空），放上堆叠后再定。
    pub(crate) fn fxp_deferred_slot(ab: &crate::card::Ability, slot: usize) -> bool {
        Game::fxp_rules(ab, slot).any(|r| matches!(r, TargetRuleKind::Chooser(_) | TargetRuleKind::Random)) || Game::fxp_opponent_modes(ab).is_some()
    }

    /// 「由一位对手选一项」且有模式取目标：各项的节点串与目标位区间。
    fn fxp_opponent_modes(ab: &crate::card::Ability) -> Option<(&Vec<Vec<crate::card::ability::Node>>, &Vec<(usize, usize)>)> {
        use crate::card::effects::flow::FlowEffect;
        use crate::card::effects::flow_rare::Flow3;
        ab.nodes.iter().find_map(|n| match &n.effect {
            Effect::Flow(f) => match f.as_ref() {
                FlowEffect::X(x) => match x.as_ref() {
                    Flow3::OpponentChooses { choices, slots } if !slots.is_empty() => Some((choices, slots)),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        })
    }

    /// 对手替这个咒语选好了模式：只留那一项的节点，它的目标位交给施放者接着选；选的人记成 ChoosingPlayer。
    pub(crate) fn fxp_answer_mode(&mut self, player: PlayerId, picks: Vec<usize>) -> Result<(), EngineError> {
        let Some(serial) = self.fxp.deferred_mode.take() else { return Err(EngineError::Illegal("没有等着选的模式".into())) };
        self.fxp_apply_mode(serial, player, picks)?;
        self.fxp_defer_targets(serial);
        Ok(())
    }

    /// 把对手选的那一项换进堆叠上这一项：只留那一项的节点，它的目标位交给施放者接着选；选的人记成 ChoosingPlayer。
    fn fxp_apply_mode(&mut self, serial: u64, player: PlayerId, picks: Vec<usize>) -> Result<(), EngineError> {
        let Some(pos) = self.stack.iter().position(|s| s.ctx.serial == serial) else { return Ok(()) };
        let Some(ab) = self.stack[pos].ability.clone() else { return Ok(()) };
        let Some((choices, slots)) = Game::fxp_opponent_modes(&ab) else { return Ok(()) };
        let i = picks.first().copied().filter(|&i| i < choices.len()).ok_or_else(|| EngineError::Illegal("选的模式不存在".into()))?;
        let (start, end) = slots[i];
        let mut nodes: Vec<crate::card::ability::Node> = (start..end)
            .map(|slot| crate::card::ability::Node { effect: Effect::Fxp(Box::new(FxpEffect::TargetRule { slot, rule: TargetRuleKind::Chooser(crate::card::Who::Defined(crate::card::Defined::You)) })), condition: None, optional: false })
            .collect();
        nodes.extend(choices[i].iter().cloned());
        let new = crate::card::ability::Ability { slots: ab.slots.clone(), nodes, modes: None };
        self.stack[pos].ability = Some(std::sync::Arc::new(new));
        self.stack[pos].ctx.more_mut().modes = vec![i];
        let src = self.stack[pos].source;
        self.memory_mut(src).remembered = vec![Target::Player(player)];
        Ok(())
    }

    /// 刚放上堆叠的咒语或起动式异能（按序号找）：随机的直接定，由别人选的交给那位牌手（601.2c）。
    pub(crate) fn fxp_defer_targets(&mut self, serial: u64) {
        let Some(pos) = self.stack.iter().position(|s| s.ctx.serial == serial) else { return };
        let item = self.stack[pos].clone();
        let Some(ab) = item.ability.clone() else { return };
        // 先由对手选模式（多人局由施放者挑哪位对手），选好后再为那一项选目标
        if let Some((choices, _)) = Game::fxp_opponent_modes(&ab) {
            let opps: Vec<PlayerId> = self.opponents(item.controller).into_iter().filter(|p| !self.player(*p).lost).collect();
            if let Some(opp) = self.mid_pick_player(item.controller, Some(item.source), opps) {
                self.fxp.deferred_mode = Some(serial);
                let options = (0..choices.len()).map(crate::decision::Opt::Mode).collect();
                self.awaiting = Some(Decision::PickOptions { player: opp, source: Some(item.source), purpose: Purpose::ModeForOther, options, min: 1, max: 1 });
            }
            return;
        }
        for (i, slot) in ab.slots.iter().enumerate() {
            if !Game::fxp_deferred_slot(&ab, i) || item.targets.get(i).is_some_and(|t| !t.is_empty()) {
                continue;
            }
            let options = self.legal_targets_after(&ab, i, item.source, item.controller, Some(item.x), &item.targets);
            let (min, max) = self.slot_bounds(slot, item.source, item.controller, Some(item.x));
            let max = max.min(options.len());
            if max == 0 {
                continue;
            }
            let mut chooser = item.controller;
            for r in Game::fxp_rules(&ab, i) {
                match r {
                    TargetRuleKind::Random => {
                        let mut o = options.clone();
                        self.rng.shuffle(&mut o);
                        let max = self.fxp_random_count(&ab, i, min, max);
                        o.truncate(max);
                        self.fxp_fill_deferred(serial, i, o);
                        return self.fxp_defer_targets(serial);
                    }
                    TargetRuleKind::Chooser(w) => {
                        // 「由一位对手来选」：符合的有几位就由操控者先挑一位（多人局才问）
                        let who: Vec<PlayerId> = self.who_players(w, &item).into_iter().filter(|p| !self.player(*p).lost).collect();
                        if let Some(p) = self.mid_pick_player(item.controller, Some(item.source), who) {
                            chooser = p;
                        }
                    }
                    _ => {}
                }
            }
            if options.len() == min && min == max {
                self.fxp_fill_deferred(serial, i, options);
                return self.fxp_defer_targets(serial);
            }
            self.fxp.deferred = Some((serial, i));
            // 施放者自己接着选（对手选完模式后）就是普通的咒语目标
            let purpose = if chooser == item.controller { Purpose::SpellTargets } else { Purpose::TargetsForOther };
            self.awaiting = Some(Decision::PickTargets { player: chooser, source: Some(item.source), purpose, options, min, max });
            return;
        }
    }

    /// 随机选目标时选几个：个数也随机的在 [min, max] 里随机，否则取最多。
    fn fxp_random_count(&mut self, ab: &crate::card::Ability, slot: usize, min: usize, max: usize) -> usize {
        if Game::fxp_rules(ab, slot).any(|r| matches!(r, TargetRuleKind::RandomNum)) && max > min {
            min + self.rng.below((max - min + 1) as u64) as usize
        } else {
            max
        }
    }

    fn fxp_fill_deferred(&mut self, serial: u64, slot: usize, targets: Vec<Target>) {
        let Some(item) = self.stack.iter_mut().find(|s| s.ctx.serial == serial) else { return };
        if item.targets.len() <= slot {
            item.targets.resize(slot + 1, vec![]);
        }
        item.targets[slot] = targets.clone();
        let (player, source, spell) = (item.controller, item.source, item.card.is_some());
        self.note_targets(player, source, serial, spell, &[targets]);
    }

    /// 替咒语或异能选的这个目标位合不合规：张数、每个都合法、目标位上的附加规则（不同操控者、总值……），和自己选的一样查。
    fn fxp_deferred_ok(&self, serial: u64, slot: usize, targets: &[Target]) -> bool {
        let Some(item) = self.stack.iter().find(|s| s.ctx.serial == serial) else { return false };
        let Some(ab) = item.ability.clone() else { return true };
        let Some(sl) = ab.slots.get(slot) else { return true };
        let legal = self.legal_targets_after(&ab, slot, item.source, item.controller, Some(item.x), &item.targets);
        let (min, max) = self.slot_bounds(sl, item.source, item.controller, Some(item.x));
        let mut uniq = targets.to_vec();
        uniq.sort();
        uniq.dedup();
        let mut full = item.targets.clone();
        if full.len() <= slot {
            full.resize(slot + 1, vec![]);
        }
        full[slot] = targets.to_vec();
        uniq.len() == targets.len()
            && targets.len() >= min.min(legal.len())
            && targets.len() <= max
            && targets.iter().all(|t| legal.contains(t))
            && self.fxp_slot_ok(&ab, slot, targets, item.source, item.controller, Some(item.x))
            && self.tail_targets_ok(&ab, item.source, item.controller, &full)
    }

    /// 放上堆叠之后、付费之前（601.2c 先定目标再付费）：对手选模式、别人选目标、随机选目标都在这时定好，
    /// 问人用事件中途提问（crate::suspend）。定不下来的（回答不合规）留给付费后的 [`Game::fxp_defer_targets`] 照旧问。
    pub(crate) fn fxp_choose_deferred_now(&mut self, serial: u64) {
        self.fxp_choose_deferred_inner(serial);
        self.fxp_divide_now(serial);
    }

    /// 施放／触发选目标时（601.2d、603.3d）：目标位若用于「按你选择分配 N 点伤害／防止伤害」，
    /// 每个目标至少要分到 1 点，因此可选目标数上限不超过 N（吞世客波禄卡诺斯 X=0 不能指生物、X=3 至多指 3 个）。
    pub(crate) fn fxp_divided_cap(&self, ab: &crate::card::Ability, slot: usize, source: ObjectId, controller: PlayerId, ctx: &TriggerCtx) -> Option<usize> {
        use crate::card::effects::misc::TailEffect;
        use crate::effects::objects::ObjEffect;
        let x = self.trigger_x(ctx, source);
        let item = StackItem { card: None, source, controller, ability: Some(std::sync::Arc::new(ab.clone())), targets: vec![], x, kicked: self.obj(source).kicked, ctx: ctx.clone(), optional: false };
        let mut cap: Option<usize> = None;
        for n in &ab.nodes {
            let amt = match peel_effect(&n.effect) {
                Effect::Tail(t) => match t.as_ref() {
                    TailEffect::Damage(d) if d.divided && d.divider.is_none() && d.choose.is_none() && d.to == Who::Slot(slot) => Some(&d.amount),
                    _ => None,
                },
                Effect::Obj(o) => match o.as_ref() {
                    ObjEffect::PreventDamage { who: Who::Slot(s), amount, divided: true, random_among: None, .. } if *s == slot => Some(amount),
                    _ => None,
                },
                _ => None,
            };
            if let Some(a) = amt {
                let v = self.amount(a, &item).max(0) as usize;
                cap = Some(cap.map_or(v, |c| c.min(v)));
            }
        }
        cap
    }

    /// 施放时分配（601.2d、603.3d）：分配伤害、分配防止伤害的效果，目标定好之后由操控者分好记进堆叠项；
    /// 结算时照这份分（[`Game::cast_division`]），已经不合法的目标那份不算。
    pub(crate) fn fxp_divide_now(&mut self, serial: u64) {
        use crate::card::effects::misc::TailEffect;
        use crate::effects::objects::ObjEffect;
        let Some(pos) = self.stack.iter().position(|s| s.ctx.serial == serial) else { return };
        let item = self.stack[pos].clone();
        let Some(ab) = item.ability.clone() else { return };
        for n in &ab.nodes {
            let (slot, amount, purpose) = match peel_effect(&n.effect) {
                Effect::Tail(t) => match t.as_ref() {
                    TailEffect::Damage(d) if d.divided && d.divider.is_none() && d.choose.is_none() => match d.to {
                        Who::Slot(s) => (s, d.amount.clone(), Purpose::DivideDamage),
                        _ => continue,
                    },
                    _ => continue,
                },
                Effect::Obj(o) => match o.as_ref() {
                    ObjEffect::PreventDamage { who: Who::Slot(s), amount, divided: true, random_among: None, .. } => (*s, amount.clone(), Purpose::DividePrevention),
                    _ => continue,
                },
                _ => continue,
            };
            let Some(pos) = self.stack.iter().position(|s| s.ctx.serial == serial) else { return };
            if self.stack[pos].ctx.more.as_ref().is_some_and(|m| m.divisions.iter().any(|(s, _)| *s == slot)) {
                continue;
            }
            let targets = item.targets.get(slot).cloned().unwrap_or_default();
            if targets.len() < 2 {
                continue;
            }
            let total = self.amount(&amount, &item);
            let min_each = if total >= targets.len() as i32 { 1 } else { 0 };
            let spec = crate::allocate::AllocSpec::new(total, targets, min_each);
            let amounts = match spec.forced() {
                Some(f) => f,
                None => {
                    let suggested = spec.suggest();
                    let d = Decision::Allocate { player: item.controller, source: Some(item.source), purpose, spec: spec.clone(), suggested };
                    match self.mid_ask(d) {
                        Some(Action::Allocate { amounts }) if spec.validate(&amounts).is_ok() => amounts,
                        Some(_) => continue,
                        None => return,
                    }
                }
            };
            self.stack[pos].ctx.more_mut().divisions.push((slot, amounts));
        }
    }

    /// 施放时分好的分配：这些（结算时仍合法的）目标各分几点；没分过返回 None（照旧结算时问）。
    pub(crate) fn cast_division(&self, item: &StackItem, slot: usize, targets: &[Target]) -> Option<Vec<i32>> {
        let (_, amounts) = item.ctx.more.as_ref()?.divisions.iter().find(|(s, _)| *s == slot)?;
        let chosen = item.targets.get(slot)?;
        Some(targets.iter().map(|t| chosen.iter().position(|c| c == t).and_then(|i| amounts.get(i).copied()).unwrap_or(0)).collect())
    }

    fn fxp_choose_deferred_inner(&mut self, serial: u64) {
        // 对手先选模式
        let Some(pos) = self.stack.iter().position(|s| s.ctx.serial == serial) else { return };
        let item = self.stack[pos].clone();
        let Some(ab) = item.ability.clone() else { return };
        if let Some((choices, _)) = Game::fxp_opponent_modes(&ab) {
            // 由施放者挑哪位对手来选（多人局才问）
            let opps: Vec<PlayerId> = self.opponents(item.controller).into_iter().filter(|p| !self.player(*p).lost).collect();
            let Some(opp) = self.mid_pick_player(item.controller, Some(item.source), opps) else { return };
            let options = (0..choices.len()).map(crate::decision::Opt::Mode).collect();
            let d = Decision::PickOptions { player: opp, source: Some(item.source), purpose: Purpose::ModeForOther, options, min: 1, max: 1 };
            let Some(Action::PickOptions { picks }) = self.mid_ask(d) else { return };
            if self.fxp_apply_mode(serial, opp, picks).is_err() {
                return;
            }
        }
        let Some(pos) = self.stack.iter().position(|s| s.ctx.serial == serial) else { return };
        let item = self.stack[pos].clone();
        let Some(ab) = item.ability.clone() else { return };
        for (i, slot) in ab.slots.iter().enumerate() {
            if !Game::fxp_deferred_slot(&ab, i) || item.targets.get(i).is_some_and(|t| !t.is_empty()) {
                continue;
            }
            let options = self.legal_targets_after(&ab, i, item.source, item.controller, Some(item.x), &item.targets);
            let (min, max) = self.slot_bounds(slot, item.source, item.controller, Some(item.x));
            let max = max.min(options.len());
            if max == 0 {
                continue;
            }
            let mut chooser = item.controller;
            let mut picked: Option<Vec<Target>> = None;
            for r in Game::fxp_rules(&ab, i) {
                match r {
                    TargetRuleKind::Random => {
                        let mut o = options.clone();
                        self.rng.shuffle(&mut o);
                        let max = self.fxp_random_count(&ab, i, min, max);
                        o.truncate(max);
                        picked = Some(o);
                    }
                    TargetRuleKind::Chooser(w) => {
                        let who: Vec<PlayerId> = self.who_players(w, &item).into_iter().filter(|p| !self.player(*p).lost).collect();
                        if let Some(p) = self.mid_pick_player(item.controller, Some(item.source), who) {
                            chooser = p;
                        }
                    }
                    _ => {}
                }
            }
            if picked.is_none() && options.len() == min && min == max {
                picked = Some(options.clone());
            }
            let targets = match picked {
                Some(t) => t,
                None => {
                    let purpose = if chooser == item.controller { Purpose::SpellTargets } else { Purpose::TargetsForOther };
                    let d = Decision::PickTargets { player: chooser, source: Some(item.source), purpose, options, min, max };
                    match self.mid_ask(d) {
                        Some(Action::PickTargets { targets }) if self.fxp_deferred_ok(serial, i, &targets) => targets,
                        Some(_) => continue,
                        None => return,
                    }
                }
            };
            self.fxp_fill_deferred(serial, i, targets);
        }
    }

    /// 别人替这个咒语或异能选好了目标。
    pub(crate) fn fxp_answer_deferred(&mut self, targets: Vec<Target>) -> Result<(), EngineError> {
        let Some((serial, slot)) = self.fxp.deferred else { return Err(EngineError::Illegal("没有等着选的目标".into())) };
        if !self.fxp_deferred_ok(serial, slot, &targets) {
            return Err(EngineError::Illegal("替它选的目标不合规".into()));
        }
        self.fxp.deferred = None;
        self.fxp_fill_deferred(serial, slot, targets);
        self.fxp_defer_targets(serial);
        Ok(())
    }

    /// 触发放上堆叠、选某个目标位时：由谁选（别的牌手），或直接随机选好。
    pub(crate) fn fxp_trigger_pick(&mut self, ab: &crate::card::Ability, slot: usize, options: &[Target], max: usize, source: ObjectId, you: PlayerId) -> (PlayerId, Option<Vec<Target>>) {
        let mut asker = you;
        for r in Game::fxp_rules(ab, slot) {
            match r {
                TargetRuleKind::Random => {
                    let mut o = options.to_vec();
                    self.rng.shuffle(&mut o);
                    let min = self.slot_bounds(&ab.slots[slot], source, you, None).0.min(max);
                    let max = self.fxp_random_count(ab, slot, min, max);
                    o.truncate(max);
                    return (you, Some(o));
                }
                TargetRuleKind::Chooser(w) => {
                    let ctx = self.placing.as_ref().map(|p| p.trigger.ctx.clone()).unwrap_or_default();
                    let chosen = self.placing.as_ref().map(|p| p.targets.clone()).unwrap_or_default();
                    let item = StackItem { card: None, source, controller: you, ability: None, targets: chosen, x: self.obj(source).x, kicked: self.obj(source).kicked, ctx, optional: false };
                    let mut who: Vec<PlayerId> = Vec::new();
                    for t in self.who(w, &item) {
                        let p = match t {
                            Target::Player(p) => p,
                            Target::Object(o) => self.obj(o).controller,
                        };
                        if !self.player(p).lost && !who.contains(&p) {
                            who.push(p);
                        }
                    }
                    // 符合的有几位就由触发的操控者先挑一位（多人局才问）
                    if let Some(p) = self.mid_pick_player(you, Some(source), who) {
                        asker = p;
                    }
                }
                _ => {}
            }
        }
        (asker, None)
    }

    /// 移去指示物：先定从哪些对象上（点名的或结算时选），再逐个对象定种类与个数。
    fn fxp_remove_counters(&mut self, r: &crate::card::effects::params::RemoveSpec, item: &StackItem, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        let src = item.source;
        let mut answer = answer;
        if self.fxp.rc.is_none() {
            let targets: Vec<ObjectId> = match (&r.who, &r.choose) {
                (Some(w), _) => self.who_objects(w, item).into_iter().filter(|&o| self.obj(o).zone != Zone::Gone).collect(),
                (None, Some((valid, zone, optional, num))) => {
                    let options: Vec<ObjectId> = self.cards_in_zones(&[*zone]).into_iter().filter(|&o| self.card_matches(valid, o, src, item.controller)).collect();
                    let (min, max) = match (num, optional) {
                        (Some(n), _) => {
                            let n = (self.amount(n, item).max(0) as usize).min(options.len());
                            (n, n)
                        }
                        (None, true) => (0, options.len()),
                        (None, false) => (options.len().min(1), options.len().min(1)),
                    };
                    match answer.take() {
                        Some(Action::PickCards { cards }) if cards.len() >= min && cards.len() <= max && cards.iter().all(|c| options.contains(c)) => cards,
                        Some(a) => return Err(EngineError::Illegal(format!("要选从哪些上移去指示物，不能 {a:?}"))),
                        None if min == max && max == options.len() => options,
                        None => return Ok(NodeResult::Need(Decision::PickCards { player: item.controller, source: Some(src), purpose: Purpose::ChooseCard, options, min, max })),
                    }
                }
                (None, None) => vec![],
            };
            self.fxp.rc = Some(RcState { targets, remaining: None, kind: None, done: vec![] });
            self.progress = 0;
        }
        loop {
            let st = self.fxp.rc.clone().expect("刚设好");
            let Some(&id) = st.targets.get(self.progress) else { break };
            let next = |g: &mut Game| {
                g.progress += 1;
                if let Some(s) = g.fxp.rc.as_mut() {
                    s.remaining = None;
                    s.kind = None;
                    s.done.clear();
                }
            };
            if r.all_kinds {
                let have: Vec<(crate::card::CounterKind, i32)> = self.obj(id).counters.iter().filter(|(_, &n)| n > 0).map(|(k, &n)| (k.clone(), n)).collect();
                for (k, n) in have {
                    self.remove_counters(id, k, n);
                }
                next(self);
                continue;
            }
            let have: Vec<crate::card::CounterKind> = self.obj(id).counters.iter().filter(|(k, &n)| n > 0 && !st.done.contains(k)).map(|(k, _)| k.clone()).collect();
            // 任意种类、任意数量：每种依次问移去几个，不用先选种类
            let any_number = r.kind.is_none() && r.up_to && r.amount.is_none();
            let k = match (&st.kind, &r.kind) {
                (Some(k), _) | (None, Some(k)) => k.clone(),
                (None, None) => match have.as_slice() {
                    [] => {
                        next(self);
                        continue;
                    }
                    [k, ..] if any_number => k.clone(),
                    [k] => k.clone(),
                    _ => match answer.take() {
                        Some(Action::PickOptions { picks }) if picks.len() == 1 && picks[0] < have.len() => have[picks[0]].clone(),
                        Some(a) => return Err(EngineError::Illegal(format!("要选指示物种类，不能 {a:?}"))),
                        None => {
                            let options = have.iter().map(crate::effects::extra::variants::counter_opt).collect();
                            return Ok(NodeResult::Need(Decision::PickOptions { player: item.controller, source: Some(src), purpose: Purpose::CounterKind, options, min: 1, max: 1 }));
                        }
                    },
                },
            };
            if let Some(s) = self.fxp.rc.as_mut() {
                s.kind = Some(k.clone());
            }
            let count = self.obj(id).counters.get(&k).copied().unwrap_or(0);
            let remaining = st.remaining.unwrap_or_else(|| r.amount.as_ref().map_or(i32::MAX, |a| self.amount(a, item).max(0)));
            let max = remaining.min(count);
            let n = if r.up_to && max > 0 {
                match answer.take() {
                    Some(Action::PickNumber { n }) if (0..=max).contains(&n) => n,
                    Some(a) => return Err(EngineError::Illegal(format!("要选移去几个，不能 {a:?}"))),
                    None => return Ok(NodeResult::Need(Decision::PickNumber { player: item.controller, source: Some(src), purpose: Purpose::CounterAmount, min: 0, max })),
                }
            } else {
                max
            };
            self.remove_counters(id, k.clone(), n);
            let left = remaining.saturating_sub(n);
            // 任意种类：还没移够就换一种接着移（任意数量的每种都问一遍）
            if r.kind.is_none() && (any_number || left > 0 && n > 0 && remaining != i32::MAX) {
                if let Some(s) = self.fxp.rc.as_mut() {
                    s.done.push(k);
                    s.kind = None;
                    s.remaining = Some(left);
                }
                continue;
            }
            next(self);
            // 合起来的总数：下一个对象接着用剩下的
            if r.shared {
                if left <= 0 {
                    break;
                }
                if let Some(s) = self.fxp.rc.as_mut() {
                    s.remaining = Some(left);
                }
            }
        }
        self.fxp.rc = None;
        Ok(NodeResult::Done)
    }

    /// 找到的牌逐张问：放在原定的地方（是）还是改放到另一个地方（否）。
    fn fxp_alt_dest_step(&mut self, zone: Zone, bottom: bool, item: &StackItem, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        let mut answer = answer;
        loop {
            let Some(&c) = self.fxp.alt_pending.as_ref().and_then(|v| v.first()) else {
                self.fxp.alt_pending = None;
                return Ok(NodeResult::Done);
            };
            if matches!(self.obj(c).zone, Zone::Gone) {
                self.fxp.alt_pending.as_mut().unwrap().remove(0);
                continue;
            }
            let keep = match answer.take() {
                Some(Action::PickOptions { picks }) if picks.len() == 1 => picks[0] == 0,
                Some(a) => return Err(EngineError::Illegal(format!("要选放在哪，不能 {a:?}"))),
                None => {
                    let options = vec![Opt::Destination { zone: self.obj(c).zone, pos: 0, keep: true }, Opt::Destination { zone, pos: if bottom { -1 } else { 0 }, keep: false }];
                    return Ok(NodeResult::Need(Decision::PickOptions { player: item.controller, source: Some(c), purpose: Purpose::ChooseDestination, options, min: 1, max: 1 }));
                }
            };
            self.fxp.alt_pending.as_mut().unwrap().remove(0);
            if !keep {
                let controller = (zone == Zone::Battlefield).then_some(item.controller);
                self.move_object(c, zone, crate::pipeline::MoveOpts { bottom, controller, ..Default::default() });
            }
        }
    }

    /// 执行里面那个效果，同时拿到它发的事件。
    fn fxp_capturing(&mut self, inner: &Effect, item: &StackItem, answer: Option<Action>) -> (Result<NodeResult, EngineError>, Vec<Event>) {
        let own = self.mem.capture.is_none();
        if own {
            self.mem.capture = Some(Vec::new());
        }
        let start = self.mem.capture.as_ref().map_or(0, Vec::len);
        let r = self.exec_node(&Node { effect: inner.clone(), condition: None, optional: false }, item, answer);
        let events: Vec<Event> = self.mem.capture.as_ref().map(|c| c[start.min(c.len())..].to_vec()).unwrap_or_default();
        if own {
            self.mem.capture = None;
        }
        (r, events)
    }

    /// 生物本回合能挡几个进攻者：效果给的「多挡几个」加上去（None＝任意多个）。
    pub(crate) fn fxp_block_capacity(&self, id: ObjectId, n: u32) -> Option<u32> {
        let mut n = n;
        for &(o, amount, turn) in &self.fxp.extra_blocks {
            if o == id && turn == self.turn {
                match amount {
                    None => return None,
                    Some(k) => n += k,
                }
            }
        }
        Some(n)
    }

    /// 这个永久物离开战场时要不要改为放逐。
    pub(crate) fn fxp_exile_on_leave(&self, id: ObjectId) -> bool {
        self.fxp.exile_on_leave.contains(&id)
    }

    /// 「伤害不能被防止」的效果正在执行。
    pub(crate) fn fxp_cant_prevent(&self) -> bool {
        self.fxp.no_prevent
    }

    /// 正在执行的消灭效果说它不能重生（701.19c）。
    pub(crate) fn fxp_no_regen(&self, id: ObjectId) -> bool {
        match &self.fxp.no_regen {
            None => false,
            Some((None, ..)) => true,
            Some((Some(v), src, you)) => self.card_matches(v, id, *src, *you),
        }
    }

    /// 结附物能不能结附到它上面：灵气看它能结附什么（303.4），装备只能装备生物（301.5）；不能结附自己。
    pub(crate) fn fxp_can_attach(&self, obj: ObjectId, to: ObjectId) -> bool {
        if obj == to || !self.is_on_battlefield(obj) || !self.is_on_battlefield(to) {
            return false;
        }
        let def = self.obj(obj).def.clone();
        if let Some(v) = def.enchant() {
            return self.card_matches(v, to, obj, self.obj(obj).controller);
        }
        if self.chars(obj).types.has_subtype("Equipment") {
            return self.is_creature(to);
        }
        true
    }

    pub(crate) fn fxp_attach(&mut self, obj: ObjectId, to: ObjectId) {
        self.obj_mut(obj).attached_to = Some(to);
        let ts = self.next_timestamp();
        self.obj_mut(obj).timestamp = ts;
        self.emit(Event::Attached { card: obj, to });
    }

    fn fxp_attach_effect(&mut self, a: &crate::card::effects::params::AttachSpec, item: &StackItem, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        let src = item.source;
        let chooser = match &a.chooser {
            Some(w) => self.who_players(w, item).first().copied().unwrap_or(item.controller),
            None => item.controller,
        };
        let mut answer = answer;
        // 第一问：选结附物（Choices 而没有 Object），记在 progress 里之后接着问第二问
        let objects: Vec<ObjectId> = match (&a.object, &a.choose_object) {
            (Some(w), _) => self.who_objects(w, item),
            (None, Some(v)) => {
                if let Some(o) = self.fxp.picked.take() {
                    vec![o]
                } else {
                    let options: Vec<ObjectId> = self.battlefield.iter().copied().filter(|&o| self.card_matches(v, o, src, item.controller)).collect();
                    let chosen = match answer.take() {
                        Some(Action::PickCards { cards }) if cards.len() == 1 && options.contains(&cards[0]) => cards[0],
                        Some(a) => return Err(EngineError::Illegal(format!("要选一个结附物，不能 {a:?}"))),
                        None if options.is_empty() => return Ok(NodeResult::Done),
                        None if options.len() == 1 => options[0],
                        None => return Ok(NodeResult::Need(Decision::PickCards { player: chooser, source: Some(src), purpose: Purpose::ChooseCard, options, min: 1, max: 1 })),
                    };
                    vec![chosen]
                }
            }
            (None, None) => vec![src],
        };
        let objects: Vec<ObjectId> = objects.into_iter().filter(|&o| self.is_on_battlefield(o)).collect();
        if objects.is_empty() {
            return Ok(NodeResult::Done);
        }
        // 结附到牌手（诅咒）：从符合的牌手里选一位，灵气要能结附他
        if let Some(v) = &a.choose_player {
            let options: Vec<crate::ids::PlayerId> = self
                .alive()
                .into_iter()
                .filter(|&q| self.player_matches_from(v, q, item.controller, Some(src)) && objects.iter().all(|&o| self.obj(o).def.enchant().is_some_and(|e| self.player_matches_from(e, q, self.obj(o).controller, Some(o)))))
                .collect();
            let p = match answer.take() {
                Some(Action::PickOptions { picks }) if picks.len() == 1 && picks[0] < options.len() => options[picks[0]],
                Some(a) => return Err(EngineError::Illegal(format!("要选结附到哪位牌手，不能 {a:?}"))),
                None if options.is_empty() => return Ok(NodeResult::Done),
                None if options.len() == 1 => options[0],
                // 来源报被结附的那张灵气：AI 按诅咒／增益挑对手还是自己
                None => return Ok(NodeResult::Need(Decision::PickOptions { player: chooser, source: Some(objects[0]), purpose: Purpose::ChoosePlayer, options: options.into_iter().map(crate::decision::Opt::Player).collect(), min: 1, max: 1 })),
            };
            for o in objects {
                self.obj_mut(o).attached_to = None;
                self.attach_to_player(o, p);
                if a.remember {
                    self.remember(src, [Target::Object(o)]);
                }
            }
            return Ok(NodeResult::Done);
        }
        // 结附到坟场里的牌（「结附坟场里的瞬间牌」）：只看结附物的结附条件，不要求在战场上
        let can = |g: &Game, x: ObjectId, o: ObjectId| match a.choose_zone {
            Some(_) => x != o && g.is_on_battlefield(x) && g.obj(x).def.enchant().is_some_and(|e| g.card_matches(e, o, x, g.obj(x).controller)),
            None => g.fxp_can_attach(x, o),
        };
        let to: Option<ObjectId> = match (&a.to, &a.choose_to) {
            (_, Some(v)) => {
                let pool: Vec<ObjectId> = match a.choose_zone {
                    Some(z) => self.cards_in_zones(&[z]),
                    None => self.battlefield.clone(),
                };
                let options: Vec<ObjectId> = pool
                    .iter()
                    .copied()
                    .filter(|&o| self.card_matches(v, o, src, item.controller) && objects.iter().all(|&x| can(self, x, o) && self.obj(x).attached_to != Some(o)))
                    .collect();
                match answer.take() {
                    Some(Action::PickCards { cards }) if cards.len() == 1 && options.contains(&cards[0]) => Some(cards[0]),
                    Some(a) => return Err(EngineError::Illegal(format!("要选结附到哪个，不能 {a:?}"))),
                    None if options.is_empty() => None,
                    None if options.len() == 1 => Some(options[0]),
                    None => {
                        // 第一问选好的结附物要记着，回答第二问时还要用
                        if a.object.is_none() && objects.len() == 1 {
                            self.fxp.picked = Some(objects[0]);
                        }
                        // 来源报被结附的那张（AuraHost）：AI 按它是削弱还是增益挑敌我，和施放时选目标同一套
                        return Ok(NodeResult::Need(Decision::PickCards { player: chooser, source: Some(objects[0]), purpose: Purpose::AuraHost, options, min: 1, max: 1 }));
                    }
                }
            }
            (Some(w), None) => self.who_objects(w, item).into_iter().find(|&t| self.is_on_battlefield(t)),
            (None, None) => Some(src),
        };
        self.fxp.picked = None;
        let Some(t) = to else { return Ok(NodeResult::Done) };
        // 「任意数量」：从挂得上去、还没挂在它上面的里挑几件（无畏考古家亚德恩）
        let objects = if a.pick_any {
            let options: Vec<ObjectId> = objects.into_iter().filter(|&o| can(self, o, t) && self.obj(o).attached_to != Some(t)).collect();
            match answer.take() {
                Some(Action::PickCards { cards }) if cards.iter().all(|c| options.contains(c)) => cards,
                Some(a) => return Err(EngineError::Illegal(format!("要选挂哪几件，不能 {a:?}"))),
                None if options.is_empty() => return Ok(NodeResult::Done),
                None => {
                    let max = options.len();
                    return Ok(NodeResult::Need(Decision::PickCards { player: chooser, source: Some(t), purpose: Purpose::AttachAny, options, min: 0, max }));
                }
            }
        } else {
            objects
        };
        for o in objects {
            if can(self, o, t) {
                self.fxp_attach(o, t);
            }
        }
        Ok(NodeResult::Done)
    }

    fn fxp_discard(&mut self, who: &Who, how: &crate::card::effects::params::DiscardHow, item: &StackItem, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        use crate::card::effects::params::DiscardHow;
        let src = item.source;
        let players = self.who_players(who, item);
        match how {
            DiscardHow::Defined(w) => {
                let cards = self.who_objects(w, item);
                for p in players {
                    for &c in &cards {
                        if self.player(p).hand.contains(&c) {
                            self.discard_card(p, c);
                        }
                    }
                }
            }
            DiscardHow::RevealAll(v) => {
                for p in players {
                    let hand = self.player(p).hand.clone();
                    self.emit(Event::Revealed { player: p, cards: hand.clone() });
                    let mut hit: Vec<ObjectId> = hand.into_iter().filter(|&c| self.card_matches(v, c, src, item.controller)).collect();
                    self.flt_same_name_only(v, &mut hit);
                    for c in hit {
                        self.discard_card(p, c);
                    }
                }
            }
            DiscardHow::Unless { amount, valid } => {
                let n = self.amount(amount, item).max(0) as usize;
                let mut answer = answer;
                while self.progress < players.len() {
                    let p = players[self.progress];
                    let hand = self.player(p).hand.clone();
                    let fits: Vec<ObjectId> = hand.iter().copied().filter(|&c| self.card_matches(valid, c, src, p)).collect();
                    // 先问弃一张符合的（是）还是弃 n 张（否）；没有符合的就只能弃 n 张，手里只剩一张也不用选
                    let one = match self.fxp.unless {
                        Some(b) => b,
                        None if fits.is_empty() || hand.len() == 1 => false,
                        None => match answer.take() {
                            Some(Action::PickOptions { picks }) if picks.len() == 1 => {
                                self.fxp.unless = Some(picks[0] == 0);
                                picks[0] == 0
                            }
                            Some(a) => return Err(EngineError::Illegal(format!("要选弃一张符合的还是弃够张数，不能 {a:?}"))),
                            None => {
                                self.fxp.unless_count = n.min(hand.len());
                                return Ok(NodeResult::Need(Decision::PickOptions { player: p, source: Some(src), purpose: Purpose::Discard, options: vec![Opt::Yes, Opt::No], min: 1, max: 1 }));
                            }
                        },
                    };
                    let (options, k) = if one { (fits, 1) } else { (hand.clone(), n.min(hand.len())) };
                    let chosen = match answer.take() {
                        Some(Action::PickCards { cards }) if cards.len() == k && cards.iter().all(|c| options.contains(c)) => cards,
                        Some(a) => return Err(EngineError::Illegal(format!("要选弃哪几张，不能 {a:?}"))),
                        None if options.len() <= k => options,
                        None => return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(src), purpose: Purpose::Discard, options, min: k, max: k })),
                    };
                    for c in chosen {
                        self.discard_card(p, c);
                    }
                    self.fxp.unless = None;
                    self.progress += 1;
                }
            }
        }
        Ok(NodeResult::Done)
    }

    /// 正在问「弃 n 张，除非弃一张符合的」时，不弃符合的那张要弃几张；别的问题为 None。
    pub fn discard_unless_count(&self) -> Option<usize> {
        match self.pending_raw() {
            Decision::PickOptions { purpose: Purpose::Discard, .. } => Some(self.fxp.unless_count),
            _ => None,
        }
    }

    /// 这一块加的牌手属性。
    pub(crate) fn fxp_player_prop(&self, f: &crate::card::filter::props::FProp, p: PlayerId) -> bool {
        match f {
            crate::card::filter::props::FProp::WasDealtDamage => {
                self.track.damage.iter().any(|(_, t, n, _)| *t == Target::Player(p) && *n > 0)
            }
            crate::card::filter::props::FProp::Fxp(x) => match x.as_ref() {
                crate::card::effects::params::FxpProp::NotedFor(k) => self.fxp.notes.iter().any(|(q, x)| *q == p && x == k),
                _ => false,
            },
            _ => false,
        }
    }

    /// 这一块加的筛选属性。
    pub(crate) fn fxp_prop(&self, f: &crate::card::effects::params::FxpProp, id: ObjectId, source: ObjectId, you: PlayerId) -> bool {
        match f {
            crate::card::effects::params::FxpProp::Targeting(v) => {
                // 咒语看它的牌，堆叠上的异能看它的替身（「以你的永久物为目标的咒语或异能」）
                self.stack_pos(id).is_some_and(|i| self.stack[i].targets.iter().flatten().any(|&t| self.target_matches(v, t, source, you)))
            }
            crate::card::effects::params::FxpProp::NotedFor(k) => self.fxp.card_notes.iter().any(|(c, x)| *c == id && x == k),
        }
    }

    /// 来源有死触时，还没受致命伤害的生物只差 1 点（702.2c）；鹏洛客、战役不受死触影响。
    fn deathtouch_lethal(&self, source: ObjectId, o: ObjectId, left: i32) -> i32 {
        if left > 1 && self.chars(o).is(crate::card::CardType::Creature) && self.has_keyword(source, &crate::card::Keyword::Deathtouch) {
            1
        } else {
            left
        }
    }

    /// 还差多少伤害就是致命伤害：生物看防御力减已受伤害，鹏洛客看忠诚，战役看防御指示物。
    fn lethal_left(&self, o: ObjectId) -> i32 {
        let c = self.chars(o);
        let mut best = i32::MAX;
        if c.is(crate::card::CardType::Creature) {
            best = best.min((c.toughness.unwrap_or(0) - self.obj(o).damage).max(0));
        }
        if c.is(crate::card::CardType::Planeswalker) {
            best = best.min(self.obj(o).counters.get(&crate::card::CounterKind::loyalty()).copied().unwrap_or(0));
        }
        if c.is(crate::card::CardType::Battle) {
            best = best.min(self.obj(o).counters.get(&crate::card::CounterKind::Named("DEFENSE".into())).copied().unwrap_or(0));
        }
        if best == i32::MAX {
            0
        } else {
            best
        }
    }

    fn fxp_remember(&mut self, what: &RemWhat, keep: bool, item: &StackItem) {
        let src = item.source;
        let events: Vec<Event> = match what {
            RemWhat::Objects(_) => vec![],
            _ if keep => self.mem.capture.clone().unwrap_or_default(),
            _ => self.mem.capture.take().unwrap_or_default(),
        };
        match what {
            RemWhat::RemovedEach | RemWhat::RemovedAmount | RemWhat::PutAmount => {
                let n: i32 = events
                    .iter()
                    .map(|e| match (what, e) {
                        (RemWhat::PutAmount, Event::CountersAdded { amount, .. } | Event::PlayerCountersAdded { amount, .. }) => *amount,
                        (RemWhat::RemovedEach | RemWhat::RemovedAmount, Event::CountersRemoved { amount, .. }) => *amount,
                        _ => 0,
                    })
                    .sum();
                if matches!(what, RemWhat::RemovedEach) {
                    *self.fxp.counted.entry(src).or_default() += n;
                } else if n > 0 {
                    *self.fxp.counted.entry(src).or_default() += 1;
                    *self.memory_mut(src).stored.entry(crate::card::effects::params::REM_NUMBER.to_string()).or_default() += n;
                }
            }
            RemWhat::PutOn => {
                let got: Vec<Target> = events
                    .iter()
                    .filter_map(|e| match e {
                        Event::CountersAdded { card, .. } => Some(Target::Object(*card)),
                        Event::PlayerCountersAdded { player, .. } => Some(Target::Player(*player)),
                        _ => None,
                    })
                    .collect();
                self.remember(src, got);
            }
            RemWhat::Objects(w) => {
                let got = self.who(w, item);
                self.remember(src, got);
            }
            RemWhat::Attached => {
                let got: Vec<Target> = events.iter().filter_map(|e| if let Event::Attached { card, .. } = e { Some(Target::Object(*card)) } else { None }).collect();
                self.remember(src, got);
            }
            RemWhat::Controlled => {
                let got: Vec<Target> = events.iter().filter_map(|e| if let Event::ControlChanged { card, .. } = e { Some(Target::Object(*card)) } else { None }).collect();
                self.remember(src, got);
            }
            RemWhat::DamageAmount => {
                let n: i32 = events.iter().map(|e| if let Event::Damage { amount, .. } = e { *amount } else { 0 }).sum();
                if n > 0 {
                    *self.fxp.counted.entry(src).or_default() += 1;
                    *self.memory_mut(src).stored.entry(crate::card::effects::params::REM_NUMBER.to_string()).or_default() += n;
                }
            }
            RemWhat::CounteredAll => {
                let spells: Vec<Target> = events.iter().filter_map(|e| if let Event::Countered { card } = e { Some(Target::Object(*card)) } else { None }).collect();
                let abilities = events.iter().filter(|e| matches!(e, Event::AbilityCountered { .. })).count() as i32;
                self.remember(src, spells);
                if abilities > 0 {
                    *self.fxp.counted.entry(src).or_default() += abilities;
                }
            }
            RemWhat::SplicedOntoCountered => {
                let got: Vec<Target> = events
                    .iter()
                    .filter_map(|e| if let Event::Countered { card } = e { self.kw.spliced.get(card) } else { None })
                    .flatten()
                    .map(|&c| Target::Object(c))
                    .collect();
                self.remember(src, got);
            }
            RemWhat::CounteredCmc => {
                let n: i32 = events.iter().filter_map(|e| if let Event::Countered { card } = e { Some(self.mana_value_of(*card) as i32) } else { None }).sum();
                let hit = events.iter().any(|e| matches!(e, Event::Countered { .. }));
                if hit {
                    *self.fxp.counted.entry(src).or_default() += 1;
                    *self.memory_mut(src).stored.entry(crate::card::effects::params::REM_NUMBER.to_string()).or_default() += n;
                }
            }
            RemWhat::Changed { imprint } => {
                let got: Vec<ObjectId> = events.iter().filter_map(|e| if let Event::ZoneChanged { to, from_zone, .. } = e { (*from_zone != Zone::Gone).then_some(*to) } else { None }).collect();
                if *imprint {
                    self.imprint(src, got);
                } else {
                    self.remember(src, got.into_iter().map(Target::Object));
                }
            }
            RemWhat::Played { remember, forget, imprint } => {
                // 施放的上了堆叠；使用的地进了战场
                // 施放的上了堆叠（原来那张是换区前的对象；复制品没有原来那张）；使用的地进了战场
                let played: Vec<(ObjectId, ObjectId)> = events
                    .iter()
                    .filter_map(|e| match e {
                        Event::SpellCast { card, .. } => {
                            let from = events.iter().find_map(|x| match x {
                                Event::ZoneChanged { from, to, .. } if to == card => Some(*from),
                                _ => None,
                            });
                            Some((from.unwrap_or(*card), *card))
                        }
                        Event::LandPlayed { card, .. } => Some((*card, *card)),
                        _ => None,
                    })
                    .collect();
                if *forget {
                    // 记住的是换区前的对象：顺着「换区后成了谁」找到施放出去的那张
                    let now: Vec<ObjectId> = played.iter().map(|&(_, t)| t).collect();
                    let follow = |g: &Game, mut id: ObjectId| {
                        while let Some(n) = g.obj(id).moved_to {
                            id = n;
                        }
                        id
                    };
                    let old = self.memory(src).map(|m| m.remembered.clone()).unwrap_or_default();
                    let keep: Vec<Target> = old.into_iter().filter(|t| !matches!(t, Target::Object(o) if now.contains(&follow(self, *o)))).collect();
                    self.memory_mut(src).remembered = keep;
                }
                if *remember {
                    self.remember(src, played.iter().map(|&(_, t)| Target::Object(t)));
                }
                if *imprint {
                    self.imprint(src, played.iter().map(|&(_, t)| t));
                }
            }
            RemWhat::DigChosen => {
                let got: Vec<Target> = self.dig_chosen.iter().map(|&o| Target::Object(o)).collect();
                self.remember(src, got);
            }
            RemWhat::ChangedTo(z) => {
                let got: Vec<Target> = events.iter().filter_map(|e| if let Event::ZoneChanged { to, to_zone, .. } = e { (to_zone == z).then_some(Target::Object(*to)) } else { None }).collect();
                self.remember(src, got);
            }
            RemWhat::CostMana => {
                // 记下付的每种法术力各几点（上一次记的作废）
                if let Some(s) = self.cnt_ability_spent(&item.ctx) {
                    let m = self.memory_mut(src);
                    for (i, &n) in s.colors.iter().enumerate() {
                        let key = crate::card::effects::params::noted_mana_key(i);
                        if n > 0 {
                            m.stored.insert(key, n as i32);
                        } else {
                            m.stored.remove(&key);
                        }
                    }
                }
            }
            RemWhat::Untapped => {
                let got: Vec<Target> = events.iter().filter_map(|e| if let Event::Untapped { card } = e { Some(Target::Object(*card)) } else { None }).collect();
                self.remember(src, got);
            }
            RemWhat::SurveilKept => {
                // 看了几张、放进坟场几张记在 cnt_last_scry；留下的就是那位牌手牌库顶的其余几张
                if let Some(p) = events.iter().find_map(|e| if let Event::Scried { player, surveil: true, .. } = e { Some(*player) } else { None }) {
                    let (looked, gone) = self.cnt_last_scry();
                    let kept = (looked - gone).max(0) as usize;
                    let got: Vec<Target> = self.player(p).library.iter().rev().take(kept).map(|&c| Target::Object(c)).collect();
                    self.remember(src, got);
                }
            }
            RemWhat::Searchers => {
                // 优先记实际搜寻过牌库的牌手（即使不洗牌或洗牌被替代也能记下），没有搜寻事件时退回洗牌事件
                let mut got: Vec<Target> = events
                    .iter()
                    .filter_map(|e| if let Event::LibrarySearched { player, .. } = e { Some(Target::Player(*player)) } else { None })
                    .collect();
                if got.is_empty() {
                    got = events.iter().filter_map(|e| if let Event::Shuffled { player } = e { Some(Target::Player(*player)) } else { None }).collect();
                }
                self.remember(src, got);
            }
            RemWhat::LeaveExile => {
                for e in &events {
                    if let Event::ZoneChanged { to, to_zone: Zone::Battlefield, .. } = e {
                        if !self.fxp.exile_on_leave.contains(to) {
                            self.fxp.exile_on_leave.push(*to);
                        }
                    }
                }
            }
            RemWhat::DiscardingPlayers => {
                // 做了弃牌这一步的都算（空手弃整手也是），再补上别的弃牌路径发了事件的
                let did = if keep { self.mem.discarders.clone() } else { std::mem::take(&mut self.mem.discarders) };
                let mut got: Vec<Target> = Vec::new();
                for p in did {
                    if !got.contains(&Target::Player(p)) {
                        got.push(Target::Player(p));
                    }
                }
                for e in &events {
                    if let Event::Discarded { player, .. } = e {
                        if !got.contains(&Target::Player(*player)) {
                            got.push(Target::Player(*player));
                        }
                    }
                }
                self.remember(src, got);
            }
        }
    }

    fn fxp_must_block(&mut self, m: &MustBlockSpec, item: &StackItem, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        let src = item.source;
        let attackers: Vec<ObjectId> = match &m.attacker {
            None => vec![src],
            Some(w) => self.who_objects(w, item),
        };
        let blockers: Vec<ObjectId> = match (&m.blocker, &m.choose) {
            (Some(w), _) => self.who_objects(w, item),
            (None, Some((valid, chooser))) => {
                let options: Vec<ObjectId> = self.battlefield.iter().copied().filter(|&o| self.card_matches(valid, o, src, item.controller)).collect();
                if options.is_empty() {
                    return Ok(NodeResult::Done);
                }
                let Some(p) = self.one_player(chooser, item) else { return Ok(NodeResult::Done) };
                match answer {
                    Some(Action::PickCards { cards }) if cards.len() == 1 && options.contains(&cards[0]) => cards,
                    Some(a) => return Err(EngineError::Illegal(format!("要选一个阻挡者，不能 {a:?}"))),
                    None if options.len() == 1 => options,
                    None => return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(src), purpose: Purpose::ChooseCard, options, min: 1, max: 1 })),
                }
            }
            (None, None) => vec![],
        };
        for b in blockers {
            for &a in &attackers {
                if self.is_on_battlefield(b) && !self.kw.must_block.contains(&(b, a)) {
                    self.kw.must_block.push((b, a));
                }
            }
        }
        Ok(NodeResult::Done)
    }

    pub(crate) fn fxp_condition(&self, c: &FxpCond, source: ObjectId, _you: PlayerId, _ctx: &TriggerCtx) -> bool {
        match c {
            FxpCond::Steps(steps) => steps.contains(&self.step),
            FxpCond::DraftKeyword { card, keyword } => self.draft_note_keyword(self.obj(source).controller, card, keyword),
            FxpCond::ManaSpent { colors, spent } => {
                let have = self.track.spent.get(&source).map(|s| s.colors).unwrap_or_default();
                let mut need = [0u32; 6];
                for c in colors {
                    need[c.index()] += 1;
                }
                let ok = (0..5).all(|i| have[i] >= need[i]);
                ok == *spent
            }
            FxpCond::Activations { cmp, n } => {
                // 这条异能本回合起动过几次；不知道是哪条（赋予来的、复制品）才按来源全部起动式异能合计
                let acts = &self.obj(source).activations;
                let total: u32 = match _ctx.more.as_ref().and_then(|m| m.ability_index) {
                    Some(i) => acts.get(&i).copied().unwrap_or(0),
                    None => acts.values().sum(),
                };
                cmp.test(total as i32, *n)
            }
            FxpCond::ChosenColor(c) => self.memory(source).is_some_and(|m| m.chosen_colors.contains(c)),
            FxpCond::SameColors(w) => {
                let mut sets = self.who_at(w, source, _you, 0, _ctx).into_iter().filter_map(|t| match t {
                    Target::Object(o) => {
                        let mut v: Vec<usize> = self.chars(o).colors.iter().map(|c| c.index()).collect();
                        v.sort_unstable();
                        v.dedup();
                        Some(v)
                    }
                    Target::Player(_) => None,
                });
                let first = sets.next();
                sets.all(|s| Some(&s) == first.as_ref())
            }
            FxpCond::Any(list) => {
                let o = self.obj(source);
                list.iter().any(|c| self.condition_at(c, source, _you, o.kicked, o.x, _ctx))
            }
        }
    }

    /// 堆叠上的这个咒语结算时会不会消灭符合条件的永久物（看它的消灭、群体消灭效果此刻指向谁）。
    fn fxp_spell_would_destroy(&self, spell: ObjectId, valid: &crate::card::ValidExpr, source: ObjectId, you: PlayerId) -> bool {
        let Some(pos) = self.stack_pos(spell) else { return false };
        let s = &self.stack[pos];
        let Some(ab) = s.ability.as_ref() else { return false };
        // 外面包着的（不能重生、不能防止、带放置者……）剥开再看
        ab.nodes.iter().any(|n| {
            let hit: Vec<ObjectId> = match peel_effect(&n.effect) {
                Effect::Destroy { who } => self.who_objects(who, s),
                Effect::DestroyAll { valid: v } => self.battlefield.iter().copied().filter(|&o| self.card_matches(v, o, s.source, s.controller)).collect(),
                _ => vec![],
            };
            hit.into_iter().any(|o| self.is_on_battlefield(o) && self.card_matches(valid, o, source, you))
        })
    }

    /// 记着的非对象条目数（RememberedSize 要加上它）。
    pub(crate) fn fxp_counted(&self, source: ObjectId) -> i32 {
        self.fxp.counted.get(&source).copied().unwrap_or(0)
    }

    /// Cleanup 清掉记住的时候一起清。
    pub(crate) fn fxp_forget_counted(&mut self, source: ObjectId) {
        self.fxp.counted.remove(&source);
        if let Some(m) = self.mem.objs.get_mut(&source) {
            m.stored.remove(crate::card::effects::params::REM_NUMBER);
        }
    }

    /// 起动式异能上写明了谁可以起动（任何牌手、只有对手……）：返回 Some(这位牌手能不能起动)。

    /// 起动费用的减免（`ReduceCost$ X`：少付 X 点通用法术力）。
    pub(crate) fn fxp_activation_mana(&self, source: ObjectId, act: &crate::card::Activated, targets: &[Vec<Target>], mana: crate::mana::ManaCost) -> crate::mana::ManaCost {
        let Some(x) = crate::card::effects::params::act_of(&act.ability) else { return mana };
        let mut mana = mana;
        // 少付指定的法术力若干次：有色的只减同色，通用的减通用
        if let Some((cut, times)) = &x.reduce_mana {
            let o = self.obj(source);
            let k = self.eval_amount(times, source, o.controller, o.x, &TriggerCtx::default()).max(0) as u32;
            for i in 0..mana.colored.len() {
                mana.colored[i] = mana.colored[i].saturating_sub(cut.colored[i] * k);
            }
            mana = mana.reduce_generic(cut.generic * k);
        }
        let Some(r) = &x.reduce else { return mana };
        let o = self.obj(source);
        // 起动时选的目标放进上下文（「如果它指定……为目标就少付」，crate::count::history）
        // 数目标的那几种计数读的是 casting_targets（和咒语算费用同一处），只放 remembered 它读不到
        let ctx = TriggerCtx { remembered: targets.iter().flatten().copied().collect(), ..TriggerCtx::for_cost(targets, None) };
        let n = self.eval_amount(r, source, o.controller, o.x, &ctx);
        if n <= 0 {
            return mana;
        }
        mana.reduce_generic(n as u32)
    }
}

/// 这一块的持续效果改动（第 4 层：加超类别、改名）。
pub(crate) fn apply_mod(m: &crate::card::effects::params::FxpMod, c: &mut crate::statics::layers::Characteristics) {
    match m {
        crate::card::effects::params::FxpMod::AddSupertype(s) => {
            if !c.types.supertypes.contains(s) {
                c.types.supertypes.push(*s);
            }
        }
        crate::card::effects::params::FxpMod::SetName(n) => c.name = n.clone(),
        // 法术力费用不是层里的特征：Game::cost_refresh 在算层之前换好定义
        crate::card::effects::params::FxpMod::Incorporate(_) | crate::card::effects::params::FxpMod::SetManaCost(_) => {}
    }
}

/// 给增益效果加上选好的关键字。
/// 增益效果的作用对象。
fn pump_who(e: &Effect) -> Option<crate::card::Who> {
    match e {
        Effect::Pump { who, .. } => Some(who.clone()),
        Effect::Tail(t) => match t.as_ref() {
            crate::card::effects::misc::TailEffect::Pump(p) => Some(p.who.clone()),
            _ => None,
        },
        _ => None,
    }
}

fn with_keyword(e: Effect, k: Keyword) -> Effect {
    match e {
        Effect::Pump { power, toughness, mut keywords, who, permanent } => {
            keywords.push(k);
            Effect::Pump { power, toughness, keywords, who, permanent }
        }
        Effect::PumpAll { power, toughness, mut keywords, valid } => {
            keywords.push(k);
            Effect::PumpAll { power, toughness, keywords, valid }
        }
        // 一串增益（「自己和目标各得」）：每个都给
        Effect::Fxp(f) if matches!(f.as_ref(), crate::card::effects::params::FxpEffect::Seq(_)) => {
            let crate::card::effects::params::FxpEffect::Seq(list) = *f else { unreachable!() };
            Effect::Fxp(Box::new(crate::card::effects::params::FxpEffect::Seq(list.into_iter().map(|e| with_keyword(e, k.clone())).collect())))
        }
        Effect::Tail(mut t) => {
            match t.as_mut() {
                crate::card::effects::misc::TailEffect::Pump(p) => p.keywords.push(k),
                crate::card::effects::misc::TailEffect::PumpAll { keywords, .. } => keywords.push(k),
                _ => {}
            }
            Effect::Tail(t)
        }
        Effect::Stx(mut e) => {
            if let crate::card::effects::zone_grant::StxEffect::ZonePump { keywords, .. } = e.as_mut() {
                keywords.push(k);
            }
            Effect::Stx(e)
        }
        other => other,
    }
}

#[allow(dead_code)]
fn _who(_: Who) {}

/// 剥开外面包着的（不能重生、不能防止、带放置者、当作战斗伤害……），拿到里面真正做事的效果。
pub(crate) fn peel_effect(e: &Effect) -> &Effect {
    match e {
        Effect::Fxp(f) => match f.as_ref() {
            FxpEffect::NoRegen { inner, .. } | FxpEffect::NoPrevent(inner) | FxpEffect::NoRedirect(inner) | FxpEffect::Placer { inner, .. } | FxpEffect::AsCombat(inner) | FxpEffect::ExileDying { inner, .. } | FxpEffect::Link(inner) | FxpEffect::Radiance { inner, .. } => peel_effect(inner),
            _ => e,
        },
        _ => e,
    }
}
