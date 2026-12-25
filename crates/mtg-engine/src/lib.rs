//! 原生 Rust 万智牌规则引擎。设计见 docs/开发者/引擎/引擎设计.md。
//!
//! 单线程纯状态机：引擎从不等人，「等玩家」只是一个待决问题（[`Decision`]）。
//! 提交动作 → 引擎一路推进到下一个待决问题 → 返回这一步产生的事件。
//! 没有线程、没有锁、没有 I/O、不出自然语言文字；同一个种子加同一串动作，结果一字不差。
//!
//! ## 模块地图
//!
//! 每个规则领域分两半：`card/` 下是编译层（把 Forge 卡牌脚本读成带类型的定义，读不懂整张判不支持），
//! 根下同名目录是规则层（对着局面执行、判断）。新写的东西放进它所属的领域，不另起「长尾」文件。
//!
//! | 领域 | 编译层 | 规则层 |
//! |---|---|---|
//! | 局面、主循环、事件管线、状态动作 | — | `state` `engine` `pipeline` `events` `sba` `track` `memory` |
//! | 玩家交互（十一种模式）、事件中途问人（回放） | — | `decision` `interact` `view` `knowledge` `suspend` |
//! | 顺序（APNAP、时间戳、层内依赖、替代与触发先后） | — | `order` |
//! | 分配（战斗伤害、分配伤害与指示物） | — | `allocate` |
//! | 施放、起动、费用、费用改变、谁可以起动 | `card::cost` `card::activated` | `casting` |
//! | 法术力 | — | `mana` `casting::mana_produce` |
//! | 筛选条件、点名、目标 | `card::filter` `card::slot` | `filter` |
//! | 计数与数值 | `card::count` | `count` |
//! | 效果与结算 | `card::ability` `card::effects` | `resolve` `effects` |
//! | 静态能力、持续效果、层（613） | `card::statics` | `statics` |
//! | 持续时间 | `card::duration` | `duration` |
//! | 触发式异能 | `card::trigger` | `triggers` |
//! | 替代效果 | `card::replacement` | `replacement` |
//! | 战斗 | — | `combat` |
//! | 关键字（702） | `card::keyword` | `keywords` |
//! | 牌的形态（多面、面朝下、翻转） | `card::faces` | `faces` |
//! | 牌手、指挥官、队伍、地城、魔戒 | `card::seat` | `seat` |
//! | 卡牌库与脚本原文 | `card::script` | `db` |
//! | 测试场景 | — | `scenario` |

pub mod allocate;
pub mod card;
pub mod casting;
pub mod combat;
mod count;
pub mod db;
pub mod simul;
pub mod deck_notes;
mod digital;
pub mod decision;
pub mod dev;
pub(crate) mod duration;
mod effects;
pub mod engine;
pub mod events;
pub mod faces;
pub mod filter;
pub mod group_pick;
pub mod ids;
pub mod interact;
pub mod keywords;
pub mod knowledge;
pub mod lasting;
mod lki;
mod loops;
pub mod mana;
pub mod memory;
pub mod opening_hand;
pub mod objectives;
pub mod order;
mod pipeline;
mod pure_gain;
mod replacement;
pub mod rule_counters;
pub mod rule_lines;
pub mod resolve;
pub mod rng;
pub mod sba;
pub mod scenario;
pub mod seat;
pub mod state;
pub mod target_effects;
mod statics;
mod suspend;
pub mod track;
mod triggers;
pub mod view;



pub use crate::casting::announce::Announced;
pub use crate::casting::actions::BarReason;
pub use crate::statics::locks::LockKind;
pub use crate::card::{CardDef, Unsupported};
pub use crate::db::CardDb;
pub use crate::dev::DevOp;
pub use crate::decision::{Action, Choices, Decision, EngineError, MulliganPeer};
pub use crate::events::Event;
pub use crate::ids::{ObjectId, PlayerId};
pub use crate::loops::LOOP_MAX;
pub use crate::state::{Game, Step, Target, Zone};
pub use crate::statics::layers::PT_CAP;
