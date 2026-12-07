//! 玩家自制牌（DIY）的别名读法：作者照牌面用语或别家工具的习惯写出来、Forge 脚本里却没有的词，
//! 在读牌之前换成 Forge 的写法。只有自制牌走这里（[`crate::card::salvage::read`]），官方牌不走。
//!
//! 现在认的别名（每加一种，往 [`SAMPLES`] 里补一张样张：桌面端体检拿它们当闸，样张报问题就是体检和引擎脱节）：
//! - 法术力值：`Creature.ManaValueLE3`、`Card.mvGE4` ＝ `cmcLE3`／`cmcGE4`；`Count$CardManaValue`、
//!   `Targeted$CardManaValue`、`TriggeredCardManaValue` ＝ `…CardManaCost`
//! - 触发次数：`TriggerLimit$ 1` ＝ `ActivationLimit$ 1`（`GameTriggerLimit$` 同理）
//! - 反某类保护照牌面写：`K:Protection from Goblins`、`K:Protection from artifacts`、
//!   `K:Protection from multicolored`、`K:Protection from white and from blue`
//!   ＝ `K:Protection:Goblin:Goblins` 那种带筛选的写法
//!
//! 换写法逐行进行、不增不减行，行号和作者的脚本对得上。

use crate::card::Keyword;

/// 换过写法的一处。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rewrite {
    /// 脚本里第几行（从 1 数）
    pub line: usize,
    /// 作者写的
    pub from: String,
    /// 引擎读的
    pub to: String,
}

/// 每种别名一张样张：（说明，脚本）。引擎必须整张读得进，体检必须不报问题。
pub const SAMPLES: [(&str, &str); 7] = [
    ("筛选里的 ManaValue", "Name:Dialect Sample A\nManaCost:1 B\nTypes:Sorcery\nA:SP$ Destroy | ValidTgts$ Creature.ManaValueLE3 | TgtPrompt$ Select target creature with mana value 3 or less | SpellDescription$ Destroy target creature with mana value 3 or less.\nOracle:Destroy target creature with mana value 3 or less."),
    ("筛选里的 mv 简写", "Name:Dialect Sample B\nManaCost:1 B\nTypes:Sorcery\nA:SP$ Destroy | ValidTgts$ Creature.YouDontCtrl+mvGE4 | TgtPrompt$ Select target creature you don't control with mana value 4 or greater | SpellDescription$ Destroy target creature you don't control with mana value 4 or greater.\nOracle:Destroy target creature you don't control with mana value 4 or greater."),
    ("计数里的 CardManaValue", "Name:Dialect Sample C\nManaCost:2 R\nTypes:Sorcery\nA:SP$ DealDamage | ValidTgts$ Creature | NumDmg$ X | SpellDescription$ CARDNAME deals damage to target creature equal to that creature's mana value.\nSVar:X:Targeted$CardManaValue\nOracle:Dialect Sample C deals damage to target creature equal to that creature's mana value."),
    ("触发上的 TriggerLimit", "Name:Dialect Sample D\nManaCost:1 U\nTypes:Creature Wizard\nPT:1/3\nT:Mode$ SpellCast | ValidCard$ Card.nonCreature | ValidActivatingPlayer$ You | TriggerZones$ Battlefield | TriggerLimit$ 1 | Execute$ TrigDraw | TriggerDescription$ Whenever you cast a noncreature spell, draw a card. This ability triggers only once each turn.\nSVar:TrigDraw:DB$ Draw | Defined$ You | NumCards$ 1\nOracle:Whenever you cast a noncreature spell, draw a card. This ability triggers only once each turn."),
    ("反生物类别保护", "Name:Dialect Sample E\nManaCost:1 W\nTypes:Creature Human Knight\nPT:2/2\nK:Protection from Goblins\nOracle:Protection from Goblins"),
    ("反牌张类别保护", "Name:Dialect Sample F\nManaCost:1 W\nTypes:Creature Human Knight\nPT:2/2\nK:Protection from artifacts\nOracle:Protection from artifacts"),
    ("反几样东西的保护", "Name:Dialect Sample G\nManaCost:1 W\nTypes:Creature Human Knight\nPT:2/2\nK:Protection from multicolored and from Dragons\nOracle:Protection from multicolored and from Dragons"),
];

const COMPARATORS: [&str; 6] = ["LE", "GE", "LT", "GT", "EQ", "NE"];

/// 把别名换成 Forge 的写法。返回换好的脚本（行数不变）和换过的地方。
pub fn normalize(script: &str) -> (String, Vec<Rewrite>) {
    let mut rewrites = Vec::new();
    let mut out: Vec<String> = Vec::new();
    for (index, raw) in script.lines().enumerate() {
        let fixed = rewrite_line(raw);
        if let Some(fixed) = &fixed {
            rewrites.push(Rewrite { line: index + 1, from: raw.trim().to_string(), to: fixed.trim().to_string() });
        }
        out.push(fixed.unwrap_or_else(|| raw.to_string()));
    }
    let mut text = out.join("\n");
    if script.ends_with('\n') {
        text.push('\n');
    }
    (text, rewrites)
}

/// 一行换过写法就返回新的一行；没什么可换的返回 `None`。
fn rewrite_line(raw: &str) -> Option<String> {
    let trimmed = raw.trim_start();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let indent = &raw[..raw.len() - trimmed.len()];
    let (key, value) = trimmed.split_once(':')?;
    let fixed = match key.trim() {
        "K" => protection(value).or_else(|| words(value))?,
        "A" | "T" | "S" | "R" => body(value)?,
        "SVar" => {
            let (name, rest) = value.split_once(':')?;
            format!("{name}:{}", body(rest)?)
        }
        _ => return None,
    };
    Some(format!("{indent}{key}:{fixed}"))
}

/// 说明文字、提示语这类给人看的参数：里面的词不动。
fn is_prose(key: &str) -> bool {
    key.ends_with("Description") || key.ends_with("Desc") || key.ends_with("Prompt") || key.ends_with("Message")
}

/// 一条规则（`参数$ 值 | 参数$ 值 …`）：换参数名的别名和值里的别名。
fn body(text: &str) -> Option<String> {
    let mut changed = false;
    let parts: Vec<String> = text
        .split('|')
        .map(|part| {
            let Some((key, value)) = part.split_once('$') else {
                return match words(part) {
                    Some(fixed) => {
                        changed = true;
                        fixed
                    }
                    None => part.to_string(),
                };
            };
            let name = key.trim();
            if is_prose(name) {
                return part.to_string();
            }
            let alias = match name {
                "TriggerLimit" => Some("ActivationLimit"),
                "GameTriggerLimit" => Some("GameActivationLimit"),
                _ => None,
            };
            let new_key = alias.map(|to| key.replacen(name, to, 1));
            let new_value = words(value);
            if new_key.is_none() && new_value.is_none() {
                return part.to_string();
            }
            changed = true;
            format!("{}${}", new_key.as_deref().unwrap_or(key), new_value.as_deref().unwrap_or(value))
        })
        .collect();
    changed.then(|| parts.join("|"))
}

/// 值里的「法术力值」别名：逐个词看。
fn words(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut changed = false;
    let mut before: Option<char> = None;
    let mut word = String::new();
    let mut flush = |word: &mut String, before: Option<char>, out: &mut String| {
        if word.is_empty() {
            return;
        }
        match mana_value_word(word, before) {
            Some(fixed) => {
                changed = true;
                out.push_str(&fixed);
            }
            None => out.push_str(word),
        }
        word.clear();
    };
    let mut last: Option<char> = None;
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            if word.is_empty() {
                before = last;
            }
            word.push(c);
        } else {
            flush(&mut word, before, &mut out);
            out.push(c);
        }
        last = Some(c);
    }
    flush(&mut word, before, &mut out);
    changed.then_some(out)
}

/// `before` 是这个词前面那个字符：筛选条件前面是 `.` 或 `+`。
fn mana_value_word(word: &str, before: Option<char>) -> Option<String> {
    if word.contains("CardManaValue") {
        return Some(word.replace("CardManaValue", "CardManaCost"));
    }
    if !matches!(before, Some('.' | '+')) {
        return None;
    }
    let lower = word.to_ascii_lowercase();
    if lower.starts_with("manavalue") {
        return Some(format!("cmc{}", &word[9..]));
    }
    if lower.starts_with("mv") && COMPARATORS.iter().any(|cmp| word[2..].starts_with(cmp)) {
        return Some(format!("cmc{}", &word[2..]));
    }
    None
}

fn creature_type(word: &str) -> Option<&'static str> {
    let lower = word.to_lowercase();
    let mut candidates = vec![lower.clone()];
    if let Some(stem) = lower.strip_suffix("ies") {
        candidates.push(format!("{stem}y"));
        candidates.push(format!("{stem}ie"));
    }
    if let Some(stem) = lower.strip_suffix("ves") {
        candidates.push(format!("{stem}f"));
        candidates.push(format!("{stem}fe"));
    }
    if let Some(stem) = lower.strip_suffix("es") {
        candidates.push(stem.to_string());
    }
    if let Some(stem) = lower.strip_suffix('s') {
        candidates.push(stem.to_string());
    }
    let types = crate::effects::choice::creature_types();
    candidates.iter().find_map(|candidate| types.iter().copied().find(|t| t.to_lowercase() == *candidate))
}

/// 「反……保护」里的一样东西 → 筛选写法。
fn protection_item(item: &str) -> Option<String> {
    let lower = item.to_lowercase();
    Some(
        match lower.as_str() {
            "white" => "Card.White",
            "blue" => "Card.Blue",
            "black" => "Card.Black",
            "red" => "Card.Red",
            "green" => "Card.Green",
            "multicolored" | "multicolor" => "Card.MultiColor",
            "monocolored" | "monocolor" => "Card.MonoColor",
            "colorless" => "Card.Colorless",
            "artifacts" | "artifact" => "Artifact",
            "creatures" | "creature" => "Creature",
            "enchantments" | "enchantment" => "Enchantment",
            "instants" | "instant" => "Instant",
            "sorceries" | "sorcery" => "Sorcery",
            "lands" | "land" => "Land",
            "planeswalkers" | "planeswalker" => "Planeswalker",
            "battles" | "battle" => "Battle",
            _ => return creature_type(item).map(str::to_string),
        }
        .to_string(),
    )
}

/// `Protection from Goblins` → `Protection:Goblin:Goblins`。引擎本来就认的（反某色、反一切……）不动。
fn protection(value: &str) -> Option<String> {
    let text = value.trim();
    let head = text.get(..16)?;
    if !head.eq_ignore_ascii_case("Protection from ") || Keyword::parse(text).is_ok() {
        return None;
    }
    let what = text[16..].trim();
    let listed = what.replace(", and from ", ",").replace(" and from ", ",").replace(", from ", ",").replace(", and ", ",").replace(" and ", ",").replace(" or ", ",");
    let items: Option<Vec<String>> = listed.split(',').map(str::trim).filter(|item| !item.is_empty()).map(protection_item).collect();
    let items = items.filter(|items| !items.is_empty())?;
    let fixed = format!("Protection:{}:{what}", items.join(","));
    Keyword::parse(&fixed).is_ok().then_some(fixed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::CardDef;

    fn line(text: &str) -> String {
        normalize(text).0
    }

    #[test]
    fn every_sample_reads_whole_after_normalizing() {
        for (what, script) in SAMPLES {
            let (text, rewrites) = normalize(script);
            assert!(!rewrites.is_empty(), "{what}：样张里没有别名");
            assert_eq!(text.lines().count(), script.lines().count(), "{what}：行数变了");
            if let Err(e) = CardDef::parse(&text) {
                panic!("{what}：换完写法引擎还是读不了（{}）\n{text}", e.0);
            }
            assert!(CardDef::parse(script).is_err(), "{what}：引擎已经直接认这种写法了，把样张和别名一起撤掉");
        }
    }

    #[test]
    fn mana_value_words_become_cmc() {
        assert_eq!(line("A:SP$ Destroy | ValidTgts$ Creature.ManaValueLE3"), "A:SP$ Destroy | ValidTgts$ Creature.cmcLE3");
        assert_eq!(line("A:SP$ Destroy | ValidTgts$ Creature.YouCtrl+mvGE4,Artifact.manaValueEQ1"), "A:SP$ Destroy | ValidTgts$ Creature.YouCtrl+cmcGE4,Artifact.cmcEQ1");
        assert_eq!(line("SVar:X:Count$CardManaValue"), "SVar:X:Count$CardManaCost");
        assert_eq!(line("SVar:X:TriggeredCard$CardManaValue"), "SVar:X:TriggeredCard$CardManaCost");
    }

    #[test]
    fn prose_and_other_lines_are_left_alone() {
        let script = "Name:mvLE3\n# K:Protection from Goblins\nA:SP$ Draw | SpellDescription$ Card.ManaValueLE3 TriggerLimit$\nOracle:Protection from Goblins";
        let (text, rewrites) = normalize(script);
        assert_eq!(text, script);
        assert!(rewrites.is_empty());
    }

    #[test]
    fn trigger_limit_is_activation_limit() {
        assert_eq!(line("T:Mode$ Attacks | TriggerLimit$ 2 | Execute$ A"), "T:Mode$ Attacks | ActivationLimit$ 2 | Execute$ A");
        assert_eq!(line("SVar:T:Mode$ Attacks | GameTriggerLimit$ 1"), "SVar:T:Mode$ Attacks | GameActivationLimit$ 1");
    }

    #[test]
    fn protection_in_card_wording() {
        assert_eq!(line("K:Protection from Goblins"), "K:Protection:Goblin:Goblins");
        assert_eq!(line("K:Protection from Elves"), "K:Protection:Elf:Elves");
        assert_eq!(line("K:Protection from artifacts"), "K:Protection:Artifact:artifacts");
        assert_eq!(line("K:Protection from white and from blue"), "K:Protection:Card.White,Card.Blue:white and from blue");
        // 引擎本来就认的不动；认不出的词也不动（留给引擎照实报）
        assert_eq!(line("K:Protection from red"), "K:Protection from red");
        assert_eq!(line("K:Protection from everything"), "K:Protection from everything");
        assert_eq!(line("K:Protection from Gobblins"), "K:Protection from Gobblins");
    }

    #[test]
    fn line_numbers_survive() {
        let script = "Name:T\n\nK:Flying\nK:Protection from Dragons\n";
        let (text, rewrites) = normalize(script);
        assert!(text.ends_with('\n'));
        assert_eq!(rewrites, vec![Rewrite { line: 4, from: "K:Protection from Dragons".into(), to: "K:Protection:Dragon:Dragons".into() }]);
    }
}
