//! 特征值与层系统（613）。
//!
//! 每次局面变动告一段落就 [`Game::refresh`] 一次：从印刷值出发，按层（4 类别 → 6 异能 → 7a 特征定义 → 7b 设定
//! → 7c 修改＋指示物）套上全部持续效果。同一层里按依赖（613.8）排序，没有依赖的按时间戳（613.7）。
//! 受影响的对象在效果第一次起作用的那一层定下来，后面各层沿用（613.6）。算好的结果存进缓存，
//! 其他地方只读缓存；离场对象保留离场前最后一份，就是最后已知信息。

use mtg_meter::HashMap;
use std::sync::Arc;

use serde::Serialize;

use crate::card::statics::{Affected, Layer, Mod};
use crate::card::{CardDef, CardType, Defined, Keyword, StaticDef, TypeLine};
use crate::ids::{ObjectId, PlayerId};
use crate::mana::Color;
use crate::state::{Game, Zone};

/// 攻防的封顶：加成一路翻倍（猛击英杰泰瓦连起动二三十次）会冲出 32 位整数、绕成负数，防御力成负、全场一起死。
/// 加数一律走 [`pt_add`]，到顶就停在这儿；留足余量，几十只这样的生物一起造成伤害、总数也不会再溢出。
pub const PT_CAP: i32 = 50_000_000;

/// 往攻防上加一个数，封顶在 ±[`PT_CAP`]。
pub fn pt_add(base: i32, delta: i32) -> i32 {
    base.saturating_add(delta).clamp(-PT_CAP, PT_CAP)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Characteristics {
    pub name: String,
    pub types: TypeLine,
    pub colors: Vec<Color>,
    pub power: Option<i32>,
    pub toughness: Option<i32>,
    pub keywords: Vec<Keyword>,
    /// 第 6 层失去了所有异能（触发、静态、起动都不再起作用）
    pub abilities_removed: bool,
    /// 第 6 层获得的异能
    pub granted: Vec<crate::card::activated::Granted>,
    /// 获得的起动异能各是哪个来源给的（「起动这些获得的异能时可以把法术力当任意颜色用」只管那个来源给的）
    /// 第三项是出处：拿的是哪张牌印着的第几条（`def.activated` 的下标），给人看的原文按它取，不靠「效果一样」去别的牌上猜
    pub gained_from: Vec<(crate::card::Activated, ObjectId, (ObjectId, usize))>,
    /// 失去了异能，但法术力异能留着（Blood Sun）
    pub keep_mana: bool,
    /// 第 6 层失去的卡面起动式异能（下标）
    pub lost_activated: Vec<usize>,
    /// 除了自己的名字，还有所有非传奇生物牌的名字（Spy Kit；比较牌名走 Game::has_name／share_name）
    pub all_creature_names: bool,
}

impl Characteristics {
    pub fn printed(def: &CardDef) -> Characteristics {
        Characteristics {
            name: def.name.clone(),
            types: def.types.clone(),
            colors: if def.keywords.contains(&Keyword::Devoid) { vec![] } else { def.colors.clone() },
            power: def.pt.map(|p| p.0),
            toughness: def.pt.map(|p| p.1),
            keywords: def.keywords.clone(),
            abilities_removed: false,
            granted: vec![],
            gained_from: vec![],
            keep_mana: false,
            lost_activated: vec![],
            all_creature_names: false,
        }
    }

    pub fn has(&self, k: &Keyword) -> bool {
        self.keywords.contains(k)
    }

    /// 这个关键字有几份（触发型关键字每份各触发一次，702.108b 一类）
    pub fn count(&self, k: &Keyword) -> usize {
        self.keywords.iter().filter(|x| *x == k).count()
    }

    pub fn is(&self, t: CardType) -> bool {
        self.types.has(t)
    }

    pub fn has_color(&self, c: Color) -> bool {
        self.colors.contains(&c)
    }
}

/// 一条正在起作用的持续效果（来自静态能力，或结算出来的）。
#[derive(Clone)]
struct Live {
    timestamp: u64,
    /// 静态能力的来源；结算出来的效果没有
    source: Option<ObjectId>,
    controller: PlayerId,
    who: Who,
    mods: Vec<Mod>,
    cda: bool,
}

#[derive(Clone)]
enum Who {
    Static(Affected),
    Fixed(Vec<ObjectId>),
}

impl Game {
    pub fn characteristics(&self, id: ObjectId) -> Arc<Characteristics> {
        self.chars[id.index()].clone()
    }

    pub fn chars(&self, id: ObjectId) -> &Characteristics {
        &self.chars[id.index()]
    }

    pub fn is_creature(&self, id: ObjectId) -> bool {
        self.chars(id).is(CardType::Creature)
    }

    pub fn has_keyword(&self, id: ObjectId, k: &Keyword) -> bool {
        self.chars(id).has(k)
    }

    /// 重算战场上所有永久物的特征值。
    #[track_caller]
    pub fn refresh(&mut self) {
        // 分段计时开着时，按是谁调的各记一笔（查「一步里重算了几遍、哪几遍是白算的」）
        let loc = std::panic::Location::caller();
        let _from = mtg_meter::spans_enabled().then(|| {
            thread_local! { static NAMES: std::cell::RefCell<std::collections::HashMap<(&'static str, u32), &'static str>> = Default::default(); }
            let name = NAMES.with(|n| *n.borrow_mut().entry((loc.file(), loc.line())).or_insert_with(|| Box::leak(format!("重算@{}:{}", loc.file().rsplit(std::path::is_separator).next().unwrap_or(""), loc.line()).into_boxed_str())));
            mtg_meter::span(name)
        });
        mtg_meter::bump(mtg_meter::Work::Refresh);
        let _t = mtg_meter::span("重算层（全部）");
        // 堆叠上的异能配替身对象（能被当目标），见 crate::filter::stack
        let _s = mtg_meter::span("层·堆叠替身");
        self.sync_stack_objects();
        drop(_s);
        // 「直到……离场」的放逐到期还回来
        let _s = mtg_meter::span("层·到期放回");
        self.tail_refresh();
        drop(_s);
        // 第 1 层（复制）与第 2 层（控制权）
        let _s = mtg_meter::span("层·复制与控制权");
        self.fx_refresh();
        drop(_s);
        // 第 3 层（文字改变，613.1c）：改写后的定义换进对象，之后各层照常从它算起
        let _s = mtg_meter::span("层·文字改变");
        self.text_refresh();
        drop(_s);
        // 法术力费用的永久改动（炼金「并入」）：同样换定义，颜色随费用（crate::digital）
        self.cost_refresh();
        let bf = self.battlefield.clone();
        let _s = mtg_meter::span("层·起点");
        let mut cur = self.layer_start(&bf);
        drop(_s);
        let _s = mtg_meter::span("层·收集静态");

        let mut live = Vec::new();
        for id in self.ability_sources() {
            let o = self.obj(id);
            for s in &o.def.statics {
                // 只看出现条件：失去异能由这一遍的第 6 层判（run_layers），不读上一遍缓存的
                // abilities_removed：否则 Humility 这类让自己失去异能的会一遍起作用、一遍不起作用地来回翻
                if !self.granted_static_ok(s, id) {
                    continue;
                }
                if let StaticDef::Continuous { affected, mods, cda } = &s.def {
                    live.push(Live {
                        timestamp: o.timestamp,
                        source: Some(id),
                        controller: o.controller,
                        who: Who::Static(affected.clone()),
                        mods: mods.clone(),
                        cda: *cda,
                    });
                }
            }
        }
        // 咒语在堆叠上时起作用的持续效果（「只要它在堆叠上，每个生物都有……」）
        for (id, s) in self.stx_stack_statics() {
            if let StaticDef::Continuous { affected, mods, cda } = s {
                live.push(Live { timestamp: self.obj(id).timestamp, source: Some(id), controller: self.obj(id).controller, who: Who::Static(affected), mods, cda });
            }
        }
        // 在坟场里起作用的持续效果（crate::statics）
        for (id, s) in self.stx_graveyard_statics() {
            if let StaticDef::Continuous { affected, mods, cda } = s.def {
                live.push(Live { timestamp: self.obj(id).timestamp, source: Some(id), controller: self.obj(id).controller, who: Who::Static(affected), mods, cda });
            }
        }
        for e in &self.effects {
            live.push(Live {
                timestamp: e.timestamp,
                source: None,
                controller: PlayerId(0),
                who: Who::Fixed(e.affected.clone()),
                mods: e.mods.clone(),
                cda: false,
            });
        }
        // 特征定义能力在各区都起作用（604.3）：战场以外的在 stx_offzone_chars 里套

        // 被赋予的持续效果（「所有裂片妖有『……』」）在不在要看第 6 层的结果：先不带它们算一遍，
        // 收集出来当作宿主的静态能力（时间戳取宿主的，613.7a），与别的效果一起按层、按时间戳重算，直到不再变化
        drop(_s);
        let printed_count = live.len();
        let mut granted: Vec<(ObjectId, crate::card::StaticAbility)> = Vec::new();
        for pass in 0..4 {
            // 第一遍直接在起点上算；要带着被赋予的再算一遍时才重建起点（多数局面一遍就定，不必每次复制整张表）
            if pass > 0 {
                cur = self.layer_start(&bf);
            }
            live.truncate(printed_count);
            for (host, s) in &granted {
                let StaticDef::Continuous { affected, mods, cda } = &s.def else { continue };
                let o = self.obj(*host);
                live.push(Live { timestamp: o.timestamp, source: Some(*host), controller: o.controller, who: Who::Static(affected.clone()), mods: mods.clone(), cda: *cda });
            }
            let _s = mtg_meter::span("层·逐层套用");
            self.run_layers(&live, printed_count, &bf, &mut cur);
            drop(_s);
            let _s = mtg_meter::span("层·被赋予的");
            let now = self.granted_continuous(&cur);
            drop(_s);
            if now == granted {
                break;
            }
            granted = now;
        }

        // 7d：攻防互换在指示物之后（613.4d）
        let _s = mtg_meter::span("层·攻防互换");
        self.switch_pt(&mut cur);
        drop(_s);
        let _s = mtg_meter::span("层·写回");
        // 没变的沿用原来那份：不重新分配，局面复制时也还共用
        for (id, c) in cur {
            if *self.chars[id.index()] != c {
                self.chars[id.index()] = Arc::new(c);
            }
        }
        drop(_s);
        self.drop_noncreature_combatants();
        self.drop_broken_soulbonds();
        // 不在战场上的牌被效果给了关键字（返照、延缓），见 crate::statics
        let _s = mtg_meter::span("层·区外特征");
        self.stx_offzone_chars();
        drop(_s);
    }

    /// 506.4：进攻或阻挡中的永久物不再是生物（献力不够的神、乘驾到期的载具、重配挂上去的武具）或成为战役，立即移出战斗：
    /// 不再造成也不再受到战斗伤害。被它挡过的进攻者仍算被阻挡（509.1h）。
    /// 被进攻的鹏洛客或战役不再是鹏洛客／战役时，进攻它的生物同样移出战斗（506.4）。
    fn drop_noncreature_combatants(&mut self) {
        let Some(c) = self.combat.as_ref() else { return };
        let gone = |id: &ObjectId| {
            self.is_on_battlefield(*id) && (!self.chars[id.index()].is(CardType::Creature) || self.chars[id.index()].is(CardType::Battle))
        };
        let bad_def = |def: &crate::state::Target| match def {
            crate::state::Target::Object(o) => {
                !self.is_on_battlefield(*o) || (!self.chars[o.index()].is(CardType::Planeswalker) && !self.chars[o.index()].is(CardType::Battle))
            }
            crate::state::Target::Player(_) => false,
        };
        if !c.attackers.iter().any(|(a, d)| gone(a) || bad_def(d)) && !c.blocks.iter().any(|(b, _)| gone(b)) {
            return;
        }
        let out: Vec<ObjectId> = c
            .attackers
            .iter()
            .filter(|(a, d)| gone(a) || bad_def(d))
            .map(|(a, _)| *a)
            .chain(c.blocks.iter().map(|(b, _)| *b).filter(|id| gone(id)))
            .collect();
        if let Some(c) = self.combat.as_mut() {
            c.attackers.retain(|(a, _)| !out.contains(a));
            c.blocks.retain(|(b, a)| !out.contains(b) && !out.contains(a));
        }
    }

    /// 702.95e：结缘的双方只要任一方不再是生物、离开战场或操控者不再相同，立即永久解除结对（不再恢复）。
    /// 702.26d：相位离开不算离开战场、不改操控者也不算不再是生物，保留 `paired`（相位离开期间 `paired_with` 返回 None）。
    fn drop_broken_soulbonds(&mut self) {
        let mut clear = Vec::new();
        for &id in &self.battlefield {
            let o = self.obj(id);
            let Some(p) = o.ext.paired else { continue };
            let q = self.obj(p);
            let broken = match q.zone {
                Zone::Battlefield => {
                    q.ext.paired != Some(id)
                        || q.controller != o.controller
                        || !self.chars[id.index()].is(CardType::Creature)
                        || !self.chars[p.index()].is(CardType::Creature)
                }
                // 另一方相位离开时只查当前还在场这一方是否不再是生物或操控者已变
                Zone::PhasedOut => q.ext.paired != Some(id) || q.controller != o.controller || !self.chars[id.index()].is(CardType::Creature),
                _ => true,
            };
            if broken {
                clear.push((id, p));
            }
        }
        for (a, b) in clear {
            self.obj_mut(a).ext.paired = None;
            if self.obj(b).ext.paired == Some(a) {
                self.obj_mut(b).ext.paired = None;
            }
        }
    }

    /// 持戒者（还由那位牌手操控、还是生物）在第 4 层得到传奇超类别。
    fn ring_bearers_legendary(&self, cur: &mut HashMap<ObjectId, Characteristics>) {
        for (p, r) in &self.seat.ring {
            let Some(b) = r.bearer.filter(|_| r.level >= 1) else { continue };
            if self.obj(b).controller != *p {
                continue;
            }
            if let Some(c) = cur.get_mut(&b) {
                if c.types.has(CardType::Creature) && !c.types.has_supertype(crate::card::Supertype::Legendary) {
                    c.types.supertypes.push(crate::card::Supertype::Legendary);
                }
            }
        }
    }

    /// 层系统的起点：战场上每个永久物的印刷特征（迫临中的不是生物）。
    fn layer_start(&self, bf: &[ObjectId]) -> HashMap<ObjectId, Characteristics> {
        let mut cur: HashMap<ObjectId, Characteristics> = HashMap::default();
        cur.reserve(bf.len());
        for &id in bf {
            let mut c = Characteristics::printed(&self.obj(id).def);
            if self.impending_not_creature(id) {
                c.types.types.retain(|t| *t != CardType::Creature);
            }
            cur.insert(id, c);
        }
        cur
    }

    /// 按层套上全部持续效果。`live` 里下标从 `granted_from` 起的是被赋予的（宿主失去异能也照样起作用）。
    fn run_layers(&mut self, live: &[Live], granted_from: usize, bf: &[ObjectId], cur: &mut HashMap<ObjectId, Characteristics>) {
        let mut locked: HashMap<usize, Vec<ObjectId>> = HashMap::default();
        // 第 6 层里拿掉过异能的对象 → 最晚那条的时间戳
        let mut stripped_at: HashMap<ObjectId, u64> = HashMap::default();
        for layer in Layer::ALL {
            // 关键字指示物给的关键字（122.1b）
            let _p = mtg_meter::span("套用·每层前的全场过一遍");
            if layer == Layer::Ability {
                self.tail_keyword_counters(cur);
                self.shared_counters(cur, false);
                // 贴纸的异能（第 6 层，Unfinity CR 123）
                self.sticker_abilities_layer(cur);
                // 法力结：失去其他异能、只有那条法术力异能（crate::rule_counters）
                self.rc_manabond_abilities(cur);
            }
            if layer == Layer::SetPt {
                // 攻防贴纸设定基础攻防（第 7b 层，CR 123.3d）
                self.sticker_pt_layer(cur);
            }
            if layer == Layer::Type {
                self.rc_manabond_types(cur);
            }
            // 魔戒的第一项：你的持戒者是传奇（701.54c，徽记的类别改变效果）
            if layer == Layer::Type {
                self.ring_bearers_legendary(cur);
            }
            // 第 7 层开始前：变成生物但没有印刷攻防、也没被设定的（Luxior 佩带的鹏洛客、变成生物的神器），
            // 攻防按 0/0 起算，之后的 +X/+X 与指示物照常加上去：不然加成全被跳过，按 0/0 死掉
            if layer == Layer::Cda {
                for c in cur.values_mut() {
                    if c.is(CardType::Creature) {
                        c.power.get_or_insert(0);
                        c.toughness.get_or_insert(0);
                    }
                }
            }
            drop(_p);
            let _p = mtg_meter::span("套用·挑本层效果与依赖排序");
            let in_layer: Vec<usize> = (0..live.len())
                .filter(|&i| {
                    let l = &live[i];
                    if layer == Layer::Cda {
                        l.cda
                    } else {
                        !l.cda && l.mods.iter().any(|m| m.layer() == layer)
                    }
                })
                .collect();
            let order = self.dependency_order(live, &in_layer, layer, cur);
            drop(_p);
            for i in order {
                let l = &live[i];
                // 来源在第 6 层失去了异能，它卡面的静态能力在之后各层不再起作用：
                // 除非这条效果在前面的层已经开始起作用（613.6：已开始的照样作用到底，Humility 让自己也变 1/1）
                // 第 4 层里来源先被设定成基本地类别而失去异能的（305.7，血月下的乌尔博格）：这条已经不存在了（613.8a）
                // 第 6 层同理：依赖排序已让「失去所有异能」先套，自己那条「有威慑」不能再套上去、锁住后连 7c 的 +2/+2 一起留下
                // （10-29 欧扣把 Carnage Interpreter 变麋鹿，还剩 +2/+2 和威慑）
                if let Some(src) = l.source {
                    if i < granted_from && (layer >= Layer::Ability || layer == Layer::Type) && !locked.contains_key(&i) && cur.get(&src).is_some_and(|c| c.abilities_removed) {
                        continue;
                    }
                }
                let set = match locked.get(&i) {
                    Some(s) => s.clone(),
                    None => {
                        let _p = mtg_meter::span("套用·找受影响的");
                        let s = self.affected_set(l, cur);
                        locked.insert(i, s.clone());
                        s
                    }
                };
                let _p = mtg_meter::span("套用·改特征");
                let reads_others = layer == Layer::Ability && has_gain_abilities(&l.mods);
                let snap = reads_others.then(|| cur.clone());
                for id in set {
                    if let Some(c) = cur.get_mut(&id) {
                        let before = (layer == Layer::Ability && !self.tail.counter_stamps.is_empty()).then(|| (c.abilities_removed, c.keywords.len()));
                        self.apply_mods(l, layer, id, c, snap.as_ref());
                        // 这条拿掉了异能／关键字：记下它的时间戳，比它晚放上的关键字指示物在本层末尾补回（613.7）
                        if let Some((removed, n)) = before {
                            if (c.abilities_removed && !removed) || c.keywords.len() < n {
                                let e = stripped_at.entry(id).or_insert(0);
                                *e = (*e).max(l.timestamp);
                            }
                        }
                    }
                }
            }
            if layer == Layer::Ability && !stripped_at.is_empty() {
                self.tail_late_keyword_counters(cur, &stripped_at);
            }
            let _p = mtg_meter::span("套用·层尾（基础攻防、指示物）");
            if layer == Layer::SetPt {
                self.flt_base_snapshot(cur);
            }
            if layer == Layer::ModifyPt {
                // 7c 也包括指示物（613.4c）
                for &id in bf {
                    // +1/+1、-1/-1 之外还有 +2/+0、-0/-1 这类（CounterKind::pt_delta）
                    let (dp, dt) = self.obj(id).counters.iter().filter_map(|(k, &n)| k.pt_delta().map(|(p, t)| (p.saturating_mul(n), t.saturating_mul(n)))).fold((0i32, 0i32), |a, b| (a.0.saturating_add(b.0), a.1.saturating_add(b.1)));
                    if let Some(c) = cur.get_mut(&id) {
                        if let (Some(p), Some(t)) = (c.power.as_mut(), c.toughness.as_mut()) {
                            *p = pt_add(*p, dp);
                            *t = pt_add(*t, dt);
                        }
                    }
                }
                self.shared_counters(cur, true);
                // 武具上的磨练指示物（crate::rule_counters）
                self.rc_hone_power(bf, cur);
            }
        }
    }

    /// 同一层里：A 依赖 B ＝ 先套 B 会改变 A 作用于哪些对象（613.8a）。依赖的排在后面；循环或没依赖按时间戳。
    fn dependency_order(&self, live: &[Live], ids: &[usize], layer: Layer, cur: &HashMap<ObjectId, Characteristics>) -> Vec<usize> {
        use std::cell::RefCell;
        use std::rc::Rc;
        // 只有类别层和异能层会互相改变作用范围；其余层按时间戳（排法在 order::layers）
        let dependent_layer = matches!(layer, Layer::Type | Layer::Ability);
        // 一模一样的效果归一组（同一张牌的几十份复制品，Doppelgang 复制一排 Combine Chrysalis）：作用于谁、改成什么都不看来源，
        // 组里谁对谁都一样：「依不依赖」按组对只判一次，「先套 B 改了谁」「A 原来作用于谁」按组各算一次。
        // 以前逐对判，k 份复制品就是 k² 次全场试算（10-16 史迹对打：一次重算层 0.75 毫秒，九成在这）
        let rep: HashMap<usize, usize> = if dependent_layer {
            let mut reps: Vec<usize> = Vec::new();
            ids.iter().map(|&i| {
                let r = if source_free(&live[i]) { reps.iter().copied().find(|&r| same_effect(&live[r], &live[i])) } else { None };
                let r = r.unwrap_or_else(|| {
                    if source_free(&live[i]) {
                        reps.push(i);
                    }
                    i
                });
                (i, r)
            }).collect()
        } else {
            HashMap::default()
        };
        let rep_of = |i: usize| rep.get(&i).copied().unwrap_or(i);
        let none = HashMap::default();
        let before_memo: RefCell<HashMap<usize, Rc<Vec<ObjectId>>>> = RefCell::default();
        let changed_memo: RefCell<HashMap<usize, Rc<HashMap<ObjectId, Characteristics>>>> = RefCell::default();
        let affect_memo: RefCell<HashMap<(usize, usize), bool>> = RefCell::default();
        let before_of = |a: usize| -> Rc<Vec<ObjectId>> {
            let r = rep_of(a);
            if let Some(v) = before_memo.borrow().get(&r) {
                return v.clone();
            }
            let v = Rc::new(self.affected_set_over(&live[r], cur, &none));
            before_memo.borrow_mut().insert(r, v.clone());
            v
        };
        // 试着先套 B：只把 B 改到的那几个对象抄一份来改（`changed`），其余照旧读 `cur`。
        // 以前是把整张特征表深拷贝一份：场上几百个永久物、类别层和异能层各有两三条静态能力时，
        // 每重算一遍层就要拷好几遍全场，占了重算的大半
        let changed_of = |b: usize| -> Rc<HashMap<ObjectId, Characteristics>> {
            let r = rep_of(b);
            if let Some(v) = changed_memo.borrow().get(&r) {
                return v.clone();
            }
            let mut changed: HashMap<ObjectId, Characteristics> = HashMap::default();
            for id in self.affected_set_over(&live[r], cur, &none) {
                if let Some(c) = cur.get(&id) {
                    let mut c = c.clone();
                    self.apply_mods(&live[r], layer, id, &mut c, Some(cur));
                    changed.insert(id, c);
                }
            }
            let v = Rc::new(changed);
            changed_memo.borrow_mut().insert(r, v.clone());
            v
        };
        let depends = |a: usize, b: usize| -> bool {
            if !dependent_layer {
                return false;
            }
            let changed = changed_of(b);
            // 先套 B 会让 A 的来源失去这条异能（613.8a「改变它是否存在」）：按 A 自己的来源逐个看
            let lost_in = |c: Option<&Characteristics>| c.is_some_and(|c| c.abilities_removed);
            if let Some(s) = live[a].source {
                if lost_in(changed.get(&s).or_else(|| cur.get(&s))) && !lost_in(cur.get(&s)) {
                    return true;
                }
            }
            // 613.8a「改变它做什么」：A 通过 GainAbilitiesOf 复制战场上（或点名）对象的异能，
            // 先套 B 会改变这些候选对象在第 6 层拥有的异能（如残暴拟偶马文／水银元素依赖梅西尔）
            if layer == Layer::Ability && has_gain_abilities(&live[a].mods) {
                if self.gain_abilities_depends_on(&live[a], cur, &changed) {
                    return true;
                }
            }
            let (ra, rb) = (rep_of(a), rep_of(b));
            let grouped = ra != a || rb != b || (source_free(&live[a]) && source_free(&live[b]));
            if grouped {
                if let Some(&v) = affect_memo.borrow().get(&(ra, rb)) {
                    return v;
                }
            }
            let v = self.affected_set_over(&live[ra], cur, &changed) != *before_of(a);
            if grouped {
                affect_memo.borrow_mut().insert((ra, rb), v);
            }
            v
        };
        // 作用于固定一组对象的（结算出来的效果）不会因别的效果改变作用范围；
        // 但 GainAbilitiesOf 即使作用于固定对象（水银元素），也会因目标的异能变化而改变「做什么」（613.8a）
        let can_depend = |a: usize| dependent_layer && (matches!(live[a].who, Who::Static(_)) || (layer == Layer::Ability && has_gain_abilities(&live[a].mods)));
        crate::order::layer_order(ids, |i| live[i].timestamp, can_depend, depends)
    }

    /// 613.8a：带有 `TailMod::GainAbilitiesOf` 的效果是否因 `changed` 中某些永久物异能变化而改变其赋予结果。
    fn gain_abilities_depends_on(&self, l: &Live, cur: &HashMap<ObjectId, Characteristics>, changed: &HashMap<ObjectId, Characteristics>) -> bool {
        let Some(src) = l.source else { return false };
        let ctl = l.controller;
        for m in &l.mods {
            let Mod::Tail(t) = m else { continue };
            let crate::card::effects::misc::TailMod::GainAbilitiesOf { valid, zones, more, .. } = t.as_ref() else { continue };
            let reads_bf = more.defined.is_some() || zones.contains(&Zone::Battlefield);
            if !reads_bf {
                continue;
            }
            let defined_ids: Option<Vec<ObjectId>> = more.defined.as_ref().map(|d| {
                let who = crate::card::Who::Defined(d.clone());
                self.who_at(&who, src, ctl, 0, &crate::state::TriggerCtx::default())
                    .into_iter()
                    .filter_map(|t| if let crate::state::Target::Object(o) = t { Some(o) } else { None })
                    .collect()
            });
            for (&o, after) in changed {
                if o == src && more.defined.is_none() {
                    continue;
                }
                if let Some(ids) = &defined_ids {
                    if !ids.contains(&o) {
                        continue;
                    }
                }
                if !self.card_matches_with(valid, o, src, ctl, Some(after)) {
                    continue;
                }
                let Some(before) = cur.get(&o) else { continue };
                if after.granted != before.granted || after.abilities_removed != before.abilities_removed || after.lost_activated != before.lost_activated {
                    return true;
                }
            }
        }
        false
    }

    fn affected_set(&self, l: &Live, cur: &HashMap<ObjectId, Characteristics>) -> Vec<ObjectId> {
        self.affected_set_over(l, cur, &HashMap::default())
    }

    /// 这条效果作用于谁。对象的特征先看 `changed`（试算时改过的那几个），没有再看 `cur`；有哪些对象以 `cur` 为准。
    fn affected_set_over(&self, l: &Live, cur: &HashMap<ObjectId, Characteristics>, changed: &HashMap<ObjectId, Characteristics>) -> Vec<ObjectId> {
        match &l.who {
            Who::Fixed(ids) => ids.iter().copied().filter(|id| cur.contains_key(id)).collect(),
            Who::Static(a) => {
                let src = l.source.expect("静态能力有来源");
                let base: Vec<ObjectId> = match &a.defined {
                    Some(Defined::Itself) => vec![src],
                    Some(Defined::Mem(crate::card::effects::flow::MemRef::EffectSource)) => vec![self.effect_host(src)],
                    Some(Defined::Enchanted) | Some(Defined::Equipped) => self.obj(src).attached_to.into_iter().collect(),
                    _ => cur.keys().copied().collect(),
                };
                let mut out: Vec<ObjectId> = base
                    .into_iter()
                    .filter(|id| cur.contains_key(id))
                    .filter(|&id| match &a.valid {
                        None => true,
                        Some(v) => self.card_matches_with(v, id, src, l.controller, changed.get(&id).or_else(|| cur.get(&id))),
                    })
                    .collect();
                out.sort();
                out
            }
        }
    }

    fn apply_mods(&self, l: &Live, layer: Layer, id: ObjectId, c: &mut Characteristics, cur: Option<&HashMap<ObjectId, Characteristics>>) {
        let src = l.source;
        let ctl = l.controller;
        for m in &l.mods {
            let this_layer = if l.cda { Layer::Cda } else { m.layer() };
            if this_layer != layer {
                continue;
            }
            match m {
                Mod::AddType(t) => {
                    if !c.types.types.contains(t) {
                        c.types.types.push(*t);
                    }
                }
                Mod::AddSubtype(s) => {
                    if !c.types.has_subtype(s) {
                        c.types.subtypes.push(s.clone());
                    }
                }
                Mod::SetColor(cols) => c.colors = cols.clone(),
                Mod::SetChosenColor => c.colors = src.and_then(|s| self.memory(s)).map(|m| m.chosen_colors.clone()).unwrap_or_default(),
                Mod::SetCommanderColor => {
                    if let Some(col) = src.and_then(|s| self.commander_color(s)) {
                        c.colors = vec![col];
                    }
                }
                Mod::RemoveCreatureTypes => c.types.subtypes.retain(|s| !crate::filter::valid::is_creature_type(s)),
                // 用时才定的、关键字族（crate::keywords::dynamic）
                Mod::AddKeyword(crate::card::Keyword::Dyn(d)) => self.dyn_keywords(d, src, ctl, c),
                // 给出保护的那张牌赋予时记下来：「这个效果不移除……」的例外认它，
                // 筛选里的「所选颜色」（Benevolent Blessing、Pentarch Ward）也看它的记忆，不是看被保护的生物
                Mod::AddKeyword(crate::card::Keyword::ProtectionFrom(v, spare)) if src.is_some() && spare.as_ref().is_none_or(|s| s.host.is_none()) => {
                    let what = spare.as_ref().map_or(crate::card::keyword::SpareWhat::Nothing, |s| s.what.clone());
                    let spare = crate::card::keyword::ProtSpare { what, host: src };
                    c.keywords.push(crate::card::Keyword::ProtectionFrom(v.clone(), Some(Box::new(spare))));
                }
                Mod::AddKeyword(k) => c.keywords.push(k.clone()),
                Mod::RemoveKeyword(crate::card::Keyword::Family(f)) => c.keywords.retain(|x| !f.matches(x)),
                Mod::RemoveKeyword(k) => c.keywords.retain(|x| x != k),
                // 第 2 层在 objfx::fx 里套
                Mod::GainControl | Mod::GainControlMonarch | Mod::Goad => {}
                Mod::RemoveAllAbilities => {
                    c.keywords.clear();
                    c.granted.clear();
                    c.gained_from.clear();
                    c.abilities_removed = true;
                    c.keep_mana = false;
                }
                Mod::Grant(g) => c.granted.push((**g).clone()),
                Mod::SetPower(a) => c.power = Some(self.eval_layer_amount(a, src, ctl, id)),
                Mod::SetToughness(a) => c.toughness = Some(self.eval_layer_amount(a, src, ctl, id)),
                Mod::AddPower(a) => {
                    let n = self.eval_layer_amount(a, src, ctl, id);
                    if let Some(p) = c.power.as_mut() {
                        *p = pt_add(*p, n);
                    }
                }
                Mod::AddToughness(a) => {
                    let n = self.eval_layer_amount(a, src, ctl, id);
                    if let Some(t) = c.toughness.as_mut() {
                        *t = pt_add(*t, n);
                    }
                }
                Mod::Tail(t) => self.apply_tail_mod(t, c, src, ctl, cur),
                Mod::Stx(m) => crate::statics::apply_stx_mod(m, c),
                Mod::Fxp(f) => crate::effects::params::apply_mod(f, c),
            }
        }
        if layer == Layer::Type && sets_basic_land_type(&l.mods) && c.types.has(CardType::Land) {
            // 305.7：设定地的类别为基本地类别，它失去规则叙述给的异能（血月下的乌尔博格、散布海洋），
            // 只剩新地类别自带的法术力异能；别的效果之后赋予的照样有
            c.keywords.clear();
            c.granted.clear();
            c.gained_from.clear();
            c.abilities_removed = true;
            c.keep_mana = false;
        }
    }

    /// 这一遍算完后，永久物获得的持续效果类静态能力（出现条件此刻成立的）：(宿主, 那条静态能力)。
    fn granted_continuous(&self, cur: &HashMap<ObjectId, Characteristics>) -> Vec<(ObjectId, crate::card::StaticAbility)> {
        let mut hosts: Vec<ObjectId> = cur.keys().copied().collect();
        hosts.sort();
        let mut out = Vec::new();
        for host in hosts {
            for g in &cur[&host].granted {
                let crate::card::activated::Granted::Static(s) = g else { continue };
                if matches!(s.def, StaticDef::Continuous { .. }) && self.granted_static_ok(s, host) {
                    out.push((host, s.clone()));
                }
            }
        }
        out
    }
}

/// 这条效果「设定地类别」（去掉原有地类别、换成基本地类别，305.7）。
pub(super) fn sets_basic_land_type(mods: &[Mod]) -> bool {
    let removes = mods.iter().any(|m| matches!(m, Mod::Tail(t) if matches!(**t, crate::card::effects::misc::TailMod::RemoveLandTypes)));
    removes && mods.iter().any(|m| matches!(m, Mod::AddSubtype(s) if Color::of_basic_land_type(s).is_some()))
}

/// 这条效果作用于谁、改成什么都不看来源：作用条件只写类别、颜色、谁操控这类与来源无关的属性，改动只是加减类别、颜色、关键字。
/// 这样的两条效果内容相同就可以互换（见 dependency_order 的分组）。拿不准的一律不算（逐对照旧判）。
fn source_free(l: &Live) -> bool {
    use crate::card::filter::valid::Prop;
    fn prop_ok(p: &Prop) -> bool {
        match p {
            Prop::YouCtrl | Prop::OppCtrl | Prop::YouOwn | Prop::OppOwn | Prop::Type(_) | Prop::NonType(_) | Prop::Subtype(_) | Prop::NonSubtype(_)
            | Prop::Supertype(_) | Prop::NonSupertype(_) | Prop::Color(_) | Prop::NonColor(_) | Prop::Colorless | Prop::Multicolor
            | Prop::Attacking | Prop::Blocking | Prop::Tapped | Prop::Untapped | Prop::Token | Prop::NonToken | Prop::With(_) | Prop::Without(_)
            | Prop::Power(..) | Prop::Toughness(..) | Prop::Cmc(..) | Prop::Kicked | Prop::Unblocked => true,
            Prop::Not(inner) => prop_ok(inner),
            _ => false,
        }
    }
    let Who::Static(a) = &l.who else { return false };
    a.defined.is_none()
        && !l.cda
        && a.valid.as_ref().is_none_or(|v| v.alts.iter().all(|alt| alt.props.iter().all(prop_ok)))
        && l.mods.iter().all(|m| matches!(m, Mod::AddType(_) | Mod::AddSubtype(_) | Mod::RemoveCreatureTypes | Mod::SetColor(_)
            | Mod::AddKeyword(_) | Mod::RemoveKeyword(_) | Mod::RemoveAllAbilities))
}

/// 两条与来源无关的效果内容相同：同一个操控者、同样的作用条件、同样的改动。
fn same_effect(a: &Live, b: &Live) -> bool {
    let (Who::Static(x), Who::Static(y)) = (&a.who, &b.who) else { return false };
    a.controller == b.controller && a.mods == b.mods && x.valid == y.valid && x.defined == y.defined
}

fn has_gain_abilities(mods: &[Mod]) -> bool {
    mods.iter().any(|m| matches!(m, Mod::Tail(t) if matches!(**t, crate::card::effects::misc::TailMod::GainAbilitiesOf { .. })))
}

