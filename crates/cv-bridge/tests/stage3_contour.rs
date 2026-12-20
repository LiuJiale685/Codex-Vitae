//! Stage 3 等高线验收（TEST-CONTOUR-01）。

use cv_bridge::contour::derive_contours;
use cv_core::WorldConfig;
use cv_world::world::{World, WorldBuildOptions};

fn world() -> World {
    let mut config = WorldConfig::new(20240501);
    config.map_width = 128;
    config.map_height = 128;
    config.bounds = cv_core::config::WorldBounds::from_grid(128, 128, 10.0);
    World::build(WorldBuildOptions::new(config)).expect("世界构建失败")
}

#[test]
fn contour_bands_match_elevation_and_segments_are_on_levels() {
    let world = world();
    let grid = derive_contours(&world, 0.05, 5);
    assert_eq!(grid.width, 128);
    assert_eq!(grid.height, 128);
    assert_eq!(grid.bands.len(), 128 * 128);
    let geo = world.geography();
    let (mut min, mut max) = (f64::INFINITY, f64::NEG_INFINITY);
    for v in &geo.elevation {
        min = min.min(*v);
        max = max.max(*v);
    }
    for (i, v) in geo.elevation.iter().enumerate() {
        let expected = ((v - min) / 0.05).floor().max(0.0) as u16;
        assert_eq!(grid.bands[i], expected, "band 与高程不一致 @{i}");
    }
    assert!(grid.levels.len() > 1);
    assert!(!grid.segments.is_empty());
    for s in &grid.segments {
        assert!(s.level >= min && s.level <= max);
        assert!(s.x1 >= 0.0 && s.x1 <= 128.0 && s.y1 >= 0.0 && s.y1 <= 128.0);
        assert!(s.x2 >= 0.0 && s.x2 <= 128.0 && s.y2 >= 0.0 && s.y2 <= 128.0);
    }
}

#[test]
fn contour_derivation_does_not_change_world_hash() {
    let world = world();
    let before = world.full_state_hash();
    let a = derive_contours(&world, 0.05, 5);
    let b = derive_contours(&world, 0.05, 5);
    assert_eq!(a, b, "同参数派生必须逐位一致");
    assert_eq!(world.full_state_hash(), before, "派生不得修改世界状态");
}
