//! 堆叠项对每个目标位做的是什么：界面按它挑结算弹道的样子，伤人的照属性射一发（火球、墨烟、律法之光、虚空裂口），
//! 给自己加持的不射，只在目标身上亮一圈柔光。以前弹道不分敌我：给自己生物上保护也「轰」一下炸开，风味反了。
//!
//! 只读，不碰局面。一个目标位上有好几件事时取最「狠」的那件（剑化犁头：放逐＋那位操控者得生命，算放逐）；
//! 认不出的效果给 Other，界面照颜色走老样子。

use crate::card::ability::{Ability, Amount, Effect, Who};
use crate::card::{CardDef, CounterKind, Keyword};
use crate::state::Zone;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TargetEffect {
    // 按「狠」的程度从轻到重排：一个目标位上几件事取最后的那件
    Other,
    Boon,
    Tap,
    Bounce,
    Discard,
    Sacrifice,
    Drain,
    Shrink,
    Steal,
    Damage,
    Destroy,
    Exile,
}

impl TargetEffect {
    pub fn key(self) -> &'static str {
        match self {
            TargetEffect::Other => "other",
            TargetEffect::Boon => "boon",
            TargetEffect::Tap => "tap",
            TargetEffect::Bounce => "bounce",
            TargetEffect::Discard => "discard",
            TargetEffect::Sacrifice => "sacrifice",
            TargetEffect::Drain => "drain",
            TargetEffect::Shrink => "shrink",
            TargetEffect::Steal => "steal",
            TargetEffect::Damage => "damage",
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

fn pump(power: &Amount, toughness: &Amount) -> TargetEffect {
    if negative(power) || negative(toughness) { TargetEffect::Shrink } else { TargetEffect::Boon }
}

fn counters(kind: &CounterKind) -> TargetEffect {
    if *kind == CounterKind::M1M1 { TargetEffect::Shrink } else { TargetEffect::Boon }
}

fn moved(to: &Zone) -> TargetEffect {
    match to {
        Zone::Exile => TargetEffect::Exile,
        Zone::Hand | Zone::Library => TargetEffect::Bounce,
        Zone::Graveyard => TargetEffect::Destroy,
        // 从坟场回到战场（复活）、挪进战场：给自己的
        Zone::Battlefield => TargetEffect::Boon,
        _ => TargetEffect::Other,
    }
}

/// 一个效果节点作用在哪些目标位上、各算哪一类。外面只套了一层修饰的（「如果死去就放逐」「伤害不能被防止」……）看里面那个
fn classify(effect: &Effect, out: &mut Vec<(usize, TargetEffect)>) {
    use crate::card::effects::misc::TailEffect;
    use crate::card::effects::params::FxpEffect;
    let mut put = |who: &Who, kind: TargetEffect| {
        if let Who::Slot(i) = who {
            out.push((*i, kind));
        }
    };
    match effect {
        Effect::DealDamage { to, .. } => put(to, TargetEffect::Damage),
        Effect::Destroy { who } => put(who, TargetEffect::Destroy),
        Effect::Move { who, to, .. } => put(who, moved(to)),
        Effect::Pump { power, toughness, who, .. } => put(who, pump(power, toughness)),
        Effect::PutCounter { kind, who, .. } => put(who, counters(kind)),
        Effect::Tap { who } => put(who, TargetEffect::Tap),
        Effect::Untap { who } | Effect::Regenerate { who } | Effect::Attach { who } | Effect::GainLife { who, .. } => put(who, TargetEffect::Boon),
        Effect::LoseLife { who, .. } => put(who, TargetEffect::Drain),
        Effect::Discard { who, .. } => put(who, TargetEffect::Discard),
        Effect::Sacrifice { who, .. } => put(who, TargetEffect::Sacrifice),
        Effect::Obj(obj) => {
            if let crate::effects::objects::ObjEffect::GainControl { who, .. } = obj.as_ref() {
                put(who, TargetEffect::Steal);
            }
        }
        Effect::Tail(tail) => match tail.as_ref() {
            TailEffect::Damage(d) => put(&d.to, TargetEffect::Damage),
            TailEffect::EachDamage { to, .. } => put(to, TargetEffect::Damage),
            TailEffect::Discard(d) => put(&d.who, TargetEffect::Discard),
            TailEffect::Move(m) => put(&m.who, moved(&m.to)),
            TailEffect::Pump(p) => put(&p.who, pump(&p.power, &p.toughness)),
            TailEffect::Counters(c) => put(&c.who, if c.kinds.iter().any(|(k, _)| *k == CounterKind::M1M1) { TargetEffect::Shrink } else { TargetEffect::Boon }),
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

/// 每个目标位各算哪一类（下标就是目标位）；没有节点作用在那一位上的给 Other
pub fn slot_effects(ability: &Ability) -> Vec<TargetEffect> {
    let mut out = vec![TargetEffect::Other; ability.slots.len()];
    let mut found = vec![];
    for node in &ability.nodes {
        classify(&node.effect, &mut found);
    }
    for (i, kind) in found {
        if let Some(entry) = out.get_mut(i) {
            *entry = (*entry).max(kind);
        }
    }
    out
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
    fn flavor_follows_the_source_not_its_color() {
        let ugin = CardDef::parse("Name:Ugin, the Ineffable\nManaCost:6\nTypes:Legendary Planeswalker Ugin\nLoyalty:4").unwrap();
        assert_eq!(bolt_flavor(&ugin), Some("ugin"));
        let eldrazi = CardDef::parse("Name:Thought-Knot Seer\nManaCost:3 C\nTypes:Creature Eldrazi\nPT:4/4").unwrap();
        assert_eq!(bolt_flavor(&eldrazi), Some("eldrazi"));
        let bolt = CardDef::parse("Name:Lightning Bolt\nManaCost:R\nTypes:Instant\nA:SP$ DealDamage | ValidTgts$ Any | NumDmg$ 3 | SpellDescription$ x").unwrap();
        assert_eq!(bolt_flavor(&bolt), None);
    }
}
