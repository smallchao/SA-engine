//! 清除步骤（514.3a）：清除步骤里有触发或状态动作让人拿了优先权，这一步结束后再来一次清除步骤，而不是进下一回合。

use crate::state::{Game, Step};

impl Game {
    /// 清除步骤给了优先权：记下，结束时再来一次。
    pub(crate) fn note_cleanup_priority(&mut self) {
        if self.step == Step::Cleanup {
            self.cleanup_again = true;
        }
    }

    /// 离开清除步骤时：要再来一次就返回 true（调用方重新进入清除步骤）。
    pub(crate) fn take_cleanup_again(&mut self) -> bool {
        std::mem::take(&mut self.cleanup_again)
    }
}
