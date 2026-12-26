//! 这一块补的替代事件（失去生命、输掉／赢得游戏、翻成面朝上、移去指示物、磨牌、消灭……）。匹配在 crate::triggers::params。

use std::collections::BTreeMap;

use serde::Serialize;

use crate::card::ability::{self, Amount, Condition};
use crate::card::script::Params;
use crate::card::filter::valid::{Cmp, ValidExpr};
use crate::card::{CounterKind, ReplAction, ReplEvent, ReplacementDef, Unsupported};
use crate::state::Zone;

fn bad(s: impl Into<String>) -> Unsupported {
    Unsupported(s.into())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum TrxReplEvent {
    /// 失去生命（伤害造成的也算）。`min_life`：失去前生命至少多少；`result`：失去后生命的比较；
    /// `damage_only`：只管伤害造成的；`monarch`：只在他是君主时
    LifeReduced { player: Option<ValidExpr>, min_life: Option<i32>, result: Option<(Cmp, i32)>, damage_only: bool, monarch: bool },
    /// 输掉这盘游戏（改成别的事）
    GameLoss { player: Option<ValidExpr> },
    /// 赢得这盘游戏（不会发生）
    GameWin { player: Option<ValidExpr> },
    /// 翻成面朝上：不会发生，或翻的同时做点什么
    TurnFaceUp { card: Option<ValidExpr> },
    /// 转化成这一面时同时做的事（「转化成此面时，贴附到一位牌手上」）
    Transform { card: Option<ValidExpr> },
    /// 从永久物上移去指示物（不会发生）
    RemoveCounter { card: Option<ValidExpr>, kind: Option<CounterKind> },
    /// 磨牌（改数量）
    Mill { player: Option<ValidExpr> },
    /// 消灭（改成别的事）
    /// `regen`：这是「改为重生」（`Regeneration$`），不能重生的就不套用
    Destroy { card: Option<ValidExpr>, regen: bool },
    /// 掷骰：多掷一颗、去掉最小的（优势）
    RollDice { player: Option<ValidExpr> },
    /// 法术力池清空时没用掉的法术力改成无色
    LoseMana { player: Option<ValidExpr>, into: usize },
    /// 开始额外回合（跳过）
    ExtraTurn { player: Option<ValidExpr> },
    /// 一次抓 n 张（改数量或改成别的事）；`number`：原数量的比较
    DrawCards { player: Option<ValidExpr>, number: Option<(Cmp, i32)> },
    /// 占卜（改成别的事）
    Scry { player: Option<ValidExpr> },
    /// 重置步骤里重置（改成别的事）
    UntapInstead { card: Option<ValidExpr> },
    /// 复制咒语（多复制几次）
    CopySpell { player: Option<ValidExpr> },
    /// 探险（改成别的事）
    Explore { explorer: Option<ValidExpr> },
    /// 牌手得到指示物（改数量）
    PlayerCounters { player: Option<ValidExpr>, kind: Option<CounterKind> },
    /// 模拟器支持的赛制里不会发生的事（组装奇械、多掷几颗时空骰），永不套用
    Absent,
    /// 时空行走（改成别的事）；`die_only`：只管掷时空骰掷出来的（ValidCause$ PlanarDie）
    Planeswalk { player: Option<ValidExpr>, die_only: bool },
    /// 启动诡局（改成别的事）
    SetInMotion { player: Option<ValidExpr> },
    /// 时空骰掷出的空白都算混沌（混沌以太）
    PlanarBlankIsChaos,
    /// 增殖（改次数）
    Proliferate { player: Option<ValidExpr> },
    /// 牌手要付生命（改成别的事）；`amount`：付的量的比较
    PayLife { player: Option<ValidExpr>, amount: Option<(Cmp, Amount)> },
    /// 牌手要学习（改成别的事）
    Learn { player: Option<ValidExpr> },
    /// 生物要谋略（改成别的事）
    Connive { card: Option<ValidExpr> },
    /// 成为贴附在某对象上时同时做的事（「装备到生物上时选一种颜色」）
    Attached { card: Option<ValidExpr>, target: Option<ValidExpr> },
    /// 组装奇械的替代效果（Steamflogger Boss：组装者符合条件时数量加倍）
    AssembleContraption { cause: Option<ValidExpr> },
}

/// 这里管的替代事件：整条编译；不是这里管的返回 None。
pub fn compile_replacement(name: &str, p: &mut Params, svars: &BTreeMap<String, String>) -> Result<Option<ReplacementDef>, Unsupported> {
    // 出现条件限定为自己（`PresentDefined$ Self`）等改写，替代效果也要
    crate::card::trigger::params::prepare(p, "Replacement")?;
    // 「改为多掷几颗时空骰」没做：当作不会发生
    if name == "RollPlanarDice" {
        for k in ["ActiveZones", "ValidCause", "ValidPlayer", "ReplaceWith", "Description"] {
            p.take(k);
        }
        std::mem::replace(p, Params::parse("")?).finish(&format!("替代 {name}"))?;
        return Ok(Some(ReplacementDef { event: ReplEvent::Trx(Box::new(TrxReplEvent::Absent)), action: ReplAction::Prevent, zones: vec![Zone::Battlefield], condition: None, prevention: false }));
    }
    if name == "AssembleContraption" {
        let zones = crate::card::ability::parse_zones_opt(p.take("ActiveZones"))?.unwrap_or_else(|| vec![Zone::Battlefield]);
        let cause = p.take("ValidCause").map(|v| ValidExpr::parse(&v)).transpose()?;
        let mult = p
            .take("ReplaceWith")
            .and_then(|s| svars.get(&s))
            .and_then(|body| Params::parse(body).ok())
            .and_then(|mut q| q.take("Amount"))
            .and_then(|a| a.parse::<i32>().ok())
            .unwrap_or(2);
        p.take("Description");
        std::mem::replace(p, Params::parse("")?).finish("替代 AssembleContraption")?;
        return Ok(Some(ReplacementDef {
            event: ReplEvent::Trx(Box::new(TrxReplEvent::AssembleContraption { cause })),
            action: ReplAction::Modify(Amount::Fixed(mult)),
            zones,
            condition: None,
            prevention: false,
        }));
    }
    let valid = |p: &mut Params, key: &str| p.take(key).map(|v| ValidExpr::parse(&v)).transpose();
    let cant = p.peek("Layer") == Some("CantHappen") || p.peek("Prevent") == Some("True");
    let event = match name {
        "LifeReduced" => {
            let (player, min_life) = match p.take("ValidPlayer") {
                None => (None, None),
                Some(v) => match v.split_once(".lifeGE") {
                    Some((who, n)) => (Some(ValidExpr::parse(who)?), Some(n.parse().map_err(|_| bad(format!("ValidPlayer {v}")))?)),
                    None => (Some(ValidExpr::parse(&v)?), None),
                },
            };
            let result = p.take("Result").map(|r| Cmp::parse_with_number(&r).ok_or_else(|| bad(format!("Result {r}")))).transpose()?;
            TrxReplEvent::LifeReduced { player, min_life, result, damage_only: p.flag("IsDamage"), monarch: p.flag("Monarch") }
        }
        // 「你不会输」由原有写法管；这里管「改为……」与带更多条件的
        "GameLoss" if p.peek("ReplaceWith").is_some() || p.peek("CheckThirdSVar").is_some() => TrxReplEvent::GameLoss { player: valid(p, "ValidPlayer")? },
        "GameWin" => TrxReplEvent::GameWin { player: valid(p, "ValidPlayer")? },
        "TurnFaceUp" => TrxReplEvent::TurnFaceUp { card: valid(p, "ValidCard")? },
        "Transform" => TrxReplEvent::Transform { card: valid(p, "ValidCard")? },
        "PayLife" => TrxReplEvent::PayLife {
            player: valid(p, "ValidPlayer")?,
            amount: p.take("Amount").map(|a| crate::card::count::turn_stats::parse_cmp(&a, svars)).transpose()?,
        },
        "Learn" => TrxReplEvent::Learn { player: valid(p, "ValidPlayer")? },
        "Connive" => TrxReplEvent::Connive { card: valid(p, "ValidCard")? },
        "Attached" => TrxReplEvent::Attached { card: valid(p, "ValidCard")?, target: valid(p, "ValidTarget")? },
        "RemoveCounter" => TrxReplEvent::RemoveCounter { card: valid(p, "ValidCard")?, kind: p.take("ValidCounterType").map(|k| CounterKind::parse(&k)) },
        "Mill" => TrxReplEvent::Mill { player: valid(p, "ValidPlayer")? },
        "Destroy" => TrxReplEvent::Destroy { card: valid(p, "ValidCard")?, regen: p.flag("Regeneration") },
        "RollDice" if p.peek("ValidSides").is_none() => {
            // 只认「多掷一颗、去掉最小的」
            let body = p.peek("ReplaceWith").and_then(|n| svars.get(n)).cloned().unwrap_or_default();
            let sub = Params::parse(&body).ok().and_then(|mut b| b.take("SubAbility")).and_then(|n| svars.get(&n)).cloned().unwrap_or_default();
            if !body.contains("VarName$ Number") || !body.contains("ReplaceCount$Number/Plus.1") || !sub.contains("VarName$ Ignore") {
                return Err(bad("替代 RollDice 改成别的事"));
            }
            p.take("ReplaceWith");
            let player = valid(p, "ValidPlayer")?;
            let mut conds: Vec<Condition> = Vec::new();
            if let Some(c) = crate::card::keyword::additions::take_trigger_condition(p, svars)? {
                conds.push(c);
            }
            let zones = match p.take("ActiveZones") {
                None => vec![Zone::Battlefield],
                Some(z) => ability::parse_zones_opt(Some(z))?.unwrap_or_default(),
            };
            std::mem::replace(p, Params::parse("")?).finish("替代 RollDice")?;
            return Ok(Some(ReplacementDef { event: ReplEvent::Trx(Box::new(TrxReplEvent::RollDice { player })), action: ReplAction::Modify(Amount::Fixed(1)), zones, condition: conds.pop(), prevention: false }));
        }
        "LoseMana" => {
            // 「改为无色／红色」：只认 ReplaceMana 改颜色
            let body = p.peek("ReplaceWith").and_then(|n| svars.get(n)).cloned().unwrap_or_default();
            let mut bp = Params::parse(&body)?;
            if bp.take("DB").as_deref() != Some("ReplaceMana") {
                return Err(bad("替代 LoseMana 改成别的事"));
            }
            let into = match bp.take("ReplaceType").as_deref() {
                Some("C") | Some("Colorless") => crate::mana::ManaPool::COLORLESS,
                Some(c) => match c {
                    "W" | "White" => crate::mana::Color::W.index(),
                    "U" | "Blue" => crate::mana::Color::U.index(),
                    "B" | "Black" => crate::mana::Color::B.index(),
                    "R" | "Red" => crate::mana::Color::R.index(),
                    "G" | "Green" => crate::mana::Color::G.index(),
                    x => return Err(bad(format!("LoseMana 改成 {x}"))),
                },
                None => return Err(bad("LoseMana 缺 ReplaceType")),
            };
            bp.finish("替代 LoseMana 的 ReplaceMana")?;
            p.take("ReplaceWith");
            p.take("ReplacementResult");
            let player = valid(p, "ValidPlayer")?;
            let zones = match p.take("ActiveZones") {
                None => vec![Zone::Battlefield],
                Some(z) => ability::parse_zones_opt(Some(z))?.unwrap_or_default(),
            };
            std::mem::replace(p, Params::parse("")?).finish("替代 LoseMana")?;
            return Ok(Some(ReplacementDef { event: ReplEvent::Trx(Box::new(TrxReplEvent::LoseMana { player, into })), action: ReplAction::Prevent, zones, condition: None, prevention: false }));
        }
        "BeginTurn" if p.peek("ExtraTurn") == Some("True") && p.peek("Skip") == Some("True") => {
            p.take("ExtraTurn");
            p.take("Skip");
            p.map_insert("Layer", "CantHappen");
            TrxReplEvent::ExtraTurn { player: valid(p, "ValidPlayer")? }
        }
        "Scry" => TrxReplEvent::Scry { player: valid(p, "ValidPlayer")? },
        "Proliferate" => TrxReplEvent::Proliferate { player: valid(p, "ValidPlayer")? },
        "Explore" => TrxReplEvent::Explore { explorer: valid(p, "ValidExplorer")? },
        // 牌手得到指示物（「你得到指示物时多得一个」）
        "AddCounter" if p.peek("ValidPlayer").is_some() && p.peek("ValidCard").is_none() && p.peek("ValidObject").is_none() => {
            let body = p.peek("ReplaceWith").and_then(|n| svars.get(n)).cloned().unwrap_or_default();
            let mut bp = Params::parse(&body)?;
            if bp.take("DB").as_deref() != Some("ReplaceCounter") {
                return Err(bad("替代 AddCounter 改成别的事"));
            }
            bp.take("ChooseCounter");
            bp.take("ValidSource");
            bp.take("ValidCounterType");
            let amount = replace_amount(&bp.take("Amount").ok_or_else(|| bad("ReplaceCounter 缺 Amount"))?, svars)?;
            // 改完数量、指示物放上之后再做的事（「……而且本回合你不能再得到」）：立即生效的触发就地展开
            let then = match bp.take("SubAbility") {
                None => None,
                Some(sub) => {
                    let body = svars.get(&sub).ok_or_else(|| bad(format!("找不到 {sub}")))?;
                    let mut sp = Params::parse(body)?;
                    let body = if sp.peek("DB") == Some("ImmediateTrigger") && sp.peek("Static") == Some("True") && sp.peek("AfterReplacement") == Some("True") && sp.peek("SubAbility").is_none() {
                        let exec = sp.take("Execute").ok_or_else(|| bad("ImmediateTrigger 缺 Execute"))?;
                        svars.get(&exec).ok_or_else(|| bad(format!("找不到 {exec}")))?.clone()
                    } else {
                        body.clone()
                    };
                    let ab = ability::compile(&body, svars)?;
                    if ab.needs_decisions() || ab.modes.is_some() || !ab.slots.is_empty() {
                        return Err(bad("替代效果里要做选择"));
                    }
                    Some(ab)
                }
            };
            bp.finish("替代 ReplaceCounter")?;
            p.take("ReplaceWith");
            let player = valid(p, "ValidPlayer")?;
            let kind = p.take("ValidCounterType").map(|k| CounterKind::parse(&k));
            // 「如果你将在……牌手上放置指示物」：放的人是你（旅店主才能、Vorinclex 一类拆出来的牌手半句）
            let placed_by = p.take("ValidSource").map(|s| ValidExpr::parse(&s)).transpose()?.map(|v| crate::card::ability::Condition::Trx(Box::new(crate::card::trigger::params::TrxCond::PlacedBy(v))));
            let condition = crate::card::keyword::additions::take_trigger_condition(p, svars)?;
            let condition = match (condition, placed_by) {
                (Some(a), Some(b)) => Some(crate::card::ability::Condition::All(vec![a, b])),
                (a, b) => a.or(b),
            };
            let zones = match p.take("ActiveZones") {
                None => vec![Zone::Battlefield],
                Some(z) => ability::parse_zones_opt(Some(z))?.unwrap_or_default(),
            };
            std::mem::replace(p, Params::parse("")?).finish("替代 AddCounter")?;
            let action = match then {
                None => ReplAction::Modify(amount),
                Some(t) => ReplAction::Then(Box::new(ReplAction::Modify(amount)), t),
            };
            return Ok(Some(ReplacementDef { event: ReplEvent::Trx(Box::new(TrxReplEvent::PlayerCounters { player, kind })), action, zones, condition, prevention: false }));
        }
        "Untap" if p.peek("ReplaceWith").is_some() => {
            match p.take("ValidStepTurnToController").as_deref() {
                Some("You") => {}
                x => return Err(bad(format!("重置替代的 ValidStepTurnToController {x:?}"))),
            }
            TrxReplEvent::UntapInstead { card: valid(p, "ValidCard")? }
        }
        "CopySpell" => {
            match p.take("ValidSpell").as_deref() {
                None | Some("Spell") => {}
                Some(x) => return Err(bad(format!("复制咒语替代的 ValidSpell {x}"))),
            }
            TrxReplEvent::CopySpell { player: valid(p, "ValidPlayer")? }
        }
        // 「你可以跳过这次抓牌」：问要不要替代，不要就照常抓
        "Draw" if p.peek("Optional") == Some("True") && p.peek("Prevent") == Some("True") => {
            p.take("Optional");
            p.take("Prevent");
            let player = valid(p, "ValidPlayer")?;
            let zones = match p.take("ActiveZones") {
                None => vec![Zone::Battlefield],
                Some(z) => ability::parse_zones_opt(Some(z))?.unwrap_or_default(),
            };
            let empty = crate::card::Ability { slots: vec![], nodes: vec![], modes: None };
            let ab = crate::card::trigger::params::optional_draw(empty, crate::card::Who::Defined(crate::card::Defined::You));
            std::mem::replace(p, Params::parse("")?).finish("替代 Draw")?;
            return Ok(Some(ReplacementDef { event: ReplEvent::Draw { player, not_first_in_draw_step: false }, action: ReplAction::Instead(ab), zones, condition: None, prevention: false }));
        }
        "Planeswalk" => {
            let die_only = match p.take("ValidCause").as_deref() {
                None => false,
                Some("PlanarDie") => true,
                Some(c) => return Err(bad(format!("替代 Planeswalk 的 ValidCause {c}"))),
            };
            TrxReplEvent::Planeswalk { player: valid(p, "ValidPlayer")?, die_only }
        }
        "SetInMotion" => TrxReplEvent::SetInMotion { player: valid(p, "ValidPlayer")? },
        "PlanarDiceResult" => {
            let body = p.peek("ReplaceWith").and_then(|n| svars.get(n)).cloned().unwrap_or_default();
            if p.take("ValidRoll").as_deref() != Some("Blank") || !body.contains("VarName$ Result") || !body.contains("VarValue$ Chaos") {
                return Err(bad("替代 PlanarDiceResult 改成别的面"));
            }
            p.take("ReplaceWith");
            let zones = match p.take("ActiveZones") {
                None => vec![Zone::Command],
                Some(z) => ability::parse_zones_opt(Some(z))?.unwrap_or_default(),
            };
            std::mem::replace(p, Params::parse("")?).finish("替代 PlanarDiceResult")?;
            return Ok(Some(ReplacementDef { event: ReplEvent::Trx(Box::new(TrxReplEvent::PlanarBlankIsChaos)), action: ReplAction::Prevent, zones, condition: None, prevention: false }));
        }
        "DrawCards" => TrxReplEvent::DrawCards {
            player: valid(p, "ValidPlayer")?,
            number: p.take("Number").map(|c| Cmp::parse_with_number(&c).ok_or_else(|| bad(format!("Number {c}")))).transpose()?,
        },
        _ => return Ok(None),
    };
    let cant = cant || p.peek("Layer") == Some("CantHappen");
    // 「你可以改为……」的学习：不要就照常学习
    // 「翻成面朝上时，你可以让它成为……」：翻面照常，同时做的那件事先问要不要
    let may_also = matches!(event, TrxReplEvent::TurnFaceUp { .. }) && p.peek("ReplacementResult") == Some("Updated") && p.flag("Optional");
    // 这几种本来就是「照常发生，另外做」
    if matches!(event, TrxReplEvent::TurnFaceUp { .. } | TrxReplEvent::Transform { .. } | TrxReplEvent::Attached { .. }) && p.peek("ReplacementResult") == Some("Updated") {
        p.take("ReplacementResult");
    }
    let optional = if matches!(event, TrxReplEvent::Learn { .. }) && p.flag("Optional") {
        match p.take("OptionalDecider").as_deref() {
            None | Some("You") => Some(crate::card::Who::Defined(crate::card::Defined::You)),
            Some(x) => return Err(bad(format!("OptionalDecider {x}"))),
        }
    } else {
        None
    };
    // 「作为它翻成面朝上，它变成……」：按复制层的次序只是说明
    if matches!(event, TrxReplEvent::TurnFaceUp { .. }) && p.peek("Layer") == Some("Copy") {
        p.take("Layer");
    }
    let mut conds: Vec<Condition> = Vec::new();
    if let Some(c) = crate::card::keyword::additions::take_trigger_condition(p, svars)? {
        conds.push(c);
    }
    let (more, ext) = crate::card::trigger::params::take_extras(p, "Replacement", svars)?;
    if !ext.is_empty() {
        return Err(bad(format!("替代 {name} 的触发参数")));
    }
    conds.extend(more);
    let zones = match p.take("ActiveZones") {
        None => vec![Zone::Battlefield],
        Some(z) => ability::parse_zones_opt(Some(z))?.unwrap_or_default(),
    };
    let action = if cant {
        if !matches!(event, TrxReplEvent::LifeReduced { .. } | TrxReplEvent::GameLoss { .. } | TrxReplEvent::GameWin { .. } | TrxReplEvent::TurnFaceUp { .. } | TrxReplEvent::RemoveCounter { .. } | TrxReplEvent::ExtraTurn { .. }) {
            return Err(bad(format!("替代 {name} 不会发生")));
        }
        p.take("Layer");
        p.take("Prevent");
        ReplAction::Prevent
    } else {
        let sv = p.take("ReplaceWith").ok_or_else(|| bad(format!("替代 {name} 缺 ReplaceWith")))?;
        let body = svars.get(&sv).ok_or_else(|| bad(format!("找不到 {sv}")))?;
        let mut bp = Params::parse(body)?;
        if bp.peek("DB") == Some("ReplaceEffect") {
            // 改数量：`VarName$ Amount | VarValue$ …`
            bp.take("DB");
            let ok = match bp.take("VarName").as_deref() {
                Some("Amount") => matches!(event, TrxReplEvent::LifeReduced { .. } | TrxReplEvent::CopySpell { .. }),
                Some("Number") => matches!(event, TrxReplEvent::Mill { .. }),
                Some("Num") => matches!(event, TrxReplEvent::Scry { .. } | TrxReplEvent::Proliferate { .. }),
                _ => false,
            };
            if !ok {
                return Err(bad(format!("替代 {name} 改的量")));
            }
            let v = bp.take("VarValue").ok_or_else(|| bad("ReplaceEffect 缺 VarValue"))?;
            bp.finish(&format!("替代 {name} 的 ReplaceEffect"))?;
            // 磨牌的原数量叫 Number：与其他替代一样按「原数量」取
            let norm = |s: &str| s.replace("ReplaceCount$Number", "ReplaceCount$Amount").replace("ReplaceCount$Num", "ReplaceCount$Amount");
            let fixed: BTreeMap<String, String> = svars.iter().map(|(k, s)| (k.clone(), norm(s))).collect();
            ReplAction::Modify(replace_amount(&norm(&v), &fixed)?)
        } else {
            let fixed: BTreeMap<String, String> = svars.iter().map(|(k, s)| (k.clone(), s.replace("ReplaceCount$Number", "ReplaceCount$Amount").replace("ReplaceCount$Num", "ReplaceCount$Amount"))).collect();
            let ab = ability::compile(&body.replace("ReplaceCount$Number", "ReplaceCount$Amount").replace("ReplaceCount$Num", "ReplaceCount$Amount"), &fixed)?;
            if ab.modes.is_some() || !ab.slots.is_empty() {
                return Err(bad("替代效果里要取目标"));
            }
            match event {
                // 翻面的同时做（翻面照常发生）；要问人的排到结算之后
                TrxReplEvent::TurnFaceUp { .. } | TrxReplEvent::Transform { .. } | TrxReplEvent::Attached { .. } => {
                    let mut ab = ab;
                    if may_also {
                        if ab.nodes.len() != 1 {
                            return Err(bad(format!("替代 {name} 的「你可以」")));
                        }
                        ab.nodes[0].optional = true;
                    }
                    ReplAction::Updated(ab)
                }
                // 输掉游戏、失去生命发生在状态动作里，不能停下来问
                TrxReplEvent::GameLoss { .. } | TrxReplEvent::LifeReduced { .. } if ab.needs_decisions() => return Err(bad("替代效果里要做选择")),
                TrxReplEvent::Learn { .. } => match optional {
                    Some(who) => {
                        let learn = crate::card::Effect::Flow(Box::new(crate::card::effects::flow::FlowEffect::X(Box::new(crate::card::effects::flow_rare::Flow3::Learn { who: crate::card::Who::Defined(crate::card::Defined::TriggeredPlayer) }))));
                        ReplAction::Instead(crate::card::trigger::params::optional_instead(ab, who, learn))
                    }
                    None => ReplAction::Instead(ab),
                },
                _ if ab.needs_decisions() && !matches!(event, TrxReplEvent::Destroy { .. } | TrxReplEvent::Explore { .. } | TrxReplEvent::Scry { .. } | TrxReplEvent::DrawCards { .. } | TrxReplEvent::Connive { .. } | TrxReplEvent::Planeswalk { .. } | TrxReplEvent::SetInMotion { .. }) => return Err(bad("替代效果里要做选择")),
                _ => ReplAction::Instead(ab),
            }
        }
    };
    std::mem::replace(p, Params::parse("")?).finish(&format!("替代 {name}"))?;
    let condition = match conds.len() {
        0 => None,
        1 => conds.pop(),
        _ => Some(Condition::All(conds)),
    };
    Ok(Some(ReplacementDef { event: ReplEvent::Trx(Box::new(event)), action, zones, condition, prevention: false }))
}

/// 替代里的新数量写法：`ReplaceCount$Amount/Twice`、SVar 名、数字。
fn replace_amount(v: &str, svars: &BTreeMap<String, String>) -> Result<Amount, Unsupported> {
    if svars.contains_key(v) || v.parse::<i32>().is_ok() {
        return Amount::parse(v, svars);
    }
    let mut sv = svars.clone();
    sv.insert("__ReplaceValue".into(), v.to_string());
    Amount::parse("__ReplaceValue", &sv)
}

/// 「放指示物」替代的 `ValidObject$` 同时写了永久物和牌手（`Permanent.inZoneBattlefield,Player`）：拆成两行：
/// 永久物那几项留在 `ValidObject$`（没有就是 None），牌手那几项改写成 `ValidPlayer$` 的一行，走牌手指示物的替代。
/// 只写了永久物的、不是放指示物替代的返回 None（照原样编）。
pub fn split_add_counter_object(line: &str) -> Option<(Option<String>, String)> {
    let parts: Vec<&str> = line.split(" | ").collect();
    if !parts.iter().any(|kv| kv.trim() == "Event$ AddCounter") {
        return None;
    }
    let at = parts.iter().position(|kv| kv.trim_start().starts_with("ValidObject$"))?;
    let v = parts[at].trim().trim_start_matches("ValidObject$").trim();
    let is_player = |a: &str| matches!(a, "Player" | "You" | "Opponent") || a.starts_with("Player.");
    let (players, perms): (Vec<&str>, Vec<&str>) = v.split(',').map(str::trim).partition(|a| is_player(a));
    if players.is_empty() || parts.iter().any(|kv| kv.trim_start().starts_with("ValidPlayer$")) {
        return None;
    }
    let rebuilt = |slot: Option<String>| -> String {
        parts.iter().enumerate().filter_map(|(i, kv)| if i == at { slot.clone() } else { Some(kv.to_string()) }).collect::<Vec<_>>().join(" | ")
    };
    let perm = (!perms.is_empty()).then(|| rebuilt(Some(format!("ValidObject$ {}", perms.join(",")))));
    Some((perm, rebuilt(Some(format!("ValidPlayer$ {}", players.join(","))))))
}
