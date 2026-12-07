//! 施放（601）、起动（602）、法术力异能（605）与付费（118、601.2f–h）。
//!
//! | 文件 | 管什么 |
//! |---|---|
//! | `actions` | 合法动作清单、施放与起动的检查与执行 |
//! | `announce` | 施放／起动时宣告的值、X 的上限与定值（先宣告再列举） |
//! | `costs` | 付费：法术力自动付费方案、非法术力费用 |
//! | `pay_search` | 自动付费第二层：先起动珍宝、印记、滤色地这类复杂来源再付 |
//! | `pay_value` | 自动付费第三层：付得起的方案里换单位重配，挑付完亏得最少的 |
//! | `pay_leverage` | 自动付费第四层：付得起时也看先起动保险库、尼克索斯这类来源划不划算 |
//! | `spend_goals` | 「施放时花了什么颜色」的条件（坚毅、汇流、日光……），自动付费往上凑 |
//! | `variable_costs` | 数量到付费时才定的费用项、宣告 X 的起动 |
//! | `cost_change` | 费用改变（加费、减费、另加费用），唯一一处 |
//! | `ability_cost` | 起动式异能实际要付的法术力 |
//! | `activator` | 谁可以起动 |
//! | `mana_produce` | 法术力产出（选过的颜色、变量数量） |
//! | `combat_costs` | 进攻、阻挡的附加费用里法术力以外的部分 |

pub(crate) mod ability_cost;
pub(crate) mod activator;
pub(crate) mod combat_costs;
pub mod actions;
pub(crate) mod announce;
pub(crate) mod cost_change;
pub mod costs;
pub(crate) mod mana_produce;
pub(crate) mod pay_leverage;
pub(crate) mod pay_search;
pub(crate) mod pay_value;
pub(crate) mod spend_goals;
pub(crate) mod variable_costs;
