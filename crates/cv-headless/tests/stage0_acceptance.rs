//! Stage 0 验收集成测试。
//!
//! 每个测试对应任务书「四、测试和验收」中的一条，全部实际执行真实世界生成
//! 与真实 Tick 推进，不使用任何桩数据。

use std::path::PathBuf;

use cv_core::{
    OrganismIdAllocator, RngRegistry, RngStreamId, WorldConfig, WorldGenerationConfig,
};
use cv_world::geo::metrics::TerrainMetrics;
use cv_world::spatial::SpatialHash;
use cv_world::snapshot::{load_snapshot, save_snapshot};
use cv_world::world::{World, WorldBuildOptions};

fn build(seed: u64, probes: u32) -> World {
    let config = WorldConfig::with_generation(
        seed,
        WorldGenerationConfig::default().with_seed(seed),
    );
    World::build(WorldBuildOptions {
        config,
        probe_count: probes,
        initial_population: 0,
    })
    .expect("世界应能成功构建")
}

fn temp_path(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join("codex-vitae-tests");
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

// 1. 相同种子生成的地理结果一致。
#[test]
fn acceptance_01_same_seed_same_geography() {
    let a = build(20240101, 0);
    let b = build(20240101, 0);
    assert_eq!(a.geography_hash(), b.geography_hash());
    assert_eq!(a.geography().elevation, b.geography().elevation);
    assert_eq!(a.geography().terrain, b.geography().terrain);
    assert_eq!(a.geography().flow_dir, b.geography().flow_dir);
    assert_eq!(a.geography().lakes.len(), b.geography().lakes.len());
    assert_eq!(a.geography().watersheds, b.geography().watersheds);
}

// 2. 不同种子产生不同地理结果。
#[test]
fn acceptance_02_different_seed_different_geography() {
    let a = build(1, 0);
    let b = build(2, 0);
    assert_ne!(a.geography_hash(), b.geography_hash());

    // 不仅指纹不同，实际高程场也必须大量不同。
    let diff = a
        .geography()
        .elevation
        .iter()
        .zip(b.geography().elevation.iter())
        .filter(|(x, y)| (*x - *y).abs() > 1e-6)
        .count();
    assert!(
        diff > a.geography().elevation.len() / 2,
        "不同种子的高程场差异过小: {diff}"
    );
}

// 3. RNG 子流之间相互独立。
#[test]
fn acceptance_03_rng_streams_independent() {
    let mut all = RngRegistry::derive_all(777);
    let mut only_env = RngRegistry::derive_all(777);

    // 只推进环境子流；其它子流的抽样计数与状态必须完全不动。
    for _ in 0..1000 {
        all.stream_mut(RngStreamId::Environment).next_u32();
    }
    only_env.stream_mut(RngStreamId::Environment).next_u32();

    assert_eq!(all.stream(RngStreamId::Environment).draws(), 1000);
    assert_eq!(only_env.stream(RngStreamId::Environment).draws(), 1);

    for id in RngStreamId::ALL {
        if id == RngStreamId::Environment {
            continue;
        }
        assert_eq!(all.stream(id).draws(), 0, "{} 不应被消耗", id.as_str());
        assert_eq!(
            all.stream(id).state_fingerprint(),
            only_env.stream(id).state_fingerprint(),
            "{} 状态被意外扰动",
            id.as_str()
        );
    }

    // 反向：先推进环境子流，再取生命变异子流的序列，应与从未推进环境时一致。
    let mut a = RngRegistry::derive_all(99);
    for _ in 0..5000 {
        a.stream_mut(RngStreamId::Environment).next_u64();
    }
    let mut b = RngRegistry::derive_all(99);
    let seq_a: Vec<u64> = (0..16)
        .map(|_| a.stream_mut(RngStreamId::LifeMutation).next_u64())
        .collect();
    let seq_b: Vec<u64> = (0..16)
        .map(|_| b.stream_mut(RngStreamId::LifeMutation).next_u64())
        .collect();
    assert_eq!(seq_a, seq_b);
}

// 4. organism_id 不重复且不复用。
#[test]
fn acceptance_04_organism_ids_unique_and_never_reused() {
    let mut alloc = OrganismIdAllocator::new(OrganismIdAllocator::world_namespace_from_seed(42), 0);
    let mut seen = std::collections::BTreeSet::new();
    let mut last = None;
    for _ in 0..100_000 {
        let id = alloc.allocate().expect("ID 分配不应失败");
        assert!(seen.insert(id.raw()), "ID 重复: {}", id.display());
        last = Some(id);
    }
    assert_eq!(seen.len(), 100_000);

    // 存档恢复后继续分配，不得回退或重复。
    let mut restored = OrganismIdAllocator::new(alloc.world_namespace(), alloc.branch_namespace());
    restored.observe_existing(last.expect("至少分配一个 ID"));
    for _ in 0..1000 {
        let id = restored.allocate().expect("ID 分配不应失败");
        assert!(seen.insert(id.raw()), "恢复后 ID 重复: {}", id.display());
    }

    // 分支：同一父分支派生两个子分支，ID 空间不得冲突。
    let mut branch_a = alloc.fork_into_branch(11);
    let mut branch_b = alloc.fork_into_branch(12);
    let mut branch_seen = std::collections::BTreeSet::new();
    for _ in 0..1000 {
        assert!(branch_seen.insert(branch_a.allocate().unwrap().raw()));
        assert!(branch_seen.insert(branch_b.allocate().unwrap().raw()));
    }
    assert_eq!(branch_seen.len(), 2000, "分支间出现 ID 冲突");
}

// 5. SpatialHash 邻域查询正确。
#[test]
fn acceptance_05_spatial_hash_neighbour_queries() {
    let world = build(31337, 1000);
    let index = world.spatial();
    assert_eq!(index.len(), 1000);

    // 逐个体做全量对比（O(n^2)，n=1000 可接受）。
    let all: Vec<_> = world.probes().map(|p| (p.id.raw(), p.x, p.y)).collect();
    for (i, (_id, x, y)) in all.iter().enumerate().take(50) {
        let radius = 120.0f64;
        let got: Vec<u64> = index.query_radius(*x, *y, radius).iter().map(|e| e.id.raw()).collect();
        let mut expect: Vec<u64> = all
            .iter()
            .filter(|(_, ox, oy)| ((ox - x).powi(2) + (oy - y).powi(2)).sqrt() <= radius)
            .map(|(id, _, _)| *id)
            .collect();
        expect.sort_unstable();
        let mut got_sorted = got.clone();
        got_sorted.sort_unstable();
        assert_eq!(got_sorted, expect, "第 {i} 个个体的邻域集合不匹配");
    }
}

// 6. 空间查询结果顺序确定。
#[test]
fn acceptance_06_spatial_query_order_deterministic() {
    let a = build(555, 800);
    let b = build(555, 800);
    let qa: Vec<u64> = a
        .spatial()
        .query_radius(640.0, 640.0, 400.0)
        .iter()
        .map(|e| e.id.raw())
        .collect();
    let qb: Vec<u64> = b
        .spatial()
        .query_radius(640.0, 640.0, 400.0)
        .iter()
        .map(|e| e.id.raw())
        .collect();
    assert_eq!(qa, qb);

    // 同一索引重复查询也必须稳定。
    let again: Vec<u64> = a
        .spatial()
        .query_radius(640.0, 640.0, 400.0)
        .iter()
        .map(|e| e.id.raw())
        .collect();
    assert_eq!(qa, again);

    // 批量重建后查询顺序不变。
    let mut rebuilt = SpatialHash::new(10.0, 1280.0, 1280.0);
    let mut entries: Vec<_> = a.spatial().all_entries();
    entries.reverse();
    rebuilt.rebuild(entries).unwrap();
    let qr: Vec<u64> = rebuilt
        .query_radius(640.0, 640.0, 400.0)
        .iter()
        .map(|e| e.id.raw())
        .collect();
    assert_eq!(qa, qr);
}

// 7. Tick 暂停、单步、连续推进正确。
#[test]
fn acceptance_07_tick_pause_step_advance() {
    let mut world = build(8, 0);
    assert_eq!(world.tick(), 0);

    // 单步精确 +1。
    world.tick_once();
    assert_eq!(world.tick(), 1);
    world.tick_once();
    assert_eq!(world.tick(), 2);

    // 连续推进。
    let out = world.advance(98);
    assert_eq!(out.advanced, 98);
    assert_eq!(world.tick(), 100);
    assert_eq!(world.ticks_executed(), 100);

    // 暂停不推进。
    world.scheduler_mut().control_mut().pause();
    let paused = world.advance(50);
    assert_eq!(paused.advanced, 0);
    assert!(paused.skipped_due_to_pause);
    assert_eq!(world.tick(), 100);

    // 恢复后继续。
    world.scheduler_mut().control_mut().resume();
    world.advance(50);
    assert_eq!(world.tick(), 150);

    // 倍率只影响帧驱动，不改模拟规则。
    world.scheduler_mut().control_mut().set_speed(4.0).unwrap();
    let before = world.tick();
    world.advance(10);
    assert_eq!(world.tick(), before + 10);

    // 事件顺序确定：滚动链在同样输入下相同。
    let a = build(8, 0);
    let b = build(8, 0);
    let mut a = a;
    let mut b = b;
    a.advance(200);
    for _ in 0..200 {
        b.tick_once();
    }
    assert_eq!(a.rollup_chain(), b.rollup_chain());
}

// 8. 快照保存和恢复正确。
#[test]
fn acceptance_08_snapshot_roundtrip() {
    let mut world = build(4242, 300);
    world.advance(137);
    let before = world.full_state_hash();

    let path = temp_path("roundtrip.cvsnap");
    let meta = save_snapshot(&world, &path).unwrap();
    assert!(meta.payload_bytes > 0);

    let (restored, rmeta) = load_snapshot(&path).unwrap();
    assert_eq!(rmeta.checksum, meta.checksum);
    assert_eq!(rmeta.tick, 137);
    assert_eq!(restored.tick(), 137);
    assert_eq!(restored.full_state_hash(), before);
    assert_eq!(restored.geography_hash(), world.geography_hash());
    assert_eq!(restored.probe_count(), 300);
    // 派生缓存已重建。
    assert_eq!(restored.spatial().len(), 300);
}

// 9. 恢复后继续运行与不中断运行结果一致。
#[test]
fn acceptance_09_resume_matches_uninterrupted() {
    let total = 3000u64;
    let split = 1234u64;

    let mut continuous = build(9001, 500);
    continuous.advance(total);

    let mut interrupted = build(9001, 500);
    interrupted.advance(split);
    let path = temp_path("resume.cvsnap");
    save_snapshot(&interrupted, &path).unwrap();
    let (mut resumed, _) = load_snapshot(&path).unwrap();
    resumed.advance(total - split);

    assert_eq!(continuous.tick(), resumed.tick());
    assert_eq!(
        continuous.full_state_hash(),
        resumed.full_state_hash(),
        "恢复续跑结果与连续运行不一致"
    );
    assert_eq!(continuous.rollup_chain(), resumed.rollup_chain());

    let _ = std::fs::remove_file(&path);
}

// 10. Headless CLI 能独立运行。
#[test]
fn acceptance_10_headless_cli_runs() {
    // 通过 Cargo 提供的可执行文件路径直接调用，不启动任何 UI。
    let exe = env!("CARGO_BIN_EXE_codex-vitae");
    let report = temp_path("cli-report.json");
    let map = temp_path("cli-map.txt");

    let output = std::process::Command::new(exe)
        .args([
            "run",
            "--seed",
            "12345",
            "--ticks",
            "5000",
            "--probes",
            "200",
            "--report",
            report.to_str().unwrap(),
            "--map-out",
            map.to_str().unwrap(),
        ])
        .output()
        .expect("CLI 应能启动");

    assert!(
        output.status.success(),
        "CLI 退出码非 0: {:?}\nstdout:\n{}\nstderr:\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("最终状态哈希"));
    assert!(stdout.contains("Tick/s"));

    let report_text = std::fs::read_to_string(&report).unwrap();
    assert!(report_text.contains("\"ticks_per_second\""));
    assert!(report_text.contains("\"determinism\""));
    let map_text = std::fs::read_to_string(&map).unwrap();
    assert!(map_text.contains("生成指纹"));
    assert!(map_text.lines().count() >= 128);
}

// 11. 地形高程、河流和湖泊质量检查通过。
#[test]
fn acceptance_11_terrain_quality_checks() {
    // 覆盖多个种子 × 三种陆块风格，避免“只有某个种子/风格侥幸通过”。
    use cv_core::WorldGenerationStyle;
    let styles = [
        WorldGenerationStyle::Continental,
        WorldGenerationStyle::Archipelago,
        WorldGenerationStyle::Highland,
    ];
    for style in styles {
        for seed in [1u64, 12345, 777, 20240101, 999_999] {
            let config = WorldConfig::with_generation(
                seed,
                WorldGenerationConfig::default()
                    .with_seed(seed)
                    .with_style(style),
            );
            let world = World::build(WorldBuildOptions {
                config,
                probe_count: 0,
                initial_population: 0,
            })
            .expect("世界应能成功构建");
            let metrics = TerrainMetrics::evaluate(world.geography(), &world.config().generation);
            let failed: Vec<String> = metrics
                .failed_checks()
                .iter()
                .map(|c| format!("{} {} = {:.4}", c.id, c.name, c.value))
                .collect();
            assert!(
                failed.is_empty(),
                "风格 {:?} 种子 {seed} 存在未通过的地理检查: {failed:?}",
                style
            );
            assert!(
                (metrics.land_ratio - 0.45).abs() <= 0.06,
                "风格 {:?} 种子 {seed} 陆地比例偏离: {}",
                style,
                metrics.land_ratio
            );
            assert!(
                metrics.river_cells > 0,
                "风格 {:?} 种子 {seed} 未生成任何河流",
                style
            );
        }
    }
}

// 12. 生成世界的关键数据可以导出和查看。
#[test]
fn acceptance_12_world_data_exportable() {
    let world = build(12345, 10);
    let report = cv_world::report::WorldReport::from_world(&world);
    let json = report.to_json_pretty();

    // 必须包含世界标识、种子、版本、地理检查与能力状态。
    assert!(json.contains("world_id"));
    assert!(json.contains("\"seed\": 12345"));
    assert!(json.contains("sim_version"));
    assert!(json.contains("schema_version"));
    assert!(json.contains("GEO-001"));
    assert!(json.contains("capability_status") || json.contains("capabilities"));

    // 报告可被重新解析为合法 JSON。
    let parsed: serde_json::Value = serde_json::from_str(&json).expect("报告必须是合法 JSON");
    assert!(parsed.is_object());

    // 地理质量指标可独立取出并包含全部检查。
    let metrics = TerrainMetrics::evaluate(world.geography(), &world.config().generation);
    assert_eq!(metrics.checks.len(), 9);
    assert!(metrics.all_checks_passed());

    // 地图导出可读回（128 行地形 + 1 行以上表头）。
    let path = temp_path("export.txt");
    std::fs::write(&path, cv_headless_map_text(&world)).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text.lines().count(), 128);
    let _ = std::fs::remove_file(&path);
}

/// 直接用与 CLI 相同的字符映射渲染地形（确保导出格式可被消费）。
fn cv_headless_map_text(world: &World) -> String {
    let geo = world.geography();
    let mut s = String::new();
    for y in 0..geo.height {
        for x in 0..geo.width {
            s.push(match geo.terrain[geo.idx(x, y)] {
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
        s.push('\n');
    }
    s
}
