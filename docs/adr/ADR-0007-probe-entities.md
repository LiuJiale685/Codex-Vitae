# ADR-0007：Stage 0 使用「探针实体」验证空间索引

- 状态：已采纳
- 日期：2026-12-18
- 相关需求：Stage 0「空间索引 SpatialHash」；禁止提前实现动物行为

## 背景

Stage 0 要求空间索引支持「个体位置注册和更新、邻域查询、半径查询、批量重建、
查询结果顺序确定、5,000 个体性能」，但同一份任务书明确禁止提前实现
动物摄食、能量代谢、出生繁殖死亡、群体行为等。

矛盾点：没有真实个体，如何验证空间索引在 5,000 个体下的行为与快照重建？

## 决策

引入**显式探针实体** `ProbeEntity`，并在所有对外输出中明确其性质：

```rust
pub struct ProbeEntity {
    pub id: OrganismId,
    pub x: f64,
    pub y: f64,
    pub spawned_at_tick: u64,
    pub genome: GenomeV0,   // 仅承载 schema，不参与任何机制
}
```

约束：

1. 探针只由 `World::build(WorldBuildOptions { probe_count })` 在初始化时按
   `world_generation` 子流派生的确定性序列撒点（落在陆地格上），
   **不参与任何生态/生理计算，不移动、不繁殖、不死亡**。
2. 探针使用真实 `OrganismIdAllocator` 分配 ID，因此 ID 分配器与空间索引
   在快照/恢复路径上被真实覆盖，而非用假 ID。
3. `WorldReport.spatial_index.note` 与 `capability_status` 明确写明
   「探针为测试实体，非模拟生命」。
4. 探针数量默认为 0；CLI 通过 `--probes N` 显式开启。

## 理由

- 这是在不伪造生态行为的前提下，唯一能验证「空间索引 + ID + 快照」三者协同的方式。
- 探针完全确定性（由子流派生），因此不影响可复现性；也不污染其他子流的随机序列。
- 用真实 ID 分配器而非硬编码 ID，使快照恢复后「ID 不复用」被真实检验。

## 后果

- `World` 中存在 `probes: BTreeMap<u64, ProbeEntity>` 字段，Stage 1 引入真实生物后
  应将其替换/并列到 `organisms`，并在 `schema_version` 递增时迁移。
- CLI 与报告的措辞必须持续避免让读者误认为 Stage 0 已有生命活动。
- 探针不消耗 `Environment` / `LifeMutation` 等子流，报告中这些子流抽样数保持 0。
