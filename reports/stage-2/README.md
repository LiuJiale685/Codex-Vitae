# Stage 2 交付报告：放置观察 UI 与个体档案

- 任务依据：`doc/` v2.8.0（00 §4 Stage 2 定义 / §5 不可破坏约束 / §6 禁止扩大范围；01 §6、§7、§8、§9.1、§10.4；02 §2–3、§8–11；04 §2、§9）
- 实施范围：**仅 Stage 2**（未提前实现昼夜/季节、效用行为、R1/R2/R3、天气、灾害、水量账本、附身、社会生态、迁徙、纪元、Taxon 动态分类）
- 环境：Windows 11（10.0.22621）/ Rust 1.100.1 `x86_64-pc-windows-gnu` / release profile / WebView2 159.0.4402.55
- 全部数值来自**实际运行**：`reports/stage-2/artifacts/` 下的 JSON 与 PNG 均由程序现场写出，未手工修改
- 待决策 / 未实现 / 未验证项见 [`docs/stage-2-open-issues.md`](../../docs/stage-2-open-issues.md)

---

## 1. 验收门槛（实测）

| 门槛 | 要求 | 实测 | 结论 |
|---|---|---|---|
| UI-001 | 四级缩放可达，视野符合 VIEW-001~004 | 全球 **128** 格 / 区域 **32** 格 / 生境 **12** 格 / 个体 **4** 格（视野 = `organism_perception_factor` × 感知半径，40 SBL 可读性下界；本轮选中个体感知半径 2 SBL） | **PASS** |
| UI-002 | 六图层可切换、来源可追溯、C/N/P 不合并 | 9 个图层返回 `ok`，`humidity` 返回 `not_implemented`；`source` 逐项记录；C/N/P 在格 (64,64) 分别为 **237.20 / 20.00 / 4.00**，互不相等；地形 (64,64)=**7（山地）**、(100,30)=**4（平原）**，反量化与真实地类一致 | **PASS** |
| UI-003 | 暂停/单步/倍率正确，目标倍率与实测 Tick/s 分列 | 暂停→Tick 不变；单步 **+1**；状态栏同时显示 `目标倍率`/`实际 Tick/s`/`渲染 FPS`/`p50,p95` | **PASS** |
| UI-004 | UI 无法直接改引擎状态；越界命令被拒绝 | `World` 只在引擎线程栈上（`EngineHandle` 仅 `&self`）；拒绝码实测：`branch_mismatch` / `stale_target_tick` / `invalid_payload` / `unknown_target` / `seq_out_of_order` | **PASS** |
| UI-005 | 名称/名史/关注/收藏恢复后一致（含死亡个体） | 快照 v3 往返：名称 `存活观测个体`、关注/收藏 `true`、历史两段（auto→player）、`identity_hash_equal=true`；死亡个体改名+收藏后仍可查 | **PASS** |
| PED-P1-01 | 自动命名 + 改名 + 名称历史 | 自动名 `河口·灯芯 7416`（ID 派生，确定性）；改名后历史 `[auto 18720→30000, player 30000→…]` | **PASS** |
| PED-P1-02 | 关注/收藏可分别增删并持久化 | 独立 `BTreeSet`，快照恢复后一致；死亡个体可操作 | **PASS** |
| PED-P1-03 | 族谱 DAG（双亲/多代/分页） | 只沿 `ParentChildEdge`；按代数分组；`page_size` 分页 + `next_offset` + `truncated/depth_limited` | **PASS** |
| PED-TEST-010 | 族谱查询有实测 p50/p95，不阻塞主循环 | 见 §4；最慢 p95 **0.91 ms**（5,000 个体数据集） | **PASS** |
| PED-TEST-011 | 播报幂等（本期只做事件去重展示） | 事件增量按 `event_id` 去重；同 Tick 同类型由引擎幂等键拦截；`broadcast=false`（不产生伪播报） | **PASS（限去重展示）** |
| PERF/VIS-001 | 渲染与模拟分离，分别报告 5,000 个体数据 | 5,000 个体：Tick p50 **4.81–6.25 ms**、p95 **5.42–9.02 ms**、吞吐 **174.7–187.7 Tick/s**（5x/10x/50x/100x）；渲染 FPS **130.3–131.6** | **PASS（吞吐未达 100x，如实显示）** |
| REG-001 | Stage 0/1 的 171 项回归全绿 | `cargo test --workspace` = **226 passed / 0 failed / 3 ignored**（171 回归 + 55 新增，含 4 项修复回归） | **PASS** |

---

## 2. 架构摘要

```text
app/ (TypeScript + Vite + PixiJS)  ← Tauri invoke/二进制帧
crates/cv-app      Tauri 2 壳：仅 IPC 适配（9 个命令）
crates/cv-runtime  引擎线程 + 双缓冲发布 + 命令队列 + 指标 + 自动快照
crates/cv-bridge   只读 &World → DTO（二进制个体帧/图层、JSON 面板/档案/族谱）
crates/cv-world    模拟内核 + identity（命名/关注/收藏）+ 快照 v3
crates/cv-config   Stage1+Stage2 基线解析（嵌套未知键拒绝）
crates/cv-headless 原有 Headless CLI（复用 cv-config）
```

- **单写者**：`World` 移入引擎线程；UI 只有 `EngineHandle(&self)` 与 `Published` 克隆。
- **提交点**：命令/查询只在两个 Tick 批次之间执行；`runtime.tick_budget_ms=40` 保证
  高倍率下也让出控制权（实测把 100x 下 30 s 的命令延迟降到毫秒级）。
- **二进制通道**：个体帧 `CVFR`（76 B 头 + 29 B/个体，5,000 个体 ≈ 221 KB）；图层 `CVLY`
  （u16 量化 + 增量）；面板/档案/族谱用 JSON。
- **确定性**：内核零墙钟、零 RNG 新子流；身份扩展不进 `full_state_hash`（ADR-0023）。

ADR：[ADR-0020 容器与线程边界](../../docs/adr/ADR-0020-ui-container-thread-boundary.md)、
[ADR-0021 数据通道与命令信封](../../docs/adr/ADR-0021-ui-data-channel.md)、
[ADR-0022 图层与缩放](../../docs/adr/ADR-0022-layers-and-zoom.md)、
[ADR-0023 身份扩展与快照 v3](../../docs/adr/ADR-0023-identity-and-snapshot-v3.md)、
[ADR-0024 配置 crate 收敛](../../docs/adr/ADR-0024-config-crate.md)。

---

## 3. 运行方式

### 3.1 构建（本机 `x86_64-pc-windows-gnu`）

本机 rustup 自带 sysroot 缺 `as/dlltool`，Tauri 构建需要真实 MinGW binutils。
现用完整 WinLibs MinGW-w64 工具链（`x86_64-posix-seh` + **msvcrt**，与 rust 的
`x86_64-pc-windows-gnu` 目标匹配）落在 `D:\rustlang\mingw64`，不入库；
其 `bin` 目录已加入**用户 PATH**，新开终端可直接构建：

```powershell
cargo test --workspace --target-dir D:/cargo-target/CodexVitae
cargo build --release -p cv-app --target-dir D:/cargo-target/CodexVitae
```

前端（只需构建一次，产物 `dist/` 由 Tauri 打包；缺 `dist/` 会让
`tauri::generate_context!()` 直接 panic）：

```powershell
cd app; npm install; npm run build
```

> 为什么必须用完整 MinGW 而不是只补 `as.exe`：Tauri 构建链有三段外部工具需求，
> 缺一即失败。
> 1. `parking_lot_core` 等 `cc` 构建脚本 → 需要 `as.exe`（sysroot 的 `self-contained`
>    只有 `x86_64-w64-mingw32-gcc.exe`，它能链接但没有汇编器）。
> 2. `tauri-winres` 调 `windres` → `windres` 自身 spawn **裸名** `gcc` 做 `.rc` 预处理。
> 3. 最终链接需要 `libsynchronization.a` 等 Windows 导入库；MinGW 5.3.0（旧 conda 包）
>    没有它，会报 `cannot find -lsynchronization`。WinLibs 16.2.0 已含。

### 3.2 运行

```powershell
# 默认：从基线新建世界（seed 12345 / 500 个体），启动即暂停
D:\cargo-target\CodexVitae\release\codex-vitae-ui.exe --config config/stage2_baseline.json

# 载入既有快照（恢复名称/关注/收藏/族谱）
... --snapshot path\to\world.cvsnap

# 采集 UI 证据（写 reports/stage-2/artifacts/ui-evidence.json）
... --evidence --evidence-out reports/stage-2/artifacts/ui-evidence.json

# 5,000 个体性能口径
... --population 5000 --evidence --evidence-out reports/stage-2/artifacts/ui-evidence-5000.json
```

截图（交互式桌面会话）：

```powershell
powershell -ExecutionPolicy Bypass -File reports\stage-2\tools\capture-window.ps1 `
    -OutDir reports\stage-2\artifacts -Prefix ui -Count 16 -IntervalMs 4000
```

---

## 4. 实测数据

### 4.1 时间控制（UI-003，500 个体基线，`ui-evidence.json`）

| 目标倍率 | 实测 Tick/s（3 s 窗口） | 引擎报告 Tick/s | 是否跑满 | 渲染 FPS | p95 Tick |
|---|---|---|---|---|---|
| 1x | 59.0 | 61 | 是 | 131.4 | 4.19 ms |
| 5x | 298.0 | 306 | 是 | 130.2 | 3.44 ms |
| 10x | 256.7 | 207 | 否 | 130.8 | 5.39 ms |
| 50x | 196.3 | 207 | 否 | 130.3 | 5.07 ms |
| 100x | 151.0 | 153 | 否 | 130.8 | 6.81 ms |

> 「实测 Tick/s」是证据脚本按 3 s 墙钟窗口用 Tick 差值算的；
> 「引擎报告」是引擎 1 s 滑动窗口值，两者口径不同会有少量差异，UI 显示后者。
> 世界在证据过程中从 500 长到 3,290 个体，单 Tick 成本随种群上升，
> 因此 10x 以上无法达到目标倍率；UI 并列显示目标与实际值，`speed_saturated=false` 高亮。

暂停/单步：暂停后 Tick 不推进；单步精确 `+1`（证据 `pause_then_step.step_delta = 1`）。

### 4.2 5,000 个体口径（PERF/VIS-001，`ui-evidence-5000.json`）

| 目标倍率 | 实测 Tick/s | 渲染 FPS | p50 | p95 |
|---|---|---|---|---|
| 1x | 56.7 | 131.6 | 6.25 ms | 9.02 ms |
| 5x | 187.7 | 130.7 | 4.81 ms | 5.42 ms |
| 10x | 178.0 | 130.3 | 5.56 ms | 6.23 ms |
| 50x | 174.7 | 130.4 | 5.34 ms | 5.87 ms |
| 100x | 175.0 | 130.3 | 5.17 ms | 5.74 ms |

结论：5,000 个体下引擎上限约 **175–188 Tick/s**（p95 ≈ 5.4–9 ms），
渲染维持在 ~130 FPS；两者独立，UI 不把渲染帧率当作模拟吞吐。

### 4.3 族谱查询（PED-TEST-010，`ped-test-010-pedigree-perf.json`）

| 数据集（初始个体） | 档案出生/边 | 代数 | 返回节点 | p50 | p95 | 最大 |
|---|---|---|---|---|---|---|
| 500 | 1,170 / 670 | 3 | 40 | 0.069 ms | 0.078 ms | 0.130 ms |
| 500 | 1,170 / 670 | 8 | 40 | 0.069 ms | 0.173 ms | 0.193 ms |
| 2,000 | 4,780 / 2,780 | 3 | 40 | 0.327 ms | 0.403 ms | 0.448 ms |
| 2,000 | 4,780 / 2,780 | 8 | 40 | 0.329 ms | 0.339 ms | 0.370 ms |
| 5,000 | 7,156 / 2,156 | 3 | 40 | 0.667 ms | 0.780 ms | 0.907 ms |
| 5,000 | 7,156 / 2,156 | 8 | 40 | 0.693 ms | 0.907 ms | 1.093 ms |

通过引擎线程查询的实测单次耗时：0.093 / 0.770 / 0.958 ms（500 / 2,000 / 5,000），
提交点耗时 < 0.001 ms。查询只在 Tick 批次之间执行，不打断模拟结算。

### 4.4 图层抽样（UI-002，`ui-evidence.json → layers`）

| 图层 | 来源 | min / max | (10,10) | (64,64) |
|---|---|---|---|---|
| terrain | `geo.terrain` | 0 / 8 | 0（海洋） | 7（山地）；(100,30)=4（平原） |
| temperature | `env.temperature_at` | 0.854 / 1.504 | 1.005 | 1.287 |
| soil_moisture | `env.moisture_at` | 0.300 / 1.000 | 1.000 | 0.300 |
| carbon | `env.detritus_c_at` + 全局大气碳 | 0 / 410.89 | 0 | 237.20 |
| nitrogen | `env.available_n_at` | 0 / 46.40 | 0 | 20.00 |
| phosphorus | `env.available_p_at` | 0 / 7.52 | 0 | 4.00 |
| producer_density | 活体位置按 8×8 桶聚合 | 0 / 270 | — | — |
| humidity | **无数据源** | — | — | `not_implemented` |
| events | 事件环按格聚合 | 200 条事件 / 55 个格 | — | — |

---

## 5. 证据清单（`reports/stage-2/artifacts/`）

| 文件 | 内容 |
|---|---|
| `ui-evidence.json` | UI-001/002/003 证据：四级视野、十图层抽样、五档倍率实测、FPS |
| `ui-evidence-5000.json` | PERF/VIS-001：5,000 个体 Tick/s、p50/p95 与渲染 FPS |
| `ui-004-command-rejections.json` | 五种拒绝码 + 重放拒绝 + 只读隔离说明 |
| `ui-005-snapshot-restore.json` | 快照 v3 往返：名称/历史/关注/收藏/死亡个体 |
| `ped-test-010-pedigree-perf.json` | 三个数据集的 p50/p95/节点数/引擎耗时 |
| `ui-01.png` … `ui-16.png` | 桌面窗口截图（预热、四级缩放、六图层、五档倍率） |
| `ui5000-01.png` … `ui5000-04.png` | 5,000 个体运行截图 |
| `ui-run.log` | 应用内诊断日志（步骤 + 时间戳，崩溃排查用） |

截图由 `capture-window.ps1` 用 `PrintWindow(PW_RENDERFULLCONTENT)` 从真实窗口抓取，
非浏览器模拟、非拼图。

---

## 6. 测试

- `cargo test --workspace`：**226 passed / 0 failed / 3 ignored**（ignored 为 release 证据测试）。
- 回归：Stage 0/1 的 **171** 项全部保持通过（版本常量未变，Stage 1 产物仍有效）。
- 新增 **51** 项，覆盖：
  - `cv-config`：Stage2 默认值 == 基线、Stage1 段一致性、未知键/缺段/越界拒绝、词表绑定；
  - `cv-world`：自动名确定性、改名历史、重名允许、关注/收藏独立、快照 v3 往返、v2 旧档兼容、v1 拒绝；
  - `cv-bridge`：个体帧往返、图层全量/增量编解码、C/N/P 独立、湿度 not_implemented、图层确定性、族谱分页/代数、事件过滤与增量、命令信封校验；
  - `cv-runtime`：暂停/单步、倍率与实测吞吐分列、五种拒绝码、改名/关注/收藏 + 快照恢复、死亡个体可查、十图层查询、族谱查询不阻塞；
  - 证据测试（ignored）：UI-004、UI-005、PED-TEST-010。

证据生成命令：

```powershell
cargo test -p cv-runtime --release --test stage2_evidence -- --ignored --nocapture
```

---

## 7. 已知问题（摘要）

- K-1/K-2：分解者与消费者长期不存续（有限感知 + 无扩散/迁徙）→ 密度图层与统计如实显示，
  不做稳定生态美化。
- K-3/K-5：长跑聚集导致 p95 波动（20k ≈ 80.8 ms、100k ≈ 33.1 ms，Stage 1 实测）；
  状态栏始终并列目标倍率与实际 Tick/s。
- CAL-002：模拟年未校准 → 阶段栏显示“模拟日 + 模拟年：未校准”。
- 空气湿度未实现（图层 2 只显示温度，`humidity` 为 `not_implemented`）。
- 事件环 4096 条：面板显示“累计 / 缓冲 / 是否截断”。
- 完整清单与未验证项：[`docs/stage-2-open-issues.md`](../../docs/stage-2-open-issues.md)。

---

## 8. 修复记录（2026-12-20）

复检发现以下缺陷，已修复并补充机器校验测试：

| 缺陷 | 修复 |
|---|---|
| 地形图层先按实际 min/max 量化再改写区间，导致地类错位（code 4→5、7→8） | 改用固定量化域 `0..8`（`grid_from_values_in_domain`），新增逐格反量化回原 code 的测试 |
| 图层增量帧宽高写 0，密度 `8×8` 增量被按 `128×128` 解释 | 增量协议携带真实宽高，前端缺失宽高直接丢弃；新增密度增量尺寸测试 |
| 切回地形保留环境覆盖层；A→B→A 时暂停会把 B 数据标成 A | 切地形清空覆盖层、切图层清共用画布并强制全量拉取 |
| 族谱“继续展开”只改 offset，代数上限不增长；双向共用一个 offset | 请求支持 `ancestors_offset`/`descendants_offset`；继续展开先翻页、翻完再加深代数（上限 64） |
| `ui.*`、`bridge.max_organisms_per_frame` 未进入执行路径 | `launch_info` 下发 `ui` 配置；前端使用刷新率/初始视野/事件页大小；发布帧按上限截断 |
| 查询错误被当成成功 DTO | `query()` 统一识别 `kind:"error"` 并抛错，面板显示失败原因 |
| 个体档案/环境格停在点击时状态 | 非证据模式下按图层刷新频率自动重查选中项 |
| 名称未转义写入 `innerHTML` | 新增 `escapeHtml`，覆盖档案/族谱/事件/图例 |
| 快照直接覆盖目标文件；自动快照失败被忽略 | 改为临时文件 + `sync_all` + rename；失败原因进入 `status.autosave_error` 由 UI 显示 |
| 事件增量超过 limit 时返回最新一段，游标推进会漏读 | 改为从最旧未读开始扫描；新增分页完整性测试 |
| 载入快照后 fatal/趋势/自动快照调度仍属旧世界 | 载入成功后重置 fatal、采样点、趋势与自动快照调度 |
| 窗口缩放后相机仍用旧画布尺寸 | 窗口 resize 后重新应用相机 |

**证据复采（2026-12-20）**：修复完成后已重跑全部证据——
`stage2_evidence` 三项 release 测试（3 passed，40.5 s）、默认 500 个体 GUI 采集 + 16 张截图、
5,000 个体 GUI 采集 + 4 张截图。§1/§4 的数值与 `artifacts/` 均来自本轮复采。
复采时同时修正了两处展示问题：个体视野增加 40 SBL（4 格）可读性下界；
证据脚本在切换缩放/图层时同步按钮高亮与图例，时间控制段回到全球视野。
