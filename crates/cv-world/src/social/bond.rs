//! 社会伴侣纽带（PairBond，Stage 5A）。
//!
//! `PairBond` 只表达**社会**伴侣关系：不证明实际交配，不证明遗传排他，
//! 也不能被用来推断亲子关系（出生亲代唯一事实源是 `ParentChildEdge`）。

use serde::{Deserialize, Serialize};

use cv_core::hash::StableHasher;
use cv_core::OrganismId;

/// 纽带类型：策略空间，不是 Taxon 标签。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PairBondType {
    /// 长期社会纽带。
    LongTerm,
    /// 季节性/繁殖期纽带，到期自动 `TypeExpired`。
    Seasonal,
    /// 短期纽带。
    ShortTerm,
}

impl PairBondType {
    pub fn as_str(self) -> &'static str {
        match self {
            PairBondType::LongTerm => "long_term",
            PairBondType::Seasonal => "seasonal",
            PairBondType::ShortTerm => "short_term",
        }
    }

    pub fn code(self) -> u8 {
        match self {
            PairBondType::LongTerm => 0,
            PairBondType::Seasonal => 1,
            PairBondType::ShortTerm => 2,
        }
    }
}

/// 状态链：`UNBONDED → COURTING → BONDED → WEAKENED → DISSOLVED`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PairBondState {
    /// 接触/求偶中，尚未提交为纽带。
    Courting,
    Bonded,
    Weakened,
    Dissolved,
}

impl PairBondState {
    pub fn as_str(self) -> &'static str {
        match self {
            PairBondState::Courting => "courting",
            PairBondState::Bonded => "bonded",
            PairBondState::Weakened => "weakened",
            PairBondState::Dissolved => "dissolved",
        }
    }

    pub fn is_active(self) -> bool {
        !matches!(self, PairBondState::Dissolved)
    }

    pub fn code(self) -> u8 {
        match self {
            PairBondState::Courting => 0,
            PairBondState::Bonded => 1,
            PairBondState::Weakened => 2,
            PairBondState::Dissolved => 3,
        }
    }
}

/// 终结原因。死亡终止独立于自愿离开，优先级最高（ADR-0033）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BondEndReason {
    PartnerDeath,
    DistanceExceeded,
    StrengthBelowThreshold,
    PartnerDisplaced,
    /// 季节性纽带到期。
    TypeExpired,
    VoluntaryLeave,
}

impl BondEndReason {
    pub fn as_str(self) -> &'static str {
        match self {
            BondEndReason::PartnerDeath => "partner_death",
            BondEndReason::DistanceExceeded => "distance_exceeded",
            BondEndReason::StrengthBelowThreshold => "strength_below_threshold",
            BondEndReason::PartnerDisplaced => "partner_displaced",
            BondEndReason::TypeExpired => "type_expired",
            BondEndReason::VoluntaryLeave => "voluntary_leave",
        }
    }

    /// 终结优先级：数值越小越优先（同 Tick 冲突时使用）。
    pub fn priority(self) -> u8 {
        match self {
            BondEndReason::PartnerDeath => 0,
            BondEndReason::StrengthBelowThreshold => 1,
            BondEndReason::TypeExpired => 2,
            BondEndReason::DistanceExceeded => 3,
            BondEndReason::PartnerDisplaced => 4,
            BondEndReason::VoluntaryLeave => 5,
        }
    }

    pub fn code(self) -> u8 {
        self.priority()
    }
}

/// 排他性摘要。`genetic_exclusivity_modeled` 恒为 `false`（本阶段不建模遗传排他）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExclusivitySummary {
    pub social_exclusive: bool,
    pub max_concurrent_bonds: u8,
    pub genetic_exclusivity_modeled: bool,
}

impl Default for ExclusivitySummary {
    fn default() -> Self {
        Self {
            social_exclusive: false,
            max_concurrent_bonds: 3,
            genetic_exclusivity_modeled: false,
        }
    }
}

/// 一条社会伴侣纽带。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PairBond {
    pub bond_id: u64,
    /// 稳定排序：`member_a_id.raw() < member_b_id.raw()`。
    pub member_a_id: OrganismId,
    pub member_b_id: OrganismId,
    pub bond_type: PairBondType,
    pub state: PairBondState,
    /// 进入 `Courting` 的 Tick。
    pub start_tick: u64,
    /// 提交为 `Bonded` 的 Tick。
    pub bonded_tick: Option<u64>,
    pub end_tick: Option<u64>,
    pub strength: f64,
    pub exclusivity_summary: ExclusivitySummary,
    pub end_reason: Option<BondEndReason>,
    /// 仅季节性纽带：创建时按 `seasonal_bond_days` 折算的到期 Tick。
    pub season_index: Option<u32>,
    /// 季节性到期 Tick（其余类型为 `None`）。
    pub expires_at_tick: Option<u64>,
}

impl PairBond {
    pub fn involves(&self, id: OrganismId) -> bool {
        self.member_a_id == id || self.member_b_id == id
    }

    pub fn partner_of(&self, id: OrganismId) -> Option<OrganismId> {
        if self.member_a_id == id {
            Some(self.member_b_id)
        } else if self.member_b_id == id {
            Some(self.member_a_id)
        } else {
            None
        }
    }

    /// 连续覆盖时长（未终结则算到 `now`）。
    pub fn duration_ticks(&self, now: u64) -> u64 {
        self.end_tick.unwrap_or(now).saturating_sub(self.start_tick)
    }

    pub fn state_hash(&self, h: &mut StableHasher) {
        h.write_u64(self.bond_id);
        h.write_u64(self.member_a_id.raw());
        h.write_u64(self.member_b_id.raw());
        h.write_byte(self.bond_type.code());
        h.write_byte(self.state.code());
        h.write_u64(self.start_tick);
        h.write_u64(self.bonded_tick.unwrap_or(u64::MAX));
        h.write_u64(self.end_tick.unwrap_or(u64::MAX));
        h.write_f64(self.strength);
        h.write_byte(u8::from(self.exclusivity_summary.social_exclusive));
        h.write_byte(self.exclusivity_summary.max_concurrent_bonds);
        h.write_byte(u8::from(
            self.exclusivity_summary.genetic_exclusivity_modeled,
        ));
        h.write_byte(self.end_reason.map(|r| r.code()).unwrap_or(u8::MAX));
        h.write_u32(self.season_index.map(|s| s.saturating_add(1)).unwrap_or(0));
        h.write_u64(self.expires_at_tick.unwrap_or(u64::MAX));
    }
}
