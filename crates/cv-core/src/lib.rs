//! Codex Vitae 内核基础层。
//!
//! 本 crate 只包含与具体模拟机制无关的底座：单位常量、世界配置、RNG 子流、
//! 永久 ID 分配器、稳定哈希、确定性二进制编解码、Genome v0 schema，
//! 以及 Stage 1 引入的异速联动、生活史参数与初始原型模板。
//! 代谢、物质循环、繁殖与档案事务属于 `cv-world`。

pub mod allometry;
pub mod binary;
pub mod config;
pub mod genome;
pub mod hash;
pub mod id;
pub mod life_history;
pub mod prototypes;
pub mod rng;
pub mod units;
pub mod version;

pub use allometry::{AllometryCoefficients, PhenotypeDerived};
pub use config::{
    CalendarProfile, InitialWorldParams, SimulationProfile, TimeProfile, UnitProfile, WorldBounds,
    WorldConfig, WorldGenerationConfig, WorldGenerationStyle,
};
pub use genome::{
    CoreTraits, DevelopmentMode, GenomeModules, GenomeV0, MutationClamp, MutationProfile,
    TrophicMode,
};
pub use id::{OrganismId, OrganismIdAllocator};
pub use life_history::LifeHistoryParams;
pub use prototypes::{Archetype, ArchetypeMix, GenomeDefaults};
pub use rng::{RngRegistry, RngStream, RngStreamId};
pub use version::{GENOME_VERSION, GENERATION_VERSION, SCHEMA_VERSION, SIM_VERSION};
