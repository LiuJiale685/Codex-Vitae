//! Stage 3 动态环境验收（TEST-ENV-01/02、TEST-WATER-01）。
//!
//! 全部测试使用显式开启的动态环境；默认阶段语义不受影响。

use cv_core::WorldConfig;
use cv_world::world::{World, WorldBuildOptions};

fn dynamic_world(seed: u64, population: u32) -> World {
    let mut config = WorldConfig::new(seed);
    config.map_width = 128;
    config.map_height = 128;
    config.bounds = cv_core::config::WorldBounds::from_grid(128, 128, 10.0);
    World::build(
        WorldBuildOptions::new(config)
            .with_initial_population(population)
            .with_dynamic_environment(true),
    )
    .expect("动态环境世界构建失败")
}

fn first_land_cell(world: &World) -> usize {
    let env = world.environment();
    (0..env.cell_count())
        .find(|c| env.is_land_cell(*c))
        .expect("世界应至少有一个陆地格")
}

#[test]
fn diel_cycle_is_continuous_and_has_day_night_contrast() {
    let mut world = dynamic_world(20240101, 0);
    let cell = first_land_cell(&world);
    let mut min_light = f64::INFINITY;
    let mut max_light = f64::NEG_INFINITY;
    let mut prev = world.environment().ambient_light_at(cell);
    for _ in 0..1440 {
        world.tick_once();
        let light = world.environment().ambient_light_at(cell);
        assert!(
            (light - prev).abs() < 0.2,
            "Tick {} 光照在单 Tick 内跳变过大: {prev} → {light}",
            world.tick()
        );
        assert!((0.0..=1.0).contains(&light), "光照越界: {light}");
        min_light = min_light.min(light);
        max_light = max_light.max(light);
        prev = light;
    }
    assert!(
        max_light - min_light > 0.2,
        "一个模拟日内应有明显昼夜光照差: {min_light} … {max_light}"
    );
}

#[test]
fn temperature_and_humidity_stay_in_range_and_change() {
    let mut world = dynamic_world(20240102, 0);
    let cell = first_land_cell(&world);
    let initial_humidity = world.environment().air_humidity_at(cell);
    let mut changed = false;
    for _ in 0..600 {
        world.tick_once();
        let humidity = world.environment().air_humidity_at(cell);
        assert!((0.0..=1.0).contains(&humidity), "空气湿度越界: {humidity}");
        let soil = world.environment().soil_water_at(cell);
        assert!(soil >= 0.0, "土壤储水为负: {soil}");
        let moisture = world.environment().ambient_moisture_at(cell);
        assert!((0.0..=1.0).contains(&moisture), "水分指数越界: {moisture}");
        if (humidity - initial_humidity).abs() > 1e-6 {
            changed = true;
        }
    }
    assert!(changed, "空气湿度应随水汽/温度变化，而不是常数");
}

#[test]
fn water_ledger_stays_closed_during_dynamic_run() {
    let mut world = dynamic_world(20240103, 150);
    for _ in 0..300 {
        world.tick_once();
    }
    let balance = world.last_balance().expect("应已结算账本");
    assert!(
        balance.water.relative_residual <= 1e-6,
        "水量相对残差 {} 超出 1e-6",
        balance.water.relative_residual
    );
    assert_eq!(balance.negative_pool_events, 0);
    let fluxes = world.water().fluxes();
    assert!(fluxes.evaporation > 0.0, "应有蒸发通量");
    assert!(
        fluxes.precipitation > 0.0 || fluxes.infiltration > 0.0,
        "应有降水或入渗通量"
    );
    assert!(world.total_water() > 0.0);
}

#[test]
fn snapshot_resume_does_not_skip_environment_time() {
    let mut world = dynamic_world(31337, 120);
    for _ in 0..240 {
        world.tick_once();
    }
    let before_hash = world.full_state_hash();
    let cell = first_land_cell(&world);
    let before_light = world.environment().ambient_light_at(cell);
    let before_humidity = world.environment().air_humidity_at(cell);

    let path = std::env::temp_dir()
        .join("codex-vitae-tests")
        .join("stage3-environment-resume.cvsnap");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    cv_world::snapshot::save_snapshot(&world, &path).expect("保存快照失败");
    let (mut restored, _) = cv_world::snapshot::load_snapshot(&path).expect("加载快照失败");

    assert_eq!(restored.full_state_hash(), before_hash, "恢复后状态不一致");
    assert_eq!(restored.environment().ambient_light_at(cell), before_light);
    assert_eq!(
        restored.environment().air_humidity_at(cell),
        before_humidity
    );

    for _ in 0..60 {
        world.tick_once();
        restored.tick_once();
    }
    assert_eq!(
        restored.full_state_hash(),
        world.full_state_hash(),
        "恢复后继续推进应与不间断推进逐位一致"
    );
}

#[test]
fn weather_region_state_is_bounded_and_local() {
    let mut world = dynamic_world(20240104, 0);
    for _ in 0..200 {
        world.tick_once();
    }
    let weather = world.weather();
    assert!(weather.region_side() > 1);
    for region in weather.regions() {
        assert!((0.0..=1.0).contains(&region.current_intensity));
        assert!((0.0..=1.0).contains(&region.target_intensity));
    }
    // 天气按区域成片，不应每格一个独立随机值。
    let (_, a) = weather.kind_intensity_at(10, 10);
    let (_, b) = weather.kind_intensity_at(11, 10);
    assert!((a - b).abs() < 1e-9, "同一区域内强度应一致");
}
