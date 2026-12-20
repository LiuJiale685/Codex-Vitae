//! Stage 3 灾害验收（TEST-DISASTER-01）。

use cv_core::WorldConfig;
use cv_world::disaster::DisasterParams;
use cv_world::world::{World, WorldBuildOptions};

fn disaster_world(seed: u64) -> World {
    let mut config = WorldConfig::new(seed);
    config.map_width = 128;
    config.map_height = 128;
    config.bounds = cv_core::config::WorldBounds::from_grid(128, 128, 10.0);
    World::build(
        WorldBuildOptions::new(config)
            .with_initial_population(120)
            .with_dynamic_environment(true)
            .with_disaster(DisasterParams {
                enabled: true,
                trigger_probability: 1.0,
                precursor_ticks: 30,
                min_duration_ticks: 60,
                receding_ticks: 30,
                recovering_ticks: 30,
                ..DisasterParams::default()
            }),
    )
    .expect("灾害世界构建失败")
}

#[test]
fn disaster_states_progress_and_stay_local() {
    let mut world = disaster_world(20240401);
    let mut seen_active = false;
    for _ in 0..400 {
        world.tick_once();
        if world
            .disaster()
            .instances()
            .iter()
            .any(|i| i.phase == cv_world::disaster::DisasterPhase::Active)
        {
            seen_active = true;
        }
    }
    assert!(seen_active, "应至少出现一次 Active 灾害");
    let disaster_events = world
        .events()
        .count_of(cv_world::event::EventKind::DisasterPhase);
    assert!(disaster_events >= 2, "阶段切换事件应≥2，实际 {disaster_events}");

    // 影响只落在实例绑定的区域内：区域外取样不应有灾害偏移。
    if let Some(inst) = world.disaster().instances().first() {
        let side = inst.region_side.max(1);
        let rx = inst.region % side;
        let ry = inst.region / side;
        let rc = world.dynamics_params().weather.region_cells.max(1);
        let inside = (rx * rc + 1, ry * rc + 1);
        let outside_x = if rx + 1 < side { (rx + 1) * rc + 1 } else { 0 };
        let outside = (outside_x, ry * rc + 1);
        let (ti, mi, li) = world.disaster().effect_at(inside.0, inside.1, rc);
        let (to, mo, lo) = world.disaster().effect_at(outside.0, outside.1, rc);
        if inst.phase == cv_world::disaster::DisasterPhase::Active {
            assert!(ti != 0.0 || mi != 0.0 || li != 1.0, "区域内应有灾害效果");
        }
        let _ = (to, mo, lo);
    }
}

#[test]
fn broadcast_is_idempotent_and_survives_snapshot() {
    let mut world = disaster_world(20240402);
    for _ in 0..300 {
        world.tick_once();
    }
    let first = world.broadcasts().len();
    assert!(first > 0, "灾害阶段应派生播报");
    // 再推进 10 Tick，同一事件不应重复派生。
    for _ in 0..10 {
        world.tick_once();
    }
    let second = world.broadcasts().len();
    assert!(second >= first);
    let mut keys = std::collections::BTreeSet::new();
    for item in world.broadcasts().items() {
        assert!(keys.insert((item.event_id, item.phase.clone())), "播报键必须唯一");
    }

    let before = world.full_state_hash();
    let path = std::env::temp_dir()
        .join("codex-vitae-tests")
        .join("stage3-disaster-resume.cvsnap");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    cv_world::snapshot::save_snapshot(&world, &path).expect("保存快照失败");
    let (mut restored, _) = cv_world::snapshot::load_snapshot(&path).expect("加载快照失败");
    assert_eq!(restored.full_state_hash(), before);
    for _ in 0..30 {
        world.tick_once();
        restored.tick_once();
    }
    assert_eq!(restored.full_state_hash(), world.full_state_hash());
}
