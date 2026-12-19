//! Stage 1 生态闭环冒烟测试：播种 → 推进 → 账本闭合。

use cv_core::WorldConfig;
use cv_world::world::{World, WorldBuildOptions};

fn seeded_world(seed: u64, population: u32) -> World {
    let mut config = WorldConfig::new(seed);
    config.map_width = 128;
    config.map_height = 128;
    config.bounds = cv_core::config::WorldBounds::from_grid(128, 128, 10.0);
    World::build(WorldBuildOptions {
        config,
        probe_count: 0,
        initial_population: population,
    })
    .expect("世界构建失败")
}

#[test]
fn seeded_population_has_expected_composition() {
    let world = seeded_world(20240101, 500);
    assert_eq!(world.organisms().len(), 500);
    let (producers, consumers, decomposers) = world.organisms().counts_by_trophic_mode();
    // ARCH-01 40% + ARCH-02 15% = 生产者 275；
    // ARCH-03 25% + ARCH-05 5% = 消费者 150；
    // ARCH-04 15% = 分解者 75。
    assert_eq!(producers, 275);
    assert_eq!(consumers, 150);
    assert_eq!(decomposers, 75);
}

#[test]
fn seeded_world_runs_and_ledger_closes() {
    let mut world = seeded_world(20240101, 200);
    for _ in 0..50 {
        world.tick_once();
    }
    let balance = world.last_balance().expect("应已结算账本");
    for (name, residual) in balance.relative_residuals() {
        assert!(
            residual <= 1e-6,
            "{name} 相对残差 {residual} 超出 1e-6"
        );
    }
    assert_eq!(balance.negative_pool_events, 0);
    assert!(world.ledger_violations().is_empty());
}

#[test]
fn same_seed_gives_same_state_hash() {
    let a = seeded_world(7, 120);
    let b = seeded_world(7, 120);
    assert_eq!(a.full_state_hash(), b.full_state_hash());
    let c = seeded_world(8, 120);
    assert_ne!(a.full_state_hash(), c.full_state_hash());
}
