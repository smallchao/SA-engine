//! 关键字带出来的触发式异能（结界守护、累积维持、回响、不死、盛勇……），以及卡面触发的插入式条件与次数限制。

use std::sync::Arc;

use crate::card::ability::{Node, TargetSlot};
use crate::card::keyword::additions::{Gate, GateKind, KwEffect};
use crate::card::filter::valid::ValidExpr;
use crate::card::{Ability, Amount, CardType, Cost, CounterKind, Defined, Effect, Keyword, TriggerDef, TriggerMode, Who};
use crate::decision::AltCast;
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, PendingTrigger, Step, Target, TriggerCtx, Zone};

fn node(effect: Effect) -> Node {
    Node { effect, condition: None, optional: false }
}

fn kw(k: KwEffect) -> Node {
    node(Effect::Keyword(k))
}

fn ability(nodes: Vec<Node>) -> Ability {
    Ability { slots: vec![], nodes, modes: None }
}

fn you() -> Who {
    Who::Defined(Defined::You)
}

fn pump(p: i32, t: i32) -> Node {
    kw(KwEffect::PumpTriggered { power: Amount::Fixed(p), toughness: Amount::Fixed(t) })
}

fn counters_on_triggered(n: i32) -> Node {
    kw(KwEffect::CountersOnTriggered { kind: CounterKind::P1P1, amount: Amount::Fixed(n) })
}

/// 卡面触发之外、关键字会用到的衍生物脚本（读牌时一并读进来）。
pub fn keyword_token_scripts(keywords: &[Keyword]) -> Vec<String> {
    keywords
        .iter()
        .filter_map(|k| match k {
            Keyword::Afterlife(_) => Some("wb_1_1_spirit_flying".to_string()),
            Keyword::Mobilize | Keyword::MobilizeN(_) => Some("r_1_1_warrior".to_string()),
            _ => None,
        })
        .collect()
}

impl Game {
    /// 卡面触发的插入式条件、每回合次数（603.4）。
    pub(crate) fn trigger_ext_ok(&self, src: ObjectId, index: usize, t: &TriggerDef, ctx: &TriggerCtx, fired_now: &[(ObjectId, usize)], ev: &Event) -> bool {
        let you = self.obj(src).controller;
        if !self.trx_trigger_ok(src, index, t, ctx, ev) {
            return false;
        }
        if let Some((cmp, n)) = t.ext.nth_spell {
            let p = ctx.player.unwrap_or(you);
            // 「你每回合施放的第一个费用含 {X} 的咒语」：只数符合 ValidCard 的那些，先放一个别的咒语不占名额
            let count = match (&t.mode, ev) {
                (TriggerMode::SpellCast { valid: Some(v), .. }, Event::SpellCast { .. }) => {
                    self.stx.cast_this_turn.iter().filter(|&&(q, c, turn)| q == p && turn == self.turn && self.card_matches(v, c, src, you)).count() as i32
                }
                _ => self.kw.spells_cast.get(&p).copied().unwrap_or(0) as i32,
            };
            if !cmp.test(count, n) {
                return false;
            }
        }
        if let Some(n) = t.ext.draw_number {
            let p = ctx.player.unwrap_or(you);
            if self.kw.draws.get(&p).copied().unwrap_or(0) != n {
                return false;
            }
        }
        if let Some(v) = &t.ext.targets_valid {
            let Event::SpellCast { targets, .. } = ev else { return false };
            if !targets.iter().flatten().any(|&tg| self.target_matches(v, tg, src, you)) {
                return false;
            }
        }
        if let Some(limit) = t.ext.per_turn {
            let done = self.kw.trigger_counts.get(&(src, index)).copied().unwrap_or(0) + fired_now.iter().filter(|x| **x == (src, index)).count() as u32;
            if done >= limit {
                return false;
            }
        }
        let o = self.obj(src);
        t.ext.condition.as_ref().map_or(true, |c| self.condition_at(c, src, o.controller, o.kicked, o.x, ctx))
    }

    /// 这件事触发了哪些关键字异能（在一般触发收集完之后调用），顺带记下本回合的统计。
    pub(crate) fn collect_keyword_triggers(&mut self, ev: &Event, sources: &[ObjectId], found: &mut Vec<PendingTrigger>) {
        self.note_turn_stats(ev);
        let mut out: Vec<PendingTrigger> = Vec::new();
        let mut extra: Vec<PendingTrigger> = Vec::new();
        // 这一下触发了回响的永久物：收完就清记号（见下）
        let mut echoed: Vec<ObjectId> = Vec::new();
        // 正在收的是哪个关键字的触发：记进上下文，界面写关键字名（牌面上没有这一行）
        let tag: std::cell::RefCell<Option<Keyword>> = std::cell::RefCell::new(None);
        let mut push = |source: ObjectId, controller: PlayerId, nodes: Vec<Node>, mut ctx: TriggerCtx| {
            if let Some(k) = tag.borrow().clone() {
                ctx.more_mut().keyword = Some(k);
            }
            out.push(PendingTrigger { source, controller, ability: Arc::new(ability(nodes)), optional: false, ctx });
        };

        // 与某个战场永久物自己的关键字有关的
        // 下面这些关键字触发只认这几类事件：别的事件（造衍生物时成串的换区、放指示物……）整轮不用逐个永久物看。
        // 以前每个事件都把全场每个永久物的关键字列表复制一遍，几百个永久物时一个事件十几微秒，
        // 一次结算发几百个事件（10-16 史迹对打：AI 一个决定里十万个事件、近两秒）
        let keyword_event = matches!(
            ev,
            Event::BecameTarget { .. } | Event::AttackersDeclared { .. } | Event::AttackersUnblocked { .. } | Event::BlockersDeclared { .. }
                | Event::StepBegan { .. } | Event::SpellCast { .. } | Event::Damage { .. } | Event::ZoneChanged { to_zone: Zone::Battlefield, .. }
        );
        for &src in sources.iter().filter(|_| keyword_event) {
            let o = self.obj(src);
            let ch = self.chars(src);
            if o.zone != Zone::Battlefield || ch.abilities_removed || ch.keywords.is_empty() {
                continue;
            }
            let ctl = o.controller;
            for k in &ch.keywords {
                *tag.borrow_mut() = Some(k.clone());
                match (k, ev) {
                    // 结界守护：成为对手的咒语或异能的目标
                    // 「结界守护：弃一张牌或付 {2}」：先问第一种，付了就跳过后面两步；不付再问第二种
                    (Keyword::WardEither(a, b), Event::BecameTarget { target: Target::Object(t), controller, serial, .. }) if *t == src && *controller != ctl && !self.stx_ward_disabled(src) => {
                        let first = Gate { cost: a.clone(), payer: Who::Defined(Defined::TriggeredPlayer), x: None, kind: GateKind::Unless(Some(2)), times: None, choose_x: None };
                        let second = Gate { cost: b.clone(), payer: Who::Defined(Defined::TriggeredPlayer), x: None, kind: GateKind::Unless(Some(1)), times: None, choose_x: None };
                        push(
                            src,
                            ctl,
                            vec![kw(KwEffect::Gate(Box::new(first))), kw(KwEffect::Gate(Box::new(second))), kw(KwEffect::CounterTriggering)],
                            TriggerCtx { player: Some(*controller), stack_ref: *serial, card: Some(src), ..TriggerCtx::default() },
                        );
                    }
                    (Keyword::Ward(cost), Event::BecameTarget { target: Target::Object(t), controller, serial, .. }) if *t == src && *controller != ctl && !self.stx_ward_disabled(src) => {
                        let gate = Gate { cost: cost.clone(), payer: Who::Defined(Defined::TriggeredPlayer), x: None, kind: GateKind::Unless(Some(1)), times: None, choose_x: None };
                        push(
                            src,
                            ctl,
                            vec![kw(KwEffect::Gate(Box::new(gate))), kw(KwEffect::CounterTriggering)],
                            TriggerCtx { player: Some(*controller), stack_ref: *serial, card: Some(src), ..TriggerCtx::default() },
                        );
                    }
                    // 效果给的动员：进攻时产生战士（与卡面的动员同一个效果）
                    (Keyword::MobilizeN(n), Event::AttackersDeclared { attackers }) if attackers.iter().any(|(a, _)| *a == src) => {
                        push(src, ctl, vec![kw(KwEffect::Mobilize(Amount::Fixed(*n as i32)))], TriggerCtx { card: Some(src), ..TriggerCtx::default() });
                    }
                    (Keyword::CumulativeUpkeep(cost), Event::StepBegan { step: Step::Upkeep, active, .. }) if self.same_team(*active, ctl) => {
                        push(src, ctl, vec![kw(KwEffect::CumulativeUpkeep(cost.clone()))], TriggerCtx::default());
                    }
                    (Keyword::Echo(cost), Event::StepBegan { step: Step::Upkeep, active, .. }) if self.same_team(*active, ctl) && o.ext.echo_pending => {
                        // 「回响可以改付 {0}」（给牌手的关键字）
                        let cost = if self.player_has(ctl, &Keyword::EchoFree) { crate::card::Cost::default() } else { cost.clone() };
                        let gate = Gate { cost, payer: you(), x: None, kind: GateKind::Unless(Some(1)), times: None, choose_x: None };
                        echoed.push(src);
                        // 付了回响就没牺牲，最后一个节点发「付了回响」（crate::triggers::params；牺牲了它就不在战场上，不发）
                        push(
                            src,
                            ctl,
                            vec![kw(KwEffect::ClearEcho), kw(KwEffect::Gate(Box::new(gate))), kw(KwEffect::SacrificeSelf), crate::card::trigger::params::emit_node(crate::card::trigger::modes::Mechanic::EchoPaid)],
                            TriggerCtx::default(),
                        );
                    }
                    (Keyword::Vanishing(_), Event::StepBegan { step: Step::Upkeep, active, .. }) if self.same_team(*active, ctl) => {
                        push(src, ctl, vec![kw(KwEffect::FadeTick { kind: CounterKind::Named("TIME".into()), vanishing: true })], TriggerCtx::default());
                    }
                    (Keyword::Fading(_), Event::StepBegan { step: Step::Upkeep, active, .. }) if self.same_team(*active, ctl) => {
                        push(src, ctl, vec![kw(KwEffect::FadeTick { kind: CounterKind::Named("FADE".into()), vanishing: false })], TriggerCtx::default());
                    }
                    // 盛勇：你操控的生物单独进攻
                    (Keyword::Exalted, Event::AttackersDeclared { attackers }) if attackers.len() == 1 && self.obj(attackers[0].0).controller == ctl => {
                        push(src, ctl, vec![pump(1, 1)], TriggerCtx { card: Some(attackers[0].0), ..TriggerCtx::default() });
                    }
                    (Keyword::Flanking, Event::BlockersDeclared { blocks, .. }) => {
                        for (b, _) in blocks.iter().filter(|(b, a)| *a == src && !self.chars(*b).has(&Keyword::Flanking)) {
                            push(src, ctl, vec![pump(-1, -1)], TriggerCtx { card: Some(*b), ..TriggerCtx::default() });
                        }
                    }
                    (Keyword::Bushido(n), Event::BlockersDeclared { blocks, .. }) if blocks.iter().any(|(b, a)| *b == src || *a == src) => {
                        push(src, ctl, vec![pump(*n as i32, *n as i32)], TriggerCtx { card: Some(src), ..TriggerCtx::default() });
                    }
                    (Keyword::Rampage(n), Event::BlockersDeclared { blocks, .. }) => {
                        let k = blocks.iter().filter(|(_, a)| *a == src).count() as i32;
                        if k >= 2 {
                            let v = *n as i32 * (k - 1);
                            push(src, ctl, vec![pump(v, v)], TriggerCtx { card: Some(src), ..TriggerCtx::default() });
                        }
                    }
                    (Keyword::Afflict(n), Event::BlockersDeclared { blocks, .. }) if blocks.iter().any(|(_, a)| *a == src) => {
                        if let Some(d) = self.defender_of(src) {
                            push(
                                src,
                                ctl,
                                vec![node(Effect::LoseLife { amount: Amount::Fixed(*n as i32), who: Who::Defined(Defined::TriggeredPlayer) })],
                                TriggerCtx { player: Some(d), ..TriggerCtx::default() },
                            );
                        }
                    }
                    (_, Event::AttackersDeclared { attackers }) if attackers.iter().any(|(a, _)| *a == src) => {
                        // 被攻击的是牌手，或鹏洛客／战役的那位牌手
                        let attacked = attackers.iter().find(|(a, _)| *a == src).map(|(_, d)| *d);
                        let defender = attacked.map(|d| self.defending_player(d));
                        let power = self.chars(src).power.unwrap_or(0);
                        match k {
                            Keyword::Mentor => {
                                let valid = ValidExpr::parse(&format!("Creature.attacking+powerLT{power}")).expect("固定写法");
                                extra.push(PendingTrigger {
                                    source: src,
                                    controller: ctl,
                                    ability: Arc::new(Ability {
                                        slots: vec![TargetSlot { valid, zone: Zone::Battlefield, min: 1, max: 1, count: None }],
                                        nodes: vec![
                                            node(Effect::PutCounter { kind: CounterKind::P1P1, amount: Amount::Fixed(1), who: Who::Slot(0) }),
                                            crate::card::trigger::params::emit_node(crate::card::trigger::modes::Mechanic::Mentored),
                                        ],
                                        modes: None,
                                    }),
                                    optional: false,
                                    ctx: { let mut c = TriggerCtx::default(); c.more_mut().keyword = Some(Keyword::Mentor); c },
                                });
                            }
                            Keyword::Training if attackers.iter().any(|(a, _)| *a != src && self.chars(*a).power.unwrap_or(0) > power) => {
                                push(src, ctl, vec![counters_on_triggered(1), crate::card::trigger::params::emit_node(crate::card::trigger::modes::Mechanic::Trained)], TriggerCtx { card: Some(src), ..TriggerCtx::default() });
                            }
                            // 双打：不是衍生物才召（照 Forge：召复制品进手，自己和复制品都永久失去双打）
                            Keyword::DoubleTeam if !self.obj(src).token => {
                                let svars: std::collections::BTreeMap<String, String> = [
                                    ("KwDtLoseSelf".to_string(), "DB$ Animate | Defined$ Self | RemoveKeywords$ Double team | Duration$ Perpetual | SubAbility$ KwDtLoseDup".to_string()),
                                    ("KwDtLoseDup".to_string(), "DB$ Animate | Defined$ Remembered | RemoveKeywords$ Double team | Duration$ Perpetual | SubAbility$ KwDtClean".to_string()),
                                    ("KwDtClean".to_string(), "DB$ Cleanup | ClearRemembered$ True".to_string()),
                                ]
                                .into_iter()
                                .collect();
                                let ab = crate::card::ability::compile("DB$ MakeCard | DefinedName$ Self | Zone$ Hand | RememberMade$ True | Conjure$ True | SubAbility$ KwDtLoseSelf", &svars).expect("固定写法");
                                push(src, ctl, ab.nodes, TriggerCtx::default());
                            }
                            // 效果给的挑衅（The Cheetah Planet）：与卡面的挑衅同一条触发，防御牌手的一个生物重置并且能挡就得挡它
                            Keyword::Provoke => {
                                let slot = TargetSlot { valid: ValidExpr::parse("Creature.OppCtrl").expect("固定写法"), zone: Zone::Battlefield, min: 1, max: 1, count: None };
                                extra.push(PendingTrigger {
                                    source: src,
                                    controller: ctl,
                                    ability: Arc::new(Ability { slots: vec![slot], nodes: vec![node(Effect::Untap { who: Who::Slot(0) }), kw(KwEffect::MustBlockSource(Who::Slot(0)))], modes: None }),
                                    optional: true,
                                    ctx: { let mut c = TriggerCtx::default(); c.more_mut().keyword = Some(Keyword::Provoke); c },
                                });
                            }
                            Keyword::BattleCry => {
                                let valid = ValidExpr::parse("Creature.attacking+Other").expect("固定写法");
                                push(src, ctl, vec![node(Effect::PumpAll { power: Amount::Fixed(1), toughness: Amount::Fixed(0), keywords: vec![], valid })], TriggerCtx::default());
                            }
                            Keyword::Annihilator(n) => {
                                let valid = ValidExpr::parse("Permanent").expect("固定写法");
                                push(
                                    src,
                                    ctl,
                                    vec![node(Effect::Sacrifice { valid, amount: Amount::Fixed(*n as i32), who: Who::Defined(Defined::TriggeredPlayer) })],
                                    TriggerCtx { player: defender, ..TriggerCtx::default() },
                                );
                            }
                            // 废黜只看攻击的是不是那位牌手本人（702.105a）
                            Keyword::Dethrone => {
                                if let Some(Target::Player(d)) = attacked {
                                    let most = self.alive().iter().map(|p| self.player(*p).life).max().unwrap_or(0);
                                    if self.player(d).life >= most {
                                        push(src, ctl, vec![counters_on_triggered(1)], TriggerCtx { card: Some(src), ..TriggerCtx::default() });
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    (Keyword::Frenzy(n), Event::AttackersUnblocked { attackers }) if attackers.contains(&src) => {
                        push(src, ctl, vec![pump(*n as i32, 0)], TriggerCtx { card: Some(src), ..TriggerCtx::default() });
                    }
                    (Keyword::Extort, Event::SpellCast { player, .. }) if *player == ctl => {
                        let gate = Gate { cost: Cost::parse("WB").expect("固定写法"), payer: you(), x: None, kind: GateKind::IfPaid(Some(1)), times: None, choose_x: None };
                        push(src, ctl, vec![kw(KwEffect::Gate(Box::new(gate))), kw(KwEffect::Drain)], TriggerCtx::default());
                    }
                    (Keyword::Renown(n), Event::Damage { source, target: Target::Player(_), combat: true, .. }) if *source == src && !o.ext.renowned => {
                        push(src, ctl, vec![counters_on_triggered(*n as i32), kw(KwEffect::Renowned)], TriggerCtx { card: Some(src), ..TriggerCtx::default() });
                    }
                    (Keyword::Poisonous(n), Event::Damage { source, target: Target::Player(p), combat: true, .. }) if *source == src => {
                        push(
                            src,
                            ctl,
                            vec![node(Effect::PutCounter { kind: CounterKind::Named("POISON".into()), amount: Amount::Fixed(*n as i32), who: Who::Defined(Defined::TriggeredPlayer) })],
                            TriggerCtx { player: Some(*p), ..TriggerCtx::default() },
                        );
                    }
                    // 进化：别的生物在你的操控下进场，攻或防比它大
                    (Keyword::Evolve, Event::ZoneChanged { to, to_zone: Zone::Battlefield, .. }) if *to != src && self.is_creature(*to) && self.obj(*to).controller == ctl => {
                        let (a, b) = (self.chars(*to), self.chars(src));
                        if a.power.unwrap_or(0) > b.power.unwrap_or(0) || a.toughness.unwrap_or(0) > b.toughness.unwrap_or(0) {
                            push(src, ctl, vec![counters_on_triggered(1), crate::card::trigger::params::emit_node(crate::card::trigger::modes::Mechanic::Evolved)], TriggerCtx { card: Some(src), ..TriggerCtx::default() });
                        }
                    }
                    _ => {}
                }
            }
        }

        *tag.borrow_mut() = None;
        let mut miracle = None;
        match ev {
            // 惊惧化身进场就牺牲
            // 呼魂是别的效果给咒语的（瀚力无边灰儿）：进了场身上没有呼魂，照样牺牲；失去所有异能的才不牺牲
            Event::ZoneChanged { to, to_zone: Zone::Battlefield, .. }
                if self.obj(*to).ext.alt.map(AltCast::kind) == Some(AltCast::Evoke)
                    && (self.chars(*to).keywords.iter().any(|k| matches!(k, Keyword::Evoke(_))) || !self.chars(*to).abilities_removed) =>
            {
                let ctl = self.obj(*to).controller;
                push(*to, ctl, vec![kw(KwEffect::SacrificeSelf)], TriggerCtx { card: Some(*to), ..TriggerCtx::default() });
            }
            // 离场回头看：不死、坚忍、死后、闪击
            Event::ZoneChanged { from, from_zone: Zone::Battlefield, to_zone: Zone::Graveyard, .. } => {
                let from = *from;
                let c = self.chars(from).clone();
                let o = self.obj(from);
                let ctl = o.controller;
                if !c.abilities_removed && c.is(CardType::Creature) {
                    let count = |k: &CounterKind| o.counters.get(k).copied().unwrap_or(0);
                    for k in &c.keywords {
                        *tag.borrow_mut() = Some(k.clone());
                        match k {
                            Keyword::Undying if count(&CounterKind::P1P1) == 0 => {
                                push(from, ctl, vec![kw(KwEffect::ReturnWithCounter(CounterKind::P1P1))], TriggerCtx { card: Some(from), ..TriggerCtx::default() })
                            }
                            Keyword::Persist if count(&CounterKind::M1M1) == 0 => {
                                push(from, ctl, vec![kw(KwEffect::ReturnWithCounter(CounterKind::M1M1))], TriggerCtx { card: Some(from), ..TriggerCtx::default() })
                            }
                            Keyword::Afterlife(n) => push(
                                from,
                                ctl,
                                vec![node(Effect::Token { script: "wb_1_1_spirit_flying".into(), amount: Amount::Fixed(*n as i32), tapped: false })],
                                TriggerCtx::default(),
                            ),
                            _ => {}
                        }
                    }
                    *tag.borrow_mut() = None;
                    if o.ext.alt == Some(AltCast::Blitz) {
                        push(from, ctl, vec![node(Effect::Draw { amount: Amount::Fixed(1), who: you() })], TriggerCtx::default());
                    }
                }
            }
            // 冲锋回手、闪击牺牲、发掘放逐在 collect_end_triggers（ObjExt::end_due，一次性）
            Event::StepBegan { step: Step::Upkeep, active, .. } => {
                // 延缓：放逐区里带时间指示物的牌；复卷：上回合复卷放逐的牌
                // 双头巨人共用回合：队友的维持也是这一个（810.6）
                let team: Vec<PlayerId> = self.players.iter().map(|p| p.id).filter(|&p| self.same_team(p, *active)).collect();
                for owner in team {
                    for id in self.player(owner).exile.clone() {
                        let o = self.obj(id);
                        let time = o.counters.get(&CounterKind::Named("TIME".into())).copied().unwrap_or(0);
                        if o.ext.suspended && time > 0 && self.chars(id).keywords.iter().any(|k| matches!(k, Keyword::Suspend(..))) {
                            push(id, owner, vec![kw(KwEffect::SuspendTick)], TriggerCtx::default());
                        }
                        if o.ext.rebound {
                            self.obj_mut(id).ext.rebound = false;
                            push(id, owner, vec![kw(KwEffect::ReboundWindow)], TriggerCtx::default());
                        }
                    }
                }
            }
            // 最后一个时间指示物被移走（702.62a、702.63a）：延缓的牌可以免费施放，消逝的永久物牺牲。
            // 这是独立的触发，不管是维持那次移的还是别的效果移的（时间旅行、移去指示物的牌）：
            // 原来写在维持那次移除的结算里，别的效果移走最后一个时什么也不发生
            Event::CountersRemoved { card, kind, .. } if *kind == CounterKind::Named("TIME".into()) && !self.obj(*card).counters.contains_key(kind) => {
                let o = self.obj(*card);
                let ch = self.chars(*card);
                if o.zone == Zone::Exile && o.ext.suspended {
                    if let Some(k) = ch.keywords.iter().find(|k| matches!(k, Keyword::Suspend(..))) {
                        *tag.borrow_mut() = Some(k.clone());
                        push(*card, o.owner, vec![kw(KwEffect::SuspendCast)], TriggerCtx::default());
                    }
                } else if o.zone == Zone::Battlefield && !ch.abilities_removed {
                    if let Some(k) = ch.keywords.iter().find(|k| matches!(k, Keyword::Vanishing(_))) {
                        *tag.borrow_mut() = Some(k.clone());
                        push(*card, o.controller, vec![kw(KwEffect::SacrificeSelf)], TriggerCtx::default());
                    }
                }
            }
            Event::SpellCast { card, player, .. } => {
                let n = self.chars(*card).keywords.iter().filter(|k| **k == Keyword::Cascade).count();
                *tag.borrow_mut() = Some(Keyword::Cascade);
                for _ in 0..n {
                    push(*card, *player, vec![kw(KwEffect::Cascade)], TriggerCtx::default());
                }
            }
            // 疯狂：弃进放逐区的那张触发「可以用疯狂费用施放」（702.35a）
            Event::Discarded { player, card } if self.obj(*card).zone == Zone::Exile && self.chars(*card).keywords.iter().any(|k| matches!(k, Keyword::Madness(_))) => {
                push(*card, *player, vec![kw(KwEffect::MadnessWindow)], TriggerCtx { card: Some(*card), ..TriggerCtx::default() });
            }
            // 奇迹：本回合抓的第一张
            Event::Drew { player, card } if self.kw.draws.get(player).copied().unwrap_or(0) == 1 && self.chars(*card).keywords.iter().any(|k| matches!(k, Keyword::Miracle(_))) => {
                miracle = Some((*card, *player));
            }
            _ => {}
        }
        // 展示是「你可以」（702.94a）：先私下问，不展示就没有触发，别人什么也看不到；展示了才上堆叠（exec_kw_effect）
        if let Some((card, player)) = miracle {
            self.trx.deferred.push(crate::replacement::ask::Deferred {
                source: card,
                index: None,
                optional: false,
                controller: player,
                ability: Arc::new(Ability { slots: vec![], nodes: vec![kw(KwEffect::MiracleReveal)], modes: None }),
                ctx: TriggerCtx { card: Some(card), ..TriggerCtx::default() },
            });
        }
        // 回响只问「上个维持之后才归你操控」的那一个维持（702.30a）：触发那一下就清记号，
        // 触发被反击了下个维持也不再问（原来等结算才清，被反击后每个维持都再来）
        for id in echoed {
            self.obj_mut(id).ext.echo_pending = false;
        }
        found.extend(out);
        found.extend(extra);
        self.collect_long_tail_triggers(ev, sources, found);
    }

    /// 关键字这一块补的触发模式的匹配。匹配就返回每次触发的上下文。
    pub(crate) fn kw_trigger_matches(&self, mode: &TriggerMode, ev: &Event, src: ObjectId, you: PlayerId) -> Vec<TriggerCtx> {
        let vm = |v: &Option<ValidExpr>, id: ObjectId| v.as_ref().map_or(true, |v| self.card_matches(v, id, src, you));
        let pm = |v: &Option<ValidExpr>, p: PlayerId| v.as_ref().map_or(true, |v| self.player_matches_from(v, p, you, Some(src)));
        let tm = |v: &Option<ValidExpr>, t: Target| v.as_ref().map_or(true, |v| self.target_matches(v, t, src, you));
        let one = |c: TriggerCtx| vec![c];
        let target_player = |t: Target| match t {
            Target::Player(p) => Some(p),
            Target::Object(_) => None,
        };
        match (mode, ev) {
            (TriggerMode::DamageDoneOnce { source, target, combat }, Event::DamageBatch { hits }) => {
                let mut by_target: Vec<(Target, i32, ObjectId, Vec<Target>)> = Vec::new();
                for &(s, t, n, c) in hits {
                    if combat.is_some_and(|x| x != c) || !vm(source, s) || !tm(target, t) {
                        continue;
                    }
                    match by_target.iter_mut().find(|(x, _, _, _)| *x == t) {
                        Some(e) => {
                            e.1 += n;
                            if !e.3.contains(&Target::Object(s)) {
                                e.3.push(Target::Object(s));
                            }
                        }
                        None => by_target.push((t, n, s, vec![Target::Object(s)])),
                    }
                }
                // 这一批的全部来源记在 remembered 里（`TriggeredSources`、`TriggerObjectsSources$Amount` 要数）
                by_target
                    .into_iter()
                    .map(|(t, n, s, all)| TriggerCtx { card: Some(s), player: target_player(t), amount: n, target: Some(t), remembered: all, ..TriggerCtx::default() })
                    .collect()
            }
            (TriggerMode::DamageDealtOnce { source, target, combat }, Event::DamageBatch { hits }) => {
                let mut by_source: Vec<(ObjectId, i32, Target, Vec<Target>)> = Vec::new();
                for &(s, t, n, c) in hits {
                    if combat.is_some_and(|x| x != c) || !vm(source, s) || !tm(target, t) {
                        continue;
                    }
                    match by_source.iter_mut().find(|(x, _, _, _)| *x == s) {
                        Some(e) => {
                            e.1 += n;
                            if !e.3.contains(&t) {
                                e.3.push(t);
                            }
                        }
                        None => by_source.push((s, n, t, vec![t])),
                    }
                }
                by_source
                    .into_iter()
                    .map(|(s, n, t, all)| TriggerCtx {
                        card: Some(s),
                        player: target_player(t),
                        amount: n,
                        target: Some(t),
                        more: (all.len() > 1).then(|| Box::new(crate::state::CtxMore { targets: all, ..Default::default() })),
                        ..TriggerCtx::default()
                    })
                    .collect()
            }
            (TriggerMode::Taps { valid }, Event::Tapped { card }) if vm(valid, *card) => one(TriggerCtx { card: Some(*card), player: Some(self.obj(*card).controller), ..TriggerCtx::default() }),
            (TriggerMode::Untaps { valid }, Event::Untapped { card }) if vm(valid, *card) => one(TriggerCtx { card: Some(*card), ..TriggerCtx::default() }),
            (TriggerMode::BecomesTarget { valid, spell_only, by, source: kinds }, Event::BecameTarget { target, source, controller, serial, spell }) => {
                if (*spell_only && !spell) || !pm(by, *controller) || !tm(valid, *target) || kinds.as_ref().is_some_and(|k| !self.targeting_item_is(k, *serial, you, src)) {
                    return vec![];
                }
                let card = match target {
                    Target::Object(o) => Some(*o),
                    Target::Player(_) => None,
                };
                one(TriggerCtx { card, new_card: Some(*source), player: Some(*controller), stack_ref: *serial, target: Some(*target), ..TriggerCtx::default() })
            }
            (TriggerMode::ChangesZoneAll { origin, destination, valid }, Event::ZoneBatch { moves }) => {
                // 记下这批牌（`TriggerObjectsCards$…` 要数；离场的用离场前的对象）
                let hits: Vec<Target> = moves
                    .iter()
                    .filter_map(|(from, to, fz, tz)| {
                        let subject = if *fz == Zone::Battlefield { *from } else { *to };
                        (!crate::triggers::within_one_zone(*fz, *tz) && origin.as_ref().map_or(true, |z| z.contains(fz)) && destination.as_ref().map_or(true, |z| z.contains(tz)) && vm(valid, subject)).then_some(Target::Object(subject))
                    })
                    .collect();
                if hits.is_empty() {
                    vec![]
                } else {
                    one(TriggerCtx { amount: hits.len() as i32, remembered: hits, ..TriggerCtx::default() })
                }
            }
            // 施放＝这张牌从原区移上堆叠（601.2a），不发换区事件：自成一批（Muldrotha 从坟场施放，Teval「一张或数张牌离开你的坟场」）
            (TriggerMode::ChangesZoneAll { origin, destination, valid }, Event::SpellCast { card, .. }) => match self.cast_origin(*card) {
                Some(fz) if origin.as_ref().map_or(true, |z| z.contains(&fz)) && destination.as_ref().map_or(true, |z| z.contains(&Zone::Stack)) && vm(valid, *card) => {
                    one(TriggerCtx { amount: 1, remembered: vec![Target::Object(*card)], ..TriggerCtx::default() })
                }
                _ => vec![],
            },
            (TriggerMode::Sacrificed { valid, player }, Event::Sacrificed { card, player: p }) if vm(valid, *card) && pm(player, *p) => {
                // 献祭后它去的那个新对象（「把那张牌放进战场」认它）
                one(TriggerCtx { card: Some(*card), new_card: self.obj(*card).moved_to, player: Some(*p), ..TriggerCtx::default() })
            }
            // 循环时这张牌已作为费用弃进坟场：认坟场里的那个新对象（「当你循环此牌时」在坟场里触发）
            (TriggerMode::Cycled { valid, player }, Event::Cycled { player: p, card }) if vm(valid, self.obj(*card).moved_to.unwrap_or(*card)) && pm(player, *p) => {
                one(TriggerCtx { card: Some(self.obj(*card).moved_to.unwrap_or(*card)), player: Some(*p), ..TriggerCtx::default() })
            }
            (TriggerMode::AttackerBlockedByCreature { attacker, blocker }, Event::BlockersDeclared { blocks, .. }) => blocks
                .iter()
                .filter(|(b, a)| vm(attacker, *a) && vm(blocker, *b))
                .map(|(b, a)| TriggerCtx { card: Some(*a), new_card: Some(*b), attacker: Some(*a), blocker: Some(*b), ..TriggerCtx::default() })
                .collect(),
            (TriggerMode::AttackerUnblocked { valid }, Event::AttackersUnblocked { attackers }) => attackers
                .iter()
                .filter(|a| vm(valid, **a))
                .map(|a| TriggerCtx { card: Some(*a), attacker: Some(*a), player: self.defender_of(*a), ..TriggerCtx::default() })
                .collect(),
            (TriggerMode::TapsForMana { valid, activator }, Event::TappedForMana { card, player }) if vm(valid, *card) && pm(activator, *player) => {
                one(TriggerCtx { card: Some(*card), player: Some(*player), ..TriggerCtx::default() })
            }
            (TriggerMode::CounterAdded { valid, player, kind, each }, Event::CountersAdded { card, kind: k, amount }) => {
                if player.is_some() || kind.as_ref().is_some_and(|x| x != k) || !vm(valid, *card) {
                    return vec![];
                }
                let times = if *each { (*amount).max(0) as usize } else { 1 };
                (0..times).map(|_| TriggerCtx { card: Some(*card), amount: *amount, ..TriggerCtx::default() }).collect()
            }
            (TriggerMode::CounterAdded { valid, player, kind, each }, Event::PlayerCountersAdded { player: p, kind: k, amount }) => {
                if valid.is_some() || player.is_none() || !pm(player, *p) || kind.as_ref().is_some_and(|x| x != k) {
                    return vec![];
                }
                let times = if *each { (*amount).max(0) as usize } else { 1 };
                (0..times).map(|_| TriggerCtx { player: Some(*p), amount: *amount, ..TriggerCtx::default() }).collect()
            }
            (TriggerMode::AbilityCast { valid, activator }, Event::AbilityActivated { player, source }) if vm(valid, *source) && pm(activator, *player) => {
                // 数量记起动时付的生命（「付同样多的生命」）
                let life = self.cost_paid_of(crate::card::count::history::PaidWhat::Life, &TriggerCtx::default(), Some(*source));
                // 异能不是对象：记下它在堆叠上的编号，「复制该异能」「反击该异能」凭它找（冷漠的阿士诺、Rings of Brighthearth）。
                // 只记来源那张牌的话，复制时找不到堆叠上的那一条，问完「是否复制」什么也不发生
                let stack_ref = self.stack.iter().rev().find(|s| s.card.is_none() && s.source == *source).map_or(0, |s| s.ctx.serial);
                one(TriggerCtx { card: Some(*source), player: Some(*player), amount: life, stack_ref, ..TriggerCtx::default() })
            }
            (TriggerMode::LandPlayed { valid }, Event::LandPlayed { player, card }) if vm(valid, *card) => one(TriggerCtx { card: Some(*card), player: Some(*player), ..TriggerCtx::default() }),
            (TriggerMode::LifeLost { player }, Event::LifeChanged { player: p, delta, .. }) if *delta < 0 && pm(player, *p) => {
                one(TriggerCtx { player: Some(*p), amount: -*delta, ..TriggerCtx::default() })
            }
            (TriggerMode::Mutates { valid }, Event::Mutated { card }) if vm(valid, *card) => one(TriggerCtx { card: Some(*card), ..TriggerCtx::default() }),
            (TriggerMode::Exploited { valid, source }, Event::Exploited { card, source: s }) if vm(valid, *card) && vm(source, *s) => {
                one(TriggerCtx { card: Some(*card), new_card: Some(*s), ..TriggerCtx::default() })
            }
            (TriggerMode::DiscardedAll { player, valid }, Event::DiscardBatch { discards }) => {
                let mut out: Vec<TriggerCtx> = Vec::new();
                for &(p, c) in discards {
                    if !pm(player, p) || !vm(valid, c) {
                        continue;
                    }
                    let random = self.trx.random_discards.contains(&c);
                    // 弃掉的是哪几张（TriggeredCards）：「你可以从坟场放逐其中一张」（阴谋论者）找弃进坟场后的那张
                    let landed = Target::Object(if self.obj(c).zone == Zone::Gone { self.obj(c).moved_to.unwrap_or(c) } else { c });
                    match out.iter_mut().find(|x| x.player == Some(p)) {
                        Some(x) => {
                            x.amount += 1;
                            x.remembered.push(landed);
                            if random {
                                x.more_mut().random = true;
                            }
                        }
                        None => {
                            let mut x = TriggerCtx { player: Some(p), amount: 1, remembered: vec![landed], ..TriggerCtx::default() };
                            if random {
                                x.more_mut().random = true;
                            }
                            out.push(x);
                        }
                    }
                }
                out
            }
            _ => vec![],
        }
    }

    /// 把攒下的一批事件发出去。
    pub(crate) fn flush_batches(&mut self) {
        // 触发、替代这一块攒的（crate::triggers::params）
        self.trx_flush_batches();
        let batch = std::mem::take(&mut self.kw.batch);
        let batch_cause = self.kw.batch_cause.take();
        if batch.is_empty() {
            return;
        }
        let mut hits = Vec::new();
        let mut moves = Vec::new();
        let mut discards = Vec::new();
        for ev in batch {
            match ev {
                Event::Damage { source, target, amount, combat } => hits.push((source, target, amount, combat)),
                Event::ZoneChanged { from, to, from_zone, to_zone, .. } => moves.push((from, to, from_zone, to_zone)),
                Event::Discarded { player, card } => discards.push((player, card)),
                _ => {}
            }
        }
        if !hits.is_empty() {
            self.emit(Event::DamageBatch { hits });
        }
        if !moves.is_empty() {
            // 发「一批换区」时起因按这批换区发生那一刻的算（crate::triggers::cause）
            self.kw.batch_cause = batch_cause;
            self.emit(Event::ZoneBatch { moves });
            self.kw.batch_cause = None;
        }
        if !discards.is_empty() {
            self.emit(Event::DiscardBatch { discards });
            self.trx.random_discards.clear();
        }
    }

    /// 本回合的统计：失去的生命、受过伤害的牌手（抓牌数在 track_event 里先记）；回响要记「刚进场」；攒一批事件。
    fn note_turn_stats(&mut self, ev: &Event) {
        if matches!(ev, Event::Damage { .. } | Event::ZoneChanged { .. } | Event::Discarded { .. }) {
            if matches!(ev, Event::ZoneChanged { .. }) && self.kw.batch_cause.is_none() {
                self.kw.batch_cause = self.current_cause();
            }
            self.kw.batch.push(ev.clone());
        }
        match ev {
            Event::LifeChanged { player, delta, .. } if *delta < 0 => *self.kw.life_lost.entry(*player).or_insert(0) -= delta,
            Event::Damage { target: Target::Player(p), .. } => {
                if !self.kw.damaged_players.contains(p) {
                    self.kw.damaged_players.push(*p);
                }
            }
            Event::ZoneChanged { to, to_zone: Zone::Battlefield, .. } => {
                if self.chars(*to).keywords.iter().any(|k| matches!(k, Keyword::Echo(_))) {
                    self.obj_mut(*to).ext.echo_pending = true;
                }
            }
            // 换了操控者也算「归你操控」：新操控者的下个维持要付回响（702.30a）
            Event::ControlChanged { card, .. } => {
                if self.is_on_battlefield(*card) && self.chars(*card).keywords.iter().any(|k| matches!(k, Keyword::Echo(_))) {
                    self.obj_mut(*card).ext.echo_pending = true;
                }
            }
            _ => {}
        }
    }

    /// 进攻生物在攻击谁。
    pub(crate) fn defender_of(&self, attacker: ObjectId) -> Option<PlayerId> {
        self.combat.as_ref().and_then(|c| c.attackers.iter().find(|(a, _)| *a == attacker).map(|(_, d)| self.defending_player(*d)))
    }
}
