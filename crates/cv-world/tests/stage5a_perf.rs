//! Stage 5A 性能门禁（默认 `#[ignore]`）：5,000 个体 / 128×128 下社会阶段开销。
//!
//! 运行：
//! `cargo test -p cv-world --test stage5a_perf -- --ignored --nocapture`
//!
//! 目的：证明社会更新不是每 Tick 全量历史扫描（候选数受交错采样约束），
//! 并给出 debug 构建下的 p50/p95 Tick 影响。

use cv_core::config::WorldBounds;
use cv_core::{LifeHistoryParams, WorldConfig};
use cv_world::social::{SocialParams, TraitRange, TraitRanges};
use cv_world::world::{World, WorldBuildOptions};

fn params(enabled: bool) -> SocialParams {
    SocialParams {
        enabled,
        relationship_eval_interval_ticks: 120,
        aggregation_eval_interval_ticks: 60,
        bond_eval_interval_ticks: 240,
        bond_formation_threshold: 0.5,
        partner_search_radius_sbl: 50.0,
        care_max_recipient_age_fraction: 0.5,
        aggregation_radius_sbl: 30.0,
        aggregation_min_members: 3,
        co_residence_window_ticks: 1440,
        co_residence_min_windows: 3,
        co_residence_min_ticks: 2880,
        social_window_ticks: 1440,
        social_window_min_sample_size: 30,
        traits: TraitRanges {
            pair_bond_tendency: TraitRange::new(0.5, 0.9),
            mate_exclusivity: TraitRange::new(0.3, 0.7),
            ..TraitRanges::default()
        },
        ..SocialParams::default()
    }
}

fn world(seed: u64, social: SocialParams) -> World {
    let mut config = WorldConfig::new(seed);
    config.map_width = 128;
    config.map_height = 128;
    config.bounds = WorldBounds::from_grid(128, 128, 10.0);
    World::build(
        WorldBuildOptions::new(config)
            .with_initial_population(5_000)
            .with_max_population(5_000)
            .with_life_history(LifeHistoryParams {
                maturity_age_days: 0.05,
                lifespan_days: 2.0,
                reproduction_interval_days: 0.1,
                offspring_count: 2,
            })
            .with_social(social),
    )
    .expect("世界构建失败")
}

fn percentile_pair(samples: &mut [f64]) -> (f64, f64) {
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let p50 = samples[(samples.len() as f64 * 0.50) as usize % samples.len()];
    let p95 = samples[(samples.len() as f64 * 0.95) as usize % samples.len()];
    (p50, p95)
}

fn measure(social: SocialParams) -> (f64, f64, u64, u64, u64) {
    let mut world = world(56_001, social);
    // 预热，让种群进入稳定状态。
    for _ in 0..60 {
        world.tick_once();
    }
    let ticks = 300u64;
    let mut samples = Vec::with_capacity(ticks as usize);
    for _ in 0..ticks {
        let started = std::time::Instant::now();
        world.tick_once();
        samples.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    let (p50, p95) = percentile_pair(&mut samples);
    let window = world
        .social()
        .last_window
        .clone()
        .unwrap_or_else(|| world.social().window.clone());
    (
        p50,
        p95,
        window.samples,
        window.candidates_evaluated,
        world.social().bonds.len() as u64,
    )
}

#[test]
#[ignore]
fn social_phase_overhead_at_5000_individuals() {
    let (off_p50, off_p95, _, _, _) = measure(params(false));
    let (on_p50, on_p95, samples, candidates, bonds) = measure(params(true));
    println!(
        "social off: p50={off_p50:.3} ms p95={off_p95:.3} ms\n\
         social on : p50={on_p50:.3} ms p95={on_p95:.3} ms\n\
         window samples={samples} candidates={candidates} bonds={bonds}",
    );
    // 交错采样约束：每个被采样个体最多产生 1 个候选，候选数不可能超过样本数。
    assert!(
        candidates <= samples,
        "社会候选数 {candidates} 超过采样数 {samples}：说明出现了全量扫描"
    );
    // debug 构建下的宽松预算（release 另测）：社会阶段不应让 Tick 耗时翻倍。
    assert!(
        on_p95 <= off_p95 * 2.0 + 2.0,
        "社会阶段 p95 {on_p95:.3} ms 超出预算（基线 {off_p95:.3} ms）"
    );
}
