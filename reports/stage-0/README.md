# Stage 0 验收报告：可复现世界与内核底座

> **历史证据（Stage 0 归档）**
>
> 本报告与 `artifacts/` 记录的是 Stage 0 提交（`854d06d`）时的实测结果：
> `sim_version = 0.1.0-stage0`、`schema_version = 1`、快照格式 v1。
> 当前构建已是 Stage 1（`0.2.0-stage1 / schema 2 / 快照格式 v2`）：
>
> - v1 快照会被**明确拒绝**（ADR-0018），`artifacts/world-12345-t5000.cvsnap` 不可加载；
> - `config/stage0_baseline.json` 因版本过期不可用于 `--config`（ADR-0019）；
> - 本报告中的完整状态哈希、性能与快照尺寸**不再可复现**，非当前构建的基准。
>
> 本目录只用于追溯「Stage 0 当时是否达标」，不作为当前构建的输入或证据。

- 版本：`sim_version = 0.1.0-stage0`，`schema_version = 1`，`generation_version = 1`
- 平台：Windows（`stable-x86_64-pc-windows-gnu`，Rust 1.100.1）
- 报告生成日期：2026-12-18
- 证据目录：本文件同级的 `artifacts/`

> 本文件中的每一项数字都来自实际执行（`cargo test` 与 `codex-vitae` 二进制），
> 不含估算或占位值。原始 JSON 见 `artifacts/`。

---

## 1. 验收结论总览

| 任务书验收项 | 结论 | 证据 |
|---|---|---|
| 1. 相同种子地理结果一致 | 通过 | `acceptance_01_same_seed_same_geography` |
| 2. 不同种子产生不同地理 | 通过 | `acceptance_02`；5 种子指纹互异（§4.2） |
| 3. RNG 子流相互独立 | 通过 | `acceptance_03_rng_streams_independent` |
| 4. organism_id 不重复不复用 | 通过 | `acceptance_04`（10 万 + 恢复 + 双分支 2000） |
| 5. SpatialHash 邻域查询正确 | 通过 | `acceptance_05`（1000 实体全量 O(n²) 对照） |
| 6. 空间查询顺序确定 | 通过 | `acceptance_06`（含反向插入重建后比对） |
| 7. Tick 暂停/单步/连续正确 | 通过 | `acceptance_07_tick_pause_step_advance` |
| 8. 快照保存与恢复正确 | 通过 | `acceptance_08_snapshot_roundtrip` |
| 9. 恢复续跑与不中断一致 | 通过 | `acceptance_09`；CLI `verify`（§4.3） |
| 10. Headless CLI 独立可运行 | 通过 | `acceptance_10_headless_cli_runs`（真实子进程） |
| 11. 地形高程/河流/湖泊质量通过 | 通过 | `acceptance_11`（3 种陆块风格 × 5 种子 × 9 项地理检查，全 PASS） |
| 12. 关键数据可导出查看 | 通过 | `acceptance_12`；`artifacts/*.json`、`*.ppm` |

**Stage 0 完成标准达成**：命令行指定种子 → 生成 128×128 连续二维世界 → 推进指定 Tick
→ 保存快照 → 重新加载续跑 → 同条件复现完全相同结果。

---

## 2. 测试执行结果（实际运行）

```
cargo test --workspace
```

| 测试二进制 | 用例数 | 结果 |
|---|---|---|
| `cv-core` 单元测试 | 22 | 22 passed, 0 failed |
| `cv-world` 单元测试 | 20 | 20 passed, 0 failed |
| `cv-headless` 单元测试（CLI 解析） | 5 | 5 passed, 0 failed |
| `cv-headless` 集成测试（12 项验收） | 12 | 12 passed, 0 failed |
| doc-tests | 0 | — |
| **合计** | **59** | **59 passed, 0 failed** |

编译耗时（debug，增量）：`cv-headless` + 全部测试目标 12.53 s。

测试过程中真实发现并修复的 4 个缺陷（非「为过测试改断言」）：

1. `BinaryWriter::f64` 对 `-0.0` 做归一化 → 破坏快照位精确往返。**修代码**（归一化只留在哈希层）。
2. `World::advance` 在暂停时向调度器传 `0`，丢失「因暂停跳过」语义。**修代码**。
3. `summarize_watersheds` 按填充高程**降序**处理，下游出口未解析即被上游继承，
   产出 794 个伪流域、GEO-009 失败。**修代码**（改升序，一趟收敛）。
4. GEO-005 复用了「内流湖」字段，语义与「洼地匹配」不符。**修指标定义**（改为校验
   「湖内每格填充抬升 > 0 且 湖面 = 湖内最低填充高程」）。

另有 2 处是测试自身断言写错（ID 分支序号语义、探针分布区域与查询中心不匹配），已修正测试。

---

## 3. 编译与运行命令

环境变量（本机 Rust 装在 D 盘，每次新 Shell 需设置）：

```powershell
$env:CARGO_HOME="D:\rustlang\cargo"
$env:RUSTUP_HOME="D:\rustlang\rustup"
$env:PATH="D:\rustlang\cargo\bin;$env:PATH"
```

```powershell
# 编译
cargo build --workspace              # debug
cargo build --release --workspace    # release（性能测量用）

# 测试（全部 12 项验收）
cargo test --workspace

# 可执行文件
D:\cargo-target\CodexVitae\release\codex-vitae.exe
```

---

## 4. 实际测量数据

### 4.1 世界生成（seed = 12345，release）

| 指标 | 实测 |
|---|---|
| 生成耗时 | 25.259 ms（create，含指标计算）/ 20.033 ms（run 内纯生成） |
| 生成指纹 | `026fa0e978dcb27c` |
| 网格 | 128 × 128（16,384 格） |
| 世界坐标 | (0, 0) – (1280, 1280) SBL |
| 陆地 / 海洋 | 45.00% / 55.00%（7,372 格陆地） |
| 地形分布 | 海洋 9012 / 湖泊 116 / 河流 493 / 海滩 520 / 平原 3495 / 盆地 123 / 丘陵 1757 / 山地 868 |
| 陆块 | 25 块，最大占陆地 91.73% |
| 河流 | 493 格，总长 5,775 SBL，密度 0.0669，最大落差 0.0506 |
| 湖泊 | 6 个，洼地匹配率 100%，内流湖 0% |
| 流域 | 794 个，最大占比 9.16%，出口可解析 100% |
| 高程 | 均值 0.3441，标准差 0.1525，陆地均值 0.4769 |
| 合理性评分（诊断） | 0.983 |

### 4.2 地理质量检查（GEO-001 – GEO-009）

seed = 12345 全部通过：

| ID | 判定 | 实测 | 阈值 |
|---|---|---|---|
| GEO-001 | 陆地比例 | 0.4500 | 0.45 ± 0.06 |
| GEO-002 | 最大陆块占比 | 0.9173 | ≥ 0.55 |
| GEO-003 | 海岸粗糙度 | 2.4280 | ≥ 0.35 |
| GEO-004 | 河道 downhill 比 | 1.0000 | ≥ 0.999 |
| GEO-005 | 湖泊洼地匹配率 | 1.0000 | = 1.0 |
| GEO-006 | 平原+丘陵+山地占陆地 | 0.8302 | ≥ 0.5 |
| GEO-007 | 河流最大落差 | 0.0506 | > 0.05 |
| GEO-008 | 高程标准差 | 0.1525 | ≥ 0.05 |
| GEO-009 | 流域出口可解析率 | 1.0000 | ≥ 0.6 |

多随机种子交叉验证（证明不是单种子侥幸）：

| seed | 生成指纹 | 湖泊 | 河流格 | 最大陆块 | 流域 | 检查 |
|---|---|---|---|---|---|---|
| 1 | `7d8bbd331cbbfb26` | 8 | 481 | 93.68% | 720 | 9/9 |
| 2 | `aa37e502bd5f4447` | 10 | 501 | 96.34% | 627 | 9/9 |
| 777 | `6324efb45bc498db` | 7 | 422 | 95.04% | 629 | 9/9 |
| 12345 | `026fa0e978dcb27c` | 6 | 493 | 91.73% | 794 | 9/9 |
| 20240101 | `e7999ca01a4ac7f1` | 6 | 525 | 97.95% | 548 | 9/9 |
| 999999 | `6608cc66008b177f` | 8 | 471 | 94.78% | 588 | 9/9 |

6 个种子指纹两两互异；陆地比例均精确为 45.00%（分位定海平面）；湖泊数、河流密度、
流域数目均随种子变化 → 地理结构与种子强相关而非固定模板。

三大陆块风格交叉验证（seed 12345）：

| 风格 | 生成指纹 | 湖泊 | 河流格 | 最大陆块 | GEO-002 阈值 | 检查 |
|---|---|---|---|---|---|---|
| continental | `026fa0e978dcb27c` | 6 | 493 | 91.73% | ≥ 0.55 | 9/9 |
| archipelago | `67ff298cd117417c` | 0 | 224 | 53.31% | ≥ 0.30 | 9/9 |
| highland | `c0d6de0ff373ae5e` | 7 | 559 | 94.03% | ≥ 0.55 | 9/9 |

`archipelago` 暴露并修复了一个真实的验收设计矛盾：GEO-002「单一陆块 ≥ 55%」与
「多岛大陆群」的定义冲突（实测 53.31% 被判失败）。已改为阈值随风格取值
（`WorldGenerationStyle::min_largest_landmass_ratio`），并在问题清单 ISSUE-006 记录。
同时修复：无湖泊的世界 GEO-005 应按空集真值判 1.0，而非 0.0。

### 4.3 确定性验证（CLI `verify`，seed 12345，50,000 Tick，2000 探针）

```
A) 连续运行        起始 c81f58aa0ac466cb → 最终 9bf429792e778acc   458.112 ms（109,144 Tick/s）
B) 中断恢复        5000 Tick 处快照：中断点 6e7a00c9bf06ed5f
                   恢复后      6e7a00c9bf06ed5f   ← 保存/恢复状态一致
                   续跑 25000  → 最终 9bf429792e778acc
C) 独立重建        同种子重新生成并跑满     → 最终 9bf429792e778acc
```

| 判定 | 结果 |
|---|---|
| 快照保存/恢复状态一致 | 是 |
| 恢复续跑 == 连续运行 | 是 |
| 同种子重建结果一致 | 是 |
| 三次地理指纹一致 | 是（`026fa0e978dcb27c`） |

（上例为 `--ticks 50000`；`--ticks 20000` 版本同样四项全通过。）

### 4.4 性能（release，100,000 Tick）

| 场景 | 生成 | 仿真 | 吞吐 | 单 Tick | 证据文件 |
|---|---|---|---|---|---|
| 0 探针 | 26.5 ms | 37.591 ms | **2,660,176 Tick/s** | 0.376 µs | `run-12345-100k-0probes.json` |
| 2,000 探针 | 20.0 ms | 1.012 s | **98,780 Tick/s** | 10.123 µs | `run-12345-100k.json` |
| 5,000 探针 | 25.1 ms | 2.139 s | **46,759 Tick/s** | 21.386 µs | `run-12345-100k-5kprobes.json` |

5,000 个体场景达到 46,759 Tick/s，远超「可交互」（≥ 60 Tick/s）与
「100,000 Tick 诊断」（≤ 分钟级）两项要求。吞吐随探针数近似线性下降，符合
「每 Tick 遍历全部实体更新空间索引」的预期成本模型。

### 4.5 快照

| 项 | 实测 |
|---|---|
| 快照文件大小 | 946,220 字节（Tick 5000，500 探针） |
| payload | 946,176 字节 |
| 校验和 | `4af813c1e661138f` |
| 回读状态哈希 | `24b2fbf8e6c7f843`（与原状态一致） |
| 加载后续跑 5000 Tick | 7.423 ms，673,573 Tick/s |

---

## 5. Headless CLI 使用示例

```powershell
$exe = "D:\cargo-target\CodexVitae\release\codex-vitae.exe"

# 任务书示例形态（旧式一键写法，等价于 run 子命令）
& $exe --seed 12345 --ticks 100000 --headless --report report.json

# 创建世界并导出地图（PPM 可直接用看图器打开）
& $exe create --seed 12345 --map-out world.ppm --report create.json

# 生成 + 推进 + 存快照 + 报告（完整链路）
& $exe run --seed 12345 --ticks 100000 --probes 5000 `
    --report reports\stage-0\artifacts\run.json `
    --snapshot-out world.cvsnap

# 从快照恢复并续跑
& $exe run --load world.cvsnap --ticks 50000 --report resume.json

# 查询世界信息（也可 --load 读快照）
& $exe info --seed 12345

# 只存快照（含写后立即回读校验）
& $exe snapshot --seed 12345 --ticks 5000 --snapshot-out world.cvsnap

# 确定性对照验证（连续 vs 中断恢复 vs 独立重建）
& $exe verify --seed 12345 --ticks 50000 --probes 2000
```

退出码：`0` 全部通过 / `1` 质量检查未过或确定性不一致 / `2` 运行错误 / `64` 参数错误。

---

## 6. 尚未完成事项与已知问题

见 `docs/stage-0-open-issues.md`。摘要：

- Tauri 桌面 UI 未实现（ADR-0006，属 Stage 2，已如实标注 `not_implemented`）。
- Genome v0 仅有 schema（`interface_only`），无表达/遗传机制。
- 模拟年未校准（`CAL-002 pending_calibration`）。
- 无真实生命活动（`ecology_enabled = false`），探针实体非生命（ADR-0007）。

## 7. Stage 1 接口准备情况

| 能力 | 状态 | 说明 |
|---|---|---|
| Tick 阶段骨架 | 就绪 | `TickBegin→Environment→Life→Ecology→TickEnd` 已冻结，后四者空实现待填 |
| RNG 6 子流 | 就绪 | Environment / LifeMutation / Reproduction / Disaster / Experiment 接口已建、零抽样 |
| ID + 亲子预留 | 就绪 | `OrganismId` 为 `Copy+Ord+Hash`；分支隔离可承载实验分支 |
| 空间索引 | 就绪 | 5,000 实体实测 46,759 Tick/s；接口不随内部结构变化 |
| 快照扩展 | 就绪 | `schema_version` 分离；新增字段需递增并在 ADR 记录（Stage 1 已按此执行，见 ADR-0018/0019） |
| 能量/资源/Genome | 未就绪 | 按任务书禁止提前开发，仅有 schema 占位 |
