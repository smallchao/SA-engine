//! 施放／起动时的宣告（601.2b、602.2b）在编译层的表示：宣告哪些值、X 的上限、X 由别的数决定。
//!
//! 脚本写法：`Announce$ X`、`Announce$ Exiled`（一个名字，费用、目标数、效果按名字读它）、
//! `AnnounceType$ ChooseNumber | Min$ 0 | Max$ 5`、`AnnounceType$ Opponent`、`XMax$ …`。
//! 全部落进异能上的起动限制节点（card/activated/limits.rs 的 `ActRestrict`），咒语与起动式异能同一处；
//! 规则层只在 crate::casting::announce 读：先按宣告的值定下费用、目标数，再列举与校验。

use std::collections::BTreeMap;

use serde::Serialize;

use crate::card::ability::Amount;
use crate::card::activated::limits::ActRestrict;
use crate::card::cost::{Cost, CostPart};
use crate::card::script::Params;
use crate::card::Unsupported;

/// 宣告的一个值。选的值都是数（`Choices::announced` 里一项一个），宣告牌手时是牌手编号，宣告类别时是类别表里的序号。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum AnnounceKind {
    /// 一个数，记在这个名字下（「放逐几张牌」「横置几个生物」「多付几次」）；费用、目标数、效果都按名字读
    Number(String),
    /// 选一个 min..=max 的数，记成选过的数（`Count$ChosenNumber`）
    ChooseNumber { min: i32, max: i32 },
    /// 选一位对手，记成选过的牌手（`ChosenCtrl`）
    Opponent,
    /// 选一个生物类别，记成选过的类别；只在付了第 `optional` 个可选附加费用时宣告（没付就是空）
    CreatureType { optional: usize },
    /// 选一个生物类别（「作为附加费用，选一个生物类别」：必选，施放时宣告，601.2b）
    AnyCreatureType,
    /// 增幅 X 只能用各不相同的有色法术力付（纹章魔像）：宣告用哪几种颜色（WUBRG 的位集），X 就是颜色数
    ColorSet,
    /// 别的永久物给的「多付任意数量的法术力，进场时多带那么多 +1/+1 指示物」（合唱团，只在规则层生成）
    ExtraMana(crate::ids::ObjectId),
}

/// 这个名字是不是「宣告的数」（脚本预处理据此把它登记成结算时会被改写的名字）。
pub fn announced_names(line: &str) -> Vec<String> {
    line.split('|')
        .filter_map(|part| match part.trim().split_once('$') {
            Some(("Announce", v)) => Some(v),
            _ => None,
        })
        .flat_map(|v| v.split(',').map(|n| n.trim().to_string()).collect::<Vec<_>>())
        .filter(|n| !n.is_empty() && n != "X")
        .collect()
}

/// 读一行咒语／起动式异能上的宣告参数，并入 `r`。`mana_x`：法术力费用里有 X；`parts`：费用里法术力以外的部分
/// （只宣告 X 而费用里没有 X 时补一个「X 至少 0」的记号，施放／起动时就会问 X）。
pub fn take_announce(p: &mut Params, svars: &BTreeMap<String, String>, mana_x: bool, parts: &mut Vec<CostPart>, r: &mut ActRestrict) -> Result<(), Unsupported> {
    p.take("XAnnounceTitle");
    let title = p.take("AnnounceTitle");
    if let Some(v) = p.take("Announce") {
        for name in v.split(',').map(str::trim).filter(|n| !n.is_empty()) {
            if name == "X" {
                if !mana_x && !crate::casting::variable_costs::announces_x(&Cost { parts: parts.clone(), ..Cost::default() }) {
                    parts.push(CostPart::MinX(0));
                }
                continue;
            }
            if !svars.contains_key(name) {
                return Err(Unsupported(format!("宣告的 {name} 没有定义")));
            }
            r.announce.push(AnnounceKind::Number(name.to_string()));
        }
    }
    match p.peek("AnnounceType") {
        None => {}
        Some("ChooseNumber") => {
            p.take("AnnounceType");
            let num = |p: &mut Params, k: &str| -> Result<i32, Unsupported> { p.take(k).and_then(|v| v.trim().parse().ok()).ok_or_else(|| Unsupported(format!("宣告数字缺 {k}"))) };
            let (min, max) = (num(p, "Min")?, num(p, "Max")?);
            r.announce.push(AnnounceKind::ChooseNumber { min, max });
        }
        Some("Opponent") => {
            p.take("AnnounceType");
            r.announce.push(AnnounceKind::Opponent);
        }
        // 其余的（选类别……）留给效果自己读
        Some(_) => {}
    }
    // 问句只跟着宣告的数走：没有要宣告的数就不留（免得凭空多出一个限制节点）
    if r.announce.iter().any(|k| matches!(k, AnnounceKind::Number(_))) {
        r.announce_title = title.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    }
    if let Some(v) = p.take("XMax") {
        r.x_max = Some(Amount::parse(&v, svars)?);
    }
    // 宣告了别的值、费用里的 X 却是按它算出来的（「X 是那位对手的手牌数」「每个目标付 {R}」）：X 不由施放者选
    if mana_x && !r.announce.is_empty() {
        if svars.get("X").is_some_and(|b| !b.contains("xPaid")) {
            r.x_is = Some(Amount::parse("X", svars)?);
        }
    }
    Ok(())
}
