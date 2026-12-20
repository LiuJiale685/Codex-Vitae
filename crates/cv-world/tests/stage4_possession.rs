//! Stage 4 只读附身验收（TEST-POSS-01/04/05）。
//!
//! 重点：附身是纯观察元数据，不改变模拟结果、不进入状态哈希；
//! 证据缓冲随快照恢复，死亡后保留历史且不 panic。

use cv_core::{OrganismId, WorldConfig};
use cv_world::behavior::{BehaviorParams, DecisionReason};
use cv_world::env::DynamicsParams;
use cv_world::life::OrganismState;
use cv_world::possession::PossessionParams;
use cv_world::snapshot::{
    snapshot_from_bytes, snapshot_to_bytes, POSSESSION_SCHEMA_VERSION,
};
use cv_world::world::{World, WorldBuildOptions};

fn stage4_world(seed: u64, population: u32) -> World {
    let mut config = WorldConfig::new(seed);
    config.map_width = 128;
    config.map_height = 128;
    config.bounds = cv_core::config::WorldBounds::from_grid(128, 128, 10.0);
    World::build(
        WorldBuildOptions::new(config)
            .with_initial_population(population)
            .with_dynamic_environment(true)
            .with_dynamics(DynamicsParams::default())
            .with_behavior(BehaviorParams {
                enabled: true,
                ..BehaviorParams::default()
            })
            .with_possession(PossessionParams {
                enabled: true,
                evidence_capacity: 64,
                max_observed: 1,
            }),
    )
    .expect("Stage 4 世界构建失败")
}

fn first_alive(world: &World) -> OrganismId {
    world
        .organisms()
        .iter()
        .find(|o| o.is_alive())
        .map(|o| o.id)
        .expect("世界应至少有一个活体")
}

/// TEST-POSS-01：附身前/后推进相同 Tick，世界哈希与事件序列逐位一致。
#[test]
fn possession_does_not_change_world_hash_or_events() {
    let mut watched = stage4_world(41001, 160);
    let mut control = stage4_world(41001, 160);
    let target = first_alive(&watched);
    watched
        .set_possession(Some(target))
        .expect("活体个体应可附身");
    assert!(watched.possession().is_observed(target.raw()));

    for _ in 0..240 {
        watched.tick_once();
        control.tick_once();
    }

    assert_eq!(
        watched.full_state_hash(),
        control.full_state_hash(),
        "附身不得改变世界状态哈希"
    );
    assert_eq!(
        watched.events().records(),
        control.events().records(),
        "附身不得改变事件序列"
    );
    // 证据确实被记录（否则“哈希不变”可能只是因为观察通道没生效）。
    let buffer = watched
        .possession()
        .buffer(target.raw())
        .expect("附身对象应有证据缓冲");
    assert!(!buffer.is_empty(), "240 Tick 内应记录到决策证据");
    assert!(control.possession().buffer(target.raw()).is_none());
}

/// TEST-POSS-03：相同 Tick 区间按不同批次推进，模拟结果一致（降速只改墙钟节奏）。
#[test]
fn chunked_advance_is_identical() {
    let mut a = stage4_world(41003, 120);
    let mut b = stage4_world(41003, 120);
    a.advance(200);
    let mut remaining = 200u64;
    for chunk in [1u64, 7, 13, 2, 600] {
        if remaining == 0 {
            break;
        }
        let n = chunk.min(remaining);
        b.advance(n);
        remaining -= n;
    }
    assert_eq!(a.tick(), b.tick());
    assert_eq!(
        a.full_state_hash(),
        b.full_state_hash(),
        "分批推进不得改变 Tick 语义"
    );
}

/// TEST-POSS-04：带附身与证据缓冲的快照恢复后，继续推进与不间断推进一致。
#[test]
fn snapshot_resume_with_possession() {
    let mut world = stage4_world(41004, 120);
    let target = first_alive(&world);
    world.set_possession(Some(target)).unwrap();
    for _ in 0..120 {
        world.tick_once();
    }
    let before_hash = world.full_state_hash();
    let before_buffer = world.possession().buffer(target.raw()).cloned().unwrap();
    assert!(!before_buffer.is_empty());

    let path = std::env::temp_dir()
        .join("codex-vitae-tests")
        .join("stage4-possession-resume.cvsnap");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    cv_world::snapshot::save_snapshot(&world, &path).expect("保存快照失败");
    let (mut restored, meta) =
        cv_world::snapshot::load_snapshot(&path).expect("加载快照失败");
    assert_eq!(meta.format_version, cv_world::snapshot::SNAPSHOT_FORMAT_VERSION);
    assert_eq!(
        restored.possession().buffer(target.raw()),
        Some(&before_buffer),
        "恢复后证据缓冲应逐条一致"
    );
    assert_eq!(restored.full_state_hash(), before_hash);

    for _ in 0..120 {
        world.tick_once();
        restored.tick_once();
    }
    assert_eq!(
        restored.full_state_hash(),
        world.full_state_hash(),
        "恢复后继续推进应与不间断推进逐位一致"
    );
    assert_eq!(
        restored.possession().buffer(target.raw()),
        world.possession().buffer(target.raw()),
        "恢复后继续记录的证据应与不间断推进一致"
    );
}

/// TEST-POSS-05：死亡/无效 ID 不 panic，历史证据保留为只读。
#[test]
fn dead_possession_keeps_history_without_panic() {
    let mut world = stage4_world(41005, 80);
    let target = first_alive(&world);
    world.set_possession(Some(target)).unwrap();
    for _ in 0..60 {
        world.tick_once();
    }
    assert!(world
        .possession()
        .buffer(target.raw())
        .map(|b| !b.is_empty())
        .unwrap_or(false));

    // 直接标记死亡（模拟外部/ mortality 路径），下一次 Tick 由附身层兜底清理。
    if let Some(o) = world.organisms_mut().get_mut(target) {
        o.state = OrganismState::Dead;
    }
    world.tick_once();

    assert!(world.possession().is_dead(target.raw()));
    assert!(!world.possession().is_observed(target.raw()));
    assert!(
        world
            .possession()
            .buffer(target.raw())
            .map(|b| !b.is_empty())
            .unwrap_or(false),
        "死亡后历史证据应保留"
    );

    // 已死亡个体不得再次附身；无效 ID 返回明确错误。
    assert!(world.set_possession(Some(target)).is_err());
    assert!(world.set_possession(Some(OrganismId::from_raw(u64::MAX))).is_err());
    // 解除附身不 panic。
    world.set_possession(None).unwrap();
}

/// P1-1：证据必须携带 `choose_candidate` 的分支原因，而不是只有切换/迟滞标记。
#[test]
fn evidence_records_candidate_reason() {
    let mut world = stage4_world(41006, 120);
    let target = world
        .organisms()
        .iter()
        .find(|o| o.is_alive() && o.trophic_mode() == cv_core::TrophicMode::Consumer)
        .map(|o| o.id)
        .expect("应有消费者");
    world.set_possession(Some(target)).unwrap();
    for _ in 0..90 {
        world.tick_once();
    }
    let buffer = world
        .possession()
        .buffer(target.raw())
        .expect("附身对象应有证据缓冲");
    assert!(!buffer.is_empty());
    for record in &buffer.records {
        if record.score.is_some() {
            assert!(
                record.candidate_reason.is_some(),
                "成功决策证据必须带候选原因: {record:?}"
            );
        }
    }
    // 新世界消费者尚未成熟（age=0），候选原因应能解释 Rest，而不只是 held_by_hysteresis。
    assert!(
        buffer.records.iter().any(|r| matches!(
            r.candidate_reason,
            Some(DecisionReason::Immature)
                | Some(DecisionReason::Sated)
                | Some(DecisionReason::EnergyLowFeed)
                | Some(DecisionReason::DrinkLowWater)
                | Some(DecisionReason::SeekMateFound)
                | Some(DecisionReason::NoMate)
        )),
        "应记录到引擎分支原因，实际原因: {:?}",
        buffer
            .records
            .iter()
            .map(|r| r.candidate_reason)
            .collect::<Vec<_>>()
    );
}

/// P2-3：v5 快照去掉 `possession` 段并降版本到 4，模拟 Stage 3 旧档；
/// 加载后应得到空注册表，且不拒绝迁移。
#[test]
fn legacy_v4_snapshot_loads_without_possession_section() {
    let mut world = stage4_world(41008, 80);
    let target = first_alive(&world);
    world.set_possession(Some(target)).unwrap();
    for _ in 0..40 {
        world.tick_once();
    }

    let bytes = snapshot_to_bytes(&world);
    // 解析文件头：magic(8) + version(4) + schema(4) + str(sim) + len(4) + checksum(8)。
    let mut off = 8usize;
    let read_u32 = |raw: &[u8], at: usize| {
        u32::from_le_bytes(raw[at..at + 4].try_into().unwrap())
    };
    off += 4; // version
    let schema = read_u32(&bytes, off);
    off += 4;
    let sim_len = read_u32(&bytes, off) as usize;
    off += 4;
    let sim_version = std::str::from_utf8(&bytes[off..off + sim_len]).unwrap().to_string();
    off += sim_len;
    let payload_len = read_u32(&bytes, off) as usize;
    off += 4;
    off += 8; // checksum
    let payload = &bytes[off..off + payload_len];

    let possession_json = serde_json::to_string(world.possession()).unwrap();
    let mut tail = Vec::new();
    tail.extend_from_slice(&POSSESSION_SCHEMA_VERSION.to_le_bytes());
    tail.extend_from_slice(&(possession_json.len() as u32).to_le_bytes());
    tail.extend_from_slice(possession_json.as_bytes());
    // v6 在 possession 之后还有 social 段；构造 v4 旧档时两段都要去掉。
    let social_json = serde_json::to_string(world.social()).unwrap();
    let mut social_tail = Vec::new();
    social_tail.extend_from_slice(&cv_world::social::SOCIAL_SCHEMA_VERSION.to_le_bytes());
    social_tail.extend_from_slice(&(social_json.len() as u32).to_le_bytes());
    social_tail.extend_from_slice(social_json.as_bytes());
    assert!(payload.ends_with(&social_tail), "v6 payload 应以 social 段结尾");
    let without_social = &payload[..payload.len() - social_tail.len()];
    assert!(
        without_social.ends_with(&tail),
        "去掉 social 后应以 possession 段结尾"
    );
    let legacy_payload = &without_social[..without_social.len() - tail.len()];

    let mut hasher = cv_core::hash::StableHasher::new().domain("cv.snapshot.checksum");
    hasher.write_bytes(legacy_payload);
    let checksum = hasher.finish();

    let mut legacy = Vec::new();
    legacy.extend_from_slice(&bytes[..8]);
    legacy.extend_from_slice(&4u32.to_le_bytes());
    legacy.extend_from_slice(&schema.to_le_bytes());
    legacy.extend_from_slice(&(sim_version.len() as u32).to_le_bytes());
    legacy.extend_from_slice(sim_version.as_bytes());
    legacy.extend_from_slice(&(legacy_payload.len() as u32).to_le_bytes());
    legacy.extend_from_slice(&checksum.to_le_bytes());
    legacy.extend_from_slice(legacy_payload);

    let (restored, meta) = snapshot_from_bytes(&legacy).expect("v4 旧档必须可加载");
    assert_eq!(meta.format_version, 4);
    assert_eq!(meta.migrated_from, Some(4));
    assert!(!restored.possession().is_observed(target.raw()));
    assert!(restored.possession().buffer(target.raw()).is_none());
}

/// P2-1：解除附身应立即清理活体缓冲，避免陈旧证据被当成仍在观察。
#[test]
fn detach_clears_live_evidence_buffer() {
    let mut world = stage4_world(41007, 100);
    let target = first_alive(&world);
    world.set_possession(Some(target)).unwrap();
    for _ in 0..60 {
        world.tick_once();
    }
    assert!(world
        .possession()
        .buffer(target.raw())
        .map(|b| !b.is_empty())
        .unwrap_or(false));

    world.set_possession(None).unwrap();
    assert!(!world.possession().is_observed(target.raw()));
    assert!(
        world.possession().buffer(target.raw()).is_none(),
        "解除附身后活体缓冲必须清理"
    );
    // 仍可重新附身。
    world.set_possession(Some(target)).unwrap();
}
