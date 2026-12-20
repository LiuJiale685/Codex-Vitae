# ADR-0032：决策证据通道与快照 v5

- 状态：已接受（Stage 4）
- 关联：PRD §5.6/§10.2、机制规格书 §6/§12.3、`docs/stage-4-plan.md`、ADR-0025/0031

## 背景

Stage 3 的行为决策只保存“当前状态”（意图/目标/失败/冷却），无法回答
“为什么不动”“评分由哪些项构成”“目标是否仍在感知内”。Stage 4 需要为附身对象
保留详细证据，而普通个体仍只保留聚合窗口计数；同时证据查询不得阻塞模拟。

## 决策

1. **证据结构**（`cv-world::behavior`）：
   - `DecisionReason`：由 `choose_candidate` 的既有分支直接返回，不新增判定；
   - `DecisionInputs`：决策当时的能量/水/健康/维持代谢/年龄/可移动/温度/感知；
   - `ScoreBreakdown`：需求、收益、距离、环境惩罚、总分；`risk` 固定 `None`
     （`weight_risk` 尚未接入评分，证据不得伪造风险分）；
   - `DecisionEvidence`：意图/目标/原因/输入/当前与候选评分/失败/冷却/执行器。
2. **采样边界**：
   - `plan_behaviors` 增加 `observed` 与证据缓冲参数；只对附身对象写入；
   - 普通个体零额外分配，聚合口径（`BehaviorWindow`）完全不变；
   - 缓冲有界（默认 512 条/对象），超出淘汰最旧并累计 `dropped`。
3. **执行器如实标注**：Stage 3 只有消费者 `Feed` 意图会被移动阶段消费；
   生产者/分解者意图标 `*_not_wired`，避免“意图=行为”的误读。
4. **桥接投影**（`cv-bridge::possession`）：
   - 目标是否在感知内、距离、目标存活状态在查询时用 `&World` 重算；
   - 失败类别带 `supported` 标记：`OutOfPerception`/`Unreachable`/`ArbitrationFailed`
     当前不可达，`0` 不代表“未发生”；
   - 证据不足返回 `insufficient_evidence`，`risk=null` 表示“未接线”而不是 0。
5. **快照 v5**：
   - `SNAPSHOT_FORMAT_VERSION: 4 → 5`，新增独立 `possession` 段
     （`POSSESSION_SCHEMA_VERSION = 1`，JSON 载荷）；
   - v2/v3/v4 可读：缺失该段时恢复为空注册表；
   - **不递增** `SIM_VERSION` / `SCHEMA_VERSION`：Stage 4 不改变模拟语义，
     递增会使 Stage 3 证据中的 `full_state_hash`（含 `config.sim_version`）不可复现。

## 后果

- 只读性与降速语义可用哈希/分批推进直接验证（TEST-POSS-01/03）；
- 证据查询在提交点执行，实测平均约 0.1 ms/次（1,000 次，debug 构建）；
- 证据解释力提升，但风险项、生产者意图执行仍属 Stage 3 遗留，已登记 open issues。
