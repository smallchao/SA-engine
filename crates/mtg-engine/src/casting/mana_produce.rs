//! 法术力产出的长尾：「选过的颜色」、变量数量。起动前就换成具体的颜色与数量，
//! 付费规划、合法动作、起动都只看到定下来的那一份。
//! 「几种各不相同的颜色」起动后再问选哪几种（法术力异能用不到堆叠，问完马上加）。

use std::sync::Arc;

use crate::card::{Ability, ManaAbility, ManaProduce, ValidExpr};
use crate::decision::{Action, Decision, EngineError, Opt, Purpose};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::mana::Color;
use crate::resolve::NodeResult;
use crate::state::{Game, TriggerCtx};

/// 起动了「几种各不相同的颜色」、等着选颜色的那一次。
#[derive(Clone, Debug)]
pub(crate) struct ManaChoice {
    player: PlayerId,
    source: ObjectId,
    /// 第几条法术力异能，与它带的用时好处
    index: usize,
    perks: Option<Box<crate::mana::ManaPerks>>,
    /// 每种颜色加几点
    each: u32,
    tapped: bool,
    restrict: Option<ValidExpr>,
    then: Option<(Arc<Ability>, bool)>,
}

impl Game {
    /// 选过的颜色换成那个颜色；还没选过就产不出（数量 0）。
    pub(crate) fn finalize_produce(&self, source: ObjectId, p: &ManaProduce) -> ManaProduce {
        match p {
            ManaProduce::Chosen => match self.memory(self.effect_host(source)).and_then(|m| m.chosen_colors.first().copied()).or_else(|| self.memory(source).and_then(|m| m.chosen_colors.first().copied())) {
                Some(c) => ManaProduce::Color(c),
                None => ManaProduce::Chosen,
            },
            ManaProduce::ChosenAny => {
                let cols = self.memory(self.effect_host(source)).map(|m| m.chosen_colors.clone()).filter(|c| !c.is_empty()).or_else(|| self.memory(source).map(|m| m.chosen_colors.clone())).unwrap_or_default();
                match cols[..] {
                    [] => ManaProduce::Chosen,
                    [c] => ManaProduce::Color(c),
                    _ => ManaProduce::OneOf(cols),
                }
            }
            // 组牌圈出的颜色、轮抓记下的颜色（crate::deck_notes）：按拥有者和牌名找
            ManaProduce::Circled | ManaProduce::NotedColors => {
                let o = self.obj(source);
                let cols = self.deck_note_colors(o.owner, &o.def.name, matches!(p, ManaProduce::Circled));
                match cols[..] {
                    [] => ManaProduce::Chosen,
                    [c] => ManaProduce::Color(c),
                    _ => ManaProduce::OneOf(cols),
                }
            }
            // 记下的种类与点数（crate::effects::params 记）：只有一点的就是那一种，几点的整份照记下的加
            ManaProduce::Noted => {
                let noted = self.noted_mana(source);
                match (noted.iter().sum::<u32>(), noted.iter().position(|&n| n > 0)) {
                    (0, _) | (_, None) => ManaProduce::Noted,
                    (1, Some(5)) => ManaProduce::Colorless,
                    (1, Some(i)) => ManaProduce::Color(Color::ALL[i]),
                    _ => ManaProduce::Special(Box::new(SpecialMana::Noted)),
                }
            }
            other => other.clone(),
        }
    }

    pub(crate) fn finalize_mana(&self, source: ObjectId, mut m: ManaAbility) -> ManaAbility {
        if matches!(m.produce, ManaProduce::Chosen | ManaProduce::ChosenAny | ManaProduce::Noted | ManaProduce::Circled | ManaProduce::NotedColors) {
            m.produce = self.finalize_produce(source, &m.produce);
            if matches!(m.produce, ManaProduce::Chosen | ManaProduce::Noted) {
                m.produce = ManaProduce::Colorless;
                m.amount = 0;
            }
        }
        if let Some(a) = m.ext.amount.take() {
            let o = self.obj(source);
            m.amount = self.eval_amount(&a, source, o.controller, o.x, &TriggerCtx::default()).max(0) as u32;
        }
        // 产量随所选颜色变：五色各算一遍。能产的只留产得出的颜色，数量记产得最多的那色（粗算上限），
        // 起动时按选的颜色取（activate_mana_with、pay_mana）
        if let Some(list) = m.ext.amount_by_color.take() {
            let o = self.obj(source);
            let mut n = [0u32; 5];
            for (i, a) in list.iter().enumerate().take(5) {
                n[i] = self.eval_amount(a, source, o.controller, o.x, &TriggerCtx::default()).max(0) as u32;
            }
            let cols: Vec<Color> = Color::ALL.into_iter().filter(|c| n[c.index()] > 0).collect();
            m.amount = n.iter().copied().max().unwrap_or(0);
            m.produce = match cols[..] {
                [] => ManaProduce::AnyColor,
                [c] => ManaProduce::Color(c),
                _ => ManaProduce::OneOf(cols),
            };
            m.ext.color_amounts = Some(n);
        }
        // 展示手里的牌产法术力：上限是手里能展示的都展示
        if let Some((valid, per)) = &m.ext.reveal {
            let you = self.obj(source).controller;
            let n = self.player(you).hand.iter().filter(|&&c| self.card_matches(valid, c, source, you)).count() as u32;
            m.amount = per * n;
        }
        // 产法术力本身的条件不成立：这几点不产（附带效果照做）
        if let Some(c) = m.ext.produce_if.take() {
            let o = self.obj(source);
            if !self.condition_at(&c, source, o.controller, o.kicked, o.x, &TriggerCtx::default()) {
                m.amount = 0;
                // 「否则改产另一种」（River of Tears：下过地就改产 {B}；宝石洞穴：有运气指示物就改产任意一色）：
                // 附带效果里只有一条条件成立的产法术力，就把它当成这条异能产的（付费规划、列举、撤销才认得它，
                // 颜色在起动时选，不再产完另问），附带效果里去掉那条
                if let Some(then) = m.ext.then.as_mut() {
                    let live: Vec<usize> = then
                        .nodes
                        .iter()
                        .enumerate()
                        .filter(|(_, n)| {
                            matches!(
                                &n.effect,
                                crate::card::Effect::AddMana {
                                    produce: ManaProduce::Color(_) | ManaProduce::Colorless | ManaProduce::AnyColor | ManaProduce::AnyCombo | ManaProduce::OneOf(_) | ManaProduce::ComboOf(_) | ManaProduce::OneOfOrColorless(_),
                                    amount: crate::card::Amount::Fixed(_),
                                    to: None
                                }
                            )
                        })
                        .filter(|(_, n)| n.condition.as_ref().map_or(true, |c| self.condition_at(c, source, o.controller, o.kicked, o.x, &TriggerCtx::default())))
                        .map(|(i, _)| i)
                        .collect();
                    if let [i] = live.as_slice() {
                        let node = then.nodes.remove(*i);
                        if let crate::card::Effect::AddMana { produce, amount: crate::card::Amount::Fixed(n), .. } = node.effect {
                            m.produce = produce;
                            m.amount = n.max(0) as u32;
                        }
                    }
                }
            }
            // 另一支「改产」这回条件不成立（宝石洞穴没有运气指示物）：那条附带产法术力什么也不做，去掉，
            // 免得它要选颜色、把整条异能拖成产完另问（撤销不了）
            if let Some(then) = m.ext.then.as_mut() {
                let o = self.obj(source);
                then.nodes.retain(|n| !matches!(n.effect, crate::card::Effect::AddMana { .. }) || n.condition.as_ref().map_or(true, |c| self.condition_at(c, source, o.controller, o.kicked, o.x, &TriggerCtx::default())));
                if then.nodes.is_empty() {
                    m.ext.then = None;
                }
            }
            // 要问人的可能正是挪走、去掉的那条（选颜色）：按剩下的重新判
            m.ext.then_asks = m.ext.then.as_ref().is_some_and(|t| !crate::card::cost::parts::mana_then_ok(t));
        }
        m
    }
}

/// 起动时选了 `color`，这条（已落定的）法术力异能产几点：产量随所选颜色变的按那色取，其余就是 `amount`。
pub(crate) fn amount_for(m: &ManaAbility, color: Option<Color>) -> u32 {
    match (m.ext.color_amounts, color) {
        (Some(n), Some(c)) => n[c.index()],
        _ => m.amount,
    }
}

impl Game {
    /// 法术力异能的整条效果（选牌手、掷骰、掷硬币、除非任一牌手付费……）：付完费当场做完（605.3b 不用堆叠），
    /// 中途要问人就当场问（crate::suspend）。返回这次给起动者加了几点。
    pub(crate) fn run_mana_script(&mut self, player: PlayerId, source: ObjectId, script: &Ability) -> u32 {
        let before = self.pool_snapshot();
        let item = crate::state::StackItem { card: None, source, controller: player, ability: Some(Arc::new(script.clone())), targets: vec![], x: 0, kicked: false, ctx: TriggerCtx::default(), optional: false };
        self.exec_asking_item(item);
        let from = before.iter().find(|(p, _)| *p == player).map_or(0, |b| b.1);
        self.player(player).pool.units().iter().skip(from).filter(|m| m.source == Some(source)).count() as u32
    }

    /// 「展示你手里任意张符合的牌，每张加 n 点」：展示哪几张由起动者选（`want` 给了就展示手里前这么多张，自动付费用）；
    /// 发展示事件，返回展示了几张。
    pub(crate) fn reveal_for_mana(&mut self, player: PlayerId, source: ObjectId, valid: &ValidExpr, want: Option<usize>) -> usize {
        let options: Vec<ObjectId> = self.player(player).hand.iter().copied().filter(|&c| self.card_matches(valid, c, source, player)).collect();
        if options.is_empty() {
            return 0;
        }
        let cards: Vec<ObjectId> = match want {
            Some(n) => options.iter().copied().take(n).collect(),
            None => {
                let d = Decision::PickCards { player, source: Some(source), purpose: Purpose::Reveal, options: options.clone(), min: 0, max: options.len() };
                match self.mid_ask(d) {
                    Some(Action::PickCards { cards }) => {
                        let mut picked: Vec<ObjectId> = cards.into_iter().filter(|c| options.contains(c)).collect();
                        picked.sort();
                        picked.dedup();
                        picked
                    }
                    // 要停下来问：这一遍会被丢掉，先按全展示往下走
                    _ => options,
                }
            }
        };
        if !cards.is_empty() {
            self.emit(Event::Revealed { player, cards: cards.clone() });
        }
        cards.len()
    }

    /// 法术力异能此刻能不能手动起动（有用途限制的也行，加的法术力另记）。
    pub(crate) fn mana_usable_any(&self, source: ObjectId, m: &ManaAbility) -> bool {
        match &m.ext.restrict {
            None => self.mana_usable(source, m, None),
            Some(_) => {
                let mut free = m.clone();
                free.ext.restrict = None;
                self.mana_usable(source, &free, None)
            }
        }
    }

    /// 付完费用，问他选哪几种颜色（选 `m.amount` 种，各加 `each` 点）。
    pub(crate) fn ask_mana_colors(&mut self, player: PlayerId, source: ObjectId, index: usize, each: u32, m: ManaAbility) {
        let n = (m.amount as usize).min(Color::ALL.len());
        self.kw.cost.mana_choice = Some(ManaChoice { player, source, index, perks: Self::perks_of(&m), each, tapped: m.cost.tap, restrict: m.ext.restrict.clone(), then: m.ext.then.map(|t| (Arc::new(t), m.ext.then_asks)) });
        let options = Color::ALL.into_iter().map(Opt::Color).collect();
        self.awaiting = Some(Decision::PickOptions { player, source: Some(source), purpose: Purpose::ManaColor, options, min: n, max: n });
    }

    /// 产完法术力接着做的事：不问人的马上做；要问人的排进「手头的做完就问」（不用堆叠，别人拿不到优先权）。
    pub(crate) fn mana_then(&mut self, then: &Ability, asks: bool, source: ObjectId, player: PlayerId) {
        if asks {
            self.mem.pending_etb.push((source, player, Arc::new(then.clone()), TriggerCtx::default()));
        } else {
            self.exec_sync(then, source, player, TriggerCtx::default());
        }
    }

    pub(crate) fn mana_choice_pending(&self) -> bool {
        self.kw.cost.mana_choice.is_some()
    }

    /// 选好了颜色：各加 `each` 点，接着做附带的事。
    pub(crate) fn answer_mana_colors(&mut self, picks: Vec<usize>) -> Result<(), EngineError> {
        if !picks.iter().all(|&k| k < Color::ALL.len()) {
            return Err(EngineError::Illegal("没有这种颜色".into()));
        }
        let each = self.kw.cost.mana_choice.as_ref().map_or(0, |c| c.each);
        let mut counts = [0u32; 5];
        for &k in &picks {
            counts[k] += each;
        }
        self.finish_mana_choice(counts)
    }

    /// 付完费用，问他把 `m.amount` 点法术力怎么分给 `among` 这几色（「颜色任意组合」是五色，滤色地是它那两色）。
    pub(crate) fn ask_mana_combo(&mut self, player: PlayerId, source: ObjectId, index: usize, m: ManaAbility, among: Vec<Color>) {
        let n = m.amount.min(crate::mana::MANA_ADD_MAX);
        self.kw.cost.mana_choice = Some(ManaChoice { player, source, index, perks: Self::perks_of(&m), each: 1, tapped: m.cost.tap, restrict: m.ext.restrict.clone(), then: m.ext.then.map(|t| (Arc::new(t), m.ext.then_asks)) });
        let suggested = self.mana_combo_suggest(player, n, &among);
        let spec = crate::allocate::AllocSpec::mana(n as i32, among);
        self.awaiting = Some(Decision::Allocate { player, source: Some(source), purpose: Purpose::ManaCombination, spec, suggested });
    }

    pub(crate) fn answer_mana_combo(&mut self, spec: &crate::allocate::AllocSpec, amounts: Vec<i32>) -> Result<(), EngineError> {
        spec.validate(&amounts).map_err(EngineError::Illegal)?;
        let mut counts = [0u32; 5];
        for (&c, &a) in spec.colors.iter().zip(&amounts) {
            counts[Color::ALL.iter().position(|&x| x == c).unwrap_or(0)] += a.max(0) as u32;
        }
        self.finish_mana_choice(counts)
    }

    /// 法术力异能问完颜色：按五色各几点加进池里，接着做附带的事。
    fn finish_mana_choice(&mut self, counts: [u32; 5]) -> Result<(), EngineError> {
        let Some(c) = self.kw.cost.mana_choice.take() else { return Err(EngineError::Illegal("没有在选法术力颜色".into())) };
        let before = self.pool_snapshot();
        let mut colors = 0u8;
        // 几种颜色合起来也只到 MANA_ADD_MAX 点（按颜色顺序扣，前面的先给足）
        let mut budget = crate::mana::MANA_ADD_MAX;
        let counts = counts.map(|a| {
            let a = a.min(budget);
            budget -= a;
            a
        });
        for (k, &a) in counts.iter().enumerate() {
            if a == 0 {
                continue;
            }
            let col = Color::ALL[k];
            let mut unit = self.mana_unit(col.index(), Some(c.source), crate::mana::ManaVia::Ability(c.index));
            self.stamp_ability_mana(c.player, &mut unit, c.index, c.perks.clone());
            self.player_mut(c.player).pool.add_n(unit, a);
            colors |= 1 << col.index();
        }
        self.emit(Event::ManaAdded { player: c.player, colors });
        if c.tapped {
            self.flow3.produced.insert(c.source, counts.iter().position(|&a| a > 0).map(|k| Color::ALL[k]));
            self.emit(Event::TappedForMana { card: c.source, player: c.player });
        }
        self.emit(Event::ManaAbilityResolved { source: c.source, player: c.player, amount: counts.iter().sum() });
        if let Some((then, asks)) = &c.then {
            self.mana_then(then, *asks, c.source, c.player);
        }
        if let Some(v) = &c.restrict {
            self.pool_into_restricted(before, v);
        }
        if self.awaiting.is_none() {
            if let Some(d) = self.kw.cost.resume_combat.take() {
                self.awaiting = Some(d);
            }
        }
        Ok(())
    }

    /// 效果加「等同于所结附永久物法术力费用的法术力」：先加定下来的，再逐个问两色混血符号选哪色。
    pub(crate) fn add_mana_enchanted_cost(&mut self, recipients: &[PlayerId], src: ObjectId, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        use crate::mana::Shard;
        let Some(&p) = recipients.first() else { return Ok(NodeResult::Done) };
        let Some(host) = self.attached_to_or_was(src) else { return Ok(NodeResult::Done) };
        let cost = self.obj(host).def.mana_cost.clone();
        let choices: Vec<(Color, Color)> = cost.shards.iter().filter_map(|s| if let Shard::Hybrid(a, b) = s { Some((*a, *b)) } else { None }).collect();
        if self.progress == 0 {
            let mut add = [0u32; 6];
            add[crate::mana::ManaPool::COLORLESS] += cost.generic + cost.colorless;
            for c in Color::ALL {
                add[c.index()] += cost.colored[c.index()];
            }
            for s in &cost.shards {
                match s {
                    Shard::TwoOr(c) | Shard::Phyrexian(c) | Shard::ColorlessOr(c) => add[c.index()] += 1,
                    Shard::PhyrexianHybrid(a, _) => add[a.index()] += 1,
                    Shard::Hybrid(..) => {}
                }
            }
            let mut colors = 0u8;
            for (i, n) in add.into_iter().enumerate() {
                if n > 0 {
                    colors |= 1 << i;
                }
                self.add_mana(p, i, n, Some(src), crate::mana::ManaVia::Effect);
            }
            self.emit(Event::ManaAdded { player: p, colors });
            self.progress = 1;
        }
        if let Some(a) = answer {
            let Some(&(x, y)) = choices.get(self.progress - 1) else { return Err(EngineError::Illegal("没有要选的混血符号".into())) };
            let c = match a {
                Action::PickOptions { picks } if picks == [0] => x,
                Action::PickOptions { picks } if picks == [1] => y,
                a => return Err(EngineError::Illegal(format!("要选混血符号的颜色，不能 {a:?}"))),
            };
            self.add_mana(p, c.index(), 1, Some(src), crate::mana::ManaVia::Effect);
            self.emit(Event::ManaAdded { player: p, colors: 1 << c.index() });
            self.progress += 1;
        }
        match choices.get(self.progress - 1) {
            None => Ok(NodeResult::Done),
            Some(&(x, y)) => Ok(NodeResult::Need(Decision::PickOptions { player: p, source: Some(src), purpose: Purpose::ManaColor, options: vec![Opt::Color(x), Opt::Color(y)], min: 1, max: 1 })),
        }
    }

    /// 效果加「几种各不相同的颜色」：选 `n` 种，各加 `each` 点。
    pub(crate) fn add_mana_different(&mut self, each: u32, n: u32, recipients: &[PlayerId], src: ObjectId, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        let Some(&chooser) = recipients.first() else { return Ok(NodeResult::Done) };
        let n = (n as usize).min(Color::ALL.len());
        if n == 0 {
            return Ok(NodeResult::Done);
        }
        let picks = match answer {
            Some(Action::PickOptions { picks }) if picks.len() == n && picks.iter().all(|&k| k < Color::ALL.len()) => picks,
            Some(a) => return Err(EngineError::Illegal(format!("要选 {n} 种颜色，不能 {a:?}"))),
            None => {
                let options = Color::ALL.into_iter().map(Opt::Color).collect();
                return Ok(NodeResult::Need(Decision::PickOptions { player: chooser, source: Some(src), purpose: Purpose::ManaColor, options, min: n, max: n }));
            }
        };
        for &p in recipients {
            for &k in &picks {
                self.add_mana(p, Color::ALL[k].index(), each, Some(src), crate::mana::ManaVia::Effect);
            }
            let colors = picks.iter().fold(0u8, |b, &k| b | 1 << Color::ALL[k].index());
            self.emit(Event::ManaAdded { player: p, colors });
        }
        Ok(NodeResult::Done)
    }

    /// 效果加「`n` 点法术力，颜色任意组合」：把 `n` 点分给 `among` 这几色（只有 1 点时就是选一色）。
    pub(crate) fn add_mana_combo(&mut self, n: u32, among: &[Color], recipients: &[PlayerId], src: ObjectId, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        let Some(&chooser) = recipients.first() else { return Ok(NodeResult::Done) };
        let n = n.min(crate::mana::MANA_ADD_MAX);
        if n == 0 {
            return Ok(NodeResult::Done);
        }
        let spec = crate::allocate::AllocSpec::mana(n as i32, among.to_vec());
        let amounts = match answer {
            Some(Action::Allocate { amounts }) => {
                spec.validate(&amounts).map_err(EngineError::Illegal)?;
                amounts
            }
            Some(a) => return Err(EngineError::Illegal(format!("要把 {n} 点法术力分给各色，不能 {a:?}"))),
            None => {
                let suggested = self.mana_combo_suggest(chooser, n, among);
                return Ok(NodeResult::Need(Decision::Allocate { player: chooser, source: Some(src), purpose: Purpose::ManaCombination, spec, suggested }));
            }
        };
        for &p in recipients {
            let mut colors = 0u8;
            for (k, &a) in amounts.iter().enumerate() {
                if a > 0 {
                    let i = among[k].index();
                    self.add_mana(p, i, a as u32, Some(src), crate::mana::ManaVia::Effect);
                    colors |= 1 << i;
                }
            }
            self.emit(Event::ManaAdded { player: p, colors });
        }
        Ok(NodeResult::Done)
    }

    /// 颜色组合的推荐分法（界面预填、AI 直接用），每格对着 `among` 里的一色：按手牌费用里这几色符号的多少分，
    /// 手里没有这几色的符号就按指挥官颜色标识平摊，再没有全给第一色。
    pub(crate) fn mana_combo_suggest(&self, player: PlayerId, n: u32, among: &[Color]) -> Vec<i32> {
        let mut want = [0u32; 5];
        for &c in &self.player(player).hand {
            let cost = &self.obj(c).def.mana_cost;
            for &col in among {
                want[col.index()] += cost.colored[col.index()];
            }
            for s in &cost.shards {
                if let Some(col) = s.colors().into_iter().find(|c| among.contains(c)) {
                    want[col.index()] += 1;
                }
            }
        }
        if want.iter().all(|&w| w == 0) {
            for col in self.color_identity(player).into_iter().filter(|c| among.contains(c)) {
                want[col.index()] = 1;
            }
        }
        if want.iter().all(|&w| w == 0) {
            if let Some(first) = among.first() {
                want[first.index()] = 1;
            }
        }
        // 按比例取整，余数给缺口最大的
        let total: u32 = want.iter().sum::<u32>().max(1);
        let mut out: Vec<i32> = among.iter().map(|c| (want[c.index()] * n / total) as i32).collect();
        let mut left = n as i32 - out.iter().sum::<i32>();
        while left > 0 && !out.is_empty() {
            let k = (0..out.len()).max_by_key(|&k| (want[among[k].index()] as i64 * n as i64 - out[k] as i64 * total as i64, std::cmp::Reverse(k))).unwrap_or(0);
            out[k] += 1;
            left -= 1;
        }
        out
    }

    /// 自动付费先起动了一条「起动后再分」的法术力异能：按这次要付的费用还缺什么当场分掉（不问人）。
    /// 返回分法（记进 `Payment::pre_splits`，真付费时照着答）；等着的不是这一问返回 None、什么也不动。
    ///
    /// 起动之后跟着结算的「横置时额外加一点任意颜色」（枯萎繁生、沃土）也在这里替他选：费用还缺的颜色先选。
    /// 一步里可能先分自己那几点、再答几条额外的，选法按出现先后接在同一串里，重放时照顺序取。
    pub(crate) fn auto_split_mana_combo(&mut self, player: PlayerId, cost: &crate::mana::ManaCost, replay: Option<&[i32]>) -> Option<Vec<i32>> {
        let mut out: Vec<i32> = Vec::new();
        let mut rest = replay;
        let mut answered = false;
        for _ in 0..8 {
            let Some(step) = self.auto_split_one(player, cost, rest) else { break };
            answered = true;
            rest = rest.map(|r| &r[step.len().min(r.len())..]);
            out.extend(step);
        }
        answered.then_some(out)
    }

    /// 额外加的那一点在问颜色（立即结算的触发正在结算、不是法术力异能自己那一问）：选费用还缺得最多的颜色。
    /// 这类触发要问颜色，起动时排进「手头的做完就问」（crate::triggers）：排在最前的是只加法术力的，先在这里开出来。
    fn auto_pick_extra_color(&mut self, player: PlayerId, cost: &crate::mana::ManaCost, replay: Option<&[i32]>) -> Option<Vec<i32>> {
        let queued_mana = self.trx.deferred.first().is_some_and(|d| {
            d.index.is_none() && !d.optional && d.controller == player && d.ability.nodes.iter().all(|n| match &n.effect {
                crate::card::Effect::AddMana { .. } => true,
                crate::card::Effect::Tail(t) => matches!(**t, crate::card::effects::misc::TailEffect::ManaTo { .. }),
                _ => false,
            })
        });
        if self.awaiting.is_none() && self.resolving.is_none() && queued_mana && self.trx_start_deferred() {
            self.continue_resolution(None).ok()?;
        }
        let Some(Decision::PickOptions { player: who, purpose: Purpose::ManaColor, options, min: 1, .. }) = self.awaiting.clone() else { return None };
        if who != player || self.mana_choice_pending() || self.resolving.is_none() {
            return None;
        }
        let pick = match replay.and_then(|r| r.first()) {
            Some(&k) => k as usize,
            None => {
                let pool = self.player(player).pool.free_counts();
                let owed = |c: Color| cost.colored[c.index()].saturating_sub(pool[c.index()]) + cost.shards.iter().filter(|s| s.colors().contains(&c)).count() as u32;
                (0..options.len()).max_by_key(|&k| (if let Opt::Color(c) = options[k] { owed(c) } else { 0 }, std::cmp::Reverse(k)))?
            }
        };
        self.awaiting = None;
        self.continue_resolution(Some(Action::PickOptions { picks: vec![pick] })).ok()?;
        Some(vec![pick as i32])
    }

    fn auto_split_one(&mut self, player: PlayerId, cost: &crate::mana::ManaCost, replay: Option<&[i32]>) -> Option<Vec<i32>> {
        if let Some(picks) = self.auto_pick_extra_color(player, cost, replay) {
            return Some(picks);
        }
        // 「几点各不相同的颜色」（火心容器、公会法球）：选哪几种，费用还缺的先选（缺得多的在前），不够再按 WUBRG 补。
        // 这一问的分法记的是选中的颜色序号
        if let Some(Decision::PickOptions { purpose: Purpose::ManaColor, min, .. }) = self.awaiting.clone() {
            if !self.mana_choice_pending() {
                return None;
            }
            let picks: Vec<usize> = match replay {
                Some(a) => a.iter().take(min).map(|&k| k as usize).collect(),
                None => {
                    let pool = self.player(player).pool.free_counts();
                    let owed = |k: usize| cost.colored[k].saturating_sub(pool[k]) + cost.shards.iter().filter(|s| s.colors().contains(&Color::ALL[k])).count() as u32;
                    let mut order: Vec<usize> = (0..Color::ALL.len()).collect();
                    order.sort_by_key(|&k| (std::cmp::Reverse(owed(Color::ALL[k].index())), k));
                    order.truncate(min);
                    order
                }
            };
            self.awaiting = None;
            self.answer_mana_colors(picks.clone()).ok()?;
            return Some(picks.into_iter().map(|k| k as i32).collect());
        }
        let Some(Decision::Allocate { purpose: Purpose::ManaCombination, spec, .. }) = self.awaiting.clone() else { return None };
        if !self.mana_choice_pending() {
            return None;
        }
        let amounts = match replay {
            Some(a) => a.iter().take(spec.colors.len()).copied().collect(),
            None => {
                let pool = self.player(player).pool.free_counts();
                let mut owed = cost.clone();
                for c in Color::ALL {
                    owed.colored[c.index()] = owed.colored[c.index()].saturating_sub(pool[c.index()]);
                }
                Self::mana_combo_split(&spec.colors, spec.total.max(0) as u32, &owed).0
            }
        };
        self.awaiting = None;
        self.answer_mana_combo(&spec, amounts.clone()).ok()?;
        Some(amounts)
    }

    /// 付 `owed`（池里现有的已经抵掉）时，`n` 点「这几色任意组合」怎么分最合用，每格对着 `among` 里的一色：
    /// 先补还缺的有色符号（缺得多的先补），再补认这几色的混血符号，剩下的都给分得最多的那色。
    /// 返回分法，以及是不是每一点都有着落（没有就说明有几点是随手给的，界面可以让人自己分）。
    pub fn mana_combo_split(among: &[Color], n: u32, owed: &crate::mana::ManaCost) -> (Vec<i32>, bool) {
        let mut need: Vec<u32> = among.iter().map(|c| owed.colored[c.index()]).collect();
        let mut out = vec![0i32; among.len()];
        let mut left = n;
        while left > 0 {
            let Some(k) = (0..among.len()).filter(|&k| need[k] > 0).max_by_key(|&k| (need[k], std::cmp::Reverse(k))) else { break };
            need[k] -= 1;
            out[k] += 1;
            left -= 1;
        }
        for s in &owed.shards {
            if left == 0 {
                break;
            }
            // 两色都认的给眼下分得少的那色，免得把另一色的来源也占了
            if let Some(k) = (0..among.len()).filter(|&k| s.colors().contains(&among[k])).min_by_key(|&k| (out[k], k)) {
                out[k] += 1;
                left -= 1;
            }
        }
        let exact = left == 0 || owed.generic >= left;
        if left > 0 && !out.is_empty() {
            let k = (0..out.len()).max_by_key(|&k| (out[k], std::cmp::Reverse(k))).unwrap_or(0);
            out[k] += left as i32;
        }
        (out, exact)
    }
}

/// 付完费用才数得出的产出。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub enum SpecialMana {
    /// 这些牌当中每有一种颜色，加一点那种颜色（`EachColorAmong_Valid …`；`zone` 为空＝战场）
    EachColorAmong { valid: crate::card::ValidExpr, zone: Option<crate::state::Zone> },
    /// 池里每种没用掉的法术力翻倍
    DoublePool,
    /// 磨掉的那张牌的法术力费用里每个有色符号加一点那色
    MilledSymbols,
    /// 加等同于所结附永久物法术力费用的法术力（通用的是无色；两色混血的选一色）。只出在效果上
    EnchantedCost,
    /// 来源最近一次记下的那几点法术力（种类与点数，冰釜）
    Noted,
    /// 由起动时当场做完的整条异能产出（ManaExt::script，Game::run_mana_script）
    Script,
}

impl SpecialMana {
    pub fn parse(s: &str) -> Result<SpecialMana, crate::card::Unsupported> {
        let bad = || crate::card::Unsupported(format!("产出 Special {s}"));
        Ok(match s {
            "DoubleManaInPool" => SpecialMana::DoublePool,
            "EachColoredManaSymbol_Milled" => SpecialMana::MilledSymbols,
            "EnchantedManaCost" => SpecialMana::EnchantedCost,
            "EachColorAmong_ExiledWith" => SpecialMana::EachColorAmong { valid: ValidExpr::parse("Card.ExiledWithSource")?, zone: Some(crate::state::Zone::Exile) },
            _ => match s.strip_prefix("EachColorAmong_Valid ") {
                Some(v) => SpecialMana::EachColorAmong { valid: ValidExpr::parse(v)?, zone: None },
                None => return Err(bad()),
            },
        })
    }
}

impl Game {
    /// 来源记下的法术力：各颜色（下标同 ManaPool）几点。
    pub(crate) fn noted_mana(&self, source: ObjectId) -> [u32; 6] {
        let mut out = [0u32; 6];
        if let Some(m) = self.memory(source) {
            for (i, n) in out.iter_mut().enumerate() {
                *n = m.stored.get(&crate::card::effects::params::noted_mana_key(i)).copied().unwrap_or(0).max(0) as u32;
            }
        }
        out
    }

    /// 付完费用后按规则数出各颜色（下标同 ManaPool）要加几点。`milled`：付费前的牌库顶。
    pub(crate) fn special_mana(&self, player: PlayerId, source: ObjectId, s: &SpecialMana, milled: Option<ObjectId>) -> [u32; 6] {
        let mut out = [0u32; 6];
        match s {
            SpecialMana::EachColorAmong { valid, zone } => {
                let ids: Vec<ObjectId> = match zone {
                    None => self.battlefield.clone(),
                    Some(z) => self.objects.iter().filter(|o| o.zone == *z).map(|o| o.id).collect(),
                };
                for id in ids {
                    if self.card_matches(valid, id, source, player) {
                        for c in &self.chars(id).colors {
                            out[c.index()] = 1;
                        }
                    }
                }
            }
            SpecialMana::DoublePool => out = self.player(player).pool.free_counts(),
            SpecialMana::Noted => out = self.noted_mana(source),
            // 只出在效果上（见 add_mana_enchanted_cost）；整条异能产的由 run_mana_script 自己加
            SpecialMana::EnchantedCost | SpecialMana::Script => {}
            SpecialMana::MilledSymbols => {
                if let Some(m) = milled {
                    let cost = &self.obj(m).def.mana_cost;
                    for c in Color::ALL {
                        out[c.index()] += cost.colored[c.index()];
                    }
                    // 混血符号每个也是一个有色符号；两色的先按第一色数，真起动时由你逐个改选（casting/actions.rs）
                    for sh in &cost.shards {
                        if let Some(&c) = sh.colors().first() {
                            out[c.index()] += 1;
                        }
                    }
                }
            }
        }
        out
    }
}

// ---------- 法术力池：加法术力的唯一入口、付费时池里能用哪几点 ----------

impl Game {
    /// 这个来源最近一次横置产的颜色：外层 None＝没横置产过，内层 None＝无色。界面的法术力光束按它染色。
    pub fn last_produced(&self, source: ObjectId) -> Option<Option<Color>> {
        self.flow3.produced.get(&source).copied()
    }

    /// 一点法术力的来历：来源、产出方式、是不是雪境来源产的（106.3、107.4h）。
    pub(crate) fn mana_unit(&self, color: usize, source: Option<ObjectId>, via: crate::mana::ManaVia) -> crate::mana::Mana {
        let mut m = crate::mana::Mana::new(color, source, via);
        m.snow = source.is_some_and(|s| self.chars(s).types.has_supertype(crate::card::Supertype::Snow));
        m
    }

    /// 往池里加法术力：所有「加法术力」都走这里（颜色下标 5＝无色）。
    /// 效果加的在这里套「产法术力」替代（法术力异能的已在 mana_abilities_of 里套过）。
    pub(crate) fn add_mana(&mut self, player: PlayerId, color: usize, n: u32, source: Option<ObjectId>, via: crate::mana::ManaVia) {
        let color = match (via, source) {
            (crate::mana::ManaVia::Effect, Some(s)) => self.replace_effect_mana(self.obj(s).controller, color),
            _ => color,
        };
        let m = self.mana_unit(color, source, via);
        self.player_mut(player).pool.add_n(m, n);
    }

    /// 法术力异能产的：记下第几条，抄上用它时的附带好处与触发。
    pub(crate) fn add_ability_mana(&mut self, player: PlayerId, color: usize, n: u32, source: ObjectId, index: usize, m: &ManaAbility) {
        let mut unit = self.mana_unit(color, Some(source), crate::mana::ManaVia::Ability(index));
        self.stamp_ability_mana(player, &mut unit, index, Self::perks_of(m));
        self.player_mut(player).pool.add_n(unit, n);
    }

    /// 一点法术力记成「这条法术力异能产的」：来历、用时好处与触发、Word of Command 限制。
    /// 法术力异能产的每一点都要盖这个章：新加「跟着法术力走」的属性只改这里，别在产出处各写各的。
    fn stamp_ability_mana(&self, player: PlayerId, unit: &mut crate::mana::Mana, index: usize, perks: Option<Box<crate::mana::ManaPerks>>) {
        unit.via = crate::mana::ManaVia::Ability(index);
        unit.perks = perks;
        if self.stx_land_mana_only(player) {
            unit.restrict = Some(Box::new(ValidExpr { alts: vec![] }));
        }
    }

    /// 一次起动结束：池里第 `from` 点之后、这个来源经附带效果加的（「加 {R}{R}」第二点起拆成了附带效果）也盖上章。
    /// 不补的话后几点丢了附带好处（11-08 荣光竞技场：两点分给两个生物，第二个没敏捷）。
    pub(crate) fn stamp_activation_mana(&mut self, player: PlayerId, from: usize, source: ObjectId, index: usize, m: &ManaAbility) {
        let mut stamp = crate::mana::Mana::new(0, Some(source), crate::mana::ManaVia::Ability(index));
        self.stamp_ability_mana(player, &mut stamp, index, Self::perks_of(m));
        for u in self.player_mut(player).pool.units_mut().iter_mut().skip(from).filter(|u| u.source == Some(source) && u.via == crate::mana::ManaVia::Effect) {
            u.via = stamp.via;
            u.perks = stamp.perks.clone();
            if stamp.restrict.is_some() {
                u.restrict = stamp.restrict.clone();
            }
        }
    }

    fn perks_of(m: &ManaAbility) -> Option<Box<crate::mana::ManaPerks>> {
        (!m.ext.riders.is_empty() || m.ext.spent_trigger.is_some()).then(|| Box::new(crate::mana::ManaPerks { riders: m.ext.riders.clone(), spent_trigger: m.ext.spent_trigger.clone() }))
    }

    /// 付费时横置来源直接产出、马上用掉的那一点。
    pub(crate) fn tapped_mana(&self, source: ObjectId, index: usize, color: Option<Color>) -> crate::mana::Mana {
        let mut m = self.mana_unit(color.map_or(crate::mana::ManaPool::COLORLESS, |c| c.index()), Some(source), crate::mana::ManaVia::Ability(index));
        if let Some(a) = self.mana_abilities_of(source).get(index) {
            m.perks = Self::perks_of(a);
            if let Some(v) = &a.ext.restrict {
                m.restrict = Some(Box::new(v.clone()));
            }
        }
        m
    }

    /// 付费规划里池子那一份：这次能用的每一点（有用途限制的看这次在付什么，限定来源的看来历），
    /// 用途窄的、带附带好处的排在前面先用。同颜色同雪境的最多取 `cap` 点（多了也用不上）。
    pub(crate) fn pool_units(&self, player: PlayerId, opts: &crate::casting::costs::PayOpts, spend_only: Option<&Option<ValidExpr>>, cap: u32) -> Vec<crate::casting::costs::Unit> {
        let pool = self.player(player).pool.units();
        let mut ranked: Vec<(u8, bool, bool, usize)> = Vec::new();
        for (k, m) in pool.iter().enumerate() {
            if opts.pool_only.as_ref().is_some_and(|only| !only.contains(&k)) {
                continue;
            }
            if let Some(v) = &m.restrict {
                if !self.pool_restrict_ok(player, v, m.source, opts) {
                    continue;
                }
            }
            // 限定来源的：只用认得出是那些来源产的
            match spend_only {
                None => {}
                Some(None) => continue,
                Some(Some(v)) => {
                    let Some(src) = m.source else { continue };
                    if !self.card_matches(v, src, opts.spell.unwrap_or(src), player) {
                        continue;
                    }
                }
            }
            // 有用途限制／附带好处的最先花；同档里无色非雪境排在有色前，付通用费用时尽量保住池里的有色法术力
            let rank = if m.restrict.is_some() { 0 } else if m.perks.is_some() { 1 } else { 2 };
            ranked.push((rank, m.color != crate::mana::ManaPool::COLORLESS, m.snow, k));
        }
        ranked.sort();
        let mut seen: std::collections::BTreeMap<(usize, bool), u32> = Default::default();
        let mut out = Vec::new();
        for (_, _, _, k) in ranked {
            let m = &pool[k];
            let n = seen.entry((m.color, m.snow)).or_insert(0);
            if *n >= cap {
                continue;
            }
            *n += 1;
            out.push(crate::casting::costs::Unit::Pool(k, m.color, m.snow));
        }
        out
    }

    /// 这位牌手能不能起动这个来源的这条法术力异能（602.2、605）：None＝不能；Some(用途)＝能，产的法术力另加这个用途。
    /// 缺省是操控者；「任何牌手在自己回合」的看轮到谁；有海盗行为的能横置别人的地，产的只能用来施放咒语。
    pub(crate) fn mana_activator(&self, player: PlayerId, source: ObjectId, m: &ManaAbility) -> Option<Option<ValidExpr>> {
        let o = self.obj(source);
        if m.ext.anyone_own_turn {
            return (self.active == player && o.zone == crate::state::Zone::Battlefield).then_some(None);
        }
        if o.controller == player {
            return Some(None);
        }
        let pirate = o.zone == crate::state::Zone::Battlefield && m.cost.tap && self.chars(source).is(crate::card::CardType::Land) && self.player_has(player, &crate::card::Keyword::Piracy);
        pirate.then(|| crate::card::filter::players_defined::parse_restrict("Spell").ok())
    }

    /// 有用途限制的法术力这次能不能用：给咒语付看咒语，给起动式异能付按用途判，别的只有累积维持能用。
    pub(crate) fn pool_restrict_ok(&self, player: PlayerId, v: &ValidExpr, source: Option<ObjectId>, opts: &crate::casting::costs::PayOpts) -> bool {
        if v.alts.is_empty() {
            return self.stx_land_mana_only(player);
        }
        match (opts.spell, opts.activation) {
            (Some(card), _) => self.restrict_allows_spell(v, card, source.unwrap_or(card), player, opts.face_down, self.spell_face_chars(card, opts.face).as_ref()),
            (None, Some((src, index))) => self.restrict_allows_activation(v, source.unwrap_or(src), player, src, index),
            (None, None) => match opts.mana_ability {
                Some((src, index)) => self.restrict_allows_mana_ability(v, source.unwrap_or(src), player, src, index),
                None => Game::restrict_spell_ban_only(v) || self.kw.cost.paying_cumulative && Game::restrict_has(v, crate::card::filter::players_defined::PayFor::CumulativeUpkeep),
            },
        }
    }

    /// 池里这次用得上的各颜色点数（W U B R G 无色）：没有用途限制的，加上限制放行这个咒语／这条起动式异能的。
    /// 手动付费的界面拿它算「还差多少」；真正付费仍由规划那边逐点判。
    pub fn pool_counts_for(&self, player: PlayerId, spell: Option<ObjectId>, activation: Option<(ObjectId, usize)>) -> [u32; 6] {
        let mut out = [0u32; 6];
        for (k, m) in self.player(player).pool.units().iter().enumerate() {
            if self.pool_unit_usable(player, k, spell, activation) {
                out[m.color] += 1;
            }
        }
        out
    }

    /// 池里第 `k` 点这次用不用得上（没有用途限制，或限制放行这个咒语／这条起动式异能）。
    pub fn pool_unit_usable(&self, player: PlayerId, k: usize, spell: Option<ObjectId>, activation: Option<(ObjectId, usize)>) -> bool {
        let opts = crate::casting::costs::PayOpts { spell, activation, ..Default::default() };
        self.player(player).pool.units().get(k).is_some_and(|m| m.restrict.as_ref().is_none_or(|v| self.pool_restrict_ok(player, v, m.source, &opts)))
    }

    /// 池里第 `k` 点付这条法术力异能的起动费用时用不用得上（盖伦碧堡等带法术力费用的产费异能，605.1a）。
    pub fn pool_unit_usable_for_mana(&self, player: PlayerId, k: usize, source: ObjectId, index: usize) -> bool {
        let opts = crate::casting::costs::PayOpts { mana_ability: Some((source, index)), ..Default::default() };
        self.player(player).pool.units().get(k).is_some_and(|m| m.restrict.as_ref().is_none_or(|v| self.pool_restrict_ok(player, v, m.source, &opts)))
    }

    /// 池里有用途限制的法术力合计（界面、AI 看）。
    pub fn restricted_mana(&self, player: PlayerId) -> u32 {
        self.player(player).pool.units().iter().filter(|m| !m.is_free()).count() as u32
    }
}
