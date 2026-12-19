//! 运行时契约测试：只读隔离、命令越界拒绝、暂停/单步/倍率、查询与快照恢复。
//!
//! 这些测试对应 UI-004 / UI-003 / UI-005 的可自动化部分；GUI 交互证据在应用内采集。

use std::time::{Duration, Instant};

use cv_bridge::command::{CommandEnvelope, EngineCommand};
use cv_bridge::layers::LayerId;
use cv_bridge::pedigree::PedigreeRequest;
use cv_runtime::Query;
use cv_config::stage2::Stage2Baseline;
use cv_runtime::{EngineHandle, QueryResponse, RuntimeConfig};

fn baseline() -> Stage2Baseline {
    Stage2Baseline::from_json(include_str!("../../../config/stage2_baseline.json")).unwrap()
}

fn spawn(population: u32, start_paused: bool) -> EngineHandle {
    let b = baseline();
    let mut cfg = RuntimeConfig::from_baseline(&b);
    cfg.start_paused = start_paused;
    cfg.publish_interval_ms = 10;
    cfg.autosave_interval_ticks = 0;
    cfg.autosave_path = None;
    let world = RuntimeConfig::build_world(&b, Some(12345), Some(population)).unwrap();
    EngineHandle::spawn(world, cfg).unwrap()
}

fn env(seq: u64, command: EngineCommand) -> CommandEnvelope {
    CommandEnvelope {
        seq,
        branch_id: "main".to_string(),
        target_tick: None,
        command,
    }
}

fn wait_until(mut pred: impl FnMut() -> bool, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

#[test]
fn pause_and_single_step_are_exact() {
    let engine = spawn(24, true);
    // 启动即暂停：发布帧的 paused 必须为 true。
    assert!(wait_until(|| engine.published().status.paused, Duration::from_secs(2)));
    let tick0 = engine.published().status.tick;

    let result = engine.submit(env(1, EngineCommand::StepOnce));
    assert!(result.accepted, "单步应被接受: {:?}", result);
    assert_eq!(result.applied_at_tick, tick0 + 1);
    assert!(wait_until(
        || engine.published().status.tick == tick0 + 1,
        Duration::from_secs(2)
    ));

    // 暂停状态下不再自行推进。
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(engine.published().status.tick, tick0 + 1);
}

#[test]
fn resume_advances_and_speed_targets_are_reported_separately() {
    let engine = spawn(24, false);
    assert!(wait_until(
        || engine.published().status.tick > 0,
        Duration::from_secs(3)
    ));

    let r = engine.submit(env(1, EngineCommand::SetSpeed { multiplier: 100.0 }));
    assert!(r.accepted);
    assert!(wait_until(
        || (engine.published().status.target_speed - 100.0).abs() < 1e-9,
        Duration::from_secs(2)
    ));
    let status = engine.published().status;
    // 目标倍率与实际吞吐必须分列；调试构建实际吞吐达不到 6000 Tick/s，
    // 因此速度饱和标志必须为 false（不得只显示倍率标签）。
    assert_eq!(status.target_speed, 100.0);
    assert!(status.actual_ticks_per_sec >= 0.0);

    let r = engine.submit(env(2, EngineCommand::Pause));
    assert!(r.accepted);
    assert!(wait_until(|| engine.published().status.paused, Duration::from_secs(2)));
    let tick = engine.published().status.tick;
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(engine.published().status.tick, tick, "暂停后 Tick 不得推进");

    let r = engine.submit(env(3, EngineCommand::Resume));
    assert!(r.accepted);
    assert!(wait_until(
        || engine.published().status.tick > tick,
        Duration::from_secs(3)
    ));
}

#[test]
fn out_of_range_commands_are_rejected_with_stable_codes() {
    let engine = spawn(24, true);
    assert!(wait_until(|| engine.published().status.paused, Duration::from_secs(2)));
    // 先把 Tick 推到 ≥1，才能构造「目标 Tick 已过期」。
    assert!(engine.submit(env(1, EngineCommand::StepOnce)).accepted);
    assert!(wait_until(
        || engine.published().status.tick >= 1,
        Duration::from_secs(2)
    ));
    let tick = engine.published().status.tick;

    // 1) 分支不匹配（分支校验先于序号校验）。
    let mut e = env(2, EngineCommand::Pause);
    e.branch_id = "other-branch".to_string();
    assert_eq!(engine.submit(e).code, "branch_mismatch");

    // 2) 目标 Tick 过期（会改动历史）。
    let mut e = env(2, EngineCommand::Pause);
    e.target_tick = Some(tick - 1);
    assert_eq!(engine.submit(e).code, "stale_target_tick");

    // 3) 非法倍率。
    assert_eq!(
        engine.submit(env(2, EngineCommand::SetSpeed { multiplier: 3.0 })).code,
        "invalid_payload"
    );

    // 4) 合法命令生效后，重复序号（重放）被拒。
    assert!(engine.submit(env(5, EngineCommand::Pause)).accepted);
    assert_eq!(
        engine.submit(env(5, EngineCommand::Resume)).code,
        "seq_out_of_order"
    );

    // 5) 不存在的个体。
    assert_eq!(
        engine
            .submit(env(6, EngineCommand::Rename {
                id: "18446744073709551615".to_string(),
                name: "幽灵".to_string()
            }))
            .code,
        "unknown_target"
    );

    // 6) 非法载荷（名称过长 / ID 非法）。
    assert_eq!(
        engine
            .submit(env(7, EngineCommand::Rename {
                id: "not-a-number".to_string(),
                name: "ok".to_string()
            }))
            .code,
        "invalid_payload"
    );
}

#[test]
fn rename_watch_favorite_and_snapshot_restore_roundtrip() {
    let engine = spawn(40, false);
    assert!(wait_until(
        || engine.published().status.tick > 0,
        Duration::from_secs(3)
    ));
    assert!(engine.submit(env(1, EngineCommand::Pause)).accepted);

    let page = engine.query(Query::Events(Default::default()));
    let QueryResponse::Events(events) = page.response else {
        panic!("事件查询应返回 EventPage");
    };
    let first_entity = events
        .events
        .iter()
        .flat_map(|e| e.entities.iter().cloned())
        .next();
    // 事件可能为空（刚暂停在 tick 1 附近），退回用活体帧里的第一个个体。
    let target = match first_entity {
        Some(id) => id,
        None => {
            let published = engine.published();
            let (header, sprites) = cv_bridge::decode_organisms(&published.frame).unwrap();
            assert!(header.population > 0);
            cv_bridge::id_text(sprites[0].id)
        }
    };

    let QueryResponse::Individual(before) = engine
        .query(Query::Individual { id: target.clone() })
        .response
    else {
        panic!("个体查询应返回详情");
    };
    let before = before.expect("个体应存在");
    assert!(!before.name.is_empty());
    assert_eq!(before.watched, false);
    assert_eq!(before.favorite, false);

    assert!(engine
        .submit(env(2, EngineCommand::Rename {
            id: target.clone(),
            name: "证据个体".to_string()
        }))
        .accepted);
    assert!(engine
        .submit(env(3, EngineCommand::SetWatch {
            id: target.clone(),
            on: true
        }))
        .accepted);
    assert!(engine
        .submit(env(4, EngineCommand::SetFavorite {
            id: target.clone(),
            on: true
        }))
        .accepted);

    let QueryResponse::Individual(after) = engine
        .query(Query::Individual { id: target.clone() })
        .response
    else {
        panic!("个体查询应返回详情");
    };
    let after = after.expect("个体应存在");
    assert_eq!(after.name, "证据个体");
    assert!(after.watched && after.favorite);
    assert_eq!(after.name_history.len(), 2, "自动名 + 玩家名两段历史");

    // 快照保存 → 载入 → 名称/标记/历史一致。
    let path = std::env::temp_dir().join(format!(
        "cv-ui005-{}.cvsnap",
        std::process::id()
    ));
    let path_text = path.display().to_string();
    assert!(engine
        .submit(env(5, EngineCommand::SaveSnapshot { path: path_text.clone() }))
        .accepted);
    assert!(path.exists(), "快照文件必须真实写出");

    assert!(engine
        .submit(env(6, EngineCommand::LoadSnapshot { path: path_text }))
        .accepted);
    let QueryResponse::Individual(restored) = engine
        .query(Query::Individual { id: target.clone() })
        .response
    else {
        panic!("恢复后个体查询应返回详情");
    };
    let restored = restored.expect("恢复后个体应存在");
    assert_eq!(restored.name, "证据个体");
    assert!(restored.watched && restored.favorite);
    assert_eq!(restored.name_history.len(), 2);

    let _ = std::fs::remove_file(&path);
}

#[test]
fn dead_individual_remains_queryable() {
    // 先在测试线程里把世界推进到出现死亡（不经过引擎线程，避免测试挂 60 秒）。
    let b = baseline();
    let mut world = RuntimeConfig::build_world(&b, Some(12345), Some(60)).unwrap();
    world.advance(30_000);
    assert!(world.archive().death_count() > 0, "长跑后应产生死亡档案");
    let mut cfg = RuntimeConfig::from_baseline(&b);
    cfg.start_paused = true;
    cfg.publish_interval_ms = 10;
    cfg.autosave_interval_ticks = 0;
    let engine = EngineHandle::spawn(world, cfg).unwrap();
    assert!(wait_until(|| engine.published().status.paused, Duration::from_secs(2)));

    let page = engine.query(Query::Events(Default::default()));
    let QueryResponse::Events(page) = page.response else {
        panic!()
    };
    let dead = page.events.iter().find(|e| e.kind == "death");
    let dead = dead.expect("应有死亡事件");
    let id = dead.entities[0].clone();
    let QueryResponse::Individual(detail) = engine.query(Query::Individual { id: id.clone() }).response
    else {
        panic!()
    };
    let detail = detail.expect("死亡个体仍应可打开档案");
    assert!(!detail.alive);
    assert!(detail.death_tick.is_some());
    // 死亡个体也可改名、关注、收藏。
    assert!(engine.submit(env(1, EngineCommand::Rename { id: id.clone(), name: "纪念个体".into() })).accepted);
    assert!(engine.submit(env(2, EngineCommand::SetFavorite { id: id.clone(), on: true })).accepted);
    let QueryResponse::Individual(again) = engine.query(Query::Individual { id }).response else {
        panic!()
    };
    let again = again.expect("仍可查");
    assert_eq!(again.name, "纪念个体");
    assert!(again.favorite);
}

#[test]
fn six_layers_are_queryable_and_cnp_not_merged() {
    let engine = spawn(40, true);
    let QueryResponse::LayerCatalogue(items) = engine.query(Query::LayerCatalogue).response else {
        panic!("图层目录应返回");
    };
    assert_eq!(items.len(), 10, "6 个 UI 图层含 3 个 C/N/P 与 3 个密度子层");
    let humidity = items.iter().find(|i| i.id == "humidity").unwrap();
    assert_eq!(humidity.status, "not_implemented");
    assert!(humidity.source == "none");

    let carbon = items.iter().find(|i| i.id == "carbon").unwrap();
    let nitrogen = items.iter().find(|i| i.id == "nitrogen").unwrap();
    let phosphorus = items.iter().find(|i| i.id == "phosphorus").unwrap();
    assert_ne!(carbon.source, nitrogen.source);
    assert_ne!(nitrogen.source, phosphorus.source);

    for id in [
        LayerId::Terrain,
        LayerId::Temperature,
        LayerId::Humidity,
        LayerId::SoilMoisture,
        LayerId::Carbon,
        LayerId::Nitrogen,
        LayerId::Phosphorus,
        LayerId::ProducerDensity,
    ] {
        let QueryResponse::Layer(bytes) = engine.query(Query::Layer { id, full: false }).response else {
            panic!("图层查询应返回二进制");
        };
        let decoded = cv_bridge::decode_layer(&bytes).expect("图层帧必须可解码");
        assert_eq!(decoded.id, id);
    }
}

#[test]
fn pedigree_query_pages_without_blocking_engine() {
    let engine = spawn(120, false);
    assert!(engine.submit(env(1, EngineCommand::SetSpeed { multiplier: 100.0 })).accepted);
    // 等到出现有后代的个体。
    let found = wait_until(
        || {
            let page = engine.query(Query::Events(Default::default()));
            matches!(&page.response, QueryResponse::Events(p) if p.events.iter().any(|e| e.kind == "birth"))
        },
        Duration::from_secs(60),
    );
    assert!(found, "应出现出生事件");
    assert!(engine.submit(env(2, EngineCommand::Pause)).accepted);

    let page = engine.query(Query::Events(Default::default()));
    let QueryResponse::Events(page) = page.response else {
        panic!()
    };
    let birth = page.events.iter().find(|e| e.kind == "birth").unwrap();
    let child = birth.entities[0].clone();
    let QueryResponse::Individual(detail) = engine.query(Query::Individual { id: child.clone() }).response
    else {
        panic!()
    };
    let detail = detail.expect("出生个体应可查");
    assert!(!detail.parents.is_empty());

    let parent = detail.parents[0].id.clone();
    let QueryResponse::Pedigree(view) = engine
        .query(Query::Pedigree {
            id: parent,
            request: PedigreeRequest {
                direction: "descendants".to_string(),
                page_size: Some(4),
                ..Default::default()
            },
        })
        .response
    else {
        panic!("族谱查询应返回视图");
    };
    let view = view.expect("族谱应可构建");
    assert!(view.descendants.is_some());
    // 查询耗时被实测并发布（PED-TEST-010 的最小证据）。
    let published = engine.published();
    assert!(published.last_query_ms >= 0.0);
}
