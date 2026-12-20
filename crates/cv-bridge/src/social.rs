//! 社会关系读路径（Stage 5A）：当前/历史伴侣、照料、群体成员、繁殖事件与窗口统计。
//!
//! 硬约束（ADR-0033）：
//! - 输入永远是 `&World`，不锁住模拟 Tick，也不提供任何写入口；
//! - 只投影引擎事实表，不从位置/社会关系推断亲子或情感；
//! - 统计必须带窗口、样本量与覆盖率，禁止只给单点数字；
//! - `migration_tendency` / `following_tendency` 明确标记 `unsupported`（Stage 5B）。

use std::collections::BTreeMap;

use cv_core::OrganismId;
use cv_world::social::{
    CareRelationship, CoverageState, PairBond, ReproductionEvent, SocialMembership,
    SocialTraitProfile, SocialWindow, UNSUPPORTED_TRAITS,
};
use cv_world::world::World;
use serde::{Deserialize, Serialize};

use crate::individual::id_name;
use crate::types::{id_text, IdName};

/// 社会性状视图：`base` 是存档值，`expressed` 是查询时的年龄/健康折算值。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SocialTraitDto {
    pub schema_version: u16,
    pub base: BTreeMap<String, f64>,
    pub expressed: BTreeMap<String, f64>,
    /// 表达系数（`age_factor × condition_factor`）。
    pub expression_factor: f64,
    pub unsupported: Vec<String>,
    /// 一律为 true：本阶段所有社会参数未经校准。
    pub pending_calibration: bool,
}

impl SocialTraitDto {
    fn build(
        profile: &SocialTraitProfile,
        expressed: cv_world::social::ExpressedTraits,
    ) -> Self {
        let mut base = BTreeMap::new();
        for (name, value) in profile.dimensions() {
            base.insert(name.to_string(), round(value));
        }
        let mut expr = BTreeMap::new();
        let values = [
            ("pair_bond_tendency", expressed.pair_bond_tendency),
            ("bond_maintenance_tendency", expressed.bond_maintenance_tendency),
            ("mate_exclusivity", expressed.mate_exclusivity),
            ("mate_selectivity", expressed.mate_selectivity),
            ("co_residence_tendency", expressed.co_residence_tendency),
            ("parental_investment", expressed.parental_investment),
            ("group_affinity", expressed.group_affinity),
            ("dispersal_tendency", expressed.dispersal_tendency),
            ("kin_preference", expressed.kin_preference),
        ];
        for (name, value) in values {
            expr.insert(name.to_string(), round(value));
        }
        Self {
            schema_version: profile.schema_version,
            base,
            expressed: expr,
            expression_factor: round(expressed.factor),
            unsupported: UNSUPPORTED_TRAITS.iter().map(|s| s.to_string()).collect(),
            pending_calibration: true,
        }
    }
}

/// 一条社会伴侣纽带（含历史）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BondDto {
    pub bond_id: u64,
    pub partner: Option<IdName>,
    pub bond_type: String,
    pub state: String,
    pub start_tick: u64,
    pub bonded_tick: Option<u64>,
    pub end_tick: Option<u64>,
    pub duration_ticks: u64,
    pub strength: f64,
    pub social_exclusive: bool,
    /// 恒为 false：本阶段不建模遗传排他。
    pub genetic_exclusivity_modeled: bool,
    pub end_reason: Option<String>,
}

impl BondDto {
    fn build(world: &World, bond: &PairBond, focus: OrganismId) -> Self {
        let partner = bond.partner_of(focus).and_then(|id| id_name(world, id));
        Self {
            bond_id: bond.bond_id,
            partner,
            bond_type: bond.bond_type.as_str().to_string(),
            state: bond.state.as_str().to_string(),
            start_tick: bond.start_tick,
            bonded_tick: bond.bonded_tick,
            end_tick: bond.end_tick,
            duration_ticks: bond.duration_ticks(world.tick()),
            strength: round(bond.strength),
            social_exclusive: bond.exclusivity_summary.social_exclusive,
            genetic_exclusivity_modeled: bond.exclusivity_summary.genetic_exclusivity_modeled,
            end_reason: bond.end_reason.map(|r| r.as_str().to_string()),
        }
    }
}

/// 一条照料关系（给出或接受）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CareDto {
    pub care_id: u64,
    pub direction: String,
    pub caregiver: Option<IdName>,
    pub recipient: Option<IdName>,
    pub care_type: String,
    pub start_tick: u64,
    pub end_tick: Option<u64>,
    pub end_reason: Option<String>,
    pub energy_transferred: f64,
    pub energy_dissipated: f64,
    pub ticks: u64,
    pub time_ticks: u64,
    pub food_opportunity_lost_ticks: u64,
    pub risk_ticks: u64,
    /// 恒为 false：无捕食/伤害模型，0 不代表“零风险”。
    pub risk_supported: bool,
}

impl CareDto {
    fn build(world: &World, care: &CareRelationship, focus: OrganismId) -> Self {
        let direction = if care.caregiver_id == focus {
            "given"
        } else {
            "received"
        };
        Self {
            care_id: care.care_id,
            direction: direction.to_string(),
            caregiver: id_name(world, care.caregiver_id),
            recipient: id_name(world, care.recipient_id),
            care_type: care.care_type.as_str().to_string(),
            start_tick: care.start_tick,
            end_tick: care.end_tick,
            end_reason: care.end_reason.map(|r| r.as_str().to_string()),
            energy_transferred: care.cost_summary.energy_transferred,
            energy_dissipated: care.cost_summary.energy_dissipated,
            ticks: care.cost_summary.ticks,
            time_ticks: care.cost_summary.time_ticks,
            food_opportunity_lost_ticks: care.cost_summary.food_opportunity_lost_ticks,
            risk_ticks: care.cost_summary.risk_ticks,
            risk_supported: care.cost_summary.risk_supported,
        }
    }
}

/// 成员关系（含有效期与加入/离开原因）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MembershipDto {
    pub membership_id: u64,
    pub social_unit_id: u64,
    pub unit_type: String,
    pub unit_state: String,
    pub valid_from_tick: u64,
    pub valid_to_tick: Option<u64>,
    pub join_reason: String,
    pub leave_reason: Option<String>,
}

impl MembershipDto {
    fn build(world: &World, membership: &SocialMembership) -> Self {
        let unit = world.social().units.get(&membership.social_unit_id);
        Self {
            membership_id: membership.membership_id,
            social_unit_id: membership.social_unit_id,
            unit_type: unit
                .map(|u| u.unit_type.as_str().to_string())
                .unwrap_or_else(|| "unknown".to_string()),
            unit_state: unit
                .map(|u| u.state.as_str().to_string())
                .unwrap_or_else(|| "unknown".to_string()),
            valid_from_tick: membership.valid_from_tick,
            valid_to_tick: membership.valid_to_tick,
            join_reason: membership.join_reason.as_str().to_string(),
            leave_reason: membership.leave_reason.map(|r| r.as_str().to_string()),
        }
    }
}

/// 一次实际繁殖（每繁殖批一条）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReproductionEventDto {
    pub event_id: u64,
    pub tick: u64,
    pub source: String,
    pub participants: Vec<IdName>,
    pub offspring: Vec<IdName>,
    pub bond_id: Option<u64>,
    /// 计数口径：批次（不是子代数，也不是漏斗尝试数）。
    pub count_basis: String,
    pub offspring_count: u64,
}

impl ReproductionEventDto {
    fn build(world: &World, event: &ReproductionEvent) -> Self {
        Self {
            event_id: event.event_id,
            tick: event.tick,
            source: event.source.as_str().to_string(),
            participants: event
                .participants
                .iter()
                .filter_map(|id| id_name(world, *id))
                .collect(),
            offspring: event
                .offspring_ids
                .iter()
                .filter_map(|id| id_name(world, *id))
                .collect(),
            bond_id: event.bond_id,
            count_basis: "per_batch".to_string(),
            offspring_count: event.offspring_count(),
        }
    }
}

/// 窗口统计（窗口 + 样本量 + 覆盖率）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SocialWindowDto {
    pub window_start: u64,
    pub window_end: u64,
    pub samples: u64,
    pub individuals_sampled: u64,
    pub live_count: u64,
    pub sample_size: u64,
    pub coverage_state: String,
    pub candidates_evaluated: u64,
    pub bonds_formed: u64,
    pub bonds_dissolved: u64,
    pub bonds_ended_by_death: u64,
    pub bonds_active: u64,
    pub courtships_started: u64,
    pub care_started: u64,
    pub care_ended: u64,
    pub care_ticks: u64,
    pub care_energy_transferred: f64,
    pub care_energy_dissipated: f64,
    pub care_active: u64,
    pub units_created: u64,
    pub units_dissolved: u64,
    pub units_active: u64,
    pub memberships_joined: u64,
    pub memberships_left: u64,
    pub memberships_active: u64,
    pub aggregations_observed: u64,
    pub residence_promotions: u64,
    pub reproduction_events: u64,
    pub offspring_recorded: u64,
    /// 口径说明：窗口统计，不是逐 Tick 全量扫描。
    pub count_basis: String,
}

impl SocialWindowDto {
    fn build(window: &SocialWindow, coverage: CoverageState) -> Self {
        Self {
            window_start: window.start_tick,
            window_end: window.end_tick,
            samples: window.samples,
            individuals_sampled: window.individuals_sampled,
            live_count: window.live_count,
            sample_size: window.samples,
            coverage_state: coverage.as_str().to_string(),
            candidates_evaluated: window.candidates_evaluated,
            bonds_formed: window.bonds_formed,
            bonds_dissolved: window.bonds_dissolved,
            bonds_ended_by_death: window.bonds_ended_by_death,
            bonds_active: window.active_bonds,
            courtships_started: window.courtships_started,
            care_started: window.care_started,
            care_ended: window.care_ended,
            care_ticks: window.care_ticks,
            care_energy_transferred: window.care_energy_transferred,
            care_energy_dissipated: window.care_energy_dissipated,
            care_active: window.active_cares,
            units_created: window.units_created,
            units_dissolved: window.units_dissolved,
            units_active: window.active_units,
            memberships_joined: window.memberships_joined,
            memberships_left: window.memberships_left,
            memberships_active: window.active_memberships,
            aggregations_observed: window.aggregations_observed,
            residence_promotions: window.residence_promotions,
            reproduction_events: window.reproduction_events,
            offspring_recorded: window.offspring_recorded,
            count_basis: "per_window".to_string(),
        }
    }
}

/// 个体社会视图。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SocialView {
    pub status: String,
    pub note: String,
    pub organism: IdName,
    pub traits: Option<SocialTraitDto>,
    pub current_bonds: Vec<BondDto>,
    pub bond_history: Vec<BondDto>,
    pub cares: Vec<CareDto>,
    pub memberships: Vec<MembershipDto>,
    pub reproduction_events: Vec<ReproductionEventDto>,
    pub stats: SocialWindowDto,
    pub count_basis: BTreeMap<String, String>,
}

/// 个体社会视图。`limit` 控制历史列表条数（0 表示不返回历史）。
pub fn social_view(world: &World, id: OrganismId, limit: usize) -> Option<SocialView> {
    let organism = id_name(world, id)?;
    let social = world.social();
    let traits = if social.params.enabled {
        world.organisms().get(id).map(|o| {
            SocialTraitDto::build(
                &o.social,
                o.social.expressed(o.age_ticks, o.maturity_ticks, o.health),
            )
        })
    } else {
        None
    };
    let mut current = Vec::new();
    let mut history = Vec::new();
    for bond in social.bonds_of(id) {
        let dto = BondDto::build(world, bond, id);
        if bond.state.is_active() {
            current.push(dto);
        } else {
            history.push(dto);
        }
    }
    current.sort_by(|a, b| a.bond_id.cmp(&b.bond_id));
    history.sort_by(|a, b| b.end_tick.unwrap_or(0).cmp(&a.end_tick.unwrap_or(0)));
    if limit > 0 {
        history.truncate(limit);
    } else {
        history.clear();
    }
    let mut cares: Vec<CareDto> = social
        .cares_of(id)
        .into_iter()
        .map(|care| CareDto::build(world, care, id))
        .collect();
    cares.sort_by(|a, b| b.start_tick.cmp(&a.start_tick));
    let mut events: Vec<ReproductionEventDto> = social
        .reproduction_events_of(id)
        .into_iter()
        .map(|event| ReproductionEventDto::build(world, event))
        .collect();
    events.sort_by(|a, b| b.tick.cmp(&a.tick).then(b.event_id.cmp(&a.event_id)));
    if limit > 0 {
        events.truncate(limit);
    }
    let mut memberships: Vec<MembershipDto> = social
        .memberships
        .values()
        .filter(|m| m.organism_id == id)
        .map(|m| MembershipDto::build(world, m))
        .collect();
    memberships.sort_by(|a, b| b.valid_from_tick.cmp(&a.valid_from_tick));
    let window = social.last_window.as_ref().unwrap_or(&social.window);
    let mut count_basis = BTreeMap::new();
    count_basis.insert("bonds".to_string(), "per_relationship".to_string());
    count_basis.insert("reproduction_events".to_string(), "per_batch".to_string());
    count_basis.insert("care_cost".to_string(), "per_tick_accumulated".to_string());
    count_basis.insert("window".to_string(), "per_window".to_string());
    Some(SocialView {
        status: if social.params.enabled {
            "engine_state".to_string()
        } else {
            "not_enabled".to_string()
        },
        note: if social.params.enabled {
            "社会关系来自引擎事实表；子代以 BirthRecord/ParentChildEdge 为准，不由此推断".to_string()
        } else {
            "社会生态未启用（social.enabled=false）".to_string()
        },
        organism,
        traits,
        current_bonds: current,
        bond_history: history,
        cares,
        memberships,
        reproduction_events: events,
        stats: SocialWindowDto::build(window, window.coverage),
        count_basis,
    })
}

/// 世界级社会窗口统计（无个体上下文）。
pub fn social_window(world: &World) -> SocialWindowDto {
    let social = world.social();
    let window = social.last_window.as_ref().unwrap_or(&social.window);
    SocialWindowDto::build(window, window.coverage)
}

fn round(value: f64) -> f64 {
    (value * 1_000_000.0).round() / 1_000_000.0
}

/// 便于测试/回调：个体 ID 文本。
pub fn organism_id_text(id: OrganismId) -> String {
    id_text(id)
}
