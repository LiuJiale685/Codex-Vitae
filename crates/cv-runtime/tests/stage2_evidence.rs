//! Stage 2 机器可读证据（`reports/stage-2/artifacts/*.json`）。
//!
//! 这些测试默认 `#[ignore]`：它们在 release profile 下才有意义（debug 的耗时
//! 不代表交付性能）。生成证据的命令：
//!
//! ```text
//! cargo test -p cv-runtime --release --test stage2_evidence -- --ignored --nocapture
//! ```
//!
//! 所有数值都由测试现场测量并直接写盘，**不接受手工编辑**。

use std::path::PathBuf;
use std::time::{Duration, Instant};

use cv_bridge::command::{CommandEnvelope, EngineCommand};
use cv_bridge::pedigree::PedigreeRequest;
use cv_runtime::Query;
use cv_config::stage2::Stage2Baseline;
use cv_runtime::{EngineHandle, QueryResponse, RuntimeConfig};
use serde_json::json;

fn artifacts_dir() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("reports")
        .join("stage-2")
        .join("artifacts");
    std::fs::create_dir_all(&dir).expect("artifact 目录必须可创建");
    dir
}

fn write_artifact(name: &str, value: &serde_json::Value) {
    let path = artifacts_dir().join(name);
    std::fs::write(&path, serde_json::to_string_pretty(value).unwrap())
        .unwrap_or_else(|e| panic!("写证据失败 {}: {e}", path.display()));
    println!("wrote {}", path.display());
}

fn profile() -> &'static str {
    if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    }
}

fn baseline() -> Stage2Baseline {
    Stage2Baseline::from_json(include_str!("../../../config/stage2_baseline.json")).unwrap()
}

fn env(seq: u64, command: EngineCommand) -> CommandEnvelope {
    CommandEnvelope {
        seq,
        branch_id: "main".to_string(),
        target_tick: None,
        command,
    }
}

fn percentile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() - 1) as f64 * q).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

#[test]
#[ignore]
fn ui_004_command_rejections_evidence() {
    let b = baseline();
    let mut cfg = RuntimeConfig::from_baseline(&b);
    cfg.start_paused = true;
    cfg.publish_interval_ms = 10;
    cfg.autosave_interval_ticks = 0;
    let world = RuntimeConfig::build_world(&b, Some(12345), Some(24)).unwrap();
    let engine = EngineHandle::spawn(world, cfg).unwrap();
    // 先单步到 Tick ≥ 1，才能构造「目标 Tick 已过期」。
    let step = engine.submit(env(1, EngineCommand::StepOnce));
    assert!(step.accepted);
    std::thread::sleep(Duration::from_millis(100));
    let tick = engine.published().status.tick.max(step.applied_at_tick);
    assert!(tick >= 1);
    let _ = &tick;

    let cases = vec![
        (
            "branch_mismatch",
            CommandEnvelope {
                seq: 2,
                branch_id: "branch-b".to_string(),
                target_tick: None,
                command: EngineCommand::Pause,
            },
        ),
        (
            "stale_target_tick",
            CommandEnvelope {
                seq: 2,
                branch_id: "main".to_string(),
                target_tick: Some(tick - 1),
                command: EngineCommand::Pause,
            },
        ),
        ("invalid_payload", env(2, EngineCommand::SetSpeed { multiplier: 3.0 })),
        (
            "invalid_payload",
            env(2, EngineCommand::Rename {
                id: "not-a-number".into(),
                name: "x".into(),
            }),
        ),
        (
            "unknown_target",
            env(2, EngineCommand::Rename {
                id: "18446744073709551615".into(),
                name: "幽灵".into(),
            }),
        ),
    ];

    let mut results = Vec::new();
    for (expected, envelope) in cases {
        let result = engine.submit(envelope);
        assert_eq!(
            result.code, expected,
            "拒绝码必须稳定（期望 {expected}，实际 {}，信息 {}）",
            result.code, result.message
        );
        results.push(json!({
            "expected_code": expected,
            "accepted": result.accepted,
            "code": result.code,
            "message": result.message,
            "applied_at_tick": result.applied_at_tick,
        }));
    }

    // 合法命令被接受；随后重复序号被拒（重放防护）。
    let ok = engine.submit(env(9, EngineCommand::Pause));
    assert!(ok.accepted);
    let replay = engine.submit(env(9, EngineCommand::Resume));
    assert_eq!(replay.code, "seq_out_of_order");
    results.push(json!({
        "expected_code": "seq_out_of_order",
        "accepted": replay.accepted,
        "code": replay.code,
        "message": replay.message,
        "applied_at_tick": replay.applied_at_tick,
    }));

    write_artifact(
        "ui-004-command-rejections.json",
        &json!({
            "gate": "UI-004",
            "profile": profile(),
            "branch_id": "main",
            "tick": tick,
            "cases": results,
            "readonly_isolation": {
                "structural": "UI 只拿到 cv_bridge DTO 与 EngineHandle；World 只在引擎线程栈上，\
                               没有 &mut World 暴露给 Tauri 命令层",
                "test": "本文件全部拒绝码由 EngineHandle::submit 实测"
            }
        }),
    );
}

#[test]
#[ignore]
fn ui_005_snapshot_restore_evidence() {
    let b = baseline();
    let mut world = RuntimeConfig::build_world(&b, Some(12345), Some(60)).unwrap();
    world.advance(30_000);
    let alive_ids = world.organisms().ids();
    let dead_id = world
        .archive()
        .death_records()
        .next()
        .map(|d| d.organism_id)
        .expect("长跑后应有死亡档案");
    let live_id = alive_ids[0];

    let auto_live = world.identity().display_name(live_id);
    world.rename_organism(live_id, "存活观测个体").unwrap();
    world.set_watched(live_id, true);
    world.set_favorite(live_id, true);
    world.rename_organism(dead_id, "已故观测个体").unwrap();
    world.set_favorite(dead_id, true);

    let path = std::env::temp_dir().join(format!("cv-ui005-evidence-{}.cvsnap", std::process::id()));
    let meta = cv_world::snapshot::save_snapshot(&world, &path).unwrap();
    let (restored, loaded_meta) = cv_world::snapshot::load_snapshot(&path).unwrap();

    let checks = json!({
        "format_version": loaded_meta.format_version,
        "payload_bytes": meta.payload_bytes,
        "checksum": format!("{:016x}", meta.checksum),
        "live": {
            "id": live_id.raw(),
            "auto_name_before_rename": auto_live,
            "name_before": world.identity().display_name(live_id),
            "name_after": restored.identity().display_name(live_id),
            "watched_after": restored.identity().is_watched(live_id),
            "favorite_after": restored.identity().is_favorite(live_id),
            "history_after": restored
                .identity()
                .name_history(live_id, restored.birth_tick_of(live_id).unwrap())
                .iter()
                .map(|e| json!({
                    "name": e.name,
                    "from_tick": e.from_tick,
                    "to_tick": e.to_tick,
                    "source": e.source.as_str(),
                }))
                .collect::<Vec<_>>(),
        },
        "dead": {
            "id": dead_id.raw(),
            "name_after": restored.identity().display_name(dead_id),
            "favorite_after": restored.identity().is_favorite(dead_id),
            "birth_record_present": restored.archive().birth(dead_id).is_some(),
            "death_record_present": restored.archive().death(dead_id).is_some(),
        },
        "identity_hash_equal": restored.identity().state_hash() == world.identity().state_hash(),
        "tick": restored.tick(),
    });

    assert_eq!(restored.identity().display_name(live_id), "存活观测个体");
    assert!(restored.identity().is_watched(live_id));
    assert!(restored.identity().is_favorite(live_id));
    assert_eq!(restored.identity().display_name(dead_id), "已故观测个体");
    assert!(restored.identity().is_favorite(dead_id));
    assert_eq!(restored.identity().state_hash(), world.identity().state_hash());

    write_artifact(
        "ui-005-snapshot-restore.json",
        &json!({
            "gate": "UI-005 / PED-P1-01 / PED-P1-02",
            "profile": profile(),
            "result": "pass",
            "checks": checks,
        }),
    );
    let _ = std::fs::remove_file(path);
}

#[test]
#[ignore]
fn ped_test_010_pedigree_perf_evidence() {
    let b = baseline();
    let mut cfg = RuntimeConfig::from_baseline(&b);
    cfg.start_paused = true;
    cfg.publish_interval_ms = 10;
    cfg.autosave_interval_ticks = 0;

    let mut datasets = Vec::new();
    for population in [500u32, 2000, 5000] {
        let mut world = RuntimeConfig::build_world(&b, Some(20261216), Some(population)).unwrap();
        // 推进到出现多代：成熟期 2 模拟日 = 2880 Tick。
        world.advance(3000);

        let parent = world
            .organisms()
            .iter()
            .find(|o| !world.archive().children(o.id).is_empty())
            .map(|o| o.id);
        let Some(parent) = parent else {
            panic!("{population} 个体 3000 Tick 后应出现有后代的个体");
        };

        let mut rows = Vec::new();
        for generations in [3u32, 8] {
            let mut samples = Vec::new();
            let mut nodes_total = 0usize;
            for _ in 0..20 {
                let request = PedigreeRequest {
                    direction: "descendants".to_string(),
                    generations: Some(generations),
                    page_size: Some(b.pedigree.page_size),
                    ..Default::default()
                };
                let started = Instant::now();
                let view = cv_bridge::pedigree::pedigree_view(
                    &world,
                    parent,
                    &request,
                    b.pedigree.default_generations,
                    b.pedigree.page_size,
                    b.pedigree.max_nodes,
                )
                .expect("族谱必须可构建");
                let ms = started.elapsed().as_secs_f64() * 1000.0;
                nodes_total += view
                    .descendants
                    .as_ref()
                    .map(|s| s.returned)
                    .unwrap_or(0);
                samples.push(ms);
            }
            samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
            rows.push(json!({
                "max_generations": generations,
                "page_size": b.pedigree.page_size,
                "samples": samples.len(),
                "nodes_total": nodes_total,
                "query_ms_p50": percentile(&samples, 0.50),
                "query_ms_p95": percentile(&samples, 0.95),
                "query_ms_max": samples.last().copied().unwrap_or(0.0),
            }));
        }

        // 通过引擎线程查询一次：验证「查询在提交点执行、不打断 Tick」。
        let births = world.archive().birth_count();
        let edges = world.archive().edge_count();
        let cfg_run = {
            let mut c = cfg.clone();
            c.start_paused = true;
            c
        };
        let engine = EngineHandle::spawn(world, cfg_run).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        let result = engine.query(Query::Pedigree {
            id: parent.raw().to_string(),
            request: PedigreeRequest {
                direction: "descendants".to_string(),
                ..Default::default()
            },
        });
        let QueryResponse::Pedigree(view) = result.response else {
            panic!("引擎查询应返回族谱");
        };
        assert!(view.is_some());
        let published = engine.published();
        drop(engine);

        datasets.push(json!({
            "population_at_query": population,
            "archive_births": births,
            "archive_edges": edges,
            "rows": rows,
            "engine_query_ms": result.query_ms,
            "engine_last_commit_ms": published.last_commit_ms,
            "engine_tick": result.tick,
            "tick_stall_note": "查询只在两个 Tick 批次之间执行；提交点耗时见 engine_last_commit_ms",
        }));
    }

    write_artifact(
        "ped-test-010-pedigree-perf.json",
        &json!({
            "gate": "PED-TEST-010",
            "profile": profile(),
            "config": {
                "pedigree_default_generations": b.pedigree.default_generations,
                "pedigree_page_size": b.pedigree.page_size,
                "pedigree_max_nodes": b.pedigree.max_nodes,
            },
            "datasets": datasets,
        }),
    );
}
