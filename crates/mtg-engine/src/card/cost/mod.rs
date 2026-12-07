//! 起动费用与额外费用：`Cost$ 1 G T Sac<1/CARDNAME>` 这种写法。
//!
//! | 文件 | 管什么 |
//! |---|---|
//! | `announce` | 施放／起动时宣告的值（宣告数、选数、选对手）、X 的上限与由别的数决定的 X |
//! | `change` | 费用改变（加费、减费、另加费用） |
//! | `parts` | 主表之外的费用项 |

pub mod announce;
pub mod change;
pub mod parts;


use serde::Serialize;

use crate::card::filter::valid::ValidExpr;
use crate::card::{CounterKind, Unsupported};
use crate::mana::{Color, ManaCost};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum CostPart {
    /// 牺牲自己
    SacSelf,
    /// 牺牲 n 个符合条件的永久物（由付费者选）
    Sacrifice { n: u32, valid: ValidExpr },
    PayLife(u32),
    /// 从手里弃 n 张符合条件的牌（由付费者选）
    Discard { n: u32, valid: ValidExpr },
    /// 弃掉这张牌自己（循环）
    DiscardSelf,
    SubCounter { n: u32, kind: CounterKind },
    /// 移去 X 个指示物，X 在起动时宣告（忠诚异能的 −X）
    SubCounterX { kind: CounterKind },
    AddCounter { n: u32, kind: CounterKind },
    /// 从自己坟场放逐 n 张符合条件的牌（由付费者选）
    ExileFromGrave { n: u32, valid: ValidExpr },
    /// 把这张牌自己从它所在的区放逐（`ExileFromGrave<1/CARDNAME>`、`Exile<1/CARDNAME>`）
    ExileSelf,
    /// 放逐自己操控的 n 个符合条件的永久物
    Exile { n: u32, valid: ValidExpr },
    /// 从手里放逐 n 张符合条件的牌
    ExileFromHand { n: u32, valid: ValidExpr },
    /// 放逐自己牌库顶 n 张
    ExileFromTop(u32),
    /// 横置 n 个未横置的、自己操控的符合条件的永久物（不是 {T}，召唤失调的也行）
    TapType { n: u32, valid: ValidExpr },
    /// 把自己操控的 n 个符合条件的永久物移回手上
    Return { n: u32, valid: ValidExpr },
    ReturnSelf,
    /// 付 n 个能量指示物（107.14）
    PayEnergy(u32),
    /// 从手里展示 n 张符合条件的牌
    Reveal { n: u32, valid: ValidExpr },
    /// 展示这张牌自己（在手里）
    RevealSelf,
    /// 操练（exert）自己：它在你下一个重置步骤不重置（701.39）
    Exert,
    /// 磨自己 n 张
    Mill(u32),
    /// 来源对你造成 n 点伤害
    DamageYou(u32),
    /// 弃掉整手牌
    DiscardHand,
    /// 随机弃 n 张
    DiscardRandom(u32),
    /// 付费者抓 n 张（多见于「除非」费用）
    Draw(u32),
    /// 搜集证据 n：从坟场放逐总法术力值至少 n 的牌（701.59）
    CollectEvidence(u32),
    /// 从你操控的永久物与你坟场的牌里放逐 n 张符合的（合铸的材料）
    ExileCtrlOrGrave { n: u32, valid: ValidExpr },
    /// X 至少是 n（`XMin1`）
    MinX(u32),
    /// 数量到付费时才定的一项（`Sac<X/Creature>`、`PayLife<X>`），`base` 是数量为 1 的写法；
    /// `n` 为 None 是「全部」（`Sac<All/Land>`、`SubCounter<All/P1P1>`）。付之前由 Game::concrete_cost 落成具体数量
    Scaled { base: Box<CostPart>, n: Option<crate::card::Amount> },
    /// 「必须付」（`Mandatory`）：结算中途的费用闸门付得起就直接付，不问
    Mandatory,
    /// 费用这一块的长尾（card/cost/parts.rs）
    More(crate::card::cost::parts::MorePart),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Cost {
    pub mana: ManaCost,
    /// {T}
    pub tap: bool,
    /// {Q}
    pub untap: bool,
    pub parts: Vec<CostPart>,
}

impl Cost {
    pub fn parse(s: &str) -> Result<Cost, Unsupported> {
        let mut cost = Cost::default();
        let mut mana_tokens = Vec::new();
        for tok in tokens(s) {
            match tok.as_str() {
                "T" => cost.tap = true,
                "Mandatory" => cost.parts.push(CostPart::Mandatory),
                // `SubCounter<X1+/DREAM/NICKNAME>`：X 至少是 1
                t if t.contains("<X1+/") => {
                    cost.parts.push(CostPart::MinX(1));
                    cost.parts.push(parse_part(&t.replace("<X1+/", "<X/"))?);
                }
                t if t.starts_with("XMin") && t[4..].parse::<u32>().is_ok() => cost.parts.push(CostPart::MinX(t[4..].parse().unwrap_or(0))),
                "Q" => cost.untap = true,
                t if t.parse::<u32>().is_ok() || Color::from_symbol(t).is_some() || t == "C" || t == "X" || ManaCost::parse(t).is_ok() => mana_tokens.push(t.to_string()),
                t => cost.parts.push(parse_part(t)?),
            }
        }
        cost.mana = ManaCost::parse(&mana_tokens.join(" ")).map_err(Unsupported)?;
        // 选类别在施放完才问（card/cost/parts.rs）；同一笔费用里还要挑「所选类别」的牌时，类别改在施放时宣告（crate::casting::announce）
        if cost.parts.contains(&CostPart::More(crate::card::cost::parts::MorePart::ChooseCreatureType)) && cost.parts.len() > 1 {
            for p in cost.parts.iter_mut() {
                if *p == CostPart::More(crate::card::cost::parts::MorePart::ChooseCreatureType) {
                    *p = CostPart::More(crate::card::cost::parts::MorePart::AnnounceCreatureType);
                }
            }
        }
        Ok(cost)
    }

    /// 同一笔费用付 n 次（累积维持）。
    pub fn times(&self, n: u32) -> Cost {
        let m = &self.mana;
        let mana = ManaCost {
            generic: m.generic * n,
            colored: m.colored.map(|c| c * n),
            colorless: m.colorless * n,
            x: m.x * n,
            shards: (0..n).flat_map(|_| m.shards.iter().copied()).collect(),
            snow: m.snow * n,
            x_colors: m.x_colors.clone(),
            x_part: m.x_part * n,
            snow_any: m.snow_any,
        };
        let mut parts = Vec::new();
        for p in &self.parts {
            let scaled = match p {
                CostPart::PayLife(k) => CostPart::PayLife(k * n),
                CostPart::Sacrifice { n: k, valid } => CostPart::Sacrifice { n: k * n, valid: valid.clone() },
                CostPart::Discard { n: k, valid } => CostPart::Discard { n: k * n, valid: valid.clone() },
                CostPart::ExileFromGrave { n: k, valid } => CostPart::ExileFromGrave { n: k * n, valid: valid.clone() },
                CostPart::TapType { n: k, valid } => CostPart::TapType { n: k * n, valid: valid.clone() },
                CostPart::PayEnergy(k) => CostPart::PayEnergy(k * n),
                CostPart::Mill(k) => CostPart::Mill(k * n),
                CostPart::DamageYou(k) => CostPart::DamageYou(k * n),
                CostPart::Exile { n: k, valid } => CostPart::Exile { n: k * n, valid: valid.clone() },
                CostPart::ExileFromHand { n: k, valid } => CostPart::ExileFromHand { n: k * n, valid: valid.clone() },
                CostPart::Return { n: k, valid } => CostPart::Return { n: k * n, valid: valid.clone() },
                CostPart::Reveal { n: k, valid } => CostPart::Reveal { n: k * n, valid: valid.clone() },
                CostPart::ExileCtrlOrGrave { n: k, valid } => CostPart::ExileCtrlOrGrave { n: k * n, valid: valid.clone() },
                CostPart::SubCounter { n: k, kind } => CostPart::SubCounter { n: k * n, kind: kind.clone() },
                CostPart::AddCounter { n: k, kind } => CostPart::AddCounter { n: k * n, kind: kind.clone() },
                CostPart::ExileFromTop(k) => CostPart::ExileFromTop(k * n),
                CostPart::Draw(k) => CostPart::Draw(k * n),
                CostPart::DiscardRandom(k) => CostPart::DiscardRandom(k * n),
                CostPart::CollectEvidence(k) => CostPart::CollectEvidence(k * n),
                CostPart::More(m) if m.times(n).is_some() => CostPart::More(m.times(n).expect("刚查过")),
                other => {
                    for _ in 0..n {
                        parts.push(other.clone());
                    }
                    continue;
                }
            };
            if n > 0 {
                parts.push(scaled);
            }
        }
        Cost { mana, tap: self.tap, untap: self.untap, parts }
    }

    pub fn is_tap_only(&self) -> bool {
        self.tap && !self.untap && self.parts.is_empty() && self.mana == ManaCost::default()
    }

    /// 只要横置、外加付固定几点生命（初始市镇、法术力汇流的 `T PayLife<1>`）：返回要付的生命（纯横置＝0）。
    pub fn tap_and_life(&self) -> Option<u32> {
        if !self.tap || self.untap || self.mana != ManaCost::default() {
            return None;
        }
        self.parts.iter().try_fold(0, |n, p| match p {
            CostPart::PayLife(k) => Some(n + k),
            _ => None,
        })
    }
}

/// 按空格切，但尖括号里的空格不算（`Sac<1/Creature.Other/another creature>`）。
fn tokens(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0;
    for ch in s.chars() {
        match ch {
            '<' => {
                depth += 1;
                cur.push(ch);
            }
            '>' => {
                depth -= 1;
                cur.push(ch);
            }
            ' ' if depth == 0 => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn parse_part(t: &str) -> Result<CostPart, Unsupported> {
    let bad = || Unsupported(format!("费用 {t}"));
    if !t.contains('<') {
        return crate::card::cost::parts::parse_more(t, &[])?.ok_or_else(bad);
    }
    let (name, inner) = t.split_once('<').ok_or_else(bad)?;
    let inner = inner.strip_suffix('>').ok_or_else(bad)?;
    let fields: Vec<&str> = inner.split('/').collect();
    if name == "SubCounter" && fields.first() == Some(&"X") && fields.len() == 2 {
        return Ok(CostPart::SubCounterX { kind: CounterKind::parse(fields.get(1).ok_or_else(bad)?) });
    }
    // 数量是 X、SVar 或 All 的：先按数量 1 编，付费时再落成具体数量
    if let Some(first) = fields.first().filter(|f| f.parse::<u32>().is_err() && !f.is_empty()) {
        if let Some(part) = crate::card::cost::parts::scaled_part(name, first, &fields[1..])? {
            return Ok(part);
        }
    }
    // 「放逐你坟场（手上）所有的牌」`ExileFromGrave<1/All>`、「展示你的手牌」`Reveal<1/Hand>`：全部候选
    if matches!((name, fields.as_slice()), ("ExileFromGrave" | "ExileFromHand", ["1", "All"]) | ("Reveal", ["1", "Hand"])) {
        if let Some(part) = crate::card::cost::parts::scaled_part(name, "All", &["Card"])? {
            return Ok(part);
        }
    }
    // 长尾的费用项（card/cost/parts.rs）
    if let Some(m) = crate::card::cost::parts::parse_more(name, &fields)? {
        return Ok(m);
    }
    let n: u32 = fields.first().and_then(|f| f.parse().ok()).ok_or_else(bad)?;
    // 费用里的「或」用分号写（`Sac<1/Artifact;Creature/…>`）
    let valid = || -> Result<ValidExpr, Unsupported> { ValidExpr::parse(&fields.get(1).ok_or_else(bad)?.replace(';', ",")) };
    let is_self = fields.get(1).is_some_and(|f| matches!(*f, "CARDNAME" | "NICKNAME"));
    Ok(match name {
        "Sac" if is_self => CostPart::SacSelf,
        "Sac" => CostPart::Sacrifice { n, valid: valid()? },
        "Discard" if fields.get(1) == Some(&"Hand") => CostPart::DiscardHand,
        "Discard" if fields.get(1) == Some(&"Random") => CostPart::DiscardRandom(n),
        "ExileFromGrave" | "Exile" | "ExileFromHand" if is_self && n == 1 => CostPart::ExileSelf,
        "ExileFromGrave" => CostPart::ExileFromGrave { n, valid: valid()? },
        "Exile" => CostPart::Exile { n, valid: valid()? },
        "ExileFromHand" => CostPart::ExileFromHand { n, valid: valid()? },
        "ExileFromTop" => CostPart::ExileFromTop(n),
        "tapXType" => CostPart::TapType { n, valid: valid()? },
        "Return" if is_self => CostPart::ReturnSelf,
        "Return" => CostPart::Return { n, valid: valid()? },
        "PayEnergy" => CostPart::PayEnergy(n),
        "Reveal" if is_self => CostPart::RevealSelf,
        "Reveal" => CostPart::Reveal { n, valid: valid()? },
        "Exert" if is_self => CostPart::Exert,
        "Mill" => CostPart::Mill(n),
        "DamageYou" => CostPart::DamageYou(n),
        "Draw" if matches!(fields.get(1), None | Some(&"You")) => CostPart::Draw(n),
        "CollectEvidence" => CostPart::CollectEvidence(n),
        "ExileCtrlOrGrave" => CostPart::ExileCtrlOrGrave { n, valid: valid()? },
        "PayLife" => CostPart::PayLife(n),
        "Discard" if is_self => CostPart::DiscardSelf,
        "Discard" => match fields.get(1) {
            Some(&"Hand") | None => return Err(bad()),
            Some(_) => CostPart::Discard { n, valid: valid()? },
        },
        "SubCounter" => CostPart::SubCounter { n, kind: CounterKind::parse(fields.get(1).ok_or_else(bad)?) },
        // 第三段是「放到别的永久物上」
        "AddCounter" if fields.len() > 2 => return Err(bad()),
        "AddCounter" => CostPart::AddCounter { n, kind: CounterKind::parse(fields.get(1).ok_or_else(bad)?) },
        _ => return Err(bad()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_costs() {
        let c = Cost::parse("1 G T Sac<1/CARDNAME>").unwrap();
        assert_eq!(c.mana.generic, 1);
        assert!(c.tap);
        assert_eq!(c.parts, vec![CostPart::SacSelf]);
        let c = Cost::parse("Sac<1/Creature.Other/another creature>").unwrap();
        assert!(matches!(c.parts[0], CostPart::Sacrifice { n: 1, .. }));
        assert!(Cost::parse("T").unwrap().is_tap_only());
    }
}
