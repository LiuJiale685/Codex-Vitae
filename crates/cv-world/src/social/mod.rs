//! Stage 5A：P2 社会生态基础（PairBond / ReproductionEvent / 共同居住 /
//! CareRelationship / SocialUnit 与成员有效期）。
//!
//! 边界（ADR-0033/0034）：
//! - 社会关系是**模拟状态**：进入 `full_state_hash`、快照 v6 与分支，参与确定性复现；
//!   与 `identity`/`possession` 这类只读观察元数据相反。
//! - 五类事实互不推断：`PairBond` ≠ 交配；`ReproductionEvent` ≠ `ParentChildEdge`；
//!   `CareRelationship` ≠ 亲子；`SocialUnit` ≠ 族谱 `FamilyDefinition`；
//!   群体成员 ≠ 迁徙参与（Stage 5B）。
//! - 所有关系集合使用 `BTreeMap`/`BTreeSet`，关系变更走「收集候选 → 固定排序 → 单线程提交」，
//!   禁止在并行遍历中直接改共享关系，也不依赖 `HashMap` 迭代顺序。
//! - 迁移/跟随倾向只保留 schema 字段，标 `unsupported`（Stage 5B）。

pub mod bond;
pub mod care;
pub mod id;
pub mod phase;
pub mod reproduction_event;
pub mod residence;
pub mod traits;
pub mod unit;

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use cv_core::hash::StableHasher;
use cv_core::OrganismId;

pub use bond::{
    BondEndReason, ExclusivitySummary, PairBond, PairBondState, PairBondType,
};
pub use care::{CareCostSummary, CareEndReason, CareRelationship, CareType};
pub use id::SocialIdAllocator;
pub use reproduction_event::{
    ReproductionEvent, ReproductionOutcome, ReproductionSource,
};
pub use residence::{
    Aggregation, AggregationKind, HomeRangeWindow, ResidenceEvidence,
};
pub use traits::{
    ExpressedTraits, SocialTraitProfile, TraitRange, TraitRanges, SOCIAL_TRAIT_SCHEMA_VERSION,
    UNSUPPORTED_TRAITS,
};
pub use unit::{
    JoinReason, LeaveReason, SocialMembership, SocialUnit, SocialUnitState, SocialUnitType,
};

/// 社会段 schema 版本（独立于快照容器版本）。
pub const SOCIAL_SCHEMA_VERSION: u32 = 1;

/// 保留的聚集证据上限（性能与内存护栏）。
///
/// 聚集按采样 Tick 产生，若只按时间窗保留会在 5,000 个体下累积到数千条，
/// 导致死亡处理与窗口扫描变慢。超过上限时按 `aggregation_id` 淘汰最旧记录；
/// 共居晋升仍基于窗口内可见证据，被淘汰的旧样本不参与判定。
pub const MAX_AGGREGATION_RECORDS: usize = 2048;

/// 社会统计窗口覆盖度（禁止只给单点数字）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverageState {
    InsufficientEvidence,
    Partial,
    Complete,
}

impl CoverageState {
    pub fn as_str(self) -> &'static str {
        match self {
            CoverageState::InsufficientEvidence => "insufficient_evidence",
            CoverageState::Partial => "partial",
            CoverageState::Complete => "complete",
        }
    }

    pub fn code(self) -> u8 {
        match self {
            CoverageState::InsufficientEvidence => 0,
            CoverageState::Partial => 1,
            CoverageState::Complete => 2,
        }
    }
}

/// 社会参数（`social` 段）。全部为**原型默认、待校准**。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SocialParams {
    pub enabled: bool,
    pub relationship_eval_interval_ticks: u64,
    pub aggregation_eval_interval_ticks: u64,
    pub bond_eval_interval_ticks: u64,
    pub bond_formation_threshold: f64,
    pub bond_weaken_threshold: f64,
    pub bond_recover_threshold: f64,
    pub bond_dissolve_threshold: f64,
    pub bond_strength_gain_per_window: f64,
    pub bond_distance_decay_per_window: f64,
    pub bond_min_duration_ticks: u64,
    pub bond_cooldown_ticks: u64,
    pub partner_search_radius_sbl: f64,
    pub bond_capacity_max: u8,
    pub seasonal_bond_days: u32,
    pub care_energy_cost_per_tick: f64,
    pub care_transfer_efficiency: f64,
    pub care_energy_floor: f64,
    pub care_time_cost_ticks: u64,
    pub care_max_recipient_age_fraction: f64,
    pub parental_care_threshold: f64,
    pub alloparental_care_threshold: f64,
    pub aggregation_radius_sbl: f64,
    pub aggregation_min_members: u32,
    pub co_residence_window_ticks: u64,
    pub co_residence_min_windows: u32,
    pub co_residence_min_ticks: u64,
    pub home_range_overlap_threshold: f64,
    pub home_range_max_cells: u32,
    pub social_unit_capacity: u32,
    pub social_window_ticks: u64,
    pub social_window_min_sample_size: u64,
    pub trait_mutation_sigma: f64,
    pub traits: TraitRanges,
}

impl Default for SocialParams {
    fn default() -> Self {
        Self {
            enabled: false,
            relationship_eval_interval_ticks: 120,
            aggregation_eval_interval_ticks: 60,
            bond_eval_interval_ticks: 240,
            bond_formation_threshold: 0.55,
            bond_weaken_threshold: 0.35,
            bond_recover_threshold: 0.55,
            bond_dissolve_threshold: 0.15,
            bond_strength_gain_per_window: 0.08,
            bond_distance_decay_per_window: 0.12,
            bond_min_duration_ticks: 240,
            bond_cooldown_ticks: 1440,
            partner_search_radius_sbl: 50.0,
            bond_capacity_max: 3,
            seasonal_bond_days: 12,
            care_energy_cost_per_tick: 0.0005,
            care_transfer_efficiency: 0.8,
            care_energy_floor: 0.02,
            care_time_cost_ticks: 30,
            care_max_recipient_age_fraction: 0.25,
            parental_care_threshold: 0.4,
            alloparental_care_threshold: 0.6,
            aggregation_radius_sbl: 30.0,
            aggregation_min_members: 3,
            co_residence_window_ticks: 1440,
            co_residence_min_windows: 3,
            co_residence_min_ticks: 2880,
            home_range_overlap_threshold: 0.4,
            home_range_max_cells: 64,
            social_unit_capacity: 8,
            social_window_ticks: 1440,
            social_window_min_sample_size: 30,
            trait_mutation_sigma: 0.05,
            traits: TraitRanges::default(),
        }
    }
}

impl SocialParams {
    pub fn validate(&self) -> Result<(), String> {
        for (name, value) in [
            ("bond_formation_threshold", self.bond_formation_threshold),
            ("bond_weaken_threshold", self.bond_weaken_threshold),
            ("bond_recover_threshold", self.bond_recover_threshold),
            ("bond_dissolve_threshold", self.bond_dissolve_threshold),
            ("bond_strength_gain_per_window", self.bond_strength_gain_per_window),
            ("bond_distance_decay_per_window", self.bond_distance_decay_per_window),
            ("care_transfer_efficiency", self.care_transfer_efficiency),
            ("care_energy_floor", self.care_energy_floor),
            (
                "care_max_recipient_age_fraction",
                self.care_max_recipient_age_fraction,
            ),
            ("parental_care_threshold", self.parental_care_threshold),
            (
                "alloparental_care_threshold",
                self.alloparental_care_threshold,
            ),
            (
                "home_range_overlap_threshold",
                self.home_range_overlap_threshold,
            ),
            ("trait_mutation_sigma", self.trait_mutation_sigma),
        ] {
            if !(value.is_finite() && (0.0..=1.0).contains(&value)) {
                return Err(format!("social.{name} 必须在 [0,1]，当前 {value}"));
            }
        }
        if !(self.care_energy_cost_per_tick.is_finite() && self.care_energy_cost_per_tick >= 0.0) {
            return Err("social.care_energy_cost_per_tick 必须为非负有限值".to_string());
        }
        if !(self.partner_search_radius_sbl.is_finite() && self.partner_search_radius_sbl > 0.0) {
            return Err("social.partner_search_radius_sbl 必须为正有限值".to_string());
        }
        if !(self.aggregation_radius_sbl.is_finite() && self.aggregation_radius_sbl > 0.0) {
            return Err("social.aggregation_radius_sbl 必须为正有限值".to_string());
        }
        // 阈值必须形成滞回：dissolve < weaken < recover，且形成阈值 ≥ weaken。
        if !(self.bond_dissolve_threshold < self.bond_weaken_threshold) {
            return Err("social 阈值必须满足 dissolve < weaken".to_string());
        }
        if !(self.bond_weaken_threshold < self.bond_recover_threshold) {
            return Err("social 阈值必须满足 weaken < recover".to_string());
        }
        for (name, value) in [
            (
                "relationship_eval_interval_ticks",
                self.relationship_eval_interval_ticks,
            ),
            (
                "aggregation_eval_interval_ticks",
                self.aggregation_eval_interval_ticks,
            ),
            ("bond_eval_interval_ticks", self.bond_eval_interval_ticks),
            ("bond_min_duration_ticks", self.bond_min_duration_ticks),
            ("co_residence_window_ticks", self.co_residence_window_ticks),
            ("co_residence_min_ticks", self.co_residence_min_ticks),
            ("social_window_ticks", self.social_window_ticks),
            (
                "social_window_min_sample_size",
                self.social_window_min_sample_size,
            ),
        ] {
            if value == 0 {
                return Err(format!("social.{name} 必须为正"));
            }
        }
        for (name, value) in [
            ("aggregation_min_members", self.aggregation_min_members),
            ("home_range_max_cells", self.home_range_max_cells),
            ("social_unit_capacity", self.social_unit_capacity),
            ("co_residence_min_windows", self.co_residence_min_windows),
            ("seasonal_bond_days", self.seasonal_bond_days),
        ] {
            if value == 0 {
                return Err(format!("social.{name} 必须为正"));
            }
        }
        if self.bond_capacity_max == 0 {
            return Err("social.bond_capacity_max 必须为正".to_string());
        }
        self.traits.validate()?;
        Ok(())
    }

    pub fn state_hash(&self, h: &mut StableHasher) {
        h.write_byte(u8::from(self.enabled));
        for v in [
            self.relationship_eval_interval_ticks as f64,
            self.aggregation_eval_interval_ticks as f64,
            self.bond_eval_interval_ticks as f64,
            self.bond_formation_threshold,
            self.bond_weaken_threshold,
            self.bond_recover_threshold,
            self.bond_dissolve_threshold,
            self.bond_strength_gain_per_window,
            self.bond_distance_decay_per_window,
            self.bond_min_duration_ticks as f64,
            self.bond_cooldown_ticks as f64,
            self.partner_search_radius_sbl,
            self.bond_capacity_max as f64,
            self.seasonal_bond_days as f64,
            self.care_energy_cost_per_tick,
            self.care_transfer_efficiency,
            self.care_energy_floor,
            self.care_time_cost_ticks as f64,
            self.care_max_recipient_age_fraction,
            self.parental_care_threshold,
            self.alloparental_care_threshold,
            self.aggregation_radius_sbl,
            self.aggregation_min_members as f64,
            self.co_residence_window_ticks as f64,
            self.co_residence_min_windows as f64,
            self.co_residence_min_ticks as f64,
            self.home_range_overlap_threshold,
            self.home_range_max_cells as f64,
            self.social_unit_capacity as f64,
            self.social_window_ticks as f64,
            self.social_window_min_sample_size as f64,
            self.trait_mutation_sigma,
        ] {
            h.write_f64(v);
        }
        let t = &self.traits;
        for range in [
            t.pair_bond_tendency,
            t.bond_maintenance_tendency,
            t.mate_exclusivity,
            t.mate_selectivity,
            t.co_residence_tendency,
            t.parental_investment,
            t.group_affinity,
            t.dispersal_tendency,
            t.kin_preference,
        ] {
            h.write_f64(range.min);
            h.write_f64(range.max);
        }
    }
}

/// 一个社会统计窗口（低频提交，禁止每 Tick 全量扫描历史）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SocialWindow {
    pub start_tick: u64,
    pub end_tick: u64,
    /// 采样到的个体评估次数。
    pub samples: u64,
    /// 参与采样的活体个体数（去重）。
    pub individuals_sampled: u64,
    /// 去重采样集合（派生自评估，随快照持久化以保持窗口内去重）。
    #[serde(default)]
    pub sampled_ids: BTreeSet<u64>,
    /// 本窗口活体总数（覆盖率分母）。
    pub live_count: u64,
    pub candidates_evaluated: u64,
    pub bonds_formed: u64,
    pub bonds_dissolved: u64,
    pub bonds_ended_by_death: u64,
    pub courtships_started: u64,
    pub care_started: u64,
    pub care_ended: u64,
    pub care_ticks: u64,
    pub care_energy_transferred: f64,
    pub care_energy_dissipated: f64,
    /// 照料占用的时间（Tick，按关系累计）。
    pub care_time_ticks: u64,
    /// 因照料失去的觅食机会（Tick）。
    pub care_food_opportunity_lost_ticks: u64,
    pub units_created: u64,
    pub units_dissolved: u64,
    pub memberships_joined: u64,
    pub memberships_left: u64,
    pub aggregations_observed: u64,
    pub residence_promotions: u64,
    pub reproduction_events: u64,
    pub offspring_recorded: u64,
    /// 窗口末的活跃关系统计（快照值）。
    pub active_bonds: u64,
    pub active_cares: u64,
    pub active_units: u64,
    pub active_memberships: u64,
    pub coverage: CoverageState,
}

impl SocialWindow {
    pub fn new(start_tick: u64, params: &SocialParams) -> Self {
        Self {
            start_tick,
            end_tick: start_tick.saturating_add(params.social_window_ticks),
            samples: 0,
            individuals_sampled: 0,
            sampled_ids: BTreeSet::new(),
            live_count: 0,
            candidates_evaluated: 0,
            bonds_formed: 0,
            bonds_dissolved: 0,
            bonds_ended_by_death: 0,
            courtships_started: 0,
            care_started: 0,
            care_ended: 0,
            care_ticks: 0,
            care_energy_transferred: 0.0,
            care_energy_dissipated: 0.0,
            care_time_ticks: 0,
            care_food_opportunity_lost_ticks: 0,
            units_created: 0,
            units_dissolved: 0,
            memberships_joined: 0,
            memberships_left: 0,
            aggregations_observed: 0,
            residence_promotions: 0,
            reproduction_events: 0,
            offspring_recorded: 0,
            active_bonds: 0,
            active_cares: 0,
            active_units: 0,
            active_memberships: 0,
            coverage: CoverageState::InsufficientEvidence,
        }
    }

    /// 窗口结束：固化覆盖度与活跃关系统计。
    pub fn finish(&mut self, params: &SocialParams, state: &SocialState, live_count: u64) {
        self.live_count = live_count;
        self.individuals_sampled = self.sampled_ids.len() as u64;
        self.active_bonds = state.active_bond_count();
        self.active_cares = state.active_care_count();
        self.active_units = state.active_unit_count();
        self.active_memberships = state.active_membership_count();
        self.coverage = if self.samples < params.social_window_min_sample_size {
            CoverageState::InsufficientEvidence
        } else if self.individuals_sampled.saturating_mul(2) < live_count {
            CoverageState::Partial
        } else {
            CoverageState::Complete
        };
    }

    pub fn state_hash(&self, h: &mut StableHasher) {
        h.write_u64(self.start_tick);
        h.write_u64(self.end_tick);
        h.write_u64(self.samples);
        h.write_u64(self.individuals_sampled);
        // 去重集合决定窗口末覆盖率，必须参与哈希（`full_state_hash` 不在逐 Tick 路径）。
        for id in &self.sampled_ids {
            h.write_u64(*id);
        }
        h.write_u64(self.live_count);
        h.write_u64(self.candidates_evaluated);
        for v in [
            self.bonds_formed,
            self.bonds_dissolved,
            self.bonds_ended_by_death,
            self.courtships_started,
            self.care_started,
            self.care_ended,
            self.care_ticks,
            self.care_time_ticks,
            self.care_food_opportunity_lost_ticks,
            self.units_created,
            self.units_dissolved,
            self.memberships_joined,
            self.memberships_left,
            self.aggregations_observed,
            self.residence_promotions,
            self.reproduction_events,
            self.offspring_recorded,
            self.active_bonds,
            self.active_cares,
            self.active_units,
            self.active_memberships,
        ] {
            h.write_u64(v);
        }
        h.write_f64(self.care_energy_transferred);
        h.write_f64(self.care_energy_dissipated);
        h.write_byte(self.coverage.code());
    }
}

/// 世界级社会状态：关系事实表 + 窗口 + ID 分配器。
///
/// 派生索引（`*_index`）不持久化，恢复后 `rebuild_indexes`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SocialState {
    pub params: SocialParams,
    pub bonds: BTreeMap<u64, PairBond>,
    pub repro_events: BTreeMap<u64, ReproductionEvent>,
    pub cares: BTreeMap<u64, CareRelationship>,
    pub units: BTreeMap<u64, SocialUnit>,
    pub memberships: BTreeMap<u64, SocialMembership>,
    pub aggregations: BTreeMap<u64, Aggregation>,
    pub home_ranges: BTreeMap<u64, HomeRangeWindow>,
    /// 解除纽带后的冷却截止 Tick（个体 → tick）。按窗口清理，防止无界增长。
    pub bond_cooldown: BTreeMap<u64, u64>,
    pub window: SocialWindow,
    pub last_window: Option<SocialWindow>,
    pub ids: SocialIdAllocator,
    pub last_eval_tick: u64,
    #[serde(skip)]
    pub bond_index: BTreeMap<u64, BTreeSet<u64>>,
    /// 活跃纽带索引（性能关键：每 Tick 只遍历活跃关系，不扫历史）。
    #[serde(skip)]
    pub active_bond_index: BTreeMap<u64, BTreeSet<u64>>,
    #[serde(skip)]
    pub repro_index: BTreeMap<u64, BTreeSet<u64>>,
    #[serde(skip)]
    pub care_index: BTreeMap<u64, BTreeSet<u64>>,
    /// 活跃照料关系索引（每 Tick 结算只遍历活跃项）。
    #[serde(skip)]
    pub active_care_index: BTreeSet<u64>,
    #[serde(skip)]
    pub membership_index: BTreeMap<u64, BTreeSet<u64>>,
}

impl Default for SocialState {
    fn default() -> Self {
        Self::new(&SocialParams::default())
    }
}

impl SocialState {
    pub fn new(params: &SocialParams) -> Self {
        let mut state = Self {
            params: *params,
            bonds: BTreeMap::new(),
            repro_events: BTreeMap::new(),
            cares: BTreeMap::new(),
            units: BTreeMap::new(),
            memberships: BTreeMap::new(),
            aggregations: BTreeMap::new(),
            home_ranges: BTreeMap::new(),
            bond_cooldown: BTreeMap::new(),
            window: SocialWindow::new(0, params),
            last_window: None,
            ids: SocialIdAllocator::new(),
            last_eval_tick: 0,
            bond_index: BTreeMap::new(),
            active_bond_index: BTreeMap::new(),
            repro_index: BTreeMap::new(),
            care_index: BTreeMap::new(),
            active_care_index: BTreeSet::new(),
            membership_index: BTreeMap::new(),
        };
        state.rebuild_indexes();
        state
    }

    /// 旧档/异常值修复：计数器归一下限、窗口边界合法。
    pub fn repair(&mut self) {
        self.ids.repair();
        if self.window.end_tick <= self.window.start_tick {
            self.window.end_tick = self
                .window
                .start_tick
                .saturating_add(self.params.social_window_ticks.max(1));
        }
    }

    pub fn rebuild_indexes(&mut self) {
        self.bond_index.clear();
        self.active_bond_index.clear();
        for bond in self.bonds.values() {
            self.bond_index
                .entry(bond.member_a_id.raw())
                .or_default()
                .insert(bond.bond_id);
            self.bond_index
                .entry(bond.member_b_id.raw())
                .or_default()
                .insert(bond.bond_id);
            if bond.state.is_active() {
                self.active_bond_index
                    .entry(bond.member_a_id.raw())
                    .or_default()
                    .insert(bond.bond_id);
                self.active_bond_index
                    .entry(bond.member_b_id.raw())
                    .or_default()
                    .insert(bond.bond_id);
            }
        }
        self.repro_index.clear();
        for event in self.repro_events.values() {
            for id in event.participants.iter().chain(event.offspring_ids.iter()) {
                self.repro_index
                    .entry(id.raw())
                    .or_default()
                    .insert(event.event_id);
            }
        }
        self.care_index.clear();
        self.active_care_index.clear();
        for care in self.cares.values() {
            self.care_index
                .entry(care.caregiver_id.raw())
                .or_default()
                .insert(care.care_id);
            self.care_index
                .entry(care.recipient_id.raw())
                .or_default()
                .insert(care.care_id);
            if care.is_active() {
                self.active_care_index.insert(care.care_id);
            }
        }
        self.membership_index.clear();
        for membership in self.memberships.values() {
            self.membership_index
                .entry(membership.organism_id.raw())
                .or_default()
                .insert(membership.membership_id);
        }
    }

    pub fn active_bond_count(&self) -> u64 {
        self.bonds.values().filter(|b| b.state.is_active()).count() as u64
    }

    pub fn active_care_count(&self) -> u64 {
        self.cares.values().filter(|c| c.is_active()).count() as u64
    }

    pub fn active_unit_count(&self) -> u64 {
        self.units.values().filter(|u| u.is_active()).count() as u64
    }

    pub fn active_membership_count(&self) -> u64 {
        self.memberships
            .values()
            .filter(|m| m.is_active())
            .count() as u64
    }

    /// 修剪聚集证据：先按时间窗，再按条数上限（保留 id 最大的新记录）。
    pub fn prune_aggregations(&mut self, keep_from_tick: u64) {
        self.aggregations
            .retain(|_, a| a.start_tick >= keep_from_tick);
        while self.aggregations.len() > MAX_AGGREGATION_RECORDS {
            let oldest = self.aggregations.keys().next().copied();
            let Some(oldest) = oldest else { break };
            self.aggregations.remove(&oldest);
        }
    }

    /// 个体的活跃纽带。
    pub fn active_bonds_of(&self, id: OrganismId) -> Vec<&PairBond> {
        self.active_bond_index
            .get(&id.raw())
            .map(|ids| {
                ids.iter()
                    .filter_map(|bond_id| self.bonds.get(bond_id))
                    .filter(|b| b.state.is_active())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// 个体的活跃纽带 ID（不分配 Vec<&PairBond>，用于每 Tick 判定）。
    pub fn active_bond_ids_of(&self, id: OrganismId) -> Option<&BTreeSet<u64>> {
        self.active_bond_index.get(&id.raw())
    }

    /// 个体的全部纽带（含已解除，用于历史查询）。
    pub fn bonds_of(&self, id: OrganismId) -> Vec<&PairBond> {
        self.bond_index
            .get(&id.raw())
            .map(|ids| ids.iter().filter_map(|bond_id| self.bonds.get(bond_id)).collect())
            .unwrap_or_default()
    }

    /// 个体当前活跃成员关系。
    pub fn active_memberships_of(&self, id: OrganismId) -> Vec<&SocialMembership> {
        self.membership_index
            .get(&id.raw())
            .map(|ids| {
                ids.iter()
                    .filter_map(|mid| self.memberships.get(mid))
                    .filter(|m| m.is_active())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// 个体相关的照料关系（给出与接受）。
    pub fn cares_of(&self, id: OrganismId) -> Vec<&CareRelationship> {
        self.care_index
            .get(&id.raw())
            .map(|ids| ids.iter().filter_map(|cid| self.cares.get(cid)).collect())
            .unwrap_or_default()
    }

    /// 个体参与的繁殖事件（作为亲代或后代）。
    pub fn reproduction_events_of(&self, id: OrganismId) -> Vec<&ReproductionEvent> {
        self.repro_index
            .get(&id.raw())
            .map(|ids| ids.iter().filter_map(|eid| self.repro_events.get(eid)).collect())
            .unwrap_or_default()
    }

    /// 全状态哈希：关系事实表 + 窗口 + 计数器 + 参数。派生索引不参与。
    pub fn state_hash(&self) -> u64 {
        let mut h = StableHasher::new().domain("cv.social.state.v1");
        self.params.state_hash(&mut h);
        h.write_u64(self.last_eval_tick);
        h.write_u64(self.bonds.len() as u64);
        for bond in self.bonds.values() {
            bond.state_hash(&mut h);
        }
        h.write_u64(self.repro_events.len() as u64);
        for event in self.repro_events.values() {
            event.state_hash(&mut h);
        }
        h.write_u64(self.cares.len() as u64);
        for care in self.cares.values() {
            care.state_hash(&mut h);
        }
        h.write_u64(self.units.len() as u64);
        for unit in self.units.values() {
            unit.state_hash(&mut h);
        }
        h.write_u64(self.memberships.len() as u64);
        for membership in self.memberships.values() {
            membership.state_hash(&mut h);
        }
        h.write_u64(self.aggregations.len() as u64);
        for aggregation in self.aggregations.values() {
            aggregation.state_hash(&mut h);
        }
        h.write_u64(self.home_ranges.len() as u64);
        for range in self.home_ranges.values() {
            range.state_hash(&mut h);
        }
        h.write_u64(self.bond_cooldown.len() as u64);
        for (id, until) in &self.bond_cooldown {
            h.write_u64(*id);
            h.write_u64(*until);
        }
        self.window.state_hash(&mut h);
        h.write_u64(
            self.last_window
                .as_ref()
                .map(|w| {
                    let mut hh = StableHasher::new().domain("cv.social.window.v1");
                    w.state_hash(&mut hh);
                    hh.finish()
                })
                .unwrap_or(0),
        );
        self.ids.state_hash(&mut h);
        h.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn params_validate_threshold_hysteresis() {
        let mut p = SocialParams::default();
        p.enabled = true;
        assert!(p.validate().is_ok(), "{:?}", p.validate());
        p.bond_dissolve_threshold = 0.6;
        assert!(p.validate().is_err());
        p.bond_dissolve_threshold = 0.15;
        p.relationship_eval_interval_ticks = 0;
        assert!(p.validate().is_err());
    }

    #[test]
    fn empty_state_hash_is_stable_and_ids_repair() {
        let a = SocialState::default();
        let b = SocialState::default();
        assert_eq!(a.state_hash(), b.state_hash());
        let mut c = SocialState::default();
        c.ids.next_bond_id = 0;
        c.repair();
        assert_eq!(c.ids.next_bond_id, 1);
    }

    #[test]
    fn window_finish_marks_insufficient_evidence() {
        let params = SocialParams::default();
        let state = SocialState::new(&params);
        let mut window = SocialWindow::new(0, &params);
        window.samples = 1;
        window.finish(&params, &state, 100);
        assert_eq!(window.coverage, CoverageState::InsufficientEvidence);
        window.samples = params.social_window_min_sample_size;
        window.sampled_ids = (0..40).collect();
        window.finish(&params, &state, 100);
        assert_eq!(window.coverage, CoverageState::Partial);
        window.sampled_ids = (0..100).collect();
        window.finish(&params, &state, 100);
        assert_eq!(window.coverage, CoverageState::Complete);
    }

    #[test]
    fn window_individuals_sampled_is_deduplicated() {
        let params = SocialParams::default();
        let state = SocialState::new(&params);
        let mut window = SocialWindow::new(0, &params);
        // 同一批个体被多次评估：samples 累加，individuals_sampled 去重。
        for _ in 0..5 {
            window.samples += 10;
            for id in 0..10u64 {
                window.sampled_ids.insert(id);
            }
        }
        window.finish(&params, &state, 10);
        assert_eq!(window.samples, 50);
        assert_eq!(window.individuals_sampled, 10);
        assert_eq!(window.coverage, CoverageState::Complete);
    }
}
