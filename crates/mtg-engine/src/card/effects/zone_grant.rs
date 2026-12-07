//! 这一块的效果：把关键字给不在战场上的牌（「目标瞬间获得返照」「它获得延缓」「那个咒语获得死触与系命」，`PumpZone$`）。
//! 给堆叠上的永久物咒语的关键字，它结算成永久物后还在（规则层 src/statics/zone_chars.rs）。

use serde::Serialize;

use crate::card::ability::{parse_defined, parse_zones_opt, Defined, Effect, Who};
use crate::card::duration::Duration;
use crate::card::script::Params;
use crate::card::filter::valid::ValidExpr;
use crate::card::{Keyword, Unsupported};
use crate::state::Zone;

fn bad(s: impl Into<String>) -> Unsupported {
    Unsupported(s.into())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum StxEffect {
    /// 给这个区里的牌关键字：点名的（`who`），或这个区里全部符合的（`all`）。关键字可以为空（只取目标、只记住）
    ZonePump { who: Option<Who>, all: Option<ValidExpr>, zone: Zone, keywords: Vec<Keyword>, duration: Duration },
    /// 起动的牌手本回合不受这个来源的静态能力影响（`IgnoreEffectCost$` 给的特殊动作，crate::statics）
    IgnoreStatic,
    /// 反派抉择之后：「面对反派抉择时多面对一次」的，再来几次同样的抉择（crate::statics）
    VillainousAgain { choice: Box<crate::card::Effect>, chooser: Who },
}

impl StxEffect {
    pub(crate) fn shift(&mut self, offset: usize) {
        let StxEffect::ZonePump { who: Some(Who::Slot(i)), .. } = self else { return };
        *i += offset;
    }
}

/// 不在战场上的牌能拿到的关键字：返照、延缓，再加一般可以给的。
pub(crate) fn zone_keyword(k: &str) -> Result<Keyword, Unsupported> {
    let kw = Keyword::parse(k.trim())?;
    match kw {
        // 在坟场里用的（逃脱、涂香、永生、发掘、再演、和鸣、腐食）：规则层看这张牌此刻的特征值
        Keyword::Flashback(_)
        | Keyword::FlashbackOwnCost
        | Keyword::Suspend(..)
        | Keyword::Escape(_)
        | Keyword::Embalm(_)
        | Keyword::Eternalize(_)
        | Keyword::Unearth(_)
        | Keyword::Encore(_)
        | Keyword::Harmonize(_)
        | Keyword::Scavenge(_)
        // 在手里施放时读当前特征（cast_keywords）的：闪电战、跃迁、子嗣、伤亡；装备在战场上读当前特征
        // （炼金「它永久获得闪电战／装备 {1}……」）
        | Keyword::Blitz(_)
        | Keyword::Warp(_)
        | Keyword::Offspring(_)
        | Keyword::Casualty(_)
        | Keyword::CasualtyX
        | Keyword::Equip(_) => Ok(kw),
        _ => Keyword::parse_granted(k),
    }
}

/// `Pump`／`PumpAll` 带 `PumpZone$` 的（只写了战场的在预处理里拿掉，走普通增益）。
pub fn compile_zone_pump(api: &str, p: &mut Params, own_slot: Option<usize>, last_slot: Option<usize>) -> Result<Effect, Unsupported> {
    let zones = parse_zones_opt(p.take("PumpZone"))?.unwrap_or_default();
    let zone = match zones.as_slice() {
        [z @ (Zone::Graveyard | Zone::Exile | Zone::Hand | Zone::Library | Zone::Stack)] => *z,
        _ => return Err(bad("PumpZone 的区域")),
    };
    let duration = Duration::parse_or(p.take("Duration").as_deref(), Duration::EndOfTurn)?;
    for k in ["NumAtt", "NumDef"] {
        if p.take(k).is_some_and(|v| v.trim() != "0" && v.trim() != "+0") {
            return Err(bad("不在战场上的牌加攻防"));
        }
    }
    let keywords = match p.take("KW") {
        Some(list) => list.split('&').map(zone_keyword).collect::<Result<Vec<_>, _>>()?,
        None => vec![],
    };
    let (who, all) = if api == "PumpAll" {
        (None, Some(ValidExpr::parse(&p.take("ValidCards").ok_or_else(|| bad("PumpAll 缺 ValidCards"))?)?))
    } else {
        let who = match (own_slot, p.take("Defined")) {
            (Some(i), _) => Who::Slot(i),
            (None, Some(d)) => parse_defined(&d, last_slot)?,
            (None, None) => Who::Defined(Defined::Itself),
        };
        (Some(who), None)
    };
    Ok(Effect::Stx(Box::new(StxEffect::ZonePump { who, all, zone, keywords, duration })))
}

/// 群体的区内增益作用于哪些牌（「记住被增益的」用）。
pub fn zone_pumped_all(e: &StxEffect) -> Option<Who> {
    match e {
        StxEffect::ZonePump { all: Some(v), zone, .. } => Some(Who::Defined(Defined::ValidIn { zones: vec![*zone], valid: v.clone() })),
        _ => None,
    }
}
