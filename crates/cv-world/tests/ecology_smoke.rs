//! Stage 1 生态闭环冒烟测试：播种 → 推进 → 账本闭合。

use cv_core::WorldConfig;
use cv_world::world::{World, WorldBuildOptions};

fn seeded_world(seed: u64, population: u32) -> World {
    let mut config = WorldConfig::new(seed);
    config.map_width = 128;
    config.map_height = 128;
    config.bounds = cv_core::config::WorldBounds::from_grid(128, 128, 10.0);
    World::build(WorldBuildOptions::new(config).with_initial_population(population))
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
    // 尸体在死亡阶段结束后即从集合中删除（否则每 Tick 成本随累计死亡数增长），
    // 因此这里改用「活体都没有死亡档案 + 死亡档案数 > 0」来校验一致性。
    let mut alive = 0usize;
    for o in world.organisms().iter() {
        if o.is_alive() {
            alive += 1;
            assert!(!world.archive().is_dead(o.id));
        } else {
            panic!("死亡个体不应继续留在个体集合中");
        }
    }
    assert!(world.archive().death_count() > 0, "200 Tick 内应有死亡");
    assert_eq!(world.organisms().len(), alive);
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

#[test]
fn events_track_births_and_deaths() {
    let mut world = seeded_world(20240101, 120);
    for _ in 0..300 {
        world.tick_once();
    }
    let log = world.events();
    // 出生事件数必须与档案出生数（去掉创始个体）一致。
    let founders = 120u64;
    let births = log.count_of(cv_world::event::EventKind::Birth);
    assert_eq!(births + founders, world.archive().birth_count() as u64);
    // 死亡事件数必须与死亡档案一致（每死必有一条事件）。
    assert_eq!(
        log.count_of(cv_world::event::EventKind::Death),
        world.archive().death_count() as u64
    );
    // 正常运行不应出现账本违规或负池事件。
    assert_eq!(log.count_of(cv_world::event::EventKind::LedgerViolation), 0);
    assert_eq!(log.count_of(cv_world::event::EventKind::NegativePool), 0);
    // 每条事件都必须有观测事实，事实与假设不得混放。
    for r in log.records() {
        assert!(!r.observed.is_empty(), "事件 #{} 缺观测事实", r.event_id);
    }
}

#[test]
fn event_sequence_is_reproducible() {
    let mut a = seeded_world(4242, 150);
    let mut b = seeded_world(4242, 150);
    for _ in 0..80 {
        a.tick_once();
        b.tick_once();
    }
    assert_eq!(a.events().sequence_hash(), b.events().sequence_hash());
    assert_eq!(a.events().total_recorded(), b.events().total_recorded());
    assert_eq!(a.full_state_hash(), b.full_state_hash());

    // 不同种子必须产生不同事件序列。
    let mut c = seeded_world(4243, 150);
    for _ in 0..80 {
        c.tick_once();
    }
    assert_ne!(a.events().sequence_hash(), c.events().sequence_hash());
}

#[test]
fn snapshot_roundtrip_preserves_ecology_state() {
    let mut world = seeded_world(31337, 150);
    for _ in 0..40 {
        world.tick_once();
    }
    let before = world.full_state_hash();

    let path = std::env::temp_dir()
        .join("codex-vitae-tests")
        .join("ecology-roundtrip.cvsnap");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    cv_world::snapshot::save_snapshot(&world, &path).expect("保存快照失败");
    let (restored, _) = cv_world::snapshot::load_snapshot(&path).expect("加载快照失败");

    assert_eq!(restored.full_state_hash(), before, "快照往返后状态不一致");
    assert_eq!(restored.organisms().len(), world.organisms().len());
    assert_eq!(
        restored.environment().pools_hash(),
        world.environment().pools_hash()
    );
    assert_eq!(restored.archive().state_hash(), world.archive().state_hash());
    assert_eq!(restored.events().state_hash(), world.events().state_hash());
    assert_eq!(
        restored.events().total_recorded(),
        world.events().total_recorded(),
        "有界缓冲截断后累计计数仍须保留"
    );
}

#[test]
fn resume_from_snapshot_matches_uninterrupted() {
    let mut continuous = seeded_world(9001, 200);
    for _ in 0..300 {
        continuous.tick_once();
    }

    let mut interrupted = seeded_world(9001, 200);
    for _ in 0..120 {
        interrupted.tick_once();
    }
    let path = std::env::temp_dir()
        .join("codex-vitae-tests")
        .join("ecology-resume.cvsnap");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    cv_world::snapshot::save_snapshot(&interrupted, &path).expect("保存快照失败");
    let (mut resumed, _) = cv_world::snapshot::load_snapshot(&path).expect("加载快照失败");
    for _ in 0..180 {
        resumed.tick_once();
    }

    assert_eq!(resumed.tick(), continuous.tick());
    assert_eq!(
        resumed.full_state_hash(),
        continuous.full_state_hash(),
        "恢复续跑与连续运行不一致"
    );
    assert_eq!(
        resumed.events().sequence_hash(),
        continuous.events().sequence_hash()
    );
}
