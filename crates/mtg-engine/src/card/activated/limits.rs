//! 起动式异能的起动限制（602.5b）：只能在某些步骤、只有条件成立时、只在第一次战斗、每回合／每盘几次。
//! 编译成异能末尾的一个「限制」节点（结算时什么也不做），起动前由 crate::effects::extra 查。

use std::collections::BTreeMap;

use serde::Serialize;

use crate::card::ability::{Ability, Amount, Condition, Node};
use crate::card::script::Params;
use crate::card::effects::misc::{tail, TailEffect};
use crate::card::Unsupported;
use crate::state::Step;

fn bad(s: impl Into<String>) -> Unsupported {
    Unsupported(s.into())
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ActRestrict {
    /// 只能在这些步骤起动
    pub steps: Option<Vec<Step>>,
    pub condition: Option<Condition>,
    /// 只能在本回合第一个战斗阶段（或还没有战斗时）起动
    pub first_combat: bool,
    /// 每回合最多几次（1 次的由 `Activated::once_per_turn` 管）
    pub per_turn: Option<Amount>,
    /// 每盘最多几次
    pub per_game: Option<u32>,
    /// 强化（Power-up）：本回合刚进场时费用减去它的法术力费用
    pub power_up: bool,
    /// 竭力（Exhaust，702.177）：脚本写明的才算，别的「整盘只能起动一次」不算
    pub exhaust: bool,
    /// 谁能起动（`Activator$`，见 card/effects/flow_rare.rs）；None＝操控者
    pub activator: Option<ActivatorRule>,
    /// 宣告的 X 不能超过这个数（`XMax$`；咒语与起动式异能同一处，见 crate::casting::announce）
    pub x_max: Option<Amount>,
    /// X 不由施放者选，等于这个数（按宣告的别的值算，card/cost/announce.rs）
    pub x_is: Option<Amount>,
    /// 施放／起动时要宣告的值，按顺序对应 `Choices::announced`
    pub announce: Vec<crate::card::cost::announce::AnnounceKind>,
    /// 宣告的那个数是什么（脚本 `AnnounceTitle$` 的原话，如「how many white cards to exile」）；只给界面写问句用，规则不读
    pub announce_title: Option<String>,
    /// 只在有指挥官的对局里能起动（`ActivationGameTypes$ Commander,Brawl,…`）
    pub commander_game: bool,
    /// 夸耀（702.142；每回合一次由 `Activated::once_per_turn` 管）
    pub boast: bool,
}

fn step_of(s: &str) -> Result<Step, Unsupported> {
    Ok(match s.trim() {
        "Untap" => Step::Untap,
        "Upkeep" => Step::Upkeep,
        "Draw" => Step::Draw,
        "Main1" => Step::Main1,
        "BeginCombat" => Step::BeginCombat,
        "Declare Attackers" => Step::DeclareAttackers,
        "Declare Blockers" => Step::DeclareBlockers,
        "First Strike Damage" => Step::FirstStrikeDamage,
        "Combat Damage" => Step::CombatDamage,
        "EndCombat" => Step::EndCombat,
        "Main2" => Step::Main2,
        "End of Turn" => Step::End,
        "Cleanup" => Step::Cleanup,
        o => return Err(bad(format!("阶段 {o}"))),
    })
}

/// `Upkeep->BeginCombat`、`Main1,Main2`：展开成步骤表。
pub fn parse_steps(s: &str) -> Result<Vec<Step>, Unsupported> {
    let mut out = Vec::new();
    for part in s.split(',') {
        match part.split_once("->") {
            Some((a, b)) => {
                let (a, b) = (step_of(a)?, step_of(b)?);
                let mut cur = Some(a);
                while let Some(st) = cur {
                    out.push(st);
                    if st == b {
                        break;
                    }
                    cur = st.next();
                }
            }
            None => out.push(step_of(part)?),
        }
    }
    // 有战斗伤害就也有先攻伤害步骤
    if out.contains(&Step::CombatDamage) && !out.contains(&Step::FirstStrikeDamage) && out.contains(&Step::DeclareBlockers) {
        out.push(Step::FirstStrikeDamage);
    }
    Ok(out)
}

/// 起动式异能行上的限制参数。`ActivationLimit$ 1` 仍由原来的次数管，这里只拿其他次数。
pub fn take_restrictions(p: &mut Params, svars: &BTreeMap<String, String>) -> Result<Option<ActRestrict>, Unsupported> {
    let mut r = ActRestrict::default();
    if let Some(s) = p.take("ActivationPhases") {
        r.steps = Some(parse_steps(&s)?);
    }
    r.first_combat = p.flag("ActivationFirstCombat");
    r.boast = p.flag("IsBoast");
    if let Some(a) = p.take("Activator") {
        r.activator = Some(ActivatorRule::parse(&a)?);
    }
    let mut conds = Vec::new();
    if let Some(a) = p.take("Activation") {
        conds.push(crate::card::ability::named_condition(&a)?);
    }
    if let Some(c) = crate::card::keyword::additions::take_trigger_condition(p, svars)? {
        conds.push(c);
    }
    r.condition = match conds.len() {
        0 => None,
        1 => conds.pop(),
        _ => Some(Condition::All(conds)),
    };
    if matches!(p.peek("ActivationLimit"), Some(v) if v != "1") {
        r.per_turn = Some(Amount::parse(&p.take("ActivationLimit").unwrap_or_default(), svars)?);
    }
    // 只在某些赛制里能起动：认得的都是有指挥官的赛制
    if let Some(v) = p.take("ActivationGameTypes") {
        if !v.split(',').all(|t| matches!(t.trim(), "Commander" | "Brawl" | "TinyLeaders" | "Oathbreaker")) {
            return Err(bad(format!("ActivationGameTypes {v}")));
        }
        r.commander_game = true;
    }
    if let Some(n) = p.take("GameActivationLimit") {
        r.per_game = Some(n.parse().map_err(|_| bad(format!("GameActivationLimit {n}")))?);
    }
    // 竭力（Exhaust，702.177）、强化（Power-up）：每个只能起动一次
    if p.flag("Exhaust") {
        r.per_game = Some(1);
        r.exhaust = true;
    }
    if p.flag("PowerUp") {
        r.per_game = Some(1);
        r.power_up = true;
    }
    Ok((r != ActRestrict::default()).then_some(r))
}

/// 把限制接到异能末尾。
pub fn attach(mut ab: Ability, r: Option<ActRestrict>) -> Ability {
    if let Some(r) = r {
        ab.nodes.push(Node { effect: tail(TailEffect::Restrict(Box::new(r))), condition: None, optional: false });
    }
    ab
}

/// 异能上的起动限制（没有返回 None）。
pub fn restriction_of(ab: &Ability) -> Option<&ActRestrict> {
    ab.nodes.iter().find_map(|n| match &n.effect {
        crate::card::Effect::Tail(t) => match t.as_ref() {
            TailEffect::Restrict(r) => Some(r.as_ref()),
            _ => None,
        },
        _ => None,
    })
}

/// 谁可以起动（`Activator$`）；规则层在 crate::casting::activator。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum ActivatorRule {
    AnyPlayer,
    Opponent,
    Owner,
    EnchantedController,
    /// 操控者，但只在别人的回合
    YouNotActive,
    /// 来源记住的牌手（`Player.IsRemembered`，效果对象上「那位牌手可以付费……」）；`or_controller`：或者操控者
    Remembered { or_controller: bool },
    /// 来源记住的牌的拥有者
    RememberedOwner,
    /// 结算时定下的那位牌手（`TransferActivator$`：「只有你可以起动这个异能」，你＝赋予它的咒语的操控者）
    Player(crate::ids::PlayerId),
    /// 符合这个牌手条件的（Damping Engine：「那位牌手可以牺牲……」，只有受影响的牌手能付）
    Matching(crate::card::ValidExpr),
}

/// 换成只有这位牌手能起动（已有限制的改那一条，没有的接一条）。
pub fn only_activator(mut ab: Ability, p: crate::ids::PlayerId) -> Ability {
    for n in &mut ab.nodes {
        if let crate::card::Effect::Tail(t) = &mut n.effect {
            if let TailEffect::Restrict(r) = t.as_mut() {
                r.activator = Some(ActivatorRule::Player(p));
                return ab;
            }
        }
    }
    attach(ab, Some(ActRestrict { activator: Some(ActivatorRule::Player(p)), ..ActRestrict::default() }))
}

impl ActivatorRule {
    pub fn parse(s: &str) -> Result<ActivatorRule, Unsupported> {
        Ok(match s.trim() {
            "Player" => ActivatorRule::AnyPlayer,
            "Player.Opponent" | "Opponent" => ActivatorRule::Opponent,
            "Player.Owner" => ActivatorRule::Owner,
            "Player.EnchantedController" => ActivatorRule::EnchantedController,
            "You.NonActive" => ActivatorRule::YouNotActive,
            "Player.IsRemembered" => ActivatorRule::Remembered { or_controller: false },
            "Player.IsRememberedOrController" => ActivatorRule::Remembered { or_controller: true },
            "RememberedOwner" => ActivatorRule::RememberedOwner,
            o => return Err(Unsupported(format!("起动者 {o}"))),
        })
    }
}

