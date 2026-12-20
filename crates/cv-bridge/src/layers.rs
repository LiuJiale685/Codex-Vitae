//! 六图层数据通道（PRD §6.1，ADR-0022）。
//!
//! 图层清单与“不支持”的边界：
//!
//! | UI 图层 | LayerId | 数据来源 |
//! |---|---|---|
//! | 1 地形底图 | `Terrain` | `Geography.terrain`（分类格，非连续场） |
//! | 2 温湿度 | `Temperature` / `Humidity` | 温度来自 `env.temperature_at`；**空气湿度未实现**（引擎无该字段） |
//! | 3 土壤水分 | `SoilMoisture` | `env.moisture_at` |
//! | 4 C/N/P | `Carbon` / `Nitrogen` / `Phosphorus` | 大气碳库 + 逐格可利用 N/P，**三者独立，不合并** |
//! | 5 物种/功能群密度 | `ProducerDensity`… | 按 `density_bins × density_bins` 桶聚合活体位置 |
//! | 6 事件标记 | 见 `events` 模块 | 事件日志按格聚合，不是网格场 |
//!
//! 温湿度图层只给温度；`Humidity` 返回 `not_implemented` + 原因，
//! 图层按钮仍可见（PRD 要求温湿度合并），但数值区明确标注，而不是拿土壤水分冒充空气湿度。

use cv_core::TrophicMode;
use cv_world::world::World;
use serde::{Deserialize, Serialize};

/// UI 图层数量（地形/温湿度/土壤水分/C-N-P/密度/事件）。
pub const UI_LAYER_COUNT: usize = 6;

/// 图层标识。C/N/P 与温度/湿度是独立变体，杜绝“合并成单一养分分”。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "layer", content = "option", rename_all = "snake_case")]
pub enum LayerId {
    Terrain,
    Temperature,
    /// 空气湿度：当前引擎无该字段，返回 `not_implemented`。
    Humidity,
    SoilMoisture,
    Carbon,
    Nitrogen,
    Phosphorus,
    ProducerDensity,
    ConsumerDensity,
    DecomposerDensity,
}

impl LayerId {
    pub fn as_str(self) -> &'static str {
        match self {
            LayerId::Terrain => "terrain",
            LayerId::Temperature => "temperature",
            LayerId::Humidity => "humidity",
            LayerId::SoilMoisture => "soil_moisture",
            LayerId::Carbon => "carbon",
            LayerId::Nitrogen => "nitrogen",
            LayerId::Phosphorus => "phosphorus",
            LayerId::ProducerDensity => "producer_density",
            LayerId::ConsumerDensity => "consumer_density",
            LayerId::DecomposerDensity => "decomposer_density",
        }
    }

    /// UI 图层分组（1..6）；C/N/P 同属第 4 组但仍是三个独立数据源。
    pub fn ui_layer(self) -> u8 {
        match self {
            LayerId::Terrain => 1,
            LayerId::Temperature | LayerId::Humidity => 2,
            LayerId::SoilMoisture => 3,
            LayerId::Carbon | LayerId::Nitrogen | LayerId::Phosphorus => 4,
            LayerId::ProducerDensity | LayerId::ConsumerDensity | LayerId::DecomposerDensity => 5,
        }
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        Ok(match text {
            "terrain" => LayerId::Terrain,
            "temperature" => LayerId::Temperature,
            "humidity" => LayerId::Humidity,
            "soil_moisture" => LayerId::SoilMoisture,
            "carbon" => LayerId::Carbon,
            "nitrogen" => LayerId::Nitrogen,
            "phosphorus" => LayerId::Phosphorus,
            "producer_density" => LayerId::ProducerDensity,
            "consumer_density" => LayerId::ConsumerDensity,
            "decomposer_density" => LayerId::DecomposerDensity,
            other => return Err(format!("未知图层 `{other}`")),
        })
    }
}

/// 图层可用状态。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum LayerStatus {
    Ok,
    /// 该图层在当前阶段没有数据源（必须显式呈现，不得伪造）。
    NotImplemented { reason: String },
}

/// 图层网格：量化到 u16 的二维数组 + 数值区间。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayerGrid {
    pub id: LayerId,
    pub status: LayerStatus,
    /// 数据来源（可追溯性，UI-002）。
    pub source: String,
    /// 单位口径说明（不改写数据，只解释）。
    pub unit: String,
    pub width: u32,
    pub height: u32,
    /// 量化区间；真实值 = min + (v/65535)*(max-min)。
    pub min: f32,
    pub max: f32,
    /// 行优先，长度 = width*height。
    pub values: Vec<u16>,
    /// 数据版本（内容哈希，用于增量同步与缓存失效）。
    pub data_version: u64,
}

impl LayerGrid {
    pub fn cell(&self, x: u32, y: u32) -> Option<f32> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let v = self.values[(y * self.width + x) as usize];
        Some(dequantize(v, self.min, self.max))
    }
}

fn quantize(value: f64, min: f64, max: f64) -> u16 {
    if !value.is_finite() || max <= min {
        return 0;
    }
    let t = (value - min) / (max - min);
    (t.clamp(0.0, 1.0) * 65535.0).round() as u16
}

fn dequantize(v: u16, min: f32, max: f32) -> f32 {
    min + (v as f32 / 65535.0) * (max - min)
}

/// 由连续值数组构建量化网格（量化域取实际 min/max）。
pub fn grid_from_values(
    id: LayerId,
    source: &str,
    unit: &str,
    width: u32,
    height: u32,
    values: &[f64],
) -> LayerGrid {
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    for v in values {
        if v.is_finite() {
            min = min.min(*v);
            max = max.max(*v);
        }
    }
    if !min.is_finite() {
        min = 0.0;
    }
    if !max.is_finite() || max <= min {
        max = min + 1.0;
    }
    grid_from_values_in_domain(id, source, unit, width, height, values, min, max)
}

/// 由连续值数组构建量化网格（固定量化域）。
///
/// 分类数据（地形码）必须用固定域量化：按实际 min/max 归一化后再改写区间，
/// 会让反量化结果与原始分类码错位（例如 code 4 被画成盆地 5）。
pub fn grid_from_values_in_domain(
    id: LayerId,
    source: &str,
    unit: &str,
    width: u32,
    height: u32,
    values: &[f64],
    domain_min: f64,
    domain_max: f64,
) -> LayerGrid {
    let (min, max) = if domain_max > domain_min {
        (domain_min, domain_max)
    } else {
        (domain_min, domain_min + 1.0)
    };
    let quantized: Vec<u16> = values.iter().map(|v| quantize(*v, min, max)).collect();
    let mut hasher = cv_core::hash::StableHasher::new().domain("cv.bridge.layer");
    hasher.write_u32(width);
    hasher.write_u32(height);
    for q in &quantized {
        hasher.write_bytes(&q.to_le_bytes());
    }
    LayerGrid {
        id,
        status: LayerStatus::Ok,
        source: source.to_string(),
        unit: unit.to_string(),
        width,
        height,
        min: min as f32,
        max: max as f32,
        values: quantized,
        data_version: hasher.finish(),
    }
}

/// 构建单个图层。
pub fn build_layer(world: &World, id: LayerId, density_bins: u32) -> LayerGrid {
    let env = world.environment();
    let w = env.width();
    let h = env.height();
    let cells = (w * h) as usize;
    match id {
        LayerId::Terrain => {
            let mut values = Vec::with_capacity(cells);
            for y in 0..h {
                for x in 0..w {
                    let t = world.terrain_at_cell(x, y).map(|t| t.code()).unwrap_or(0);
                    values.push(t as f64);
                }
            }
            // 地形是分类数据：固定 0..8 量化域，保证反量化后精确回到原始 code。
            grid_from_values_in_domain(
                id,
                "geo.terrain（分类格，code 0..7）",
                "terrain_code",
                w,
                h,
                &values,
                0.0,
                8.0,
            )
        }
        LayerId::Temperature => {
            let values: Vec<f64> = (0..cells)
                .map(|c| env.ambient_temperature_at(c))
                .collect();
            grid_from_values(
                id,
                "env.ambient_temperature_at（静态基准 + 昼夜季节 + 天气偏移）",
                "normalized_temperature",
                w,
                h,
                &values,
            )
        }
        LayerId::Humidity => {
            // 空气湿度必须来自引擎真实数据；动态环境未启用时显式标注，
            // 不用土壤水分冒充（PRD §6.1）。
            if !world.config().simulation_profile.dynamic_environment {
                LayerGrid {
                    id,
                    status: LayerStatus::NotImplemented {
                        reason: "动态环境未启用（simulation_profile.dynamic_environment=false）；\
                                 空气湿度属 Stage 3 动态层"
                            .to_string(),
                    },
                    source: "none".to_string(),
                    unit: "normalized_humidity".to_string(),
                    width: w,
                    height: h,
                    min: 0.0,
                    max: 1.0,
                    values: vec![0; cells],
                    data_version: 0,
                }
            } else {
                let values: Vec<f64> =
                    (0..cells).map(|c| env.air_humidity_at(c)).collect();
                grid_from_values(
                    id,
                    "env.air_humidity_at（区域水汽 + 温度 + 天气派生）",
                    "normalized_humidity",
                    w,
                    h,
                    &values,
                )
            }
        }
        LayerId::SoilMoisture => {
            let dynamic = world.config().simulation_profile.dynamic_environment;
            let values: Vec<f64> = (0..cells)
                .map(|c| env.ambient_moisture_at(c))
                .collect();
            grid_from_values(
                id,
                if dynamic {
                    "env.ambient_moisture_at（土壤储水派生）"
                } else {
                    "env.ambient_moisture_at（静态水分查表；动态环境未启用）"
                },
                "normalized_moisture",
                w,
                h,
                &values,
            )
        }
        LayerId::Carbon => {
            // 碳以“大气 CO2 碳库（全局）+ 局部固碳潜力”表达：这里给出格级碎屑碳，
            // 全局大气碳库在图层说明与面板中单独展示，不摊到格子上伪造空间分布。
            let values: Vec<f64> = (0..cells).map(|c| env.detritus_c_at(c)).collect();
            grid_from_values(id, "env.detritus_c_at + env.atmosphere_co2_c（全局）", "carbon_mass", w, h, &values)
        }
        LayerId::Nitrogen => {
            let values: Vec<f64> = (0..cells).map(|c| env.available_n_at(c)).collect();
            grid_from_values(id, "env.available_n_at", "nitrogen_mass", w, h, &values)
        }
        LayerId::Phosphorus => {
            let values: Vec<f64> = (0..cells).map(|c| env.available_p_at(c)).collect();
            grid_from_values(id, "env.available_p_at", "phosphorus_mass", w, h, &values)
        }
        LayerId::ProducerDensity => density_grid(world, TrophicMode::Producer, density_bins),
        LayerId::ConsumerDensity => density_grid(world, TrophicMode::Consumer, density_bins),
        LayerId::DecomposerDensity => density_grid(world, TrophicMode::Decomposer, density_bins),
    }
}

fn density_grid(world: &World, mode: TrophicMode, bins: u32) -> LayerGrid {
    let bins = bins.max(1);
    let cells = (bins * bins) as usize;
    let mut counts = vec![0.0f64; cells];
    let width = world.config().bounds.width();
    let height = world.config().bounds.height();
    for o in world.organisms().iter() {
        if o.genome.modules.trophic_mode != mode {
            continue;
        }
        let bx = ((o.x / width) * bins as f64).floor().clamp(0.0, (bins - 1) as f64) as u32;
        let by = ((o.y / height) * bins as f64).floor().clamp(0.0, (bins - 1) as f64) as u32;
        counts[(by * bins + bx) as usize] += 1.0;
    }
    grid_from_values(
        match mode {
            TrophicMode::Producer => LayerId::ProducerDensity,
            TrophicMode::Consumer => LayerId::ConsumerDensity,
            TrophicMode::Decomposer => LayerId::DecomposerDensity,
        },
        "aggregate:organisms.position → density_bins",
        "individuals_per_bin",
        bins,
        bins,
        &counts,
    )
}

/// 图层传输载荷：全量或增量。
#[derive(Debug, Clone, PartialEq)]
pub enum LayerPayload {
    Full(LayerGrid),
    /// `(cell_index, quantized_value)`，仅当变化格比例低于阈值时使用。
    /// 必须携带网格宽高：密度图是 `bins × bins`，不能按地图边长解释索引。
    Delta {
        id: LayerId,
        data_version: u64,
        min: f32,
        max: f32,
        width: u32,
        height: u32,
        changes: Vec<(u32, u16)>,
    },
}

/// 计算增量；变化比例超过 `max_ratio` 或尺寸/区间变化时退化为全量。
pub fn layer_payload(
    grid: LayerGrid,
    previous: Option<&LayerGrid>,
    max_ratio: f64,
) -> LayerPayload {
    let Some(prev) = previous else {
        return LayerPayload::Full(grid);
    };
    if prev.width != grid.width || prev.height != grid.height {
        return LayerPayload::Full(grid);
    }
    // 量化区间变化会让旧值不可比，必须发全量。
    if prev.min != grid.min || prev.max != grid.max {
        return LayerPayload::Full(grid);
    }
    let mut changes = Vec::new();
    for (idx, (a, b)) in prev.values.iter().zip(grid.values.iter()).enumerate() {
        if a != b {
            changes.push((idx as u32, *b));
        }
    }
    let ratio = changes.len() as f64 / grid.values.len().max(1) as f64;
    if ratio > max_ratio {
        // 变化面过大时增量反而更贵，直接发全量。
        return LayerPayload::Full(grid);
    }
    LayerPayload::Delta {
        id: grid.id,
        data_version: grid.data_version,
        min: grid.min,
        max: grid.max,
        width: grid.width,
        height: grid.height,
        changes,
    }
}

/// 图层二进制编码（小端）：
///
/// ```text
/// magic "CVLY" | version u32 | flags u32(0=full,1=delta)
/// layer_id 字符串长度 u32 + 字节 | data_version u64 | min f32 | max f32
/// width u32 | height u32 | count u32
/// full : count = width*height，随后 count × u16
/// delta: count = changes 数，随后 count × (u32 cell, u16 value)
/// ```
pub fn encode_layer(payload: &LayerPayload) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"CVLY");
    out.extend_from_slice(&1u32.to_le_bytes());
    match payload {
        LayerPayload::Full(grid) => {
            out.extend_from_slice(&0u32.to_le_bytes());
            let id = grid.id.as_str().as_bytes();
            out.extend_from_slice(&(id.len() as u32).to_le_bytes());
            out.extend_from_slice(id);
            out.extend_from_slice(&grid.data_version.to_le_bytes());
            out.extend_from_slice(&grid.min.to_le_bytes());
            out.extend_from_slice(&grid.max.to_le_bytes());
            out.extend_from_slice(&grid.width.to_le_bytes());
            out.extend_from_slice(&grid.height.to_le_bytes());
            out.extend_from_slice(&(grid.values.len() as u32).to_le_bytes());
            for v in &grid.values {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        LayerPayload::Delta {
            id,
            data_version,
            min,
            max,
            width,
            height,
            changes,
        } => {
            out.extend_from_slice(&1u32.to_le_bytes());
            let name = id.as_str().as_bytes();
            out.extend_from_slice(&(name.len() as u32).to_le_bytes());
            out.extend_from_slice(name);
            out.extend_from_slice(&data_version.to_le_bytes());
            out.extend_from_slice(&min.to_le_bytes());
            out.extend_from_slice(&max.to_le_bytes());
            out.extend_from_slice(&width.to_le_bytes());
            out.extend_from_slice(&height.to_le_bytes());
            out.extend_from_slice(&(changes.len() as u32).to_le_bytes());
            for (cell, v) in changes {
                out.extend_from_slice(&cell.to_le_bytes());
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    out
}

/// 解码图层帧（测试与前端解码口径一致性用）。
pub fn decode_layer(bytes: &[u8]) -> Result<DecodedLayer, String> {
    if bytes.len() < 4 || &bytes[0..4] != b"CVLY" {
        return Err("图层 magic 不匹配".to_string());
    }
    let mut pos = 4usize;
    let mut take = |n: usize| -> Result<&[u8], String> {
        if pos + n > bytes.len() {
            return Err("图层数据不足".to_string());
        }
        let s = &bytes[pos..pos + n];
        pos += n;
        Ok(s)
    };
    let u32_of = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    let version = u32_of(take(4)?);
    if version != 1 {
        return Err(format!("图层帧版本 {version} 不受支持"));
    }
    let flags = u32_of(take(4)?);
    let id_len = u32_of(take(4)?) as usize;
    let id = String::from_utf8(take(id_len)?.to_vec()).map_err(|e| e.to_string())?;
    let id = LayerId::parse(&id)?;
    let dv = take(8)?;
    let data_version = u64::from_le_bytes([dv[0], dv[1], dv[2], dv[3], dv[4], dv[5], dv[6], dv[7]]);
    let min = f32::from_bits(u32_of(take(4)?));
    let max = f32::from_bits(u32_of(take(4)?));
    let width = u32_of(take(4)?);
    let height = u32_of(take(4)?);
    let count = u32_of(take(4)?) as usize;
    if flags == 0 {
        let raw = take(count * 2)?;
        let values = raw
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        Ok(DecodedLayer {
            id,
            data_version,
            min,
            max,
            width,
            height,
            values,
            changes: Vec::new(),
        })
    } else {
        let raw = take(count * 6)?;
        let mut changes = Vec::with_capacity(count);
        for c in raw.chunks_exact(6) {
            let cell = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
            let v = u16::from_le_bytes([c[4], c[5]]);
            changes.push((cell, v));
        }
        Ok(DecodedLayer {
            id,
            data_version,
            min,
            max,
            width,
            height,
            values: Vec::new(),
            changes,
        })
    }
}

/// 解码结果。
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedLayer {
    pub id: LayerId,
    pub data_version: u64,
    pub min: f32,
    pub max: f32,
    pub width: u32,
    pub height: u32,
    pub values: Vec<u16>,
    pub changes: Vec<(u32, u16)>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use cv_world::world::{World, WorldBuildOptions};

    fn world() -> World {
        World::build(
            WorldBuildOptions::new(cv_core::WorldConfig::new(12345)).with_initial_population(64),
        )
        .unwrap()
    }

    #[test]
    fn humidity_is_explicitly_not_implemented() {
        let w = world();
        let grid = build_layer(&w, LayerId::Humidity, 8);
        assert!(matches!(grid.status, LayerStatus::NotImplemented { .. }));
        assert!(grid.source == "none");
    }

    #[test]
    fn cnp_are_three_distinct_layers() {
        let w = world();
        let c = build_layer(&w, LayerId::Carbon, 8);
        let n = build_layer(&w, LayerId::Nitrogen, 8);
        let p = build_layer(&w, LayerId::Phosphorus, 8);
        assert_eq!(c.id.ui_layer(), 4);
        assert_eq!(n.id.ui_layer(), 4);
        assert_eq!(p.id.ui_layer(), 4);
        assert_ne!(c.source, n.source);
        assert_ne!(n.source, p.source);
        // 三个图层的数值不能恒等（恒等说明被合并成单一养分分）。
        // 逐格比较：只要存在任一格 C/N/P 两两不等，即为独立场。
        let mut found_cn = false;
        let mut found_np = false;
        for idx in 0..c.values.len() {
            let x = (idx % c.width as usize) as u32;
            let y = (idx / c.width as usize) as u32;
            let (cv, nv, pv) = (
                c.cell(x, y).unwrap(),
                n.cell(x, y).unwrap(),
                p.cell(x, y).unwrap(),
            );
            if cv != nv {
                found_cn = true;
            }
            if nv != pv {
                found_np = true;
            }
        }
        assert!(found_cn && found_np, "C/N/P 必须各自独立成场");
    }

    #[test]
    fn terrain_layer_covers_all_cells() {
        let w = world();
        let grid = build_layer(&w, LayerId::Terrain, 8);
        assert_eq!(grid.values.len(), 128 * 128);
        assert_eq!(grid.min, 0.0);
        assert_eq!(grid.max, 8.0);
    }

    #[test]
    fn terrain_codes_roundtrip_without_category_shift() {
        let w = world();
        let grid = build_layer(&w, LayerId::Terrain, 8);
        for y in 0..grid.height {
            for x in 0..grid.width {
                let expected = w.terrain_at_cell(x, y).map(|t| t.code()).unwrap_or(0) as f32;
                let actual = grid.cell(x, y).unwrap().round();
                assert_eq!(
                    actual, expected,
                    "格 ({x},{y}) 反量化后必须回到原始地形码，实际 {actual}"
                );
            }
        }
    }

    #[test]
    fn density_layer_uses_bins() {
        let w = world();
        let grid = build_layer(&w, LayerId::ProducerDensity, 8);
        assert_eq!(grid.width, 8);
        assert_eq!(grid.height, 8);
        assert_eq!(grid.values.len(), 64);
    }

    #[test]
    fn layer_is_deterministic_and_versioned() {
        let w = world();
        let a = build_layer(&w, LayerId::Nitrogen, 8);
        let b = build_layer(&w, LayerId::Nitrogen, 8);
        assert_eq!(a.data_version, b.data_version);
        assert_eq!(a.values, b.values);
    }

    #[test]
    fn full_and_delta_encoding_roundtrip() {
        let w = world();
        let grid = build_layer(&w, LayerId::SoilMoisture, 8);
        let full = layer_payload(grid.clone(), None, 0.3);
        let bytes = encode_layer(&full);
        let decoded = decode_layer(&bytes).unwrap();
        assert_eq!(decoded.id, LayerId::SoilMoisture);
        assert_eq!(decoded.values, grid.values);
        assert_eq!(decoded.width, 128);

        let mut next = grid.clone();
        next.values[0] = next.values[0].wrapping_add(1);
        next.data_version ^= 1;
        let delta = layer_payload(next.clone(), Some(&grid), 0.3);
        match &delta {
            LayerPayload::Delta { changes, .. } => assert_eq!(changes.len(), 1),
            other => panic!("应发增量，实际 {other:?}"),
        }
        let decoded = decode_layer(&encode_layer(&delta)).unwrap();
        assert_eq!(decoded.changes, vec![(0u32, next.values[0])]);
        assert_eq!((decoded.width, decoded.height), (128, 128));
    }

    #[test]
    fn density_delta_keeps_bin_grid_dimensions() {
        // 密度图是 bins×bins；增量帧必须携带真实宽高，否则前端会按 128 宽解释索引。
        let payload = LayerPayload::Delta {
            id: LayerId::ProducerDensity,
            data_version: 7,
            min: 0.0,
            max: 4.0,
            width: 8,
            height: 8,
            changes: vec![(3, 42), (60, 65535)],
        };
        let decoded = decode_layer(&encode_layer(&payload)).unwrap();
        assert_eq!((decoded.width, decoded.height), (8, 8));
        assert_eq!(decoded.changes, vec![(3, 42), (60, 65535)]);
    }

    #[test]
    fn burst_change_falls_back_to_full() {
        let w = world();
        let grid = build_layer(&w, LayerId::Temperature, 8);
        let mut next = grid.clone();
        for v in next.values.iter_mut() {
            *v = v.wrapping_add(1);
        }
        next.data_version ^= 1;
        match layer_payload(next, Some(&grid), 0.3) {
            LayerPayload::Full(_) => {}
            other => panic!("大范围变化应退化为全量，实际 {other:?}"),
        }
    }
}
