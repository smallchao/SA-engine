//! 替代效果（614）。`R:Event$ Moved | … | ReplaceWith$ SVar名`。

pub mod events;
/// 在事件进行中插一步的替代（奔流时、掷骰后、伤害移去指示物前）
pub mod midway;


use std::collections::BTreeMap;

use serde::Serialize;

use crate::card::ability::{self, parse_zones_opt, Ability};
use crate::card::script::Params;
use crate::card::filter::valid::{Base, ValidExpr};
use crate::card::CardType;
use crate::card::Unsupported;
use crate::state::Zone;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum ReplEvent {
    Moved { origin: Option<Vec<Zone>>, destination: Option<Vec<Zone>>, valid: Option<ValidExpr> },
    DamageDone { source: Option<ValidExpr>, target: Option<ValidExpr>, combat: Option<bool> },
    /// 重置；`own_step`：只管重置步骤里的；`step_player`：只管这位牌手的重置步骤
    Untap { valid: Option<ValidExpr>, own_step: bool, step_player: Option<ValidExpr> },
    /// 反击咒语（`valid` 是那个咒语）
    Counter { valid: Option<ValidExpr> },
    /// 成为横置（「不能成为横置」）；`attacker`：只管是（true）／不是（false）宣告进攻而横置的
    Tap { valid: Option<ValidExpr>, attacker: Option<bool> },
    /// 输掉这盘游戏；`reason`：只管因这个原因而输
    GameLoss { player: Option<ValidExpr>, reason: Option<LossReason> },
    /// 某步骤开始（跳过这个步骤；或改为跳过并做别的事，crate::replacement::turn_structure）
    BeginPhase { steps: Vec<crate::state::Step>, player: Option<ValidExpr> },
    /// 某牌手开始他的回合（改为跳过那个回合并做别的事，crate::replacement::turn_structure）
    BeginTurn { player: Option<ValidExpr> },
    /// 抓一张牌；`not_first_in_draw_step`：抓牌步骤里那张不算
    Draw { player: Option<ValidExpr>, not_first_in_draw_step: bool },
    GainLife { player: Option<ValidExpr> },
    /// 往永久物上放指示物
    AddCounter { card: Option<ValidExpr>, kind: Option<crate::card::CounterKind> },
    /// 产生衍生物（`player`：为谁产生）
    CreateToken { token: Option<ValidExpr>, player: Option<ValidExpr> },
    /// 法术力异能产法术力；`amount`：原本产的数量要符合（「横置产两点或更多时」）
    /// `effects`：连咒语与用堆叠的异能加的也换（「你操控的咒语与异能将加有色法术力时」，False Dawn）
    ProduceMana { card: Option<ValidExpr>, activator: Option<ValidExpr>, amount: Option<(crate::card::filter::valid::Cmp, i32)>, effects: bool },
    /// 触发、替代这一块补的（card/replacement/events.rs）
    Trx(Box<crate::card::trigger::params::TrxReplEvent>),
    /// 在事件进行中插一步的（card/replacement/midway.rs）
    Midway(Box<midway::MidwayEvent>),
}

/// 输掉游戏的原因（704.5a–c 等）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum LossReason {
    /// 生命为 0
    LifeZero,
    /// 从空牌库抓牌
    Milled,
    /// 毒性、指挥官伤害等
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum ReplAction {
    /// 原事件不发生，改为执行这条异能
    Instead(Ability),
    /// 原事件照常发生，另外（进场时）执行这条异能：横置进场、带指示物进场
    Updated(Ability),
    /// 防止（伤害）
    Prevent,
    /// 改数量：新数量＝这个数值（「改为两倍」，数值里用 ReplaceCount 取原数量）
    Modify(crate::card::Amount),
    /// 少掉这么多（「防止其中 1 点」）
    Reduce(crate::card::Amount),
    /// 防止护盾：一共防止这么多，跨几次伤害用完为止（「防止接下来的 X 点伤害」）
    Shield(crate::card::Amount),
    /// 改产别的法术力，或产几倍
    Mana { produce: Option<crate::card::ManaProduce>, times: u32 },
    /// 衍生物改为在这个替代效果的操控者操控下产生（「在对手操控下产生的衍生物改为在你操控下产生」）
    TokenToYou,
    /// 改产别的颜色／种类（见 [`ManaSwap`]）
    ManaSwap(Box<ManaSwap>),
    /// 伤害改为对另一个对象或牌手造成（`ReplaceEffect | VarName$ Affected`），之后执行 `then`
    Redirect { to: crate::card::Who, then: crate::card::Ability },
    /// 改完数量（Modify／Reduce）再执行这条异能（card/trx）
    Then(Box<ReplAction>, crate::card::Ability),
    /// 接下来若干点伤害改为对另一个对象或牌手造成（ReplaceSplitDamage，见 card/effects/flow_rare.rs）
    SplitRedirect(Box<crate::card::effects::flow_rare::SplitDamage>),
    /// 先执行这条异能（掷骰……），再按里面那种改数量（数值里读它存下的数）
    Before(crate::card::Ability, Box<ReplAction>),
    /// 「你可以……」：套用前在事件当下问这个替代效果的操控者（crate::suspend），不要就不套这一条
    Optional(Box<ReplAction>),
}

/// 「改为产……」（ReplaceMana 的 `ReplaceMana$`／`ReplaceColor$`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ManaSwap {
    /// 换成的法术力；`Chosen` 是这个替代效果的来源选过的颜色
    pub to: crate::card::ManaProduce,
    /// 连数量也换掉，只产一点（「产 {B}，而非其他种类与数量」）
    pub exact: bool,
    /// 只换有色的（无色的照旧）
    pub colored_only: bool,
    /// 只换这一种
    pub only: Option<crate::card::ManaProduce>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReplacementDef {
    pub event: ReplEvent,
    pub action: ReplAction,
    /// 来源在哪些区时起作用（默认战场）
    pub zones: Vec<Zone>,
    /// 起作用的条件（`IsPresent$`、`CheckSVar$`、`PlayerTurn$`……）
    pub condition: Option<crate::card::ability::Condition>,
    /// 伤害的防止效果（`PreventionEffect$`）：伤害不能被防止时不挡伤害，附带的事照做（615.12）
    pub prevention: bool,
}

impl ReplacementDef {
    pub fn compile(line: &str, svars: &BTreeMap<String, String>) -> Result<ReplacementDef, Unsupported> {
        let mut p = Params::parse(line)?;
        let event_name = p.take("Event").ok_or_else(|| Unsupported("替代缺 Event".into()))?;
        // 「你可以改为产生……」：改写成一般的产生衍生物／复制，好接上「不要就照原样产生」（card/trigger/params.rs 的 optional_token）
        let rewritten;
        let svars = if event_name == "CreateToken" && p.peek("Optional") == Some("True") {
            rewritten = crate::card::trigger::params::token_choice_svars(svars)?;
            &rewritten
        } else {
            svars
        };
        // 在事件进行中插一步的（奔流时、掷骰后、伤害移去指示物前）
        if let Some(def) = midway::compile(&event_name, &mut p, svars)? {
            return Ok(def);
        }
        // 触发、替代这一块补的替代事件（失去生命、输赢、翻面、磨牌……）
        if let Some(def) = crate::card::trigger::params::compile_replacement(&event_name, &mut p, svars)? {
            return Ok(def);
        }
        let valid = |p: &mut Params, key: &str| p.take(key).map(|v| ValidExpr::parse(&v)).transpose();
        let event = match event_name.as_str() {
            "Moved" => {
                // ValidLKI：按离场前的样子判断，我们判断时它还没动，同 ValidCard
                let v = match (valid(&mut p, "ValidCard")?, valid(&mut p, "ValidLKI")?) {
                    (Some(_), Some(_)) => return Err(Unsupported("替代 Moved 同时有 ValidCard 与 ValidLKI".into())),
                    (a, b) => a.or(b),
                };
                let destination = parse_zones_opt(p.take("Destination"))?;
                let mut origin = parse_zones_opt(p.take("Origin"))?;
                // 「生物／永久物将死去（进坟场）」没写来源区：说的是战场上的那个（规则 700.4、109.2），
                // 牌库被磨、手牌被弃的生物牌不算（Garruk, Veiled Butcher 曾把磨掉的生物牌放逐）。
                // 写成「Card……」的（Anafenza「不在战场上的生物牌」、Dryad Militant）照旧管各区
                if origin.is_none() && destination.as_ref().is_some_and(|d| d.contains(&Zone::Graveyard)) {
                    let on_battlefield_only = v.as_ref().is_some_and(|v| {
                        !v.alts.is_empty()
                            && v.alts.iter().all(|a| match &a.base {
                                Base::Permanent => true,
                                Base::Type(t) => !matches!(t, CardType::Instant | CardType::Sorcery | CardType::Kindred),
                                _ => false,
                            })
                    });
                    if on_battlefield_only {
                        origin = Some(vec![Zone::Battlefield]);
                    }
                }
                ReplEvent::Moved { origin, destination, valid: v }
            }
            "DamageDone" => {
                let combat = match p.take("IsCombat").as_deref() {
                    None => None,
                    Some("True") => Some(true),
                    Some("False") => Some(false),
                    Some(x) => return Err(Unsupported(format!("IsCombat {x}"))),
                };
                // 伤害来源写 `Spell`：是咒语（在堆叠上结算的牌），战场上的生物不算（Benevolent Unicorn 只减咒语的伤害）
                let source = p.take("ValidSource").map(|v| ValidExpr::parse(&spell_source_on_stack(&v))).transpose()?;
                ReplEvent::DamageDone { source, target: valid(&mut p, "ValidTarget")?, combat }
            }
            "Untap" => {
                let (own_step, step_player) = match p.take("ValidStepTurnToController").as_deref() {
                    None => (false, None),
                    // 效果对象里的「起动者」就是效果的操控者
                    Some("You") | Some("Player.Activator") => (true, None),
                    // 「那位（目标）牌手的下一个重置步骤」
                    Some(x @ "Player.IsRemembered") => (true, Some(ValidExpr::parse(x)?)),
                    Some(x) => return Err(Unsupported(format!("ValidStepTurnToController {x}"))),
                };
                ReplEvent::Untap { valid: valid(&mut p, "ValidCard")?, own_step, step_player }
            }
            "Counter" => {
                // `ValidCard$ Card.Self | ValidSA$ Spell`：这个咒语；`ValidSA$ Spell.Creature+YouCtrl`：一类咒语
                let card = valid(&mut p, "ValidCard")?;
                let sa = p.take("ValidSA");
                let v = match (card, sa.as_deref()) {
                    (Some(c), Some("Spell") | None) => Some(c),
                    (None, Some(s)) => Some(ValidExpr::parse(s)?),
                    (c, s) => return Err(Unsupported(format!("反击替代 {c:?} {s:?}"))),
                };
                ReplEvent::Counter { valid: v }
            }
            "Tap" => {
                let attacker = match p.take("Attacker").as_deref() {
                    None => None,
                    Some("True") => Some(true),
                    Some("False") => Some(false),
                    Some(x) => return Err(Unsupported(format!("替代 Tap 的 Attacker {x}"))),
                };
                ReplEvent::Tap { valid: valid(&mut p, "ValidCard")?, attacker }
            }
            "GameLoss" => {
                let reason = match p.take("ValidLoseReason").as_deref() {
                    None => None,
                    Some("LifeReachedZero") => Some(LossReason::LifeZero),
                    Some("Milled") => Some(LossReason::Milled),
                    Some(x) => return Err(Unsupported(format!("ValidLoseReason {x}"))),
                };
                ReplEvent::GameLoss { player: valid(&mut p, "ValidPlayer")?, reason }
            }
            "BeginPhase" => {
                let steps = match p.take("Phase").as_deref() {
                    Some("Untap") => vec![crate::state::Step::Untap],
                    Some("Upkeep") => vec![crate::state::Step::Upkeep],
                    Some("Draw") => vec![crate::state::Step::Draw],
                    x => return Err(Unsupported(format!("跳过的阶段 {x:?}"))),
                };
                ReplEvent::BeginPhase { steps, player: valid(&mut p, "ValidPlayer")? }
            }
            "BeginTurn" => ReplEvent::BeginTurn { player: valid(&mut p, "ValidPlayer")? },
            "Draw" => ReplEvent::Draw { player: valid(&mut p, "ValidPlayer")?, not_first_in_draw_step: p.flag("NotFirstCardInDrawStep") },
            "GainLife" => ReplEvent::GainLife { player: valid(&mut p, "ValidPlayer")? },
            "AddCounter" => ReplEvent::AddCounter {
                card: valid(&mut p, "ValidCard")?,
                kind: p.take("ValidCounterType").map(|k| crate::card::CounterKind::parse(&k)),
            },
            "CreateToken" => {
                p.take("EffectOnly");
                ReplEvent::CreateToken { token: valid(&mut p, "ValidToken")?, player: valid(&mut p, "ValidPlayer")? }
            }
            "ProduceMana" => {
                // 「你操控的咒语与异能」：起动者是你，效果加的也算
                let effects = p.peek("ValidSA") == Some("SpellAbility.YouCtrl");
                if effects {
                    p.take("ValidSA");
                    p.map_insert("ValidActivator", "You");
                }
                ReplEvent::ProduceMana {
                    card: valid(&mut p, "ValidCard")?,
                    activator: valid(&mut p, "ValidActivator")?,
                    amount: p.take("ManaAmount").map(|c| crate::card::filter::valid::Cmp::parse_with_number(&c).ok_or_else(|| Unsupported(format!("ManaAmount {c}")))).transpose()?,
                    effects,
                }
            }
            other => return Err(Unsupported(format!("替代 {other}"))),
        };
        let condition = crate::card::keyword::additions::take_trigger_condition(&mut p, svars)?;
        let prevention = matches!(event, ReplEvent::DamageDone { .. }) && p.peek("PreventionEffect") == Some("True");
        // 这些只影响提示
        for k in ["PreventionEffect", "AlwaysReplace", "DamageTarget"] {
            p.take(k);
        }
        // 触发、替代这一块：分层（多个替代的先后，我们按时间戳／受影响方选）、按受伤者／来源各执行一次（我们本来就逐笔替代）
        let (event, condition) = crate::card::trigger::params::take_repl_extras(&mut p, event, condition, svars)?;
        // 「不会发生」一类（不重置、不能被反击、不会输、跳过步骤）：没有替代成什么
        // 反击改成别的事（「改为放逐那个咒语」）不是「不会发生」
        let counter_instead = matches!(event, ReplEvent::Counter { .. }) && p.peek("ReplaceWith").is_some();
        // 「如果将开始这一步／这一回合，改为跳过并……」（`Layer$ Other`）
        let turn_instead = matches!(event, ReplEvent::BeginPhase { .. } | ReplEvent::BeginTurn { .. }) && p.peek("ReplaceWith").is_some() && p.peek("Layer") != Some("CantHappen");
        if turn_instead && p.peek("Layer") == Some("Other") {
            p.take("Layer");
        }
        let counter_instead = counter_instead || turn_instead;
        let cant_happen = matches!(event, ReplEvent::Untap { .. } | ReplEvent::Tap { .. } | ReplEvent::Counter { .. } | ReplEvent::GameLoss { .. } | ReplEvent::BeginPhase { .. }) && !counter_instead;
        if cant_happen {
            let layer = p.take("Layer");
            let skip = p.flag("Skip");
            if layer.as_deref() != Some("CantHappen") && !skip {
                return Err(Unsupported(format!("替代 {event_name} 改成别的事")));
            }
        }
        let action = if cant_happen || p.flag("Prevent") {
            ReplAction::Prevent
        } else {
            let name = p.take("ReplaceWith").ok_or_else(|| Unsupported("替代缺 ReplaceWith".into()))?;
            let body = svars.get(&name).ok_or_else(|| Unsupported(format!("找不到 {name}")))?;
            if let Some(action) = crate::card::keyword::additions::compile_replace_value(body, &event, svars)? {
                // 「你可以防止／转移……」：事件当下问（crate::suspend）
                let action = if matches!(event, ReplEvent::DamageDone { .. }) && p.peek("Optional") == Some("True") {
                    p.take("Optional");
                    match p.take("OptionalDecider").as_deref() {
                        None | Some("You") => {}
                        Some(x) => return Err(Unsupported(format!("OptionalDecider {x}"))),
                    }
                    ReplAction::Optional(Box::new(action))
                } else {
                    action
                };
                // 改操控者的替代属于控制权那一层（616.1 的先后我们按时间戳／受影响方选）
                if action == ReplAction::TokenToYou && p.peek("Layer") == Some("Control") {
                    p.take("Layer");
                }
                let zones = match p.take("ActiveZones") {
                    None => vec![Zone::Battlefield],
                    Some(z) => parse_zones_opt(Some(z))?.unwrap_or_default(),
                };
                p.finish(&format!("替代 {event_name}"))?;
                return Ok(ReplacementDef { event, action, zones, condition, prevention });
            }
            let optional_token = matches!(event, ReplEvent::CreateToken { .. }) && p.peek("Optional") == Some("True");
            if matches!(event, ReplEvent::ProduceMana { .. } | ReplEvent::AddCounter { .. } | ReplEvent::CreateToken { .. }) && !optional_token {
                return Err(Unsupported(format!("替代 {event_name} 改成别的事")));
            }
            let ab = ability::compile(body, svars)?;
            let updated = match p.take("ReplacementResult").as_deref() {
                None => matches!(&event, ReplEvent::Moved { destination: Some(d), .. } if d.contains(&Zone::Battlefield)) && body.contains("ETB$ True"),
                Some("Updated") => true,
                Some(r) => return Err(Unsupported(format!("ReplacementResult {r}"))),
            };
            // 进场时附带的选择（「进场时选一种颜色」）可以排到当前结算之后问；取代事件本身的不能停下来
            let etb = updated && matches!(&event, ReplEvent::Moved { destination: Some(d), .. } if d.contains(&Zone::Battlefield));
            if ab.modes.is_some() || !ab.slots.is_empty() || (ab.needs_decisions() && !etb && !optional_token && (updated || !crate::card::trigger::params::repl_may_defer(&event))) {
                return Err(Unsupported("替代效果里要做选择".into()));
            }
            let mut ask_first = false;
            // 「你可以改为……」的抓牌：问要不要替代，不要就照常抓（card/trx.rs）
            let ab = match (&event, p.peek("Optional")) {
                (ReplEvent::Draw { .. }, Some("True")) if !updated => {
                    p.take("Optional");
                    let who = match p.take("OptionalDecider").as_deref() {
                        None | Some("You") => crate::card::Who::Defined(crate::card::Defined::You),
                        Some(x) => return Err(Unsupported(format!("OptionalDecider {x}"))),
                    };
                    crate::card::trigger::params::optional_draw(ab, who)
                }
                (ReplEvent::CreateToken { .. }, Some("True")) if !updated => {
                    p.take("Optional");
                    // 复制效果那一层（616.1 的先后我们按时间戳／受影响方选）
                    if p.peek("Layer") == Some("Copy") {
                        p.take("Layer");
                    }
                    let who = match p.take("OptionalDecider").as_deref() {
                        None | Some("You") => crate::card::Who::Defined(crate::card::Defined::You),
                        Some(x) => return Err(Unsupported(format!("OptionalDecider {x}"))),
                    };
                    crate::card::trigger::params::optional_token(ab, who)
                }
                // 「你可以改为跳过……」：事件当下问（crate::replacement::turn_structure）
                (ReplEvent::BeginPhase { .. } | ReplEvent::BeginTurn { .. }, Some("True")) if !updated => {
                    p.take("Optional");
                    match p.take("OptionalDecider").as_deref() {
                        None | Some("You") => {}
                        Some(x) => return Err(Unsupported(format!("OptionalDecider {x}"))),
                    }
                    ask_first = true;
                    ab
                }
                (ReplEvent::Moved { destination, .. }, Some("True")) => {
                    p.take("Optional");
                    let who = match p.take("OptionalDecider").as_deref() {
                        None | Some("You") => crate::card::Who::Defined(crate::card::Defined::You),
                        Some(x) => return Err(Unsupported(format!("OptionalDecider {x}"))),
                    };
                    let dest = destination.as_ref().and_then(|d| d.first().copied()).unwrap_or(Zone::Graveyard);
                    crate::card::trigger::params::optional_move(ab, who, dest, updated)?
                }
                _ => ab,
            };
            if updated {
                ReplAction::Updated(ab)
            } else if ask_first {
                ReplAction::Optional(Box::new(ReplAction::Instead(ab)))
            } else {
                ReplAction::Instead(ab)
            }
        };
        let zones = match p.take("ActiveZones") {
            None => vec![Zone::Battlefield],
            Some(z) => parse_zones_opt(Some(z))?.unwrap_or_default(),
        };
        p.finish(&format!("替代 {event_name}"))?;
        Ok(ReplacementDef { event, action, zones, condition, prevention })
    }

    /// `K:ETBReplacement:Other:SVar名`：这张牌进场时执行那条异能（横置进场之类）。
    pub fn etb_self(svar: &str, svars: &BTreeMap<String, String>) -> Result<ReplacementDef, Unsupported> {
        let body = svars.get(svar).ok_or_else(|| Unsupported(format!("找不到 {svar}")))?;
        let ab = ability::compile(body, svars)?;
        // 选择类的（进场时选颜色、选牌手……）排到当前结算之后问，见 pipeline 的 entering
        if ab.modes.is_some() || !ab.slots.is_empty() {
            return Err(Unsupported("进场替代里要取目标".into()));
        }
        Ok(ReplacementDef {
            event: ReplEvent::Moved { origin: None, destination: Some(vec![Zone::Battlefield]), valid: Some(ValidExpr::self_only()) },
            action: ReplAction::Updated(ab),
            zones: vec![Zone::Stack, Zone::Hand, Zone::Graveyard, Zone::Exile, Zone::Library, Zone::Battlefield],
            condition: None,
            prevention: false,
        })
    }
}

/// 伤害替代的来源筛选里，`Spell`（Forge 的 isSpell）指咒语：换成「在堆叠上的牌」，不然会把战场上的生物也算进去。
fn spell_source_on_stack(v: &str) -> String {
    v.split(',')
        .map(|alt| match alt.strip_prefix("Spell") {
            Some("") => "Card.inZoneStack".to_string(),
            Some(rest) if rest.starts_with('.') => format!("Card.inZoneStack+{}", &rest[1..]),
            _ => alt.to_string(),
        })
        .collect::<Vec<_>>()
        .join(",")
}
