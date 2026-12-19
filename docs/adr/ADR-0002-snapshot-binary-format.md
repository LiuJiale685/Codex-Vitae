# ADR-0002：快照二进制格式

- 状态：已采纳
- 日期：2026-12-18
- 相关需求：Stage 0「基础快照与序列化」

## 背景

需要满足：保存后可加载、加载后可续跑、**恢复续跑与不中断运行结果完全一致**、
派生缓存允许重建但不得导致不一致。同时必须为 Stage 1+ 的字段增长留出空间。

## 决策

自定义二进制容器 + 手写定点编解码，**不使用** bincode / serde_json 作为存档格式。

容器布局：

```
offset  size  字段
0       8     magic = b"CVITSNAP"
8       4     format_version: u32 LE
12      4     schema_version: u32 LE
16      4     sim_version_len: u32 LE
20      n     sim_version: UTF-8
20+n    4     payload_len: u32 LE
24+n    8     checksum: u64 LE（FNV-1a 覆盖 payload）
32+n    m     payload
```

payload 内容按固定顺序：WorldConfig → Tick → RNG 子流状态 → ID 分配器 → 地理数据 → 探针实体。

关键点：

1. **f64 一律按 IEEE-754 位模式写入，不做任何归一化**。
   归一化只发生在哈希层（`StableHasher::write_f64`），因为哈希语义希望 `-0.0 == 0.0`，
   而存档语义要求位精确往返。二者混用会让「恢复即同态」失效（Stage 0 曾因此出现真实 bug）。
2. **派生缓存不写入**：空间索引、滚动指纹链的临时缓冲、流域汇总等，加载后由
   `World::rebuild_caches()` 重建。理由：候选实现的缓存结构会随性能优化变化，
   写入会把存档格式与实现细节耦合。
3. **加载走 `World::from_snapshot_parts`**，不重跑地理生成算法。
   这样即使未来地理算法升级（`generation_version` 递增），旧档仍可无损读取。
4. `schema_version` 与 `format_version` 分离：前者管字段语义，后者管容器布局。

## 理由

- 手写编解码让「字节级确定性」可审计，不受第三方库默认值影响。
- 带 checksum 的容器可以在 CLI 里做「写完立即回读校验」（`snapshot` 子命令已实现）。

## 后果

- 新增字段必须同时递增 `SCHEMA_VERSION`，并保留旧版本读取分支（或在 ADR 中声明不兼容）。
  v1 → v2 的不兼容已由 [ADR-0018](ADR-0018-snapshot-v2-incompatible-and-stage0-historical.md)
  显式声明，因此未保留 v1 读取分支。
- 每次改 payload 顺序都会破坏旧档，属于有意的显式成本。
