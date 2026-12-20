//! Stage 5A 社会关系读路径（bridge）测试。
//!
//! 重点：只读投影、口径字段齐全（窗口/样本/覆盖率/计数口径）、
//! 未启用时不伪造数据。

use cv_core::config::WorldBounds;
use cv_core::{LifeHistoryParams, WorldConfig};
use cv_world::social::{SocialParams, TraitRange, TraitRanges};
use cv_world::world::{World, WorldBuildOptions};

fn build(population: u32, social: SocialParams) -> World {
    let mut config = WorldConfig::new(53_001);
    config.map_width = 128;
    config.map_height = 128;
    config.bounds = WorldBounds::from_grid(128, 128, 10.0);
    World::build(
        WorldBuildOptions::new(config)
            .with_initial_population(population)
            .with_life_history(LifeHistoryParams {
                maturity_age_days: 0.02,
                lifespan_days: 2.0,
                reproduction_interval_days: 0.05,
                offspring_count: 2,
            })
            .with_social(social),
    )
    .expect("世界构建失败")
}

fn enabled_params() -> SocialParams {
    SocialParams {
        enabled: true,
        relationship_eval_interval_ticks: 15,
        aggregation_eval_interval_ticks: 15,
        bond_eval_interval_ticks: 30,
        bond_formation_threshold: 0.0,
        bond_min_duration_ticks: 60,
        partner_search_radius_sbl: 80.0,
        care_max_recipient_age_fraction: 1.0,
        parental_care_threshold: 0.0,
        alloparental_care_threshold: 0.0,
        aggregation_radius_sbl: 40.0,
        aggregation_min_members: 2,
        co_residence_window_ticks: 60,
        co_residence_min_windows: 2,
        co_residence_min_ticks: 100,
        home_range_overlap_threshold: 0.0,
        social_window_ticks: 120,
        social_window_min_sample_size: 5,
        traits: TraitRanges {
            pair_bond_tendency: TraitRange::new(0.7, 0.9),
            parental_investment: TraitRange::new(0.7, 0.9),
            ..TraitRanges::default()
        },
        ..SocialParams::default()
    }
}

#[test]
fn social_view_reports_windowed_stats_and_unsupported_traits() {
    let mut world = build(140, enabled_params());
    for _ in 0..400 {
        world.tick_once();
    }
    let id = world
        .organisms()
        .iter()
        .find(|o| o.is_alive())
        .map(|o| o.id)
        .expect("应有活体");
    let view = cv_bridge::social_view(&world, id, 32).expect("活体个体应有社会视图");
    assert_eq!(view.status, "engine_state");
    let traits = view.traits.expect("启用社会时应返回性状");
    assert!(traits.pending_calibration);
    assert!(traits.base.contains_key("pair_bond_tendency"));
    assert!(traits.expressed.contains_key("pair_bond_tendency"));
    assert!(traits
        .unsupported
        .iter()
        .any(|t| t == "migration_tendency"));
    assert!(traits.unsupported.iter().any(|t| t == "following_tendency"));
    assert_eq!(
        view.count_basis.get("reproduction_events").map(|s| s.as_str()),
        Some("per_batch")
    );
    assert_eq!(view.stats.count_basis, "per_window");
    assert!(!view.stats.coverage_state.is_empty());
    assert!(view.stats.window_end > view.stats.window_start);

    let window = cv_bridge::social_window(&world);
    assert_eq!(window.count_basis, "per_window");
    assert_eq!(window.sample_size, window.samples);
    assert!(window.live_count > 0);
    // 照料成本口径：风险未建模时必须显式标注（窗口报告在 world 层校验）。
}

#[test]
fn disabled_social_is_explicitly_not_enabled() {
    let mut world = build(60, SocialParams::default());
    for _ in 0..60 {
        world.tick_once();
    }
    let id = world
        .organisms()
        .iter()
        .find(|o| o.is_alive())
        .map(|o| o.id)
        .unwrap();
    let view = cv_bridge::social_view(&world, id, 16).expect("个体仍应有视图");
    assert_eq!(view.status, "not_enabled");
    assert!(view.traits.is_none());
    assert!(view.current_bonds.is_empty());
    assert_eq!(view.stats.coverage_state, "insufficient_evidence");
}

#[test]
fn unknown_individual_returns_none() {
    let world = build(20, enabled_params());
    let bogus = cv_core::OrganismId::from_raw(u64::MAX);
    assert!(cv_bridge::social_view(&world, bogus, 8).is_none());
}
