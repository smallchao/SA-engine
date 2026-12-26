//! 费用改变（601.2f、602.2b）在编译层的唯一表示：[`CostMod`]，挂在 `StaticDef::CostChange` 下。
//!
//! 加减通用或有色法术力、另加别的费用、每回合第一个咒语、按施放方式（返照、冲锋、买回、面朝下、许可施放……）、
//! 按起动式异能的种类（忠诚、装备、循环、忍术、强化、竭力）、按施放者本人算的数量、只在某些步骤、按费用里某色符号数。
//! 脚本里 `Mode$ ReduceCost|RaiseCost` 的几种写法各由一个读法接住（[`compile`] 为主，`legacy`、`from_more` 接老写法），
//! 最后都落成同一个 [`CostMod`]；规则层只在 crate::casting::cost_change 套。

use std::collections::BTreeMap;

use serde::Serialize;

use crate::card::ability::{Amount, Condition};
use crate::card::script::Params;
use crate::card::filter::valid::ValidExpr;
use crate::card::{Cost, Unsupported};
use crate::mana::ManaCost;
use crate::state::Step;

fn bad(s: impl Into<String>) -> Unsupported {
    Unsupported(s.into())
}

/// 改的是哪种施放。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum SpellWay {
    Any,
    Flashback,
    Dash,
    Buyback,
    Bargain,
    FaceDown,
    /// 以闪击施放的
    Blitz,
    /// 靠许可施放的（`Spell.MayPlaySource`）
    Permit,
    /// 咒语本身再筛一道（`Spell.Instant,Spell.Sorcery`）
    Filter(ValidExpr),
}

/// 改的是哪种起动式异能。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum AbilityWay {
    /// 非法术力异能（`Activated.!ManaAbility`）
    Any,
    /// 任何起动式异能，法术力异能也算（`Type$ Ability`、`ValidSpell$ Activated`：605.1a 法术力异能也是起动式异能）
    AnyWithMana,
    Loyalty,
    /// 强化（Power-up）、竭力（Exhaust）、忍术
    PowerUp,
    Exhaust,
    Ninjutsu,
    Equip,
    Cycling,
    /// 法术力异能（只能另加费用，比如「多付 1 点生命」）
    Mana,
    /// 预示这个特殊动作（702.143）
    Foretell,
    /// 翻回正面（面朝下的永久物）；`morph_only`：只算变身费用（不含伪装、显化照法术力费用翻面）
    TurnFaceUp { morph_only: bool },
    /// 开门（709.5f）
    Unlock,
    /// 谋划（702.170，特殊动作）
    Plot,
    /// 夸耀、永生化、不朽化（`true`＝不朽化）、持久
    Boast,
    Embalm(bool),
    Outlast,
    /// 专精（炼金）
    Specialize,
    /// 费用里有（`true`）／没有横置符号
    TapCost(bool),
}

impl AbilityWay {
    /// 咒语或异能筛选里的一个属性词（`Activated.Exhaust`、`!hasTapCost`……）。
    pub fn from_prop(p: &str) -> Option<AbilityWay> {
        Some(match p {
            "Loyalty" => AbilityWay::Loyalty,
            "PowerUp" => AbilityWay::PowerUp,
            "Exhaust" => AbilityWay::Exhaust,
            "Ninjutsu" => AbilityWay::Ninjutsu,
            "Equip" => AbilityWay::Equip,
            "Cycling" => AbilityWay::Cycling,
            "Boast" => AbilityWay::Boast,
            "Embalm" => AbilityWay::Embalm(false),
            "Eternalize" => AbilityWay::Embalm(true),
            "Outlast" => AbilityWay::Outlast,
            "Specialize" => AbilityWay::Specialize,
            "hasTapCost" => AbilityWay::TapCost(true),
            "!hasTapCost" => AbilityWay::TapCost(false),
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CostMod {
    pub raise: bool,
    /// 咒语（或异能来源）的筛选
    pub valid: ValidExpr,
    pub spell: Option<SpellWay>,
    pub ability: Option<AbilityWay>,
    pub activator: Option<ValidExpr>,
    pub target: Option<ValidExpr>,
    /// 次数（没写 Color$／Cost$ 时就是通用法术力的点数）
    pub amount: Amount,
    /// 数量按施放者与这个咒语算（`Relative$`：「这个牌手本回合每施放过一个别的咒语」）
    pub relative: bool,
    /// 每次加减的法术力（`Color$ R G`、`Cost$ W`）
    pub mana: Option<ManaCost>,
    /// 每次另加的非法术力费用（`Cost$ PayLife<3>`）
    pub parts: Option<Cost>,
    /// 每回合第一个符合的咒语
    pub first_only: bool,
    pub your_turn: bool,
    pub steps: Vec<Step>,
    /// 另外的出现条件（第二个 CheckSVar……）
    pub cond: Option<Condition>,
    /// 起动式异能减费后至少还要付几点（`MinMana$`）
    pub min_mana: u32,
    /// 按费用里这种颜色的符号数再乘一次（`ForEachShard$ Black`）
    pub per_shard: Option<crate::mana::Color>,
    /// 施放者可以另付这笔费用，付了这条改变才生效（亵渎者：「可以付 2 点生命，付了就少付 {U}」）
    pub optional: Option<Cost>,
    /// 次数是这次施放选的目标数减这么多（「第一个目标之外每多一个」：`TargetedObjects$Amount/Minus.1`）
    pub per_target: Option<i32>,
    /// 法术力整个改成 {0}（「可以付 {0} 而不付充能费用」）
    pub free: bool,
    /// `target` 反过来：没有以符合的对象为目标时才改（`UnlessValidTarget$`）
    pub target_unless: bool,
    /// 有色减费只减同色符号（`IgnoreGeneric$`，墨菲隆「只减有色」）；不写时多出的抵通用（118.7d）
    pub colored_only: bool,
}

impl CostMod {
    /// 最朴素的一条：加减通用 `amount` 点。
    pub fn generic(raise: bool, valid: ValidExpr, amount: Amount) -> CostMod {
        CostMod {
            raise,
            valid,
            spell: Some(SpellWay::Any),
            ability: None,
            activator: None,
            target: None,
            amount,
            relative: false,
            mana: None,
            parts: None,
            first_only: false,
            your_turn: false,
            steps: vec![],
            cond: None,
            min_mana: 0,
            per_shard: None,
            optional: None,
            per_target: None,
            free: false,
            target_unless: false,
            colored_only: false,
        }
    }
}

/// 咒语筛选里的 `Permanent` 是「永久物牌」（筛选的 Permanent 只认战场上的），展开成各永久物类别。
fn permanent_spell(v: &str) -> String {
    v.split(',')
        .flat_map(|alt| {
            let alt = alt.trim();
            match alt.strip_prefix("Permanent") {
                Some(rest) if rest.is_empty() || rest.starts_with('.') => ["Artifact", "Creature", "Enchantment", "Land", "Planeswalker", "Battle"].iter().map(|t| format!("{t}{rest}")).collect::<Vec<_>>(),
                _ => vec![alt.to_string()],
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// 「施放某类咒语时你可以另付……，付了就少付某色法术力」（`Mode$ OptionalCost | ValidCard$ … | ReduceColor$ U`）。
/// 不是这种写法返回 None。
pub fn optional_other(p: &mut Params) -> Result<Option<CostMod>, Unsupported> {
    let Some(color) = p.peek("ReduceColor").map(str::to_string) else { return Ok(None) };
    if p.peek("ValidSA") != Some("Spell") {
        return Ok(None);
    }
    p.take("ReduceColor");
    p.take("ValidSA");
    let valid = ValidExpr::parse(&permanent_spell(&p.take("ValidCard").ok_or_else(|| bad("OptionalCost 缺 ValidCard"))?))?;
    let cost = Cost::parse(&p.take("Cost").ok_or_else(|| bad("OptionalCost 缺 Cost"))?)?;
    if cost.tap || cost.untap || cost.mana.x > 0 {
        return Err(bad("可选费用的费用"));
    }
    let mana = ManaCost::parse(&color).map_err(|_| bad(format!("ReduceColor {color}")))?;
    let mut m = CostMod::generic(false, valid, Amount::Fixed(1));
    m.mana = Some(mana);
    m.activator = p.take("Activator").map(|v| ValidExpr::parse(&v)).transpose()?;
    m.optional = Some(cost);
    Ok(Some(m))
}

/// 老写法里「改哪一类起动式异能」：`Type$ Ability`、`ValidSpell$ Activated.Equip`……；咒语返回 None。
pub fn take_ability_way(p: &mut Params) -> Result<Option<(AbilityWay, u32)>, Unsupported> {
    let ty = p.take("Type");
    let way = match (ty.as_deref(), p.peek("ValidSpell")) {
        (Some("Spell"), _) => return Ok(None),
        (Some("Ability") | None, Some("Activated")) => AbilityWay::AnyWithMana,
        (Some("Ability") | None, Some("Activated.!ManaAbility")) => AbilityWay::Any,
        (Some("Ability") | None, Some("Activated.Equip")) => AbilityWay::Equip,
        (Some("Ability") | None, Some("Activated.Cycling")) => AbilityWay::Cycling,
        (Some("Ability") | None, Some("Static.Plotting")) => AbilityWay::Plot,
        (Some("Ability"), None) => AbilityWay::AnyWithMana,
        (None, None) => return Ok(None),
        (t, _) => return Err(bad(format!("费用改变的对象 {t:?}"))),
    };
    p.take("ValidSpell");
    let min_mana = match p.take("MinMana") {
        None => 0,
        Some(v) => v.parse().map_err(|_| bad(format!("MinMana {v}")))?,
    };
    Ok(Some((way, min_mana)))
}

/// 老写法收不下的加减费才归这里；返回 None 让老写法去读。
pub fn compile(p: &mut Params, svars: &BTreeMap<String, String>, mode: &str, card_valid: Option<ValidExpr>) -> Result<Option<CostMod>, Unsupported> {
    const MINE: &[&str] = &["Cost", "Color", "OnlyFirstSpell", "Relative", "UpTo", "PlayerTurn", "Phases", "ReducePart", "IgnoreGeneric", "CheckSVar", "IsPresent", "Condition", "FirstForetell"];
    let odd_spell = matches!(p.peek("ValidSpell"), Some(v) if !matches!(v, "Activated" | "Activated.!ManaAbility" | "Activated.Equip" | "Activated.Cycling"));
    if !odd_spell && !MINE.iter().any(|k| p.peek(k).is_some()) {
        return Ok(None);
    }
    let raise = mode == "RaiseCost";
    let ty = p.take("Type");
    let (spell, ability) = match (p.take("ValidSpell").as_deref(), ty.as_deref()) {
        (None, Some("Spell") | None) => (Some(SpellWay::Any), None),
        (None, Some("Ability")) => (None, Some(AbilityWay::AnyWithMana)),
        (Some("Spell"), Some("Spell") | None) => (Some(SpellWay::Any), None),
        (Some("Spell,Activated.!ManaAbility"), None) => (Some(SpellWay::Any), Some(AbilityWay::Any)),
        (Some("Activated"), Some("Ability") | None) => (None, Some(AbilityWay::AnyWithMana)),
        (Some("Activated.!ManaAbility"), Some("Ability") | None) => (None, Some(AbilityWay::Any)),
        (Some("Activated.Loyalty"), None) => (None, Some(AbilityWay::Loyalty)),
        (Some("Activated.PowerUp"), None) => (None, Some(AbilityWay::PowerUp)),
        (Some("Activated.Exhaust"), None) => (None, Some(AbilityWay::Exhaust)),
        (Some("Activated.Ninjutsu"), None) => (None, Some(AbilityWay::Ninjutsu)),
        // 其余按属性词认的（夸耀、永生化、持久……）
        (Some(v), None) if v.strip_prefix("Activated.").and_then(AbilityWay::from_prop).is_some() => (None, v.strip_prefix("Activated.").and_then(AbilityWay::from_prop)),
        (Some("Activated.ManaAbility"), Some("Ability")) => (None, Some(AbilityWay::Mana)),
        // 「你起动的异能」：起动者是你
        (Some("Activated.YouCtrl"), Some("Ability")) => {
            if p.peek("Activator").is_none() {
                p.map_insert("Activator", "You");
            }
            (None, Some(AbilityWay::Any))
        }
        (Some("Static.Foretelling"), None) | (None, Some("Foretell")) => (None, Some(AbilityWay::Foretell)),
        (Some("Static.MorphUp"), None) => (None, Some(AbilityWay::TurnFaceUp { morph_only: true })),
        (Some("Static.isTurnFaceUp"), None) => (None, Some(AbilityWay::TurnFaceUp { morph_only: false })),
        (Some("Static.Unlock"), None) => (None, Some(AbilityWay::Unlock)),
        (Some("Static.Plotting"), None) => (None, Some(AbilityWay::Plot)),
        (Some(v), Some("Spell") | None) if v.starts_with("Spell.") => {
            let way = match v {
                "Spell.Flashback" => SpellWay::Flashback,
                "Spell.Dash" => SpellWay::Dash,
                "Spell.Blitz" => SpellWay::Blitz,
                "Spell.Buyback" => SpellWay::Buyback,
                "Spell.Bargain" => SpellWay::Bargain,
                "Spell.isCastFaceDown" => SpellWay::FaceDown,
                "Spell.MayPlaySource" => SpellWay::Permit,
                _ => {
                    let cards = v.split(',').map(|a| a.trim().strip_prefix("Spell.").map(|r| format!("Card.{r}"))).collect::<Option<Vec<_>>>().ok_or_else(|| bad(format!("费用改变的对象 {v}")))?;
                    SpellWay::Filter(ValidExpr::parse(&cards.join(","))?)
                }
            };
            (Some(way), None)
        }
        (v, t) => return Err(bad(format!("费用改变的对象 {v:?} {t:?}"))),
    };
    // 买回费用减的是买回那部分；买回一定付了，按总费用减一样
    match p.take("ReducePart").as_deref() {
        None | Some("Buyback") => {}
        Some(x) => return Err(bad(format!("ReducePart {x}"))),
    }
    let mana = match p.take("Color") {
        Some(c) => Some(ManaCost::parse(&c).map_err(|_| bad(format!("Color {c}")))?),
        None => None,
    };
    // 「只减有色」：减不掉的不抵通用（118.7d 的例外，墨菲隆）
    let colored_only = p.flag("IgnoreGeneric");
    let (mana, parts) = match p.take("Cost") {
        None => (mana, None),
        Some(_) if !raise || mana.is_some() => return Err(bad("费用改变的 Cost 与 Color")),
        Some(c) => {
            let cost = Cost::parse(&c)?;
            if cost.tap || cost.untap || cost.mana.x > 0 {
                return Err(bad(format!("加的费用 {c}")));
            }
            let m = (cost.mana != ManaCost::default()).then(|| cost.mana.clone());
            let parts = (!cost.parts.is_empty()).then(|| Cost { parts: cost.parts.clone(), ..Cost::default() });
            (m, parts)
        }
    };
    // 法术力异能只认另加非法术力费用（crate::casting::cost_change 的 mana_ability_extra）
    if ability == Some(AbilityWay::Mana) && (mana.is_some() || parts.is_none() || !raise) {
        return Err(bad("法术力异能的费用改变"));
    }
    if ability.is_some() && ability != Some(AbilityWay::Mana) && (parts.is_some() || mana.as_ref().is_some_and(|m| m.generic != m.mana_value())) {
        return Err(bad("起动式异能加减有色或非法术力费用"));
    }
    // 「选的目标数（减 k）」：施放时才知道选了几个目标，按这次的选择算
    let per_target = p.peek("Amount").and_then(|a| svars.get(a)).and_then(|v| match v.as_str() {
        "TargetedObjects$Amount" => Some(0),
        v => v.strip_prefix("TargetedObjects$Amount/Minus.").and_then(|k| k.parse::<i32>().ok()),
    });
    let amount = match p.take("Amount") {
        Some(_) if per_target.is_some() => Amount::Fixed(0),
        Some(a) => Amount::parse(&a, svars)?,
        None if mana.is_some() || parts.is_some() => Amount::Fixed(1),
        None => return Err(bad("费用改变的数量")),
    };
    let relative = p.flag("Relative");
    // 每回合第一个咒语／第一次预示
    let first_only = p.flag("OnlyFirstSpell") | p.flag("FirstForetell");
    // Forge 数「本回合起动过几次」时已含这一次（`LE1`＝第一次）；我们在付费前算，不含这一次，改成 `LT1`
    if ability.is_some() && p.peek("CheckSVar").is_some_and(|v| svars.get(v).is_some_and(|s| s.starts_with("Count$ThisTurnActivated_"))) && p.peek("SVarCompare") == Some("LE1") {
        p.take("SVarCompare");
        p.map_insert("SVarCompare", "LT1");
    }
    // 「最多减 {2}」：减得越多越好，照全减
    p.take("UpTo");
    let your_turn = match p.take("PlayerTurn").as_deref() {
        None => false,
        Some("You" | "True") => true,
        Some(x) => return Err(bad(format!("PlayerTurn {x}"))),
    };
    let steps = match p.take("Phases") {
        Some(s) => crate::card::activated::limits::parse_steps(&s)?,
        None => vec![],
    };
    let cond = crate::card::keyword::additions::take_trigger_condition(p, svars)?;
    let valid = match card_valid {
        Some(v) => v,
        None => ValidExpr::parse("Card")?,
    };
    let activator = p.take("Activator").map(|v| ValidExpr::parse(&v)).transpose()?;
    let target = p.take("ValidTarget").map(|v| ValidExpr::parse(&v)).transpose()?;
    Ok(Some(CostMod { raise, valid, spell, ability, activator, target, amount, relative, mana, parts, first_only, your_turn, steps, cond, min_mana: 0, per_shard: None, optional: None, per_target, free: false, target_unless: false, colored_only }))
}
