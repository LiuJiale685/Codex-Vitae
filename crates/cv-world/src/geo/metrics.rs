//! 地理质量指标与检查（参数手册 §3，GEO-001–GEO-007）。
//!
//! 指标既用于 Headless 报告，也用于自动化测试的门禁判定。
//! `checks` 中每一项都给出实际值、判定阈值与是否通过，禁止“只报数字不给结论”。

use serde::{Deserialize, Serialize};

use cv_core::WorldGenerationConfig;

use super::terrain::{Geography, TerrainType};

/// 单条地理质量检查。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeoCheck {
    /// 参数 ID（如 GEO-001）。
    pub id: String,
    /// 检查项名称。
    pub name: String,
    /// 实际测量值。
    pub value: f64,
    /// 阈值说明（人类可读）。
    pub threshold: String,
    /// 是否通过。
    pub passed: bool,
}

/// 地形质量指标集合。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TerrainMetrics {
    pub cell_count: u32,
    pub land_cells: u32,
    pub land_ratio: f64,
    pub ocean_cells: u32,
    pub lake_cells: u32,
    pub river_cells: u32,
    pub beach_cells: u32,
    pub plains_cells: u32,
    pub basin_cells: u32,
    pub hills_cells: u32,
    pub mountain_cells: u32,
    /// 海岸线格数（陆地且 4 邻域含海洋）。
    pub coastline_cells: u32,
    /// 海岸线粗糙度：海岸格数的平方根 / 理论圆周长（越大越曲折）。
    pub coastline_roughness: f64,
    /// 最大的陆块占陆地比例（GEO-002 连通性）。
    pub largest_landmass_ratio: f64,
    /// 陆地连通块数量。
    pub landmass_count: u32,
    /// 高程均值（全部格）。
    pub mean_elevation: f64,
    /// 高程标准差。
    pub elevation_stddev: f64,
    /// 陆地高程均值。
    pub mean_land_elevation: f64,
    /// 河流总长度（格步长的物理距离，SBL）。
    pub river_length_sbl: f64,
    /// 河网密度：河流格数 / 陆地格数。
    pub river_density: f64,
    /// 河流最大落差（源头到出口的高程差）。
    pub river_max_drop: f64,
    /// 河流单调性：满足“下游填充高程不高于上游”的河道格比例（GEO-004）。
    pub river_downhill_ratio: f64,
    /// 湖泊数量。
    pub lake_count: u32,
    /// 洼地匹配率（GEO-005）：湖内每格都由填洼抬升产生，且湖面高程 = 溢出点高程。
    pub lake_depression_fit_ratio: f64,
    /// 内流湖（无出流通道）比例，诊断用。
    pub lake_closed_ratio: f64,
    /// 流域数量。
    pub watershed_count: u32,
    /// 最大流域的格数占比。
    pub largest_watershed_ratio: f64,
    /// 有明确出口（海洋/边界）的流域比例。
    pub watershed_outlet_resolved_ratio: f64,
    /// 与开尔文/地球图像无关的“类地性”综合评分，仅用于诊断。
    pub plausibility_score: f64,
    /// 生成指纹。
    pub generation_hash: u64,
    /// 各项检查结论。
    pub checks: Vec<GeoCheck>,
}

impl TerrainMetrics {
    pub fn evaluate(geo: &Geography, config: &WorldGenerationConfig) -> Self {
        let cell_count = geo.elevation.len() as u32;
        let counts = geo.terrain_counts();
        let land_cells = geo.land_cell_count() as u32;

        let mean_elevation = mean(&geo.elevation);
        let elevation_stddev = stddev(&geo.elevation, mean_elevation);
        let land_elevations: Vec<f64> = geo
            .elevation
            .iter()
            .zip(geo.land_mask.iter())
            .filter(|(_, land)| **land)
            .map(|(e, _)| *e)
            .collect();
        let mean_land_elevation = if land_elevations.is_empty() {
            0.0
        } else {
            mean(&land_elevations)
        };

        let coastline_cells = compute_coastline_cells(geo);
        let ideal_perimeter = 2.0 * std::f64::consts::PI * ((land_cells as f64 / std::f64::consts::PI).sqrt());
        let coastline_roughness = if ideal_perimeter > 0.0 {
            coastline_cells as f64 / ideal_perimeter
        } else {
            0.0
        };

        let (landmass_count, largest_landmass_ratio) = landmass_stats(geo);

        let river_cells = counts[TerrainType::River.code() as usize];
        let sbl_per_step = geo
            .flow_dir
            .iter()
            .map(|d| d.distance())
            .sum::<f64>();
        let _ = sbl_per_step;
        // 河长按每格 1.0 环境格 ≈ 10 SBL 计，斜向按 √2 加权。
        let mut river_length_cells = 0.0f64;
        for (i, dir) in geo.flow_dir.iter().enumerate() {
            if geo.is_river[i] && *dir != super::terrain::FlowDir::None {
                river_length_cells += dir.distance();
            }
        }
        let river_length_sbl = river_length_cells * 10.0;
        let river_density = if land_cells > 0 {
            river_cells as f64 / land_cells as f64
        } else {
            0.0
        };

        let (river_max_drop, river_downhill_ratio) = river_quality(geo);

        let lake_count = geo.lakes.len() as u32;
        // GEO-005：湖泊必须源自洼地填充——逐个湖泊复核
        //   1) 湖内每格 filled > elevation（确实被抬升）；
        //   2) 湖面高程 = 湖内最低填充高程（即溢出水高程）。
        // 无湖泊是合法世界状态（尤其 archipelago 水流短、无封闭洼地），
        // 「所有湖泊都满足条件」在空集上为真，因此按 1.0 计，而不是 0.0。
        let (lake_depression_fit_ratio, lake_closed_ratio) = if geo.lakes.is_empty() {
            (1.0, 0.0)
        } else {
            let mut fit = 0usize;
            for lake in &geo.lakes {
                let cells: Vec<usize> = (0..geo.lake_id.len())
                    .filter(|i| geo.lake_id[*i] == lake.lake_id)
                    .collect();
                if cells.is_empty() {
                    continue;
                }
                let all_lifted = cells
                    .iter()
                    .all(|i| geo.filled_elevation[*i] > geo.elevation[*i]);
                let min_filled = cells
                    .iter()
                    .map(|i| geo.filled_elevation[*i])
                    .fold(f64::INFINITY, f64::min);
                let surface_matches = (min_filled - lake.surface_elevation).abs() <= 1e-12;
                if all_lifted && surface_matches {
                    fit += 1;
                }
            }
            let closed = geo.lakes.iter().filter(|l| l.in_closed_depression).count();
            (
                fit as f64 / geo.lakes.len() as f64,
                closed as f64 / geo.lakes.len() as f64,
            )
        };

        let watershed_count = geo.watersheds.len() as u32;
        let total_watershed_cells: u32 = geo.watersheds.iter().map(|w| w.cell_count).sum();
        let largest_watershed_ratio = geo
            .watersheds
            .iter()
            .map(|w| w.cell_count)
            .max()
            .map(|c| {
                if total_watershed_cells > 0 {
                    c as f64 / total_watershed_cells as f64
                } else {
                    0.0
                }
            })
            .unwrap_or(0.0);
        let resolved = geo
            .watersheds
            .iter()
            .filter(|w| matches!(w.outlet_kind, "ocean" | "border"))
            .count() as f64;
        let watershed_outlet_resolved_ratio = if watershed_count > 0 {
            resolved / watershed_count as f64
        } else {
            0.0
        };

        let mut metrics = Self {
            cell_count,
            land_cells,
            land_ratio: land_cells as f64 / cell_count as f64,
            ocean_cells: counts[TerrainType::Ocean.code() as usize],
            lake_cells: counts[TerrainType::Lake.code() as usize],
            river_cells,
            beach_cells: counts[TerrainType::Beach.code() as usize],
            plains_cells: counts[TerrainType::Plains.code() as usize],
            basin_cells: counts[TerrainType::Basin.code() as usize],
            hills_cells: counts[TerrainType::Hills.code() as usize],
            mountain_cells: counts[TerrainType::Mountains.code() as usize],
            coastline_cells,
            coastline_roughness,
            largest_landmass_ratio,
            landmass_count,
            mean_elevation,
            elevation_stddev,
            mean_land_elevation,
            river_length_sbl,
            river_density,
            river_max_drop,
            river_downhill_ratio,
            lake_count,
            lake_depression_fit_ratio,
            lake_closed_ratio,
            watershed_count,
            largest_watershed_ratio,
            watershed_outlet_resolved_ratio,
            plausibility_score: 0.0,
            generation_hash: geo.generation_hash,
            checks: Vec::new(),
        };
        metrics.checks = build_checks(&metrics, config);
        metrics.plausibility_score = plausibility(&metrics);
        metrics
    }

    pub fn all_checks_passed(&self) -> bool {
        self.checks.iter().all(|c| c.passed)
    }

    pub fn failed_checks(&self) -> Vec<&GeoCheck> {
        self.checks.iter().filter(|c| !c.passed).collect()
    }
}

fn mean(values: &[f64]) -> f64 {
    if values.is_empty() {
        0.0
    } else {
        values.iter().sum::<f64>() / values.len() as f64
    }
}

fn stddev(values: &[f64], mean_value: f64) -> f64 {
    if values.len() < 2 {
        return 0.0;
    }
    let var = values
        .iter()
        .map(|v| {
            let d = v - mean_value;
            d * d
        })
        .sum::<f64>()
        / values.len() as f64;
    var.sqrt()
}

fn compute_coastline_cells(geo: &Geography) -> u32 {
    let w = geo.width as i32;
    let h = geo.height as i32;
    let mut count = 0u32;
    for y in 0..h {
        for x in 0..w {
            let i = y as usize * geo.width as usize + x as usize;
            if !geo.land_mask[i] {
                continue;
            }
            let mut touches_water = false;
            for (dx, dy) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
                let nx = x + dx;
                let ny = y + dy;
                if nx < 0 || ny < 0 || nx >= w || ny >= h {
                    touches_water = true;
                    break;
                }
                let ni = ny as usize * geo.width as usize + nx as usize;
                if !geo.land_mask[ni] {
                    touches_water = true;
                    break;
                }
            }
            if touches_water {
                count += 1;
            }
        }
    }
    count
}

/// 陆块连通统计（4 邻域，行优先泛洪，结果确定）。
fn landmass_stats(geo: &Geography) -> (u32, f64) {
    let w = geo.width as i32;
    let h = geo.height as i32;
    let n = geo.elevation.len();
    let mut visited = vec![false; n];
    let mut sizes: Vec<u32> = Vec::new();
    let mut queue: Vec<u32> = Vec::new();

    for start in 0..n {
        if visited[start] || !geo.land_mask[start] {
            continue;
        }
        queue.clear();
        queue.push(start as u32);
        visited[start] = true;
        let mut size = 0u32;
        let mut head = 0usize;
        while head < queue.len() {
            let cur = queue[head];
            head += 1;
            size += 1;
            let (cx, cy) = geo.coords(cur as usize);
            let cx = cx as i32;
            let cy = cy as i32;
            for (dx, dy) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
                let nx = cx + dx;
                let ny = cy + dy;
                if nx < 0 || ny < 0 || nx >= w || ny >= h {
                    continue;
                }
                let ni = ny as usize * geo.width as usize + nx as usize;
                if visited[ni] || !geo.land_mask[ni] {
                    continue;
                }
                visited[ni] = true;
                queue.push(ni as u32);
            }
        }
        sizes.push(size);
    }

    sizes.sort_unstable_by(|a, b| b.cmp(a));
    let total: u32 = sizes.iter().sum();
    let largest = sizes.first().copied().unwrap_or(0);
    let ratio = if total > 0 {
        largest as f64 / total as f64
    } else {
        0.0
    };
    (sizes.len() as u32, ratio)
}

/// 河流质量：最大落差与“下游更低”比例。
fn river_quality(geo: &Geography) -> (f64, f64) {
    let mut max_drop = 0.0f64;
    let mut checked = 0u64;
    let mut downhill = 0u64;

    for i in 0..geo.elevation.len() {
        if !geo.is_river[i] {
            continue;
        }
        let dir = geo.flow_dir[i];
        if dir == super::terrain::FlowDir::None {
            continue;
        }
        let (x, y) = geo.coords(i);
        let (dx, dy) = dir.offset();
        let nx = x as i32 + dx;
        let ny = y as i32 + dy;
        if !geo.in_bounds(nx, ny) {
            continue;
        }
        let ni = geo.idx(nx as u32, ny as u32);
        checked += 1;
        let up = geo.filled_elevation[i];
        let down = geo.filled_elevation[ni];
        if down <= up + 1e-12 {
            downhill += 1;
        }
        let drop = geo.elevation[i] - geo.elevation[ni];
        if drop > max_drop {
            max_drop = drop;
        }
    }

    let ratio = if checked > 0 {
        downhill as f64 / checked as f64
    } else {
        1.0
    };
    (max_drop, ratio)
}

/// 依据参数手册 §3 构建检查结论。
fn build_checks(m: &TerrainMetrics, config: &WorldGenerationConfig) -> Vec<GeoCheck> {
    let land_tolerance = 0.06;
    let mut checks = Vec::new();

    checks.push(GeoCheck {
        id: "GEO-001".to_string(),
        name: "陆地比例接近目标值".to_string(),
        value: m.land_ratio,
        threshold: format!(
            "目标 {} ± {}（绝对偏差）",
            config.land_ratio, land_tolerance
        ),
        passed: (m.land_ratio - config.land_ratio).abs() <= land_tolerance,
    });

    checks.push(GeoCheck {
        id: "GEO-002".to_string(),
        name: "陆地空间连通（存在主大陆）".to_string(),
        value: m.largest_landmass_ratio,
        threshold: format!(
            "最大陆块 ≥ {:.2} 的陆地面积（按陆块风格）",
            config.landmass_style.min_largest_landmass_ratio()
        ),
        passed: m.largest_landmass_ratio >= config.landmass_style.min_largest_landmass_ratio(),
    });

    checks.push(GeoCheck {
        id: "GEO-003".to_string(),
        name: "海岸线具分形曲折（非规则几何）".to_string(),
        value: m.coastline_roughness,
        threshold: "海岸粗糙度 ≥ 0.35".to_string(),
        passed: m.coastline_roughness >= 0.35,
    });

    checks.push(GeoCheck {
        id: "GEO-004".to_string(),
        name: "河流沿高程下降（无上坡河段）".to_string(),
        value: m.river_downhill_ratio,
        threshold: "≥ 0.999 的河道格下游不高于上游".to_string(),
        passed: m.river_downhill_ratio >= 0.999,
    });

    checks.push(GeoCheck {
        id: "GEO-005".to_string(),
        name: "湖泊与洼地/汇水结构匹配".to_string(),
        value: m.lake_depression_fit_ratio,
        threshold: "所有湖泊均由洼地填充产生且湖面=溢出点高程（比值 = 1.0）".to_string(),
        passed: (m.lake_depression_fit_ratio - 1.0).abs() < 1e-9,
    });

    checks.push(GeoCheck {
        id: "GEO-006".to_string(),
        name: "存在可识别的地形分层".to_string(),
        value: (m.plains_cells + m.hills_cells + m.mountain_cells) as f64
            / m.land_cells.max(1) as f64,
        threshold: "平原+丘陵+山地 ≥ 0.5 的陆地面积".to_string(),
        passed: (m.plains_cells + m.hills_cells + m.mountain_cells) as f64
            / m.land_cells.max(1) as f64
            >= 0.5,
    });

    checks.push(GeoCheck {
        id: "GEO-007".to_string(),
        name: "河网具有主干（存在大河）".to_string(),
        value: m.river_max_drop,
        threshold: "河流最大落差 > 0.05（归一化高程）".to_string(),
        passed: m.river_max_drop > 0.05,
    });

    checks.push(GeoCheck {
        id: "GEO-008".to_string(),
        name: "高程分布具有起伏".to_string(),
        value: m.elevation_stddev,
        threshold: "高程标准差 ≥ 0.05".to_string(),
        passed: m.elevation_stddev >= 0.05,
    });

    checks.push(GeoCheck {
        id: "GEO-009".to_string(),
        name: "流域出口可解析".to_string(),
        value: m.watershed_outlet_resolved_ratio,
        threshold: "≥ 0.6 的流域出口通向海洋或地图边界".to_string(),
        passed: m.watershed_outlet_resolved_ratio >= 0.6,
    });

    checks
}

/// 综合“类地合理性”评分（0–1），仅用于诊断与跨种子比较，不作为门禁。
fn plausibility(m: &TerrainMetrics) -> f64 {
    let land_score = 1.0 - ((m.land_ratio - 0.45).abs() / 0.45).min(1.0);
    let relief_score = (m.elevation_stddev / 0.15).min(1.0);
    let hydro_score = ((m.river_density / 0.04).min(1.0) + m.lake_depression_fit_ratio) * 0.5;
    let structure_score = m.largest_landmass_ratio.min(1.0);
    (land_score * 0.3 + relief_score * 0.25 + hydro_score * 0.25 + structure_score * 0.2).clamp(0.0, 1.0)
}
