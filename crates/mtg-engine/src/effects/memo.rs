//! 记下来、清掉、造效果对象、登记延迟／立即触发。

use std::sync::Arc;

use crate::card::effects::flow::{FlowEffect, RememberOp, RememberWhat, Store};
use crate::card::{CardDef, TypeLine};
use crate::events::Event;
use crate::ids::ObjectId;
use crate::memory::{Delayed, EffectObj};
use crate::resolve::NodeResult;
use crate::state::{Game, PendingTrigger, StackItem, Target, TriggerCtx, Zone};

use crate::effects::Res;

impl Game {
    pub(crate) fn exec_memo(&mut self, f: &FlowEffect, item: &StackItem) -> Res {
        let src = item.source;
        match f {
            FlowEffect::Mark => {
                self.mem.capture = Some(Vec::new());
                self.mem.discarders.clear();
            }
            FlowEffect::Remember(op) => self.exec_remember(op, item),
            FlowEffect::Cleanup(c) => {
                let forget: Vec<Target> = c.forget.as_ref().map(|w| self.who(w, item)).unwrap_or_default();
                if c.remembered {
                    self.fxp_forget_counted(src);
                }
                if c.coin_flips {
                    self.fxp.notes.retain(|(_, k)| k != crate::card::effects::flow_rare::FLIPPED_TAILS);
                }
                let m = self.memory_mut(src);
                if c.remembered {
                    m.remembered.clear();
                }
                if c.imprinted {
                    m.imprinted.clear();
                }
                if c.chosen_card {
                    m.chosen_cards.clear();
                }
                if c.chosen_player {
                    m.chosen_player = None;
                }
                if c.named {
                    m.named.clear();
                    m.named_by.clear();
                }
                if c.chosen_type {
                    m.chosen_types.clear();
                }
                if c.chosen_color {
                    m.chosen_colors.clear();
                }
                m.remembered.retain(|t| !forget.contains(t));
                // ClearTriggered 清的是结算项自己的触发记录，项结算完自然就没了
                let _ = c.trigger_remembered;
            }
            FlowEffect::CreateEffect(spec) => {
                // 持续时间落成到期条件；此刻就不成立的（来源已离场……）不造（610.3c）
                let Some(until) = self.until_for(spec.duration, item) else { return Ok(NodeResult::Done) };
                let mut remembered: Vec<Target> = spec.remember.iter().flat_map(|w| self.remembered_targets(w, item)).collect();
                // 只记还带着那种指示物的（ForgetCounter，effects::flow3）
                self.flow3_filter_counter(&spec.more, &mut remembered);
                if (spec.exile_on_moved.is_some() || spec.forget_on_moved.is_some() || spec.more.forget_counter.is_some() || spec.more.forget_on_phased_in) && !spec.remember.is_empty() && remembered.is_empty() {
                    return Ok(NodeResult::Done);
                }
                let imprinted: Vec<ObjectId> = spec.imprint.as_ref().map(|w| self.who_objects(w, item)).unwrap_or_default();
                let owners = match &spec.owner {
                    Some(w) => self.who_players(w, item),
                    None => vec![item.controller],
                };
                let chosen_number = spec.chosen_number.as_ref().map(|a| self.amount(a, item));
                let noted: Vec<(crate::card::CounterKind, i32)> = match &spec.more.note_counters {
                    Some(w) => self.who_objects(w, item).first().map(|&o| self.obj(o).counters.iter().filter(|(_, &n)| n > 0).map(|(k, &n)| (k.clone(), n)).collect()).unwrap_or_default(),
                    None => vec![],
                };
                // 记住的咒语：还在堆叠上就取那一项，刚被移出堆叠就取移出前的那一项
                let spell: Option<crate::state::StackItem> = spec.more.remember_spell.as_ref().and_then(|w| self.who_objects(w, item).first().copied()).and_then(|o| {
                    self.stack.iter().find(|s| s.card == Some(o)).cloned().or_else(|| self.mem.spell_lki.iter().rev().find(|(c, _)| *c == o).map(|(_, s)| s.clone()))
                });
                let host_def = self.obj(src).def.clone();
                let name = spec.name.clone().unwrap_or_else(|| host_def.name.clone());
                let def = Arc::new(CardDef {
                    name: name.clone(),
                    mana_cost: Default::default(),
                    types: TypeLine::default(),
                    colors: self.chars(src).colors.clone(),
                    pt: None,
                    keywords: vec![],
                    spell: None,
                    activated: vec![],
                    mana_abilities: vec![],
                    triggers: spec.triggers.clone(),
                    statics: spec.statics.clone(),
                    replacements: spec.replacements.clone(),
                    tokens: host_def.tokens.clone(),
                    // 效果对象不是鹏洛客、战役：别带着来源印的忠诚与防御（界面会照它画「忠诚 5」）
                    loyalty: None,
                    defense: None,
                    // 以后 CardDef 加的字段照抄来源的
                    ..(*host_def).clone()
                });
                let host_mem = self.memory(src).cloned().unwrap_or_default();
                for owner in owners {
                    if spec.unique && self.mem.command.iter().any(|&e| self.obj(e).controller == owner && self.obj(e).def.name == name) {
                        continue;
                    }
                    let id = self.create_card(owner, def.clone(), Zone::Command);
                    self.mem.command.push(id);
                    self.mem.effects.insert(
                        id,
                        EffectObj {
                            host: src,
                            until: until.clone(),
                            exile_on_moved: spec.exile_on_moved.clone(),
                            forget_on_moved: spec.forget_on_moved.clone(),
                            follow_moves: spec.more.note_counters.is_some(),
                        },
                    );
                    // 效果里的 X 是造它的那个咒语／异能付的 X（「本回合你可以额外使用 X 个地」）：没人给效果对象付过费，
                    // 不带上就一律算 0
                    self.obj_mut(id).x = item.x;
                    // 效果带着来源选过的东西（颜色、牌、牌手、类别、牌名）
                    let m = self.memory_mut(id);
                    m.chosen_cards = host_mem.chosen_cards.clone();
                    m.chosen_player = host_mem.chosen_player;
                    m.chosen_types = host_mem.chosen_types.clone();
                    m.chosen_colors = host_mem.chosen_colors.clone();
                    m.named = host_mem.named.clone();
                    m.named_by = host_mem.named_by.clone();
                    m.chosen_number = chosen_number.or(host_mem.chosen_number);
                    m.remembered = remembered.clone();
                    m.imprinted = imprinted.clone();
                    m.noted_counters = noted.clone();
                    if let Some(s) = &spell {
                        self.mem.remembered_spells.insert(id, s.clone());
                    }
                    self.flow3_effect_made(id, src, &spec.more);
                    let m = self.memory_mut(id);
                    // 来源结算时存下的数（StoreSVar）也跟着效果走：效果里的同名变量读它
                    m.stored = host_mem.stored.clone();
                }
                self.flow3_effect_host_eot(src, &spec.more, item);
                self.refresh();
            }
            FlowEffect::Delayed(spec) => {
                let remembered: Vec<Target> = spec.remember.iter().flat_map(|w| self.remembered_targets(w, item)).collect();
                self.mem.delayed.push(Delayed {
                    source: src,
                    controller: item.controller,
                    trigger: Arc::new(spec.trigger.clone()),
                    remembered,
                    turn: self.turn,
                    this_turn: spec.this_turn,
                    next_turn: spec.next_turn,
                    spawn: item.ctx.clone(),
                    players: spec.players.as_ref().map(|w| {
                        self.who(w, item)
                            .into_iter()
                            .filter_map(|t| match t {
                                Target::Player(p) => Some(p),
                                Target::Object(_) => None,
                            })
                            .collect()
                    }),
                    amount: spec.amount.as_ref().map(|a| self.amount(a, item)),
                    created: self.timestamp,
                });
            }
            FlowEffect::Immediate { ability, remember, amount, times, extra } => {
                // 反身触发（603.12）：马上触发，下次有人拿优先权前放上堆叠
                let mut remembered: Vec<Target> = remember.iter().flat_map(|w| self.who(w, item)).collect();
                if extra.lki {
                    for t in remembered.iter_mut() {
                        if let Target::Object(o) = *t {
                            *t = Target::Object(self.left_battlefield_as(o).unwrap_or(o));
                        }
                    }
                }
                let mut ctx = TriggerCtx { remembered, ..item.ctx.clone() };
                // 反身触发里的 X 就是触发它的这一项的 X：「你可以付 {X}。当你如此作时……」付的那个数
                // 写在结算项上，来源自己的 X 是 0（幻境保卫者）；来源离场了也一样（Leyline Tyrant）
                ctx.more_mut().cast_x = Some(item.x);
                if let Some(a) = amount {
                    ctx.amount = self.amount(a, item);
                }
                let n = times.as_ref().map_or(1, |a| self.amount(a, item).max(0));
                // 触发自己的那一层到这时才读（编译时读过的，这里不会失败）
                let ability: Box<crate::card::Ability> = match &extra.lazy {
                    Some(l) => {
                        let _scope = crate::card::filter::props::SvarScope::enter(&l.svars);
                        Box::new(crate::card::ability::compile(&l.body, &l.svars).unwrap_or_default())
                    }
                    None => ability.clone(),
                };
                for i in 0..n {
                    let mut ctx = ctx.clone();
                    // 每次触发只记住其中一个（「为每个这样产生的衍生物各触发一次」）
                    if extra.each {
                        ctx.remembered = ctx.remembered.get(i as usize).copied().into_iter().collect();
                    }
                    self.pending_triggers.push(PendingTrigger { source: src, controller: item.controller, ability: Arc::new((*ability).clone()), optional: extra.optional, ctx });
                }
            }
            FlowEffect::IterEnd { t, imprint } => {
                let stash = if *imprint { None } else { self.mem.iter_stash.pop() };
                // 这一轮的牌被身体自己换了区，记忆已改记换区后的那张（remembered_moved_by）：连它一起忘掉，
                // 不然下一轮还记着（以太涌泉把熊放顶后，巨人「放底」把熊也一起拿去底）
                let mut gone = vec![*t];
                if let Target::Object(mut o) = *t {
                    while let Some(next) = self.obj(o).moved_to.filter(|n| !gone.contains(&Target::Object(*n))) {
                        gone.push(Target::Object(next));
                        o = next;
                    }
                }
                let m = self.memory_mut(src);
                match (t, imprint) {
                    (Target::Object(o), true) => m.imprinted.retain(|x| x != o),
                    _ => m.remembered.retain(|x| !gone.contains(x)),
                }
                if let Some(back) = stash {
                    for p in back {
                        if !m.remembered.contains(&p) {
                            m.remembered.push(p);
                        }
                    }
                }
            }
            FlowEffect::StoreSVar { name, value } => {
                let v = self.amount(value, item);
                self.memory_mut(src).stored.insert(name.clone(), v);
            }
            _ => unreachable!("exec_memo 只管记忆类"),
        }
        Ok(NodeResult::Done)
    }

    /// 效果对象、延迟触发记住的「目标」：开始结算时合法、又被这一项先做的事挪了区的（「放逐目标生物，直到……」），
    /// 顺着换区找到它现在的那个对象（400.7 的例外：同一个效果找得到它挪走的牌）。其余照常按目标位取。
    fn remembered_targets(&self, w: &crate::card::Who, item: &StackItem) -> Vec<Target> {
        use crate::card::effects::flow::MemRef;
        use crate::card::{Defined, Who};
        let slots: Vec<usize> = match w {
            Who::Slot(i) => vec![*i],
            Who::Defined(Defined::Mem(MemRef::Targeted | MemRef::AllSlots)) => (0..item.targets.len()).collect(),
            _ => return self.who(w, item),
        };
        let mut out = self.who(w, item);
        let Some(lki) = self.resolving.as_ref().filter(|r| r.item.source == item.source && r.item.ctx.serial == item.ctx.serial).and_then(|r| r.lki_targets.as_ref()) else { return out };
        for i in slots {
            for t in lki.get(i).into_iter().flatten() {
                let Target::Object(mut o) = *t else { continue };
                if self.obj(o).zone != Zone::Gone {
                    continue;
                }
                while let Some(n) = self.obj(o).moved_to {
                    o = n;
                }
                if self.obj(o).zone != Zone::Gone && !out.contains(&Target::Object(o)) {
                    out.push(Target::Object(o));
                }
            }
        }
        out
    }

    fn exec_remember(&mut self, op: &RememberOp, item: &StackItem) {
        let events = if op.keep_events { self.mem.capture.clone().unwrap_or_default() } else { self.mem.capture.take().unwrap_or_default() };
        let follow = |g: &Game, mut id: ObjectId| {
            while let Some(n) = g.obj(id).moved_to {
                id = n;
            }
            id
        };
        let got: Vec<Target> = match &op.what {
            // 记住目标：目标可能刚被这个效果挪走（Felidar Guardian「放逐目标，再放回记住的那张」），按目标位取会被当成失效滤掉：
            // 直接取当初选的目标，顺着换区找到它现在的那个对象（400.7 的例外：同一个效果找得到它挪走的牌）
            // 开始结算时已经不合法的目标（被给了保护、辟邪……608.2b）不记
            RememberWhat::Objects(crate::card::Who::Slot(i)) => {
                let lki = self.resolving.as_ref().filter(|r| r.item.source == item.source && r.item.ctx.serial == item.ctx.serial).and_then(|r| r.lki_targets.as_ref());
                let picked = match lki {
                    Some(l) => l.get(*i),
                    None => item.targets.get(*i),
                };
                picked.map(|ts| ts.iter().map(|t| match *t {
                    Target::Object(o) => Target::Object(follow(self, o)),
                    other => other,
                }).collect()).unwrap_or_default()
            }
            RememberWhat::Objects(w) => self.who(w, item),
            RememberWhat::OriginalTokens { scripts, amount } => {
                let n = self.amount(amount, item).max(0) as usize;
                let mut v = Vec::new();
                for s in scripts {
                    let Some(name) = self.token_def(item.source, s).map(|d| d.name.clone()) else { continue };
                    v.extend(events.iter().filter_map(|e| match e {
                        Event::TokenCreated { card, name: made } if *made == name => Some(Target::Object(*card)),
                        _ => None,
                    }).take(n));
                }
                v
            }
            RememberWhat::DigChosen => self.dig_chosen.iter().map(|&o| Target::Object(o)).collect(),
            RememberWhat::ChangedLkiAndStayed(valid) => {
                let mut v: Vec<Target> = events.iter().filter_map(|e| match e {
                    Event::ZoneChanged { from, from_zone, .. } if *from_zone == Zone::Battlefield => Some(Target::Object(*from)),
                    _ => None,
                }).collect();
                v.extend(self.matching_permanents(valid, item).into_iter().map(Target::Object));
                v
            }
            what => events
                .iter()
                .filter_map(|e| match (what, e) {
                    (RememberWhat::Changed, Event::ZoneChanged { to, from_zone, .. }) if *from_zone != Zone::Gone => Some(Target::Object(*to)),
                    (RememberWhat::ChangedTo(z), Event::ZoneChanged { to, from_zone, to_zone, .. }) if *from_zone != Zone::Gone && to_zone == z => Some(Target::Object(*to)),
                    (RememberWhat::ChangedLki, Event::ZoneChanged { from, from_zone, .. }) if *from_zone != Zone::Gone => Some(Target::Object(*from)),
                    // SetState 的 RememberChanged：转换／翻面朝上没换区，「变了状态的」就是它自己（拉契「转换它。当你如此作时……」）
                    (RememberWhat::Changed | RememberWhat::ChangedLki, Event::Transformed { card } | Event::TurnedFaceUp { card }) => Some(Target::Object(*card)),
                    (RememberWhat::Discarded, Event::Discarded { card, .. }) => Some(Target::Object(*card)),
                    (RememberWhat::Tokens, Event::TokenCreated { card, .. }) => Some(Target::Object(*card)),
                    (RememberWhat::Damaged, Event::Damage { target, .. }) => Some(*target),
                    (RememberWhat::Drawn, Event::Drew { card, .. }) => Some(Target::Object(*card)),
                    (RememberWhat::Tapped, Event::Tapped { card }) => Some(Target::Object(*card)),
                    (RememberWhat::Countered, Event::Countered { card }) => Some(Target::Object(follow(self, *card))),
                    // 反击的是异能：记它的来源（诈缚「若以此法反击了某永久物的异能，该永久物本回合不能起动异能」）
                    (RememberWhat::Countered, Event::AbilityCountered { source }) => Some(Target::Object(*source)),
                    _ => None,
                })
                .collect(),
        };
        let src = item.source;
        if op.clear_first {
            self.memory_mut(src).remembered.clear();
        }
        // 记到被改的那几张身上（Animate）：各记一份
        if let Some(w) = &op.onto {
            let holders: Vec<ObjectId> = self.who(w, item).into_iter().filter_map(|t| if let Target::Object(o) = t { Some(follow(self, o)) } else { None }).collect();
            for h in holders {
                match op.store {
                    Store::Remember => self.remember(h, got.clone()),
                    Store::Imprint => self.imprint(h, got.iter().filter_map(|t| if let Target::Object(o) = *t { Some(o) } else { None })),
                    Store::Chosen => self.memory_mut(h).chosen_cards.extend(got.iter().filter_map(|t| if let Target::Object(o) = *t { Some(o) } else { None })),
                    Store::Forget => self.memory_mut(h).remembered.retain(|t| !got.contains(t)),
                }
            }
            return;
        }
        match op.store {
            Store::Remember => self.remember(src, got),
            Store::Imprint => self.imprint(src, got.into_iter().filter_map(|t| if let Target::Object(o) = t { Some(o) } else { None })),
            Store::Chosen => self.memory_mut(src).chosen_cards.extend(got.into_iter().filter_map(|t| if let Target::Object(o) = t { Some(o) } else { None })),
            // 记住的牌换区后会跟到新对象上，「忘掉换过区的」按旧编号找不着：顺着换区链一起认
            //（大队小马「一张横置进场、另一张进手」：进场那张没忘掉，第二步把它也从战场拿回手里）
            Store::Forget => {
                let mut gone = got.clone();
                gone.extend(got.iter().filter_map(|t| if let Target::Object(o) = *t { Some(Target::Object(follow(self, o))) } else { None }));
                self.memory_mut(src).remembered.retain(|t| !gone.contains(t));
            }
        }
    }
}
