//! Codex Vitae 内核基础层。
//!
//! 本 crate 只包含与具体模拟机制无关的底座：单位常量、世界配置、RNG 子流、
//! 永久 ID 分配器、稳定哈希、确定性二进制编解码和 Genome v0 schema。
//! Stage 0 阶段不包含任何生态/代谢/繁殖逻辑。

pub mod binary;
pub mod config;
pub mod genome;
pub mod hash;
pub mod id;
pub mod rng;
pub mod units;
pub mod version;

pub use config::{
    CalendarProfile, InitialWorldParams, SimulationProfile, TimeProfile, UnitProfile, WorldBounds,
    WorldConfig, WorldGenerationConfig, WorldGenerationStyle,
};
pub use genome::{CoreTraits, GenomeModules, GenomeV0, MutationProfile, TrophicMode};
pub use id::{OrganismId, OrganismIdAllocator};
pub use rng::{RngRegistry, RngStream, RngStreamId};
pub use version::{GENOME_VERSION, GENERATION_VERSION, SCHEMA_VERSION, SIM_VERSION};
