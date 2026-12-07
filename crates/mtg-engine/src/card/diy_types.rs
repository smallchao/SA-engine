//! 玩家自创的类别（DIY 新种族）：过滤器只认登记过的词，免得把拼错的属性（`Creature.YouControl`）也当成类别。
//!
//! 两个来源：DIY 牌和自制衍生物的 `Types:` 行里官方没有的词；脚本注释 `# 自创生物类别: Catgirl Foxgirl`
//! （牌上没印这个类别、只在过滤器或 `AddType$` 里提到时用）。官方牌不走这里，整张读法不受影响。
//!
//! 和 DIY 牌的登记表一样进程级、只增不减。名单按字典序，接在官方生物类别后面，官方类别的序号不动。

use std::collections::BTreeSet;
use std::sync::RwLock;

use crate::card::filter::valid::{is_subtype_word, ValidExpr};
use crate::card::{CardType, TypeLine};

/// 一个类别词的长度上限（字符数）：只防别人塞超长的词。
const MAX_WORD_CHARS: usize = 40;

struct Table {
    subtypes: BTreeSet<&'static str>,
    creature_types: BTreeSet<&'static str>,
}

static TABLE: RwLock<Table> = RwLock::new(Table { subtypes: BTreeSet::new(), creature_types: BTreeSet::new() });

/// 这个词能不能当自创类别：字形对，官方没有，而且它本来就不是过滤器认识的写法（`Remembered`、`YouCtrl` 这类不能被盖掉）。
fn usable(word: &str) -> bool {
    word.chars().count() <= MAX_WORD_CHARS
        && word.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '\''))
        && !is_subtype_word(word)
        && ValidExpr::parse(word).is_err()
        && ValidExpr::parse(&format!("Card.{word}")).is_err()
}

/// 登记一个词；返回名单有没有变。
fn add(word: &str, creature: bool) -> bool {
    {
        let table = TABLE.read().unwrap();
        if table.creature_types.contains(word) || (!creature && table.subtypes.contains(word)) {
            return false;
        }
    }
    // 已登记成非生物类别的词要能升级成生物类别；没登记过的先过字形检查（检查会读登记表，不能拿着写锁做）
    if !is_subtype(word) && !usable(word) {
        return false;
    }
    let mut table = TABLE.write().unwrap();
    let word: &'static str = match table.subtypes.get(word) {
        Some(known) => known,
        None => Box::leak(word.to_string().into_boxed_str()),
    };
    table.subtypes.insert(word);
    if creature {
        table.creature_types.insert(word);
    }
    true
}

/// `# 自创生物类别: Catgirl Foxgirl`（冒号半角全角、空格逗号顿号都认）里的词。
fn declared(line: &str) -> Vec<&str> {
    let Some(body) = line.strip_prefix('#') else { return vec![] };
    let Some((field, value)) = body.split_once([':', '：']) else { return vec![] };
    if !matches!(field.trim().to_lowercase().as_str(), "自创生物类别" | "customcreaturetype") {
        return vec![];
    }
    value.split([' ', ',', '，', '、', '／', '\t']).filter(|w| !w.is_empty()).collect()
}

/// 把一份 DIY 脚本里的自创类别记下来；返回有没有新词。先把一批牌都过一遍再读牌，A 牌才能引用只印在 B 牌上的类别。
pub fn declare_script(script: &str) -> bool {
    let mut fresh = false;
    for line in script.lines().map(str::trim) {
        if let Some(types) = line.strip_prefix("Types:") {
            let line = TypeLine::parse(types);
            // 部族咒语（Kindred）的子类别也是生物类别（205.3m）
            let creature = line.has(CardType::Creature) || line.has(CardType::Kindred);
            for word in &line.subtypes {
                if !is_subtype_word(word) || (creature && is_subtype(word)) {
                    fresh |= add(word, creature);
                }
            }
        } else {
            for word in declared(line) {
                fresh |= add(word, true);
            }
        }
    }
    fresh
}

pub fn is_subtype(word: &str) -> bool {
    TABLE.read().unwrap().subtypes.contains(word)
}

pub fn is_creature_type(word: &str) -> bool {
    TABLE.read().unwrap().creature_types.contains(word)
}

/// 自创生物类别（字典序）：「选一个生物类别」的候选排在官方类别后面。
pub fn creature_types() -> Vec<&'static str> {
    TABLE.read().unwrap().creature_types.iter().copied().collect()
}
