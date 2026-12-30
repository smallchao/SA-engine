//! 费用（118、601.2f–h）：法术力的自动付费方案（混血、菲瑞克西亚、雪、召集、即兴、掘穴），
//! 法术力以外各项费用的挑牌、校验与支付，以及结算中途「付不付」的费用闸门（除非……、结界守护、可选费用）。

use crate::card::filter::valid::ValidExpr;
use crate::card::{CardType, Cost, CostPart, Keyword, ManaProduce, Supertype, Who};
use crate::decision::{Action, Choices, Decision, EngineError, Purpose};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::mana::{Color, ManaCost, ManaPool, Shard};
use crate::pipeline::MoveOpts;
use crate::state::{Game, StackItem, Target, Zone};

/// 费用闸门走了一步：要问人，或者结束了（付了没有）。
pub(crate) enum GateStep {
    Ask(Decision),
    Done(bool),
}

/// 付法术力时允许的额外手段。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PayOpts {
    /// 菲瑞克西亚符号里用 2 点生命付的个数
    pub phyrexian_life: u32,
    /// 召集（702.51）：横置生物，每个付 {1} 或它颜色的一点
    pub convoke: bool,
    /// 召集时尽量别横的生物（`Choices::convoke_keep`）；不横它们付不起时照常可横
    pub convoke_keep: Vec<ObjectId>,
    /// 即兴（702.126）：横置神器，每个付 {1}
    pub improvise: bool,
    /// 掘穴（702.66）：从坟场放逐牌，每张付 {1}
    pub delve: bool,
    /// 在为哪个咒语付费（有用途限制的法术力要看）
    pub spell: Option<ObjectId>,
    /// 水弯：通用法术力里最多这么多点可以横置你的神器、生物来付（crate::casting::variable_costs）
    pub waterbend: u32,
    /// 上面那种付法只能横置生物（`TapCreaturesForMana$`）
    pub waterbend_creatures_only: bool,
    /// 在为哪条起动式异能付费：(来源, 第几条)（有用途限制的法术力要看）
    pub activation: Option<(ObjectId, usize)>,
    /// 在为哪条法术力异能付费：(来源, `mana_abilities_of` 里第几条)。法术力异能也是起动式异能（605.1a），
    /// 「只能用来起动异能」的法术力付得了它的费用（沉没城塞的两点付尼克索斯的 {2}）
    pub mana_ability: Option<(ObjectId, usize)>,
    /// 只能用这些来源产的法术力（替代费用写的「只能用宝物产的法术力」，crate::statics）
    pub mana_from: Option<crate::card::ValidExpr>,
    /// 同一笔费用里法术力以外另付的生命（`PayLife<n>`）：和菲瑞克西亚符号、横置来源另付的生命合起来，总数得付得起（119.4）
    pub other_life: u32,
    /// 池里只许用这几点（下标，`Choices::pool_picks`）；None＝池里能用的都可以用
    pub pool_only: Option<Vec<usize>>,
    /// 这个咒语是面朝下施放的（变身、伪装）：「只能用来施放面朝下的咒语」的法术力要看，付费时牌还没翻过去
    pub face_down: bool,
    /// 施放的是哪一面（`Choices::face`）：牌还没上堆叠时「只能用来施放瞬间或法术」按这一面判，手里的历险牌是生物，历险那半是法术
    pub face: Option<usize>,
    /// 花色条件凑不齐时先凑这种颜色（`Choices::spend_prefer`）
    pub spend_prefer: Option<Color>,
}

/// 一份付费方案：从池里用哪几点、横置哪些法术力来源，以及召集、掘穴、菲瑞克西亚这些替代付法。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Payment {
    /// 池里用的各颜色点数（由 `pool` 数出来）
    pub from_pool: [u32; 6],
    /// 池里用的是哪几点（池的下标）
    pub pool: Vec<usize>,
    /// (来源, 用它的第几条法术力异能, 产出的颜色；None＝无色)
    pub tap: Vec<(ObjectId, usize, Option<Color>)>,
    /// 菲瑞克西亚符号付掉的生命
    pub life: u32,
    /// 召集、即兴横置的永久物
    pub tap_for_cost: Vec<ObjectId>,
    /// 掘穴放逐的坟场牌
    pub delve: Vec<ObjectId>,
    /// 替 X 付的：池里的哪几点（池的下标）、横置的第几个来源（`tap` 的下标）
    pub x_pool: Vec<usize>,
    pub x_tap: Vec<usize>,
    /// 付之前先起动的法术力异能（来源, 第几条, 颜色），产的进池再由上面几项付（crate::casting::pay_search）
    pub pre: Vec<(ObjectId, usize, Option<Color>)>,
    /// `pre` 每一步费用里挑牌牺牲的那几问各挑了哪几张（只拿衍生物，crate::casting::pay_search::auto_pick_mana_cost）
    pub pre_picks: Vec<Vec<Vec<ObjectId>>>,
    /// `pre` 每一步「起动后再分」的那几点各分给了哪色（滤色地出 {W}{U}；没有这一问的是 None，crate::casting::mana_produce::auto_split_mana_combo）
    pub pre_splits: Vec<Option<Vec<i32>>>,
}

/// 快速方案的摊子（[`Game::pay_layout`]）：要付的需求和能用的单位；最优付法在上面换单位重配（crate::casting::pay_value）。
#[derive(Clone, Debug)]
pub(crate) struct Layout {
    pub(crate) reqs: Vec<Req>,
    /// 替 X 付的那几项需求
    x_reqs: Vec<usize>,
    pub(crate) generic: u32,
    life: u32,
    pub(crate) units: Vec<Unit>,
    /// 「不能付通用」的法术力异能：(来源, 第几条)
    no_generic: Vec<(ObjectId, usize)>,
    /// 每个单位各条法术力异能要疼几点：(第几条, 疼几点)
    pub(crate) pains: Vec<Vec<(usize, u32)>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Req {
    /// 颜色集合（位掩码，按 Color::index）
    Colors(u8),
    Colorless,
    Snow,
}

#[derive(Clone, Debug)]
pub(crate) enum Unit {
    /// 池里的一点：(池的下标, 颜色下标, 雪境来源产的)
    Pool(usize, usize, bool),
    /// 横置产法术力的来源；`convoke` 非空时同一生物也可改用召集横置（702.51，只单选其一，不会重复横置）
    Tap { id: ObjectId, abilities: Vec<(usize, ManaProduce)>, snow: bool, convoke: Option<u8> },
    Convoke { id: ObjectId, colors: u8 },
    Improvise(ObjectId),
    Delve(ObjectId),
    /// 水弯横置的神器或生物（只付通用）
    Waterbend(ObjectId),
}

/// `Unit::Tap` 用召集方式横置生物而不是起动其法术力异能时占用的伪异能下标。
const CONVOKE_IDX: usize = usize::MAX;

fn mask(c: Color) -> u8 {
    1 << c.index()
}

/// 粗算一笔费用的需求（最优付法看「付完剩下的来源还施放得了哪些牌」用）：菲瑞克西亚符号按付生命算、{2/W} 按有色算、X 取 0。
pub(crate) fn rough_reqs(cost: &ManaCost) -> (Vec<Req>, u32) {
    let mut reqs = Vec::new();
    for c in Color::ALL {
        reqs.extend(std::iter::repeat(Req::Colors(mask(c))).take(cost.colored[c.index()] as usize));
    }
    reqs.extend(std::iter::repeat(Req::Colorless).take(cost.colorless as usize));
    reqs.extend(std::iter::repeat(Req::Snow).take(cost.snow as usize));
    for s in &cost.shards {
        match s {
            Shard::Hybrid(a, b) => reqs.push(Req::Colors(mask(*a) | mask(*b))),
            Shard::TwoOr(c) => reqs.push(Req::Colors(mask(*c))),
            Shard::Phyrexian(_) | Shard::PhyrexianHybrid(..) => {}
            Shard::ColorlessOr(c) => reqs.push(Req::Colors(mask(*c) | COLORLESS_OK)),
        }
    }
    (reqs, cost.generic)
}

/// 单位能产哪几种颜色（位掩码，最优付法比「剩下的还能出几种颜色」用）。
pub(crate) fn unit_colors(u: &Unit) -> u8 {
    match u {
        Unit::Pool(_, i, _) if *i < 5 => 1 << i,
        Unit::Tap { abilities, convoke, .. } => {
            let from_mana = Color::ALL.into_iter().filter(|&c| abilities.iter().any(|(_, p)| p.can_make(Some(c)))).fold(0, |m, c| m | mask(c));
            from_mana | convoke.unwrap_or(0)
        }
        _ => 0,
    }
}

/// 这个方案花掉的各色点数（汇流、坚毅看的）。
fn payment_spent(p: &Payment) -> [u32; 5] {
    let mut spent = [0u32; 5];
    spent.iter_mut().zip(p.from_pool).for_each(|(s, n)| *s = n);
    for c in p.tap.iter().filter_map(|t| t.2) {
        spent[c.index()] += 1;
    }
    spent
}

/// 这个方案要动几个场上／坟场的来源（一次产几点的只算一个）。
fn payment_sources(p: &Payment) -> i64 {
    let mut tapped: Vec<ObjectId> = p.tap.iter().map(|t| t.0).collect();
    tapped.sort();
    tapped.dedup();
    (tapped.len() + p.tap_for_cost.len() + p.delve.len()) as i64
}

/// 颜色需求里「也可以用无色付」的那一位（{C/W}）。
const COLORLESS_OK: u8 = 1 << 5;
/// 颜色需求里「雪境来源产的任意法术力也行」的那一位（ManaCost::snow_any）。
const SNOW_OK: u8 = 1 << 6;

thread_local! {
    /// 快速方案里「一次产几点」只认产固定颜色的那条（第二遍，见 plan_payment_fresh）
    static MULTI_FIXED_ONLY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

struct MultiFixedOnly(bool);
impl MultiFixedOnly {
    fn enter(v: bool) -> MultiFixedOnly {
        MultiFixedOnly(MULTI_FIXED_ONLY.with(|f| f.replace(v)))
    }
}
impl Drop for MultiFixedOnly {
    fn drop(&mut self) {
        MULTI_FIXED_ONLY.with(|f| f.set(self.0));
    }
}

/// 这笔费用里有几项有色／无色需求能用 `p` 产的法术力付（不算通用）。
fn reqs_fit(reqs: &[Req], p: &ManaProduce) -> u32 {
    reqs.iter()
        .filter(|r| match (r, p) {
            (Req::Colors(m), ManaProduce::Color(c)) => m & mask(*c) != 0,
            (Req::Colors(m), ManaProduce::Colorless) => m & COLORLESS_OK != 0,
            (Req::Colorless, ManaProduce::Colorless) => true,
            _ => false,
        })
        .count() as u32
}

impl Unit {
    /// 这个单位能不能付这项需求；能的话产出什么颜色（None＝无色或通用）以及用哪条异能。
    pub(crate) fn fits(&self, r: Req) -> Option<(usize, Option<Color>)> {
        match (self, r) {
            (Unit::Pool(_, i, _), Req::Colors(m)) if *i < 5 && m & (1 << i) != 0 => Some((0, Some(Color::ALL[*i]))),
            // 需求里第 5 位＝也可以用无色付（{C/W}）
            (Unit::Pool(_, i, _), Req::Colors(m)) if *i == ManaPool::COLORLESS && m & COLORLESS_OK != 0 => Some((0, None)),
            (Unit::Pool(_, i, _), Req::Colorless) if *i == ManaPool::COLORLESS => Some((0, None)),
            (Unit::Pool(_, i, true), Req::Snow) => Some((0, Color::ALL.get(*i).copied())),
            (Unit::Pool(_, i, true), Req::Colors(m)) if m & SNOW_OK != 0 => Some((0, Color::ALL.get(*i).copied())),
            (Unit::Tap { abilities, snow, convoke, .. }, r) => {
                if r == Req::Snow && !snow {
                    return None;
                }
                // 带召集选项且颜色匹配时优先用召集（不疼血、吃得到「召集它的生物」收益，且可付异能产不出但生物本身具有的颜色）
                if let (Some(cols), Req::Colors(m)) = (*convoke, r) {
                    if let Some(c) = Color::ALL.into_iter().find(|&c| cols & m & mask(c) != 0) {
                        return Some((CONVOKE_IDX, Some(c)));
                    }
                }
                let snow_any = *snow && matches!(r, Req::Colors(m) if m & SNOW_OK != 0);
                let fit = abilities.iter().find_map(|(i, p)| match r {
                    Req::Colors(m) => Color::ALL
                        .into_iter()
                        .find(|&c| m & mask(c) != 0 && p.can_make(Some(c)))
                        .map(|c| (*i, Some(c)))
                        .or_else(|| (m & COLORLESS_OK != 0 && p.can_make(None)).then_some((*i, None))),
                    Req::Colorless => p.can_make(None).then_some((*i, None)),
                    Req::Snow => Some((*i, first_color(p))),
                });
                fit.or_else(|| snow_any.then(|| (abilities[0].0, first_color(&abilities[0].1))))
            }
            (Unit::Convoke { colors, .. }, Req::Colors(m)) if colors & m != 0 => Color::ALL.into_iter().find(|&c| colors & m & mask(c) != 0).map(|c| (0, Some(c))),
            _ => None,
        }
    }

    /// 付通用费用时产出的颜色。
    pub(crate) fn generic(&self) -> (usize, Option<Color>) {
        match self {
            Unit::Pool(_, i, _) => (0, if *i < 5 { Some(Color::ALL[*i]) } else { None }),
            Unit::Tap { convoke: Some(_), .. } => (CONVOKE_IDX, None),
            Unit::Tap { abilities, .. } => (abilities[0].0, first_color(&abilities[0].1)),
            _ => (0, None),
        }
    }
}

fn first_color(p: &ManaProduce) -> Option<Color> {
    match p {
        ManaProduce::Color(c) => Some(*c),
        ManaProduce::Colorless => None,
        ManaProduce::AnyColor | ManaProduce::AnyCombo => Some(Color::W),
        ManaProduce::OneOf(list) | ManaProduce::ComboOf(list) | ManaProduce::OneOfOrColorless(list) => list.first().copied(),
        ManaProduce::Identity => None,
        ManaProduce::AnyDifferent(_) => Some(Color::W),
        ManaProduce::Special(_) => None,
        // mana_abilities_of 已换成具体颜色；到这里的是还没选过颜色的，产 0 点
        ManaProduce::Chosen | ManaProduce::ChosenAny | ManaProduce::Circled | ManaProduce::NotedColors | ManaProduce::Noted | ManaProduce::Reflected(_) => None,
    }
}

/// 费用里要付费者挑牌的一项：从哪挑、挑几张、挑什么样的。
#[derive(Clone, Debug)]
pub(crate) struct PickSpec {
    pub zone: Zone,
    pub n: usize,
    pub valid: ValidExpr,
    pub purpose: Purpose,
    /// 只能挑未横置的（横置作费用）
    pub untapped: bool,
    /// 搜集证据：张数不定，总法术力值至少 n
    pub evidence: bool,
    /// 战场之外也从自己坟场里挑（合铸的材料）
    pub also_graveyard: bool,
    /// 长尾的挑法（任意牌手的区、只挑横置的、带指示物的……），见 costs_var
    pub more: crate::casting::variable_costs::PickMore,
    /// 宣告的 X（筛选里的 `cmcEQX` 按它算；None＝按来源身上记的）
    pub x: Option<u32>,
}

pub(crate) fn pick_spec(part: &CostPart) -> Option<PickSpec> {
    let spec = |zone, n: &u32, valid: &ValidExpr, purpose| PickSpec { zone, n: *n as usize, valid: valid.clone(), purpose, untapped: false, evidence: false, also_graveyard: false, more: Default::default(), x: None };
    Some(match part {
        CostPart::Sacrifice { n, valid } => spec(Zone::Battlefield, n, valid, Purpose::Sacrifice),
        CostPart::Discard { n, valid } => spec(Zone::Hand, n, valid, Purpose::Discard),
        CostPart::ExileFromGrave { n, valid } => spec(Zone::Graveyard, n, valid, Purpose::CostExile),
        CostPart::Exile { n, valid } => spec(Zone::Battlefield, n, valid, Purpose::CostExile),
        CostPart::ExileFromHand { n, valid } => spec(Zone::Hand, n, valid, Purpose::CostExile),
        CostPart::TapType { n, valid } => PickSpec { untapped: true, ..spec(Zone::Battlefield, n, valid, Purpose::CostTap) },
        CostPart::Return { n, valid } => spec(Zone::Battlefield, n, valid, Purpose::CostReturn),
        CostPart::Reveal { n, valid } => spec(Zone::Hand, n, valid, Purpose::CostReveal),
        CostPart::CollectEvidence(n) => PickSpec {
            zone: Zone::Graveyard,
            n: *n as usize,
            valid: ValidExpr::parse("Card").expect("固定写法"),
            purpose: Purpose::CostExile,
            untapped: false,
            evidence: true,
            also_graveyard: false,
            more: Default::default(),
            x: None,
        },
        CostPart::ExileCtrlOrGrave { n, valid } => PickSpec { also_graveyard: true, ..spec(Zone::Battlefield, n, valid, Purpose::CostExile) },
        CostPart::More(m) => return crate::casting::variable_costs::more_pick_spec(m),
        _ => return None,
    })
}

/// 把一组费用项对应的挑牌结果（每个要挑牌的项一组）填进施放／起动的选择里：
/// 只有一项牺牲和／或一项弃牌时用老字段，其余一律用 `cost_picks`。
pub(crate) fn picks_into_choices(parts: &[CostPart], picks: Vec<Vec<ObjectId>>, mut base: Choices) -> Choices {
    let kinds: Vec<&CostPart> = parts.iter().filter(|p| pick_spec(p).is_some()).collect();
    let n_sac = kinds.iter().filter(|p| matches!(p, CostPart::Sacrifice { .. })).count();
    let n_dis = kinds.iter().filter(|p| matches!(p, CostPart::Discard { .. })).count();
    if n_sac <= 1 && n_dis <= 1 && n_sac + n_dis == kinds.len() {
        for (p, pick) in kinds.iter().zip(picks) {
            match p {
                CostPart::Sacrifice { .. } => base.sacrifice = pick,
                _ => base.discard = pick,
            }
        }
    } else {
        base.cost_picks = picks;
    }
    base
}

/// 从选择里取出各挑牌项的结果；形状不对返回 None。
pub(crate) fn picks_from_choices(parts: &[CostPart], choices: &Choices) -> Option<Vec<Vec<ObjectId>>> {
    let kinds: Vec<&CostPart> = parts.iter().filter(|p| pick_spec(p).is_some()).collect();
    if !choices.cost_picks.is_empty() {
        if choices.cost_picks.len() != kinds.len() || !choices.sacrifice.is_empty() || !choices.discard.is_empty() {
            return None;
        }
        return Some(choices.cost_picks.clone());
    }
    let (mut sac, mut dis) = (Some(choices.sacrifice.clone()), Some(choices.discard.clone()));
    let out: Vec<Vec<ObjectId>> = kinds
        .iter()
        .map(|p| match p {
            CostPart::Sacrifice { .. } => sac.take().unwrap_or_default(),
            CostPart::Discard { .. } => dis.take().unwrap_or_default(),
            _ => vec![],
        })
        .collect();
    // 老字段给了却没有对应的费用项
    if sac.is_some_and(|v| !v.is_empty()) || dis.is_some_and(|v| !v.is_empty()) {
        return None;
    }
    Some(out)
}

/// 自动付费因为付完会疼死而拒付时报的错（[`Game::plan_payment_leaving`]）
pub(crate) const PAIN_KILLS: &str = "自动付费要疼的生命会让你死掉：要付请亲手点法术力来源";

impl Game {
    /// 自动付费：先用池里的，再横置只要 {T} 的法术力来源。有色需求用二分匹配分给能产那色的来源，通用用剩下的。
    /// `exclude` 是这次要牺牲或横置作费用、不能拿来产法术力的永久物。
    pub fn plan_payment(&self, player: PlayerId, cost: &ManaCost, exclude: &[ObjectId]) -> Option<Payment> {
        self.plan_payment_opts(player, cost, exclude, &PayOpts::default())
    }

    pub fn plan_payment_opts(&self, player: PlayerId, cost: &ManaCost, exclude: &[ObjectId], opts: &PayOpts) -> Option<Payment> {
        // 召集要留的生物只是偏好：留着付不起，就照常都能横
        if !opts.convoke_keep.is_empty() {
            return self.plan_payment_with(player, cost, exclude, opts)
                .or_else(|| self.plan_payment_with(player, cost, exclude, &PayOpts { convoke_keep: Vec::new(), ..opts.clone() }));
        }
        self.plan_payment_with(player, cost, exclude, opts)
    }

    fn plan_payment_with(&self, player: PlayerId, cost: &ManaCost, exclude: &[ObjectId], opts: &PayOpts) -> Option<Payment> {
        // 一点法术力都不用付（只要 {T} 的法术力异能、零费咒语），也没有要一起算的生命：不用去数全场的来源。
        // 场上四十块地，每块的法术力异能都来问一次「它的费用付不付得起」
        if cost.is_free() && opts.phyrexian_life == 0 && opts.other_life == 0 {
            return Some(Payment::default());
        }
        // 只付生命不付法术力（震荡地「你可以付 2 点生命」、Force of Will 的替代费用）：只看生命付不付得起，同样不用数来源。
        // 以前照样走一遍完整规划，复制出一排震荡地时每个进场都要规划一次（10-16 史迹对打：一个决定里两千次、两秒）
        if cost.is_free() && opts.phyrexian_life == 0 {
            return self.life_payable(player, opts.other_life).then(Payment::default);
        }
        // 列合法动作时同一笔费用同一种付法已经算过：不再算一遍（crate::casting::pay_search）
        let (known, key) = self.plan_known(player, cost, exclude, opts);
        if let Some(plan) = known {
            return plan;
        }
        let _s = mtg_meter::span("付费规划（没记过的）");
        let plan = self.plan_payment_fresh(player, cost, exclude, opts);
        Game::note_plan(key, cost, &plan);
        plan
    }

    fn plan_payment_fresh(&self, player: PlayerId, cost: &ManaCost, exclude: &[ObjectId], opts: &PayOpts) -> Option<Payment> {
        let two_or: Vec<usize> = cost.shards.iter().enumerate().filter(|(_, s)| matches!(s, Shard::TwoOr(_))).map(|(i, _)| i).collect();
        // {2/W}：先都按有色付，不行再逐个改成两点通用（少改的优先）。
        // 每种改法都比一遍：花色目标（汇流）达成得多的先，再比少动场上的来源，池里红红白白付 {2/R}{2/R}{2/R}，
        // 原来碰到第一种付得起的就停，多横一座山、两点白留在池里，汇流也少一个指示物
        let goals = opts.spell.map(|c| self.spend_goals(c)).unwrap_or_default();
        let mut variants: Vec<u32> = (0..(1u32 << two_or.len().min(6))).collect();
        variants.sort_by_key(|m| m.count_ones());
        // 第一遍让「X 点任选一色」的来源按落成的颜色参与；凑不齐（虚空天梯落成了绿，费用却要 {C}{C}）再只认固定产量的那条配一遍
        for fixed_only in [false, true] {
            let _g = MultiFixedOnly::enter(fixed_only);
            let mut best: Option<((i64, i64), Payment)> = None;
            for &as_generic in &variants {
                if let Some(p) = self.plan_once(player, cost, exclude, opts, &two_or, as_generic, None) {
                    let p = self.spare_pain(player, cost, exclude, opts, &two_or, as_generic, p);
                    // 横置时额外加法术力的来源（法术力闪光）：少横几个
                    let p = self.trim_with_tap_extras(player, cost, exclude, opts, p);
                    let key = (crate::casting::spend_goals::spend_score(&goals, &payment_spent(&p)), -payment_sources(&p));
                    if best.as_ref().is_none_or(|(b, _)| key > *b) {
                        best = Some((key, p));
                    }
                }
            }
            if let Some((_, p)) = best {
                return Some(p);
            }
        }
        // 快速方案付不出：先起动复杂来源再付（crate::casting::pay_search）
        let _s = mtg_meter::span("付费规划·搜索");
        self.plan_by_search(player, cost, exclude, opts)
    }

    /// 排序只是偏好，配出来的方案可能白白掉血：痛苦地排在带起动异能的地、生物前面时，有色那点先配给了它，
    /// 其实让它出 {C} 付通用、别的来源出有色就一点不疼（1 血时喀洛斯洞窟＋不息要塞付 {1}{W}）。
    /// 方案里有疼的就再配一次、疼的那几条都不用：不多搭进生物（召集、掘穴同理）就换过去；
    /// 照原方案付完人就没了的，哪怕多横生物也换，换不干净就能少疼一点是一点。
    #[allow(clippy::too_many_arguments)]
    fn spare_pain(&self, player: PlayerId, cost: &ManaCost, exclude: &[ObjectId], opts: &PayOpts, two_or: &[usize], as_generic: u32, plan: Payment) -> Payment {
        let _s = mtg_meter::span("方案·少疼");
        let pain = self.payment_pain(&plan);
        if pain == 0 {
            return plan;
        }
        let lethal = |p: &Payment| (self.payment_pain(p) + p.life + opts.other_life) as i32 >= self.player(player).life;
        let bodies = |p: &Payment| {
            let mut tapped: Vec<ObjectId> = p.tap.iter().map(|t| t.0).filter(|&id| self.is_creature(id)).collect();
            tapped.dedup();
            tapped.len() + p.tap_for_cost.len() + p.delve.len()
        };
        let deadly = lethal(&plan);
        // 咒语在乎花了什么颜色的（汇流、坚毅）：疼是为了凑条件，死不了就照旧
        if !deadly && opts.spell.is_some_and(|c| !self.spend_goals(c).is_empty()) {
            return plan;
        }
        if let Some(alt) = self.plan_once(player, cost, exclude, opts, two_or, as_generic, Some(&[])) {
            if deadly || (bodies(&alt) <= bodies(&plan) && alt.life <= plan.life) {
                return alt;
            }
        }
        if !deadly {
            return plan;
        }
        // 一点不疼配不出来：原方案里疼的来源一个个试着禁掉，禁得掉的都禁
        let mut keep: Vec<ObjectId> = plan.tap.iter().filter(|&&(src, idx, _)| self.mana_abilities_of(src).get(idx).is_some_and(|m| mana_pain(m) > 0)).map(|t| t.0).collect();
        keep.dedup();
        let mut best = plan;
        for src in keep.clone() {
            let fewer: Vec<ObjectId> = keep.iter().copied().filter(|&k| k != src).collect();
            if let Some(alt) = self.plan_once(player, cost, exclude, opts, two_or, as_generic, Some(&fewer)).filter(|a| self.payment_pain(a) < self.payment_pain(&best)) {
                keep = fewer;
                best = alt;
            }
        }
        best
    }

    /// 照这个方案付，横置的来源一共要疼几点（横置外另付的生命、痛苦地的伤害；一次产几点的只疼一次）。
    pub fn payment_pain(&self, pay: &Payment) -> u32 {
        let mut seen: Vec<ObjectId> = Vec::new();
        let tapped: u32 = pay
            .tap
            .iter()
            .filter(|(src, _, _)| {
                let first = !seen.contains(src);
                seen.push(*src);
                first
            })
            .filter_map(|&(src, idx, _)| self.mana_abilities_of(src).get(idx).map(mana_pain))
            .sum();
        // 付之前先起动的（pay_search）：每起动一次疼一次
        let pre: u32 = pay.pre.iter().filter_map(|&(src, idx, _)| self.mana_abilities_of(src).get(idx).map(mana_pain)).sum();
        tapped + pre
    }

    /// 自动付费替牌手挑的疼（痛苦地、古墓、法术力汇流）加上本来就要付的生命（菲瑞克西亚符号、另写的付生命），付完就死。
    /// 后两样是牌手自己选的，不疼的话照付。
    fn pain_kills(&self, player: PlayerId, pay: &Payment, opts: &PayOpts) -> bool {
        let pain = self.payment_pain(pay);
        pain > 0 && (pain + pay.life + opts.other_life) as i32 >= self.player(player).life
    }

    /// `no_pain`：`Some(留着的)` 时，疼的法术力异能（[`mana_pain`]）只有「留着的」那几个来源还能用，别的来源只剩不疼的那几条。
    #[allow(clippy::too_many_arguments)]
    fn plan_once(&self, player: PlayerId, cost: &ManaCost, exclude: &[ObjectId], opts: &PayOpts, two_or: &[usize], as_generic: u32, no_pain: Option<&[ObjectId]>) -> Option<Payment> {
        let _s = mtg_meter::span("快速方案");
        let lay = self.pay_layout(player, cost, exclude, opts, two_or, as_generic, no_pain)?;
        self.solve_layout(player, cost, opts, &lay, None, false).map(|(p, _)| p)
    }

    /// 快速方案的摊子：要付的有色／无色／雪需求、通用点数、能用的单位（按偏好排好）。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn pay_layout(&self, player: PlayerId, cost: &ManaCost, exclude: &[ObjectId], opts: &PayOpts, two_or: &[usize], as_generic: u32, no_pain: Option<&[ObjectId]>) -> Option<Layout> {
        let mut reqs: Vec<Req> = Vec::new();
        // 替 X 付的那几项需求（X 限一色：那色需求的最后几项；限两色：最后几个混血符号）
        let mut x_reqs: Vec<usize> = Vec::new();
        for c in Color::ALL {
            let n = cost.colored[c.index()] as usize;
            if cost.x_colors == [c] {
                let k = (cost.x_part as usize).min(n);
                x_reqs.extend(reqs.len() + n - k..reqs.len() + n);
            }
            reqs.extend(std::iter::repeat(Req::Colors(mask(c))).take(n));
        }
        reqs.extend(std::iter::repeat(Req::Colorless).take(cost.colorless as usize));
        reqs.extend(std::iter::repeat(Req::Snow).take(cost.snow as usize));
        let mut generic = cost.generic;
        let mut life = 0u32;
        let mut phyrexian_left = opts.phyrexian_life;
        let x_shards_from = if cost.x_colors.len() >= 2 { cost.shards.len().saturating_sub(cost.x_part as usize) } else { usize::MAX };
        for (i, s) in cost.shards.iter().enumerate() {
            if i >= x_shards_from {
                x_reqs.push(reqs.len());
            }
            match s {
                Shard::Hybrid(a, b) => reqs.push(Req::Colors(mask(*a) | mask(*b))),
                Shard::TwoOr(c) => {
                    let k = two_or.iter().position(|&j| j == i).unwrap_or(0);
                    if as_generic & (1 << k) != 0 {
                        generic += 2;
                    } else {
                        reqs.push(Req::Colors(mask(*c)));
                    }
                }
                Shard::Phyrexian(_) | Shard::PhyrexianHybrid(..) if phyrexian_left > 0 => {
                    phyrexian_left -= 1;
                    life += 2;
                }
                Shard::Phyrexian(c) => reqs.push(Req::Colors(mask(*c))),
                Shard::PhyrexianHybrid(a, b) => reqs.push(Req::Colors(mask(*a) | mask(*b))),
                Shard::ColorlessOr(c) => reqs.push(Req::Colors(mask(*c) | COLORLESS_OK)),
            }
        }
        // 生命只有付得起才能付（119.4）：菲瑞克西亚符号的与费用里另写的 PayLife 合起来算；有「不能付生命」的效果就一点也不能付
        if phyrexian_left > 0 || !self.life_payable(player, life + opts.other_life) {
            return None;
        }
        if cost.snow_any {
            for r in reqs.iter_mut() {
                if let Req::Colors(m) = r {
                    *m |= SNOW_OK;
                }
            }
        }

        // 能用的单位，按偏好排：池里的 → 地 → 其他法术力来源 → 召集／即兴 → 掘穴
        let total_need = reqs.len() as u32 + generic;
        let mut units: Vec<Unit> = Vec::new();
        // 「只能用基本地产的法术力施放」（crate::statics）：池里的来历不明，不用
        let spend_only = opts.spell.and_then(|c| self.stx_spend_only(c)).or_else(|| opts.mana_from.clone().map(Some));
        units.extend(self.pool_units(player, opts, spend_only.as_ref(), total_need));
        // (来源, 能用的法术力异能, 这个来源算几个单位)：一次产 n 点的（Tron 凑齐的 Urza 地、Sol Ring、Eldrazi Temple 给 Eldrazi 的那条）算 n 个
        // 「加 {B}{R}」这种一串不同符号的：最后一项写明每个单位各是哪一点（回手地、印记、三色地）
        type Source = (ObjectId, Vec<(usize, ManaProduce)>, u32, Vec<(usize, u32)>, Vec<ManaProduce>);
        let mut sources: Vec<Source> = Vec::new();
        // 「不能付通用」的法术力异能：(来源, 第几条)。规划时只拿它付有色要求
        let mut no_generic: Vec<(ObjectId, usize)> = Vec::new();
        let mut extra: Vec<Unit> = Vec::new();
        let demand = self.hand_color_demand(player, opts.spell);
        for &id in &self.battlefield {
            let o = self.obj(id);
            // 别人的：只有海盗行为给咒语付费时能横置他的地（crate::casting::mana_produce）
            let foreign = o.controller != player;
            if (foreign && (opts.spell.is_none() || !self.player_has(player, &Keyword::Piracy))) || o.tapped || exclude.contains(&id) {
                continue;
            }
            let sick = !self.mana_abilities_of(id).is_empty() && self.summoning_sick_for_abilities(id);
            let source_ok = match &spend_only {
                None => true,
                Some(None) => false,
                Some(Some(v)) => self.card_matches(v, id, opts.spell.unwrap_or(id), player),
            };
            let mut usable: Vec<(usize, crate::card::ManaAbility)> = if sick || !source_ok {
                vec![]
            } else {
                self.mana_abilities_of(id)
                    .into_iter()
                    .enumerate()
                    // 横置外加付生命的（初始市镇、法术力汇流）也算：付得起这几点生命才用，付的时候扣（pay_mana）
                    .filter(|(_, m)| m.cost.tap_and_life().is_some_and(|l| l == 0 || self.can_pay_non_mana(player, id, &m.cost, &Choices::default())))
                    .filter(|(_, m)| m.amount >= 1 && self.mana_usable_opts(id, m, opts))
                    .filter(|(_, m)| !foreign || self.mana_activator(player, id, m).is_some())
                    .filter(|(_, m)| no_pain.map_or(true, |keep| keep.contains(&id) || mana_pain(m) == 0))
                    .collect()
            };
            // 同一来源先用带附带好处的那条（灵魂洞窟给指定类别生物的「不能被反击」），再用不疼的那条
            // （初始市镇付通用用 {C}，付有色才付 1 点生命；痛苦地付通用用 {C}）
            usable.sort_by_key(|(_, m)| (m.ext.riders.is_empty(), mana_pain(m)));
            // 产量随所选颜色变的（献力）：快速方案按产得最多的那色算（一样多先挑费用要的颜色）；别的颜色交给搜索
            for (_, m) in usable.iter_mut() {
                if let (Some(n), ManaProduce::OneOf(_)) = (m.ext.color_amounts, &m.produce) {
                    if let Some(best) = Color::ALL.into_iter().max_by_key(|c| (n[c.index()], cost.colored[c.index()] > 0, std::cmp::Reverse(c.index()))) {
                        m.amount = n[best.index()];
                        m.produce = ManaProduce::Color(best);
                    }
                }
            }
            for (i, m) in &usable {
                if m.ext.restrict.as_ref().is_some_and(|v| Game::restrict_has(v, crate::card::filter::players_defined::PayFor::NoGeneric)) {
                    no_generic.push((id, *i));
                }
            }
            // 一次产几点的：产固定颜色（或无色）的，加上「X 点任选一色」的（虚空天梯 20+、镀金莲花），后者按这笔费用
            // 最用得上的那色落成固定颜色。几条里挑这笔费用付得最多的，一样多挑产得多的；付不完的留在池里（pay_mana）。
            // 原来只认固定颜色：虚空天梯蓄势满 20 以后还是横它产 {C}{C}{C}，二十点有色白白浪费
            let fixed_only = MULTI_FIXED_ONLY.with(|f| f.get());
            let mixed = usable
                .iter()
                .filter_map(|(i, m)| m.symbols().map(|s| (*i, s)))
                .max_by_key(|(_, s)| {
                    let n: u32 = s.iter().map(|(_, n)| *n).sum();
                    (n.min(s.iter().map(|(p, n)| (*n).min(reqs_fit(&reqs, p))).sum::<u32>() + generic), n)
                });
            let multi = usable
                .iter()
                .filter(|(_, m)| m.amount > 1 && m.symbols().is_none())
                .filter_map(|(i, m)| {
                    let p = match &m.produce {
                        ManaProduce::Color(_) | ManaProduce::Colorless => m.produce.clone(),
                        ManaProduce::AnyColor | ManaProduce::OneOf(_) if !fixed_only => {
                            let c = Color::ALL.into_iter().filter(|&c| m.produce.can_make(Some(c))).max_by_key(|&c| (reqs_fit(&reqs, &ManaProduce::Color(c)), demand[c.index()], std::cmp::Reverse(c.index())))?;
                            ManaProduce::Color(c)
                        }
                        _ => return None,
                    };
                    Some((*i, p, m.amount))
                })
                .max_by_key(|(_, p, n)| ((*n).min(reqs_fit(&reqs, p) + generic), *n));
            // 单色多点的和一串符号的都有：挑这笔费用付得多的那条
            let mixed = mixed.filter(|(_, s)| {
                let n: u32 = s.iter().map(|(_, n)| *n).sum();
                multi.as_ref().is_none_or(|(_, p, k)| {
                    n.min(s.iter().map(|(p, n)| (*n).min(reqs_fit(&reqs, p))).sum::<u32>() + generic) > (*k).min(reqs_fit(&reqs, p) + generic)
                })
            });
            let multi = if mixed.is_some() { None } else { multi };
            // 每一点各算一个单位；同一色的份数照样不超过这笔费用的点数（下面 copies 的说明）
            let points: Vec<ManaProduce> = mixed.iter().flat_map(|(_, s)| s.iter()).flat_map(|(p, n)| std::iter::repeat(p.clone()).take((*n).min(total_need.max(1)) as usize)).collect();
            let abilities: Vec<(usize, ManaProduce)> = match &multi {
                _ if mixed.is_some() => mixed.iter().flat_map(|(i, s)| s.iter().map(|(p, _)| (*i, p.clone()))).collect(),
                Some((i, p, _)) => vec![(*i, p.clone())],
                None => usable.iter().filter(|(_, m)| m.amount == 1).map(|(i, m)| (*i, m.produce.clone())).collect(),
            };
            // 展开的份数不超过这笔费用要付的点数：多出来的单位反正用不上，而产量是算出来的（「等同于力量」「每有一个……」），
            // 大场面里能到上亿点，照产量逐点展开会一次申请几十 GB 内存把引擎撑死（10-16 史迹对打 Doppelgang 复制一大片时）
            let copies = multi.as_ref().map_or(1, |(_, _, n)| (*n).min(total_need.max(1)));
            let c = self.chars(id);
            if !abilities.is_empty() {
                let pains = usable.iter().map(|(i, m)| (*i, mana_pain(m))).collect();
                let copies = if points.is_empty() { copies } else { points.len() as u32 };
                sources.push((id, abilities, copies, pains, points));
            } else if opts.convoke && c.is(CardType::Creature) && !opts.convoke_keep.contains(&id) {
                extra.push(Unit::Convoke { id, colors: c.colors.iter().fold(0, |m, &col| m | mask(col)) });
            } else if opts.improvise && c.is(CardType::Artifact) {
                extra.push(Unit::Improvise(id));
            } else if opts.waterbend > 0 && ((c.is(CardType::Artifact) && !opts.waterbend_creatures_only) || c.is(CardType::Creature)) {
                extra.push(Unit::Waterbend(id));
            }
        }
        // 先横置地、后横置生物（生物还能攻击阻挡）；同类里手里别的牌需要的颜色留到后面
        // （先下 Enter the Infinite 别把岛全拿去付通用，后面 Thassa's Oracle 还要 {U}{U}）；同样需要的，灵活的来源留到最后
        let wanted = |p: &ManaProduce| match p {
            ManaProduce::Color(c) => demand[c.index()],
            ManaProduce::OneOf(l) | ManaProduce::ComboOf(l) | ManaProduce::OneOfOrColorless(l) => l.iter().map(|c| demand[c.index()]).max().unwrap_or(0),
            ManaProduce::Colorless => 0,
            _ => demand.iter().copied().max().unwrap_or(0),
        };
        // 起动异能付费时，异能来源自己排最后（米斯拉工厂付 {1} 变身后还要攻击）；
        // 带战场起动异能的地（变身地、鬼魂区）排在普通地后面，免得起动甲变身地时把乙变身地横掉
        let paying_for = opts.activation.map(|(s, _)| s);
        // 通用代价排序（同类来源之间）：
        // - 这次用得上的条件型来源先用（只能给某类咒语用的、带附带好处的：灵魂洞窟给指定类别的生物、只能施放生物的法术力）：
        //   不先用就白白浪费，还吃不到「不能被反击」这类好处，不限用途的留给后面；
        // - 疼的（痛苦地、真言之城、法术力汇流、初始市镇的有色那条）排在不疼的后面：付有色时能不掉血就不掉血
        let abilities_of = |id: ObjectId| -> Vec<crate::card::ManaAbility> { self.mana_abilities_of(id) };
        sources.sort_by_cached_key(|(id, ab, _, _, _)| {
            let utility_land = self.chars(*id).is(CardType::Land) && self.obj(*id).def.activated.iter().any(|a| a.zone == Zone::Battlefield);
            let all = abilities_of(*id);
            let used: Vec<&crate::card::ManaAbility> = ab.iter().filter_map(|(i, _)| all.get(*i)).collect();
            let conditional = opts.spell.is_some() && used.iter().any(|m| !m.ext.riders.is_empty() || m.ext.restrict.is_some());
            let painful = used.iter().filter(|m| m.produce != ManaProduce::Colorless).any(|m| mana_pain(m) > 0);
            (
                Some(*id) == paying_for,
                self.is_creature(*id),
                !conditional,
                utility_land,
                painful,
                // 手里别的牌要的颜色先保住，再比灵活：付 {1} 时山脉和苔原都在、手里还有红咒语，横苔原不横山脉
                ab.iter().map(|(_, p)| wanted(p)).max().unwrap_or(0),
                ab.iter().map(|(_, p)| flexibility(p)).max().unwrap_or(0),
                // 一样灵活的先横基本地，非基本地留着
                !self.chars(*id).types.has_supertype(Supertype::Basic),
                *id,
            )
        });
        let mut pains: Vec<Vec<(usize, u32)>> = vec![Vec::new(); units.len()];
        for (id, abilities, copies, pain, points) in sources {
            let ch = self.chars(id);
            let snow = ch.types.has_supertype(Supertype::Snow);
            let has_riders = self.mana_abilities_of(id).iter().any(|m| !m.ext.riders.is_empty());
            let convoke = (opts.convoke && copies == 1 && !has_riders && self.obj(id).controller == player && ch.is(CardType::Creature) && !opts.convoke_keep.contains(&id))
                .then(|| ch.colors.iter().fold(0, |m, &col| m | mask(col)));
            for k in 0..copies as usize {
                // 一串符号里的第 k 点：只能当那一点用
                let abilities = points.get(k).map_or_else(|| abilities.clone(), |p| vec![(abilities[0].0, p.clone())]);
                units.push(Unit::Tap { id, abilities, snow, convoke });
                pains.push(pain.clone());
            }
        }
        pains.extend(extra.iter().map(|_| Vec::new()));
        units.extend(extra);
        if opts.delve {
            // 自动掘穴先放逐留着最不值钱的（地、没用的咒语），能从坟场再用的、复生目标留到最后
            let mut grave: Vec<ObjectId> = self.player(player).graveyard.iter().copied().filter(|g| !exclude.contains(g) && Some(*g) != opts.spell).collect();
            self.grave_cheapest_first(&mut grave);
            pains.extend(grave.iter().map(|_| Vec::new()));
            units.extend(grave.into_iter().map(Unit::Delve));
        }
        Some(Layout { reqs, x_reqs, generic, life, units, no_generic, pains })
    }

    /// 在摊子上配一份方案。`only`：只许用这几个单位（下标为 true 的）；`avoid_pain`：有色需求不许配给要疼的那条异能。
    /// 返回方案和用了哪些单位。
    pub(crate) fn solve_layout(&self, player: PlayerId, cost: &ManaCost, opts: &PayOpts, lay: &Layout, only: Option<&[bool]>, avoid_pain: bool) -> Option<(Payment, Vec<bool>)> {
        let Layout { reqs, x_reqs, generic, life, units, no_generic, pains } = lay;
        let (generic, life) = (*generic, *life);
        let allowed = |u: usize| only.map_or(true, |o| o[u]);
        let hurts = |u: usize, fit: (usize, Option<Color>)| pains[u].iter().any(|&(i, p)| i == fit.0 && p > 0);
        // 二分匹配：有色、无色、雪需求 → 单位
        let able: Vec<Vec<bool>> = units
            .iter()
            .enumerate()
            .map(|(u, unit)| reqs.iter().map(|&r| allowed(u) && unit.fits(r).is_some_and(|f| !(avoid_pain && hurts(u, f)))).collect())
            .collect();
        let mut owner: Vec<Option<usize>> = vec![None; units.len()];
        fn augment(r: usize, able: &[Vec<bool>], seen: &mut [bool], owner: &mut [Option<usize>]) -> bool {
            for u in 0..able.len() {
                if able[u][r] && !seen[u] {
                    seen[u] = true;
                    if owner[u].is_none() || augment(owner[u].unwrap(), able, seen, owner) {
                        owner[u] = Some(r);
                        return true;
                    }
                }
            }
            false
        }
        for r in 0..reqs.len() {
            let mut seen = vec![false; units.len()];
            if !augment(r, &able, &mut seen, &mut owner) {
                return None;
            }
        }
        // 有色需求配好了；再挑付通用的单位（先定下来，花色目标可能还要换）
        let mut matched: Vec<(usize, usize, (usize, Option<Color>))> = owner.iter().enumerate().filter_map(|(u, o)| o.map(|r| (u, r, units[u].fits(reqs[r]).expect("匹配过")))).collect();
        let mut gen: Vec<(usize, (usize, Option<Color>))> = Vec::new();
        let mut waterbent = 0u32;
        for (u, o) in owner.iter().enumerate() {
            if gen.len() as u32 >= generic {
                break;
            }
            if o.is_some() || !allowed(u) {
                continue;
            }
            // 池里「不能付通用」的那份不拿来付通用
            if let Unit::Pool(k, _, _) = units[u] {
                if self.pool_no_generic(player, k) {
                    continue;
                }
            }
            // 来源的「不能付通用」那条异能也不拿来付通用：有召集或别的异能就用别的，没有就跳过这个来源
            if let Unit::Tap { id, abilities, convoke, .. } = &units[u] {
                if convoke.is_none() && abilities.iter().any(|(i, _)| no_generic.contains(&(*id, *i))) {
                    let Some((i, p)) = abilities.iter().find(|(i, _)| !no_generic.contains(&(*id, *i))) else { continue };
                    gen.push((u, (*i, first_color(p))));
                    continue;
                }
            }
            // 水弯横置的只能付水弯那几点
            if matches!(units[u], Unit::Waterbend(_)) {
                if waterbent >= opts.waterbend {
                    continue;
                }
                waterbent += 1;
            }
            gen.push((u, units[u].generic()));
        }
        if (gen.len() as u32) < generic {
            return None;
        }
        // 咒语在乎花了什么颜色（坚毅、「若支付过 {W}{W}」、汇流……）：总量不变，往条件上凑（crate::casting::spend_goals）
        if let Some(spell) = opts.spell {
            let goals = self.spend_goals(spell);
            if !goals.is_empty() {
                // 施放者点了颜色：先只往那条上凑（逐步改的尺子跨不过「UU 已达成、UB 两头不靠」），再看还凑不凑得上别的
                let first: Vec<_> = goals.iter().copied().filter(|g| matches!(g, crate::casting::spend_goals::SpendGoal::AtLeast(c, _) if Some(*c) == opts.spend_prefer)).collect();
                if !first.is_empty() {
                    self.steer_spend(player, &first, units, reqs, no_generic, life, &mut matched, &mut gen);
                }
                self.steer_spend(player, &goals, units, reqs, no_generic, life, &mut matched, &mut gen);
            }
        }

        let mut pay = Payment { life, ..Payment::default() };
        let use_unit = |u: &Unit, choice: (usize, Option<Color>), x: bool, pay: &mut Payment| match u {
            Unit::Pool(k, i, _) => {
                pay.from_pool[*i] += 1;
                pay.pool.push(*k);
                if x {
                    pay.x_pool.push(*k);
                }
            }
            Unit::Tap { id, .. } => {
                if choice.0 == CONVOKE_IDX {
                    pay.tap_for_cost.push(*id);
                } else {
                    if x {
                        pay.x_tap.push(pay.tap.len());
                    }
                    pay.tap.push((*id, choice.0, choice.1));
                }
            }
            Unit::Convoke { id, .. } | Unit::Improvise(id) | Unit::Waterbend(id) => pay.tap_for_cost.push(*id),
            Unit::Delve(id) => pay.delve.push(*id),
        };
        matched.sort_by_key(|(u, _, _)| *u);
        for &(u, r, choice) in &matched {
            use_unit(&units[u], choice, x_reqs.contains(&r), &mut pay);
        }
        // X 不限色时：通用部分里先付的那几点算 X 的
        let mut x_generic = if cost.x_colors.is_empty() { cost.x_part.min(generic) } else { 0 };
        for &(u, choice) in &gen {
            use_unit(&units[u], choice, x_generic > 0, &mut pay);
            x_generic = x_generic.saturating_sub(1);
        }
        // 横置时另付的生命加上菲瑞克西亚的，总数得付得起
        let tap_life = self.tap_life(&pay);
        if tap_life > 0 && !self.life_payable(player, tap_life + pay.life + opts.other_life) {
            return None;
        }
        let mut used = vec![false; units.len()];
        for &(u, _, _) in &matched {
            used[u] = true;
        }
        for &(u, _) in &gen {
            used[u] = true;
        }
        Some((pay, used))
    }

    /// 池里第 k 点是「不能付通用」的那种。
    fn pool_no_generic(&self, player: PlayerId, k: usize) -> bool {
        self.player(player).pool.units().get(k).and_then(|m| m.restrict.as_deref()).is_some_and(|v| Game::restrict_has(v, crate::card::filter::players_defined::PayFor::NoGeneric))
    }

    /// 花色目标（crate::casting::spend_goals）：在已经付得起的方案上逐步改，某个单位换一种颜色产、
    /// 或换成没用上的单位：每一步都要让达成的目标变多（同样多时进度更好），付的点数不变。
    /// 改了会多付生命的（初始市镇的有色那条）只在换来目标时才改，而且付完至少剩 1 点生命。
    #[allow(clippy::too_many_arguments)]
    fn steer_spend(
        &self,
        player: PlayerId,
        goals: &[crate::casting::spend_goals::SpendGoal],
        units: &[Unit],
        reqs: &[Req],
        no_generic: &[(ObjectId, usize)],
        phyrexian_life: u32,
        matched: &mut [(usize, usize, (usize, Option<Color>))],
        gen: &mut [(usize, (usize, Option<Color>))],
    ) {
        use crate::casting::spend_goals::spend_score;
        // 单位在某个位置（有色需求 r；None＝通用）能怎么产
        let options = |u: usize, slot: Option<usize>| -> Vec<(usize, Option<Color>)> {
            match (&units[u], slot) {
                (Unit::Pool(k, ..), None) => {
                    if self.pool_no_generic(player, *k) { vec![] } else { vec![units[u].generic()] }
                }
                (Unit::Pool(..), Some(r)) => units[u].fits(reqs[r]).into_iter().collect(),
                (Unit::Tap { id, abilities, .. }, _) => {
                    let allowed = match slot.map(|r| reqs[r]) {
                        None => 0x1f | COLORLESS_OK,
                        Some(Req::Colors(m)) => m,
                        Some(Req::Colorless) => COLORLESS_OK,
                        Some(Req::Snow) => return units[u].fits(Req::Snow).into_iter().collect(),
                    };
                    let mut out = Vec::new();
                    for (i, p) in abilities {
                        if slot.is_none() && no_generic.contains(&(*id, *i)) {
                            continue;
                        }
                        out.extend(Color::ALL.into_iter().filter(|&c| allowed & mask(c) != 0 && p.can_make(Some(c))).map(|c| (*i, Some(c))));
                        if allowed & COLORLESS_OK != 0 && p.can_make(None) {
                            out.push((*i, None));
                        }
                    }
                    out
                }
                _ => vec![],
            }
        };
        let life_of = |u: usize, choice: (usize, Option<Color>)| match &units[u] {
            Unit::Tap { id, .. } => self.mana_abilities_of(*id).get(choice.0).map(mana_pain).unwrap_or(0),
            _ => 0,
        };
        // (目标得分, -生命)：先比目标，再比少付生命
        let eval = |m: &[(usize, usize, (usize, Option<Color>))], g: &[(usize, (usize, Option<Color>))]| -> (i64, i64) {
            let mut spent = [0u32; 5];
            let mut life = 0;
            for (u, choice) in m.iter().map(|&(u, _, c)| (u, c)).chain(g.iter().copied()) {
                if choice.0 != CONVOKE_IDX {
                    if let Some(c) = choice.1 {
                        spent[c.index()] += 1;
                    }
                }
                life += life_of(u, choice);
            }
            (spend_score(goals, &spent), -(life as i64))
        };
        let life_cap = self.player(player).life - phyrexian_life as i32 - 1;
        for _ in 0..16 {
            let base = eval(matched, gen);
            let used: Vec<usize> = matched.iter().map(|(u, _, _)| *u).chain(gen.iter().map(|(u, _)| *u)).collect();
            let free: Vec<usize> = (0..units.len()).filter(|u| !used.contains(u) && matches!(units[*u], Unit::Pool(..) | Unit::Tap { .. })).collect();
            // (得分, 改第几个位置：Ok＝有色需求 / Err＝通用, 新单位, 新产法)
            let mut best: Option<((i64, i64), Result<usize, usize>, usize, (usize, Option<Color>))> = None;
            let slots: Vec<(Result<usize, usize>, usize, Option<usize>)> =
                matched.iter().enumerate().map(|(j, (u, r, _))| (Ok(j), *u, Some(*r))).chain(gen.iter().enumerate().map(|(j, (u, _))| (Err(j), *u, None))).collect();
            for &(slot, cur, req) in &slots {
                for v in std::iter::once(cur).chain(free.iter().copied()) {
                    for choice in options(v, req) {
                        let (mut m2, mut g2) = (matched.to_vec(), gen.to_vec());
                        match slot {
                            Ok(j) => m2[j] = (v, m2[j].1, choice),
                            Err(j) => g2[j] = (v, choice),
                        }
                        let score = eval(&m2, &g2);
                        if score.0 <= base.0 || -score.1 > life_cap as i64 {
                            continue;
                        }
                        if best.as_ref().is_none_or(|(b, ..)| score > *b) {
                            best = Some((score, slot, v, choice));
                        }
                    }
                }
            }
            let Some((_, slot, v, choice)) = best else { break };
            match slot {
                Ok(j) => matched[j] = (v, matched[j].1, choice),
                Err(j) => gen[j] = (v, choice),
            }
        }
    }

    /// 方案里横置的来源另要付的生命（`T PayLife<1>` 的那几条；一次产几点的只付一次）。
    fn tap_life(&self, pay: &Payment) -> u32 {
        let mut seen: Vec<ObjectId> = Vec::new();
        pay.tap
            .iter()
            .filter(|(src, _, _)| {
                let first = !seen.contains(src);
                seen.push(*src);
                first
            })
            .filter_map(|&(src, idx, _)| self.mana_abilities_of(src).get(idx).and_then(|m| m.cost.tap_and_life()))
            .sum()
    }

    /// 按方案付法术力：横置来源（法术力异能不用堆叠），池里扣掉方案里用的那部分，付菲瑞克西亚的生命、召集横置、掘穴放逐。
    pub(crate) fn pay_mana(&mut self, player: PlayerId, _cost: &ManaCost, payment: &Payment) {
        // 一次产 n 点的来源在方案里出现几次就付几点，但只横置一次；没付完的那几点进池（106.4，留到步骤结束）
        for (i, &(src, idx, color)) in payment.pre.iter().enumerate() {
            let _ = self.activate_mana(player, src, idx, color);
            if let Some(answers) = payment.pre_picks.get(i) {
                self.replay_mana_cost_picks(answers);
            }
            if let Some(Some(split)) = payment.pre_splits.get(i) {
                self.auto_split_mana_combo(player, _cost, Some(split));
            }
        }
        let mut tapped: Vec<ObjectId> = Vec::new();
        for &(src, idx, color) in &payment.tap {
            if tapped.contains(&src) {
                continue;
            }
            tapped.push(src);
            let ma = self.mana_abilities_of(src).get(idx).cloned();
            let used = payment.tap.iter().filter(|(s, _, _)| *s == src).count() as u32;
            let mut amount = ma.as_ref().map_or(1, |m| crate::casting::mana_produce::amount_for(m, color).max(1));
            // 展示手牌产的（金属工匠）：只展示够付这几点的张数
            if let Some((valid, per)) = ma.as_ref().and_then(|m| m.ext.reveal.clone()).filter(|(_, per)| *per > 0) {
                amount = per * self.reveal_for_mana(player, src, &valid, Some(used.div_ceil(per) as usize)) as u32;
            }
            let life = ma.as_ref().and_then(|m| m.cost.tap_and_life()).unwrap_or(0);
            self.tap(src);
            if life > 0 {
                self.pay_life(player, life as i32);
            }
            self.flow3.produced.insert(src, color);
            self.emit(Event::TappedForMana { card: src, player });
            // 「加 {B}{R}」一串符号：方案里按点记的，每一点没用掉的各自进池；下面的附带效果就不再加这几点
            let symbols = ma.as_ref().and_then(|m| m.symbols());
            if let Some(list) = &symbols {
                amount = list.iter().map(|(_, n)| *n).sum();
                for (p, n) in list {
                    let c = first_color(p);
                    let spent = payment.tap.iter().filter(|(s, _, k)| *s == src && *k == c).count() as u32;
                    if *n > spent {
                        let m = self.tapped_mana(src, idx, c);
                        self.player_mut(player).pool.add_n(m, *n - spent);
                    }
                }
            }
            self.emit(Event::ManaAbilityResolved { source: src, player, amount });
            if symbols.is_none() && amount > used {
                let m = self.tapped_mana(src, idx, color);
                self.player_mut(player).pool.add_n(m, amount - used);
            }
            // 痛苦地这类：产法术力的同时对你造成伤害
            if let Some(m) = self.mana_abilities_of(src).get(idx).filter(|m| m.ext.then.is_some()).cloned() {
                let mut then = m.ext.then.clone().expect("刚判过");
                if symbols.is_some() {
                    then.nodes.drain(..(m.ext.extra_symbols as usize).min(then.nodes.len()));
                }
                if !then.nodes.is_empty() {
                    self.mana_then(&then, m.ext.then_asks, src, player);
                }
            }
        }
        for &id in &payment.tap_for_cost {
            self.tap(id);
        }
        for &src in &tapped {
            if let Some(&(_, idx, _)) = payment.tap.iter().find(|(s, _, _)| *s == src) {
                self.note_mana_use(src, idx);
            }
        }
        // 记下付掉的每一点（颜色、来历、谁付的、是不是 X）：计数、「用这份法术力时」都读它
        let mut idx = payment.pool.clone();
        idx.sort_unstable();
        idx.dedup();
        let taken = self.player_mut(player).pool.take(&idx);
        let mut paid: Vec<crate::mana::PaidMana> = idx.iter().zip(taken).map(|(k, m)| crate::mana::PaidMana { mana: m, payer: player, x: payment.x_pool.contains(k) }).collect();
        for (k, &(src, i, color)) in payment.tap.iter().enumerate() {
            let m = self.tapped_mana(src, i, color);
            paid.push(crate::mana::PaidMana { mana: m, payer: player, x: payment.x_tap.contains(&k) });
        }
        self.track.last_paid = paid;

        if payment.life > 0 {
            self.pay_life(player, payment.life as i32);
        }
        for &c in &payment.delve {
            self.move_object(c, Zone::Exile, MoveOpts::default());
        }
        // 耗用（crate::triggers::params）
        self.trx_expend(player, payment.from_pool.iter().sum::<u32>() + payment.tap.len() as u32);
    }

    /// 某个挑牌项此刻的候选。
    /// 正在结算这个来源的异能、中途付「你可以付……」：来源自己也能拿来付（寒意蔓延被磨进坟场「你可以放逐它」）。
    /// 施放、起动时付的费用不拿来源自己当战场外的挑牌。
    pub(crate) fn paying_mid_resolution(&self, source: ObjectId) -> bool {
        self.kw.gate.is_some() && self.resolving.as_ref().is_some_and(|r| r.item.source == source)
    }

    pub(crate) fn pick_candidates(&self, player: PlayerId, source: ObjectId, spec: &PickSpec) -> Vec<ObjectId> {
        if let Some(pool) = self.more_pick_pool(player, spec) {
            return pool.into_iter().filter(|&id| self.more_pick_ok(spec, id, source, player)).collect();
        }
        let pool: Vec<ObjectId> = match spec.zone {
            Zone::Battlefield if spec.also_graveyard => self.permanents_of(player).into_iter().chain(self.player(player).graveyard.iter().copied()).collect(),
            Zone::Battlefield => self.permanents_of(player),
            Zone::Hand => self.player(player).hand.clone(),
            Zone::Graveyard => self.player(player).graveyard.clone(),
            _ => vec![],
        };
        pool.into_iter()
            .filter(|&id| id != source || spec.zone == Zone::Battlefield || spec.valid.is_self_only() || self.paying_mid_resolution(source))
            .filter(|&id| !spec.untapped || !self.obj(id).tapped)
            .filter(|&id| spec.purpose != Purpose::Sacrifice || !(self.stx_cant_sacrifice(id) || self.stx_cant_sacrifice_for_cost(id)))
            .filter(|&id| self.card_matches_x(&spec.valid, id, source, player, spec.x))
            .collect()
    }

    /// 一个施放／起动动作里，各挑牌费用项依次是哪一项（与 [`Choices::cost_picks`] 或老字段牺牲／弃牌一一对应）。
    /// 界面写「请援 鬼怪（手牌）」「在 鬼怪 上放置 2 个 -1/-1 指示物」要知道每组挑的牌是拿去干什么的。
    pub fn cost_pick_parts(&self, player: PlayerId, a: &Action) -> Vec<CostPart> {
        let parts = match a {
            Action::Cast { card, choices } => self.cast_cost(player, *card, choices).map(|cc| cc.parts).unwrap_or_default(),
            Action::Activate { source, index, choices } => self
                .activated_of(*source)
                .into_iter()
                .nth(*index)
                .map(|act| self.concrete_activated(act, *source, player, choices.x, &choices.targets).cost.parts)
                .unwrap_or_default(),
            _ => vec![],
        };
        parts.into_iter().filter(|p| pick_spec(p).is_some()).collect()
    }

    /// 动作里第 `i` 个挑牌项（[`Game::cost_pick_parts`] 的顺序）此刻能挑的牌、要挑几张（搜集证据是总法术力值下限）。
    /// 界面让真人亲手点坟场牌付费时用；挑完照常交引擎校验。
    pub fn cost_pick_pool(&self, player: PlayerId, a: &Action, i: usize) -> Option<(Vec<ObjectId>, usize)> {
        let (source, x, targets) = match a {
            Action::Cast { card, choices } => (*card, choices.x, &choices.targets),
            Action::Activate { source, choices, .. } => (*source, choices.x, &choices.targets),
            _ => return None,
        };
        let _chosen = (!targets.is_empty()).then(|| crate::track::ChoosingGuard::enter(source, targets));
        let part = self.cost_pick_parts(player, a).into_iter().nth(i)?;
        let spec = PickSpec { x: Some(x), ..pick_spec(&part)? };
        let mut pool = self.pick_candidates(player, source, &spec);
        if spec.zone == Zone::Graveyard {
            self.grave_cheapest_first(&mut pool);
        }
        Some((pool, spec.n))
    }

    /// 现在从命令区施放这张指挥官要另付的指挥官税（903.8，通用法术力点数）；不在命令区为 0。
    /// 税是附加费用，用替代费用（搜集证据、付生命……）施放时照样要付（118.9d），界面写出法费用时注明。
    pub fn commander_tax_due(&self, card: ObjectId) -> u32 {
        self.commander_tax(card, self.obj(card).zone).generic
    }

    /// 施放这张牌时「几选一」的附加费用（AlternateAdditionalCost）里选的是哪一笔；只有一笔或没有时返回 None。
    pub fn chosen_additional_cost(&self, a: &Action) -> Option<Cost> {
        let Action::Cast { card, choices } = a else { return None };
        let add = &self.obj(*card).def.ext.additional;
        (add.len() > 1).then(|| add.get(choices.additional).cloned()).flatten()
    }

    /// 这个施放动作选了付哪几笔有名字的可选费用（关键字英文名；卡面自己写的可选费用没有名字，给 None）。界面写选项用。
    pub fn paid_optional_names(&self, a: &Action) -> Vec<Option<&'static str>> {
        use crate::keywords::cast::OptKind;
        let Action::Cast { card, choices } = a else { return vec![] };
        let opts = self.optional_costs_by(self.caster_of(*card), *card, choices);
        let name = |k: &OptKind| match k {
            OptKind::Buyback => Some("Buyback"),
            OptKind::Entwine => Some("Entwine"),
            OptKind::Offspring => Some("Offspring"),
            OptKind::Bargain => Some("Bargain"),
            OptKind::Casualty => Some("Casualty"),
            OptKind::Gift => Some("Gift"),
            OptKind::Conspire => Some("Conspire"),
            OptKind::Teamwork => Some("Teamwork"),
            OptKind::Kicker2 => Some("Kicker"),
            OptKind::Optional | OptKind::FlashCost | OptKind::CostMod(_) => None,
        };
        choices.optional_costs.iter().map(|&i| opts.get(i).and_then(|(k, _)| name(k))).collect()
    }

    /// 各挑牌项的几种挑法（每项最多 8 种，总数最多 16 种；真人点牌列全时每项 64、总数 256），用于列合法动作。
    pub(crate) fn enumerate_picks(&self, player: PlayerId, source: ObjectId, parts: &[CostPart]) -> Vec<Vec<Vec<ObjectId>>> {
        self.enumerate_picks_x(player, source, parts, None)
    }

    /// 同上，筛选里的 X 按宣告的这个 X 算（None＝按来源身上记的）。
    pub(crate) fn enumerate_picks_x(&self, player: PlayerId, source: ObjectId, parts: &[CostPart], x: Option<u32>) -> Vec<Vec<Vec<ObjectId>>> {
        let wide = crate::casting::actions::enum_wide();
        let (per_part, total) = if wide { (64, 256) } else { (8, 16) };
        let mut acc: Vec<Vec<Vec<ObjectId>>> = vec![vec![]];
        for part in parts {
            let Some(spec) = pick_spec(part).map(|s| PickSpec { x: x.or(s.x), ..s }) else { continue };
            let mut opts = self.pick_candidates(player, source, &spec);
            // 从坟场挑牌放逐作费用（逸脱、「放逐你坟场的 n 张牌」……）：组合只列得出前几种，
            // 留着最不值钱的排前面，AI 自动挑、真人预选都先拿它们（crate::casting::costs::grave_keep_value）
            if spec.zone == Zone::Graveyard && !spec.more.forage && opts.iter().all(|&c| self.obj(c).zone == Zone::Graveyard) {
                self.grave_cheapest_first(&mut opts);
            }
            let sets: Vec<Vec<ObjectId>> = if spec.more.forage {
                // 觅食（701.61）两条路都列：每个食物各一种，坟场三张的几种组合
                let (grave, food): (Vec<ObjectId>, Vec<ObjectId>) = opts.iter().partition(|&&c| self.obj(c).zone == Zone::Graveyard);
                let mut v: Vec<Vec<ObjectId>> = food.into_iter().take(2).map(|f| vec![f]).collect();
                v.extend(crate::casting::actions::combos(grave.len(), 3, 3).into_iter().take(6).map(|ix| ix.into_iter().map(|i| grave[i]).collect()));
                v
            } else if let (Some(kind), None) = (&spec.more.counters, spec.more.total) {
                // 移去指示物：从哪个（哪几个）永久物上移由付费者定，每种挑法都列（1..=n 个、合计够 n），
                // 只列一种界面就替人挑了第一个。默认挑法排最前，AI 自动挑、真人预选仍先拿它
                let mut v: Vec<Vec<ObjectId>> = self.var_pick(&spec, &opts).flatten().into_iter().collect();
                for k in 1..=spec.n.min(opts.len()) {
                    for ix in crate::casting::actions::combos(opts.len(), k, k) {
                        if v.len() >= per_part {
                            break;
                        }
                        let s: Vec<ObjectId> = ix.into_iter().map(|i| opts[i]).collect();
                        let sum: u32 = s.iter().map(|&c| self.counters_for_cost(c, kind)).sum();
                        if sum as usize >= spec.n && !v.contains(&s) {
                            v.push(s);
                        }
                    }
                }
                v
            } else if let Some(p) = self.var_pick(&spec, &opts) {
                p.into_iter().collect()
            } else if spec.evidence {
                self.evidence_pick(&opts, spec.n).into_iter().collect()
            } else {
                crate::casting::actions::combos(opts.len(), spec.n, spec.n)
                    .into_iter()
                    .map(|ix| ix.into_iter().map(|i| opts[i]).collect::<Vec<ObjectId>>())
                    .filter(|s| self.more_set_ok(&spec, s) && self.flt_group_ok(&spec.valid, s, source, player))
                    .take(per_part)
                    .collect()
            };
            let mut next = Vec::new();
            for a in &acc {
                for s in &sets {
                    // 同一张牌不能付两项
                    if a.iter().flatten().any(|x| s.contains(x)) {
                        continue;
                    }
                    let mut v = a.clone();
                    v.push(s.clone());
                    next.push(v);
                    if next.len() >= total {
                        break;
                    }
                }
            }
            acc = next;
        }
        acc
    }

    /// 坟场里这张牌留着值多少（越小越先拿去付「放逐坟场牌」的费用：掘穴、搜集证据、逸脱、放逐坟场 n 张……）。
    /// 能从坟场再用的（返照、逸脱、出土、不朽、坟场里起动／触发的）最值钱；生物是复生的目标，按法术力值算；
    /// 其余非地牌其次；地最不值钱。AI 自动挑、真人预选都按它，不再先放逐法术力值大的好牌。
    pub fn grave_keep_value(&self, card: ObjectId) -> i32 {
        let o = self.obj(card);
        let c = self.chars(card);
        let mv = o.def.mana_cost.mana_value() as i32;
        let reusable = c.keywords.iter().any(|k| {
            matches!(
                k,
                Keyword::Flashback(_)
                    | Keyword::FlashbackOwnCost
                    | Keyword::Unearth(_)
                    | Keyword::Escape(_)
                    | Keyword::Retrace
                    | Keyword::JumpStart
                    | Keyword::Embalm(_)
                    | Keyword::Eternalize(_)
                    | Keyword::Scavenge(_)
                    | Keyword::Encore(_)
                    | Keyword::Mayhem(_)
                    | Keyword::Harmonize(_)
                    | Keyword::Dredge(_)
            )
        }) || o.def.activated.iter().any(|a| a.zone == Zone::Graveyard)
            || o.def.triggers.iter().any(|t| t.zones.contains(&Zone::Graveyard))
            || o.def.statics.iter().any(|s| s.anywhere);
        let mut v = if reusable { 100 } else { 0 };
        if c.is(CardType::Creature) {
            v += 20 + 3 * mv;
        } else if !c.is(CardType::Land) {
            v += 5 + mv;
        }
        v
    }

    /// 坟场牌按「留着值多少」从小到大排（同值按法术力值、再按对象号，结果确定）。
    pub(crate) fn grave_cheapest_first(&self, cards: &mut [ObjectId]) {
        cards.sort_by_cached_key(|&c| (self.grave_keep_value(c), self.mana_value_of(c), c));
    }

    /// 搜集证据的一种挑法：先拿留着最不值钱的凑，凑够后把多余的（拿掉仍够的）从最值钱的那张起退回。
    fn evidence_pick(&self, opts: &[ObjectId], need: usize) -> Option<Vec<ObjectId>> {
        let mv = |c: ObjectId| self.mana_value_of(c) as usize;
        // 法术力值 0 的（地）凑不了数，不拿
        let mut sorted: Vec<ObjectId> = opts.iter().copied().filter(|&c| mv(c) > 0).collect();
        self.grave_cheapest_first(&mut sorted);
        let mut sum = 0usize;
        let mut out = Vec::new();
        for c in sorted {
            if sum >= need {
                break;
            }
            sum += mv(c);
            out.push(c);
        }
        if sum < need {
            return None;
        }
        for i in (0..out.len()).rev() {
            if sum - mv(out[i]) >= need {
                sum -= mv(out[i]);
                out.remove(i);
            }
        }
        Some(out)
    }

    /// 挑的牌合不合规：张数、不重复、都在候选里、同一张不付两项。
    /// 挑的牌合不合规（张数、不重复、都在候选里、同一张不付两项），按宣告的 X 筛（施放、起动时）。
    pub(crate) fn picks_ok_x(&self, player: PlayerId, source: ObjectId, parts: &[CostPart], picks: &[Vec<ObjectId>], x: Option<u32>) -> bool {
        let specs: Vec<PickSpec> = parts.iter().filter_map(pick_spec).map(|s| PickSpec { x, ..s }).collect();
        if specs.len() != picks.len() {
            return false;
        }
        let mut all: Vec<ObjectId> = Vec::new();
        for (spec, pick) in specs.iter().zip(picks) {
            let cands = self.pick_candidates(player, source, spec);
            if !pick.iter().all(|c| cands.contains(c)) {
                return false;
            }
            if let Some(ok) = self.var_pick_ok(spec, pick) {
                if !ok {
                    return false;
                }
            } else if spec.evidence {
                let sum: u32 = pick.iter().map(|&c| self.mana_value_of(c)).sum();
                if (sum as usize) < spec.n {
                    return false;
                }
            } else if pick.len() != spec.n || !self.more_set_ok(spec, pick) {
                return false;
            }
            // 挑的几张之间的约束（名字各不相同、同色……），见 filter_x
            if !self.flt_group_ok(&spec.valid, pick, source, player) {
                return false;
            }
            all.extend(pick.iter().copied());
        }
        let n = all.len();
        all.sort();
        all.dedup();
        all.len() == n
    }

    /// 这笔费用里要离开战场或被横置的永久物（不能再拿来产法术力）。
    pub(crate) fn picks_on_battlefield(&self, parts: &[CostPart], picks: &[Vec<ObjectId>]) -> Vec<ObjectId> {
        parts
            .iter()
            .filter_map(pick_spec)
            .zip(picks)
            .filter(|(s, _)| s.zone == Zone::Battlefield)
            .flat_map(|(_, p)| p.iter().copied())
            .collect()
    }

    /// 这笔费用里要离开战场（牺牲、移回、放逐……）的永久物。横置作费用的不算（那就是这次的横置）。
    pub(crate) fn picks_leaving_battlefield(&self, parts: &[CostPart], picks: &[Vec<ObjectId>]) -> Vec<ObjectId> {
        parts
            .iter()
            .filter_map(pick_spec)
            .zip(picks)
            .filter(|(s, _)| s.zone == Zone::Battlefield && !s.untapped && s.purpose != Purpose::CostTap)
            .flat_map(|(_, p)| p.iter().copied())
            .collect()
    }

    /// 付费规划，`leaving` 是要作费用离场的永久物。601.2g 先起动法术力异能、601.2h 才付费用，
    /// 所以它们可以先横置产法术力（牺牲作费用的地先横了再牺牲）。先不动它们规划；付不起才让它们横置：
    /// 只走横置类法术力异能的快速规划，自己牺牲自己的那种（结晶矿脉、宝物）不会被拿来用。
    pub(crate) fn plan_payment_leaving(&self, player: PlayerId, cost: &ManaCost, exclude: &[ObjectId], leaving: &[ObjectId], opts: &PayOpts) -> Option<Payment> {
        let real = crate::casting::pay_value::wanted();
        // 真付费时自动挑的疼会要命（只剩 1 血还横痛苦地）：不替牌手付，要付就自己亲手点。
        // 列合法动作时照样算付得起：规则上付了会死也能付（119.4 只看生命够不够付，伤害不看）
        let safe = |p: Payment| (!real || opts.pool_only.is_some() || !self.pain_kills(player, &p, opts)).then_some(p);
        let mut all = exclude.to_vec();
        all.extend_from_slice(leaving);
        if let Some(p) = self.plan_payment_opts(player, cost, &all, opts) {
            // 真付费（施放、起动、付费预览）：在付得起的基础上挑代价最小的付法（crate::casting::pay_value）
            if real {
                let p = self.best_payment(player, cost, &all, opts, p);
                // 付得起也看一眼借力：先起动保险库这类来源，付完剩得更多就换（crate::casting::pay_leverage）
                return safe(self.leverage_payment(player, cost, &all, opts, p));
            }
            return Some(p);
        }
        if leaving.is_empty() {
            return None;
        }
        let two_or: Vec<usize> = cost.shards.iter().enumerate().filter(|(_, s)| matches!(s, Shard::TwoOr(_))).map(|(i, _)| i).collect();
        let mut variants: Vec<u32> = (0..(1u32 << two_or.len().min(6))).collect();
        variants.sort_by_key(|m| m.count_ones());
        variants.into_iter().find_map(|as_generic| self.plan_once(player, cost, exclude, opts, &two_or, as_generic, None)).and_then(safe)
    }

    /// 法术力以外的费用付不付得起（不挑牌的项）＋挑的牌合不合规。
    pub(crate) fn can_pay_non_mana(&self, player: PlayerId, source: ObjectId, cost: &Cost, choices: &Choices) -> bool {
        let Some(picks) = picks_from_choices(&cost.parts, choices) else { return false };
        // 费用里的筛选可以读已选的目标（601.2b 先于 601.2h）
        let _chosen = (!choices.targets.is_empty()).then(|| crate::track::ChoosingGuard::enter(source, &choices.targets));
        self.can_pay_parts(player, source, cost, &picks, choices.x)
    }

    pub(crate) fn can_pay_parts(&self, player: PlayerId, source: ObjectId, cost: &Cost, picks: &[Vec<ObjectId>], x: u32) -> bool {
        let o = self.obj(source);
        if cost.tap || cost.untap {
            if o.zone != Zone::Battlefield || (cost.tap && o.tapped) || (cost.untap && !o.tapped) {
                return false;
            }
            if self.summoning_sick_for_abilities(source) {
                return false;
            }
            // 「不能成为横置」（Ood Sphere）：要横置的费用付不了
            if cost.tap && self.tap_prevented(source, false) {
                return false;
            }
        }
        let p = self.player(player);
        let mut life_needed = 0i32;
        for part in &cost.parts {
            let ok = match part {
                CostPart::SacSelf if self.stx_cant_sacrifice(source) || self.stx_cant_sacrifice_for_cost(source) => false,
                CostPart::PayLife(n) if *n > 0 && self.stx_cant_pay_life(player) => false,
                CostPart::SacSelf | CostPart::ReturnSelf | CostPart::Exert => o.zone == Zone::Battlefield,
                CostPart::PayLife(n) => {
                    life_needed += *n as i32;
                    p.life >= life_needed
                }
                CostPart::DiscardSelf | CostPart::RevealSelf => o.zone == Zone::Hand,
                CostPart::SubCounter { n, kind } => o.counters.get(kind).copied().unwrap_or(0) >= *n as i32,
                CostPart::SubCounterX { kind } => o.counters.get(kind).copied().unwrap_or(0) >= x as i32,
                // 放不上指示物的（肃然致哀）这笔费用就付不了（118.3）：不然白重置、白起动，转成死循环
                CostPart::AddCounter { kind, .. } => o.zone == Zone::Battlefield && !self.stx_cant_put_counter(source, kind),
                CostPart::ExileSelf => matches!(o.zone, Zone::Battlefield | Zone::Graveyard | Zone::Hand | Zone::Library | Zone::Exile),
                CostPart::ExileFromTop(n) | CostPart::Mill(n) => p.library.len() >= *n as usize,
                CostPart::PayEnergy(n) => self.player_counter(player, &crate::card::CounterKind::Named("ENERGY".into())) >= *n as i32,
                CostPart::DiscardRandom(n) => p.hand.iter().filter(|&&c| c != source).count() >= *n as usize,
                CostPart::DamageYou(_) | CostPart::DiscardHand | CostPart::Draw(_) => true,
                CostPart::MinX(n) => x >= *n,
                CostPart::Mandatory => true,
                CostPart::More(m) if pick_spec(part).is_none() => self.can_pay_more(player, source, m),
                // 挑牌的项在下面整体查
                _ => pick_spec(part).is_some(),
            };
            if !ok {
                return false;
            }
        }
        self.picks_ok_x(player, source, &cost.parts, picks, Some(x))
    }

    /// 付除法术力以外的费用（601.2h）。
    pub(crate) fn pay_non_mana(&mut self, player: PlayerId, source: ObjectId, cost: &Cost, choices: &Choices) {
        let picks = picks_from_choices(&cost.parts, choices).unwrap_or_default();
        // 每次起动是新的一笔：上回付费牺牲、弃掉的牌不能留给这一回读（瓦丝卡 +2 不牺牲却照抓）
        if self.memory(source).is_some_and(|m| !m.paid_sacrificed.is_empty() || !m.paid_discarded.is_empty()) {
            let m = self.memory_mut(source);
            m.paid_sacrificed.clear();
            m.paid_discarded.clear();
        }
        self.counter_takes = choices.counter_takes.clone();
        let _chosen = (!choices.targets.is_empty()).then(|| crate::track::ChoosingGuard::enter(source, &choices.targets));
        self.pay_parts(player, source, cost, &picks, choices.x);
        self.counter_takes.clear();
    }

    pub(crate) fn pay_parts(&mut self, player: PlayerId, source: ObjectId, cost: &Cost, picks: &[Vec<ObjectId>], x: u32) {
        // 记下作费用牺牲、弃掉的牌（「被牺牲的那个生物的力量」之类）
        let mut paid = Choices::default();
        for (spec_part, pick) in cost.parts.iter().filter(|p| pick_spec(p).is_some()).zip(picks) {
            match spec_part {
                CostPart::Sacrifice { .. } => paid.sacrifice.extend(pick.iter().copied()),
                CostPart::Discard { .. } => paid.discard.extend(pick.iter().copied()),
                _ => {}
            }
        }
        self.note_paid(source, cost, &paid);
        self.flt_note_paid(player, source, cost, picks);
        self.cnt_note_paid(player, source, &cost.parts, picks, x);
        if cost.tap {
            self.tap(source);
        }
        if cost.untap {
            self.untap(source);
        }
        let mut picks = picks.iter();
        for part in &cost.parts {
            let pick: Vec<ObjectId> = if pick_spec(part).is_some() { picks.next().cloned().unwrap_or_default() } else { vec![] };
            match part {
                CostPart::SacSelf => self.sacrifice(source),
                CostPart::Sacrifice { .. } => {
                    for s in pick {
                        self.sacrifice(s);
                    }
                }
                CostPart::PayLife(n) => self.pay_life(player, *n as i32),
                CostPart::Discard { .. } => {
                    for d in pick {
                        self.discard_card(player, d);
                    }
                }
                CostPart::DiscardSelf => self.discard_card(player, source),
                CostPart::DiscardHand => {
                    for d in self.player(player).hand.clone() {
                        self.discard_card(player, d);
                    }
                }
                CostPart::DiscardRandom(n) => {
                    let mut hand: Vec<ObjectId> = self.player(player).hand.iter().copied().filter(|&c| c != source).collect();
                    self.rng.shuffle(&mut hand);
                    self.at_random(|g| {
                        for d in hand.into_iter().take(*n as usize) {
                            g.discard_card(player, d);
                        }
                    });
                }
                CostPart::SubCounter { n, kind } => self.remove_counters(source, kind.clone(), *n as i32),
                CostPart::SubCounterX { kind } => self.remove_counters(source, kind.clone(), x as i32),
                CostPart::AddCounter { n, kind } => self.add_counters(source, kind.clone(), *n as i32),
                CostPart::ExileSelf => {
                    self.move_object(source, Zone::Exile, MoveOpts::default());
                }
                CostPart::ExileFromGrave { .. } | CostPart::Exile { .. } | CostPart::ExileFromHand { .. } | CostPart::CollectEvidence(_) | CostPart::ExileCtrlOrGrave { .. } => {
                    // 作为费用放逐的也算「随它放逐」（406.6）：命运之币结算时要从这两张里挑
                    for c in pick {
                        if let Some(new) = self.move_object(c, Zone::Exile, MoveOpts::default()) {
                            self.track.exiled_with.insert(new, self.effect_host(source));
                        }
                    }
                    if matches!(part, CostPart::CollectEvidence(_)) {
                        self.trx_mechanic(crate::card::trigger::modes::Mechanic::EvidenceCollected, player, None, 0);
                    }
                }
                CostPart::ExileFromTop(n) => {
                    let top: Vec<ObjectId> = self.player(player).library.iter().rev().take(*n as usize).copied().collect();
                    for c in top {
                        if let Some(new) = self.move_object(c, Zone::Exile, MoveOpts::default()) {
                            self.track.exiled_with.insert(new, self.effect_host(source));
                        }
                    }
                }
                CostPart::TapType { .. } => {
                    // 驻站要按横置的生物的力量放指示物
                    self.note_cost_tapped(source, &pick);
                    for c in pick {
                        self.tap(c);
                    }
                }
                CostPart::Return { .. } => {
                    for c in pick {
                        // 忍术换回去的进攻生物：记下它在攻击谁，忍者进场后攻击同一个（702.49c）
                        if let Some(d) = self.combat.as_ref().and_then(|cb| cb.attackers.iter().find(|(a, _)| *a == c).map(|(_, d)| *d)) {
                            self.kw.ninja_defender.insert(source, d);
                        }
                        self.move_object(c, Zone::Hand, MoveOpts::default());
                    }
                }
                CostPart::ReturnSelf => {
                    self.move_object(source, Zone::Hand, MoveOpts::default());
                }
                CostPart::PayEnergy(n) => self.add_player_counter(player, crate::card::CounterKind::Named("ENERGY".into()), -(*n as i32)),
                // 展示（701.16a）：手里挑的牌亮给所有人看，对手从此知道它（crate::knowledge）
                CostPart::Reveal { .. } => {
                    if !pick.is_empty() {
                        self.emit(Event::Revealed { player, cards: pick });
                    }
                }
                CostPart::RevealSelf => {}
                CostPart::Exert => {
                    self.obj_mut(source).ext.skip_untap = true;
                    self.emit(Event::Exerted { card: source });
                    self.flt.exerted.push(source);
                }
                CostPart::Mill(n) => {
                    let top: Vec<ObjectId> = self.player(player).library.iter().rev().take(*n as usize).copied().collect();
                    for c in top {
                        let moved = self.move_object(c, Zone::Graveyard, MoveOpts::default());
                        self.flt_note_milled(moved, false);
                    }
                }
                CostPart::DamageYou(n) => self.deal_damage(source, Target::Player(player), *n as i32, false),
                CostPart::Draw(n) => self.draw_cards(player, *n as i32),
                CostPart::MinX(_) | CostPart::Mandatory => {}
                // 付之前已由 concrete_cost 落成具体数量；落不成的（数量为 0）什么也不付
                CostPart::Scaled { .. } => {}
                CostPart::More(m) => self.pay_more(player, source, m, &pick),
            }
        }
    }

    /// 弃一张牌（701.8）。去坟场这一步要过替代效果：疯狂把它改为放逐（702.35a）。
    pub(crate) fn discard_card(&mut self, player: PlayerId, card: ObjectId) {
        // 「对手的咒语与异能不能让你弃牌」（crate::statics）
        if self.stx_cause_blocks(crate::card::statics::restrictions::ByCause::Discard, None, Some(player)) {
            return;
        }
        if let Some(new_id) = self.move_object(card, Zone::Graveyard, MoveOpts { discard: true, ..MoveOpts::default() }) {
            if self.trx.random > 0 {
                self.trx.random_discards.push(new_id);
            }
            self.emit(Event::Discarded { player, card: new_id });
        }
    }

    /// 这条法术力异能此刻能不能用：起动条件成立；有用途限制的只给符合的咒语用。
    pub(crate) fn mana_usable(&self, source: ObjectId, m: &crate::card::ManaAbility, spell: Option<ObjectId>) -> bool {
        let o = self.obj(source);
        if (m.ext.per_turn.is_some() || m.ext.exhaust) && self.mana_use_spent(source, m) {
            return false;
        }
        // 在手里、坟场起动的只在那个区；法术时机的只在法术时机（crate::casting::variable_costs）
        if !self.mana_zone_ok(source, m) {
            return false;
        }
        if m.ext.steps.as_ref().is_some_and(|s| !s.contains(&self.step)) {
            return false;
        }
        if let Some(c) = &m.ext.condition {
            if !self.condition_at(c, source, o.controller, o.kicked, o.x, &crate::state::TriggerCtx::default()) {
                return false;
            }
        }
        match (&m.ext.restrict, spell) {
            (None, _) => true,
            (Some(v), Some(card)) => self.card_matches(v, card, source, o.controller),
            // 正在付累积维持
            (Some(v), None) => Game::restrict_spell_ban_only(v) || (self.kw.cost.paying_cumulative && Game::restrict_has(v, crate::card::filter::players_defined::PayFor::CumulativeUpkeep)),
        }
    }

    // ---------- 牌手身上的指示物（毒性、能量……） ----------

    pub fn player_counter(&self, p: PlayerId, kind: &crate::card::CounterKind) -> i32 {
        self.player(p).counters.get(kind).copied().unwrap_or(0)
    }

    /// 计数用：`Counters.ALL` 是牌手身上各种指示物合计（笨重巨懒），其余同 [`Game::player_counter`]。
    pub(crate) fn player_counter_count(&self, p: PlayerId, kind: &crate::card::CounterKind) -> i32 {
        if kind.is_total() {
            return self.player(p).counters.values().filter(|&&n| n > 0).sum();
        }
        self.player_counter(p, kind)
    }

    /// 付 n 点生命（119.4）；「改为……」的替代（crate::replacement::events）挡掉就不付。
    /// 一共要付 `total` 点生命，付不付得起（119.4：付 0 总是可以；否则生命总数不少于所付，且没有「不能付生命」的效果）。
    pub(crate) fn life_payable(&self, player: PlayerId, total: u32) -> bool {
        total == 0 || (self.player(player).life >= total as i32 && !self.stx_cant_pay_life(player))
    }

    pub(crate) fn pay_life(&mut self, player: PlayerId, n: i32) {
        if self.trx_replace_pay_life(player, n) {
            return;
        }
        self.lose_life_quiet(player, n);
        self.trx_mechanic(crate::card::trigger::modes::Mechanic::LifePaid, player, None, n);
    }

    pub(crate) fn add_player_counter(&mut self, p: PlayerId, kind: crate::card::CounterKind, n: i32) {
        if n == 0 || self.player(p).lost || (n > 0 && self.stx_cant_put_player_counter(p, &kind)) {
            return;
        }
        // 「你得到指示物时多得一个」（crate::triggers::params）
        let (n, after) = if n > 0 { self.trx_player_counter_amount(p, &kind, n) } else { (n, vec![]) };
        if n == 0 {
            return;
        }
        let e = self.player_mut(p).counters.entry(kind.clone()).or_insert(0);
        *e = e.saturating_add(n).max(0);
        if n > 0 {
            self.emit(Event::PlayerCountersAdded { player: p, kind, amount: n });
        }
        for (src, i, ab) in after {
            let ctl = self.obj(src).controller;
            self.trx_run_replacement(&ab, src, i, ctl, crate::state::TriggerCtx { player: Some(p), amount: n, ..Default::default() });
        }
    }

    // ---------- 结算中途的费用闸门 ----------

    /// 结算中途让付费者付一笔费用：一位一位问付不付，有人付了就停。
    /// 「你可以付 {X}」：付费者先答付不付，付就选 X（不超过上限、付得起），再照常付。
    /// 选好的 X 写回正在结算的这一项，后面的效果（`Count$xPaid`）读它。
    pub(crate) fn run_gate_x(&mut self, cost: &Cost, payer: &Who, max: Option<&crate::card::Amount>, item: &StackItem, answer: Option<Action>) -> Result<GateStep, EngineError> {
        let mut answer = answer;
        if let Some(step) = self.gate_pick_x(cost, payer, max, item, &mut answer, &|_, _| true)? {
            return Ok(step);
        }
        let n = self.kw.gate.as_ref().map_or(0, |r| r.x);
        let item = StackItem { x: n, ..item.clone() };
        self.run_gate(cost, payer, Some(&crate::card::Amount::Fixed(n as i32)), &item, answer)
    }

    /// [`Self::run_gate_x`] 的前一半：问付不付、选 X。选好了回 None，闸门留着（X 记在里面），接着用 `run_gate` 付。
    /// 结算中施放的咒语要先定 X 再选目标（601.2b、601.2c），所以拆开。`fits`：费用之外对 X 的要求（这个 X 选得出目标）。
    pub(crate) fn gate_pick_x(&mut self, cost: &Cost, payer: &Who, max: Option<&crate::card::Amount>, item: &StackItem, answer: &mut Option<Action>, fits: &dyn Fn(&Game, u32) -> bool) -> Result<Option<GateStep>, EngineError> {
        if self.kw.gate.is_none() {
            let payers: Vec<PlayerId> = self.gate_payers(payer, item);
            self.kw.gate = Some(crate::keywords::GateRun { payers, idx: 0, confirmed: false, picks: vec![], x: 0, paid: false, x_chosen: false, partial: vec![], delve: None });
        }
        let run = self.kw.gate.clone().expect("闸门在跑");
        if run.x_chosen || run.idx >= run.payers.len() {
            return Ok(None);
        }
        let who = run.payers[run.idx];
        let cap = max.map_or(i32::MAX, |a| self.eval_amount(a, item.source, item.controller, item.x, &item.ctx)).max(0);
        // 付得起（又合 `fits`）的 X
        let xs: Vec<i32> = if crate::casting::variable_costs::announces_x(cost) {
            self.gate_xs(cost, who, item, cap.min(60) as u32).into_iter().filter(|&x| fits(self, x)).map(|x| x as i32).collect()
        } else {
            // X 在生命这一项里（「付任意多的生命」）：最多付到现有生命
            (0..=cap.min(self.player(who).life.max(0)).min(60)).collect()
        };
        // X 取几都付不起（X 以外的部分：{X}{R} 没有红、要牺牲的没有）：不问，当没付（118.3）
        let (Some(&lo), Some(&hi)) = (xs.first(), xs.last()) else {
            self.kw.gate = None;
            return Ok(Some(GateStep::Done(false)));
        };
        // 「必须付」（付任意多，可以是 0）：不问付不付，直接选数
        let mandatory = cost.parts.iter().any(|p| matches!(p, crate::card::CostPart::Mandatory));
        if !run.confirmed && !mandatory {
            match answer.take() {
                Some(Action::PickOptions { picks }) if picks == [0] => self.kw.gate.as_mut().unwrap().confirmed = true,
                Some(Action::PickOptions { .. }) => {
                    self.kw.gate = None;
                    return Ok(Some(GateStep::Done(false)));
                }
                Some(a) => return Err(EngineError::Illegal(format!("要回答付不付，不能 {a:?}"))),
                // 一点 X 也付不出、费用里又只有 X：付 0 等于没付，也不问
                None if !self.gate_x_affordable(cost, who, item, lo as u32) || (hi == 0 && cost.mana.x > 0 && cost.parts.is_empty() && cost.mana.with_x(0).mana_value() == 0) => {
                    self.kw.gate = None;
                    return Ok(Some(GateStep::Done(false)));
                }
                None => {
                    self.kw.gate_ask = Some((who, item.source, cost.clone()));
                    return Ok(Some(GateStep::Ask(Decision::PickOptions { player: who, source: Some(item.source), purpose: Purpose::PayCost, options: vec![crate::decision::Opt::Yes, crate::decision::Opt::No], min: 1, max: 1 })));
                }
            }
        }
        let n = match answer.take() {
            None if lo == hi => lo,
            Some(Action::PickNumber { n }) if xs.contains(&n) => n,
            Some(Action::PickNumber { n }) => return Err(EngineError::Illegal(format!("X 不能是 {n}"))),
            Some(a) => return Err(EngineError::Illegal(format!("要选 X，不能 {a:?}"))),
            None => return Ok(Some(GateStep::Ask(Decision::PickNumber { player: who, source: Some(item.source), purpose: Purpose::PayCost, min: lo, max: hi }))),
        };
        let r = self.kw.gate.as_mut().unwrap();
        r.x = n as u32;
        r.x_chosen = true;
        // 为结算中施放的咒语付的，X 是那个咒语的，不是正在结算的这一项的
        if self.kw.gate_spell.is_none() {
            if let Some(res) = self.resolving.as_mut() {
                res.item.x = n as u32;
            }
        }
        Ok(None)
    }

    /// 0..=`cap` 里付得起的 X，从小到大。X 越大越难付，付不起就停；「牺牲一个法术力值为 X 的」这类中间会有空档，全试。
    fn gate_xs(&self, cost: &Cost, payer: PlayerId, item: &StackItem, cap: u32) -> Vec<u32> {
        let from = cost.parts.iter().filter_map(|p| if let CostPart::MinX(n) = p { Some(*n) } else { None }).max().unwrap_or(0);
        let scaled = cost.mana.x > 0 || cost.parts.iter().any(|p| matches!(p, CostPart::Scaled { .. } | CostPart::SubCounterX { .. }));
        let gaps = !scaled && cost.parts.iter().any(|p| pick_spec(p).is_some());
        let mut out = Vec::new();
        for x in from..=cap {
            if self.gate_x_affordable(cost, payer, item, x) {
                out.push(x);
            } else if !gaps {
                break;
            }
        }
        out
    }

    pub(crate) fn run_gate(&mut self, cost: &Cost, payer: &Who, x: Option<&crate::card::Amount>, item: &StackItem, answer: Option<Action>) -> Result<GateStep, EngineError> {
        let mut answer = answer;
        if self.kw.gate.is_none() {
            let payers: Vec<PlayerId> = self.gate_payers(&payer, item);
            let x = x.map_or(item.x as i32, |a| self.eval_amount(a, item.source, item.controller, item.x, &item.ctx)).max(0) as u32;
            self.kw.gate = Some(crate::keywords::GateRun { payers, idx: 0, confirmed: false, picks: vec![], x, paid: false, x_chosen: false, partial: vec![], delve: None });
        }
        loop {
            let run = self.kw.gate.clone().expect("闸门在跑");
            if run.paid || run.idx >= run.payers.len() {
                self.kw.gate = None;
                return Ok(GateStep::Done(run.paid));
            }
            let payer = run.payers[run.idx];
            // 数量待定的项（`PayLife<X>`、`Sac<X/…>`）按这次结算落成具体数量
            let concrete = self.concrete_cost_as(cost, item.source, payer, item.controller, run.x, &item.ctx);
            // 「让某人抓牌」按这次结算落定是谁（crate::casting::variable_costs）
            let concrete = self.resolve_draw_by(concrete, payer, item);
            let cost = &concrete;
            let mut mana = cost.mana.with_x(run.x);
            self.life_for_colors(payer, &mut mana);
            // 不限用途的「法术力可以当任意颜色用」也管结算中途付的费用
            if let Some(any_type) = self.stx_mana_convert_any_cost(payer) {
                crate::statics::stx_any_mana(&mut mana, any_type);
            }
            // 选定了 X 的：挑的牌按这个 X 看（「牺牲一个法术力值为 X 的生物」）
            let picked_x = run.x_chosen.then_some(run.x);
            let specs: Vec<PickSpec> = cost.parts.iter().filter_map(pick_spec).map(|s| PickSpec { x: picked_x, ..s }).collect();
            let src = item.source;
            let next_payer = |g: &mut Game| {
                let r = g.kw.gate.as_mut().unwrap();
                r.idx += 1;
                r.confirmed = false;
                r.picks.clear();
                r.partial.clear();
                r.delve = None;
            };
            if !run.confirmed {
                // 根本付不起就不问（118.3）
                let affordable = self.gate_affordable(cost, payer, src, &mana, picked_x);
                if !affordable {
                    self.note_gate_paid(payer, src, cost, &mana, false);
                    next_payer(self);
                    continue;
                }
                // 「必须付」：付得起就直接付，不问
                if cost.parts.contains(&CostPart::Mandatory) {
                    self.kw.gate.as_mut().unwrap().confirmed = true;
                    continue;
                }
                match answer.take() {
                    Some(Action::PickOptions { picks }) => {
                        if picks == [0] {
                            self.kw.gate.as_mut().unwrap().confirmed = true;
                        } else {
                            self.note_gate_paid(payer, src, cost, &mana, false);
                            next_payer(self);
                        }
                        continue;
                    }
                    Some(a) => return Err(EngineError::Illegal(format!("要回答付不付，不能 {a:?}"))),
                    None => {
                        self.kw.gate_ask = Some((payer, src, Cost { mana: mana.clone(), ..cost.clone() }));
                        return Ok(GateStep::Ask(Decision::PickOptions {
                            player: payer,
                            source: Some(src),
                            purpose: Purpose::PayCost,
                            options: vec![crate::decision::Opt::Yes, crate::decision::Opt::No],
                            min: 1,
                            max: 1,
                        }))
                    }
                }
            }
            // 一项一项挑牌
            if run.picks.len() < specs.len() {
                let spec = &specs[run.picks.len()];
                let taken: Vec<ObjectId> = run.picks.iter().flatten().chain(&run.partial).copied().collect();
                let mut options: Vec<ObjectId> = self.pick_candidates(payer, src, spec).into_iter().filter(|c| !taken.contains(c)).collect();
                let var = spec.evidence || self.is_var_pick(spec);
                let (mut min, mut max) = if var { (1, options.len()) } else { (spec.n, spec.n) };
                // 觅食（701.61）：三张坟场牌或一个食物。只剩一条路时照那条路问准张数；两条都行时先问 1..=3 张，
                // 挑了不到三张坟场牌就算选定坟场这条路，记下、接着从剩下的坟场牌里问够
                if spec.more.forage {
                    let (grave, food): (Vec<ObjectId>, Vec<ObjectId>) = options.iter().partition(|&&c| self.obj(c).zone == Zone::Graveyard);
                    let need = 3usize.saturating_sub(run.partial.len());
                    (options, min, max) = if !run.partial.is_empty() || food.is_empty() {
                        (grave, need, need)
                    } else if grave.len() < 3 {
                        (food, 1, 1)
                    } else {
                        let n = options.len().min(3);
                        (options, 1, n)
                    };
                }
                let chosen = if !var && options.len() == spec.n && self.more_set_ok(spec, &options) {
                    options
                } else {
                    match answer.take() {
                        Some(Action::PickCards { cards }) => {
                            // 搜集证据：问题里写不下「总法术力值至少 n」，挑的不够就记下、接着从剩下的里问：
                            // 付得起才会问到这里，全挑上一定够，所以列出来的怎么挑都收
                            let cards = if spec.evidence {
                                let mut all = run.partial.clone();
                                all.extend(cards);
                                if (all.iter().map(|&c| self.mana_value_of(c)).sum::<u32>() as usize) < spec.n {
                                    self.kw.gate.as_mut().unwrap().partial = all;
                                    continue;
                                }
                                self.kw.gate.as_mut().unwrap().partial.clear();
                                all
                            } else if spec.more.forage && !cards.is_empty() && cards.iter().all(|&c| self.obj(c).zone == Zone::Graveyard) {
                                let mut all = run.partial.clone();
                                all.extend(cards);
                                if all.len() < 3 {
                                    self.kw.gate.as_mut().unwrap().partial = all;
                                    continue;
                                }
                                self.kw.gate.as_mut().unwrap().partial.clear();
                                all
                            } else {
                                cards
                            };
                            if self.var_pick_ok(spec, &cards) == Some(false) || (!var && !self.more_set_ok(spec, &cards)) {
                                return Err(EngineError::Illegal("付费的牌选得不对".into()));
                            }
                            cards
                        }
                        Some(a) => return Err(EngineError::Illegal(format!("要选付费的牌，不能 {a:?}"))),
                        None => return Ok(GateStep::Ask(Decision::PickCards { player: payer, source: Some(src), purpose: spec.purpose, options, min, max })),
                    }
                };
                self.kw.gate.as_mut().unwrap().picks.push(chosen);
                continue;
            }
            // 结算中施放带掘穴的咒语（如深水城逸才盖尔）：先让牌手选择要从坟场放逐几张牌抵扣通用法术力，
            // 再用剩余费用去规划横地，不再先自动横地再自动掘穴补差额。
            let opts = self.gate_opts(cost, src);
            if opts.delve && mana.generic > 0 && run.delve.is_none() {
                let taken: Vec<ObjectId> = run.picks.iter().flatten().copied().collect();
                let options: Vec<ObjectId> = self.player(payer).graveyard.iter().copied().filter(|&c| c != src && !taken.contains(&c)).collect();
                if !options.is_empty() {
                    let max = (mana.generic as usize).min(options.len());
                    let on_bf = self.picks_on_battlefield(&cost.parts, &run.picks);
                    let no_delve = PayOpts { delve: false, ..opts.clone() };
                    let min = (0..=max)
                        .find(|&k| self.plan_payment_opts(payer, &mana.reduce_generic(k as u32), &on_bf, &no_delve).is_some())
                        .unwrap_or(0);
                    match answer.take() {
                        Some(Action::PickCards { cards }) => {
                            if cards.len() < min || cards.len() > max || cards.iter().any(|c| !options.contains(c)) {
                                return Err(EngineError::Illegal("掘穴放逐的牌选得不对".into()));
                            }
                            self.kw.gate.as_mut().unwrap().delve = Some(cards);
                            continue;
                        }
                        Some(a) => return Err(EngineError::Illegal(format!("要选掘穴放逐的牌，不能 {a:?}"))),
                        None => return Ok(GateStep::Ask(Decision::PickCards { player: payer, source: Some(src), purpose: Purpose::CostExile, options, min, max })),
                    }
                }
            }
            // 付
            let on_bf = self.picks_on_battlefield(&cost.parts, &run.picks);
            let delved = run.delve.clone().unwrap_or_default();
            let pay_mana_cost = if delved.is_empty() { mana.clone() } else { mana.reduce_generic(delved.len() as u32) };
            let pay_opts = if run.delve.is_some() { PayOpts { delve: false, ..opts } } else { opts };
            let Some(mut payment) = self.plan_payment_opts(payer, &pay_mana_cost, &on_bf, &pay_opts) else {
                self.note_gate_paid(payer, src, cost, &mana, false);
                next_payer(self);
                continue;
            };
            payment.delve.extend(delved);
            self.pay_mana(payer, &pay_mana_cost, &payment);
            self.cnt_note_gate_mana(&payment);
            self.pay_parts(payer, src, &cost, &run.picks, run.x);
            if cost.parts.iter().any(|p| matches!(p, CostPart::More(crate::card::cost::parts::MorePart::Waterbend(_) | crate::card::cost::parts::MorePart::Waterbent(_)))) {
                self.elemental_bend(payer, 0);
            }
            self.note_gate_paid(payer, src, cost, &mana, true);
            self.kw.gate.as_mut().unwrap().paid = true;
        }
    }

    /// 闸门上某位牌手付没付：发事件给战报（不然「对手付了税、咒语照常结算」看着像反击失效）。
    fn note_gate_paid(&mut self, player: PlayerId, source: ObjectId, cost: &Cost, mana: &crate::mana::ManaCost, paid: bool) {
        let cost = Cost { mana: mana.clone(), ..cost.clone() };
        self.emit(crate::events::Event::UnlessCostPaid { player, source, cost, paid });
    }

    /// 这个挑牌项挑不挑得出：张数不定的照各自算法，搜集证据看总法术力值（不是张数），其余看候选够不够。
    pub(crate) fn pick_affordable(&self, payer: PlayerId, src: ObjectId, spec: &PickSpec) -> bool {
        let c = self.pick_candidates(payer, src, spec);
        if let Some(p) = self.var_pick(spec, &c) {
            p.is_some()
        } else if spec.evidence {
            self.evidence_pick(&c, spec.n).is_some()
        } else {
            c.len() >= spec.n
        }
    }

    /// 结算中途这笔（已落成具体数量的）费用，这位付费者此刻付不付得起：要挑的牌够、其余各项付得起、法术力凑得出。
    /// 问「付不付」之前都先过这一道，付不起就不问。`x`：付费者选定（或正在试）的 X；不由他选时 None。
    fn gate_affordable(&self, cost: &Cost, payer: PlayerId, src: ObjectId, mana: &ManaCost, x: Option<u32>) -> bool {
        let pickable = cost.parts.iter().filter_map(pick_spec).all(|s| self.pick_affordable(payer, src, &PickSpec { x, ..s }));
        let simple = Cost { parts: cost.parts.iter().filter(|p| pick_spec(p).is_none()).cloned().collect(), ..cost.clone() };
        pickable && self.can_pay_parts(payer, src, &Cost { tap: false, untap: false, ..simple }, &[], x.unwrap_or(0)) && self.plan_payment_opts(payer, mana, &[], &self.gate_opts(cost, src)).is_some()
    }

    /// 闸门付费的选项：在为结算中施放的咒语付时（`kw.gate_spell`），带上这张牌的召集、即兴、掘穴，并记下是哪个咒语
    fn gate_opts(&self, cost: &Cost, src: ObjectId) -> PayOpts {
        let base = crate::casting::variable_costs::cost_opts(cost);
        if self.kw.gate_spell != Some(src) {
            return base;
        }
        let c = self.chars(src);
        PayOpts { convoke: c.has(&Keyword::Convoke), improvise: c.has(&Keyword::Improvise), delve: c.has(&Keyword::Delve), spell: Some(src), ..base }
    }

    /// 「你可以付 {X}」：X 取 `x` 时这笔费用付不付得起。
    fn gate_x_affordable(&self, cost: &Cost, payer: PlayerId, item: &StackItem, x: u32) -> bool {
        let concrete = self.resolve_draw_by(self.concrete_cost_as(cost, item.source, payer, item.controller, x, &item.ctx), payer, item);
        let mut mana = concrete.mana.with_x(x);
        self.life_for_colors(payer, &mut mana);
        if let Some(any_type) = self.stx_mana_convert_any_cost(payer) {
            crate::statics::stx_any_mana(&mut mana, any_type);
        }
        self.gate_affordable(&concrete, payer, item.source, &mana, Some(x))
    }

    fn gate_payers(&self, payer: &Who, item: &StackItem) -> Vec<PlayerId> {
        let mut out: Vec<PlayerId> = Vec::new();
        // 「被记住的」当付费者：只认记住的牌手，记住的牌不代表其操控者（杀生浪潮逐个牌手问时，
        // 记着全桌留下的生物，不能把别人也排进来付）
        use crate::card::effects::flow::MemRef;
        let only_players = matches!(payer, Who::Defined(crate::card::Defined::Mem(MemRef::Remembered | MemRef::DirectRemembered | MemRef::TriggerRemembered)))
            && self.who(payer, item).iter().any(|t| matches!(t, Target::Player(_)));
        for t in self.who(payer, item) {
            let p = match t {
                Target::Player(p) => p,
                Target::Object(_) if only_players => continue,
                Target::Object(o) => self.obj(o).controller,
            };
            if !out.contains(&p) && !self.player(p).lost {
                out.push(p);
            }
        }
        // 多人都能付时按 APNAP 问
        let order = self.apnap();
        out.sort_by_key(|p| order.iter().position(|q| q == p).unwrap_or(99));
        out
    }

    /// 闸门的结果：按种类跳过后面的节点。
    pub(crate) fn finish_gate(&mut self, kind: crate::card::keyword::additions::GateKind, paid: bool, item: &StackItem) {
        use crate::card::keyword::additions::GateKind;
        if let GateKind::Branch { main, subs, main_when_paid, subs_when } = kind {
            let run_main = paid == main_when_paid;
            let run_subs = subs_when.map_or(true, |w| paid == w);
            if run_main && run_subs {
                return;
            }
            let Some(r) = self.resolving.as_mut() else { return };
            let Some(ab) = r.item.ability.as_ref() else { return };
            if !item.ability.as_ref().is_some_and(|a| std::sync::Arc::ptr_eq(a, ab)) {
                return;
            }
            // 从这一项的节点里拿掉不执行的那几段（子异能可能被 Repeat 之类摊进来，后面还有别的节点，不能一跳到底）
            let mut ab = (**ab).clone();
            let start = (r.next + 1).min(ab.nodes.len());
            let mid = (start + main).min(ab.nodes.len());
            let end = (mid + subs).min(ab.nodes.len());
            if !run_subs {
                ab.nodes.drain(mid..end);
            }
            if !run_main {
                ab.nodes.drain(start..mid);
            }
            r.item.ability = Some(std::sync::Arc::new(ab));
            return;
        }
        let skip = match (kind, paid) {
            (GateKind::Unless(n), true) | (GateKind::IfPaid(n), false) => Some(n),
            _ => None,
        };
        let Some(n) = skip else { return };
        if let Some(r) = self.resolving.as_mut() {
            let total = r.item.ability.as_ref().map_or(0, |a| a.nodes.len());
            // 结算器执行完这个节点会再加一
            r.next = match n {
                Some(k) => (r.next + k).min(total),
                None => total,
            };
        }
    }
}

/// 手里（和指挥区）其余的牌各色法术力符号一共要几个（付通用时把这些颜色的来源留到后面）。
impl Game {
    fn hand_color_demand(&self, player: PlayerId, paying_for: Option<ObjectId>) -> [u32; 5] {
        let mut d = [0u32; 5];
        let p = self.player(player);
        let command = self.command_zone_of(player);
        let cards = p.hand.iter().chain(command.iter());
        for &c in cards.filter(|&&c| Some(c) != paying_for) {
            let cost = &self.obj(c).def.mana_cost;
            for (i, n) in cost.colored.iter().enumerate() {
                d[i] += n;
            }
            for sh in &cost.shards {
                for col in sh.colors() {
                    d[col.index()] += 1;
                }
            }
        }
        d
    }
}

/// 用这条法术力异能要「疼」几点：横置外另付的生命，加上附带的伤害、失去生命（痛苦地、真言之城：1 点）。
/// 自动付费按它排：能不掉血就不掉血。
pub(crate) fn mana_pain(m: &crate::card::ManaAbility) -> u32 {
    use crate::card::effects::misc::TailEffect;
    use crate::card::Effect;
    use crate::card::Amount;
    // 写死的点数照写的算（古墓 2 点），算不出的按 1 点
    let points = |a: &Amount| match a {
        Amount::Fixed(n) => (*n).max(0) as u32,
        _ => 1,
    };
    let hurts: u32 = m.ext.then.as_ref().map_or(0, |t| {
        t.nodes
            .iter()
            .map(|n| match &n.effect {
                Effect::DealDamage { amount, .. } | Effect::LoseLife { amount, .. } => points(amount),
                Effect::Tail(t) => match &**t {
                    TailEffect::Damage(d) => points(&d.amount),
                    _ => 0,
                },
                _ => 0,
            })
            .sum()
    });
    m.cost.tap_and_life().unwrap_or(0) + hurts
}

fn flexibility(p: &ManaProduce) -> usize {
    match p {
        // 只产无色的最不灵活：付通用先用它
        ManaProduce::Colorless => 0,
        ManaProduce::Color(_) | ManaProduce::Chosen | ManaProduce::ChosenAny | ManaProduce::Circled | ManaProduce::NotedColors | ManaProduce::Noted => 1,
        ManaProduce::OneOf(l) | ManaProduce::ComboOf(l) => l.len(),
        ManaProduce::OneOfOrColorless(l) => l.len() + 1,
        ManaProduce::AnyColor | ManaProduce::AnyCombo | ManaProduce::Identity | ManaProduce::AnyDifferent(_) => 5,
        ManaProduce::Reflected(_) | ManaProduce::Special(_) => 0,
    }
}

impl Game {
    /// 此刻这一问虽不是优先权，也能起动法术力异能来付：宣告进攻／阻挡的税，和结算中带法术力的「付不付」。
    pub(crate) fn mana_question(&self) -> bool {
        matches!(self.pending_raw(), Decision::DeclareAttackers { .. } | Decision::DeclareBlockers { .. }) || self.pay_question_cost().is_some_and(|c| c.mana.mana_value() > 0)
    }

    /// 正在问「付不付这笔费用」时，问的是哪一笔（已算上增减费用）；别的问题返回 None。
    pub fn pay_question_cost(&self) -> Option<&Cost> {
        let (who, src, cost) = self.kw.gate_ask.as_ref()?;
        match self.pending_raw() {
            Decision::PickOptions { player, source, purpose: Purpose::PayCost, .. } if player == *who && source == Some(*src) => Some(cost),
            _ => None,
        }
    }
}
