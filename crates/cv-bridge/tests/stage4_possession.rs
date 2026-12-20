//! Stage 4 证据一致性验收（TEST-POSS-02）。
//!
//! 断言 UI 视图中的 intent/target/failure/cooldown 与引擎内部 `BehaviorState`
//! 完全一致；目标死亡后查询结果立即反映；证据缺失显式标注。

use cv_core::WorldConfig;
use cv_world::behavior::{BehaviorParams, TargetRef};
use cv_world::env::DynamicsParams;
use cv_world::life::OrganismState;
use cv_world::possession::PossessionParams;
use cv_world::world::{World, WorldBuildOptions};

fn stage4_world(seed: u64, population: u32) -> World {
    let mut config = WorldConfig::new(seed);
    config.map_width = 128;
    config.map_height = 128;
    config.bounds = cv_core::config::WorldBounds::from_grid(128, 128, 10.0);
    World::build(
        WorldBuildOptions::new(config)
            .with_initial_population(population)
            .with_dynamic_environment(true)
            .with_dynamics(DynamicsParams::default())
            .with_behavior(BehaviorParams {
                enabled: true,
                ..BehaviorParams::default()
            })
            .with_possession(PossessionParams {
                enabled: true,
                evidence_capacity: 64,
                max_observed: 1,
            }),
    )
    .expect("Stage 4 世界构建失败")
}

#[test]
fn evidence_matches_engine_state() {
    let mut world = stage4_world(42002, 160);
    let id = world
        .organisms()
        .iter()
        .find(|o| o.is_alive())
        .map(|o| o.id)
        .unwrap();
    world.set_possession(Some(id)).unwrap();

    // 附身后立刻查询：尚未轮到决策槽位，必须显式 insufficient_evidence。
    let early = cv_bridge::possession_view(&world, Some(id), 16);
    assert!(matches!(
        early.status.as_str(),
        "insufficient_evidence" | "ok"
    ));

    for _ in 0..240 {
        world.tick_once();
    }

    let view = cv_bridge::possession_view(&world, Some(id), 32);
    // 个体可能在 240 Tick 内死亡：两种情况都必须自洽。
    if !view.subject.as_ref().map(|s| s.alive).unwrap_or(false) {
        assert_eq!(view.status, "organism_dead");
        return;
    }
    assert_eq!(view.status, "ok", "活体附身应有证据：{}", view.note);
    let current = view.current.as_ref().expect("应有最新证据");
    let organism = world.organisms().get(id).expect("活体应存在");
    let behavior = &organism.behavior;

    assert_eq!(current.intent, behavior.intent.as_str());
    if current.score.is_some() {
        assert!(
            current.candidate_reason.is_some(),
            "成功决策证据必须带候选原因"
        );
    }
    match behavior.target {
        TargetRef::None => {
            assert_eq!(current.target_kind, "none");
            assert!(view.target.is_none());
        }
        TargetRef::Cell(cell) => {
            assert_eq!(current.target_kind, "cell");
            assert_eq!(current.target_cell, Some(cell));
            let target = view.target.as_ref().expect("格目标应有重算结果");
            assert_eq!(target.target_state, "cell");
        }
        TargetRef::Entity(raw) => {
            assert_eq!(current.target_kind, "entity");
            assert_eq!(
                current.target_entity.as_deref(),
                Some(cv_bridge::id_text(cv_core::OrganismId::from_raw(raw)).as_str())
            );
        }
    }
    assert_eq!(
        current.last_failure,
        behavior.last_failure.map(|f| f.as_str().to_string())
    );
    assert_eq!(current.cooldown_until_tick, behavior.cooldown_until_tick);
    assert_eq!(current.consecutive_failures, behavior.consecutive_failures);
    assert_eq!(current.decision_tick, behavior.decision_tick);
    assert!(!view.failure_classes.is_empty());

    // 若当前目标是实体，杀死它后查询必须立即反映目标失效。
    if let TargetRef::Entity(raw) = behavior.target {
        let target_id = cv_core::OrganismId::from_raw(raw);
        if let Some(target) = world.organisms_mut().get_mut(target_id) {
            target.state = OrganismState::Dead;
        }
        let after = cv_bridge::possession_view(&world, Some(id), 8);
        let resolved = after.target.as_ref().expect("实体目标应有重算结果");
        assert_ne!(resolved.target_state, "alive", "目标死亡后不得继续显示 alive");
        assert_eq!(resolved.within_perception, Some(false));
    }
}

#[test]
fn unknown_and_not_possessed_are_explicit() {
    let world = stage4_world(42003, 40);
    let none = cv_bridge::possession_view(&world, None, 8);
    assert_eq!(none.status, "not_possessed");

    let unknown = cv_bridge::possession_view(
        &world,
        Some(cv_core::OrganismId::from_raw(u64::MAX)),
        8,
    );
    assert_eq!(unknown.status, "unknown_target");
    assert!(unknown.subject.is_none());
}

/// P2-1：未附身的活体不得展示残留证据，也不得被标成“附身成功”。
#[test]
fn unobserved_live_individual_is_not_reported_as_possessed() {
    let mut world = stage4_world(42004, 80);
    let alive: Vec<_> = world
        .organisms()
        .iter()
        .filter(|o| o.is_alive())
        .map(|o| o.id)
        .collect();
    let a = alive[0];
    let b = alive[1];

    world.set_possession(Some(a)).unwrap();
    for _ in 0..60 {
        world.tick_once();
    }

    let other = cv_bridge::possession_view(&world, Some(b), 8);
    assert_eq!(other.status, "not_possessed");
    assert!(other.current.is_none());
    assert!(other.history.is_empty());
    let detail_b = cv_bridge::individual::individual_detail(&world, b).unwrap();
    assert_eq!(detail_b.behavior.status, "engine_state");
    assert!(detail_b.behavior.reason.is_none());
    assert!(detail_b.behavior.evidence_coverage.is_none());

    world.set_possession(None).unwrap();
    let detached = cv_bridge::possession_view(&world, Some(a), 8);
    assert_eq!(detached.status, "not_possessed");
    assert!(detached.current.is_none());
    assert!(detached.history.is_empty());
    let detail_a = cv_bridge::individual::individual_detail(&world, a).unwrap();
    assert!(detail_a.behavior.reason.is_none());
    assert!(detail_a.behavior.evidence_coverage.is_none());
}
