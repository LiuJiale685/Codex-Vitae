# Stage 5A 实测与验收报告（P2 社会生态基础）

> 运行环境：Windows / Rust `stable-x86_64-pc-windows-gnu`（`D:\rustlang`）。
> 口径：所有社会参数均为**原型默认、待校准**；除标注「release」外，
> 性能数字来自 debug 构建，不能当作发布性能结论。
> 依据：`docs/stage-5a-plan.md`、`docs/adr/ADR-0033`、`docs/adr/ADR-0034`。

## 1. 交付范围

| # | 交付 | 状态 | 落地 |
|---|---|---|---|
| 1 | 版本化 `SocialTraitProfile`（9 维启用 + 2 维 unsupported） | 已实现 | `cv-world/src/social/traits.rs`、`Organism.social` |
| 2 | `PairBond`（长期/季节性/短期、状态机、一对多、死亡终止） | 已实现 | `social/bond.rs`、`social/phase.rs` |
| 3 | `ReproductionEvent`（每繁殖批一条，与出生档案分层） | 已实现 | `social/reproduction_event.rs` |
| 4 | 共同居住：`Aggregation` + 家域窗口 + 窗口证据晋升 | 已实现 | `social/residence.rs` |
| 5 | `CareRelationship`（亲代/非亲代，成本入能量账） | 已实现 | `social/care.rs`、`phase.rs::settle_care` |
| 6 | `SocialUnit` / `SocialMembership`（有效期、加入/离开/解散） | 已实现 | `social/unit.rs` |
| 7 | 关系读路径（bridge/runtime/headless 报告） | 已实现 | `cv-bridge/src/social.rs`、`Query::Social`、`SocialReport` |
| 8 | 快照 v6 + 迁移 + 哈希 + 版本递增 | 已实现 | `snapshot.rs`、`version.rs`（ADR-0034） |
| 9 | 配置 `stage5a` | 已实现 | `cv-config/src/stage5a.rs`、`config/stage5a_baseline.json` |
| 10 | 证据与测试 | 已实现 | 本目录 + 各 `stage5a_*` 测试 |

**不做**（沿用计划）：迁徙/纪元（Stage 5B）、UI 社会面板（`launch_info.social = "not_exposed"`）、
遗传排他、风险成本、群体分裂/融合、P3 机制。

## 2. 版本与兼容

| 常量 | 旧值 | 新值 |
|---|---|---|
| `SIM_VERSION` | `0.3.0-stage3` | `0.4.0-stage5a` |
| `SCHEMA_VERSION` | 3 | 4 |
| `SNAPSHOT_FORMAT_VERSION` | 5 | 6 |
| `SOCIAL_SCHEMA_VERSION` / `SOCIAL_TRAIT_SCHEMA_VERSION` | — | 1 / 1 |

- `config/stage1~4_baseline.json` 只改版本头两行（参数数值零改动），
  否则版本门禁会让全部旧基线过期（S5A-Q1 已确认）。
- **旧证据哈希不再逐位复现**：`full_state_hash` 含 `config.sim_version` 且新增社会状态。
  这是语义版本变更的**预期结果**，Stage 1–4 报告与 artifacts 未回填、未改写。
- v2–v5 快照可读：缺失 `social` 段 → 空社会注册表（`enabled=false`），不补造关系；
  恢复时补齐新增 `RngStreamId::Social` 子流（否则按索引取流会越界）。

## 3. 测试结果

- `cargo test --workspace`：全部通过（Stage 1–4 既有测试保持通过）。
- Stage 5A 新增：
  - `cv-world/tests/stage5a_social.rs`（6 项）：语义分离、配偶策略空间、
    单次靠近 vs 稳定共居、照料成本与账本闭合、死亡终止无悬空引用、社会状态参与哈希。
  - `cv-world/tests/stage5a_snapshot.rs`（3 项）：v6 往返、分批推进一致、
    v5 旧档迁移为空社会注册表 + RNG 补流。
  - `cv-bridge/tests/stage5a_social.rs`（3 项）：DTO 口径字段、未启用显式、
    未知个体返回 `None`。
  - `cv-runtime/tests/stage5a_social.rs`（3 项）：配置/查询往返、只读与耗时、
    缺少 `social` 段被拒绝。
  - `cv-config` 单测（6 项）：基线默认一致、Stage 4 段不变、版本声明、
    未知键/阈值单调/缺失性状区间被拒绝。

## 4. 证据文件

- `artifacts/stage5a_evidence.json`（seed=55_001 等，debug）：
  语义分离、关系/群体统计、照料成本与账本、窗口口径、策略矩阵、
  确定性、快照续跑、性能对照。
- `artifacts/stage5a_headless_report.json`：Headless 端到端报告
  （`--config config/stage5a_baseline.json`，300 Tick），含 `social` 段；
  该跑测刻意用 100 个体/300 Tick，POP/PERF 门禁 FAIL 属参数选择，不是回归失败。

本轮关键数值（debug）：

| 指标 | 值 |
|---|---|
| 亲子边 / 出生档案推导边 | 2,710 / 2,710（`no_pseudo_parent_edges=true`） |
| 繁殖事件（每批一条） | 1,355，其中无纽带引用 1,355（社会纽带不是繁殖前提） |
| 纽带 | 283（bonded 173 / dissolved 110；seasonal 270 / short_term 13） |
| 纽带终结原因 | 全部 `partner_death`（110） |
| 社会单元 / 成员 | 88 / 176（活跃 172），`dangling_memberships=0` |
| 活跃纽带/照料含死亡成员 | 0 / 0 |
| 照料 | 1,255 条（全部亲代照料），累计转移能 8.208、耗散 2.067 |
| 照料时间成本 | time_ticks=496,800、food_opportunity_lost=496,800；`risk_supported=false` |
| 账本 | 违规 0；C/N/P/E/水残差 1.19e-7 / 0 / 3.6e-12 / 8.2e-9 / 0，`passes=true` |
| 窗口 | 960..1200，样本 1,402，活体 228，覆盖率 `complete` |
| 策略矩阵 | exclusive:125（长期, max 1）；seasonal:206（max 2）；network:290（短期, max 3） |
| 确定性 | 哈希/社会状态/事件序列全部相等 |
| 快照续跑 | v6；快照哈希 `a65995f2a1cd8704`，续跑后哈希与社会状态一致 |

> 策略矩阵只描述结构差异，**不排序优劣**（`worth_ranking=false`）。

## 5. 性能

命令：

```bash
cargo test -p cv-world --test stage5a_perf -- --ignored --nocapture
cargo test --release -p cv-world --test stage5a_perf -- --ignored --nocapture
```

5,000 个体 / 128×128（debug 与 release 各 300 Tick 采样，60 Tick 预热）：

| 构建 | 社会关闭 p50/p95 | 社会开启 p50/p95 | 增量 p95 |
|---|---|---|---|
| release | 6.55 / 7.09 ms | 9.92 / 11.41 ms | +4.32 ms |
| debug | 8.65 / 12.90 ms | 16.32 / 35.14 ms | 噪声较大，仅作参考 |

- release 下社会开启仍满足 PERF-001 的 p95 ≤ 16.7 ms；100x/6,000 Tick/s 目标未验证。
- **不是每 Tick 全量历史扫描**：窗口内 `candidates_evaluated (5,400) ≤ samples (10,328)`，
  且候选数由 `id % interval` 交错采样决定；活跃纽带/照料使用派生索引，
  结算只遍历活跃项，不扫描已解除关系。
- 性能测试中的 debug 归因测量受机器噪声影响，未作为结论使用。

## 6. 口径与限制

- 社会关系是模拟状态：进入 `full_state_hash`、快照 v6 与分支；
  逐 Tick `tick_fingerprint` 不含社会注册表（避免 O(关系数) 扫描），
  确定性由 `full_state_hash` + 窗口计数 + 事件播报保证（ADR-0034）。
- 三种繁殖计数口径（每子代 / 每批 / 每尝试）在 DTO 与报告中带 `count_basis`，禁止相加。
- 照料风险成本未建模（`risk_ticks=0, risk_supported=false`）；
  时间成本以行为冷却表达，不重复扣资源。
- 社会性状表达是原型线性折算（年龄 0.5→1.0、健康 0.5→1.0），不宣称现实遗传率。
- 未覆盖项见 `docs/stage-5a-open-issues.md`（长跑内存、参数校准、release 长跑、UI）。

## 7. 生成方式

```bash
cargo test -p cv-runtime --test stage5a_evidence -- --ignored --nocapture
```
