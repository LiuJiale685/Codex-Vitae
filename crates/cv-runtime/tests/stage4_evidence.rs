//! Stage 4 证据采集（默认 `#[ignore]`，人工显式运行并写盘）。
//!
//! 运行：
//! `cargo test -p cv-runtime --test stage4_evidence -- --ignored --nocapture`
//!
//! 输出：`reports/stage-4/artifacts/stage4_evidence.json`

use std::collections::BTreeMap;
use std::time::Instant;

use cv_config::stage4::Stage4Baseline;
use cv_core::TrophicMode;
use cv_runtime::RuntimeConfig;

fn repo_root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn baseline() -> Stage4Baseline {
    Stage4Baseline::from_json(include_str!("../../../config/stage4_baseline.json"))
        .expect("Stage 4 基线必须可解析")
}

#[test]
#[ignore]
fn stage4_evidence() {
    let baseline = baseline();
    let mut world = RuntimeConfig::build_world_stage4(&baseline, Some(12345), Some(300))
        .expect("构建 Stage 4 世界失败");

    // 预热，让消费者/生产者进入各自的行为分支。
    for _ in 0..600 {
        world.tick_once();
    }
    let target = world
        .organisms()
        .iter()
        .find(|o| o.is_alive() && o.trophic_mode() == TrophicMode::Consumer)
        .map(|o| o.id)
        .or_else(|| world.organisms().iter().find(|o| o.is_alive()).map(|o| o.id))
        .expect("世界应至少有一个活体");
    world.set_possession(Some(target)).expect("附身失败");
    for _ in 0..600 {
        world.tick_once();
    }

    let view = cv_bridge::possession_view(&world, Some(target), 64);

    // 原因/意图直方图（来自证据缓冲，不是前端推测）。
    let mut reasons: BTreeMap<String, u64> = BTreeMap::new();
    let mut candidate_reasons: BTreeMap<String, u64> = BTreeMap::new();
    let mut intents: BTreeMap<String, u64> = BTreeMap::new();
    if let Some(buffer) = world.possession().buffer(target.raw()) {
        for record in &buffer.records {
            *reasons.entry(record.reason.as_str().to_string()).or_insert(0) += 1;
            if let Some(candidate) = record.candidate_reason {
                *candidate_reasons
                    .entry(candidate.as_str().to_string())
                    .or_insert(0) += 1;
            }
            *intents.entry(record.intent.as_str().to_string()).or_insert(0) += 1;
        }
    }

    // 只读性：同种子两个世界，一个附身；推进后哈希与事件序列一致。
    let mut watched =
        RuntimeConfig::build_world_stage4(&baseline, Some(12345), Some(160)).unwrap();
    let mut control =
        RuntimeConfig::build_world_stage4(&baseline, Some(12345), Some(160)).unwrap();
    let watched_id = watched
        .organisms()
        .iter()
        .find(|o| o.is_alive())
        .unwrap()
        .id;
    watched.set_possession(Some(watched_id)).unwrap();
    for _ in 0..300 {
        watched.tick_once();
        control.tick_once();
    }

    // 分批推进一致性（降速语义）。
    let mut a = RuntimeConfig::build_world_stage4(&baseline, Some(777), Some(120)).unwrap();
    let mut b = RuntimeConfig::build_world_stage4(&baseline, Some(777), Some(120)).unwrap();
    a.advance(200);
    let mut remaining = 200u64;
    for chunk in [1u64, 7, 13, 2, 600] {
        if remaining == 0 {
            break;
        }
        let n = chunk.min(remaining);
        b.advance(n);
        remaining -= n;
    }

    // 快照续跑（含附身缓冲）。
    let mut resumed_world =
        RuntimeConfig::build_world_stage4(&baseline, Some(888), Some(120)).unwrap();
    let resumed_id = resumed_world
        .organisms()
        .iter()
        .find(|o| o.is_alive())
        .unwrap()
        .id;
    resumed_world.set_possession(Some(resumed_id)).unwrap();
    for _ in 0..120 {
        resumed_world.tick_once();
    }
    let path = std::env::temp_dir()
        .join("codex-vitae-tests")
        .join("stage4-evidence-resume.cvsnap");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    cv_world::snapshot::save_snapshot(&resumed_world, &path).expect("保存快照失败");
    let (mut restored, meta) =
        cv_world::snapshot::load_snapshot(&path).expect("加载快照失败");
    for _ in 0..80 {
        resumed_world.tick_once();
        restored.tick_once();
    }

    // 查询耗时（提交点同款只读投影）。
    let iterations = 1000u32;
    let started = Instant::now();
    for _ in 0..iterations {
        let _ = cv_bridge::possession_view(&world, Some(target), 64);
    }
    let query_avg_ms = started.elapsed().as_secs_f64() * 1000.0 / iterations as f64;

    let report = serde_json::json!({
        "stage": "stage-4",
        "sim_version": cv_core::SIM_VERSION,
        "schema_version": cv_core::SCHEMA_VERSION,
        "snapshot_format_version": cv_world::snapshot::SNAPSHOT_FORMAT_VERSION,
        "seed": 12345,
        "tick": world.tick(),
        "alive": world.organisms().alive_count(),
        "possession": {
            "target": cv_bridge::id_text(target),
            "status": view.status,
            "note": view.note,
            "observation": view.observation,
            "subject": view.subject,
            "current": view.current,
            "target_resolution": view.target,
            "failure_classes": view.failure_classes,
            "history_len": view.history.len(),
            "intent_histogram": intents,
            "reason_histogram": reasons,
            "candidate_reason_histogram": candidate_reasons,
        },
        "read_only": {
            "hash_equal": watched.full_state_hash() == control.full_state_hash(),
            "events_equal": watched.events().records() == control.events().records(),
            "watched_evidence_records": watched
                .possession()
                .buffer(watched_id.raw())
                .map(|b| b.len())
                .unwrap_or(0),
            "tick": watched.tick(),
        },
        "advance_chunking": {
            "ticks": a.tick(),
            "hash_equal": a.full_state_hash() == b.full_state_hash(),
        },
        "snapshot_resume": {
            "format_version": meta.format_version,
            "migrated_from": meta.migrated_from,
            "hash_equal": resumed_world.full_state_hash() == restored.full_state_hash(),
            "buffer_equal": resumed_world.possession().buffer(resumed_id.raw())
                == restored.possession().buffer(resumed_id.raw()),
            "tick": restored.tick(),
        },
        "query_cost": {
            "iterations": iterations,
            "average_ms": query_avg_ms,
        },
    });

    let dir = repo_root().join("reports").join("stage-4").join("artifacts");
    std::fs::create_dir_all(&dir).expect("创建证据目录失败");
    let path = dir.join("stage4_evidence.json");
    std::fs::write(&path, serde_json::to_string_pretty(&report).unwrap())
        .expect("写入证据失败");
    eprintln!("stage4 evidence written to {}", path.display());
}
