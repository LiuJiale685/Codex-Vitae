//! 世界快照与恢复（技术架构 §9、参数手册 SNAP-001/002）。
//!
//! 格式：
//!
//! ```text
//! magic       8 bytes   "CVITSNAP"
//! format_ver  u32
//! schema_ver  u32
//! sim_ver     str
//! payload_len u32
//! checksum    u64       FNV-1a(payload)
//! payload     ...       BinaryWriter 段
//! ```
//!
//! 设计要点：
//! - 派生缓存（`SpatialHash`、指标、里程表）不写入，加载后重建。
//! - RNG 全部子流状态写入（JSON 序列化后的状态字段），恢复后可严格续跑。
//! - ID 分配器状态写入，恢复后不会重发 ID。
//! - 地理数据写入完整数组，保证不依赖“重新生成”即可复现（生成算法升级也能读旧档）。

use std::path::Path;

use cv_core::binary::{BinaryError, BinaryReader, BinaryWriter};
use cv_core::hash::StableHasher;
use cv_core::{
    AllometryCoefficients, GenomeModules, GenomeV0, InitialWorldParams, MutationProfile, OrganismId,
    OrganismIdAllocator, RngRegistry, SimulationProfile, TimeProfile, UnitProfile, WorldBounds,
    WorldConfig, WorldGenerationConfig, WorldGenerationStyle, SCHEMA_VERSION, SIM_VERSION,
};

use crate::geo::{FlowDir, Geography, LakeRecord, TerrainType, WatershedRecord};
use crate::world::{ProbeEntity, World};

pub const SNAPSHOT_MAGIC: &[u8; 8] = b"CVITSNAP";
/// 快照格式版本。
///
/// v1 → v2：补齐 Stage 1 的运行态（环境场、账本、参数、活体种群、档案、事件日志）。
/// 旧 v1 档不含生态状态，加载会得到空种群，因此**拒绝**而不是静默降级。
///
/// v2 → v3：新增 `identity` 段（展示名历史 / 关注 / 收藏，ADR-0023）。
/// v2 档仍可读取：`identity` 段缺失时用空注册表 + 自动名派生补齐，
/// 不重建 ID、不改写既有档案。
///
/// v3 → v4：Stage 3 新增动态环境/天气/水量账本/行为/漏斗/发育模式/灾害/播报
/// （ADR-0025~0030）。v2/v3 档走注册迁移：缺失字段按 `serde(default)` 补默认值，
/// 环境湿度由静态水分表派生，水量账本以「初值 = 当前」起步，因此迁移后残差从 0 开始。
/// 迁移只补字段与版本，不重编号 ID、不改写亲子边与历史事件。
///
/// v4 → v5：Stage 4 新增独立 `possession` 段（只读附身注册表 + 决策证据缓冲，
/// ADR-0031/0032）。模拟语义未变，因此 `SIM_VERSION` / `SCHEMA_VERSION` 不递增；
/// v2/v3/v4 档缺失该段时恢复为空注册表。
///
/// v5 → v6：Stage 5A 新增独立 `social` 段（社会关系事实表 + 窗口 + ID 分配器，
/// ADR-0033/0034）。模拟语义变更，`SIM_VERSION` / `SCHEMA_VERSION` 同步递增；
/// v2–v5 档缺失该段时恢复为**空社会注册表**（`enabled=false`），不补造任何关系。
pub const SNAPSHOT_FORMAT_VERSION: u32 = 6;

/// 仍然可读的最低容器版本（v1 缺少生态状态，明确拒绝）。
pub const SNAPSHOT_MIN_READABLE_VERSION: u32 = 2;

/// 允许走迁移的旧容器版本（v2 / v3 / v4 / v5）。列表之外的旧档一律拒绝。
pub const SNAPSHOT_MIGRATABLE_VERSIONS: [u32; 4] = [2, 3, 4, 5];

/// 快照元信息（不写回世界，用于报告与校验）。
#[derive(Debug, Clone, PartialEq)]
pub struct SnapshotMeta {
    pub format_version: u32,
    /// 由旧容器迁移而来时的原格式版本；当前格式为 `None`。
    pub migrated_from: Option<u32>,
    pub schema_version: u32,
    pub sim_version: String,
    pub world_id: String,
    pub tick: u64,
    pub seed: u64,
    pub payload_bytes: usize,
    pub checksum: u64,
}

/// 序列化整个世界到字节。
pub fn snapshot_to_bytes(world: &World) -> Vec<u8> {
    let cfg = world.config();
    let geo = world.geography();

    let mut w = BinaryWriter::with_capacity(64 * 1024);

    // --- WorldConfig ---
    write_config(&mut w, cfg);

    // --- 运行态 ---
    w.u64(world.tick());
    w.u64(world.ticks_executed());
    w.u64(world.rollup_chain());

    // RNG：全部子流以 JSON 状态写入（字段级精确恢复）。
    let rng_json = serde_json::to_string(world.rng()).unwrap_or_else(|_| "{}".to_string());
    w.str(&rng_json);

    // ID 分配器。
    let alloc_json = serde_json::to_string(world.allocator()).unwrap_or_else(|_| "{}".to_string());
    w.str(&alloc_json);

    // --- 地理 ---
    write_geography(&mut w, geo);

    // --- 探针实体 ---
    let probes = world.probes_map();
    w.u32(probes.len() as u32);
    for probe in probes.values() {
        w.u64(probe.id.raw());
        w.f64(probe.x);
        w.f64(probe.y);
        w.u64(probe.spawned_at_tick);
        write_genome(&mut w, &probe.genome);
    }

    // --- Stage 1 生态运行态（v2 新增）---
    write_stage1_state(&mut w, world);

    // --- Stage 2 身份扩展（v3 新增）---
    write_identity_state(&mut w, world);

    // --- Stage 4 只读附身（v5 新增）---
    write_possession_state(&mut w, world);

    // --- Stage 5A 社会生态（v6 新增）---
    write_social_state(&mut w, world);

    let payload = w.into_vec();

    let mut checksum_hasher = StableHasher::new().domain("cv.snapshot.checksum");
    checksum_hasher.write_bytes(&payload);
    let checksum = checksum_hasher.finish();

    let mut out = BinaryWriter::with_capacity(payload.len() + 64);
    out.raw_bytes(SNAPSHOT_MAGIC);
    out.u32(SNAPSHOT_FORMAT_VERSION);
    out.u32(cfg.schema_version);
    out.str(&cfg.sim_version);
    out.u32(payload.len() as u32);
    out.u64(checksum);
    out.raw_bytes(&payload);
    out.into_vec()
}

/// 从字节恢复世界。派生缓存会自动重建。
pub fn snapshot_from_bytes(bytes: &[u8]) -> Result<(World, SnapshotMeta), String> {
    let mut r = BinaryReader::new(bytes);

    let magic = r.raw_bytes(SNAPSHOT_MAGIC.len()).map_err(stringify_err)?;
    if magic != &SNAPSHOT_MAGIC[..] {
        return Err("不是 Codex Vitae 快照文件（magic 不匹配）".to_string());
    }

    let format_version = r.u32().map_err(stringify_err)?;
    if format_version < SNAPSHOT_MIN_READABLE_VERSION || format_version > SNAPSHOT_FORMAT_VERSION
    {
        return Err(format!(
            "不支持的快照格式版本 {format_version}，本构建支持 \
             {SNAPSHOT_MIN_READABLE_VERSION}..={SNAPSHOT_FORMAT_VERSION}"
        ));
    }

    let schema_version = r.u32().map_err(stringify_err)?;
    let sim_version = r.str().map_err(stringify_err)?;
    let payload_len = r.u32().map_err(stringify_err)? as usize;
    let expected_checksum = r.u64().map_err(stringify_err)?;
    let payload = r.raw_bytes(payload_len).map_err(stringify_err)?;

    // 当前格式必须与编译期版本严格一致；旧格式只允许注册过的迁移路径。
    let is_current_format = format_version == SNAPSHOT_FORMAT_VERSION;
    if is_current_format {
        if schema_version != SCHEMA_VERSION {
            return Err(format!(
                "快照 schema_version = {schema_version}，当前构建为 {SCHEMA_VERSION}；\
                 当前格式快照不做隐式降级，请使用对应版本的构建或从旧档迁移"
            ));
        }
        if sim_version != SIM_VERSION {
            return Err(format!(
                "快照 sim_version = `{sim_version}`，当前构建为 `{SIM_VERSION}`；\
                 模拟语义不一致的当前格式快照不得加载"
            ));
        }
    } else if !SNAPSHOT_MIGRATABLE_VERSIONS.contains(&format_version) {
        return Err(format!(
            "快照格式 {format_version} 没有注册迁移路径；可迁移版本为 \
             {SNAPSHOT_MIGRATABLE_VERSIONS:?}"
        ));
    }

    if payload.len() != payload_len {
        return Err(format!(
            "快照 payload 长度不符：声明 {payload_len}，实际 {}",
            payload.len()
        ));
    }

    let mut checksum_hasher = StableHasher::new().domain("cv.snapshot.checksum");
    checksum_hasher.write_bytes(payload);
    let actual_checksum = checksum_hasher.finish();
    if actual_checksum != expected_checksum {
        return Err(format!(
            "快照校验和不匹配：期望 {expected_checksum:016x}，实际 {actual_checksum:016x}"
        ));
    }

    let mut p = BinaryReader::new(payload);
    let config = read_config(&mut p)?;

    if config.schema_version != schema_version {
        return Err(format!(
            "schema_version 不一致：快照 {schema_version} vs 配置 {}",
            config.schema_version
        ));
    }
    if is_current_format && config.sim_version != sim_version {
        return Err(format!(
            "sim_version 不一致：快照头 `{sim_version}` vs 配置 `{}`",
            config.sim_version
        ));
    }

    let tick = p.u64().map_err(stringify_err)?;
    let ticks_executed = p.u64().map_err(stringify_err)?;
    let rollup_chain = p.u64().map_err(stringify_err)?;

    let rng_json = p.str().map_err(stringify_err)?;
    let rng: RngRegistry = serde_json::from_str(&rng_json)
        .map_err(|e| format!("RNG 状态解析失败: {e}"))?;

    let alloc_json = p.str().map_err(stringify_err)?;
    let allocator: OrganismIdAllocator = serde_json::from_str(&alloc_json)
        .map_err(|e| format!("ID 分配器状态解析失败: {e}"))?;

    let geography = read_geography(&mut p)?;

    let probe_count = p.u32().map_err(stringify_err)? as usize;
    let mut probes = std::collections::BTreeMap::new();
    for _ in 0..probe_count {
        let raw = p.u64().map_err(stringify_err)?;
        let id = OrganismId::from_raw(raw);
        let x = p.f64().map_err(stringify_err)?;
        let y = p.f64().map_err(stringify_err)?;
        let spawned_at_tick = p.u64().map_err(stringify_err)?;
        let genome = read_genome(&mut p, format_version)?;
        probes.insert(
            id.raw(),
            ProbeEntity {
                id,
                x,
                y,
                spawned_at_tick,
                genome,
            },
        );
    }

    let stage1 = read_stage1_state(&mut p)?;

    // v3 新增：身份扩展段。v2 档没有该段，按空注册表恢复（自动名可派生）。
    let identity = if format_version >= 3 {
        Some(read_identity_state(&mut p)?)
    } else {
        None
    };

    // v5 新增：只读附身段。v2/v3/v4 档没有该段，按空注册表恢复。
    let possession = if format_version >= 5 {
        Some(read_possession_state(&mut p)?)
    } else {
        None
    };

    // v6 新增：社会生态段。v2–v5 档没有该段，按空注册表恢复。
    let social = if format_version >= 6 {
        Some(read_social_state(&mut p)?)
    } else {
        None
    };

    if p.remaining() != 0 {
        return Err(format!("快照 payload 末尾有 {} 字节未消费", p.remaining()));
    }

    // 先构建一个空世界骨架，再覆盖状态。这里复用生成器会重新生成地理，
    // 因此改为直接组装，避免“生成算法变更导致旧档不可读”。
    let mut world = World::from_snapshot_parts(config, geography)?;
    world.restore_parts(tick, ticks_executed, rollup_chain, rng, allocator, probes);
    world.restore_stage1(stage1)?;
    if let Some(identity) = identity {
        world.restore_identity(identity)?;
    }
    if let Some(possession) = possession {
        world.restore_possession(possession)?;
    }
    if let Some(social) = social {
        world.restore_social(social)?;
    } else {
        world.restore_social(crate::social::SocialState::default())?;
    }
    // Stage 5A 新增 `Social` 子流：旧档注册表只有 6 条，按缺失项补派生。
    world.repair_rng_streams();
    world.rebuild_caches()?;
    // 旧档迁移完成后，世界以当前版本运行：再次保存时写出当前 header，
    // 否则会出现「v4 容器 + 旧 sim_version」这种自相矛盾的存档。
    if !is_current_format {
        world.adopt_current_versions();
    }
    let meta = SnapshotMeta {
        format_version,
        migrated_from: if is_current_format {
            None
        } else {
            Some(format_version)
        },
        schema_version,
        sim_version,
        world_id: world.config().world_id.clone(),
        tick: world.tick(),
        seed: world.config().seed,
        payload_bytes: payload.len(),
        checksum: actual_checksum,
    };

    Ok((world, meta))
}

/// 写入文件。
///
/// 原子写入：先写临时文件并 `sync_all`，再 rename 覆盖目标。
/// 直接 `fs::write` 会先截断目标文件，写入中途失败会同时破坏最后一个有效快照。
pub fn save_snapshot<P: AsRef<Path>>(world: &World, path: P) -> Result<SnapshotMeta, String> {
    let bytes = snapshot_to_bytes(world);
    let path = path.as_ref();
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("snapshot");
    let tmp = path.with_file_name(format!("{file_name}.tmp"));
    {
        use std::io::Write;
        let mut file = std::fs::File::create(&tmp)
            .map_err(|e| format!("创建快照临时文件失败 {}: {e}", tmp.display()))?;
        if let Err(e) = file.write_all(&bytes).and_then(|_| file.sync_all()) {
            drop(file);
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("写入快照失败 {}: {e}", tmp.display()));
        }
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("替换快照失败 {}: {e}", path.display()));
    }
    let mut r = BinaryReader::new(&bytes);
    let _ = r.raw_bytes(SNAPSHOT_MAGIC.len()).map_err(stringify_err)?;
    let format_version = r.u32().map_err(stringify_err)?;
    let schema_version = r.u32().map_err(stringify_err)?;
    let sim_version = r.str().map_err(stringify_err)?;
    let payload_len = r.u32().map_err(stringify_err)? as usize;
    let checksum = r.u64().map_err(stringify_err)?;
    Ok(SnapshotMeta {
        format_version,
        migrated_from: None,
        schema_version,
        sim_version,
        world_id: world.config().world_id.clone(),
        tick: world.tick(),
        seed: world.config().seed,
        payload_bytes: payload_len,
        checksum,
    })
}

/// 读取文件。
pub fn load_snapshot<P: AsRef<Path>>(path: P) -> Result<(World, SnapshotMeta), String> {
    let bytes = std::fs::read(path.as_ref())
        .map_err(|e| format!("读取快照失败 {}: {e}", path.as_ref().display()))?;
    snapshot_from_bytes(&bytes)
}

/// 校准日历视图（供报告使用；派生值不持久化）。
pub fn calendar_of(world: &World) -> cv_core::CalendarProfile {
    cv_core::CalendarProfile::from_tick(world.tick(), &world.config().time_profile)
}

fn stringify_err(e: BinaryError) -> String {
    e.to_string()
}

// ----- WorldConfig -----

fn write_config(w: &mut BinaryWriter, cfg: &WorldConfig) {
    w.str(&cfg.world_id);
    w.u64(cfg.seed);
    w.str(&cfg.sim_version);
    w.u32(cfg.schema_version);
    w.u32(cfg.map_width);
    w.u32(cfg.map_height);
    w.f64(cfg.bounds.min_x);
    w.f64(cfg.bounds.min_y);
    w.f64(cfg.bounds.max_x);
    w.f64(cfg.bounds.max_y);

    // UnitProfile
    w.u32(cfg.unit_profile.scale_version);
    w.f64(cfg.unit_profile.sbl_per_cell);
    w.f64(cfg.unit_profile.cells_per_sbl);

    // TimeProfile
    w.u32(cfg.time_profile.scale_version);
    w.u64(cfg.time_profile.minutes_per_tick);
    w.u64(cfg.time_profile.ticks_per_sim_day);
    w.u32(cfg.time_profile.sim_days_per_year.unwrap_or(0));
    w.bool(cfg.time_profile.sim_days_per_year.is_some());

    // InitialWorldParams
    w.f64(cfg.initial_world_params.gravity);
    w.f64(cfg.initial_world_params.rotation_period_hours);
    w.bool(cfg.initial_world_params.orbital_period_days.is_some());
    w.f64(cfg.initial_world_params.orbital_period_days.unwrap_or(0.0));
    w.f64(cfg.initial_world_params.axial_tilt_degrees);
    w.f64(cfg.initial_world_params.atmosphere_pressure_baseline);
    w.f64(cfg.initial_world_params.atmospheric_co2_c);

    // SimulationProfile
    w.bool(cfg.simulation_profile.dynamic_environment);
    w.bool(cfg.simulation_profile.ecology_enabled);
    w.bool(cfg.simulation_profile.social_ecology_enabled);
    w.bool(cfg.simulation_profile.era_evaluation_enabled);

    // WorldGenerationConfig
    w.u64(cfg.generation.seed);
    w.f64(cfg.generation.land_ratio);
    w.f64(cfg.generation.relief_scale);
    w.str(cfg.generation.landmass_style.as_str());
    w.u32(cfg.generation.generation_version);
    w.f64(cfg.generation.river_accumulation_threshold);
    w.u32(cfg.generation.lake_min_area_cells);
    w.u32(cfg.generation.noise_octaves);
}

fn read_config(r: &mut BinaryReader<'_>) -> Result<WorldConfig, String> {
    let world_id = r.str().map_err(stringify_err)?;
    let seed = r.u64().map_err(stringify_err)?;
    let sim_version = r.str().map_err(stringify_err)?;
    let schema_version = r.u32().map_err(stringify_err)?;
    let map_width = r.u32().map_err(stringify_err)?;
    let map_height = r.u32().map_err(stringify_err)?;
    let bounds = WorldBounds {
        min_x: r.f64().map_err(stringify_err)?,
        min_y: r.f64().map_err(stringify_err)?,
        max_x: r.f64().map_err(stringify_err)?,
        max_y: r.f64().map_err(stringify_err)?,
    };

    let unit_profile = UnitProfile {
        scale_version: r.u32().map_err(stringify_err)?,
        sbl_per_cell: r.f64().map_err(stringify_err)?,
        cells_per_sbl: r.f64().map_err(stringify_err)?,
    };

    let scale_version = r.u32().map_err(stringify_err)?;
    let minutes_per_tick = r.u64().map_err(stringify_err)?;
    let ticks_per_sim_day = r.u64().map_err(stringify_err)?;
    let days_value = r.u32().map_err(stringify_err)?;
    let has_days = r.bool().map_err(stringify_err)?;
    let time_profile = TimeProfile {
        scale_version,
        minutes_per_tick,
        ticks_per_sim_day,
        sim_days_per_year: if has_days { Some(days_value) } else { None },
    };

    let gravity = r.f64().map_err(stringify_err)?;
    let rotation_period_hours = r.f64().map_err(stringify_err)?;
    let has_orbital = r.bool().map_err(stringify_err)?;
    let orbital_value = r.f64().map_err(stringify_err)?;
    let axial_tilt_degrees = r.f64().map_err(stringify_err)?;
    let atmosphere_pressure_baseline = r.f64().map_err(stringify_err)?;
    let atmospheric_co2_c = r.f64().map_err(stringify_err)?;
    let initial_world_params = InitialWorldParams {
        gravity,
        rotation_period_hours,
        orbital_period_days: if has_orbital { Some(orbital_value) } else { None },
        axial_tilt_degrees,
        atmosphere_pressure_baseline,
        atmospheric_co2_c,
    };

    let simulation_profile = SimulationProfile {
        dynamic_environment: r.bool().map_err(stringify_err)?,
        ecology_enabled: r.bool().map_err(stringify_err)?,
        social_ecology_enabled: r.bool().map_err(stringify_err)?,
        era_evaluation_enabled: r.bool().map_err(stringify_err)?,
    };

    let gen_seed = r.u64().map_err(stringify_err)?;
    let land_ratio = r.f64().map_err(stringify_err)?;
    let relief_scale = r.f64().map_err(stringify_err)?;
    let style_str = r.str().map_err(stringify_err)?;
    let landmass_style = match style_str.as_str() {
        "continental" => WorldGenerationStyle::Continental,
        "archipelago" => WorldGenerationStyle::Archipelago,
        "highland" => WorldGenerationStyle::Highland,
        other => return Err(format!("未知的 landmass_style: {other}")),
    };
    let generation_version = r.u32().map_err(stringify_err)?;
    let river_accumulation_threshold = r.f64().map_err(stringify_err)?;
    let lake_min_area_cells = r.u32().map_err(stringify_err)?;
    let noise_octaves = r.u32().map_err(stringify_err)?;

    let generation = WorldGenerationConfig {
        seed: gen_seed,
        land_ratio,
        relief_scale,
        landmass_style,
        generation_version,
        river_accumulation_threshold,
        lake_min_area_cells,
        noise_octaves,
    };

    Ok(WorldConfig {
        world_id,
        seed,
        sim_version,
        schema_version,
        map_width,
        map_height,
        bounds,
        unit_profile,
        time_profile,
        initial_world_params,
        simulation_profile,
        generation,
    })
}

// ----- Geography -----

fn write_geography(w: &mut BinaryWriter, geo: &Geography) {
    w.u32(geo.width);
    w.u32(geo.height);
    w.f64(geo.sea_level);
    w.u64(geo.generation_hash);

    w.u32(geo.elevation.len() as u32);
    w.f64_slice(&geo.elevation);
    w.f64_slice(&geo.slope);
    w.f64_slice(&geo.aspect);
    w.f64_slice(&geo.filled_elevation);
    w.f64_slice(&geo.flow_accumulation);

    for land in &geo.land_mask {
        w.u8(u8::from(*land));
    }
    for t in &geo.terrain {
        w.u8(t.code());
    }
    for d in &geo.flow_dir {
        w.u8(d.code());
    }
    for id in &geo.basin_id {
        w.u32(*id);
    }
    for id in &geo.lake_id {
        w.u32(*id);
    }
    for r in &geo.is_river {
        w.u8(u8::from(*r));
    }

    w.u32(geo.lakes.len() as u32);
    for lake in &geo.lakes {
        w.u32(lake.lake_id);
        w.f64(lake.surface_elevation);
        w.u32(lake.cell_count);
        w.f64(lake.depth_max);
        w.u32(lake.centroid_cell);
        w.u32(lake.outlet_cell);
        w.u8(u8::from(lake.in_closed_depression));
    }

    w.u32(geo.watersheds.len() as u32);
    for ws in &geo.watersheds {
        w.u32(ws.watershed_id);
        w.u32(ws.cell_count);
        w.u32(ws.outlet_cell);
        w.str(ws.outlet_kind);
        w.f64(ws.max_accumulation);
    }
}

fn read_geography(r: &mut BinaryReader<'_>) -> Result<Geography, String> {
    let width = r.u32().map_err(stringify_err)?;
    let height = r.u32().map_err(stringify_err)?;
    let sea_level = r.f64().map_err(stringify_err)?;
    let generation_hash = r.u64().map_err(stringify_err)?;

    let cell_count = r.u32().map_err(stringify_err)? as usize;
    if cell_count != width as usize * height as usize {
        return Err(format!(
            "地理数组长度 {cell_count} 与网格 {}x{} 不匹配",
            width, height
        ));
    }

    let elevation = r.f64_vec(cell_count).map_err(stringify_err)?;
    let slope = r.f64_vec(cell_count).map_err(stringify_err)?;
    let aspect = r.f64_vec(cell_count).map_err(stringify_err)?;
    let filled_elevation = r.f64_vec(cell_count).map_err(stringify_err)?;
    let flow_accumulation = r.f64_vec(cell_count).map_err(stringify_err)?;

    let mut land_mask = Vec::with_capacity(cell_count);
    for _ in 0..cell_count {
        land_mask.push(r.u8().map_err(stringify_err)? != 0);
    }
    let mut terrain = Vec::with_capacity(cell_count);
    for _ in 0..cell_count {
        let code = r.u8().map_err(stringify_err)?;
        terrain.push(TerrainType::from_code(code).ok_or_else(|| format!("未知地形码 {code}"))?);
    }
    let mut flow_dir = Vec::with_capacity(cell_count);
    for _ in 0..cell_count {
        let code = r.u8().map_err(stringify_err)?;
        flow_dir.push(FlowDir::from_code(code).ok_or_else(|| format!("未知流向码 {code}"))?);
    }
    let basin_id = r.u32_vec(cell_count).map_err(stringify_err)?;
    let lake_id = r.u32_vec(cell_count).map_err(stringify_err)?;
    let mut is_river = Vec::with_capacity(cell_count);
    for _ in 0..cell_count {
        is_river.push(r.u8().map_err(stringify_err)? != 0);
    }

    let lake_count = r.u32().map_err(stringify_err)? as usize;
    let mut lakes = Vec::with_capacity(lake_count);
    for _ in 0..lake_count {
        lakes.push(LakeRecord {
            lake_id: r.u32().map_err(stringify_err)?,
            surface_elevation: r.f64().map_err(stringify_err)?,
            cell_count: r.u32().map_err(stringify_err)?,
            depth_max: r.f64().map_err(stringify_err)?,
            centroid_cell: r.u32().map_err(stringify_err)?,
            outlet_cell: r.u32().map_err(stringify_err)?,
            in_closed_depression: r.u8().map_err(stringify_err)? != 0,
        });
    }

    let ws_count = r.u32().map_err(stringify_err)? as usize;
    let mut watersheds = Vec::with_capacity(ws_count);
    for _ in 0..ws_count {
        let watershed_id = r.u32().map_err(stringify_err)?;
        let cell_count = r.u32().map_err(stringify_err)?;
        let outlet_cell = r.u32().map_err(stringify_err)?;
        let kind_str = r.str().map_err(stringify_err)?;
        let outlet_kind: &'static str = match kind_str.as_str() {
            "ocean" => "ocean",
            "border" => "border",
            "endorheic" => "endorheic",
            "unresolved" => "unresolved",
            other => return Err(format!("未知流域出口类型 {other}")),
        };
        watersheds.push(WatershedRecord {
            watershed_id,
            cell_count,
            outlet_cell,
            outlet_kind,
            max_accumulation: r.f64().map_err(stringify_err)?,
        });
    }

    Ok(Geography {
        width,
        height,
        elevation,
        sea_level,
        land_mask,
        terrain,
        slope,
        aspect,
        filled_elevation,
        flow_dir,
        flow_accumulation,
        basin_id,
        lake_id,
        is_river,
        lakes,
        watersheds,
        generation_hash,
    })
}

// ----- Stage 1 生态状态 -----

/// Stage 1 运行态的可序列化快照单元。
///
/// 用 JSON 承载是刻意选择：这些结构含 `Vec<f64>`、`BTreeMap` 与嵌套枚举，
/// 手写二进制需要维护十几份对称的读写函数，容易漏字段。`serde_json` 对
/// `f64` 使用 ryu 最短往返表示，`f64 -> str -> f64` 位精确，满足
/// 「恢复后逐位一致」的要求（由 `resume_matches_uninterrupted` 测试守护）。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct Stage1State {
    pub(crate) environment: crate::env::EnvironmentField,
    pub(crate) environment_params: crate::env::EnvironmentFieldParams,
    pub(crate) ecology: crate::life::EcologyParams,
    pub(crate) allometry: AllometryCoefficients,
    pub(crate) reproduction: crate::reproduction::ReproductionParams,
    /// 生活史参数（影响后代成熟期，必须随快照持久化）。
    #[serde(default)]
    pub(crate) life_history: cv_core::LifeHistoryParams,
    /// 账本门禁策略（阈值/epsilon 会影响恢复后的门禁结论）。
    #[serde(default)]
    pub(crate) ledger_policy: crate::ledger::LedgerPolicy,
    /// 活体容量上限。`0` 表示不限制（兼容旧快照）。
    #[serde(default)]
    pub(crate) max_population: u32,
    pub(crate) safety_net: crate::env::SafetyNetParams,
    /// 动态环境参数（Stage 3，diel/season/weather/water）；旧档缺失时回落默认值。
    #[serde(default)]
    pub(crate) dynamics: crate::env::DynamicsParams,
    /// 天气场（区域级）。
    #[serde(default)]
    pub(crate) weather: crate::weather::WeatherField,
    /// 水量状态（区域水汽 + 通量累计）。
    #[serde(default)]
    pub(crate) water: crate::water::WaterState,
    /// 效用行为参数（Stage 3）。
    #[serde(default)]
    pub(crate) behavior: crate::behavior::BehaviorParams,
    /// 当前行为窗口与最近完成窗口。
    #[serde(default)]
    pub(crate) behavior_window: crate::behavior::BehaviorWindow,
    #[serde(default)]
    pub(crate) last_behavior_window: Option<crate::behavior::BehaviorWindow>,
    /// 发育模式与育幼池（Stage 3）。
    #[serde(default)]
    pub(crate) dev_mode: crate::reproduction::DevModeParams,
    #[serde(default)]
    pub(crate) broods: crate::reproduction::BroodPools,
    #[serde(default)]
    pub(crate) funnel_window: crate::reproduction::FunnelWindow,
    #[serde(default)]
    pub(crate) last_funnel_window: Option<crate::reproduction::FunnelWindow>,
    #[serde(default)]
    pub(crate) funnel_min_sample_size: u64,
    #[serde(default)]
    pub(crate) funnel_window_ticks: u64,
    /// 灾害与播报（Stage 3）。
    #[serde(default)]
    pub(crate) disaster: crate::disaster::DisasterState,
    #[serde(default)]
    pub(crate) disaster_params: crate::disaster::DisasterParams,
    #[serde(default)]
    pub(crate) broadcasts: crate::event::BroadcastLog,
    pub(crate) ledger: crate::ledger::Ledger,
    pub(crate) organisms: crate::life::Population,
    pub(crate) archive: crate::archive::Archive,
    pub(crate) events: crate::event::EventLog,
    pub(crate) recent_births: Vec<crate::reproduction::BirthRecord>,
    pub(crate) ledger_violations: Vec<u64>,
}

fn write_stage1_state(w: &mut BinaryWriter, world: &World) {
    let state = Stage1State {
        environment: world.environment().clone(),
        environment_params: world.environment_params().clone(),
        ecology: world.ecology_params().clone(),
        allometry: world.allometry().clone(),
        reproduction: world.reproduction_params().clone(),
        life_history: world.life_history().clone(),
        ledger_policy: *world.ledger_policy(),
        max_population: world.max_population(),
        safety_net: *world.safety_net_params(),
        dynamics: *world.dynamics_params(),
        weather: world.weather().clone(),
        water: world.water().clone(),
        behavior: *world.behavior_params(),
        behavior_window: world.behavior_window().clone(),
        last_behavior_window: world.last_behavior_window().cloned(),
        dev_mode: world.dev_mode_params().clone(),
        broods: world.broods().clone(),
        funnel_window: world.funnel_window().clone(),
        last_funnel_window: world.last_funnel_window().cloned(),
        funnel_min_sample_size: world.funnel_min_sample_size(),
        funnel_window_ticks: world.funnel_window_ticks(),
        disaster: world.disaster().clone(),
        disaster_params: *world.disaster_params(),
        broadcasts: world.broadcasts().clone(),
        ledger: world.ledger().clone(),
        organisms: world.organisms().clone(),
        archive: world.archive().clone(),
        events: world.events().clone(),
        recent_births: world.recent_births().to_vec(),
        ledger_violations: world.ledger_violations().to_vec(),
    };
    let json = serde_json::to_string(&state).expect("Stage 1 状态必须可序列化");
    w.str(&json);
}

fn read_stage1_state(r: &mut BinaryReader<'_>) -> Result<Stage1State, String> {
    let json = r.str().map_err(stringify_err)?;
    serde_json::from_str(&json).map_err(|e| format!("Stage 1 状态解析失败: {e}"))
}

// ----- Stage 2 身份扩展段（v3）-----

fn write_identity_state(w: &mut BinaryWriter, world: &World) {
    w.u32(crate::identity::IDENTITY_SCHEMA_VERSION);
    let json = serde_json::to_string(world.identity()).expect("身份扩展状态必须可序列化");
    w.str(&json);
}

fn read_identity_state(r: &mut BinaryReader<'_>) -> Result<crate::identity::IdentityRegistry, String> {
    let version = r.u32().map_err(stringify_err)?;
    if version != crate::identity::IDENTITY_SCHEMA_VERSION {
        return Err(format!(
            "不支持的身份扩展 schema 版本 {version}，本构建支持 {}",
            crate::identity::IDENTITY_SCHEMA_VERSION
        ));
    }
    let json = r.str().map_err(stringify_err)?;
    let identity: crate::identity::IdentityRegistry = serde_json::from_str(&json)
        .map_err(|e| format!("身份扩展状态解析失败: {e}"))?;
    identity.rule.validate()?;
    Ok(identity)
}

// ----- Stage 4 只读附身段（v5）-----

/// 附身段 schema 版本（与容器格式版本分开维护）。
pub const POSSESSION_SCHEMA_VERSION: u32 = 1;

fn write_possession_state(w: &mut BinaryWriter, world: &World) {
    w.u32(POSSESSION_SCHEMA_VERSION);
    let json = serde_json::to_string(world.possession()).expect("附身状态必须可序列化");
    w.str(&json);
}

fn read_possession_state(
    r: &mut BinaryReader<'_>,
) -> Result<crate::possession::PossessionState, String> {
    let version = r.u32().map_err(stringify_err)?;
    if version != POSSESSION_SCHEMA_VERSION {
        return Err(format!(
            "不支持的附身 schema 版本 {version}，本构建支持 {POSSESSION_SCHEMA_VERSION}"
        ));
    }
    let json = r.str().map_err(stringify_err)?;
    serde_json::from_str(&json).map_err(|e| format!("附身状态解析失败: {e}"))
}

// ----- Stage 5A 社会生态段（v6）-----

fn write_social_state(w: &mut BinaryWriter, world: &World) {
    w.u32(crate::social::SOCIAL_SCHEMA_VERSION);
    let json = serde_json::to_string(world.social()).expect("社会状态必须可序列化");
    w.str(&json);
}

fn read_social_state(
    r: &mut BinaryReader<'_>,
) -> Result<crate::social::SocialState, String> {
    let version = r.u32().map_err(stringify_err)?;
    if version != crate::social::SOCIAL_SCHEMA_VERSION {
        return Err(format!(
            "不支持的社会 schema 版本 {version}，本构建支持 {}",
            crate::social::SOCIAL_SCHEMA_VERSION
        ));
    }
    let json = r.str().map_err(stringify_err)?;
    let social: crate::social::SocialState =
        serde_json::from_str(&json).map_err(|e| format!("社会状态解析失败: {e}"))?;
    social.params.validate()?;
    Ok(social)
}

// ----- Genome -----

fn write_genome(w: &mut BinaryWriter, g: &GenomeV0) {
    w.u16(g.genome_version);
    w.f64(g.core_traits.body_scale);
    w.f64(g.core_traits.maintenance_rate);
    w.f64(g.core_traits.activity_power);
    w.f64(g.core_traits.movement_efficiency);
    w.f64(g.core_traits.perception_range);
    w.f64(g.core_traits.water_retention);
    w.bool(g.core_traits.thermal_optimum.is_some());
    w.f64(g.core_traits.thermal_optimum.unwrap_or(0.0));
    w.bool(g.core_traits.thermal_tolerance.is_some());
    w.f64(g.core_traits.thermal_tolerance.unwrap_or(0.0));
    w.f64(g.core_traits.reproductive_investment);

    w.u8(match g.modules.trophic_mode {
        cv_core::TrophicMode::Producer => 0,
        cv_core::TrophicMode::Consumer => 1,
        cv_core::TrophicMode::Decomposer => 2,
    });
    w.bool(g.modules.motile);
    w.bool(g.modules.sexual_reproduction);
    w.bool(g.modules.detritus_processing);
    w.bool(g.modules.photosynthesis);
    w.u8(g.modules.development_mode.code());

    w.bool(g.mutation_profile.mutation_rate.is_some());
    w.f64(g.mutation_profile.mutation_rate.unwrap_or(0.0));
    w.bool(g.mutation_profile.mutation_sigma.is_some());
    w.f64(g.mutation_profile.mutation_sigma.unwrap_or(0.0));
    w.f64(g.mutation_profile.large_mutation_multiplier);
    w.bool(g.mutation_profile.enabled);
}

fn read_genome(r: &mut BinaryReader<'_>, format_version: u32) -> Result<GenomeV0, String> {
    let genome_version = r.u16().map_err(stringify_err)?;
    let body_scale = r.f64().map_err(stringify_err)?;
    let maintenance_rate = r.f64().map_err(stringify_err)?;
    let activity_power = r.f64().map_err(stringify_err)?;
    let movement_efficiency = r.f64().map_err(stringify_err)?;
    let perception_range = r.f64().map_err(stringify_err)?;
    let water_retention = r.f64().map_err(stringify_err)?;
    let has_thermal_opt = r.bool().map_err(stringify_err)?;
    let thermal_opt = r.f64().map_err(stringify_err)?;
    let has_thermal_tol = r.bool().map_err(stringify_err)?;
    let thermal_tol = r.f64().map_err(stringify_err)?;
    let reproductive_investment = r.f64().map_err(stringify_err)?;

    let trophic_code = r.u8().map_err(stringify_err)?;
    let trophic_mode = match trophic_code {
        0 => cv_core::TrophicMode::Producer,
        1 => cv_core::TrophicMode::Consumer,
        2 => cv_core::TrophicMode::Decomposer,
        other => return Err(format!("未知营养功能群码 {other}")),
    };
    let modules = GenomeModules {
        trophic_mode,
        motile: r.bool().map_err(stringify_err)?,
        sexual_reproduction: r.bool().map_err(stringify_err)?,
        detritus_processing: r.bool().map_err(stringify_err)?,
        photosynthesis: r.bool().map_err(stringify_err)?,
        development_mode: if format_version >= 4 {
            let code = r.u8().map_err(stringify_err)?;
            cv_core::DevelopmentMode::from_code(code)
                .ok_or_else(|| format!("未知发育模式码 {code}"))?
        } else {
            cv_core::DevelopmentMode::Oviparity
        },
    };

    let has_rate = r.bool().map_err(stringify_err)?;
    let rate = r.f64().map_err(stringify_err)?;
    let has_sigma = r.bool().map_err(stringify_err)?;
    let sigma = r.f64().map_err(stringify_err)?;
    let large_mutation_multiplier = r.f64().map_err(stringify_err)?;
    let mutation_enabled = r.bool().map_err(stringify_err)?;

    Ok(GenomeV0 {
        genome_version,
        core_traits: cv_core::CoreTraits {
            body_scale,
            maintenance_rate,
            activity_power,
            movement_efficiency,
            perception_range,
            water_retention,
            thermal_optimum: if has_thermal_opt { Some(thermal_opt) } else { None },
            thermal_tolerance: if has_thermal_tol { Some(thermal_tol) } else { None },
            reproductive_investment,
        },
        modules,
        mutation_profile: MutationProfile {
            mutation_rate: if has_rate { Some(rate) } else { None },
            mutation_sigma: if has_sigma { Some(sigma) } else { None },
            large_mutation_multiplier,
            enabled: mutation_enabled,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// v1 快照必须被明确拒绝，而不是静默降级为空生态世界（ADR-0018）。
    #[test]
    fn rejects_v1_snapshot_explicitly() {
        let mut out = BinaryWriter::with_capacity(64);
        out.raw_bytes(SNAPSHOT_MAGIC);
        out.u32(1); // 旧容器格式版本
        out.u32(1); // 旧 schema 版本
        out.str("0.1.0-stage0");
        out.u32(0); // payload_len
        out.u64(0); // checksum

        let err = snapshot_from_bytes(&out.into_vec()).unwrap_err();
        assert!(err.contains("不支持的快照格式版本 1"), "实际错误: {err}");
    }
}
