//! 效果的中间表示与编译（规则层在 crate::effects）。
//!
//! | 文件 | 管什么 |
//! |---|---|
//! | `flow` | 选择、记忆、控制流一族（选牌、你可以、重复、效果对象、延迟触发） |
//! | `flow_rare` | 少见的流程类效果：阻挡要求、跳过回合、改写文字、子游戏、竞价…… |
//! | `params` | 常规效果（换区、增益、指示物、伤害、衍生物）身上的少见参数 |
//! | `variants` | 已有效果的另几种写法：分配伤害、死了改放逐、放指示物的各种写法 |
//! | `misc` | 其余零碎效果与参数 |
//! | `numbers` | 几位牌手各自秘密选数再比大小、猜数 |
//! | `zone_grant` | 把关键字给不在战场上的牌 |

pub mod digital;
pub mod flow;
pub mod flow_rare;
pub mod misc;
pub mod numbers;
pub mod params;
pub mod variants;
pub mod zone_grant;
