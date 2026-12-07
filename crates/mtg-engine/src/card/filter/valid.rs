//! 筛选条件：`Creature.nonBlack+YouCtrl,Planeswalker` 这种写法。逗号＝或，点后面用 + 连起来的是且。
//! 这里只解析；对着局面判断在 rules::valid。

use serde::Serialize;

use crate::card::keyword::Keyword;
use crate::card::{CardType, Supertype, Unsupported};
use crate::mana::Color;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Cmp {
    Lt,
    Le,
    Eq,
    Ge,
    Gt,
    Ne,
}

impl Cmp {
    pub fn parse(s: &str) -> Option<Cmp> {
        Some(match s {
            "LT" => Cmp::Lt,
            "LE" => Cmp::Le,
            "EQ" => Cmp::Eq,
            "GE" => Cmp::Ge,
            "GT" => Cmp::Gt,
            "NE" => Cmp::Ne,
            _ => return None,
        })
    }

    pub fn test(self, a: i32, b: i32) -> bool {
        match self {
            Cmp::Lt => a < b,
            Cmp::Le => a <= b,
            Cmp::Eq => a == b,
            Cmp::Ge => a >= b,
            Cmp::Gt => a > b,
            Cmp::Ne => a != b,
        }
    }

    /// `GE1` → (Ge, 1)
    pub fn parse_with_number(s: &str) -> Option<(Cmp, i32)> {
        if s.len() < 3 {
            return None;
        }
        let (c, n) = s.split_at(2);
        Some((Cmp::parse(c)?, n.parse().ok()?))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Base {
    /// 任意牌（Card、Permanent、Spell 都归这里；Permanent 另加「在战场上」由调用处保证）
    Card,
    Permanent,
    Type(CardType),
    Subtype(String),
    Player,
    /// 任意目标：生物、牌手、鹏洛客、战役
    Any,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Prop {
    YouCtrl,
    OppCtrl,
    YouOwn,
    OppOwn,
    /// 就是来源自己（Card.Self）
    Itself,
    /// 不是来源自己
    Other,
    Type(CardType),
    NonType(CardType),
    Subtype(String),
    NonSubtype(String),
    Supertype(Supertype),
    NonSupertype(Supertype),
    Color(Color),
    NonColor(Color),
    Colorless,
    Multicolor,
    Attacking,
    Blocking,
    Tapped,
    Untapped,
    Token,
    NonToken,
    With(Keyword),
    Without(Keyword),
    Power(Cmp, i32),
    Toughness(Cmp, i32),
    Cmc(Cmp, i32),
    /// 被来源结附（来源是灵气）
    EnchantedBy,
    /// 被来源装备
    EquippedBy,
    /// 被来源结附或装备
    AttachedBy,
    /// 施放时付了增幅费用
    Kicked,
    /// 进攻中且没被阻挡（阻挡宣告之后）
    Unblocked,
    /// 能被传送上去（Beam me up 的费用；没被 `CantBeBeamedUp` 点名，内部写法 `beamable`）
    Beamable,
    /// 在它主人牌库顶
    TopLibrary,
    /// 取反（`!token`）
    Not(Box<Prop>),
    /// 牌手：就是你
    You,
    /// 牌手：你的对手
    Opponent,
    /// 看来源记忆的（记住的、选过的……）
    Mem(crate::card::effects::flow::MemProp),
    /// 关键字这一块的属性（交易了的、许了赠礼的……），见 card::kw_more
    Kw(crate::card::keyword::rare::KwProp),
    /// 看牌手关系的（由谁操控、指挥官、徽记……），见 card::seat
    Seat(crate::card::seat::SeatProp),
    /// 长尾写法（所在区、变量比较、对局史……），见 card::filter
    F(Box<crate::card::filter::props::FProp>),
    /// 筛选与点名这一块续补的写法（牌手属性、对局史、基础攻防……），见 card::filter_x
    X(Box<crate::card::filter::players_defined::XProp>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Alt {
    pub base: Base,
    pub props: Vec<Prop>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidExpr {
    pub alts: Vec<Alt>,
}

impl ValidExpr {
    /// 「来自某类的辟邪」的「某类」英文说法（`Hexproof from black`），界面据此出称呼和图标。认不出的写法返回 None。
    pub fn hexproof_quality(&self) -> Option<String> {
        use crate::card::filter::players_defined::XProp;
        use crate::card::filter::props::FProp;
        let [a] = self.alts.as_slice() else { return None };
        let word = match (&a.base, a.props.as_slice()) {
            (Base::Type(t), []) => match t {
                CardType::Artifact => "artifacts",
                CardType::Creature => "creatures",
                CardType::Enchantment => "enchantments",
                CardType::Planeswalker => "planeswalkers",
                CardType::Instant => "instants",
                CardType::Sorcery => "sorceries",
                _ => return None,
            },
            (Base::Card, [Prop::Color(c)]) => return Some(c.word().to_lowercase()),
            (Base::Card, [Prop::Multicolor]) => "multicolored",
            (Base::Card, [Prop::Not(p)]) if **p == Prop::Colorless => "each color",
            (Base::Card, [Prop::F(f)]) if matches!(**f, FProp::MonoColor) => "monocolored",
            (Base::Card, [Prop::X(x)]) => match **x {
                XProp::OnStackAbility(Some(true)) => "activated abilities",
                XProp::OnStackAbility(Some(false)) => "triggered abilities",
                XProp::SharesColorWithSource => "its colors",
                _ => return None,
            },
            _ => return None,
        };
        Some(word.to_string())
    }

    /// 每一种都只说咒语（「反有色咒语保护」，见 crate::card::keyword 的 protection_valid）。
    pub(crate) fn spells_only(&self) -> bool {
        use crate::card::filter::players_defined::XProp;
        !self.alts.is_empty() && self.alts.iter().all(|a| a.props.iter().any(|p| matches!(p, Prop::X(x) if matches!(**x, XProp::OnStackSpell))))
    }

    /// 每一种写法都点名了这个区（`Creature.inZoneGraveyard`）：「结附坟场里的生物牌」这类灵气的目标与合法结附在那个区
    pub fn names_zone(&self, z: crate::state::Zone) -> bool {
        !self.alts.is_empty()
            && self.alts.iter().all(|a| a.props.iter().any(|p| matches!(p, Prop::F(f) if matches!(**f, crate::card::filter::props::FProp::InZone(x) if x == z))))
    }

    /// 有一种写法就是「被指定的那张」（`TargetedCard.Self`）：Maelstrom Pulse 先空 Pump 挂目标，
    /// 再 `DestroyAll` 消灭被指定的和同名的：全体效果其实落在目标上。
    pub fn names_targeted(&self) -> bool {
        use crate::card::ability::{Defined, Who};
        use crate::card::effects::flow::MemRef;
        use crate::card::filter::props::FProp;
        self.alts.iter().any(|a| {
            a.props.iter().any(|p| matches!(p, Prop::F(f) if matches!(&**f, FProp::Rel { who: Who::Defined(Defined::Mem(MemRef::Targeted)), props } if props[..] == [Prop::Itself])))
        })
    }

    pub fn parse(s: &str) -> Result<ValidExpr, Unsupported> {
        if let Some(groups) = s.strip_prefix("EACH ") {
            return crate::card::filter::players_defined::parse_each(groups);
        }
        let mut alts = Vec::new();
        for part in crate::card::filter::players_defined::split_alts(s) {
            alts.push(parse_alt(part.trim())?);
        }
        Ok(ValidExpr { alts })
    }

    /// 只可能是牌手。
    pub fn is_players_only(&self) -> bool {
        self.alts.iter().all(|a| a.base == Base::Player)
    }

    pub fn allows_players(&self) -> bool {
        self.alts.iter().any(|a| matches!(a.base, Base::Player | Base::Any))
    }

    pub fn allows_cards(&self) -> bool {
        self.alts.iter().any(|a| a.base != Base::Player)
    }

    pub fn self_only() -> ValidExpr {
        ValidExpr { alts: vec![Alt { base: Base::Card, props: vec![Prop::Itself] }] }
    }

    /// 筛选只指向来源自己（`CARDNAME` / `Card.Self`）：用于战区外的自指费用（如从坟墓场将此牌置于牌库底）。
    pub fn is_self_only(&self) -> bool {
        !self.alts.is_empty() && self.alts.iter().all(|a| a.props.contains(&Prop::Itself))
    }
}

/// 首字母小写也认（`instant`）：Forge 比类别前先 `StringUtils.capitalize`（CardType.hasStringType），
/// 自制牌常这么写，官方牌与体检都按 Forge 的读法，引擎不能更严
fn capitalized(s: &str) -> std::borrow::Cow<'_, str> {
    match s.chars().next() {
        Some(c) if c.is_ascii_lowercase() => format!("{}{}", c.to_ascii_uppercase(), &s[1..]).into(),
        _ => s.into(),
    }
}

fn card_type(s: &str) -> Option<CardType> {
    Some(match capitalized(s).as_ref() {
        "Artifact" => CardType::Artifact,
        "Battle" => CardType::Battle,
        "Creature" => CardType::Creature,
        "Enchantment" => CardType::Enchantment,
        "Instant" => CardType::Instant,
        "Land" => CardType::Land,
        "Planeswalker" => CardType::Planeswalker,
        "Sorcery" => CardType::Sorcery,
        "Kindred" | "Tribal" => CardType::Kindred,
        _ => return None,
    })
}

fn supertype(s: &str) -> Option<Supertype> {
    Some(match capitalized(s).as_ref() {
        "Basic" => Supertype::Basic,
        "Legendary" => Supertype::Legendary,
        "Snow" => Supertype::Snow,
        "World" => Supertype::World,
        _ => return None,
    })
}

fn color(s: &str) -> Option<Color> {
    Some(match s {
        "White" => Color::W,
        "Blue" => Color::U,
        "Black" => Color::B,
        "Red" => Color::R,
        "Green" => Color::G,
        _ => None?,
    })
}

/// 综合规则里的子类别（取自 Forge 的类别表，data/subtypes.txt）。不在表里的词不当子类别，免得把 IsRemembered 这类属性误认。
fn is_word(s: &str) -> bool {
    is_subtype_word(s)
}

/// 是不是规则里的子类别（data/subtypes.txt），或者 DIY 牌登记过的自创类别（[`crate::card::diy_types`]）。
pub fn is_subtype_word(s: &str) -> bool {
    static SUBTYPES: std::sync::OnceLock<mtg_meter::HashSet<&'static str>> = std::sync::OnceLock::new();
    SUBTYPES.get_or_init(|| include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/data/subtypes.txt")).lines().map(str::trim).collect()).contains(s) || crate::card::diy_types::is_subtype(s)
}

fn parse_alt(s: &str) -> Result<Alt, Unsupported> {
    let (head, rest) = match s.split_once('.') {
        Some((h, r)) => (h, Some(r)),
        None => (s, None),
    };
    let mut props = Vec::new();
    let base = match head {
        "Card" | "Spell" => Base::Card,
        "Permanent" => Base::Permanent,
        "Player" => Base::Player,
        "Any" => Base::Any,
        "You" => {
            props.push(Prop::You);
            Base::Player
        }
        "Opponent" => {
            props.push(Prop::Opponent);
            Base::Player
        }
        h => match card_type(h) {
            Some(t) => Base::Type(t),
            None if is_word(h) => Base::Subtype(h.to_string()),
            // `Remembered.sameName`：开头是点名的对象，后面的属性以它为参照
            None if crate::card::filter::props::rel_head(h).is_some() => {
                let who = crate::card::filter::props::rel_head(h).expect("刚判过");
                let mut inner = Vec::new();
                for p in rest.unwrap_or("").split('+').filter(|p| !p.is_empty()) {
                    inner.push(parse_prop(p, &Base::Card).ok_or_else(|| Unsupported(format!("筛选条件 {p}")))?);
                }
                return Ok(Alt { base: Base::Card, props: vec![Prop::F(Box::new(crate::card::filter::props::FProp::Rel { who, props: inner }))] });
            }
            None => match crate::card::seat::parse_head(h).or_else(|| crate::card::filter::props::parse_head(h)).or_else(|| crate::card::filter::players_defined::parse_head(h)) {
                Some((b, ps)) => {
                    props.extend(ps);
                    b
                }
                None => return Err(Unsupported(format!("筛选条件 {s}"))),
            },
        },
    };
    if let Some(rest) = rest {
        for p in rest.split('+') {
            props.push(parse_prop(p, &base).ok_or_else(|| Unsupported(format!("筛选条件 {p}")))?);
        }
    }
    Ok(Alt { base, props })
}

fn parse_prop(p: &str, base: &Base) -> Option<Prop> {
    parse_prop_core(p, base).or_else(|| {
        if *base == Base::Player {
            return None;
        }
        Some(match p {
            "Kicked" => Prop::Kicked,
            _ if p.starts_with("without") && crate::card::filter::props::keyword_kind(&p["without".len()..]).is_some() =>Prop::Not(Box::new(Prop::F(Box::new(crate::card::filter::props::FProp::HasKind(crate::card::filter::props::keyword_kind(&p["without".len()..])?))))),
            // 换区就是新编号，「选过的那张」天然带时间戳
            "ChosenCardStrict" => Prop::Mem(crate::card::effects::flow::MemProp::IsChosenCard),
            "IsNotChosenType" => Prop::Not(Box::new(Prop::Mem(crate::card::effects::flow::MemProp::ChosenType))),
            "tokenCreated" => Prop::Token,
            "NotDefinedTargeted" => Prop::Not(Box::new(Prop::F(Box::new(crate::card::filter::props::FProp::DefinedTargeted)))),
            "NotDefinedTriggeredCard" => Prop::Not(Box::new(Prop::F(Box::new(crate::card::filter::props::parse("TriggeredCard", base)?)))),
            "StrictlySelf" => Prop::Itself,
            "nonColorless" => Prop::Not(Box::new(Prop::Colorless)),
            _ => match crate::card::filter::props::source_color(p) {
                Some(c) => Prop::Color(c),
                None => match crate::card::filter::props::parse(p, base) {
                    Some(f) => Prop::F(Box::new(f)),
                    None => crate::card::filter::players_defined::parse_card(p)?,
                },
            },
        })
    })
}

fn parse_prop_core(p: &str, base: &Base) -> Option<Prop> {
    if let Some(inner) = p.strip_prefix('!') {
        return parse_prop(inner, base).map(|x| Prop::Not(Box::new(x)));
    }
    if let Some(m) = crate::card::effects::flow::parse_mem_prop(p) {
        return Some(Prop::Mem(m));
    }
    if let Some(k) = crate::card::keyword::rare::parse_prop(p) {
        return Some(Prop::Kw(k));
    }
    if let Some(s) = crate::card::seat::parse_prop(p, *base == Base::Player) {
        return Some(Prop::Seat(s));
    }
    if *base == Base::Player {
        return match p {
            "You" => Some(Prop::You),
            // 「另一位牌手」：没有队伍时就是对手
            "Opponent" | "Other" => Some(Prop::Opponent),
            // 效果参数这一块的牌手属性（card::fxp）
            _ => crate::card::filter::players_defined::parse_player(p).or_else(|| crate::card::effects::params::player_prop(p)),
        };
    }
    // 为某件事记下的牌（`Card.NotedForX`，NoteCards$）
    if let Some(k) = p.strip_prefix("NotedFor").filter(|k| !k.is_empty()) {
        return Some(Prop::F(Box::new(crate::card::filter::props::FProp::Fxp(Box::new(crate::card::effects::params::FxpProp::NotedFor(k.to_string()))))));
    }
    Some(match p {
        "YouCtrl" => Prop::YouCtrl,
        "YouDontCtrl" => Prop::Not(Box::new(Prop::YouCtrl)),
        "YouDontOwn" => Prop::Not(Box::new(Prop::YouOwn)),
        "OppCtrl" => Prop::OppCtrl,
        "YouOwn" => Prop::YouOwn,
        "OppOwn" => Prop::OppOwn,
        "Self" => Prop::Itself,
        "Other" | "StrictlyOther" => Prop::Other,
        "attacking" => Prop::Attacking,
        "blocking" => Prop::Blocking,
        "tapped" => Prop::Tapped,
        "untapped" => Prop::Untapped,
        "token" => Prop::Token,
        "nonToken" => Prop::NonToken,
        "Colorless" | "colorless" => Prop::Colorless,
        "MultiColor" | "multicolor" => Prop::Multicolor,
        "EnchantedBy" => Prop::EnchantedBy,
        "EquippedBy" => Prop::EquippedBy,
        "AttachedBy" => Prop::AttachedBy,
        "kicked" => Prop::Kicked,
        "unblocked" => Prop::Unblocked,
        "beamable" => Prop::Beamable,
        "TopLibrary" => Prop::TopLibrary,
        _ => {
            if let Some(k) = p.strip_prefix("without") {
                return Keyword::parse_simple(k).or_else(|| crate::card::filter::props::marker_granted(k).then(|| Keyword::Marker(k.to_string()))).map(Prop::Without);
            }
            if let Some(k) = p.strip_prefix("with") {
                return Keyword::parse_simple(k).or_else(|| crate::card::filter::props::marker_granted(k).then(|| Keyword::Marker(k.to_string()))).map(Prop::With);
            }
            for (prefix, make) in [("power", Prop::Power as fn(Cmp, i32) -> Prop), ("toughness", Prop::Toughness), ("cmc", Prop::Cmc)] {
                if let Some(rest) = p.strip_prefix(prefix) {
                    let (c, n) = Cmp::parse_with_number(rest)?;
                    return Some(make(c, n));
                }
            }
            if let Some(rest) = p.strip_prefix("non") {
                if let Some(t) = card_type(rest) {
                    return Some(Prop::NonType(t));
                }
                if let Some(t) = supertype(rest) {
                    return Some(Prop::NonSupertype(t));
                }
                if let Some(c) = color(rest) {
                    return Some(Prop::NonColor(c));
                }
                if is_word(rest) {
                    return Some(Prop::NonSubtype(rest.to_string()));
                }
                return None;
            }
            if let Some(t) = card_type(p) {
                return Some(Prop::Type(t));
            }
            if let Some(t) = supertype(p) {
                return Some(Prop::Supertype(t));
            }
            if let Some(c) = color(p) {
                return Some(Prop::Color(c));
            }
            if is_word(p) {
                return Some(Prop::Subtype(p.to_string()));
            }
            return None;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_filters() {
        let v = ValidExpr::parse("Creature.nonBlack+YouCtrl,Planeswalker").unwrap();
        assert_eq!(v.alts.len(), 2);
        assert_eq!(v.alts[0].props, vec![Prop::NonColor(Color::B), Prop::YouCtrl]);
        assert_eq!(ValidExpr::parse("Creature.powerGE3").unwrap().alts[0].props, vec![Prop::Power(Cmp::Ge, 3)]);
        assert_eq!(ValidExpr::parse("Creature.withFlying").unwrap().alts[0].props, vec![Prop::With(Keyword::Flying)]);
        assert!(ValidExpr::parse("Opponent").unwrap().is_players_only());
        assert_eq!(ValidExpr::parse("Goblin.YouCtrl").unwrap().alts[0].base, Base::Subtype("Goblin".into()));
        assert!(ValidExpr::parse("Creature.IsFrobnicated").is_err());
        assert_eq!(ValidExpr::parse("Card.IsRemembered").unwrap().alts[0].props, vec![Prop::Mem(crate::card::effects::flow::MemProp::IsRemembered)]);
    }

    /// 自制牌常写小写类别（`K:Hexproof:instant`）；Forge 照认，引擎也得认
    #[test]
    fn lowercase_core_types_read_like_forge() {
        assert_eq!(ValidExpr::parse("instant").unwrap(), ValidExpr::parse("Instant").unwrap());
        assert_eq!(ValidExpr::parse("Card.sorcery").unwrap(), ValidExpr::parse("Card.Sorcery").unwrap());
        assert_eq!(ValidExpr::parse("creature.legendary").unwrap(), ValidExpr::parse("Creature.Legendary").unwrap());
    }
}
