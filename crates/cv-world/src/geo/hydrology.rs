//! 水文骨架：洼地填充、D8 汇流、流域、河流与湖泊。
//!
//! 算法选择与理由（ADR-0004）：
//! - **Priority-Flood + ε**（Barnes, Lehman & Mulla 2014）：一次遍历同时完成洼地填充与
//!   排水路径构造，复杂度 O(n log n)。填充后高程严格单调上升（远离出口），因此
//!   每个陆地格必然存在严格下降的邻居，D8 流向不会形成环，也不需要额外的平坦区处理。
//! - **D8 单流向**：简单、确定、可复现；Stage 0 不需要多流向分配。
//! - 河流 = 汇流累积超过阈值的陆地非湖泊格；湖泊 = 填充量与原始高程差超过阈值的连通区域，
//!   与洼地天然对应（满足 GEO-005“湖泊与洼地/汇水结构匹配”）。

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use cv_core::WorldGenerationConfig;

use super::terrain::{FlowDir, Geography, LakeRecord, TerrainType, WatershedRecord};

/// Priority-Flood 的 ε 增量。足够小以保证不影响高程排序，足够大以克服 f64 精度。
const EPS: f64 = 1e-5;

/// 判定“被填充成湖”的最小抬升量。
const LAKE_ELEVATION_EPS: f64 = 0.5 * EPS;

/// 堆条目：按高程升序，索引作为确定性 tie-break。
#[derive(Debug, Clone, Copy)]
struct HeapEntry {
    elevation: f64,
    index: u32,
}

impl PartialEq for HeapEntry {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for HeapEntry {}

impl PartialOrd for HeapEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for HeapEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        match self.elevation.partial_cmp(&other.elevation) {
            Some(Ordering::Equal) | None => other.index.cmp(&self.index),
            Some(ord) => ord,
        }
    }
}

/// 洼地填充 + 排水路径（Priority-Flood + ε）。
pub fn fill_depressions(geo: &mut Geography) {
    let w = geo.width as i32;
    let h = geo.height as i32;
    let n = geo.elevation.len();
    let mut closed = vec![false; n];
    let mut filled = geo.elevation.clone();
    let mut heap: BinaryHeap<std::cmp::Reverse<HeapEntry>> = BinaryHeap::new();

    // 种子：海洋格与地图边界格（水可以流出地图）。
    for y in 0..h {
        for x in 0..w {
            let i = y as usize * geo.width as usize + x as usize;
            let is_border = x == 0 || y == 0 || x == w - 1 || y == h - 1;
            if geo.land_mask[i] && !is_border {
                continue;
            }
            closed[i] = true;
            heap.push(std::cmp::Reverse(HeapEntry {
                elevation: filled[i],
                index: i as u32,
            }));
        }
    }

    while let Some(std::cmp::Reverse(entry)) = heap.pop() {
        let (cx, cy) = geo.coords(entry.index as usize);
        let cx = cx as i32;
        let cy = cy as i32;
        for dir in FlowDir::ALL.iter() {
            if *dir == FlowDir::None {
                continue;
            }
            let (dx, dy) = dir.offset();
            let nx = cx + dx;
            let ny = cy + dy;
            if nx < 0 || ny < 0 || nx >= w || ny >= h {
                continue;
            }
            let ni = ny as usize * geo.width as usize + nx as usize;
            if closed[ni] {
                continue;
            }
            closed[ni] = true;
            let raised = entry.elevation + EPS;
            if filled[ni] < raised {
                filled[ni] = raised;
            }
            heap.push(std::cmp::Reverse(HeapEntry {
                elevation: filled[ni],
                index: ni as u32,
            }));
        }
    }

    geo.filled_elevation = filled;
}

/// 计算 D8 流向（基于填充后高程的最陡下降）。
pub fn compute_flow_directions(geo: &mut Geography) {
    let w = geo.width as i32;
    let h = geo.height as i32;
    let filled = geo.filled_elevation.clone();
    for y in 0..h {
        for x in 0..w {
            let i = y as usize * geo.width as usize + x as usize;
            if !geo.land_mask[i] {
                geo.flow_dir[i] = FlowDir::None;
                continue;
            }
            let here = filled[i];
            let mut best_dir = FlowDir::None;
            let mut best_slope = 0.0f64;
            // 固定方向顺序 + 严格大于 → 结果与遍历顺序无关的确定性 tie-break。
            for dir in FlowDir::ALL.iter() {
                if *dir == FlowDir::None {
                    continue;
                }
                let (dx, dy) = dir.offset();
                let nx = x + dx;
                let ny = y + dy;
                if nx < 0 || ny < 0 || nx >= w || ny >= h {
                    continue;
                }
                let ni = ny as usize * geo.width as usize + nx as usize;
                let drop = here - filled[ni];
                if drop <= 0.0 {
                    continue;
                }
                let slope = drop / dir.distance();
                if slope > best_slope + 1e-15 {
                    best_slope = slope;
                    best_dir = *dir;
                }
            }
            geo.flow_dir[i] = best_dir;
        }
    }
}

/// 识别湖泊（填充抬升量超过阈值的陆地连通区域）。
fn detect_lakes(geo: &mut Geography, config: &WorldGenerationConfig) {
    let w = geo.width as i32;
    let h = geo.height as i32;
    let n = geo.elevation.len();
    let mut visited = vec![false; n];
    let mut lakes: Vec<LakeRecord> = Vec::new();
    let mut queue: Vec<u32> = Vec::new();

    for start in 0..n {
        if visited[start] {
            continue;
        }
        let lifted = geo.filled_elevation[start] - geo.elevation[start];
        if !geo.land_mask[start] || lifted <= LAKE_ELEVATION_EPS {
            continue;
        }
        // 区域泛洪（固定扫描顺序，结果确定）。
        let lake_id = lakes.len() as u32;
        queue.clear();
        queue.push(start as u32);
        visited[start] = true;
        let mut cells: Vec<u32> = Vec::new();
        // 湖面（溢出水高程）= 湖内最低的填充高程；即水一旦蓄到该高度即外溢。
        let mut surface = geo.filled_elevation[start];
        let mut depth_max = 0.0f64;
        let mut min_filled_index = start as u32;
        let mut min_filled_value = geo.filled_elevation[start];
        // 质心累加（用于记录，保持确定性）。
        let mut sum_x = 0.0f64;
        let mut sum_y = 0.0f64;

        let mut head = 0usize;
        while head < queue.len() {
            let cur = queue[head];
            head += 1;
            cells.push(cur);
            let ci = cur as usize;
            surface = surface.min(geo.filled_elevation[ci]);
            let depth = geo.filled_elevation[ci] - geo.elevation[ci];
            depth_max = depth_max.max(depth);
            if geo.filled_elevation[ci] < min_filled_value {
                min_filled_value = geo.filled_elevation[ci];
                min_filled_index = cur;
            }
            let (cx, cy) = geo.coords(ci);
            sum_x += cx as f64;
            sum_y += cy as f64;
            let cx = cx as i32;
            let cy = cy as i32;
            for dir in FlowDir::ALL.iter() {
                if *dir == FlowDir::None {
                    continue;
                }
                let (dx, dy) = dir.offset();
                let nx = cx + dx;
                let ny = cy + dy;
                if nx < 0 || ny < 0 || nx >= w || ny >= h {
                    continue;
                }
                let ni = ny as usize * geo.width as usize + nx as usize;
                if visited[ni] || !geo.land_mask[ni] {
                    continue;
                }
                if geo.filled_elevation[ni] - geo.elevation[ni] <= LAKE_ELEVATION_EPS {
                    continue;
                }
                visited[ni] = true;
                queue.push(ni as u32);
            }
        }

        if (cells.len() as u32) < config.lake_min_area_cells {
            // 面积过小：不登记为湖泊，但保留填充高程（不影响排水路径）。
            continue;
        }

        // 质心取最接近几何中心的湖内格（按索引升序扫描 → 确定性）。
        cells.sort_unstable();
        let mx = sum_x / cells.len() as f64;
        let my = sum_y / cells.len() as f64;
        let mut centroid_cell = cells[0];
        let mut best_d2 = f64::INFINITY;
        for cell in &cells {
            let (cx, cy) = geo.coords(*cell as usize);
            let d2 = (cx as f64 - mx).powi(2) + (cy as f64 - my).powi(2);
            if d2 < best_d2 {
                best_d2 = d2;
                centroid_cell = *cell;
            }
        }
        // 出口 = 湖内最低填充格的下游格（溢流点）。
        let outlet_cell = downstream_of(geo, min_filled_index);

        for cell in &cells {
            geo.lake_id[*cell as usize] = lake_id;
        }
        lakes.push(LakeRecord {
            lake_id,
            surface_elevation: surface,
            cell_count: cells.len() as u32,
            depth_max,
            centroid_cell,
            outlet_cell,
            in_closed_depression: false,
        });
    }

    geo.lakes = lakes;
}

#[inline]
fn downstream_of(geo: &Geography, index: u32) -> u32 {
    let dir = geo.flow_dir[index as usize];
    if dir == FlowDir::None {
        return u32::MAX;
    }
    let (x, y) = geo.coords(index as usize);
    let (dx, dy) = dir.offset();
    let nx = x as i32 + dx;
    let ny = y as i32 + dy;
    if !geo.in_bounds(nx, ny) {
        return u32::MAX;
    }
    geo.idx(nx as u32, ny as u32) as u32
}

/// 计算汇流累积（按填充高程降序累加）。
pub fn compute_accumulation(geo: &mut Geography) {
    let n = geo.elevation.len();
    let mut order: Vec<u32> = (0..n as u32)
        .filter(|i| geo.land_mask[*i as usize])
        .collect();
    // 高程降序；同高程按索引升序，保证确定性。
    order.sort_by(|a, b| {
        let ea = geo.filled_elevation[*a as usize];
        let eb = geo.filled_elevation[*b as usize];
        match eb.partial_cmp(&ea) {
            Some(Ordering::Equal) => a.cmp(b),
            Some(ord) => ord,
            None => a.cmp(b),
        }
    });

    let mut acc = vec![0.0f64; n];
    for i in 0..n {
        if geo.land_mask[i] {
            acc[i] = 1.0;
        }
    }
    for idx in &order {
        let i = *idx as usize;
        let dir = geo.flow_dir[i];
        if dir == FlowDir::None {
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
        acc[ni] += acc[i];
    }
    geo.flow_accumulation = acc;
}

/// 提取河流（汇流累积阈值）并回溯湖泊的封闭性。
pub fn extract_rivers_and_lakes(geo: &mut Geography, config: &WorldGenerationConfig) {
    let threshold = config.river_accumulation_threshold;
    for i in 0..geo.elevation.len() {
        geo.is_river[i] = geo.land_mask[i]
            && geo.lake_id[i] == u32::MAX
            && geo.flow_accumulation[i] >= threshold;
    }

    // 湖泊封闭性：出口能否到达海洋/边界。
    let ocean_reachable = reachability_to_ocean(geo);
    for lake in geo.lakes.iter_mut() {
        let closed = match lake.outlet_cell {
            u32::MAX => true,
            outlet => !ocean_reachable[outlet as usize],
        };
        lake.in_closed_depression = closed;
    }
}

/// 计算每个格子是否能沿流向到达海洋或地图边界。
///
/// 由于 D8 流向在填充高程上严格单调下降（见 `fill_depressions` 的 ε 构造），
/// 按填充高程**升序**处理即可一趟收敛：下游格必定先于上游格被解析。
fn reachability_to_ocean(geo: &Geography) -> Vec<bool> {
    let n = geo.elevation.len();
    let mut reach = vec![false; n];

    let mut order = ascending_order(geo);
    for i in 0..n {
        if !geo.land_mask[i] {
            reach[i] = true;
        }
    }
    for idx in order.drain(..) {
        let i = idx as usize;
        if reach[i] || !geo.land_mask[i] {
            continue;
        }
        let dir = geo.flow_dir[i];
        if dir == FlowDir::None {
            let (x, y) = geo.coords(i);
            reach[i] = is_border(x, y, geo.width, geo.height);
            continue;
        }
        let (x, y) = geo.coords(i);
        let (dx, dy) = dir.offset();
        let nx = x as i32 + dx;
        let ny = y as i32 + dy;
        if !geo.in_bounds(nx, ny) {
            reach[i] = true;
            continue;
        }
        let ni = geo.idx(nx as u32, ny as u32);
        reach[i] = reach[ni];
    }
    reach
}

/// 陆地格按填充高程升序（同高程按索引升序，保证确定性）。
fn ascending_order(geo: &Geography) -> Vec<u32> {
    let mut order: Vec<u32> = (0..geo.elevation.len() as u32)
        .filter(|i| geo.land_mask[*i as usize])
        .collect();
    order.sort_by(|a, b| {
        let ea = geo.filled_elevation[*a as usize];
        let eb = geo.filled_elevation[*b as usize];
        match ea.partial_cmp(&eb) {
            Some(Ordering::Equal) => a.cmp(b),
            Some(ord) => ord,
            None => a.cmp(b),
        }
    });
    order
}

#[inline]
fn is_border(x: u32, y: u32, width: u32, height: u32) -> bool {
    x == 0 || y == 0 || x + 1 == width || y + 1 == height
}

/// 汇总流域：把每个陆地格归属到其最终出口格。
///
/// 同样按填充高程升序处理，因此 `terminal[下游]` 必定已解析。
pub fn summarize_watersheds(geo: &Geography) -> Vec<WatershedRecord> {
    let n = geo.elevation.len();
    let mut terminal = vec![u32::MAX; n];
    let mut terminal_kind: Vec<&'static str> = vec!["unresolved"; n];

    for idx in ascending_order(geo) {
        let i = idx as usize;
        let dir = geo.flow_dir[i];
        if dir == FlowDir::None {
            let (x, y) = geo.coords(i);
            terminal[i] = i as u32;
            terminal_kind[i] = if is_border(x, y, geo.width, geo.height) {
                "border"
            } else {
                "endorheic"
            };
            continue;
        }
        let (x, y) = geo.coords(i);
        let (dx, dy) = dir.offset();
        let nx = x as i32 + dx;
        let ny = y as i32 + dy;
        if !geo.in_bounds(nx, ny) {
            terminal[i] = i as u32;
            terminal_kind[i] = "border";
            continue;
        }
        let ni = geo.idx(nx as u32, ny as u32);
        if !geo.land_mask[ni] {
            terminal[i] = ni as u32;
            terminal_kind[i] = "ocean";
        } else {
            terminal[i] = terminal[ni];
            terminal_kind[i] = terminal_kind[ni];
        }
    }

    // 分组统计。
    use std::collections::BTreeMap;
    let mut groups: BTreeMap<u32, (u32, f64, &'static str)> = BTreeMap::new();
    for i in 0..n {
        if !geo.land_mask[i] || terminal[i] == u32::MAX {
            continue;
        }
        let kind = if terminal_kind[i] == "unresolved" {
            // 理论上不可达；保留显式标记以便诊断，而不是伪装成已解析。
            "unresolved"
        } else {
            terminal_kind[i]
        };
        let entry = groups.entry(terminal[i]).or_insert((0, 0.0, kind));
        entry.0 += 1;
        entry.1 = entry.1.max(geo.flow_accumulation[i]);
    }

    let mut records: Vec<WatershedRecord> = groups
        .into_iter()
        .map(|(terminal_cell, (count, max_acc, kind))| WatershedRecord {
            watershed_id: terminal_cell,
            cell_count: count,
            outlet_cell: terminal_cell,
            outlet_kind: kind,
            max_accumulation: max_acc,
        })
        .collect();

    // 面积降序，ID 升序 tie-break。
    records.sort_by(|a, b| {
        b.cell_count
            .cmp(&a.cell_count)
            .then(a.watershed_id.cmp(&b.watershed_id))
    });
    records
}

/// 完整水文流程。
pub fn compute_drainage(geo: &mut Geography, config: &WorldGenerationConfig) {
    fill_depressions(geo);
    compute_flow_directions(geo);
    detect_lakes(geo, config);
    compute_accumulation(geo);
    // 湖泊识别后，湖面格归类为湖泊地形（覆盖后续分类前的临时状态）。
    for i in 0..geo.elevation.len() {
        if geo.lake_id[i] != u32::MAX && geo.terrain[i] == TerrainType::Ocean {
            geo.terrain[i] = TerrainType::Lake;
        }
    }
}
