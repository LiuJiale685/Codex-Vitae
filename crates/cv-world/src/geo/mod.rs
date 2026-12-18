//! 确定性程序化地理生成（PRD §5.1、参数手册 §3）。
//!
//! 生成顺序严格遵循 PRD §5.1 第 3 条：
//! 海陆分布 → 高程/地形 → 坡度/坡向 → 汇流/流域 → 河流/湖泊 → （初始环境场在 Stage 1 之后）。
//!
//! 确定性来源：
//! - 所有噪声来自 `seed` 的整数哈希，不使用浮点随机。
//! - 所有遍历按行优先固定顺序，所有择优比较带显式 tie-break（索引小者优先）。
//! - 陆海阈值由“排序后按目标陆地比例取分位”确定，因此陆地比例精确可控。

pub mod hydrology;
pub mod metrics;
pub mod noise;
pub mod terrain;

pub use terrain::{
    FlowDir, Geography, LakeRecord, TerrainType, WatershedRecord,
};

use cv_core::hash::StableHasher;
use cv_core::WorldGenerationConfig;

/// 生成结果：静态地理 + 质量指标。
#[derive(Debug, Clone)]
pub struct GeneratedWorld {
    pub geography: Geography,
    pub metrics: metrics::TerrainMetrics,
}

/// 生成世界。
pub fn generate(config: &WorldGenerationConfig, width: u32, height: u32, seed: u64) -> GeneratedWorld {
    let width = width.max(4);
    let height = height.max(4);
    let cell_count = width as usize * height as usize;

    // 1. 海陆分布：低频率域扭曲噪声 × 大陆径向掩膜。
    let elevation = terrain::build_elevation_field(config, width, height, seed);

    // 2. 陆海阈值：按目标陆地比例取分位，保证 GEO-001 可控。
    let sea_level = terrain::choose_sea_level(&elevation, config.land_ratio);

    let mut geography = Geography::allocate(width, height);
    geography.sea_level = sea_level;
    geography.elevation.copy_from_slice(&elevation);

    for i in 0..cell_count {
        let land = elevation[i] > sea_level;
        geography.land_mask[i] = land;
    }

    // 3. 坡度 / 坡向。
    terrain::compute_slope_aspect(&mut geography);

    // 4. 汇流与流域（含洼地填充）。
    hydrology::compute_drainage(&mut geography, config);

    // 5. 河流与湖泊，以及地形分类。
    hydrology::extract_rivers_and_lakes(&mut geography, config);
    terrain::classify_terrain(&mut geography);

    // 6. 流域汇总。
    geography.watersheds = hydrology::summarize_watersheds(&geography);

    // 7. 生成指纹：用于 GEO-007 同种子一致性核对。
    geography.generation_hash = compute_generation_hash(&geography, config, seed);

    let metrics = metrics::TerrainMetrics::evaluate(&geography, config);
    GeneratedWorld {
        geography,
        metrics,
    }
}

/// 地理生成指纹（不含指标，只含结构性内容）。
pub fn compute_generation_hash(
    geo: &Geography,
    config: &WorldGenerationConfig,
    seed: u64,
) -> u64 {
    let mut h = StableHasher::new().domain("cv.geo.v1");
    h.write_u64(seed);
    h.write_u64(config.generation_version as u64);
    h.write_u32(config.noise_octaves);
    h.write_f64(config.land_ratio);
    h.write_f64(config.relief_scale);
    h.write_str(config.landmass_style.as_str());
    h.write_u32(geo.width);
    h.write_u32(geo.height);
    h.write_f64(geo.sea_level);

    for v in &geo.elevation {
        h.write_f64(*v);
    }
    for land in &geo.land_mask {
        h.write_byte(u8::from(*land));
    }
    for t in &geo.terrain {
        h.write_byte(t.code());
    }
    for d in &geo.flow_dir {
        h.write_byte(d.code());
    }
    for a in &geo.flow_accumulation {
        h.write_f64(*a);
    }
    for b in &geo.basin_id {
        h.write_u32(*b);
    }
    for l in &geo.lake_id {
        h.write_u32(*l);
    }
    for lake in &geo.lakes {
        h.write_u32(lake.lake_id);
        h.write_u32(lake.cell_count);
        h.write_f64(lake.surface_elevation);
        h.write_f64(lake.depth_max);
        h.write_u32(lake.outlet_cell);
    }
    h.finish()
}
