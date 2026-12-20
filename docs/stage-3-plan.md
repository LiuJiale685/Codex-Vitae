# Stage 3（P1 环境与行为）只读审查与实施方案

> 状态：**实施中**（本文件只是方案，未修改任何代码）
> 依据：`doc/00` §4 Stage 3、`doc/01` §4.2/§5.5/§5.7.7/§10.2/§10.3、`doc/03` §4.6/§6/§9/§12、`doc/04` §6.1–§6.4
> 口径提醒：文中数值除标注「冻结」外均为**原型默认**，不是校准后的现实常数。
>
> 已确认裁决：Q1 允许同步基线版本头；Q2 v3 快照迁移可读；Q3 季节长度取 96 模拟日/年；
> Q5 卵被捕食只留计数槽位（`not_implemented`）。Q4/Q6/Q7/Q8 按建议执行。
>
> 实施进度：**批次 1（地基）已完成**——版本常量升级（0.3.0-stage3 / schema 3）、
> 快照 v4 + 版本强校验 + v2/v3 迁移（ADR-0025）、事件去重索引与环形同步淘汰、
> panic 回滚到批次起点、命令/查询队列 `try_send`（新增 `queue_full`）、
> 身份哈希补齐、stage1/stage2 基线版本头同步；`cargo test --workspace` 全量通过。
>
> **批次 2（动态环境）已完成**——`env/dynamic.rs`（昼夜/季节纯函数）、
> `weather/`（16×16 区域、8 种天气、双线性+时间插值、Environment 子流）、
> `water/`（水汽/土壤/地表/生物体水 + 8 类通量 + `LEDGER-005`）、
> `EnvironmentField` 动态层（温度/光照/水分/空气湿度/土壤/地表水）、
> Tick `Environment` 子阶段 E1–E5、生产者/消费者读取动态环境、
> 水账本残差进 `passes` 与报告、桥接 `humidity` 真实化（未启用时显式 not_implemented）、
> ADR-0026/0027/0028、集成测试 `crates/cv-world/tests/stage3_environment.rs`；
> `cargo test --workspace` 全量通过。
> 下一批次：效用行为（评分/锁定/9 类失败/冷却 + TEST-012）。

---

## 0. 现状审查结论（文件与行号）

| 子系统 | 现状 | 关键位置 | Stage 3 要动的地方 |
|---|---|---|---|
| Tick 相位 | 五相位冻结：`TickBegin → Environment → Life → Ecology → TickEnd` | [scheduler.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/scheduler.rs#L17-L50)、[world.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/world.rs#L882-L933) | 不新增/不重排枚举变体，在 `Environment`/`Life`/`TickEnd` 内部增加**固定子阶段** |
| 环境场 | 温度/光照/水分是**构建时静态派生**，永不更新；无空气湿度 | [env/mod.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/env/mod.rs#L217-L315)、访问器 L342-L352 | 新增动态层（昼夜/季节/天气乘子 + 逐格空气湿度 + 土壤储水），静态层公式保持不变（ADR-0012） |
| 水量 | 只有 `Organism.water_store` 字段，**没有水账本**；`body_mass = C+N+P` 不含水 | [life/mod.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/life/mod.rs#L383-L414)、L465-L474 | 新增独立水量账本 `LEDGER-005`，水体/土壤/生物体水全部入账 |
| 行为 | 无行为模块；移动/摄食/固碳直接写在 producer/consumer/decomposer 三个过程里 | `life/producer.rs`、`life/consumer.rs`、`life/decomposer.rs`；入口 [world.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/world.rs#L970-L1097) | 新增 `behavior` 模块：效用评分 + 目标锁定 + 冷却；三过程降级为「意图执行器」 |
| 繁殖 | 六阶段漏斗只有 5 个计数槽位；`conceived`/`matured_and_reproduced` 恒 0；无窗口、无样本量；`FailureReason` 7 种 | [reproduction/mod.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/reproduction/mod.rs#L47-L91)、L163-L181、L363-L597 | 六阶段窗口化、失败原因补全、第 5 阶段按发育模式分账；新增卵/妊娠状态 |
| 发育模式 | Genome 无 `development_mode`；所有原型 `sexual_reproduction=false` | [genome.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-core/src/genome.rs#L135-L160)、[prototypes.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-core/src/prototypes.rs#L126-L230) | Genome v0 增一个枚举开关（仅 1 个字段，不扩性状）；原型/配置显式开启有性路径 |
| 事件 | `EventKind` 仅 4 种；去重索引 `seen_keys` 只增不减 | [event/mod.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/event/mod.rs#L33-L63)、L160-L175、L198-L237 | 扩展事件类型与播报幂等键；去重索引与环形缓冲同步淘汰 |
| 天气/灾害 | 无 | — | 新增 `weather` / `disaster` 模块，区域级（16×16 派生分区） |
| 快照 | 容器 v3、`SCHEMA_VERSION=2`、`SIM_VERSION=0.2.0-stage1`；`snapshot_from_bytes` 只比对 header 与 payload 内部 schema，**不与编译期常量比较** | [snapshot.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/snapshot.rs#L34-L46)、L122-L240、[version.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-core/src/version.rs#L9-L19) | 升 v4 + 版本强校验 + 旧档迁移策略 |
| 配置 | `Stage1Baseline` / `Stage2Baseline`，未知键拒绝、版本只复述常量 | [lib.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-config/src/lib.rs#L74-L128)、[stage2.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-config/src/stage2.rs#L224-L341) | 新增 `stage3.rs` 与 `stage3_baseline.json`（复用同一解析器，不写第二套） |
| 桥接/UI | `humidity` 显式 `not_implemented`；无天气/漏斗/播报/等高线 | [layers.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-bridge/src/layers.rs#L202-L240)、[status.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-bridge/src/status.rs#L78-L131)、[main.ts](file:///d:/workspaces/trae/Codex-Vitae/app/src/main.ts) | humidity 接入真实数据；新增只读 DTO 与面板 |

**两个额外发现（方案已纳入，不需要你额外裁决）**：

1. `crates/cv-runtime/src/lib.rs` 第 1 行**已带 UTF-8 BOM**（`﻿//!`）。本轮会编辑该文件，编辑前先按字节剥离前 3 字节，保持 LF 与其余内容不变，否则会触发 `unknown start of token: \u{feff}`。
2. 原型默认**全部无性**，如果不显式开启有性路径，R1 漏斗与发育模式在本阶段根本跑不出样本。`stage3_baseline.json` 的 `dev_mode` 段必须显式指定哪些原型走有性。

---

## 1. 范围清单

### 1.1 本阶段交付（与 doc/00 §Stage 3 一一对应）

| # | 交付 | 内核模块 | 配置段 |
|---|---|---|---|
| 1 | 昼夜/季节连续推进，光照、温度、空气湿度、土壤水分动态响应 | `env/dynamic.rs`（扩展 `env`） | `diel`、`season` |
| 2 | 效用行为：评分选目标、锁定、失败冷却、重试；9 类失败原因 | `behavior/` | `behavior` |
| 3 | R1 六阶段漏斗窗口统计 | `reproduction/funnel.rs` | `reproduction_r1` |
| 4 | 繁殖发育模式（卵生/胎生）与第 5 阶段分模式统计 | `reproduction/development.rs` | `dev_mode` |
| 5 | 区域天气（8 种）时空连续 | `weather/` | `weather` |
| 6 | 水量账本（降水/径流/入渗/土壤储水/河湖/蒸发/蒸腾/边界） | `water/` | `water` |
| 7 | 灾害五阶段（洪水/热浪/寒潮/野火）局部影响 | `disaster/` | `disaster` |
| 8 | 性状对比 + 世界播报（幂等） | `event/broadcast.rs`、`cv-bridge` | `broadcast` |
| 9 | 地形等高线派生显示 | `cv-bridge/src/contour.rs` + 前端 | `contour` |

### 1.2 明确不做（写进 `docs/stage-3-open-issues.md`）

只读附身/决策证据（Stage 4）、社会生态/配对/迁徙/纪元（Stage 5）、R2/R3、地貌侵蚀/湿地演替、离线补算、Egg 被捕食的完整交互（见待裁决 Q5）、族谱分页性能重构（见 §9）。

---

## 2. 总体架构与 Tick 接入（确定性优先）

### 2.1 相位与子阶段（不重排既有顺序）

`TickPhase::ALL` 保持 5 项不变（[scheduler.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/scheduler.rs#L32-L50) 的顺序断言不改），在 `World::tick_once` 内部按固定子阶段顺序执行：

```
TickBegin : tick += 1（唯一时间基准）
Environment:
  E1 天体校准：diel/season（纯函数 of tick + 参数，无状态、无 RNG）
  E2 天气推进：每 weather.update_interval_ticks 更新区域目标，其余 Tick 做时间插值
  E3 灾害状态机推进：每 disaster.eval_interval_ticks 评估一次
  E4 水量结算：降水→土壤/地表→径流→蒸发/蒸腾（每 tick 低频分摊，见 §2.4）
  E5 派生空气湿度逐格写回
Life:
  L1 年龄推进（不变）
  L2 安全网（不变）
  L3 行为意图：按 id 交错（stagger）选出意图与目标
  L4 生产者→消费者→分解者执行意图（原三过程，改为读意图）
  L5 繁殖（R1 漏斗 + 卵/妊娠推进）
  L6 死亡（不变）
Ecology:
  X1 元素账（不变）+ 水量账（新增）+ 负池检查
TickEnd:
  T1 漏斗窗口落账（到窗口末才提交）
  T2 灾害阶段事件 / 播报派生（幂等）
  T3 滚动指纹（不变）
```

- **不新增 RNG 子流**：天气用 `Environment`，灾害用 `Disaster`，实验干预用 `Experiment`（目前未使用）。禁止墙钟进入模拟。
- **diel/season 是 tick 的纯函数**，因此「存档恢复不跳时」天然成立；有状态的只有天气/灾害/水账本，全部进快照。

### 2.2 昼夜与季节公式（原型默认，`diel`/`season` 段）

```
day_ticks      = CAL-001 = 1440（取自 WorldConfig.time_profile，不从配置段重复定义）
t_of_day       = tick % day_ticks
solar_angle    = 2π × t_of_day / day_ticks
solar_raw      = max(0, sin(solar_angle − π/2) 的等价式) // 约定 t=0 为午夜
light_mult     = diel.min_light + (1 − diel.min_light) × solar_raw^diel.curve_exponent
temp_offset    = diel.amplitude × (solar_raw − diel.mean)   // 温度滞后于光照
day_of_year    = (tick / day_ticks) % season.days_per_year
season_phase   = 2π × day_of_year / season.days_per_year
season_light   = 1 + season.light_amplitude × sin(season_phase)
season_temp    = season.temperature_amplitude × sin(season_phase − season.phase_lag)
```

- `CAL-002`（每年天数）未校准：`season.days_per_year` 取**原型默认 96**（每季 24 模拟日），UI/报告标注「原型默认，待校准」，不得写成已验证。
- 所有乘子只作用于**读取路径**（生产者固碳、维持代谢、水分收支），静态派生数组不原地改写，避免「恢复后环境场漂移」。

### 2.3 天气场（`weather`）

- 派生 **16×16 区域网格**（每区域 8×8 格，`weather.region_cells = 8`），区域不是新实体，不参与族谱/身份。
- 状态：`WeatherKind { Clear, Cloudy, Rain, Snow, Wind, Fog, Thunderstorm, Drought }`；每区域保存 `current`、`target`、`transition_start_tick`、`intensity`。
- 每 `update_interval_ticks`（默认 60）用 `Environment` 子流抽样：先按季节温度决定雨/雪，再按邻接区域做一次「平滑平流」（权重固定、按区域索引升序），保证不会每格独立随机。
- 逐格值由**双线性插值区域中心 + 时间插值**得到；单元测试断言：相邻格差 ≤ 上限、相邻 Tick 差 ≤ 上限（时空连续）。
- 影响（全部可解释、可审计）：
  - 光照乘子（云/雨/雷暴降低，雾降低）；
  - 温度偏移（晴 +，雨 −，雪 −）；
  - 空气湿度目标（雨/雾 +）；
  - 降水通量（进入水量账本）；
  - 蒸发/蒸腾系数（风 +，雾 −）；
  - 移动能耗乘子（风 +，雷暴 +）——行为执行器读取。

### 2.4 水量账本（`water`，与 E/C/N/P 分账）

**水库（全部进 `current` 合计）**

| 水库 | 存储 | 单位 |
|---|---|---|
| 大气水汽 | 每区域 1 个标量（16×16） | WU（水量单位） |
| 土壤储水 | 逐格 `Vec<f64>` | WU |
| 地表水（河/湖/海） | 逐格 `Vec<f64>` | WU |
| 生物体水 | `Organism.water_store` 合计 | WU |
| 卵/胚胎水 | 卵批与妊娠记录内 | WU |

**通量（全部显式登记，内部迁移不改 `current` 合计，只改分布）**

降水（水汽→土壤/地表）、入渗（地表→土壤）、径流（地表→沿 `flow_dir` 下游→海洋/边界）、蒸发（土壤/地表→水汽）、蒸腾（土壤→生物体水→水汽）、饮用（土壤/地表→生物体水）、边界交换（`water.boundary_exchange_per_tick`，默认 0，开启时登记外部输入/迁出）。

**口径**

- 水与干物质 M 严格分离：`body_mass` 仍为 `C+N+P`，`water_store` 不进入 `body_mass`（沿用现有定义）。
- 新残差 `LEDGER-005` 复用 `AccountBalance::settle` 同一公式（[ledger/mod.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/ledger/mod.rs#L93-L121)），阈值同 `ledger.relative_residual_threshold`。
- 蒸发不登记进能量账（水不是能量），报告中标注「水-能量耦合未建模」，避免假守恒。

### 2.5 效用行为（`behavior`）

**共存策略**：保留现有三个生态过程作为「执行器」，新增一个**只决策不结算**的规划层：

- `BehaviorState`（挂在 `Organism` 上，进快照）：
  ```
  intent: Intent { Forage, Feed, Drink, Rest, SeekMate, Flee, Idle }
  target: TargetRef { Cell(u32), Entity(OrganismId), None }
  locked_until_tick, decision_tick,
  last_failure: Option<BehaviorFailure>,
  cooldown_until_tick,
  consecutive_failures: u16
  ```
- 候选打分：`score = w_need×需求权重 + w_gain×预期收益 − w_distance×距离成本 − w_risk×风险 − w_env×环境不适`（权重全部来自 `behavior` 段）。
- **不每 Tick 无意义切换的判据**（PRD §10.2）：
  1. 决策间隔 `decision_interval_ticks`（默认 15）内不重新评分，除非目标失效；
  2. 新候选必须超过当前目标 `hysteresis_margin`（默认 0.15）才切换；
  3. 目标失效（资源被取空/目标死亡/超感知）允许立即切换，但切换计入统计；
  4. 紧急覆盖（负面事件/灾害）只允许单向抢占，不来回抖。
- 失败 9 类：`NoTarget`、`OutOfPerception`、`Unreachable`、`ResourceInsufficient`、`CapabilityInsufficient`、`EnvironmentUnsuitable`、`EnergyInsufficient`、`ArbitrationFailed`、`Cooldown`。冷却：指数退避 `min(base × 2^consecutive, max)`。
- 统计：窗口计数器（`BehaviorWindow`，含 `window_start/end_tick`、功能群、9 类计数、目标切换次数、样本量）+ 抽样明细（仅附身对象预留接口，Stage 4 使用），**普通失败不写事件**。
- 替换/共存边界：`intent` 只决定「去哪、做什么」；摄食量、固碳量、呼吸与账本仍在原过程里，保证 Stage 1/2 的守恒测试不被行为层污染。

### 2.6 R1 漏斗与发育模式

**漏斗窗口（`reproduction/funnel.rs`）**

```
FunnelWindow {
  window_start_tick, window_end_tick, sample_size,
  contact, eligible, accepted, fertilized, viable_offspring, reproductive_offspring,
  failures: BTreeMap<FunnelFailure, u64>,
  oviparity: { laid, hatched, hatch_fail: {temp, moisture, unfertilized, lost} },
  viviparity: { pregnancies, delivered, gestation_fail: {energy, health, disaster} },
  external_seed: { count },   // 生产者孢子/种子口径，不与动物模式合并
  coverage: Complete | InsufficientSample | Partial
}
```

- 窗口长度 `reproduction_r1.window_ticks`（默认 1440 = 1 模拟日）；窗口结束提交到 `last_completed_window`，进行中的窗口可查询但标 `in_progress`。
- `sample_size < min_sample_size`（默认 30）时 `coverage = insufficient_sample`，前端/报告**显示 `insufficient_sample` 而不是 0**（PRD §6.2 / doc/03 §4.1）。
- 第 6 阶段：用「出生 Tick 队列 + 成熟计数」的环形结构统计（`cohort_ring` 1024 项，超出即丢弃最旧并标 `coverage=partial`），不做全历史扫描。
- 失败原因扩为：`Immature`、`InCooldown`、`PoorHealth`、`InsufficientEnergy`、`ParentWouldDie`、`NoMate`、`CapacityReached`、`MateIncompatible`、`OutOfPerception`、`EggUnviable`、`GestationTerminated`（后 4 项为本阶段新增；保留旧键以兼容报告字段）。

**发育模式数据模型**

- Genome：`GenomeModules.development_mode: DevelopmentMode { Oviparity, Viviparity }`（唯一新增字段）。
  - 生产者：不启用动物发育语义，漏斗归入 `external_seed`，UI 明示「生产者按孢子/种子口径，不参与卵生/胎生统计」（doc/03 §4.6-3）。
  - 有性重组：`development_mode` 从双亲等概率继承；`dev_mode.mode_switch_probability`（DEV-011）在突变阶段触发切换。
- 卵：
  ```
  EggClutch { clutch_id, cell, tick_laid, hatch_due_tick,
              genome, parent_a, parent_b,
              count, mass_c/n/p, energy, water, viability_state }
  ```
  存放在世界级 `EggPools`（按 `clutch_id` 升序），**质量/能量/水量都进入 `total_elements/total_energy/water current`**，否则账本必破。
  - 产卵：亲代按 `DEV-001/002/006` 计算窝卵数与单卵投入，从亲代 `element_*`、`energy_reserve`、`water_store` 划转到卵（内部转移）。
  - 孵化：达到 `DEV-003` 且温度/水分条件满足（`DEV-004/005`）→ 创建 `organism_id` + `BirthRecord` + `ParentChildEdge`（沿用 [archive](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/archive/mod.rs) 事务），卵内物质转入幼体。
  - 失败：`temperature_unsuitable` / `moisture_low` / `unfertilized` / `lost` → 卵内 C/N/P 与能量进入同格碎屑（能量密度差记耗散），水回到土壤库。
- 妊娠：
  ```
  Pregnancy { mother_id, father_id, conceived_tick, due_tick,
              offspring_count, mass_c/n/p, energy, water }
  ```
  - 受孕时从母体划转投入；孕期每 Tick 额外维持代谢 `DEV-009`（1.3×）从母体储备支出并记能量耗散。
  - 分娩：按 `DEV-008/010` 生成 1–N 个后代（出生质量口径不同于同龄卵生，**禁止合并成单一存活率**）。
  - 妊娠终止：母体能量不足/健康恶化/灾害 → 记录 `gestation_fail`，胚胎物质进入碎屑，水回土壤库。
- **关键事件**：每个卵批孵化（成功/失败汇总）、每次分娩、每次妊娠终止写一条 `EventRecord`（`Development` 类型 + 子类型 Fact），产卵本身按卵批记录一次；不为每颗卵/每 Tick 写事件。

### 2.7 灾害（`disaster`）

- 状态链：`Idle → Precursor → Active → Receding → Recovering → Idle`；每个灾害实例绑定 `region`、`kind`（Flood/Heatwave/Coldwave/Wildfire）、`intensity`、`affected_cells`。
- 触发：每 `eval_interval_ticks`（默认 120）用 `Disaster` 子流 + 环境前置条件（连续高温/强降水/干旱/大风）评估，**局部**只作用于一个或相邻区域。
- 影响：温度/水分/光照偏移、失水与代谢乘子、野火按可燃碎屑量燃烧（碎屑 C 转大气 CO₂、能量记耗散）、洪水冲刷地表水与土壤水（水量内部迁移）。
- 每次阶段切换写 `EventKind::DisasterPhase` 事件（含 `phase`/`kind`/`region` 事实），由播报层按 `(event_id, phase)` 幂等派生。

### 2.8 播报（`event/broadcast.rs`）

- 新增 `BroadcastItem { broadcast_id, event_id, phase, kind, tick, region/cell, severity, observed_ref, associated_ref, hypotheses_ref, entity_refs }`。
- 幂等键 `(event_id, phase)`；`BroadcastLog` 与 `EventLog` 共用淘汰边界（事件被环形淘汰 → 对应播报键一并移除）。
- 覆盖：灾害发生/升级/结束、Taxon 确认灭绝/重大分类变化（本阶段只留接口，Taxon 属 Stage 5B → `unsupported` 显式标注）、满足证据条件的家族灭绝、可配置的重大种群崩溃/区域恢复。
- **证据不足不得误报灭绝**：直接复用 `Archive` 的家族状态四态判定；只有 `confirmed_extinct` 才播报，`no_known_alive_descendants`/`unknown` 不播报（PED-TEST-009）。
- 文案模板固定为「观测事实 / 关联因素 / 待验证假设」三段，不生成因果句。

### 2.9 等高线（`cv-bridge/src/contour.rs` + 前端）

- 输入：`Geography.elevation`（静态，只读）；输出 `ContourGrid { bands: Vec<u16>, segments: Vec<ContourSegment>, levels: Vec<f64>, major_multiple }`。
- 派生：`band(cell) = floor((elevation − elev_min) / CONT-001)`；线段用 Marching Squares 在**格边线性插值**，端点严格落在等高线上。
- 缓存键 `(generation_hash, interval, major_multiple)`，只在前端请求时计算；**不写世界状态、不进哈希、不参与决策**（PRD §6.1 / CONT-003 限制最低观察级别）。
- 验证：合成高程场断言「端点高程 == 等高线值」「band 与地格高程一致」「切换观察级别结果一致且世界哈希不变」。

---

## 3. 数据模型与字段变更汇总

| 结构 | 新增/变更 | 持久化 |
|---|---|---|
| `GenomeModules` | `development_mode: DevelopmentMode` | 快照 v4 的 `write_genome` 段 |
| `Organism` | `behavior: BehaviorState` | Stage3 状态段 |
| `Organism`（可选） | 妊娠以世界级 `Pregnancy` 引用，不在 Organism 内复制质量 | Stage3 状态段 |
| `EnvironmentField` | 追加 `air_humidity: Vec<f64>`（逐格，动态） | Stage3 状态段（作为动态层整体序列化） |
| 新 `DynamicEnvironment` | diel/season 缓存（可重建）、逐格温度/光照偏移、天气场引用 | 仅存有状态部分（天气、偏移、湿度）；diel/season 由 tick 重算 |
| 新 `WaterState` | 水汽、土壤储水、地表水、`WaterLedger`、边界通量 | Stage3 状态段 |
| 新 `EggPools` / `Pregnancies` | 见 §2.6 | Stage3 状态段 |
| 新 `DisasterState` | 活跃灾害实例 + 阶段计时 | Stage3 状态段 |
| 新 `FunnelWindow` / `BehaviorWindow` | 当前窗口 + 最近完成窗口 | Stage3 状态段 |
| 新 `BroadcastLog` | 播报条目 + 幂等索引 | Stage3 状态段（索引可重建） |
| `EventKind` | + `DisasterPhase`、`Development`、`PopulationCrash`、`RegionRecovery`、`FamilyExtinction` | 事件日志（有界） |

---

## 4. schema / 快照升版与迁移

1. **版本常量**（[version.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-core/src/version.rs)）：
   - `SIM_VERSION = "0.3.0-stage3"`
   - `SCHEMA_VERSION = 3`
   - `SNAPSHOT_FORMAT_VERSION = 4`，`SNAPSHOT_MIN_READABLE_VERSION` 保持 2（v2 仍可读；v3 走迁移）。
2. **强校验**（新增，修复既有缺陷 #3）：`snapshot_from_bytes` 在 checksum 之后增加：
   - header `schema_version` 与 `SCHEMA_VERSION` 不一致 → 若存在注册的迁移（v2→v4 / v3→v4）则迁移，否则**拒绝并给出明确原因**；
   - header `sim_version` 与 `SIM_VERSION` 不一致 → 拒绝（不做静默加载）；
   - header 与 payload 内部 `config.schema_version` 交叉校验（现有 L164 保留）。
3. **迁移 v3→v4**（ADR 里写清）：
   - 所有 Genome 补 `development_mode = Oviparity`（生产者按外部口径，不参与统计）；
   - 环境场补 `air_humidity`：由静态水分表派生初值（不制造水账本残差）；
   - 水量库初值 = 由当前静态水分派生的土壤/地表水，`WaterLedger.initial = current`，残差从 0 开始；
   - 漏斗/行为/灾害/播报状态初始化为空窗口/Idle，并标记 `migrated_from_v3`；
   - 迁移只补缺失字段，**不重编号 ID、不改写亲子边/事件**（PED-TEST-012 口径）。
4. **基线文件版本字段**：需要同步把 `config/stage1_baseline.json`、`config/stage2_baseline.json` 顶部的 `sim_version` / `schema_version` 更新为新常量（参数值一律不动），否则现有 `Stage2Baseline::from_json` 与跨文件一致性测试会因版本校验失败而崩。**这是待你确认的决策 Q1**；若不同意，则改为给历史基线加「只读历史档」标记，并在 `cv-config` 增加显式历史解析入口（改动更大）。
5. ADR：新增 `ADR-0025`~`ADR-0030`（昼夜季节与动态环境、天气、水量账本、效用行为与失败冷却、R1 漏斗与发育模式、灾害阶段与播报幂等、快照 v4），并在 `docs/adr` 索引登记。

---

## 5. 配置（`config/stage3_baseline.json` + `crates/cv-config/src/stage3.rs`）

- 前 13 段（`world`…`runtime`）与 stage2 **逐字段相同**，只追加新段：
  `diel`、`season`、`weather`、`water`、`behavior`、`reproduction_r1`、`dev_mode`、`contour`、`disaster`、`broadcast`。
- 解析复用 `Stage1Baseline::from_json_with_extra` + `reject_unknown_nested`（[lib.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-config/src/lib.rs#L74-L128)），不写第二套解析器；`Stage3Baseline::default()` 与 `stage3_baseline.json` 用测试断言逐项相等（沿用 `stage2_defaults_match_repository_baseline` 模式）。
- 新增参数（数值出处）：

| 参数 | 值 | 出处 |
|---|---|---|
| `diel.amplitude` / `min_light` / `curve_exponent` | 0.35 / 0.05 / 1.5 | 原型默认 |
| `season.days_per_year` | 96 | 原型默认（CAL-002 待校准） |
| `season.light_amplitude` / `temperature_amplitude` / `phase_lag` | 0.25 / 0.3 / 0.2π | 原型默认 |
| `weather.update_interval_ticks` / `region_cells` | 60 / 8 | 原型默认 |
| `water.initial_soil_fraction` / `evaporation_rate` / `boundary_exchange_per_tick` | 0.5 / 0.001 / 0.0 | 原型默认 |
| `behavior.decision_interval_ticks` / `hysteresis_margin` / `cooldown_base_ticks` / `cooldown_max_ticks` | 15 / 0.15 / 60 / 1920 | 原型默认（TEST-012 校准） |
| `reproduction_r1.window_ticks` / `min_sample_size` | 1440 / 30 | 原型默认 |
| `dev_mode.*` | DEV-001~011 原值：3 / 0.5 / 4320 / 0.25 / 0.15 / 0.15 / 2880 / 2 / 1.3 / 1.5 / 1e-5 | 手册 §6.3 |
| `contour.interval` / `major_multiple` / `min_zoom` | 0.05 / 5 / region | 手册 §6.4 |
| `disaster.eval_interval_ticks` / `min_duration` / 各类阈值 | 120 / 720 / 原型默认 | 原型默认 |
| `broadcast.max_items` / `population_crash_drop_ratio` / `recovery_ratio` | 512 / 0.5 / 0.25 | 原型默认 |

---

## 6. 性能与队列预算

| 项 | 预算 | 保障方式 |
|---|---|---|
| 单 Tick 新增开销（5,000 个体） | p95 增量 ≤ 2 ms；总 p95 仍 ≤ 16.7 ms（PERF-001） | 行为按 id 交错（每 Tick 只让 1/15 个体决策）；天气/灾害低频；水量按 tick 分摊 |
| 水量结算 | O(格数) ≈ 16k 次算术/20 Tick，均摊 < 0.2 ms | 不做逐格全对、不做迭代求解 |
| 漏斗 | O(个体数) 已有；窗口提交 O(1) | 计数值累加，不做历史扫描 |
| 第 6 阶段 | 环形队列 1024，O(1) 摊还 | 超出标 `partial` |
| 卵/妊娠 | 活跃卵批上限 `dev_mode.max_active_clutches`（默认 20,000），超出拒绝产卵并计 `EggUnviable`/`lost`，不静默丢质量 | 有界 + 事件告警 |
| 播报/事件 | ≤ 4096 条环形；去重索引同界 | `seen_keys` 与 `records` 同步淘汰（修复缺陷 #2） |
| 等高线 | 按需 1 次 O(16k)，缓存命中 0 | 前端仅区域及以上请求 |
| 快照 | 体积增量 ≤ 2 MB；保存 p50 实测写入报告 | 新增数组均为逐格 f64；不新增全历史数组 |
| 命令队列 | `try_send` 满时返回 `queue_full`（修复缺陷：阻塞 `send`） | [runtime/lib.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-runtime/src/lib.rs#L249-L274) |

---

## 7. 桥接与 UI 变更

- `cv-bridge`：
  - `layers.rs`：`Humidity` 改为真实数据源（`dynamic.air_humidity_at`），删除 `not_implemented` 分支与对应测试断言；`SoilMoisture` 改读水账本土壤储水；`Terrain` 增加等高线字段（独立 query，不塞进图层编码）。
  - 新 DTO：`WeatherSummary`（区域天气、强度、剩余时长）、`FunnelWindowDto`（六阶段 + 分模式 + 失败原因 + `coverage`）、`TraitComparison`（基因型/表现型分列 + `genome_version` 一致性校验）、`BroadcastItemDto`、`ContourGridDto`。
  - `status.rs`：`EnvCellInfo` 增加 `air_humidity`、`soil_water`、`weather`、`contour_band`；`humidity_status` 改为真实状态。
- `cv-app`：新增只读 query（`weather`、`funnel`、`broadcast`、`contour`、`trait_compare`）；`launch_info` 下发全部新段参数（禁止前端硬编码）。
- 前端：天气条、漏斗面板（含 `insufficient_sample` 文案）、播报列表（可点事件定位格/个体）、个体档案增加发育模式/妊娠/行为失败原因（标注来源为引擎记录）、等高线叠加 + 图例；未实现项继续显式 `not_implemented`。
- 性状对比：同字段必须同单位/同口径/同 Genome schema 版本，跨版本显示「不可直接比较」。

---

## 8. 既有缺陷处理顺序（先修地基，再叠功能）

| 顺序 | 缺陷 | 处理 | 阻塞关系 |
|---|---|---|---|
| 1 | 快照无版本校验 | 升 v4 + 强校验 + v3 迁移 | 必须先于任何 schema 字段落地 |
| 2 | 事件 `seen_keys` 无界 | 修改 `EventLog::push`，环形淘汰时同步移除键；新增 `max_dedup_entries` 上限 | 必须先于天气/灾害事件 |
| 3 | Tick panic 保留半结算 | 引擎在每批 Tick 前保留 `World` 备份（`Clone`），panic 时恢复备份并置 fatal；fatal 下拒绝保存/自动快照与 `StepOnce` | 必须先于行为/灾害复杂度提升 |
| 4 | 命令队列阻塞 `send` | 改 `try_send`，满则返回 `queue_full` | 与 UI 新查询一起改 |
| 5 | `IdentityRegistry::state_hash` 漏字段 | 补 `number_separator`、`max_name_len` | 顺手修，不阻塞 |
| 6 | 族谱分页先遍历全部可达节点（PED-P0-11） | **本阶段不重构**，写入 `docs/stage-3-open-issues.md` 并保留实测数据 | 不阻塞（Stage 3 未新增族谱负载） |

> 缺陷 #3 的备份成本：按批（≤600 Tick）克隆一次 World，不是每 Tick。实测写入证据报告（克隆耗时 p50/p95），并说明「回滚到批次起点，批次起点本身是完整提交 Tick」，与 PRD §7.2 一致。

---

## 9. 验收项 → 测试映射

| PRD / 手册验收项 | 测试 | 证据 |
|---|---|---|
| 昼夜季节连续；光照/温湿/土壤水方向正确 | `TEST-ENV-01`（单元：午夜/正午、季节相位、单调性） | `stage3_evidence` JSON：light/temp/humidity 24h 曲线 |
| 存档恢复不跳时 | `TEST-ENV-02`（运行 N → 快照 → 恢复 → 再 N，逐 Tick 哈希+环境值一致） | JSON 对比 |
| 行为不每 Tick 切换；失败可归类带冷却 | `TEST-BEHAV-01`（同质世界目标切换计数）、`TEST-012`（三类扰动下的 9 类失败分布） | JSON：切换次数、9 类计数、冷却命中数 |
| 漏斗窗口计数/成功率/失败原因/样本量 | `TEST-R1-01`（窗口边界、不足样本 → `insufficient_sample`） | JSON：窗口六阶段 + `coverage` |
| 普通失败不产生海量事件 | `TEST-R1-02`（失败 10k 次，事件数增量 ≤ 卵批/关键事件数） | JSON |
| 发育模式可配置可遗传；分模式第 5 阶段；投入入账 | `TEST-008-E1/E2`（卵生 vs 胎生对照各 10k–50k Tick）、`TEST-DEV-01`（继承/切换）、`TEST-DEV-02`（C/N/P/E/W 审计） | JSON + 报告对照表 |
| 天气时空连续、可解释影响 | `TEST-WEATHER-01`（相邻格/相邻 Tick 差上限、影响方向） | JSON |
| 水量收支可追溯 | `TEST-WATER-01`（残差 ≤1e-6；8 类通量分项） | JSON `water_ledger` |
| 灾害五阶段、局部 | `TEST-DISASTER-01`（阶段序列、影响格集合 ⊆ 区域、无灾害区域无影响） | JSON |
| 播报幂等、不误报灭绝 | `TEST-BCAST-01`（重复派生零新增；PED-TEST-009 四态）、`PED-TEST-011` | JSON |
| 等高线正确派生、可配置、无副作用 | `TEST-CONTOUR-01`（端点高程==等高线；band 一致；世界哈希前后不变） | JSON |
| §10.3 演化可见性 | `TEST-EVOL-01`（资源/温度差异 → 死亡率/繁殖量/性状分布可统计差异） | JSON + 报告 |
| 时间倍率不改变语义 | `TEST-010`（同 Tick 区间不同墙钟速度） | JSON |
| 100,000 Tick 长跑 | `TEST-001`（无崩溃、账本、内存趋势） | release 证据 |
| 同种子复现 | `TEST-002`（世界哈希/事件序列/漏斗窗口一致） | JSON |

测试分层：单元（模块内）→ 集成（`cv-world/tests/stage3_*`）→ release 证据（`crates/cv-runtime/tests/stage3_evidence.rs`，`#[ignore]` 写盘，模式同 [stage2_evidence.rs](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-runtime/tests/stage2_evidence.rs)）。

---

## 10. 风险与待裁决问题

### 10.1 风险

| ID | 风险 | 缓解 |
|---|---|---|
| R1 | 行为层重构改变 Stage 1/2 的既有确定性基线，旧证据数值不再复现 | 先冻结旧报告为历史证据；新基线重新采集并在 README 说明差异原因 |
| R2 | 开启有性繁殖后生态平衡变化（甚至灭绝） | 先用 `TEST-008` 双对照组校准；参数全部可配；不伪造稳定 |
| R3 | 水账本闭合难度（蒸发/径流/生物体水） | 复用 `AccountBalance`；每步「可支付上限」；单元测试逐通量断言 |
| R4 | 快照 JSON 体积随逐格数组增大 | 预算 ≤ +2 MB；实测写入报告；必要时后续 ADR 改二进制段（不在本阶段） |
| R5 | `Genome v0` 新增字段与「不新增大量字段」冲突 | 只加 1 个枚举开关，ADR 明确边界，社会性状仍走独立 schema |
| R6 | CAL-002 未校准导致季节长度是伪精确 | 标注「原型默认」，UI/报告不得写成已验证 |
| R7 | `cv-runtime/src/lib.rs` 已有 BOM | 编辑前剥离前 3 字节，保持 LF |
| R8 | 灾害/天气事件放大事件量 | 事件有界 + 播报按阶段 + 窗口计数；长跑证据验证 |

### 10.2 待你裁决（请逐条给结论）

| ID | 问题 | 我的建议 |
|---|---|---|
| Q1 | 是否允许把 `stage1_baseline.json` / `stage2_baseline.json` 的 `sim_version`/`schema_version` 头同步为新常量（参数不动）？ | 允许；否则历史基线会导致现有解析测试和 GUI `--config stage2` 直接报「已过期」 |
| Q2 | v3 快照是「迁移可读」还是「显式拒绝」？ | 迁移可读（按 §4.3 补默认字段），并在报告标注 `migrated_from_v3` |
| Q3 | `CAL-002` 季节长度取 96 模拟日/年是否可接受？ | 作为原型默认，写清待校准 |
| Q4 | 生产者是否完全排除在卵生/胎生统计之外？ | 是；单列 `external_seed` 口径 |
| Q5 | 卵被捕食（`hatch_fail.lost`）是否本阶段实现？ | 先保留计数槽位并恒为 0（标注 `not_implemented`），避免引入未评审的交互仲裁 |
| Q6 | 灾害首批是否只做洪水/热浪/寒潮/野火四种？ | 是（与 PRD §4.2-6 一致） |
| Q7 | 行为是否允许改变现有 `consumer` 的摄食目标选择（可能改变 Stage 1 结果）？ | 允许，但必须先跑 `TEST-001/002` 对比，并在报告中说明基线变化 |
| Q8 | 家族灭绝播报阈值/证据条件是否沿用 `Archive` 现有四态，不新增阈值？ | 是；只播 `confirmed_extinct` |

---

## 11. 实施顺序（确认后按此执行）

1. **地基批次**：版本常量与快照 v4、版本强校验与 v3 迁移、`seen_keys` 有界、panic 回滚、队列 `try_send`、identity 哈希补齐；同步基线版本头（Q1）。
2. **动态环境批次**：`diel`/`season` → 天气场 → 空气湿度 → 水量账本与 `LEDGER-005`；桥接 `humidity` 真实化。
3. **行为批次**：`behavior` 模块 + `Organism.behavior` + 三过程改执行器 + 9 类失败窗口；`TEST-012`。
4. **繁殖批次**：R1 窗口化 → `development_mode` + 卵/妊娠 + 第 5 阶段分模式 + 账本审计；`TEST-008` 扩展。
5. **灾害与播报批次**：灾害状态机 → `EventKind` 扩展 → 播报幂等/DTO/UI 面板。
6. **等高线批次**（可与 5 并行）：`contour.rs` + 前端叠加 + `TEST-CONTOUR-01`。
7. **配置与 UI 收口**：`stage3.rs` + `stage3_baseline.json/md` + 启动参数下发 + 前端面板。
8. **证据与报告**：`stage3_evidence.rs`、release 采集、`reports/stage-3/`、`docs/stage-3-open-issues.md`、ADR-0025~0030。

每批次完成即跑 `cargo test --workspace`；全部完成后按本机命令跑 release 证据与前端构建。

---

## 12. 交付物清单（确认后产出）

- `config/stage3_baseline.json`、`config/stage3_baseline.md`
- `crates/cv-config/src/stage3.rs`
- 内核：`cv-world/src/{env,weather,water,behavior,reproduction,disaster,event}` 扩展
- `cv-bridge/src/{layers,status,events,contour}.rs` + 新 DTO
- `cv-app` 命令与 `app/src/{main.ts,worldmap.ts}`
- `docs/adr/ADR-0025`~`ADR-0030`
- `crates/cv-runtime/tests/stage3_evidence.rs`
- `reports/stage-3/README.md` + `reports/stage-3/artifacts/`
- `docs/stage-3-open-issues.md`

---

**请确认 §10.2 的 Q1–Q8 与 §11 的实施顺序；确认后我再开始第 1 批次（地基）的代码修改。**
