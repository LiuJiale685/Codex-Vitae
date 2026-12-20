//! 地形等高线派生（Stage 3，`contour` 段）。
//!
//! 输入是只读的 `Geography.elevation`；输出是纯派生网格与线段。
//! 不写世界状态、不进入哈希、不参与决策；只在 UI 请求时计算。
//! 线段用 Marching Squares 在格边线性插值，端点严格落在等高线值上。

use serde::{Deserialize, Serialize};

use cv_world::world::World;

/// 等高线参数。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContourParams {
    /// 等高距（高程单位）。
    pub interval: f64,
    /// 每多少条画一条主等高线。
    pub major_multiple: u32,
    /// 最低可请求的观察级别（字符串口径，由 UI 校验）。
    pub min_zoom: String,
}

impl Default for ContourParams {
    fn default() -> Self {
        Self {
            interval: 0.05,
            major_multiple: 5,
            min_zoom: "region".to_string(),
        }
    }
}

impl ContourParams {
    pub fn validate(&self) -> Result<(), String> {
        if !(self.interval.is_finite() && self.interval > 0.0) {
            return Err("contour.interval 必须为正有限值".to_string());
        }
        if self.major_multiple == 0 {
            return Err("contour.major_multiple 必须 ≥ 1".to_string());
        }
        if !["region", "habitat", "organism"].contains(&self.min_zoom.as_str()) {
            return Err("contour.min_zoom 必须是 region/habitat/organism".to_string());
        }
        Ok(())
    }
}

/// 等高线段（坐标为格坐标，端点高程等于 `level`）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ContourSegment {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
    pub level: f64,
    pub major: bool,
}

/// 等高线派生网格。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContourGrid {
    pub width: u32,
    pub height: u32,
    /// 每格所属高程带（`floor((elev - min) / interval)`）。
    pub bands: Vec<u16>,
    pub levels: Vec<f64>,
    pub segments: Vec<ContourSegment>,
    pub interval: f64,
    pub major_multiple: u32,
    /// 派生所依据的地理指纹（缓存键的一部分）。
    pub generation_hash: u64,
}

/// 由世界高程场派生等高线。`interval <= 0` 或高程场为空时返回空结果。
pub fn derive_contours(world: &World, interval: f64, major_multiple: u32) -> ContourGrid {
    let geo = world.geography();
    let width = geo.width;
    let height = geo.height;
    let elev = &geo.elevation;
    let mut grid = ContourGrid {
        width,
        height,
        bands: Vec::new(),
        levels: Vec::new(),
        segments: Vec::new(),
        interval,
        major_multiple,
        generation_hash: geo.generation_hash,
    };
    if elev.is_empty() || !(interval.is_finite() && interval > 0.0) {
        return grid;
    }
    let (mut min, mut max) = (f64::INFINITY, f64::NEG_INFINITY);
    for v in elev {
        min = min.min(*v);
        max = max.max(*v);
    }
    if !min.is_finite() || !max.is_finite() || max <= min {
        return grid;
    }
    grid.bands = elev
        .iter()
        .map(|v| (((v - min) / interval).floor().max(0.0)) as u16)
        .collect();

    let mut levels = Vec::new();
    let mut level = (min / interval).ceil() * interval;
    while level < max {
        levels.push(level);
        level += interval;
        if levels.len() > 4096 {
            break;
        }
    }
    grid.levels = levels.clone();

    let mut segments = Vec::new();
    for y in 0..height.saturating_sub(1) {
        for x in 0..width.saturating_sub(1) {
            let idx = |x: u32, y: u32| (y * width + x) as usize;
            let e00 = elev[idx(x, y)];
            let e10 = elev[idx(x + 1, y)];
            let e11 = elev[idx(x + 1, y + 1)];
            let e01 = elev[idx(x, y + 1)];
            for (li, level) in levels.iter().enumerate() {
                let mut points: Vec<(f64, f64)> = Vec::with_capacity(4);
                let mut push_edge = |a: f64, b: f64, ax: f64, ay: f64, bx: f64, by: f64| {
                    if (a < *level) != (b < *level) && (a - b).abs() > f64::EPSILON {
                        let t = (level - a) / (b - a);
                        points.push((ax + (bx - ax) * t, ay + (by - ay) * t));
                    }
                };
                push_edge(e00, e10, x as f64, y as f64, x as f64 + 1.0, y as f64);
                push_edge(e10, e11, x as f64 + 1.0, y as f64, x as f64 + 1.0, y as f64 + 1.0);
                push_edge(e01, e11, x as f64, y as f64 + 1.0, x as f64 + 1.0, y as f64 + 1.0);
                push_edge(e00, e01, x as f64, y as f64, x as f64, y as f64 + 1.0);
                let major = major_multiple > 0 && li as u32 % major_multiple == 0;
                if points.len() == 2 {
                    segments.push(ContourSegment {
                        x1: points[0].0,
                        y1: points[0].1,
                        x2: points[1].0,
                        y2: points[1].1,
                        level: *level,
                        major,
                    });
                } else if points.len() == 4 {
                    // 鞍点：拆成两段，避免跨格乱连。
                    segments.push(ContourSegment {
                        x1: points[0].0,
                        y1: points[0].1,
                        x2: points[1].0,
                        y2: points[1].1,
                        level: *level,
                        major,
                    });
                    segments.push(ContourSegment {
                        x1: points[2].0,
                        y1: points[2].1,
                        x2: points[3].0,
                        y2: points[3].1,
                        level: *level,
                        major,
                    });
                }
            }
        }
    }
    grid.segments = segments;
    grid
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn params_validate() {
        assert!(ContourParams::default().validate().is_ok());
        let mut p = ContourParams::default();
        p.interval = 0.0;
        assert!(p.validate().is_err());
    }
}
