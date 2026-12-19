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

#[test]
fn archive_records_founders_and_deaths() {
    let mut world = seeded_world(20240101, 60);
    // 播种时每个个体都必须有出生档案，且亲代为 0。
    assert_eq!(world.archive().birth_count(), 60);
    assert_eq!(world.archive().edge_count(), 0);
    for o in world.organisms().iter() {
        let b = world.archive().birth(o.id).expect("创始个体应有出生档案");
        assert_eq!(b.parent_count(), 0);
    }

    for _ in 0..200 {
        world.tick_once();
    }
    // 死亡个体必须有唯一死亡档案；存活个体不得有死亡档案。
    let mut dead_count = 0usize;
    for o in world.organisms().iter() {
        if o.is_alive() {
            assert!(!world.archive().is_dead(o.id));
        } else {
            dead_count += 1;
        }
    }
    assert_eq!(world.archive().death_count(), dead_count);
    assert_eq!(world.archive().unresolved_parents(), 0);
}

#[test]
fn archive_state_hash_is_reproducible() {
    let mut a = seeded_world(11, 80);
    let mut b = seeded_world(11, 80);
    for _ in 0..30 {
        a.tick_once();
        b.tick_once();
    }
    assert_eq!(a.archive().state_hash(), b.archive().state_hash());
    assert_eq!(a.full_state_hash(), b.full_state_hash());
}
