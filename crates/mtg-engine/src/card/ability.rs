//! 效果的中间表示：一条异能＝若干目标位（slot）＋按顺序执行的节点（SubAbility$ 串起来的那一串）。
//! 卡牌脚本、以后我们自己的卡牌格式都编译到这一套；结算器只认它。

use std::collections::BTreeMap;

use serde::Serialize;

use crate::card::keyword::Keyword;
use crate::card::script::Params;
use crate::card::filter::valid::{Cmp, ValidExpr};
use crate::card::{CounterKind, Unsupported};
use crate::mana::Color;
use crate::state::Zone;

/// 数值。结算时才取值（608.2h）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Amount {
    Fixed(i32),
    /// 施放时宣告的 X
    X,
    Neg(Box<Amount>),
    CardsInYourHand,
    YourLife,
    /// 战场上符合条件的永久物数
    CountValid(ValidExpr),
    /// 触发事件里的数量（伤害量、得到的生命数）
    TriggeredAmount,
    SourcePower,
    SourceToughness,
    /// 其余计数表达式（card/count/mod.rs）
    Expr(Box<crate::card::count::CountExpr>),
    /// 持续效果里「按被影响的那个对象算」的数值（脚本里 `AffectedX`，如蛋白石光辉的法术力值、纹章的同类型数）。
    /// 里面的表达式把被影响的对象当「自己」、把它的操控者当「你」；在层系统里取值（见 Game::eval_layer_amount），
    /// 别处取值时退化成按来源算。
    OfAffected(Box<Amount>),
}

impl Amount {
    /// `3`、`+3`、`-2`、`X`（查 SVar）。
    pub fn parse(v: &str, svars: &BTreeMap<String, String>) -> Result<Amount, Unsupported> {
        Amount::parse_at(v, svars, None, None)
    }

    /// 同上；知道所在节点的目标位（自己的、最近的），`Targeted$…` 就能落到具体目标位。
    pub fn parse_at(v: &str, svars: &BTreeMap<String, String>, own: Option<usize>, last: Option<usize>) -> Result<Amount, Unsupported> {
        let v = v.trim();
        if let Ok(n) = v.trim_start_matches('+').parse::<i32>() {
            return Ok(Amount::Fixed(n));
        }
        if let Some(rest) = v.strip_prefix('-') {
            return Ok(Amount::Neg(Box::new(Amount::parse_at(rest, svars, own, last)?)));
        }
        let rest = v.strip_prefix('+').unwrap_or(v);
        if rest.starts_with("AffectedX") {
            return Ok(Amount::OfAffected(Box::new(Amount::parse_plain(rest, svars, own, last)?)));
        }
        Amount::parse_plain(rest, svars, own, last)
    }

    fn parse_plain(rest: &str, svars: &BTreeMap<String, String>, own: Option<usize>, last: Option<usize>) -> Result<Amount, Unsupported> {
        let v = rest;
        if let Some(a) = crate::card::count::parse_named(rest, svars)? {
            return Ok(a);
        }
        if rest.contains('$') {
            return crate::card::count::parse_body_at(rest, svars, own, last);
        }
        let body = svars.get(rest).ok_or_else(|| Unsupported(format!("数值 {v}")))?;
        Amount::parse_count(body).or_else(|_| crate::card::count::parse_body_at(body, svars, own, last))
    }

    fn parse_count(body: &str) -> Result<Amount, Unsupported> {
        let bad = || Unsupported(format!("计数 {body}"));
        Ok(match body.trim() {
            "Count$xPaid" => Amount::X,
            "Count$CardsInYourHand" => Amount::CardsInYourHand,
            "Count$YourLifeTotal" => Amount::YourLife,
            "Count$CardPower" => Amount::SourcePower,
            "Count$CardToughness" => Amount::SourceToughness,
            "TriggerCount$DamageAmount" | "TriggerCount$LifeAmount" => Amount::TriggeredAmount,
            b => match b.strip_prefix("Count$Valid ") {
                // 筛选里指了区的（`Card.YouOwn+inZoneGraveyard`）要到那个区去数，交给完整的解析
                Some(v) if !v.contains('/') && !v.contains("inZone") => Amount::CountValid(ValidExpr::parse(v)?),
                _ => return Err(bad()),
            },
        })
    }
}

/// 不用目标、直接点名的对象或牌手（`Defined$`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Defined {
    Itself,
    You,
    Opponents,
    EachPlayer,
    ActivePlayer,
    TriggeredCard,
    /// 触发它的那一批牌（「一张或数张……」的批量触发记在 remembered；不是批量时就是那一张）
    TriggeredCards,
    TriggeredNewCard,
    TriggeredCardController,
    TriggeredPlayer,
    Enchanted,
    Equipped,
    ReplacedCard,
    TargetedController(usize),
    TargetedOwner(usize),
    /// 触发它的进攻生物／阻挡生物／成为目标的那个（关键字这一块补的触发模式给）
    TriggeredAttacker,
    TriggeredBlocker,
    TriggeredTarget,
    /// 记在来源名下的（记住、烙印、选过的……）
    Mem(crate::card::effects::flow::MemRef),
    /// 牌手关系：防御牌手、被结附的牌手……（card::seat）
    Seat(crate::card::seat::SeatDefined),
    /// 触发它的那个来源（造成伤害的、指定目标的）
    TriggeredSource,
    /// 一批里触发它的全部来源（一批战斗伤害的各个来源）；触发没记一批的就是 `TriggeredSource` 那一个
    TriggeredSources,
    /// 触发它的进攻生物所攻击的牌手（进攻鹏洛客、战役时是其操控者／守护者）
    TriggeredDefendingPlayer,
    /// 触发它的那个咒语（施放触发）；异能不是对象，点不到
    TriggeredSpell,
    /// 被这个来源放逐的牌（「放逐……直到 ~ 离场」）
    ExiledWith,
    /// 点名对象的操控者／拥有者
    CtrlOf(Box<Defined>),
    OwnerOf(Box<Defined>),
    /// 几个点名并起来（`A & B`，见 card::defined_x）
    Union(Vec<Defined>),
    /// 点名的对象里符合条件的
    Filtered(Box<Defined>, ValidExpr),
    /// 某些区里所有符合条件的牌（`Valid Creature.YouCtrl`）
    ValidIn { zones: Vec<Zone>, valid: ValidExpr },
    /// 筛选与点名这一块续补的点名（按牌手属性筛、「除某人外的对手」……），见 card::filter_x
    X(Box<crate::card::filter::players_defined::XDefined>),
}

/// 作用对象：某个目标位上的目标，或点名的。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Who {
    Slot(usize),
    Defined(Defined),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TargetSlot {
    pub valid: ValidExpr,
    /// 目标所在的区（战场、坟场、堆叠）。牌手目标不看这个。
    pub zone: Zone,
    pub min: u32,
    pub max: u32,
    /// 数量是变量、或几个目标之间有搭配约束时才有（见 card::slot）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<Box<crate::card::slot::SlotCount>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum ManaProduce {
    Color(Color),
    Colorless,
    /// 任意一色（由付费者选）
    AnyColor,
    /// 颜色任意组合（`Combo Any`）：数量多于 1 时每点各选一色；只有 1 点时同 AnyColor
    AnyCombo,
    /// 几色选一
    OneOf(Vec<Color>),
    /// 这几色任意组合（`Combo W U` 配 `Amount$`，滤色地「加 {W}{W}、{W}{U} 或 {U}{U}」）：数量多于 1 时每点各选一色；
    /// 只有 1 点时同 OneOf。`Each$` 写的数量是「X 点 {G} 或 X 点 {W}」只选一色，仍是 OneOf
    ComboOf(Vec<Color>),
    /// 几色或无色选一（`Combo W B G C`）
    OneOfOrColorless(Vec<Color>),
    /// 几点各不相同的颜色（`Combo AnyDifferent`）：数量是选几种颜色，每种加这么多点
    AnyDifferent(u32),
    /// 产多少、什么颜色要等付完费用才数得出（`Special …`，见 crate::casting::mana_produce）
    Special(Box<crate::casting::mana_produce::SpecialMana>),
    /// 你的指挥官的颜色标识里的任一色（起作用时由 crate::seat 换成 OneOf）
    Identity,
    /// 来源选过的颜色（起动、结算时换成具体颜色，见 Game::finalize_mana）
    Chosen,
    /// 来源选过的几种颜色里任一色（`Combo Chosen`，落成方式同 Chosen）
    ChosenAny,
    /// 组牌时圈出的颜色里任一色（`Combo ColorID`，Cryptic Spires；落成方式同 Chosen，见 crate::deck_notes）
    Circled,
    /// 轮抓时记下的颜色里任一色（`Combo NotedColors`，Paliano）
    NotedColors,
    /// 来源最近一次记下的法术力种类（`Special LastNotedType`；由 `RememberCostMana$` 记，见 Game::finalize_mana）
    Noted,
    /// 看别的永久物能产什么、是什么颜色（ManaReflected，效果长尾）；用的时候先落成上面几种
    Reflected(Box<crate::card::effects::variants::Reflect>),
}

impl ManaProduce {
    pub fn parse(s: &str) -> Result<ManaProduce, Unsupported> {
        let s = s.trim();
        if let Some(c) = Color::from_symbol(s) {
            return Ok(ManaProduce::Color(c));
        }
        match s {
            "C" => Ok(ManaProduce::Colorless),
            "Any" => Ok(ManaProduce::AnyColor),
            "Combo Any" => Ok(ManaProduce::AnyCombo),
            "Chosen" => Ok(ManaProduce::Chosen),
            "Combo Chosen" => Ok(ManaProduce::ChosenAny),
            "Combo ColorID" => Ok(ManaProduce::Circled),
            "Combo NotedColors" => Ok(ManaProduce::NotedColors),
            "Special LastNotedType" => Ok(ManaProduce::Noted),
            "Combo ColorIdentity" => Ok(ManaProduce::Identity),
            "Combo AnyDifferent" => Ok(ManaProduce::AnyDifferent(1)),
            s if s.starts_with("Special ") => crate::casting::mana_produce::SpecialMana::parse(&s["Special ".len()..]).map(|m| ManaProduce::Special(Box::new(m))),
            _ => match s.strip_prefix("Combo ") {
                // 选项里有 C：几色或无色选一
                Some(list) if list.split_whitespace().any(|t| t == "C") => list
                    .split_whitespace()
                    .filter(|&t| t != "C")
                    .map(|t| Color::from_symbol(t).ok_or_else(|| Unsupported(format!("产出 {s}"))))
                    .collect::<Result<Vec<_>, _>>()
                    .map(ManaProduce::OneOfOrColorless),
                Some(list) => list
                    .split_whitespace()
                    .map(|t| Color::from_symbol(t).ok_or_else(|| Unsupported(format!("产出 {s}"))))
                    .collect::<Result<Vec<_>, _>>()
                    .map(ManaProduce::OneOf),
                None => Err(Unsupported(format!("产出 {s}"))),
            },
        }
    }

    /// `Combo W U` 的数量是 `Amount$` 给的（不是 `Each$`）、又不止 1 点：这几点可以任意组合。
    pub fn into_combo(self) -> ManaProduce {
        match self {
            ManaProduce::OneOf(list) => ManaProduce::ComboOf(list),
            p => p,
        }
    }

    pub fn can_make(&self, c: Option<Color>) -> bool {
        match (self, c) {
            (ManaProduce::Colorless, None) => true,
            (ManaProduce::Color(x), Some(c)) => *x == c,
            (ManaProduce::AnyColor | ManaProduce::AnyCombo, Some(_)) => true,
            (ManaProduce::OneOf(list) | ManaProduce::ComboOf(list) | ManaProduce::OneOfOrColorless(list), Some(c)) => list.contains(&c),
            (ManaProduce::OneOfOrColorless(_), None) => true,
            (ManaProduce::AnyDifferent(_), Some(_)) => true,
            // 还没换成具体颜色的：不认
            (ManaProduce::Identity, _) => false,
            _ => false,
        }
    }

    /// `B R`、`W U B R G`：一次产好几点固定的法术力。返回每一点；不是这种写法返回 None。
    pub fn parse_multi(s: &str) -> Option<Vec<ManaProduce>> {
        let toks: Vec<&str> = s.split_whitespace().collect();
        if toks.len() < 2 {
            return None;
        }
        toks.iter()
            .map(|t| match *t {
                "C" => Some(ManaProduce::Colorless),
                t => Color::from_symbol(t).map(ManaProduce::Color),
            })
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum DiscardMode {
    /// 弃牌的人自己选
    Choose,
    Random,
    WholeHand,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Effect {
    DealDamage { amount: Amount, to: Who, source: Option<Defined> },
    DamageAll { amount: Amount, cards: Option<ValidExpr>, players: Option<ValidExpr> },
    Pump { power: Amount, toughness: Amount, keywords: Vec<Keyword>, who: Who, permanent: bool },
    PumpAll { power: Amount, toughness: Amount, keywords: Vec<Keyword>, valid: ValidExpr },
    Draw { amount: Amount, who: Who },
    GainLife { amount: Amount, who: Who },
    LoseLife { amount: Amount, who: Who },
    Destroy { who: Who },
    DestroyAll { valid: ValidExpr },
    /// 已知对象换区（回手、放逐、从坟场回战场……）；进牌库的可以洗牌
    Move { who: Who, origin: Option<Vec<Zone>>, to: Zone, tapped: bool, bottom: bool, shuffle: bool },
    MoveAll { valid: ValidExpr, from: Vec<Zone>, to: Zone },
    /// 从隐藏区找牌（搜牌库）
    /// `reveal`：找到的牌亮给大家（分类循环、搭档等卡面写了「展示」的固定写法）
    Search { from: Zone, valid: ValidExpr, count: Amount, to: Zone, tapped: bool, reveal: bool },
    Token { script: String, amount: Amount, tapped: bool },
    PutCounter { kind: CounterKind, amount: Amount, who: Who },
    PutCounterAll { kind: CounterKind, amount: Amount, valid: ValidExpr },
    Tap { who: Who },
    Untap { who: Who },
    TapAll { valid: ValidExpr },
    UntapAll { valid: ValidExpr },
    Discard { amount: Amount, who: Who, mode: DiscardMode },
    Mill { amount: Amount, who: Who },
    Scry { amount: Amount, who: Who },
    Surveil { amount: Amount, who: Who },
    Sacrifice { valid: ValidExpr, amount: Amount, who: Who },
    Counter { who: Who },
    /// `to`：加到谁的法术力池（没写就是操控者）
    AddMana { produce: ManaProduce, amount: Amount, to: Option<Who> },
    Attach { who: Who },
    /// 看牌库顶 dig 张，挑 change 张（符合 valid 的）去 to，其余去 rest_to（牌库时放底）
    Dig { who: Who, dig: Amount, change: Option<Amount>, valid: Option<ValidExpr>, to: Zone, rest_to: Zone, optional: bool, rest_random: bool },
    /// 变成……（生物、类别、攻防、关键字、颜色），直到回合结束或永久
    Animate { who: Who, mods: Vec<AnimateMod>, permanent: bool },
    /// 重生护盾（701.15）
    Regenerate { who: Who },
    /// 牌的形态：转化、翻转、翻面、显化、搭乘、职业升级……（见 faces 模块）
    Form(crate::card::faces::FormEffect),
    Noop,
    /// 关键字与费用这一块自带的效果（费用闸门、结界守护的反击……），见 card::ext
    Keyword(crate::card::keyword::additions::KwEffect),
    /// 控制权、复制、直接施放等对象级效果（见 crate::effects::objects）
    Obj(Box<crate::effects::objects::ObjEffect>),
    /// 选择、记忆、控制流一族（card/effects/flow.rs）
    Flow(Box<crate::card::effects::flow::FlowEffect>),
    /// 效果与效果参数的长尾（card/effects/misc.rs）
    Tail(Box<crate::card::effects::misc::TailEffect>),
    /// 牌手、指挥官、多人一族（card/seat.rs）
    Seat(Box<crate::card::seat::SeatEffect>),
    /// 静态能力、持续效果这一块的效果（card/effects/zone_grant.rs）
    Stx(Box<crate::card::effects::zone_grant::StxEffect>),
    /// 触发、替代这一块（card/trx.rs）
    Trx(Box<crate::card::trigger::params::TrxEffect>),
    /// 常规效果的参数长尾（card/effects/params.rs）
    Fxp(Box<crate::card::effects::params::FxpEffect>),
}

impl Effect {
    /// 全场献祭（「每位牌手献祭所有……」）：AI 认清场用（mtg_ai_core::facts），不用把效果模块整个公开。
    pub fn sacrifices_all(&self) -> bool {
        matches!(self, Effect::Obj(o) if matches!(**o, crate::effects::objects::ObjEffect::SacrificeAll { .. }))
    }
}

/// Animate 的改动，结算时算好数值后变成层系统里的 Mod。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum AnimateMod {
    Power(Amount),
    Toughness(Amount),
    Type(crate::card::CardType),
    Subtype(String),
    Keyword(Keyword),
    SetColors(Vec<Color>),
    RemoveCreatureTypes,
    /// 变成来源先前选定的颜色（`Colors$ ChosenColor`）
    ChosenColors,
    /// 加上来源先前选定的类别（`Types$ ChosenType`，迷雾系列）：第几个选的
    ChosenType(usize),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Condition {
    Kicked,
    NotKicked,
    YourTurn,
    NotYourTurn,
    /// 坟场至少七张（702.28 门槛）
    Threshold,
    /// 坟场里至少四种牌类别（死亡征兆）
    Delirium,
    /// 操控至少三个神器（金属术）
    Metalcraft,
    /// 没有手牌（地狱主宰）
    Hellbent,
    /// 战场上符合条件的永久物数量满足比较
    Present { valid: ValidExpr, cmp: Cmp, n: i32 },
    Compare { amount: Amount, cmp: Cmp, n: i32 },
    /// 几个条件都成立
    All(Vec<Condition>),
    /// 施放时付了可选费用（OptionalCost）
    OptionalCostPaid,
    /// 点名的对象里符合条件的个数满足比较（ConditionDefined$）
    DefinedCount { who: Who, valid: ValidExpr, cmp: Cmp, n: i32 },
    /// 关键字这一块的条件（赠礼许了没有、交易了没有……），见 card::kw_more
    Kw(crate::card::keyword::rare::KwCond),
    /// 牌手这一块的条件（极速……），见 card::seat
    Seat(crate::card::seat::SeatCond),
    /// 触发、替代这一块的条件（card/trx.rs）
    Trx(Box<crate::card::trigger::params::TrxCond>),
    /// 效果参数这一块的条件（此刻的步骤、花了哪色法术力……），见 card::fxp
    Fxp(crate::card::effects::params::FxpCond),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Node {
    pub effect: Effect,
    pub condition: Option<Condition>,
    /// 「你可以……」：结算到这里时问一句
    pub optional: bool,
}

/// 模式咒语（Charm）：施放时选 min..=max 个模式。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Modes {
    pub choices: Vec<Ability>,
    pub min: u32,
    pub max: u32,
    /// 选几个是变量时（`CharmNum$ X`）：(最少, 最多)，施放时取值（见 Game::mode_bounds）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<Box<(Option<Amount>, Option<Amount>)>>,
    /// 可重复、限选、随机选、爪印预算这些附加规则（card/effects/flow_rare.rs）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<Box<crate::card::effects::flow_rare::ModeRules>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Ability {
    pub slots: Vec<TargetSlot>,
    pub nodes: Vec<Node>,
    pub modes: Option<Box<Modes>>,
}

impl Ability {
    /// 选定模式后的实际异能：各模式的目标位与节点按模式顺序拼起来。
    pub fn with_modes(&self, chosen: &[usize]) -> Ability {
        let Some(m) = &self.modes else { return self.clone() };
        let mut out = Ability { slots: self.slots.clone(), nodes: self.nodes.clone(), modes: None };
        for &i in chosen {
            let Some(mode) = m.choices.get(i) else { continue };
            let offset = out.slots.len();
            out.slots.extend(mode.slots.iter().cloned());
            out.nodes.extend(mode.nodes.iter().map(|n| n.shifted(offset)));
        }
        out
    }

    /// 需要结算中途问人的效果（选牌、你可以……）。替代效果的执行不能停下来，编译时拿它把关。
    pub fn needs_decisions(&self) -> bool {
        !self.slots.is_empty()
            || self.nodes.iter().any(|n| {
                n.optional
                    || matches!(
                        n.effect,
                        Effect::Search { .. }
                            | Effect::Dig { .. }
                            | Effect::Scry { .. }
                            | Effect::Surveil { .. }
                            | Effect::Sacrifice { .. }
                            | Effect::Discard { mode: DiscardMode::Choose, .. }
                            | Effect::AddMana { produce: ManaProduce::AnyColor | ManaProduce::AnyCombo | ManaProduce::OneOf(_) | ManaProduce::ComboOf(_) | ManaProduce::OneOfOrColorless(_) | ManaProduce::AnyDifferent(_) | ManaProduce::Identity | ManaProduce::Special(_), .. }
                    )
                    || matches!(&n.effect, Effect::Keyword(k) if k.needs_decisions())
                    || matches!(&n.effect, Effect::Obj(e) if e.needs_decisions())
                    || matches!(&n.effect, Effect::Flow(f) if f.needs_decisions())
                    || matches!(&n.effect, Effect::Tail(t) if t.needs_decisions())
                    || matches!(&n.effect, Effect::Seat(f) if f.needs_decisions())
                    || matches!(&n.effect, Effect::Trx(f) if f.needs_decisions())
                    || matches!(&n.effect, Effect::Fxp(f) if f.needs_decisions())
                    || matches!(&n.effect, Effect::Form(f) if f.needs_decisions())
            })
    }
}

impl Node {
    pub(crate) fn shifted(&self, offset: usize) -> Node {
        let mut n = self.clone();
        let fix = |w: &mut Who| {
            if let Who::Slot(i) = w {
                *i += offset;
            }
        };
        match &mut n.effect {
            Effect::DealDamage { to: w, .. }
            | Effect::Pump { who: w, .. }
            | Effect::Draw { who: w, .. }
            | Effect::GainLife { who: w, .. }
            | Effect::LoseLife { who: w, .. }
            | Effect::Destroy { who: w }
            | Effect::Move { who: w, .. }
            | Effect::PutCounter { who: w, .. }
            | Effect::Tap { who: w }
            | Effect::Untap { who: w }
            | Effect::Discard { who: w, .. }
            | Effect::Mill { who: w, .. }
            | Effect::Scry { who: w, .. }
            | Effect::Surveil { who: w, .. }
            | Effect::Sacrifice { who: w, .. }
            | Effect::Counter { who: w }
            | Effect::Attach { who: w }
            | Effect::Dig { who: w, .. }
            | Effect::Animate { who: w, .. }
            | Effect::Regenerate { who: w } => fix(w),
            Effect::Keyword(k) => k.shift(offset),
            Effect::Obj(e) => e.shift(offset),
            Effect::Form(f) => f.shift(offset),
            Effect::Stx(e) => e.shift(offset),
            Effect::Flow(f) => f.shift(offset),
            Effect::Tail(t) => t.shift(offset),
            Effect::Seat(f) => f.shift(offset),
            Effect::Fxp(f) => f.shift(offset),
            _ => {}
        }
        crate::card::effects::flow::shift_effect_refs(&mut n.effect, offset);
        n
    }
}

/// 编译一条异能（连同 SubAbility$ 串下去的整串）。`head` 是 SP / AB / DB。
pub fn compile(line: &str, svars: &BTreeMap<String, String>) -> Result<Ability, Unsupported> {
    let mut ab = Ability::default();
    compile_into(line, svars, &mut ab, 0)?;
    Ok(ab)
}

/// 编译一条已经去掉费用等外层参数的异能参数表。
pub fn compile_params(p: Params, svars: &BTreeMap<String, String>) -> Result<Ability, Unsupported> {
    let mut ab = Ability::default();
    compile_node(p, svars, &mut ab, 0)?;
    Ok(ab)
}

pub(crate) fn compile_into(line: &str, svars: &BTreeMap<String, String>, ab: &mut Ability, depth: usize) -> Result<(), Unsupported> {
    compile_node(Params::parse(line)?, svars, ab, depth)
}

fn compile_node(mut p: Params, svars: &BTreeMap<String, String>, ab: &mut Ability, depth: usize) -> Result<(), Unsupported> {
    // 只防脚本写成死循环；正常的最长串（阿克罗玛，伊希多的幻象）有十四层
    if depth > 32 {
        return Err(Unsupported("异能嵌套太深".into()));
    }
    let ab_line = p.peek("AB").is_some();
    let api = p.take("SP").or_else(|| p.take("AB")).or_else(|| p.take("DB")).ok_or_else(|| Unsupported("异能缺类型".into()))?;
    // 长尾参数的预处理：只影响提示的拿掉，换个说法的改写成通用写法（card/effects/misc.rs）
    // 伤害效果上的 CounterNum$ 是脚本笔误（Avatar Aang），Forge 的伤害效果不读它
    if api == "DealDamage" && p.peek("CounterNum").is_some() && p.peek("CounterType").is_none() {
        p.take("CounterNum");
    }
    let prep = crate::card::effects::misc::prepare(&api, &mut p)?;
    let fxp = crate::card::effects::params::prepare(&api, &mut p, svars, ab_line)?;
    let condition = take_condition(&mut p, svars)?;
    let condition = crate::card::effects::params::with_conds(condition, &fxp);
    // Dig 的 Optional$ 是「可以一张都不挑」，不是「你可以执行这一步」
    let any_number = api == "Dig" && p.flag("AnyNumber");
    let dig_optional = api == "Dig" && p.flag("Optional") | any_number;
    // 「任意数量」只写了 AnyNumber$、没写张数的（宾纳里亚国父托斯滕）：不是默认的一张
    if any_number && p.peek("ChangeNum").is_none() {
        p.map_insert("ChangeNum", "Any");
    }
    // Play 的 Optional$ 由施放者在选牌时决定（effects/objects/play.rs），不是效果操控者先答「是否」
    // 结附一批（Object$ Valid ……）的 Optional$ 是「任意数量」：逐件挑，不是整条问一次（effects/params.rs 的 Attach）
    let attach_any = api == "Attach" && p.peek("Object").is_some_and(|o| o.starts_with("Valid "));
    let optional = api != "Play" && !attach_any && p.flag("Optional");
    // 「你可以……」问句的文字，前端按用途自己出
    if optional {
        p.take("OptionQuestion");
    }
    // 效果之前先认目标位：后面的 Defined$ Targeted 指的就是最近的目标位
    let own_slot = take_slot(&mut p, &api, svars)?.map(|s| {
        ab.slots.push(s);
        ab.slots.len() - 1
    });
    let last_slot = own_slot.or_else(|| ab.slots.len().checked_sub(1));
    // 「除非某人付费」：效果节点前面放一道费用闸门
    let gate_at = ab.nodes.len();
    let gated = crate::card::keyword::additions::take_unless(&mut p, svars, last_slot)?;
    if let Some(g) = gated.clone() {
        // 付任意多次的：节点的条件多半就是看付了几次，付之前不查
        let gate_cond = if g.times.is_some() { None } else { condition.clone() };
        ab.nodes.push(Node { effect: Effect::Keyword(crate::card::keyword::additions::KwEffect::Gate(Box::new(g))), condition: gate_cond, optional: false });
    }
    let remember = crate::card::effects::flow::take_remember(&mut p, &api, svars, own_slot, last_slot)?;
    let amount = |p: &mut Params, key: &str, default: i32| -> Result<Amount, Unsupported> {
        match p.take(key) {
            Some(v) => Amount::parse_at(&v, svars, own_slot, last_slot),
            None => Ok(Amount::Fixed(default)),
        }
    };
    // 作用对象：自己的目标位，或 Defined$，或默认值
    let who = |p: &mut Params, default: Option<Defined>| -> Result<Who, Unsupported> {
        if let Some(i) = own_slot {
            return Ok(Who::Slot(i));
        }
        match p.take("Defined") {
            Some(d) => parse_defined(&d, last_slot),
            None => default.map(Who::Defined).ok_or_else(|| Unsupported(format!("{api} 没有作用对象"))),
        }
    };

    let effect = match api.as_str() {
        // 衍生物的异能由前面轮抓来（Enter the Eternities，card/effects/misc.rs）
        "Token" if p.peek("TokenAbilities").is_some() => crate::card::effects::misc::compile("WalkerToken", &mut p, svars, ab, own_slot, last_slot, depth)?,
        // 替代效果里不改任何量的 ReplaceEffect：原来那件事照常（「……否则照常进场」）
        "ReplaceEffect" if p.peek("VarName").is_none() => Effect::Trx(Box::new(crate::card::trigger::params::TrxEffect::Proceed)),
        // 「那个咒语获得日光」（card/keyword/rare.rs）：要在别的写法认领 Animate 之前
        "Animate" if crate::card::keyword::rare::claims_effect(&api, &p) => crate::card::keyword::rare::compile_effect(&api, &mut p)?.ok_or_else(|| Unsupported(format!("效果 {api}")))?,
        // 只给牌手关键字的增益（「你获得辟邪直到你的下个回合」），编成效果对象（card/effects/flow.rs）
        "Pump" if crate::card::effects::flow::player_pump_wanted(&p, own_slot.map(|i| &ab.slots[i])) => crate::card::effects::flow::compile_player_pump(&mut p, svars, own_slot, last_slot)?,
        // 常规效果参数长尾里的整条写法（card/effects/params.rs）
        api if crate::card::effects::params::wants(api, &p, own_slot.map(|i| &ab.slots[i])) =>crate::card::effects::params::compile(api, &mut p, svars, ab, own_slot, last_slot)?,
        // 老写法编不了的换区（附加项、指定牌手、随机、多个来源区……）
        "ChangeZone" | "ChangeZoneAll" if crate::card::effects::misc::zone_wants(&api, &p, own_slot.map(|i| &ab.slots[i])) => crate::card::effects::misc::compile_zone(&api, &mut p, svars, &ab.slots, own_slot, last_slot)?,
        // 永久增益（perpetually）点名了区：牌在哪都照样作用，攻防、关键字都给（card/effects/digital.rs）
        "Pump" | "PumpAll" if p.peek("PumpZone").is_some() && p.peek("Duration") == Some("Perpetual") => crate::card::effects::digital::perpetual_pump(&api, &mut p, svars, own_slot, last_slot)?,
        // 给不在战场上的牌关键字（返照、延缓），见 card/effects/zone_grant.rs
        "Pump" | "PumpAll" if p.peek("PumpZone").is_some() => crate::card::effects::zone_grant::compile_zone_pump(&api, &mut p, own_slot, last_slot)?,
        // 其他效果老写法编不了的扩展写法（分配、多种指示物、衍生物攻防……）
        api if crate::card::effects::variants::fx_wants(api, &p, own_slot.is_some()) => crate::card::effects::variants::compile_fx(api, &mut p, svars, ab, own_slot, last_slot, dig_optional)?,
        "DealDamage" => {
            if p.peek("DividedAsYouChoose").is_some() {
                return Err(Unsupported("分配伤害".into()));
            }
            let source = p.take("DamageSource").map(|d| crate::card::effects::flow::parse_source(&d, own_slot, last_slot)).transpose()?;
            Effect::DealDamage { amount: amount(&mut p, "NumDmg", 0)?, to: who(&mut p, None)?, source }
        }
        "DamageAll" => Effect::DamageAll {
            amount: amount(&mut p, "NumDmg", 0)?,
            cards: p.take("ValidCards").map(|v| ValidExpr::parse(&v)).transpose()?,
            // 「掷出反面的牌手」（FlipCoin 的 RememberResult$）
            players: p.take("ValidPlayers").map(|v| if v == "FlippedTails" { format!("Player.NotedFor{}", crate::card::effects::flow_rare::FLIPPED_TAILS) } else { v }).map(|v| ValidExpr::parse(&v)).transpose()?,
        },
        "Pump" => {
            let permanent = match p.take("Duration").as_deref() {
                None => false,
                Some("Permanent") => true,
                Some(d) => return Err(Unsupported(format!("持续时间 {d}"))),
            };
            // 「加倍」＝加上它自己此刻的攻防，逐个对象取值
            // 「变成三倍」＝加上它自己的两倍
            let double = |p: &mut Params, key: &str, own: crate::card::count::turn_stats::MoreCount| -> Option<Amount> {
                let times = match p.peek(key) {
                    Some("Double") => false,
                    Some("Triple") => true,
                    _ => return None,
                };
                p.take(key);
                let e = crate::card::count::CountExpr::More(Box::new(own));
                Some(Amount::Expr(Box::new(if times { crate::card::count::CountExpr::Math(Box::new(e), crate::card::count::MathOp::Twice) } else { e })))
            };
            let power = match double(&mut p, "NumAtt", crate::card::count::turn_stats::MoreCount::OwnPower) {
                Some(a) => a,
                None => amount(&mut p, "NumAtt", 0)?,
            };
            let toughness = match double(&mut p, "NumDef", crate::card::count::turn_stats::MoreCount::OwnToughness) {
                Some(a) => a,
                None => amount(&mut p, "NumDef", 0)?,
            };
            Effect::Pump {
                power,
                toughness,
                keywords: take_keywords(&mut p)?,
                who: who(&mut p, Some(Defined::Itself))?,
                permanent,
            }
        }
        "PumpAll" => Effect::PumpAll {
            power: amount(&mut p, "NumAtt", 0)?,
            toughness: amount(&mut p, "NumDef", 0)?,
            keywords: take_keywords(&mut p)?,
            valid: take_valid(&mut p, "ValidCards")?,
        },
        "Draw" => {
            // 抄自弃牌行的 Mode$ TgtChoose：抓牌用不到
            if p.peek("Mode") == Some("TgtChoose") {
                p.take("Mode");
            }
            // 少数脚本把张数写成 `Amount$`（Forge 抓牌也认它）
            if p.peek("NumCards").is_none() {
                if let Some(n) = p.take("Amount") {
                    p.map_insert("NumCards", &n);
                }
            }
            Effect::Draw { amount: amount(&mut p, "NumCards", 1)?, who: who(&mut p, Some(Defined::You))? }
        }
        "GainLife" => Effect::GainLife { amount: amount(&mut p, "LifeAmount", 0)?, who: who(&mut p, Some(Defined::You))? },
        "LoseLife" => {
            // 抄自同一条异能里抓牌那一步的 NumCards$：失去生命用不到
            if p.peek("LifeAmount").is_some() {
                p.take("NumCards");
            }
            Effect::LoseLife { amount: amount(&mut p, "LifeAmount", 0)?, who: who(&mut p, Some(Defined::You))? }
        }
        "Destroy" => {
            // 写明「从战场进坟场」的只是消灭的本义
            if matches!(p.peek("Destination"), Some("Graveyard")) && matches!(p.peek("Origin"), None | Some("Battlefield")) {
                p.take("Destination");
                p.take("Origin");
            }
            Effect::Destroy { who: who(&mut p, None)? }
        }
        "DestroyAll" => {
            // 不能重生（NoRegen$、NoRegenValid$）由 card/effects/params.rs 包一层
            Effect::DestroyAll { valid: take_valid(&mut p, "ValidCards")? }
        }
        "ChangeZone" => {
            let origin = p.take("Origin").map(|o| parse_zones(&o)).transpose()?;
            let to = parse_zone(&p.take("Destination").ok_or_else(|| Unsupported("ChangeZone 缺 Destination".into()))?)?;
            let tapped = p.flag("Tapped");
            let shuffle = p.flag("Shuffle");
            let bottom = match p.take("LibraryPosition").as_deref() {
                None | Some("0") => false,
                Some("-1") => true,
                Some(x) => return Err(Unsupported(format!("牌库位置 {x}"))),
            };
            if p.flag("Transformed") {
                // 以转化状态进场（712.14），见 faces 模块
                if to != Zone::Battlefield || (own_slot.is_none() && p.peek("Defined").is_none()) {
                    return Err(Unsupported("Transformed 不是放进战场".into()));
                }
                Effect::Form(crate::card::faces::FormEffect::EnterTransformed { who: who(&mut p, None)?, tapped })
            } else if own_slot.is_some() || p.peek("Defined").is_some() {
                // 「在你的操控下进场」（第 2 层之外：进场时就定下操控者）
                if to == Zone::Battlefield && p.flag("GainControl") {
                    Effect::Obj(Box::new(crate::effects::objects::ObjEffect::MoveUnderYourControl { who: who(&mut p, None)?, tapped }))
                } else {
                    Effect::Move { who: who(&mut p, None)?, origin, to, tapped, bottom, shuffle }
                }
            } else {
                let from = match origin.as_deref() {
                    Some([z @ (Zone::Library | Zone::Hand | Zone::Battlefield | Zone::Graveyard | Zone::Exile | Zone::Sideboard)]) => *z,
                    _ => return Err(Unsupported("ChangeZone 的来源".into())),
                };
                p.take("Mandatory");
                let valid = match p.take("ChangeType") {
                    Some(v) => ValidExpr::parse(&v)?,
                    None => ValidExpr::parse("Card")?,
                };
                Effect::Search {
                    from,
                    valid,
                    count: amount(&mut p, "ChangeNum", 1)?,
                    to,
                    tapped,
                    reveal: false,
                }
            }
        }
        "ChangeZoneAll" => Effect::MoveAll {
            // 「全部」本来就是群体换区的意思
            valid: if p.peek("ChangeNum") == Some("All") {
                p.take("ChangeNum");
                take_valid(&mut p, "ChangeType")?
            } else {
                take_valid(&mut p, "ChangeType")?
            },
            from: parse_zones(&p.take("Origin").ok_or_else(|| Unsupported("ChangeZoneAll 缺 Origin".into()))?)?,
            to: parse_zone(&p.take("Destination").ok_or_else(|| Unsupported("ChangeZoneAll 缺 Destination".into()))?)?,
        },
        "Token" => {
            // 衍生物归别人：由那些牌手各「产生」一次（card::seat）
            let owner = match p.take("TokenOwner").as_deref() {
                None | Some("You") => None,
                Some(o) => Some(parse_defined(o, last_slot).map_err(|_| Unsupported(format!("衍生物归属 {o}")))?),
            };
            let script = p.take("TokenScript").ok_or_else(|| Unsupported("Token 缺 TokenScript".into()))?;
            if script.contains(',') {
                return Err(Unsupported("多种衍生物".into()));
            }
            let token = Effect::Token { script, amount: amount(&mut p, "TokenAmount", 1)?, tapped: p.flag("TokenTapped") };
            match owner {
                Some(w) => crate::card::seat::as_players(w, token),
                None => token,
            }
        }
        "PutCounter" => {
            if p.peek("DividedAsYouChoose").is_some() {
                return Err(Unsupported("分配指示物".into()));
            }
            p.take("ETB");
            // `ValidCards$ Self` 就是它自己（Kardum, Patron of Flames）
            if p.peek("ValidCards") == Some("Self") && p.peek("Defined").is_none() {
                p.take("ValidCards");
            }
            Effect::PutCounter {
                kind: CounterKind::parse(&p.take("CounterType").ok_or_else(|| Unsupported("PutCounter 缺 CounterType".into()))?),
                amount: amount(&mut p, "CounterNum", 1)?,
                who: who(&mut p, Some(Defined::Itself))?,
            }
        }
        "PutCounterAll" if p.peek("AmountByChosenMap").is_some() => Effect::Obj(Box::new(crate::effects::objects::compile("PutCounterAllMap", &mut p, svars, own_slot, last_slot)?)),
        "PutCounterAll" => Effect::PutCounterAll {
            kind: CounterKind::parse(&p.take("CounterType").ok_or_else(|| Unsupported("PutCounterAll 缺 CounterType".into()))?),
            amount: amount(&mut p, "CounterNum", 1)?,
            valid: take_valid(&mut p, "ValidCards")?,
        },
        "Tap" => {
            p.take("ETB");
            Effect::Tap { who: who(&mut p, Some(Defined::Itself))? }
        }
        "Untap" => Effect::Untap { who: who(&mut p, Some(Defined::Itself))? },
        "TapAll" => Effect::TapAll { valid: take_valid(&mut p, "ValidCards")? },
        "UntapAll" => {
            let valid = take_valid(&mut p, "ValidCards")?;
            // 「目标牌手重置他操控的所有……」：限定为目标牌手操控的
            if p.peek("ControllerUntaps").is_some() && own_slot.is_some_and(|i| ab.slots[i].valid.is_players_only()) {
                p.take("ControllerUntaps");
                Effect::UntapAll { valid: crate::card::seat::with_controller(valid, "Targeted", own_slot)? }
            } else {
                Effect::UntapAll { valid }
            }
        }
        "Discard" => {
            let mode = match p.take("Mode").as_deref() {
                Some("TgtChoose") | None => DiscardMode::Choose,
                Some("Random") => DiscardMode::Random,
                Some("Hand") => DiscardMode::WholeHand,
                Some(m) => return Err(Unsupported(format!("弃牌方式 {m}"))),
            };
            Effect::Discard { amount: amount(&mut p, "NumCards", 1)?, who: who(&mut p, Some(Defined::You))?, mode }
        }
        "Mill" => Effect::Mill { amount: amount(&mut p, "NumCards", 1)?, who: who(&mut p, Some(Defined::You))? },
        "Scry" => Effect::Scry { amount: amount(&mut p, "ScryNum", 1)?, who: who(&mut p, Some(Defined::You))? },
        "Surveil" => Effect::Surveil { amount: amount(&mut p, "Amount", 1)?, who: who(&mut p, Some(Defined::You))? },
        "Sacrifice" => {
            let valid = match p.take("SacValid") {
                Some(v) if v != "Self" && v != "Card.Self" => ValidExpr::parse(&v)?,
                _ => ValidExpr::self_only(),
            };
            // 「牺牲它」写成 `Defined$ Self`（新卡佩纳的据点地、Chicken Egg）：指的是牺牲这张牌，不是「由谁牺牲」：
            // 照「谁」去读是这张牌自己，结果谁也不牺牲
            if valid.is_self_only() && p.peek("Defined") == Some("Self") {
                p.take("Defined");
            }
            Effect::Sacrifice { valid, amount: amount(&mut p, "Amount", 1)?, who: who(&mut p, Some(Defined::You))? }
        }
        "Counter" => {
            match p.take("Destination").as_deref() {
                None | Some("Graveyard") => {}
                Some(d) => return Err(Unsupported(format!("反击后去 {d}"))),
            }
            // 「反击那个咒语或异能」：触发它的那一项在堆叠上的编号（异能不是对象，只能按编号找）
            if own_slot.is_none() && p.peek("Defined") == Some("TriggeredSourceSA") {
                p.take("Defined");
                Effect::Keyword(crate::card::keyword::additions::KwEffect::CounterTriggering)
            } else {
                Effect::Counter { who: who(&mut p, None)? }
            }
        }
        "Mana" => {
            // 到回合结束前不消失、有用途限制的法术力（card/cost/parts.rs）
            let more = crate::card::cost::parts::take_mana_more(&mut p)?;
            let more = crate::card::cost::parts::ManaRules::with_perks(more, crate::card::cost::parts::take_mana_perks(&mut p, svars)?);
            let wrap = |e: Effect| crate::card::cost::parts::wrap_mana(e, &more);
            let mut produced = p.take("Produced").ok_or_else(|| Unsupported("Mana 缺 Produced".into()))?;
            p.take("AmountDesc");
            // 「你选一种颜色，目标牌手加那种颜色」：先由你选，再按选过的颜色加
            if p.peek("Chooser") == Some("You") && produced == "Any" {
                p.take("Chooser");
                ab.nodes.push(crate::card::effects::flow::flow_node(crate::card::effects::flow::FlowEffect::ChooseColor { chooser: Who::Defined(Defined::You), options: crate::mana::Color::ALL.to_vec(), count: 1, random: false, min: 1, from_hand: None }));
                produced = "Chosen".into();
            }
            let mut n = amount(&mut p, "Amount", 1)?;
            // 「每种各加 n 点」：各不相同的颜色记在产出里；只选一种颜色时就是加 n 点那一色
            let each = p.take("Each");
            if let (Some(e), false) = (&each, produced == "Combo AnyDifferent") {
                if n != Amount::Fixed(1) {
                    return Err(Unsupported(format!("Mana 的 Amount 与 Each 都写了 {produced}")));
                }
                n = Amount::parse(e, svars)?;
            }
            let to = match (p.take("Defined"), own_slot) {
                (Some(d), _) => Some(crate::card::effects::flow::parse_any_defined(&d, own_slot, last_slot)?),
                // 「目标牌手加……」
                (None, Some(i)) => Some(Who::Slot(i)),
                (None, None) => None,
            };
            match ManaProduce::parse_multi(&produced) {
                // 「加 {B}{R}」：前几点各成一个节点，最后一点作为这个节点
                Some(mut list) => {
                    let last = list.pop().expect("至少两点");
                    for m in list {
                        ab.nodes.push(Node { effect: wrap(Effect::AddMana { produce: m, amount: n.clone(), to: to.clone() }), condition: condition.clone(), optional: false });
                    }
                    wrap(Effect::AddMana { produce: last, amount: n, to })
                }
                None => {
                    let produce = match (ManaProduce::parse(&produced)?, &each) {
                        (ManaProduce::AnyDifferent(_), Some(e)) => ManaProduce::AnyDifferent(e.trim().parse().map_err(|_| Unsupported(format!("Each {e}")))?),
                        // 付完费用才数的只在法术力异能上；结附的永久物的费用只在效果上（crate::casting::mana_produce）
                        (ManaProduce::Special(s), _) if *s != crate::casting::mana_produce::SpecialMana::EnchantedCost => return Err(Unsupported(format!("效果加的 {produced}"))),
                        // 「加 X 点法术力，{B} 与／或 {R} 任意组合」：数量是 Amount 给的就能混着加
                        (m, None) if n != Amount::Fixed(1) => m.into_combo(),
                        (m, _) => m,
                    };
                    wrap(Effect::AddMana { produce, amount: n, to })
                }
            }
        }
        "Attach" => Effect::Attach { who: who(&mut p, None)? },
        // 触发式法术力异能里的「加一点它产的那种」（card/effects/flow_rare.rs）
        "ManaReflected" if matches!(p.peek("ReflectProperty"), Some("Produced") | Some("Is")) => crate::card::effects::flow_rare::reflect_produced(&mut p, last_slot)?.ok_or_else(|| Unsupported("效果 ManaReflected".into()))?,
        "Dig" => {
            let zone = |p: &mut Params, key: &str, default: Zone| -> Result<Zone, Unsupported> { p.take(key).map(|z| parse_zone(&z)).transpose().map(|z| z.unwrap_or(default)) };
            // 「任意张」：上限就是看的那些牌，一张不挑也行
            let any = p.peek("ChangeNum") == Some("Any");
            let change = match p.take("ChangeNum").as_deref() {
                None => Some(Amount::Fixed(1)),
                Some("All") => None,
                Some("Any") => Some(Amount::Fixed(i32::MAX / 4)),
                Some(v) => Some(Amount::parse(v, svars)?),
            };
            let to = zone(&mut p, "DestinationZone", Zone::Hand)?;
            let rest_to = zone(&mut p, "DestinationZone2", Zone::Library)?;
            match (p.take("LibraryPosition2").as_deref(), p.take("LibraryPosition").as_deref()) {
                (None | Some("-1"), None) => {}
                (a, b) => return Err(Unsupported(format!("Dig 的牌库位置 {a:?} {b:?}"))),
            }
            p.take("ForceRevealToController");
            Effect::Dig {
                dig: amount(&mut p, "DigNum", 1)?,
                change,
                valid: p.take("ChangeValid").map(|v| ValidExpr::parse(&v)).transpose()?,
                to,
                rest_to,
                optional: dig_optional || any,
                rest_random: p.flag("RestRandomOrder"),
                who: who(&mut p, Some(Defined::You))?,
            }
        }
        "Animate" => {
            let permanent = match p.take("Duration").as_deref() {
                None => false,
                Some("Permanent") => true,
                Some(d) => return Err(Unsupported(format!("持续时间 {d}"))),
            };
            let mut mods = Vec::new();
            if let Some(v) = p.take("Power") {
                mods.push(AnimateMod::Power(Amount::parse(&v, svars)?));
            }
            if let Some(v) = p.take("Toughness") {
                mods.push(AnimateMod::Toughness(Amount::parse(&v, svars)?));
            }
            // 先去掉原来的生物类别，再加这次给的（「成为 2/2 组装工人神器生物」，米斯拉工厂）
            if p.flag("RemoveCreatureTypes") {
                mods.push(AnimateMod::RemoveCreatureTypes);
            }
            if let Some(list) = p.take("Types") {
                for t in list.split(',').map(str::trim) {
                    if let Some(i) = crate::card::statics::layer_mods::chosen_type_index(t) {
                        mods.push(AnimateMod::ChosenType(i));
                        continue;
                    }
                    let tl = crate::card::TypeLine::parse(t);
                    match (tl.types.as_slice(), tl.subtypes.as_slice()) {
                        ([ty], []) => mods.push(AnimateMod::Type(*ty)),
                        ([], [st]) => mods.push(AnimateMod::Subtype(crate::card::statics::layer_mods::known_subtype(st)?)),
                        _ => return Err(Unsupported(format!("Animate 类别 {t}"))),
                    }
                }
            }
            if let Some(list) = p.take("Keywords") {
                for k in list.split('&') {
                    mods.push(AnimateMod::Keyword(Keyword::parse(k.trim())?));
                }
            }
            if let Some(c) = p.take("Colors") {
                if !p.flag("OverwriteColors") {
                    return Err(Unsupported("Animate 加颜色".into()));
                }
                let mut cols = Vec::new();
                if c.trim() == "ChosenColor" {
                    mods.push(AnimateMod::ChosenColors);
                }
                for w in c.split(',').filter(|w| w.trim() != "ChosenColor") {
                    match w.trim() {
                        "All" => cols.extend(Color::ALL),
                        "White" => cols.push(Color::W),
                        "Blue" => cols.push(Color::U),
                        "Black" => cols.push(Color::B),
                        "Red" => cols.push(Color::R),
                        "Green" => cols.push(Color::G),
                        "Colorless" => {}
                        o => return Err(Unsupported(format!("颜色 {o}"))),
                    }
                }
                if c.trim() != "ChosenColor" {
                    mods.push(AnimateMod::SetColors(cols));
                }
            }
            Effect::Animate { who: who(&mut p, Some(Defined::Itself))?, mods, permanent }
        }
        // 「它这样重生时……」：护盾带附加效果（card/effects/flow_rare.rs）
        "Regenerate" if p.peek("RegenerationAbility").is_some() => crate::card::effects::flow_rare::compile(&api, &mut p, svars, ab, own_slot, last_slot, depth)?,
        "Regenerate" => Effect::Regenerate { who: who(&mut p, Some(Defined::Itself))? },
        "Charm" => {
            // 接在别的效果后面的模式咒语（「先做 A，再选一项」，DIY 章节常这么写）：模式照样在施放／
            // 触发上堆叠时选（700.2），前面的节点与目标位留在 ab 里，with_modes 把选中的模式接在后面。
            // 分支、重复的身体里出现模式由 flow::nested 拒；套在「除非付费」闸门下的由调用方拒（compile_node 末尾）
            let chained = depth > 0 || !ab.nodes.is_empty();
            if ab.modes.is_some() {
                return Err(Unsupported("一条异能里有两个模式咒语".into()));
            }
            if chained && condition.is_some() {
                return Err(Unsupported("带条件的模式咒语接在别的效果后面".into()));
            }
            let names = p.take("Choices").ok_or_else(|| Unsupported("Charm 缺 Choices".into()))?;
            // 数字，或本牌的 SVar（施放时取值）
            let num = |v: Option<String>, key: &str| -> Result<(Option<u32>, Option<Amount>), Unsupported> {
                match v {
                    None => Ok((None, None)),
                    Some(v) => match v.parse::<u32>() {
                        Ok(n) => Ok((Some(n), None)),
                        Err(_) => Amount::parse(&v, svars).map(|a| (None, Some(a))).map_err(|_| Unsupported(format!("{key} {v}"))),
                    },
                }
            };
            let (max_n, max_v) = num(p.take("CharmNum"), "CharmNum")?;
            let (min_n, min_v) = num(p.take("MinCharmNum"), "MinCharmNum")?;
            let max = max_n.unwrap_or(if max_v.is_some() { u32::MAX } else { 1 });
            let min = min_n.unwrap_or(if min_v.is_some() || max_v.is_some() { 0 } else { max });
            // 没写最少时最少等于最多（变量的也一样）
            let min_v = min_v.or_else(|| if min_n.is_none() { max_v.clone() } else { None });
            let count = (max_v.is_some() || min_v.is_some()).then(|| Box::new((min_v, max_v)));
            let mut choices = Vec::new();
            let mut paws = Vec::new();
            for name in names.split(',') {
                let line = svars.get(name.trim()).ok_or_else(|| Unsupported(format!("找不到模式 {name}")))?;
                // 爪印：每个模式的花费写在模式那一行（card/effects/flow_rare.rs）
                let (line, paw) = crate::card::effects::flow_rare::strip_pawprint(line)?;
                paws.push(paw);
                let choice = compile(&line, svars)?;
                // 模式里再套模式：with_modes 只接选中模式的节点，里层的模式会被悄悄丢掉
                if choice.modes.is_some() {
                    return Err(Unsupported(format!("模式 {} 里又套了模式咒语", name.trim())));
                }
                choices.push(choice);
            }
            let ext = crate::card::effects::flow_rare::take_mode_rules(&mut p, paws, svars)?;
            // 模式后面接的子异能：接到每个模式的末尾（不能自己取目标）
            if let Some(sub) = p.take("SubAbility") {
                let line = svars.get(&sub).ok_or_else(|| Unsupported(format!("找不到子异能 {sub}")))?;
                let tail = compile(line, svars)?;
                if !tail.slots.is_empty() || tail.modes.is_some() {
                    return Err(Unsupported("模式咒语的子异能取目标".into()));
                }
                for c in choices.iter_mut() {
                    c.nodes.extend(tail.nodes.iter().cloned());
                }
            }
            // 由对手选、或随机选的无目标模式咒语：结算时再选（card/effects/flow_rare.rs）
            if let Some(e) = crate::card::effects::flow_rare::charm_as_choice(&mut p, &choices, svars, ab)? {
                p.finish(&api)?;
                ab.nodes.push(Node { effect: e, condition, optional });
                return Ok(());
            }
            p.finish(&api)?;
            ab.modes = Some(Box::new(Modes { choices, min, max, count, ext }));
            return Ok(());
        }
        "SetState" | "Manifest" | "Cloak" => {
            let mut w = |p: &mut Params| who(p, Some(Defined::Itself));
            let f = crate::card::faces::compile_effect(&api, &mut p, svars, &mut w)?.ok_or_else(|| Unsupported(format!("效果 {api}")))?;
            Effect::Form(f)
        }
        // 每位牌手各挑几张记下（Juggle the Performance）
        "ChooseCard" if p.peek("ChosenMap").is_some() && p.peek("AtRandom").is_some() => Effect::Obj(Box::new(crate::effects::objects::compile("ChooseMap", &mut p, svars, own_slot, last_slot)?)),
        api if crate::effects::objects::handles(api) => Effect::Obj(Box::new(crate::effects::objects::compile(api, &mut p, svars, own_slot, last_slot)?)),
        other if crate::card::seat::handles(other) => crate::card::seat::compile(other, &mut p, svars, ab, own_slot, last_slot, depth)?,
        other if crate::card::effects::flow::handles(other) => crate::card::effects::flow::compile(other, &mut p, svars, ab, own_slot, last_slot, depth)?,
        other if crate::card::keyword::rare::claims_effect(other, &p) => crate::card::keyword::rare::compile_effect(other, &mut p)?.ok_or_else(|| Unsupported(format!("效果 {other}")))?,
        other if crate::card::effects::misc::handles(other) => crate::card::effects::misc::compile(other, &mut p, svars, ab, own_slot, last_slot, depth)?,
        // 寻获、强度（Arena 数字牌，card/effects/digital.rs）
        other if crate::card::effects::digital::handles(other) => crate::card::effects::params::fxp(crate::card::effects::params::FxpEffect::Digital(Box::new(crate::card::effects::digital::compile(other, &mut p, svars, own_slot, last_slot)?))),
        other => return Err(Unsupported(format!("效果 {other}"))),
    };
    // 群体效果取了牌手目标：只管那位牌手的（card/seat.rs）
    let effect = crate::card::seat::scope_all_to_target(effect, &api, own_slot.map(|i| (i, &ab.slots[i])))?;
    // 效果上的「由某人决定要不要做」（抓牌：每位抓牌的人自己决定）
    let effect = match p.take("OptionalDecider") {
        None => effect,
        Some(d) => crate::card::seat::optional_effect(effect, &d, last_slot)?,
    };
    let marked = !remember.is_empty() || fxp.needs_mark();
    if marked || prep.needs_mark(&api) {
        ab.nodes.push(crate::card::effects::flow::flow_node(crate::card::effects::flow::FlowEffect::Mark));
    }
    let fxp_before = crate::card::effects::params::before(&fxp, &effect, &api, ab, own_slot)?;
    let effect = crate::card::effects::params::wrap(effect, &fxp, own_slot, last_slot)?;
    let after = crate::card::effects::misc::after_effect(&api, &prep, &effect, condition.clone(), marked, svars)?;
    ab.nodes.extend(crate::card::effects::misc::before_effect(&prep, condition.clone(), own_slot, last_slot)?);
    ab.nodes.extend(fxp_before.into_iter().map(|n| Node { condition: condition.clone(), ..n }));
    // 「你可以牺牲（至多）n 个」：答了可以之后挑 0 到 n 个，不是非得 n 个（变形地脉「牺牲任意数量的地」）。
    // Forge 的 Sacrifice 在 Optional$ 且没写 StrictAmount$ 时就是这样（最少 0、最多 n）
    let effect = match effect {
        Effect::Sacrifice { valid, amount, who } if optional && amount != Amount::Fixed(1) && who == Who::Defined(Defined::You) => {
            Effect::Fxp(Box::new(crate::card::effects::params::FxpEffect::SacrificeX { valid, amount, who, destroy: false, strict: false, random: false, any: true }))
        }
        e => e,
    };
    // 牌手动作的「可以」由做事的那位牌手答（card/seat.rs）
    let (effect, optional) = match optional {
        false => (effect, false),
        true => match crate::card::seat::optional_by_actor(effect) {
            Ok(e) => (e, false),
            Err(e) => (e, true),
        },
    };
    ab.nodes.push(Node { effect, condition: condition.clone(), optional });
    // 记下「施放／使用了哪张」只看效果节点留下的事件，效果没做就什么也记不下：不再查一遍条件：
    // 世间导径「如果你本回合未施放过咒语」在施放之后再查永远不成立，记不下施放的牌，「不能再施放」也就没生效
    let played_rem = |n: &Node| matches!(&n.effect, Effect::Fxp(f) if matches!(**f, crate::card::effects::params::FxpEffect::Remember { what: crate::card::effects::params::RemWhat::Played { .. }, .. }));
    ab.nodes.extend(crate::card::effects::params::after(&fxp, !remember.is_empty()).into_iter().map(|n| if played_rem(&n) { n } else { Node { condition: condition.clone(), ..n } }));
    ab.nodes.extend(after);
    ab.nodes.extend(remember.into_iter().map(|r| crate::card::effects::flow::flow_node(crate::card::effects::flow::FlowEffect::Remember(r))));
    let sub = p.take("SubAbility");
    p.finish(&api)?;
    let main_end = ab.nodes.len();
    // 子异能名字找不到：只有一个以它开头的定义就是笔误（Nascent Metamorph 写 DBCleanup、定义成 DBCleanupOne，
    // 缺了清理会把上次记住的牌带到下次），用那个；否则照 Forge 当作没有子异能（Peace Talks 那种多写的名字）
    let line = sub.and_then(|s| {
        svars.get(&s).or_else(|| {
            let mut near = svars.iter().filter(|(k, _)| k.starts_with(s.as_str()));
            match (near.next(), near.next()) {
                (Some((_, v)), None) => Some(v),
                _ => None,
            }
        })
    });
    if let Some(line) = line {
        let had_modes = ab.modes.is_some();
        compile_into(line, svars, ab, depth + 1)?;
        // 闸门只管它后面的节点，接在后面的模式不归它管
        if gated.is_some() && !had_modes && ab.modes.is_some() {
            return Err(Unsupported("「除非付费」后面接模式咒语".into()));
        }
    }
    // 闸门管的本效果与子异能各占几个节点，这时才数得出
    if gated.is_some() {
        let total = ab.nodes.len();
        if let Effect::Keyword(crate::card::keyword::additions::KwEffect::Gate(g)) = &mut ab.nodes[gate_at].effect {
            if let crate::card::keyword::additions::GateKind::Branch { main, subs, .. } = &mut g.kind {
                *main = main_end - gate_at - 1;
                *subs = total - main_end;
            }
        }
    }
    Ok(())
}

fn take_valid(p: &mut Params, key: &str) -> Result<ValidExpr, Unsupported> {
    ValidExpr::parse(&p.take(key).ok_or_else(|| Unsupported(format!("缺 {key}")))?)
}

fn take_keywords(p: &mut Params) -> Result<Vec<Keyword>, Unsupported> {
    // 「所选类别的地行」「所选颜色的辟邪」：结算时按来源记下的取（card/keyword/dynamic.rs）
    if matches!(p.peek("DefinedKW"), Some(d @ ("ChosenType" | "ChosenColor")) if p.peek("KW").is_some_and(|k| k.contains(&format!(":{d}")))) {
        p.take("DefinedKW");
    }
    match p.take("KW") {
        None => Ok(vec![]),
        Some(list) => list.split('&').map(|k| Keyword::parse_granted(k.trim())).collect(),
    }
}

/// `ValidTgts$` 及其配套参数 → 目标位。
fn take_slot(p: &mut Params, api: &str, svars: &BTreeMap<String, String>) -> Result<Option<TargetSlot>, Unsupported> {
    let Some(v) = p.take("ValidTgts") else {
        if p.peek("TargetMin").is_some() || p.peek("TargetMax").is_some() {
            return Err(Unsupported("TargetMin 没有 ValidTgts".into()));
        }
        return Ok(None);
    };
    // `TgtZone$ Stack | ValidTgts$ Activated.YouCtrl,Triggered.YouCtrl`：说的是异能的种类，等于写了 TargetType
    let v = if p.peek("TargetType").is_none() && p.peek("TgtZone") == Some("Stack") && v.split(',').all(|a| matches!(a.trim().split('.').next(), Some("Activated" | "Triggered" | "Ability" | "SpellAbility"))) {
        p.map_insert("TargetType", &v);
        "Card".to_string()
    } else {
        v
    };
    // 指堆叠上的东西时，开头的 `Activated`／`Triggered` 是异能的种类，不是「触发它的那张牌」
    let mut valid = if p.peek("TargetType").is_some() { crate::card::filter::defined::stack_valid(&v)? } else { ValidExpr::parse(&v)? };
    // 「那位牌手操控的目标生物」：目标还要由点名的牌手操控（card::seat）
    if let Some(d) = p.take("TargetsWithDefinedController") {
        valid = crate::card::seat::with_controller(valid, &d, None)?;
    }
    let (min, max, mut count) = crate::card::slot::take(p, svars)?;
    // 变量的一边先按「不限」记，真正的界在取目标时算（Game::slot_bounds）
    let min = if count.min.is_some() { Some(0) } else { min };
    let max = if count.max.is_some() { Some(u32::MAX) } else { max };
    let (min, max) = match (min, max) {
        (None, None) => (1, 1),
        (Some(a), None) => (a, a.max(1)),
        (None, Some(b)) => (1.min(b), b),
        (Some(a), Some(b)) => (a, b),
    };
    let zone = match (p.take("TgtZone").as_deref(), p.take("TargetType").as_deref()) {
        (_, Some("Spell")) => Zone::Stack,
        // 堆叠上的异能、带要求的咒语（card::slot）
        (_, Some(t)) => {
            count.stack = Some(crate::card::slot::parse_stack_kinds(t)?);
            Zone::Stack
        }
        // 多个区：第一个记在目标位上，其余记进搭配参数（card::slot）
        (Some(z), None) if z.contains(',') => {
            let mut zs = parse_zones(z)?;
            let first = zs.remove(0);
            count.zones = zs;
            first
        }
        (Some(z), None) => parse_zone(z)?,
        (None, None) if api == "ChangeZone" => match p.peek("Origin") {
            Some("Graveyard") => Zone::Graveyard,
            Some("Battlefield") | None => Zone::Battlefield,
            // 目标是牌手（「目标牌手从手里……」），区域无所谓
            Some(_) if valid.is_players_only() => Zone::Battlefield,
            // 目标就在来源区里（放逐区的牌、堆叠上的咒语、「战场或坟场里的生物」）：同 TgtZone$
            Some(o) if !o.contains("Hand") && !o.contains("Library") && o != "Any" => {
                let mut zs = parse_zones(o)?;
                let first = zs.remove(0);
                count.zones = zs;
                first
            }
            Some(o) => return Err(Unsupported(format!("目标在 {o}"))),
        },
        // 反击、复制、改目标、夺咒语：没写 TargetType 也是堆叠上的咒语（拉翠「复制目标瞬间或法术咒语」）
        (_, None) if matches!(api, "Counter" | "CopySpellAbility" | "ChangeTargets" | "ControlSpell") => Zone::Stack,
        (None, None) => Zone::Battlefield,
    };
    Ok(Some(TargetSlot { valid, zone, min, max, count: (!count.is_empty()).then(|| Box::new(count)) }))
}

fn parse_zone(s: &str) -> Result<Zone, Unsupported> {
    Ok(match s.trim() {
        "Battlefield" => Zone::Battlefield,
        "Hand" => Zone::Hand,
        "Graveyard" => Zone::Graveyard,
        "Library" => Zone::Library,
        "Exile" => Zone::Exile,
        "Stack" => Zone::Stack,
        "Command" | "AttractionDeck" | "ContraptionDeck" => Zone::Command,
        "Sideboard" => Zone::Sideboard,
        z => return Err(Unsupported(format!("区域 {z}"))),
    })
}

fn parse_zones(s: &str) -> Result<Vec<Zone>, Unsupported> {
    if matches!(s.trim(), "Any" | "All") {
        // Gone＝凭空（衍生物产生）；Command 含游乐／奇械副牌库与命令区
        return Ok(vec![Zone::Library, Zone::Hand, Zone::Battlefield, Zone::Graveyard, Zone::Exile, Zone::Stack, Zone::Command, Zone::Gone]);
    }
    // 「离开战场去了别处」的清单里带着赌注区：我们的对局不赌牌，没有这个区
    s.split(',').filter(|z| !(s.contains(',') && z.trim() == "Ante")).map(parse_zone).collect()
}

pub fn parse_zones_opt(s: Option<String>) -> Result<Option<Vec<Zone>>, Unsupported> {
    s.map(|s| parse_zones(&s)).transpose()
}

#[allow(dead_code)]
fn defined_only(d: &str) -> Result<Defined, Unsupported> {
    match parse_defined(d, None)? {
        Who::Defined(d) => Ok(d),
        Who::Slot(_) => Err(Unsupported(format!("点名 {d}"))),
    }
}

pub fn parse_defined(d: &str, last_slot: Option<usize>) -> Result<Who, Unsupported> {
    let slot = || last_slot.ok_or_else(|| Unsupported(format!("点名 {d} 但没有目标")));
    Ok(Who::Defined(match d.trim() {
        // `SourceFirstSpell`：在堆叠上起动的异能的来源就是那个咒语自己
        "Self" | "CARDNAME" | "Card.Self" | "SourceFirstSpell" => Defined::Itself,
        "You" => Defined::You,
        "Opponent" | "Player.Opponent" => Defined::Opponents,
        "Player" => Defined::EachPlayer,
        "ActivePlayer" => Defined::ActivePlayer,
        // 前面已有不止一个目标位：Forge 的 Targeted 是整串异能的全部目标（AbilityUtils 走 getAllTargetChoices）
        "Targeted" | "TargetedCard" if last_slot.is_some_and(|i| i > 0) => Defined::Mem(crate::card::effects::flow::MemRef::AllSlots),
        "Targeted" | "ParentTarget" | "ParentTargeted" | "TargetedCard" | "TargetedPlayer" => return Ok(Who::Slot(slot()?)),
        "TargetedController" => Defined::TargetedController(slot()?),
        "TargetedOwner" => Defined::TargetedOwner(slot()?),
        "TriggeredCard" | "TriggeredCardLKICopy" => Defined::TriggeredCard,
        "TriggeredNewCardLKICopy" | "TriggeredNewCard" => Defined::TriggeredNewCard,
        "TriggeredCardController" => Defined::TriggeredCardController,
        "TriggeredPlayer" | "TriggeredActivator" => Defined::TriggeredPlayer,
        "TriggeredAttacker" | "TriggeredAttackerLKICopy" => Defined::TriggeredAttacker,
        "TriggeredBlocker" | "TriggeredBlockerLKICopy" => Defined::TriggeredBlocker,
        "TriggeredTarget" => Defined::TriggeredTarget,
        // 征召触发里被征召的生物（触发上下文的目标位，见 triggers/modes.rs）
        "TriggeredEnlisted" => Defined::TriggeredTarget,
        // 替代效果里：被替代的事件的对象（与触发共用上下文）
        "ReplacedTarget" => Defined::TriggeredTarget,
        "ReplacedSource" => Defined::TriggeredCard,
        "ReplacedSourceController" => Defined::TriggeredCardController,
        "ReplacedPlayer" => Defined::TriggeredPlayer,
        "Enchanted" => Defined::Enchanted,
        "Equipped" => Defined::Equipped,
        "ReplacedCard" => Defined::ReplacedCard,
        "TriggeredTargetLKICopy" => Defined::TriggeredTarget,
        // 被放指示物、被卸下结附的那个对象（触发上下文里记在 target）
        "TriggeredObject" | "TriggeredObjectLKICopy" => Defined::TriggeredTarget,
        "TriggeredSource" | "TriggeredSourceLKICopy" => Defined::TriggeredSource,
        "TriggeredSpellAbility" => Defined::TriggeredSpell,
        "TriggeredSources" => Defined::TriggeredSources,
        "TriggeredCards" => Defined::TriggeredCards,
        "TriggeredDefendingPlayer" => Defined::TriggeredDefendingPlayer,
        "ThisTargetedCard" => return Ok(Who::Slot(slot()?)),
        // 咒语自己（「把 ~ 洗回牌库」）
        "Parent" | "CorrectedSelf" => Defined::Itself,
        "ExiledWith" => Defined::ExiledWith,
        // 这一次放逐费用付的牌：不是「随它放逐」的全部记录，也不含搜集证据放逐的（`Collected`）
        "ExiledCards" => Defined::X(Box::new(crate::card::filter::players_defined::XDefined::PaidExiledCards)),
        "TriggeredSourceController" | "TriggeredSourceSAController" => Defined::CtrlOf(Box::new(Defined::TriggeredSource)),
        "TriggeredSpellAbilityController" => Defined::CtrlOf(Box::new(Defined::TriggeredSpell)),
        "TriggeredAttackerController" => Defined::CtrlOf(Box::new(Defined::TriggeredAttacker)),
        "TriggeredBlockerController" => Defined::CtrlOf(Box::new(Defined::TriggeredBlocker)),
        "TriggeredTargetController" => Defined::CtrlOf(Box::new(Defined::TriggeredTarget)),
        "TriggeredCardOwner" => Defined::OwnerOf(Box::new(Defined::TriggeredCard)),
        "CardOwner" => Defined::OwnerOf(Box::new(Defined::Itself)),
        "SourceController" => Defined::CtrlOf(Box::new(Defined::Itself)),
        other => {
            if let Some(d) = crate::card::seat::parse_defined(other, last_slot) {
                return Ok(Who::Defined(d));
            }
            if let Some(m) = crate::card::effects::flow::parse_mem_defined(other) {
                return Ok(Who::Defined(m));
            }
            if let Some(r) = crate::card::filter::players_defined::parse_defined(other, last_slot) {
                return r.map(Who::Defined);
            }
            return match crate::card::filter::defined::parse(other, last_slot) {
                Some(r) => r.map(Who::Defined),
                None => Err(Unsupported(format!("点名 {other}"))),
            };
        }
    }))
}

pub fn named_condition(c: &str) -> Result<Condition, Unsupported> {
    Ok(match c {
        "Kicked" => Condition::Kicked,
        "NotKicked" => Condition::NotKicked,
        "PlayerTurn" => Condition::YourTurn,
        "NotPlayerTurn" => Condition::NotYourTurn,
        "OptionalCost" => Condition::OptionalCostPaid,
        "Threshold" => Condition::Threshold,
        "Delirium" => Condition::Delirium,
        "Metalcraft" => Condition::Metalcraft,
        "Hellbent" => Condition::Hellbent,
        other => match crate::card::seat::named_condition(other) {
            Some(c) => Condition::Seat(c),
            None => match crate::card::keyword::rare::named_condition(other).map(Condition::Kw).or_else(|| crate::card::count::history::named_condition(other)) {
                Some(c) => return Ok(c),
                None => return Err(Unsupported(format!("条件 {other}"))),
            },
        },
    })
}

/// 静态能力的出现条件：`IsPresent$`／`CheckSVar$`／`Condition$`。
pub fn take_static_condition(p: &mut Params, svars: &BTreeMap<String, String>) -> Result<Option<Condition>, Unsupported> {
    if let Some(c) = p.take("Condition") {
        return named_condition(&c).map(Some);
    }
    if let Some(v) = p.take("IsPresent") {
        let c = p.take("PresentCompare").unwrap_or_else(|| "GE1".into());
        if let Some((cmp, n)) = Cmp::parse_with_number(&c) {
            return crate::card::count::present_in(p.take("PresentZone"), ValidExpr::parse(&v)?, cmp, n).map(Some);
        }
        // 右边是变量：数出来再比
        let (cmp, rhs) = crate::card::count::turn_stats::parse_cmp(&c, svars)?;
        let count = match crate::card::count::present_in(p.take("PresentZone"), ValidExpr::parse(&v)?, Cmp::Ge, 0)? {
            Condition::Present { valid, .. } => Amount::CountValid(valid),
            Condition::Compare { amount, .. } => amount,
            _ => return Err(Unsupported(format!("条件比较 {c}"))),
        };
        return Ok(Some(crate::card::count::turn_stats::compare(count, cmp, rhs)));
    }
    if let Some(v) = p.take("CheckSVar") {
        let (cmp, rhs) = crate::card::count::turn_stats::parse_cmp(&p.take("SVarCompare").unwrap_or_else(|| "GE1".into()), svars)?;
        return Ok(Some(crate::card::count::turn_stats::compare(Amount::parse(&v, svars)?, cmp, rhs)));
    }
    // 第二个 IsPresent（「有生物在进攻、也有生物在阻挡」）
    if let Some(v) = p.take("IsPresent2") {
        let c = p.take("PresentCompare2").unwrap_or_else(|| "GE1".into());
        let (cmp, n) = Cmp::parse_with_number(&c).ok_or_else(|| Unsupported(format!("PresentCompare2 {c}")))?;
        return crate::card::count::present_in(p.take("PresentZone2"), ValidExpr::parse(&v)?, cmp, n).map(Some);
    }
    Ok(None)
}

/// 节点的条件：几种写法可以同时出现（都要成立），见 card/effects/flow_rare.rs 的 extra_conditions。
pub(crate) fn take_condition(p: &mut Params, svars: &BTreeMap<String, String>) -> Result<Option<Condition>, Unsupported> {
    p.take("ConditionDescription");
    let mut all = crate::card::effects::flow_rare::extra_conditions(p, svars)?;
    while let Some(c) = take_condition_one(p, svars)? {
        all.push(c);
    }
    Ok(match all.len() {
        0 => None,
        1 => all.pop(),
        _ => Some(Condition::All(all)),
    })
}

fn take_condition_one(p: &mut Params, svars: &BTreeMap<String, String>) -> Result<Option<Condition>, Unsupported> {
    // 「没付可选费用时」：付了记 1、没付记 0，比 0
    if p.peek("Condition") == Some("OptionalCost") && p.peek("ConditionOptionalPaid").is_some() {
        p.take("Condition");
        return match p.take("ConditionOptionalPaid").as_deref() {
            Some("True") => Ok(Some(Condition::OptionalCostPaid)),
            Some("False") => Ok(Some(Condition::Compare { amount: Amount::parse("Count$OptionalGenericCostPaid.1.0", svars)?, cmp: Cmp::Eq, n: 0 })),
            o => Err(Unsupported(format!("ConditionOptionalPaid {o:?}"))),
        };
    }
    if let Some(c) = p.take("Condition") {
        return named_condition(&c).map(Some);
    }
    if let Some(d) = p.take("ConditionDefined") {
        let mut present = p.take("ConditionPresent").unwrap_or_else(|| "Card,Player".into());
        // 点名的还得在某个区（`ConditionZone$`）：并进每一项筛选
        if let Some(z) = p.take("ConditionZone") {
            present = present.split(',').map(|v| if v.contains('.') { format!("{v}+inZone{z}") } else { format!("{v}.inZone{z}") }).collect::<Vec<_>>().join(",");
        }
        let valid = ValidExpr::parse(&present)?;
        let who = crate::card::effects::flow::parse_any_defined(&d, None, None)?;
        let (cmp, n) = match p.take("ConditionCompare") {
            Some(c) => match Cmp::parse_with_number(&c) {
                Some(x) => x,
                // 右边是变量：数出点名里符合的个数再比（card::cnt）
                None => return crate::card::count::history::defined_compare(who, valid, &c, svars).map(Some),
            },
            None => (Cmp::Ge, 1),
        };
        return Ok(Some(Condition::DefinedCount { who, valid, cmp, n }));
    }
    if let Some(v) = p.take("ConditionPresent") {
        // Pay Tribute to Me 把比较写成了 PresentCompare$
        let compare = p.take("ConditionCompare").or_else(|| p.take("PresentCompare"));
        let (cmp, n) = match compare {
            Some(c) => match Cmp::parse_with_number(&c) {
                Some(x) => x,
                None => {
                    let (cmp, rhs) = crate::card::count::turn_stats::parse_cmp(&c, svars)?;
                    let count = match crate::card::count::present_in(p.take("ConditionZone"), ValidExpr::parse(&v)?, Cmp::Ge, 0)? {
                        Condition::Present { valid, .. } => Amount::CountValid(valid),
                        Condition::Compare { amount, .. } => amount,
                        _ => return Err(Unsupported(format!("条件比较 {c}"))),
                    };
                    return Ok(Some(crate::card::count::turn_stats::compare(count, cmp, rhs)));
                }
            },
            None => (Cmp::Ge, 1),
        };
        return crate::card::count::present_in(p.take("ConditionZone"), ValidExpr::parse(&v)?, cmp, n).map(Some);
    }
    if let Some(v) = p.take("ConditionCheckSVar") {
        let c = p.take("ConditionSVarCompare").unwrap_or_else(|| "GE1".into());
        return crate::card::count::turn_stats::compare_text(Amount::parse(&v, svars)?, &c, svars).map(Some);
    }
    Ok(None)
}
