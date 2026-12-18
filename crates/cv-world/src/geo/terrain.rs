//! 静态地理数据与地形处理（PRD §5.2 的“静态/缓变地理”分层）。
//!
//! 与动态环境场（温度/湿度/土壤水分/C-N-P 可用性）严格分离：
//! Stage 0 只生成静态地理；动态环境场留到后续阶段。

use cv_core::WorldGenerationConfig;

use super::noise;

/// 地形分类。用于查询与图层展示，不参与个体运动离散化。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TerrainType {
    Ocean,
    Lake,
    River,
    Beach,
    Plains,
    Basin,
    Hills,
    Mountains,
}

impl TerrainType {
    pub fn code(self) -> u8 {
        match self {
            TerrainType::Ocean => 0,
            TerrainType::Lake => 1,
            TerrainType::River => 2,
            TerrainType::Beach => 3,
            TerrainType::Plains => 4,
            TerrainType::Basin => 5,
            TerrainType::Hills => 6,
            TerrainType::Mountains => 7,
        }
    }

    pub fn from_code(code: u8) -> Option<Self> {
        Some(match code {
            0 => TerrainType::Ocean,
            1 => TerrainType::Lake,
            2 => TerrainType::River,
            3 => TerrainType::Beach,
            4 => TerrainType::Plains,
            5 => TerrainType::Basin,
            6 => TerrainType::Hills,
            7 => TerrainType::Mountains,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            TerrainType::Ocean => "ocean",
            TerrainType::Lake => "lake",
            TerrainType::River => "river",
            TerrainType::Beach => "beach",
            TerrainType::Plains => "plains",
            TerrainType::Basin => "basin",
            TerrainType::Hills => "hills",
            TerrainType::Mountains => "mountains",
        }
    }

    pub fn is_water(self) -> bool {
        matches!(self, TerrainType::Ocean | TerrainType::Lake | TerrainType::River)
    }

    pub fn is_land(self) -> bool {
        !self.is_water()
    }

    /// 后续阶段移动成本的基础权重（Stage 0 只保存，不参与行为）。
    pub fn movement_cost_weight(self) -> f64 {
        match self {
            TerrainType::Ocean => f64::INFINITY,
            TerrainType::Lake => f64::INFINITY,
            TerrainType::River => 2.0,
            TerrainType::Beach => 1.2,
            TerrainType::Plains => 1.0,
            TerrainType::Basin => 1.1,
            TerrainType::Hills => 1.6,
            TerrainType::Mountains => 2.5,
        }
    }
}

/// 水流方向（D8，8 邻域）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FlowDir {
    /// 无下游（海洋、湖泊面、内流终点或边界）。
    None,
    E,
    SE,
    S,
    SW,
    W,
    NW,
    N,
    NE,
}

impl FlowDir {
    pub const ALL: [FlowDir; 9] = [
        FlowDir::None,
        FlowDir::E,
        FlowDir::SE,
        FlowDir::S,
        FlowDir::SW,
        FlowDir::W,
        FlowDir::NW,
        FlowDir::N,
        FlowDir::NE,
    ];

    pub fn code(self) -> u8 {
        match self {
            FlowDir::None => 0,
            FlowDir::E => 1,
            FlowDir::SE => 2,
            FlowDir::S => 3,
            FlowDir::SW => 4,
            FlowDir::W => 5,
            FlowDir::NW => 6,
            FlowDir::N => 7,
            FlowDir::NE => 8,
        }
    }

    pub fn from_code(code: u8) -> Option<Self> {
        Self::ALL.get(code as usize).copied()
    }

    /// 偏移量 (dx, dy)。
    pub fn offset(self) -> (i32, i32) {
        match self {
            FlowDir::None => (0, 0),
            FlowDir::E => (1, 0),
            FlowDir::SE => (1, 1),
            FlowDir::S => (0, 1),
            FlowDir::SW => (-1, 1),
            FlowDir::W => (-1, 0),
            FlowDir::NW => (-1, -1),
            FlowDir::N => (0, -1),
            FlowDir::NE => (1, -1),
        }
    }

    pub fn distance(self) -> f64 {
        match self {
            FlowDir::None => 0.0,
            FlowDir::E | FlowDir::S | FlowDir::W | FlowDir::N => 1.0,
            _ => std::f64::consts::SQRT_2,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            FlowDir::None => "none",
            FlowDir::E => "E",
            FlowDir::SE => "SE",
            FlowDir::S => "S",
            FlowDir::SW => "SW",
            FlowDir::W => "W",
            FlowDir::NW => "NW",
            FlowDir::N => "N",
            FlowDir::NE => "NE",
        }
    }
}

/// 湖泊记录。
#[derive(Debug, Clone, PartialEq)]
pub struct LakeRecord {
    pub lake_id: u32,
    /// 湖泊水面高程。
    pub surface_elevation: f64,
    pub cell_count: u32,
    pub depth_max: f64,
    /// 中心格索引（最小索引，便于稳定展示）。
    pub centroid_cell: u32,
    /// 出口格索引；`u32::MAX` 表示无外流（内流湖）。
    pub outlet_cell: u32,
    /// 是否匹配封闭洼地（GEO-005 判据）。
    pub in_closed_depression: bool,
}

/// 流域记录。
#[derive(Debug, Clone, PartialEq)]
pub struct WatershedRecord {
    pub watershed_id: u32,
    pub cell_count: u32,
    /// 出口格索引；`u32::MAX` 表示尚未解析到出口。
    pub outlet_cell: u32,
    /// 出口类型：ocean / lake / endorheic / unresolved。
    pub outlet_kind: &'static str,
    pub max_accumulation: f64,
}

/// 静态地理数据。
#[derive(Debug, Clone)]
pub struct Geography {
    pub width: u32,
    pub height: u32,
    /// 归一化高程 [0,1]。
    pub elevation: Vec<f64>,
    /// 海平面阈值。
    pub sea_level: f64,
    /// 陆地掩膜。
    pub land_mask: Vec<bool>,
    /// 地形分类。
    pub terrain: Vec<TerrainType>,
    /// 坡度（无量纲梯度幅值）。
    pub slope: Vec<f64>,
    /// 坡向（弧度，0 = 东，逆时针）。
    pub aspect: Vec<f64>,
    /// 洼地填充后的“水力高程”，用于汇流计算。
    pub filled_elevation: Vec<f64>,
    /// D8 流向。
    pub flow_dir: Vec<FlowDir>,
    /// 汇流累积（格数，含自身）。
    pub flow_accumulation: Vec<f64>,
    /// 流域 ID；`u32::MAX` 表示未归属。
    pub basin_id: Vec<u32>,
    /// 湖泊 ID；`u32::MAX` 表示非湖泊。
    pub lake_id: Vec<u32>,
    /// 是否为河道格。
    pub is_river: Vec<bool>,
    pub lakes: Vec<LakeRecord>,
    pub watersheds: Vec<WatershedRecord>,
    /// 生成指纹。
    pub generation_hash: u64,
}

impl Geography {
    pub fn allocate(width: u32, height: u32) -> Self {
        let n = width as usize * height as usize;
        Self {
            width,
            height,
            elevation: vec![0.0; n],
            sea_level: 0.5,
            land_mask: vec![false; n],
            terrain: vec![TerrainType::Ocean; n],
            slope: vec![0.0; n],
            aspect: vec![0.0; n],
            filled_elevation: vec![0.0; n],
            flow_dir: vec![FlowDir::None; n],
            flow_accumulation: vec![1.0; n],
            basin_id: vec![u32::MAX; n],
            lake_id: vec![u32::MAX; n],
            is_river: vec![false; n],
            lakes: Vec::new(),
            watersheds: Vec::new(),
            generation_hash: 0,
        }
    }

    #[inline]
    pub fn idx(&self, x: u32, y: u32) -> usize {
        y as usize * self.width as usize + x as usize
    }

    #[inline]
    pub fn coords(&self, index: usize) -> (u32, u32) {
        let w = self.width as usize;
        ((index % w) as u32, (index / w) as u32)
    }

    #[inline]
    pub fn in_bounds(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && (x as u32) < self.width && (y as u32) < self.height
    }

    pub fn land_cell_count(&self) -> usize {
        self.land_mask.iter().filter(|v| **v).count()
    }

    pub fn terrain_counts(&self) -> [u32; 8] {
        let mut counts = [0u32; 8];
        for t in &self.terrain {
            counts[t.code() as usize] += 1;
        }
        counts
    }
}

/// 构建高程场。
///
/// 组成：
/// - 大陆径向掩膜（保证有明确的海岸线而不是满图噪点）；
/// - 域扭曲 fBm（大陆轮廓自然）；
/// - 脊状噪声（山脉），受纬度/经向调制；
/// - 盆地柔化（在低洼区域压低高程，形成可识别盆地）。
pub fn build_elevation_field(
    config: &WorldGenerationConfig,
    width: u32,
    height: u32,
    seed: u64,
) -> Vec<f64> {
    let w = width as f64;
    let h = height as f64;
    let cell_count = width as usize * height as usize;
    let mut elevation = vec![0.0f64; cell_count];

    // 大陆中心数量与位置：由种子确定，保证确定性。
    let is_archipelago = matches!(
        config.landmass_style,
        cv_core::WorldGenerationStyle::Archipelago
    );
    let is_highland = matches!(
        config.landmass_style,
        cv_core::WorldGenerationStyle::Highland
    );

    let centers: Vec<(f64, f64, f64)> = if is_archipelago {
        (0..4)
            .map(|i| {
                let cx = 0.18 + 0.64 * noise::derive_unit(seed, 100 + i * 3);
                let cy = 0.18 + 0.64 * noise::derive_unit(seed, 101 + i * 3);
                let weight = 0.55 + 0.45 * noise::derive_unit(seed, 102 + i * 3);
                (cx * w, cy * h, weight)
            })
            .collect()
    } else {
        let cx = (0.42 + 0.16 * noise::derive_unit(seed, 100)) * w;
        let cy = (0.42 + 0.16 * noise::derive_unit(seed, 101)) * h;
        vec![(cx, cy, 1.0)]
    };

    let primary_radius = if is_archipelago { 0.28 } else { 0.42 };
    let secondary_radius = if is_archipelago { 0.22 } else { 0.30 };

    for y in 0..height {
        for x in 0..width {
            let i = y as usize * width as usize + x as usize;
            let fx = (x as f64 + 0.5) / w;
            let fy = (y as f64 + 0.5) / h;

            // 径向掩膜：到最近大陆中心的归一化距离。
            let mut best: Option<(f64, f64)> = None;
            for (ci, (cx, cy, weight)) in centers.iter().enumerate() {
                let dx = (x as f64 + 0.5 - cx) / w;
                let dy = (y as f64 + 0.5 - cy) / h;
                // 按椭圆距离，避免中心过于圆。
                let stretch = 1.0 + 0.35 * noise::derive_unit(seed, 200 + ci as u32);
                let dist = ((dx * stretch).powi(2) + (dy / stretch).powi(2)).sqrt();
                let score = dist / weight;
                if best.map_or(true, |(b, _)| score < b) {
                    best = Some((score, dist));
                }
            }
            let (score, _dist) = best.unwrap_or((1.0, 1.0));

            let radius = if centers.len() > 1 {
                secondary_radius
            } else {
                primary_radius
            };
            let mask = 1.0 - (score / radius).clamp(0.0, 1.0);

            // 域扭曲 fBm。
            let warp_strength = if is_highland { 0.10 } else { 0.14 };
            let (wx, wy) = noise::warp(seed, fx * 4.0, fy * 4.0, warp_strength);
            let base = noise::fbm(seed, wx * 3.5, wy * 3.5, config.noise_octaves);

            // 脊状山脉：带状调制，避免全图均匀分布。
            let ridge_raw = noise::ridged(
                seed ^ 0x5EED,
                fx * 5.0 + 0.7,
                fy * 5.0 + 1.3,
                config.noise_octaves.saturating_sub(2).max(2),
            );
            let ridge_weight = 0.5 + 0.5 * noise::value_noise(seed ^ 0x7777, fx * 2.5, fy * 2.5);
            let ridge = ridge_raw * ridge_weight;

            // 盆地：在中低频噪声低谷处下压。
            let basin_raw = noise::fbm(seed ^ 0x3333, fx * 2.0 + 11.0, fy * 2.0 + 5.0, 3);
            let basin = if basin_raw < 0.45 {
                (0.45 - basin_raw) / 0.45
            } else {
                0.0
            };

            let relief = config.relief_scale;
            let mut e = 0.55 * mask + 0.45 * base;
            e += ridge * 0.35 * relief * mask;
            e -= basin * 0.18 * mask;
            if is_highland {
                e += 0.12 * mask;
            }
            elevation[i] = e.clamp(0.0, 1.0);
        }
    }

    // 轻度平滑，消除单格尖峰（保证“不是随机散点拼接”）。
    smooth_field(&mut elevation, width, height, 2);
    elevation
}

/// 3×3 均值平滑，边界保持。
pub fn smooth_field(field: &mut [f64], width: u32, height: u32, passes: u32) {
    let w = width as usize;
    let h = height as usize;
    let mut scratch = field.to_vec();
    for _ in 0..passes {
        for y in 0..h {
            for x in 0..w {
                let mut sum = 0.0;
                let mut count = 0.0;
                for dy in -1i32..=1 {
                    for dx in -1i32..=1 {
                        let nx = x as i32 + dx;
                        let ny = y as i32 + dy;
                        if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                            continue;
                        }
                        sum += field[ny as usize * w + nx as usize];
                        count += 1.0;
                    }
                }
                scratch[y * w + x] = sum / count;
            }
        }
        field.copy_from_slice(&scratch);
    }
}

/// 按目标陆地比例选择海平面分位。
pub fn choose_sea_level(elevation: &[f64], land_ratio: f64) -> f64 {
    if elevation.is_empty() {
        return 0.5;
    }
    let mut sorted: Vec<f64> = elevation.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let target_land = land_ratio.clamp(0.0, 1.0);
    // 陆地比例 = 高于阈值的格数占比 → 阈值分位 = 1 - land_ratio。
    let quantile = 1.0 - target_land;
    let idx = ((sorted.len() - 1) as f64 * quantile).round() as usize;
    let idx = idx.min(sorted.len() - 1);
    sorted[idx]
}

/// 计算坡度与坡向（中心差分）。
pub fn compute_slope_aspect(geo: &mut Geography) {
    let w = geo.width as i32;
    let h = geo.height as i32;
    let elev = geo.elevation.clone();
    for y in 0..h {
        for x in 0..w {
            let i = y as usize * geo.width as usize + x as usize;
            let left = if x > 0 { elev[i - 1] } else { elev[i] };
            let right = if x < w - 1 { elev[i + 1] } else { elev[i] };
            let up = if y > 0 {
                elev[i - geo.width as usize]
            } else {
                elev[i]
            };
            let down = if y < h - 1 {
                elev[i + geo.width as usize]
            } else {
                elev[i]
            };
            let dzdx = (right - left) * 0.5;
            let dzdy = (down - up) * 0.5;
            geo.slope[i] = (dzdx * dzdx + dzdy * dzdy).sqrt();
            // 坡向按“最陡下降方向”。
            geo.aspect[i] = (-dzdy).atan2(-dzdx);
        }
    }
}

/// 地形分类（在河湖提取之后调用）。
pub fn classify_terrain(geo: &mut Geography) {
    // 先按高程统计陆地分位，用于划分平原/丘陵/山地。
    let mut land_elevations: Vec<f64> = Vec::new();
    for i in 0..geo.elevation.len() {
        if geo.land_mask[i] {
            land_elevations.push(geo.elevation[i]);
        }
    }
    land_elevations.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let quantile = |q: f64| -> f64 {
        if land_elevations.is_empty() {
            geo.sea_level
        } else {
            let idx = ((land_elevations.len() - 1) as f64 * q).round() as usize;
            land_elevations[idx.min(land_elevations.len() - 1)]
        }
    };
    let hills_threshold = quantile(0.62);
    let mountain_threshold = quantile(0.88);
    let beach_band = 0.012;

    for i in 0..geo.elevation.len() {
        let e = geo.elevation[i];
        geo.terrain[i] = if !geo.land_mask[i] {
            TerrainType::Ocean
        } else if geo.lake_id[i] != u32::MAX {
            TerrainType::Lake
        } else if geo.is_river[i] {
            TerrainType::River
        } else if e <= geo.sea_level + beach_band {
            TerrainType::Beach
        } else if e >= mountain_threshold {
            TerrainType::Mountains
        } else if e >= hills_threshold {
            TerrainType::Hills
        } else if geo.slope[i] < 0.004 && geo.flow_accumulation[i] < 4.0 {
            // 低坡、低汇流的平坦低地判定为盆地。
            TerrainType::Basin
        } else {
            TerrainType::Plains
        };
    }
}
