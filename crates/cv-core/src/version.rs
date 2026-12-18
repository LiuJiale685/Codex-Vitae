//! 版本常量。
//!
//! 快照、报告和确定性哈希都必须携带这些版本号；版本不一致时不得静默加载。

/// 模拟内核语义版本。Stage 0 交付版本。
pub const SIM_VERSION: &str = "0.1.0-stage0";

/// 快照与数据字典 schema 版本。
pub const SCHEMA_VERSION: u32 = 1;

/// 世界生成算法版本。生成算法改动必须递增此版本。
pub const GENERATION_VERSION: u32 = 1;

/// Genome schema 版本。Genome v0 冻结为 0。
pub const GENOME_VERSION: u16 = 0;
