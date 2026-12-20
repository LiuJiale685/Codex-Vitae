# Stage 3 实测与验收报告（P1 环境与行为）

> 运行环境：Windows / Rust `stable-x86_64-pc-windows-gnu`（`D:\rustlang`），
> 构建装配见 `docs/stage-3-plan.md`。所有数值除标注「冻结」外均为**原型默认**。

## 1. 交付范围

| # | 交付 | 状态 | 证据 |
|---|---|---|---|
| 1 | 昼夜/季节、光照/温度/空气湿度/土壤水分动态 | 已实现 | `crates/cv-world/src/env/dynamic.rs`、`tests/stage3_environment.rs` |
| 2 | 区域天气（8 种）时空连续 | 已实现 | `crates/cv-world/src/weather/mod.rs`、`tests/stage3_environment.rs` |
| 3 | 水量账本（8 类通量 + `LEDGER-005`） | 已实现 | `crates/cv-world/src/water/mod.rs`、`tests/stage3_environment.rs` |
| 4 | 效用行为（评分/锁定/9 类失败/冷却） | 已实现 | `crates/cv-world/src/behavior/mod.rs`、`tests/stage3_behavior.rs` |
| 5 | R1 六阶段漏斗窗口 | 已实现 | `crates/cv-world/src/reproduction/funnel.rs`、`tests/stage3_reproduction.rs` |
| 6 | 卵生/胎生发育模式与育幼池 | 已实现（原型口径） | `crates/cv-world/src/reproduction/development.rs`、`tests/stage3_reproduction.rs` |
| 7 | 灾害五阶段（洪水/热浪/寒潮/野火） | 已实现 | `crates/cv-world/src/disaster/mod.rs`、`tests/stage3_disaster.rs` |
| 8 | 世界播报幂等 | 已实现（灾害/灭绝接口） | `crates/cv-world/src/event/broadcast.rs`、`tests/stage3_disaster.rs` |
| 9 | 地形等高线派生 + 前端叠加 | 已实现 | `crates/cv-bridge/src/contour.rs`、`crates/cv-bridge/tests/stage3_contour.rs` |
| 10 | Stage 3 配置与 launch_info 下发 | 已实现 | `config/stage3_baseline.json`、`crates/cv-config/src/stage3.rs` |

## 2. 测试结果

- `cargo test --workspace`：全部通过（见仓库根命令输出）。
- Stage 3 专项：
  - `stage3_environment`：5 项（昼夜连续、温湿范围、水量闭合、快照续跑、天气局部性）
  - `stage3_behavior`：3 项（交错决策/不抖动、窗口提交、快照续跑）
  - `stage3_reproduction`：4 项（漏斗+育幼+账本闭合、育幼池快照续跑、第 6 阶段字段、短孵化/短妊娠的孵化与分娩）
  - `stage3_disaster`：2 项（阶段推进与局部性、播报幂等与快照）
  - `stage3_contour`：2 项（band/端点一致、派生无副作用）
- 同种子复现：`stage3_evidence` 中两次独立构建同种子世界的最终哈希一致。

## 3. 证据文件

- `artifacts/stage3_evidence.json`：24h 环境曲线、水量/能量/元素残差、
  天气区域分布、R1 漏斗、行为失败 9 类、育幼池、灾害阶段事件、播报条数、等高线统计。

本轮实测（seed=12345，4,440 Tick，初始 300 个体，Stage 3 基线）：

| 指标 | 值 |
|---|---|
| 活体 | 620 |
| 账本 | 通过；energy 3.3e-14 / carbon 2.0e-13 / nitrogen 1.0e-13 / phosphorus 3.9e-14 / water 7.2e-15 |
| 水量总库 | 5,322,105 WU |
| R1 上一窗口（2,880–4,320） | 样本 485,915；卵生产卵 206；妊娠 12（默认 1.3× 维持代谢下全部 `gestation_fail_energy`） |
| 行为窗口 | 样本 4,979；切换 0；失败 `energy_insufficient`=1 |
| 灾害 | 32 次阶段事件；2 个活跃实例 |
| 播报 | 32 条（键唯一） |
| 等高线 | 16 条等高线、6,415 段 |
| 同种子复现 | 两次独立构建 200 Tick 后哈希一致 |

孵化/分娩的完整路径由 `stage3_reproduction::fast_development_hatches_and_delivers`
用短孵化/短妊娠参数覆盖（默认 4,320/2,880 Tick 在有限证据窗口内来不及孵化）。

生成方式：

```bash
cargo test -p cv-runtime --test stage3_evidence -- --ignored --nocapture
```

## 4. 未验证 / 限制

见 `docs/stage-3-open-issues.md`。重点：季节长度未校准、卵被捕食未实现、
灭绝/崩溃自动阈值判定未接入、等高线未做跨请求缓存、长跑内存趋势待补。
