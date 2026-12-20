//! 只读附身与决策证据 DTO（Stage 4，S4-Q7）。
//!
//! 原则：
//! - 意图、目标、失败、冷却、评分分解全部来自引擎记录（`DecisionEvidence`）；
//! - 目标“是否仍在感知内”由本层用 `&World` 在查询时重算（引擎数据），
//!   不用前端坐标推测；
//! - 证据不足时返回 `insufficient_evidence`，不得用 0 或推测值；
//! - 当前行为路径不可能产生的失败类别标记 `supported=false`，避免把 0 当“没发生”。

use cv_core::OrganismId;
use cv_world::behavior::{
    BehaviorFailure, DecisionEvidence, DecisionReason, IntentExecutor, TargetRef,
};
use cv_world::world::World;
use serde::{Deserialize, Serialize};

use crate::types::id_text;

/// 附身主体摘要。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PossessionSubjectDto {
    pub id: String,
    pub name: String,
    pub alive: bool,
    pub trophic_mode: String,
    pub position: Option<[f64; 2]>,
    pub perception_sbl: Option<f64>,
    pub perception_cells: Option<f64>,
    pub energy_reserve: Option<f64>,
    pub water_store: Option<f64>,
    pub health: Option<f64>,
}

/// 决策输入快照。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecisionInputsDto {
    pub energy_reserve: f64,
    pub water_store: f64,
    pub health: f64,
    pub maintenance_e: f64,
    pub age_ticks: u64,
    pub maturity_ticks: u64,
    pub sexual_reproduction: bool,
    pub motile: bool,
    pub thermal_factor: f64,
    pub cell: Option<u32>,
    pub environment_ok: bool,
    pub perception_sbl: f64,
}

/// 评分分解（`risk` 当前未接线，见字段说明）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScoreBreakdownDto {
    pub need: f64,
    pub gain: f64,
    pub distance: f64,
    pub env_penalty: f64,
    pub risk: Option<f64>,
    pub total: f64,
    pub risk_note: String,
}

/// 单条决策证据。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecisionEvidenceDto {
    pub tick: u64,
    pub organism_id: String,
    pub intent: String,
    pub target_kind: String,
    pub target_cell: Option<u32>,
    pub target_entity: Option<String>,
    pub reason: String,
    /// 新候选的分支原因（失败/冷却路径为 None）。
    pub candidate_reason: Option<String>,
    pub inputs: DecisionInputsDto,
    pub score: Option<ScoreBreakdownDto>,
    pub candidate_score: Option<ScoreBreakdownDto>,
    pub last_failure: Option<String>,
    pub cooldown_until_tick: u64,
    pub consecutive_failures: u16,
    pub decision_tick: u64,
    pub locked_until_tick: u64,
    pub executor: String,
    pub executor_note: String,
}

/// 查询时重算的目标状态。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TargetResolutionDto {
    pub target_kind: String,
    pub target_cell: Option<u32>,
    pub target_entity: Option<String>,
    pub position: Option<[f64; 2]>,
    pub distance_sbl: Option<f64>,
    pub within_perception: Option<bool>,
    /// `alive` / `dead` / `missing` / `cell` / `none` / `unknown`
    pub target_state: String,
}

/// 失败类别覆盖度：区分“计数为 0”和“当前不可能产生”。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FailureClassDto {
    pub class: String,
    pub supported: bool,
    pub count_in_buffer: u64,
    pub note: String,
}

/// 观察元信息。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObservationMetaDto {
    pub behavior_enabled: bool,
    pub evidence_records: usize,
    pub capacity: usize,
    pub dropped: u64,
    /// `complete` / `partial` / `insufficient_evidence`
    pub coverage: String,
    pub last_decision_tick: Option<u64>,
    pub executor: Option<String>,
}

/// 附身视图。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PossessionView {
    /// `ok` / `not_possessed` / `insufficient_evidence` / `organism_dead`
    /// / `unknown_target` / `not_implemented`
    pub status: String,
    pub note: String,
    pub subject: Option<PossessionSubjectDto>,
    pub current: Option<DecisionEvidenceDto>,
    pub history: Vec<DecisionEvidenceDto>,
    pub target: Option<TargetResolutionDto>,
    pub failure_classes: Vec<FailureClassDto>,
    pub observation: ObservationMetaDto,
}

/// 当前行为路径**可产生**的失败类别。其余类别在 Stage 3–4 决策路径中不可达，
/// UI 必须按 `supported=false` 展示，不能把 0 读成“没有发生”。
fn failure_supported(failure: BehaviorFailure) -> bool {
    !matches!(
        failure,
        BehaviorFailure::OutOfPerception
            | BehaviorFailure::Unreachable
            | BehaviorFailure::ArbitrationFailed
    )
}

fn target_parts(target: TargetRef) -> (String, Option<u32>, Option<u64>) {
    match target {
        TargetRef::None => ("none".to_string(), None, None),
        TargetRef::Cell(cell) => ("cell".to_string(), Some(cell), None),
        TargetRef::Entity(raw) => ("entity".to_string(), None, Some(raw)),
    }
}

fn score_dto(s: cv_world::behavior::ScoreBreakdown) -> ScoreBreakdownDto {
    ScoreBreakdownDto {
        need: s.need,
        gain: s.gain,
        distance: s.distance,
        env_penalty: s.env_penalty,
        risk: s.risk,
        total: s.total,
        risk_note: "weight_risk 当前未接入评分（Stage 3 遗留）；risk=null 不是 0".to_string(),
    }
}

fn evidence_dto(record: &DecisionEvidence) -> DecisionEvidenceDto {
    let (target_kind, target_cell, target_entity) = target_parts(record.target);
    let executor: IntentExecutor = record.executor;
    let executor_note = match executor {
        IntentExecutor::ConsumerFeedMovement => {
            "消费者 Feed 意图：移动阶段会朝锁定目标移动".to_string()
        }
        IntentExecutor::ConsumerNotWired => {
            "消费者非 Feed 意图：当前没有执行器消费（意图已记录，个体未必移动）".to_string()
        }
        IntentExecutor::ProducerNotWired => {
            "生产者意图：当前没有执行器消费（意图已记录，个体不会按意图移动）".to_string()
        }
        IntentExecutor::DecomposerNotWired => {
            "分解者意图：当前没有执行器消费（意图已记录，个体不会按意图移动）".to_string()
        }
    };
    DecisionEvidenceDto {
        tick: record.tick,
        organism_id: id_text(OrganismId::from_raw(record.organism_id)),
        intent: record.intent.as_str().to_string(),
        target_kind,
        target_cell,
        target_entity: target_entity.map(|raw| id_text(OrganismId::from_raw(raw))),
        reason: record.reason.as_str().to_string(),
        candidate_reason: record.candidate_reason.map(|r| r.as_str().to_string()),
        inputs: DecisionInputsDto {
            energy_reserve: record.inputs.energy_reserve,
            water_store: record.inputs.water_store,
            health: record.inputs.health,
            maintenance_e: record.inputs.maintenance_e,
            age_ticks: record.inputs.age_ticks,
            maturity_ticks: record.inputs.maturity_ticks,
            sexual_reproduction: record.inputs.sexual_reproduction,
            motile: record.inputs.motile,
            thermal_factor: record.inputs.thermal_factor,
            cell: record.inputs.cell,
            environment_ok: record.inputs.environment_ok,
            perception_sbl: record.inputs.perception_sbl,
        },
        score: record.score.map(score_dto),
        candidate_score: record.candidate_score.map(score_dto),
        last_failure: record.last_failure.map(|f| f.as_str().to_string()),
        cooldown_until_tick: record.cooldown_until_tick,
        consecutive_failures: record.consecutive_failures,
        decision_tick: record.decision_tick,
        locked_until_tick: record.locked_until_tick,
        executor: executor.as_str().to_string(),
        executor_note,
    }
}

fn subject_of(world: &World, id: OrganismId) -> Option<PossessionSubjectDto> {
    let organism = world.organisms().get(id).filter(|o| o.is_alive());
    let name = world.identity().display_name(id);
    let birth = world.archive().birth(id);
    let death = world.archive().death(id);
    if organism.is_none() && birth.is_none() && death.is_none() {
        return None;
    }
    let sbl_per_cell = world.config().unit_profile.sbl_per_cell;
    match organism {
        Some(o) => Some(PossessionSubjectDto {
            id: id_text(id),
            name,
            alive: true,
            trophic_mode: o.genome.modules.trophic_mode.as_str().to_string(),
            position: Some([o.x, o.y]),
            perception_sbl: Some(o.genome.core_traits.perception_range),
            perception_cells: Some(o.genome.core_traits.perception_range / sbl_per_cell),
            energy_reserve: Some(o.energy_reserve),
            water_store: Some(o.water_store),
            health: Some(o.health),
        }),
        None => {
            let death_position = death.map(|d| [d.death_position.x, d.death_position.y]);
            Some(PossessionSubjectDto {
                id: id_text(id),
                name,
                alive: false,
                // 死体已退出活体集合，且出生档案不保存 Genome；
                // 这里显式 unknown，不用推测值。
                trophic_mode: "unknown".to_string(),
                position: death_position,
                perception_sbl: None,
                perception_cells: None,
                energy_reserve: None,
                water_store: None,
                health: None,
            })
        }
    }
}

/// 目标在查询时的重算：位置、距离、是否仍在感知内、目标是否存活。
fn resolve_target(world: &World, id: OrganismId, record: &DecisionEvidence) -> Option<TargetResolutionDto> {
    match record.target {
        TargetRef::None => None,
        TargetRef::Cell(cell) => {
            let env = world.environment();
            if cell as usize >= env.cell_count() {
                return Some(TargetResolutionDto {
                    target_kind: "cell".to_string(),
                    target_cell: Some(cell),
                    target_entity: None,
                    position: None,
                    distance_sbl: None,
                    within_perception: None,
                    target_state: "missing".to_string(),
                });
            }
            let sbl = world.config().unit_profile.sbl_per_cell;
            let (cx, cy) = env.coords_of_cell(cell as usize);
            let position = [(cx as f64 + 0.5) * sbl, (cy as f64 + 0.5) * sbl];
            let organism = world.organisms().get(id);
            let distance = organism.map(|o| {
                ((o.x - position[0]).powi(2) + (o.y - position[1]).powi(2)).sqrt()
            });
            let perception = organism.map(|o| o.genome.core_traits.perception_range.max(0.0));
            Some(TargetResolutionDto {
                target_kind: "cell".to_string(),
                target_cell: Some(cell),
                target_entity: None,
                position: Some(position),
                distance_sbl: distance,
                within_perception: match (distance, perception) {
                    (Some(d), Some(p)) => Some(d <= p),
                    _ => None,
                },
                target_state: "cell".to_string(),
            })
        }
        TargetRef::Entity(raw) => {
            let target_id = OrganismId::from_raw(raw);
            let target = world.organisms().get(target_id).filter(|o| o.is_alive());
            let death = world.archive().death(target_id);
            let organism = world.organisms().get(id);
            let position = target
                .map(|t| [t.x, t.y])
                .or_else(|| death.map(|d| [d.death_position.x, d.death_position.y]));
            let distance = match (organism, position) {
                (Some(o), Some(p)) => Some(((o.x - p[0]).powi(2) + (o.y - p[1]).powi(2)).sqrt()),
                _ => None,
            };
            let perception = organism.map(|o| o.genome.core_traits.perception_range.max(0.0));
            let state = if target.is_some() {
                "alive"
            } else if death.is_some() {
                "dead"
            } else {
                "missing"
            };
            Some(TargetResolutionDto {
                target_kind: "entity".to_string(),
                target_cell: None,
                target_entity: Some(id_text(target_id)),
                position,
                distance_sbl: distance,
                within_perception: match (distance, perception) {
                    (Some(d), Some(p)) if target.is_some() => Some(d <= p),
                    _ => Some(false),
                },
                target_state: state.to_string(),
            })
        }
    }
}

fn failure_classes(records: &[DecisionEvidence]) -> Vec<FailureClassDto> {
    BehaviorFailure::ALL
        .iter()
        .map(|failure| {
            let reason = DecisionReason::from_failure(*failure);
            // 按 `reason` 统计，而不是 `last_failure`：
            // 冷却期证据的 `last_failure` 仍是上一次失败，用它统计会重复计数，
            // 且 `cooldown` 会恒为 0（ADR-0032 / Stage 4 复核）。
            let count = records.iter().filter(|r| r.reason == reason).count() as u64;
            FailureClassDto {
                class: failure.as_str().to_string(),
                supported: failure_supported(*failure),
                count_in_buffer: count,
                note: if failure_supported(*failure) {
                    "当前行为路径可产生".to_string()
                } else {
                    "当前行为路径不产生该类（0 不代表未发生）".to_string()
                },
            }
        })
        .collect()
}

/// 构建附身视图。`id=None` 时使用当前观察对象；`id=Some` 可查询死亡对象的历史。
pub fn possession_view(world: &World, id: Option<OrganismId>, limit: usize) -> PossessionView {
    let possession = world.possession();
    let behavior_enabled = world.behavior_params().enabled;
    let requested = id.or_else(|| {
        possession
            .observed
            .iter()
            .next()
            .copied()
            .map(OrganismId::from_raw)
    });

    let empty_observation = ObservationMetaDto {
        behavior_enabled,
        evidence_records: 0,
        capacity: possession.capacity,
        dropped: 0,
        coverage: "insufficient_evidence".to_string(),
        last_decision_tick: None,
        executor: None,
    };

    let Some(target_id) = requested else {
        return PossessionView {
            status: "not_possessed".to_string(),
            note: "尚未附身任何个体；附身是纯观察，不改变个体决策".to_string(),
            subject: None,
            current: None,
            history: Vec::new(),
            target: None,
            failure_classes: failure_classes(&[]),
            observation: empty_observation,
        };
    };

    let subject = subject_of(world, target_id);
    if subject.is_none() {
        return PossessionView {
            status: "unknown_target".to_string(),
            note: format!("个体 {} 不存在于活体集合或档案中", id_text(target_id)),
            subject: None,
            current: None,
            history: Vec::new(),
            target: None,
            failure_classes: failure_classes(&[]),
            observation: empty_observation,
        };
    }
    let subject = subject.unwrap();

    if !behavior_enabled {
        return PossessionView {
            status: "not_implemented".to_string(),
            note: "效用行为未启用（behavior.enabled=false），没有决策证据".to_string(),
            subject: Some(subject),
            current: None,
            history: Vec::new(),
            target: None,
            failure_classes: failure_classes(&[]),
            observation: empty_observation,
        };
    }

    let observed = possession.is_observed(target_id.raw());
    // 只有当前附身对象或已死亡对象才暴露证据；活体但未附身时不得展示残留缓冲。
    let allow_evidence = observed || !subject.alive;
    let buffer = possession.buffer(target_id.raw()).filter(|_| allow_evidence);
    let records: Vec<DecisionEvidence> = buffer
        .map(|b| b.records.iter().cloned().collect())
        .unwrap_or_default();
    let observation = ObservationMetaDto {
        behavior_enabled,
        evidence_records: records.len(),
        capacity: buffer.map(|b| b.capacity).unwrap_or(possession.capacity),
        dropped: buffer.map(|b| b.dropped).unwrap_or(0),
        coverage: if records.is_empty() {
            "insufficient_evidence".to_string()
        } else if buffer.map(|b| b.dropped > 0).unwrap_or(false) {
            "partial".to_string()
        } else {
            "complete".to_string()
        },
        last_decision_tick: records.last().map(|r| r.decision_tick),
        executor: records.last().map(|r| r.executor.as_str().to_string()),
    };
    let current = records.last().cloned();
    let target = current
        .as_ref()
        .and_then(|record| resolve_target(world, target_id, record));
    let mut history: Vec<DecisionEvidenceDto> =
        records.iter().rev().take(limit.max(1)).map(evidence_dto).collect();
    history.reverse();

    let (status, note) = if subject.alive {
        if !observed {
            (
                "not_possessed".to_string(),
                "该个体当前未被附身；附身是纯观察，不会改变个体决策".to_string(),
            )
        } else if current.is_none() {
            (
                "insufficient_evidence".to_string(),
                "附身成功，但该个体尚未轮到决策槽位或缓冲为空；不展示 0 或推测值".to_string(),
            )
        } else {
            (
                "ok".to_string(),
                "证据来自引擎记录；意图不一定有执行器（见 executor_note）".to_string(),
            )
        }
    } else if current.is_none() {
        (
            "organism_dead".to_string(),
            "个体已死亡，且没有留下决策证据".to_string(),
        )
    } else {
        (
            "organism_dead".to_string(),
            "个体已死亡：以下为只读历史证据，不自动附身后代".to_string(),
        )
    };

    PossessionView {
        status,
        note,
        subject: Some(subject),
        current: current.as_ref().map(evidence_dto),
        history,
        target,
        failure_classes: failure_classes(&records),
        observation,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_counts_use_reason_and_include_cooldown() {
        let records = vec![
            DecisionEvidence {
                reason: DecisionReason::NoTarget,
                last_failure: Some(BehaviorFailure::NoTarget),
                ..DecisionEvidence::default()
            },
            // 冷却期两条证据：last_failure 仍是 NoTarget，但 reason 是 Cooldown。
            DecisionEvidence {
                reason: DecisionReason::Cooldown,
                last_failure: Some(BehaviorFailure::NoTarget),
                ..DecisionEvidence::default()
            },
            DecisionEvidence {
                reason: DecisionReason::Cooldown,
                last_failure: Some(BehaviorFailure::NoTarget),
                ..DecisionEvidence::default()
            },
        ];
        let classes = failure_classes(&records);
        let count = |name: &str| {
            classes
                .iter()
                .find(|c| c.class == name)
                .map(|c| c.count_in_buffer)
                .unwrap_or(0)
        };
        assert_eq!(count("no_target"), 1, "同一失败不得因冷却证据重复计数");
        assert_eq!(count("cooldown"), 2, "冷却证据应计入 cooldown");
        assert_eq!(count("out_of_perception"), 0);
        assert!(
            !classes
                .iter()
                .find(|c| c.class == "out_of_perception")
                .unwrap()
                .supported
        );
    }
}
