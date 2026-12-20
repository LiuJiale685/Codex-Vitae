//! 社会单元与成员有效期（SocialUnit / SocialMembership，Stage 5A）。
//!
//! `SocialUnit` 与族谱 `FamilyDefinition` 分离：成员可以没有亲缘关系；
//! 群体不提供任何资源或保护加成，也不强制领袖/等级。
//! 历史上加入/离开/解散的记录不删除。

use serde::{Deserialize, Serialize};

use cv_core::hash::StableHasher;
use cv_core::OrganismId;

/// 社会单元类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SocialUnitType {
    PairFamily,
    CoreFamily,
    KinGroup,
    CooperativeBreeding,
    NonKinAggregation,
}

impl SocialUnitType {
    pub fn as_str(self) -> &'static str {
        match self {
            SocialUnitType::PairFamily => "pair_family",
            SocialUnitType::CoreFamily => "core_family",
            SocialUnitType::KinGroup => "kin_group",
            SocialUnitType::CooperativeBreeding => "cooperative_breeding",
            SocialUnitType::NonKinAggregation => "non_kin_aggregation",
        }
    }

    pub fn code(self) -> u8 {
        match self {
            SocialUnitType::PairFamily => 0,
            SocialUnitType::CoreFamily => 1,
            SocialUnitType::KinGroup => 2,
            SocialUnitType::CooperativeBreeding => 3,
            SocialUnitType::NonKinAggregation => 4,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SocialUnitState {
    Active,
    Dissolved,
}

impl SocialUnitState {
    pub fn as_str(self) -> &'static str {
        match self {
            SocialUnitState::Active => "active",
            SocialUnitState::Dissolved => "dissolved",
        }
    }

    pub fn code(self) -> u8 {
        match self {
            SocialUnitState::Active => 0,
            SocialUnitState::Dissolved => 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JoinReason {
    CoResidence,
    MateOfMember,
    KinOfMember,
    GroupJoin,
}

impl JoinReason {
    pub fn as_str(self) -> &'static str {
        match self {
            JoinReason::CoResidence => "co_residence",
            JoinReason::MateOfMember => "mate_of_member",
            JoinReason::KinOfMember => "kin_of_member",
            JoinReason::GroupJoin => "group_join",
        }
    }

    pub fn code(self) -> u8 {
        match self {
            JoinReason::CoResidence => 0,
            JoinReason::MateOfMember => 1,
            JoinReason::KinOfMember => 2,
            JoinReason::GroupJoin => 3,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeaveReason {
    MemberDeath,
    Dispersal,
    UnitDissolved,
    CoResidenceLost,
}

impl LeaveReason {
    pub fn as_str(self) -> &'static str {
        match self {
            LeaveReason::MemberDeath => "member_death",
            LeaveReason::Dispersal => "dispersal",
            LeaveReason::UnitDissolved => "unit_dissolved",
            LeaveReason::CoResidenceLost => "co_residence_lost",
        }
    }

    pub fn code(self) -> u8 {
        match self {
            LeaveReason::MemberDeath => 0,
            LeaveReason::Dispersal => 1,
            LeaveReason::UnitDissolved => 2,
            LeaveReason::CoResidenceLost => 3,
        }
    }
}

/// 社会单元（稳定共同生活/协作单元）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SocialUnit {
    pub social_unit_id: u64,
    pub unit_type: SocialUnitType,
    pub created_tick: u64,
    pub dissolved_tick: Option<u64>,
    /// 家域引用（当前实现为 `None`；家域窗口按个体保存）。
    pub home_range_ref: Option<u64>,
    pub state: SocialUnitState,
    pub founder_ids: Vec<OrganismId>,
}

impl SocialUnit {
    pub fn is_active(&self) -> bool {
        matches!(self.state, SocialUnitState::Active)
    }

    pub fn state_hash(&self, h: &mut StableHasher) {
        h.write_u64(self.social_unit_id);
        h.write_byte(self.unit_type.code());
        h.write_u64(self.created_tick);
        h.write_u64(self.dissolved_tick.unwrap_or(u64::MAX));
        h.write_u64(self.home_range_ref.unwrap_or(u64::MAX));
        h.write_byte(self.state.code());
        h.write_u64(self.founder_ids.len() as u64);
        for f in &self.founder_ids {
            h.write_u64(f.raw());
        }
    }
}

/// 成员关系（带有效期，历史不删除）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SocialMembership {
    pub membership_id: u64,
    pub social_unit_id: u64,
    pub organism_id: OrganismId,
    pub valid_from_tick: u64,
    pub valid_to_tick: Option<u64>,
    pub join_reason: JoinReason,
    pub leave_reason: Option<LeaveReason>,
}

impl SocialMembership {
    pub fn is_active(&self) -> bool {
        self.valid_to_tick.is_none()
    }

    pub fn state_hash(&self, h: &mut StableHasher) {
        h.write_u64(self.membership_id);
        h.write_u64(self.social_unit_id);
        h.write_u64(self.organism_id.raw());
        h.write_u64(self.valid_from_tick);
        h.write_u64(self.valid_to_tick.unwrap_or(u64::MAX));
        h.write_byte(self.join_reason.code());
        h.write_byte(self.leave_reason.map(|r| r.code()).unwrap_or(u8::MAX));
    }
}
