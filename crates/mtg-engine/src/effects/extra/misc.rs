//! 零碎的效果：反击后另去某区、移出战斗、各自造成伤害、跳过下一个步骤、重置至多几个、给别人加法术力、
//! 群体增益的持续时间；以及起动费用的减免（强化，Power-up）、坟场／手里的牌获得的关键字。

use crate::card::statics::Mod;
use crate::card::{Amount, Keyword, ManaProduce, ValidExpr, Who};
use crate::decision::{Action, Decision, EngineError, Opt, Purpose};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::mana::{Color, ManaCost, ManaPool};
use crate::resolve::NodeResult;
use crate::state::{Game, StackItem, Step, Target, Zone};

type Res = Result<NodeResult, EngineError>;

impl Game {
    pub(crate) fn tail_counter_to(&mut self, who: &Who, to: Zone, bottom: bool, item: &StackItem) -> Res {
        for id in self.who_objects(who, item) {
            if self.is_stack_ability(id) {
                self.counter_stack_ability(id);
                continue;
            }
            if let Some(pos) = self.stack.iter().position(|s| s.card == Some(id) && self.can_be_countered(id)) {
                if self.trx_replace_counter(id) {
                    continue;
                }
                self.note_spell_lki(id);
                self.stack.remove(pos);
                self.emit(Event::Countered { card: id });
                self.move_object(id, to, crate::pipeline::MoveOpts { bottom, ..Default::default() });
            } else if self.spell_uncounterable(id) {
                self.emit(Event::CounterFailed { card: id });
            }
        }
        Ok(NodeResult::Done)
    }

    pub(crate) fn tail_remove_from_combat(&mut self, who: &Who, unblock: bool, item: &StackItem) -> Res {
        let ids = self.who_objects(who, item);
        if let Some(c) = self.combat.as_mut() {
            let was_blocking: Vec<ObjectId> = c.blocks.iter().filter(|(b, _)| ids.contains(b)).map(|(_, a)| *a).collect();
            c.attackers.retain(|(a, _)| !ids.contains(a));
            c.blocks.retain(|(b, a)| !ids.contains(b) && !ids.contains(a));
            // 被阻挡过的仍算被阻挡（509.1h）；这里明说「只被它挡住的变成未被阻挡」
            if unblock {
                let still: Vec<ObjectId> = c.blocks.iter().map(|(_, a)| *a).collect();
                c.blocked.retain(|a| !was_blocking.contains(a) || still.contains(a));
            }
        }
        Ok(NodeResult::Done)
    }

    /// 每个伤害来源各自造成等于（按它自己算的）数量的伤害。
    pub(crate) fn tail_each_damage(&mut self, damagers: &Option<Who>, valid: &Option<ValidExpr>, to: &Who, amount: &Amount, mode: crate::card::effects::misc::EachDamageMode, item: &StackItem) -> Res {
        use crate::card::effects::misc::EachDamageMode;
        let mut srcs: Vec<ObjectId> = match damagers {
            Some(w) => self.who_objects(w, item),
            None => vec![],
        };
        if let Some(v) = valid {
            srcs.extend(self.matching_permanents(v, item));
        }
        if mode == EachDamageMode::EachOther {
            srcs.extend(self.who_objects(to, item));
        }
        srcs.retain(|&s| self.is_on_battlefield(s));
        // 数量都在造成伤害之前定下（同时造成）
        let plan: Vec<(ObjectId, Vec<Target>, i32)> = srcs
            .iter()
            .map(|&s| {
                let n = self.eval_amount(amount, s, item.controller, item.x, &item.ctx);
                let targets = match mode {
                    EachDamageMode::To => self.who(to, item),
                    EachDamageMode::Itself => vec![Target::Object(s)],
                    EachDamageMode::EachOther => srcs.iter().filter(|&&o| o != s).map(|&o| Target::Object(o)).collect(),
                };
                (s, targets, n)
            })
            .collect();
        for (s, targets, n) in plan {
            for t in targets {
                self.deal_damage(s, t, n, false);
            }
        }
        Ok(NodeResult::Done)
    }

    pub(crate) fn tail_skip_steps(&mut self, who: &Who, steps: &[Step], window: crate::card::effects::misc::SkipWindow, item: &StackItem) -> Res {
        let turn = self.turn;
        for player in self.who_players(who, item) {
            self.tail.skips.push(crate::effects::extra::SkipEntry { source: self.resolving_source(), player, steps: steps.to_vec(), window, turn, which: None });
        }
        Ok(NodeResult::Done)
    }

    /// 进入某步骤时：这位主动牌手登记了「跳过……」就跳过（「下一个」的用掉一次）。
    pub(crate) fn tail_take_skip(&mut self, step: Step, active: PlayerId) -> bool {
        use crate::card::effects::misc::SkipWindow;
        let turn = self.turn;
        // 过期的先扔掉：本回合的回合过了就作废，「他的下一个回合」过完就作废
        self.tail.skips.retain(|e| match e.window {
            SkipWindow::Next => true,
            SkipWindow::NextThisTurn | SkipWindow::ThisTurn => e.turn == turn,
            SkipWindow::TheirNextTurn => e.which.map_or(true, |w| w == turn),
        });
        for e in self.tail.skips.iter_mut() {
            if e.window == SkipWindow::TheirNextTurn && e.which.is_none() && e.player == active && turn > e.turn {
                e.which = Some(turn);
            }
        }
        let Some(i) = self.tail.skips.iter().position(|e| {
            e.player == active
                && e.steps.contains(&step)
                && match e.window {
                    SkipWindow::TheirNextTurn => e.which == Some(turn),
                    _ => true,
                }
        }) else {
            return false;
        };
        if matches!(self.tail.skips[i].window, SkipWindow::Next | SkipWindow::NextThisTurn) {
            let steps = &mut self.tail.skips[i].steps;
            steps.retain(|s| *s != step);
            if steps.is_empty() {
                self.tail.skips.remove(i);
            }
        }
        true
    }

    pub(crate) fn tail_untap_up_to(&mut self, valid: &ValidExpr, amount: &Amount, item: &StackItem, answer: Option<Action>) -> Res {
        let options: Vec<ObjectId> = self.matching_permanents(valid, item).into_iter().filter(|&id| self.obj(id).tapped).collect();
        let n = (self.amount(amount, item).max(0) as usize).min(options.len());
        let chosen = match answer {
            Some(Action::PickCards { cards }) if cards.len() <= n && cards.iter().all(|c| options.contains(c)) => cards,
            Some(a) => return Err(EngineError::Illegal(format!("要选重置哪几个，不能 {a:?}"))),
            None if n == 0 => vec![],
            None => return Ok(NodeResult::Need(Decision::PickCards { player: item.controller, source: Some(item.source), purpose: Purpose::ChooseCard, options, min: 0, max: n })),
        };
        for id in chosen {
            self.untap(id);
        }
        Ok(NodeResult::Done)
    }

    /// 给点名的牌手加法术力（颜色由拿到法术力的人选）。
    pub(crate) fn tail_mana_to(&mut self, produce: &ManaProduce, amount: &Amount, who: &Who, item: &StackItem, answer: Option<Action>) -> Res {
        let Some(p) = self.who(who, item).into_iter().find_map(|t| match t {
            Target::Player(p) => Some(p),
            Target::Object(o) => Some(self.obj(o).controller),
        }) else {
            return Ok(NodeResult::Done);
        };
        let n = self.amount(amount, item).max(0) as u32;
        // 「选过的颜色」按来源记住的颜色
        let chosen;
        let produce = if *produce == ManaProduce::Chosen {
            chosen = match self.memory(self.effect_host(item.source)).and_then(|m| m.chosen_colors.first().copied()) {
                Some(c) => ManaProduce::Color(c),
                None => return Ok(NodeResult::Done),
            };
            &chosen
        } else {
            produce
        };
        let color = match produce {
            ManaProduce::AnyCombo if n > 1 => return self.add_mana_combo(n, &Color::ALL, &[p], item.source, answer),
            ManaProduce::ComboOf(list) if n > 1 => return self.add_mana_combo(n, list, &[p], item.source, answer),
            ManaProduce::Color(c) => Some(*c),
            ManaProduce::Colorless | ManaProduce::Reflected(_) | ManaProduce::Chosen | ManaProduce::ChosenAny | ManaProduce::Circled | ManaProduce::NotedColors | ManaProduce::Noted | ManaProduce::Special(_) => None,
            // 效果加的法术力只会是这几种（几色或无色、各不相同的只出在法术力异能上，按有色给）
            ManaProduce::AnyColor | ManaProduce::AnyCombo | ManaProduce::OneOf(_) | ManaProduce::ComboOf(_) | ManaProduce::OneOfOrColorless(_) | ManaProduce::AnyDifferent(_) | ManaProduce::Identity => {
                let options: Vec<Color> = match produce {
                    ManaProduce::OneOf(list) | ManaProduce::ComboOf(list) | ManaProduce::OneOfOrColorless(list) => list.clone(),
                    // 指挥官颜色标识里的颜色
                    ManaProduce::Identity => self.color_identity(p),
                    _ => Color::ALL.to_vec(),
                };
                if options.is_empty() {
                    return Ok(NodeResult::Done);
                }
                match answer {
                    Some(Action::PickOptions { picks }) if picks.len() == 1 && picks[0] < options.len() => Some(options[picks[0]]),
                    Some(a) => return Err(EngineError::Illegal(format!("要选颜色，不能 {a:?}"))),
                    None if options.len() == 1 => Some(options[0]),
                    None => {
                        let opts = options.into_iter().map(Opt::Color).collect();
                        return Ok(NodeResult::Need(Decision::PickOptions { player: p, source: Some(item.source), purpose: Purpose::ManaColor, options: opts, min: 1, max: 1 }));
                    }
                }
            }
        };
        let i = color.map_or(ManaPool::COLORLESS, |c| c.index());
        self.add_mana(p, i, n, Some(item.source), crate::mana::ManaVia::Effect);
        self.emit(Event::ManaAdded { player: p, colors: 1 << i });
        Ok(NodeResult::Done)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn tail_pump_all(&mut self, valid: &ValidExpr, power: &Amount, toughness: &Amount, keywords: &[Keyword], duration: crate::card::duration::Duration, item: &StackItem) -> Res {
        let affected = self.matching_permanents(valid, item);
        if affected.is_empty() {
            return Ok(NodeResult::Done);
        }
        let Some(until) = self.until_for(duration, item) else { return Ok(NodeResult::Done) };
        let (p, t) = (self.amount(power, item), self.amount(toughness, item));
        let mut mods = Vec::new();
        if p != 0 {
            mods.push(Mod::AddPower(Amount::Fixed(p)));
        }
        if t != 0 {
            mods.push(Mod::AddToughness(Amount::Fixed(t)));
        }
        mods.extend(keywords.iter().cloned().map(Mod::AddKeyword));
        self.add_timed(affected, mods, until);
        Ok(NodeResult::Done)
    }

    /// 逐类牺牲：每位牌手每类各选一个（选过的不能再算别的类），选完一起牺牲。
    pub(crate) fn tail_sac_each(&mut self, valids: &[ValidExpr], who: &Who, item: &StackItem, answer: Option<Action>) -> Res {
        let players = self.who_players(who, item);
        let n = valids.len().max(1);
        if self.progress == 0 && answer.is_none() {
            self.tail.revealed = Some(vec![]);
        }
        let mut answer = answer;
        while self.progress < players.len() * n {
            let p = players[self.progress / n];
            let v = &valids[self.progress % n];
            let taken = self.tail.revealed.clone().unwrap_or_default();
            let options: Vec<ObjectId> = self.permanents_of(p).into_iter().filter(|&id| !taken.contains(&id) && self.card_matches(v, id, item.source, item.controller)).collect();
            let pick = match answer.take() {
                Some(Action::PickCards { cards }) if cards.len() == 1 && options.contains(&cards[0]) => Some(cards[0]),
                Some(a) => return Err(EngineError::Illegal(format!("要选牺牲哪一个，不能 {a:?}"))),
                None if options.is_empty() => None,
                None if options.len() == 1 => Some(options[0]),
                None => return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(item.source), purpose: Purpose::Sacrifice, options, min: 1, max: 1 })),
            };
            let mut taken = taken;
            taken.extend(pick);
            self.progress += 1;
            if self.progress % n == 0 {
                for id in taken {
                    self.sacrifice(id);
                }
                self.tail.revealed = Some(vec![]);
            } else {
                self.tail.revealed = Some(taken);
            }
        }
        self.tail.revealed = None;
        Ok(NodeResult::Done)
    }

    /// 正在问「选哪一堆」时的两堆（第一堆、第二堆）；别的问题返回 None。面朝下的牌照 `knows` 自己藏。
    pub fn pile_question(&self) -> Option<&[Vec<ObjectId>; 2]> {
        match self.pending_raw() {
            Decision::PickOptions { purpose: Purpose::ChoosePile, .. } => self.tail.pile_question.as_ref(),
            _ => None,
        }
    }

    /// 正在问「横置还是重置」时问的是哪个永久物；别的问题、或一次问一整批（TapOrUntapAll）时为 None。
    pub fn tap_or_untap_subject(&self) -> Option<ObjectId> {
        match self.pending_raw() {
            Decision::PickOptions { purpose: Purpose::TapOrUntap, .. } => self.tail.tap_subject.filter(|&o| self.is_on_battlefield(o)),
            _ => None,
        }
    }

    /// 正在问「放到哪里」时问的是哪几张牌；别的问题、或问的就是来源自己时为空。看不看得到照 `knows` 自己藏。
    pub fn destination_subjects(&self) -> &[ObjectId] {
        match self.pending_raw() {
            Decision::PickOptions { purpose: Purpose::ChooseDestination, .. } => &self.tail.dest_subjects,
            _ => &[],
        }
    }

    /// 正在问「检视后你可以展示」时，看过的是哪几张；别的问题为空。看不看得到照 `knows` 自己藏。
    pub fn peek_subjects(&self) -> &[ObjectId] {
        match self.pending_raw() {
            Decision::PickOptions { purpose: Purpose::Optional, .. } => &self.tail.peek_subjects,
            _ => &[],
        }
    }

    /// 正在问「你可以把它放到……」（可选的已知对象换区：腐败协定「可以将该牌置于你手上」）时，要动的是哪几张、去哪个区，
    /// 以及不要的话是不是接着再来一轮（后面紧跟「重复此流程」）。别的问题返回 None。看不看得到照 `knows` 自己藏。
    pub fn optional_move(&self) -> Option<(Vec<ObjectId>, Zone, bool)> {
        let Decision::PickOptions { purpose: Purpose::Optional, source: Some(src), .. } = self.pending_raw() else { return None };
        let r = self.resolving.as_ref().filter(|r| r.item.source == src)?;
        let nodes = &r.item.ability.as_ref()?.nodes;
        let node = nodes.get(r.next)?;
        // 问的是这一节（节点上的「你可以」），或整条异能就这一节（异能上的「你可以」）
        let asking = (node.optional && !self.node_confirmed) || (r.item.optional && !r.optional_answered && nodes.len() == 1);
        let crate::card::Effect::Move { who, to, .. } = &node.effect else { return None };
        if !asking {
            return None;
        }
        let cards: Vec<ObjectId> = self.who_objects(who, &r.item).into_iter().filter(|&o| o != src).collect();
        if cards.is_empty() {
            return None;
        }
        // 这一轮的身体后面接着「再来一轮」（不用再问要不要）：不拿就是接着下一轮
        let repeat = nodes[r.next + 1..].iter().any(|n| matches!(&n.effect, crate::card::Effect::Flow(f) if matches!(**f, crate::card::effects::flow::FlowEffect::RepeatAgain { optional: false, .. })));
        Some((cards, *to, repeat))
    }

    /// 正在问「分两堆」时两堆的朝向（同 PilesSpec::face_down）：`Some(false)`＝分出来的第一堆面朝下、剩下的面朝上，
    /// `Some(true)`＝两堆都面朝下，`None`＝都面朝上。别的问题返回 None。
    pub fn separate_faces(&self) -> Option<Option<bool>> {
        match self.pending_raw() {
            Decision::PickCards { purpose: Purpose::SeparatePiles, source: Some(src), .. } => self.tail.separate_faces.filter(|(s, _, _)| *s == src).map(|(_, f, _)| f),
            _ => None,
        }
    }

    /// 正在问「分两堆」时由谁来选堆（分堆的人据此决定是摊平两堆还是随意分）。别的问题返回 None。
    pub fn separate_chooser(&self) -> Option<PlayerId> {
        match self.pending_raw() {
            Decision::PickCards { purpose: Purpose::SeparatePiles, source: Some(src), .. } => self.tail.separate_faces.filter(|(s, _, _)| *s == src).map(|(_, _, c)| c),
            _ => None,
        }
    }

    /// 分成两堆：分堆的人挑出第一堆，选堆的人选一堆，两堆各自做后面的事（记住的暂时换成那一堆）。
    pub(crate) fn tail_two_piles(&mut self, s: &crate::card::effects::misc::PilesSpec, item: &StackItem, answer: Option<Action>) -> Res {
        use crate::card::effects::misc::{tail, TailEffect};
        let Some(p) = self.who(&s.who, item).into_iter().find_map(|t| match t {
            Target::Player(p) => Some(p),
            Target::Object(o) => Some(self.obj(o).controller),
        }) else {
            return Ok(NodeResult::Done);
        };
        // 「一位对手来分堆／来选」：多人局由你挑定是哪位对手
        let separator = match &s.separator {
            Some(w) => self.one_player(w, item).unwrap_or(item.controller),
            None => item.controller,
        };
        let chooser = match &s.chooser {
            Some(w) => self.one_player(w, item).unwrap_or(p),
            None => p,
        };
        let mut pool: Vec<ObjectId> = match (&s.cards, s.zone) {
            (Some(w), _) => self.who_objects(w, item),
            (None, Some(z)) => match z {
                Zone::Hand => self.player(p).hand.clone(),
                Zone::Graveyard => self.player(p).graveyard.clone(),
                Zone::Library => match s.top {
                    Some(n) => self.player(p).library.iter().rev().take(n as usize).copied().collect(),
                    None => self.player(p).library.clone(),
                },
                Zone::Exile => self.player(p).exile.clone(),
                _ => self.permanents_of(p),
            },
            (None, None) => vec![],
        };
        pool.retain(|&c| self.obj(c).zone != Zone::Gone && self.card_matches(&s.valid, c, item.source, item.controller));
        if self.progress == 0 && answer.is_none() {
            self.tail.revealed = None;
        }
        let mut answer = answer;
        // 两堆已经点名好了（先前分别放逐成两堆的）
        if let Some((a, b)) = &s.piles {
            if self.progress == 0 {
                let keep = |g: &Game, v: Vec<ObjectId>| v.into_iter().filter(|&c| g.obj(c).zone != Zone::Gone).collect::<Vec<_>>();
                let (x, y) = (keep(self, self.who_objects(a, item)), keep(self, self.who_objects(b, item)));
                pool = x.iter().chain(y.iter()).copied().collect();
                self.tail.revealed = Some(x);
                self.progress = 1;
            } else {
                let x = self.tail.revealed.clone().unwrap_or_default();
                pool = x.into_iter().chain(self.who_objects(b, item).into_iter().filter(|&c| self.obj(c).zone != Zone::Gone)).collect();
            }
        }
        if self.progress == 0 {
            if pool.is_empty() {
                return Ok(NodeResult::Done);
            }
            let pile1 = match answer.take() {
                Some(Action::PickCards { cards }) if cards.iter().all(|c| pool.contains(c)) => cards,
                Some(a) => return Err(EngineError::Illegal(format!("要分堆，不能 {a:?}"))),
                None => {
                    // 面朝下分堆：只有分堆的人看；不然亮给所有人
                    if s.face_down.is_some() {
                        self.note_seen(separator, &pool);
                    } else {
                        self.emit(Event::Revealed { player: p, cards: pool.clone() });
                    }
                    let n = pool.len();
                    self.tail.separate_faces = Some((item.source, s.face_down, chooser));
                    return Ok(NodeResult::Need(Decision::PickCards { player: separator, source: Some(item.source), purpose: Purpose::SeparatePiles, options: pool, min: 0, max: n }));
                }
            };
            self.tail.separate_faces = None;
            // 一堆面朝下一堆面朝上：分出来的那堆面朝下，剩下的亮出
            if s.face_down == Some(false) {
                let up: Vec<ObjectId> = pool.iter().copied().filter(|c| !pile1.contains(c)).collect();
                if !up.is_empty() {
                    self.emit(Event::Revealed { player: p, cards: up });
                }
            }
            self.tail.revealed = Some(pile1);
            self.progress = 1;
        }
        let pile1 = self.tail.revealed.clone().unwrap_or_default();
        let pile2: Vec<ObjectId> = pool.iter().copied().filter(|c| !pile1.contains(c)).collect();
        let first_chosen = match answer.take() {
            _ if s.left_right => true,
            Some(Action::PickOptions { picks }) if picks.len() == 1 => picks[0] == 0,
            Some(a) => return Err(EngineError::Illegal(format!("要选一堆，不能 {a:?}"))),
            None => {
                self.tail.pile_question = Some([pile1, pile2]);
                return Ok(NodeResult::Need(Decision::PickOptions { player: chooser, source: Some(item.source), purpose: Purpose::ChoosePile, options: vec![Opt::Mode(0), Opt::Mode(1)], min: 1, max: 1 }));
            }
        };
        self.tail.pile_question = None;
        self.tail.revealed = None;
        let (chosen, unchosen) = if first_chosen { (pile1, pile2) } else { (pile2, pile1) };
        let objs = |v: &[ObjectId]| v.iter().map(|&o| Target::Object(o)).collect::<Vec<_>>();
        let before = self.memory(item.source).map(|m| m.remembered.clone()).unwrap_or_default();
        let set = |ts: Vec<Target>| crate::card::ability::Node { effect: tail(TailEffect::SetRemembered(ts)), condition: None, optional: false };
        let mut nodes = vec![set(objs(&chosen))];
        nodes.extend(s.chosen.iter().cloned());
        nodes.push(set(objs(&unchosen)));
        nodes.extend(s.unchosen.iter().cloned());
        nodes.push(set(if s.remember_chosen { objs(&chosen) } else { before }));
        self.splice(item, nodes);
        Ok(NodeResult::Done)
    }

    /// 反射法术力落成具体的产出；一种都产不了就没有这条异能（106.7）。
    /// 一个永久物能产哪几种法术力：(颜色, 能不能产无色)。看它的法术力异能，不再往下看反射的（免得互相反射转圈）。
    pub(crate) fn producible_types(&self, o: ObjectId) -> (Vec<Color>, bool) {
        let mut colors: Vec<Color> = Vec::new();
        let mut colorless = false;
        let c = self.chars(o);
        let mut abilities: Vec<ManaProduce> = c.types.subtypes.iter().filter_map(|s| Color::of_basic_land_type(s)).map(ManaProduce::Color).collect();
        if !c.abilities_removed {
            abilities.extend(self.obj(o).def.mana_abilities.iter().map(|a| a.produce.clone()));
        }
        for p in abilities {
            match p {
                ManaProduce::Color(col) => colors.push(col),
                ManaProduce::Colorless => colorless = true,
                ManaProduce::AnyColor | ManaProduce::AnyCombo => colors.extend(Color::ALL),
                ManaProduce::OneOf(list) | ManaProduce::ComboOf(list) => colors.extend(list),
                ManaProduce::OneOfOrColorless(list) => {
                    colors.extend(list);
                    colorless = true;
                }
                ManaProduce::AnyDifferent(_) => colors.extend(Color::ALL),
                ManaProduce::Identity => colors.extend(self.color_identity(self.obj(o).controller)),
                ManaProduce::Reflected(_) | ManaProduce::Chosen | ManaProduce::ChosenAny | ManaProduce::Circled | ManaProduce::NotedColors | ManaProduce::Noted | ManaProduce::Special(_) => {}
            }
        }
        (colors, colorless)
    }

    pub(crate) fn tail_resolve_mana(&self, id: ObjectId, mut m: crate::card::ManaAbility) -> Option<crate::card::ManaAbility> {
        let ManaProduce::Reflected(r) = &m.produce else { return Some(m) };
        let ctl = self.obj(id).controller;
        let mut colors: Vec<Color> = Vec::new();
        let mut colorless = false;
        let pool: Vec<ObjectId> = if r.paid {
            // 付费挑的那张：先按费用里能挑的候选合起来列颜色，起动时只让挑能产所选颜色的（crate::casting::actions）
            m.ext.reflect_paid = true;
            m.cost.parts.iter().filter_map(crate::casting::costs::pick_spec).flat_map(|s| self.pick_candidates(ctl, id, &s)).collect()
        } else if r.zones.is_empty() {
            self.battlefield.clone()
        } else {
            self.objects.iter().filter(|o| r.zones.contains(&o.zone)).map(|o| o.id).collect()
        };
        for o in pool {
            if !self.card_matches(&r.valid, o, id, ctl) {
                continue;
            }
            if r.colors_of {
                colors.extend(self.chars(o).colors.iter().copied());
                continue;
            }
            let (cols, c) = self.producible_types(o);
            colors.extend(cols);
            colorless |= c;
        }
        colors.sort_by_key(|c| c.index());
        colors.dedup();
        m.produce = match (colors.len(), colorless && r.by_type) {
            (0, false) => return None,
            (0, true) => ManaProduce::Colorless,
            (1, false) => ManaProduce::Color(colors[0]),
            (_, false) => ManaProduce::OneOf(colors),
            // 能产无色又能产有色：几色或无色选一
            (_, true) => ManaProduce::OneOfOrColorless(colors),
        };
        Some(m)
    }

    /// 起动费用的减免：强化（Power-up），本回合刚进场的，费用减去它的法术力费用。
    pub(crate) fn tail_activation_mana(&self, source: ObjectId, act: &crate::card::Activated, targets: &[Vec<crate::state::Target>], mana: ManaCost) -> ManaCost {
        // 异能自带的减费（ReduceCost$，card::fxp）
        let mana = self.fxp_activation_mana(source, act, targets, mana);
        let Some(r) = crate::card::activated::limits::restriction_of(&act.ability) else { return mana };
        if !r.power_up || !self.is_on_battlefield(source) || self.obj(source).controlled_since != self.turn {
            return mana;
        }
        let own = &self.obj(source).card.mana_cost;
        let mut m = mana;
        let mut extra = own.generic;
        for i in 0..5 {
            let cut = m.colored[i].min(own.colored[i]);
            m.colored[i] -= cut;
            // 多出来的有色部分只能减通用费用
            extra += own.colored[i] - cut;
        }
        m.reduce_generic(extra + own.colorless)
    }

    /// 坟场、手里的牌获得的关键字（「你坟场里的瞬间与法术有返照」）：每次重算这些牌的特征值。
    pub(crate) fn tail_zone_chars(&mut self) {
        use crate::card::effects::misc::TailStatic;
        let grants: Vec<(ObjectId, Vec<Zone>, ValidExpr, Vec<Keyword>)> = self
            .active_statics()
            .into_iter()
            .filter_map(|(s, st)| match st {
                crate::card::StaticDef::Tail(t) => match *t {
                    TailStatic::ZoneKeywords { zones, cards, keywords } => Some((s, zones, cards, keywords)),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        let before = std::mem::take(&mut self.tail.zone_granted);
        if grants.is_empty() && before.is_empty() {
            return;
        }
        let mut now: Vec<(ObjectId, Vec<Keyword>)> = Vec::new();
        for (s, zones, cards, keywords) in &grants {
            let ctl = self.obj(*s).controller;
            for p in &self.players {
                for &z in zones {
                    let list = match z {
                        Zone::Graveyard => &p.graveyard,
                        Zone::Hand => &p.hand,
                        Zone::Exile => &p.exile,
                        _ => continue,
                    };
                    for &c in list {
                        if self.card_matches(cards, c, *s, ctl) {
                            match now.iter_mut().find(|(o, _)| *o == c) {
                                Some(e) => e.1.extend(keywords.iter().cloned()),
                                None => now.push((c, keywords.clone())),
                            }
                        }
                    }
                }
            }
        }
        // 不再获得的恢复印刷值
        for o in before {
            if !now.iter().any(|(c, _)| *c == o) && self.obj(o).zone != Zone::Gone {
                self.chars[o.index()] = std::sync::Arc::new(crate::statics::layers::Characteristics::printed(&self.obj(o).def));
            }
        }
        for (c, kws) in now {
            let mut ch = crate::statics::layers::Characteristics::printed(&self.obj(c).def);
            for k in kws {
                if !ch.keywords.contains(&k) {
                    ch.keywords.push(k);
                }
            }
            self.chars[c.index()] = std::sync::Arc::new(ch);
            self.tail.zone_granted.push(c);
        }
    }
}
