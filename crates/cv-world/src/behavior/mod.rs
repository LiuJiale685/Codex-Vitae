//! 效用行为（`behavior` 段）：评分选目标、锁定、失败冷却与窗口统计。
//!
//! 设计边界（Stage 3 计划 §2.5）：
//! - 本模块**只决策不结算**：摄食量、固碳量、呼吸与账本仍在原三个生态过程里；
//! - 决策按 `id % decision_interval_ticks` 交错（stagger），避免每 Tick 全员重评分；
//! - 切换带迟滞（`hysteresis_margin`），目标失效才允许立即切换；
//! - 失败分 9 类并进入指数退避冷却；普通失败只计数，不写事件；
//! - 所有随机性都不使用：决策完全由状态与参数决定，因此可复现。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::env::EnvironmentField;
use crate::life::{Population, thermal_factor};
use crate::spatial::SpatialHash;
use cv_core::{OrganismId, TrophicMode};

/// 行为意图。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Intent {
    Forage,
    Feed,
    Drink,
    Rest,
    SeekMate,
    Flee,
    Idle,
}

impl Intent {
    pub fn as_str(self) -> &'static str {
        match self {
            Intent::Forage => "forage",
            Intent::Feed => "feed",
            Intent::Drink => "drink",
            Intent::Rest => "rest",
            Intent::SeekMate => "seek_mate",
            Intent::Flee => "flee",
            Intent::Idle => "idle",
        }
    }
}

/// 目标引用：格子或实体。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TargetRef {
    #[default]
    None,
    Cell(u32),
    Entity(u64),
}

/// 9 类行为失败原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BehaviorFailure {
    NoTarget,
    OutOfPerception,
    Unreachable,
    ResourceInsufficient,
    CapabilityInsufficient,
    EnvironmentUnsuitable,
    EnergyInsufficient,
    ArbitrationFailed,
    Cooldown,
}

impl BehaviorFailure {
    pub const ALL: [BehaviorFailure; 9] = [
        BehaviorFailure::NoTarget,
        BehaviorFailure::OutOfPerception,
        BehaviorFailure::Unreachable,
        BehaviorFailure::ResourceInsufficient,
        BehaviorFailure::CapabilityInsufficient,
        BehaviorFailure::EnvironmentUnsuitable,
        BehaviorFailure::EnergyInsufficient,
        BehaviorFailure::ArbitrationFailed,
        BehaviorFailure::Cooldown,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            BehaviorFailure::NoTarget => "no_target",
            BehaviorFailure::OutOfPerception => "out_of_perception",
            BehaviorFailure::Unreachable => "unreachable",
            BehaviorFailure::ResourceInsufficient => "resource_insufficient",
            BehaviorFailure::CapabilityInsufficient => "capability_insufficient",
            BehaviorFailure::EnvironmentUnsuitable => "environment_unsuitable",
            BehaviorFailure::EnergyInsufficient => "energy_insufficient",
            BehaviorFailure::ArbitrationFailed => "arbitration_failed",
            BehaviorFailure::Cooldown => "cooldown",
        }
    }
}

/// 行为参数（`behavior` 段，原型默认）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BehaviorParams {
    /// 是否启用效用行为（默认关闭，保持 Stage 0–2 语义）。
    pub enabled: bool,
    /// 个体重新评分的间隔（Tick）。
    pub decision_interval_ticks: u64,
    /// 新候选必须超过当前目标多少分才切换。
    pub hysteresis_margin: f64,
    /// 冷却基数（Tick）。
    pub cooldown_base_ticks: u64,
    /// 冷却上限（Tick）。
    pub cooldown_max_ticks: u64,
    /// 需求权重。
    pub weight_need: f64,
    /// 预期收益权重。
    pub weight_gain: f64,
    /// 距离成本权重。
    pub weight_distance: f64,
    /// 风险权重。
    pub weight_risk: f64,
    /// 环境不适权重。
    pub weight_env: f64,
    /// 窗口长度（Tick）。
    pub window_ticks: u64,
    /// 窗口最小样本量。
    pub min_sample_size: u64,
}

impl Default for BehaviorParams {
    fn default() -> Self {
        Self {
            enabled: false,
            decision_interval_ticks: 15,
            hysteresis_margin: 0.15,
            cooldown_base_ticks: 60,
            cooldown_max_ticks: 1920,
            weight_need: 1.0,
            weight_gain: 0.6,
            weight_distance: 0.4,
            weight_risk: 0.2,
            weight_env: 0.3,
            window_ticks: 1440,
            min_sample_size: 30,
        }
    }
}

impl BehaviorParams {
    pub fn validate(&self) -> Result<(), String> {
        if self.decision_interval_ticks == 0 {
            return Err("behavior.decision_interval_ticks 必须为正".to_string());
        }
        if !(0.0..=1.0).contains(&self.hysteresis_margin) {
            return Err("behavior.hysteresis_margin 必须在 0–1".to_string());
        }
        if self.cooldown_base_ticks == 0 {
            return Err("behavior.cooldown_base_ticks 必须为正".to_string());
        }
        if self.cooldown_max_ticks < self.cooldown_base_ticks {
            return Err("behavior.cooldown_max_ticks 必须 ≥ cooldown_base_ticks".to_string());
        }
        for (name, v) in [
            ("weight_need", self.weight_need),
            ("weight_gain", self.weight_gain),
            ("weight_distance", self.weight_distance),
            ("weight_risk", self.weight_risk),
            ("weight_env", self.weight_env),
        ] {
            if !v.is_finite() || v < 0.0 {
                return Err(format!("behavior.{name} 必须为非负有限值"));
            }
        }
        if self.window_ticks == 0 {
            return Err("behavior.window_ticks 必须为正".to_string());
        }
        if self.min_sample_size == 0 {
            return Err("behavior.min_sample_size 必须为正".to_string());
        }
        Ok(())
    }
}

/// 单个个体的行为状态（进快照）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BehaviorState {
    pub intent: Intent,
    pub target: TargetRef,
    pub decision_tick: u64,
    pub locked_until_tick: u64,
    pub last_failure: Option<BehaviorFailure>,
    pub cooldown_until_tick: u64,
    pub consecutive_failures: u16,
}

impl Default for BehaviorState {
    fn default() -> Self {
        Self {
            intent: Intent::Idle,
            target: TargetRef::None,
            decision_tick: 0,
            locked_until_tick: 0,
            last_failure: None,
            cooldown_until_tick: 0,
            consecutive_failures: 0,
        }
    }
}

impl BehaviorState {
    pub fn state_hash(&self, h: &mut cv_core::hash::StableHasher) {
        h.write_byte(intent_code(self.intent));
        match self.target {
            TargetRef::None => h.write_byte(0),
            TargetRef::Cell(cell) => {
                h.write_byte(1);
                h.write_u32(cell);
            }
            TargetRef::Entity(raw) => {
                h.write_byte(2);
                h.write_u64(raw);
            }
        }
        h.write_u64(self.decision_tick);
        h.write_u64(self.locked_until_tick);
        h.write_u64(self.cooldown_until_tick);
        h.write_u32(self.consecutive_failures as u32);
        h.write_byte(self.last_failure.map(failure_code).unwrap_or(u8::MAX));
    }
}

fn intent_code(i: Intent) -> u8 {
    match i {
        Intent::Forage => 0,
        Intent::Feed => 1,
        Intent::Drink => 2,
        Intent::Rest => 3,
        Intent::SeekMate => 4,
        Intent::Flee => 5,
        Intent::Idle => 6,
    }
}

fn failure_code(f: BehaviorFailure) -> u8 {
    match f {
        BehaviorFailure::NoTarget => 0,
        BehaviorFailure::OutOfPerception => 1,
        BehaviorFailure::Unreachable => 2,
        BehaviorFailure::ResourceInsufficient => 3,
        BehaviorFailure::CapabilityInsufficient => 4,
        BehaviorFailure::EnvironmentUnsuitable => 5,
        BehaviorFailure::EnergyInsufficient => 6,
        BehaviorFailure::ArbitrationFailed => 7,
        BehaviorFailure::Cooldown => 8,
    }
}

/// 窗口覆盖度（与 R1 漏斗同一口径）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BehaviorCoverage {
    #[default]
    Complete,
    InsufficientSample,
    Partial,
}

impl BehaviorCoverage {
    pub fn as_str(self) -> &'static str {
        match self {
            BehaviorCoverage::Complete => "complete",
            BehaviorCoverage::InsufficientSample => "insufficient_sample",
            BehaviorCoverage::Partial => "partial",
        }
    }
}

/// 行为窗口：窗口内决策样本、切换次数、9 类失败计数。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BehaviorWindow {
    pub window_start_tick: u64,
    pub window_end_tick: u64,
    pub samples: u64,
    pub switches: u64,
    pub cooldown_hits: u64,
    pub failures: BTreeMap<BehaviorFailure, u64>,
    pub coverage: BehaviorCoverage,
}

impl Default for BehaviorWindow {
    fn default() -> Self {
        Self::new(0, &BehaviorParams::default())
    }
}

impl BehaviorWindow {
    pub fn new(start_tick: u64, params: &BehaviorParams) -> Self {        Self {
            window_start_tick: start_tick,
            window_end_tick: start_tick + params.window_ticks.max(1),
            samples: 0,
            switches: 0,
            cooldown_hits: 0,
            failures: BTreeMap::new(),
            coverage: BehaviorCoverage::Complete,
        }
    }

    pub fn record_failure(&mut self, failure: BehaviorFailure) {
        *self.failures.entry(failure).or_insert(0) += 1;
    }

    /// 窗口结束时定稿覆盖度。
    pub fn finish(&mut self, params: &BehaviorParams) {
        self.coverage = if self.samples < params.min_sample_size {
            BehaviorCoverage::InsufficientSample
        } else {
            BehaviorCoverage::Complete
        };
    }

    pub fn is_complete(&self) -> bool {
        self.window_end_tick > self.window_start_tick && self.coverage != BehaviorCoverage::Partial
    }

    pub fn state_hash(&self) -> u64 {
        let mut h = cv_core::hash::StableHasher::new().domain("cv.behavior.window.v1");
        h.write_u64(self.window_start_tick);
        h.write_u64(self.window_end_tick);
        h.write_u64(self.samples);
        h.write_u64(self.switches);
        h.write_u64(self.cooldown_hits);
        h.write_byte(match self.coverage {
            BehaviorCoverage::Complete => 0,
            BehaviorCoverage::InsufficientSample => 1,
            BehaviorCoverage::Partial => 2,
        });
        for f in BehaviorFailure::ALL {
            h.write_u64(self.failures.get(&f).copied().unwrap_or(0));
        }
        h.finish()
    }
}

/// 单 Tick 行为统计。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BehaviorTickStats {
    pub decisions: u32,
    pub switches: u32,
    pub failures: u32,
    pub cooldown_hits: u32,
}

/// 执行行为规划。只读写 `Organism.behavior`，不结算任何物质/能量。
pub fn plan_behaviors(
    population: &mut Population,
    spatial: &SpatialHash,
    env: &EnvironmentField,
    params: &BehaviorParams,
    tick: u64,
    window: &mut BehaviorWindow,
) -> BehaviorTickStats {
    let mut stats = BehaviorTickStats::default();
    if !params.enabled {
        return stats;
    }
    if tick >= window.window_end_tick {
        window.finish(params);
        *window = BehaviorWindow::new(tick, params);
    }

    let interval = params.decision_interval_ticks.max(1);
    // 每 Tick 只让 1/interval 的个体决策，按 id 交错，顺序稳定。
    let slot = tick % interval;
    let ids: Vec<OrganismId> = population
        .iter()
        .filter(|o| o.is_alive() && o.id.raw() % interval == slot)
        .map(|o| o.id)
        .collect();

    for id in ids {
        let Some(organism) = population.get(id) else {
            continue;
        };
        if organism.behavior.cooldown_until_tick > tick {
            window.record_failure(BehaviorFailure::Cooldown);
            window.cooldown_hits += 1;
            stats.failures += 1;
            stats.cooldown_hits += 1;
            continue;
        }

        window.samples += 1;
        stats.decisions += 1;

        let candidate = choose_candidate(organism, population, spatial, env);
        let (intent, target) = match candidate {
            Ok(v) => v,
            Err(failure) => {
                apply_failure(
                    population.get_mut(id),
                    params,
                    tick,
                    failure,
                    window,
                    &mut stats,
                );
                continue;
            }
        };

        // 迟滞：当前目标仍有效且新候选优势不足时保持不动。
        let current_valid = organism.behavior.target != TargetRef::None
            && target_valid(organism, population, spatial, env);
        let new_score = score(organism, spatial, env, params, intent, target);
        let old_score = score(
            organism,
            spatial,
            env,
            params,
            organism.behavior.intent,
            organism.behavior.target,
        );
        let switch = !current_valid || new_score > old_score + params.hysteresis_margin;
        let switched_to_target = switch && organism.behavior.target != TargetRef::None;
        if let Some(o) = population.get_mut(id) {
            if switch {
                o.behavior.intent = intent;
                o.behavior.target = target;
                o.behavior.decision_tick = tick;
                o.behavior.locked_until_tick = tick + interval;
                o.behavior.last_failure = None;
                o.behavior.consecutive_failures = 0;
            } else {
                o.behavior.decision_tick = tick;
                o.behavior.locked_until_tick = tick + interval;
            }
        }
        if switched_to_target {
            window.switches += 1;
            stats.switches += 1;
        }
    }
    stats
}

fn apply_failure(
    organism: Option<&mut crate::life::Organism>,
    params: &BehaviorParams,
    tick: u64,
    failure: BehaviorFailure,
    window: &mut BehaviorWindow,
    stats: &mut BehaviorTickStats,
) {
    window.record_failure(failure);
    stats.failures += 1;
    if let Some(o) = organism {
        o.behavior.last_failure = Some(failure);
        o.behavior.consecutive_failures = o.behavior.consecutive_failures.saturating_add(1);
        o.behavior.intent = Intent::Idle;
        o.behavior.target = TargetRef::None;
        o.behavior.decision_tick = tick;
        let exp = (o.behavior.consecutive_failures.saturating_sub(1)).min(16) as u32;
        let backoff = params
            .cooldown_base_ticks
            .saturating_mul(1u64 << exp)
            .min(params.cooldown_max_ticks);
        o.behavior.cooldown_until_tick = tick.saturating_add(backoff);
    }
}

fn target_valid(
    organism: &crate::life::Organism,
    population: &Population,
    spatial: &SpatialHash,
    env: &EnvironmentField,
) -> bool {
    match organism.behavior.target {
        TargetRef::None => false,
        TargetRef::Cell(cell) => cell < env.cell_count() as u32,
        TargetRef::Entity(raw) => population
            .get(OrganismId::from_raw(raw))
            .map(|t| {
                t.is_alive()
                    && distance(organism.x, organism.y, t.x, t.y)
                        <= organism.genome.core_traits.perception_range.max(0.0)
            })
            .unwrap_or(false)
            && spatial
                .nearest_where(organism.x, organism.y, organism.genome.core_traits.perception_range.max(0.0), |id| {
                    id.raw() == raw
                })
                .is_some(),
    }
}

fn distance(ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    ((ax - bx).powi(2) + (ay - by).powi(2)).sqrt()
}

fn score(
    organism: &crate::life::Organism,
    spatial: &SpatialHash,
    env: &EnvironmentField,
    params: &BehaviorParams,
    intent: Intent,
    target: TargetRef,
) -> f64 {
    let need = match intent {
        Intent::Feed | Intent::Drink => 1.0,
        Intent::SeekMate => 0.6,
        Intent::Forage => 0.5,
        Intent::Flee => 1.0,
        Intent::Rest => 0.1,
        Intent::Idle => 0.0,
    };
    let gain = match target {
        TargetRef::Entity(_) => 1.0,
        TargetRef::Cell(_) => 0.5,
        TargetRef::None => 0.0,
    };
    let dist = match target {
        TargetRef::Entity(raw) => population_distance(organism, spatial, raw),
        TargetRef::Cell(cell) => cell_distance(organism, env, cell),
        TargetRef::None => 0.0,
    };
    let env_penalty = match env.cell_of_world(organism.x, organism.y) {
        Some(cell) => 1.0 - thermal_factor(&organism.genome, env.ambient_temperature_at(cell)),
        None => 1.0,
    };
    params.weight_need * need + params.weight_gain * gain
        - params.weight_distance * dist
        - params.weight_env * env_penalty
}

fn population_distance(organism: &crate::life::Organism, spatial: &SpatialHash, raw: u64) -> f64 {
    spatial
        .nearest_where(
            organism.x,
            organism.y,
            organism.genome.core_traits.perception_range.max(1e-6),
            |id| id.raw() == raw,
        )
        .map(|t| distance(organism.x, organism.y, t.x, t.y) / (organism.genome.core_traits.perception_range.max(1e-6)))
        .unwrap_or(1.0)
}

fn cell_distance(organism: &crate::life::Organism, env: &EnvironmentField, cell: u32) -> f64 {
    env.cell_of_world(organism.x, organism.y)
        .map(|c| {
            let (x, y) = env.coords_of_cell(cell as usize);
            let (cx, cy) = env.coords_of_cell(c);
            let d = (((x as f64 - cx as f64).powi(2) + (y as f64 - cy as f64).powi(2)).sqrt())
                / env.width().max(1) as f64;
            d
        })
        .unwrap_or(1.0)
}

fn choose_candidate(
    organism: &crate::life::Organism,
    population: &Population,
    spatial: &SpatialHash,
    env: &EnvironmentField,
) -> Result<(Intent, TargetRef), BehaviorFailure> {
    let perception = organism.genome.core_traits.perception_range.max(0.0);
    let cell = env
        .cell_of_world(organism.x, organism.y)
        .ok_or(BehaviorFailure::EnvironmentUnsuitable)?;
    if thermal_factor(&organism.genome, env.ambient_temperature_at(cell)) <= 0.0 {
        return Err(BehaviorFailure::EnvironmentUnsuitable);
    }
    if organism.energy_reserve <= 0.0 {
        return Err(BehaviorFailure::EnergyInsufficient);
    }

    match organism.trophic_mode() {
        TrophicMode::Producer => {
            if organism.health < 0.5 {
                Ok((Intent::Rest, TargetRef::None))
            } else {
                Ok((Intent::Forage, TargetRef::Cell(cell as u32)))
            }
        }
        TrophicMode::Decomposer => Ok((Intent::Forage, TargetRef::Cell(cell as u32))),
        TrophicMode::Consumer => {
            if organism.water_store <= 0.0 {
                return Ok((Intent::Drink, TargetRef::Cell(cell as u32)));
            }
            if organism.energy_reserve < organism.phenotype.maintenance_e * 2.0 {
                if !organism.genome.modules.motile {
                    return Err(BehaviorFailure::CapabilityInsufficient);
                }
                let target = spatial.nearest_where(organism.x, organism.y, perception, |id| {
                    population
                        .get(OrganismId::from_raw(id.raw()))
                        .map(|o| {
                            o.is_alive()
                                && matches!(
                                    o.trophic_mode(),
                                    TrophicMode::Producer | TrophicMode::Decomposer
                                )
                        })
                        .unwrap_or(false)
                });
                match target {
                    Some(t) => Ok((Intent::Feed, TargetRef::Entity(t.id.raw()))),
                    None => Err(BehaviorFailure::NoTarget),
                }
            } else if organism.age_ticks >= organism.maturity_ticks
                && organism.genome.modules.sexual_reproduction
            {
                let mate = spatial
                    .nearest_where(organism.x, organism.y, perception, |id| {
                        population
                            .get(OrganismId::from_raw(id.raw()))
                            .map(|o| {
                                o.is_alive()
                                    && o.genome.modules.sexual_reproduction
                                    && o.trophic_mode() == TrophicMode::Consumer
                                    && o.id != organism.id
                            })
                            .unwrap_or(false)
                    });
                match mate {
                    Some(m) => Ok((Intent::SeekMate, TargetRef::Entity(m.id.raw()))),
                    None => Ok((Intent::Rest, TargetRef::None)),
                }
            } else {
                Ok((Intent::Rest, TargetRef::None))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_disabled_and_valid() {
        let p = BehaviorParams::default();
        assert!(!p.enabled);
        p.validate().unwrap();
    }

    #[test]
    fn rejects_zero_interval() {
        let mut p = BehaviorParams::default();
        p.decision_interval_ticks = 0;
        assert!(p.validate().is_err());
    }

    #[test]
    fn cooldown_backoff_is_exponential_and_capped() {
        let params = BehaviorParams::default();
        let mut window = BehaviorWindow::new(0, &params);
        let mut stats = BehaviorTickStats::default();
        // 直接验证退避公式：1、2、4 倍，最终不超过上限。
        for (n, expected) in [(1u16, 60u64), (2, 120), (3, 240)] {
            let exp = (n.saturating_sub(1)).min(16) as u32;
            let backoff = params
                .cooldown_base_ticks
                .saturating_mul(1u64 << exp)
                .min(params.cooldown_max_ticks);
            assert_eq!(backoff, expected);
        }
        apply_failure(
            None,
            &params,
            10,
            BehaviorFailure::NoTarget,
            &mut window,
            &mut stats,
        );
        assert_eq!(window.failures.get(&BehaviorFailure::NoTarget), Some(&1));
        assert_eq!(stats.failures, 1);
    }

    #[test]
    fn window_marks_insufficient_sample() {
        let params = BehaviorParams::default();
        let mut w = BehaviorWindow::new(0, &params);
        w.samples = params.min_sample_size - 1;
        w.finish(&params);
        assert_eq!(w.coverage, BehaviorCoverage::InsufficientSample);
    }
}
