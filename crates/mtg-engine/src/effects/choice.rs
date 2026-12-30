//! 结算中的选择：选牌、选类别、选颜色、选牌手、选数、选来源、说牌名、横置或重置。选好的记到来源名下。

use crate::card::effects::flow::{FlowEffect, Store, TypeKind};
use crate::card::CardType;
use crate::decision::{Action, Decision, EngineError, Opt, Purpose};
use crate::ids::{ObjectId, PlayerId};
use crate::mana::Color;
use crate::resolve::NodeResult;
use crate::state::{Game, StackItem, Target, Zone};

use crate::effects::Res;

const CARD_TYPES: [CardType; 8] = [CardType::Artifact, CardType::Battle, CardType::Creature, CardType::Enchantment, CardType::Instant, CardType::Land, CardType::Planeswalker, CardType::Sorcery];
const BASIC_LAND_TYPES: [&str; 5] = ["Plains", "Island", "Swamp", "Mountain", "Forest"];
const LAND_TYPES: [&str; 17] = ["Plains", "Island", "Swamp", "Mountain", "Forest", "Cave", "Desert", "Gate", "Lair", "Locus", "Mine", "Planet", "Power-Plant", "Sphere", "Tower", "Town", "Urza's"];

pub(crate) fn creature_types() -> Vec<&'static str> {
    let official = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/data/creature_types.txt")).lines().map(str::trim).filter(|l| !l.is_empty());
    official.chain(crate::card::diy_types::creature_types()).collect()
}

fn planeswalker_types() -> Vec<&'static str> {
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/data/planeswalker_types.txt")).lines().map(str::trim).filter(|l| !l.is_empty()).collect()
}

impl Game {
    /// 选类别的候选再按来源收窄：某人套牌里有的生物类别、几张牌共有的牌类别、某人牌库里最多的生物类别、没记下过的。
    fn narrow_types(&self, m: &crate::card::effects::flow::TypeMore, names: &mut Vec<String>, item: &StackItem) {
        let has = |id: ObjectId, n: &str| crate::filter::valid::has_subtype(self.chars(id), n);
        if let Some(w) = &m.in_deck_of {
            // 套牌＝他拥有的所有牌（各区）
            let owners = self.who_players(w, item);
            let cards: Vec<ObjectId> = self.objects.iter().filter(|o| !o.token && owners.contains(&o.owner) && o.zone != Zone::Gone).map(|o| o.id).filter(|&id| self.chars(id).is(CardType::Creature)).collect();
            names.retain(|n| cards.iter().any(|&c| has(c, n)));
        }
        if let Some(w) = &m.shared_by {
            let objs = self.who_objects(w, item);
            names.retain(|n| !objs.is_empty() && crate::memory::type_named(n).is_some_and(|t| objs.iter().all(|&o| self.chars(o).is(t))));
        }
        if let Some(w) = &m.types_of {
            let objs = self.who_objects(w, item);
            names.retain(|n| objs.iter().any(|&o| has(o, n)));
            // 「记下一个还没记下的类别」
            if m.note {
                let noted: Vec<String> = self.memory(item.source).map(|mm| mm.stored.keys().filter_map(|k| k.strip_prefix(crate::card::effects::flow::NOTED_TYPE)).map(String::from).collect()).unwrap_or_default();
                names.retain(|n| !noted.contains(n));
            }
        }
        if let Some(w) = &m.most_in_library_of {
            let lib: Vec<ObjectId> = self.who_players(w, item).into_iter().flat_map(|p| self.player(p).library.clone()).collect();
            let count = |n: &str| lib.iter().filter(|&&c| has(c, n)).count();
            let best = names.iter().map(|n| count(n)).max().unwrap_or(0);
            // 并列最多的由选的人挑；牌库里一个生物都没有就没有可选的
            names.retain(|n| best > 0 && count(n) == best);
        }
        if m.not_noted {
            let noted: Vec<String> = self.memory(item.source).map(|mm| mm.stored.keys().filter_map(|k| k.strip_prefix(crate::card::effects::flow::NOTED_TYPE)).map(String::from).collect()).unwrap_or_default();
            names.retain(|n| !noted.contains(n));
        }
    }

    /// 生物类别候选按选的人套牌里出现的张数从多到少排（并列保持字母序），常用的排在最前面（照 Forge sortCreatureTypes）。
    /// 变形者这类「所有生物类别」的牌不计，不然每个类别都 +1。
    fn sort_by_deck_prevalence(&self, p: PlayerId, names: &mut [String]) {
        let mut counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        for o in self.objects.iter().filter(|o| !o.token && o.owner == p && o.zone != Zone::Gone && o.moved_to.is_none()) {
            let c = self.chars(o.id);
            if c.has(&crate::card::Keyword::Changeling) {
                continue;
            }
            for s in &c.types.subtypes {
                *counts.entry(s.as_str()).or_default() += 1;
            }
        }
        names.sort_by_key(|n| std::cmp::Reverse(counts.get(n.as_str()).copied().unwrap_or(0)));
    }
}

fn card_type_name(t: CardType) -> &'static str {
    match t {
        CardType::Artifact => "Artifact",
        CardType::Battle => "Battle",
        CardType::Creature => "Creature",
        CardType::Enchantment => "Enchantment",
        CardType::Instant => "Instant",
        CardType::Kindred => "Kindred",
        CardType::Land => "Land",
        CardType::Planeswalker => "Planeswalker",
        CardType::Sorcery => "Sorcery",
    }
}

/// 从回答里取选项下标（形状已由 check_answer 查过）。
fn picks(answer: Option<Action>) -> Result<Option<Vec<usize>>, EngineError> {
    match answer {
        None => Ok(None),
        Some(Action::PickOptions { picks }) => Ok(Some(picks)),
        Some(a) => Err(EngineError::Illegal(format!("要选选项，不能 {a:?}"))),
    }
}

impl Game {
    /// 随机挑 n 个（确定性：用局面里的随机数）。
    fn random_pick<T: Clone>(&mut self, mut v: Vec<T>, n: usize) -> Vec<T> {
        self.rng.shuffle(&mut v);
        v.truncate(n);
        v
    }

    pub(crate) fn exec_choice(&mut self, f: &FlowEffect, item: &StackItem, answer: Option<Action>) -> Res {
        let src = item.source;
        let you = item.controller;
        match f {
            FlowEffect::ChooseCard(spec) => {
                let players = self.who_players(&spec.chooser, item);
                // 从某人开始依次选（effects::flow3）
                let players = self.flow3_start_players(spec.start, players, item);
                let mut answer = answer;
                // 每位牌手各选一次（ControlAndNot：自己操控的、别人操控的各一次）；选中的汇总成「选过的牌」
                let steps = if spec.limits.control_and_not { 2 } else { 1 };
                while self.progress < players.len() * steps {
                    let p = players[self.progress / steps];
                    let mut pool: Vec<ObjectId> = match &spec.defined {
                        Some(w) => self.who_objects(w, item),
                        None => {
                            let mut cs = self.cards_in_zones(&spec.zones);
                            // 游戏外（MakeCard Zone$ None 召现的牌，Maelstrom Archangel Avatar）
                            if spec.zones.contains(&Zone::Gone) {
                                cs.extend(self.objects.iter().filter(|o| o.zone == Zone::Gone && o.moved_to.is_none()).map(|o| o.id));
                            }
                            // 「进场时选一个生物」：正在进场的它自己还不在战场上，不能选（614.12）
                            cs.retain(|c| !self.tail.entering_now.contains(c) && !self.tail.entry_peers.contains(c));
                            cs
                        }
                    };
                    if let Some(v) = &spec.valid {
                        pool.retain(|&id| self.card_matches(v, id, src, you));
                    }
                    if spec.limits.include_stack {
                        let spells: Vec<ObjectId> = self.cards_in_zones(&[Zone::Stack]).into_iter().filter(|c| !pool.contains(c)).collect();
                        pool.extend(spells);
                    }
                    if steps == 2 {
                        let own = self.progress % 2 == 0;
                        pool.retain(|&id| (self.obj(id).controller == p) == own);
                    }
                    if spec.controlled_by_chooser {
                        pool.retain(|&id| self.obj(id).controller == p);
                    }
                    if let Some(side) = spec.neighbor {
                        let n = self.neighbor_of(p, side);
                        pool.retain(|&id| self.obj(id).controller == n);
                    }
                    if spec.target_controls {
                        pool.retain(|&id| players.contains(&self.obj(id).controller));
                    }
                    // 「选任意数量、总力量不超过 N 的自己操控的生物」（斩杀猛兽、宿命对抗）：照 Forge 一个一个选，
                    // 每次只摆还放得下的，选好一个再问，不选就结束；已选的暂存在 flow3.scratch
                    if let (Some(t), false) = (&spec.limits.total_power, spec.random) {
                        pool.retain(|&id| self.obj(id).controller == p && self.is_creature(id));
                        let cap = self.amount(t, item);
                        loop {
                            let chosen = self.flow3.scratch.clone();
                            let pw = |g: &Game, c: ObjectId| g.chars(c).power.unwrap_or(0);
                            let used: i32 = chosen.iter().map(|&c| pw(self, c)).sum();
                            // 力量为负的还能把总数往下拉，也算进余量
                            let neg: i32 = pool.iter().filter(|c| !chosen.contains(c)).map(|&c| pw(self, c).min(0)).sum();
                            let options: Vec<ObjectId> = pool.iter().copied().filter(|c| !chosen.contains(c) && used + pw(self, *c) + neg - pw(self, *c).min(0) <= cap).collect();
                            if options.is_empty() {
                                break;
                            }
                            match answer.take() {
                                None => return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(src), purpose: Purpose::ChooseCard, options, min: 0, max: 1 })),
                                Some(Action::PickCards { cards }) if cards.is_empty() => break,
                                Some(Action::PickCards { cards }) if cards.len() == 1 && options.contains(&cards[0]) => self.flow3.scratch.push(cards[0]),
                                Some(a) => return Err(EngineError::Illegal(format!("要选一个放得下的生物，不能 {a:?}"))),
                            }
                        }
                        let chosen = std::mem::take(&mut self.flow3.scratch);
                        if self.progress == 0 && spec.store == Store::Chosen {
                            self.memory_mut(src).chosen_cards.clear();
                        }
                        self.store_objects(src, spec.store, &chosen);
                        self.progress += 1;
                        continue;
                    }
                    let n = if spec.limits.random_amount { self.rng.below(pool.len() as u64 + 1) as usize } else { (self.amount(&spec.amount, item).max(0) as usize).min(pool.len()) };
                    let min = if spec.mandatory { spec.min.as_ref().map_or(n, |m| self.amount(m, item).max(0) as usize).min(n) } else { 0 };
                    let chosen: Vec<ObjectId> = if n == 0 {
                        vec![]
                    } else if spec.random {
                        self.random_pick(pool, n)
                    } else if min == n && n == pool.len() {
                        pool
                    } else {
                        match answer.take() {
                            Some(Action::PickCards { cards }) => {
                                // 选的几张之间的约束（effects::flow3）
                                if !self.flow3_choose_limits_ok(&spec.limits, &cards, item) {
                                    return Err(EngineError::Illegal("选的牌不合约束".into()));
                                }
                                cards
                            }
                            Some(a) => return Err(EngineError::Illegal(format!("要选牌，不能 {a:?}"))),
                            None => return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(src), purpose: Purpose::ChooseCard, options: pool, min, max: n })),
                        }
                    };
                    // ChooseCard 总是把本次选出的牌记进 chosen_cards（供后续 Defined$ ChosenCard 使用），
                    // RememberChosen / ImprintChosen / ForgetChosen 是附加存储动作，不能取代 chosen_cards（赃物拍卖等）。
                    if self.progress == 0 {
                        self.memory_mut(src).chosen_cards.clear();
                    }
                    if spec.store != Store::Chosen {
                        self.memory_mut(src).chosen_cards.extend(chosen.iter().copied());
                    }
                    // 各人选的各记一份（ChosenMap$：之后按牌手取他自己选的那几张，顺序就是他选的顺序）
                    if spec.limits.map {
                        if self.progress == 0 {
                            self.memory_mut(src).chosen_map.clear();
                        }
                        self.memory_mut(src).chosen_map.insert(p, chosen.clone());
                    }
                    self.store_objects(src, spec.store, &chosen);
                    self.progress += 1;
                }
            }
            FlowEffect::ChooseType { chooser, kind, valid, invalid, random, second, more } => {
                let Some(p) = self.one_player(chooser, item) else { return Ok(NodeResult::Done) };
                let mut names: Vec<String> = match kind {
                    TypeKind::Creature => creature_types().into_iter().map(String::from).collect(),
                    TypeKind::Card => CARD_TYPES.iter().map(|t| card_type_name(*t).to_string()).collect(),
                    TypeKind::BasicLand => BASIC_LAND_TYPES.iter().map(|s| s.to_string()).collect(),
                    TypeKind::Land => LAND_TYPES.iter().map(|s| s.to_string()).collect(),
                    TypeKind::Planeswalker => planeswalker_types().into_iter().map(String::from).collect(),
                    TypeKind::NonbasicLand => LAND_TYPES.iter().filter(|t| !BASIC_LAND_TYPES.contains(t)).map(|s| s.to_string()).collect(),
                    TypeKind::Letter => ('A'..='Z').map(|c| c.to_string()).collect(),
                };
                if !valid.is_empty() {
                    names.retain(|n| valid.contains(n));
                }
                names.retain(|n| !invalid.contains(n));
                if let Some(m) = more {
                    self.narrow_types(m, &mut names, item);
                }
                if names.is_empty() {
                    return Ok(NodeResult::Done);
                }
                if *kind == TypeKind::Creature && !*random {
                    self.sort_by_deck_prevalence(p, &mut names);
                }
                let pick = if *random {
                    self.rng.below(names.len() as u64) as usize
                } else {
                    match picks(answer)? {
                        Some(v) => v[0],
                        None => {
                            let options = names
                                .iter()
                                .map(|n| match (kind, crate::memory::type_named(n)) {
                                    (TypeKind::Card, Some(t)) => Opt::CardType(t),
                                    _ => Opt::Subtype(n.clone()),
                                })
                                .collect();
                            return Ok(NodeResult::Need(Decision::PickOptions { player: p, source: Some(src), purpose: Purpose::ChooseType, options, min: 1, max: 1 }));
                        }
                    }
                };
                // 第二个类别（ChooseType2）接在第一个后面；筛选的 ChosenType 只看第一个
                let m = self.memory_mut(src);
                if *second {
                    m.chosen_types.truncate(1);
                    m.chosen_types.push(names[pick].clone());
                } else {
                    m.chosen_types = vec![names[pick].clone()];
                }
                if more.as_ref().is_some_and(|m| m.note) {
                    m.stored.insert(format!("{}{}", crate::card::effects::flow::NOTED_TYPE, names[pick]), 1);
                }
            }
            FlowEffect::ChooseColor { chooser, options, count, random, min, from_hand } => {
                let Some(p) = self.one_player(chooser, item) else { return Ok(NodeResult::Done) };
                let mut options = options.clone();
                if let Some(v) = from_hand {
                    let hand: Vec<ObjectId> = self.player(p).hand.iter().copied().filter(|&c| self.card_matches(v, c, src, you)).collect();
                    options.retain(|col| hand.iter().any(|&c| self.chars(c).colors.contains(col)));
                }
                let k = (*count as usize).min(options.len());
                let lo = (*min as usize).min(k);
                let chosen: Vec<Color> = if *random {
                    self.random_pick(options.clone(), k)
                } else if k == 0 {
                    vec![]
                } else {
                    match picks(answer)? {
                        Some(v) => v.into_iter().map(|i| options[i]).collect(),
                        None => {
                            let opts = options.iter().copied().map(Opt::Color).collect();
                            return Ok(NodeResult::Need(Decision::PickOptions { player: p, source: Some(src), purpose: Purpose::ChooseColor, options: opts, min: lo, max: k }));
                        }
                    }
                };
                self.memory_mut(src).chosen_colors = chosen;
            }
            FlowEffect::ChoosePlayer { chooser, valid, random, store, then } => {
                let Some(p) = self.one_player(chooser, item) else { return Ok(NodeResult::Done) };
                let options: Vec<PlayerId> = self.apnap().into_iter().filter(|&q| self.player_matches_from(valid, q, you, Some(src))).collect();
                if options.is_empty() {
                    // 没人可选：做「选不了」那一支
                    if let Some(t) = then {
                        self.splice(item, t.1.clone());
                    }
                    return Ok(NodeResult::Done);
                }
                let chosen = if *random {
                    options[self.rng.below(options.len() as u64) as usize]
                } else if options.len() == 1 {
                    options[0]
                } else {
                    match picks(answer)? {
                        Some(v) => options[v[0]],
                        None => {
                            let opts = options.iter().copied().map(Opt::Player).collect();
                            return Ok(NodeResult::Need(Decision::PickOptions { player: p, source: Some(src), purpose: Purpose::ChoosePlayer, options: opts, min: 1, max: 1 }));
                        }
                    }
                };
                // 记住只是多记一份：选定的牌手照样要设（`RememberChosen$` 之后接 `NewController$ ChosenPlayer`）
                self.memory_mut(src).chosen_player = Some(chosen);
                if matches!(store, Store::Remember) {
                    self.remember(src, [Target::Player(chosen)]);
                }
                if let Some(t) = then {
                    self.splice(item, t.0.clone());
                }
            }
            FlowEffect::ChooseNumber { chooser, min, max, random } => {
                let Some(p) = self.one_player(chooser, item) else { return Ok(NodeResult::Done) };
                let lo = self.amount(min, item);
                let hi = self.amount(max, item).max(lo);
                let n = if *random {
                    lo + self.rng.below((hi - lo + 1) as u64) as i32
                } else if lo == hi {
                    lo
                } else {
                    match answer {
                        Some(Action::PickNumber { n }) => n,
                        Some(a) => return Err(EngineError::Illegal(format!("要选数，不能 {a:?}"))),
                        None => return Ok(NodeResult::Need(Decision::PickNumber { player: p, source: Some(src), purpose: Purpose::ChooseNumber, min: lo, max: hi })),
                    }
                };
                self.memory_mut(src).chosen_number = Some(n);
            }
            FlowEffect::ChooseSource { chooser, valid, store } => {
                let Some(p) = self.one_player(chooser, item) else { return Ok(NodeResult::Done) };
                let pool: Vec<ObjectId> = self.cards_in_zones(&[Zone::Battlefield, Zone::Stack]).into_iter().filter(|&id| self.card_matches(valid, id, src, you)).collect();
                if pool.is_empty() {
                    return Ok(NodeResult::Done);
                }
                let chosen = match answer {
                    Some(Action::PickCards { cards }) => cards,
                    Some(a) => return Err(EngineError::Illegal(format!("要选来源，不能 {a:?}"))),
                    None => return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(src), purpose: Purpose::ChooseSource, options: pool, min: 1, max: 1 })),
                };
                if *store == Store::Chosen {
                    self.memory_mut(src).chosen_cards.clear();
                }
                self.store_objects(src, *store, &chosen);
            }
            FlowEffect::NameCard { chooser, valid, random, from } => {
                let Some(p) = self.one_player(chooser, item) else { return Ok(NodeResult::Done) };
                // 限定了范围（固定几个牌名、点名的牌的名字）：约束写成「叫这些名字之一」，仍按说出牌名问
                if let Some(f) = from {
                    let mut names: Vec<String> = f.list.clone();
                    if let Some(w) = &f.defined {
                        // 指的是目标时按最后已知信息取名（608.2h）：反射法师先把它弹回手，再说「与它同名的咒语」
                        let objs: Vec<ObjectId> = match w {
                            crate::card::Who::Slot(i) => item.targets.get(*i).into_iter().flatten().filter_map(|t| if let Target::Object(o) = t { Some(*o) } else { None }).collect(),
                            w => self.who_objects(w, item),
                        };
                        for o in objs {
                            if valid.as_ref().map_or(true, |v| self.card_matches(v, o, src, you)) && !names.contains(&self.obj(o).def.name) {
                                names.push(self.obj(o).def.name.clone());
                            }
                        }
                    }
                    if f.exclude_chosen {
                        let used = self.memory(src).map(|m| m.named.clone()).unwrap_or_default();
                        names.retain(|n| !used.contains(n));
                    }
                    names.retain(|n| !n.is_empty());
                    if names.is_empty() {
                        return Ok(NodeResult::Done);
                    }
                    let name = if *random {
                        names[self.rng.below(names.len() as u64) as usize].clone()
                    } else if names.len() == 1 && f.defined.is_some() {
                        // 只有一个名字可说：不问
                        names.swap_remove(0)
                    } else {
                        match answer {
                            Some(Action::NameCard { name }) if names.contains(&name) => name,
                            Some(Action::NameCard { name }) => return Err(EngineError::Illegal(format!("「{name}」不是符合要求的牌名"))),
                            Some(a) => return Err(EngineError::Illegal(format!("要说出一个牌名，不能 {a:?}"))),
                            None => {
                                let alts = names.iter().map(|n| crate::card::filter::valid::Alt { base: crate::card::filter::valid::Base::Card, props: vec![crate::card::filter::valid::Prop::F(Box::new(crate::card::filter::props::FProp::Named(n.clone())))] }).collect();
                                return Ok(NodeResult::Need(Decision::NameCard { player: p, source: Some(src), purpose: Purpose::NameCard, filter: Some(crate::card::ValidExpr { alts }) }));
                            }
                        }
                    };
                    let m = self.memory_mut(src);
                    if f.exclude_chosen {
                        m.named.push(name);
                    } else {
                        m.named = vec![name];
                    }
                    return Ok(NodeResult::Done);
                }
                // 「每位牌手各说一个牌名」：按点名的顺序逐位问，各记在自己名下（NamedByRememberedPlayer 看它）
                let players: Vec<PlayerId> = self.who(chooser, item).into_iter().filter_map(|t| if let Target::Player(q) = t { Some(q) } else { None }).filter(|&q| !self.player(q).lost).collect();
                let players = if players.len() > 1 { players } else { vec![p] };
                let mut answer = answer;
                while self.progress < players.len() {
                    let p = players[self.progress];
                    // 候选是全卡池：问题里不列牌名（列本局出现过的会泄露对手有什么），前端搜牌名表，这里按牌名索引校验
                    let name = if *random {
                        let pool: Vec<String> = match &self.name_index {
                            Some(idx) => idx.faces.keys().filter(|n| self.name_fits(valid.as_ref(), n, Some((src, you)))).cloned().collect(),
                            None => {
                                let mut v: Vec<String> = self.objects.iter().filter(|o| !o.token).map(|o| o.def.name.clone()).filter(|n| self.name_fits(valid.as_ref(), n, Some((src, you)))).collect();
                                v.sort();
                                v.dedup();
                                v
                            }
                        };
                        if pool.is_empty() {
                            return Ok(NodeResult::Done);
                        }
                        pool[self.rng.below(pool.len() as u64) as usize].clone()
                    } else {
                        match answer.take() {
                            Some(Action::NameCard { name }) => {
                                if !self.name_fits(valid.as_ref(), &name, Some((src, you))) {
                                    return Err(EngineError::Illegal(format!("「{name}」不是符合要求的牌名")));
                                }
                                name
                            }
                            Some(a) => return Err(EngineError::Illegal(format!("要说出一个牌名，不能 {a:?}"))),
                            // 约束下一个牌名都没有（「费用完全相同的生物牌名」可能没有）：什么也不叫
                            None if valid.is_some() && self.some_fitting_name(valid.as_ref(), Some((src, you))).is_none() => return Ok(NodeResult::Done),
                            None => return Ok(NodeResult::Need(Decision::NameCard { player: p, source: Some(src), purpose: Purpose::NameCard, filter: valid.clone() })),
                        }
                    };
                    let first = self.progress == 0;
                    let m = self.memory_mut(src);
                    if first {
                        m.named.clear();
                        m.named_by.clear();
                    }
                    m.named.push(name.clone());
                    m.named_by.insert(p, name);
                    self.progress += 1;
                }
            }
            FlowEffect::TapOrUntap { who } => {
                let ids: Vec<ObjectId> = self.who_objects(who, item).into_iter().filter(|&id| self.is_on_battlefield(id)).collect();
                let mut answer = answer;
                while self.progress < ids.len() {
                    let id = ids[self.progress];
                    let tap = match picks(answer.take())? {
                        Some(v) => v[0] == 0,
                        None => {
                            let options = vec![Opt::Mode(0), Opt::Mode(1)];
                            self.tail.tap_subject = Some(id);
                            return Ok(NodeResult::Need(Decision::PickOptions { player: you, source: Some(src), purpose: Purpose::TapOrUntap, options, min: 1, max: 1 }));
                        }
                    };
                    if tap {
                        self.tap(id);
                    } else {
                        self.untap(id);
                    }
                    self.progress += 1;
                }
                self.tail.tap_subject = None;
            }
            _ => unreachable!("exec_choice 只管选择类"),
        }
        Ok(NodeResult::Done)
    }
}
