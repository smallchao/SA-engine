//! 牌库顺序：几张牌放到牌库顶／底，先后由牌手用「排列」定（看顶挑牌剩下的、放回牌库底的……）。

use crate::decision::{Action, Decision, EngineError, Pile, Purpose};
use crate::ids::{ObjectId, PlayerId};
use crate::pipeline::MoveOpts;
use crate::state::{Game, Zone};

/// 放牌库的一次请求。
pub(crate) enum LibraryOrder {
    /// 已经放好
    Done,
    /// 要问
    Ask(Decision),
}

impl Game {
    /// 把 `cards`（都是 `owner` 牌库顶附近看过的）放到牌库底。两张以上要牌手排顺序；`answer` 是排好的回答。
    /// 回答里第一张在上面、最后一张在最底，与「排列」模式的约定一致。
    pub(crate) fn put_on_bottom_in_order(&mut self, player: PlayerId, source: ObjectId, cards: Vec<ObjectId>, answer: Option<Action>) -> Result<LibraryOrder, EngineError> {
        let ordered = if cards.len() < 2 {
            cards
        } else {
            match answer {
                Some(Action::Arrange { mut piles }) if piles.len() == 1 => piles.pop().unwrap(),
                Some(a) => return Err(EngineError::Illegal(format!("要排放到牌库底的顺序，不能 {a:?}"))),
                None => {
                    return Ok(LibraryOrder::Ask(Decision::Arrange { player, source: Some(source), purpose: Purpose::LibraryOrder, cards, piles: vec![Pile::LibraryBottom] }))
                }
            }
        };
        // 依次压到底：先压的被后压的顶上去，所以按给出的顺序压，最后一张就在最底
        for &c in ordered.iter() {
            self.move_object(c, Zone::Library, MoveOpts { bottom: true, ..MoveOpts::default() });
        }
        Ok(LibraryOrder::Done)
    }

    /// 已经放进牌库同一处的几张（`cards`，都在 `owner` 的牌库里）由 `player` 重排先后（401.4「以任意顺序」）。
    /// 只在它们占着的那几个位置里换，顶、底、从上数第几张都一样；回答里第一张在最上面。
    pub(crate) fn order_library_spot(&mut self, player: PlayerId, owner: PlayerId, source: ObjectId, cards: Vec<ObjectId>, answer: Option<Action>) -> Result<LibraryOrder, EngineError> {
        if cards.len() < 2 {
            return Ok(LibraryOrder::Done);
        }
        // 牌库末尾是顶：占着的位置从上往下排
        let lib = &self.player(owner).library;
        let mut spots: Vec<usize> = lib.iter().enumerate().filter(|(_, c)| cards.contains(c)).map(|(i, _)| i).collect();
        spots.reverse();
        let ordered = match answer {
            Some(Action::Arrange { mut piles }) if piles.len() == 1 => piles.pop().unwrap(),
            Some(a) => return Err(EngineError::Illegal(format!("要排放进牌库的顺序，不能 {a:?}"))),
            None => {
                // 压在最底、上面还有别的牌：是放到牌库底
                let bottom = spots.last() == Some(&0) && spots.first().is_some_and(|&top| top + 1 < lib.len());
                let pile = if bottom { Pile::LibraryBottom } else { Pile::LibraryTop };
                return Ok(LibraryOrder::Ask(Decision::Arrange { player, source: Some(source), purpose: Purpose::LibraryOrder, cards, piles: vec![pile] }));
            }
        };
        let lib = &mut self.player_mut(owner).library;
        for (&at, &c) in spots.iter().zip(ordered.iter()) {
            lib[at] = c;
        }
        Ok(LibraryOrder::Done)
    }
}
