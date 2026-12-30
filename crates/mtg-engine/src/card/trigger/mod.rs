//! 触发式异能的定义（603）。`T:Mode$ … | Execute$ SVar名`。

pub mod combat_state;
pub mod modes;
pub mod params;


use std::collections::BTreeMap;

use serde::Serialize;

use crate::card::ability::{self, parse_zones_opt, Ability};
use crate::card::script::Params;
use crate::card::filter::valid::ValidExpr;
use crate::card::Unsupported;
use crate::state::{Step, Zone};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum TriggerMode {
    /// 换区：进场、死去、离场……
    ChangesZone { origin: Option<Vec<Zone>>, destination: Option<Vec<Zone>>, valid: Option<ValidExpr> },
    /// 某步骤开始时
    Phase { steps: Vec<Step>, player: Option<ValidExpr> },
    Attacks { valid: Option<ValidExpr> },
    AttackersDeclared { player: Option<ValidExpr> },
    Blocks { valid: Option<ValidExpr> },
    AttackerBlocked { valid: Option<ValidExpr> },
    /// `or_copy`：复制咒语也算（「施放或复制」，Magecraft）
    SpellCast { valid: Option<ValidExpr>, activator: Option<ValidExpr>, or_copy: bool },
    DamageDone { source: Option<ValidExpr>, target: Option<ValidExpr>, combat: Option<bool> },
    Drawn { valid: Option<ValidExpr> },
    LifeGained { player: Option<ValidExpr> },
    Discarded { valid: Option<ValidExpr> },
    // 关键字这一块补的（匹配在 keywords 模块）
    /// 一次（同时）造成的伤害：每个受伤的对象或牌手触发一次
    DamageDoneOnce { source: Option<ValidExpr>, target: Option<ValidExpr>, combat: Option<bool> },
    /// 一次（同时）造成的伤害：每个造成伤害的来源触发一次
    DamageDealtOnce { source: Option<ValidExpr>, target: Option<ValidExpr>, combat: Option<bool> },
    Taps { valid: Option<ValidExpr> },
    Untaps { valid: Option<ValidExpr> },
    /// 成为咒语或异能的目标；`spell_only`：只算咒语；`by`：那个咒语或异能的操控者
    /// `source`：让它成为目标的咒语或异能还要是这几种之一（`ValidSource$ Instant,Sorcery`、`Ability.YouCtrl`，card::slot）
    BecomesTarget { valid: Option<ValidExpr>, spell_only: bool, by: Option<ValidExpr>, source: Option<Vec<crate::card::slot::StackKind>> },
    /// 一批牌同时换区（「一张或数张……」）
    ChangesZoneAll { origin: Option<Vec<Zone>>, destination: Option<Vec<Zone>>, valid: Option<ValidExpr> },
    Sacrificed { valid: Option<ValidExpr>, player: Option<ValidExpr> },
    Cycled { valid: Option<ValidExpr>, player: Option<ValidExpr> },
    AttackerBlockedByCreature { attacker: Option<ValidExpr>, blocker: Option<ValidExpr> },
    AttackerUnblocked { valid: Option<ValidExpr> },
    TapsForMana { valid: Option<ValidExpr>, activator: Option<ValidExpr> },
    /// 放上指示物；`each`：每个指示物各触发一次
    CounterAdded { valid: Option<ValidExpr>, player: Option<ValidExpr>, kind: Option<crate::card::CounterKind>, each: bool },
    AbilityCast { valid: Option<ValidExpr>, activator: Option<ValidExpr> },
    LandPlayed { valid: Option<ValidExpr> },
    LifeLost { player: Option<ValidExpr> },
    /// 一批弃牌：每位弃牌的牌手触发一次
    DiscardedAll { player: Option<ValidExpr>, valid: Option<ValidExpr> },
    /// 牌的形态：翻成面朝上、转化、职业升级（见 faces 模块）
    Form(crate::card::faces::FormTrigger),
    /// 利用了一个生物（`valid` 是被牺牲的，`source` 是利用它的）
    Exploited { valid: Option<ValidExpr>, source: Option<ValidExpr> },
    /// 突变了
    Mutates { valid: Option<ValidExpr> },
    /// 效果长尾这一块补的（card/trigger/combat_state.rs）
    Tail(Box<crate::card::trigger::combat_state::TailTrigger>),
    /// 牌手、指挥官这一块：魔戒诱惑、主动权、地城（见 card::seat）
    Seat(crate::card::seat::SeatTrigger),
    /// 触发、替代这一块补的（card/trx.rs）
    Trx(Box<crate::card::trigger::params::TrxTrigger>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TriggerDef {
    pub mode: TriggerMode,
    /// 来源在哪些区时这条触发起作用（默认战场）
    pub zones: Vec<Zone>,
    pub ability: Ability,
    /// 「你可以」：放上堆叠前问
    pub optional: bool,
    /// 插入式条件、每回合次数（见 card::ext）
    pub ext: crate::card::keyword::additions::TriggerExt,
}

impl TriggerDef {
    /// 触发式法术力异能（605.1b）：因横置产法术力而触发、不用堆叠当场加法术力的那种（野性成长、遭弃纪念碑、春之心跳）。
    /// 它是真的触发式异能：「多触发一次」「不会触发」都管得到；别的 `Static$` 立即触发只是脚本记账。
    /// 结算（crate::triggers）和付费搜索的估算（crate::casting::pay_search）都凭这一处认。
    pub fn is_mana_trigger(&self) -> bool {
        self.ext.immediate && matches!(self.mode, TriggerMode::TapsForMana { .. })
    }

    pub fn compile(line: &str, svars: &BTreeMap<String, String>) -> Result<TriggerDef, Unsupported> {
        let mut p = Params::parse(line)?;
        crate::card::trigger::combat_state::prepare_trigger(&mut p)?;
        crate::card::trigger::params::rewrite_mode(&mut p)?;
        let mode_name = p.take("Mode").ok_or_else(|| Unsupported("触发缺 Mode".into()))?;
        crate::card::trigger::params::prepare(&mut p, &mode_name)?;
        let valid = |p: &mut Params, key: &str| p.take(key).map(|v| ValidExpr::parse(&v)).transpose();
        let mode = match mode_name.as_str() {
            // 长尾的触发模式与参数（状态触发、单独进攻……）
            name if crate::card::trigger::combat_state::trigger_wants(name, &p) => crate::card::trigger::combat_state::compile_trigger_mode(name, &mut p)?,
            name if crate::card::trigger::params::trigger_wants(name) => crate::card::trigger::params::compile_trigger_mode(name, &mut p)?,
            "ChangesZone" => TriggerMode::ChangesZone {
                origin: parse_zones_opt(p.take("Origin"))?,
                destination: parse_zones_opt(p.take("Destination"))?,
                valid: valid(&mut p, "ValidCard")?,
            },
            "Phase" => {
                // 「每回合第一个维持步骤开始时」（条件见 card/trigger/params.rs 的 FirstUpkeep）
                let phases = match p.take("Phase") {
                    Some(x) => x,
                    None if p.peek("FirstUpkeep") == Some("True") || p.peek("FirstUpkeepThisGame") == Some("True") => "Upkeep".into(),
                    None => return Err(Unsupported("Phase 触发缺 Phase".into())),
                };
                let steps = phases.split(',').map(|s| parse_phase(s.trim())).collect::<Result<Vec<_>, _>>()?;
                match crate::card::faces::werewolf_condition(&mut p) {
                    Some(untransform) => TriggerMode::Form(crate::card::faces::FormTrigger::Werewolf { steps, untransform }),
                    None => TriggerMode::Phase { steps, player: valid(&mut p, "ValidPlayer")? },
                }
            }
            "Attacks" => TriggerMode::Attacks { valid: valid(&mut p, "ValidCard")? },
            "AttackersDeclared" => TriggerMode::AttackersDeclared { player: valid(&mut p, "AttackingPlayer")? },
            "Blocks" => TriggerMode::Blocks { valid: valid(&mut p, "ValidCard")? },
            "AttackerBlocked" => TriggerMode::AttackerBlocked { valid: valid(&mut p, "ValidCard")? },
            "SpellCast" => TriggerMode::SpellCast { valid: valid(&mut p, "ValidCard")?, activator: valid(&mut p, "ValidActivatingPlayer")?, or_copy: false },
            "DamageDone" => {
                let combat = match p.take("CombatDamage").as_deref() {
                    None => None,
                    Some("True") => Some(true),
                    Some("False") => Some(false),
                    Some(x) => return Err(Unsupported(format!("CombatDamage {x}"))),
                };
                TriggerMode::DamageDone { source: valid(&mut p, "ValidSource")?, target: valid(&mut p, "ValidTarget")?, combat }
            }
            "Drawn" => TriggerMode::Drawn { valid: valid(&mut p, "ValidCard")? },
            "LifeGained" => TriggerMode::LifeGained { player: valid(&mut p, "ValidPlayer")? },
            "Discarded" => TriggerMode::Discarded { valid: valid(&mut p, "ValidCard")? },
            other => match crate::card::faces::compile_trigger(other, &mut p)? {
                Some(f) => TriggerMode::Form(f),
                None => match crate::card::keyword::additions::kw_trigger_mode(other, &mut p)? {
                    Some(m) => m,
                    None => match crate::card::seat::trigger_mode(other, &mut p)? {
                        Some(m) => m,
                        None => return Err(Unsupported(format!("触发 {other}"))),
                    },
                },
            },
        };
        // 「这张牌进坟场时」明写了在坟场触发、来路又含战场的：离场那次要回头看（603.10a），和没写一样推断
        if p.peek("TriggerZones") == Some("Graveyard")
            && matches!(&mode, TriggerMode::ChangesZone { origin, destination: Some(d), valid: Some(v), .. }
                if d.as_slice() == [Zone::Graveyard] && origin.as_ref().map_or(true, |o| o.contains(&Zone::Battlefield)) && crate::card::keyword::additions::valid_is_self(v))
        {
            p.take("TriggerZones");
        }
        let zones = match p.take("TriggerZones") {
            // 筛选是「这张牌自己」就按下面几条推断，附带条件的也算（`Card.Self+kicked`：茂生孽菌体增幅后的施放触发）
            // 「当你弃掉这张牌时」：弃掉之后它在坟场里触发
            None if matches!(mode, TriggerMode::Discarded { valid: Some(ref v) } if crate::card::keyword::additions::valid_is_self(v)) => vec![Zone::Graveyard],
            // 「当你循环这张牌时」：循环的费用把它弃进了坟场，在坟场里触发
            None if matches!(mode, TriggerMode::Cycled { valid: Some(ref v), .. } if crate::card::keyword::additions::valid_is_self(v)) => vec![Zone::Graveyard],
            // 「这张牌被放逐时」（Lupine Harbingers 记预示时的回合数）：放逐之后它在放逐区里触发
            None if matches!(&mode, TriggerMode::ChangesZone { destination: Some(d), valid: Some(v), .. } if d == &vec![Zone::Exile] && crate::card::keyword::additions::valid_is_self(v)) => vec![Zone::Exile],
            // 「这张牌从牌库／手里进坟场时」（梦生阿米巴、盖亚的祝福）、「从任何地方进坟场时」（伊莫库）、
            // 「从坟场回手时」：触发时它已在新区里，在那儿起作用；来路含战场的，离场那次照旧回头看（603.10a）
            None if matches!(&mode, TriggerMode::ChangesZone { destination: Some(d), valid: Some(v), .. } if matches!(d.as_slice(), [Zone::Graveyard] | [Zone::Hand]) && crate::card::keyword::additions::valid_is_self(v)) => {
                let TriggerMode::ChangesZone { origin, destination: Some(d), .. } = &mode else { unreachable!() };
                let mut z = vec![d[0]];
                if origin.as_ref().map_or(true, |o| o.contains(&Zone::Battlefield)) {
                    z.push(Zone::Battlefield);
                }
                z
            }
            // 「当你施放此咒语时」（伊莫库、乌拉莫克）：施放后它在堆叠上触发
            None if matches!(&mode, TriggerMode::SpellCast { valid: Some(v), .. } if crate::card::keyword::additions::valid_is_self(v)) => vec![Zone::Stack],
            None => vec![Zone::Battlefield],
            Some(z) => parse_zones_opt(Some(z))?.unwrap_or_default(),
        };
        // 「你可以」由别人决定时，结算时先问他（card::seat）
        let (optional, decider) = match p.take("OptionalDecider") {
            None => (false, None),
            Some(o) => match crate::card::seat::optional_decider(&o)? {
                None => (true, None),
                Some(w) => (false, Some(w)),
            },
        };
        let mut ext = crate::card::keyword::additions::TriggerExt::default();
        // 插入式「如果」（603.4）：触发时查，结算时（除非 NoResolvingCheck）再查一次
        ext.condition = crate::card::keyword::additions::take_trigger_condition(&mut p, svars)?;
        // 牌手这一块的附加条件（君主、主动权、被攻击的是谁……）
        if let Some(c) = crate::card::seat::trigger_condition(&mut p, &mode_name)? {
            ext.condition = Some(match ext.condition.take() {
                None => c,
                Some(o) => crate::card::ability::Condition::All(vec![o, c]),
            });
        }
        // 触发、替代这一块的通用参数（反抗、生命值、只触发一次……），见 card/trx.rs
        let (more, trx) = crate::card::trigger::params::take_extras(&mut p, &mode_name, svars)?;
        for c in more {
            ext.condition = Some(match ext.condition.take() {
                None => c,
                Some(o) => crate::card::ability::Condition::All(vec![o, c]),
            });
        }
        if !trx.is_empty() {
            ext.trx = Some(Box::new(trx));
        }
        // 条件写在触发事件里的（「每当你施放本回合的第二个咒语」）不是插入式「如果」，触发了就照样结算
        let in_event = mode_name != "Always" && p.peek("TriggerDescription").is_some_and(condition_in_event);
        let recheck = !p.flag("NoResolvingCheck") && !in_event;
        ext.immediate = p.flag("Static");
        if let Some(c) = p.take("ActivatorThisTurnCast") {
            ext.nth_spell = Some(crate::card::filter::valid::Cmp::parse_with_number(&c).ok_or_else(|| Unsupported(format!("ActivatorThisTurnCast {c}")))?);
        }
        if let Some(v) = p.take("TargetsValid") {
            ext.targets_valid = Some(ValidExpr::parse(&v)?);
        }
        if mode_name == "Drawn" {
            if let Some(n) = p.take("Number") {
                ext.draw_number = Some(n.parse().map_err(|_| Unsupported(format!("Number {n}")))?);
            }
        }
        ext.per_turn = match p.take("ActivationLimit") {
            None => None,
            Some(n) => Some(n.parse().map_err(|_| Unsupported(format!("ActivationLimit {n}")))?),
        };
        let exec = p.take("Execute").ok_or_else(|| Unsupported("触发缺 Execute".into()))?;
        let body = svars.get(&exec).ok_or_else(|| Unsupported(format!("找不到 {exec}")))?;
        // `AB$ … | Cost$ …`：结算时「你可以付……，如果付了就……」
        let mut bp = Params::parse(body)?;
        let pay = bp.take("Cost");
        let x_color = if pay.is_some() { bp.take("XColor") } else { None };
        // 「付任意多次」：单次费用与次数的记法（card::keyword::additions）
        let (pay, times) = match pay {
            Some(c) => {
                let (c, t) = crate::card::keyword::additions::take_times_cost(&c, &mut bp)?;
                (Some(c), t)
            }
            None => (None, None),
        };
        // 「你可以付 {X}」：X 是付的时候选的（`Count$xPaid`），`XMax$` 是上限
        let x_max = bp.take("XMax").map(|v| crate::card::ability::Amount::parse(&v, svars)).transpose()?;
        let mut ability = ability::compile_params(bp, svars)?;
        // 模式触发：放上堆叠时选模式（603.3c），见 crate::effects::extra
        if x_max.is_some() && pay.is_none() {
            return Err(Unsupported("XMax 没有费用".into()));
        }
        if let Some(c) = pay {
            let (mut cost, x) = crate::card::keyword::additions::cost_with_x(&c, svars)?;
            // 「X 只能用红色法术力付」
            if let Some(xc) = &x_color {
                cost.mana.x_colors = crate::card::effects::flow_rare::x_colors(xc)?;
            }
            if times.is_some() && (!cost.parts.is_empty() || cost.tap || cost.untap || x.is_some()) {
                return Err(Unsupported(format!("付任意多次的费用 {c}")));
            }
            // X 也可以在法术力以外的项里（「移去任意数量的 +1/+1 指示物」`SubCounter<X/P1P1>`）
            let chosen = crate::casting::variable_costs::announces_x(&cost) && svars.get("X").is_some_and(|v| v.trim() == "Count$xPaid");
            if x_max.is_some() && !chosen {
                return Err(Unsupported("XMax 但 X 不是付的时候选".into()));
            }
            let (x, choose_x) = if chosen { (None, Some(x_max)) } else { (x, None) };
            let gate = crate::card::keyword::additions::Gate { cost, payer: crate::card::Who::Defined(crate::card::Defined::You), x, kind: crate::card::keyword::additions::GateKind::IfPaid(None), times, choose_x };
            ability.nodes.insert(0, crate::card::ability::Node { effect: crate::card::Effect::Keyword(crate::card::keyword::additions::KwEffect::Gate(Box::new(gate))), condition: None, optional: false });
        }
        if let Some(w) = decider {
            crate::card::seat::ask_first(&mut ability, w);
        }
        // 「在某步骤里」只管触发那一刻：重置步骤的触发要到维持才结算，结算时再查步骤就永远不成立（千年历）
        if let (Some(c), true) = (ext.condition.as_ref().and_then(without_steps), recheck) {
            let c = &c;
            let mode_nodes = ability.modes.iter_mut().flat_map(|m| m.choices.iter_mut().flat_map(|a| a.nodes.iter_mut()));
            let base: Vec<&mut crate::card::ability::Node> = ability.nodes.iter_mut().collect();
            for n in base.into_iter().chain(mode_nodes) {
                n.condition = Some(match n.condition.take() {
                    None => c.clone(),
                    Some(own) => crate::card::ability::Condition::All(vec![c.clone(), own]),
                });
            }
        }
        // 「你可以付……，若你如此作，重置此牌」（魔法力库）：触发照常进堆叠（可以响应着先把它横置、拿它的法术力来付），
        // 结算时它还竖着就没有可重置的，不问、不付（只管结算，不碰触发；脚本自己写了条件的照脚本）
        if ext.condition.is_none() && pays_to_untap_self(body) {
            let mut tapped = Params::parse("IsPresent$ Card.tapped+Self")?;
            if let Some(c) = crate::card::keyword::additions::take_trigger_condition(&mut tapped, svars)? {
                for n in ability.nodes.iter_mut() {
                    n.condition = Some(match n.condition.take() {
                        None => c.clone(),
                        Some(own) => crate::card::ability::Condition::All(vec![c.clone(), own]),
                    });
                }
            }
        }
        // 立即生效的触发要问人的排到手头的事做完马上问（crate::triggers）；不上堆叠就没有目标与模式可选
        if ext.immediate && (!ability.slots.is_empty() || ability.modes.is_some()) {
            return Err(Unsupported("立即生效的触发要做选择".into()));
        }
        p.finish(&format!("触发 {mode_name}"))?;
        Ok(TriggerDef { mode, zones, ability, optional, ext })
    }
}

/// 触发的执行体是「付费，重置自己」（`AB$ Untap | Cost$ … | Defined$ Self`，Defined 缺省也是自己）
/// 结算时要再查的条件：去掉「在这些步骤里」（Phase$ 只是触发时机，不是插入式「如果」）。
fn without_steps(c: &ability::Condition) -> Option<ability::Condition> {
    use crate::card::trigger::params::TrxCond;
    match c {
        ability::Condition::Trx(t) if matches!(**t, TrxCond::Steps(_)) => None,
        ability::Condition::All(cs) => {
            let mut left: Vec<ability::Condition> = cs.iter().filter_map(without_steps).collect();
            match left.len() {
                0 => None,
                1 => left.pop(),
                _ => Some(ability::Condition::All(left)),
            }
        }
        other => Some(other.clone()),
    }
}

fn pays_to_untap_self(body: &str) -> bool {
    Params::parse(body).is_ok_and(|b| b.peek("AB") == Some("Untap") && b.peek("Cost").is_some() && matches!(b.peek("Defined"), None | Some("Self")))
}

fn parse_phase(s: &str) -> Result<Step, Unsupported> {
    Ok(match s {
        "Upkeep" => Step::Upkeep,
        "Draw" => Step::Draw,
        "Main1" => Step::Main1,
        "BeginCombat" => Step::BeginCombat,
        "Main2" => Step::Main2,
        "End of Turn" => Step::End,
        "EndCombat" => Step::EndCombat,
        other => return crate::card::trigger::params::step_of(other).ok_or_else(|| Unsupported(format!("阶段 {other}"))),
    })
}

/// 牌面把条件写在触发事件里，还是插入式「如果」（603.4）。脚本里两种都写成 `CheckSVar$`／`IsPresent$`，只能看牌文：
/// 「每当你施放本回合的第二个咒语」「每当此生物和至少两个其他生物攻击」里的条件属于事件，触发后局面变了也照样结算；
/// 「……，如果……，」和写在效果里的「如果」「除非」结算时还要查。有人响应着又施放一个咒语，
/// 「第二个咒语」变成第三个，席科与娜尔施这些触发就静默落空。
/// 「每回合只能如此作一次」也留着查：同时触发的几条，前一条做过了后面的就不能再做。
fn condition_in_event(desc: &str) -> bool {
    // 「乱舞 — 每当……」：去掉前面的能力词
    let starts = |s: &str| ["When ", "Whenever ", "At "].iter().any(|w| s.starts_with(w));
    let text = match [" — ", " -- "].iter().find_map(|d| desc.split_once(d)) {
        Some((_, rest)) if !starts(desc) => rest,
        _ => desc,
    };
    if !starts(text) || text.contains("Do this only once") {
        return false;
    }
    let sentence = text.split(". ").next().unwrap_or(text);
    let worded = |s: &str, w: &str| s.split(|c: char| !c.is_ascii_alphabetic()).any(|x| x == w);
    if !worded(sentence, "if") && !worded(sentence, "unless") {
        return true;
    }
    // 效果里另有「如果」，但脚本查的是「第几个咒语」：那是事件（席科与娜尔施）
    let event = text.split(", ").next().unwrap_or(text);
    event.contains(" cast your ") && ["first", "second", "third", "fourth"].iter().any(|n| worded(event, n))
}

#[cfg(test)]
mod event_condition_tests {
    use super::condition_in_event as f;

    #[test]
    fn tells_event_from_intervening_if() {
        assert!(f("Flurry — Whenever you cast your second spell each turn, copy that spell if it targets a permanent or player. If you don't, draw a card."));
        assert!(f("Battalion — Whenever this creature and at least two other creatures attack, this creature gains lifelink until end of turn."));
        assert!(f("When Glorious Purpose gets its sixth plan counter, sacrifice it. If you do, exile the top four cards of your library."));
        assert!(!f("At the beginning of your upkeep, if you control an artifact, draw a card."));
        assert!(!f("At the beginning of your upkeep, sacrifice a creature if you don't control an Ogre."));
        assert!(!f("Raid — When this creature enters, you lose 4 life unless you attacked this turn."));
        assert!(!f("To solve — You have no cards in hand. (If unsolved, solve at the beginning of your end step.)"));
        assert!(!f("Whenever a permanent you control transforms, you may draw a card. Do this only once each turn."));
    }
}
