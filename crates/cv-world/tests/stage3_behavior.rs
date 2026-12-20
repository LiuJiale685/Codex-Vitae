//! Stage 3 效用行为验收（TEST-BEHAV-01 / TEST-012 基础口径）。

use cv_core::WorldConfig;
use cv_world::behavior::{BehaviorFailure, BehaviorParams};
use cv_world::env::DynamicsParams;
use cv_world::world::{World, WorldBuildOptions};

fn behavior_world(seed: u64, population: u32) -> World {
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
            }),
    )
    .expect("行为世界构建失败")
}

#[test]
fn decisions_are_staggered_and_do_not_switch_every_tick() {
    let mut world = behavior_world(20240201, 240);
    for _ in 0..600 {
        world.tick_once();
    }
    let window = world.behavior_window();
    assert!(window.samples > 0, "应有行为决策样本");
    assert!(
        window.switches <= window.samples / 2,
        "目标切换不应接近每 Tick 一次：switches={} samples={}",
        window.switches,
        window.samples
    );
    // 失败计数只能落在 9 类枚举内（BTreeMap 键类型保证），且冷却命中不得超过失败数。
    assert!(window.cooldown_hits <= window.failures.values().sum::<u64>());
    for f in window.failures.keys() {
        assert!(BehaviorFailure::ALL.contains(f));
    }
    let any_failure = window.failures.values().sum::<u64>();
    assert!(any_failure > 0, "600 Tick 内应至少出现一次可归类失败");
}

#[test]
fn behavior_window_commits_on_window_boundary() {
    let mut world = behavior_world(20240202, 120);
    for _ in 0..1500 {
        world.tick_once();
    }
    let completed = world
        .last_behavior_window()
        .expect("窗口结束后应提交最近完成窗口");
    assert_eq!(completed.window_start_tick, 0);
    assert_eq!(completed.window_end_tick, 1440);
    assert!(world.behavior_window().window_start_tick >= 1440);
}

#[test]
fn snapshot_resume_preserves_behavior_state() {
    let mut world = behavior_world(20240203, 160);
    for _ in 0..300 {
        world.tick_once();
    }
    let before = world.full_state_hash();
    let path = std::env::temp_dir()
        .join("codex-vitae-tests")
        .join("stage3-behavior-resume.cvsnap");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    cv_world::snapshot::save_snapshot(&world, &path).expect("保存快照失败");
    let (mut restored, _) = cv_world::snapshot::load_snapshot(&path).expect("加载快照失败");
    assert_eq!(restored.full_state_hash(), before, "恢复后行为状态不一致");
    assert_eq!(
        restored.behavior_window(),
        world.behavior_window(),
        "恢复后当前行为窗口不一致"
    );
    for _ in 0..90 {
        world.tick_once();
        restored.tick_once();
    }
    assert_eq!(
        restored.full_state_hash(),
        world.full_state_hash(),
        "恢复后继续推进应与不间断推进逐位一致"
    );
}
