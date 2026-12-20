//! Stage 5A 存档与确定性验收（SOC-06）：v6 往返、v5 迁移、分批推进一致。

use cv_core::config::WorldBounds;
use cv_core::{LifeHistoryParams, WorldConfig};
use cv_world::social::{
    SocialParams, SocialState, TraitRange, TraitRanges, SOCIAL_SCHEMA_VERSION,
};
use cv_world::snapshot::{snapshot_from_bytes, snapshot_to_bytes, SNAPSHOT_FORMAT_VERSION};
use cv_world::world::{World, WorldBuildOptions};

fn params() -> SocialParams {
    SocialParams {
        enabled: true,
        relationship_eval_interval_ticks: 15,
        aggregation_eval_interval_ticks: 15,
        bond_eval_interval_ticks: 30,
        bond_formation_threshold: 0.0,
        bond_min_duration_ticks: 60,
        bond_cooldown_ticks: 60,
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
            pair_bond_tendency: TraitRange::new(0.6, 0.9),
            mate_exclusivity: TraitRange::new(0.5, 0.5),
            ..TraitRanges::default()
        },
        ..SocialParams::default()
    }
}

fn world(seed: u64, population: u32) -> World {
    let mut config = WorldConfig::new(seed);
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
            .with_social(params()),
    )
    .expect("世界构建失败")
}

/// SOC-06：v6 快照往返后哈希与关系逐条一致。
#[test]
fn snapshot_v6_roundtrip_preserves_social_state() {
    let mut original = world(52_001, 120);
    for _ in 0..300 {
        original.tick_once();
    }
    assert!(!original.social().bonds.is_empty(), "应有社会关系");

    let bytes = snapshot_to_bytes(&original);
    let (restored, meta) = snapshot_from_bytes(&bytes).expect("v6 快照必须可加载");
    assert_eq!(meta.format_version, SNAPSHOT_FORMAT_VERSION);
    assert_eq!(meta.migrated_from, None);
    assert_eq!(
        original.full_state_hash(),
        restored.full_state_hash(),
        "往返后世界哈希必须一致"
    );
    assert_eq!(original.social(), restored.social());
}

/// SOC-06：分批推进与单步推进逐位一致（社会阶段也参与确定性）。
#[test]
fn chunked_advance_matches_single_step_with_social() {
    let mut single = world(52_002, 100);
    let mut chunked = world(52_002, 100);
    for _ in 0..200 {
        single.tick_once();
    }
    for chunk in [7u64, 13, 1, 60, 119] {
        chunked.advance(chunk);
    }
    assert_eq!(single.tick(), chunked.tick());
    assert_eq!(single.full_state_hash(), chunked.full_state_hash());
    assert_eq!(single.social().state_hash(), chunked.social().state_hash());
}

/// SOC-06：v2–v5 旧档缺失社会段 → 空注册表（不补造关系），可迁移。
#[test]
fn legacy_v5_snapshot_loads_with_empty_social_state() {
    let mut world = world(52_003, 80);
    for _ in 0..120 {
        world.tick_once();
    }
    let bytes = snapshot_to_bytes(&world);

    // 解析文件头。
    let mut off = 8usize;
    let read_u32 = |raw: &[u8], at: usize| u32::from_le_bytes(raw[at..at + 4].try_into().unwrap());
    off += 4; // version
    let schema = read_u32(&bytes, off);
    off += 4;
    let sim_len = read_u32(&bytes, off) as usize;
    off += 4;
    let sim_version = std::str::from_utf8(&bytes[off..off + sim_len])
        .unwrap()
        .to_string();
    off += sim_len;
    let payload_len = read_u32(&bytes, off) as usize;
    off += 4;
    off += 8; // checksum
    let payload = &bytes[off..off + payload_len];

    let social_json = serde_json::to_string(world.social()).unwrap();
    let mut social_tail = Vec::new();
    social_tail.extend_from_slice(&SOCIAL_SCHEMA_VERSION.to_le_bytes());
    social_tail.extend_from_slice(&(social_json.len() as u32).to_le_bytes());
    social_tail.extend_from_slice(social_json.as_bytes());
    assert!(payload.ends_with(&social_tail), "v6 payload 应以 social 段结尾");
    let legacy_payload = &payload[..payload.len() - social_tail.len()];

    let mut hasher = cv_core::hash::StableHasher::new().domain("cv.snapshot.checksum");
    hasher.write_bytes(legacy_payload);
    let checksum = hasher.finish();

    let mut legacy = Vec::new();
    legacy.extend_from_slice(&bytes[..8]);
    legacy.extend_from_slice(&5u32.to_le_bytes());
    legacy.extend_from_slice(&schema.to_le_bytes());
    legacy.extend_from_slice(&(sim_version.len() as u32).to_le_bytes());
    legacy.extend_from_slice(sim_version.as_bytes());
    legacy.extend_from_slice(&(legacy_payload.len() as u32).to_le_bytes());
    legacy.extend_from_slice(&checksum.to_le_bytes());
    legacy.extend_from_slice(legacy_payload);

    let (restored, meta) = snapshot_from_bytes(&legacy).expect("v5 旧档必须可加载");
    assert_eq!(meta.format_version, 5);
    assert_eq!(meta.migrated_from, Some(5));
    let empty = SocialState::default();
    assert_eq!(restored.social().bonds.len(), empty.bonds.len());
    assert_eq!(restored.social().cares.len(), 0);
    assert_eq!(restored.social().units.len(), 0);
    assert_eq!(restored.social().memberships.len(), 0);
    assert!(!restored.social().params.enabled, "旧档社会默认关闭");
    // 旧档恢复后 RNG 必须补齐 Social 子流（否则后续推进越界）。
    assert_eq!(
        restored.rng().streams().len(),
        cv_core::RngStreamId::COUNT,
        "旧档恢复必须补齐缺失的社会 RNG 子流"
    );
}
