//! 版本常量。
//!
//! 快照、报告和确定性哈希都必须携带这些版本号；版本不一致时不得静默加载。

/// 模拟内核语义版本。Stage 3 交付版本。
///
/// 这是版本的**唯一事实源**：基线 JSON 中的 `sim_version` 只能复述此值，
/// 不一致时加载报错（见 ADR-0019）。
pub const SIM_VERSION: &str = "0.3.0-stage3";

/// 数据字典 schema 版本。
///
/// 这是版本的**唯一事实源**。Stage 1 新增环境场/账本/活体/档案/事件字段，
/// 由 1 升到 2；Stage 3 新增动态环境/天气/水量账本/行为/漏斗/发育模式/灾害/播报，
/// 由 2 升到 3；快照容器格式版本另见 `SNAPSHOT_FORMAT_VERSION`（ADR-0018/0025）。
pub const SCHEMA_VERSION: u32 = 3;

/// 世界生成算法版本。生成算法改动必须递增此版本。
pub const GENERATION_VERSION: u32 = 1;

/// Genome schema 版本。Genome v0 冻结为 0。
pub const GENOME_VERSION: u16 = 0;
