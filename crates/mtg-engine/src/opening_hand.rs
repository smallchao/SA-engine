//! 起手平滑：开局抓起手、调度重抓之前的那次洗牌，多洗几遍、留地数最像样的一副（MTGA 单局同类做法）。
//! 默认关（[`Game::set_smooth_opening_hands`] 开）；对所有座位一视同仁，不给玩家开关、不提示。
//!
//! 异常起手＝0 地，或多于 ⌈n·地数/牌库张数⌉ 张地（60 张 24 地抓 7：0、4、5、6、7 地，纯随机时 30.08%）。
//! 洗 [`TRIES`] 遍：先挑不异常的，再挑地数离期望最近的；60/24 的异常率降到约 0.8%（≈0.3008⁴）。
//! 只管这两处：游戏里找地、搜牌之后的洗牌照旧纯随机（701.20，牌库顶不许做手脚）。
//! 洗牌全用局面里的随机数，同一个种子照样逐字节复现。
//!
//! 指定起手（故事模式关卡写的 openingHand）：洗完牌把点名的几张挪到牌库顶，起手一定抓到，其余照常随机；
//! 这位牌手不调度（关卡作者要的就是这一手）。

use crate::card::CardType;
use crate::faces::EnterAs;
use crate::ids::{ObjectId, PlayerId};
use crate::state::Game;

/// 洗几遍挑一遍。
pub const TRIES: usize = 4;

/// 牌库里算地的牌：印着地，或背面是地的模态双面牌（会当地下的那种）。
pub(crate) fn counts_as_land(g: &Game, c: ObjectId) -> bool {
    g.obj(c).card.types.has(CardType::Land) || g.land_face(c) == EnterAs::Back
}

/// 一副 `n` 张的起手有 `k` 张地时的评分，越小越好：异常的先加一大截，其余按离期望多远（放大 `lib` 倍免得用小数）。
pub fn hand_score(k: usize, n: usize, lands: usize, lib: usize) -> u64 {
    let (k, n, lands, lib) = (k as u64, n as u64, lands as u64, lib as u64);
    let hi = (n * lands).div_ceil(lib).max(1);
    let abnormal = k == 0 || k > hi;
    let dist = (k * lib).abs_diff(n * lands);
    if abnormal { 1_000_000 + dist } else { dist }
}

impl Game {
    /// 开不开起手平滑（默认关）。在 `start` 之前调。
    pub fn set_smooth_opening_hands(&mut self, on: bool) {
        self.seat.smooth_opening_hands = on;
    }

    /// 指定某位牌手的起手（牌名，最多抓起手那么多张；牌库里没有的跳过）。在 `start` 之前调；空的等于不指定。
    pub fn set_fixed_opening_hand(&mut self, p: PlayerId, names: Vec<String>) {
        if names.is_empty() {
            self.seat.fixed_opening_hands.remove(&p);
        } else {
            self.seat.fixed_opening_hands.insert(p, names);
        }
    }

    /// 这位牌手的起手是关卡指定的：不调度
    pub(crate) fn has_fixed_opening_hand(&self, p: PlayerId) -> bool {
        self.seat.fixed_opening_hands.contains_key(&p)
    }

    /// 把指定起手的几张从牌库里挑出来放到接下来要抓的位置（牌库顶；从底部抓的放底部）。
    fn stack_fixed_hand(&mut self, p: PlayerId, n: usize) {
        let Some(names) = self.seat.fixed_opening_hands.get(&p).cloned() else { return };
        let mut picked: Vec<ObjectId> = Vec::new();
        for name in names.iter().take(n) {
            let found = self.player(p).library.iter().rev().copied().find(|&c| !picked.contains(&c) && same_card_name(&self.obj(c).card.name, name));
            match found {
                Some(c) => picked.push(c),
                None => eprintln!("[opening] 指定起手的「{name}」牌库里没有（或张数不够），跳过"),
            }
        }
        if picked.is_empty() {
            return;
        }
        let from_bottom = self.player_has(p, &crate::card::Keyword::DrawFromBottom);
        let lib = &mut self.player_mut(p).library;
        lib.retain(|c| !picked.contains(c));
        if from_bottom {
            // 底部第一张最先抓
            for (i, &c) in picked.iter().enumerate() {
                lib.insert(i, c);
            }
        } else {
            // 顶上（末尾）最先抓：点名的第一张放最上面
            lib.extend(picked.iter().rev());
        }
    }

    /// 替开局／调度的那次洗牌：开着平滑时洗 [`TRIES`] 遍，留下接下来要抓的 `n` 张评分最好的那一遍；关着就是普通洗牌。
    pub(crate) fn shuffle_for_opening_hand(&mut self, p: PlayerId, n: usize) {
        if self.has_fixed_opening_hand(p) {
            self.shuffle_library(p);
            self.stack_fixed_hand(p, n);
            return;
        }
        if !self.seat.smooth_opening_hands {
            self.shuffle_library(p);
            return;
        }
        let lib_len = self.player(p).library.len();
        let lands = self.player(p).library.iter().filter(|&&c| counts_as_land(self, c)).count();
        // 没得挑：一张不抓、牌不够、全是地或一张地没有
        if n == 0 || lib_len < n || lands == 0 || lands == lib_len {
            self.shuffle_library(p);
            return;
        }
        let from_bottom = self.player_has(p, &crate::card::Keyword::DrawFromBottom);
        let mut best: Option<(u64, Vec<ObjectId>)> = None;
        for _ in 0..TRIES {
            self.shuffle_library(p);
            let lib = &self.player(p).library;
            let next = if from_bottom { &lib[..n] } else { &lib[lib_len - n..] };
            let k = next.iter().filter(|&&c| counts_as_land(self, c)).count();
            let score = hand_score(k, n, lands, lib_len);
            if best.as_ref().is_none_or(|b| score < b.0) {
                best = Some((score, lib.clone()));
            }
        }
        if let Some((_, order)) = best {
            self.player_mut(p).library = order;
        }
    }
}

/// 牌名对得上：不分大小写；双面／分体牌写正面那一半也算。
fn same_card_name(card: &str, wanted: &str) -> bool {
    let wanted = wanted.trim();
    card.eq_ignore_ascii_case(wanted) || card.split(" // ").next().is_some_and(|front| front.eq_ignore_ascii_case(wanted))
}

#[cfg(test)]
mod tests {
    use super::{hand_score, same_card_name};

    #[test]
    fn fixed_hand_names_match_front_faces() {
        assert!(same_card_name("Lightning Bolt", "lightning bolt "));
        assert!(same_card_name("Fire // Ice", "Fire"));
        assert!(!same_card_name("Fire // Ice", "Ice Age"));
    }

    #[test]
    fn abnormal_band_matches_60_24() {
        // 60 张 24 地抓 7：1–3 地正常，0 与 4+ 异常
        let abn = |k| hand_score(k, 7, 24, 60) >= 1_000_000;
        assert!(abn(0));
        assert!(!abn(1) && !abn(2) && !abn(3));
        assert!(abn(4) && abn(5) && abn(6) && abn(7));
        // 正常里离期望 2.8 越近越好
        assert!(hand_score(3, 7, 24, 60) < hand_score(2, 7, 24, 60));
        assert!(hand_score(2, 7, 24, 60) < hand_score(1, 7, 24, 60));
    }
}
