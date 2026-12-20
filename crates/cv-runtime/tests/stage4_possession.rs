//! Stage 4 运行时验收：附身命令/查询、查询只读与耗时、倍率不改变 Tick 语义。
//!
//! 证据写盘版本见 `stage4_evidence.rs`（`#[ignore]`）。

use std::time::{Duration, Instant};

use cv_bridge::command::{CommandEnvelope, EngineCommand};
use cv_config::stage4::Stage4Baseline;
use cv_core::OrganismId;
use cv_runtime::{EngineHandle, Query, QueryResponse, RuntimeConfig};

fn baseline() -> Stage4Baseline {
    Stage4Baseline::from_json(include_str!("../../../config/stage4_baseline.json"))
        .expect("Stage 4 基线必须可解析")
}

fn runtime_cfg(baseline: &Stage4Baseline) -> RuntimeConfig {
    let mut cfg = RuntimeConfig::from_stage4_baseline(baseline);
    cfg.start_paused = true;
    cfg.autosave_path = None;
    cfg.autosave_interval_ticks = 0;
    cfg
}

fn first_alive(world: &cv_world::world::World) -> OrganismId {
    world
        .organisms()
        .iter()
        .find(|o| o.is_alive())
        .map(|o| o.id)
        .expect("世界应至少有一个活体")
}

struct Cmd {
    seq: u64,
}

impl Cmd {
    fn new() -> Self {
        Self { seq: 0 }
    }

    fn send(&mut self, engine: &EngineHandle, command: EngineCommand) -> cv_bridge::CommandResult {
        self.seq += 1;
        engine.submit(CommandEnvelope {
            seq: self.seq,
            branch_id: "main".to_string(),
            target_tick: None,
            command,
        })
    }
}

fn diagnostics(engine: &EngineHandle) -> (u64, u64) {
    match engine.query(Query::Diagnostics).response {
        QueryResponse::Json(v) => (
            v.get("full_state_hash").and_then(|h| h.as_u64()).unwrap_or(0),
            v.get("tick").and_then(|t| t.as_u64()).unwrap_or(0),
        ),
        other => panic!("诊断查询返回了意外响应: {other:?}"),
    }
}

#[test]
fn possession_command_and_query_roundtrip() {
    let baseline = baseline();
    let world =
        RuntimeConfig::build_world_stage4(&baseline, Some(51001), Some(80)).expect("构建世界失败");
    let id = first_alive(&world);
    let engine = EngineHandle::spawn(world, runtime_cfg(&baseline)).expect("启动引擎失败");
    let mut cmd = Cmd::new();

    for _ in 0..10 {
        assert!(cmd.send(&engine, EngineCommand::StepOnce).accepted);
    }

    let result = cmd.send(
        &engine,
        EngineCommand::SetPossession {
            id: Some(cv_bridge::id_text(id)),
        },
    );
    assert!(result.accepted, "附身命令应被接受: {result:?}");

    let view = match engine.query(Query::Possession { id: None, limit: Some(16) }).response {
        QueryResponse::Possession(v) => v,
        other => panic!("附身查询返回了意外响应: {other:?}"),
    };
    assert_ne!(view.status, "not_possessed");
    assert_eq!(
        view.subject.as_ref().map(|s| s.id.clone()),
        Some(cv_bridge::id_text(id))
    );
    // 进行中窗口可能还没轮到该个体决策槽位：允许 insufficient_evidence，
    // 但只要出现证据，就不得超过查询 limit。
    assert!(view.history.len() <= 16);

    let invalid = cmd.send(
        &engine,
        EngineCommand::SetPossession {
            id: Some("not-an-id".to_string()),
        },
    );
    assert!(!invalid.accepted);
    assert_eq!(invalid.code, "invalid_payload");

    assert!(cmd.send(&engine, EngineCommand::SetPossession { id: None }).accepted);
    let detached = match engine.query(Query::Possession { id: None, limit: None }).response {
        QueryResponse::Possession(v) => v,
        other => panic!("附身查询返回了意外响应: {other:?}"),
    };
    assert_eq!(detached.status, "not_possessed");
}

/// TEST-POSS-06：查询在提交点执行、只读、耗时可控。
#[test]
fn possession_query_is_read_only_and_cheap() {
    let baseline = baseline();
    let world =
        RuntimeConfig::build_world_stage4(&baseline, Some(51002), Some(80)).expect("构建世界失败");
    let id = first_alive(&world);
    let engine = EngineHandle::spawn(world, runtime_cfg(&baseline)).expect("启动引擎失败");
    let mut cmd = Cmd::new();
    assert!(cmd
        .send(
            &engine,
            EngineCommand::SetPossession {
                id: Some(cv_bridge::id_text(id)),
            },
        )
        .accepted);
    for _ in 0..40 {
        assert!(cmd.send(&engine, EngineCommand::StepOnce).accepted);
    }

    let (hash_before, tick_before) = diagnostics(&engine);
    let iterations = 200u32;
    let started = Instant::now();
    let mut last = None;
    for _ in 0..iterations {
        let result = engine.query(Query::Possession {
            id: None,
            limit: Some(32),
        });
        match result.response {
            QueryResponse::Possession(v) => {
                assert!(v.history.len() <= 32);
                last = Some((v.status, result.query_ms));
            }
            other => panic!("附身查询返回了意外响应: {other:?}"),
        }
    }
    let elapsed = started.elapsed();
    let (hash_after, tick_after) = diagnostics(&engine);
    assert_eq!(hash_before, hash_after, "只读查询不得改变世界状态");
    assert_eq!(tick_before, tick_after, "只读查询不得推进 Tick");
    let avg_ms = elapsed.as_secs_f64() * 1000.0 / iterations as f64;
    assert!(
        avg_ms < 10.0,
        "附身查询平均耗时 {avg_ms:.3} ms 超出预算（查询应在提交点快速返回）"
    );
    let (status, query_ms) = last.expect("至少查询一次");
    assert!(matches!(
        status.as_str(),
        "ok" | "insufficient_evidence" | "organism_dead"
    ));
    assert!(query_ms >= 0.0);
}

/// TEST-010 / TEST-POSS-03：倍率只改推进节奏，不改变 Tick 语义。
#[test]
fn speed_changes_do_not_change_tick_semantics() {
    let baseline = baseline();
    let world_a =
        RuntimeConfig::build_world_stage4(&baseline, Some(51003), Some(100)).expect("构建世界失败");
    let world_b =
        RuntimeConfig::build_world_stage4(&baseline, Some(51003), Some(100)).expect("构建世界失败");
    let id_b = first_alive(&world_b);
    let engine_a = EngineHandle::spawn(world_a, runtime_cfg(&baseline)).expect("启动引擎失败");
    let engine_b = EngineHandle::spawn(world_b, runtime_cfg(&baseline)).expect("启动引擎失败");
    let mut cmd_a = Cmd::new();
    let mut cmd_b = Cmd::new();

    // B 附身，证明观察通道不改变对齐结果。
    assert!(cmd_b
        .send(
            &engine_b,
            EngineCommand::SetPossession {
                id: Some(cv_bridge::id_text(id_b)),
            },
        )
        .accepted);

    let speeds = [100.0f64, 1.0, 50.0, 5.0, 10.0];
    for i in 0..40 {
        assert!(cmd_a.send(&engine_a, EngineCommand::StepOnce).accepted);
        if i % 5 == 0 {
            let speed = speeds[(i / 5) % speeds.len()];
            assert!(cmd_b
                .send(&engine_b, EngineCommand::SetSpeed { multiplier: speed })
                .accepted);
        }
        assert!(cmd_b.send(&engine_b, EngineCommand::StepOnce).accepted);
    }

    let (hash_a, tick_a) = diagnostics(&engine_a);
    let (hash_b, tick_b) = diagnostics(&engine_b);
    assert_eq!(tick_a, tick_b);
    assert_eq!(
        hash_a, hash_b,
        "倍率与附身都不得改变相同 Tick 区间后的世界状态"
    );
    // 状态查询本身有 5 秒超时；这里只在末尾等待一次，避免误报。
    std::thread::sleep(Duration::from_millis(10));
}
