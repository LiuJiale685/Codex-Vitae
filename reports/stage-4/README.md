# Stage 4 实测与验收报告（P1 个体观察）

> 运行环境：Windows / Rust `stable-x86_64-pc-windows-gnu`（`D:\rustlang`），
> 构建装配见 `docs/stage-4-plan.md`。所有数值除标注「冻结」外均为**原型默认**。
> 证据为 **debug** 构建实测；release 长跑与 UI 截图证据尚未采集（见 §5）。

## 1. 交付范围

| # | 交付 | 状态 | 证据 |
|---|---|---|---|
| 1 | 只读附身（设置/解除、镜头跟随、个体档案） | 已实现 | `cv-world/src/possession.rs`、`EngineCommand::SetPossession`、前端观察面板 |
| 2 | 决策证据（意图/目标/感知/失败/冷却/评分摘要/原因） | 已实现 | `cv-world/src/behavior/mod.rs` 证据结构（含 `candidate_reason`）、`cv-bridge/src/possession.rs` |
| 3 | 行为证据可视化（感知圈、目标连线、意图/失败标签） | 已实现 | `app/src/worldmap.ts` `setObservation`、`app/src/main.ts` |
| 4 | 观察降速保护（提示 + 可选自动降速、实际 Tick/s、恢复跟随） | 已实现（默认只提示） | `app/src/main.ts` `updatePossessionBanner` / `updateFollowButton`、`observation` 段 |
| 5 | 证据数据通道（环形缓冲，普通个体仅聚合，死亡历史有上限） | 已实现 | `EvidenceBuffer`（默认 512 条/对象）、`MAX_DEAD_BUFFERS=8` |
| 6 | 快照与生命周期（v5 独立段、死亡保留历史、v4 旧档可读） | 已实现 | `snapshot.rs` v5、`PossessionState::mark_dead/prune_dead/detach` |
| 7 | Stage 4 配置与 launch_info 下发 | 已实现 | `config/stage4_baseline.json`、`cv-config/src/stage4.rs` |
| 8 | 回归：Stage 1–3 | 通过 | `cargo test --workspace` |

## 2. 测试结果

- `cargo test --workspace`：全部通过（Stage 1–3 既有测试保持通过）。
- Stage 4 专项（新增）：
  - `cv-world/tests/stage4_possession.rs`：7 项
    - `possession_does_not_change_world_hash_or_events`（TEST-POSS-01）
    - `chunked_advance_is_identical`（TEST-POSS-03 世界层）
    - `snapshot_resume_with_possession`（TEST-POSS-04）
    - `dead_possession_keeps_history_without_panic`（TEST-POSS-05）
    - `evidence_records_candidate_reason`（决策分支原因）
    - `detach_clears_live_evidence_buffer`（解除附身清理活体缓冲）
    - `legacy_v4_snapshot_loads_without_possession_section`（TEST-POSS-04 v4 旧档）
  - `cv-bridge/tests/stage4_possession.rs`：3 项
    - `evidence_matches_engine_state`（TEST-POSS-02）
    - `unknown_and_not_possessed_are_explicit`（TEST-POSS-02/05 边界）
    - `unobserved_live_individual_is_not_reported_as_possessed`（未附身不展示残留证据）
  - `cv-bridge` 单测 `failure_counts_use_reason_and_include_cooldown`（失败计数口径）。
  - `cv-runtime/tests/stage4_possession.rs`：3 项
    - `possession_command_and_query_roundtrip`（命令/查询/拒绝码）
    - `possession_query_is_read_only_and_cheap`（TEST-POSS-06）
    - `speed_changes_do_not_change_tick_semantics`（TEST-POSS-03 / TEST-010）
  - `cv-config`：`stage4_defaults_match_repository_baseline` 等 4 项。
- 前端：`cd app; npm run build` 通过（`tsc --noEmit && vite build`）。

## 3. 证据文件

- `artifacts/stage4_evidence.json`：附身视图、意图/原因直方图、失败类别
  `supported` 表、目标判定、只读性哈希对比、分批推进、快照续跑、查询耗时。

本轮实测（seed=12345，Stage 4 基线，debug）：

| 指标 | 值 |
|---|---|
| 附身对象 | consumer（活体） |
| 证据条数 / 容量 | 40 / 512（`complete`） |
| 意图直方图 | `feed: 40` |
| 决策结果直方图 | `held_by_hysteresis: 40` |
| 候选分支原因直方图 | `immature: 40`（解释了为何候选是 Rest 但被迟滞保持） |
| 当前评分 / 候选评分 | 1.539 / 0.039（当前 Feed 目标占优，故未切换） |
| 失败类别 | 9 类均列出；3 类 `supported=false`；本轮计数均为 0（该对象健康且处于迟滞保持） |
| 只读性 | `hash_equal=true`、`events_equal=true` |
| 分批推进 | 200 Tick 分批（1/7/13/2/600）哈希一致 |
| 快照续跑 | v5；哈希一致、证据缓冲逐条一致；v4 旧档读取已测 |
| 附身查询耗时 | 1,000 次平均 ≈ 0.13 ms（debug） |

生成方式：

```bash
cargo test -p cv-runtime --test stage4_evidence -- --ignored --nocapture
```

## 4. 口径说明

- 附身注册表与证据缓冲**不进入** `full_state_hash`（与 `identity` 同型），
  因此“附身前/后同 Tick 哈希一致”成立。
- 证据中的 `reason` 是决策结果（切换/迟滞/失败/冷却）；`candidate_reason`
  是新候选由 `choose_candidate` 分支给出的原因（如 `immature`/`sated`/`no_mate`），
  用于解释“候选想做什么、为什么没切换”。
- 证据中的 `score` 是当前生效意图的评分，`candidate_score` 是本 Tick 新候选的评分；
  未切换时两者共同解释“为什么不换目标”。
- 9 类失败按证据的 `reason` 计数（不是 `last_failure`），冷却期不会重复累计旧失败，
  `cooldown` 单独计数。
- `risk=null` 表示 `weight_risk` 未接入评分，不是 0。
- 生产者/分解者意图标 `*_not_wired`：意图已记录，但当前没有执行器消费。
- 解除附身会立即清理活体缓冲；死亡对象最多保留 8 份只读历史，超出按死亡 Tick 淘汰。
- 高倍率附身默认只提示；开启自动降速后只通过 `SetSpeed` 改推进节奏。

## 5. 未验证 / 限制

见 `docs/stage-4-open-issues.md`。重点：桌面 UI 附身交互未纳入自动化截图证据、
100,000 Tick 长跑下证据缓冲/快照体积趋势未验证（死亡历史已固定上限 8）、
自动降速体验阈值未做用户实验、Stage 3 行为遗留（风险项、生产者意图执行、
不可达失败类）未在本阶段修复。
