//! Stage 2 身份扩展与快照 v3 兼容（PED-P1-01/02、UI-005、PED-TEST-012）。

use cv_core::WorldConfig;
use cv_world::identity::auto_name;
use cv_world::snapshot::{
    load_snapshot, snapshot_from_bytes, snapshot_to_bytes, SNAPSHOT_FORMAT_VERSION,
};
use cv_world::world::{World, WorldBuildOptions};

fn build(seed: u64, population: u32) -> World {
    World::build(WorldBuildOptions::new(WorldConfig::new(seed)).with_initial_population(population))
        .expect("世界必须可构建")
}

#[test]
fn rename_watch_favorite_survive_snapshot_roundtrip() {
    let mut world = build(12345, 40);
    world.advance(1200);

    let ids: Vec<_> = world.organisms().ids();
    assert!(!ids.is_empty());
    let a = ids[0];
    let b = ids.get(1).copied().unwrap_or(a);

    let auto = world.identity().display_name(a);
    world.rename_organism(a, "观测目标甲").unwrap();
    world.rename_organism(a, "观测目标甲二号").unwrap();
    world.set_watched(a, true);
    world.set_favorite(a, true);
    world.set_watched(b, true);
    let hash_before = world.identity().state_hash();

    let bytes = snapshot_to_bytes(&world);
    let (restored, meta) = snapshot_from_bytes(&bytes).expect("快照必须可恢复");
    assert_eq!(meta.format_version, SNAPSHOT_FORMAT_VERSION);

    assert_eq!(restored.identity().display_name(a), "观测目标甲二号");
    assert!(restored.identity().is_watched(a));
    assert!(restored.identity().is_favorite(a));
    assert!(!restored.identity().is_favorite(b));
    assert_eq!(restored.identity().state_hash(), hash_before);
    // 未改名个体的自动名恢复后不变（可派生，不落盘）。
    assert_eq!(restored.identity().display_name(b), auto_name(b, world.identity().rule()));
    // 名称历史完整保留。
    let history = restored.identity().name_history(a, world.birth_tick_of(a).unwrap());
    assert_eq!(history.len(), 3);
    assert_eq!(history[0].name, auto);
    assert_eq!(history[2].name, "观测目标甲二号");
}

#[test]
fn dead_individual_can_be_renamed_watched_and_opened() {
    let mut world = build(12345, 60);
    // 推进到出现死亡：生活史成熟 2 天、寿命 12 天，30000 Tick 足以产生死亡。
    world.advance(30_000);
    let deaths = world.archive().death_count();
    assert!(deaths > 0, "长跑后应产生死亡档案");
    let dead_id = world
        .archive()
        .death_records()
        .next()
        .map(|d| d.organism_id)
        .unwrap();
    assert!(world.organisms().get(dead_id).is_none());

    world.rename_organism(dead_id, "已故个体").unwrap();
    world.set_favorite(dead_id, true);
    let bytes = snapshot_to_bytes(&world);
    let (restored, _) = snapshot_from_bytes(&bytes).unwrap();
    assert_eq!(restored.identity().display_name(dead_id), "已故个体");
    assert!(restored.identity().is_favorite(dead_id));
    // 死亡档案仍然可查（历史保留）。
    assert!(restored.archive().death(dead_id).is_some());
    assert!(restored.archive().birth(dead_id).is_some());
}

#[test]
fn legacy_v2_snapshot_loads_with_default_identity() {
    // fixture 由 Stage 1 版本二进制生成（M0 冻结），用于 PED-TEST-012。
    let (world, meta) = load_snapshot("tests/fixtures/stage1-snapshot-v2.cvsnap")
        .expect("Stage 1 v2 快照必须仍可读取");
    assert_eq!(meta.format_version, 2);
    assert_eq!(world.tick(), 400);
    // v2 档没有 identity 段：注册表为空，但自动名可按 ID 派生。
    assert_eq!(world.identity().watched_count(), 0);
    assert_eq!(world.identity().favorite_count(), 0);
    assert_eq!(world.identity().renamed_count(), 0);
    let ids = world.organisms().ids();
    assert!(!ids.is_empty(), "v2 快照应带活体种群");
    for id in ids.iter().take(5) {
        let name = world.identity().display_name(*id);
        assert_eq!(name, auto_name(*id, world.identity().rule()));
    }
    // 恢复后仍可正常改名并写入 v3 快照。
    let mut world = world;
    world.rename_organism(ids[0], "旧档首个个体").unwrap();
    let bytes = snapshot_to_bytes(&world);
    let (again, meta) = snapshot_from_bytes(&bytes).unwrap();
    assert_eq!(meta.format_version, SNAPSHOT_FORMAT_VERSION);
    assert_eq!(again.identity().display_name(ids[0]), "旧档首个个体");
    // 旧档 ID 不被重编号。
    assert_eq!(again.organisms().ids()[0], ids[0]);
}

#[test]
fn v1_snapshot_version_is_rejected() {
    let world = build(1, 4);
    let mut bytes = snapshot_to_bytes(&world);
    // 改容器版本字段为 1（magic 之后 4 字节）。
    bytes[8..12].copy_from_slice(&1u32.to_le_bytes());
    let err = snapshot_from_bytes(&bytes).unwrap_err();
    assert!(err.contains("不支持"), "实际错误: {err}");
}
