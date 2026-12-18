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
    GenomeV0, OrganismId, OrganismIdAllocator, RngRegistry, RngStreamId, WorldConfig,
};

use crate::geo::{self, Geography, TerrainType};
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
}

impl WorldBuildOptions {
    pub fn new(config: WorldConfig) -> Self {
        Self {
            config,
            probe_count: 0,
        }
    }
}

const MAX_RECENT_TICKS: usize = 256;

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

        let mut world = Self {
            config,
            geography: generated.geography,
            rng,
            allocator,
            tick: 0,
            probes: BTreeMap::new(),
            spatial,
            scheduler: TickScheduler::new(),
            rollup_chain: INITIAL_ROLLUP,
            recent_ticks: Vec::new(),
            ticks_executed: 0,
        };

        if options.probe_count > 0 {
            world.spawn_probes(options.probe_count)?;
        }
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
        Ok(Self {
            config,
            geography,
            rng,
            allocator: OrganismIdAllocator::new(world_namespace, 0),
            tick: 0,
            probes: BTreeMap::new(),
            spatial,
            scheduler: TickScheduler::new(),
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

    /// 推进 1 Tick。
    ///
    /// Stage 0 的 Tick 只做三件事，且顺序冻结：
    /// 1. `TickBegin`：世界时间 +1；
    /// 2. 各系统阶段：本阶段全部为显式空实现（不伪造生态）；
    /// 3. `TickEnd`：计算并串联滚动指纹。
    pub fn tick_once(&mut self) -> AdvanceOutcome {
        let world = self;
        let mut phase_log: Vec<TickPhase> = Vec::with_capacity(TickPhase::ALL.len());
        let outcome = {
            let scheduler = &mut world.scheduler;
            let tick = &mut world.tick;
            let executed = &mut world.ticks_executed;
            let rollup = &mut world.rollup_chain;
            let recent = &mut world.recent_ticks;
            let rng = &world.rng;
            let allocator = &world.allocator;
            let spatial = &world.spatial;
            let probes = &world.probes;
            scheduler.step_once(|_start| {
                phase_log.clear();
                // TickBegin
                phase_log.push(TickPhase::TickBegin);
                *tick += 1;
                *executed += 1;
                // Environment / Life / Ecology：Stage 0 无机制，显式跳过。
                phase_log.push(TickPhase::Environment);
                phase_log.push(TickPhase::Life);
                phase_log.push(TickPhase::Ecology);
                // TickEnd
                phase_log.push(TickPhase::TickEnd);

                let rollup_hash = tick_fingerprint(*tick, rng, allocator, spatial, probes);
                *rollup = chain(*rollup, rollup_hash, *tick);

                if recent.len() >= MAX_RECENT_TICKS {
                    recent.remove(0);
                }
                recent.push(TickRecord {
                    tick: *tick,
                    rollup_hash,
                    entity_changes: 0,
                });
            })
        };
        debug_assert_eq!(phase_log.len(), TickPhase::ALL.len());
        outcome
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

        h.finish()
    }

    /// 地图数据哈希（只覆盖静态地理），用于验证“同种子同地图”。
    pub fn geography_hash(&self) -> u64 {
        self.geography.generation_hash
    }

    /// 重建派生缓存。快照加载后必须调用。
    pub fn rebuild_caches(&mut self) -> Result<(), String> {
        let entries: Vec<SpatialEntry> = self
            .probes
            .values()
            .map(|p| SpatialEntry {
                id: p.id,
                x: p.x,
                y: p.y,
            })
            .collect();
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
