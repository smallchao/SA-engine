//! 目标位的数量与搭配限制：`TargetMin$ X`／`TargetMax$ OneEach`（数量是变量，结算前取值）、
//! 「每位牌手至多一个」「同一位牌手操控的」「法术力值各不相同」这类几个目标之间的约束。

use std::collections::BTreeMap;

use serde::Serialize;

use crate::card::ability::Amount;
use crate::card::script::Params;
use crate::card::Unsupported;

/// 目标之间的搭配约束（115.3 之外，卡面要求的）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Shape {
    /// 每位牌手至多一个（按操控者；不在战场的按拥有者）
    OnePerPlayer,
    /// 全由同一位牌手操控
    SameController,
    /// 法术力值各不相同
    DifferentCmc,
    /// 共有某个牌类别
    SharedCardType,
    /// 名字各不相同
    DifferentNames,
    /// 共有某个生物类别（「你选择的生物类别」只用来限定目标时，选类别就是选目标）
    SharedCreatureType,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct SlotCount {
    /// 变量的最少／最多个数（没给就用目标位上的定数）
    pub min: Option<Amount>,
    pub max: Option<Amount>,
    pub shapes: Vec<Shape>,
    /// 目标可以在多个区（`TgtZone$ Stack,Battlefield`）：目标位上的区之外还有这些
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub zones: Vec<crate::state::Zone>,
    /// 堆叠上的目标是哪几种（`TargetType$ Spell,Activated,Triggered`：咒语、起动式异能、触发式异能）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stack: Option<Vec<StackKind>>,
    /// 目标都不合法了也照样结算（`CantFizzle$`，「就算目标不合法，这条异能仍会结算」）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub cant_fizzle: bool,
    /// 「另一个目标」（`TargetUnique$`）：这个目标位选的不能和同一咒语、异能别的目标位重复（115.3 的例外）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unique: bool,
}

impl SlotCount {
    pub fn is_empty(&self) -> bool {
        self.min.is_none() && self.max.is_none() && self.shapes.is_empty() && self.zones.is_empty() && self.stack.is_none() && !self.cant_fizzle && !self.unique
    }
}

/// 读目标位的数量与约束参数。数字的留给调用处（返回 Some(n)），变量的记进 SlotCount。
pub fn take(p: &mut Params, svars: &BTreeMap<String, String>) -> Result<(Option<u32>, Option<u32>, SlotCount), Unsupported> {
    let mut sc = SlotCount { cant_fizzle: p.flag("CantFizzle"), unique: p.flag("TargetUnique"), ..SlotCount::default() };
    let mut num = |key: &str, var: &mut Option<Amount>| -> Result<Option<u32>, Unsupported> {
        let Some(v) = p.take(key) else { return Ok(None) };
        if let Ok(n) = v.trim().parse::<u32>() {
            return Ok(Some(n));
        }
        // 起动时宣告的 X（`SubCounter<X/LOYALTY>` 这类费用里的 X）
        if v.trim() == "X" && !svars.contains_key("X") {
            *var = Some(Amount::X);
            return Ok(None);
        }
        if !svars.contains_key(v.trim()) && !v.contains('$') {
            return Err(Unsupported(format!("{key} {v}")));
        }
        // 变量本身认不出来时报它里面的原因（更准）
        *var = Some(Amount::parse(&v, svars).map_err(|u| if u.0.starts_with("数值") { Unsupported(format!("{key} {v}")) } else { u })?);
        Ok(None)
    };
    let min = num("TargetMin", &mut sc.min)?;
    let max = num("TargetMax", &mut sc.max)?;
    for (key, shape) in [
        ("TargetsForEachPlayer", Shape::OnePerPlayer),
        ("TargetsWithDifferentControllers", Shape::OnePerPlayer),
        ("TargetsWithSameController", Shape::SameController),
        ("TargetsWithDifferentCMC", Shape::DifferentCmc),
        ("TargetsWithSharedCardType", Shape::SharedCardType),
        ("TargetsWithSameCardType", Shape::SharedCardType),
        ("TargetsWithDifferentNames", Shape::DifferentNames),
        ("TargetsWithSharedCreatureType", Shape::SharedCreatureType),
    ] {
        if p.flag(key) {
            sc.shapes.push(shape);
        }
    }
    Ok((min, max, sc))
}

/// 堆叠上的一种目标：什么（咒语／起动式／触发式）＋ 附加要求。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StackKind {
    pub what: StackWhat,
    pub props: Vec<StackProp>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum StackWhat {
    Spell,
    Activated,
    Triggered,
    /// 咒语或异能都行
    Any,
    /// 异能（起动式或触发式都行）
    Ability,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum StackProp {
    /// 由你／不是你操控
    YouCtrl,
    NotYouCtrl,
    /// 正好一个目标（115.7 的「单一目标」）
    SingleTarget,
    /// 目标数（不同的目标个数）满足比较
    NumTargets(crate::card::filter::valid::Cmp, i32),
    /// 目标里有你／有来源自己
    TargetingYou,
    TargetingSelf,
    /// 咒语（或异能的来源）还要符合的筛选
    Card(crate::card::filter::valid::ValidExpr),
    /// 是后援异能（`Ability.Backup`）
    Backup,
}

/// `TargetType$` → 堆叠上目标的种类。`Spell` 单独一个时照旧只是「目标咒语」。
pub fn parse_stack_kinds(s: &str) -> Result<Vec<StackKind>, Unsupported> {
    let bad = || Unsupported(format!("目标种类 {s}"));
    s.split(',')
        .map(|part| {
            let (head, rest) = match part.trim().split_once('.') {
                Some((h, r)) => (h, Some(r)),
                None => (part.trim(), None),
            };
            let mut props = Vec::new();
            let what = match head {
                "Spell" => StackWhat::Spell,
                "Activated" => StackWhat::Activated,
                "Triggered" => StackWhat::Triggered,
                "SpellAbility" => StackWhat::Any,
                "Ability" => StackWhat::Ability,
                "Instant" | "Sorcery" => {
                    props.push(StackProp::Card(crate::card::filter::valid::ValidExpr::parse(head)?));
                    StackWhat::Spell
                }
                _ => return Err(bad()),
            };
            for p in rest.unwrap_or("").split('+').filter(|p| !p.is_empty()) {
                props.push(match p {
                    "YouCtrl" => StackProp::YouCtrl,
                    "YouDontCtrl" | "OppCtrl" => StackProp::NotYouCtrl,
                    "singleTarget" => StackProp::SingleTarget,
                    "IsTargeting You" => StackProp::TargetingYou,
                    "IsTargeting Self" => StackProp::TargetingSelf,
                    "Backup" => StackProp::Backup,
                    p => {
                        if let Some(c) = p.strip_prefix("numTargets ") {
                            let (cmp, n) = crate::card::filter::valid::Cmp::parse_with_number(c).ok_or_else(bad)?;
                            StackProp::NumTargets(cmp, n)
                        } else {
                            StackProp::Card(crate::card::filter::valid::ValidExpr::parse(&format!("Card.{p}")).map_err(|_| bad())?)
                        }
                    }
                });
            }
            Ok(StackKind { what, props })
        })
        .collect()
}
