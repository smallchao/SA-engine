//! 顺序：万智牌里所有「谁先谁后」的规则都归这里管。
//!
//! 同时发生的事怎么排、谁先做决定、哪个效果先套，决定了一局的结果；散在各处写就会各写各的、互相打架。
//! 这个模块是唯一出口，别的地方只调用它。
//!
//! | 规则 | 管什么 | 在哪 |
//! |---|---|---|
//! | 101.4 APNAP | 同时要做选择／放触发时，主动牌手先、再按座次 | `apnap.rs` |
//! | 613.7 时间戳 | 对象、效果、结附的先后 | `timestamp.rs` |
//! | 603.3b 触发顺序 | 同一牌手同时触发的几条，由他排放上堆叠的先后 | `triggers/mod.rs` |
//! | 405 堆叠 | 后放先结算 | `StackItem` 与 `resolve_top`（堆叠本身就是顺序） |
//! | 514.3a 清除步骤 | 清除步骤里有人拿过优先权，结束后再来一次清除步骤 | `cleanup.rs` |
//! | 牌库顺序 | 几张牌放到牌库顶／底的先后由牌手定（看顶挑牌剩下的……） | `library.rs` |
//! | 616.1 替代顺序 | 同一件事有几个替代效果，由受影响方排先后 | `replacement.rs`（候选由 `replacement/mod.rs` 列） |
//! | 613.8 层内依赖 | 同一层里 A 依赖 B 就 B 先套；没依赖按时间戳、成环按时间戳 | `statics/layers.rs`（本目录，只管排）；「依不依赖」由 `crate::statics::layers::dependency_order` 试套判断 |
//! | 613.1 层的先后 | 复制→控制权→文字→类别→颜色→异能→攻防（7a–7d） | `statics/layers.rs::refresh` 按层依次套（层本身的顺序是写死的规则） |
//! | 510.2 战斗伤害 | 同一步骤的战斗伤害同时造成 | `combat/mod.rs`（分配交给「分配」模式） |
//! | 704.3 状态动作 | 所有适用的同时执行，再检查 | `sba.rs` |
//!
//! 要玩家排序的都用十一种模式里现成的：几条东西排先后用「选项」（选几项＝全部、按点选的先后），
//! 几张牌分堆排序用「排列」。

pub(crate) mod apnap;
pub(crate) mod cleanup;
pub(crate) mod layers;
pub(crate) mod library;
pub(crate) mod replacement;
pub(crate) mod smart;
pub(crate) mod timestamp;
pub(crate) mod triggers;



pub(crate) use crate::order::layers::layer_order;
pub(crate) use crate::order::library::LibraryOrder;
