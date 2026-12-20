//! Codex Vitae 世界层。
//!
//! 承载“可复现世界”的全部内容：地理生成、静态地理数据、空间索引、
//! Tick 调度、世界状态、快照与恢复、确定性报告。
//!
//! Stage 0 不包含生态、代谢、繁殖、死亡等 Stage 1 机制。

pub mod archive;
pub mod behavior;
pub mod disaster;
pub mod env;
pub mod event;
pub mod geo;
pub mod identity;
pub mod ledger;
pub mod life;
pub mod possession;
pub mod report;
pub mod reproduction;
pub mod scheduler;
pub mod snapshot;
pub mod social;
pub mod spatial;
pub mod water;
pub mod weather;
pub mod world;
