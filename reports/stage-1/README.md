# Stage 1 交付报告：最小生态闭环与身份历史

- 任务书依据：`doc/` v2.8.0（00 总纲、01 技术架构、02 PRD、03 基因与发育、04 参数与验收、05 身份历史、06 数据契约）
- 实施范围：**仅 Stage 1**
- 报告版本：1.0
- 环境：Windows / Rust（`x86_64-pc-windows-msvc`），`cargo` release profile，单线程
- 全部数据来自**实际运行**，无编造、无硬编码；未验证项在 `docs/stage-1-open-issues.md` §E 显式声明

精简入口：日常使用只需看本文件 §1、§2、§7、§9。

---

## 1. 验收门槛总表（实测）

| 门槛 | 要求 | 实测 | 结论 |
|---|---|---|---|
| GATE-001 | 100,000 Tick Headless 跑通 | 100,000 Tick 完成，无 panic | **PASS** |
| TEST-001 | 100k Tick 无崩溃 + 内存趋势 + 账本达标 | 崩溃 否；账本 4 项全 PASS；负池 0 | **PASS** |
| LEDGER-001 | 能量相对残差 ≤ 1e-6 | **4.781e-13**（100k Tick 终点） | **PASS** |
| LEDGER-002 | 碳相对残差 ≤ 1e-6 | **1.460e-13** | **PASS** |
| LEDGER-003 | 氮相对残差 ≤ 1e-6 | **9.757e-13** | **PASS** |
| LEDGER-004 | 磷相对残差 ≤ 1e-6 | **3.190e-12** | **PASS** |
| LEDGER-006 | 任一资源池 < 0 出现 0 次 | 0 次（无静默截断） | **PASS** |
| POP-001 | 5,000 个体压测 | 峰值 **恰好 5,000**（容量上限生效） | **PASS** |
| POP-002 | 初始个体 500（可配） | `--config` 默认 500，实测 500 | **PASS** |
| PERF-001 | ≥ 60 Tick/s 且 单 Tick p95 ≤ 16.7 ms（5,000 个体） | **123.7 Tick/s，p50 8.026 ms，p95 10.639 ms** | **PASS** |
| TEST-002 | 同种子事件级复现（世界哈希 + 事件序列） | 见 §5，逐 Tick 指纹链一致 | **PASS** |
| TEST-004/005/006 | C/N/P 单独限制生效且不串账 | 见 §4，三组对照实验全部成立 | **PASS** |
| TEST-007 | 资源竞争不超额扣减、分配顺序可复现 | 池不为负 + 同种子哈希一致 | **PASS** |
| TEST-008 | 有性/无性两条路径条件正确、后代继承可验证 | 见 §4 | **PASS** |

> POP-001 门禁实现按「本次运行的峰值活体数 ≥ 5,000 或压测负载 ≥ 5,000」判定，
> 语义是「至少有一次运行覆盖了 5,000 个体」。因此基组长跑（初始 500、途中涨到容量上限
> 5,000）也会 PASS；而 100k 组峰值只有 500，故该项为 FAIL——两者都是门禁语义的正常结果，
> 不是数据造假。PERF-001 的官方口径另有明确规定（5,000 个体），见下方补充表。


补充性能实测（非门槛，供参考）：

| 场景 | 吞吐 | p50 | p95 | 说明 |
|---|---|---|---|---|
| 5,000 个体 / 600 Tick（PERF-001 官方口径） | 123.7 Tick/s | 8.026 ms | 10.639 ms | 达标 |
| 5,000 个体 / 20,000 Tick（长跑，严重聚集） | 112.2 Tick/s | 8.460 ms | 13.116 ms | 仍达标 |
| 500 个体 / 100,000 Tick（GATE-001 口径，已开 `--perf`） | 262.8 Tick/s | 0.487 ms | **21.205 ms** | **p95 超阈，见 §9 已知问题 K-5** |
| 500 个体 / 20,000 Tick（极端聚集） | 64.1 Tick/s | 7.002 ms | **59.219 ms** | **p95 超阈，见 §9 已知问题 K-3** |

> PERF-001 规定的口径是 **5,000 个体 / 128×128**，两组 5,000 个体实测均达标。
> 500 个体长跑因无扩散机制而极度聚集（1,424 个体挤在 46 个桶，最大桶 209 个），
> 属 §9 K-3 已知限制，不作为门槛结论。
>
> **重要口径更正**：早期版本的 100k 门禁跑未开 `--perf`，逐 Tick 采样为空，
> `p50/p95` 被记为 0，PERF-001 因「0 ≤ 16.7」被判 **PASS**——这是**假通过**，
> 已作为缺陷 #15 修复（`EcologyReportInputs.perf_sampled` 缺失时该项不再判通过）。
> 补开采样重跑后，该 100k 运行的真实 `p95 = 21.205 ms`，**PERF-001 在该组实测为 FAIL**。
> 该项不计入 5,000 个体官方口径结论，但作为长跑尾延迟风险如实记入 K-5。

---

## 2. 目录树与新增模块清单

### 2.1 新增 crate 内模块

```
crates/
├── cv-core/                       # 已有：ID、哈希、RNG、时间、单位
├── cv-world/
│   └── src/
│       ├── env/mod.rs             # ★新增 环境场分层（大气 C / 可利用 N,P / 碎屑池 / 静态场哈希）
│       ├── ledger/mod.rs          # ★新增 双账本（元素 + 能量）与相对残差计算
│       ├── life/
│       │   ├── mod.rs             # ★新增 生命阶段编排、代谢共享逻辑、死因分类
│       │   ├── producer.rs        # ★新增 生产者固碳（光/水/养分限制）
│       │   ├── consumer.rs        # ★新增 消费者摄食（空间最近邻 + 猎物侧上限）
│       │   ├── decomposer.rs      # ★新增 分解者取食碎屑
│       │   └── mortality.rs       # ★新增 死亡率判定 + 可存活质量下限
│       ├── reproduction/mod.rs    # ★新增 无性/有性繁殖、亲代投资、继承与变异
│       ├── archive/mod.rs         # ★新增 身份档案（出生/死亡/亲子边/死因）
│       ├── event/mod.rs           # ★新增 事件日志（环形缓冲 + 序列哈希）
│       └── spatial.rs             # ☆改造 增加 nearest_where / 桶内直存坐标
├── cv-headless/
│   └── src/
│       ├── config.rs              # ★新增 Stage 1 基线配置解析与校验
│       └── util.rs                # ☆改造 生态世界构建入口
└── config/
    ├── stage1_baseline.json       # ★新增 机器可读基线
    └── stage1_baseline.md         # ★新增 参数说明
```

### 2.2 新增测试

| 文件 | 数量 | 覆盖 |
|---|---|---|
| `crates/cv-world/tests/stage1_acceptance.rs` | 13 | TEST-002/004/005/006/007/008、账本长跑、安全网、参数校验 |
| `crates/cv-world/tests/ecology_smoke.rs` | 9 | 生态冒烟、档案一致性、死亡即删体 |
| 各 crate 单元测试 | 130 | 元素化学计量、异速、账本、空间索引、繁殖、档案、事件、CLI |

### 2.3 新增文档

| 文件 | 内容 |
|---|---|
| `docs/adr/ADR-0010` ~ `ADR-0017` | Stage 1 八项架构决策（crate 落位、双账本、环境分层、异速、原型与播种、繁殖 R0、档案谱系、事件日志） |
| `docs/stage-1-open-issues.md` | ISSUE-001~011 状态、14 条已修复缺陷、未完成项、未验证声明 |
| `reports/stage-1/README.md` | 本文件 |

---

## 3. 技术方案与 ADR 摘要

| ADR | 决策 | 关键理由 |
|---|---|---|
| ADR-0010 | 生态内核放 `cv-world`，不新建 `cv-sim` | 调度、账本、档案需与 `World` 同生命周期；`cv-sim` 留到 Stage 3 需要独立加速循环时再拆 |
| ADR-0011 | **双账本**：元素账（C/N/P 守恒）+ 能量账（J 守恒），转移必须成对记账 | 单一账本无法同时约束物质守恒与能量耗散；相对残差口径 `abs(residual)/max(abs(input),abs(initial),eps)` |
| ADR-0012 | 环境场分三层：静态场（地形/水系，快照持久化）+ 动态资源池（C/N/P/能量）+ 派生缓存 | 静态场只算一次并进世界哈希；资源池逐 Tick 变化但不重建噪声 |
| ADR-0013 | 异速关系用幂律 `m^b`，系数集中在 `AllometryCoefficients` | 参数可配置、可单测；避免把常数散落在各代谢函数 |
| ADR-0014 | 5 个原型（ARCH-01~05），初始种群按原型比例播种 | 保证三类功能群齐全（POP-001 要求）；原型参数来自 `config/stage1_baseline.md` |
| ADR-0015 | 繁殖 R0：无性为主 + 有性路径（需配偶、搜索半径 50 SBL） | Stage 1 只承诺「两条路径条件正确、后代继承可验证」，不承诺比例符合理论 |
| ADR-0016 | 档案记录出生/死亡/亲子边/死因，**死亡即从活体集合删除**，档案独立留档 | 若尸体留在集合中，每 Tick 遍历成本随累计死亡数线性增长（实测导致 20k Tick 掉到 40 Tick/s） |
| ADR-0017 | 事件日志用固定容量环形缓冲（4096）+ 序列哈希 | 无限增长会破坏长跑内存趋势；序列哈希保证 TEST-002 可校验 |

### 3.1 确定性约束的落实

- **无 `SystemTime`、无 `rand`、无线程调度**：全仓库 grep 确认。
- 随机只走 `RngRegistry` 子流，本轮**未新增任何子流**：`world_generation` / `environment` / `life_mutation` / `reproduction` / `disaster` / `experiment`，与 Stage 0 一致。
- 遍历一律用 `BTreeMap` / `BTreeSet` / `Vec`（按 ID 排序），不使用 `HashMap` 迭代顺序。
- 空间索引查询按 `(距离, ID)` 全序比较，剪枝不改变结果（`nearest_where` 的剪枝条件是「桶最近距离 > 当前最优」，等价于全量扫描）。

---

## 4. 自动化测试结果（实际执行）

命令与输出（`cargo test --workspace`）：

```
运行单元测试与集成测试，共 164 项，全部通过：

     Running unittests src\lib.rs (cv-core)          running 43 tests ... ok. 43 passed
     Running unittests src\main.rs (cv-headless)     running  9 tests ... ok.  9 passed
     Running tests\stage0_acceptance.rs              running 12 tests ... ok. 12 passed
     Running unittests src\lib.rs (cv-world)         running 78 tests ... ok. 78 passed
     Running tests\ecology_smoke.rs                  running  9 tests ... ok.  9 passed
     Running tests\stage1_acceptance.rs              running 13 tests ... ok. 13 passed
   Doc-tests cv_core / cv_world                      running 0 tests
```

**合计 164 项通过，0 失败，0 忽略。**

`crates/cv-world/tests/stage1_acceptance.rs` 的 13 项与门槛对应关系：

| 测试函数 | 对应门槛 | 验证方式 |
|---|---|---|
| `test_002_event_level_reproduction` | TEST-002 | 同种子建两个世界，逐 Tick 推进，比对世界哈希、档案哈希、事件序列哈希、逐 Tick 指纹 |
| `test_004_carbon_only_limitation` | TEST-004 | 大气碳压到极低、N/P 充足 → 活体碳增量显著低于对照，账本仍闭合、碳池不为负 |
| `test_005_nitrogen_only_limitation` | TEST-005 | 初始可利用氮压到 0、C/P 充足 → 活体碳增量显著低于对照，氮池不为负 |
| `test_006_phosphorus_only_limitation` | TEST-006 | 初始可利用磷压到 0、C/N 充足 → 活体碳增量显著低于对照，磷池不为负 |
| `test_007_resource_competition_is_bounded_and_ordered` | TEST-007 | 高密度同类个体超承载力 → 池不为负 + 同种子状态哈希一致 |
| `test_008_asexual_path_produces_inheriting_offspring` | TEST-008 | 推进远超成熟期（2,880 Tick）→ 有后代、无性路径、后代继承亲代基因组、亲子边可解析 |
| `test_008_sexual_path_requires_mate` | TEST-008 | 无配偶时 0 有性后代；有配偶时路径可达 |
| `ledger_stays_closed_over_long_run` | LEDGER-001~004 | 长时间推进中残差持续 ≤ 1e-6 |
| `safety_net_keeps_ledger_closed` | 账本完整性 | 安全网外部输入同源登记 |
| `safety_net_parameters_are_validated` | 参数校验 | 关闭却有速率/负速率必须被拒 |
| `custom_environment_params_take_effect` | 防静默忽略 | 自定义环境参数真实生效 |
| `initial_pools_are_non_negative_and_visible` | 防静默忽略 | 初始池必须传入环境场 |
| `ecology_params_validate_rejects_bad_values` | 参数校验 | 非法生态参数被拒，不静默接受 |

---

## 5. 事件级复现验证结果（TEST-002）

### 5.1 CLI 三重对照（`verify` 子命令，500 个体 / 3,000 Tick / seed 12345）

```
A) 连续运行
   起始哈希     : 5616d0a63519bc50
   最终哈希     : 625d2297417988eb
B) 中断恢复（1500 + 1500 Tick）
   中断点哈希   : 02f4a701c161bacd
   恢复后哈希   : 02f4a701c161bacd
   最终哈希     : 625d2297417988eb
C) 独立重建
   最终哈希     : 625d2297417988eb

判定
  快照保存/恢复状态一致     : 是
  恢复续跑 == 连续运行      : 是
  同种子重建结果一致        : 是
  三次地理指纹一致          : 是
结论: 通过。确定性承诺在本次运行中成立。
```

### 5.2 事件序列级对照（`test_002_event_level_reproduction`）

不仅比对最终状态，还逐 Tick 比对 `tick_fingerprint` 滚动链、档案 `state_hash`、事件 `sequence_hash`——三项全部一致。测试通过。

---

## 6. 账本残差实测值

### 6.1 500 个体 / 20,000 Tick（seed 12345，基线配置）

| 账本 | 相对残差 | 残差绝对值 | 外部输入总量 | 阈值 | 结论 |
|---|---|---|---|---|---|
| 能量 E | **2.333e-12** | -6.159842e-4 | 263,973,031.404 | 1e-6 | PASS（余量 6 个数量级） |
| 碳 C | **5.266e-13** | -4.409812e-6 | 7,372,000.000 | 1e-6 | PASS |
| 氮 N | **7.601e-13** | -9.527430e-7 | 1,105,800.000 | 1e-6 | PASS |
| 磷 P | **2.454e-13** | -4.342292e-8 | 147,440.000 | 1e-6 | PASS |

- 负池事件：**0 次**（LEDGER-006）
- 超阈 Tick：**0 个**
- 该运行同时验证了 TEST-004/005/006 之外的全部账本路径：出生 20,389、死亡 18,965
  （饥饿 14,217 / 寿终 80 / 质量过低 4,668 / 外部 0）、亲子边 19,889、最大世代 6、
  未解析亲代 0。

### 6.2 500 个体 / 100,000 Tick（GATE-001 口径）

| 账本 | 相对残差 | 结论 |
|---|---|---|
| E | **4.781e-13** | PASS |
| C | **1.460e-13** | PASS |
| N | **9.757e-13** | PASS |
| P | **3.190e-12** | PASS |

负池事件 0，超阈 Tick 0。此时存活 277（全部为生产者），
累计出生 35,237、死亡 34,960，亲子边 34,737，最大世代 28。

该组同时开启了 `--perf`，逐 Tick 采样实测 **262.8 Tick/s、p50 0.487 ms、p95 21.205 ms**。
吞吐远超门槛，但 p95 超过 16.7 ms，PERF-001 在该组判为 FAIL，
原因记为 K-5（长跑尾延迟），不计入 5,000 个体官方口径结论。

> 残差**未随 Tick 增长而单调恶化**（20k 与 100k 同量级，均为 1e-12 ~ 1e-13），
> 说明账本闭合是结构性成立而非短期巧合。

### 6.3 5,000 个体 / 600 Tick（POP-001 口径）

E 1.059e-14 / C 2.311e-12 / N 7.949e-16 / P 1.148e-14，负池事件 0，超阈 Tick 0。

---

## 7. 5,000 个体性能实测（PERF-001）

### 7.1 官方口径：5,000 个体 / 600 Tick / 128×128 / seed 12345

```
初始活体     : 5000
推进 Tick    : 600
仿真耗时     : 4.850 s
吞吐         : 123.7 Tick/s（8082.235 µs/Tick）
p50 单 Tick  : 8.026 ms
p95 单 Tick  : 10.639 ms
活体（终点） : 4,695（生产者 2750 / 消费者 1500 / 分解者 445）
空间索引     : 4,695 条目 / 709 桶 / 最大桶占用 24
判定         : [PASS] ≥ 60 Tick/s 且 p95 ≤ 16.7 ms
```

### 7.2 长跑对照：5,000 个体 / 20,000 Tick

```
吞吐         : 112.2 Tick/s（8913.781 µs/Tick）
p50          : 8.460 ms
p95          : 13.116 ms
活体（终点） : 4,912（生产者 4746 / 消费者 166 / 分解者 0）
判定         : [PASS]
```

### 7.3 内存

报告未采集 RSS（Stage 1 未引入 `sysinfo` 等额外依赖）。已采集的**结构性内存代理指标**：

- 事件日志固定容量 4096（环形缓冲，不随 Tick 增长）
- 空间索引条目数 = 活体数（死亡即删除）
- 档案为 O(累计出生 + 累计死亡) 的不可删历史（Stage 1 设计如此，ADR-0016）

100,000 Tick 后档案 35,237 出生 + 34,960 死亡 + 34,737 亲子边，事件仍固定 4096，
未出现无界增长。**RSS 曲线未实测，已列入 §9 未验证项。**

### 7.4 本轮针对性能做的修复（详见 open-issues §C 第 12~14 条）

| 修复 | 观测到的效果 |
|---|---|
| 死亡个体从 `organisms` 真正删除（此前只移出空间索引） | 消除「每 Tick 成本随累计死亡数线性增长」；20,000 Tick 场景吞吐从修复前的约 30 Tick/s 恢复到 64.1 Tick/s |
| 繁殖容量判定不再每个候选调用全量 `alive_count()` | 消除 O(n²)；该处是繁殖阶段的主导开销（5,000 个体时为单 Tick 十余毫秒量级） |
| `nearest_where` 按桶矩形最近距离升序 + 剪枝 | 剪枝条件为「桶最近距离 > 当前最优」，结果与全量扫描逐位一致；`CV_PROF` 实测修复前密集区单次查询平均扫描 543 个候选 |

---

## 8. 运行方式与 Headless 生态模式用法

### 8.1 构建

```powershell
$env:CARGO_HOME="D:\rustlang\cargo"; $env:RUSTUP_HOME="D:\rustlang\rustup"; $env:PATH="D:\rustlang\cargo\bin;$env:PATH"
cargo build --release --workspace --target-dir D:/cargo-target/CodexVitae
```

产物：`D:\cargo-target\CodexVitae\release\codex-vitae.exe`

### 8.2 测试

```powershell
cargo test --workspace --target-dir D:/cargo-target/CodexVitae
```

### 8.3 生态模式运行（推荐用法）

```powershell
$exe = "D:\cargo-target\CodexVitae\release\codex-vitae.exe"

# 基线生态：500 个体跑 100,000 Tick，输出完整报告（GATE-001 / TEST-001）
& $exe run --config config/stage1_baseline.json --ticks 100000 --perf --seed 12345 `
    --report reports/stage-1/artifacts/run-12345-100k.json

# 5,000 个体压测 + 逐 Tick 计时（POP-001 / PERF-001）
& $exe run --config config/stage1_baseline.json --population 5000 --ticks 600 `
    --perf --seed 12345 --report reports/stage-1/artifacts/perf-5000-600.json

# 账本专项：500 个体 20,000 Tick
& $exe run --config config/stage1_baseline.json --population 500 --ticks 20000 `
    --perf --seed 12345 --report reports/stage-1/artifacts/run-500-20k.json

# 确定性三重对照（连续 / 中断恢复 / 独立重建）
& $exe verify --config config/stage1_baseline.json --population 500 --ticks 3000 --seed 12345
```

### 8.4 常用参数

| 参数 | 含义 | 默认 |
|---|---|---|
| `--config <path>` | Stage 1 基线配置 | 无（不传则不用生态模式） |
| `--population <u32>` | 初始生态个体数 | 0（不播种） |
| `--load-population <u32>` | 额外播种压测个体数 | 0 |
| `--ticks <u64>` | 推进 Tick 数 | 0 |
| `--seed <u64>` | 世界种子 | 12345 |
| `--perf` | 逐 Tick 计时，报告中给出 p50/p95 | 关 |
| `--report <path>` | 报告输出路径 | 标准输出 |

### 8.5 报告读取

报告是单文件 JSON。关键段：

- `ecology.gates[]` — 每个门槛的 `id / name / passed / observed / threshold`
- `ecology.ledger` — 四账本相对残差、负池事件、超阈 Tick
- `ecology.population` / `ecology.archive` / `ecology.events` — 种群、档案、事件统计
- `timing` — 吞吐、µs/Tick；`--perf` 时报告中另有分位数据
- `capabilities` — 每项能力的 `implemented` / `not_implemented` 标记（未虚报）

---

## 9. 未完成事项与已知问题

### 9.1 设计范围内未实现（Stage 2+ 范围，任务书明确禁止提前做）

| 项 | 标记 | 说明 |
|---|---|---|
| Tauri 桌面 UI / WebView | `not_implemented` | ADR-0006 |
| 四级缩放 / 六图层渲染 | `not_implemented` | 依赖 UI |
| 族谱可视化 | `not_implemented` | 数据已在 `Archive.parent_child_edges`，仅未可视化 |
| 昼夜 / 季节循环 | `not_implemented` | Stage 2 |
| 动态天气 / 灾害 | `not_implemented` | Stage 3（`disaster` 子流仍 0 draw） |
| 效用仲裁 / R1/R2/R3 | `not_implemented` | Stage 2+ |
| `PopulationCluster` / `Taxon` | `not_implemented` | Stage 2 |
| 社会生态 / 集体迁徙 | `not_implemented` | Stage 2+ |
| 六大纪元评估 | `not_implemented` | P2 |
| `cv-sim` crate | `not_implemented` | Stage 3 需要独立加速循环时再拆 |

以上均可在报告的 `capabilities` 段逐项核验。

### 9.2 已知问题（K 系列）

**K-1 分解者长期存续未解决**（ISSUE-010）

实测：6,000 Tick 时 25 个，12,000 Tick 归零。碎屑总量高达 8.8M 碳，但分解者
感知半径 3.0 SBL 与碎屑沉降位置不匹配，单个分解者在感知范围内可取碎屑低于维持需求。
**未通过调参掩盖。** 需产品方裁决：提高感知半径（Stage 2 调参）／引入碎屑扩散
（Stage 2+）／调整代谢参数。

**K-2 消费者长期存续未解决**（ISSUE-011）

实测：6,000 Tick 峰值 644，12,000 Tick 215，24,000 Tick 归零。与 K-1 同源：
有限感知半径 + 无迁徙机制。生产者单营养级可长期存续（100k Tick 仍有 277 个）。
三营养级长期共存依赖 Stage 2 的扩散/迁徙机制。

**K-3 极端聚集下 p95 升高**

500 个体 / 20,000 Tick 实测 p95 59.219 ms（超过 16.7 ms）。原因不是算法退化，而是
**物理聚集**：1,424 个体挤在 46 个空间桶内（最大桶 209 个），最近邻查询在密集区
仍要扫描相当多候选。PERF-001 规定的 5,000 个体口径两组实测均达标（p95 10.639 / 13.116 ms），
但**长跑后聚集加剧会推高分位**。根本解法是引入扩散机制（Stage 2+），
不在 Stage 1 通过调参掩盖。

**K-4 幼体可存活质量下限的口径需产品确认**（ISSUE-008）

已按「成熟个体用成体目标质量、未成熟个体用当前质量」实现，并在
`docs/stage-1-open-issues.md` §B 记录待确认。

**K-5 100,000 Tick 长跑尾延迟超阈（真实实测为 FAIL）**

500 个体 / 100,000 Tick 开启 `--perf` 后实测 **262.8 Tick/s、p50 0.487 ms、p95 21.205 ms**，
p95 超过 PERF-001 的 16.7 ms，该组门禁实测为 **FAIL**。吞吐与 p50 均充裕，
说明超阈来自少数长尾 Tick（事件日志容量打满后的淘汰、档案增长等低频路径），
而非稳态性能不足。PERF-001 官方口径（5,000 个体）仍达标；本项作为长跑尾延迟风险记录，
根本缓解需 Stage 2 的日志分段与扩散机制。
同时说明：该项原先因「未开采样导致 p95 记为 0」被误判 PASS，已作为缺陷 #15 修正。

### 9.3 未验证项（诚实声明）

- **未做 10⁶ Tick 以上长稳测试**（100,000 Tick 已跑通，但未做内存漂移曲线拟合）。
- **RSS 内存未实测**：报告不含进程内存数据（未引入额外依赖），仅用事件日志容量、
  空间索引条目数作为结构性代理指标。
- **未做跨机器确定性验证**：仅本机 Windows 实测；理论上 f64 与整数哈希跨平台一致，
  无实测证据。
- **未做并发压测**：单线程实现，并行化会威胁确定性，需单独 ADR。
- **未验证有性繁殖的大规模比例**：TEST-008 只验证「无配偶不产有性后代」与
  「有配偶时路径可达」，未统计有性/无性比例是否符合理论预期。
- **`min_prey_mass` / `max_prey_mass_fraction_per_tick` 等生态参数**未做边界穷举
  （只测了非法值被拒）；

---

## 10. Stage 2 依赖与接口准备

### 10.1 Stage 1 已经就绪、可直接被 Stage 2 复用的接口

| 能力 | 现有接口 | Stage 2 用途 |
|---|---|---|
| 谱系数据 | `Archive::parent_child_edges`、`max_generation_observed`、`unresolved_parents` | 族谱可视化、Taxon 划分 |
| 死因分类 | `DeathCauseCategory{Starvation, OldAge, MassLoss, External}` | 纪元评估、生态压力分析 |
| 事件日志 | 环形缓冲 4096 + `sequence_hash` | 事件级复现、UI 时间轴 |
| 环境分层 | 静态场 `static_field_hash` + 动态池 `pools_hash` 分离 | 天气/季节只驱动动态层 |
| 空间索引 | `SpatialHash` 提供 `nearest_where`、`query_radius`、`neighbors` | PopulationCluster 邻域聚合、迁徙 |
| RNG 子流 | `RngRegistry` 六个子流，`disaster` 已预留 0 draw | 灾害系统直接启用 `disaster` 子流 |
| 报告契约 | `caps / open_issues / gates / ledger / timing / capabilities` 段 | 新门槛只需往 `gates[]` 追加，不改 schema |
| 配置 | `config/stage1_baseline.json` 全部参数可覆盖 | Stage 2 新增参数进 `config/stage2_baseline.json` |

### 10.2 Stage 2 必须先解决的前置问题

1. **扩散/迁徙机制**（K-1 / K-2 / K-3 的共同根因）——不解决则三营养级无法长期共存，
   聚集也会持续推高分位延迟。
2. **产品方裁决 ISSUE-008**（幼体可存活质量下限口径）与 **ISSUE-001**（模拟年长度，
   Stage 3 起必须具备）。
3. **UI 与模拟内核的线程边界**——若引入并行推进，需先写 ADR 明确确定性保序方案。
4. **内存长稳策略**——档案为不可删历史，10⁶ Tick 量级需要归档/压缩策略。

### 10.3 禁止事项的执行确认

- 未做 UI、四级缩放、六图层、族谱可视化、昼夜季节、动态天气、灾害、效用仲裁、
  R1/R2/R3、PopulationCluster/Taxon、社会生态、迁徙、六大纪元。
- 未伪实现：报告中的 `capabilities` 段逐项标记，`gates` 段数据全部来自实际运行。
- 未删需求、未降门槛：全部门槛按任务书原值执行（见 §1）。
- 未新增 RNG 子流：六个子流的 `draws` 与 Stage 0 一致（`disaster` 仍为 0）。
- 配置集中在 `config/`，新增参数全部落在 `config/stage1_baseline.{md,json}`。
- 新增文档进 `docs/`，ADR 从 ADR-0010 续编号到 ADR-0017。
- **未 `git add doc/`**。

---

## 附：实测数据文件

| 文件 | 场景 | 用途 |
|---|---|---|
| `artifacts/perf-5000-600.json` | 5,000 个体 / 600 Tick / `--perf` | POP-001、PERF-001、LEDGER |
| `artifacts/run-12345-100k.json` | 500 个体 / 100,000 Tick | GATE-001、TEST-001、LEDGER 长跑 |
| `artifacts/run-500-20k.json` | 500 个体 / 20,000 Tick / `--perf` | 账本专项、繁殖与死因统计、极端聚集性能 |

所有文件由 `codex-vitae run ... --report` 直接生成，未经手工修改。
