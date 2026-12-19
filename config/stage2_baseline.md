# Stage 2 基线参数（`config/stage2_baseline.json`）

> 版本：`0.2.0-stage1` / schema 2 / generation 1
> 说明：Stage 2 **不改变模拟语义**，因此 `sim_version` / `schema_version` 继续复述
> `cv-core::version` 常量（ADR-0019、ADR-0023）。新增内容只有观察 UI 的参数。
> 数值口径来自 `doc/04_参数与验收实验手册.md`；未在手册冻结的项标注“原型默认”。

## 1. 与 Stage 1 的关系

文件前 13 段（`world` … `scheduler`）与 `config/stage1_baseline.json` **逐字段相同**，
由测试 `stage2_stage1_sections_match_stage1_baseline` 机器校验。
Stage 1 段只能通过 `cv-config` 的同一解析器读取，不允许第二套解析逻辑。

## 2. `ui` —— 观察界面

| 键 | 默认 | 口径 |
|---|---|---|
| `refresh_hz` | 10.0 | 发布帧轮询频率；与 Tick 推进倍率**解耦** |
| `layer_refresh_hz` | 1.0 | 环境图层刷新频率；高倍率下只降刷新率，不跳结算 |
| `initial_zoom` | `global` | 启动观察级别（VIEW-001~004） |
| `initial_paused` | true | 启动即暂停：玩家先观察，再按继续 |
| `event_page_size` | 50 | 事件面板单页条数 |
| `stats_samples` | 120 | 生态统计趋势保留采样点数 |
| `zoom.global_cells` | 128 | VIEW-001 全球视野，必须等于地图宽度 |
| `zoom.region_cells` | 32 | VIEW-002 区域视野（8–64） |
| `zoom.habitat_cells` | 12 | VIEW-003 生境斑块（4–16） |
| `zoom.organism_perception_factor` | 2.0 | VIEW-004 个体视野 = 该系数 × 感知半径 |

## 3. `bridge` —— UI 数据通道

| 键 | 默认 | 口径 |
|---|---|---|
| `density_bins` | 8 | 功能群密度图层的聚合桶数（每边），必须整除 128 |
| `layer_delta_max_ratio` | 0.3 | 变化格比例低于该值发增量，否则发全量 |
| `max_organisms_per_frame` | 5000 | 单帧个体上限（POP-001 口径） |
| `event_query_limit` | 200 | 事件查询单次返回上限 |

## 4. `identity` —— 命名

| 键 | 默认 | 口径 |
|---|---|---|
| `vocabulary_id` | `cv-default-v1` | 代码内词表标识（`cv_world::identity::DEFAULT_VOCABULARY_ID`） |
| `name_digits` | 4 | 自动名序号位数（1–8） |
| `max_name_len` | 32 | 玩家改名最大字符数 |
| `number_separator` | `" "` | 词与序号之间的分隔符 |

自动名 = `{词一}·{词二}{分隔符}{序号}`，由 `organism_id` 稳定哈希派生：
同一 ID 在任何分支、任何快照恢复后都得到同一个名字；**允许重名**。
改名只追加名称历史，不改变 `organism_id`。

## 5. `pedigree` —— 族谱查询

| 键 | 默认 | 口径 |
|---|---|---|
| `default_generations` | 3 | PED-006 默认展开代数（待校准） |
| `page_size` | 64 | 单页节点数 |
| `max_nodes` | 256 | 单次查询节点硬上限（超出即 `truncated`） |

## 6. `runtime` —— 引擎线程与发布节奏

| 键 | 默认 | 口径 |
|---|---|---|
| `max_ticks_per_batch` | 600 | 单批最多推进 Tick；高倍率下缩批次而不是跳结算 |
| `tick_budget_ms` | 40 | 单个引擎迭代的 Tick 时间预算；到点让出，保证命令/查询及时处理（1–1000） |
| `command_queue_capacity` | 256 | 命令队列容量（满了返回 `queue_full`） |
| `snapshot_autosave_interval_ticks` | 20000 | 自动快照间隔；0 = 关闭 |
| `stats_sample_interval_ticks` | 60 | 统计采样间隔（1x 下约每秒一个点） |
| `publish_interval_ms` | 100 | 发布间隔（墙钟，仅影响 UI 帧） |

## 7. 未纳入本文件的项

- 空气湿度：引擎环境场没有该字段，图层 2 只显示温度，湿度显式 `not_implemented`。
- 模拟年长度：CAL-002 未校准，UI 显示“未校准”，不写入任何默认年长。
- 纪元/里程碑参数：属 Stage 5B。
