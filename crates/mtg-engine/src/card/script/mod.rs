//! 卡牌脚本的原始解析：行 → 字段，`Key$ Value | …` → 参数表。不做规则上的理解，那是 compile 的事。

pub mod copy_face;
pub mod errata;


use std::collections::BTreeMap;

use crate::card::Unsupported;

/// 一张牌脚本拆成的原始字段。
#[derive(Clone, Debug, Default)]
pub struct RawCard {
    pub name: String,
    pub mana_cost: String,
    pub types: String,
    pub pt: Option<String>,
    pub colors: Option<String>,
    pub keywords: Vec<String>,
    pub abilities: Vec<String>,
    pub triggers: Vec<String>,
    pub statics: Vec<String>,
    pub replacements: Vec<String>,
    pub svars: BTreeMap<String, String>,
    /// `AlternateMode:`（多面牌的形态，由 faces 模块处理）
    pub alternate_mode: Option<String>,
    /// `Loyalty:`（鹏洛客）
    pub loyalty: Option<String>,
    /// `Defense:`（战役）
    pub defense: Option<String>,
    /// `HandLifeModifier:`（先锋化身）
    pub hand_life: Option<String>,
    /// 游乐设施的亮灯数字（`Lights:4 5 6`）与变体亮灯（`Variant:A:Lights:2 6`）
    pub lights: Vec<u8>,
    pub light_variants: Vec<Vec<u8>>,
    /// `Oracle:` 规则叙述（颜色标识要数里面的法术力符号，903.4）
    pub oracle: String,
}

fn apply_raw_field(raw: &mut RawCard, key: &str, val: &str, has_name: &mut bool, has_types: &mut bool) -> Result<(), Unsupported> {
    match key {
        "Name" => {
            raw.name = val.to_string();
            *has_name = true;
        }
        "ManaCost" => raw.mana_cost = val.to_string(),
        "Types" => {
            raw.types = val.to_string();
            *has_types = true;
        }
        "PT" => raw.pt = Some(val.to_string()),
        "Colors" => raw.colors = Some(val.to_string()),
        "K" => raw.keywords.push(val.to_string()),
        "A" => raw.abilities.push(val.to_string()),
        "T" => raw.triggers.push(val.to_string()),
        "S" => raw.statics.push(val.to_string()),
        "R" => raw.replacements.push(val.to_string()),
        "SVar" => {
            let (name, body) = val.split_once(':').unwrap_or((val, ""));
            raw.svars.insert(name.trim().to_string(), body.trim().to_string());
        }
        "Oracle" => raw.oracle = val.to_string(),
        "Lights" => {
            raw.lights = val.split_whitespace().filter_map(|n| n.parse::<u8>().ok()).collect();
        }
        "DeckHints" | "DeckHas" | "DeckNeeds" | "AI" | "Text" | "FlavorName" | "MeldPair" | "Draft" | "DeckRule" | "SETCOLORID" => {}
        "AlternateMode" => raw.alternate_mode = Some(val.to_string()),
        "Loyalty" => raw.loyalty = Some(val.to_string()),
        "Defense" => raw.defense = Some(val.to_string()),
        "HandLifeModifier" => raw.hand_life = Some(val.to_string()),
        other => return Err(Unsupported(format!("脚本行 {other}"))),
    }
    Ok(())
}

impl RawCard {
    pub fn parse(text: &str) -> Result<RawCard, Unsupported> {
        let mut raw = RawCard::default();
        let mut has_name = false;
        let mut has_types = false;
        let mut first_variant_id: Option<String> = None;
        let mut first_variant_lines: Vec<(String, String)> = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, val)) = line.split_once(':') else {
                return Err(Unsupported(format!("读不懂的行 {line}")));
            };
            let val = val.trim();
            if key == "Variant" {
                // 游乐设施各版本的亮灯数字：`Variant:A:Lights:2 6`
                if let Some((_, rest)) = val.split_once(":Lights:") {
                    let nums: Vec<u8> = rest.split_whitespace().filter_map(|n| n.parse::<u8>().ok()).collect();
                    if !nums.is_empty() {
                        raw.light_variants.push(nums);
                    }
                } else if let Some((vid, rest)) = val.split_once(':') {
                    // 多变体牌（Unstable 如 Garbage Elemental）：先记住第一组变体的行
                    if first_variant_id.is_none() && vid != "UniversesWithin" {
                        first_variant_id = Some(vid.to_string());
                    }
                    if first_variant_id.as_deref() == Some(vid) {
                        if let Some((vk, vv)) = rest.split_once(':') {
                            first_variant_lines.push((vk.trim().to_string(), vv.trim().to_string()));
                        }
                    }
                }
                continue;
            }
            apply_raw_field(&mut raw, key, val, &mut has_name, &mut has_types)?;
        }
        // 多变体牌顶层写 `Oracle:<Unsupported Variant>` 时，采用第一组变体的内容
        if raw.oracle.trim() == "<Unsupported Variant>" && !first_variant_lines.is_empty() {
            for (vk, vv) in first_variant_lines {
                apply_raw_field(&mut raw, &vk, &vv, &mut has_name, &mut has_types)?;
            }
        }
        if !has_name {
            return Err(Unsupported("缺 Name".into()));
        }
        if !has_types {
            return Err(Unsupported("缺 Types".into()));
        }
        upstream_renames(&mut raw);
        same_name_as_each(&mut raw);
        assimilate(&mut raw)?;
        // 掷骰结果存进的名字（`ResultSVar$ Result`）写在异能行上时，SVar 表里没有它：补一个默认 0，
        // 并记下「这个名字结算时会被改写」（card::count 据此包成 Stored）
        let mut lines: Vec<String> = raw.abilities.iter().chain(&raw.triggers).chain(&raw.statics).chain(&raw.replacements).cloned().collect();
        lines.extend(raw.svars.values().cloned());
        if lines.iter().any(|l| l.contains("$ PutSticker")) {
            for n in ["StickerUniqueVowels", "StickersPlaced"] {
                raw.svars.entry(n.into()).or_insert_with(|| "Number$0".into());
                raw.svars.insert(format!("{n}\u{1}stored"), String::new());
            }
        }
        for l in lines {
            // 施放／起动时宣告的数（card/cost/announce.rs）：记在对象名下，费用与效果按名字读
            for n in crate::card::cost::announce::announced_names(&l) {
                if raw.svars.contains_key(&n) {
                    raw.svars.insert(format!("{n}\u{1}stored"), String::new());
                }
            }
            for part in l.split('|') {
                let names: Vec<String> = match part.trim().split_once('$') {
                    Some(("ResultSVar" | "ChosenSVar" | "OtherSVar", n)) => vec![n.trim().to_string()],
                    // 掷骰顺带记下的几个数（card/effects/flow_rare.rs 的 DiceMore）
                    Some(("EvenOddResults", _)) => vec!["EvenResults".into(), "OddResults".into()],
                    Some(("DifferentResults", _)) => vec!["DifferentResults".into()],
                    Some(("NoteDoubles", _)) => vec!["Doubles".into()],
                    Some(("MaxRollsResults", _)) => vec!["MaxRolls".into()],
                    // StoreSVar 写在异能行本身（闪电回声 `A:SP$ StoreSVar | SVar$ RhysticPaid`）：SVar 表里的值只是初值
                    Some(("SVar", n)) if l.contains("StoreSVar") => vec![n.trim().to_string()],
                    _ => vec![],
                };
                for n in names {
                    raw.svars.entry(n.clone()).or_insert_with(|| "Number$0".into());
                    raw.svars.insert(format!("{n}\u{1}stored"), String::new());
                }
            }
        }
        Ok(raw)
    }
}

/// Forge 上游只是改了名字的写法。
fn upstream_renames(raw: &mut RawCard) {
    for line in raw.abilities.iter_mut().chain(raw.svars.values_mut()).chain(raw.statics.iter_mut()) {
        if line.contains("RememberSearcher$") {
            *line = line.replace("RememberSearcher$", "RememberSearched$");
        }
        if line.contains("Mode$ CantBeBeamedUp") {
            // 这条只是限定「用 Beam me up 施放」，CantBeBeamedUp 本身就只管这个
            *line = line.replace(" | ValidSA$ Spell.KeywordSource", "");
        }
        if line.contains("Mode$ ForetellAnyTurn") {
            *line = line.replace("Mode$ ForetellAnyTurn | ValidPlayer$ You", "Mode$ Continuous | Affected$ You | AddKeyword$ Foretell on any player's turn");
        }
    }
}

/// `ChangeZone | SameNameAsEach$ …`（上游 10-27 起的写法）：对每个点名的牌搜一张同名的。
/// 拆回「逐个选、最后一起放」：选牌时名字要对得上，放的时候才算搜寻。
fn same_name_as_each(raw: &mut RawCard) {
    let rewrite = |line: &str| -> Option<(String, String, String, Option<String>)> {
        if !line.contains("SameNameAsEach$") {
            return None;
        }
        let parts: Vec<&str> = line.split('|').map(str::trim).collect();
        let val = |k: &str| parts.iter().find_map(|p| p.strip_prefix(k).map(|v| v.trim().to_string()));
        let head = parts[0].split_once('$')?.0.trim().to_string();
        let each = val("SameNameAsEach$")?;
        let kind = val("ChangeType$").unwrap_or_else(|| "Card".into());
        let dest = val("Destination$")?;
        let targeted = parts.iter().any(|p| p.starts_with("ValidTgts$"));
        let repeat = match each.strip_prefix("Valid ") {
            Some(v) => format!("RepeatCards$ {v} | Zone$ Battlefield"),
            None if each == "ChosenCard" => "RepeatCards$ Card.ChosenCard | Zone$ Battlefield".to_string(),
            None => return None,
        };
        let keep: Vec<&str> = parts[1..].iter().copied().filter(|p| !["Origin$", "Destination$", "ChangeType$", "SameNameAsEach$", "Tapped$", "GainControl$"].iter().any(|k| p.starts_with(k))).collect();
        let main = format!("{head}$ RepeatEach | {repeat} | RepeatSubAbility$ SameNameSearch | SubAbility$ SameNamePut | {}", keep.join(" | "));
        let (lib, own) = if targeted { ("TargetedPlayer", "TargetedPlayerOwn") } else { ("You", "YouOwn") };
        let search = format!("DB$ ChooseCard | ChoiceZone$ Library | QuasiLibrarySearch$ {lib} | Choices$ {kind}.{own}+!IsImprinted+sharesNameWith Remembered | ImprintChosen$ True | ChoiceTitle$ You may choose a card with the same name");
        let mut put = format!("DB$ ChangeZone | Defined$ Imprinted | Origin$ Library | Destination$ {dest} | Searched$ True | StackDescription$ None");
        for k in ["Tapped$", "GainControl$"] {
            if let Some(v) = val(k) {
                put.push_str(&format!(" | {k} {v}"));
            }
        }
        let shuffle = if targeted {
            put.push_str(" | SubAbility$ SameNameShuffle");
            Some("DB$ Shuffle | Defined$ ParentTarget | StackDescription$ None".to_string())
        } else {
            put.push_str(" | Shuffle$ True");
            None
        };
        Some((main, search, put, shuffle))
    };
    let mut added = None;
    for line in raw.abilities.iter_mut().chain(raw.svars.values_mut()) {
        if let Some((main, search, put, shuffle)) = rewrite(line) {
            *line = main;
            added = Some((search, put, shuffle));
        }
    }
    if let Some((search, put, shuffle)) = added {
        raw.svars.insert("SameNameSearch".into(), search);
        raw.svars.insert("SameNamePut".into(), put);
        if let Some(s) = shuffle {
            raw.svars.insert("SameNameShuffle".into(), s);
        }
    }
}

/// 同化（星际迷航，`DB$ Assimilate`）：「在你的操控下放进战场，上面有一个 +1/+1 指示物；它是博格人神器生物，
/// 失去其他生物类别」。坟场、放逐区里的牌落成一次换区：类别改动随进场套上（StaticEffect$），进场触发就看得见它是神器。
/// 战场上的永久物只换操控者、原地改类别：那种写法还没有牌用，不收。
const ASSIMILATE_ANIMATE: &str = "AssimilateAnimate";

fn assimilate(raw: &mut RawCard) -> Result<(), Unsupported> {
    let rewrite = |line: &str| -> Result<Option<String>, Unsupported> {
        let mut parts: Vec<String> = line.split('|').map(|p| p.trim().to_string()).collect();
        let Some(head) = parts.first().and_then(|h| h.split_once('$')).filter(|(_, api)| api.trim() == "Assimilate").map(|(k, _)| k.trim().to_string()) else {
            return Ok(None);
        };
        let zone = parts.iter().find_map(|p| p.strip_prefix("TgtZone$").map(|z| z.trim().to_string()));
        let targeted = parts.iter().any(|p| p.starts_with("ValidTgts$"));
        let origin = match zone {
            Some(z) if !z.split(',').any(|z| z.trim() == "Battlefield") => z,
            Some(_) => return Err(Unsupported("同化战场上的永久物".into())),
            None if targeted => return Err(Unsupported("同化战场上的永久物".into())),
            None => "Graveyard,Exile".into(),
        };
        parts.retain(|p| !p.starts_with("TgtZone$"));
        parts[0] = format!("{head}$ ChangeZone | Origin$ {origin} | Destination$ Battlefield | GainControl$ True | WithCountersType$ P1P1 | StaticEffect$ {ASSIMILATE_ANIMATE}");
        Ok(Some(parts.join(" | ")))
    };
    let mut hit = false;
    for line in raw.abilities.iter_mut().chain(raw.svars.values_mut()) {
        if let Some(l) = rewrite(line)? {
            *line = l;
            hit = true;
        }
    }
    if hit {
        raw.svars.insert(
            ASSIMILATE_ANIMATE.into(),
            "Mode$ Continuous | Affected$ Card.IsRemembered | AddType$ Artifact & Creature & Borg | RemoveCreatureTypes$ True".into(),
        );
    }
    Ok(())
}

/// `SP$ DealDamage | ValidTgts$ Any | NumDmg$ 3` 这种参数表。
/// 用 [`Params::take`] 取走认识的参数，最后 [`Params::finish`] 检查有没有剩下不认识的，剩下就整张牌不支持。
#[derive(Clone, Debug)]
pub struct Params {
    map: BTreeMap<String, String>,
}

impl Params {
    pub fn parse(line: &str) -> Result<Params, Unsupported> {
        let mut map = BTreeMap::new();
        for part in line.split('|') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            let Some((k, v)) = part.split_once('$') else {
                // 漏写键名的说明文字（`| This creature gets +X/+0…`、`ValidTgtsDesc# …`）：Forge 也不读，跳过
                if part.contains(' ') {
                    continue;
                }
                return Err(Unsupported(format!("参数 {part}")));
            };
            map.insert(k.trim().to_string(), v.trim().to_string());
        }
        Ok(Params { map })
    }

    pub fn take(&mut self, key: &str) -> Option<String> {
        self.map.remove(key)
    }

    pub fn peek(&self, key: &str) -> Option<&str> {
        self.map.get(key).map(String::as_str)
    }

    /// 布尔参数（`Tapped$ True`）。
    pub fn flag(&mut self, key: &str) -> bool {
        self.take(key).is_some_and(|v| v.eq_ignore_ascii_case("true"))
    }

    /// 把除 `keep` 以外的参数整体拿走，另成一张表（延迟触发：剩下的就是一条触发的定义）。
    pub fn split_off_except(&mut self, keep: &[&str]) -> Params {
        let (kept, rest): (BTreeMap<_, _>, BTreeMap<_, _>) = std::mem::take(&mut self.map).into_iter().partition(|(k, _)| keep.contains(&k.as_str()));
        self.map = kept;
        Params { map: rest }
    }

    /// 放进一个参数（预处理改写脚本时用）。
    pub fn map_insert(&mut self, key: &str, value: &str) {
        self.map.insert(key.to_string(), value.to_string());
    }

    /// 还原成 `K$ V | …` 一行。
    pub fn to_line(&self) -> String {
        self.map.iter().map(|(k, v)| format!("{k}$ {v}")).collect::<Vec<_>>().join(" | ")
    }

    /// 还剩不认识的参数就判不支持。
    pub fn finish(self, what: &str) -> Result<(), Unsupported> {
        for k in self.map.keys() {
            if !is_cosmetic(k) {
                return Err(Unsupported(format!("{what} 的参数 {k}")));
            }
        }
        Ok(())
    }
}

/// 只影响提示、描述、AI 的参数，规则上可以不管。
fn is_cosmetic(key: &str) -> bool {
    key.starts_with("AI")
        || matches!(
            key,
            "SpellDescription"
                | "StackDescription"
                | "TgtPrompt"
                | "TriggerDescription"
                | "Description"
                | "PrecostDesc"
                | "CostDesc"
                | "ValidTgtsDesc"
                | "ValidDescription"
                | "ChangeTypeDesc"
                | "Secondary"
                | "IsCurse"
                | "PlayerTurnDesc"
                | "TypeDescription"
                | "SpellDescriptionSuffix"
                | "Hidden"
                | "ReplacementDescription"
                | "Reveal"
                | "NonBasicSpell"
                // 「除非付费」那一支的说明文字（Undercity Plunder、Tibalt）
                | "OrString"
        )
}
