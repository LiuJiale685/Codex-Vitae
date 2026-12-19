//! 世界状态与确定性推进（技术架构 §6.1、§6.3）。
//!
//! 状态分层（PRD §5.2）：
//! - **静态/缓变地理**：`Geography`，初始化生成后不再逐 Tick 改变。
//! - **全局配置**：`WorldConfig`，不在每个格子里复制。
//! - **运行态**：Tick 计数、RNG 子流、ID 分配器、被测实体位置。
//! - **派生缓存**：`SpatialHash`，可由实体列表重建，不进入快照。
//!
//! Stage 0 的“实体”是**显式的空间索引验证探针**，不是模拟生命：
//! 它们不会代谢、不会繁殖、不会被生成，只能通过显式 API 创建。
//! 这样既能真实验证空间索引与快照重建，又不会伪造生态行为。

use std::collections::BTreeMap;

use cv_core::hash::StableHasher;
use cv_core::{
    AllometryCoefficients, ArchetypeMix, GenomeDefaults, GenomeV0, LifeHistoryParams,
    OrganismId, OrganismIdAllocator, RngRegistry, RngStreamId, WorldConfig,
};

use crate::archive::{Archive, DeathCauseCategory, OriginType};
use crate::env::{EnvironmentField, EnvironmentFieldParams, InitialPools};
use crate::event::{EventKind, EventLog, Fact};
use crate::geo::{self, Geography, TerrainType};
use crate::ledger::{ElementTotals, Ledger, LedgerBalance};
use crate::life::{
    consumer, decomposer, mortality, producer, EcologyParams, Organism, Population,
};
use crate::reproduction::{self, BirthRecord, ReproductionParams, ReproductionStats};
use crate::scheduler::{AdvanceOutcome, TickPhase, TickScheduler};
use crate::spatial::{SpatialEntry, SpatialHash};

/// 显式登记的观察探针实体（Stage 0 仅用于空间索引验证）。
#[derive(Debug, Clone, PartialEq)]
pub struct ProbeEntity {
    pub id: OrganismId,
    pub x: f64,
    pub y: f64,
    /// 创建时的世界 Tick，用于验证“身份不随时间漂移”。
    pub spawned_at_tick: u64,
    /// Genome v0 骨架。Stage 0 只保存，不表达、不突变。
    pub genome: GenomeV0,
}

/// 单个 Tick 的推进日志（轻量，用于确定性核验与报告）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TickRecord {
    pub tick: u64,
    /// 该 Tick 结束时计算的滚动指纹。
    pub rollup_hash: u64,
    /// 该 Tick 内发生的实体变更数量（Stage 0 恒为 0，除非显式插入/移除）。
    pub entity_changes: u32,
}

/// 世界。
#[derive(Debug, Clone)]
pub struct World {
    config: WorldConfig,
    geography: Geography,
    rng: RngRegistry,
    allocator: OrganismIdAllocator,
    /// 当前 Tick（已完成推进的 Tick 数）。
    tick: u64,
    /// 探针实体，按 ID 升序保存，保证遍历顺序确定。
    probes: BTreeMap<u64, ProbeEntity>,
    /// 派生缓存，不持久化。
    spatial: SpatialHash,
    scheduler: TickScheduler,
    /// 生态实体（Stage 1 起为真实个体）。
    organisms: Population,
    /// 环境场：静态派生量 + 逐格资源池。
    environment: EnvironmentField,
    /// 物质与能量账本。
    ledger: Ledger,
    /// 生态参数（含化学计量、能量密度、各功能群系数）。
    ecology: EcologyParams,
    /// 异速系数。
    allometry: AllometryCoefficients,
    /// 繁殖参数。
    reproduction: ReproductionParams,
    /// 本 Tick 的繁殖统计（供报告读取）。
    last_reproduction: Option<ReproductionStats>,
    /// 累计出生记录（Stage 1 只保留最近若干，完整档案在 `archive` 中）。
    recent_births: Vec<BirthRecord>,
    /// 个体档案与谱系 DAG。
    archive: Archive,
    /// 事件日志（有界，累计计数单独维护）。
    events: EventLog,
    /// 每个 Tick 结算的账本快照，用于实时监测与验收。
    last_balance: Option<LedgerBalance>,
    /// 最近一次账本相对残差超阈值的 Tick（应为空）。
    ledger_violations: Vec<u64>,
    /// 滚动指纹链：把每个 Tick 的指纹串联，任何一处差异都会导致最终值不同。
    rollup_chain: u64,
    /// 最近若干 Tick 的记录（有界，避免内存增长）。
    recent_ticks: Vec<TickRecord>,
    /// 累计执行 Tick 数（与 tick 相同，单独保存以便快照校验）。
    ticks_executed: u64,
}

/// 创建世界的选项。
#[derive(Debug, Clone)]
pub struct WorldBuildOptions {
    pub config: WorldConfig,
    /// 是否创建探针实体（用于空间索引验证）。
    pub probe_count: u32,
    /// 初始生态个体数量（POP-002）。0 表示不播种，保持 Stage 0 语义。
    pub initial_population: u32,
}

impl WorldBuildOptions {
    pub fn new(config: WorldConfig) -> Self {
        Self {
            config,
            probe_count: 0,
            initial_population: 0,
        }
    }

    /// 设置初始生态个体数量。
    pub fn with_initial_population(mut self, count: u32) -> Self {
        self.initial_population = count;
        self
    }
}

const MAX_RECENT_TICKS: usize = 256;

/// 跨 Tick 保留的出生记录上限。Stage 1 只做有界摘要，完整谱系在 `archive`。
const MAX_RECENT_BIRTHS: usize = 4096;

/// 初始大气碳库（碳质量单位）。全部外部碳输入只有一个来源：大气。
const DEFAULT_ATMOSPHERE_CO2_C: f64 = 1_000_000.0;

/// 滚动指纹链的初始值。
const INITIAL_ROLLUP: u64 = 0x0DE0_5EED_0BAD_F00D;

impl World {
    /// 依据配置生成世界。
    pub fn build(options: WorldBuildOptions) -> Result<Self, String> {
        let config = options.config;
        config.validate()?;

        let generated = geo::generate(
            &config.generation,
            config.map_width,
            config.map_height,
            config.generation.seed,
        );

        let world_namespace = OrganismIdAllocator::world_namespace_from_seed(config.seed);
        let allocator = OrganismIdAllocator::new(world_namespace, 0);
        let rng = RngRegistry::derive_all(config.seed);

        let spatial = SpatialHash::new(
            config.unit_profile.sbl_per_cell,
            config.bounds.width(),
            config.bounds.height(),
        );

        let environment = EnvironmentField::build(
            &generated.geography,
            &EnvironmentFieldParams::default(),
            &InitialPools::default(),
            DEFAULT_ATMOSPHERE_CO2_C,
            config.unit_profile.sbl_per_cell,
        )?;

        let ecology = EcologyParams::default();
        let allometry = AllometryCoefficients::default();
        let ledger = Ledger::new(ElementTotals::new(0.0, 0.0, 0.0), 0.0);

        let mut world = Self {
            config,
            geography: generated.geography,
            rng,
            allocator,
            tick: 0,
            probes: BTreeMap::new(),
            spatial,
            scheduler: TickScheduler::new(),
            organisms: Population::new(),
            environment,
            ledger,
            ecology,
            allometry,
            reproduction: ReproductionParams::default(),
            last_reproduction: None,
            recent_births: Vec::new(),
            archive: Archive::new(),
            events: EventLog::default(),
            last_balance: None,
            ledger_violations: Vec::new(),
            rollup_chain: INITIAL_ROLLUP,
            recent_ticks: Vec::new(),
            ticks_executed: 0,
        };

        if options.probe_count > 0 {
            world.spawn_probes(options.probe_count)?;
        }
        if options.initial_population > 0 {
            world.seed_population(options.initial_population)?;
        }
        world.reset_ledger_baseline();
        Ok(world)
    }

    /// 由快照部件组装世界（不重新生成地理）。
    ///
    /// 用途：保证快照加载不依赖当前生成算法版本，旧档在地形算法升级后仍可读取。
    pub fn from_snapshot_parts(config: WorldConfig, geography: Geography) -> Result<Self, String> {
        config.validate()?;
        if geography.width != config.map_width || geography.height != config.map_height {
            return Err(format!(
                "快照地理尺寸 {}x{} 与配置 {}x{} 不一致",
                geography.width, geography.height, config.map_width, config.map_height
            ));
        }
        let spatial = SpatialHash::new(
            config.unit_profile.sbl_per_cell,
            config.bounds.width(),
            config.bounds.height(),
        );
        let rng = RngRegistry::derive_all(config.seed);
        let world_namespace = OrganismIdAllocator::world_namespace_from_seed(config.seed);
        let environment = EnvironmentField::build(
            &geography,
            &EnvironmentFieldParams::default(),
            &InitialPools::default(),
            DEFAULT_ATMOSPHERE_CO2_C,
            config.unit_profile.sbl_per_cell,
        )?;
        Ok(Self {
            config,
            geography,
            rng,
            allocator: OrganismIdAllocator::new(world_namespace, 0),
            tick: 0,
            probes: BTreeMap::new(),
            spatial,
            scheduler: TickScheduler::new(),
            organisms: Population::new(),
            environment,
            ledger: Ledger::new(ElementTotals::new(0.0, 0.0, 0.0), 0.0),
            ecology: EcologyParams::default(),
            allometry: AllometryCoefficients::default(),
            reproduction: ReproductionParams::default(),
            last_reproduction: None,
            recent_births: Vec::new(),
            archive: Archive::new(),
            events: EventLog::default(),
            last_balance: None,
            ledger_violations: Vec::new(),
            rollup_chain: INITIAL_ROLLUP,
            recent_ticks: Vec::new(),
            ticks_executed: 0,
        })
    }

    pub fn config(&self) -> &WorldConfig {
        &self.config
    }

    pub fn geography(&self) -> &Geography {
        &self.geography
    }

    pub fn rng(&self) -> &RngRegistry {
        &self.rng
    }

    pub fn allocator(&self) -> &OrganismIdAllocator {
        &self.allocator
    }

    pub fn tick(&self) -> u64 {
        self.tick
    }

    pub fn ticks_executed(&self) -> u64 {
        self.ticks_executed
    }

    pub fn probe_count(&self) -> usize {
        self.probes.len()
    }

    pub fn probes(&self) -> impl Iterator<Item = &ProbeEntity> {
        self.probes.values()
    }

    pub fn spatial(&self) -> &SpatialHash {
        &self.spatial
    }

    pub fn scheduler(&self) -> &TickScheduler {
        &self.scheduler
    }

    pub fn scheduler_mut(&mut self) -> &mut TickScheduler {
        &mut self.scheduler
    }

    pub fn rollup_chain(&self) -> u64 {
        self.rollup_chain
    }

    pub fn organisms(&self) -> &Population {
        &self.organisms
    }

    pub fn organisms_mut(&mut self) -> &mut Population {
        &mut self.organisms
    }

    pub fn environment(&self) -> &EnvironmentField {
        &self.environment
    }

    pub fn environment_mut(&mut self) -> &mut EnvironmentField {
        &mut self.environment
    }

    pub fn ledger(&self) -> &Ledger {
        &self.ledger
    }

    pub fn ecology_params(&self) -> &EcologyParams {
        &self.ecology
    }

    pub fn allometry(&self) -> &AllometryCoefficients {
        &self.allometry
    }

    pub fn last_balance(&self) -> Option<&LedgerBalance> {
        self.last_balance.as_ref()
    }

    pub fn reproduction_params(&self) -> &ReproductionParams {
        &self.reproduction
    }

    pub fn last_reproduction(&self) -> Option<&ReproductionStats> {
        self.last_reproduction.as_ref()
    }

    /// 最近出生的后代记录（上限 `MAX_RECENT_BIRTHS`，跨 Tick 保留）。
    pub fn recent_births(&self) -> &[BirthRecord] {
        &self.recent_births
    }

    /// 个体档案与谱系（只读）。
    pub fn archive(&self) -> &Archive {
        &self.archive
    }

    /// 事件日志（只读）。
    pub fn events(&self) -> &EventLog {
        &self.events
    }

    /// 账本相对残差曾超阈值的 Tick 列表（应为空）。
    pub fn ledger_violations(&self) -> &[u64] {
        &self.ledger_violations
    }

    pub fn recent_ticks(&self) -> &[TickRecord] {
        &self.recent_ticks
    }

    /// 查询某环境格的地形。越界返回 `None`。
    pub fn terrain_at_cell(&self, x: u32, y: u32) -> Option<TerrainType> {
        if x >= self.geography.width || y >= self.geography.height {
            return None;
        }
        Some(self.geography.terrain[self.geography.idx(x, y)])
    }

    /// 把世界坐标（SBL）换算为环境格。
    pub fn cell_at_world(&self, x_sbl: f64, y_sbl: f64) -> Option<(u32, u32)> {
        if x_sbl < 0.0 || y_sbl < 0.0 {
            return None;
        }
        let cx = (x_sbl / self.config.unit_profile.sbl_per_cell).floor();
        let cy = (y_sbl / self.config.unit_profile.sbl_per_cell).floor();
        if cx >= self.config.map_width as f64 || cy >= self.config.map_height as f64 {
            return None;
        }
        Some((cx as u32, cy as u32))
    }

    /// 创建探针实体。位置由环境子流的确定性采样决定，
    /// 保证“同种子 → 同探针位置”。
    pub fn spawn_probes(&mut self, count: u32) -> Result<(), String> {
        if count == 0 {
            return Ok(());
        }
        let width_sbl = self.config.bounds.width();
        let height_sbl = self.config.bounds.height();
        for _ in 0..count {
            let id = self.allocator.allocate()?;
            // 探针只落在大陆格上，避免把空间索引验证变成“水下打点”。
            let mut placed = false;
            for _attempt in 0..64 {
                let x = self
                    .rng
                    .stream_mut(RngStreamId::Environment)
                    .range_f64(0.0, width_sbl - 1e-6);
                let y = self
                    .rng
                    .stream_mut(RngStreamId::Environment)
                    .range_f64(0.0, height_sbl - 1e-6);
                let Some((cx, cy)) = self.cell_at_world(x, y) else {
                    continue;
                };
                let terrain = self.geography.terrain[self.geography.idx(cx, cy)];
                if !terrain.is_land() {
                    continue;
                }
                self.spatial.insert(id, x, y)?;
                self.probes.insert(
                    id.raw(),
                    ProbeEntity {
                        id,
                        x,
                        y,
                        spawned_at_tick: self.tick,
                        genome: GenomeV0::default(),
                    },
                );
                placed = true;
                break;
            }
            if !placed {
                // 采样失败不能静默吞掉：说明地形/坐标映射有问题。
                return Err(format!(
                    "探针 {} 无法放置在陆地上，请检查地形生成与坐标映射",
                    id.display()
                ));
            }
        }
        Ok(())
    }

    /// 按 POP-002 配比播种初始种群。
    ///
    /// 位置由环境子流确定性采样，只落在陆地格上；同种子 → 同初始布局。
    pub fn seed_population(&mut self, count: u32) -> Result<(), String> {
        let mix = ArchetypeMix::defaults();
        let allocation = ArchetypeMix::allocate_counts(&mix, count);
        let defaults = GenomeDefaults::default();
        let time = self.config.time_profile.clone();
        let width_sbl = self.config.bounds.width();
        let height_sbl = self.config.bounds.height();

        let mut seq = 0u32;
        for (archetype, n) in allocation {
            for _ in 0..n {
                let genome = archetype.genome(&defaults);
                let phenotype = self.allometry.derive(&genome.core_traits, 1.0);
                let mut placed = false;
                for _attempt in 0..128 {
                    let x = self
                        .rng
                        .stream_mut(RngStreamId::Environment)
                        .range_f64(0.0, width_sbl - 1e-6);
                    let y = self
                        .rng
                        .stream_mut(RngStreamId::Environment)
                        .range_f64(0.0, height_sbl - 1e-6);
                    let Some((cx, cy)) = self.cell_at_world(x, y) else {
                        continue;
                    };
                    if !self.geography.terrain[self.geography.idx(cx, cy)].is_land() {
                        continue;
                    }
                    let reserve = self.ecology.reserve.starting_fraction_of_maintenance
                        * phenotype.maintenance_e;
                    let id = self.allocator.allocate()?;
                    let organism = Organism::new(
                        id,
                        id,
                        self.tick,
                        x,
                        y,
                        phenotype.body_mass,
                        genome,
                        phenotype,
                        LifeHistoryParams::default(),
                        &time,
                        &self.ecology.stoichiometry,
                        reserve,
                        1.0,
                    );
                    self.spatial.insert(id, x, y)?;
                    self.archive
                        .record_founder(id, self.tick, x, y, OriginType::Founder)
                        .map_err(|e| format!("初始个体档案写入失败: {e}"))?;
                    self.organisms.insert(organism);
                    seq += 1;
                    placed = true;
                    break;
                }
                if !placed {
                    return Err(format!(
                        "初始个体 #{} ({}) 无法放置在陆地上，请检查地形与坐标映射",
                        seq,
                        archetype.id()
                    ));
                }
            }
        }
        Ok(())
    }

    /// 以当前环境 + 种群状态重置账本基线。
    ///
    /// 必须在播种与快照加载之后调用，否则「初始库存」会与真实起点不一致。
    pub fn reset_ledger_baseline(&mut self) {
        let elements = self.total_elements();
        let energy = self.total_energy();
        self.ledger = Ledger::new(elements, energy);
        self.last_balance = None;
        self.ledger_violations.clear();
    }

    /// 当前世界的 C/N/P 总量（所有库存 + 大气 + 可利用池 + 碎屑池）。
    pub fn total_elements(&self) -> ElementTotals {
        let pop = self.organisms.element_totals();
        ElementTotals::new(
            self.environment.atmosphere_co2_c()
                + pop.c
                + self.environment.total_detritus_c(),
            self.environment.total_available_n() + pop.n + self.environment.total_detritus_n(),
            self.environment.total_available_p() + pop.p + self.environment.total_detritus_p(),
        )
    }

    /// 当前世界的能量总量（结构能 + 储备 + 碎屑能量）。
    pub fn total_energy(&self) -> f64 {
        self.organisms
            .structural_energy_total(&self.ecology.energy_density)
            + self.organisms.energy_reserve_total()
            + self.environment.total_detritus_energy()
    }

    /// 推进 1 Tick。阶段顺序冻结（参数手册 `tick_phase_order`）：
    /// 1. `TickBegin`：世界时间 +1；
    /// 2. `Environment`：推进个体年龄（Stage 1 环境为静态派生量）；
    /// 3. `Life`：生产者 → 消费者 → 分解者 → 死亡；
    /// 4. `Ecology`：结算物质/能量账本并检查负池；
    /// 5. `TickEnd`：计算并串联滚动指纹。
    ///
    /// 负资源池或账本无法结算会直接 `panic`：这是硬性不变量，
    /// 不允许静默降级（LEDGER-006）。
    pub fn tick_once(&mut self) -> AdvanceOutcome {
        // 不把 `self` 借给调度器闭包：调度器只维护计数器，
        // 阶段体需要 `&mut self` 全量访问。这里手动镜像其计数语义。
        let start = self.scheduler.advanced_total();
        let mut phase_log: Vec<TickPhase> = Vec::with_capacity(TickPhase::ALL.len());

        phase_log.push(TickPhase::TickBegin);
        self.tick += 1;
        self.ticks_executed += 1;

        phase_log.push(TickPhase::Environment);
        let mut changes = self.advance_age();

        phase_log.push(TickPhase::Life);
        changes += self.run_life();

        phase_log.push(TickPhase::Ecology);
        if let Err(e) = self.settle_ecology() {
            panic!("生态阶段不变量被破坏: {e}");
        }

        phase_log.push(TickPhase::TickEnd);
        let rollup_hash = tick_fingerprint(
            self.tick,
            &self.rng,
            &self.allocator,
            &self.spatial,
            &self.probes,
            &self.organisms,
        );
        self.rollup_chain = chain(self.rollup_chain, rollup_hash, self.tick);
        if self.recent_ticks.len() >= MAX_RECENT_TICKS {
            self.recent_ticks.remove(0);
        }
        self.recent_ticks.push(TickRecord {
            tick: self.tick,
            rollup_hash,
            entity_changes: changes,
        });

        self.scheduler.restore_counter(self.tick);
        debug_assert_eq!(phase_log.len(), TickPhase::ALL.len());
        AdvanceOutcome {
            start_tick: start,
            end_tick: start + 1,
            advanced: 1,
            skipped_due_to_pause: false,
        }
    }

    /// 环境阶段：推进个体年龄。
    fn advance_age(&mut self) -> u32 {
        let mut aged = 0u32;
        for o in self.organisms.iter_mut() {
            if o.is_alive() {
                o.age_ticks += 1;
                aged += 1;
            }
        }
        aged
    }

    /// 生命阶段：生产者 → 消费者 → 分解者 → 死亡。
    fn run_life(&mut self) -> u32 {
        let mut changes = 0u32;
        changes += producer::process_producers(
            &mut self.organisms,
            &mut self.environment,
            &mut self.ledger,
            &self.ecology,
            &self.allometry,
        )
        .processed as u32;
        changes += consumer::process_consumers(
            &mut self.organisms,
            &mut self.spatial,
            &mut self.environment,
            &mut self.ledger,
            &self.ecology,
            &self.allometry,
        )
        .processed as u32;
        changes += decomposer::process_decomposers(
            &mut self.organisms,
            &mut self.environment,
            &mut self.ledger,
            &self.ecology,
            &self.allometry,
        )
        .processed as u32;

        // 繁殖：在死亡阶段之前，让新个体本 Tick 尚不参与摄食/繁殖判定。
        let time = self.config.time_profile.clone();
        let (repro_stats, births) = reproduction::process_reproduction(
            &mut self.organisms,
            &mut self.spatial,
            &mut self.allocator,
            self.rng.stream_mut(RngStreamId::Reproduction),
            &self.environment,
            &mut self.ledger,
            &self.reproduction,
            &self.ecology,
            &self.allometry,
            &time,
            self.tick,
        );
        changes += repro_stats.offspring_count as u32;
        // 档案事务：出生记录与亲子边成对写入，失败直接中止（不静默丢档）。
        for b in &births {
            let parents: Vec<OrganismId> = match b.parent_b {
                Some(pb) => vec![b.parent_a, pb],
                None => vec![b.parent_a],
            };
            self.archive
                .record_birth(b.child_id, b.tick, b.x, b.y, &parents, None)
                .unwrap_or_else(|e| panic!("出生档案写入失败: {e}"));
            let cell = self.cell_at_world(b.x, b.y);
            let mut refs = vec![b.child_id];
            refs.extend(parents.iter().copied());
            self.events.push(
                b.tick,
                EventKind::Birth,
                cell,
                refs,
                vec![
                    Fact::entity("child", b.child_id),
                    Fact::category(
                        "mode",
                        match b.mode {
                            reproduction::ReproductionMode::Asexual => "asexual",
                            reproduction::ReproductionMode::Sexual => "sexual",
                        },
                    ),
                    Fact::count("parent_count", parents.len() as u64),
                ],
                // 关联因素：本 Tick 的繁殖漏斗计数，属同期统计，不构成因果。
                vec![Fact::count("offspring_this_tick", repro_stats.offspring_count)],
                Vec::new(),
            );
        }
        if self.recent_births.len() + births.len() > MAX_RECENT_BIRTHS {
            let overflow = self.recent_births.len() + births.len() - MAX_RECENT_BIRTHS;
            let drop_n = overflow.min(self.recent_births.len());
            self.recent_births.drain(0..drop_n);
        }
        self.recent_births.extend(births);
        self.last_reproduction = Some(repro_stats);

        let (mortality_stats, events) = mortality::process_mortality(
            &mut self.organisms,
            &mut self.environment,
            &mut self.ledger,
            &self.ecology,
            self.tick,
        );
        for e in &events {
            let cause = match e.cause {
                mortality::DeathCause::Starvation => DeathCauseCategory::Starvation,
                mortality::DeathCause::OldAge => DeathCauseCategory::OldAge,
                mortality::DeathCause::MassLoss => DeathCauseCategory::MassLoss,
            };
            self.archive
                .record_death_idempotent(e.organism_id, e.tick, e.x, e.y, cause)
                .unwrap_or_else(|err| panic!("死亡档案写入失败: {err}"));
            let cell = self.cell_at_world(e.x, e.y);
            self.events.push(
                e.tick,
                EventKind::Death,
                cell,
                vec![e.organism_id],
                vec![
                    Fact::entity("organism", e.organism_id),
                    Fact::category("cause", cause.as_str()),
                ],
                // 关联因素：本 Tick 死亡总数，同期统计而非因果。
                vec![Fact::count("deaths_this_tick", mortality_stats.died as u64)],
                Vec::new(),
            );
            // 死亡个体必须立刻移出空间索引，否则索引会持续保留尸体，
            // 后续邻域查询（配偶搜索、捕食）会命中死个体。
            self.spatial.remove(e.organism_id);
        }
        changes += mortality_stats.died as u32;
        changes
    }

    /// 生态阶段：结算物质/能量账本并检查负池。
    fn settle_ecology(&mut self) -> Result<(), String> {
        let elements = self.total_elements();
        self.ledger.elements.update_current(elements);
        self.ledger.energy.update_current(self.total_energy());
        self.ledger.negative_pool_events = self.environment.negative_pool_count() as u64;

        let balance = self.ledger.settle(1e-12);
        if balance.negative_pool_events > 0 {
            // 先留档再中止：即使进程随后 panic，事件日志也能说明发生过什么。
            self.events.push(
                self.tick,
                EventKind::NegativePool,
                None,
                Vec::new(),
                vec![Fact::count(
                    "negative_pool_events",
                    balance.negative_pool_events,
                )],
                Vec::new(),
                Vec::new(),
            );
            return Err(format!(
                "Tick {} 出现 {} 次负资源池（LEDGER-006）",
                self.tick, balance.negative_pool_events
            ));
        }
        if !balance.passes(1e-6) {
            self.ledger_violations.push(self.tick);
            self.events.push(
                self.tick,
                EventKind::LedgerViolation,
                None,
                Vec::new(),
                balance
                    .relative_residuals()
                    .iter()
                    .filter(|(_, r)| *r > 1e-6)
                    .map(|(name, r)| Fact::mass(*name, *r))
                    .collect(),
                Vec::new(),
                Vec::new(),
            );
        }
        self.last_balance = Some(balance);
        Ok(())
    }

    /// 连续推进 `ticks` 个 Tick。暂停时不推进。
    pub fn advance(&mut self, ticks: u64) -> AdvanceOutcome {
        if self.scheduler.is_paused() {
            // 把真实请求量传给调度器，才能正确报告“因暂停被跳过”。
            return self.scheduler.advance(ticks, |_| {});
        }
        if ticks == 0 {
            return self.scheduler.advance(0, |_| {});
        }
        let start = self.tick;
        let mut last = start;
        for _ in 0..ticks {
            self.tick_once();
            last += 1;
        }
        AdvanceOutcome {
            start_tick: start,
            end_tick: last,
            advanced: ticks,
            skipped_due_to_pause: false,
        }
    }

    /// 完整状态哈希（昂贵，用于验收与报告）。
    ///
    /// 覆盖：配置标识、Tick、RNG 状态、ID 分配器、地理指纹、全部探针位置、
    /// 空间索引条目、滚动链。任何影响后续结果的状态都必须在这里体现。
    pub fn full_state_hash(&self) -> u64 {
        let mut h = StableHasher::new().domain("cv.world.state.v1");
        h.write_str(&self.config.world_id);
        h.write_u64(self.config.seed);
        h.write_str(&self.config.sim_version);
        h.write_u32(self.config.schema_version);
        h.write_u64(self.tick);
        h.write_u64(self.ticks_executed);
        h.write_u64(self.rollup_chain);
        h.write_u64(self.geography.generation_hash);

        for stream in self.rng.streams() {
            h.write_str(stream.id().as_str());
            h.write_u64(stream.draws());
            // 通过序列化状态字段参与哈希：draws + 派生标识已能反映推进状态，
            // 这里额外写入状态指纹由 registries 自身保证（快照对比会精确比状态）。
            h.write_u64(stream_state_fingerprint(stream));
        }

        h.write_u32(self.allocator.world_namespace() as u32);
        h.write_u32(self.allocator.branch_namespace() as u32);
        h.write_u32(self.allocator.next_sequence());
        h.write_u64(self.allocator.allocated_in_branch());

        for probe in self.probes.values() {
            h.write_u64(probe.id.raw());
            h.write_f64(probe.x);
            h.write_f64(probe.y);
        }

        for entry in self.spatial.all_entries() {
            h.write_u64(entry.id.raw());
            h.write_f64(entry.x);
            h.write_f64(entry.y);
        }

        h.write_u64(self.organisms.state_hash());
        h.write_u64(self.environment.static_field_hash());
        h.write_u64(self.environment.pools_hash());
        let totals = self.total_elements();
        h.write_f64(totals.c);
        h.write_f64(totals.n);
        h.write_f64(totals.p);
        h.write_f64(self.total_energy());
        h.write_u64(self.archive.state_hash());
        h.write_u64(self.events.state_hash());

        h.finish()
    }

    /// 地图数据哈希（只覆盖静态地理），用于验证“同种子同地图”。
    pub fn geography_hash(&self) -> u64 {
        self.geography.generation_hash
    }

    /// 重建派生缓存。快照加载后必须调用。
    pub fn rebuild_caches(&mut self) -> Result<(), String> {
        let mut entries: Vec<SpatialEntry> = self
            .probes
            .values()
            .map(|p| SpatialEntry {
                id: p.id,
                x: p.x,
                y: p.y,
            })
            .collect();
        entries.extend(self.organisms.iter().filter(|o| o.is_alive()).map(|o| SpatialEntry {
            id: o.id,
            x: o.x,
            y: o.y,
        }));
        self.spatial.rebuild(entries)?;
        Ok(())
    }

    /// 恢复用：直接设置内部状态（仅快照模块调用）。
    pub(crate) fn restore_parts(
        &mut self,
        tick: u64,
        ticks_executed: u64,
        rollup_chain: u64,
        rng: RngRegistry,
        allocator: OrganismIdAllocator,
        probes: BTreeMap<u64, ProbeEntity>,
    ) {
        self.tick = tick;
        self.ticks_executed = ticks_executed;
        self.rollup_chain = rollup_chain;
        self.rng = rng;
        self.allocator = allocator;
        self.probes = probes;
        self.scheduler.restore_counter(tick);
        self.recent_ticks.clear();
    }

    pub(crate) fn probes_map(&self) -> &BTreeMap<u64, ProbeEntity> {
        &self.probes
    }

    /// 覆盖 Stage 1 生态运行态（仅快照恢复使用）。
    ///
    /// 必须在 `restore_parts` 之后调用：`restore_parts` 会清空 `recent_ticks`，
    /// 而这个函数只负责环境、账本、种群、档案与事件。
    pub(crate) fn restore_stage1(
        &mut self,
        state: crate::snapshot::Stage1State,
    ) -> Result<(), String> {
        self.environment = state.environment;
        self.ecology = state.ecology;
        self.allometry = state.allometry;
        self.reproduction = state.reproduction;
        self.ledger = state.ledger;
        self.organisms = state.organisms;
        self.archive = state.archive;
        self.events = state.events;
        self.events.rebuild_indexes();
        self.recent_births = state.recent_births;
        self.ledger_violations = state.ledger_violations;
        self.last_reproduction = None;
        self.last_balance = None;

        // 环境场必须与世界尺寸一致，否则后续逐格查询会越界。
        if self.environment.width() != self.config.map_width
            || self.environment.height() != self.config.map_height
        {
            return Err(format!(
                "快照环境场尺寸 {}x{} 与配置 {}x{} 不一致",
                self.environment.width(),
                self.environment.height(),
                self.config.map_width,
                self.config.map_height
            ));
        }
        Ok(())
    }
}

/// 单个 Tick 的轻量指纹：只覆盖会影响后续结果的最小状态集。
///
/// 注意：这里**不做**全网格遍历，否则 100,000 Tick 会变成 O(Tick × Cell)。
/// 地理指纹已在初始状态哈希中体现，且地理在 Stage 0 不随时间变化。
fn tick_fingerprint(
    tick: u64,
    rng: &RngRegistry,
    allocator: &OrganismIdAllocator,
    spatial: &SpatialHash,
    probes: &BTreeMap<u64, ProbeEntity>,
    organisms: &Population,
) -> u64 {
    let mut h = StableHasher::new().domain("cv.tick.v1");
    h.write_u64(tick);
    for stream in rng.streams() {
        h.write_u64(stream.draws());
    }
    h.write_u32(allocator.next_sequence());
    h.write_u64(spatial.len() as u64);
    let mut acc = 0u64;
    for probe in probes.values() {
        acc = acc
            .wrapping_mul(0x100_0000_01B3)
            .wrapping_add(probe.id.raw())
            .wrapping_add(probe.x.to_bits())
            .wrapping_add(probe.y.to_bits().rotate_left(17));
    }
    h.write_u64(acc);
    h.write_u64(organisms.state_hash());
    h.finish()
}

#[inline]
fn chain(prev: u64, next: u64, tick: u64) -> u64 {
    let mut h = StableHasher::new().domain("cv.chain.v1");
    h.write_u64(prev);
    h.write_u64(next);
    h.write_u64(tick);
    h.finish()
}

/// RNG 子流状态指纹。用于状态哈希，不读取私有字段。
fn stream_state_fingerprint(stream: &cv_core::RngStream) -> u64 {
    // 通过 JSON 序列化实际状态字段，保证哈希随真实状态变化。
    // 该操作只在报告/验收时调用，不在每 Tick 路径上。
    let json = serde_json::to_string(stream).unwrap_or_default();
    cv_core::hash::hash_bytes(json.as_bytes())
}
