//! 时间戳（613.7）：对象进入某区、效果产生、结附改变时各拿一个新的，越大越晚。

use crate::state::Game;

impl Game {
    pub(crate) fn next_timestamp(&mut self) -> u64 {
        self.timestamp += 1;
        self.timestamp
    }
}
