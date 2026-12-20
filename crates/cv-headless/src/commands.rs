//! 子命令实现。

use std::path::Path;

use cv_core::{CalendarProfile, RngStreamId};
use cv_world::geo::metrics::TerrainMetrics;
use cv_world::report::{
    DeterminismComparison, DeterminismReport, EcologyReport, EcologyReportInputs, SnapshotReport,
    TimingReport, WorldReport,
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
        println!("  初始活体     : {}", w.organisms().alive_count());
        w
    };

    println!("  起始 Tick    : {}", world.tick());
    let initial_hash = world.full_state_hash();
    let initial_population = world.organisms().alive_count();

    // 生态模式：带 --config 或 --population 时逐 Tick 记录耗时与峰值种群。
    let ecology_enabled = cmd.config_path.is_some() || cmd.population > 0;
    let mut tick_samples: Vec<f64> = Vec::new();
    let mut peak_population = initial_population;

    let started = std::time::Instant::now();
    let advanced = if ecology_enabled && cmd.perf && cmd.ticks > 0 {
        for _ in 0..cmd.ticks {
            let t = std::time::Instant::now();
            world.tick_once();
            tick_samples.push(t.elapsed().as_secs_f64() * 1000.0);
            peak_population = peak_population.max(world.organisms().alive_count());
        }
        cmd.ticks
    } else {
        world.advance(cmd.ticks).advanced
    };
    let simulation_ms = started.elapsed().as_secs_f64() * 1000.0;
    if ecology_enabled {
        peak_population = peak_population.max(world.organisms().alive_count());
    }

    let timing = TimingReport::from_measurement(generation_ms, simulation_ms, advanced);
    let final_hash = world.full_state_hash();
    let calendar = CalendarProfile::from_tick(world.tick(), &world.config().time_profile);

    println!();
    println!("推进结果");
    println!("  推进 Tick    : {}", thousands(advanced));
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

    // Stage 1 生态摘要与门禁：只有真正跑了生态（配置或播种）才输出。
    let ecology_report = if ecology_enabled {
        let (p50, p95) = percentile_pair(&mut tick_samples);
        let inputs = EcologyReportInputs {
            ticks: advanced,
            crashed: false,
            initial_population: initial_population as u32,
            peak_population,
            load_population: cmd.load_population as usize,
            ticks_per_second: timing.ticks_per_second,
            p50_tick_ms: p50,
            p95_tick_ms: p95,
            perf_sampled: cmd.perf,
        };
        let report = world.ecology_report(&inputs);
        print_ecology_summary(&report, cmd.perf);
        Some(report)
    } else {
        None
    };

    // Stage 5A：社会生态窗口摘要（未启用时不打印，避免伪造 0）。
    if let Some(social) = cv_world::report::SocialReport::from_world(&world) {
        println!();
        println!("社会生态（窗口口径，原型默认/待校准）");
        println!(
            "  窗口         : {}..{}（样本 {}，覆盖率 {}）",
            social.window.start_tick,
            social.window.end_tick,
            social.window.samples,
            social.window.coverage_state
        );
        println!(
            "  纽带         : 活跃 {}，本窗口形成 {}，解除 {}（死亡 {}）",
            social.bonds.active,
            social.bonds.formed_in_window,
            social.bonds.dissolved_in_window,
            social.bonds.ended_by_death_in_window
        );
        println!(
            "  繁殖事件     : 累计 {}（本窗口 {}，{} 口径）",
            social.reproduction_events.total,
            social.reproduction_events.in_window,
            social.reproduction_events.count_basis
        );
        println!(
            "  照料         : 活跃 {}，转移能 {:.6}，耗散 {:.6}，风险成本 supported={}",
            social.care.active,
            social.care.energy_transferred_in_window,
            social.care.energy_dissipated_in_window,
            social.care.risk_supported
        );
        println!(
            "  群体         : 活跃 {}，成员 {}，本窗口聚集 {}，晋升 {}",
            social.units.active,
            social.units.memberships_active,
            social.units.aggregations_in_window,
            social.units.residence_promotions_in_window
        );
        if !social.unsupported_traits.is_empty() {
            println!(
                "  不支持性状   : {}（Stage 5B）",
                social.unsupported_traits.join(", ")
            );
        }
    }

    if let Some(report_path) = &cmd.report {
        let report = WorldReport::from_world_with(
            &world,
            Some(timing),
            Some(determinism),
            snapshot_report,
        );
        let report = match ecology_report {
            Some(ecology) => report.with_ecology(ecology),
            None => report,
        };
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

/// 从逐 Tick 采样计算 (p50, p95)。样本为空时返回 (0, 0)。
///
/// 采用最近秩法（nearest-rank），不插值：报告里的数字就是真实观测到的一次耗时。
fn percentile_pair(samples: &mut [f64]) -> (f64, f64) {
    if samples.is_empty() {
        return (0.0, 0.0);
    }
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let pick = |q: f64| -> f64 {
        let n = samples.len();
        let rank = ((q * n as f64).ceil() as usize).clamp(1, n);
        samples[rank - 1]
    };
    (pick(0.50), pick(0.95))
}

fn print_ecology_summary(report: &EcologyReport, perf: bool) {
    let p = &report.population;
    println!();
    println!("生态状态");
    println!(
        "  活体         : {}（生产者 {} / 消费者 {} / 分解者 {}）",
        thousands(p.alive as u64),
        p.producers,
        p.consumers,
        p.decomposers
    );
    println!(
        "  活体元素     : C {:.3} / N {:.3} / P {:.3}",
        p.organism_elements[0], p.organism_elements[1], p.organism_elements[2]
    );
    println!(
        "  活体能量     : 储备 {:.3} / 结构 {:.3}",
        p.organism_energy_reserve, p.organism_structural_energy
    );
    println!(
        "  出生         : 有性 {} / 无性 {}",
        p.sexual_births, p.asexual_births
    );

    let e = &report.environment_pools;
    println!(
        "  资源池       : 大气 CO2-C {:.3} / 可利用 N {:.3} / P {:.3}",
        e.atmosphere_co2_c, e.available_n, e.available_p
    );
    println!(
        "  碎屑池       : C {:.3} / N {:.3} / P {:.3} / 能量 {:.3}",
        e.detritus_c, e.detritus_n, e.detritus_p, e.detritus_energy
    );

    let l = &report.ledger;
    println!("  账本相对残差（阈值 {:.0e}）", l.threshold);
    for (name, r) in [
        ("能量 E", &l.energy),
        ("碳   C", &l.carbon),
        ("氮   N", &l.nitrogen),
        ("磷   P", &l.phosphorus),
    ] {
        println!(
            "    {} : {:.3e}（残差 {:.6e}，外部输入 {:.3}）",
            name, r.relative_residual, r.residual, r.external_input
        );
    }
    println!(
        "  负池事件     : {}（LEDGER-006 要求 0）",
        l.negative_pool_events
    );
    println!(
        "  超阈 Tick    : {}（{}）",
        l.violation_ticks.len(),
        if l.violation_ticks.is_empty() {
            "无".to_string()
        } else {
            l.violation_ticks
                .iter()
                .take(8)
                .map(|t| t.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        }
    );

    let a = &report.archive;
    println!(
        "  档案         : 出生 {} / 死亡 {} / 亲子边 {} / 未解析亲代 {} / 最大世代 {}",
        a.births, a.deaths, a.parent_child_edges, a.unresolved_parents, a.max_generation_observed
    );
    println!(
        "  死因         : 饥饿 {} / 寿终 {} / 质量过低 {} / 外部 {}",
        a.deaths_by_cause[0], a.deaths_by_cause[1], a.deaths_by_cause[2], a.deaths_by_cause[3]
    );
    let ev = &report.events;
    println!(
        "  事件         : 记录 {} / 保留 {}/{}",
        ev.total_recorded, ev.retained, ev.max_events
    );

    println!("  Stage 1 门禁");
    for gate in &report.gates {
        let mark = if gate.passed { "PASS" } else { "FAIL" };
        println!(
            "    [{}] {} {} — 实测 {}（{}）",
            mark, gate.id, gate.name, gate.observed, gate.threshold
        );
    }
    if perf {
        println!("  （p50/p95 见报告 ecology.gates 与 timing 段）");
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