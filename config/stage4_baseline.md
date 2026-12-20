# Stage 4 基线参数（P1 个体观察）

> 基线文件：`config/stage4_baseline.json`。
> 除标注「冻结」外均为**原型默认**，不是校准后的现实常数。
> Stage 1–3 参数与 `config/stage3_baseline.json` **逐字段相同**，本文件只追加
> `possession` / `observation` 两段；`sim_version` / `schema_version` 继续复述
> 编译期常量（Stage 4 不改变模拟语义，见 ADR-0032）。

## 1. 附身（`possession`）

| 参数ID | 名称 | 单位 | 默认 | 允许区间 | 敏感性 | 状态 |
|---|---|---|---|---|---|---|
| POSS-001 | `enabled` | 布尔 | true | — | 高 | 原型默认 |
| POSS-002 | `evidence_capacity` | 条/对象 | 512 | ≥1（推荐 256–1024） | 中（仅证据） | 原型默认（≈5.3 模拟日） |
| POSS-003 | `max_observed` | 对象数 | 1 | ≥1 | 中 | 一期 UI 只暴露 1 个 |

- 附身是只读观察元数据：不进入 `full_state_hash`，不改变决策（TEST-POSS-01）。
- 证据缓冲有界；超出淘汰最旧并累计 `dropped`（覆盖度证据，不是失败）。
- 解除附身立即清理活体缓冲；死亡对象最多保留 `MAX_DEAD_BUFFERS = 8` 份只读历史。
- 证据中的 `candidate_reason` 是 `choose_candidate` 分支原因，用于解释迟滞保持。

## 2. 观察界面（`observation`）

| 参数ID | 名称 | 单位 | 默认 | 允许区间 | 敏感性 | 状态 |
|---|---|---|---|---|---|---|
| OBS-001 | `auto_slowdown` | 布尔 | false | — | 中 | 默认只提示，不劫持倍率 |
| OBS-002 | `slowdown_speed` | 倍率 | 10.0 | 1/5/10/50/100 | 中 | 必须是合法档位 |
| OBS-003 | `slowdown_warn_speed` | 倍率 | 10.0 | 1/5/10/50/100 | 低 | 仅提示阈值 |
| OBS-004 | `follow_camera` | 布尔 | true | — | 低 | 用户拖拽后自动解除跟随 |
| OBS-005 | `query_interval_ms` | ms | 250 | ≥50 | 低（仅 UI） | 不进入模拟 |
| OBS-006 | `history_limit` | 条 | 128 | ≥1 | 低 | UI 列表上限，完整缓冲仍保留 |

## 3. 与 Stage 3 的关系

- 全部 Stage 3 段（`diel`…`contour`）从 Stage 3 基线原样复制，测试
  `stage4_stage3_sections_match_stage3_baseline` 逐项断言相等。
- 未启用「自动降速」时，UI 只在高倍率附身时显示提示；降速只通过
  `SetSpeed` 改变推进节奏，不改变 Tick 含义（TEST-POSS-03 / TEST-010）。
- 不新增任何模拟参数；风险项 `weight_risk` 仍未接入评分（Stage 3 遗留）。
