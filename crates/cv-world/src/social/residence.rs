//! 临时聚集与家域窗口（Stage 5A）。
//!
//! 单次靠近只产生 `Aggregation`；稳定共同居住必须基于重复窗口证据
//! （`ResidenceEvidence`：共同活动窗口数 + 家域重叠 + 持续时长）。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use cv_core::hash::StableHasher;
use cv_core::OrganismId;

/// 聚集类型（对行为的描述，不构成家庭）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AggregationKind {
    Foraging,
    Resting,
    Transit,
}

impl AggregationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            AggregationKind::Foraging => "foraging",
            AggregationKind::Resting => "resting",
            AggregationKind::Transit => "transit",
        }
    }

    pub fn code(self) -> u8 {
        match self {
            AggregationKind::Foraging => 0,
            AggregationKind::Resting => 1,
            AggregationKind::Transit => 2,
        }
    }
}

/// 一次窗口内的临时聚集。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Aggregation {
    pub aggregation_id: u64,
    pub members: Vec<OrganismId>,
    pub start_tick: u64,
    pub end_tick: Option<u64>,
    pub kind: AggregationKind,
    pub cell: u32,
    pub sample_size: u64,
}

impl Aggregation {
    pub fn is_open(&self) -> bool {
        self.end_tick.is_none()
    }

    pub fn state_hash(&self, h: &mut StableHasher) {
        h.write_u64(self.aggregation_id);
        h.write_u64(self.members.len() as u64);
        for m in &self.members {
            h.write_u64(m.raw());
        }
        h.write_u64(self.start_tick);
        h.write_u64(self.end_tick.unwrap_or(u64::MAX));
        h.write_byte(self.kind.code());
        h.write_u32(self.cell);
        h.write_u64(self.sample_size);
    }
}

/// 个体家域窗口：低频采样位置计数，容量有界。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HomeRangeWindow {
    pub organism_id: OrganismId,
    /// 格子 → 访问次数（最多 `home_range_max_cells` 个不同格子）。
    pub cells: BTreeMap<u32, u32>,
    pub window_start: u64,
    pub samples: u64,
}

impl HomeRangeWindow {
    pub fn new(organism_id: OrganismId, tick: u64) -> Self {
        Self {
            organism_id,
            cells: BTreeMap::new(),
            window_start: tick,
            samples: 0,
        }
    }

    /// 记录一次位置；超过容量时淘汰访问次数最少（并列取格子 ID 最大）的格子。
    pub fn record(&mut self, cell: u32, max_cells: usize) {
        self.samples = self.samples.saturating_add(1);
        let entry = self.cells.entry(cell).or_insert(0);
        *entry = entry.saturating_add(1);
        while self.cells.len() > max_cells.max(1) {
            let victim = self
                .cells
                .iter()
                .min_by_key(|(cell, count)| (**count, std::cmp::Reverse(**cell)))
                .map(|(cell, _)| *cell);
            let Some(victim) = victim else { break };
            self.cells.remove(&victim);
        }
    }

    pub fn reset(&mut self, tick: u64) {
        self.cells.clear();
        self.window_start = tick;
        self.samples = 0;
    }

    /// 家域重叠比：共享格子数 / 并集格子数（Jaccard 近似）。
    pub fn overlap_ratio(&self, other: &Self) -> f64 {
        if self.cells.is_empty() || other.cells.is_empty() {
            return 0.0;
        }
        let shared = self
            .cells
            .keys()
            .filter(|cell| other.cells.contains_key(cell))
            .count();
        let union = self.cells.len() + other.cells.len() - shared;
        if union == 0 {
            0.0
        } else {
            shared as f64 / union as f64
        }
    }

    pub fn state_hash(&self, h: &mut StableHasher) {
        h.write_u64(self.organism_id.raw());
        h.write_u64(self.window_start);
        h.write_u64(self.samples);
        for (cell, count) in &self.cells {
            h.write_u32(*cell);
            h.write_u32(*count);
        }
    }
}

/// 共居证据（窗口口径，不是单点距离）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ResidenceEvidence {
    /// 连续满足共同活动的窗口数。
    pub consecutive_windows: u32,
    /// 家域重叠比。
    pub home_range_overlap: f64,
    /// 持续共同活动时长（Tick）。
    pub co_active_ticks: u64,
}

impl ResidenceEvidence {
    pub fn state_hash(&self, h: &mut StableHasher) {
        h.write_u32(self.consecutive_windows);
        h.write_f64(self.home_range_overlap);
        h.write_u64(self.co_active_ticks);
    }
}
