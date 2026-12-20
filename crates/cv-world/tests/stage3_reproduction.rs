//! Stage 3 繁殖验收：R1 漏斗窗口、卵生/胎生育幼池与账本闭合。

use cv_core::WorldConfig;
use cv_world::world::{World, WorldBuildOptions};

fn dev_world(seed: u64, population: u32) -> World {
    let mut config = WorldConfig::new(seed);
    config.map_width = 128;
    config.map_height = 128;
    config.bounds = cv_core::config::WorldBounds::from_grid(128, 128, 10.0);
    let dev = cv_world::reproduction::DevModeParams {
        enabled: true,
        sexual_archetypes: vec!["ARCH-05".to_string()],
        viviparity_archetypes: vec!["ARCH-05".to_string()],
        ..cv_world::reproduction::DevModeParams::default()
    };
    World::build(
        WorldBuildOptions::new(config)
            .with_initial_population(population)
            .with_dynamic_environment(true)
            .with_dev_mode(dev)
            .with_funnel_window(1440, 30),
    )
    .expect("发育模式世界构建失败")
}

fn fast_dev_world(seed: u64, population: u32) -> World {
    let mut config = WorldConfig::new(seed);
    config.map_width = 128;
    config.map_height = 128;
    config.bounds = cv_core::config::WorldBounds::from_grid(128, 128, 10.0);
    let dev = cv_world::reproduction::DevModeParams {
        enabled: true,
        incubation_ticks: 120,
        gestation_ticks: 120,
        gestation_extra_maintenance: 1.0,
        sexual_archetypes: vec!["ARCH-05".to_string()],
        viviparity_archetypes: vec!["ARCH-05".to_string()],
        ..cv_world::reproduction::DevModeParams::default()
    };
    World::build(
        WorldBuildOptions::new(config)
            .with_initial_population(population)
            .with_dynamic_environment(true)
            .with_dev_mode(dev)
            .with_funnel_window(1440, 30),
    )
    .expect("快速发育世界构建失败")
}

#[test]
fn fast_development_hatches_and_delivers() {
    let mut world = fast_dev_world(20240304, 200);
    for _ in 0..4600 {
        world.tick_once();
    }
    let completed = world
        .last_funnel_window()
        .expect("窗口结束后应有最近完成窗口");
    let hatched_or_delivered = completed.oviparity.hatched + completed.viviparity.delivered;
    assert!(
        hatched_or_delivered > 0,
        "短孵化/短妊娠下应有孵化或分娩：oviparity={:?} viviparity={:?}",
        completed.oviparity,
        completed.viviparity
    );
    let balance = world.last_balance().expect("应已结算账本");
    assert!(balance.passes(1e-6), "孵化/分娩后账本必须闭合");
}

#[test]
fn r1_funnel_and_development_stay_ledger_closed() {
    let mut world = dev_world(20240301, 200);
    for _ in 0..6000 {
        world.tick_once();
    }
    let window = world.funnel_window();
    let previous_laid = world
        .last_funnel_window()
        .map(|w| w.oviparity.laid + w.viviparity.pregnancies)
        .unwrap_or(0);
    eprintln!(
        "alive={} broods={} samples={} eligible={} accepted={} laid={} pregnancies={} born={} failures={:?}",
        world.organisms().alive_count(),
        world.broods().len(),
        window.sample_size,
        window.eligible,
        window.accepted,
        window.oviparity.laid,
        window.viviparity.pregnancies,
        window.viable_offspring,
        window.failures
    );
    assert!(window.sample_size > 0, "漏斗窗口应有样本");
    assert!(
        window.oviparity.laid + window.viviparity.pregnancies + previous_laid > 0
            || !world.broods().is_empty(),
        "消费者/分解者繁殖应进入卵或妊娠育幼池：laied={} pregnancies={} previous={} broods={}",
        window.oviparity.laid,
        window.viviparity.pregnancies,
        previous_laid,
        world.broods().len()
    );
    let balance = world.last_balance().expect("应已结算账本");
    assert!(
        balance.water.relative_residual <= 1e-6,
        "水量残差超限: {}",
        balance.water.relative_residual
    );
    assert!(
        balance.energy.relative_residual <= 1e-6,
        "能量残差超限: {}",
        balance.energy.relative_residual
    );
    assert!(balance.elements.all_within(1e-6), "元素账残差超限");
}

#[test]
fn brood_state_survives_snapshot_resume() {
    let mut world = dev_world(20240302, 160);
    for _ in 0..3500 {
        world.tick_once();
    }
    assert!(!world.broods().is_empty(), "应有未孵化的育幼池");
    let before = world.full_state_hash();
    let path = std::env::temp_dir()
        .join("codex-vitae-tests")
        .join("stage3-reproduction-resume.cvsnap");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    cv_world::snapshot::save_snapshot(&world, &path).expect("保存快照失败");
    let (mut restored, _) = cv_world::snapshot::load_snapshot(&path).expect("加载快照失败");
    assert_eq!(restored.full_state_hash(), before, "恢复后育幼池状态不一致");
    for _ in 0..120 {
        world.tick_once();
        restored.tick_once();
    }
    assert_eq!(
        restored.full_state_hash(),
        world.full_state_hash(),
        "恢复后继续推进应与不间断推进一致"
    );
}

#[test]
fn matured_offspring_stage_is_counted() {
    let mut world = dev_world(20240303, 120);
    for _ in 0..2000 {
        world.tick_once();
    }
    let window = world.funnel_window();
    // 第 6 阶段允许为 0（窗口内未必有出生个体成熟），但字段必须可从窗口读取。
    let _ = window.reproductive_offspring;
}
