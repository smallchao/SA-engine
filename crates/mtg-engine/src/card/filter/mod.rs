//! 筛选条件与点名在编译层（规则层在 crate::filter）。
//!
//! | 文件 | 管什么 |
//! |---|---|
//! | `valid` | 主写法：`Creature.nonBlack+YouCtrl,Planeswalker` |
//! | `props` | 长尾属性：所在区、带变量的比较、指示物、对局史 |
//! | `players_defined` | 牌手属性、点名的续补写法 |
//! | `defined` | 点名的组合写法（并起来、再筛一道） |

pub mod defined;
pub mod players_defined;
pub mod props;
pub mod valid;
