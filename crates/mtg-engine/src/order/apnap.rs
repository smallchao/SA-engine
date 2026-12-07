//! APNAP（101.4）：同时要做选择或放触发时，主动牌手先，然后按回合顺序。

use crate::ids::PlayerId;
use crate::state::Game;

impl Game {
    /// 从主动牌手起按回合顺序，只含还在场的牌手。
    pub fn apnap(&self) -> Vec<PlayerId> {
        let mut out = self.apnap_from(self.active);
        out.retain(|p| !self.player(*p).lost);
        out
    }

    /// 从 `first` 起按座次（起手调度这类在第 1 回合前、以先手为起点的）。
    pub(crate) fn apnap_from(&self, first: PlayerId) -> Vec<PlayerId> {
        let mut out = vec![first];
        let mut p = first;
        for _ in 1..self.players.len() {
            p = self.next_in_turn_order(p);
            if !out.contains(&p) {
                out.push(p);
            }
        }
        out
    }

    /// 按回合顺序的下一位（优先权传递、APNAP 都按它）：回合顺序反过来了就往回数（101.4、117.3d）。
    /// 座次意义上的「你左边的牌手」不用这个。
    pub(crate) fn next_in_turn_order(&self, p: PlayerId) -> PlayerId {
        if self.flow3.reversed { self.flow3_prev_alive(p) } else { self.next_alive_after(p) }
    }
}
