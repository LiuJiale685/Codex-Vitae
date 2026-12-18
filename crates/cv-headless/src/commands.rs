//! 子命令实现。

use std::path::Path;

use cv_core::{CalendarProfile, RngStreamId};
use cv_world::geo::metrics::TerrainMetrics;
use cv_world::report::{
    DeterminismComparison, DeterminismReport, SnapshotReport, TimingReport, WorldReport,
};
use cv_world::snapshot::{self, load_snapshot};
use cv_world::world::World;

use crate::cli::{Command, SubCommand};
use crate::export::write_map;
use crate::util::{build_world, format_duration_ms, thousands};

/// 分发执行，返回退出码。
pub fn dispatch(cmd: Command) -> Result<u8, String> {
    match cmd.sub {
        SubCommand::Create => cmd_create(&cmd),
        SubCommand::Run => cmd_run(&cmd),
        SubCommand::Info => cmd_info(&cmd),
        SubCommand::Snapshot => cmd_snapshot(&cmd),
        SubCommand::Verify => cmd_verify(&cmd),
    }
}

// ---------------------------------------------------------------- create

fn cmd_create(cmd: &Command) -> Result<u8, String> {
    let (world, generation_ms) = build_world(cmd)?;
    let cfg = world.config();
    let metrics = TerrainMetrics::evaluate(world.geography(), &cfg.generation);

    println!("Codex Vitae Headless — 世界创建（Stage 0）");
    println!("  世界 ID      : {}", cfg.world_id);
    println!("  种子         : {}", cfg.seed);
    println!("  模拟版本     : {}", cfg.sim_version);
    println!("  schema 版本  : {}", cfg.schema_version);
    println!(
        "  网格         : {} x {}（{} 格）",
        cfg.map_width,
        cfg.map_height,
        thousands(cfg.cell_count() as u64)
    );
    println!(
        "  世界坐标     : ({:.1}, {:.1}) – ({:.1}, {:.1}) SBL",
        cfg.bounds.min_x, cfg.bounds.min_y, cfg.bounds.max_x, cfg.bounds.max_y
    );
    println!(
        "  单元         : 1 环境格 = {:.1} SBL，1 Tick = {} 模拟分钟",
        cfg.unit_profile.sbl_per_cell, cfg.time_profile.minutes_per_tick
    );
    println!("  陆块风格     : {}", cfg.generation.landmass_style.as_str());
    println!("  生成耗时     : {}", format_duration_ms(generation_ms));
    println!("  生成指纹     : {:016x}", world.geography_hash());

    println!();
    println!("地理概要");
    print_geo_summary(&metrics);

    println!();
    print_checks(&metrics, cmd.quiet);

    if let Some(path) = &cmd.map_out {
        let format = cmd.map_format.unwrap_or(crate::cli::MapFormat::Json);
        let bytes = write_map(&world, Path::new(path), format)?;
        println!();
        println!("地图已导出: {}（{} 字节）", path.display(), thousands(bytes as u64));
    }

    if let Some(report_path) = &cmd.report {
        let report = WorldReport::from_world(&world);
        write_report(report_path, &report)?;
        println!("报告已导出: {}", report_path.display());
    }

    println!();
    println!("地形预览（每 4 格采样）");
    print_terrain_preview(&world, 4);

    Ok(exit_code(metrics.all_checks_passed()))
}

// ---------------------------------------------------------------- run

fn cmd_run(cmd: &Command) -> Result<u8, String> {
    let generation_ms;
    let mut world = if let Some(path) = &cmd.load {
        let (loaded, meta) = load_snapshot(path)?;
        generation_ms = 0.0;
        println!("Codex Vitae Headless — 从快照恢复");
        println!("  快照         : {}", path.display());
        println!("  快照 Tick    : {}", meta.tick);
        println!("  快照校验和   : {:016x}", meta.checksum);
        loaded
    } else {
        let (w, ms) = build_world(cmd)?;
        generation_ms = ms;
        println!("Codex Vitae Headless — 世界生成 + 推进");
        println!("  世界 ID      : {}", w.config().world_id);
        println!("  种子         : {}", w.config().seed);
        println!("  生成耗时     : {}", format_duration_ms(ms));
        w
    };

    println!("  起始 Tick    : {}", world.tick());
    let initial_hash = world.full_state_hash();

    let started = std::time::Instant::now();
    let outcome = world.advance(cmd.ticks);
    let simulation_ms = started.elapsed().as_secs_f64() * 1000.0;

    let timing = TimingReport::from_measurement(generation_ms, simulation_ms, outcome.advanced);
    let final_hash = world.full_state_hash();
    let calendar = CalendarProfile::from_tick(world.tick(), &world.config().time_profile);

    println!();
    println!("推进结果");
    println!("  推进 Tick    : {}", thousands(outcome.advanced));
    println!("  当前 Tick    : {}", thousands(world.tick()));
    println!("  仿真耗时     : {}", format_duration_ms(simulation_ms));
    println!(
        "  吞吐         : {:.0} Tick/s（{:.3} µs/Tick）",
        timing.ticks_per_second, timing.microseconds_per_tick
    );
    println!(
        "  模拟时间     : {:.3} 模拟日（1 模拟日 = {} Tick）",
        calendar.elapsed_sim_days, world.config().time_profile.ticks_per_sim_day
    );
    if calendar.elapsed_sim_years.is_none() {
        println!("  模拟年       : 未校准（CAL-002 pending_calibration）");
    }

    println!();
    println!("确定性");
    println!("  初始状态哈希 : {:016x}", initial_hash);
    println!("  最终状态哈希 : {:016x}", final_hash);
    println!("  滚动指纹链   : {:016x}", world.rollup_chain());
    println!("  地理指纹     : {:016x}", world.geography_hash());

    let determinism = DeterminismReport {
        initial_state_hash: initial_hash,
        final_state_hash: final_hash,
        rollup_chain: world.rollup_chain(),
        geography_hash: world.geography_hash(),
        comparison: None,
    };

    // 可选：保存快照
    let snapshot_report = if let Some(path) = &cmd.snapshot_out {
        let meta = snapshot::save_snapshot(&world, path)?;
        println!();
        println!("快照已保存   : {}", path.display());
        println!("  大小       : {} 字节", thousands(meta.payload_bytes as u64));
        println!("  校验和     : {:016x}", meta.checksum);
        Some(SnapshotReport {
            format_version: meta.format_version,
            schema_version: meta.schema_version,
            payload_bytes: meta.payload_bytes,
            checksum: format!("{:016x}", meta.checksum),
            path: path.display().to_string(),
        })
    } else {
        None
    };

    // 可选：导出地图
    if let Some(path) = &cmd.map_out {
        let format = cmd.map_format.unwrap_or(crate::cli::MapFormat::Json);
        let bytes = write_map(&world, Path::new(path), format)?;
        println!();
        println!("地图已导出   : {}（{} 字节）", path.display(), thousands(bytes as u64));
    }

    let metrics = TerrainMetrics::evaluate(world.geography(), &world.config().generation);
    if !cmd.quiet {
        println!();
        print_checks(&metrics, cmd.quiet);
    }

    if let Some(report_path) = &cmd.report {
        let report = WorldReport::from_world_with(
            &world,
            Some(timing),
            Some(determinism),
            snapshot_report,
        );
        write_report(report_path, &report)?;
        println!();
        println!("报告已导出   : {}", report_path.display());
    }

    Ok(exit_code(metrics.all_checks_passed()))
}

// ---------------------------------------------------------------- info

fn cmd_info(cmd: &Command) -> Result<u8, String> {
    let world = if let Some(path) = &cmd.load {
        let (w, meta) = load_snapshot(path)?;
        println!("Codex Vitae Headless — 快照信息");
        println!("  文件         : {}", path.display());
        println!("  格式版本     : {}", meta.format_version);
        println!("  schema 版本  : {}", meta.schema_version);
        println!("  模拟版本     : {}", meta.sim_version);
        println!("  payload 大小 : {} 字节", thousands(meta.payload_bytes as u64));
        println!("  校验和       : {:016x}", meta.checksum);
        w
    } else {
        let (w, ms) = build_world(cmd)?;
        println!("Codex Vitae Headless — 由种子重建世界信息");
        println!("  生成耗时     : {}", format_duration_ms(ms));
        w
    };

    let cfg = world.config();
    let calendar = CalendarProfile::from_tick(world.tick(), &cfg.time_profile);
    let metrics = TerrainMetrics::evaluate(world.geography(), &cfg.generation);

    println!();
    println!("世界状态");
    println!("  世界 ID      : {}", cfg.world_id);
    println!("  种子         : {}", cfg.seed);
    println!("  当前 Tick    : {}", thousands(world.tick()));
    println!(
        "  模拟时间     : {:.3} 模拟日 / 未校准年",
        calendar.elapsed_sim_days
    );
    println!("  探针实体     : {}", world.probe_count());
    println!(
        "  空间索引     : {} 条目 / {} 桶 / 最大桶 {}",
        world.spatial().stats().entries,
        world.spatial().stats().buckets,
        world.spatial().stats().max_bucket_occupancy
    );
    println!(
        "  ID 分配器    : world={} branch={} next_seq={}",
        world.allocator().world_namespace(),
        world.allocator().branch_namespace(),
        world.allocator().next_sequence()
    );
    for stream in world.rng().streams() {
        if stream.id() == RngStreamId::WorldGeneration
            || stream.id() == RngStreamId::Environment
            || stream.id() == RngStreamId::Experiment
        {
            println!("  RNG {:<18}: {} 次抽样", stream.id().as_str(), stream.draws());
        }
    }
    println!("  完整状态哈希 : {:016x}", world.full_state_hash());
    println!("  地理指纹     : {:016x}", world.geography_hash());

    println!();
    print_geo_summary(&metrics);
    println!();
    print_checks(&metrics, cmd.quiet);

    if let Some(report_path) = &cmd.report {
        let report = WorldReport::from_world(&world);
        write_report(report_path, &report)?;
        println!();
        println!("报告已导出   : {}", report_path.display());
    }
    if let Some(path) = &cmd.map_out {
        let format = cmd.map_format.unwrap_or(crate::cli::MapFormat::Json);
        write_map(&world, Path::new(path), format)?;
        println!("地图已导出   : {}", path.display());
    }

    Ok(exit_code(metrics.all_checks_passed()))
}

// ---------------------------------------------------------------- snapshot

fn cmd_snapshot(cmd: &Command) -> Result<u8, String> {
    let (mut world, generation_ms) = build_world(cmd)?;
    if cmd.ticks > 0 {
        world.advance(cmd.ticks);
    }
    let path = cmd
        .snapshot_out
        .clone()
        .ok_or_else(|| "--snapshot-out 缺失".to_string())?;
    let meta = snapshot::save_snapshot(&world, &path)?;

    println!("Codex Vitae Headless — 快照保存");
    println!("  生成耗时     : {}", format_duration_ms(generation_ms));
    println!("  保存 Tick    : {}", thousands(world.tick()));
    println!("  路径         : {}", path.display());
    println!("  payload      : {} 字节", thousands(meta.payload_bytes as u64));
    println!("  校验和       : {:016x}", meta.checksum);
    println!("  状态哈希     : {:016x}", world.full_state_hash());

    // 立即回读验证（防止“写入看起来成功但不可读”）。
    let (restored, restored_meta) = load_snapshot(&path)?;
    if restored_meta.checksum != meta.checksum {
        return Err("回读校验和不一致".to_string());
    }
    if restored.full_state_hash() != world.full_state_hash() {
        return Err(format!(
            "回读状态哈希不一致：原 {:016x} vs 恢复 {:016x}",
            world.full_state_hash(),
            restored.full_state_hash()
        ));
    }
    println!("  回读验证     : 通过（状态哈希一致）");

    if let Some(report_path) = &cmd.report {
        let report = WorldReport::from_world_with(
            &restored,
            None,
            None,
            Some(SnapshotReport {
                format_version: meta.format_version,
                schema_version: meta.schema_version,
                payload_bytes: meta.payload_bytes,
                checksum: format!("{:016x}", meta.checksum),
                path: path.display().to_string(),
            }),
        );
        write_report(report_path, &report)?;
        println!("  报告         : {}", report_path.display());
    }
    Ok(0)
}

// ---------------------------------------------------------------- verify

/// 确定性对照：
/// 1. A：从种子连续推进 N Tick；
/// 2. B：推进 N/2 Tick 后保存快照，加载后继续推进剩余 Tick；
/// 3. C：同种子独立重建再推进 N Tick（验证可复现）；
/// 4. 三者最终状态哈希必须一致。
fn cmd_verify(cmd: &Command) -> Result<u8, String> {
    if cmd.ticks == 0 {
        return Err("verify 需要 --ticks > 0".to_string());
    }
    let total = cmd.ticks;
    let half = total / 2;
    let rest = total - half;

    let tmp_dir = std::env::temp_dir().join("codex-vitae-verify");
    std::fs::create_dir_all(&tmp_dir)
        .map_err(|e| format!("创建临时目录失败 {}: {e}", tmp_dir.display()))?;
    let snapshot_path = tmp_dir.join(format!("verify-{}-{}.cvsnap", cmd.seed, total));

    println!("Codex Vitae Headless — 确定性对照验证");
    println!("  种子         : {}", cmd.seed);
    println!("  总 Tick      : {}", thousands(total));
    println!("  探针         : {}", cmd.probes);

    // A：连续运行
    let (mut world_a, gen_ms) = build_world(cmd)?;
    let a_initial = world_a.full_state_hash();
    let t0 = std::time::Instant::now();
    world_a.advance(total);
    let a_elapsed = t0.elapsed().as_secs_f64() * 1000.0;
    let a_final = world_a.full_state_hash();
    let a_geo = world_a.geography_hash();

    // B：中断恢复
    let (mut world_b, _) = build_world(cmd)?;
    world_b.advance(half);
    let b_mid = world_b.full_state_hash();
    snapshot::save_snapshot(&world_b, &snapshot_path)?;
    let (mut world_b2, _) = load_snapshot(&snapshot_path)?;
    let b_loaded = world_b2.full_state_hash();
    world_b2.advance(rest);
    let b_final = world_b2.full_state_hash();
    let b_geo = world_b2.geography_hash();

    // C：独立重建
    let (mut world_c, _) = build_world(cmd)?;
    world_c.advance(total);
    let c_final = world_c.full_state_hash();
    let c_geo = world_c.geography_hash();

    println!();
    println!("A) 连续运行");
    println!("  起始哈希     : {:016x}", a_initial);
    println!("  最终哈希     : {:016x}", a_final);
    println!(
        "  耗时         : {}（{:.0} Tick/s）",
        format_duration_ms(a_elapsed),
        total as f64 / (a_elapsed / 1000.0).max(1e-9)
    );
    println!("B) 中断恢复（{} + {} Tick）", half, rest);
    println!("  中断点哈希   : {:016x}", b_mid);
    println!("  恢复后哈希   : {:016x}", b_loaded);
    println!("  最终哈希     : {:016x}", b_final);
    println!("C) 独立重建");
    println!("  最终哈希     : {:016x}", c_final);

    let snapshot_identical = b_mid == b_loaded;
    let resume_identical = a_final == b_final;
    let rebuild_identical = a_final == c_final;
    let geography_consistent = a_geo == b_geo && a_geo == c_geo;

    println!();
    println!("判定");
    println!(
        "  快照保存/恢复状态一致     : {}",
        verdict(snapshot_identical)
    );
    println!(
        "  恢复续跑 == 连续运行      : {}",
        verdict(resume_identical)
    );
    println!(
        "  同种子重建结果一致        : {}",
        verdict(rebuild_identical)
    );
    println!(
        "  三次地理指纹一致          : {}",
        verdict(geography_consistent)
    );

    let all_ok = snapshot_identical && resume_identical && rebuild_identical && geography_consistent;

    if let Some(report_path) = &cmd.report {
        let determinism = DeterminismReport {
            initial_state_hash: a_initial,
            final_state_hash: a_final,
            rollup_chain: world_a.rollup_chain(),
            geography_hash: a_geo,
            comparison: Some(DeterminismComparison {
                baseline_final_hash: a_final,
                candidate_final_hash: b_final,
                identical: resume_identical,
                baseline_ticks: world_a.tick(),
                candidate_ticks: world_b2.tick(),
                scenario: format!("连续运行 {} Tick vs 中断恢复续跑（{} + {} Tick）", total, half, rest),
            }),
        };
        let timing = TimingReport::from_measurement(gen_ms, a_elapsed, total);
        let report = WorldReport::from_world_with(&world_a, Some(timing), Some(determinism), None);
        write_report(report_path, &report)?;
        println!();
        println!("报告已导出   : {}", report_path.display());
    }

    let _ = std::fs::remove_file(&snapshot_path);
    println!();
    if all_ok {
        println!("结论: 通过。确定性承诺在本次运行中成立。");
        Ok(0)
    } else {
        println!("结论: 失败。存在非确定性，需排查随机源与遍历顺序。");
        Ok(1)
    }
}

// ---------------------------------------------------------------- 输出辅助

fn exit_code(checks_passed: bool) -> u8 {
    if checks_passed {
        0
    } else {
        1
    }
}

fn verdict(ok: bool) -> &'static str {
    if ok {
        "是"
    } else {
        "否 ✗"
    }
}

fn write_report(path: &Path, report: &WorldReport) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("创建报告目录失败 {}: {e}", parent.display()))?;
        }
    }
    std::fs::write(path, report.to_json_pretty())
        .map_err(|e| format!("写入报告失败 {}: {e}", path.display()))
}

fn print_geo_summary(metrics: &TerrainMetrics) {
    println!(
        "  陆地/海洋    : {:.2}% / {:.2}%（陆地 {} 格）",
        metrics.land_ratio * 100.0,
        (1.0 - metrics.land_ratio) * 100.0,
        thousands(metrics.land_cells as u64)
    );
    println!(
        "  地形分布     : 海洋 {} / 湖泊 {} / 河流 {} / 海滩 {} / 平原 {} / 盆地 {} / 丘陵 {} / 山地 {}",
        metrics.ocean_cells,
        metrics.lake_cells,
        metrics.river_cells,
        metrics.beach_cells,
        metrics.plains_cells,
        metrics.basin_cells,
        metrics.hills_cells,
        metrics.mountain_cells
    );
    println!(
        "  高程         : 均值 {:.4} / 标准差 {:.4} / 陆地均值 {:.4}",
        metrics.mean_elevation, metrics.elevation_stddev, metrics.mean_land_elevation
    );
    println!(
        "  陆块         : {} 块，最大占陆地 {:.2}%",
        metrics.landmass_count,
        metrics.largest_landmass_ratio * 100.0
    );
    println!(
        "  河流         : {} 格，总长 {:.0} SBL，密度 {:.4}，最大落差 {:.4}",
        metrics.river_cells, metrics.river_length_sbl, metrics.river_density, metrics.river_max_drop
    );
    println!(
        "  湖泊         : {} 个，洼地匹配率 {:.1}%，内流湖 {:.1}%",
        metrics.lake_count,
        metrics.lake_depression_fit_ratio * 100.0,
        metrics.lake_closed_ratio * 100.0
    );
    println!(
        "  流域         : {} 个，最大占比 {:.2}%，出口可解析 {:.1}%",
        metrics.watershed_count,
        metrics.largest_watershed_ratio * 100.0,
        metrics.watershed_outlet_resolved_ratio * 100.0
    );
    println!(
        "  海岸线       : {} 格，粗糙度 {:.3}",
        metrics.coastline_cells, metrics.coastline_roughness
    );
    println!("  合理性评分   : {:.3}（诊断用，非门禁）", metrics.plausibility_score);
}

fn print_checks(metrics: &TerrainMetrics, quiet: bool) {
    println!("地理质量检查");
    for check in &metrics.checks {
        let mark = if check.passed { "PASS" } else { "FAIL" };
        if quiet && check.passed {
            continue;
        }
        println!(
            "  [{}] {} {} — 实测 {:.4}（{}）",
            mark, check.id, check.name, check.value, check.threshold
        );
    }
    let passed = metrics.checks.iter().filter(|c| c.passed).count();
    println!(
        "  合计: {}/{} 通过",
        passed,
        metrics.checks.len()
    );
}

fn print_terrain_preview(world: &World, step: u32) {
    let geo = world.geography();
    let step = step.max(1);
    for y in (0..geo.height).step_by(step as usize) {
        let mut line = String::with_capacity((geo.width as usize / step as usize) + 4);
        for x in (0..geo.width).step_by(step as usize) {
            let t = geo.terrain[geo.idx(x, y)];
            line.push(match t {
                cv_world::geo::TerrainType::Ocean => '~',
                cv_world::geo::TerrainType::Lake => 'O',
                cv_world::geo::TerrainType::River => '=',
                cv_world::geo::TerrainType::Beach => '.',
                cv_world::geo::TerrainType::Plains => ',',
                cv_world::geo::TerrainType::Basin => '_',
                cv_world::geo::TerrainType::Hills => 'n',
                cv_world::geo::TerrainType::Mountains => '^',
            });
        }
        println!("  {line}");
    }
}