//! 规则本身规定了作用的指示物（122.1）：不靠哪张牌的异能，放上去就起作用。
//!
//! - 关键字指示物（122.1b）：给关键字（[`CounterKind::keyword`]，第 6 层由 statics::layer_mods 加上）；
//! - 护盾（122.1c）：将受到伤害或将被消灭时，改为移去一个护盾指示物；
//! - 眩晕（122.1d）：将被重置时，改为移去一个眩晕指示物；
//! - 终局（122.1g）：将从战场进坟场时，改为放逐；
//! - 磨练（指环王的刺叮、杜瓦林；Forge 规则内建）：武具上每个磨练指示物让佩带的生物得 +1/+0（第 7c 层）；
//! - 法力结（Wrath of Sod；Forge 规则内建）：失去其他异能、只是地，有「{T}：加一点此牌颜色的法术力」（第 4、6 层）；
//! - 忠诚、防御、传奇（史诗）、毒性、辐射各有各的出处（鹏洛客、战役、史诗、状态动作、辐射触发）；
//!   岁月（累积维持，keywords/effects.rs）、充电（日光，keywords/etb_more.rs）、+X/+Y（CounterKind::pt_delta）同理。
//!
//! 脚本里同一种指示物大小写不统一（`STUN` 与 `Stun` 都有），这里一律不分大小写认。
//! 新增这类指示物登记在这里，别在调用处手写名字。
//! 全卡池里「有牌放、却没有脚本读」的指示物都应该在这里或上面的出处有着落：
//! 审计 `cargo run --example counter_audit -- <cardsfolder>` 须只剩标记用的（被 ForgetCounter 等记住的）。

use mtg_meter::HashMap;

use crate::card::{CardType, CounterKind, Keyword};
use crate::ids::ObjectId;
use crate::state::{Game, Zone};
use crate::statics::layers::Characteristics;

pub(crate) const SHIELD: &str = "SHIELD";
pub(crate) const STUN: &str = "STUN";
pub(crate) const FINALITY: &str = "FINALITY";
pub(crate) const HONE: &str = "HONE";
pub(crate) const MANABOND: &str = "MANABOND";

/// 规则内建作用的指示物全表（审计按它认「有着落」）：关键字指示物另算（KEYWORD_COUNTERS），+X/+Y 按 pt_delta 认。
pub const RULE_COUNTERS: [&str; 15] = [
    SHIELD, STUN, FINALITY, HONE, MANABOND, "LOYALTY", "DEFENSE", "LORE", "POISON", "RAD", "ENERGY", "EXPERIENCE", "TIME", "AGE", "CHARGE",
];

/// 规则内建作用的指示物（含关键字指示物与 +X/+Y）。
pub fn is_rule_counter(name: &str) -> bool {
    let k = CounterKind::Named(name.to_ascii_uppercase());
    RULE_COUNTERS.iter().any(|r| r.eq_ignore_ascii_case(name)) || k.keyword_name().is_some() || k.pt_delta().is_some()
}

/// 法力结给的法术力异能：「{T}：加一点此牌颜色的法术力」（Forge 内建的写法，编译一次）。
fn manabond_mana() -> Option<crate::card::ManaAbility> {
    static M: std::sync::OnceLock<Option<crate::card::ManaAbility>> = std::sync::OnceLock::new();
    M.get_or_init(|| {
        let line = "AB$ ManaReflected | Cost$ T | Valid$ Defined.Self | ColorOrType$ Color | ReflectProperty$ Is | SpellDescription$ Add one mana of any of this card's colors.";
        match crate::card::activated::compile_ability_line(line, &Default::default()) {
            Ok(crate::card::activated::AbilityLine::Mana(m)) => Some(m),
            _ => None,
        }
    })
    .clone()
}

/// 关键字指示物（122.1b）：规则里的名单，按关键字的写法。
const KEYWORD_COUNTERS: [&str; 15] = [
    "Flying", "First Strike", "Double Strike", "Deathtouch", "Decayed", "Haste", "Hexproof", "Indestructible", "Lifelink", "Menace", "Reach", "Shadow", "Trample", "Vigilance", "Exalted",
];

impl CounterKind {
    /// 是不是这种具名指示物（不分大小写）。
    pub fn named_is(&self, name: &str) -> bool {
        matches!(self, CounterKind::Named(n) if n.eq_ignore_ascii_case(name))
    }

    /// 关键字指示物的关键字写法（`MENACE` → `Menace`，界面按它认关键字）；不是关键字指示物返回 None。
    pub fn keyword_name(&self) -> Option<&'static str> {
        let CounterKind::Named(n) = self else { return None };
        KEYWORD_COUNTERS.iter().copied().find(|k| k.eq_ignore_ascii_case(n))
    }

    /// 关键字指示物给的关键字。
    pub fn keyword(&self) -> Option<Keyword> {
        match self.keyword_name()? {
            // 凋零不在简单关键字表里（card/keyword/rare.rs）
            "Decayed" => Some(Keyword::Decayed),
            name => Keyword::parse_simple(name),
        }
    }
}

impl Game {
    /// 这个对象身上那种具名指示物（不分大小写），没有返回 None。
    fn rule_counter(&self, id: ObjectId, name: &str) -> Option<CounterKind> {
        self.obj(id).counters.iter().find(|(k, n)| **n > 0 && k.named_is(name)).map(|(k, _)| k.clone())
    }

    /// 有这种指示物就移去一个，返回 true（替代了原来的事）。
    fn spend_rule_counter(&mut self, id: ObjectId, name: &str) -> bool {
        let Some(kind) = self.rule_counter(id, name) else { return false };
        self.remove_counters(id, kind, 1);
        true
    }

    /// 眩晕（122.1d）：将被重置时，改为移去一个眩晕指示物。
    pub(crate) fn rc_stun_instead_of_untap(&mut self, id: ObjectId) -> bool {
        self.spend_rule_counter(id, STUN)
    }

    /// 护盾（122.1c）：永久物将受到伤害时，改为移去一个护盾指示物。是替代不是防止，「不能被防止」挡不住。
    pub(crate) fn rc_shield_instead_of_damage(&mut self, id: ObjectId) -> bool {
        self.is_on_battlefield(id) && self.spend_rule_counter(id, SHIELD)
    }

    /// 护盾（122.1c）：永久物将被消灭时，改为移去一个护盾指示物。不是重生，「不能重生」挡不住。
    pub(crate) fn rc_shield_instead_of_destroy(&mut self, id: ObjectId) -> bool {
        self.is_on_battlefield(id) && self.spend_rule_counter(id, SHIELD)
    }

    /// 终局（122.1g）：永久物将从战场进坟场时，改为放逐。
    pub(crate) fn rc_finality_exiles(&self, id: ObjectId, from: Zone, to: Zone) -> bool {
        from == Zone::Battlefield && to == Zone::Graveyard && self.rule_counter(id, FINALITY).is_some()
    }

    fn rule_counter_count(&self, id: ObjectId, name: &str) -> i32 {
        self.obj(id).counters.iter().filter(|(k, _)| k.named_is(name)).map(|(_, n)| (*n).max(0)).sum()
    }

    /// 磨练（第 7c 层）：武具上每个磨练指示物让佩带的生物得 +1/+0。
    pub(crate) fn rc_hone_power(&self, bf: &[ObjectId], cur: &mut HashMap<ObjectId, Characteristics>) {
        for &eq in bf {
            let n = self.rule_counter_count(eq, HONE);
            if n == 0 || !cur.get(&eq).is_some_and(|c| c.types.has_subtype("Equipment")) {
                continue;
            }
            let Some(host) = self.obj(eq).attached_to else { continue };
            if let Some(c) = cur.get_mut(&host).filter(|c| c.types.has(CardType::Creature)) {
                if let Some(p) = c.power.as_mut() {
                    *p = crate::statics::layers::pt_add(*p, n);
                }
            }
        }
    }

    /// 法力结（第 4 层）：只是地，去掉其他牌张类别与副类别。
    pub(crate) fn rc_manabond_types(&self, cur: &mut HashMap<ObjectId, Characteristics>) {
        for (id, c) in cur.iter_mut() {
            if self.rule_counter(*id, MANABOND).is_some() {
                c.types.types = vec![CardType::Land];
                c.types.subtypes.clear();
            }
        }
    }

    /// 法力结（第 6 层）：失去所有其他异能，获得「{T}：加一点此牌颜色的法术力」。
    pub(crate) fn rc_manabond_abilities(&self, cur: &mut HashMap<ObjectId, Characteristics>) {
        for (id, c) in cur.iter_mut() {
            if self.rule_counter(*id, MANABOND).is_none() {
                continue;
            }
            c.keywords.clear();
            c.granted.clear();
            c.gained_from.clear();
            c.abilities_removed = true;
            c.keep_mana = false;
            if let Some(m) = manabond_mana() {
                c.granted.push(crate::card::activated::Granted::Mana(m));
            }
        }
    }
}
