# ADR-0023：身份扩展（命名 / 关注 / 收藏）与快照容器 v3

- 状态：已采纳
- 日期：Stage 2
- 相关：ADR-0016（档案与谱系 DAG）、ADR-0018（快照 v2）、ADR-0019（版本单一事实源）、PRD §5.7.5、PED-P1-01/02

## 背景

Stage 2 要求：自动命名（确定性、可重复、允许重名）、改名保留名称历史、
关注与收藏可分别增删并持久化、死亡个体仍可打开档案。
Stage 1 的 `Archive` 只有出生/死亡/亲子边，没有名称与玩家标记；
快照容器 v2 对版本做严格等值校验，新增字段必须显式处理旧档。

## 决策

### 1. 身份扩展独立成 `cv-world::identity`，不塞进 `Archive`

- `Archive` 的 `state_hash` 参与 Stage 1 的确定性门禁与既有产物核对。
  把名称/标记塞进去会改变该哈希，等于用 UI 元数据污染模拟档案指纹。
- 新模块持有 `IdentityRegistry { rule, names, watched, favorites }`，
  `World` 只通过 `identity()` / `rename_organism()` / `set_watched()` /
  `set_favorite()` 暴露，死亡个体同样可改（档案不依赖活体集合）。

### 2. 自动名由 `organism_id` 派生，不落盘

- `auto_name(id, rule)` = `{词一}·{词二}{分隔符}{序号}`，两个词与序号都来自
  `StableHasher("cv.identity.name")` 对 ID 原始值的哈希。
- 因此：不占 RNG 子流、不需要为每个个体写一条名称记录、恢复后逐字相同、
  分支之间对同一 ID 也得到同名（名称不是身份，ID 才是）。
- 允许重名：名称没有任何唯一性约束，也不作为主键或引用键。

### 3. 只有玩家改名产生历史

- `NameEntry { name, from_tick, to_tick, source: Auto|Player }`；
  首次改名时补一段 `Auto`（起点 = 出生 Tick，来自 `BirthRecord`，
  缺失时用 0，不猜测），闭合上一段，再追加 `Player` 段。
- 改成与当前名相同视为无操作，不写空历史段。

### 4. 关注与收藏是两个独立集合

`BTreeSet<OrganismId>`，可分别增删；随快照持久化；互不派生。

### 5. 快照容器 v2 → v3，读端接受 v2

- `SNAPSHOT_FORMAT_VERSION = 3`，`SNAPSHOT_MIN_READABLE_VERSION = 2`；
  v1 仍拒绝（ADR-0018：缺少生态状态，静默降级会更糟）。
- v3 在 Stage 1 状态之后追加 `identity` 段：`u32 identity_schema_version` + JSON。
- 读 v2 档时该段不存在，按 `IdentityRegistry::default()` 恢复：
  关注/收藏为空、改名为空，但自动名仍可由 ID 派生——因此
  「恢复后名称一致」在旧档上同样成立。

### 6. 版本常量为什么不升

- `SIM_VERSION` / `SCHEMA_VERSION` 描述**模拟语义与数据字典**，Stage 2 不改变
  任何生态结算、RNG 调用或事件口径，升级它们会让 Stage 1 基线与产物失效
  （需重跑全部 artifacts），收益只是标签更好看。
- 快照容器版本与身份扩展 schema 版本各自独立演进，已足以表达兼容关系。

## 后果

- `full_state_hash` 不包含身份扩展：它是模拟状态指纹。身份一致性由
  `IdentityRegistry::state_hash()` 与快照校验和共同守护（测试
  `rename_watch_favorite_survive_snapshot_roundtrip`）。
- 新增持久化字段的旧档迁移规则写成本 ADR；未来若身份段再升级，
  必须递增 `IDENTITY_SCHEMA_VERSION` 并在此文档追加迁移说明。
- 名称历史增长只与玩家操作次数相关，不随 Tick 线性增长。
