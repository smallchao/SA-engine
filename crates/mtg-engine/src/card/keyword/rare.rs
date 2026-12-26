//! 关键字长尾在编译层的写法：`K:` 行里不在 keyword.rs 主表上的那些关键字。
//! 规则层的做法在 crate::keywords 下各文件；这里只负责认出来、把参数读成带类型的值。

use std::collections::BTreeMap;

use serde::Serialize;

use crate::card::ability::{Ability, Condition, Effect, Node};
use crate::card::cost::Cost;
use crate::card::keyword::additions::KwEffect;
use crate::card::keyword::{CombatUnless, Keyword};
use crate::card::replacement::{ReplAction, ReplEvent, ReplacementDef};
use crate::card::script::{Params, RawCard};
use crate::card::statics::StaticAbility;
use crate::card::trigger::TriggerDef;
use crate::state::Zone;
use crate::card::filter::valid::ValidExpr;
use crate::card::Unsupported;

/// 「不赌牌就在开局前从套牌里拿掉」：我们从不赌牌（模拟器没有赌注区），这种牌开局前就拿出套牌（Game::start），
/// 它的异能永远用不上，编译时整条略过。
pub(crate) const ANTE_ONLY: &str = "Remove CARDNAME from your deck before playing if you're not playing for ante.";

/// 只影响组牌（或对局外）的关键字：对局里什么也不做。
/// 行侣（702.139）由 crate::card::seat 先认领（条件记在 SeatDef::companion，开局见 crate::keywords::companion），走不到这里。
fn deck_only(k: &str) -> bool {
    let head = k.split(':').next().unwrap_or("").trim();
    matches!(
        head,
        "A deck can have any number of cards named CARDNAME." | "DeckLimit" | "Remove CARDNAME from your deck before playing if you're not playing for ante." | "Your minimum deck size is reduced by five." | "Your deck can't have basic land cards." | "Companion"
    )
}

/// 只是说明文字的 `K:` 行：规则由同一张牌上别的触发写出来了（比·奥·比：忠诚指示物数随比泊数变，两条触发管）。
fn text_only(k: &str) -> bool {
    matches!(k.trim(), "The number of loyalty counters on CARDNAME is equal to the number of Beebles you control.")
}

/// `K:` 行在主表之外的关键字。不认识返回 None，由调用处报不支持。
pub(crate) fn parse(name: &str, rest: &[&str]) -> Result<Option<Keyword>, Unsupported> {
    let bad = || Unsupported(format!("关键字 {name}"));
    Ok(Some(match (name, rest) {
        ("Protection from everything", []) => Keyword::ProtectionFrom(ValidExpr::parse("Card")?, None),
        ("Protection from each color", []) => Keyword::ProtectionFrom(ValidExpr::parse("Card.White,Card.Blue,Card.Black,Card.Red,Card.Green")?, None),
        ("Prevent all damage that would be dealt to CARDNAME.", []) => Keyword::PreventDamageTo { combat_only: false, also_by: false },
        ("Prevent all combat damage that would be dealt to CARDNAME.", []) => Keyword::PreventDamageTo { combat_only: true, also_by: false },
        ("Prevent all combat damage that would be dealt to and dealt by CARDNAME.", []) => Keyword::PreventDamageTo { combat_only: true, also_by: true },
        ("Prevent all damage that would be dealt to and dealt by CARDNAME.", []) | ("Prevent all damage that would be dealt to and dealt by CARDNAME", []) => Keyword::PreventDamageTo { combat_only: false, also_by: true },
        ("CARDNAME can't attack or block.", []) => Keyword::CantAttackOrBlock,
        ("CARDNAME can't attack or block alone.", []) => Keyword::CantAttackAlone { block: true },
        ("CARDNAME can't attack alone.", []) => Keyword::CantAttackAlone { block: false },
        ("CARDNAME can't block alone.", []) => Keyword::CantBlockAlone,
        ("CARDNAME can only attack alone.", []) => Keyword::AttackOnlyAlone,
        ("CARDNAME must be blocked if able.", []) | ("MustBeBlockedBy Creature", []) => Keyword::MustBeBlocked,
        ("All creatures able to block CARDNAME do so.", []) => Keyword::AllMustBlock(None),
        // `MustBeBlockedBy Creature.Dalek`：能的话必须被一个符合的生物阻挡
        (n, []) if n.starts_with("MustBeBlockedBy ") => Keyword::MustBeBlockedBy(ValidExpr::parse(&n["MustBeBlockedBy ".len()..])?),
        // 第二段是说明文字
        ("MustBeBlockedByAll", [v, ..]) => Keyword::AllMustBlock(Some(ValidExpr::parse(v)?)),
        ("CARDNAME must be blocked by exactly one creature if able.", []) => Keyword::BlockedByExactlyOne,
        ("CARDNAME must be blocked by two or more creatures if able.", []) => Keyword::BlockedByTwoOrMore,
        // `Landwalk:Land.Legendary:说明`：地行的对象写成筛选
        ("Landwalk", [v, _desc]) => Keyword::LandwalkValid(ValidExpr::parse(v)?),
        ("Landwalk", [v]) if !v.starts_with("Chosen") => Keyword::LandwalkValid(ValidExpr::parse(v)?),
        ("Prevent all damage that would be dealt by CARDNAME.", []) => Keyword::PreventDamageBy { combat_only: false },
        ("Prevent all combat damage that would be dealt by CARDNAME.", []) => Keyword::PreventDamageBy { combat_only: true },
        ("CARDNAME can't attack.", []) => Keyword::CantAttackKw,
        ("Vanishing", []) => Keyword::Vanishing(0),
        ("Storm", []) => Keyword::Storm,
        ("Gravestorm", []) => Keyword::Gravestorm,
        ("Replicate", [c]) => Keyword::Replicate(Cost::parse(c)?),
        ("Multikicker", [c]) => Keyword::Multikicker(Cost::parse(c)?),
        ("PayTimes", [c]) => Keyword::PayTimes(Cost::parse(c)?),
        ("Squad", [c]) => Keyword::Squad(Cost::parse(c)?),
        ("Offspring", [c]) => Keyword::Offspring(Cost::parse(c)?),
        ("Bargain", []) => Keyword::Bargain,
        ("Casualty", [n]) => Keyword::Casualty(n.trim().parse().map_err(|_| bad())?),
        // `Casualty:X:NonLegendary$ True | SetLoyalty$ Casualty:说明`
        ("Casualty", ["X", params, _desc]) if params.replace(' ', "") == "NonLegendary$True|SetLoyalty$Casualty" => Keyword::CasualtyX,
        ("Conspire", []) => Keyword::Conspire,
        ("Teamwork", [n]) => Keyword::Teamwork(n.trim().parse().map_err(|_| bad())?),
        ("Entwine", [c]) => Keyword::Entwine(Cost::parse(c)?),
        ("Escalate", [c]) => Keyword::Escalate(Cost::parse(c)?),
        ("Strive", [c]) => Keyword::Strive(Cost::parse(c)?),
        ("Overload", [c]) => Keyword::Overload(Cost::parse(c)?),
        // `Splice:Arcane:1 U`、`Splice:Instant,Sorcery:2 U`
        ("Splice", [onto, c]) => Keyword::Splice(ValidExpr::parse(&onto.split(',').map(|t| format!("Card.{t}")).collect::<Vec<_>>().join(","))?, Cost::parse(c)?),
        ("Demonstrate", []) => Keyword::Demonstrate,
        ("Ascend", []) => Keyword::Ascend,
        ("Storied", []) => Keyword::Storied,
        ("Mutate", [c]) => Keyword::Mutate(Cost::parse(c)?),
        ("Phasing", []) => Keyword::Phasing,
        ("Banding", []) => Keyword::Banding,
        // 结缘：卡面的在 take_triggered 里认；这里是「失去结缘」这类要按名字认的
        ("Soulbond", []) => Keyword::Soulbond,
        // `Bands with other:Creature.namedWolves of the Hunt:说明`
        ("Bands with other", [v, ..]) => Keyword::BandsWithOther(ValidExpr::parse(v)?),
        ("Decayed", []) => Keyword::Decayed,
        ("Assist", []) => Keyword::Assist,
        ("Suspend", ["X", c]) => Keyword::SuspendX(Cost::parse(c)?),
        ("Transfigure", [c]) => Keyword::Transfigure(Cost::parse(c)?),
        // 给牌手的（crate::casting::variable_costs）
        ("OnlyUntapChosen", [list]) => Keyword::OnlyUntapChosen(list.split(',').map(|t| crate::card::TypeLine::parse(t.trim()).types.first().copied().ok_or_else(bad)).collect::<Result<Vec<_>, _>>()?),
        ("UntapAdjust", [v, n]) => Keyword::UntapLimit(ValidExpr::parse(v)?, n.trim().parse().map_err(|_| bad())?),
        ("CantSearchLibrary", []) => Keyword::CantSearchLibrary,
        ("Piracy", []) => Keyword::Piracy,
        ("PayLifeInsteadOf", [c]) => Keyword::PayLifeFor(crate::mana::Color::from_symbol(c.trim()).ok_or_else(bad)?),
        // 卡面 `K:Crew:n` 由 faces 认；这里是持续效果给的
        ("Crew", [n]) => Keyword::Crew(n.trim().parse().map_err(|_| bad())?),
        // 效果给的（`KW$ Melee`、`Firebending:2`）
        ("Melee", []) => Keyword::Melee,
        ("Exploit", []) => Keyword::Exploit,
        ("Provoke", []) => Keyword::Provoke,
        ("Firebending", [n, ..]) => Keyword::Firebending(crate::card::Amount::Fixed(n.trim().parse().map_err(|_| bad())?)),
        ("CARDNAME can't attack unless a black or green creature also attacks.", []) => Keyword::CombatUnless(CombatUnless::AttackWith(ValidExpr::parse("Creature.Black,Creature.Green")?)),
        ("CARDNAME can't attack unless a creature with greater power also attacks.", []) => Keyword::CombatUnless(CombatUnless::AttackGreaterPower),
        ("CARDNAME can't attack unless at least two other creatures attack.", []) => Keyword::CombatUnless(CombatUnless::AttackTwoOthers),
        ("CARDNAME can't block unless a creature with greater power also blocks.", []) => Keyword::CombatUnless(CombatUnless::BlockGreaterPower),
        ("CARDNAME can't block unless at least two other creatures block.", []) => Keyword::CombatUnless(CombatUnless::BlockTwoOthers),
        ("Dredge", [n]) => Keyword::Dredge(n.trim().parse().map_err(|_| bad())?),
        ("Cipher", []) => Keyword::Cipher,
        ("Epic", []) => Keyword::Epic,
        ("Ripple", [n]) => Keyword::Ripple(n.trim().parse().map_err(|_| bad())?),
        ("Paradigm", []) => Keyword::Paradigm,
        ("Trample", ["Planeswalker"]) => Keyword::TramplePlaneswalker,
        ("Bloodthirst", ["X"]) => Keyword::BloodthirstX,
        ("Fortify", [c]) => Keyword::Fortify(Cost::parse(c)?),
        // 第三段是说明文字
        ("TypeCycling", [v, c, _desc]) => Keyword::TypeCycling(ValidExpr::parse(if *v == "Basic" { "Land.Basic" } else { v })?, Cost::parse(c)?),
        // `Equip:费用:::ActivationLimit$ 1:说明`、`Equip:费用:::AlternateCost$ 费用`
        ("Equip", [c, "", "", extra, ..]) => {
            let mut cost = Cost::parse(c)?;
            let (once, alt) = match extra.split_once('$').map(|(k, v)| (k.trim(), v.trim())) {
                Some(("ActivationLimit", "1")) => (true, None),
                // 装备 {X}，X 是它的法术力值
                Some(("XAlternative", "Number$ConvertedManaCost")) if cost.mana.x == 1 && cost.mana.mana_value() == 0 && cost.parts.is_empty() => {
                    cost = Cost { parts: vec![crate::card::CostPart::More(crate::card::cost::parts::MorePart::CardManaValue)], ..cost.clone() };
                    cost.mana.x = 0;
                    (false, None)
                }
                Some(("AlternateCost", v)) => (false, Some(Cost::parse(v)?)),
                // 「这个异能少付 {N}」（按 SVar 算，起动时取值，见 card/cost/parts.rs）
                Some(("ReduceCost", v)) => {
                    cost.parts.push(crate::card::cost::parts::reduce_generic(v)?);
                    (false, None)
                }
                _ => return Err(bad()),
            };
            Keyword::EquipExt { cost, once, alt }
        }
        // `Equip:费用::ActivationLimit$ 1:说明`
        ("Equip", [c, "", "ActivationLimit$ 1", ..]) => Keyword::EquipExt { cost: Cost::parse(c)?, once: true, alt: None },
        // 后两段是说明文字
        ("Craft", [c, ..]) => Keyword::Craft(Cost::parse(c)?),
        ("Embalm", [c]) => Keyword::Embalm(Cost::parse(c)?),
        ("Eternalize", [c]) => Keyword::Eternalize(Cost::parse(c)?),
        ("Scavenge", [c]) => Keyword::Scavenge(Cost::parse(c)?),
        ("Transmute", [c]) => Keyword::Transmute(Cost::parse(c)?),
        ("Encore", [c]) => Keyword::Encore(Cost::parse(c)?),
        ("Reinforce", [n, c]) => Keyword::Reinforce(if *n == "X" { crate::card::Amount::X } else { crate::card::Amount::Fixed(n.trim().parse().map_err(|_| bad())?) }, Cost::parse(c)?),
        ("Outlast", [c]) => Keyword::Outlast(Cost::parse(c)?),
        ("Level up", [c]) => Keyword::LevelUp(Cost::parse(c)?),
        ("Saddle", [n]) => Keyword::Saddle(n.trim().parse().map_err(|_| bad())?),
        ("Warp", [c]) => Keyword::Warp(Cost::parse(c)?),
        ("Mayhem", []) => Keyword::Mayhem(None),
        ("Mayhem", [c]) => Keyword::Mayhem(Some(Cost::parse(c)?)),
        ("Harmonize", [c]) => Keyword::Harmonize(Cost::parse(c)?),
        ("Beam me up", [c]) => Keyword::BeamMeUp(Cost::parse(c)?),
        ("Beam me up", []) => Keyword::BeamMeUp(Cost::default()),
        // `Emerge:费用:Artifact`：从神器涌现，牺牲的是神器
        ("Emerge", [c, "Artifact"]) => {
            let mut cost = Cost::parse(c)?;
            cost.parts.extend(Cost::parse("Sac<1/Artifact>")?.parts);
            Keyword::Emerge(cost)
        }
        // 吸收 n（702.64）：防止来源将对它造成的伤害中的 n 点
        ("Absorb", [n]) => Keyword::Absorb(n.trim().parse().map_err(|_| bad())?),
        // 效果给的，费用就是它的法术力费用
        ("Harmonize", []) => Keyword::Harmonize(Cost::parse("CardManaCost")?),
        // 效果给的预示：费用是它的法术力费用减 {2}（梦境吞噬者）
        ("Foretell", []) => Keyword::Foretell(card_cost_less(2)),
        // `Miracle:ManaCost:4`：奇迹费用是它的法术力费用减 {4}
        ("Miracle", ["ManaCost", n]) => Keyword::Miracle(card_cost_less(n.trim().parse().map_err(|_| bad())?)),
        // `Encore:X:XAlternative$ Number$ConvertedManaCost`：再演 {X}，X 是它的法术力值
        ("Encore", ["X", "XAlternative$ Number$ConvertedManaCost"]) => Keyword::Encore(Cost { parts: vec![crate::card::CostPart::More(crate::card::cost::parts::MorePart::CardManaValue)], ..Cost::default() }),
        ("Sneak", [c]) => Keyword::Sneak(Cost::parse(c)?),
        ("Web-slinging", [c]) => Keyword::WebSlinging(Cost::parse(c)?),
        ("Freerunning", [c]) => Keyword::Freerunning(Cost::parse(c)?),
        ("Emerge", [c]) => Keyword::Emerge(Cost::parse(c)?),
        ("Prowl", [c]) => Keyword::Prowl(Cost::parse(c)?),
        ("Awaken", [n, c]) => Keyword::Awaken(n.trim().parse().map_err(|_| bad())?, Cost::parse(c)?),
        ("Impending", [n, c]) => Keyword::Impending(n.trim().parse().map_err(|_| bad())?, Cost::parse(c)?),
        ("Offering", [t]) => Keyword::Offering(ValidExpr::parse(t)?),
        ("Undaunted", []) => Keyword::Undaunted,
        ("MayFlashCost", [c]) => Keyword::MayFlashCost(Cost::parse(c)?),
        ("MayFlashSac", []) => Keyword::MayFlashSac,
        ("Compleated", []) => Keyword::Compleated,
        ("Prototype", [c, p, t]) => Keyword::Prototype(Cost::parse(c)?, p.trim().parse().map_err(|_| bad())?, t.trim().parse().map_err(|_| bad())?),
        (n, []) if crate::card::filter::props::marker_checked(n) => Keyword::Marker(n.to_string()),
        _ => {
            let _ = bad;
            return Ok(None);
        }
    }))
}

/// 「它的法术力费用减 {n}」（付费前落成具体法术力）。
fn card_cost_less(n: i32) -> Cost {
    Cost { parts: vec![crate::card::CostPart::More(crate::card::cost::parts::MorePart::CardManaCost), crate::card::CostPart::More(crate::card::cost::parts::MorePart::ReduceGeneric(crate::card::Amount::Fixed(n)))], ..Cost::default() }
}

/// 效果给的这些关键字在战场上照样起作用（规则层按特征值里的关键字做）。其余带参数的
/// （返照、脱逃、涂香……在别的区才有用，或者效果是编译时合成的）给了也不生效，判不支持。
pub fn works_granted(k: &Keyword) -> bool {
    matches!(
        k,
        Keyword::Landwalk(_)
            | Keyword::LandwalkValid(_)
            | Keyword::Protection(_)
            | Keyword::ProtectionFrom(..)
            | Keyword::ProtectionFromPlayer(_)
            | Keyword::HexproofFrom(_)
            | Keyword::Toxic(_)
            | Keyword::MobilizeN(_)
            | Keyword::DisguiseManaCost
            | Keyword::Poisonous(_)
            | Keyword::Annihilator(_)
            | Keyword::Afterlife(_)
            | Keyword::Bushido(_)
            | Keyword::Rampage(_)
            | Keyword::Afflict(_)
            | Keyword::Frenzy(_)
            | Keyword::Renown(_)
            | Keyword::CumulativeUpkeep(_)
            | Keyword::Ward(_)
            | Keyword::WardEither(..)
            | Keyword::PreventDamageTo { .. }
            | Keyword::PreventDamageBy { .. }
            | Keyword::CantAttackOrBlock
            | Keyword::CantAttackKw
            | Keyword::CantAttackAlone { .. }
            | Keyword::CantBlockAlone
            | Keyword::MustBeBlocked
            | Keyword::AllMustBlock(_)
            | Keyword::Melee
            | Keyword::Provoke
            | Keyword::DoubleTeam
            | Keyword::Prismatic
            // 装备读当前特征（casting/actions.rs 的 activated_of）：效果给的照样能起动
            | Keyword::Equip(_)
            | Keyword::Enlist
            | Keyword::Firebending(_)
            | Keyword::Exploit
            | Keyword::Banding
            | Keyword::BandsWithOther(_)
            | Keyword::Phasing
            | Keyword::Decayed
            | Keyword::Storm
            | Keyword::TramplePlaneswalker
            | Keyword::SwitchPt
            | Keyword::Dyn(_)
            | Keyword::Riot
            | Keyword::Unleash
            | Keyword::Vanishing(_)
            | Keyword::Fading(_)
            | Keyword::Absorb(_)
            | Keyword::MustBeBlockedBy(_)
            | Keyword::ReturnAtNextUntap
            | Keyword::NoRedirect
            | Keyword::Crew(_)
            | Keyword::Marker(_)
    )
}

/// 这一块要往卡牌定义里添东西的关键字，攒在这里，编译完一并合进去。
#[derive(Default)]
pub(crate) struct KwAcc {
    pub keywords: Vec<Keyword>,
    /// 赠礼给出的东西（结算时由受赠的对手当「你」来执行）
    pub gift: Option<Ability>,
    /// 关键字带出的触发、静态、替代、起动（照综合规则的写法合成脚本再编译）
    pub triggers: Vec<TriggerDef>,
    pub statics: Vec<StaticAbility>,
    pub replacements: Vec<ReplacementDef>,
    pub activated: Vec<crate::card::Activated>,
    /// 起手牌里就能用的效果（是否只在不是先手时）
    pub opening_hand: Vec<(Ability, bool)>,
    pub opening_deck: Vec<Ability>,
    /// 调度时可以放逐整手再抓（浆液粉末）
    pub mulligan_exile: bool,
    /// 诡局开局前生效的那几条
    pub setup: crate::seat::conspiracy::SetupDef,
    /// 萦绕的效果
    pub haunt: Option<Ability>,
}

/// 合成脚本时临时用的 SVar 名，前缀避开卡面自己的。
const EXEC: &str = "KwLongTailExec";

fn with_svars(svars: &BTreeMap<String, String>, extra: &[(&str, String)]) -> BTreeMap<String, String> {
    let mut s = svars.clone();
    for (k, v) in extra {
        s.insert(k.to_string(), v.clone());
    }
    s
}

/// 合成一条触发：`mode` 是触发行（不含 Execute$），`body` 是要执行的异能；`extra` 是用到的其他 SVar。
fn trigger(svars: &BTreeMap<String, String>, mode: &str, body: &str, extra: &[(&str, String)]) -> Result<TriggerDef, Unsupported> {
    let mut s = with_svars(svars, extra);
    s.insert(EXEC.into(), body.into());
    TriggerDef::compile(&format!("{mode} | Execute$ {EXEC}"), &s)
}

/// 合成一条触发，执行的是规则层自己的节点（脚本写不出来的效果）。
fn trigger_nodes(svars: &BTreeMap<String, String>, mode: &str, slots: Vec<crate::card::ability::TargetSlot>, nodes: Vec<Node>) -> Result<TriggerDef, Unsupported> {
    let mut t = trigger(svars, mode, "DB$ Pump | Defined$ Self", &[])?;
    // 插入式条件在结算时再查一次（603.4）
    let cond = t.ext.condition.clone();
    t.ability = Ability { slots, nodes: nodes.into_iter().map(|mut n| {
        if n.condition.is_none() {
            n.condition = cond.clone();
        }
        n
    }).collect(), modes: None };
    Ok(t)
}

fn kw_node(k: KwEffect) -> Node {
    Node { effect: Effect::Keyword(k), condition: None, optional: false }
}

/// 进场时要问人的（吞噬、扩音、贡品……）：进场替代，由规则层排到进场之后马上问（见 pipeline 的 entering）。
fn etb_choice(k: KwEffect) -> ReplacementDef {
    ReplacementDef {
        event: ReplEvent::Moved { origin: None, destination: Some(vec![Zone::Battlefield]), valid: Some(ValidExpr::self_only()) },
        action: ReplAction::Updated(Ability { slots: vec![], nodes: vec![kw_node(k)], modes: None }),
        zones: vec![Zone::Stack, Zone::Hand, Zone::Graveyard, Zone::Exile, Zone::Library, Zone::Battlefield],
        condition: None,
        prevention: false,
    }
}

const ETB_SELF: &str = "Mode$ ChangesZone | Destination$ Battlefield | ValidCard$ Card.Self";
const DIES_SELF: &str = "Mode$ ChangesZone | Origin$ Battlefield | Destination$ Graveyard | ValidCard$ Card.Self";
const ATTACKS_SELF: &str = "Mode$ Attacks | ValidCard$ Card.Self";

/// 进场带 n 个 +1/+1 指示物。
fn etb_counters(n: &str) -> Result<Keyword, Unsupported> {
    Ok(Keyword::EtbCounter(crate::card::CounterKind::P1P1, crate::card::Amount::Fixed(n.trim().parse().map_err(|_| Unsupported(format!("指示物数 {n}")))?)))
}

/// 带触发、替代的关键字（要合成脚本的）。认了返回 true。
fn take_triggered(k: &str, svars: &BTreeMap<String, String>, acc: &mut KwAcc) -> Result<bool, Unsupported> {
    let parts: Vec<&str> = k.split(':').collect();
    let name = parts[0].trim();
    let rest = &parts[1..];
    let bad = || Unsupported(format!("关键字 {name}"));
    let num = |s: &str| -> Result<u32, Unsupported> { s.trim().parse().map_err(|_| Unsupported(format!("关键字 {name}"))) };
    match (name, rest) {
        // 魂移 n（702.46）：死去时，可以把坟场里一张法术力值不大于 n 的精怪牌移回手上；n 可以是 SVar（「魂移 X」）
        ("Soulshift", [n]) => {
            let n = if n.trim().parse::<u32>().is_ok() || svars.contains_key(n.trim()) { n.trim().to_string() } else { return Err(bad()) };
            acc.triggers.push(trigger(svars, &format!("{DIES_SELF} | OptionalDecider$ You"), &format!("DB$ ChangeZone | Origin$ Graveyard | Destination$ Hand | ValidTgts$ Spirit.cmcLE{n}+YouOwn"), &[])?);
        }
        // 模块 n（702.43）
        ("Modular", [n]) => {
            if *n == "Sunburst" {
                acc.keywords.push(Keyword::Sunburst);
            } else {
                acc.keywords.push(etb_counters(n)?);
            }
            acc.triggers.push(trigger(
                svars,
                &format!("{DIES_SELF} | OptionalDecider$ You"),
                "DB$ PutCounter | ValidTgts$ Artifact.Creature | CounterType$ P1P1 | CounterNum$ KwModularX",
                &[("KwModularX", "TriggeredCard$CardCounters.P1P1".into())],
            )?);
        }
        // 嫁接 n（702.58）：别的生物进场时，可以从这个移一个 +1/+1 指示物给它
        ("Graft", [n]) => {
            acc.keywords.push(etb_counters(n)?);
            let mode = "Mode$ ChangesZone | ValidCard$ Creature.Other | Origin$ Any | Destination$ Battlefield | TriggerZones$ Battlefield | OptionalDecider$ You | CheckSVar$ KwGraftX | SVarCompare$ GE1";
            let s = with_svars(svars, &[("KwGraftX", "Count$CardCounters.P1P1".into())]);
            acc.triggers.push(trigger_nodes(&s, mode, vec![], vec![kw_node(KwEffect::MoveCounterToTriggered(crate::card::CounterKind::P1P1))])?);
        }
        // 吞噬 n（702.82a）：进场时可以牺牲任意数量的生物；吞噬［类别］n（702.82b）则牺牲任意数量符合该类别的永久物，每个给 n 个 +1/+1 指示物
        ("Devour", [n]) | ("Devour", [n, _]) => {
            let valid = match rest.get(1).map(|v| v.trim()).filter(|v| !v.is_empty()) {
                Some(v) => Some(ValidExpr::parse(v)?),
                None => None,
            };
            acc.replacements.push(etb_choice(KwEffect::Devour { n: num(n)?, valid }));
        }
        // 吞噬 X，X 是这样吞噬的生物数（`Devour:X::说明`，X＝Count$RememberedSize）：n 记 0
        ("Devour", ["X", "", _]) if svars.get("X").map(String::as_str) == Some("Count$RememberedSize") => acc.replacements.push(etb_choice(KwEffect::Devour { n: 0, valid: None })),
        // 扩音 n（702.38）
        ("Amplify", [n]) => acc.replacements.push(etb_choice(KwEffect::Amplify(num(n)?))),
        // 贡品 n（702.104）：进场时由一位对手决定给不给 n 个 +1/+1 指示物；没给就触发 TrigNotTribute
        ("Tribute", [n]) => {
            acc.replacements.push(etb_choice(KwEffect::Tribute(num(n)?)));
            if let Some(body) = svars.get("TrigNotTribute") {
                let mut t = trigger(svars, ETB_SELF, body, &[])?;
                let c = Condition::Kw(KwCond::TributeNotPaid);
                for node in &mut t.ability.nodes {
                    node.condition = Some(match node.condition.take() {
                        None => c.clone(),
                        Some(own) => Condition::All(vec![c.clone(), own]),
                    });
                }
                t.ext.condition = Some(c);
                acc.triggers.push(t);
            }
        }
        // 利用（702.110）：进场时可以牺牲一个生物（规则层按关键字触发）
        ("Exploit", []) => acc.keywords.push(Keyword::Exploit),
        // 后援 n（702.165）：进场时在目标生物上放 n 个 +1/+1 指示物；是别的生物就让它也得到后面这些异能
        ("Backup", [n, sv]) => {
            let n = num(n)?;
            let body = svars.get(*sv).ok_or_else(|| Unsupported(format!("找不到 {sv}")))?;
            let sub = format!("{body} | ConditionDefined$ Targeted | ConditionPresent$ Card.Other | Defined$ Targeted");
            let mut t = trigger(svars, ETB_SELF, &format!("DB$ PutCounter | ValidTgts$ Creature | CounterNum$ {n} | CounterType$ P1P1 | SubAbility$ KwBackupSub"), &[("KwBackupSub", sub)])?;
            t.ext.backup = true;
            acc.triggers.push(t);
        }
        // 制造 n（702.123）：进场时放 n 个 +1/+1 指示物，或者产生 n 个 1/1 构装体
        ("Fabricate", [n]) => {
            let n = num(n)?;
            acc.triggers.push(trigger(svars, ETB_SELF, &format!("DB$ Token | TokenAmount$ {n} | TokenScript$ c_1_1_a_servo | UnlessCost$ AddCounter<{n}/P1P1> | UnlessPayer$ You"), &[])?);
        }
        // 暴动（702.136）、释放（702.98）：进场时的选择由规则层按特征值做（持续效果给的也算，614.12），
        // 见 crate::keywords::etb_more
        ("Riot", []) => acc.keywords.push(Keyword::Riot),
        ("Unleash", []) => acc.keywords.push(Keyword::Unleash),
        // 贪食（702.156）：带 X 个 +1/+1 指示物进场；X 至少 5 就抓一张
        ("Ravenous", []) => {
            acc.keywords.push(Keyword::EtbCounter(crate::card::CounterKind::P1P1, crate::card::Amount::X));
            acc.triggers.push(trigger(svars, &format!("{ETB_SELF} | CheckSVar$ Count$xPaid | SVarCompare$ GE5"), "DB$ Draw", &[])?);
        }
        // 活化武器（702.92）、选职（702.182）、为了秘罗地！（702.163）：进场时产生衍生物并装备上去
        ("Living Weapon", []) | ("Job select", []) | ("For Mirrodin", []) => {
            let token = match name {
                "Living Weapon" => "b_0_0_phyrexian_germ",
                "Job select" => "c_1_1_hero",
                _ => "r_2_2_rebel",
            };
            acc.triggers.push(trigger(
                svars,
                ETB_SELF,
                &format!("DB$ Token | TokenScript$ {token} | RememberTokens$ True | SubAbility$ KwAttachTok"),
                &[("KwAttachTok", "DB$ Attach | Defined$ Remembered | SubAbility$ KwAttachClean".into()), ("KwAttachClean", "DB$ Cleanup | ClearRemembered$ True".into())],
            )?);
        }
        // 暗藏 n（702.75）：进场时看牌库顶 n 张，放逐一张，其余随机放底
        // 反射（Reflect）：进场时每位对手可以付费，付了就得到一个去掉这条能力的衍生物复制品
        ("Reflect", [c]) => {
            acc.triggers.push(trigger(
                svars,
                ETB_SELF,
                "DB$ RepeatEach | RepeatPlayers$ Player.Opponent | RepeatSubAbility$ KwReflectCopy",
                &[("KwReflectCopy", format!("DB$ CopyPermanent | Defined$ Self | Controller$ Player.IsRemembered | RemoveKeywords$ Reflect | DoesntHaveThisAbility$ True | UnlessCost$ {c} | UnlessPayer$ Player.IsRemembered | UnlessSwitched$ True"))],
            )?);
            acc.keywords.push(Keyword::Reflect);
        }
        // 隐匿（702.75a）：面朝下放逐，放逐它的永久物的操控者可以看
        ("Hideaway", [n]) => {
            let n = num(n)?;
            acc.triggers.push(trigger(svars, ETB_SELF, &format!("DB$ Dig | Defined$ You | DigNum$ {n} | DestinationZone$ Exile | ExileFaceDown$ True | WithMayLook$ True | RememberChanged$ True | RestRandomOrder$ True"), &[])?);
            acc.keywords.push(Keyword::Hideaway);
        }
        // 拥护（702.72）：进场时放逐你操控的另一个符合的永久物，否则牺牲它；它离场时那张牌回来
        ("Champion", [v]) => {
            let change = v.split(',').map(|t| format!("{}.YouCtrl+Other", t.trim())).collect::<Vec<_>>().join(",");
            let mut etb = trigger(
                svars,
                ETB_SELF,
                &format!("DB$ ChangeZone | Origin$ Battlefield | Destination$ Exile | ChangeType$ {change} | Optional$ True | RememberChanged$ True | SubAbility$ KwChampSac"),
                &[("KwChampSac", "DB$ Sacrifice | ConditionDefined$ Remembered | ConditionPresent$ Card | ConditionCompare$ EQ0".into())],
            )?;
            // 「当一个……被它拥护时」（crate::triggers::modes 的 Championed）
            etb.ability.nodes.push(crate::card::ability::Node { effect: crate::card::Effect::Trx(Box::new(crate::card::trigger::params::TrxEffect::Championed)), condition: None, optional: false });
            acc.triggers.push(etb);
            acc.triggers.push(trigger(
                svars,
                "Mode$ ChangesZone | Origin$ Battlefield | ValidCard$ Card.Self",
                "DB$ ChangeZone | Defined$ Remembered | Origin$ Exile | Destination$ Battlefield | SubAbility$ KwChampClean",
                &[("KwChampClean", "DB$ Cleanup | ClearRemembered$ True".into())],
            )?);
        }
        // 摄食（702.115）：对牌手造成战斗伤害时，他放逐牌库顶一张
        ("Ingest", []) => {
            acc.triggers.push(trigger(svars, "Mode$ DamageDone | ValidSource$ Card.Self | ValidTarget$ Player | CombatDamage$ True", "DB$ Dig | DigNum$ 1 | ChangeNum$ All | DestinationZone$ Exile | Defined$ TriggeredPlayer", &[])?);
        }
        // 混战（702.121）：进攻时每攻击一位对手 +1/+1（规则层按关键字触发）
        ("Melee", []) => acc.keywords.push(Keyword::Melee),
        // 动员 n（702.181）：进攻时产生 n 个横置且进攻中的 1/1 战士，下个结束步骤开始时牺牲
        ("Mobilize", [n]) => {
            let n = crate::card::Amount::parse(n, svars)?;
            acc.triggers.push(trigger_nodes(svars, ATTACKS_SELF, vec![], vec![kw_node(KwEffect::Mobilize(n))])?);
            acc.keywords.push(Keyword::Mobilize);
        }
        // 专精（炼金）：`Specialize:费用[:名称:条件说明:限制参数]`。起动：付费并弃一张有色的牌或基本地，法术时机；
        // 结算时这张牌永久换成弃掉那张的颜色的专精面（crate::digital）
        ("Specialize", [cost, more @ ..]) => {
            let extra = more.get(2).map(|e| e.trim()).filter(|e| !e.is_empty()).map(|e| format!(" | {e}")).unwrap_or_default();
            let line = format!("AB$ Pump | Cost$ {} Discard<1/Card.nonColorless,Land.Basic/a colored card or a basic land> | SorcerySpeed$ True{extra} | SpellDescription$ Specialize", cost.trim());
            // 「也可以在坟场起动」拆成两条（card/effects/params.rs 的 split_alt_cost）
            for l in crate::card::effects::params::split_alt_cost(&line)? {
                match crate::card::activated::compile_ability_line(&l, svars)? {
                    crate::card::activated::AbilityLine::Activated(mut a) => {
                        a.ability = Ability { slots: vec![], nodes: vec![kw_node(KwEffect::Specialize)], modes: None };
                        acc.activated.push(a);
                    }
                    crate::card::activated::AbilityLine::Mana(_) => return Err(bad()),
                }
            }
        }
        // 征召（702.154）：进攻时可以横置一个没进攻的生物，把它的力量加到这个身上
        ("Enlist", []) => acc.keywords.push(Keyword::Enlist),
        // 挑衅（702.39）：进攻时可以让防御牌手的目标生物重置，并且能挡就得挡它
        ("Provoke", []) => {
            let slot = crate::card::ability::TargetSlot { valid: ValidExpr::parse("Creature.OppCtrl")?, zone: Zone::Battlefield, min: 1, max: 1, count: None };
            let untap = Node { effect: Effect::Untap { who: crate::card::Who::Slot(0) }, condition: None, optional: false };
            acc.triggers.push(trigger_nodes(svars, &format!("{ATTACKS_SELF} | OptionalDecider$ You"), vec![slot], vec![untap, kw_node(KwEffect::MustBlockSource(crate::card::Who::Slot(0)))])?);
        }
        // 御火 n：进攻时加 n 点红色法术力，到战斗结束前不会从池里消失（规则层按关键字触发）
        ("Firebending", [n, ..]) => acc.keywords.push(Keyword::Firebending(crate::card::Amount::parse(n, svars)?)),
        // 复原（702.59）：你的另一个生物从战场进坟场时，可以付费把这张移回手上，不付就放逐
        ("Recover", [c]) => {
            let mode = "Mode$ ChangesZone | ValidCard$ Creature.Other+YouOwn | Origin$ Battlefield | Destination$ Graveyard | TriggerZones$ Graveyard";
            acc.triggers.push(trigger(
                svars,
                mode,
                &format!("DB$ ChangeZone | Defined$ Self | Origin$ Graveyard | Destination$ Hand | UnlessCost$ {c} | UnlessPayer$ You | UnlessSwitched$ True | SubAbility$ KwRecoverExile"),
                &[("KwRecoverExile", "DB$ ChangeZone | Defined$ Self | Origin$ Graveyard | Destination$ Exile".into())],
            )?);
        }
        // 递增：你施放咒语时，若花的法术力比这个生物的力量或防御力多，放一个 +1/+1 指示物
        ("Increment", []) => {
            let mut t = trigger(svars, "Mode$ SpellCast | ValidActivatingPlayer$ You | TriggerZones$ Battlefield", "DB$ PutCounter | Defined$ Self | CounterType$ P1P1 | CounterNum$ 1", &[])?;
            t.ext.condition = Some(Condition::Kw(KwCond::SpentMoreThanPt));
            acc.triggers.push(t);
        }
        // 结缘（702.95）
        ("Soulbond", []) => acc.keywords.push(Keyword::Soulbond),
        ("Space sculptor", []) => acc.keywords.push(Keyword::SpaceSculptor),
        // 日光（702.44）
        ("Sunburst", []) => acc.keywords.push(Keyword::Sunburst),
        _ => {
            let _ = bad;
            return Ok(false);
        }
    }
    Ok(true)
}


/// 认领关键字行；认了返回 true（组牌规则类的直接吞掉）。
pub(crate) fn take(k: &str, svars: &BTreeMap<String, String>, acc: &mut KwAcc) -> Result<bool, Unsupported> {
    if deck_only(k) || text_only(k) || acc.setup.take(k)? {
        return Ok(true);
    }
    match k {
        // `Flashback:XMin1 3 R RemoveAnyCounter<X/…>::说明`：第三段是说明文字
        k if k.starts_with("Flashback:") && k.split(':').count() == 4 && k.split(':').nth(2) == Some("") => {
            acc.keywords.push(Keyword::Flashback(Cost::parse(k.split(':').nth(1).unwrap_or(""))?));
        }
        "Gift" => {
            let body = svars.get("GiftAbility").ok_or_else(|| Unsupported("赠礼缺 GiftAbility".into()))?;
            acc.gift = Some(gift_ability(body, svars)?);
            acc.keywords.push(Keyword::Gift);
        }
        k if k.starts_with("MayEffectFromOpeningHand:") => {
            let parts: Vec<&str> = k.split(':').collect();
            let body = svars.get(parts[1]).ok_or_else(|| Unsupported(format!("找不到 {}", parts[1])))?;
            let not_first = match parts.get(2) {
                None => false,
                Some(&"!PlayFirst") => true,
                Some(o) => return Err(Unsupported(format!("起手牌效果的条件 {o}"))),
            };
            // 要问人的开局时照结算的办法逐个做（keywords/merge.rs）
            acc.opening_hand.push((crate::card::ability::compile(body, svars)?, not_first));
        }
        // 浆液粉末：起手调度那一问里多一个回答（interact.rs answer_mulligan_exile）
        "MayExileHandOnMulligan" => acc.mulligan_exile = true,
        // 开局洗牌之前从牌库里用的效果（Un 系列：1996 World Champion），keywords/merge.rs 开局时照结算的办法做
        k if k.starts_with("MayEffectFromOpeningDeck:") => {
            let name = &k["MayEffectFromOpeningDeck:".len()..];
            let body = svars.get(name).ok_or_else(|| Unsupported(format!("找不到 {name}")))?;
            acc.opening_deck.push(crate::card::ability::compile(body, svars)?);
        }
        k if k.starts_with("Haunt:") => {
            let name = &k["Haunt:".len()..];
            let body = svars.get(name).ok_or_else(|| Unsupported(format!("找不到 {name}")))?;
            acc.haunt = Some(crate::card::ability::compile(body, svars)?);
            // 有萦绕的生物进场时也执行一次（702.55a）；瞬间、法术不会进场
            acc.triggers.push(trigger(svars, ETB_SELF, body, &[])?);
            acc.keywords.push(Keyword::Haunt);
        }
        // 增幅 A 和／或 B
        k if k.starts_with("Kicker:") && k.split(':').count() == 3 => {
            let parts: Vec<&str> = k.split(':').collect();
            acc.keywords.push(Keyword::Kicker(Cost::parse(parts[1])?));
            acc.keywords.push(Keyword::Kicker2(Cost::parse(parts[2])?));
        }
        // 掷骰后改点：费用在 RollModifyCost，每回合几次在 RollModificationsLimit（None＝不限）；
        // ModsThisTurn 是 Forge 记次数用的，次数由规则层按回合记
        k if k.starts_with("After you roll a die, you may ") || (k.starts_with("Once each turn, you may pay ") && k.contains("reroll one or more dice")) => {
            let cost_str = svars
                .get("RollModifyCost")
                .or_else(|| svars.get("RollRerollCost"))
                .ok_or_else(|| Unsupported("掷骰改点缺 RollModifyCost".into()))?;
            let cost = Cost::parse(cost_str)?;
            let limit = match svars.get("RollModificationsLimit").map(|s| s.trim()) {
                None | Some("None") => None,
                Some(n) => Some(n.parse().map_err(|_| Unsupported(format!("掷骰改点次数 {n}")))?),
            };
            // 「重掷一颗或数颗」是重掷，不是加减 1
            if k.contains("reroll one or more dice") {
                acc.keywords.push(Keyword::DieReroll { cost, limit: limit.or(Some(1)) });
            } else {
                acc.keywords.push(Keyword::DieModify { cost, limit });
            }
        }
        // `DieReroll:费用:每回合几次`
        k if k.starts_with("DieReroll:") => {
            let (cost, limit) = k["DieReroll:".len()..].split_once(':').ok_or_else(|| Unsupported(format!("关键字 {k}")))?;
            acc.keywords.push(Keyword::DieReroll { cost: Cost::parse(cost)?, limit: Some(limit.trim().parse().map_err(|_| Unsupported(format!("关键字 {k}")))?) });
        }
        "Spree" => acc.keywords.push(Keyword::Spree),
        "Tiered" => acc.keywords.push(Keyword::Tiered),
        _ => return take_triggered(k, svars, acc),
    }
    Ok(true)
}

/// 赠礼的效果：写的是「受赠者」（Promised），改成「你」，结算时让受赠者当操控者来执行：
/// 抓牌、产生衍生物、额外回合都落在他身上。
fn gift_ability(body: &str, svars: &BTreeMap<String, String>) -> Result<Ability, Unsupported> {
    let mut p = Params::parse(body)?;
    p.take("GiftDescription");
    p.take("LockTokenScript");
    match p.take("TokenOwner").as_deref() {
        None | Some("Promised") => {}
        Some(o) => return Err(Unsupported(format!("赠礼的衍生物归属 {o}"))),
    }
    match p.peek("Defined") {
        None => {}
        Some("Promised") => {
            p.take("Defined");
            p.map_insert("Defined", "You");
        }
        Some(d) => return Err(Unsupported(format!("赠礼给 {d}"))),
    }
    let ab = crate::card::ability::compile(&p.to_line(), svars)?;
    if ab.needs_decisions() {
        return Err(Unsupported("赠礼里要做选择".into()));
    }
    Ok(ab)
}

/// 编译之前的预处理：狂欢、分级把每个模式的附加费用（`ModeCost$`）从模式里拿出来；
/// 赠礼、交易这类「施放时付了没有」的条件写法改成关键字条件。
#[derive(Default)]
pub(crate) struct KwPre {
    pub mode_costs: Vec<Cost>,
}

pub(crate) fn preprocess(raw: &mut RawCard) -> Result<KwPre, Unsupported> {
    let mut pre = KwPre::default();
    if raw.keywords.iter().any(|k| k == "Spree" || k == "Tiered") {
        let charm = raw.abilities.iter().find_map(|a| Params::parse(a).ok().filter(|p| p.peek("SP") == Some("Charm")));
        let names: Vec<String> = charm.and_then(|p| p.peek("Choices").map(|c| c.split(',').map(|n| n.trim().to_string()).collect())).ok_or_else(|| Unsupported("狂欢／分级不是模式咒语".into()))?;
        for name in names {
            let body = raw.svars.get(&name).ok_or_else(|| Unsupported(format!("找不到模式 {name}")))?;
            let mut p = Params::parse(body)?;
            let cost = p.take("ModeCost").ok_or_else(|| Unsupported("模式缺 ModeCost".into()))?;
            pre.mode_costs.push(Cost::parse(&cost)?);
            raw.svars.insert(name, p.to_line());
        }
    } else if let Some(names) = raw.abilities.iter().find_map(|a| Params::parse(a).ok().filter(|p| p.peek("SP") == Some("Charm")).and_then(|p| p.peek("Choices").map(|c| c.split(',').map(|n| n.trim().to_string()).collect::<Vec<_>>()))) {
        // 模式各自写了 `Cost$`（Growth Charm）：选了哪个模式就另付那份，与狂欢的模式费用同一处付
        if names.iter().any(|n| raw.svars.get(n).and_then(|b| Params::parse(b).ok()).is_some_and(|p| p.peek("Cost").is_some())) {
            for name in names {
                let body = raw.svars.get(&name).ok_or_else(|| Unsupported(format!("找不到模式 {name}")))?;
                let mut p = Params::parse(body)?;
                pre.mode_costs.push(match p.take("Cost") {
                    Some(c) => Cost::parse(&c)?,
                    None => Cost::default(),
                });
                raw.svars.insert(name, p.to_line());
            }
        }
    }
    pseudo_multikicker(raw)?;
    // 「如果许下了赠礼」「如果交易了」写成的条件
    let rewrite = |s: &str| -> String {
        // 「在堆叠上的这张」就是咒语自己，许没许赠礼跟在哪个区无关
        s.replace("ConditionZone$ Stack | ConditionPresent$ Card.Self+PromisedGift", "ConditionPresent$ Card.Self+PromisedGift")
            .replace("ConditionPresent$ Card.PromisedGift | ConditionCompare$ EQ0", "Condition$ GiftNotPromised")
            .replace("ConditionPresent$ Card.Self+PromisedGift | ConditionCompare$ EQ0", "Condition$ GiftNotPromised")
            .replace("ConditionPresent$ Card.Self+PromisedGift", "Condition$ GiftPromised")
            .replace("ConditionPresent$ Card.PromisedGift", "Condition$ GiftPromised")
            .replace("ConditionPresent$ Card.Self+bargained", "Condition$ Bargained")
            .replace("ConditionPresent$ Card.bargained", "Condition$ Bargained")
    };
    for v in raw.svars.values_mut().chain(raw.abilities.iter_mut()).chain(raw.triggers.iter_mut()) {
        if v.contains("PromisedGift") || v.contains("bargained") {
            *v = rewrite(v);
        }
    }
    Ok(pre)
}

/// 「在坟场里时算作名为某某的牌」（`Affected$ Card.Self | EffectZone$ Graveyard | AffectedZone$ Graveyard |
/// AddHiddenKeyword$ CARDNAME count as Flame Burst.`）：筛选 `hasKeywordCARDNAME count as …` 只在坟场里数，记成卡面关键字名。
/// 不是这种写法返回 None。
pub(crate) fn counts_as_in_graveyard(line: &str) -> Result<Option<String>, Unsupported> {
    let mut p = Params::parse(line)?;
    if p.peek("Mode") != Some("Continuous") || p.peek("Affected") != Some("Card.Self") || p.peek("EffectZone") != Some("Graveyard") || p.peek("AffectedZone") != Some("Graveyard") {
        return Ok(None);
    }
    let Some(k) = p.peek("AddHiddenKeyword").filter(|k| k.starts_with("CARDNAME count as ")).map(str::to_string) else { return Ok(None) };
    for key in ["Mode", "Affected", "EffectZone", "AffectedZone", "AddHiddenKeyword"] {
        p.take(key);
    }
    p.finish("算作某牌")?;
    Ok(Some(k))
}

/// 「作为附加费用，你可以付 {1}{G} 任意次」写成宣告次数的加费（`RaiseCost | Cost$ 1 G | Amount$ PseudoKicker` ＋ 咒语上
/// `Announce$ PseudoKicker`）：付法同多重增幅（702.33c）但不是增幅，改写成 `PayTimes`，次数读付了几次。只认一笔这样的费用。
fn pseudo_multikicker(raw: &mut RawCard) -> Result<(), Unsupported> {
    let mut found: Vec<(usize, String, String)> = Vec::new();
    for (i, s) in raw.statics.iter().enumerate() {
        let Ok(p) = Params::parse(s) else { continue };
        if p.peek("Mode") != Some("RaiseCost") || p.peek("ValidCard") != Some("Card.Self") || p.peek("EffectZone") != Some("All") {
            continue;
        }
        let (Some(cost), Some(var)) = (p.peek("Cost"), p.peek("Amount")) else { continue };
        if raw.svars.get(var).map(String::as_str) != Some("Number$0") {
            continue;
        }
        found.push((i, cost.to_string(), var.to_string()));
    }
    let [(i, cost, var)] = found.as_slice() else { return Ok(()) };
    let announce = format!("Announce$ {var}");
    let Some(sp) = raw.abilities.iter_mut().find(|a| a.starts_with("SP$") && a.contains(&announce)) else { return Ok(()) };
    let mut p = Params::parse(sp)?;
    if p.take("Announce").as_deref() != Some(var.as_str()) {
        return Ok(());
    }
    *sp = p.to_line();
    raw.statics.remove(*i);
    raw.svars.insert(var.clone(), "Count$TimesKicked".into());
    raw.keywords.push(format!("PayTimes:{cost}"));
    Ok(())
}

/// 这一块要认的效果行（「成为已准备」归 AlterAttribute 那一处，card/effects/misc.rs）。
pub(crate) fn claims_effect(api: &str, p: &Params) -> bool {
    api == "Meld" || sunburst_grant(api, p) || devour_grant(api, p).is_some()
}

/// 「触发它的那个咒语获得日光」（`Animate | Keywords$ Sunburst | Defined$ TriggeredCardLKICopy | Duration$ Permanent`）。
fn sunburst_grant(api: &str, p: &Params) -> bool {
    api == "Animate" && p.peek("Keywords") == Some("Sunburst") && p.peek("Duration") == Some("Permanent") && p.peek("Defined") == Some("TriggeredCardLKICopy")
}

/// 「触发它的那个咒语获得吞噬 n」（Jund：Animate | Keywords$ Devour:5 | Defined$ TriggeredCardLKICopy | Duration$ Permanent）。
fn devour_grant(api: &str, p: &Params) -> Option<u32> {
    if api != "Animate" || p.peek("Duration") != Some("Permanent") || p.peek("Defined") != Some("TriggeredCardLKICopy") {
        return None;
    }
    p.peek("Keywords")?.strip_prefix("Devour:")?.trim().parse().ok()
}

/// 关键字这一块的效果行：融合。认不出返回 None。
pub(crate) fn compile_effect(api: &str, p: &mut Params) -> Result<Option<Effect>, Unsupported> {
    Ok(match api {
        // 日光记在堆叠上的咒语上，进场时照日光放指示物（crate::keywords::etb_more）
        "Animate" if sunburst_grant(api, p) => {
            p.take("Keywords");
            p.take("Duration");
            p.take("Defined");
            Some(Effect::Keyword(KwEffect::GrantSunburst))
        }
        // 吞噬 n 记在堆叠上的咒语上，进场时照吞噬问（crate::keywords::etb_more）
        "Animate" if devour_grant(api, p).is_some() => {
            let n = devour_grant(api, p).unwrap_or(0);
            p.take("Keywords");
            p.take("Duration");
            p.take("Defined");
            Some(Effect::Keyword(KwEffect::GrantDevour(n)))
        }
        // 融合（701.42）：你拥有并操控的主牌与副牌一起放逐，再以融合后的那一面放回战场
        "Meld" => {
            p.take("Name");
            let primary = p.take("Primary").ok_or_else(|| Unsupported("融合缺 Primary".into()))?;
            let secondary = p.take("Secondary").ok_or_else(|| Unsupported("融合缺 Secondary".into()))?;
            let tapped = p.flag("Tapped");
            let attacking = p.flag("Attacking");
            let secondary_type = match p.take("SecondaryType") {
                None => None,
                Some(t) => match crate::card::TypeLine::parse(&t).types.as_slice() {
                    [ty] => Some(*ty),
                    _ => return Err(Unsupported(format!("融合副牌类别 {t}"))),
                },
            };
            Some(Effect::Keyword(KwEffect::Meld { primary, secondary, tapped, attacking, secondary_type }))
        }
        _ => None,
    })
}

/// 关键字这一块的条件（施放时付了什么、赠礼许了没有……）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum KwCond {
    GiftPromised,
    GiftNotPromised,
    Bargained,
    /// 用协力施放的
    Teamwork,
    /// 贡品没有给（702.104b）
    TributeNotPaid,
    /// 触发它的咒语花的法术力比来源的力量或防御力多（递增）
    SpentMoreThanPt,
    /// 以涌现施放的
    Emerged,
    /// 付了第 n 个增幅费用（「增幅 A 和／或 B」，`Kicked 1`、`Kicked 2`）
    KickedWith(u8),
    /// 你有城市的祝福
    Blessing,
    /// 你有不朽传说
    EnduringStory,
}

pub(crate) fn named_condition(c: &str) -> Option<KwCond> {
    Some(match c {
        "GiftPromised" => KwCond::GiftPromised,
        "GiftNotPromised" => KwCond::GiftNotPromised,
        "Bargained" => KwCond::Bargained,
        "Blessing" => KwCond::Blessing,
        "Kicked 1" => KwCond::KickedWith(1),
        "Kicked 2" => KwCond::KickedWith(2),
        "EnduringStory" => KwCond::EnduringStory,
        _ => return None,
    })
}

/// `Count$PromisedGift.1.0` 这类「付了取前一个、没付取后一个」的条件名。
pub(crate) fn count_condition(name: &str) -> Option<KwCond> {
    Some(match name {
        "PromisedGift" => KwCond::GiftPromised,
        "Bargained" => KwCond::Bargained,
        "Teamwork" => KwCond::Teamwork,
        "Emerged" => KwCond::Emerged,
        _ => return None,
    })
}

/// 关键字这一块的计数。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum KwCount {
    /// 增幅了几次（多重增幅；普通增幅是 0 或 1）
    TimesKicked,
    /// 施放它时付了几点法术力
    ManaSpent,
    /// 施放它时付了几种颜色的法术力（汇聚）
    Converge,
    /// 突变了几次
    TimesMutated,
}

pub(crate) fn count(rest: &str) -> Option<KwCount> {
    Some(match rest {
        "TimesKicked" => KwCount::TimesKicked,
        "TimesMutated" => KwCount::TimesMutated,
        _ => return None,
    })
}

/// 关键字这一块的筛选属性。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum KwProp {
    Bargained,
    PromisedGift,
    /// 结了对
    Paired,
    /// 和来源结对的那一个
    PairedWith,
    /// 本回合已驭乘
    IsSaddled,
    /// 以跃迁施放的（在战场上），或被跃迁放逐的（在放逐区）
    Warped,
    /// 以潜行施放的
    Sneaked,
    /// 吞噬过生物
    HasDevoured,
    /// 付了第 n 个增幅费用
    KickedWith(u8),
}

pub(crate) fn parse_prop(p: &str) -> Option<KwProp> {
    Some(match p {
        "bargained" => KwProp::Bargained,
        "PromisedGift" => KwProp::PromisedGift,
        "Paired" => KwProp::Paired,
        "PairedWith" => KwProp::PairedWith,
        "IsSaddled" => KwProp::IsSaddled,
        "warped" => KwProp::Warped,
        "sneaked" => KwProp::Sneaked,
        "HasDevoured" => KwProp::HasDevoured,
        "kicked 1" => KwProp::KickedWith(1),
        "kicked 2" => KwProp::KickedWith(2),
        _ => return None,
    })
}
