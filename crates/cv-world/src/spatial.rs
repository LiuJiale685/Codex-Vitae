//! 连续坐标下的空间索引（技术架构 §8，参数手册 SPATIAL-001/002）。
//!
//! 设计：
//! - 世界坐标以 SBL 为单位，环境格 = 10 SBL。索引桶尺寸以环境格为粒度，
//!   避免桶尺寸随个体体型变化而漂移。
//! - 桶内保存 `(OrganismId, x, y)`，查询时按 ID 升序输出，因此**查询顺序完全确定**，
//!   不依赖哈希遍历顺序或插入顺序。
//! - 支持注册、更新、移除、批量重建、邻域与半径查询。
//! - 不持久化：属于派生缓存，快照恢复后由实体列表重建（PRD §5.2）。

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use cv_core::OrganismId;

/// 空间索引条目。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpatialEntry {
    pub id: OrganismId,
    pub x: f64,
    pub y: f64,
}

/// 网格空间索引。
///
/// 使用 `BTreeMap` 而非 `HashMap`：查询与遍历顺序严格由键（桶坐标）与 ID 决定，
/// 保证报告与测试可复现。
#[derive(Debug, Clone)]
pub struct SpatialHash {
    /// 桶尺寸（SBL）。默认等于一个环境格（10 SBL）。
    bucket_size: f64,
    /// 世界坐标上界（SBL），用于坐标校验。
    max_x: f64,
    max_y: f64,
    /// cell bucket → 条目集合（按 ID 排序）。
    ///
    /// 每个条目存 `(id, x.to_bits(), y.to_bits())`：桶内自带坐标，
    /// 邻域扫描不必再回到 `entries` 做一次 `BTreeMap` 查找。
    /// 5,000 个体压测中单 Tick 有数百万次候选扫描，这次查找是主要热点。
    buckets: BTreeMap<(i32, i32), BTreeSet<(u64, u64, u64)>>,
    /// ID → 条目（用于更新/移除/按 ID 查询）。
    entries: BTreeMap<u64, SpatialEntry>,
}

/// 桶内条目键：`(id, x.to_bits(), y.to_bits())`，按字典序即按 ID 升序。
#[inline]
fn bucket_key(id: u64, x: f64, y: f64) -> (u64, u64, u64) {
    (id, x.to_bits(), y.to_bits())
}

impl SpatialHash {
    /// 以环境格尺寸创建索引。`world_width_sbl / world_height_sbl` 为世界坐标上界。
    pub fn new(bucket_size: f64, world_width_sbl: f64, world_height_sbl: f64) -> Self {
        assert!(bucket_size > 0.0, "bucket_size 必须为正");
        Self {
            bucket_size,
            max_x: world_width_sbl,
            max_y: world_height_sbl,
            buckets: BTreeMap::new(),
            entries: BTreeMap::new(),
        }
    }

    pub fn bucket_size(&self) -> f64 {
        self.bucket_size
    }

    /// 世界坐标上界（SBL）。个体移动后需要钳制在此范围内。
    pub fn world_max(&self) -> (f64, f64) {
        (self.max_x, self.max_y)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[inline]
    fn bucket_key(&self, x: f64, y: f64) -> (i32, i32) {
        (
            (x / self.bucket_size).floor() as i32,
            (y / self.bucket_size).floor() as i32,
        )
    }

    /// 坐标是否在世界范围内。越界坐标拒绝注册，避免静默漂移。
    pub fn in_world(&self, x: f64, y: f64) -> bool {
        x.is_finite()
            && y.is_finite()
            && x >= 0.0
            && y >= 0.0
            && x <= self.max_x
            && y <= self.max_y
    }

    /// 注册个体位置。重复注册同一 ID 视为“更新”。
    pub fn insert(&mut self, id: OrganismId, x: f64, y: f64) -> Result<(), String> {
        if !self.in_world(x, y) {
            return Err(format!(
                "坐标越界：({x}, {y})，世界范围 [0,{}]x[0,{}]",
                self.max_x, self.max_y
            ));
        }
        if let Some(old) = self.entries.remove(&id.raw()) {
            let key = self.bucket_key(old.x, old.y);
            if let Some(set) = self.buckets.get_mut(&key) {
                set.remove(&bucket_key(id.raw(), old.x, old.y));
                if set.is_empty() {
                    self.buckets.remove(&key);
                }
            }
        }
        let key = self.bucket_key(x, y);
        let entry = SpatialEntry { id, x, y };
        self.buckets
            .entry(key)
            .or_default()
            .insert(bucket_key(id.raw(), x, y));
        self.entries.insert(id.raw(), entry);
        Ok(())
    }

    /// 更新位置。ID 必须已注册。
    pub fn update(&mut self, id: OrganismId, x: f64, y: f64) -> Result<(), String> {
        if !self.entries.contains_key(&id.raw()) {
            return Err(format!("更新失败：ID {} 未注册", id.display()));
        }
        self.insert(id, x, y)
    }

    /// 移除个体。
    pub fn remove(&mut self, id: OrganismId) -> bool {
        let Some(old) = self.entries.remove(&id.raw()) else {
            return false;
        };
        let key = self.bucket_key(old.x, old.y);
        if let Some(set) = self.buckets.get_mut(&key) {
            set.remove(&bucket_key(id.raw(), old.x, old.y));
            if set.is_empty() {
                self.buckets.remove(&key);
            }
        }
        true
    }

    pub fn get(&self, id: OrganismId) -> Option<SpatialEntry> {
        self.entries.get(&id.raw()).copied()
    }

    /// 清空并批量重建。输入顺序不影响最终结构。
    pub fn rebuild<I>(&mut self, items: I) -> Result<usize, String>
    where
        I: IntoIterator<Item = SpatialEntry>,
    {
        self.buckets.clear();
        self.entries.clear();
        let mut count = 0usize;
        for item in items {
            self.insert(item.id, item.x, item.y)?;
            count += 1;
        }
        Ok(count)
    }

    /// 邻域查询：返回覆盖 `[x±radius, y±radius]` 方形区域的桶内全部条目。
    ///
    /// 结果按 ID 升序，顺序确定。调用方若需要真实圆形距离需自行复核。
    pub fn query_square(&self, x: f64, y: f64, radius: f64) -> Vec<SpatialEntry> {
        let mut out = Vec::new();
        if radius < 0.0 || !x.is_finite() || !y.is_finite() {
            return out;
        }
        let min_key = self.bucket_key(x - radius, y - radius);
        let max_key = self.bucket_key(x + radius, y + radius);
        let mut ids: Vec<u64> = Vec::new();
        for bx in min_key.0..=max_key.0 {
            for by in min_key.1..=max_key.1 {
                if let Some(set) = self.buckets.get(&(bx, by)) {
                    for (raw, _, _) in set.iter() {
                        ids.push(*raw);
                    }
                }
            }
        }
        ids.sort_unstable();
        ids.dedup();
        for raw in ids {
            if let Some(e) = self.entries.get(&raw) {
                out.push(*e);
            }
        }
        out
    }

    /// 半径查询：真实欧氏距离过滤，结果按 `(距离, ID)` 升序。
    pub fn query_radius(&self, x: f64, y: f64, radius: f64) -> Vec<SpatialEntry> {
        let mut candidates = self.query_square(x, y, radius);
        let r2 = radius * radius;
        candidates.retain(|e| {
            let dx = e.x - x;
            let dy = e.y - y;
            dx * dx + dy * dy <= r2
        });
        candidates.sort_by(|a, b| {
            let da = (a.x - x).powi(2) + (a.y - y).powi(2);
            let db = (b.x - x).powi(2) + (b.y - y).powi(2);
            da.partial_cmp(&db)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.id.raw().cmp(&b.id.raw()))
        });
        candidates
    }

    /// 最近邻查询（半径上限内）。距离相同取 ID 小者。
    pub fn nearest(&self, x: f64, y: f64, max_radius: f64) -> Option<SpatialEntry> {
        self.query_radius(x, y, max_radius).into_iter().next()
    }

    /// 半径内满足谓词的最近条目，**不分配结果集、不做排序**。
    ///
    /// 语义与「`query_radius(...)` 后按 `(距离, ID)` 取首个满足谓词的条目」完全一致：
    /// 桶内条目按 ID 升序迭代，只在距离**严格更小**时替换，因此距离相同时
    /// 保留 ID 较小者。坐标直接来自桶内条目，不再回查 `entries`。
    /// 供消费者每 Tick 的猎物搜索使用——`query_radius` 的两次排序在
    /// 5,000 个体压测中是主要热点。
    pub fn nearest_where<F>(&self, x: f64, y: f64, radius: f64, mut pred: F) -> Option<SpatialEntry>
    where
        F: FnMut(OrganismId) -> bool,
    {
        if radius < 0.0 || !x.is_finite() || !y.is_finite() {
            return None;
        }
        let r2 = radius * radius;
        let min_key = self.bucket_key(x - radius, y - radius);
        let max_key = self.bucket_key(x + radius, y + radius);

        // 按「桶到查询点的矩形最近距离」升序扫描，一旦当前最优解的距离
        // 不大于某桶的最近距离，该桶内所有点都不可能更优，直接跳过。
        //
        // 个体在生产者斑块附近高度聚集时（实测单桶可达 188 个），
        // 半径内常常只有 2×2 个桶，逐个全量扫描让单 Tick 成本随活体数
        // 超线性上升（5,000 个体时消费者阶段 57 ms）。按距离升序扫描后，
        // 最近桶一旦命中即可剪掉其余桶，而结果与全量扫描完全一致。
        let mut buckets: Vec<((i32, i32), f64)> = Vec::new();
        for bx in min_key.0..=max_key.0 {
            for by in min_key.1..=max_key.1 {
                if !self.buckets.contains_key(&(bx, by)) {
                    continue;
                }
                // 桶覆盖 [bx, bx+1) × [by, by+1) 个 bucket_size。
                let lo_x = bx as f64 * self.bucket_size;
                let hi_x = lo_x + self.bucket_size;
                let lo_y = by as f64 * self.bucket_size;
                let hi_y = lo_y + self.bucket_size;
                let dx = if x < lo_x {
                    lo_x - x
                } else if x > hi_x {
                    x - hi_x
                } else {
                    0.0
                };
                let dy = if y < lo_y {
                    lo_y - y
                } else if y > hi_y {
                    y - hi_y
                } else {
                    0.0
                };
                buckets.push(((bx, by), dx * dx + dy * dy));
            }
        }
        // 距离相同按桶坐标排序，保证遍历顺序完全确定。
        buckets.sort_by(|a, b| {
            a.1.partial_cmp(&b.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.0.cmp(&b.0))
        });

        let mut best: Option<(f64, SpatialEntry)> = None;
        for (key, bucket_dist2) in buckets {
            // 剪枝：桶内任何点的距离平方都 ≥ bucket_dist2。
            // 用 `>` 而非 `>=`，保证「距离相同取 ID 小者」仍能跨桶比较。
            if let Some((bd, _)) = best {
                if bucket_dist2 > bd {
                    continue;
                }
            }
            let Some(set) = self.buckets.get(&key) else {
                continue;
            };
            for (raw, xb, yb) in set.iter() {
                let ex = f64::from_bits(*xb);
                let ey = f64::from_bits(*yb);
                let dx = ex - x;
                let dy = ey - y;
                let d2 = dx * dx + dy * dy;
                if d2 > r2 {
                    continue;
                }
                let id = OrganismId::from_raw(*raw);
                if !pred(id) {
                    continue;
                }
                // 距离更小则替换；距离完全相同则取 ID 更小者。
                // 该比较与遍历顺序无关，等价于「全量按 (距离, ID) 取首个」。
                let better = match best {
                    None => true,
                    Some((bd, be)) => d2 < bd || (d2 == bd && id.raw() < be.id.raw()),
                };
                if better {
                    best = Some((d2, SpatialEntry { id, x: ex, y: ey }));
                }
            }
        }
        best.map(|(_, e)| e)
    }

    /// k 近邻（半径上限内），按 `(距离, ID)` 升序。
    pub fn k_nearest(&self, x: f64, y: f64, max_radius: f64, k: usize) -> Vec<SpatialEntry> {
        let mut all = self.query_radius(x, y, max_radius);
        all.truncate(k);
        all
    }

    /// 全部条目（按 ID 升序），用于快照重建与调试。
    pub fn all_entries(&self) -> Vec<SpatialEntry> {
        self.entries.values().copied().collect()
    }

    /// 统计桶使用情况，用于性能诊断。
    pub fn stats(&self) -> SpatialStats {
        let mut max_bucket = 0usize;
        let mut total = 0usize;
        for set in self.buckets.values() {
            total += set.len();
            max_bucket = max_bucket.max(set.len());
        }
        SpatialStats {
            entries: self.entries.len(),
            buckets: self.buckets.len(),
            max_bucket_occupancy: max_bucket,
            total_items: total,
        }
    }
}

/// 索引统计。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpatialStats {
    pub entries: usize,
    pub buckets: usize,
    pub max_bucket_occupancy: usize,
    pub total_items: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(seq: u32) -> OrganismId {
        OrganismId::compose(1, 0, seq)
    }

    #[test]
    fn insert_and_query_radius() {
        let mut index = SpatialHash::new(10.0, 1280.0, 1280.0);
        index.insert(id(1), 15.0, 15.0).unwrap();
        index.insert(id(2), 16.0, 16.0).unwrap();
        index.insert(id(3), 200.0, 200.0).unwrap();

        let near = index.query_radius(15.0, 15.0, 5.0);
        assert_eq!(near.len(), 2);
        assert_eq!(near[0].id, id(1));
        assert_eq!(near[1].id, id(2));

        let far = index.query_radius(15.0, 15.0, 2.0);
        assert_eq!(far.len(), 2);
    }

    #[test]
    fn radius_filters_corners() {
        let mut index = SpatialHash::new(10.0, 1280.0, 1280.0);
        // 距离 14.14 > 12，应被欧氏过滤掉。
        index.insert(id(1), 10.0, 10.0).unwrap();
        index.insert(id(2), 20.0, 20.0).unwrap();
        let result = index.query_radius(10.0, 10.0, 12.0);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].id, id(1));
    }

    #[test]
    fn query_order_is_deterministic() {
        let mut a = SpatialHash::new(10.0, 1280.0, 1280.0);
        let mut b = SpatialHash::new(10.0, 1280.0, 1280.0);
        // 反向插入，验证查询顺序与插入顺序无关。
        for seq in (0..64u32).rev() {
            let x = (seq % 8) as f64 * 3.0 + 1.0;
            let y = (seq / 8) as f64 * 3.0 + 1.0;
            a.insert(id(seq), x, y).unwrap();
        }
        for seq in 0..64u32 {
            let x = (seq % 8) as f64 * 3.0 + 1.0;
            let y = (seq / 8) as f64 * 3.0 + 1.0;
            b.insert(id(seq), x, y).unwrap();
        }
        let qa: Vec<u64> = a.query_radius(10.0, 10.0, 20.0).iter().map(|e| e.id.raw()).collect();
        let qb: Vec<u64> = b.query_radius(10.0, 10.0, 20.0).iter().map(|e| e.id.raw()).collect();
        assert_eq!(qa, qb);
    }

    #[test]
    fn update_moves_entry() {
        let mut index = SpatialHash::new(10.0, 1280.0, 1280.0);
        index.insert(id(1), 5.0, 5.0).unwrap();
        assert_eq!(index.query_radius(5.0, 5.0, 1.0).len(), 1);
        index.update(id(1), 100.0, 100.0).unwrap();
        assert_eq!(index.query_radius(5.0, 5.0, 1.0).len(), 0);
        assert_eq!(index.query_radius(100.0, 100.0, 1.0).len(), 1);
        assert_eq!(index.len(), 1);
    }

    #[test]
    fn remove_works() {
        let mut index = SpatialHash::new(10.0, 1280.0, 1280.0);
        index.insert(id(1), 5.0, 5.0).unwrap();
        assert!(index.remove(id(1)));
        assert!(!index.remove(id(1)));
        assert!(index.is_empty());
        assert!(index.query_radius(5.0, 5.0, 100.0).is_empty());
    }

    #[test]
    fn rebuild_is_deterministic() {
        let mut a = SpatialHash::new(10.0, 1280.0, 1280.0);
        let mut b = SpatialHash::new(10.0, 1280.0, 1280.0);
        let items: Vec<SpatialEntry> = (0..100u32)
            .map(|s| SpatialEntry {
                id: id(s),
                x: (s % 10) as f64 * 12.0 + 2.0,
                y: (s / 10) as f64 * 12.0 + 2.0,
            })
            .collect();
        let mut reversed = items.clone();
        reversed.reverse();
        a.rebuild(items).unwrap();
        b.rebuild(reversed).unwrap();
        assert_eq!(a.all_entries(), b.all_entries());
        assert_eq!(a.stats(), b.stats());
    }

    #[test]
    fn out_of_world_rejected() {
        let mut index = SpatialHash::new(10.0, 1280.0, 1280.0);
        assert!(index.insert(id(1), -1.0, 5.0).is_err());
        assert!(index.insert(id(1), 5.0, 2000.0).is_err());
        assert!(index.insert(id(1), f64::NAN, 5.0).is_err());
    }

    #[test]
    fn nearest_returns_closest() {
        let mut index = SpatialHash::new(10.0, 1280.0, 1280.0);
        index.insert(id(1), 10.0, 10.0).unwrap();
        index.insert(id(2), 12.0, 10.0).unwrap();
        index.insert(id(3), 30.0, 10.0).unwrap();
        let n = index.nearest(11.0, 10.0, 100.0).unwrap();
        // 距离相同（1.0），取 ID 小的 1。
        assert_eq!(n.id, id(1));
    }

    #[test]
    fn handles_5000_entities() {
        let mut index = SpatialHash::new(10.0, 1280.0, 1280.0);
        // 5000 个个体按 128 列铺开，占 40 行（y 上界 = 39*10+5 = 395 SBL）。
        for seq in 0..5000u32 {
            let x = (seq % 128) as f64 * 10.0 + 5.0;
            let y = (seq / 128) as f64 * 10.0 + 5.0;
            index.insert(id(seq), x, y).unwrap();
        }
        assert_eq!(index.len(), 5000);
        // 查询中心必须落在实体分布区域内（x≈635, y≈195）。
        let near = index.query_radius(635.0, 195.0, 50.0);
        assert!(!near.is_empty());
        // 半径 50 SBL = 5 格，圆形过滤后不可能超过 11×11 桶内的最大点数。
        assert!(near.len() <= 121);
        // 精确复核：结果集中每个点确实在半径内，且顺序按 (距离, ID) 升序。
        for w in near.windows(2) {
            let da = (w[0].x - 635.0).powi(2) + (w[0].y - 195.0).powi(2);
            let db = (w[1].x - 635.0).powi(2) + (w[1].y - 195.0).powi(2);
            assert!(da <= db);
        }
        for e in &near {
            let d2 = (e.x - 635.0).powi(2) + (e.y - 195.0).powi(2);
            assert!(d2 <= 2500.0);
        }
    }
}
