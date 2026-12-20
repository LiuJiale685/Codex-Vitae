//! 实际繁殖事件（ReproductionEvent，Stage 5A）。
//!
//! 分层记录（S5A-Q2 已确认「每繁殖批一条」）：
//! - `BirthRecord`：每个子代一条（既有，唯一出生事实）；
//! - `ReproductionEvent`：同一亲代集合、同一 Tick 的一批子代合并为一条；
//! - `FunnelWindow`：尝试阶段计数，不产生事件。
//!
//! 事件只记录**成功产出**；失败留在 R1 漏斗，避免重复计数。

use serde::{Deserialize, Serialize};

use cv_core::hash::StableHasher;
use cv_core::OrganismId;

/// 产出结果。本阶段只建模成功产出。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReproductionOutcome {
    Offspring,
}

impl ReproductionOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            ReproductionOutcome::Offspring => "offspring",
        }
    }
}

/// 出生路径来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReproductionSource {
    /// 即时出生（`process_reproduction`）。
    Immediate,
    /// 育幼池孵化/分娩（`advance_broods`）。
    BroodHatch,
}

impl ReproductionSource {
    pub fn as_str(self) -> &'static str {
        match self {
            ReproductionSource::Immediate => "immediate",
            ReproductionSource::BroodHatch => "brood_hatch",
        }
    }

    pub fn code(self) -> u8 {
        match self {
            ReproductionSource::Immediate => 0,
            ReproductionSource::BroodHatch => 1,
        }
    }
}

/// 一次实际繁殖（一个繁殖批）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReproductionEvent {
    pub event_id: u64,
    /// 实际参与者（1 或 2 个）。
    pub participants: Vec<OrganismId>,
    /// 与实际出生档案逐项一致的生物学亲代。
    pub actual_parent_ids: Vec<OrganismId>,
    /// 后代**实际出生**的 Tick。
    pub tick: u64,
    pub outcome: ReproductionOutcome,
    pub source: ReproductionSource,
    pub offspring_ids: Vec<OrganismId>,
    /// 若该亲代对当时存在活跃 `PairBond`，只作引用，不构成因果。
    pub bond_id: Option<u64>,
}

impl ReproductionEvent {
    pub fn offspring_count(&self) -> u64 {
        self.offspring_ids.len() as u64
    }

    pub fn involves(&self, id: OrganismId) -> bool {
        self.participants.contains(&id) || self.offspring_ids.contains(&id)
    }

    pub fn state_hash(&self, h: &mut StableHasher) {
        h.write_u64(self.event_id);
        h.write_u64(self.participants.len() as u64);
        for p in &self.participants {
            h.write_u64(p.raw());
        }
        h.write_u64(self.actual_parent_ids.len() as u64);
        for p in &self.actual_parent_ids {
            h.write_u64(p.raw());
        }
        h.write_u64(self.tick);
        h.write_byte(0); // outcome 当前只有 Offspring
        h.write_byte(self.source.code());
        h.write_u64(self.offspring_ids.len() as u64);
        for c in &self.offspring_ids {
            h.write_u64(c.raw());
        }
        h.write_u64(self.bond_id.unwrap_or(u64::MAX));
    }
}
