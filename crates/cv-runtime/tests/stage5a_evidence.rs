//! Stage 5A 证据采集（默认 `#[ignore]`，人工显式运行并写盘）。
//!
//! 运行：
//! `cargo test -p cv-runtime --test stage5a_evidence -- --ignored --nocapture`
//!
//! 输出：`reports/stage-5a/artifacts/stage5a_evidence.json`

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use cv_core::config::WorldBounds;
use cv_core::{LifeHistoryParams, WorldConfig};
use cv_world::snapshot::{snapshot_from_bytes, snapshot_to_bytes};
use cv_world::social::{SocialParams, TraitRange, TraitRanges};
use cv_world::world::{World, WorldBuildOptions};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn social_params(mutate: impl FnOnce(&mut SocialParams)) -> SocialParams {
    let mut params = SocialParams {
        enabled: true,
        relationship_eval_interval_ticks: 30,
        aggregation_eval_interval_ticks: 30,
        bond_eval_interval_ticks: 60,
        bond_formation_threshold: 0.0,
        bond_min_duration_ticks: 120,
        bond_cooldown_ticks: 120,
        partner_search_radius_sbl: 80.0,
        care_max_recipient_age_fraction: 1.0,
        parental_care_threshold: 0.0,
        alloparental_care_threshold: 0.0,
        aggregation_radius_sbl: 40.0,
        aggregation_min_members: 2,
        co_residence_window_ticks: 120,
        co_residence_min_windows: 2,
        co_residence_min_ticks: 200,
        home_range_overlap_threshold: 0.0,
        social_window_ticks: 240,
        social_window_min_sample_size: 10,
        traits: TraitRanges {
            pair_bond_tendency: TraitRange::new(0.6, 0.9),
            bond_maintenance_tendency: TraitRange::new(0.6, 0.9),
            mate_exclusivity: TraitRange::new(0.3, 0.7),
            mate_selectivity: TraitRange::new(0.1, 0.3),
            co_residence_tendency: TraitRange::new(0.6, 0.9),
            parental_investment: TraitRange::new(0.6, 0.9),
            group_affinity: TraitRange::new(0.6, 0.9),
            dispersal_tendency: TraitRange::new(0.0, 0.2),
            kin_preference: TraitRange::new(0.6, 0.9),
        },
        ..SocialParams::default()
    };
    mutate(&mut params);
    params
}

fn world(seed: u64, population: u32, params: SocialParams) -> World {
    let mut config = WorldConfig::new(seed);
    config.map_width = 128;
    config.map_height = 128;
    config.bounds = WorldBounds::from_grid(128, 128, 10.0);
    World::build(
        WorldBuildOptions::new(config)
            .with_initial_population(population)
            .with_life_history(LifeHistoryParams {
                maturity_age_days: 0.02,
                lifespan_days: 1.0,
                reproduction_interval_days: 0.05,
                offspring_count: 2,
            })
            .with_social(params),
    )
    .expect("世界构建失败")
}

fn run(world: &mut World, ticks: u64) {
    for _ in 0..ticks {
        world.tick_once();
    }
}

fn percentile_pair(samples: &mut [f64]) -> (f64, f64) {
    if samples.is_empty() {
        return (0.0, 0.0);
    }
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let p50 = samples[(samples.len() as f64 * 0.50) as usize % samples.len()];
    let p95 = samples[(samples.len() as f64 * 0.95) as usize % samples.len()];
    (p50, p95)
}

#[test]
#[ignore]
fn stage5a_evidence() {
    let mut report = serde_json::Map::new();
    report.insert(
        "sim_version".into(),
        serde_json::json!(cv_core::SIM_VERSION),
    );
    report.insert(
        "note".into(),
        serde_json::json!("模板默认、待校准；debug 构建实测"),
    );

    // ---- 主运行：SOC-01/03/04/05/06、TEST-013/015/016/017 ----
    let params = social_params(|_| {});
    let mut main = world(55_001, 200, params);
    run(&mut main, 1_200);

    let social = main.social();
    let mut bond_by_state: BTreeMap<String, u64> = BTreeMap::new();
    let mut bond_by_type: BTreeMap<String, u64> = BTreeMap::new();
    let mut end_reasons: BTreeMap<String, u64> = BTreeMap::new();
    for bond in social.bonds.values() {
        *bond_by_state.entry(bond.state.as_str().into()).or_insert(0) += 1;
        *bond_by_type.entry(bond.bond_type.as_str().into()).or_insert(0) += 1;
        if let Some(reason) = bond.end_reason {
            *end_reasons.entry(reason.as_str().into()).or_insert(0) += 1;
        }
    }
    let mut care_types: BTreeMap<String, u64> = BTreeMap::new();
    let mut care_transferred = 0.0;
    let mut care_dissipated = 0.0;
    let mut care_time = 0;
    let mut care_food = 0;
    let mut care_ticks = 0;
    for care in social.cares.values() {
        *care_types.entry(care.care_type.as_str().into()).or_insert(0) += 1;
        care_transferred += care.cost_summary.energy_transferred;
        care_dissipated += care.cost_summary.energy_dissipated;
        care_time += care.cost_summary.time_ticks;
        care_food += care.cost_summary.food_opportunity_lost_ticks;
        care_ticks += care.cost_summary.ticks;
    }
    let mut unit_types: BTreeMap<String, u64> = BTreeMap::new();
    for unit in social.units.values() {
        *unit_types.entry(unit.unit_type.as_str().into()).or_insert(0) += 1;
    }
    let events_without_bond = social
        .repro_events
        .values()
        .filter(|e| e.bond_id.is_none())
        .count();
    let events_with_bond = social.repro_events.len() - events_without_bond;
    let expected_edges: usize = main
        .archive()
        .birth_records()
        .map(|b| b.parent_organism_ids.len())
        .sum();
    let window = social.last_window.clone().unwrap_or_else(|| social.window.clone());
    let balance = main.last_balance().cloned();

    // 悬空引用检查。
    let dangling_memberships = social
        .memberships
        .values()
        .filter(|m| !social.units.contains_key(&m.social_unit_id))
        .count();
    let live_ids: std::collections::BTreeSet<u64> =
        main.organisms().iter().map(|o| o.id.raw()).collect();
    let bonds_with_dead_active = social
        .bonds
        .values()
        .filter(|b| {
            b.state.is_active()
                && (!live_ids.contains(&b.member_a_id.raw())
                    || !live_ids.contains(&b.member_b_id.raw()))
        })
        .count();
    let cares_with_dead_active = social
        .cares
        .values()
        .filter(|c| {
            c.is_active()
                && (!live_ids.contains(&c.caregiver_id.raw())
                    || !live_ids.contains(&c.recipient_id.raw()))
        })
        .count();

    report.insert(
        "soc01_semantic_separation".into(),
        serde_json::json!({
            "parent_child_edges": main.archive().edge_count(),
            "expected_edges_from_birth_records": expected_edges,
            "no_pseudo_parent_edges": main.archive().edge_count() == expected_edges,
            "reproduction_events": social.repro_events.len(),
            "events_without_bond": events_without_bond,
            "events_with_bond_reference_only": events_with_bond,
            "count_basis": "reproduction_events=per_batch; births=per_child; funnel=per_attempt",
        }),
    );
    report.insert(
        "soc03_05_relations".into(),
        serde_json::json!({
            "bonds_total": social.bonds.len(),
            "bonds_by_state": bond_by_state,
            "bonds_by_type": bond_by_type,
            "bond_end_reasons": end_reasons,
            "units": social.units.len(),
            "unit_types": unit_types,
            "memberships_total": social.memberships.len(),
            "memberships_active": social.active_membership_count(),
            "aggregations_retained": social.aggregations.len(),
            "dangling_memberships": dangling_memberships,
            "active_bonds_with_dead_member": bonds_with_dead_active,
            "active_cares_with_dead_member": cares_with_dead_active,
        }),
    );
    report.insert(
        "soc04_care_costs".into(),
        serde_json::json!({
            "care_relations": social.cares.len(),
            "care_types": care_types,
            "care_ticks": care_ticks,
            "energy_transferred_total": care_transferred,
            "energy_dissipated_total": care_dissipated,
            "time_ticks_total": care_time,
            "food_opportunity_lost_ticks_total": care_food,
            "risk_supported": false,
            "ledger": {
                "violations": main.ledger_violations().len(),
                "balance": balance.as_ref().map(|b| serde_json::json!({
                    "energy_residual": b.energy.residual,
                    "c_residual": b.elements.c.residual,
                    "n_residual": b.elements.n.residual,
                    "p_residual": b.elements.p.residual,
                    "water_residual": b.water.residual,
                    "passes": b.passes(1e-6),
                })),
            },
        }),
    );
    report.insert(
        "soc06_window".into(),
        serde_json::json!({
            "window_start": window.start_tick,
            "window_end": window.end_tick,
            "samples": window.samples,
            "individuals_sampled": window.individuals_sampled,
            "live_count": window.live_count,
            "coverage_state": window.coverage.as_str(),
            "candidates_evaluated": window.candidates_evaluated,
            "bonds_formed": window.bonds_formed,
            "bonds_dissolved": window.bonds_dissolved,
            "bonds_ended_by_death": window.bonds_ended_by_death,
            "care_energy_transferred": window.care_energy_transferred,
            "care_energy_dissipated": window.care_energy_dissipated,
            "reproduction_events": window.reproduction_events,
            "units_created": window.units_created,
            "memberships_joined": window.memberships_joined,
            "count_basis": "per_window",
        }),
    );

    // ---- TEST-014：配偶策略矩阵 ----
    let mut strategy = serde_json::Map::new();
    for (name, exclusivity) in [
        ("exclusive", TraitRange::new(1.0, 1.0)),
        ("seasonal", TraitRange::new(0.5, 0.5)),
        ("network", TraitRange::new(0.0, 0.0)),
    ] {
        let mut w = world(55_002, 160, social_params(|p| {
            p.traits.mate_exclusivity = exclusivity;
        }));
        run(&mut w, 700);
        let s = w.social();
        let max_active = w
            .organisms()
            .iter()
            .map(|o| s.active_bonds_of(o.id).len())
            .max()
            .unwrap_or(0);
        let types: BTreeMap<String, u64> = s
            .bonds
            .values()
            .fold(BTreeMap::new(), |mut acc, b| {
                *acc.entry(b.bond_type.as_str().into()).or_insert(0) += 1;
                acc
            });
        let mean_duration = if s.bonds.is_empty() {
            0.0
        } else {
            s.bonds
                .values()
                .map(|b| b.duration_ticks(w.tick()) as f64)
                .sum::<f64>()
                / s.bonds.len() as f64
        };
        strategy.insert(
            name.into(),
            serde_json::json!({
                "bonds": s.bonds.len(),
                "types": types,
                "max_active_bonds_per_individual": max_active,
                "mean_duration_ticks": mean_duration,
                "worth_ranking": false,
            }),
        );
    }
    report.insert("test014_strategy_matrix".into(), serde_json::Value::Object(strategy));

    // ---- 确定性：同种子两世界（含社会事件序列） ----
    let mut a = world(55_003, 150, social_params(|_| {}));
    let mut b = world(55_003, 150, social_params(|_| {}));
    run(&mut a, 600);
    run(&mut b, 600);
    let events_a: Vec<(u64, String)> = a
        .events()
        .records()
        .iter()
        .map(|e| (e.tick, e.kind.as_str().to_string()))
        .collect();
    let events_b: Vec<(u64, String)> = b
        .events()
        .records()
        .iter()
        .map(|e| (e.tick, e.kind.as_str().to_string()))
        .collect();
    report.insert(
        "determinism".into(),
        serde_json::json!({
            "hash_equal": a.full_state_hash() == b.full_state_hash(),
            "social_state_equal": a.social().state_hash() == b.social().state_hash(),
            "event_sequence_equal": events_a == events_b,
        }),
    );

    // ---- 快照续跑 ----
    let bytes = snapshot_to_bytes(&a);
    let (mut restored, meta) = snapshot_from_bytes(&bytes).expect("v6 快照必须可加载");
    let hash_at_snapshot = a.full_state_hash();
    assert_eq!(restored.full_state_hash(), hash_at_snapshot);
    run(&mut a, 120);
    run(&mut restored, 120);
    report.insert(
        "snapshot_resume".into(),
        serde_json::json!({
            "format_version": meta.format_version,
            "migrated_from": meta.migrated_from,
            "hash_at_snapshot": format!("{:016x}", hash_at_snapshot),
            "hash_equal_after_resume": a.full_state_hash() == restored.full_state_hash(),
            "social_state_equal_after_resume": a.social().state_hash() == restored.social().state_hash(),
        }),
    );

    // ---- 性能：社会开/关对照（300 个体，debug） ----
    let mut perf = serde_json::Map::new();
    for (name, enabled) in [("social_off", false), ("social_on", true)] {
        let mut w = world(55_004, 300, social_params(|p| p.enabled = enabled));
        // 预热
        run(&mut w, 60);
        let mut samples = Vec::with_capacity(400);
        let started = Instant::now();
        for _ in 0..400 {
            let t = Instant::now();
            w.tick_once();
            samples.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        let total = started.elapsed().as_secs_f64() * 1000.0;
        let (p50, p95) = percentile_pair(&mut samples);
        let window = w.social().last_window.clone().unwrap_or_else(|| w.social().window.clone());
        perf.insert(
            name.into(),
            serde_json::json!({
                "p50_ms": p50,
                "p95_ms": p95,
                "total_ms": total,
                "ticks": 400,
                "social_window_candidates": window.candidates_evaluated,
                "social_window_samples": window.samples,
                "note": "debug 构建；候选数受交错采样约束，不是全量扫描",
            }),
        );
    }
    report.insert("performance_debug".into(), serde_json::Value::Object(perf));

    // ---- 写盘 ----
    let out_dir = repo_root().join("reports").join("stage-5a").join("artifacts");
    std::fs::create_dir_all(&out_dir).expect("创建证据目录失败");
    let path = out_dir.join("stage5a_evidence.json");
    let text = serde_json::to_string_pretty(&serde_json::Value::Object(report))
        .expect("证据 JSON 序列化失败");
    std::fs::write(&path, text).expect("写入证据失败");
    println!("Stage 5A 证据已写入 {}", path.display());

    // 关键断言（证据必须自洽）。
    let social = main.social();
    assert!(!social.bonds.is_empty());
    assert!(!social.repro_events.is_empty());
    assert!(main.ledger_violations().is_empty());
}
