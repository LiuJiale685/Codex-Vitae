//! Stage 5A 社会生态验收（SOC-01~05、TEST-013~017 世界层）。
//!
//! 这些测试使用**人为缩短的生活史**与激进社会参数，目的是在几百 Tick 内
//! 产生可观察的关系；所有数值仍是原型默认，不代表校准结果。

use cv_core::config::WorldBounds;
use cv_core::{LifeHistoryParams, OrganismId, WorldConfig};
use cv_world::social::{
    CareType, PairBondState, PairBondType, SocialParams, TraitRange, TraitRanges,
};
use cv_world::world::{World, WorldBuildOptions};

/// 构造可快速产生社会关系的世界。
fn social_world(seed: u64, population: u32, tweak: impl FnOnce(&mut SocialParams)) -> World {
    let mut config = WorldConfig::new(seed);
    config.map_width = 128;
    config.map_height = 128;
    config.bounds = WorldBounds::from_grid(128, 128, 10.0);
    let mut social = SocialParams {
        enabled: true,
        relationship_eval_interval_ticks: 15,
        aggregation_eval_interval_ticks: 15,
        bond_eval_interval_ticks: 30,
        bond_formation_threshold: 0.0,
        bond_weaken_threshold: 0.35,
        bond_recover_threshold: 0.55,
        bond_dissolve_threshold: 0.10,
        bond_min_duration_ticks: 60,
        bond_cooldown_ticks: 60,
        bond_strength_gain_per_window: 0.08,
        bond_distance_decay_per_window: 0.12,
        partner_search_radius_sbl: 80.0,
        bond_capacity_max: 3,
        seasonal_bond_days: 1,
        care_energy_cost_per_tick: 0.0005,
        care_transfer_efficiency: 0.8,
        care_energy_floor: 0.0,
        care_time_cost_ticks: 5,
        care_max_recipient_age_fraction: 1.0,
        parental_care_threshold: 0.0,
        alloparental_care_threshold: 0.0,
        aggregation_radius_sbl: 40.0,
        aggregation_min_members: 2,
        co_residence_window_ticks: 60,
        co_residence_min_windows: 2,
        co_residence_min_ticks: 100,
        home_range_overlap_threshold: 0.0,
        home_range_max_cells: 64,
        social_unit_capacity: 8,
        social_window_ticks: 120,
        social_window_min_sample_size: 5,
        trait_mutation_sigma: 0.02,
        traits: TraitRanges::default(),
    };
    // 让九个维度都落在中高区间，避免“个体天生不愿社交”导致测试不稳定。
    social.traits = TraitRanges {
        pair_bond_tendency: TraitRange::new(0.6, 0.9),
        bond_maintenance_tendency: TraitRange::new(0.6, 0.9),
        mate_exclusivity: TraitRange::new(0.3, 0.7),
        mate_selectivity: TraitRange::new(0.1, 0.3),
        co_residence_tendency: TraitRange::new(0.6, 0.9),
        parental_investment: TraitRange::new(0.6, 0.9),
        group_affinity: TraitRange::new(0.6, 0.9),
        dispersal_tendency: TraitRange::new(0.0, 0.2),
        kin_preference: TraitRange::new(0.6, 0.9),
    };
    tweak(&mut social);
    let life_history = LifeHistoryParams {
        maturity_age_days: 0.02,
        lifespan_days: 2.0,
        reproduction_interval_days: 0.05,
        offspring_count: 2,
    };
    World::build(
        WorldBuildOptions::new(config)
            .with_initial_population(population)
            .with_life_history(life_history)
            .with_social(social),
    )
    .expect("Stage 5A 世界构建失败")
}

fn first_alive(world: &World) -> OrganismId {
    world
        .organisms()
        .iter()
        .find(|o| o.is_alive())
        .map(|o| o.id)
        .expect("世界应至少有一个活体")
}

fn run(world: &mut World, ticks: u64) {
    for _ in 0..ticks {
        world.tick_once();
    }
}

/// SOC-01 / TEST-013：社会纽带、繁殖事件、亲子边与照料互不推断。
#[test]
fn social_relations_do_not_imply_parentage() {
    let mut world = social_world(51_001, 140, |_| {});
    run(&mut world, 700);

    let social = world.social();
    let bond_count = social.bonds.len();
    assert!(bond_count > 0, "700 Tick 内应形成社会纽带");
    let event_count = social.repro_events.len();
    assert!(event_count > 0, "700 Tick 内应有繁殖事件");

    // 1) 亲子边数量必须与 BirthRecord 的亲代数一致（没有伪亲子边）。
    let expected_edges: usize = world
        .archive()
        .birth_records()
        .map(|b| b.parent_organism_ids.len())
        .sum();
    assert_eq!(
        world.archive().edge_count(),
        expected_edges,
        "社会关系不得生成额外亲子边"
    );

    // 2) ReproductionEvent 的亲代必须与出生档案逐项一致。
    for event in social.repro_events.values() {
        for child in &event.offspring_ids {
            let birth = world
                .archive()
                .birth(*child)
                .expect("事件后代必须有出生档案");
            assert_eq!(
                birth.parent_organism_ids, event.actual_parent_ids,
                "繁殖事件亲代必须与出生档案一致"
            );
        }
    }

    // 3) 社会纽带不等于交配：存在没有纽带引用的繁殖事件（无性/机会型）。
    assert!(
        social.repro_events.values().any(|e| e.bond_id.is_none()),
        "不应把社会纽带当成繁殖前提"
    );

    // 4) 照料关系不等于亲子：非亲代照料存在时，不得出现对应亲子边。
    for care in social.cares.values() {
        if care.care_type == CareType::AlloparentalFeeding {
            assert!(
                !world.archive().parents(care.recipient_id).contains(&care.caregiver_id),
                "非亲代照料不得生成亲子边"
            );
        }
    }
}

/// SOC-02 / TEST-014：配偶策略空间（社会排他、季节性、一对多）可配置运行。
#[test]
fn mate_strategy_space_is_configurable() {
    // 高社会排他：同时活跃纽带上限为 1，且类型为长期。
    let mut exclusive = social_world(51_002, 140, |p| {
        p.traits.mate_exclusivity = TraitRange::new(1.0, 1.0);
    });
    run(&mut exclusive, 500);
    let max_active = exclusive
        .organisms()
        .iter()
        .filter(|o| o.is_alive())
        .map(|o| exclusive.social().active_bonds_of(o.id).len())
        .max()
        .unwrap_or(0);
    assert!(max_active > 0, "排他世界也应形成纽带");
    assert!(max_active <= 1, "社会排他个体同时活跃纽带不得超过 1");
    assert!(exclusive
        .social()
        .bonds
        .values()
        .any(|b| b.bond_type == PairBondType::LongTerm));

    // 非排他：允许一对多（多条 PairBond），不预设策略优劣。
    let mut network = social_world(51_002, 140, |p| {
        p.traits.mate_exclusivity = TraitRange::new(0.0, 0.0);
    });
    run(&mut network, 500);
    let max_active_network = network
        .organisms()
        .iter()
        .filter(|o| o.is_alive())
        .map(|o| network.social().active_bonds_of(o.id).len())
        .max()
        .unwrap_or(0);
    assert!(
        max_active_network >= 2,
        "非排他策略应允许一对多关系网络，实际最大活跃纽带 {max_active_network}"
    );

    // 季节策略：中等排他度 → 季节性纽带，且带到期 Tick。
    let mut seasonal = social_world(51_002, 140, |p| {
        p.traits.mate_exclusivity = TraitRange::new(0.5, 0.5);
    });
    run(&mut seasonal, 500);
    let seasonal_bonds: Vec<_> = seasonal
        .social()
        .bonds
        .values()
        .filter(|b| b.bond_type == PairBondType::Seasonal)
        .collect();
    assert!(!seasonal_bonds.is_empty(), "应出现季节性纽带");
    assert!(seasonal_bonds.iter().all(|b| b.expires_at_tick.is_some()));
}

/// SOC-03 / TEST-016（共居部分）：单次靠近只算 Aggregation；稳定共同生活需窗口证据。
#[test]
fn single_encounter_is_aggregation_not_unit() {
    let mut world = social_world(51_003, 120, |_| {});
    run(&mut world, 55);
    assert!(
        !world.social().aggregations.is_empty(),
        "近距离聚集应被记录为 Aggregation"
    );
    assert!(
        world.social().units.is_empty(),
        "未满足窗口证据前不得建立 SocialUnit"
    );
    assert!(
        world.social().memberships.is_empty(),
        "未满足窗口证据前不得建立成员关系"
    );

    run(&mut world, 400);
    assert!(
        !world.social().units.is_empty(),
        "持续共居窗口证据成立后应建立 SocialUnit"
    );
    assert!(
        !world.social().memberships.is_empty(),
        "应写入带有效期的成员关系"
    );
    let window = world
        .social()
        .last_window
        .as_ref()
        .expect("应有已完成的统计窗口");
    assert!(window.samples > 0);
    assert!(window.live_count > 0);
}

/// SOC-04 / TEST-016：照料成本可追溯、账本闭合；无成本路径不产生照料。
#[test]
fn care_costs_are_auditable_and_ledger_stays_closed() {
    let mut world = social_world(51_004, 140, |_| {});
    run(&mut world, 800);
    let cares: Vec<_> = world.social().cares.values().collect();
    assert!(!cares.is_empty(), "应有照料关系");
    assert!(
        cares
            .iter()
            .any(|c| c.care_type == CareType::ParentalFeeding && c.cost_summary.ticks > 0),
        "亲代照料应累计成本"
    );
    for care in &cares {
        assert!(!care.cost_summary.risk_supported, "风险成本本阶段未建模");
        assert_eq!(care.cost_summary.risk_ticks, 0);
        assert!(care.cost_summary.energy_transferred >= 0.0);
        assert!(care.cost_summary.energy_dissipated >= 0.0);
        let total = care.cost_summary.energy_transferred + care.cost_summary.energy_dissipated;
        assert!(
            total > 0.0 || care.cost_summary.ticks == 0,
            "已结算的照料必须留下能量成本"
        );
    }
    assert!(
        world.ledger_violations().is_empty(),
        "照料不得破坏账本门禁"
    );
    let balance = world.last_balance().expect("应有账本结算");
    assert!(
        balance.passes(1e-6),
        "照料前后的 E/C/N/P/水量必须闭合: {balance:?}"
    );

    // 对照：把两个照料门槛都设到不可能达到的值 → 没有任何照料。
    let mut no_care = social_world(51_004, 140, |p| {
        p.parental_care_threshold = 1.0;
        p.alloparental_care_threshold = 1.0;
    });
    run(&mut no_care, 800);
    assert!(
        no_care.social().cares.is_empty(),
        "门槛不可达时不应产生照料关系"
    );
    assert!(no_care.ledger_violations().is_empty());
}

/// SOC-05 / TEST-017：死亡终止、历史保留、无悬空引用。
#[test]
fn death_terminates_relations_without_dangling_refs() {
    let mut world = social_world(51_005, 160, |p| {
        p.bond_min_duration_ticks = 30;
        p.bond_dissolve_threshold = 0.05;
    });
    // 短寿命：确保 900 Tick 内出现死亡。
    let life_history = LifeHistoryParams {
        maturity_age_days: 0.02,
        lifespan_days: 0.05,
        reproduction_interval_days: 0.05,
        offspring_count: 2,
    };
    let mut config = WorldConfig::new(51_005);
    config.map_width = 128;
    config.map_height = 128;
    config.bounds = WorldBounds::from_grid(128, 128, 10.0);
    let social = world.social_params();
    world = World::build(
        WorldBuildOptions::new(config)
            .with_initial_population(160)
            .with_life_history(life_history)
            .with_social(social),
    )
    .expect("世界构建失败");
    run(&mut world, 900);

    assert!(world.archive().death_count() > 0, "应有个体死亡");
    let social = world.social();
    for bond in social.bonds.values() {
        let a_alive = world.organisms().get(bond.member_a_id).is_some();
        let b_alive = world.organisms().get(bond.member_b_id).is_some();
        if !a_alive || !b_alive {
            assert_eq!(bond.state, PairBondState::Dissolved);
            assert!(bond.end_tick.is_some());
            assert!(bond.end_reason.is_some(), "死亡终止必须有原因");
        }
    }
    for care in social.cares.values() {
        let caregiver_alive = world.organisms().get(care.caregiver_id).is_some();
        let recipient_alive = world.organisms().get(care.recipient_id).is_some();
        if !caregiver_alive || !recipient_alive {
            assert!(care.end_tick.is_some(), "死亡个体的照料必须结束");
            assert!(care.end_reason.is_some());
        }
    }
    for membership in social.memberships.values() {
        assert!(
            social.units.contains_key(&membership.social_unit_id),
            "成员关系不得引用不存在的单元"
        );
        if world.organisms().get(membership.organism_id).is_none() {
            assert!(membership.valid_to_tick.is_some());
            assert!(membership.leave_reason.is_some());
        }
    }
    for unit in social.units.values() {
        if unit.state == cv_world::social::SocialUnitState::Dissolved {
            assert!(unit.dissolved_tick.is_some());
        }
    }
}

/// 只读：社会状态进入 `full_state_hash`（与 identity/possession 相反）。
#[test]
fn social_state_participates_in_full_hash() {
    let mut a = social_world(51_006, 80, |_| {});
    let mut b = social_world(51_006, 80, |_| {});
    run(&mut a, 200);
    run(&mut b, 200);
    assert_eq!(a.full_state_hash(), b.full_state_hash(), "同种子同条件必须一致");
    assert!(a.social().state_hash() != 0);
    // 改变社会参数（不改变其他）应改变哈希：证明社会状态确实参与。
    let mut c = social_world(51_006, 80, |p| {
        p.bond_formation_threshold = 0.05;
    });
    run(&mut c, 200);
    assert_ne!(a.full_state_hash(), c.full_state_hash());
    let _ = first_alive(&a);
}
