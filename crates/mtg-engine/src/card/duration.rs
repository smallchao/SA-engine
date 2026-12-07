//! 持续时间（611.2、514.2）在编译层的唯一表示：脚本里 `Duration$ …` 的全部写法都读成 [`Duration`]。
//! 结算时落成到期条件、随时判断到没到期，都在 crate::duration。

use serde::Serialize;

use crate::card::Unsupported;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Duration {
    EndOfTurn,
    Permanent,
    /// 直到你的下一个回合开始
    UntilYourNextTurn,
    /// 直到你的下一个回合结束
    UntilEndOfYourNextTurn,
    /// 只要来源还在战场上（`UntilHostLeavesPlay`、`AsLongAsInPlay`）
    UntilHostLeavesPlay,
    UntilHostLeavesPlayOrEot,
    UntilHostLeavesPlayOrEndOfCombat,
    /// 只要你还操控来源
    AsLongAsControl,
    /// 只要来源还横置着
    UntilUntaps,
    /// 只要目标还横置着
    UntilTargetedUntaps,
    UntilEndOfCombat,
    UntilYourNextUpkeep,
    /// 直到你下一个维持步骤结束
    UntilEndOfYourNextUpkeep,
    /// 直到你下一个重置步骤结束（「在你的下一个重置步骤中不重置」）
    UntilEndOfYourNextUntap,
    /// 直到你下个回合的战斗结束
    UntilEndOfCombatYourNextTurn,
    UntilYourNextEndStep,
    /// 下一个结束步骤（谁的都算）
    UntilNextEndStep,
    /// 本回合和下一个回合
    ThisTurnAndNextTurn,
    /// 到下一次查状态动作为止（按到这一步结束为止）
    UntilStateBasedActionChecked,
    /// 直到来源不再结附／装备着那个永久物
    UntilUnattached,
    /// 直到来源翻成面朝下
    UntilFacedown,
    /// 直到作用对象翻成面朝上（`UntilAnimatedFaceup`，Roalesk 给斗篷牌的翻面异能）
    UntilFaceUp,
    /// 永久（Arena 数字牌的 perpetually）：一直有效，而且跟着那张牌换区，进手、进坟场、回牌库都还在（crate::digital）
    Perpetual,
}

impl Duration {
    /// 读一个 `Duration$` 值。
    pub fn parse(s: &str) -> Result<Duration, Unsupported> {
        use Duration as D;
        Ok(match s {
            "UntilEndOfTurn" | "EOT" | "EndOfTurn" => D::EndOfTurn,
            "Permanent" => D::Permanent,
            "UntilYourNextTurn" => D::UntilYourNextTurn,
            "UntilTheEndOfYourNextTurn" => D::UntilEndOfYourNextTurn,
            "UntilHostLeavesPlay" | "AsLongAsInPlay" => D::UntilHostLeavesPlay,
            "UntilHostLeavesPlayOrEOT" => D::UntilHostLeavesPlayOrEot,
            "UntilHostLeavesPlayOrEndOfCombat" => D::UntilHostLeavesPlayOrEndOfCombat,
            "AsLongAsControl" | "UntilLoseControlOfHost" => D::AsLongAsControl,
            "UntilUntaps" => D::UntilUntaps,
            "UntilTargetedUntaps" => D::UntilTargetedUntaps,
            "UntilEndOfCombat" => D::UntilEndOfCombat,
            "UntilYourNextUpkeep" => D::UntilYourNextUpkeep,
            "UntilTheEndOfYourNextUpkeep" => D::UntilEndOfYourNextUpkeep,
            "UntilTheEndOfYourNextUntap" => D::UntilEndOfYourNextUntap,
            "UntilEndOfCombatYourNextTurn" => D::UntilEndOfCombatYourNextTurn,
            "UntilYourNextEndStep" => D::UntilYourNextEndStep,
            "UntilNextEndStep" => D::UntilNextEndStep,
            "ThisTurnAndNextTurn" => D::ThisTurnAndNextTurn,
            "UntilStateBasedActionChecked" => D::UntilStateBasedActionChecked,
            "UntilUnattached" => D::UntilUnattached,
            "UntilFacedown" => D::UntilFacedown,
            "UntilAnimatedFaceup" => D::UntilFaceUp,
            "Perpetual" => D::Perpetual,
            // Forge 不认的写法按缺省到回合结束（Valiant Farewell 写成 `End of Turn`）
            "End of Turn" => D::EndOfTurn,
            d => return Err(Unsupported(format!("持续时间 {d}"))),
        })
    }

    /// 读一个可能没写的 `Duration$`：没写就是 `default`（不同效果的缺省不一样：增益到回合结束、复制永久……）。
    pub fn parse_or(s: Option<&str>, default: Duration) -> Result<Duration, Unsupported> {
        s.map_or(Ok(default), Duration::parse)
    }
}
