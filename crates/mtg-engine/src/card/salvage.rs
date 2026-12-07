//! 玩家自制牌（DIY）的宽容读法：原生引擎整张编译、一处读不了就整张拒收，
//! Forge 却是「读不懂的那一行忽略、其余照打」。自制牌沿用 Forge 的体验：
//! 把读不了的行摘掉再编译，摘掉了哪几行、为什么，原样报给作者（体检页、登记提示）。
//! 官方牌不走这里（官方牌的覆盖由 card-coverage 守着，必须整张读得进）。

use crate::card::dialect::Rewrite;
use crate::card::{CardDef, Unsupported};

/// 被摘掉的一行。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DroppedLine {
    /// 脚本里第几行（从 1 数）
    pub line: usize,
    pub text: String,
    /// 引擎读不了它的原因（`Unsupported` 的原话）
    pub reason: String,
}

/// 这些行是牌的骨架，摘了牌就不是原来那张了：读不了就不救。
const SKELETON_KEYS: [&str; 8] = ["Name", "ManaCost", "Types", "PT", "Loyalty", "Defense", "ALTERNATE", "Oracle"];
const MAX_ROUNDS: usize = 24;

fn removable(line: &str) -> bool {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return false;
    }
    let key = line.split_once(':').map(|(k, _)| k.trim()).unwrap_or(line);
    !SKELETON_KEYS.contains(&key) && !key.starts_with("SPECIALIZE")
}

fn without(lines: &[&str], index: usize) -> String {
    lines.iter().enumerate().filter(|(i, _)| *i != index).map(|(_, l)| *l).collect::<Vec<_>>().join("\n")
}

/// 原因里的关键词（参数名、关键字、行名……），用来在脚本里找到该摘的那一行。
fn clues(reason: &str) -> Vec<String> {
    reason
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|w| w.chars().count() >= 3 && w.is_ascii())
        .map(str::to_string)
        .collect()
}

/// 脚本能整张读进来就返回 `None`（不用救）；读不了就逐行摘掉读不了的行再试，
/// 救得回来返回 `Some(Ok((可读的脚本, 摘掉的行)))`，救不回来返回 `Some(Err(原因))`。
pub fn salvage(script: &str) -> Option<Result<(String, Vec<DroppedLine>), Unsupported>> {
    let mut current = match CardDef::parse(script) {
        Ok(_) => return None,
        Err(e) => e,
    };
    let first_error = current.clone();
    // 摘行时保持行号不变：用「按原行号」的清单记着，每轮重新拼文本
    let original: Vec<&str> = script.lines().collect();
    let mut kept: Vec<bool> = vec![true; original.len()];
    let mut dropped: Vec<DroppedLine> = Vec::new();
    for _ in 0..MAX_ROUNDS {
        let alive: Vec<(usize, &str)> = original.iter().enumerate().filter(|(i, _)| kept[*i]).map(|(i, l)| (i, *l)).collect();
        let texts: Vec<&str> = alive.iter().map(|(_, l)| *l).collect();
        let words = clues(&current.0);
        let mut picked: Option<(usize, Result<(), Unsupported>)> = None;
        // 先试原因里点了名的行（摘掉后原因变了或读通了就算对症）
        for (pos, (_, line)) in alive.iter().enumerate() {
            if !removable(line) || !words.iter().any(|w| line.contains(w.as_str())) {
                continue;
            }
            match CardDef::parse(&without(&texts, pos)) {
                Ok(_) => {
                    picked = Some((pos, Ok(())));
                    break;
                }
                Err(e) if e != current => {
                    picked = Some((pos, Err(e)));
                    break;
                }
                Err(_) => {}
            }
        }
        // 没点名的行：只认「摘了就读通」的，免得误伤无关的行
        if picked.is_none() {
            for (pos, (_, line)) in alive.iter().enumerate() {
                if removable(line) && CardDef::parse(&without(&texts, pos)).is_ok() {
                    picked = Some((pos, Ok(())));
                    break;
                }
            }
        }
        let Some((pos, outcome)) = picked else { return Some(Err(first_error)) };
        let (index, line) = alive[pos];
        kept[index] = false;
        dropped.push(DroppedLine { line: index + 1, text: line.trim().to_string(), reason: current.0.clone() });
        match outcome {
            Ok(()) => {
                let text = original.iter().enumerate().filter(|(i, _)| kept[*i]).map(|(_, l)| *l).collect::<Vec<_>>().join("\n");
                dropped.sort_by_key(|d| d.line);
                return Some(Ok((text, dropped)));
            }
            Err(next) => current = next,
        }
    }
    Some(Err(first_error))
}

/// 一张自制牌读下来的结果。
#[derive(Clone, Debug)]
pub struct DiyRead {
    /// 装进牌库的脚本：别名换成了 Forge 写法、读不了的行摘掉了
    pub text: String,
    /// 别名换成 Forge 写法之后的整份脚本（行号与原文一一对应，一行没摘）：体检拿它逐行看
    pub normalized: String,
    pub rewrites: Vec<Rewrite>,
    /// 被摘掉的行（`text` 是作者的原文）
    pub dropped: Vec<DroppedLine>,
}

/// 自制牌唯一的读法：对局登记、体检、命令行核验都走这里，三处看到的必然是同一个结果。
/// 先把别名换成 Forge 写法（[`crate::card::dialect`]），再整张读；读不进就摘行。骨架都读不了返回 `Err`。
pub fn read(script: &str) -> Result<DiyRead, Unsupported> {
    crate::card::diy_types::declare_script(script);
    let (normalized, rewrites) = crate::card::dialect::normalize(script);
    let (text, mut dropped) = match salvage(&normalized) {
        None => (normalized.clone(), Vec::new()),
        Some(Ok(rescued)) => rescued,
        Some(Err(e)) => return Err(e),
    };
    let original: Vec<&str> = script.lines().collect();
    for d in &mut dropped {
        if let Some(line) = original.get(d.line - 1) {
            d.text = line.trim().to_string();
        }
    }
    Ok(DiyRead { text, normalized, rewrites, dropped })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_accepts_aliases_and_reports_dropped_lines_in_the_authors_words() {
        let script = "Name:T\nManaCost:1 R\nTypes:Creature Imp\nPT:2/1\nK:Protection from Goblins\nA:AB$ Destroy | Cost$ T | ValidTgts$ Creature.ManaValueLE3 | Bogus$ 1 | SpellDescription$ x\n";
        let read = read(script).unwrap();
        assert_eq!(read.rewrites.len(), 2);
        assert_eq!(read.dropped.len(), 1);
        assert_eq!(read.dropped[0].line, 6);
        assert!(read.dropped[0].text.contains("ManaValueLE3"), "{}", read.dropped[0].text);
        assert!(CardDef::parse(&read.text).is_ok());
        assert!(read.text.contains("K:Protection:Goblin:Goblins"));
    }

    const GOOD: &str = "Name:T\nManaCost:1 R\nTypes:Creature Imp\nPT:2/1\nK:Haste\n";

    #[test]
    fn readable_script_needs_no_rescue() {
        assert!(salvage(GOOD).is_none());
    }

    #[test]
    fn misspelled_keyword_line_is_dropped_and_reported() {
        let script = GOOD.replace("K:Haste", "K:Haste\nK:Hasty");
        let (text, dropped) = salvage(&script).unwrap().unwrap();
        assert!(CardDef::parse(&text).is_ok());
        assert_eq!(dropped.len(), 1);
        assert_eq!(dropped[0].line, 6);
        assert!(dropped[0].reason.contains("Hasty"), "{}", dropped[0].reason);
    }

    #[test]
    fn bad_parameter_drops_only_that_ability() {
        let script = format!("{GOOD}A:SP$ Draw | Cost$ 2 U | NumCardz$ 2 | SpellDescription$ x\nA:AB$ DealDamage | Cost$ T | ValidTgts$ Any | NumDmg$ 1\n");
        let (text, dropped) = salvage(&script).unwrap().unwrap();
        assert_eq!(dropped.len(), 1);
        assert!(text.contains("DealDamage") && !text.contains("NumCardz"));
    }

    #[test]
    fn broken_skeleton_is_not_rescued() {
        assert!(salvage("Name:T\nManaCost:1 R\n").unwrap().is_err());
    }
}
