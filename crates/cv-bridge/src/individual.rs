//! 个体面板与档案 DTO（PED-P1-01/02，PRD §6.2 个体面板）。
//!
//! 行为目标与失败原因来自引擎 `BehaviorState` 与 Stage 4 只读附身证据；
//! 未附身个体只返回引擎当前状态，不伪造评分分解或历史。

use cv_core::OrganismId;
use cv_world::behavior::TargetRef;
use cv_world::life::{Organism, OrganismState};
use cv_world::world::World;
use serde::{Deserialize, Serialize};

use crate::types::{id_text, IdName};

/// 基因摘要（Genome v0 冻结字段）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GenomeSummary {
    pub genome_version: u16,
    pub body_scale: f64,
    pub maintenance_rate: f64,
    pub activity_power: f64,
    pub movement_efficiency: f64,
    /// 感知范围（SBL，GEN-005）。
    pub perception_range: f64,
    pub water_retention: f64,
    /// GEN-007 待校准。
    pub thermal_optimum: Option<f64>,
    /// GEN-008 待校准。
    pub thermal_tolerance: Option<f64>,
    pub reproductive_investment: f64,
    pub trophic_mode: String,
}

/// 表型摘要（由基因 + 异速关系派生，不含环境表达）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhenotypeSummary {
    pub body_length_sbl: f64,
    pub body_mass: f64,
    pub body_mass_factor: f64,
    pub maintenance_e_per_tick: f64,
}

/// Stage 4：行为证据摘要（来自引擎记录，不推测）。
///
/// 未附身个体只有引擎当前 `BehaviorState`（意图/目标/失败/冷却），
/// 没有评分分解与历史；附身后可额外看到 `reason` / `executor` / 证据覆盖度。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BehaviorEvidenceDto {
    /// `engine_state` / `possession` / `organism_dead` / `not_implemented`
    pub status: String,
    pub note: String,
    pub intent: Option<String>,
    pub target_kind: Option<String>,
    pub target_cell: Option<u32>,
    pub target_entity: Option<String>,
    pub reason: Option<String>,
    pub last_failure: Option<String>,
    pub cooldown_until_tick: Option<u64>,
    pub consecutive_failures: Option<u16>,
    pub decision_tick: Option<u64>,
    pub executor: Option<String>,
    pub evidence_coverage: Option<String>,
}

/// 名称历史条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NameEntryDto {
    pub name: String,
    pub from_tick: u64,
    pub to_tick: Option<u64>,
    pub source: String,
}

/// 个体详情/档案。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IndividualDetail {
    pub id: String,
    pub name: String,
    pub watched: bool,
    pub favorite: bool,
    pub alive: bool,
    pub trophic_mode: String,
    pub birth_tick: u64,
    pub death_tick: Option<u64>,
    pub death_cause: Option<String>,
    pub origin_type: String,
    pub parents: Vec<IdName>,
    pub children_count: usize,
    pub name_history: Vec<NameEntryDto>,
    /// 位置（世界坐标 SBL）；死亡个体保留死亡位置说明。
    pub position: Option<[f64; 2]>,
    pub age_ticks: u64,
    pub age_sim_days: f64,
    /// 剩余寿命估计（Tick，来自生活史参数；不是命运判定）。
    pub lifespan_ticks: u64,
    pub maturity_ticks: u64,
    pub last_reproduction_tick: Option<u64>,
    pub body_mass: Option<f64>,
    pub body_length_sbl: Option<f64>,
    pub health: Option<f64>,
    pub energy_reserve: Option<f64>,
    pub water_store: Option<f64>,
    pub genome: Option<GenomeSummary>,
    pub phenotype: Option<PhenotypeSummary>,
    /// 感知半径（SBL）。
    pub perception_radius_sbl: Option<f64>,
    /// 感知半径换算到环境格（1 格 = 10 SBL）。
    pub perception_radius_cells: Option<f64>,
    pub behavior: BehaviorEvidenceDto,
    pub taxon_status: String,
}

/// 构建 `IdName`。
pub fn id_name(world: &World, id: OrganismId) -> Option<IdName> {
    let birth = world.archive().birth(id)?;
    let death = world.archive().death(id);
    let alive = world.organisms().get(id).is_some();
    Some(IdName {
        id: id_text(id),
        name: world.identity().display_name(id),
        alive,
        trophic_mode: world
            .organisms()
            .get(id)
            .map(|o| o.genome.modules.trophic_mode.as_str().to_string())
            .unwrap_or_else(|| "unknown".to_string()),
        birth_tick: birth.birth_tick,
        death_tick: death.map(|d| d.death_tick),
    })
}

fn genome_summary(o: &Organism) -> GenomeSummary {
    GenomeSummary {
        genome_version: o.genome.genome_version,
        body_scale: o.genome.core_traits.body_scale,
        maintenance_rate: o.genome.core_traits.maintenance_rate,
        activity_power: o.genome.core_traits.activity_power,
        movement_efficiency: o.genome.core_traits.movement_efficiency,
        perception_range: o.genome.core_traits.perception_range,
        water_retention: o.genome.core_traits.water_retention,
        thermal_optimum: o.genome.core_traits.thermal_optimum,
        thermal_tolerance: o.genome.core_traits.thermal_tolerance,
        reproductive_investment: o.genome.core_traits.reproductive_investment,
        trophic_mode: o.genome.modules.trophic_mode.as_str().to_string(),
    }
}

fn behavior_evidence(
    world: &World,
    id: OrganismId,
    organism: Option<&Organism>,
) -> BehaviorEvidenceDto {
    if !world.behavior_params().enabled {
        return BehaviorEvidenceDto {
            status: "not_implemented".to_string(),
            note: "效用行为未启用（behavior.enabled=false）".to_string(),
            intent: None,
            target_kind: None,
            target_cell: None,
            target_entity: None,
            reason: None,
            last_failure: None,
            cooldown_until_tick: None,
            consecutive_failures: None,
            decision_tick: None,
            executor: None,
            evidence_coverage: None,
        };
    }
    let possessed = world.possession().is_observed(id.raw());
    let alive = organism.filter(|o| o.is_alive()).is_some();
    // 活体但未附身时不得暴露残留缓冲；死亡对象保留只读历史。
    let buffer = if possessed || !alive {
        world.possession().buffer(id.raw())
    } else {
        None
    };
    let latest = buffer.and_then(|b| b.latest());
    match organism.filter(|o| o.is_alive()) {
        Some(o) => {
            let (intent, target_kind, target_cell, target_entity) = match o.behavior.target {
                TargetRef::None => (o.behavior.intent.as_str().to_string(), "none".to_string(), None, None),
                TargetRef::Cell(cell) => (
                    o.behavior.intent.as_str().to_string(),
                    "cell".to_string(),
                    Some(cell),
                    None,
                ),
                TargetRef::Entity(raw) => (
                    o.behavior.intent.as_str().to_string(),
                    "entity".to_string(),
                    None,
                    Some(id_text(OrganismId::from_raw(raw))),
                ),
            };
            BehaviorEvidenceDto {
                status: if possessed { "possession" } else { "engine_state" }.to_string(),
                note: if possessed {
                    "已附身：意图/目标/失败/冷却来自引擎记录；评分与历史见观察面板".to_string()
                } else {
                    "未附身：仅引擎当前行为状态，没有评分分解与历史证据".to_string()
                },
                intent: Some(intent),
                target_kind: Some(target_kind),
                target_cell,
                target_entity,
                reason: latest.map(|r| r.reason.as_str().to_string()),
                last_failure: o.behavior.last_failure.map(|f| f.as_str().to_string()),
                cooldown_until_tick: Some(o.behavior.cooldown_until_tick),
                consecutive_failures: Some(o.behavior.consecutive_failures),
                decision_tick: Some(o.behavior.decision_tick),
                executor: latest.map(|r| r.executor.as_str().to_string()),
                evidence_coverage: buffer.map(|b| b.coverage_str().to_string()),
            }
        }
        None => BehaviorEvidenceDto {
            status: "organism_dead".to_string(),
            note: if latest.is_some() {
                "个体已死亡：以下为只读历史证据，不自动附身后代".to_string()
            } else {
                "个体已死亡，且没有留下决策证据".to_string()
            },
            intent: latest.map(|r| r.intent.as_str().to_string()),
            target_kind: latest.map(|r| match r.target {
                TargetRef::None => "none".to_string(),
                TargetRef::Cell(_) => "cell".to_string(),
                TargetRef::Entity(_) => "entity".to_string(),
            }),
            target_cell: latest.and_then(|r| match r.target {
                TargetRef::Cell(c) => Some(c),
                _ => None,
            }),
            target_entity: latest.and_then(|r| match r.target {
                TargetRef::Entity(raw) => Some(id_text(OrganismId::from_raw(raw))),
                _ => None,
            }),
            reason: latest.map(|r| r.reason.as_str().to_string()),
            last_failure: latest.and_then(|r| r.last_failure.map(|f| f.as_str().to_string())),
            cooldown_until_tick: latest.map(|r| r.cooldown_until_tick),
            consecutive_failures: latest.map(|r| r.consecutive_failures),
            decision_tick: latest.map(|r| r.decision_tick),
            executor: latest.map(|r| r.executor.as_str().to_string()),
            evidence_coverage: buffer.map(|b| b.coverage_str().to_string()),
        },
    }
}

/// 构建个体详情。死亡个体同样可打开（PED-P1-02）。
pub fn individual_detail(world: &World, id: OrganismId) -> Option<IndividualDetail> {
    let birth = world.archive().birth(id)?.clone();
    let death = world.archive().death(id).cloned();
    let organism = world.organisms().get(id);
    let identity = world.identity();
    let birth_tick = birth.birth_tick;
    let name = identity.display_name(id);
    let history = identity.name_history(id, birth_tick);
    let parents: Vec<IdName> = birth
        .parent_organism_ids
        .iter()
        .filter_map(|p| id_name(world, *p))
        .collect();
    let children_count = world.archive().children(id).len();
    let age_ticks = organism.map(|o| o.age_ticks).unwrap_or_else(|| {
        death
            .as_ref()
            .map(|d| d.death_tick.saturating_sub(birth_tick))
            .unwrap_or(world.tick().saturating_sub(birth_tick))
    });
    let age_sim_days = age_ticks as f64
        / world.config().time_profile.ticks_per_sim_day.max(1) as f64;

    let (position, body_mass, body_length, health, energy, water, genome, phenotype, perception) =
        match organism {
            Some(o) => {
                let perception = o.genome.core_traits.perception_range;
                (
                    Some([o.x, o.y]),
                    Some(o.body_mass),
                    Some(o.body_length),
                    Some(o.health),
                    Some(o.energy_reserve),
                    Some(o.water_store),
                    Some(genome_summary(o)),
                    Some(PhenotypeSummary {
                        body_length_sbl: o.phenotype.body_length,
                        body_mass: o.phenotype.body_mass,
                        body_mass_factor: o.phenotype.body_mass_factor,
                        maintenance_e_per_tick: o.phenotype.maintenance_e,
                    }),
                    Some(perception),
                )
            }
            None => (
                death.as_ref().map(|d| {
                    [d.death_position.x, d.death_position.y]
                }),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            ),
        };

    Some(IndividualDetail {
        id: id_text(id),
        name,
        watched: identity.is_watched(id),
        favorite: identity.is_favorite(id),
        alive: matches!(organism.map(|o| o.state), Some(OrganismState::Alive)),
        trophic_mode: genome
            .as_ref()
            .map(|g| g.trophic_mode.clone())
            .unwrap_or_else(|| "unknown".to_string()),
        birth_tick,
        death_tick: death.as_ref().map(|d| d.death_tick),
        death_cause: death
            .as_ref()
            .map(|d| d.cause_category.as_str().to_string()),
        origin_type: birth.origin_type.as_str().to_string(),
        parents,
        children_count,
        name_history: history
            .into_iter()
            .map(|e| NameEntryDto {
                name: e.name,
                from_tick: e.from_tick,
                to_tick: e.to_tick,
                source: e.source.as_str().to_string(),
            })
            .collect(),
        position,
        age_ticks,
        age_sim_days,
        lifespan_ticks: organism.map(|o| o.lifespan_ticks).unwrap_or(0),
        maturity_ticks: organism.map(|o| o.maturity_ticks).unwrap_or(0),
        last_reproduction_tick: organism.and_then(|o| o.last_reproduction_tick),
        body_mass,
        body_length_sbl: body_length,
        health,
        energy_reserve: energy,
        water_store: water,
        genome,
        phenotype,
        perception_radius_sbl: perception,
        perception_radius_cells: perception.map(|r| r / world.config().unit_profile.sbl_per_cell),
        behavior: behavior_evidence(world, id, organism),
        taxon_status: "not_implemented（Taxon 动态分类属 Stage 5B）".to_string(),
    })
}
