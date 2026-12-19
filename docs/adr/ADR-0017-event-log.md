# ADR-0017：事件日志的写入策略与三层结构

- 状态：已接受
- 日期：Stage 1
- 相关：技术架构 §6、机制规格书 §10、PRD §5.5 / §5.7.7 / §10.1 P0-11 / §10.1 P0-16

## 背景

Stage 1 的出口条件包含「同条件事件级可复现」，P0-11 门禁要求「重大事件至少含观测事实；
关联因素和待验证假设分层显示」。同时文档明确禁止「把每一次普通行为失败写入事件表」，
也禁止「仅凭时间相关性生成确定因果文案」。

事件模块因此要在三个约束之间取平衡：可复现、可解释、不爆炸。

## 决策

### 1. 事件放在 `cv-world::event`，与档案分离

档案回答「谁在何时出生/死亡」，事件回答「世界发生了什么值得解释的变化」。
两者都由 `World` 持有但互不依赖：`Archive` 不知道事件，`EventLog` 只记实体 ID。

### 2. 三层结构用类型隔离，而不是三个字符串字段

```rust
pub enum Fact { Mass(&'static str, f64), Count(&'static str, u64),
                Entity(&'static str, OrganismId), Category(&'static str, &'static str) }
pub struct Hypothesis { statement: &'static str, required_experiment: &'static str }
pub struct EventRecord { observed: Vec<Fact>, associated: Vec<Fact>, hypotheses: Vec<Hypothesis> }
```

- `observed` 只能放 `Fact`，`hypotheses` 只能放 `Hypothesis`，**类型层面无法混淆**。
- `Hypothesis` 强制带 `required_experiment`：任何假设都必须声明「需要什么对照实验」，
  这样「待验证假设」不可能伪装成结论。
- `associated` 也是 `Fact`，但语义是「同期统计」，不构成因果；字段名与展示位置区分。

### 3. Stage 1 只记四类事件

| 类型 | 触发 | 观测事实 |
|---|---|---|
| `Birth` | 一次成功出生（出生档案 + 亲子边已提交） | 子代 ID、繁殖模式、亲代数量 |
| `Death` | 一个体死亡（死亡档案已写入） | 个体 ID、死亡原因分类 |
| `LedgerViolation` | 相对残差 > 1e-6 | 超标项名称与残差值 |
| `NegativePool` | 任一资源池 < 0 | 负池事件计数 |

**不记**：普通行为失败、失败交配、每 Tick 的摄食/移动/代谢。这些只进
`ReproductionStats.failures` 计数器（机制规格书 §4.2）。

### 4. 有界缓冲 + 独立累计计数

- 明细保留最近 `DEFAULT_MAX_EVENTS = 4096` 条。
- `total_recorded` 与 `counts[kind]` 单独维护，**不因缓冲淘汰而丢失**。
- 文档未给出事件上限/抽样率的默认值（记入 `docs/stage-1-open-issues.md`），
  Stage 1 取与 `MAX_RECENT_BIRTHS` 同量级的保守值，100k Tick 下内存可控。

### 5. `event_id` 单调递增，同 Tick 按写入顺序编号

`next_event_id` 从 1 开始，`push` 时立即分配。写入顺序在 `run_life` 中固定为
「出生循环 → 死亡循环」，循环内按 `Vec` 顺序（繁殖阶段候选集已确定序）。
因此同种子 → 同事件 ID → 同序列。

### 6. 幂等去重键为 `(tick, kind, 主要实体)`

`push` 前查 `seen_keys`，命中则返回既有 ID 且不重复写入。
对应「相同事件阶段幂等去重」。Stage 1 的事件都是单次不可重复的
（一个体只出生一次、死亡档案幂等），因此该键不会误伤正常事件。

### 7. 事件参与世界哈希

`World::full_state_hash()` 追加 `events.state_hash()`，后者包含
`next_event_id`、`total_recorded`、四类计数与 `sequence_hash()`。
这样 TEST-002 的「事件序列一致」被世界哈希直接覆盖。

## 后果

- 优点：事实与假设不可能混淆；事件序列可复现；内存有界。
- 代价：缓冲淘汰后无法回查早期事件明细（累计计数仍在）。
  Stage 1 不提供事件持久化，属后续阶段。
- 未覆盖（明确不在 Stage 1）：`WorldBroadcast`（播报）、`severity`、
  `read_state`、灾害/分类/家族事件、EraEventRecord。文档已有定义，
  但按 00 §Stage 3 与 01 §9 属于 Stage 3+。
