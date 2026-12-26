//! 堆叠项对每个目标位做的是什么：界面按它挑结算弹道的样子，伤人的照属性射一发（火球、墨烟、律法之光、虚空裂口），
//! 给自己加持的不射，只在目标身上亮一圈柔光。以前弹道不分敌我：给自己生物上保护也「轰」一下炸开，风味反了。
//!
//! 只读，不碰局面。一个目标位上有好几件事时取最「狠」的那件（剑化犁头：放逐＋那位操控者得生命，算放逐）；
//! 认不出的效果给 Other，界面照颜色走老样子。

use crate::card::effects::flow::FlowEffect;
use crate::card::effects::flow_rare::Flow3;
use crate::card::effects::misc::TailEffect;
use crate::card::effects::params::FxpEffect;
use crate::card::statics::Mod;
use crate::effects::objects::ObjEffect;
use crate::card::ability::{Ability, Amount, AnimateMod, Defined, Effect, Node, Who};
use crate::card::{CardDef, CounterKind, Keyword, StaticAbility, StaticDef};
use crate::state::Zone;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TargetEffect {
    // 按「狠」的程度从轻到重排：一个目标位上几件事取最后的那件
    Other,
    /// 只放眩晕指示物：牌上那枚指示物就说清楚了，界面不另放特效
    Stun,
    Boon,
    Tap,
    /// 不能攻击、阻挡、起动：界面用半透明的蓝锁链，和横置分开
    Lock,
    Bounce,
    /// 磨牌：牌库往坟场掉
    Mill,
    Discard,
    Sacrifice,
    Drain,
    Shrink,
    Steal,
    Damage,
    /// 生物动手：互斗、「你的生物对它造成等同于其力量的伤害」。挨打的和动手的都算
    Fight,
    Destroy,
    Exile,
}

impl TargetEffect {
    pub fn key(self) -> &'static str {
        match self {
            TargetEffect::Other => "other",
            TargetEffect::Boon => "boon",
            TargetEffect::Stun => "stun",
            TargetEffect::Tap => "tap",
            TargetEffect::Lock => "lock",
            TargetEffect::Bounce => "bounce",
            TargetEffect::Mill => "mill",
            TargetEffect::Discard => "discard",
            TargetEffect::Sacrifice => "sacrifice",
            TargetEffect::Drain => "drain",
            TargetEffect::Shrink => "shrink",
            TargetEffect::Steal => "steal",
            TargetEffect::Damage => "damage",
            TargetEffect::Fight => "fight",
            TargetEffect::Destroy => "destroy",
            TargetEffect::Exile => "exile",
        }
    }
}

/// 数值是不是负的（-X/-X、-2/-0）：只认写死的负数与 Neg(...)，其余算正
fn negative(amount: &Amount) -> bool {
    match amount {
        Amount::Fixed(n) => *n < 0,
        Amount::Neg(_) => true,
        _ => false,
    }
}

fn pump(power: &Amount, toughness: &Amount, keywords: &[Keyword]) -> TargetEffect {
    if negative(power) || negative(toughness) {
        return TargetEffect::Shrink;
    }
    // 攻防一点没加、给的又全是「不能……」：拦住它
    let still = matches!((power, toughness), (Amount::Fixed(0), Amount::Fixed(0)));
    if still && !keywords.is_empty() && keywords.iter().all(|k| keyword(k) == TargetEffect::Lock) { TargetEffect::Lock } else { TargetEffect::Boon }
}

fn counters(kind: &CounterKind) -> TargetEffect {
    match kind {
        CounterKind::M1M1 => TargetEffect::Shrink,
        CounterKind::Named(name) if name.eq_ignore_ascii_case("STUN") => TargetEffect::Stun,
        CounterKind::Named(name) if name.eq_ignore_ascii_case("RAD") => TargetEffect::Mill,
        _ if kind.pt_delta().is_some_and(|(p, t)| p < 0 || t < 0) => TargetEffect::Shrink,
        _ => TargetEffect::Boon,
    }
}

fn moved(origin: Option<&[Zone]>, to: &Zone) -> TargetEffect {
    // 牌原来在坟场、放逐区、手里：回手是捞回来，不是把场上的弹走；进坟场也不是消灭
    let off_table = origin.is_some_and(|from| !from.is_empty() && !from.contains(&Zone::Battlefield) && !from.contains(&Zone::Stack));
    match to {
        Zone::Hand | Zone::Library if off_table => TargetEffect::Boon,
        Zone::Graveyard if off_table => TargetEffect::Other,
        Zone::Exile => TargetEffect::Exile,
        Zone::Hand | Zone::Library => TargetEffect::Bounce,
        Zone::Graveyard => TargetEffect::Destroy,
        // 从坟场回到战场（复活）、挪进战场：给自己的
        Zone::Battlefield => TargetEffect::Boon,
        _ => TargetEffect::Other,
    }
}

/// 给牌加的改动（静态、变形、效果）是害是益：夺控算偷，失去异能、减攻防算削弱，给关键字、加攻防算加持；只换颜色、类别的不算
fn modded(mods: &[Mod]) -> TargetEffect {
    let mut kind = TargetEffect::Other;
    for m in mods {
        kind = kind.max(match m {
            Mod::GainControl | Mod::GainControlMonarch => TargetEffect::Steal,
            Mod::RemoveAllAbilities | Mod::RemoveKeyword(_) => TargetEffect::Shrink,
            Mod::AddPower(n) | Mod::AddToughness(n) if negative(n) => TargetEffect::Shrink,
            Mod::AddKeyword(k) => keyword(k),
            Mod::Goad => TargetEffect::Tap,
            Mod::AddPower(_) | Mod::AddToughness(_) | Mod::SetPower(_) | Mod::SetToughness(_) | Mod::Grant(_) => TargetEffect::Boon,
            _ => TargetEffect::Other,
        });
    }
    kind
}

/// 给的关键字里，「不能阻挡」这种是拦住它，其余是好处
fn keyword(k: &Keyword) -> TargetEffect {
    if matches!(k, Keyword::CantBlock | Keyword::CantAttackKw | Keyword::CantAttackOrBlock | Keyword::CantAttackAlone { .. } | Keyword::CantBlockAlone) { TargetEffect::Lock } else { TargetEffect::Boon }
}

/// 造出来管着目标的那个效果（`Effect | RememberObjects$ Targeted`）是害是益：不能攻击／阻挡／起动／施放算限制，不能被阻挡、不能被指定算加持
fn ruled(statics: &[StaticAbility]) -> TargetEffect {
    let mut kind = TargetEffect::Other;
    for st in statics {
        kind = kind.max(match &st.def {
            StaticDef::Continuous { mods, .. } => modded(mods),
            StaticDef::CantAttack { .. } | StaticDef::CantBlock { .. } | StaticDef::CantBeCast { .. } | StaticDef::CantBeActivated { .. }
            | StaticDef::CantAttackUnless { .. } | StaticDef::CantAttackUnlessDefender { .. } => TargetEffect::Lock,
            // 逼它去攻击：身不由己，和横置一类
            StaticDef::MustAttack { .. } => TargetEffect::Tap,
            // 只写了阻挡者＝目标挡不了谁；写了攻击者＝目标不能被（某些生物）阻挡
            StaticDef::CantBlockBy { attacker: None, .. } => TargetEffect::Lock,
            StaticDef::CantBlockBy { .. } | StaticDef::MinMaxBlocker { .. } | StaticDef::CanAttackDefender { .. } | StaticDef::CantTarget { .. } | StaticDef::CombatDamageToughness { .. } => TargetEffect::Boon,
            _ => TargetEffect::Other,
        });
    }
    kind
}

/// 放逐之后（立刻，或到回合结束）又把牌放回战场：是闪现，不是解牌
fn comes_back(nodes: &[Node]) -> bool {
    let back = |origin: Option<&[Zone]>, to: &Zone| *to == Zone::Battlefield && origin.is_some_and(|from| from.contains(&Zone::Exile));
    nodes.iter().any(|node| match &node.effect {
        Effect::Move { who: Who::Defined(_), origin, to, .. } => back(origin.as_deref(), to),
        Effect::Tail(tail) => match tail.as_ref() {
            TailEffect::Move(m) => matches!(m.who, Who::Defined(_)) && back(m.origin.as_deref(), &m.to),
            _ => false,
        },
        Effect::Obj(obj) => matches!(obj.as_ref(), ObjEffect::MoveUnderYourControl { who: Who::Defined(_), .. }),
        Effect::Flow(flow) => match flow.as_ref() {
            FlowEffect::Delayed(d) => comes_back(&d.trigger.ability.nodes),
            FlowEffect::Branch { then, els, .. } => comes_back(then) || comes_back(els),
            _ => false,
        },
        _ => false,
    })
}

/// 一个效果节点作用在哪些目标位上、各算哪一类。外面只套了一层修饰的（「如果死去就放逐」「伤害不能被防止」……）看里面那个
fn classify(effect: &Effect, out: &mut Vec<(usize, TargetEffect)>) {
    let mut put = |who: &Who, kind: TargetEffect| {
        if let Who::Slot(i) = who {
            out.push((*i, kind));
        }
    };
    match effect {
        // 点名了别的来源（「你操控的目标生物对它造成伤害」）＝那只生物动手
        Effect::DealDamage { to, source, .. } => put(to, if source.is_some() { TargetEffect::Fight } else { TargetEffect::Damage }),
        Effect::Destroy { who } => put(who, TargetEffect::Destroy),
        Effect::Move { who, origin, to, .. } => put(who, moved(origin.as_deref(), to)),
        Effect::Pump { power, toughness, keywords, who, .. } => put(who, pump(power, toughness, keywords)),
        Effect::Animate { who, mods, .. } if mods.iter().any(|m| matches!(m, AnimateMod::Power(_) | AnimateMod::Toughness(_) | AnimateMod::Keyword(_))) => put(who, TargetEffect::Boon),
        Effect::Dig { who, to, rest_to, .. } if [to, rest_to].iter().any(|z| matches!(z, Zone::Graveyard | Zone::Exile)) => put(who, TargetEffect::Mill),
        Effect::PutCounter { kind, who, .. } => put(who, counters(kind)),
        Effect::Tap { who } => put(who, TargetEffect::Tap),
        Effect::Untap { who } | Effect::Regenerate { who } | Effect::Attach { who } | Effect::GainLife { who, .. } | Effect::Draw { who, .. } => put(who, TargetEffect::Boon),
        Effect::Mill { who, .. } => put(who, TargetEffect::Mill),
        Effect::LoseLife { who, .. } => put(who, TargetEffect::Drain),
        Effect::Discard { who, .. } => put(who, TargetEffect::Discard),
        Effect::Sacrifice { who, .. } => put(who, TargetEffect::Sacrifice),
        Effect::Obj(obj) => match obj.as_ref() {
            ObjEffect::GainControl { who, new_controller, .. } => put(who, if matches!(new_controller, None | Some(Who::Defined(Defined::You))) { TargetEffect::Steal } else { TargetEffect::Other }),
            ObjEffect::ExchangeControl { first, second, .. } => {
                first.iter().for_each(|who| put(who, TargetEffect::Steal));
                put(second, TargetEffect::Steal);
            }
            ObjEffect::Fight { first, second, .. } => first.iter().chain(second).for_each(|who| put(who, TargetEffect::Fight)),
            ObjEffect::Protection { who, .. } | ObjEffect::PreventDamage { who, .. } | ObjEffect::MoveUnderYourControl { who, .. } => put(who, TargetEffect::Boon),
            ObjEffect::AddTurn { who, .. } => put(who, TargetEffect::Boon),
            // 逼它去攻击：身不由己，和困住一类
            ObjEffect::Goad { who, stop: false, .. } => put(who, TargetEffect::Tap),
            ObjEffect::Debuff { who, .. } => put(who, TargetEffect::Shrink),
            _ => {}
        },
        Effect::Flow(flow) => match flow.as_ref() {
            FlowEffect::TapOrUntap { who } => put(who, TargetEffect::Tap),
            FlowEffect::RevealHand { who, look: false, .. } => put(who, TargetEffect::Discard),
            FlowEffect::CreateEffect(spec) => spec.remember.iter().chain(&spec.owner).for_each(|who| put(who, ruled(&spec.statics))),
            FlowEffect::Explore { who } | FlowEffect::Connive { who, .. } | FlowEffect::MultiplyCounter { who, .. } => put(who, TargetEffect::Boon),
            FlowEffect::LosesGame { who } => put(who, TargetEffect::Destroy),
            FlowEffect::DigUntil(d) if matches!(d.revealed_to, Zone::Graveyard | Zone::Exile) => put(&d.who, TargetEffect::Mill),
            // 分支、选项、掷硬币、重复：里面的照样读
            FlowEffect::Branch { then, els, .. } => inside(then.iter().chain(els), out),
            FlowEffect::GenericChoice { choices, .. } => inside(choices.iter().flatten(), out),
            FlowEffect::FlipCoin { win, lose, .. } => inside(win.iter().chain(lose), out),
            FlowEffect::RollDice { results, .. } => inside(results.iter().flat_map(|(_, _, nodes)| nodes), out),
            FlowEffect::RepeatEach { body, .. } | FlowEffect::Repeat { body, .. } => inside(body.iter(), out),
            FlowEffect::X(rare) => match rare.as_ref() {
                Flow3::Airbend { who, .. } => put(who, TargetEffect::Exile),
                Flow3::SkipTurns { who, .. } => put(who, TargetEffect::Tap),
                Flow3::HealDamage { who } | Flow3::RegenerateNow { who } | Flow3::RegenerateThen { who, .. } | Flow3::Endure { who, .. } => put(who, TargetEffect::Boon),
                Flow3::OpponentChooses { choices, .. } => inside(choices.iter().flatten(), out),
                _ => {}
            },
            _ => {}
        },
        Effect::Tail(tail) => match tail.as_ref() {
            TailEffect::Damage(d) => put(&d.to, TargetEffect::Damage),
            TailEffect::EachDamage { to, .. } => put(to, TargetEffect::Damage),
            TailEffect::Discard(d) => put(&d.who, TargetEffect::Discard),
            TailEffect::Move(m) => put(&m.who, moved(m.origin.as_deref(), &m.to)),
            TailEffect::Animate(a) => a.who.iter().for_each(|who| put(who, modded(&a.mods))),
            TailEffect::Dig(d) if [&d.to, &d.rest_to].iter().any(|z| matches!(z, Zone::Graveyard | Zone::Exile)) => put(&d.who, TargetEffect::Mill),
            // 清空他的手牌或坟场
            TailEffect::MoveAll(m) if m.to != Zone::Battlefield => {
                let kind = if m.from.contains(&Zone::Hand) { TargetEffect::Discard } else if m.to == Zone::Exile { TargetEffect::Exile } else { TargetEffect::Other };
                m.players.iter().for_each(|who| put(who, kind));
            }
            TailEffect::AttachObject { to, .. } => put(to, TargetEffect::Boon),
            TailEffect::SkipSteps { who, .. } | TailEffect::RemoveFromCombat { who, .. } => put(who, TargetEffect::Tap),
            // 从他手里（或连坟场一起）挑走一张
            TailEffect::Fetch(f) if f.from.contains(&Zone::Hand) && matches!(f.to, Zone::Exile | Zone::Graveyard | Zone::Library) => f.players.iter().for_each(|who| put(who, TargetEffect::Discard)),
            TailEffect::Suspect { who, on: false } | TailEffect::Earthbend { who, .. } => put(who, TargetEffect::Boon),
            TailEffect::Pump(p) => put(&p.who, pump(&p.power, &p.toughness, &p.keywords)),
            TailEffect::Counters(c) => put(&c.who, c.kinds.iter().map(|(k, _)| counters(k)).max().unwrap_or(TargetEffect::Boon)),
            _ => {}
        },
        Effect::Fxp(fxp) => match fxp.as_ref() {
            FxpEffect::Discard { who, .. } => put(who, TargetEffect::Discard),
            FxpEffect::SacrificeX { who, .. } => put(who, TargetEffect::Sacrifice),
            FxpEffect::DamageExcessTo { to, .. } => put(to, TargetEffect::Damage),
            FxpEffect::CountersPer { who, kind, .. } | FxpEffect::CountersUpTo { who, kind, .. } => put(who, counters(kind)),
            FxpEffect::Seq(list) => list.iter().for_each(|inner| classify(inner, out)),
            FxpEffect::KwChoice { inner, .. }
            | FxpEffect::KwRandom { inner, .. }
            | FxpEffect::ProtectionFromPlayers { inner, .. }
            | FxpEffect::LandwalkOf { inner, .. }
            | FxpEffect::Excess { inner, .. }
            | FxpEffect::Radiance { inner, .. }
            | FxpEffect::NoRegen { inner, .. }
            | FxpEffect::Placer { inner, .. }
            | FxpEffect::ExileDying { inner, .. }
            | FxpEffect::WithCounters { inner, .. }
            | FxpEffect::CopyMod { inner, .. }
            | FxpEffect::AttachToPlayer { inner, .. }
            | FxpEffect::ChooseFirst { inner, .. }
            | FxpEffect::AltDest { inner, .. }
            | FxpEffect::IfWouldDestroy { inner, .. } => classify(inner, out),
            FxpEffect::NoPrevent(inner) | FxpEffect::NoRedirect(inner) | FxpEffect::AsCombat(inner) | FxpEffect::Link(inner) => classify(inner, out),
            _ => {}
        },
        _ => {}
    }
}

fn inside<'a>(nodes: impl Iterator<Item = &'a Node>, out: &mut Vec<(usize, TargetEffect)>) {
    nodes.for_each(|node| classify(&node.effect, out));
}

/// 每个目标位各算哪一类（下标就是目标位）；没有节点作用在那一位上的给 Other
pub fn slot_effects(ability: &Ability) -> Vec<TargetEffect> {
    let mut out = vec![TargetEffect::Other; ability.slots.len()];
    let mut found = vec![];
    let blinks = comes_back(&ability.nodes);
    for node in &ability.nodes {
        classify(&node.effect, &mut found);
    }
    for (i, kind) in found {
        let kind = if blinks && kind == TargetEffect::Exile { TargetEffect::Boon } else { kind };
        if let Some(entry) = out.get_mut(i) {
            *entry = (*entry).max(kind);
        }
    }
    out
}

/// 挂到对手身上的灵气（该挂哪边由调用方判）做的是哪一类：夺控算偷，减攻防算削弱，不能攻击、阻挡算限制，其余（不能重置……）算困住。
/// 益处不算数（灵气给的「被结附的生物具有……」也可能是诅咒的一部分），至少是困住
pub fn curse_effect(def: &CardDef) -> TargetEffect {
    let locks = def.statics.iter().any(|st| matches!(ruled(std::slice::from_ref(st)), TargetEffect::Lock));
    ruled(&def.statics).max(if locks { TargetEffect::Lock } else { TargetEffect::Tap })
}

/// 来源本身的风味：有些牌的力量和颜色无关，艾德拉兹（类别是 Eldrazi，或带虚色）撕开空间，乌金吐的是幽灵火。
/// 其余照颜色走（界面按费用里的颜色挑属性）。
pub fn bolt_flavor(def: &CardDef) -> Option<&'static str> {
    if def.name.split(|c: char| !c.is_alphanumeric()).any(|word| word == "Ugin") {
        return Some("ugin");
    }
    if def.types.has_subtype("Eldrazi") || def.keywords.contains(&Keyword::Devoid) {
        return Some("eldrazi");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(script: &str) -> Vec<&'static str> {
        let def = CardDef::parse(script).expect("脚本读得进");
        slot_effects(def.spell.as_ref().expect("是咒语")).into_iter().map(TargetEffect::key).collect()
    }

    #[test]
    fn harm_and_boon_are_told_apart() {
        assert_eq!(kinds("Name:Lightning Bolt\nManaCost:R\nTypes:Instant\nA:SP$ DealDamage | ValidTgts$ Any | NumDmg$ 3 | SpellDescription$ x"), ["damage"]);
        assert_eq!(kinds("Name:Murder\nManaCost:1 B B\nTypes:Instant\nA:SP$ Destroy | ValidTgts$ Creature | SpellDescription$ x"), ["destroy"]);
        // 放逐＋那位操控者得生命：得生命不在目标位上，算放逐
        assert_eq!(kinds("Name:Swords to Plowshares\nManaCost:W\nTypes:Instant\nA:SP$ ChangeZone | ValidTgts$ Creature | Origin$ Battlefield | Destination$ Exile | SubAbility$ DBGainLife | SpellDescription$ x\nSVar:DBGainLife:DB$ GainLife | Defined$ TargetedController | LifeAmount$ 2"), ["exile"]);
        assert_eq!(kinds("Name:Giant Growth\nManaCost:G\nTypes:Instant\nA:SP$ Pump | ValidTgts$ Creature | NumAtt$ +3 | NumDef$ +3 | SpellDescription$ x"), ["boon"]);
        assert_eq!(kinds("Name:Grasp of Darkness\nManaCost:B B\nTypes:Instant\nA:SP$ Pump | ValidTgts$ Creature | IsCurse$ True | NumAtt$ -4 | NumDef$ -4 | SpellDescription$ x"), ["shrink"]);
        assert_eq!(kinds("Name:Unsummon\nManaCost:U\nTypes:Instant\nA:SP$ ChangeZone | ValidTgts$ Creature | Origin$ Battlefield | Destination$ Hand | SpellDescription$ x"), ["bounce"]);
        assert_eq!(kinds("Name:Diabolic Edict\nManaCost:1 B\nTypes:Instant\nA:SP$ Sacrifice | ValidTgts$ Player | SacValid$ Creature | SpellDescription$ x"), ["sacrifice"]);
        assert_eq!(kinds("Name:Duress\nManaCost:B\nTypes:Sorcery\nA:SP$ Discard | ValidTgts$ Opponent | Mode$ RevealYouChoose | DiscardValid$ Card.nonCreature+nonLand | NumCards$ 1 | SpellDescription$ x"), ["discard"]);
    }

    #[test]
    fn moves_counters_and_fights_are_sorted_by_what_happens() {
        // 从坟场捞回手不是弹回
        assert_eq!(kinds("Name:Raise Dead\nManaCost:B\nTypes:Sorcery\nA:SP$ ChangeZone | Origin$ Graveyard | Destination$ Hand | ValidTgts$ Creature.YouCtrl | SpellDescription$ x"), ["boon"]);
        assert_eq!(kinds("Name:Stunner\nManaCost:U\nTypes:Instant\nA:SP$ PutCounter | ValidTgts$ Creature | CounterType$ Stun | CounterNum$ 1 | SpellDescription$ x"), ["stun"]);
        assert_eq!(kinds("Name:Tome Scour\nManaCost:U\nTypes:Sorcery\nA:SP$ Mill | ValidTgts$ Player | NumCards$ 5 | SpellDescription$ x"), ["mill"]);
        assert_eq!(kinds("Name:Prey Upon\nManaCost:G\nTypes:Sorcery\nA:SP$ Pump | ValidTgts$ Creature.YouCtrl | SubAbility$ DBFight | SpellDescription$ x\nSVar:DBFight:DB$ Fight | Defined$ ParentTarget | ValidTgts$ Creature.YouDontCtrl"), ["fight", "fight"]);
    }

    #[test]
    fn locks_shapeshifts_and_blinks() {
        let effect = |line: &str| format!("Name:X\nManaCost:U\nTypes:Instant\nA:SP$ Effect | ValidTgts$ Creature | RememberObjects$ Targeted | StaticAbilities$ ST | SpellDescription$ x\nSVar:ST:{line} | Description$ x");
        assert_eq!(kinds(&effect("Mode$ CantBlock | ValidCard$ Card.IsRemembered")), ["lock"]);
        assert_eq!(kinds(&effect("Mode$ CantBlockBy | ValidAttacker$ Card.IsRemembered")), ["boon"]);
        assert_eq!(kinds("Name:Ovinize\nManaCost:1 U\nTypes:Instant\nA:SP$ Animate | ValidTgts$ Creature | Power$ 0 | Toughness$ 1 | RemoveAllAbilities$ True | SpellDescription$ x"), ["shrink"]);
        // 放逐了又回来：闪现，不是解牌
        assert_eq!(kinds("Name:Cloudshift\nManaCost:W\nTypes:Instant\nA:SP$ ChangeZone | ValidTgts$ Creature.YouCtrl | Origin$ Battlefield | Destination$ Exile | RememberChanged$ True | SubAbility$ DBReturn | SpellDescription$ x\nSVar:DBReturn:DB$ ChangeZone | Defined$ Remembered | Origin$ Exile | Destination$ Battlefield | GainControl$ True"), ["boon"]);
    }

    #[test]
    fn curses_say_what_they_do() {
        let of = |statics: &str| curse_effect(&CardDef::parse(&format!("Name:X\nManaCost:1 W\nTypes:Enchantment Aura\nK:Enchant:Creature\n{statics}")).unwrap()).key();
        assert_eq!(of("S:Mode$ CantAttack | ValidCard$ Creature.EnchantedBy | Description$ x"), "lock");
        assert_eq!(of("S:Mode$ Continuous | Affected$ Creature.EnchantedBy | AddPower$ -2 | AddToughness$ -2 | Description$ x"), "shrink");
        assert_eq!(of("S:Mode$ Continuous | Affected$ Creature.EnchantedBy | GainControl$ You | Description$ x"), "steal");
    }

    #[test]
    fn flavor_follows_the_source_not_its_color() {
        let ugin = CardDef::parse("Name:Ugin, the Ineffable\nManaCost:6\nTypes:Legendary Planeswalker Ugin\nLoyalty:4").unwrap();
        assert_eq!(bolt_flavor(&ugin), Some("ugin"));
        let eldrazi = CardDef::parse("Name:Thought-Knot Seer\nManaCost:3 C\nTypes:Creature Eldrazi\nPT:4/4").unwrap();
        assert_eq!(bolt_flavor(&eldrazi), Some("eldrazi"));
        let bolt = CardDef::parse("Name:Lightning Bolt\nManaCost:R\nTypes:Instant\nA:SP$ DealDamage | ValidTgts$ Any | NumDmg$ 3 | SpellDescription$ x").unwrap();
        assert_eq!(bolt_flavor(&bolt), None);
    }
}
