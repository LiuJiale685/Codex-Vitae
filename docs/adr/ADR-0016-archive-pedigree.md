# ADR-0016：个体档案与谱系 DAG 的实现边界

- 状态：已接受
- 日期：Stage 1
- 相关：ADR-0010（crate 归属）、技术架构 §6.2、机制规格书 §12

## 背景

技术架构 §6.2 把「个体身份与族谱」列为持久历史数据：`BirthRecord`、
`ParentChildEdge`、`DeathRecord` 必须在 Stage 1 落地并通过事件级复现验证（TEST-002），
同时不得进入 Stage 2 的动态分类（PopulationCluster/Taxon）、族谱可视化与社会生态。

## 决策

### 1. 档案放在 `cv-world::archive`，与活体状态分离

档案是历史数据，不参与每 Tick 的高频更新。`World` 持有 `archive: Archive`，
只通过访问器暴露只读视图；活体集合 `Population` 与 `Archive` 各自独立，
避免把历史链拷进个体结构导致快照膨胀。

### 2. `ParentChildEdge` 是唯一权威事实源

- `lineage_id` 只是演化谱系引用，**不得**被解释为父子关系。
- 祖先/后代只能沿边计算；共享功能群、相同生态位、相近基因型都不建立亲属边。
- 档案在内存中维护三张索引：`births`、`deaths`、双向邻接
  `children_of` / `parents_of`，外加边集合 `edges` 用于去重。

### 3. 亲代数量严格 0/1/2，来源标记与数量绑定

`OriginType` 四值：`Founder` / `Introduced` / `Generated`（必须 0 亲代）、
`Offspring`（必须 1 或 2 亲代）。`BirthRecord::validate()` 拒绝其他组合。
档案不判断「是否允许自交」——那属于繁殖机制（Stage 1 已禁止）。

### 4. 事务边界：先校验后写入

`record_birth` 的执行顺序固定为：

1. `BirthRecord::validate()` 校验亲代数量；
2. 环检测：任一亲代可从该子代到达则拒绝（保证 DAG）；
3. 统计未解析亲代（亲代无档案且未标记外部时 `unresolved_parents += 1`）；
4. 写入出生档案；
5. 逐条写入亲子边。

任一步失败都不落盘。测试 `cycle_is_rejected` 断言失败写入**不留下边**。

### 5. 死亡档案幂等

`record_death` 重复写入返回 `DuplicateDeath`；`record_death_idempotent`
把该错误吞掉并保留第一条记录。这样「死亡结算 + 档案写入」可安全重放。

### 6. 查询必须有代数与节点上限

`PedigreeQuery { max_generations, max_nodes, alive_only, offset }`：

- BFS 宽度优先，同一节点经多条路径到达时保留**最小代数**；
- 超过 `max_generations` 且仍有更深节点时置 `depth_limited = true`；
- 超过 `max_nodes` 时截断并置 `truncated = true`；
- `offset` 提供分页。

没有上限的 DAG 遍历在 5000 个体、100k Tick 下会爆炸，因此上限是硬约束。

### 7. 家族状态保守判定

| 状态 | 条件 |
|---|---|
| `Unknown` | 存在未解析亲代，或查询被截断（覆盖不完整） |
| `Continuing` | 任一已知后代或根节点存活 |
| `NoKnownAliveDescendants` | 覆盖完整、无存活后代、且从未有后代 |
| `ConfirmedExtinct` | 覆盖完整、无未解析来源、全部已知后代与根均死亡 |

规则：`unresolved_parents > 0` 一律返回 `Unknown`，绝不升级为「确认灭绝」。
这与技术架构 §6.2 的「数据覆盖不足时不得自动升级为灭绝」一致。

### 8. 档案不持有物质副本

死亡后 C/N/P 由生态账本独立记录，`DeathRecord` 只存事实与位置。
档案**不**保留可参与循环的质量副本（技术架构 §6.2 关键事务边界）。

### 9. 档案参与世界哈希

`Archive::state_hash()` 把出生、死亡、亲子边按确定顺序写入
`cv.archive.state.v1` 域，并并入 `World::full_state_hash()`。
这样任何一条出生/死亡/亲子边差异都会改变世界哈希，直接支撑 TEST-002。

## 接入点

| 时机 | 调用 |
|---|---|
| 播种（`seed_population`） | `record_founder(id, tick, x, y, OriginType::Founder)` |
| 繁殖成功（`run_life`） | `record_birth(child, tick, x, y, parents, None)` |
| 死亡（`run_life` 死亡阶段） | `record_death_idempotent(id, tick, x, y, cause)` |

`reproduction_event_id` 在 Stage 1 传 `None`：本项目尚未引入独立
`ReproductionEvent` 实体（属 P2 社会生态范围）。该字段保留以便后续填充。

## 后果

- 优点：族谱查询完全由边驱动，可审计、可复现、可离线重算。
- 代价：档案随 Tick 单调增长（Stage 1 不做过期回收），
  100k Tick 的规模需要在报告中给出实测内存占用。
- 未覆盖（明确不在 Stage 1）：`OrganismNameHistory`、`PlayerOrganismMark`、
  `FamilyDefinition`/`FamilyStatusSnapshot` 持久化实体、Taxon 成员快照。
