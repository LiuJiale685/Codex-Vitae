# ADR-0008：空间索引采用 BTreeMap 桶网格

- 状态：已采纳
- 日期：2026-12-18
- 相关需求：Stage 0「空间索引 SpatialHash」

## 背景

要求：连续坐标、位置注册与更新、邻域查询、半径查询、批量重建、
**查询结果顺序确定**、支持 5,000 个个体。Stage 0 不需要四叉树级别的极端规模。

## 决策

均匀网格哈希：

```
buckets: BTreeMap<(i32, i32), BTreeSet<(u64, u64)>>
```

- 键 `(i32, i32)` 是桶坐标（`bucket_size = 1 环境格 = 10 SBL`）。
- 值集合的元素是 `(distance_key, organism_id)`，`distance_key` 为 `f64::to_bits()`
  的稳定排序键；用 `BTreeSet` 而非 `Vec` 保证同桶内遍历顺序确定。
- `query_radius` 先按桶扫描候选，再做精确实数距离过滤，最后按 `(距离, ID)` 升序返回。
- `rebuild(entries)` 接收外部列表并整体重建，用于快照加载后重建派生缓存。
- 用 `BTreeMap`/`BTreeSet` 而非 `HashMap`：后者的迭代顺序在 Rust 中不保证稳定
  （且受 `RandomState` 影响），会直接违反「查询结果顺序确定」。

## 理由

- 5,000 个体 / 128×128 格时，桶网格的常数因子远优于四叉树，且实现可审计。
- `BTreeMap` 的 `O(log n)` 查找在桶数量级（~10⁴）下完全不是瓶颈。
- 顺序确定性是硬需求，`BTree*` 是满足它的最简选择。

## 后果

- 若未来单世界个体达到 10⁵–10⁶ 且分布极不均匀，需要改为分层网格或多级索引；
  届时 `SpatialHash` 对外接口（insert/update/remove/query_*/rebuild/all_entries）
  保持不变，只换内部结构。
- 桶尺寸固定为 1 环境格，与 `UnitProfile` 绑定；改变桶尺寸必须递增 `schema_version`。
