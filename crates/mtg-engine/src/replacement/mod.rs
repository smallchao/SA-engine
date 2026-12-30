//! 改数量、改成别的事的替代效果（614）：伤害、得生命、放指示物、产生衍生物、抓牌、产法术力；
//! 同一件事有多个替代效果时由受影响方选顺序（616.1）：这里列出候选，问与记答案在 order::replacement。

pub(crate) mod ask;
pub(crate) mod events;
/// 步骤、回合开始时「改为跳过并……」
pub(crate) mod turn_structure;
/// 在事件进行中插一步（奔流时、掷骰后、伤害移去指示物前）
pub(crate) mod midway;


use crate::card::ability::{Effect, Node};
use crate::card::{CardDef, CounterKind, ManaAbility, ReplAction, ReplEvent};
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, StackItem, Step, Target, TriggerCtx, Zone};

/// 要被替代的是哪件事。
#[derive(Clone, Debug)]
pub(crate) enum ReplQuery<'a> {
    Damage { source: ObjectId, target: Target, combat: bool },
    Life { player: PlayerId },
    Counter { card: ObjectId, kind: &'a CounterKind },
    Token { player: PlayerId, def: &'a CardDef },
}

impl Game {
    /// 这件事此刻适用的「改数量／改成别的事」替代效果：(来源, 第几条)。按时间戳排。
    fn value_repls(&self, q: &ReplQuery) -> Vec<(ObjectId, usize)> {
        let mut out: Vec<(ObjectId, usize, u64)> = Vec::new();
        for src in self.ability_sources() {
            if self.chars(src).abilities_removed {
                continue;
            }
            let o = self.obj(src);
            let ctl = o.controller;
            for (i, r) in self.repls(src).iter().enumerate() {
                // 产生衍生物时「另外再产生……」是 Updated（card::fxp），也在这里套
                let token_extra = matches!(r.action, ReplAction::Updated(_)) && matches!(r.event, ReplEvent::CreateToken { .. });
                if (matches!(r.action, ReplAction::Prevent | ReplAction::Updated(_) | ReplAction::Mana { .. }) && !token_extra) || self.replacing.contains(&(src, i)) {
                    continue;
                }
                if o.zone == Zone::Battlefield && !r.zones.contains(&Zone::Battlefield) {
                    continue;
                }
                let hit = match (&r.event, q) {
                    (ReplEvent::DamageDone { source: vs, target: vt, combat: c }, ReplQuery::Damage { source, target, combat }) => {
                        c.map_or(true, |c| c == *combat)
                            && vs.as_ref().map_or(true, |v| self.card_matches(v, *source, src, ctl))
                            && vt.as_ref().map_or(true, |v| self.target_matches(v, *target, src, ctl))
                    }
                    (ReplEvent::GainLife { player: vp }, ReplQuery::Life { player }) => vp.as_ref().map_or(true, |v| self.player_matches_from(v, *player, ctl, Some(src))),
                    (ReplEvent::AddCounter { card: vc, kind: vk }, ReplQuery::Counter { card, kind }) => {
                        vk.as_ref().map_or(true, |k| k == *kind) && vc.as_ref().map_or(true, |v| self.card_matches(v, *card, src, ctl))
                    }
                    (ReplEvent::CreateToken { token: vt, player: vp }, ReplQuery::Token { player, def }) => {
                        vp.as_ref().map_or(true, |v| self.player_matches_from(v, *player, ctl, Some(src))) && vt.as_ref().map_or(true, |v| self.token_def_matches(v, def, *player, src, ctl))
                    }
                    _ => false,
                };
                // 条件看数量的（「如果将造成 4 点或更多伤害」）这时还不知道数量：量小或量大时成立就先列上，
                // 真套之前按当时的数量再查一次（trx_repl_guard）
                let may_hold = |c: &crate::card::ability::Condition| {
                    let ctx = self.trx_query_ctx(q);
                    self.condition_at(c, src, ctl, o.kicked, o.x, &ctx) || self.condition_at(c, src, ctl, o.kicked, o.x, &TriggerCtx { amount: i32::MAX / 4, ..ctx })
                };
                if hit && r.condition.as_ref().map_or(true, may_hold) {
                    out.push((src, i, o.timestamp));
                }
            }
        }
        out.sort_by_key(|x| x.2);
        let mut list: Vec<(ObjectId, usize)> = out.into_iter().map(|(s, i, _)| (s, i)).collect();
        // 受影响方已经选过顺序（616.1）就按选的来
        if let Some(order) = &self.kw.repl_order {
            list.sort_by_key(|(s, _)| order.iter().position(|x| x == s).unwrap_or(usize::MAX));
        }
        list
    }

    /// 衍生物是否符合筛选（还没产生，用它的定义判断：类别、名字、颜色……）。
    fn token_def_matches(&self, v: &crate::card::ValidExpr, def: &CardDef, owner: PlayerId, src: ObjectId, you: PlayerId) -> bool {
        use crate::card::filter::valid::{Base, Prop};
        v.alts.iter().any(|a| {
            let base = match &a.base {
                Base::Card | Base::Permanent => true,
                Base::Type(t) => def.types.has(*t),
                Base::Subtype(s) => def.types.has_subtype(s),
                _ => false,
            };
            base && a.props.iter().all(|p| match p {
                Prop::YouCtrl | Prop::YouOwn => owner == you,
                Prop::OppCtrl | Prop::OppOwn => owner != you,
                Prop::Token => true,
                Prop::NonToken => false,
                Prop::Type(t) => def.types.has(*t),
                Prop::NonType(t) => !def.types.has(*t),
                Prop::Subtype(s) => def.types.has_subtype(s),
                Prop::Other => true,
                _ => {
                    let _ = src;
                    false
                }
            })
        })
    }

    /// 按顺序套上改数量的替代效果。返回套完的数量；0 表示事件被整个替代或防止掉。
    pub(crate) fn replace_amount(&mut self, q: ReplQuery, amount: i32) -> i32 {
        let mut amount = amount;
        let list = self.value_repls(&q);
        for (src, i) in list {
            if amount <= 0 {
                break;
            }
            let o = self.obj(src);
            let ctl = o.controller;
            let action = self.repls(src)[i].action.clone();
            let mut ctx = TriggerCtx { amount, replaced: None, ..TriggerCtx::default() };
            match &q {
                ReplQuery::Damage { source, target, .. } => {
                    ctx.card = Some(*source);
                    ctx.target = Some(*target);
                    ctx.player = match target {
                        Target::Player(p) => Some(*p),
                        Target::Object(id) => Some(self.obj(*id).controller),
                    };
                }
                ReplQuery::Life { player } => ctx.player = Some(*player),
                ReplQuery::Counter { card, .. } => {
                    ctx.card = Some(*card);
                    ctx.replaced = Some(*card);
                }
                ReplQuery::Token { player, .. } => ctx.player = Some(*player),
            }
            // 知道数量了再查一次条件（「如果将造成 3 点或更多伤害」，crate::triggers::params）
            if !self.trx_repl_guard(src, i, &ctx) {
                continue;
            }
            // 伤害不能被防止（615.12）：防止效果照样套一次（615.12a），不挡伤害、护盾不减，附带的事照做
            if let ReplQuery::Damage { source, target, combat } = q {
                if self.repls(src)[i].prevention && (self.tail_cant_prevent(source, target, combat) || self.fxp_cant_prevent()) {
                    match action {
                        ReplAction::Instead(ab) => {
                            self.trx_run_replacement(&ab, src, i, ctl, ctx);
                        }
                        ReplAction::Updated(ab) => {
                            self.replacing.push((src, i));
                            self.exec_sync(&ab, src, ctl, ctx);
                            self.replacing.pop();
                        }
                        _ => {}
                    }
                    continue;
                }
            }
            // 「你可以……」：事件当下问（crate::suspend）
            let action = match action {
                ReplAction::Optional(inner) => {
                    if !self.mid_yes(ctl, src) {
                        continue;
                    }
                    *inner
                }
                a => a,
            };
            // 先做前置的那一步（掷骰），再照里面那种改数量
            let action = match action {
                ReplAction::Before(first, inner) => {
                    self.replacing.push((src, i));
                    self.exec_sync(&first, src, ctl, ctx.clone());
                    self.replacing.pop();
                    *inner
                }
                a => a,
            };
            let o = self.obj(src);
            match action {
                ReplAction::Modify(a) => amount = self.eval_amount(&a, src, ctl, o.x, &ctx),
                ReplAction::Reduce(a) => amount -= self.eval_amount(&a, src, ctl, o.x, &ctx),
                ReplAction::Shield(a) => {
                    let n = self.use_shield(src, i, &a, amount, &ctx);
                    amount -= n;
                    self.end_spent_shield(src, i);
                }
                // 改完数量再做点事（crate::triggers::params）
                ReplAction::Then(inner, then) => {
                    let mut ctx = ctx;
                    match *inner {
                        ReplAction::Modify(a) => amount = self.eval_amount(&a, src, ctl, o.x, &ctx),
                        ReplAction::Reduce(a) => amount -= self.eval_amount(&a, src, ctl, o.x, &ctx),
                        // 「防止了多少就……多少」：接着做的事里的数量是防止掉的那部分
                        ReplAction::Shield(a) => {
                            let n = self.use_shield(src, i, &a, amount, &ctx);
                            amount -= n;
                            ctx.amount = n;
                            if n == 0 {
                                continue;
                            }
                        }
                        _ => {}
                    }
                    self.trx_run_replacement(&then, src, i, ctl, ctx);
                    self.end_spent_shield(src, i);
                }
                ReplAction::Instead(ab) => {
                    // 可选的衍生物替代（card::trigger::params::optional_token）：事件当下先问；不要就不套这一条，
                    // 原来的衍生物由产生它的那处照常产生（横置等照原样）
                    let may = ab.nodes.iter().any(|n| matches!(&n.effect, crate::card::Effect::Trx(t) if matches!(**t, crate::card::trigger::params::TrxEffect::ReplacedTokens)));
                    if matches!(q, ReplQuery::Token { .. }) && may {
                        if !self.mid_yes(ctl, src) {
                            continue;
                        }
                        let rest = crate::card::Ability { nodes: ab.nodes[1..].to_vec(), ..ab.clone() };
                        self.trx_run_replacement(&rest, src, i, ctl, ctx);
                        return 0;
                    }
                    self.trx_run_replacement(&ab, src, i, ctl, ctx);
                    return 0;
                }
                // 原事件照常，另外做这件事（另外再产生一个衍生物，card::fxp）
                ReplAction::Updated(ab) => {
                    // 同一批衍生物（一个效果一次产生几种）是同一件事：这一条只多给一次
                    if let (ReplQuery::Token { player, .. }, true) = (&q, self.token_batch.is_some()) {
                        if self.kw.token_extra_done.contains(&(src, i, *player)) {
                            continue;
                        }
                        self.kw.token_extra_done.push((src, i, *player));
                    }
                    self.replacing.push((src, i));
                    self.exec_sync(&ab, src, ctl, ctx);
                    self.replacing.pop();
                }
                _ => {}
            }
        }
        amount.max(0)
    }

    /// 防止护盾这次防止多少（剩下的记在 flow3.split_left，与转移伤害的护盾同一本账）。
    fn use_shield(&mut self, src: ObjectId, i: usize, total: &crate::card::Amount, amount: i32, ctx: &TriggerCtx) -> i32 {
        let o = self.obj(src);
        let left = match self.flow3.split_left.get(&(src, i)) {
            Some(&n) => n,
            None => self.eval_amount(total, src, o.controller, o.x, ctx),
        };
        let n = amount.min(left).max(0);
        self.flow3.split_left.insert((src, i), left - n);
        n
    }

    /// 护盾用完了：效果对象结束。
    fn end_spent_shield(&mut self, src: ObjectId, i: usize) {
        if self.flow3.split_left.get(&(src, i)).is_some_and(|&n| n <= 0) && self.mem.effects.contains_key(&src) {
            self.remove_effect_object(src);
        }
    }

    /// 抓牌被替代成别的事（「如果你将抓一张牌，改为……」）。替代了返回 true。
    pub(crate) fn replace_draw(&mut self, p: PlayerId) -> bool {
        let first_in_draw_step = self.step == Step::Draw && self.is_turn_of(p) && self.kw.draws.get(&p).copied().unwrap_or(0) == 0;
        for src in self.ability_sources() {
            if self.chars(src).abilities_removed {
                continue;
            }
            let o = self.obj(src);
            let ctl = o.controller;
            for (i, r) in self.repls(src).iter().enumerate() {
                let ReplEvent::Draw { player, not_first_in_draw_step } = &r.event else { continue };
                let ReplAction::Instead(ab) = &r.action else { continue };
                if self.replacing.contains(&(src, i)) || (*not_first_in_draw_step && first_in_draw_step) {
                    continue;
                }
                if !player.as_ref().map_or(true, |v| self.player_matches_from(v, p, ctl, Some(src))) {
                    continue;
                }
                if !r.condition.as_ref().map_or(true, |c| self.condition_at(c, src, ctl, o.kicked, o.x, &TriggerCtx::default())) {
                    continue;
                }
                let ab = ab.clone();
                // 让你抓牌的那个咒语或异能的来源（`ReplacedSource`：循环掉的那张牌）
                let cause = self.resolving.as_ref().map(|r| r.item.source);
                self.trx_run_replacement(&ab, src, i, ctl, TriggerCtx { player: Some(p), card: cause, ..TriggerCtx::default() });
                // 这次抓牌算抓过了（「抓牌步骤里的第一张」只算一次）
                *self.kw.draws.entry(p).or_insert(0) += 1;
                return true;
            }
        }
        false
    }

    /// 刚产生的衍生物改由谁操控（「对手的衍生物改为在你操控下产生」）；没有这样的替代返回 None。
    pub(crate) fn token_control_swap(&self, token: ObjectId) -> Option<PlayerId> {
        let (def, owner) = (self.obj(token).def.clone(), self.obj(token).controller);
        for src in self.ability_sources() {
            if self.chars(src).abilities_removed {
                continue;
            }
            let o = self.obj(src);
            for r in self.repls(src).iter() {
                // 「生物将在对手操控下进场时，改为在你的操控下进场」（Gather Specimens）：换区替代写成「改为放进战场、你操控」，
                // 衍生物不经换区，在这里按同样的条件改操控者
                if let (ReplEvent::Moved { origin: None, destination: Some(d), valid }, ReplAction::Instead(ab)) = (&r.event, &r.action) {
                    let under_you = ab.nodes.len() == 1
                        && matches!(&ab.nodes[0].effect, crate::card::Effect::Obj(e) if matches!(e.as_ref(), crate::effects::objects::ObjEffect::MoveUnderYourControl { .. }));
                    if under_you && d.contains(&Zone::Battlefield) && r.zones.contains(&o.zone) && owner != o.controller && valid.as_ref().map_or(true, |v| self.card_matches(v, token, src, o.controller)) {
                        return Some(o.controller);
                    }
                    continue;
                }
                let (ReplEvent::CreateToken { token: vt, player: vp }, ReplAction::TokenToYou) = (&r.event, &r.action) else { continue };
                if o.zone == Zone::Battlefield && !r.zones.contains(&Zone::Battlefield) {
                    continue;
                }
                let ctl = o.controller;
                if owner != ctl
                    && vp.as_ref().map_or(true, |v| self.player_matches_from(v, owner, ctl, Some(src)))
                    && vt.as_ref().map_or(true, |v| self.token_def_matches(v, &def, owner, src, ctl))
                    && r.condition.as_ref().map_or(true, |c| self.condition_at(c, src, ctl, o.kicked, o.x, &TriggerCtx { player: Some(owner), ..TriggerCtx::default() }))
                {
                    return Some(ctl);
                }
            }
        }
        None
    }

    /// 法术力异能产的法术力被改写（「地改产黑色」「产两倍」）。
    /// 效果（咒语、用堆叠的异能）加的法术力要换成的颜色：只看写明连效果也管的「产法术力」替代（False Dawn）。
    /// `controller` 是加法术力的那个咒语或异能的操控者。
    pub(crate) fn replace_effect_mana(&self, controller: PlayerId, color: usize) -> usize {
        let mut color = color;
        for src in self.ability_sources() {
            if self.chars(src).abilities_removed {
                continue;
            }
            let o = self.obj(src);
            for r in self.repls(src).iter() {
                let ReplEvent::ProduceMana { activator: va, effects: true, .. } = &r.event else { continue };
                if o.zone == Zone::Battlefield && !r.zones.contains(&Zone::Battlefield) {
                    continue;
                }
                if !va.as_ref().map_or(true, |v| self.player_matches_from(v, controller, o.controller, Some(src))) {
                    continue;
                }
                if let ReplAction::ManaSwap(s) = &r.action {
                    let crate::card::ManaProduce::Color(to) = self.finalize_produce(src, &s.to) else { continue };
                    let only_ok = s.only.as_ref().map_or(true, |x| matches!(x, crate::card::ManaProduce::Color(c) if c.index() == color));
                    if only_ok && (!s.colored_only || color < 5) {
                        color = to.index();
                    }
                }
            }
        }
        color
    }

    pub(crate) fn replace_mana_ability(&self, source: ObjectId, mut m: ManaAbility) -> ManaAbility {
        let activator = self.obj(source).controller;
        for src in self.ability_sources() {
            if self.chars(src).abilities_removed {
                continue;
            }
            let o = self.obj(src);
            for r in self.repls(src).iter() {
                let ReplEvent::ProduceMana { card, activator: va, amount, .. } = &r.event else { continue };
                if o.zone == Zone::Battlefield && !r.zones.contains(&Zone::Battlefield) {
                    continue;
                }
                if !card.as_ref().map_or(true, |v| self.card_matches(v, source, src, o.controller)) || !va.as_ref().map_or(true, |v| self.player_matches_from(v, activator, o.controller, Some(src))) {
                    continue;
                }
                if amount.as_ref().is_some_and(|(c, n)| !c.test(m.total() as i32, *n)) {
                    continue;
                }
                match &r.action {
                    ReplAction::Mana { produce, times } => {
                        if let Some(p) = produce {
                            m.merge_symbols();
                            m.produce = p.clone();
                        }
                        // 饱和乘：好几份翻三倍（Doppelgang 复制一排 Nyxbloom Ancient）连乘会溢出回绕成几十亿；封顶见 mana_abilities_of
                        m.amount = m.amount.saturating_mul(*times);
                        // 同一串符号里其余几点也是这条异能产的（「加 {W}{U}{B}{R}{G}」）：一起乘
                        if *times != 1 && m.ext.extra_symbols > 0 {
                            let k = m.ext.extra_symbols as usize;
                            if let Some(then) = m.ext.then.as_mut() {
                                for n in then.nodes.iter_mut().take(k) {
                                    if let crate::card::ability::Effect::AddMana { amount: crate::card::ability::Amount::Fixed(a), .. } = &mut n.effect {
                                        *a = a.saturating_mul(*times as i32);
                                    }
                                }
                            }
                        }
                    }
                    ReplAction::ManaSwap(s) => {
                        // 「选过的颜色」是这个替代效果的来源选的；还没选就不换
                        let to = self.finalize_produce(src, &s.to);
                        if to == crate::card::ManaProduce::Chosen {
                            continue;
                        }
                        let hit = |p: &crate::card::ManaProduce| s.only.as_ref().is_none_or(|x| x == p) && !(s.colored_only && *p == crate::card::ManaProduce::Colorless);
                        // 一串符号（「加 {B}{R}」）：每一点各看换不换；都换的并成一种
                        if let Some(list) = m.symbols() {
                            if list.iter().all(|(p, _)| hit(p)) {
                                m.merge_symbols();
                            } else if matches!(to, crate::card::ManaProduce::Color(_) | crate::card::ManaProduce::Colorless) {
                                let k = m.ext.extra_symbols as usize;
                                for n in m.ext.then.iter_mut().flat_map(|t| t.nodes.iter_mut().take(k)) {
                                    if let crate::card::ability::Effect::AddMana { produce, .. } = &mut n.effect {
                                        if hit(produce) {
                                            *produce = to.clone();
                                        }
                                    }
                                }
                            }
                        }
                        if !hit(&m.produce) {
                            continue;
                        }
                        m.produce = to;
                        if s.exact {
                            m.amount = m.amount.min(1);
                        }
                    }
                    _ => {}
                }
            }
        }
        m
    }

    /// 这个节点的第一件事有几个不同来源的替代效果；两个以上就要问（受影响方，来源列表）。
    /// 问与记答案在 order::replacement（616.1），这里只管「哪些替代效果适用」。
    pub(crate) fn replacement_order_candidates(&self, node: &Node, item: &StackItem) -> Option<(PlayerId, Vec<ObjectId>)> {
        let ask = |list: Vec<(ObjectId, usize)>, who: PlayerId| {
            let mut srcs: Vec<ObjectId> = list.into_iter().map(|(s, _)| s).collect();
            srcs.dedup();
            (srcs.len() >= 2).then_some((who, srcs))
        };
        match &node.effect {
            Effect::DealDamage { to, .. } => {
                let t = *self.who(to, item).first()?;
                let who = match t {
                    Target::Player(p) => p,
                    Target::Object(o) => self.obj(o).controller,
                };
                ask(self.value_repls(&ReplQuery::Damage { source: item.source, target: t, combat: false }), who)
            }
            Effect::GainLife { who, .. } => {
                let p = self.who(who, item).into_iter().find_map(|t| if let Target::Player(p) = t { Some(p) } else { None })?;
                ask(self.value_repls(&ReplQuery::Life { player: p }), p)
            }
            Effect::PutCounter { kind, who, .. } => {
                let c = self.who(who, item).into_iter().find_map(|t| if let Target::Object(o) = t { Some(o) } else { None })?;
                ask(self.value_repls(&ReplQuery::Counter { card: c, kind }), self.obj(c).controller)
            }
            Effect::Token { script, .. } => {
                let def = self.token_def(item.source, script)?;
                ask(self.value_repls(&ReplQuery::Token { player: item.controller, def: &def }), item.controller)
            }
            _ => None,
        }
    }
}

impl Game {
    /// 衍生物进场也是进场（111.1、614.12）：别的永久物「……横置进场」一类的进场替代（Kismet、Blind Obedience、
    /// Authority of the Consuls）同样套在新产生的衍生物上。只认没写来处的（衍生物不是从哪个区来的）。
    pub(crate) fn token_entry_updates(&self, token: ObjectId) -> Vec<(ObjectId, crate::card::Ability)> {
        let mut out = Vec::new();
        for src in self.ability_sources() {
            if src == token || self.chars(src).abilities_removed {
                continue;
            }
            let o = self.obj(src);
            for (idx, r) in self.repls(src).iter().enumerate() {
                let (ReplEvent::Moved { origin: None, destination: Some(d), valid }, ReplAction::Updated(ab)) = (&r.event, &r.action) else { continue };
                if !d.contains(&Zone::Battlefield) || !r.zones.contains(&o.zone) || self.replacing.contains(&(src, idx)) {
                    continue;
                }
                if valid.as_ref().is_some_and(|v| !self.card_matches(v, token, src, o.controller)) {
                    continue;
                }
                if r.condition.as_ref().is_some_and(|c| !self.trx_move_repl_ok(c, src, token, false)) {
                    continue;
                }
                out.push((src, ab.clone()));
            }
        }
        out
    }
}
