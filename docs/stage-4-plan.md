# Stage 4（P1 个体观察）只读审查与实施方案

> 状态：**已完成实施**（批次 1–5 全部落地；证据与限制见 `reports/stage-4/` 与 `docs/stage-4-open-issues.md`）
> 基线：`HEAD = 2c5a91a`（开发起点），工作区干净。
> 依据：`doc/00` §4 Stage 4、`doc/01` §3.2/§3.3/§5.6/§10.2、`doc/03` §6/§12.3/§12.4、
> `doc/04` §6.1/TEST-010~012、`docs/stage-3-plan.md`、`docs/stage-3-open-issues.md`、
> `reports/stage-3/README.md`、`git show --stat 2c5a91a`。
> 口径：文中数值除标注「冻结」外均为**原型默认**，不是校准后的现实常数。

---

## 0. 审查结论摘要

1. Stage 3 已经为行为决策保存了 `Organism.behavior`（意图/目标/失败/冷却），
   但**没有任何决策证据缓冲**：没有评分分解、没有“为什么不动”的原因、没有感知内判定。
   Stage 4 不需要改模拟语义，只需要新增**只读观察通道**。
2. `Organism.behavior` 已进入 `full_state_hash`（经 `Population::state_hash`）。
   因此 Stage 4 的附身注册表与证据缓冲**必须放在世界级观察层并显式排除出哈希**，
   否则「附身前/后同 Tick 哈希一致」不可能成立。
3. `cv-bridge/src/individual.rs` 已把行为字段标注为 `not_implemented` 占位，
   前端 `main.ts` 也在展示占位提示——这正是 Stage 4 要替换的部分。
4. Stage 3 行为层只被 `consumer` 执行器消费；`producer` / `decomposer` 的意图目前
   **不被任何执行器读取**。Stage 4 证据必须把「意图已记录但执行器未接线」如实标出，
   不能据此暗示个体在移动（S4-Q7 的核心）。
5. 现有 `score()` 定义了 `weight_risk` 但**评分公式没有风险项**；
   `OutOfPerception` / `Unreachable` / `ArbitrationFailed` 三类失败在当前行为路径中
   **不可达**。证据必须区分「计数为 0」与「该类当前不可能产生」，不得用 0 冒充。
6. 快照策略建议：**只升快照容器格式 v4 → v5（新增独立 `possession` 段）**，
   `SIM_VERSION` / `SCHEMA_VERSION` 不动（Stage 4 不改变模拟语义），
   以保住 Stage 3 证据中记录的 `full_state_hash` 可复现。

---

## 1. 现状审查（文件与行号）

| 子系统 | 现状 | 关键位置 | Stage 4 要动的地方 |
|---|---|---|---|
| 行为状态 | 每个体保存 `intent/target/decision_tick/locked_until_tick/last_failure/cooldown_until_tick/consecutive_failures` | [behavior/mod.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/behavior/mod.rs#L182-L228)、[life/mod.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/life/mod.rs#L413-L417) | 不改字段语义；新增只读证据结构，仅对附身对象采样 |
| 决策流程 | 交错决策（`id % interval`）、迟滞切换、失败退避；`choose_candidate` 分支决定意图 | [behavior/mod.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/behavior/mod.rs#L352-L442)、L557-L631 | 分支返回值补 `DecisionReason`；记录输入快照与评分分解（不改变分支结果） |
| 评分 | `weight_need/gain/distance/env` 生效；`weight_risk` **未接入** | [behavior/mod.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/behavior/mod.rs#L498-L531) | 证据中 `risk` 显式 `not_wired`，不伪造风险分 |
| 行为窗口 | 当前窗口/最近窗口，9 类失败计数、切换计数 | [behavior/mod.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/behavior/mod.rs#L276-L340)、[world.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/world.rs#L1642-L1663) | 保留聚合口径；附身证据另走环形缓冲（§3） |
| 执行器 | 只有消费者读取 `Feed` 目标移动；生产者/分解者不读意图 | [consumer.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/life/consumer.rs#L119-L140)、`life/producer.rs`、`life/decomposer.rs` | 证据增加 `executor` 标记（`consumer_movement` / `not_wired`） |
| 死亡 | 死亡个体从 `organisms` 删除、从空间索引移除、写档案与事件 | [world.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/world.rs#L1784-L1831)、[mortality.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/life/mortality.rs#L138-L190) | 附身注册表在死亡后标记 `dead`，保留历史缓冲，不悬空引用 |
| 世界哈希 | `Population::state_hash` 含 `behavior`；`identity` 明确不入哈希 | [world.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/world.rs#L1908-L1994)、[life/mod.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/life/mod.rs#L522-L541)、world.rs L131-L135 | 新增 `possession` 明确**不进入** `full_state_hash` |
| 快照 | 容器 v4、`Stage1State` JSON（含 `behavior`）、独立 `identity` 段 | [snapshot.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/snapshot.rs#L34-L54)、L663-L723、L769-L788 | v5 + 独立 `possession` 段（serde 默认空），v4 可读 |
| 桥接 | `individual.rs` 行为为占位；无附身 DTO | [individual.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-bridge/src/individual.rs#L41-L46)、L131-L137、L241 | 新增 `possession.rs`；替换占位为引擎证据 DTO |
| 运行时 | 查询只在提交点执行；`Query` 枚举无附身 | [cv-runtime/lib.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-runtime/src/lib.rs#L206-L219)、L551-L603、L914-L1057 | 新增 `Query::Possession`；新增 `SetPossession` 命令（观察元数据） |
| 应用层 | `launch_info` 下发 `ui`/`stage3`；命令直通 | [cv-app/main.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-app/src/main.rs#L106-L119)、L154-L258、L417-L440 | 下发 `observation` 段；解析 `possession` 查询 |
| 前端 | 个体面板占位；无感知圈/目标连线；镜头不跟随 | [main.ts](file:///d:/workspaces/trae/Codex-Vitae/app/src/main.ts#L594-L629)、[worldmap.ts](file:///d:/workspaces/trae/Codex-Vitae/app/src/worldmap.ts#L287-L315)、[index.html](file:///d:/workspaces/trae/Codex-Vitae/app/index.html#L112-L142) | 附身面板、感知圈/目标连线、跟随、降速提示、实际 Tick/s |
| 配置 | Stage 3 基线已含 `behavior`；无观察参数 | [stage3.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-config/src/stage3.rs#L22-L34)、[stage3_baseline.json](file:///d:/workspaces/trae/Codex-Vitae/config/stage3_baseline.json) | 新增 `stage4.rs` + `stage4_baseline.json`（Stage 3 全量 + `possession`/`observation`） |
| 调度器 | 倍率只影响推进数量；暂停/单步语义已冻结 | [scheduler.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/scheduler.rs#L52-L102) | 不改；降速只走 `SetSpeed` |

**编辑注意（已实测字节头）**

- `crates/cv-app/src/main.rs`、`app/src/main.ts`、`app/src/worldmap.ts` 带 UTF-8 BOM（`EF BB BF`），编辑时保留 BOM 与 LF。
- `crates/cv-runtime/src/lib.rs` 当前无 BOM（`2F 2F 21`），LF。
- `crates/cv-world/src/world.rs` 是 **CRLF**，其余 Rust 文件为 LF；编辑 world.rs 时保持 CRLF，避免整文件 diff。

---

## 2. 范围

### 2.1 本阶段交付（对应 `doc/00` §Stage 4）

| # | 交付 | 落点 |
|---|---|---|
| 1 | 只读附身：选择个体进入观察模式、跟随视野、显示档案 | `EngineCommand::SetPossession` + `World.possession` + 前端 |
| 2 | 决策证据：意图/目标/感知判定/最近失败/冷却/连续失败/上次决策 Tick/评分摘要 | `behavior` 证据结构 + `cv-bridge/src/possession.rs` |
| 3 | 行为证据可视化：感知范围、目标连线、意图/失败标签 | `worldmap.ts` 叠加层 |
| 4 | 观察降速保护：高位提示/可选自动降速、显示实际 Tick/s | `observation` 参数 + 前端横幅 + `status.actual_ticks_per_sec` |
| 5 | 证据数据通道：附身对象环形缓冲，普通个体仅聚合窗口 | `cv-world/src/possession.rs` |
| 6 | 快照与生命周期：注册表/缓冲入快照；死亡/消失/恢复明确处理 | snapshot v5 + 死亡清理 |

### 2.2 明确不做（沿用任务书，不再扩大）

- 有限引导/直接控制、修改个体决策；
- 社会生态（PairBond/共同居住/照料/SocialUnit）、迁徙、纪元/里程碑、Taxon 动态分类；
- R2/R3、地貌侵蚀、离线补算；
- 用 UI 或脚本伪造演化事实；
- **不顺手修** Stage 3 已知限制（妊娠能量终止、卵被捕食、灭绝阈值、等高线缓存、10 万 Tick 内存趋势），
  除非另行确认。

---

## 3. 数据模型与证据通道设计

### 3.1 核心原则

1. **证据只来自引擎**：`cv-bridge` 只做投影，不从位置/状态反推意图；
   前端只渲染 DTO。
2. **附身不改变模拟**：不改 `Organism` 字段、不消耗 RNG、不进入 Tick 相位、
   不改变决策分支与任何账本。
3. **证据不入哈希**：与 `identity` 同一处理方式（world.rs L131-L135 的先例）。

### 3.2 新增世界级观察层（`cv-world/src/possession.rs`）

```text
PossessionState {
  observed: BTreeSet<u64>,               // 当前附身 id（UI 同时只允许 1 个，上限可配）
  buffers: BTreeMap<u64, EvidenceBuffer>,// 每个被附身个体的环形缓冲
  dead: BTreeMap<u64, u64>,              // 已死亡附身对象的死亡 Tick（只读历史）
}

EvidenceBuffer {
  records: VecDeque<DecisionEvidence>,
  capacity: usize,                       // S4-Q1 默认 512
  dropped: u64,                          // 覆盖度证据（不是失败）
}

DecisionEvidence {
  tick, organism_id,
  intent, target,                        // 决策结果（引擎写入）
  reason: DecisionReason,                // 决策结果：切换/迟滞/失败/冷却（S4-Q7）
  candidate_reason: Option<DecisionReason>, // choose_candidate 分支原因（解释 sated/immature/no_mate 等）
  inputs: DecisionInputs,                // 决策时输入快照
  score: Option<ScoreBreakdown>,         // 需求/收益/距离/环境；risk 标明未接线
  last_failure, cooldown_until_tick, consecutive_failures,
  decision_tick, locked_until_tick,
  executor: IntentExecutor,              // consumer_movement / producer_not_wired / decomposer_not_wired
}
```

- `DecisionInputs`：`energy_reserve`、`water_store`、`health`、`maintenance_e`、
  `age_ticks`、`maturity_ticks`、`sexual_reproduction`、`motile`、
  `thermal_factor`、`cell`、`environment_ok`、`perception_sbl`。
- `DecisionReason`：`switched`、`held_by_hysteresis`、`sated`、`immature`、
  `no_mate`、`producer_healthy`、`producer_unhealthy`、`decomposer_routine`、
  `drink_low_water`、`energy_low_feed`、`no_target`、`environment_unsuitable`、
  `energy_insufficient`、`capability_insufficient`、`cooldown`。
  这些原因由 `choose_candidate` 的**现有分支**直接返回，不新增判定、不改变走向。
- `ScoreBreakdown`：`need`、`gain`、`distance`、`env_penalty`、`total`；
  `risk` 字段固定为 `None`，DTO 里写明「`weight_risk` 未接入评分（Stage 3 遗留）」。
- `IntentExecutor`：只有 `Feed` 且 `consumer` 且 `motile` 才是 `consumer_movement`；
  其余意图标记 `not_wired`，让「意图写了但个体不动」有明确解释。

### 3.3 采样与写入路径

- `plan_behaviors` 增加两个参数：`observed: &BTreeSet<u64>` 与
  `sink: &mut BTreeMap<u64, EvidenceBuffer>`；只对 `observed` 命中的个体写入证据。
- 普通个体完全走原路径，零额外分配；附身个体每 `decision_interval_ticks`（默认 15）
  写入一条记录，512 条 ≈ 7,680 Tick ≈ 5.3 模拟日。
- 冷却分支（behavior/mod.rs L382-L388）对附身个体同样记录一条
  `reason = cooldown` 的证据，保证 UI 能看到「为什么这个 Tick 没有决策」。
- 缓冲写入发生在 `Life` 的子阶段 L3（行为意图），**不是新相位**；写入量 O(1)。
- 死亡清理：`process_mortality` 返回的死亡事件在 world.rs L1791-L1831 处理时，
  同步 `possession.mark_dead(id, tick)`：保留缓冲、标记死亡，不删记录、不 panic。
- TickEnd 兜底（每 Tick O(#observed) ≤ 1）：若 `observed` 中的 id 已不在活体集合
  且未标记死亡，则标记 `dead` 并保留历史，避免悬空引用。

### 3.4 快照影响

- `Stage1State` **不加**附身字段（避免改变已有 JSON 段语义）。
- 新增独立段（与 identity 同型）：
  `u32 POSSESSION_SCHEMA_VERSION = 1` + JSON（`PossessionState`）。
- `SNAPSHOT_FORMAT_VERSION: 4 → 5`；`SNAPSHOT_MIN_READABLE_VERSION` 保持 2；
  `SNAPSHOT_MIGRATABLE_VERSIONS = [2, 3, 4]`。
- v2/v3/v4 读取：缺少 `possession` 段时恢复为空注册表（`serde(default)` 语义），
  `SnapshotMeta` 继续用 `migrated_from` 标注；不重编号 ID、不改写亲子边/事件。
- 体积预算：512 条 × 约 200 B ≈ 100 KB，远低于 Stage 3 的 +2 MB 预算。
- `SIM_VERSION` / `SCHEMA_VERSION` **不变**（见 Q8）：Stage 4 不改变模拟语义，
  保住 Stage 3 证据里 `full_state_hash` 的可复现性。

### 3.5 只读 DTO（`cv-bridge/src/possession.rs`）

```text
PossessionView {
  status: "ok" | "not_possessed" | "insufficient_evidence" | "organism_dead"
        | "unknown_target" | "not_implemented",
  subject: { id, name, alive, position, perception_sbl, perception_cells,
             trophic_mode, energy_reserve, water_store, health } | null,
  current: DecisionEvidenceDto | null,          // 缓冲中最新一条
  history: Vec<DecisionEvidenceDto>,            // 最新在前，limit 由查询参数控制
  target: TargetResolutionDto | null,           // 引擎当前重算，不是决策时的缓存
  failure_classes: Vec<{ class, supported, count_in_buffer }>,
  observation: { evidence_records, capacity, dropped, coverage,
                 behavior_enabled, last_decision_tick, executor }
}
```

- `TargetResolutionDto`：`kind`（none/cell/entity）、`position`、`distance_sbl`、
  `within_perception`、`target_state`（alive/dead/gone/out_of_perception）。
  由 `&World` 在查询时重算（引擎数据），**不是前端按坐标推测**。
- `insufficient_evidence`：附身成功但缓冲为空、或行为未启用、或该个体尚未轮到决策槽位；
  UI 必须显示该状态，不得显示 0 分或推测意图。
- 失败类别 `supported`：
  `NoTarget`、`ResourceInsufficient`（映射 `energy_insufficient` 之外的资源类）、
  `CapabilityInsufficient`、`EnvironmentUnsuitable`、`EnergyInsufficient`、`Cooldown` 为可达；
  `OutOfPerception`、`Unreachable`、`ArbitrationFailed` 标记 `supported=false`
  （当前行为路径不产生，见 §7 遗留缺陷 D3）。
- `individual_detail` 的 `behavior` 占位替换为同一份证据摘要
  （`status`、`intent`、`target`、`reason`、`last_failure`、`cooldown_until_tick`、
  `consecutive_failures`、`decision_tick`）；历史明细仍走 `possession` 查询，避免档案查询变重。

---

## 4. Tick / 线程 / 查询边界

1. **相位不变**：`TickBegin → Environment → Life → Ecology → TickEnd`；
   证据写入与死亡标记都在既有 `Life` 内完成，不新增/不重排阶段。
2. **附身是观察元数据**：`SetPossession` 与已有 `SetWatch`/`SetFavorite` 同型
   （[command.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-bridge/src/command.rs#L23-L34) L857-L870 的执行先例）：
   只改观察注册表，不接受任何“改变决策/移动/摄食”的载荷。
3. **查询在提交点**：`Query::Possession` 在 [runtime/lib.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-runtime/src/lib.rs#L551-L603) 的提交点执行，
   返回缓冲副本与目标重算；不阻塞 Tick 批次，`query_ms` 继续发布为证据。
4. **降速语义**：只允许 `SetSpeed` 改倍率；降速不进入模拟、不改 Tick 含义。
   UI 必须同时显示目标倍率与实测 `actual_ticks_per_sec`（status.rs 已分字段）。
5. **自动降速策略**（S4-Q2）：默认**只提示不自动降速**；开启自动时由前端在
   附身且目标倍率 > `observation.slowdown_speed` 时提交一次 `SetSpeed`，
   并在面板显示“已自动降速到 10x（可在设置关闭）”。
   阈值必须是合法档位（`SPEED_STEPS`），否则命令会被 `invalid_payload` 拒绝。
6. **不提供 `&mut World`**：`cv-bridge` 仍只有 `&World`；控制只存在于
   `EngineCommand`，引擎线程独占执行。

---

## 5. 验收项 → 测试映射

| 验收项 | 测试（建议文件/名） | 断言要点 |
|---|---|---|
| TEST-POSS-01 只读性/哈希不变 | `cv-world/tests/stage4_possession.rs::possession_does_not_change_world_hash` | 同种子两个世界，一个附身、一个不附身，推进 N Tick；`full_state_hash` 相等；`events().records()` 序列相等；附身世界 `possession` 非空但哈希不变 |
| TEST-POSS-02 决策证据逐字段一致 | `cv-world/tests/stage4_possession.rs::evidence_matches_engine_state` + `cv-bridge` 单测 | 证据最新一条的 `intent/target/last_failure/cooldown_until_tick/consecutive_failures/decision_tick` 与 `world.organisms().get(id).behavior` 完全相等；目标死亡/移动后 `TargetResolutionDto` 立即变化；缓冲为空时 `status=insufficient_evidence` |
| TEST-POSS-03 降速只改墙钟速度 | `cv-world/tests/stage4_possession.rs::chunked_advance_is_identical` + `cv-runtime/tests/stage4_evidence.rs::speed_does_not_change_tick_semantics` | 同一世界按 1/7/600 Tick 分批推进相同总量，最终哈希一致；引擎层不同目标倍率推进到同一 Tick 后哈希一致 |
| TEST-POSS-04 快照续跑 | `cv-world/tests/stage4_possession.rs::snapshot_resume_with_possession` | 附身 + 缓冲 → 保存/恢复 → 继续推进与不间断推进哈希一致；`possession()` 缓冲逐条相等；v4 旧档无 `possession` 段可加载 |
| TEST-POSS-05 死亡/消失/无效 ID | `stage4_possession.rs::dead_possession_keeps_history_without_panic` | 附身对象死亡后 `status=organism_dead`、历史仍可查、不 panic；无效 ID 返回 `unknown_target`；恢复后不悬空 |
| TEST-POSS-06 查询性能与不阻塞 | `cv-runtime/tests/stage4_evidence.rs::possession_query_is_cheap_and_read_only` | 重复查询 1,000 次总耗时写入证据；查询前后 `tick` 与 `full_state_hash` 不变；`last_query_ms` 有值 |
| TEST-010 时间语义回归 | `cv-runtime/tests/runtime_contract.rs` 新增/复用 | 相同 Tick 区间不同墙钟推进节奏，模拟结果一致；目标/实际吞吐分开显示 |
| Stage 1–3 回归 | `cargo test --workspace` | 全部既有测试保持通过；Stage 3 证据可重跑 |

证据脚本：`crates/cv-runtime/tests/stage4_evidence.rs`（`#[ignore]` 写盘），
输出 `reports/stage-4/artifacts/stage4_evidence.json`：
附身证据样例、原因直方图、失败类别 supported 表、目标判定、快照续跑、
分批推进哈希一致、查询耗时、降速前后 Tick 语义一致。

---

## 6. 配置

### 6.1 `config/stage4_baseline.json`

复用 Stage 3 基线全部段（数值一字不改），只追加：

```json
"possession": {
  "enabled": true,
  "evidence_capacity": 512,
  "max_observed": 1
},
"observation": {
  "auto_slowdown": false,
  "slowdown_speed": 10.0,
  "slowdown_warn_speed": 10.0,
  "follow_camera": true,
  "query_interval_ms": 250,
  "history_limit": 128
}
```

- 解析：`crates/cv-config/src/stage4.rs` 的 `Stage4Baseline { stage3, possession, observation }`，
  复用 Stage 3 的逐键校验（缺键/未知键/一致性检查），不写第二套解析器。
  需要给 `Stage3Baseline` 增加一个 `from_json_with_extra(text, extra_root_keys)` 入口（`from_json` 转调，行为不变）。
- `Stage4Baseline::default()` 与文件逐项相等（测试 `stage4_defaults_match_repository_baseline`）。
- `launch_info` 新增 `observation`（含上表全部字段）与 `possession.enabled`；
  前端禁止硬编码。
- 版本头：`sim_version`/`schema_version` 继续复述编译期常量（不递增，见 Q8）。

### 6.2 参数理由

| 参数 | 值 | 理由 |
|---|---|---|
| `evidence_capacity` | 512 | 15 Tick/决策 ≈ 5.3 模拟日；256 偏短（约 2.7 日），1024 体积收益低 |
| `max_observed` | 1 | PRD §3.2 个体观察是单目标；上限可配，多目标不在一期 UI 暴露 |
| `auto_slowdown` | false | 默认不劫持玩家倍率；只提示 |
| `slowdown_warn_speed` / `slowdown_speed` | 10 / 10 | PRD 个体观察档 `暂停/单步/1x`，可选 `5x–10x`；阈值取合法档位 |
| `history_limit` | 128 | UI 列表只展示最近一段，完整缓冲仍可导出证据 |

---

## 7. S4-Q1~Q7 裁决建议

| ID | 问题 | 结论 / 建议 | 理由 |
|---|---|---|---|
| S4-Q1 | 证据保留多久 | **环形缓冲 512 条/附身对象**（可配 256–1024），并按 `decision_tick` 去重覆盖 | 以决策次数而非 Tick 计量，语义稳定；512 覆盖约 5.3 模拟日，足够回溯“为什么不动” |
| S4-Q2 | 自动降速默认与阈值 | **默认只提示，不自动降速**；阈值 10x（`slowdown_warn_speed`），自动降速需显式开启 `auto_slowdown`，且只能降到合法档位 | 降速属于玩家控制权；不得静默改变运行节奏；UI 同时显示实际 Tick/s |
| S4-Q3 | 注册表是否进快照 | **进快照**：只存 `organism_id` + 证据缓冲 + 死亡标记；v5 独立段，v2–v4 可读 | 恢复后可直接继续观察；缓冲与模拟状态解耦，不进哈希 |
| S4-Q4 | 附身个体死亡后 | **保留历史只读，状态 `organism_dead`，提示“个体已死亡”，不自动附身后代**；再次附身需更换 ID | 与 PRD §5.7.4 历史保留一致；避免把“后代”当成同一观察对象 |
| S4-Q5 | 证据不足 | **显式 `insufficient_evidence`**，原因细分（未到决策槽位/行为未启用/缓冲为空）；禁止 0 或推测值 | PRD §6.2 / doc/03 §4.1 口径 |
| S4-Q6 | 独立权限标识 | **不做权限系统，但 UI 明确显示“只读附身”徽标**，与实验/控制模式区分；命令类型只有观察元数据 | 单机观察，无需 RBAC；关键是用户不会误以为可控制 |
| S4-Q7 | 证据几乎全是 Rest/无切换 | **新增 `DecisionReason` + `candidate_reason` + 决策输入 + 评分分解 + 执行器标记**；Rest 的原因由引擎分支给出（`sated`/`immature`/`healthy`/`no_mate`），并标注生产者/分解者意图“未接线” | 当前窗口 `switches=0` 是窗口口径（跨窗口首次定向不计入当前窗口）+ 消费者多数处于饱食/未成熟分支，不是“没有决策”；证据必须解释而不是只显示 0 |

### 7.1 新增待确认决策（审查中发现）

| ID | 问题 | 建议 |
|---|---|---|
| S4-Q8 | 是否递增 `SIM_VERSION` / `SCHEMA_VERSION`？ | **不递增**。Stage 4 不改变模拟语义；递增会让 Stage 3 证据中的 `full_state_hash`（含 `config.sim_version`）不可复现。只升快照容器 `SNAPSHOT_FORMAT_VERSION 4→5`，并注册 v4→v5 迁移 |
| S4-Q9 | 附身如何设置：命令还是查询副作用？ | **命令** `EngineCommand::SetPossession { id: Option<String> }`，与 `SetWatch`/`SetFavorite` 同型；只是观察注册表，不是控制命令。查询保持纯只读 |
| S4-Q10 | 是否顺手修 Stage 3 行为遗留（风险项、不可达失败类、生产者意图执行）？ | **本阶段不修**，只在证据中如实标注（`not_wired` / `supported=false`），避免改变决策与 Stage 3 基线；修复放入 Stage 5 或单独裁决 |

---

## 8. 其他 Stage 0–3 遗留缺陷（审查发现，本阶段不修）

| ID | 缺陷 | 证据 | 对本阶段的影响 |
|---|---|---|---|
| D1 | `weight_risk` 配置未接入评分公式 | behavior/mod.rs L498-L531 无风险项 | 证据 `risk` 必须标 `not_wired`，不得编造 |
| D2 | 生产者/分解者意图无执行器消费 | producer.rs / decomposer.rs 不读 `Organism.behavior`；consumer.rs L119-L140 只处理 `Feed` | 证据必须标 `executor=not_wired`，否则会误导“意图=行为” |
| D3 | 三类失败不可达：`OutOfPerception`、`Unreachable`、`ArbitrationFailed` | `choose_candidate` 只返回 NoTarget/EnvironmentUnsuitable/EnergyInsufficient/CapabilityInsufficient；无仲裁队列 | 失败类别表需带 `supported`，不能让 0 被当成“没发生” |
| D4 | 冷却期内每个决策 Tick 都记一次 `Cooldown` 失败 | behavior/mod.rs L382-L388 | 失败计数字段需说明“含冷却重复计数”；证据里 `cooldown_hits` 单列 |
| D5 | `switches` 只在“切换到非 None 目标”时加一 | behavior/mod.rs L421-L439；从 Feed 转 Rest(None) 不计 | Stage 3 证据 `switches=0` 不能单独当“无决策”证据；Stage 4 另记 `intent_changes` |
| D6 | `broadcast.max_items` 配置未生效 | `BroadcastLog::new()` 无容量参数（broadcast.rs L38-L44；world.rs L521/L614） | 与 Stage 4 无关；记录后由后续裁决接线 |
| D7 | `WorldStatus.queued_commands` 恒为 0 | runtime publish 传 0（lib.rs L763-L773），status 字段 L31 | 低优先级；Stage 4 不依赖 |
| D8 | 行为窗口轮换在 `run_life` 与 `plan_behaviors` 内重复 | world.rs L1646-L1653；behavior/mod.rs L364-L367 | 当前无害；不改，避免触碰 Stage 3 数值 |
| D9 | 消费者锁定 `Feed` 目标后 15 Tick 内不复查感知 | consumer.rs L121-L133 | Stage 4 的“目标是否在感知内”必须查询时重算，不能沿用决策时的判定 |
| D10 | `plan_behaviors` 每 Tick 全量扫描种群过滤 id | behavior/mod.rs L372-L376 | 5,000 个体仍可接受；Stage 4 不增加每 Tick 证据开销（只对附身对象写） |

---

## 9. 实施批次（确认后按序执行）

1. **批次 1：内核观察层**
   - `cv-world/src/possession.rs`（`PossessionState` / `EvidenceBuffer` / DTO 结构）
   - `behavior` 扩展：`DecisionReason`、`DecisionInputs`、`ScoreBreakdown`、`IntentExecutor`；
     `plan_behaviors` 可选采样参数（未附身时零开销）
   - `World` 字段、`set_possession`、死亡标记、TickEnd 兜底校验
   - 快照 v5 + `possession` 段 + v4 迁移
   - 测试：TEST-POSS-01/04/05
2. **批次 2：桥接证据**
   - `cv-bridge/src/possession.rs`（`PossessionView`、目标重算、失败类别 supported）
   - `individual.rs` 占位替换
   - 测试：TEST-POSS-02
3. **批次 3：运行时与应用**
   - `Query::Possession`、`EngineCommand::SetPossession`（含校验与拒绝码）
   - `RuntimeConfig`/`from_stage4_baseline`、`cv-config/src/stage4.rs`、`stage4_baseline.json`
   - `launch_info.observation`、`cv-app` 查询解析
   - 测试：TEST-POSS-03/06、TEST-010
4. **批次 4：前端**
   - `index.html` 附身面板 + 只读徽标 + 降速横幅
   - `main.ts` 附身选择/轮询/错误态（`insufficient_evidence`/`organism_dead`）
   - `worldmap.ts` 感知圈、目标连线、跟随视野（不改缩放/环境采样）
   - `npm run build`
5. **批次 5：证据与文档**
   - `cv-runtime/tests/stage4_evidence.rs`（`#[ignore]` 写盘）
   - `reports/stage-4/README.md` + `artifacts/`
   - `docs/stage-4-open-issues.md`（含 D1–D10 与未验证项）
   - ADR-0031（附身只读边界与观察元数据）、ADR-0032（证据通道与快照 v5）

每个批次完成即跑 `cargo test --workspace`；前端批次追加 `cd app; npm run build`。

---

## 10. 交付物清单

- `docs/stage-4-plan.md`（本文）
- `config/stage4_baseline.json`、`config/stage4_baseline.md`
- `crates/cv-config/src/stage4.rs`
- `crates/cv-world/src/possession.rs`、`behavior/mod.rs` 证据扩展、`world.rs` 字段/清理
- `crates/cv-world/src/snapshot.rs`（v5 + `possession` 段 + 迁移）
- `crates/cv-bridge/src/possession.rs`、`individual.rs`（占位替换）、`command.rs`（`SetPossession`）、`lib.rs` 导出
- `crates/cv-runtime/src/lib.rs`（`Query::Possession`、`from_stage4_baseline`）
- `crates/cv-app/src/main.rs`（`possession` 查询、`launch_info.observation`）
- `app/index.html`、`app/src/main.ts`、`app/src/worldmap.ts`、按需 `app/src/style.css`
- `crates/cv-world/tests/stage4_possession.rs`
- `crates/cv-runtime/tests/stage4_evidence.rs`（`#[ignore]`）
- `reports/stage-4/README.md` + `reports/stage-4/artifacts/stage4_evidence.json`
- `docs/stage-4-open-issues.md`
- `docs/adr/ADR-0031-possession-readonly-boundary.md`、`docs/adr/ADR-0032-evidence-channel-and-snapshot-v5.md`

---

## 11. 风险

| ID | 风险 | 缓解 |
|---|---|---|
| R1 | 证据缓冲误入 `full_state_hash`，破坏只读性证据 | 不写入 `Organism`/`Population`；TEST-POSS-01 强制对比哈希与事件序列 |
| R2 | 快照 v5 破坏旧档读取 | v4→v5 注册迁移；`identity_snapshot` / `stage3` 续跑测试 + 新增 v4 样本测试 |
| R3 | 决策原因扩展意外改变分支 | `choose_candidate` 只增加返回标签，不增加判定；TEST-POSS-01 哈希一致兜底 |
| R4 | 证据被解读为“个体在按意图行动”（生产者/分解者未接线） | `executor` 标记 + UI 文案“意图已记录、执行器未接线” |
| R5 | 自动降速被当成模拟规则 | 默认关闭；只走 `SetSpeed`；界面显示目标与实际 Tick/s；TEST-010 |
| R6 | 跟随视口与手动拖拽冲突 | 附身时跟随；用户拖拽后暂停跟随并可一键恢复；松开附身恢复自由视角 |
| R7 | Stage 3 证据不可复现 | 不递增 `SIM_VERSION`；不修改 Stage 3 行为路径与窗口口径；只重跑确认 |

---

## 12. 请确认

1. §7 的 S4-Q1~Q7 结论是否接受（尤其 Q1=512、Q2=默认只提示、Q7=原因+输入+执行器标记）。
2. §7.1 的 S4-Q8~Q10：不递增 `SIM_VERSION`/`SCHEMA_VERSION`、只升快照 v5；
   附身走 `SetPossession` 命令；Stage 3 行为遗留只在证据中标注、不在本阶段修。
3. §9 的实施顺序与 §10 交付物清单。
4. §8 的 D1–D10 是否全部按“只记录、不修”处理。

确认后我再开始批次 1（内核观察层）的代码修改；不会提前改代码，也不会执行 `git commit`/`git push`。
