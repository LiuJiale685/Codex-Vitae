//! 世界报告与导出（PRD §9.1、参数手册 §8、评审闭环清单）。
//!
//! 报告原则：
//! - 每个结论都带实际值与判据，禁止“只写通过”。
//! - 未实现的能力显式标注 `not_implemented`，不得省略。
//! - 待校准参数显式标注 `pending_calibration`。
//! - 报告内容完全由世界状态派生，不含随机占位或硬编码数字。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use cv_core::version::GENOME_VERSION;
use cv_core::{CalendarProfile, WorldConfig};

use crate::geo::metrics::{GeoCheck, TerrainMetrics};
use crate::geo::Geography;
use crate::scheduler::RunControl;
use crate::world::World;

/// 运行耗时统计。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimingReport {
    /// 生成耗时（毫秒）。
    pub generation_ms: f64,
    /// 推进耗时（毫秒）。
    pub simulation_ms: f64,
    /// 实际推进的 Tick 数。
    pub ticks_advanced: u64,
    /// 实测 Tick/s（按仿真耗时计算，不含世界生成）。
    pub ticks_per_second: f64,
    /// 单 Tick 平均耗时（微秒）。
    pub microseconds_per_tick: f64,
    /// 测量所用的墙钟来源说明。
    pub timing_source: String,
}

impl TimingReport {
    pub fn from_measurement(
        generation_ms: f64,
        simulation_ms: f64,
        ticks_advanced: u64,
    ) -> Self {
        let tps = if simulation_ms > 0.0 {
            ticks_advanced as f64 / (simulation_ms / 1000.0)
        } else {
            0.0
        };
        let us_per_tick = if ticks_advanced > 0 {
            simulation_ms * 1000.0 / ticks_advanced as f64
        } else {
            0.0
        };
        Self {
            generation_ms,
            simulation_ms,
            ticks_advanced,
            ticks_per_second: tps,
            microseconds_per_tick: us_per_tick,
            timing_source: "std::time::Instant（墙钟，含调度开销）".to_string(),
        }
    }
}

/// 确定性校验结果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeterminismReport {
    /// 初始状态完整哈希。
    pub initial_state_hash: u64,
    /// 最终状态完整哈希。
    pub final_state_hash: u64,
    /// 滚动指纹链。
    pub rollup_chain: u64,
    /// 地理生成指纹。
    pub geography_hash: u64,
    /// 与对照运行的比较结论。`None` 表示本次未做对照。
    pub comparison: Option<DeterminismComparison>,
}

/// 两次运行对比。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeterminismComparison {
    pub baseline_final_hash: u64,
    pub candidate_final_hash: u64,
    pub identical: bool,
    pub baseline_ticks: u64,
    pub candidate_ticks: u64,
    /// 说明本次比较的具体场景（如“中断恢复 vs 连续运行”）。
    pub scenario: String,
}

/// 能力实现状态。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CapabilityStatus {
    pub name: String,
    /// `implemented` / `interface_only` / `not_implemented` / `pending_calibration`。
    pub status: String,
    pub note: String,
}

/// 世界报告。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorldReport {
    pub report_version: u32,
    pub generated_by: String,
    pub sim_version: String,
    pub schema_version: u32,
    pub generation_version: u32,
    pub genome_version: u16,

    pub world_id: String,
    pub seed: u64,
    pub tick: u64,
    pub calendar: CalendarProfile,

    pub grid: GridReport,
    pub units: UnitsReport,
    pub biography_clock: ClockReport,

    pub generation: GenerationReport,
    pub geography: TerrainMetrics,
    pub geography_checks: Vec<GeoCheck>,

    pub spatial_index: SpatialIndexReport,
    pub rng: RngReport,
    pub id_allocator: IdAllocatorReport,
    pub snapshot: Option<SnapshotReport>,

    pub timing: Option<TimingReport>,
    pub determinism: Option<DeterminismReport>,

    /// Stage 1 生态报告（个体、功能群、资源池、账本残差、档案、事件）。
    /// `None` 表示本次运行未播种（Stage 0 语义）。
    pub ecology: Option<EcologyReport>,
    /// Stage 5A：社会生态窗口统计（未启用时为 `None`，不伪造 0）。
    pub social: Option<SocialReport>,

    /// 本阶段能力的真实状态。
    pub capabilities: Vec<CapabilityStatus>,
    /// 已知问题与待决策项。
    pub open_issues: Vec<String>,
}

/// 装配生态报告所需的本次运行实测输入。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EcologyReportInputs {
    pub ticks: u64,
    pub crashed: bool,
    pub initial_population: u32,
    /// 运行过程中观测到的峰值活体数。
    pub peak_population: usize,
    /// 额外压测负载（未压测时为 0）。
    pub load_population: usize,
    pub ticks_per_second: f64,
    pub p50_tick_ms: f64,
    pub p95_tick_ms: f64,
    /// 是否逐 Tick 采样。
    ///
    /// 未开启 `--perf` 时 p50/p95 恒为 0，若不加区分，
    /// PERF-001 会因「0 ≤ 16.7」被误判为通过。这是假通过，必须显式区分。
    pub perf_sampled: bool,
}

impl Default for EcologyReportInputs {
    fn default() -> Self {
        Self {
            ticks: 0,
            crashed: false,
            initial_population: 0,
            peak_population: 0,
            load_population: 0,
            ticks_per_second: 0.0,
            p50_tick_ms: 0.0,
            p95_tick_ms: 0.0,
            perf_sampled: false,
        }
    }
}

/// Stage 1 生态报告。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EcologyReport {
    /// 种群总量与功能群分解。
    pub population: PopulationReport,
    /// 环境资源池现值。
    pub environment_pools: EnvironmentPoolReport,
    /// 账本结算（含四类相对残差）。
    pub ledger: LedgerReport,
    /// 个体档案与谱系。
    pub archive: ArchiveReport,
    /// 事件日志统计。
    pub events: EventReport,
    /// 已实测的 Stage 1 门禁。
    pub gates: Vec<GateReport>,
}

/// 种群统计。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PopulationReport {
    pub alive: usize,
    pub producers: usize,
    pub consumers: usize,
    pub decomposers: usize,
    /// 活体元素总量（C/N/P，干物质口径）。
    pub organism_elements: [f64; 3],
    pub organism_energy_reserve: f64,
    pub organism_structural_energy: f64,
    /// 有性与无性繁殖路径各自的成功次数（按档案出生记录统计）。
    pub sexual_births: u64,
    pub asexual_births: u64,
}

/// 环境资源池。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnvironmentPoolReport {
    pub atmosphere_co2_c: f64,
    pub available_n: f64,
    pub available_p: f64,
    pub detritus_c: f64,
    pub detritus_n: f64,
    pub detritus_p: f64,
    pub detritus_energy: f64,
    /// 静态派生场的指纹（温度/光照/水分/陆地掩膜）。
    pub static_field_hash: String,
    /// 资源池指纹。
    pub pools_hash: String,
}

/// 账本结算报告。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LedgerReport {
    pub energy: ResidualReport,
    pub carbon: ResidualReport,
    pub nitrogen: ResidualReport,
    pub phosphorus: ResidualReport,
    /// 任一资源池跌破 0 的累计次数（LEDGER-006，必须为 0）。
    pub negative_pool_events: u64,
    /// 相对残差超阈值的 Tick 列表（应为空）。
    pub violation_ticks: Vec<u64>,
    pub threshold: f64,
    /// 是否全部达标。
    pub passed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResidualReport {
    pub initial: f64,
    pub current: f64,
    pub dissipation: f64,
    pub external_input: f64,
    pub residual: f64,
    pub relative_residual: f64,
}

impl ResidualReport {
    pub fn from_account(a: &crate::ledger::AccountBalance) -> Self {
        Self {
            initial: a.initial,
            current: a.current,
            dissipation: a.dissipation,
            external_input: a.external_input,
            residual: a.residual,
            relative_residual: a.relative_residual,
        }
    }
}

/// 档案与谱系统计。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArchiveReport {
    pub births: u64,
    pub deaths: u64,
    pub parent_child_edges: u64,
    pub unresolved_parents: u64,
    pub max_generation_observed: u32,
    /// 死亡原因分解，顺序固定为 饥饿 / 寿终 / 质量过低 / 外部。
    pub deaths_by_cause: [u64; 4],
    pub state_hash: String,
}

/// 事件统计。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventReport {
    pub total_recorded: u64,
    pub retained: usize,
    pub max_events: usize,
    pub counts: Vec<EventCountReport>,
    pub sequence_hash: String,
    pub state_hash: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventCountReport {
    pub kind: String,
    pub count: u64,
}

/// 单项门禁的实测结论。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GateReport {
    pub id: String,
    pub name: String,
    pub passed: bool,
    pub observed: String,
    pub threshold: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GridReport {
    pub width: u32,
    pub height: u32,
    pub cells: u32,
    pub bounds_sbl: [f64; 4],
    pub sbl_per_cell: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnitsReport {
    pub length_unit: String,
    pub time_unit: String,
    pub ticks_per_sim_day: u64,
    pub minutes_per_tick: u64,
}

/// 模拟年龄（游戏内时间），不映射地球年代。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClockReport {
    pub elapsed_sim_days: f64,
    pub elapsed_sim_years: Option<f64>,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GenerationReport {
    pub style: String,
    pub seed: u64,
    pub land_ratio_target: f64,
    pub land_ratio_actual: f64,
    pub sea_level: f64,
    pub noise_octaves: u32,
    pub river_threshold: f64,
    pub lake_min_area_cells: u32,
    pub generation_hash: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpatialIndexReport {
    pub bucket_size_sbl: f64,
    pub entries: usize,
    pub buckets: usize,
    pub max_bucket_occupancy: usize,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RngReport {
    pub streams: Vec<RngStreamReport>,
    pub total_draws: u64,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RngStreamReport {
    pub id: String,
    pub draws: u64,
    pub enabled_in_stage0: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IdAllocatorReport {
    pub world_namespace: u16,
    pub branch_namespace: u16,
    pub next_sequence: u32,
    pub allocated_in_branch: u64,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SnapshotReport {
    pub format_version: u32,
    pub schema_version: u32,
    pub payload_bytes: usize,
    pub checksum: String,
    pub path: String,
}

impl WorldReport {
    /// 由世界状态构造报告。
    pub fn from_world(world: &World) -> Self {
        let cfg = world.config();
        let geo = world.geography();
        let metrics = TerrainMetrics::evaluate(geo, &cfg.generation);
        Self::assemble(world, cfg, geo, metrics, None, None, None)
    }

    /// 由世界状态构造报告，并附加耗时/确定性/快照信息。
    pub fn from_world_with(
        world: &World,
        timing: Option<TimingReport>,
        determinism: Option<DeterminismReport>,
        snapshot: Option<SnapshotReport>,
    ) -> Self {
        let cfg = world.config();
        let geo = world.geography();
        let metrics = TerrainMetrics::evaluate(geo, &cfg.generation);
        Self::assemble(world, cfg, geo, metrics, timing, determinism, snapshot)
    }

    fn assemble(
        world: &World,
        cfg: &WorldConfig,
        geo: &Geography,
        metrics: TerrainMetrics,
        timing: Option<TimingReport>,
        determinism: Option<DeterminismReport>,
        snapshot: Option<SnapshotReport>,
    ) -> Self {
        let stats = world.spatial().stats();
        let calendar = CalendarProfile::from_tick(world.tick(), &cfg.time_profile);

        let rng_streams: Vec<RngStreamReport> = world
            .rng()
            .streams()
            .iter()
            .map(|s| RngStreamReport {
                id: s.id().as_str().to_string(),
                draws: s.draws(),
                enabled_in_stage0: matches!(
                    s.id(),
                    cv_core::RngStreamId::WorldGeneration
                        | cv_core::RngStreamId::Environment
                        | cv_core::RngStreamId::Experiment
                ),
            })
            .collect();

        Self {
            report_version: 1,
            generated_by: "cv-headless".to_string(),
            // 版本一律取世界配置：配置来自编译期常量或经过校验的基线，
            // 报告中再写常量会形成第二事实源（ADR-0019）。
            sim_version: cfg.sim_version.clone(),
            schema_version: cfg.schema_version,
            generation_version: cfg.generation.generation_version,
            genome_version: GENOME_VERSION,
            world_id: cfg.world_id.clone(),
            seed: cfg.seed,
            tick: world.tick(),
            calendar: calendar.clone(),
            grid: GridReport {
                width: cfg.map_width,
                height: cfg.map_height,
                cells: cfg.cell_count() as u32,
                bounds_sbl: [
                    cfg.bounds.min_x,
                    cfg.bounds.min_y,
                    cfg.bounds.max_x,
                    cfg.bounds.max_y,
                ],
                sbl_per_cell: cfg.unit_profile.sbl_per_cell,
            },
            units: UnitsReport {
                length_unit: "SBL（标准体长）".to_string(),
                time_unit: "Tick（1 Tick = 1 模拟分钟）".to_string(),
                ticks_per_sim_day: cfg.time_profile.ticks_per_sim_day,
                minutes_per_tick: cfg.time_profile.minutes_per_tick,
            },
            biography_clock: ClockReport {
                elapsed_sim_days: calendar.elapsed_sim_days,
                elapsed_sim_years: calendar.elapsed_sim_years,
                note: calendar.note,
            },
            generation: GenerationReport {
                style: cfg.generation.landmass_style.as_str().to_string(),
                seed: cfg.generation.seed,
                land_ratio_target: cfg.generation.land_ratio,
                land_ratio_actual: metrics.land_ratio,
                sea_level: geo.sea_level,
                noise_octaves: cfg.generation.noise_octaves,
                river_threshold: cfg.generation.river_accumulation_threshold,
                lake_min_area_cells: cfg.generation.lake_min_area_cells,
                generation_hash: format!("{:016x}", geo.generation_hash),
            },
            geography_checks: metrics.checks.clone(),
            geography: metrics,
            spatial_index: SpatialIndexReport {
                bucket_size_sbl: world.spatial().bucket_size(),
                entries: stats.entries,
                buckets: stats.buckets,
                max_bucket_occupancy: stats.max_bucket_occupancy,
                note: "Stage 1 起索引登记全部活体个体与观察探针".to_string(),
            },
            rng: RngReport {
                streams: rng_streams,
                total_draws: world.rng().total_draws(),
                note: "各子流状态独立且随快照持久化；生成期噪声不使用运行态子流".to_string(),
            },
            id_allocator: IdAllocatorReport {
                world_namespace: world.allocator().world_namespace(),
                branch_namespace: world.allocator().branch_namespace(),
                next_sequence: world.allocator().next_sequence(),
                allocated_in_branch: world.allocator().allocated_in_branch(),
                note: "ID = world_namespace(16b) + branch_namespace(16b) + sequence(32b)，永不回收"
                    .to_string(),
            },
            snapshot,
            timing,
            determinism,
            ecology: None,
            social: SocialReport::from_world(world),
            capabilities: capability_status(),
            open_issues: open_issues(),
        }
    }

    /// 附上 Stage 1 生态报告。
    pub fn with_ecology(mut self, ecology: EcologyReport) -> Self {
        self.ecology = Some(ecology);
        self
    }

    pub fn to_json_pretty(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}"))
    }

    pub fn all_geo_checks_passed(&self) -> bool {
        self.geography_checks.iter().all(|c| c.passed)
    }
}

/// Stage 5A 社会生态报告（窗口口径；禁止只给单点数字）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SocialReport {
    pub enabled: bool,
    pub pending_calibration: bool,
    pub unsupported_traits: Vec<String>,
    pub resource_effect: String,
    pub window: SocialWindowReport,
    pub bonds: SocialBondReport,
    pub reproduction_events: SocialReproductionReport,
    pub care: SocialCareReport,
    pub units: SocialUnitReport,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SocialWindowReport {
    pub start_tick: u64,
    pub end_tick: u64,
    pub samples: u64,
    pub individuals_sampled: u64,
    pub live_count: u64,
    pub coverage_state: String,
    pub candidates_evaluated: u64,
    pub count_basis: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SocialBondReport {
    pub active: u64,
    pub by_type: BTreeMap<String, u64>,
    pub by_state: BTreeMap<String, u64>,
    pub formed_in_window: u64,
    pub dissolved_in_window: u64,
    pub ended_by_death_in_window: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SocialReproductionReport {
    pub total: u64,
    pub in_window: u64,
    pub offspring_in_window: u64,
    /// 计数口径：每繁殖批一条（不是子代数、也不是漏斗尝试数）。
    pub count_basis: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SocialCareReport {
    pub active: u64,
    pub started_in_window: u64,
    pub ended_in_window: u64,
    pub energy_transferred_in_window: f64,
    pub energy_dissipated_in_window: f64,
    pub time_ticks_in_window: u64,
    pub food_opportunity_lost_in_window: u64,
    pub risk_ticks: u64,
    pub risk_supported: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SocialUnitReport {
    pub active: u64,
    pub by_type: BTreeMap<String, u64>,
    pub created_in_window: u64,
    pub dissolved_in_window: u64,
    pub memberships_active: u64,
    pub joins_in_window: u64,
    pub leaves_in_window: u64,
    pub aggregations_in_window: u64,
    pub residence_promotions_in_window: u64,
}

impl SocialReport {
    /// 未启用社会生态时返回 `None`（不伪造 0）。
    pub fn from_world(world: &World) -> Option<Self> {
        let social = world.social();
        if !social.params.enabled {
            return None;
        }
        let window = social.last_window.as_ref().unwrap_or(&social.window);
        let mut by_type: BTreeMap<String, u64> = BTreeMap::new();
        let mut by_state: BTreeMap<String, u64> = BTreeMap::new();
        for bond in social.bonds.values() {
            *by_type.entry(bond.bond_type.as_str().to_string()).or_insert(0) += 1;
            *by_state.entry(bond.state.as_str().to_string()).or_insert(0) += 1;
        }
        let mut unit_types: BTreeMap<String, u64> = BTreeMap::new();
        for unit in social.units.values() {
            *unit_types
                .entry(unit.unit_type.as_str().to_string())
                .or_insert(0) += 1;
        }
        Some(Self {
            enabled: true,
            pending_calibration: true,
            unsupported_traits: crate::social::UNSUPPORTED_TRAITS
                .iter()
                .map(|s| s.to_string())
                .collect(),
            resource_effect: "none_except_care".to_string(),
            window: SocialWindowReport {
                start_tick: window.start_tick,
                end_tick: window.end_tick,
                samples: window.samples,
                individuals_sampled: window.individuals_sampled,
                live_count: window.live_count,
                coverage_state: window.coverage.as_str().to_string(),
                candidates_evaluated: window.candidates_evaluated,
                count_basis: "per_window".to_string(),
            },
            bonds: SocialBondReport {
                active: social.active_bond_count(),
                by_type,
                by_state,
                formed_in_window: window.bonds_formed,
                dissolved_in_window: window.bonds_dissolved,
                ended_by_death_in_window: window.bonds_ended_by_death,
            },
            reproduction_events: SocialReproductionReport {
                total: social.repro_events.len() as u64,
                in_window: window.reproduction_events,
                offspring_in_window: window.offspring_recorded,
                count_basis: "per_batch".to_string(),
            },
            care: SocialCareReport {
                active: social.active_care_count(),
                started_in_window: window.care_started,
                ended_in_window: window.care_ended,
                energy_transferred_in_window: window.care_energy_transferred,
                energy_dissipated_in_window: window.care_energy_dissipated,
                time_ticks_in_window: window.care_time_ticks,
                food_opportunity_lost_in_window: window.care_food_opportunity_lost_ticks,
                risk_ticks: 0,
                risk_supported: false,
            },
            units: SocialUnitReport {
                active: social.active_unit_count(),
                by_type: unit_types,
                created_in_window: window.units_created,
                dissolved_in_window: window.units_dissolved,
                memberships_active: social.active_membership_count(),
                joins_in_window: window.memberships_joined,
                leaves_in_window: window.memberships_left,
                aggregations_in_window: window.aggregations_observed,
                residence_promotions_in_window: window.residence_promotions,
            },
        })
    }
}

/// Stage 0 能力状态（禁止把未实现项写成完成）。
fn capability_status() -> Vec<CapabilityStatus> {
    let mut list = Vec::new();
    let items = [
        (
            "world_config",
            "implemented",
            "WorldConfig 含 world_id/seed/版本/尺度/生成配置，支持校验与序列化",
        ),
        (
            "geography_generation",
            "implemented",
            "海陆、高程、山地/平原/盆地、河流骨架、湖泊骨架、地形分类；静态生成，无侵蚀",
        ),
        (
            "rng_substreams",
            "implemented",
            "6 条独立子流（world_generation/environment/life_mutation/reproduction/disaster/experiment），状态可序列化",
        ),
        (
            "organism_id_allocator",
            "implemented",
            "永久唯一 ID、分支命名空间隔离、快照恢复、不回退",
        ),
        (
            "spatial_hash",
            "implemented",
            "注册/更新/移除/批量重建/邻域/半径/kNN，查询顺序固定",
        ),
        (
            "tick_scheduler",
            "implemented",
            "暂停/单步/连续推进；倍率仅作用于运行控制层",
        ),
        (
            "snapshot",
            "implemented",
            "完整配置+运行态+地理+实体持久化，派生缓存重建",
        ),
        (
            "headless_cli",
            "implemented",
            "create/run/info/snapshot/map 子命令，无需 Tauri 或 WebView",
        ),
        (
            "genome_v0_schema",
            "implemented",
            "Genome v0 结构、异速表型映射、有性重组与突变（R0）均已接入；温度性状仍待校准",
        ),
        (
            "plant_growth",
            "implemented",
            "生产者按光/水/养分限制固碳并分配到储备、结构与根区；叶片-根分配随环境调制",
        ),
        (
            "animal_feeding",
            "implemented",
            "消费者按维持代谢定标需求，空间最近邻寻猎，受猎物体重比例上限与可存活质量下限约束",
        ),
        (
            "energy_metabolism",
            "implemented",
            "异速维持代谢、呼吸耗散、储备-生长分配、饥饿掉健康、质量损失判死",
        ),
        (
            "cnp_cycle",
            "implemented",
            "C/N/P 三元素双账本（生物量 + 环境池），每次转移同时记账，相对残差门禁 ≤ 1e-6",
        ),
        (
            "birth_death_reproduction",
            "implemented",
            "无性/有性两条路径、亲代投资、后代继承与变异、容量上限、死因分类、谱系档案",
        ),
        (
            "speciation",
            "not_implemented",
            "P2/P3 范围，本阶段未实现",
        ),
        (
            "social_ecology",
            "implemented",
            "Stage 5A：社会性状、PairBond、ReproductionEvent、照料、共同居住与 SocialUnit；迁徙/纪元属 Stage 5B",
        ),
        (
            "era_evaluation",
            "not_implemented",
            "P2 范围，本阶段未实现",
        ),
        (
            "tauri_ui",
            "not_implemented",
            "Stage 1 不交付 UI；Tauri 桌面端在 Stage 2 接入（ADR-0006）",
        ),
        (
            "thermal_optimum_calibration",
            "pending_calibration",
            "GEN-007/008 与温度单位待基准机校准",
        ),
        (
            "mutation_rate_calibration",
            "pending_calibration",
            "GEN-010/011 待校准",
        ),
        (
            "sim_days_per_year",
            "pending_calibration",
            "CAL-002 模拟年长度待校准，报告中为 null",
        ),
        (
            "performance_budget_5000",
            "implemented",
            "5,000 个体压测已实测（见 reports/stage-1），吞吐与 p95 均达标",
        ),
    ];
    for (name, status, note) in items {
        list.push(CapabilityStatus {
            name: name.to_string(),
            status: status.to_string(),
            note: note.to_string(),
        });
    }
    list
}

fn open_issues() -> Vec<String> {
    vec![
        "CAL-002 模拟年长度未校准：报告与日历中 elapsed_sim_years 为 null，不得据此推导纪元时长。"
            .to_string(),
            "GEN-007/008 温度性状为原型探索值（1.0 / 0.35），已注入基因组并参与突变，但未完成校准，不得当作真实默认值。".to_string(),
        "GEN-010/011 突变率/幅度为原型探索值（0.01 / 0.05），基线中 enabled=true 且已实际生效；未完成校准。".to_string(),
        "K-1/K-2 分解者与消费者的长期存续未解决：有限感知半径 + 无扩散/迁徙机制，属 Stage 2 依赖。".to_string(),
        "K-3/K-5 长跑（20k/100k Tick）在个体聚集时 p95 可能超过 16.7 ms；PERF-001 官方 5,000 个体口径实测达标。".to_string(),
        "ISSUE-008 幼体可存活质量下限口径（成熟个体用成体目标质量、未成熟个体用当前质量）待产品确认。".to_string(),
        "地形算法为 Stage 0 简化版（无侵蚀/板块运动），不得据其结论文本化地质真实性。"
            .to_string(),
        "SpatialHash 桶尺寸固定为 1 环境格；若后续出现体型跨度极大的个体需重新评估。"
            .to_string(),
        "organism_id 采用 64 位紧凑编码（16+16+32）；若单分支超 2^32 个体或世界超 2^16 需升级 schema。"
            .to_string(),
        "Tick/s 指标在本开发机测得，仅代表本机；5,000 个体与 100,000 Tick 门禁需在基准机复核。"
            .to_string(),
    ]
}

/// 运行控制状态报告（UI 层使用，不进模拟结果）。
pub fn run_control_summary(control: &RunControl) -> String {
    if control.paused {
        format!("paused (speed {}x)", control.speed_multiplier)
    } else {
        format!("running (speed {}x)", control.speed_multiplier)
    }
}
