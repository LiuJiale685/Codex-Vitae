//! 照料关系与成本（CareRelationship，Stage 5A）。
//!
//! 照料者可以是亲代，也可以是非亲代；`CareRelationship` **不是**亲子关系。
//! 成本必须进入既有能量账本：内部转移不产生净资源，只有耗散计入 `dissipation`。

use serde::{Deserialize, Serialize};

use cv_core::hash::StableHasher;
use cv_core::OrganismId;

/// 照料类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CareType {
    /// 亲代照料（由 archiv 亲代标注决定，但不是资格的唯一来源）。
    ParentalFeeding,
    /// 非亲代照料（同群/亲属偏好驱动）。
    AlloparentalFeeding,
}

impl CareType {
    pub fn as_str(self) -> &'static str {
        match self {
            CareType::ParentalFeeding => "parental_feeding",
            CareType::AlloparentalFeeding => "alloparental_feeding",
        }
    }

    pub fn code(self) -> u8 {
        match self {
            CareType::ParentalFeeding => 0,
            CareType::AlloparentalFeeding => 1,
        }
    }
}

/// 照料结束原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CareEndReason {
    RecipientMatured,
    RecipientDeath,
    CaregiverDeath,
    EnergyExhausted,
    DistanceExceeded,
    UnitDissolved,
}

impl CareEndReason {
    pub fn as_str(self) -> &'static str {
        match self {
            CareEndReason::RecipientMatured => "recipient_matured",
            CareEndReason::RecipientDeath => "recipient_death",
            CareEndReason::CaregiverDeath => "caregiver_death",
            CareEndReason::EnergyExhausted => "energy_exhausted",
            CareEndReason::DistanceExceeded => "distance_exceeded",
            CareEndReason::UnitDissolved => "unit_dissolved",
        }
    }

    pub fn code(self) -> u8 {
        match self {
            CareEndReason::RecipientMatured => 0,
            CareEndReason::RecipientDeath => 1,
            CareEndReason::CaregiverDeath => 2,
            CareEndReason::EnergyExhausted => 3,
            CareEndReason::DistanceExceeded => 4,
            CareEndReason::UnitDissolved => 5,
        }
    }
}

/// 累计成本摘要。所有字段都来自真实结算，不含推测。
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct CareCostSummary {
    /// 实际转移到受照料者体能的能量（内部转移）。
    pub energy_transferred: f64,
    /// 照料行为本身耗散的能量（`ledger.energy.dissipation`）。
    pub energy_dissipated: f64,
    /// 照料持续 Tick 数。
    pub ticks: u64,
    /// 照料者被占用的时间（Tick）。
    pub time_ticks: u64,
    /// 因照料而失去的觅食机会（Tick，用行为冷却表达，不重复扣资源）。
    pub food_opportunity_lost_ticks: u64,
    /// 风险成本：本阶段无伤害模型，恒 0 且 `risk_supported=false`。
    pub risk_ticks: u64,
    pub risk_supported: bool,
}

impl CareCostSummary {
    pub fn state_hash(&self, h: &mut StableHasher) {
        h.write_f64(self.energy_transferred);
        h.write_f64(self.energy_dissipated);
        h.write_u64(self.ticks);
        h.write_u64(self.time_ticks);
        h.write_u64(self.food_opportunity_lost_ticks);
        h.write_u64(self.risk_ticks);
        h.write_byte(u8::from(self.risk_supported));
    }
}

/// 一条照料关系。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CareRelationship {
    pub care_id: u64,
    pub caregiver_id: OrganismId,
    pub recipient_id: OrganismId,
    pub care_type: CareType,
    pub start_tick: u64,
    pub end_tick: Option<u64>,
    pub end_reason: Option<CareEndReason>,
    pub cost_summary: CareCostSummary,
}

impl CareRelationship {
    pub fn is_active(&self) -> bool {
        self.end_tick.is_none()
    }

    pub fn involves(&self, id: OrganismId) -> bool {
        self.caregiver_id == id || self.recipient_id == id
    }

    pub fn state_hash(&self, h: &mut StableHasher) {
        h.write_u64(self.care_id);
        h.write_u64(self.caregiver_id.raw());
        h.write_u64(self.recipient_id.raw());
        h.write_byte(self.care_type.code());
        h.write_u64(self.start_tick);
        h.write_u64(self.end_tick.unwrap_or(u64::MAX));
        h.write_byte(self.end_reason.map(|r| r.code()).unwrap_or(u8::MAX));
        self.cost_summary.state_hash(h);
    }
}
