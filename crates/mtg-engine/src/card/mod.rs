//! 卡牌定义：从 Forge 格式的卡牌脚本编译成带类型的定义。
//!
//! 编译是「全有或全无」：脚本里只要有一处还不认识，整张牌就判为不支持（[`Unsupported`]，附原因），
//! 绝不带着没读懂的部分上桌。按局选引擎时，本局有任何一张不支持的牌就回退 Forge。

pub mod ability;
pub mod activated;
pub mod cost;
pub mod count;
pub mod dialect;
pub mod diy_types;
pub mod duration;
pub mod effects;
pub mod faces;
pub mod filter;
pub mod keyword;
pub mod play_hint;
pub mod replacement;
pub mod salvage;
pub mod script;
pub mod seat;
pub mod slot;
pub mod statics;
pub mod trigger;



use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Serialize;

pub use crate::card::ability::{Ability, Amount, Defined, Effect, ManaProduce, TargetSlot, Who};
pub use crate::card::cost::{Cost, CostPart};
pub use crate::card::faces::Layout;
pub use crate::card::keyword::Keyword;
pub use crate::card::replacement::{ReplAction, ReplEvent, ReplacementDef};
pub use crate::card::statics::{Mod, StaticAbility, StaticDef};
pub use crate::card::trigger::{TriggerDef, TriggerMode};
pub use crate::card::filter::valid::ValidExpr;

use crate::mana::{Color, ManaCost};
use crate::state::Zone;
use crate::card::script::{Params, RawCard};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, serde::Deserialize)]
pub enum CardType {
    Artifact,
    Battle,
    Creature,
    Enchantment,
    Instant,
    Kindred,
    Land,
    Planeswalker,
    Sorcery,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Supertype {
    Basic,
    Legendary,
    Snow,
    World,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct TypeLine {
    pub supertypes: Vec<Supertype>,
    pub types: Vec<CardType>,
    pub subtypes: Vec<String>,
}

impl TypeLine {
    pub fn parse(s: &str) -> TypeLine {
        let mut line = TypeLine::default();
        let mut words = s.split_whitespace().peekable();
        while let Some(w) = words.next() {
            match w {
                // 唯一带空格的生物类别（205.3m）：拆成两个词，「时间领主」就谁都认不出来了（塔迪斯、博士一族）
                "Time" if words.peek() == Some(&"Lord") => {
                    words.next();
                    line.subtypes.push("Time Lord".to_string());
                }
                "Basic" => line.supertypes.push(Supertype::Basic),
                "Legendary" => line.supertypes.push(Supertype::Legendary),
                "Snow" => line.supertypes.push(Supertype::Snow),
                "World" => line.supertypes.push(Supertype::World),
                "Artifact" => line.types.push(CardType::Artifact),
                "Battle" => line.types.push(CardType::Battle),
                "Creature" => line.types.push(CardType::Creature),
                "Enchantment" => line.types.push(CardType::Enchantment),
                "Instant" => line.types.push(CardType::Instant),
                "Tribal" | "Kindred" => line.types.push(CardType::Kindred),
                "Land" => line.types.push(CardType::Land),
                "Planeswalker" => line.types.push(CardType::Planeswalker),
                "Sorcery" => line.types.push(CardType::Sorcery),
                other => line.subtypes.push(other.to_string()),
            }
        }
        line
    }

    pub fn has(&self, t: CardType) -> bool {
        self.types.contains(&t)
    }

    pub fn has_subtype(&self, s: &str) -> bool {
        self.subtypes.iter().any(|x| x == s)
    }

    pub fn has_supertype(&self, s: Supertype) -> bool {
        self.supertypes.contains(&s)
    }

    pub fn is_permanent(&self) -> bool {
        !self.has(CardType::Instant) && !self.has(CardType::Sorcery)
    }
}

/// 边框颜色：不是特征值（牌的印刷属性），按牌的印次由卡牌库从 Forge 的系列数据推出（Un 系列银边）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize)]
pub enum Border {
    #[default]
    Black,
    White,
    Silver,
    Gold,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, serde::Deserialize)]
pub enum CounterKind {
    P1P1,
    M1M1,
    Named(String),
}

impl CounterKind {
    pub fn loyalty() -> CounterKind {
        CounterKind::Named("LOYALTY".into())
    }

    /// 改攻防的指示物（+1/+1、-0/-1、+2/+0……，122.1a）每个改多少。
    pub fn pt_delta(&self) -> Option<(i32, i32)> {
        match self {
            CounterKind::P1P1 => Some((1, 1)),
            CounterKind::M1M1 => Some((-1, -1)),
            CounterKind::Named(n) => {
                let b = n.as_bytes();
                let part = |s: u8, d: u8| -> Option<i32> {
                    let v = (d as char).to_digit(10)? as i32;
                    match s {
                        b'P' => Some(v),
                        b'M' => Some(-v),
                        _ => None,
                    }
                };
                if b.len() == 4 {
                    Some((part(b[0], b[1])?, part(b[2], b[3])?))
                } else {
                    None
                }
            }
        }
    }

    /// 脚本里同一种指示物大小写不统一（`STUN`／`Stun`、`QUEST`／`Quest`）：具名的一律记成大写，
    /// 放、数、移、显示才对得上（规则作用见 crate::rule_counters）。
    ///
    /// 脚本里的占位词（`ExistingCounter`、`Any`、`EachFromSource`……，见 [`is_counter_placeholder`]）不是指示物：
    /// 漏到这里说明那条写法没有对应的机制，读牌时记一笔，整张牌按不支持处理（[`CardDef::parse_face`]），
    /// 绝不造出一种叫「EXISTINGCOUNTER」的指示物。
    pub fn parse(s: &str) -> CounterKind {
        if is_counter_placeholder(s) {
            PLACEHOLDER_HITS.with(|h| h.borrow_mut().push(s.trim().to_string()));
        }
        Self::parse_name(s)
    }

    /// 计数里的 `CardCounters.ALL`（身上各种指示物合计，见 count 模块）：ALL 在这里是合法写法，不记占位。
    pub fn parse_count(s: &str) -> CounterKind {
        if s.trim().eq_ignore_ascii_case("ALL") {
            return Self::parse_name(s);
        }
        Self::parse(s)
    }

    fn parse_name(s: &str) -> CounterKind {
        match s.trim().to_ascii_uppercase().as_str() {
            "P1P1" => CounterKind::P1P1,
            "M1M1" => CounterKind::M1M1,
            other => CounterKind::Named(other.to_string()),
        }
    }

    /// 计数里的 `ALL`：各种指示物合计（对象和牌手都用这一个判断，见 [`CounterKind::parse_count`]）。
    pub fn is_total(&self) -> bool {
        matches!(self, CounterKind::Named(n) if n == "ALL")
    }

    /// 是不是脚本占位词漏成的「指示物」（运行时最后一道闸：这种种类不许放上任何对象）。
    pub fn is_placeholder(&self) -> bool {
        matches!(self, CounterKind::Named(n) if is_counter_placeholder(n))
    }
}

/// Forge 脚本在 `CounterType`/`CounterTypes`/费用里用来表示「选一种」「每种」「任意种」的占位词，
/// 以及一串用逗号连着的几种。它们各自要由专门的机制解释（选已有种类、逐种、从列表里选……），
/// 永远不能直接当成一种指示物的名字。
pub fn is_counter_placeholder(s: &str) -> bool {
    let t = s.trim();
    if t.contains(',') {
        return true;
    }
    let u = t.to_ascii_uppercase();
    matches!(u.as_str(), "EXISTINGCOUNTER" | "CHOSENFROMLIST" | "EACHFROMSOURCE" | "EACHNOTON" | "ANY" | "ALL" | "TRUE" | "")
        || u.starts_with("EACHTYPE")
        || u.starts_with("CHOSEN")
}

/// `etbCounter:EACH a,b,c:n:…` → 每种一条 `etbCounter:a:n:…`；别的关键字原样。
fn expand_etb_counter_each(k: &str) -> Vec<String> {
    let Some(rest) = k.strip_prefix("etbCounter:EACH ") else { return vec![k.to_string()] };
    let (kinds, tail) = rest.split_once(':').unwrap_or((rest, "1"));
    kinds.split(',').map(str::trim).filter(|t| !t.is_empty()).map(|t| format!("etbCounter:{t}:{tail}")).collect()
}

thread_local! {
    /// 读一张牌期间漏进 [`CounterKind::parse`] 的占位词。
    static PLACEHOLDER_HITS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// 起动式异能（602）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Activated {
    pub cost: Cost,
    pub ability: Ability,
    pub sorcery_speed: bool,
    /// 在哪个区能起动（默认战场）
    pub zone: Zone,
    pub once_per_turn: bool,
}

impl Activated {
    /// 忠诚异能（606）：费用里有忠诚指示物的增减。
    pub fn is_loyalty(&self) -> bool {
        self.cost.parts.iter().any(|p| matches!(p, CostPart::AddCounter { kind, .. } | CostPart::SubCounter { kind, .. } | CostPart::SubCounterX { kind } if *kind == CounterKind::loyalty()))
    }
}

/// 法术力异能（605）：不用堆叠。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ManaAbility {
    pub cost: Cost,
    pub produce: ManaProduce,
    pub amount: u32,
    /// 附带效果、用途限制、起动条件
    pub ext: crate::card::activated::ManaExt,
}

impl ManaAbility {
    /// 「加 {B}{R}」这种一串不同符号的：每种产哪几点（第一点在 `produce`/`amount`，其余在附带效果最前面）。
    /// 不是这种写法、此刻产不出或每位牌手各加的返回 None。要数「这条一共产几点」的都读它，别只看 `amount`。
    pub fn symbols(&self) -> Option<Vec<(ManaProduce, u32)>> {
        let k = self.ext.extra_symbols as usize;
        if k == 0 || self.amount == 0 || self.ext.each_player || !matches!(self.produce, ManaProduce::Color(_) | ManaProduce::Colorless) {
            return None;
        }
        let nodes = self.ext.then.as_ref()?.nodes.get(..k)?;
        let mut out = vec![(self.produce.clone(), self.amount)];
        for n in nodes {
            let ability::Effect::AddMana { produce: produce @ (ManaProduce::Color(_) | ManaProduce::Colorless), amount: ability::Amount::Fixed(a), to: None } = &n.effect else { return None };
            match out.iter_mut().find(|(p, _)| p == produce) {
                Some((_, m)) => *m = m.saturating_add((*a).max(0) as u32),
                None => out.push((produce.clone(), (*a).max(0) as u32)),
            }
        }
        Some(out)
    }

    /// 起动一次产几点（一串符号的合起来数）。
    pub fn total(&self) -> u32 {
        self.symbols().map_or(self.amount, |s| s.iter().fold(0, |t: u32, (_, n)| t.saturating_add(*n)))
    }

    /// 一串符号整个换成一种产法（「改产……」的替代效果）：总点数并到 `amount`，附带的那几点去掉。
    pub(crate) fn merge_symbols(&mut self) {
        if self.symbols().is_none() {
            return;
        }
        self.amount = self.total();
        let k = self.ext.extra_symbols as usize;
        if let Some(t) = self.ext.then.as_mut() {
            t.nodes.drain(..k);
            if t.nodes.is_empty() {
                self.ext.then = None;
            }
        }
        self.ext.extra_symbols = 0;
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CardDef {
    pub name: String,
    pub mana_cost: ManaCost,
    pub types: TypeLine,
    pub colors: Vec<Color>,
    /// 印刷攻防；`*` 的由特征定义能力（第 7a 层）给出，这里记 0
    pub pt: Option<(i32, i32)>,
    pub keywords: Vec<Keyword>,
    /// 瞬间、法术结算时做的事。永久物咒语没有这一项，结算就是进战场。
    pub spell: Option<Ability>,
    pub activated: Vec<Activated>,
    pub mana_abilities: Vec<ManaAbility>,
    pub triggers: Vec<TriggerDef>,
    pub statics: Vec<StaticAbility>,
    pub replacements: Vec<ReplacementDef>,
    /// 这张牌会产生的衍生物（脚本名 → 定义），由卡牌库在读牌时填好
    #[serde(skip)]
    pub tokens: BTreeMap<String, Arc<CardDef>>,
    /// 关键字、费用这一块的附加定义（附加费用……）
    pub ext: crate::card::keyword::additions::CardExt,
    /// 初始忠诚（鹏洛客，306.5b）
    pub loyalty: Option<i32>,
    /// 初始防御（战役，310.4）
    pub defense: Option<i32>,
    /// 牌的形态；多面牌的其他面在 `faces`（含义见 [`Layout`]）
    pub layout: Layout,
    #[serde(skip)]
    pub faces: Vec<Arc<CardDef>>,
    /// 这张牌的机制带出的异能（章节、职业等级……），见 faces 模块
    pub extra: crate::card::faces::Extra,
    /// 牌手、指挥官这一块（同伴、先锋化身、地城房间……），见 seat 模块
    pub seat: crate::card::seat::SeatDef,
    /// 编译前的脚本原文（单面的牌才有）：文字改变效果（613.1c，第 3 层）改写它再重编
    #[serde(skip)]
    pub source: Option<Arc<str>>,
    /// 边框颜色（卡牌库按印次填；衍生物与没有系列数据的按黑边）
    pub border: Border,
}

/// 这张牌为什么还不能跑。原因按「哪类积木」归类，拿来排实现优先级。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unsupported(pub String);

impl CardDef {
    pub fn parse(text: &str) -> Result<CardDef, Unsupported> {
        if let Some(multi) = crate::card::faces::parse_multi(text) {
            // 整张的原文也留着：文字改变改写多面牌时按整张重编（各面一起改，effects/text_change.rs）
            return multi.map(|mut d| {
                if d.source.is_none() {
                    d.source = Some(Arc::from(text));
                }
                d
            });
        }
        CardDef::parse_face(text)
    }

    /// 单独一面（或普通的牌）。
    pub(crate) fn parse_face(text: &str) -> Result<CardDef, Unsupported> {
        // 占位词闸：这一面读完之后，凡有占位词被当成了指示物名字，整面不支持（见 CounterKind::parse）。
        // 嵌套读（衍生物、另一面）各记各的，外层的记录先收起来、读完再放回。
        let outer = PLACEHOLDER_HITS.with(|h| std::mem::take(&mut *h.borrow_mut()));
        let def = Self::parse_face_inner(text);
        let hits = PLACEHOLDER_HITS.with(|h| std::mem::replace(&mut *h.borrow_mut(), outer));
        match (def, hits.first()) {
            (Ok(_), Some(w)) => Err(Unsupported(format!("指示物种类占位词 {w} 没有对应机制"))),
            (d, _) => d,
        }
    }

    fn parse_face_inner(text: &str) -> Result<CardDef, Unsupported> {
        let raw = RawCard::parse(text)?;
        // 只在赌牌时用的牌：开局前就拿出套牌（card/keyword/rare.rs 的 ANTE_ONLY），异能照读；读不懂的清空异能也不碍事
        let ante_only = raw.keywords.iter().any(|k| k.trim() == crate::card::keyword::rare::ANTE_ONLY);
        if !ante_only {
            return Self::compile_face(raw, text);
        }
        Self::compile_face(raw, text).or_else(|_| {
            let mut raw = RawCard::parse(text)?;
            raw.abilities.clear();
            raw.triggers.clear();
            raw.statics.clear();
            raw.replacements.clear();
            Self::compile_face(raw, text)
        })
    }

    fn compile_face(mut raw: RawCard, text: &str) -> Result<CardDef, Unsupported> {
        raw.abilities = crate::card::activated::split_extra_zones(std::mem::take(&mut raw.abilities));
        // `etbCounter:EACH P1P1,Flying,SHIELD:1:…`：带着这几种各 n 个进场，拆成每种一条（特工工具包）；
        // 不拆的话整串会被当成一种指示物的名字
        raw.keywords = raw.keywords.iter().flat_map(|k| expand_etb_counter_each(k)).collect();
        let pre = crate::card::keyword::rare::preprocess(&mut raw)?;
        // 翻时空套牌的那几串子异能换成一条 PlanarOp（时空竞逐）
        crate::card::seat::planar_deck_svars(&mut raw.svars);
        let svars = &raw.svars;
        // 筛选条件里的变量（`cmcLEX`）要查这张牌的 SVar
        let _scope = crate::card::filter::props::SvarScope::enter(svars);
        // 结算时才写进来的数（超出的伤害……）：先登记名字，数值里认它（card/effects/params.rs）
        let _stored = crate::card::effects::params::StoredScope::enter(&raw);
        let types = TypeLine::parse(&raw.types);
        let mut mana_cost = ManaCost::parse(&raw.mana_cost).map_err(Unsupported)?;
        if raw.alternate_mode.is_some() {
            return Err(Unsupported("多面牌缺另一面".into()));
        }
        let (loyalty, defense) = crate::card::faces::parse_loyalty(&raw, &types)?;
        let colors = match &raw.colors {
            Some(c) => parse_colors(c)?,
            None => mana_cost.colors(),
        };

        let mut keywords = Vec::new();
        let mut replacements = Vec::new();
        let mut card_ext = crate::card::keyword::additions::CardExt { mode_costs: pre.mode_costs, no_mana_cost: raw.mana_cost.trim().eq_ignore_ascii_case("no cost"), ..crate::card::keyword::additions::CardExt::default() };
        let mut extra = crate::card::faces::Extra::default();
        let mut kw_statics = Vec::new();
        let mut kw_acc = crate::card::keyword::rare::KwAcc::default();
        let mut seat_def = crate::card::seat::SeatDef::default();
        let mut seat_triggers = Vec::new();
        let mut seat_activated = Vec::new();
        seat_def.text_identity = crate::card::seat::text_identity(&raw.oracle);
        seat_def.attraction_lights = raw.lights.clone();
        seat_def.attraction_variants = raw.light_variants.clone();
        if let Some(m) = &raw.hand_life {
            seat_def.vanguard = Some(crate::card::seat::parse_vanguard(m)?);
        }
        for k in &raw.keywords {
            if crate::card::seat::take_keyword(k, svars, &mut seat_def, &mut seat_triggers, &mut seat_activated)? {
                continue;
            }
            if let Some(st) = crate::card::faces::keyword_statics(k, svars)? {
                kw_statics.extend(st);
                continue;
            }
            if crate::card::faces::take_keyword(k, svars, &mut extra, &types)? {
                continue;
            }
            if crate::card::keyword::rare::take(k, svars, &mut kw_acc)? {
                continue;
            }
            if let Some(rest) = k.strip_prefix("ETBReplacement:Other:") {
                // 带附加项的（可选、作用于别的进场的牌）见 card/effects/variants.rs
                if rest.contains(':') {
                    replacements.push(crate::card::effects::variants::etb_other(rest, svars)?);
                    continue;
                }
                replacements.push(ReplacementDef::etb_self(rest, svars)?);
                continue;
            }
            if let Some(rest) = k.strip_prefix("ETBReplacement:Copy:") {
                replacements.push(crate::effects::objects::clone_on_entry(rest, svars)?);
                continue;
            }
            // 带条件或数量取 SVar 的进场指示物：`etbCounter:P1P1:2:CheckSVar$ WasKicked:说明`
            if let Some(rest) = k.strip_prefix("etbCounter:") {
                let f: Vec<&str> = rest.split(':').collect();
                let plain = f.len() == 2 || (f.len() >= 3 && (f[2].is_empty() || f[2].eq_ignore_ascii_case("no Condition")));
                // `X` 只有是施放时付的 X（没写 SVar:X 或写的是 xPaid）才走老写法；SVar:X 是别的计数（汇流、坟场生物数……）要按 SVar 算
                let x_paid = svars.get("X").map_or(true, |v| v.trim() == "Count$xPaid");
                let simple_amount = f.get(1).is_some_and(|a| (*a == "X" && x_paid) || a.parse::<i32>().is_ok());
                // 第三段只是说明文字（没有参数）：等于没有条件
                let desc_only = f.len() == 3 && !f[2].contains('$') && !plain;
                // 条件栏空着（`etbCounter:P1P1:X::说明`）老写法认不了，也走这里
                let empty_cond = f.len() >= 3 && f[2].is_empty();
                if f.len() >= 2 && (!(plain && simple_amount) || empty_cond) {
                    let amount = Amount::parse(f[1], svars)?;
                    let cond = if plain || desc_only {
                        crate::card::ability::Condition::All(vec![])
                    } else {
                        let mut cp = Params::parse(f[2])?;
                        // `ValidCard$ Card.Self+escaped`：这张牌自己符合条件
                        let own = cp
                            .take("ValidCard")
                            .map(|v| ValidExpr::parse(&v).map(|valid| crate::card::ability::Condition::DefinedCount { who: Who::Defined(Defined::Itself), valid, cmp: crate::card::filter::valid::Cmp::Ge, n: 1 }))
                            .transpose()?;
                        // 反抗（本回合你有永久物离场）、坚毅（施放它时花了三点同色法术力）
                        let flag = match (cp.take("Revolt").as_deref(), cp.take("Adamant").as_deref()) {
                            (None, None) => None,
                            (Some("True"), None) => Some(crate::card::ability::Condition::Compare { amount: Amount::parse("Count$Revolt.1.0", svars)?, cmp: crate::card::filter::valid::Cmp::Eq, n: 1 }),
                            (None, Some("Any")) => Some(crate::card::ability::Condition::Trx(Box::new(crate::card::trigger::params::TrxCond::AdamantAny))),
                            (None, Some(c)) => Some(crate::card::ability::Condition::Compare { amount: Amount::parse(&format!("Count$Adamant.{c}.1.0"), svars)?, cmp: crate::card::filter::valid::Cmp::Eq, n: 1 }),
                            _ => return Err(Unsupported(format!("进场指示物的条件 {}", f[2]))),
                        };
                        let own = match (own, flag) {
                            (Some(a), Some(b)) => Some(crate::card::ability::Condition::All(vec![a, b])),
                            (a, b) => a.or(b),
                        };
                        let c = match (own, crate::card::keyword::additions::take_trigger_condition(&mut cp, svars)?) {
                            (Some(a), Some(b)) => crate::card::ability::Condition::All(vec![a, b]),
                            (Some(a), None) | (None, Some(a)) => a,
                            (None, None) => return Err(Unsupported(format!("进场指示物的条件 {}", f[2]))),
                        };
                        cp.finish("进场指示物的条件")?;
                        c
                    };
                    keywords.push(Keyword::EtbCounterIf(CounterKind::parse(f[0]), amount, cond));
                    continue;
                }
            }
            // 起始强度（Arena 数字牌）：记在牌上，`Count$Intensity` 读、`Intensify` 加（crate::digital）
            if let Some(n) = crate::card::effects::digital::starting_intensity(k) {
                card_ext.starting_intensity = Some(n?);
                continue;
            }
            // 「作为附加费用，你要……或……」（几选一）
            if let Some(rest) = k.strip_prefix("AlternateAdditionalCost:") {
                for c in rest.split(':') {
                    card_ext.additional.push(Cost::parse(c)?);
                }
                continue;
            }
            let kw = Keyword::parse(k)?;
            // 用时才定的、关键字族只由持续效果与增益给（card/keyword/dynamic.rs）
            if matches!(kw, Keyword::Dyn(_) | Keyword::Family(_)) {
                return Err(Unsupported(format!("关键字 {k}")));
            }
            keywords.push(kw);
        }
        keywords.extend(std::mem::take(&mut kw_acc.keywords));
        // 忠诚 X：进场时照 X 放忠诚指示物（306.5b）
        if raw.loyalty.as_deref().map(str::trim) == Some("X") {
            keywords.push(Keyword::EtbCounterIf(CounterKind::loyalty(), Amount::parse("X", svars)?, crate::card::ability::Condition::All(vec![])));
        }
        card_ext.kw_names = raw.keywords.iter().map(|k| k.split(':').next().unwrap_or("").trim().to_string()).collect();
        card_ext.gift = kw_acc.gift.take();
        card_ext.opening_hand = std::mem::take(&mut kw_acc.opening_hand);
        card_ext.opening_deck = std::mem::take(&mut kw_acc.opening_deck);
        card_ext.mulligan_exile = kw_acc.mulligan_exile;
        card_ext.setup = std::mem::take(&mut kw_acc.setup);
        card_ext.play_hints = Some(crate::card::play_hint::PlayHints::compile(svars)).filter(|h| !h.is_empty()).map(Box::new);
        card_ext.haunt = kw_acc.haunt.take();
        replacements.extend(std::mem::take(&mut kw_acc.replacements));
        let is_aura = types.has_subtype("Aura");
        if is_aura && !keywords.iter().any(|k| matches!(k, Keyword::Enchant(_))) {
            return Err(Unsupported("灵气缺 Enchant".into()));
        }

        let mut statics = kw_statics;
        let mut self_additional: Vec<Cost> = Vec::new();
        statics.extend(std::mem::take(&mut kw_acc.statics));
        // 先锋化身、阴谋、时空与现象只待在命令区，它的异能都在那里起作用
        let planar = types.has_subtype("Plane") || types.has_subtype("Phenomenon");
        let vanguard = types.has_subtype("Vanguard") || types.has_subtype("Conspiracy") || types.has_subtype("Scheme") || types.has_subtype("Identity") || planar;
        for s in &raw.statics {
            let line = if vanguard { s.replace("| EffectZone$ Command", "") } else { s.clone() };
            // 这个咒语自己的附加费用写成加费静态能力（card/cost/parts.rs），施放时与其他附加费用一起付
            if let Some(c) = crate::card::cost::parts::self_additional(&line)? {
                self_additional.push(c);
                continue;
            }
            // 载具「可以改为……而不付搭乘费用」（card/faces.rs）
            if let Some(c) = crate::card::faces::crew_alt_cost(&line)? {
                extra.crew_alt = Some(c);
                continue;
            }
            // 「在坟场里时算作名为某某的牌」记成卡面关键字名（card/keyword/rare.rs）
            if let Some(k) = crate::card::keyword::rare::counts_as_in_graveyard(&line)? {
                card_ext.kw_names.push(k);
                continue;
            }
            // 「指挥官税改付生命」（莉艾莎），规则层在指挥官税那里换；
            // 要先于通用的费用改变认领，不然加费那一行会被当成另加 PayLife<X>，连第一次施放都付不起
            if crate::card::seat::tax_in_life_static(&line, svars) {
                seat_def.tax_in_life = true;
                continue;
            }
            // 老写法装不下的费用改变（card/cost/parts.rs）
            if let Some(st) = crate::card::cost::parts::cost_statics(&line, svars)? {
                statics.extend(st);
                continue;
            }
            // 「在其他牌手的重置步骤重置」（seat 模块）
            if let Some(u) = crate::card::seat::untap_other_static(&line, svars)? {
                seat_def.untap_other.push(u);
                continue;
            }
            statics.extend(StaticAbility::compile(&line, svars)?);
        }
        // 印着 * 的攻防：由特征定义能力给，或由「作为它进战场」的替代、给自己设定攻防的静态能力给（脚本没标成特征定义的）
        let sets_own_pt = |s: &StaticAbility| match &s.def {
            StaticDef::Continuous { cda: true, .. } => true,
            StaticDef::Continuous { affected, mods, .. } => {
                (affected.defined == Some(Defined::Itself) || affected.valid.as_ref().is_some_and(|v| v.is_self_only())) && mods.iter().any(|m| matches!(m, Mod::SetPower(_) | Mod::SetToughness(_)))
            }
            _ => false,
        };
        let enters_as = raw.keywords.iter().any(|k| k.starts_with("ETBReplacement:")) || raw.replacements.iter().any(|r| r.contains("Destination$ Battlefield") && r.contains("ValidCard$ Card.Self"));
        let has_cda = statics.iter().any(sets_own_pt) || enters_as;
        let pt = match &raw.pt {
            None if types.has(CardType::Creature) => return Err(Unsupported("生物缺 PT".into())),
            None => None,
            Some(pt) => Some(parse_pt(pt, has_cda)?),
        };
        if let Some(pt) = raw.pt.as_deref().filter(|pt| pt.contains('*')) {
            extra.printed_pt = Some(pt.trim().to_string());
        }

        let mut spell = None;
        let mut activated = seat_activated;
        let mut mana_abilities = Vec::new();
        for a in &raw.abilities {
            let mut p = Params::parse(a)?;
            // 永久物咒语的附加费用写成 `SP$ PermanentCreature | Cost$ …`
            if crate::card::effects::variants::permanent_spell_cost(&mut p, &mana_cost, &types, &mut card_ext)? {
                continue;
            }
            // 劈裂（702.148）：第二条咒语异能是改付劈裂费用时的那一版（card/keyword/additions.rs 的 ext.cleave）
            if p.peek("SP").is_some() && p.peek("PrecostDesc") == Some("Cleave") && !types.is_permanent() && card_ext.cleave.is_none() {
                let c = p.take("Cost").ok_or_else(|| Unsupported("劈裂缺 Cost".into()))?;
                let cost = Cost::parse(&c)?;
                if cost.tap || cost.untap || !cost.parts.is_empty() {
                    return Err(Unsupported(format!("劈裂费用 {c}")));
                }
                p.take("PrecostDesc");
                p.take("CostDesc");
                p.take("NonBasicSpell");
                keywords.push(Keyword::Cleave(cost));
                card_ext.cleave = Some(crate::card::ability::compile_params(p, svars)?);
                continue;
            }
            if p.peek("SP").is_some() {
                if types.is_permanent() || spell.is_some() {
                    return Err(Unsupported("永久物带咒语异能／多个咒语异能".into()));
                }
                // 咒语的 Cost$：法术力部分就是法术力费用，其余是附加费用（601.2b）
                if let Some(c) = p.take("Cost") {
                    let cost = Cost::parse(&c)?;
                    if cost.tap || cost.untap || (cost.mana != mana_cost && !cost.mana.is_free()) {
                        return Err(Unsupported(format!("咒语费用 {c}")));
                    }
                    if !cost.parts.is_empty() {
                        if !card_ext.additional.is_empty() {
                            return Err(Unsupported("附加费用写了两处".into()));
                        }
                        card_ext.additional.push(Cost { parts: cost.parts, ..Cost::default() });
                    }
                }
                // 「X 只能用某色法术力付」（card/effects/flow_rare.rs）
                if let Some(xc) = p.take("XColor") {
                    mana_cost.x_colors = crate::card::effects::flow_rare::x_colors(&xc)?;
                }
                // 「只能在……时施放」（ActivationPhases$、PlayerTurn$……）：施放前查，见 card/effects/flow_rare.rs
                if p.peek("ActivationPhases").is_some() {
                    p.take("ActivationAfterBlockers");
                }
                let mut restrict = if crate::card::effects::flow_rare::spell_restricted(&p) { crate::card::activated::limits::take_restrictions(&mut p, svars)? } else { None }.unwrap_or_default();
                // 施放时宣告的值、X 的上限（card/cost/announce.rs）；只宣告 X 时把「X 至少 0」记进附加费用
                let mut add_parts: Vec<CostPart> = card_ext.additional.first().map(|c| c.parts.clone()).unwrap_or_default();
                let before = add_parts.len();
                crate::card::cost::announce::take_announce(&mut p, svars, mana_cost.x > 0, &mut add_parts, &mut restrict)?;
                if add_parts.len() != before {
                    match card_ext.additional.first_mut() {
                        Some(c) => c.parts = add_parts,
                        None => card_ext.additional.push(Cost { parts: add_parts, ..Cost::default() }),
                    }
                }
                let restrict = (restrict != Default::default()).then_some(restrict);
                spell =Some(crate::card::activated::limits::attach(crate::card::ability::compile_params(p, svars)?, restrict));
                continue;
            }
            // 「也可以改付另一笔费用起动」（AlternateCost$）：拆成两条异能，card/effects/params.rs
            for a in crate::card::effects::params::split_alt_cost(a)? {
                // 脚本标了 `Ultimate$ True` 的那条忠诚异能是大招（成就「鹏洛客大招」按它认）
                let ultimate = a.split('|').any(|f| f.trim() == "Ultimate$ True");
                match crate::card::activated::compile_ability_line(&a, svars)? {
                    crate::card::activated::AbilityLine::Activated(x) => {
                        if ultimate && x.is_loyalty() {
                            extra.ultimate.get_or_insert(activated.len());
                        }
                        activated.push(x)
                    }
                    crate::card::activated::AbilityLine::Mana(m) => mana_abilities.push(m),
                }
            }
        }
        crate::card::cost::parts::merge_additional(&mut card_ext.additional, self_additional);
        // 瞬间、法术上的萦绕：咒语异能就是萦绕那条（702.55）
        if !types.is_permanent() && spell.is_none() {
            spell = card_ext.haunt.clone();
        }
        if !types.is_permanent() && spell.is_none() {
            // 赌注牌读不懂时清空了异能，留一条空的
            if !raw.keywords.iter().any(|k| k.trim() == crate::card::keyword::rare::ANTE_ONLY) {
                return Err(Unsupported("瞬间或法术没有咒语异能".into()));
            }
            spell = Some(Ability::default());
        }

        let mut triggers = raw.triggers.iter().map(|t| TriggerDef::compile(t, svars)).collect::<Result<Vec<_>, _>>()?;
        triggers.extend(std::mem::take(&mut kw_acc.triggers));
        activated.extend(std::mem::take(&mut kw_acc.activated));
        triggers.extend(seat_triggers);
        // 先锋化身、阴谋、时空、现象、身份牌只在命令区里（面朝上时）起作用，没写 TriggerZones$ 的也一样（904.8、901.4）
        if vanguard {
            for t in &mut triggers {
                t.zones = vec![crate::state::Zone::Command];
            }
        }
        for line in &raw.replacements {
            // 「在永久物或牌手上放指示物」一条管两边：永久物那半句照常编，牌手那半句另编一条
            // （旅店主才能第三级给对手放毒性指示物也翻倍）
            let lines: Vec<String> = match crate::card::replacement::events::split_add_counter_object(line) {
                Some((perm, player)) => perm.into_iter().chain(std::iter::once(player)).collect(),
                None => vec![line.clone()],
            };
            for l in lines {
                let mut r = ReplacementDef::compile(&l, svars)?;
                // 时空、现象的替代效应也只在命令区起作用
                if planar {
                    r.zones = vec![crate::state::Zone::Command];
                }
                replacements.push(r);
            }
        }

        let def = CardDef {
            name: raw.name,
            mana_cost,
            types,
            colors,
            pt,
            keywords,
            spell,
            activated,
            mana_abilities,
            triggers,
            statics,
            replacements,
            tokens: BTreeMap::new(),
            ext: card_ext,
            loyalty,
            defense,
            layout: Layout::Normal,
            faces: vec![],
            extra,
            seat: seat_def,
            source: Some(Arc::from(text)),
            border: Border::Black,
        };
        // 效果参数这一块的整张牌检查（card/effects/params.rs）
        Ok(def)
    }

    /// 所有异能里用到的衍生物脚本名。
    pub fn token_scripts(&self) -> Vec<String> {
        fn walk(ab: &Ability, out: &mut Vec<String>) {
            walk_nodes(&ab.nodes, out);
            if let Some(m) = &ab.modes {
                for c in &m.choices {
                    walk(c, out);
                }
            }
        }
        fn walk_nodes(nodes: &[crate::card::ability::Node], out: &mut Vec<String>) {
            for n in nodes {
                match &n.effect {
                    Effect::Token { script, .. } => out.push(script.clone()),
                    Effect::Tail(t) => {
                        out.extend(t.token_scripts());
                        // 变身让对象获得的异能（克撒传奇第二章「获得『{2}，{T}：派出构装体』」）里的衍生物
                        if let crate::card::effects::misc::TailEffect::Animate(a) = &**t {
                            walk_mods(&a.mods, out);
                        }
                        // 换区后套上的持续效果给的异能（原生林巨魔回场成灵气，树林「牺牲此地：派出巨魔」）
                        if let Some(st) = t.entry_static() {
                            walk_static(st, out);
                        }
                    }
                    Effect::Flow(f) => {
                        out.extend(f.token_script());
                        f.nested().into_iter().for_each(|a| walk(a, out));
                        f.nested_nodes().into_iter().for_each(|ns| walk_nodes(ns, out));
                    }
                    Effect::Seat(f) => {
                        out.extend(f.token_scripts());
                        f.nested_nodes().iter().for_each(|ns| walk_nodes(ns, out));
                    }
                    Effect::Fxp(f) => {
                        out.extend(f.token_scripts());
                        // 包了一层的（带着指示物、进场就在阻挡……）里面的衍生物
                        let inner: Vec<crate::card::ability::Node> = f.inner_effects().into_iter().map(|e| crate::card::ability::Node { effect: e.clone(), condition: None, optional: false }).collect();
                        walk_nodes(&inner, out);
                    }
                    Effect::Obj(o) => out.extend(o.token_scripts()),
                    // 效果加的法术力带的「用它施放……时」触发（最倒霉的鹏洛客 +1 派出怪灵）
                    Effect::Keyword(k) => {
                        if let crate::card::keyword::additions::KwEffect::ManaMore(m) = k {
                            if let Some(t) = m.perks.as_ref().and_then(|p| p.spent_trigger.as_ref()) {
                                walk(&t.ability, out);
                            }
                        }
                    }
                    // 给不在战场上的牌的关键字（给咒语动员）要用的衍生物
                    Effect::Stx(s) => {
                        if let crate::card::effects::zone_grant::StxEffect::ZonePump { keywords, .. } = s.as_ref() {
                            out.extend(crate::keywords::keyword_token_scripts(keywords));
                        }
                    }
                    _ => {}
                }
            }
        }
        /// 赋予的触发、起动式异能里的衍生物
        fn walk_mods(mods: &[Mod], out: &mut Vec<String>) {
            for m in mods {
                if let Mod::Grant(g) = m {
                    match g.as_ref() {
                        crate::card::activated::Granted::Trigger(t) => walk(&t.ability, out),
                        crate::card::activated::Granted::Activated(a) => walk(&a.ability, out),
                        // 赋予静态异能，它再赋予异能（「结附的树林具有『……派出衍生物』」）
                        crate::card::activated::Granted::Static(s) => walk_static(s, out),
                        crate::card::activated::Granted::Replacement(r) => {
                            if let ReplAction::Instead(a) | ReplAction::Updated(a) = &r.action {
                                walk(a, out);
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        fn walk_static(s: &StaticAbility, out: &mut Vec<String>) {
            if let StaticDef::Continuous { mods, .. } = &s.def {
                walk_mods(mods, out);
            }
        }
        let mut out = crate::keywords::keyword_token_scripts(&self.keywords);
        for f in &self.faces {
            out.extend(f.token_scripts());
        }
        self.extra.abilities().for_each(|a| walk(a, &mut out));
        self.ext.gift.iter().for_each(|a| walk(a, &mut out));
        self.ext.opening_hand.iter().for_each(|(a, _)| walk(a, &mut out));
        self.ext.opening_deck.iter().for_each(|a| walk(a, &mut out));
        self.ext.haunt.iter().for_each(|a| walk(a, &mut out));
        self.seat.rooms.iter().for_each(|r| walk(&r.ability, &mut out));
        self.seat.prize.iter().for_each(|a| walk(a, &mut out));
        for stk in &self.seat.sticker_sheet {
            stk.activated.iter().for_each(|a| walk(&a.ability, &mut out));
            stk.triggers.iter().for_each(|t| walk(&t.ability, &mut out));
            stk.statics.iter().for_each(|s| walk_static(s, &mut out));
        }
        self.spell.iter().for_each(|a| walk(a, &mut out));
        self.activated.iter().for_each(|a| walk(&a.ability, &mut out));
        self.triggers.iter().for_each(|t| walk(&t.ability, &mut out));
        // 法术力异能产的法术力带的「用它施放……时」触发
        self.mana_abilities.iter().filter_map(|m| m.ext.spent_trigger.as_ref()).for_each(|t| walk(&t.ability, &mut out));
        // 持续效果赋予的触发、起动式异能（card/cost/parts.rs 赋予带触发的关键字）
        self.statics.iter().for_each(|s| walk_static(s, &mut out));
        for r in &self.replacements {
            if let ReplAction::Instead(a) | ReplAction::Updated(a) = &r.action {
                walk(a, &mut out);
            }
        }
        out.sort();
        out.dedup();
        out
    }

    pub fn is_creature(&self) -> bool {
        self.types.has(CardType::Creature)
    }

    pub fn is_aura(&self) -> bool {
        self.types.has_subtype("Aura")
    }

    pub fn enchant(&self) -> Option<&ValidExpr> {
        self.keywords.iter().find_map(|k| match k {
            Keyword::Enchant(v) => Some(v),
            _ => None,
        })
    }
}

fn parse_colors(s: &str) -> Result<Vec<Color>, Unsupported> {
    let mut out = Vec::new();
    for c in s.split(',') {
        out.push(match c.trim() {
            "white" => Color::W,
            "blue" => Color::U,
            "black" => Color::B,
            "red" => Color::R,
            "green" => Color::G,
            "colorless" => continue,
            // 五色的衍生物（`Colors:all`）
            "all" => {
                out.extend(Color::ALL);
                continue;
            }
            other => return Err(Unsupported(format!("颜色 {other}"))),
        });
    }
    Ok(out)
}

fn parse_pt(val: &str, has_cda: bool) -> Result<(i32, i32), Unsupported> {
    let (p, t) = val.trim().split_once('/').ok_or_else(|| Unsupported(format!("PT {val}")))?;
    let one = |x: &str| -> Result<i32, Unsupported> {
        match x.parse() {
            Ok(n) => Ok(n),
            // `*`、`1+*`：由特征定义能力给出，印刷值记 0
            Err(_) if x.contains('*') && has_cda => Ok(0),
            Err(_) => Err(Unsupported("可变攻防（*）".into())),
        }
    };
    Ok((one(p)?, one(t)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lightning_bolt() {
        let def = CardDef::parse(
            "Name:Lightning Bolt\nManaCost:R\nTypes:Instant\nA:SP$ DealDamage | ValidTgts$ Any | NumDmg$ 3 | SpellDescription$ x\nOracle:x",
        )
        .unwrap();
        assert_eq!(def.mana_cost.colored[Color::R.index()], 1);
        let sa = def.spell.unwrap();
        assert_eq!(sa.slots.len(), 1);
        assert!(matches!(sa.nodes[0].effect, Effect::DealDamage { amount: Amount::Fixed(3), to: Who::Slot(0), .. }));
    }

    #[test]
    fn chained_sub_abilities_and_defined_targeted() {
        let def = CardDef::parse(
            "Name:Sign in Blood\nManaCost:B B\nTypes:Sorcery\nA:SP$ Draw | NumCards$ 2 | ValidTgts$ Player | SubAbility$ DBLoseLife\nSVar:DBLoseLife:DB$ LoseLife | LifeAmount$ 2 | Defined$ Targeted",
        )
        .unwrap();
        let sa = def.spell.unwrap();
        assert_eq!(sa.nodes.len(), 2);
        assert!(matches!(sa.nodes[1].effect, Effect::LoseLife { who: Who::Slot(0), .. }));
    }

    #[test]
    fn unknown_parts_reject_whole_card() {
        let unknown = CardDef::parse("Name:X\nManaCost:1 W\nTypes:Creature Bird\nPT:1/1\nK:Frobnicate");
        assert_eq!(unknown, Err(Unsupported("关键字 Frobnicate".into())));
        let extra = CardDef::parse("Name:X\nManaCost:R\nTypes:Instant\nA:SP$ DealDamage | ValidTgts$ Any | NumDmg$ 2 | FrobnicateDamaged$ True");
        assert_eq!(extra, Err(Unsupported("DealDamage 的参数 FrobnicateDamaged".into())));
    }

    #[test]
    fn creatures_triggers_statics() {
        let def = CardDef::parse(
            "Name:Soul Warden\nManaCost:W\nTypes:Creature Human Cleric\nPT:1/1\nT:Mode$ ChangesZone | Origin$ Any | Destination$ Battlefield | ValidCard$ Creature.Other | TriggerZones$ Battlefield | Execute$ TrigGainLife\nSVar:TrigGainLife:DB$ GainLife | Defined$ You | LifeAmount$ 1",
        )
        .unwrap();
        assert_eq!(def.triggers.len(), 1);
        let anthem = CardDef::parse("Name:Glorious Anthem\nManaCost:1 W W\nTypes:Enchantment\nS:Mode$ Continuous | Affected$ Creature.YouCtrl | AddPower$ 1 | AddToughness$ 1").unwrap();
        assert_eq!(anthem.statics.len(), 1);
    }
}
