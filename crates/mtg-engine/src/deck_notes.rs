//! 组牌／轮抓时记下的东西（「圈出两种颜色」「轮抓时记下这是第几张」「轮抓时选的三种颜色」）。
//!
//! 它们属于牌手的套牌、不属于某个对象：同一张牌上场、离场、再上场读到的都是同一份，所以按「拥有者＋牌名」记在局面上，
//! 开局前由比赛层（组牌、轮抓的结果）写进来：[`Game::set_deck_note`]。没记过的：
//! - 圈颜色（Cryptic Spires）：取这位牌手套牌里法术力符号最多的两种颜色，和玩家自己组牌时会圈的一样；
//! - 轮抓记下的颜色（Paliano）与数（Custodi Peacekeeper、Garbage Fire）：没有轮抓就没有记下的，颜色为空（产不出法术力）、数为 0。
//! - 记下的牌名（Noble Banneret、Aether Searcher、Smuggler Captain）、生物类别（Paliano Vanguard）、牌手（Cogwork Tracker）、
//!   移出的牌带的关键字（Animus of Predation）、猜中没有（Spire Phantasm）：没记过就都不成立。
//!
//! 轮抓那边只知道抓牌顺序时写 `next`（这张之后抓的牌名），开局装上卡牌库后在这里按每张牌的说法落成名字、类别。

use std::collections::BTreeMap;

use crate::ids::{ObjectId, PlayerId};
use crate::mana::Color;
use crate::state::Game;

/// 某位牌手对某个牌名记下的东西。
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct DeckNote {
    pub colors: Vec<Color>,
    /// 一次轮抓里每次记下的数（取最大的那个用）
    pub numbers: Vec<i32>,
    /// 记下的牌名（`Card.NotedName…`）
    pub names: Vec<String>,
    /// 记下的生物类别（`NotedTypes`）
    pub types: Vec<String>,
    /// 从轮抓里移出的牌带的关键字（`FromDraftNotes$`）
    pub keywords: Vec<String>,
    /// 记下的牌手（座位号，`NotedDefender`）
    pub players: Vec<u8>,
    /// 猜中了（`NotedGuess…`）
    pub guessed: bool,
    /// 抓了这张之后接着抓的牌（还没落成名字、类别时）
    pub next: Vec<String>,
}

/// 牌上读轮抓笔记的属性（`Card.NotedName…`、`NotedTypes`、`NotedColor`、`NotedGuess…`、`Player.NotedDefender`）。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub enum NoteProp {
    /// 牌名是为这张牌（按脚本里去掉空格的名字的结尾认）记下的名字之一
    Name(String),
    /// 有为来源这张牌记下的生物类别之一
    Types,
    /// 是为来源这张牌记下的颜色之一
    Color,
    /// 为这张牌猜中了
    Guess(String),
    /// 牌手是为来源这张牌记下的
    Defender,
    /// 别的（我们不记的）笔记
    Other,
}

impl NoteProp {
    pub fn parse(p: &str) -> Option<NoteProp> {
        let rest = p.strip_prefix("Noted")?;
        Some(match rest {
            "Defender" => NoteProp::Defender,
            "Types" => NoteProp::Types,
            "Color" | "Colors" => NoteProp::Color,
            _ => match (rest.strip_prefix("Name"), rest.strip_prefix("Guess")) {
                (Some(k), _) if !k.is_empty() => NoteProp::Name(k.to_string()),
                (_, Some(k)) if !k.is_empty() => NoteProp::Guess(k.to_string()),
                _ => NoteProp::Other,
            },
        })
    }
}

/// 牌名去掉空格和标点（脚本里 `NotedNameNobleBanneret` 这样写）。
fn squash(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).collect()
}

pub type DeckNotes = BTreeMap<(PlayerId, String), DeckNote>;

impl Game {
    /// 开局前登记这位牌手对这个牌名记下的颜色、数。
    pub fn set_deck_note(&mut self, owner: PlayerId, card: &str, mut note: DeckNote) {
        self.resolve_deck_note(card, &mut note);
        self.mem.deck_notes.insert((owner, card.to_string()), note);
    }

    /// 装上卡牌库之后把只记了抓牌顺序的笔记落成名字、类别。
    pub(crate) fn resolve_deck_notes(&mut self) {
        let mut notes = std::mem::take(&mut self.mem.deck_notes);
        for ((_, card), n) in notes.iter_mut() {
            self.resolve_deck_note(card, n);
        }
        self.mem.deck_notes = notes;
    }

    /// 按牌上的说法从 `next` 里定下记下的东西：Aether Searcher「下一张抓的牌」、Smuggler Captain「抓的一张牌」、
    /// Noble Banneret「抓的一张生物牌」记牌名，Paliano Vanguard「抓的一张生物牌」记它的生物类别。
    fn resolve_deck_note(&self, card: &str, n: &mut DeckNote) {
        if n.next.is_empty() {
            return;
        }
        let creature = || {
            let lib = self.card_library.as_ref()?;
            n.next.iter().find_map(|x| lib.get(x).filter(|d| d.types.has(crate::card::CardType::Creature)))
        };
        match card {
            "Aether Searcher" | "Smuggler Captain" if n.names.is_empty() => n.names = n.next.first().cloned().into_iter().collect(),
            "Noble Banneret" if n.names.is_empty() => {
                if let Some(d) = creature() {
                    n.names = vec![d.name.clone()];
                }
            }
            "Paliano Vanguard" if n.types.is_empty() => {
                if let Some(d) = creature() {
                    n.types = d.types.subtypes.clone();
                }
            }
            _ => {}
        }
    }

    /// 这位牌手为名字（去掉空格后）以 `key` 结尾的牌记下的笔记。
    fn notes_keyed<'a>(&'a self, you: PlayerId, key: &'a str) -> impl Iterator<Item = &'a DeckNote> + 'a {
        self.mem.deck_notes.iter().filter(move |((p, name), _)| *p == you && squash(name).ends_with(key)).map(|(_, n)| n)
    }

    /// 牌（特征 `c`）符不符合轮抓笔记属性；`source` 是读这条属性的牌（「为它记下的」），`you` 是它的操控者。
    pub(crate) fn draft_note_card(&self, n: &NoteProp, c: &crate::statics::layers::Characteristics, source: ObjectId, you: PlayerId) -> bool {
        let own = || self.mem.deck_notes.get(&(you, self.obj(source).def.name.clone()));
        match n {
            NoteProp::Name(key) => self.notes_keyed(you, key).any(|d| d.names.iter().any(|x| *x == c.name)),
            NoteProp::Guess(key) => self.notes_keyed(you, key).any(|d| d.guessed),
            NoteProp::Types => own().is_some_and(|d| c.types.subtypes.iter().any(|s| d.types.contains(s))),
            NoteProp::Color => own().is_some_and(|d| d.colors.iter().any(|col| c.colors.contains(col))),
            NoteProp::Defender | NoteProp::Other => false,
        }
    }

    /// 牌手是不是为来源这张牌记下的（Cogwork Tracker「把它传给你的牌手」）。
    pub(crate) fn draft_note_player(&self, n: &NoteProp, q: PlayerId, source: ObjectId, you: PlayerId) -> bool {
        matches!(n, NoteProp::Defender) && self.mem.deck_notes.get(&(you, self.obj(source).def.name.clone())).is_some_and(|d| d.players.contains(&(q.index() as u8)))
    }

    /// 为这张牌从轮抓里移出的牌带着这个关键字（Animus of Predation）。
    pub(crate) fn draft_note_keyword(&self, you: PlayerId, card: &str, keyword: &str) -> bool {
        self.mem.deck_notes.get(&(you, card.to_string())).is_some_and(|d| d.keywords.iter().any(|k| k.eq_ignore_ascii_case(keyword)))
    }

    /// 登记过的记录（界面、测试看用）。
    pub fn deck_note(&self, owner: PlayerId, card: &str) -> Option<&DeckNote> {
        self.mem.deck_notes.get(&(owner, card.to_string()))
    }

    /// 记下的颜色；`circle`＝没记过时按套牌里最常用的两种颜色圈。
    pub(crate) fn deck_note_colors(&self, owner: PlayerId, card: &str, circle: bool) -> Vec<Color> {
        if let Some(n) = self.mem.deck_notes.get(&(owner, card.to_string())) {
            if !n.colors.is_empty() {
                return n.colors.clone();
            }
        }
        if circle {
            return self.top_deck_colors(owner, 2);
        }
        vec![]
    }

    /// 记下的最大的数（没记过为 0）。
    /// 为这个牌名记了几笔（记的是数、牌名还是移出去的牌，取最多的那一栏）。
    pub(crate) fn deck_note_count(&self, owner: PlayerId, card: &str) -> i32 {
        self.mem.deck_notes.get(&(owner, card.to_string())).map_or(0, |n| n.numbers.len().max(n.names.len()).max(n.next.len()).max(n.keywords.len()) as i32)
    }

    pub(crate) fn deck_note_highest(&self, owner: PlayerId, card: &str) -> i32 {
        self.mem.deck_notes.get(&(owner, card.to_string())).and_then(|n| n.numbers.iter().copied().max()).unwrap_or(0)
    }

    /// 这位牌手的牌里法术力符号最多的几种颜色（同数按白蓝黑红绿的顺序）。
    fn top_deck_colors(&self, owner: PlayerId, n: usize) -> Vec<Color> {
        let mut pips = [0u32; 5];
        for o in self.objects.iter().filter(|o| o.owner == owner && !o.token && o.moved_to.is_none()) {
            for (i, p) in o.card.mana_cost.colored.iter().enumerate() {
                pips[i] += p;
            }
        }
        let mut order: Vec<usize> = (0..5).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(pips[i]));
        let mut out: Vec<Color> = order.into_iter().take(n).map(|i| Color::ALL[i]).collect();
        out.sort_by_key(|c| c.index());
        out
    }
}
