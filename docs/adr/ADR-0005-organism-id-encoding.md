# ADR-0005：organism_id 64 位编码与分支隔离

- 状态：已采纳
- 日期：2026-12-18
- 相关需求：Stage 0「个体 ID 分配器」

## 背景

硬约束：ID 永久唯一、死亡/删除后不复用、支持存档恢复、支持实验分支、
**不同分支不得产生 ID 冲突**、预留 `BirthRecord` / `ParentChildEdge` 关联能力。

同时 Stage 0 不实现繁殖，但必须让后续能挂上亲子关系。

## 决策

单 `u64` 编码，无外部依赖、可比较可排序：

```
bit 63..48  world_namespace    (16 bit)  世界实例命名空间
bit 47..32  branch_namespace   (16 bit)  实验分支命名空间
bit 31..0   sequence           (32 bit)  分支内单调递增序号
```

- `world_namespace` 由 `world_seed` 派生（`world_namespace_from_seed`），
  同一世界不同运行得到同一命名空间；不同世界自然隔离。
- `branch_namespace = 0` 为主线；实验分支用非零值。
- `sequence` 从 0 起单调递增，**只增不减**；死亡不回收，因此「不复用」是构造性保证。
- `fork_into_branch(branch_namespace)`：继承父分支当前的 `next_sequence` 进度，
  但换 `branch_namespace`，因此父子分支的 ID 永不相等，且分支内序号不会退回 0。
- 快照保存 `(world_namespace, branch_namespace, next_sequence, allocated_in_branch)`，
  加载后 `next_sequence` 原样恢复；`observe_existing(id)` 用于把已读入的实体序号
  纳入水位，防止外部导入实体后重号。

为后续 `BirthRecord` / `ParentChildEdge` 预留：`OrganismId` 是 `Copy + Ord + Hash` 的
`u64` 透明包装，可直接作为边表的端点键，无需额外映射。

## 理由

- 单 `u64` 而非 UUID/字符串：空间索引与边表都按 `u64` 排序，避免字符串比较开销，
  也让「查询结果顺序确定」在 ID 层面天然成立（按 `(distance, id)` 排序）。
- 位域切分使分支隔离无需查表：两个分支的 ID 在 `bit 47..32` 上必然不同。

## 后果

- 每世界 65,536 个分支、每分支约 42.9 亿个体。超出需切换 `schema_version` 并扩展位域，
  属于显式破坏性变更（已在问题清单记录容量边界）。
- `allocate()` 返回 `Result`，序号耗尽时显式失败而不是回绕。
