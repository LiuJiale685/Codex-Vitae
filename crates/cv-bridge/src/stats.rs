//! 生态统计与运行时指标 DTO。
//!
//! 指标分两类，绝不混用（PRD §8.7、UI-003）：
//! - **模拟吞吐**：目标倍率 `target_speed` 与引擎实测 `actual_ticks_per_sec`。
//! - **渲染帧率**：`render_fps` 由前端测量后回读，只在 UI 侧展示。
//!
//! 统计只做只读聚合，不参与模拟；出生/死亡率由 runtime 依据统计采样历史计算。

use cv_core::TrophicMode;
use cv_world::world::World;
use serde::{Deserialize, Serialize};

/// 运行时实测指标（由引擎线程采集，桥接层只负责放进 DTO）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RuntimeMetrics {
    /// 目标倍率（1/5/10/50/100），仅作显示。
    pub target_speed: f64,
    /// 引擎实测 Tick/s（滑动窗口）。
    pub actual_ticks_per_sec: f64,
    pub tick_p50_ms: f64,
    pub tick_p95_ms: f64,
    /// 前端测量并回读的渲染帧率；引擎线程不测量它。
    pub render_fps: f64,
}

impl Default for RuntimeMetrics {
    fn default() -> Self {
        Self {
            target_speed: 1.0,
            actual_ticks_per_sec: 0.0,
            tick_p50_ms: 0.0,
            tick_p95_ms: 0.0,
            render_fps: 0.0,
        }
    }
}

/// 平均性状摘要（P1 门禁「平均性状」的最小实现）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MeanTraits {
    pub body_scale: f64,
    pub maintenance_rate: f64,
    pub activity_power: f64,
    pub perception_range: f64,
    pub reproductive_investment: f64,
    /// GEN-007 待校准：`None` 表示该世界没有设定适宜温度中心。
    pub thermal_optimum: Option<f64>,
}

/// 资源总量（趋势由 runtime 的历史采样提供）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ResourceTotals {
    pub atmosphere_c: f64,
    pub available_n: f64,
    pub available_p: f64,
    pub detritus_c: f64,
    pub detritus_energy: f64,
    pub living_c: f64,
    pub living_energy: f64,
}

/// 账本相对残差（四类分开，不合并成单一分数）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LedgerSummary {
    pub energy_residual: f64,
    pub carbon_residual: f64,
    pub nitrogen_residual: f64,
    pub phosphorus_residual: f64,
    pub negative_pool_events: u64,
    /// 是否已有结算（tick 0 尚无残差）。
    pub measured: bool,
}

/// 身份扩展摘要。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentitySummary {
    pub identity_schema_version: u32,
    pub renamed: usize,
    pub watched: usize,
    pub favorites: usize,
}

/// 档案摘要。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveSummary {
    pub births: usize,
    pub deaths: usize,
    pub edges: usize,
    pub max_generation: u32,
    pub unresolved_parents: u64,
}

/// 事件摘要（累计计数不受 4096 环形缓冲截断影响）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventSummary {
    pub total_recorded: u64,
    pub buffer_capacity: usize,
    pub buffered: usize,
    pub by_kind: Vec<(String, u64)>,
}

/// 生态统计面板数据。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EcologyStats {
    pub tick: u64,
    pub population_total: u32,
    pub producers: u32,
    pub consumers: u32,
    pub decomposers: u32,
    pub births_total: u64,
    pub deaths_total: u64,
    pub mean_traits: MeanTraits,
    pub resources: ResourceTotals,
    pub ledger: LedgerSummary,
    pub archive: ArchiveSummary,
    pub identity: IdentitySummary,
    pub events: EventSummary,
    /// 通过 runtime 采样历史算出的出生/死亡率（个体 / 千 Tick）；无历史时为 0。
    pub birth_rate_per_ktick: f64,
    pub death_rate_per_ktick: f64,
    /// 趋势序列（tick, population, atmosphere_c, available_n, available_p）。
    pub trends: Vec<TrendPoint>,
}

/// 单个统计采样点。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TrendPoint {
    pub tick: u64,
    pub population: u32,
    pub atmosphere_c: f64,
    pub available_n: f64,
    pub available_p: f64,
    /// 累计出生数（用于按采样窗口换算出生率）。
    pub births_total: u64,
    /// 累计死亡数。
    pub deaths_total: u64,
}

/// 直接从世界聚合统计（趋势与速率由调用方补齐）。
pub fn collect_stats(world: &World) -> EcologyStats {
    let pop = world.organisms();
    let (producers, consumers, decomposers) = pop.counts_by_trophic_mode();
    let alive: Vec<&cv_world::life::Organism> = pop.iter().collect();
    let n = alive.len().max(1) as f64;
    let mut mean = MeanTraits {
        body_scale: 0.0,
        maintenance_rate: 0.0,
        activity_power: 0.0,
        perception_range: 0.0,
        reproductive_investment: 0.0,
        thermal_optimum: None,
    };
    let mut thermal_sum = 0.0;
    let mut thermal_count = 0usize;
    for o in &alive {
        let t = &o.genome.core_traits;
        mean.body_scale += t.body_scale;
        mean.maintenance_rate += t.maintenance_rate;
        mean.activity_power += t.activity_power;
        mean.perception_range += t.perception_range;
        mean.reproductive_investment += t.reproductive_investment;
        if let Some(opt) = t.thermal_optimum {
            thermal_sum += opt;
            thermal_count += 1;
        }
    }
    mean.body_scale /= n;
    mean.maintenance_rate /= n;
    mean.activity_power /= n;
    mean.perception_range /= n;
    mean.reproductive_investment /= n;
    mean.thermal_optimum = if thermal_count > 0 {
        Some(thermal_sum / thermal_count as f64)
    } else {
        None
    };

    let env = world.environment();
    let resources = ResourceTotals {
        atmosphere_c: env.atmosphere_co2_c(),
        available_n: env.total_available_n(),
        available_p: env.total_available_p(),
        detritus_c: env.total_detritus_c(),
        detritus_energy: env.total_detritus_energy(),
        living_c: pop.element_totals().c,
        living_energy: pop.energy_reserve_total() + pop.structural_energy_total(&world.ecology_params().energy_density),
    };

    let ledger = match world.last_balance() {
        Some(b) => {
            let r = b.relative_residuals();
            LedgerSummary {
                energy_residual: r[0].1,
                carbon_residual: r[1].1,
                nitrogen_residual: r[2].1,
                phosphorus_residual: r[3].1,
                negative_pool_events: b.negative_pool_events,
                measured: true,
            }
        }
        None => LedgerSummary {
            energy_residual: 0.0,
            carbon_residual: 0.0,
            nitrogen_residual: 0.0,
            phosphorus_residual: 0.0,
            negative_pool_events: 0,
            measured: false,
        },
    };

    let archive = ArchiveSummary {
        births: world.archive().birth_count(),
        deaths: world.archive().death_count(),
        edges: world.archive().edge_count(),
        max_generation: world.archive().max_generation(),
        unresolved_parents: world.archive().unresolved_parents(),
    };

    let identity = IdentitySummary {
        identity_schema_version: cv_world::identity::IDENTITY_SCHEMA_VERSION,
        renamed: world.identity().renamed_count(),
        watched: world.identity().watched_count(),
        favorites: world.identity().favorite_count(),
    };

    let events = EventSummary {
        total_recorded: world.events().total_recorded(),
        buffer_capacity: cv_world::event::DEFAULT_MAX_EVENTS,
        buffered: world.events().records().len(),
        by_kind: world
            .events()
            .counts()
            .iter()
            .map(|(k, v)| (k.clone(), *v))
            .collect(),
    };

    EcologyStats {
        tick: world.tick(),
        population_total: (producers + consumers + decomposers) as u32,
        producers: producers as u32,
        consumers: consumers as u32,
        decomposers: decomposers as u32,
        births_total: archive.births as u64,
        deaths_total: archive.deaths as u64,
        mean_traits: mean,
        resources,
        ledger,
        archive,
        identity,
        events,
        birth_rate_per_ktick: 0.0,
        death_rate_per_ktick: 0.0,
        trends: Vec::new(),
    }
}

/// 某个功能群的当前数量（图层 5 与统计面板共用同一口径）。
pub fn count_of(world: &World, mode: TrophicMode) -> usize {
    match mode {
        TrophicMode::Producer => world.organisms().counts_by_trophic_mode().0,
        TrophicMode::Consumer => world.organisms().counts_by_trophic_mode().1,
        TrophicMode::Decomposer => world.organisms().counts_by_trophic_mode().2,
    }
}
