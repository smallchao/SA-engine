//! 点名的组合写法：`A & B`（并起来）、`Remembered.Creature`（点名的再按条件筛）、
//! `Valid Creature.YouCtrl`／`ValidGraveyard …`（某些区里所有符合条件的）。

use crate::card::ability::{parse_defined, Defined, Who};
use crate::card::effects::flow::MemRef;
use crate::card::filter::valid::ValidExpr;
use crate::card::Unsupported;
use crate::state::Zone;

/// 目标位落成「这一项的全部目标」：组合写法里嵌着的目标位不跟着模式拼接后移，用整项的目标才稳妥。
fn as_defined(w: Who) -> Defined {
    match w {
        Who::Defined(d) => d,
        Who::Slot(_) => Defined::Mem(MemRef::Targeted),
    }
}

/// 认得就返回 Some（可能是错误），不是这几种写法返回 None。
pub fn parse(d: &str, last_slot: Option<usize>) -> Option<Result<Defined, Unsupported>> {
    let d = d.trim();
    if d.contains(" & ") {
        let parts: Result<Vec<Defined>, Unsupported> = d.split(" & ").map(|x| parse_defined(x, last_slot).map(as_defined)).collect();
        return Some(parts.map(Defined::Union));
    }
    // 堆叠上的：咒语的牌，以及异能的替身（`Activated.OppCtrl`、`Triggered`）；写成 `Spell` 的只要咒语
    if let Some(v) = d.strip_prefix("ValidStack ") {
        return Some(stack_valid(v).map(|valid| Defined::X(Box::new(crate::card::filter::players_defined::XDefined::OnStack(valid)))));
    }
    for (prefix, zones) in [
        ("Valid ", vec![Zone::Battlefield]),
        ("ValidGraveyard ", vec![Zone::Graveyard]),
        ("ValidHand ", vec![Zone::Hand]),
        ("ValidExile ", vec![Zone::Exile]),
        ("ValidLibrary ", vec![Zone::Library]),
        ("ValidAll ", vec![Zone::Battlefield, Zone::Graveyard, Zone::Hand, Zone::Exile, Zone::Library, Zone::Stack]),
    ] {
        if let Some(v) = d.strip_prefix(prefix) {
            return Some(ValidExpr::parse(v).map(|valid| Defined::ValidIn { zones, valid }));
        }
    }
    // `Remembered.Creature`、`Targeted.nonVehicle`：点名的对象里符合条件的
    let (head, rest) = d.split_once('.')?;
    if head.is_empty() || head.contains(' ') || rest.is_empty() || head == "Player" {
        return None;
    }
    let inner = match parse_defined(head, last_slot) {
        Ok(w) => as_defined(w),
        // 还没有目标位可落（`DefinedDamagers$ Targeted.YouCtrl`）：整项的全部目标
        Err(_) if matches!(head, "Targeted" | "TargetedCard") => Defined::Mem(MemRef::Targeted),
        Err(e) => return Some(Err(e)),
    };
    // 牌手的属性（`You.descended`）不是这种写法
    if matches!(
        inner,
        Defined::You | Defined::Opponents | Defined::EachPlayer | Defined::ActivePlayer | Defined::TriggeredPlayer | Defined::TriggeredCardController | Defined::TargetedController(_) | Defined::TargetedOwner(_) | Defined::CtrlOf(_) | Defined::OwnerOf(_) | Defined::TriggeredDefendingPlayer
    ) {
        return None;
    }
    Some(ValidExpr::parse(&format!("Card.{rest}")).map(|v| Defined::Filtered(Box::new(inner), v)))
}

pub(crate) fn stack_valid(v: &str) -> Result<ValidExpr, Unsupported> {
    use crate::card::filter::players_defined::XProp;
    use crate::card::filter::valid::Prop;
    // 开头写异能种类的（`Triggered.OppCtrl`）：「Triggered」在一般筛选里是「触发它的那张牌」，这里先换成 Card 再补上异能种类
    let texts = crate::card::filter::players_defined::split_alts(v);
    let mut kinds = Vec::new();
    let mut rewritten = Vec::new();
    for text in &texts {
        let t = text.trim();
        let (head, rest) = t.split_once('.').map_or((t, ""), |(h, r)| (h, r));
        let kind = match head {
            "Activated" => Some(Some(true)),
            "Triggered" => Some(Some(false)),
            "Ability" => Some(None),
            _ => None,
        };
        kinds.push(kind);
        rewritten.push(match kind {
            Some(_) if rest.is_empty() => "Card".to_string(),
            Some(_) => format!("Card.{rest}"),
            None => t.to_string(),
        });
    }
    let mut valid = ValidExpr::parse(&rewritten.join(","))?;
    for ((alt, text), kind) in valid.alts.iter_mut().zip(&texts).zip(kinds) {
        if let Some(k) = kind {
            alt.props.insert(0, Prop::X(Box::new(XProp::OnStackAbility(k))));
        } else if text.trim().starts_with("Spell") {
            alt.props.push(Prop::Not(Box::new(Prop::X(Box::new(XProp::OnStackAbility(None))))));
        }
    }
    Ok(valid)
}
