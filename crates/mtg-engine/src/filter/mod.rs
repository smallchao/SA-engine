//! 筛选条件、点名与目标对着局面判断（编译在 card::filter）。
//!
//! | 文件 | 管什么 |
//! |---|---|
//! | `valid` | 主筛选条件（类别、颜色、操控者……）与数值 |
//! | `props` | 长尾属性：所在区、带变量的比较、指示物、对局史 |
//! | `players_defined` | 牌手属性、点名的组合写法与它们要回头看的对局史 |
//! | `targets` | 目标位的数量与搭配约束 |
//! | `stack` | 堆叠上的异能当目标 |

pub(crate) mod players_defined;
pub(crate) mod props;
pub(crate) mod stack;
pub(crate) mod targets;
pub mod valid;
