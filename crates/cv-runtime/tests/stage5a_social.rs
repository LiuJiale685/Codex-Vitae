//! Stage 5A 运行时验收：社会查询只读、口径完整、配置可加载。
//!
//! 证据写盘版本见 `stage5a_evidence.rs`（`#[ignore]`）。

use std::time::Instant;

use cv_bridge::command::{CommandEnvelope, EngineCommand};
use cv_config::stage5a::Stage5ABaseline;
use cv_core::OrganismId;
use cv_runtime::{EngineHandle, Query, QueryResponse, RuntimeConfig};

fn baseline() -> Stage5ABaseline {
    Stage5ABaseline::from_json(include_str!("../../../config/stage5a_baseline.json"))
        .expect("Stage 5A 基线必须可解析")
}

fn runtime_cfg(baseline: &Stage5ABaseline) -> RuntimeConfig {
    let mut cfg = RuntimeConfig::from_stage5a_baseline(baseline);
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
fn stage5a_world_enables_social_and_query_roundtrip() {
    let baseline = baseline();
    assert!(baseline.social.enabled, "Stage 5A 基线应开启社会生态");
    let world = RuntimeConfig::build_world_stage5a(&baseline, Some(54_001), Some(80))
        .expect("构建世界失败");
    assert!(world.social_params().enabled);
    let id = first_alive(&world);
    let engine = EngineHandle::spawn(world, runtime_cfg(&baseline)).expect("启动引擎失败");

    // 推进少量 Tick（真实生活史下尚未成熟，不应伪造关系）。
    for seq in 1..=20u64 {
        let result = engine.submit(CommandEnvelope {
            seq,
            branch_id: "main".to_string(),
            target_tick: None,
            command: EngineCommand::StepOnce,
        });
        assert!(result.accepted);
    }

    let view = match engine
        .query(Query::Social {
            id: cv_bridge::id_text(id),
            limit: Some(16),
        })
        .response
    {
        QueryResponse::Social(v) => v.expect("活体应有社会视图"),
        other => panic!("社会查询返回了意外响应: {other:?}"),
    };
    assert_eq!(view.status, "engine_state");
    assert!(view.traits.is_some(), "启用社会时必须返回性状档");
    assert!(view.current_bonds.is_empty(), "未成熟个体不应有纽带");
    assert_eq!(
        view.count_basis.get("reproduction_events").map(|s| s.as_str()),
        Some("per_batch")
    );
    assert_eq!(view.stats.count_basis, "per_window");

    let window = match engine.query(Query::SocialWindow).response {
        QueryResponse::SocialWindow(v) => v,
        other => panic!("社会窗口查询返回了意外响应: {other:?}"),
    };
    assert_eq!(window.count_basis, "per_window");
    // 真实生活史下 20 Tick 尚无成熟个体：采样必须为 0 且覆盖率显式不足，
    // 不得用 0 冒充“已测量为没有社会行为”。
    assert_eq!(window.samples, 0);
    assert_eq!(window.coverage_state, "insufficient_evidence");
}

/// 只读：社会查询不改变世界哈希、不推进 Tick，且重复调用耗时可控。
#[test]
fn social_query_is_read_only_and_cheap() {
    let baseline = baseline();
    let world = RuntimeConfig::build_world_stage5a(&baseline, Some(54_002), Some(60))
        .expect("构建世界失败");
    let id = first_alive(&world);
    let engine = EngineHandle::spawn(world, runtime_cfg(&baseline)).expect("启动引擎失败");

    let (hash_before, tick_before) = diagnostics(&engine);
    let iterations = 200u32;
    let started = Instant::now();
    for _ in 0..iterations {
        match engine
            .query(Query::Social {
                id: cv_bridge::id_text(id),
                limit: Some(8),
            })
            .response
        {
            QueryResponse::Social(Some(v)) => assert_eq!(v.status, "engine_state"),
            other => panic!("社会查询返回了意外响应: {other:?}"),
        }
        let _ = engine.query(Query::SocialWindow);
    }
    let elapsed = started.elapsed();
    let (hash_after, tick_after) = diagnostics(&engine);
    assert_eq!(hash_before, hash_after, "只读查询不得改变世界状态");
    assert_eq!(tick_before, tick_after, "只读查询不得推进 Tick");
    let avg_ms = elapsed.as_secs_f64() * 1000.0 / (iterations as f64 * 2.0);
    assert!(
        avg_ms < 10.0,
        "社会查询平均耗时 {avg_ms:.3} ms 超出预算（应在提交点快速返回）"
    );
}

#[test]
fn stage5a_config_rejects_missing_social_section() {
    let text = include_str!("../../../config/stage4_baseline.json");
    let err = Stage5ABaseline::from_json(text).expect_err("Stage 4 基线缺少 social 段，应被拒绝");
    assert!(!err.is_empty());
}
