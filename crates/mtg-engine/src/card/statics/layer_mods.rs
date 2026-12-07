//! 持续效果（静态能力）的长尾：去掉类别、设定生物类别、加颜色、不能有某关键字、整句关键字，
//! 以及牌手层面（手牌上限、额外下地）和别的区（看牌库顶）的静态能力。执行在 crate::effects::extra。

use std::collections::BTreeMap;

use serde::Serialize;

use crate::card::ability::Amount;
use crate::card::script::Params;
use crate::card::statics::{Affected, Layer, Mod, StaticAbility, StaticDef};
use crate::card::filter::valid::ValidExpr;
use crate::card::{CardType, Keyword, Supertype, TypeLine, Unsupported};
use crate::mana::Color;

fn bad(s: impl Into<String>) -> Unsupported {
    Unsupported(s.into())
}

/// 持续效果里老写法没有的改动（挂在 `Mod::Tail` 下，按层套）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum TailMod {
    /// 第 4 层：去掉所有牌类别（同一效果之后再加）
    RemoveCardTypes,
    RemoveTypes(Vec<CardType>),
    RemoveSupertypes(Vec<Supertype>),
    /// 去掉所有子类别
    RemoveSubtypes,
    /// 去掉结界类别（灵气、传奇……之外的子类别，205.3h）
    RemoveEnchantmentTypes,
    /// 去掉地类别（205.3i）
    RemoveLandTypes,
    /// 生物类别整个换掉
    SetCreatureTypes(Vec<String>),
    /// 第 5 层：在原有颜色之外再加
    AddColors(Vec<Color>),
    /// 第 6 层：不能有这个关键字（按时间戳套；已知简化：更晚的效果还能再给）
    CantHaveKeyword(Keyword),
    /// 第 6 层：获得这些区里符合的牌的起动式（与法术力）异能；`mana`：也拿法术力异能；`loyalty`：只要／不要忠诚异能
    GainAbilitiesOf { valid: ValidExpr, zones: Vec<crate::state::Zone>, mana: bool, loyalty: Option<bool>, more: Box<GainMore> },
    /// 第 6 层：有这些关键字里、这些区里符合的牌也有的那几个（「被它放逐的牌有飞行，它就有飞行」）
    SharedKeywords { keywords: Vec<Keyword>, zones: Vec<crate::state::Zone>, valid: ValidExpr },
    /// 第 4 层：加上来源选的第 n 个类别（`AddType$ ChosenType`／`ChosenType2`）
    AddChosenType(usize),
    /// 第 4 层：加上来源最后印记的那张生物牌的生物类别（`AddType$ ImprintedCreatureType`，Duplicant）
    AddImprintedCreatureTypes,
    /// 第 4 层：去掉这几个子类别（「不再是装备」「不是人类」）
    RemoveNamedSubtypes(Vec<String>),
    /// 第 5 层：在原有颜色之外加上来源选定的颜色
    AddChosenColor,
    /// 第 1 层之后的改名：名字变成来源说出的那个牌名
    SetChosenName,
    /// 第 6 层：失去卡面上第 n 条起动式异能（「它失去这条异能」）
    LoseActivated(usize),
}

impl TailMod {
    pub fn layer(&self) -> Layer {
        match self {
            TailMod::RemoveCardTypes
            | TailMod::RemoveTypes(_)
            | TailMod::RemoveSupertypes(_)
            | TailMod::RemoveSubtypes
            | TailMod::RemoveEnchantmentTypes
            | TailMod::RemoveLandTypes
            | TailMod::SetCreatureTypes(_)
            | TailMod::AddChosenType(_)
            | TailMod::AddImprintedCreatureTypes
            | TailMod::RemoveNamedSubtypes(_)
            | TailMod::SetChosenName => Layer::Type,
            TailMod::AddColors(_) | TailMod::AddChosenColor => Layer::Color,
            TailMod::CantHaveKeyword(_) | TailMod::GainAbilitiesOf { .. } | TailMod::SharedKeywords { .. } | TailMod::LoseActivated(_) => Layer::Ability,
        }
    }
}

/// 共有的关键字（Soulflayer、Urborg Scavengers）：`AddKeyword$` 写的是候选，要在 AddKeyword 之前取。
pub fn take_shared_keywords(p: &mut Params) -> Result<Option<Mod>, Unsupported> {
    let Some(z) = p.take("SharedKeywordsZone") else { return Ok(None) };
    let zones = crate::card::ability::parse_zones_opt(Some(z))?.unwrap_or_default();
    let valid = ValidExpr::parse(&p.take("SharedRestrictions").ok_or_else(|| bad("SharedKeywordsZone 缺 SharedRestrictions"))?)?;
    // 里面可以有「地行」「保护」这种族，展开成那些牌有的全部实例（card/keyword/dynamic.rs）
    let keywords = crate::card::keyword::dynamic::parse_shared_list(&p.take("AddKeyword").ok_or_else(|| bad("SharedKeywordsZone 缺 AddKeyword"))?)?;
    Ok(Some(Mod::Tail(Box::new(TailMod::SharedKeywords { keywords, zones, valid }))))
}

/// 获得别的牌的异能的附加写法。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct GainMore {
    /// 点名的牌（`GainsAbilitiesOfDefined$ Self`／`ChosenCard`／`RememberedLKI`），代替筛选
    pub defined: Option<crate::card::Defined>,
    /// 连触发式异能一起（`GainsTriggerAbsOf$`）
    pub triggers: bool,
    /// 每条每回合只能起动一次（`GainsAbilitiesLimitPerTurn$ 1`）
    pub once_per_turn: bool,
    /// 只复制贴纸赋予的异能（`GainsStickerAbilitiesOf$`／`GainsStickerAbilitiesOfDefined$`）
    pub sticker_only: bool,
}

/// 结界类别（205.3h）。
pub fn is_enchantment_type(s: &str) -> bool {
    matches!(s, "Aura" | "Background" | "Cartouche" | "Case" | "Class" | "Curse" | "Role" | "Room" | "Rune" | "Saga" | "Shard" | "Shrine")
}

/// 地类别（205.3i）。
pub fn is_land_type(s: &str) -> bool {
    matches!(s, "Cave" | "Desert" | "Forest" | "Gate" | "Island" | "Lair" | "Locus" | "Mine" | "Mountain" | "Plains" | "Planet" | "Power-Plant" | "Sphere" | "Swamp" | "Tower" | "Town" | "Urza's")
}

/// 非基本地类别（`AddType$ AllNonBasicLandType`，Planar Nexus「是所有非基本地类别」）。
pub const NONBASIC_LAND_TYPES: [&str; 12] = ["Cave", "Desert", "Gate", "Lair", "Locus", "Mine", "Planet", "Power-Plant", "Sphere", "Tower", "Town", "Urza's"];
/// 基本地类别（`AddType$ AllBasicLandType`，Prismatic Omen、Dryad of the Ilysian Grove）。
pub const BASIC_LAND_TYPES: [&str; 5] = ["Plains", "Island", "Swamp", "Mountain", "Forest"];

/// `ChosenType`／`ChosenType2`：来源选的第几个类别。
pub fn chosen_type_index(t: &str) -> Option<usize> {
    match t {
        "ChosenType" => Some(0),
        "ChosenType2" => Some(1),
        _ => None,
    }
}

/// `AllBasicLandType`／`AllNonBasicLandType` 展开成一串地类别。
pub fn all_land_types(t: &str) -> Option<&'static [&'static str]> {
    match t {
        "AllBasicLandType" => Some(&BASIC_LAND_TYPES),
        "AllNonBasicLandType" => Some(&NONBASIC_LAND_TYPES),
        _ => None,
    }
}

/// 赋予／去掉的子类别必须是规则里真有的（data/subtypes.txt）。
/// 认不得的词（`AllNonBasicLandType` 这类 Forge 关键词）以前被当成一个怪名字的子类别照收，
/// 牌能上桌、效果却悄悄没了，覆盖检查也看不见；现在一律判不支持。
pub fn known_subtype(st: &str) -> Result<String, Unsupported> {
    if crate::card::filter::valid::is_subtype_word(st) {
        Ok(st.to_string())
    } else {
        Err(Unsupported(format!("不认识的子类别 {st}")))
    }
}

/// 牌手层面、别的区的静态能力。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum TailStatic {
    /// 手牌上限：`set` 为 Some(None) 是没有上限；`raise` 是加减
    HandSize { players: ValidExpr, set: Option<Option<Amount>>, raise: Option<Amount> },
    /// 每回合可以多下几块地；None＝不限
    LandPlays { players: ValidExpr, extra: Option<Amount> },
    /// 这些牌（牌库顶）可以给 `viewers` 看
    LookAt { cards: ValidExpr, viewers: ValidExpr },
    /// 作为咒语时（在堆叠上、施放时）获得这些关键字（`AffectedZone$ Stack`）
    SpellKeywords { cards: ValidExpr, keywords: Vec<Keyword> },
    /// 可以在它进攻时横置不重置（exert，701.43）；横置了就执行 `then`
    Exert { valid: ValidExpr, then: Option<crate::card::Ability> },
    /// 不能攻击这些牌手或永久物
    CantAttackTarget { valid: ValidExpr, target: ValidExpr },
    /// 这些区里符合的牌获得关键字（「你坟场里的瞬间有返照」）
    ZoneKeywords { zones: Vec<crate::state::Zone>, cards: ValidExpr, keywords: Vec<Keyword> },
    /// 伤害不能被防止
    /// `target`：只管对这些对象（牌手）造成的伤害（`Affected$`）
    CantPreventDamage { source: Option<ValidExpr>, combat: Option<bool>, target: Option<ValidExpr> },
    /// 不能重生
    CantRegenerate { valid: ValidExpr },
    /// 不分配战斗伤害
    NoCombatDamage { valid: ValidExpr },
    /// 不能下地
    CantPlayLand { player: Option<ValidExpr>, card: Option<ValidExpr> },
    /// 在别的牌手的重置步骤也重置
    UntapOthersTurn { valid: ValidExpr, player: Option<ValidExpr> },
    /// 每回合最多施放几个这类咒语
    CastLimit { valid: ValidExpr, caster: Option<ValidExpr>, limit: u32 },
    /// 能多挡几个进攻者（None＝任意多个）
    ExtraBlocks { affected: Affected, amount: Option<Amount> },
    /// 进攻的附加费用（「除非其操控者为每个生物支付 {2}，否则不能攻击你」）：`x` 是费用里 X 的值；
    /// 法术力以外的（付生命、牺牲、移回、横置）在 `parts`，由 crate::casting::combat_costs 付
    AttackTax { valid: ValidExpr, target: Option<ValidExpr>, cost: crate::mana::ManaCost, x: Option<Amount>, per_attacker: bool, parts: Vec<crate::card::CostPart> },
}

pub fn color_list(s: &str) -> Result<Vec<Color>, Unsupported> {
    if s.trim().eq_ignore_ascii_case("all") {
        return Ok(Color::ALL.to_vec());
    }
    s.split(&[',', ' '][..])
        .filter(|w| !w.trim().is_empty())
        .map(|w| {
            Ok(match w.trim().to_ascii_lowercase().as_str() {
                "white" => Color::W,
                "blue" => Color::U,
                "black" => Color::B,
                "red" => Color::R,
                "green" => Color::G,
                o => return Err(bad(format!("颜色 {o}"))),
            })
        })
        .collect()
}

/// 类别的「去掉」写法（`RemoveCardTypes$`、`RemoveType$`……）。先去后加，所以排在前面。
pub fn take_type_removals(p: &mut Params) -> Result<Vec<Mod>, Unsupported> {
    let mut out = Vec::new();
    if p.flag("RemoveCardTypes") {
        out.push(Mod::Tail(Box::new(TailMod::RemoveCardTypes)));
    }
    if p.flag("RemoveSubTypes") {
        out.push(Mod::Tail(Box::new(TailMod::RemoveSubtypes)));
    }
    if p.flag("RemoveEnchantmentTypes") {
        out.push(Mod::Tail(Box::new(TailMod::RemoveEnchantmentTypes)));
    }
    if p.flag("RemoveCreatureTypes") {
        out.push(Mod::RemoveCreatureTypes);
    }
    if p.flag("RemoveLandTypes") {
        out.push(Mod::Tail(Box::new(TailMod::RemoveLandTypes)));
    }
    if let Some(list) = p.take("RemoveType").or_else(|| p.take("RemoveTypes")) {
        let mut types = Vec::new();
        let mut supers = Vec::new();
        let mut subs = Vec::new();
        for t in list.split(&['&', ','][..]).map(str::trim) {
            let tl = TypeLine::parse(t);
            match (tl.supertypes.as_slice(), tl.types.as_slice(), tl.subtypes.is_empty()) {
                ([], [ty], true) => types.push(*ty),
                ([s], [], true) => supers.push(*s),
                ([], [], false) if tl.subtypes.len() == 1 => subs.push(known_subtype(&tl.subtypes[0])?),
                _ => return Err(bad(format!("RemoveType {t}"))),
            }
        }
        if !types.is_empty() {
            out.push(Mod::Tail(Box::new(TailMod::RemoveTypes(types))));
        }
        if !supers.is_empty() {
            out.push(Mod::Tail(Box::new(TailMod::RemoveSupertypes(supers))));
        }
        if !subs.is_empty() {
            out.push(Mod::Tail(Box::new(TailMod::RemoveNamedSubtypes(subs))));
        }
    }
    if let Some(list) = p.take("SetCreatureTypes") {
        let types: Vec<String> = list.split(&['&', ' ', ','][..]).map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect();
        out.push(Mod::Tail(Box::new(TailMod::SetCreatureTypes(types))));
    }
    Ok(out)
}

/// 关键字的去掉、不能有、整句关键字（`RemoveKeyword$`、`CantHaveKeyword$`、`AddHiddenKeyword$`）。
pub fn take_keyword_mods(p: &mut Params) -> Result<Vec<Mod>, Unsupported> {
    let mut out = Vec::new();
    // 卡面上写成整句的关键字（「不能阻挡」「下个重置步骤不重置」……），关键字表认得的才收
    if let Some(list) = p.take("AddHiddenKeyword") {
        for k in list.split('&') {
            out.push(Mod::AddKeyword(Keyword::parse(k.trim())?));
        }
    }
    for key in ["RemoveKeyword", "RemoveKeywords"] {
        if let Some(list) = p.take(key) {
            for k in list.split('&') {
                // 「失去保护」这种族去掉全部实例（card/keyword/dynamic.rs）
                out.push(Mod::RemoveKeyword(crate::card::keyword::dynamic::parse_removed(k)?));
            }
        }
    }
    if let Some(list) = p.take("CantHaveKeyword") {
        for k in list.split('&') {
            out.push(Mod::Tail(Box::new(TailMod::CantHaveKeyword(Keyword::parse(k.trim())?))));
        }
    }
    Ok(out)
}

/// 静态能力的预处理：`ValidSA$ Spell.Hero` 这类咒语筛选改写成 `ValidCard$ Card.Hero`；
/// 没写 ValidCard 的全体加减费当作「所有咒语」。
/// 返回 true 表示这条只是给 AI 的提示（`Continuous | … | AddSVar$ X` 没有别的改动），整条不起规则作用。
pub fn prepare_static(p: &mut Params) -> Result<bool, Unsupported> {
    let mode = p.peek("Mode").unwrap_or("").to_string();
    if mode == "Continuous" && p.peek("AddSVar").is_some() {
        const NOT_MODS: &[&str] = &[
            "Mode", "Affected", "AffectedDefined", "AffectedZone", "EffectZone", "AddSVar", "Description", "Secondary", "IsPresent", "PresentCompare", "PresentZone", "CheckSVar", "SVarCompare", "Condition",
        ];
        let line = p.to_line();
        let only_hint = line.split(" | ").filter_map(|kv| kv.split_once('$').map(|(k, _)| k.trim())).all(|k| NOT_MODS.contains(&k) || k.starts_with("AI"));
        if only_hint {
            return Ok(true);
        }
    }
    // `ValidCards$` 是 `ValidCard$` 的笔误（Wakestone Gargoyle）
    if mode == "CanAttackDefender" && p.peek("ValidCard").is_none() && p.peek("ValidCards").is_some() {
        let v = p.take("ValidCards").unwrap_or_default();
        *p = Params::parse(&format!("{} | ValidCard$ {v}", p.to_line()))?;
    }
    if matches!(mode.as_str(), "CastWithFlash" | "CantBeCast") && p.peek("ValidCard").is_some() && p.peek("ValidSA") == Some("Spell") {
        p.take("ValidSA");
    }
    if matches!(mode.as_str(), "CastWithFlash" | "CantBeCast") && p.peek("ValidCard").is_none() {
        if let Some(sa) = p.take("ValidSA") {
            let mut parts = Vec::new();
            for a in sa.split(',') {
                let a = a.trim();
                let card = if a == "Spell" { "Card".to_string() } else if let Some(rest) = a.strip_prefix("Spell.") { format!("Card.{rest}") } else { return Err(bad(format!("静态能力 {mode} 的参数 ValidSA"))) };
                parts.push(card);
            }
            *p = Params::parse(&format!("{} | ValidCard$ {}", p.to_line(), parts.join(",")))?;
        }
    }
    if matches!(mode.as_str(), "ReduceCost" | "RaiseCost") && p.peek("ValidCard").is_none() && p.peek("ValidTarget").is_none() && p.peek("Type") == Some("Spell") && p.peek("Activator").is_some() {
        *p = Params::parse(&format!("{} | ValidCard$ Card", p.to_line()))?;
    }
    Ok(false)
}

/// `Continuous` 里老写法没有的参数。返回要加的改动（去类别的在前），和另成一条的静态能力（牌手层面的）。
pub fn take_continuous(p: &mut Params, svars: &BTreeMap<String, String>, affected: &Affected) -> Result<(Vec<Mod>, Vec<StaticDef>), Unsupported> {
    let mut defs = Vec::new();
    let players = || affected.valid.clone().filter(|v| v.is_players_only()).ok_or_else(|| bad("牌手层面的持续效果没有牌手"));
    if p.peek("SetMaxHandSize").is_some() || p.peek("RaiseMaxHandSize").is_some() {
        let set = match p.take("SetMaxHandSize").as_deref() {
            None => None,
            Some("Unlimited") => Some(None),
            Some(v) => Some(Some(Amount::parse(v, svars)?)),
        };
        let raise = p.take("RaiseMaxHandSize").map(|v| Amount::parse(&v, svars)).transpose()?;
        defs.push(StaticDef::Tail(Box::new(TailStatic::HandSize { players: players()?, set, raise })));
    }
    if let Some(v) = p.take("AdjustLandPlays") {
        let extra = if v == "Unlimited" { None } else { Some(Amount::parse(&v, svars)?) };
        defs.push(StaticDef::Tail(Box::new(TailStatic::LandPlays { players: players()?, extra })));
    }
    if p.peek("CanBlockAmount").is_some() || p.flag("CanBlockAny") {
        let amount = match p.take("CanBlockAmount") {
            Some(n) => Some(Amount::parse(&n, svars)?),
            None => None,
        };
        defs.push(StaticDef::Tail(Box::new(TailStatic::ExtraBlocks { affected: affected.clone(), amount })));
    }
    let mut mods = take_type_removals(p)?;
    mods.extend(take_keyword_mods(p)?);
    let sticker_defined = p.take("GainsStickerAbilitiesOfDefined");
    let sticker_of = p.take("GainsStickerAbilitiesOf");
    let sticker_only = sticker_defined.is_some() || sticker_of.is_some();
    let defined = match p.take("GainsAbilitiesOfDefined").or(sticker_defined) {
        None => None,
        Some(d) if d.trim() == "Self" => Some(crate::card::Defined::Itself),
        // 用来合铸它的那些被放逐的牌（Locus of Enlightenment）
        Some(d) if d.trim() == "ExiledWith" => Some(crate::card::Defined::ExiledWith),
        Some(d) => Some(crate::card::effects::flow::parse_mem_defined(&d).ok_or_else(|| bad(format!("GainsAbilitiesOfDefined {d}")))?),
    };
    let gains = match (p.take("GainsAbilitiesOf").or(sticker_of), &defined) {
        (Some(v), None) => Some(v),
        (None, Some(_)) => Some("Card".to_string()),
        (None, None) => None,
        (Some(_), Some(_)) => return Err(bad("GainsAbilitiesOf 写了两种")),
    };
    if let Some(v) = gains {
        let triggers = match p.take("GainsTriggerAbsOf") {
            None => false,
            Some(t) if t == v => true,
            Some(t) => return Err(bad(format!("GainsTriggerAbsOf {t}"))),
        };
        let once_per_turn = match p.take("GainsAbilitiesLimitPerTurn").as_deref() {
            None => false,
            Some("1") => true,
            Some(n) => return Err(bad(format!("GainsAbilitiesLimitPerTurn {n}"))),
        };
        let more = Box::new(GainMore { defined, triggers, once_per_turn, sticker_only });
        let zones = crate::card::ability::parse_zones_opt(p.take("GainsAbilitiesOfZones"))?.unwrap_or_else(|| vec![crate::state::Zone::Battlefield]);
        let (mana, loyalty) = match p.take("GainsValidAbilities").as_deref() {
            None | Some("Activated") => (true, None),
            Some("Activated.!ManaAbility") => (false, None),
            Some("Activated.Loyalty") => (false, Some(true)),
            Some("Activated.!Loyalty") => (true, Some(false)),
            Some(x) => return Err(bad(format!("GainsValidAbilities {x}"))),
        };
        mods.push(Mod::Tail(Box::new(TailMod::GainAbilitiesOf { valid: ValidExpr::parse(&v)?, zones, mana, loyalty, more })));
        // 「起动这些获得的异能时可以把法术力当任意颜色用」（只收整条的写法）
        match p.take("ManaConversion").as_deref() {
            None => {}
            Some(conv @ ("AnyType->AnyColor" | "Blue->AnyColor")) => {
                // 蓝色当任意颜色：只有蓝色法术力能顶别的颜色
                let color = (conv == "Blue->AnyColor").then_some(crate::card::statics::restrictions::ColorConvert { from: crate::mana::Color::U, to: None, only: false, colorless: false });
                let card = match (&affected.defined, &affected.valid) {
                    (Some(crate::card::Defined::Itself), _) | (None, None) => ValidExpr::parse("Card.Self")?,
                    (None, Some(v)) => v.clone(),
                    _ => return Err(bad("ManaConversion 的对象")),
                };
                defs.push(StaticDef::Stx(Box::new(crate::card::statics::restrictions::StxStatic::ManaConvert { player: Some(ValidExpr::parse("You")?), card: Some(card), spells: false, abilities: true, any_type: false, color, gained_only: true, via_permit: false })));
            }
            Some(x) => return Err(bad(format!("ManaConversion {x}"))),
        }
    }

    if let Some(c) = p.take("AddColor") {
        if c.trim() == "ChosenColor" {
            mods.push(Mod::Tail(Box::new(TailMod::AddChosenColor)));
        } else {
            mods.push(Mod::Tail(Box::new(TailMod::AddColors(color_list(&c)?))));
        }
    }
    Ok((mods, defs))
}

/// 作用于别的区的静态能力（`AffectedZone$ Library` 的看牌库顶、`AffectedZone$ Stack` 的咒语关键字），
/// 以及几种长尾模式（exert、不能攻击某些对象）。不是这类返回 None。
pub fn compile_zone_static(p: &mut Params, svars: &BTreeMap<String, String>, anywhere: bool, mode: &str) -> Result<Option<Vec<StaticAbility>>, Unsupported> {
    if mode == "OptionalAttackCost" {
        match p.take("Cost").as_deref() {
            Some("Exert<1/CARDNAME>") => {}
            c => return Err(bad(format!("进攻时的可选费用 {c:?}"))),
        }
        p.take("Mode");
        let condition = crate::card::ability::take_static_condition(p, svars)?;
        let valid = ValidExpr::parse(&p.take("ValidCard").ok_or_else(|| bad("OptionalAttackCost 缺 ValidCard"))?)?;
        let then = match p.take("Trigger") {
            Some(n) => Some(crate::card::ability::compile(svars.get(&n).ok_or_else(|| bad(format!("找不到 {n}")))?, svars)?),
            None => None,
        };
        let rest = std::mem::replace(p, Params::parse("")?);
        rest.finish("静态能力 OptionalAttackCost")?;
        return Ok(Some(vec![StaticAbility { def: StaticDef::Tail(Box::new(TailStatic::Exert { valid, then })), condition, anywhere }]));
    }
    if mode == "CantAttackUnless" {
        let condition = crate::card::ability::take_static_condition(p, svars)?;
        let valid = ValidExpr::parse(&p.take("ValidCard").ok_or_else(|| bad("CantAttackUnless 缺 ValidCard"))?)?;
        let target = p.take("Target").map(|v| ValidExpr::parse(&v)).transpose()?;
        let (cost, x) = crate::card::keyword::additions::cost_with_x(&p.take("Cost").ok_or_else(|| bad("CantAttackUnless 缺 Cost"))?, svars)?;
        if !crate::casting::combat_costs::parts_ok(&cost) {
            return Err(bad("进攻费用不只是法术力"));
        }
        // 「X 是那个生物身上的指示物数」：X 按进攻的那个生物算
        let per_attacker = p.flag("RememberingAttacker");
        if per_attacker && svars.get("X").map(String::as_str) != Some("Remembered$CardCounters.ALL") {
            return Err(bad("RememberingAttacker 的 X"));
        }
        let rest = std::mem::replace(p, Params::parse("")?);
        rest.finish("静态能力 CantAttackUnless")?;
        return Ok(Some(vec![StaticAbility { def: StaticDef::Tail(Box::new(TailStatic::AttackTax { valid, target, cost: cost.mana, x, per_attacker, parts: cost.parts })), condition, anywhere }]));
    }
    if mode == "UntapOtherPlayer" || (mode == "CantBeCast" && p.peek("NumLimitEachTurn").is_some()) {
        let condition = crate::card::ability::take_static_condition(p, svars)?;
        let valid = ValidExpr::parse(&p.take("ValidCard").unwrap_or_else(|| "Card".into()))?;
        let def = if mode == "UntapOtherPlayer" {
            // 只在这些牌手的重置步骤（「每位对手的」）
            TailStatic::UntapOthersTurn { valid, player: p.take("ValidPlayer").map(|v| ValidExpr::parse(&v)).transpose()? }
        } else {
            let limit = p.take("NumLimitEachTurn").unwrap_or_default().parse().map_err(|_| bad("NumLimitEachTurn"))?;
            let caster = p.take("Caster").map(|v| ValidExpr::parse(&v)).transpose()?;
            TailStatic::CastLimit { valid, caster, limit }
        };
        let rest = std::mem::replace(p, Params::parse("")?);
        rest.finish(&format!("静态能力 {mode}"))?;
        return Ok(Some(vec![StaticAbility { def: StaticDef::Tail(Box::new(def)), condition, anywhere }]));
    }
    if matches!(mode, "CantPreventDamage" | "CantRegenerate" | "AssignNoCombatDamage" | "CantPlayLand") {
        let condition = crate::card::ability::take_static_condition(p, svars)?;
        let valid = |p: &mut Params, k: &str| p.take(k).map(|v| ValidExpr::parse(&v)).transpose();
        let def = match mode {
            "CantPreventDamage" => {
                let combat = match p.take("IsCombat").as_deref() {
                    None => None,
                    Some("True") => Some(true),
                    Some(x) => return Err(bad(format!("IsCombat {x}"))),
                };
                TailStatic::CantPreventDamage { source: valid(p, "ValidSource")?, combat, target: valid(p, "Affected")? }
            }
            "CantRegenerate" => TailStatic::CantRegenerate { valid: valid(p, "ValidCard")?.ok_or_else(|| bad("CantRegenerate 缺 ValidCard"))? },
            "AssignNoCombatDamage" => TailStatic::NoCombatDamage { valid: valid(p, "ValidCard")?.ok_or_else(|| bad("AssignNoCombatDamage 缺 ValidCard"))? },
            _ => TailStatic::CantPlayLand { player: valid(p, "Player")?, card: valid(p, "ValidCard")? },
        };
        let rest = std::mem::replace(p, Params::parse("")?);
        rest.finish(&format!("静态能力 {mode}"))?;
        return Ok(Some(vec![StaticAbility { def: StaticDef::Tail(Box::new(def)), condition, anywhere }]));
    }
    if mode == "CantAttack" && p.peek("Target").is_some() {
        p.take("Mode");
        let condition = crate::card::ability::take_static_condition(p, svars)?;
        let valid = ValidExpr::parse(&p.take("ValidCard").ok_or_else(|| bad("CantAttack 缺 ValidCard"))?)?;
        let target = ValidExpr::parse(&p.take("Target").unwrap_or_default())?;
        let rest = std::mem::replace(p, Params::parse("")?);
        rest.finish("静态能力 CantAttack")?;
        return Ok(Some(vec![StaticAbility { def: StaticDef::Tail(Box::new(TailStatic::CantAttackTarget { valid, target })), condition, anywhere }]));
    }
    if p.peek("AffectedZone") == Some("Stack") && mode == "Continuous" {
        p.take("Mode");
        p.take("AffectedZone");
        let condition = crate::card::ability::take_static_condition(p, svars)?;
        let affected = p.take("Affected").ok_or_else(|| bad("咒语关键字缺 Affected"))?;
        let mut cards = ValidExpr::parse(&affected)?;
        let mut keywords = Vec::new();
        for k in p.take("AddKeyword").ok_or_else(|| bad("静态能力作用于 Stack"))?.split('&') {
            let parts: Vec<&str> = k.trim().split(':').collect();
            // `Blitz:CardManaCost:Spell.Creature+cmcGE4`：第三段是有这个关键字的咒语，你施放的，施放时就要认（手里看不到 wasCast）
            if let [name, cost, spells] = parts.as_slice() {
                if let (Some(rest), true) = (spells.strip_prefix("Spell."), affected.contains("YouCtrl")) {
                    cards = ValidExpr::parse(&format!("Card.{rest}+YouCtrl"))?;
                    keywords.push(Keyword::parse(&format!("{name}:{cost}"))?);
                    continue;
                }
            }
            keywords.push(Keyword::parse(k.trim())?);
        }
        let rest = std::mem::replace(p, Params::parse("")?);
        rest.finish("静态能力作用于 Stack")?;
        return Ok(Some(vec![StaticAbility { def: StaticDef::Tail(Box::new(TailStatic::SpellKeywords { cards, keywords })), condition, anywhere }]));
    }
    if matches!(p.peek("AffectedZone"), Some("Graveyard" | "Hand" | "Exile")) && mode == "Continuous" && p.peek("AddKeyword").is_some() && p.peek("MayPlay").is_none() {
        let zones = crate::card::ability::parse_zones_opt(p.take("AffectedZone"))?.unwrap_or_default();
        let condition = crate::card::ability::take_static_condition(p, svars)?;
        let cards = ValidExpr::parse(&p.take("Affected").ok_or_else(|| bad("区里的关键字缺 Affected"))?)?;
        // Scotty, Miracle Worker：只在主阶段。没写费用的 Beam me up 在 kw_alt_casts 里限定主阶段，这里不用再记
        if p.peek("Phases") == Some("Main1,Main2") && p.peek("AddKeyword") == Some("Beam me up") {
            p.take("Phases");
        }
        let mut keywords = Vec::new();
        for k in p.take("AddKeyword").unwrap_or_default().split('&') {
            keywords.push(Keyword::parse(k.trim())?);
        }
        let rest = std::mem::replace(p, Params::parse("")?);
        rest.finish("静态能力作用于别的区")?;
        return Ok(Some(vec![StaticAbility { def: StaticDef::Tail(Box::new(TailStatic::ZoneKeywords { zones, cards, keywords })), condition, anywhere }]));
    }
    if p.peek("AffectedZone") != Some("Library") || p.peek("MayLookAt").is_none() {
        return Ok(None);
    }
    let condition = crate::card::ability::take_static_condition(p, svars)?;
    p.take("AffectedZone");
    // 「对局中」（先锋化身）：本来就只在对局里
    if p.peek("GameStage") == Some("Play") {
        p.take("GameStage");
    }
    let cards = ValidExpr::parse(&p.take("Affected").ok_or_else(|| bad("MayLookAt 缺 Affected"))?)?;
    let viewers = ValidExpr::parse(&p.take("MayLookAt").unwrap_or_default())?;
    if !viewers.is_players_only() {
        return Err(bad("MayLookAt 的牌手"));
    }
    let def = StaticDef::Tail(Box::new(TailStatic::LookAt { cards, viewers }));
    let rest = std::mem::replace(p, Params::parse("")?);
    rest.finish("静态能力 MayLookAt")?;
    Ok(Some(vec![StaticAbility { def, condition, anywhere }]))
}
