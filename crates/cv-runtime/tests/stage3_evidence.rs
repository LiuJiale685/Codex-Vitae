//! Stage 3 证据采集（默认 `#[ignore]`，由人工显式运行并写盘）。
//!
//! 运行：
//! `cargo test -p cv-runtime --test stage3_evidence -- --ignored --nocapture`
//!
//! 输出：`reports/stage-3/artifacts/stage3_evidence.json`

use std::collections::BTreeMap;

use cv_config::stage3::Stage3Baseline;
use cv_runtime::RuntimeConfig;

fn repo_root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

#[test]
#[ignore]
fn stage3_evidence() {
    let mut baseline =
        Stage3Baseline::from_json(include_str!("../../../config/stage3_baseline.json"))
            .expect("Stage 3 基线必须可解析");
    // 证据运行显式提高灾害触发概率，确保五阶段在有限 Tick 内可观察；
    // 这不改变仓库基线（基线仍为原型默认 0.02）。
    baseline.disaster.trigger_probability = 1.0;

    let mut world = RuntimeConfig::build_world_stage3(&baseline, Some(12345), Some(300))
        .expect("构建 Stage 3 世界失败");

    // 找一个陆地格做 24h 环境曲线。
    let env = world.environment();
    let cell = (0..env.cell_count())
        .find(|c| env.is_land_cell(*c))
        .expect("至少一个陆地格");

    let mut curve = Vec::new();
    for tick in 0..1440u64 {
        world.tick_once();
        if tick % 60 == 0 {
            curve.push(serde_json::json!({
                "tick": world.tick(),
                "light": world.environment().ambient_light_at(cell),
                "temperature": world.environment().ambient_temperature_at(cell),
                "humidity": world.environment().air_humidity_at(cell),
                "soil_water": world.environment().soil_water_at(cell),
                "weather": world.weather().kind_intensity_at(
                    (cell as u32) % world.environment().width(),
                    (cell as u32) / world.environment().width(),
                ).0.as_str(),
            }));
        }
    }

    // 再推进到有漏斗/行为/灾害样本。
    for _ in 0..3000 {
        world.tick_once();
    }

    let contour = cv_bridge::derive_contours(
        &world,
        baseline.contour.interval,
        baseline.contour.major_multiple,
    );

    let weather_counts: BTreeMap<String, u64> = world
        .weather()
        .regions()
        .iter()
        .fold(BTreeMap::new(), |mut acc, r| {
            *acc.entry(r.current.as_str().to_string()).or_insert(0) += 1;
            acc
        });

    let behavior = world.behavior_window();
    let failures: BTreeMap<String, u64> = behavior
        .failures
        .iter()
        .map(|(k, v)| (k.as_str().to_string(), *v))
        .collect();

    let funnel = world.funnel_window();
    let funnel_failures: BTreeMap<String, u64> = funnel
        .failures
        .iter()
        .map(|(k, v)| (k.as_str().to_string(), *v))
        .collect();

    let disaster_events = world
        .events()
        .count_of(cv_world::event::EventKind::DisasterPhase);

    let balance = world.last_balance().cloned();

    // 同种子复现：两次 200 Tick 的最终哈希一致。
    let mut a = RuntimeConfig::build_world_stage3(&baseline, Some(777), Some(120)).unwrap();
    let mut b = RuntimeConfig::build_world_stage3(&baseline, Some(777), Some(120)).unwrap();
    for _ in 0..200 {
        a.tick_once();
        b.tick_once();
    }

    let report = serde_json::json!({
        "stage": "stage-3",
        "sim_version": cv_core::SIM_VERSION,
        "schema_version": cv_core::SCHEMA_VERSION,
        "seed": 12345,
        "tick": world.tick(),
        "alive": world.organisms().alive_count(),
        "dynamic_environment": world.config().simulation_profile.dynamic_environment,
        "env_curve_24h": curve,
        "water": {
            "total": world.total_water(),
            "fluxes": world.water().fluxes(),
            "residual": balance.as_ref().map(|b| b.water.relative_residual),
        },
        "ledger": {
            "passes": balance.as_ref().map(|b| b.passes(1e-6)),
            "energy_residual": balance.as_ref().map(|b| b.energy.relative_residual),
            "element_residuals": balance.as_ref().map(|b| b.relative_residuals()),
        },
        "weather_region_counts": weather_counts,
        "funnel": {
            "current": funnel,
            "last_completed": world.last_funnel_window(),
            "failures": funnel_failures,
        },
        "behavior": {
            "samples": behavior.samples,
            "switches": behavior.switches,
            "cooldown_hits": behavior.cooldown_hits,
            "failures": failures,
        },
        "development": {
            "active_broods": world.broods().len(),
            "pending_offspring": world.broods().pending_offspring(),
        },
        "disaster": {
            "active_instances": world.disaster().instances().len(),
            "phase_events": disaster_events,
        },
        "broadcast_items": world.broadcasts().len(),
        "contour": {
            "levels": contour.levels.len(),
            "segments": contour.segments.len(),
            "generation_hash": contour.generation_hash,
        },
        "determinism": {
            "same_seed_hash_equal": a.full_state_hash() == b.full_state_hash(),
            "hash": a.full_state_hash(),
        },
    });

    let dir = repo_root().join("reports").join("stage-3").join("artifacts");
    std::fs::create_dir_all(&dir).expect("创建证据目录失败");
    let path = dir.join("stage3_evidence.json");
    std::fs::write(&path, serde_json::to_string_pretty(&report).unwrap())
        .expect("写入证据失败");
    eprintln!("stage3 evidence written to {}", path.display());
}
