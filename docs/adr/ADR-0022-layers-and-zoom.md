# ADR-0022：图层模型与四级缩放

- 状态：已采纳
- 日期：Stage 2
- 相关：PRD §3.2 / §6.1、参数手册 VIEW-001~004、ADR-0021、`cv-bridge::layers`

## 背景

PRD 收敛了六个首批图层，并要求：C/N/P 分开、温湿度可切换指标、
缩放不改变世界尺寸/采样尺度/Tick 步长。Stage 0–1 的环境场只有
温度、光照、土壤水分、可利用 N/P、大气碳、碎屑 C/N/P——**没有空气湿度**。

## 决策

### 1. 图层身份与来源

| UI 图层 | LayerId | 来源字段 | 备注 |
|---|---|---|---|
| 1 地形 | `terrain` | `Geography.terrain` | 分类格，固定 0..8 量化区间 |
| 2 温湿度 | `temperature` / `humidity` | `env.temperature_at` / 无 | 湿度返回 `not_implemented` |
| 3 土壤水分 | `soil_moisture` | `env.moisture_at` | 不是空气湿度 |
| 4 C/N/P | `carbon` / `nitrogen` / `phosphorus` | 碎屑碳 + 全局大气碳 / 可利用 N / 可利用 P | **三个独立数据源** |
| 5 功能群密度 | `producer_density` 等 | 活体位置按 `density_bins²` 聚合 | 8×8 桶，不发 16,384 格 |
| 6 事件标记 | 事件列表聚合 | `EventLog.records()` 按格计数 | 不是环境场 |

`LayerGrid` 携带 `status`、`source`、`unit`、`data_version`，UI 图例直接展示来源，
满足“数据来源可追溯”。

### 2. 空气湿度显式缺失

`humidity` 返回 `LayerStatus::NotImplemented { reason }` 与 `source = "none"`，
UI 图层按钮仍可点击（PRD 要求温湿度合并），但数值区显示
`not_implemented（引擎无空气湿度字段）`。**不**用土壤水分冒充空气湿度。

### 3. 量化与增量

- 连续场：按本层 min/max 量化到 u16（16,384 格 = 32 KB/层）。
- 分类场（地形）：固定 0..8 区间，避免单图归一化把地形类别压扁。
- 增量阈值 `bridge.layer_delta_max_ratio`（0.3）：超过则发全量；
  min/max 变化（旧值不可比）时也发全量。

### 4. 四级缩放

缩放只改变视野（相机 span），不改变世界尺寸、Tick 步长、采样网格：

- 全球：span = 128 格（VIEW-001）；
- 区域：span = 32 格（VIEW-002）；
- 生境：span = 12 格（VIEW-003，允许 4–16）；
- 个体：span = max(40, 2 × 感知半径 × 2) SBL，并居中到选中个体（VIEW-004）。

这些值全部来自 `config/stage2_baseline.json → ui.zoom`，前端不写死；
`validate()` 校验 `global_cells == map_width`、`habitat_cells ∈ [4,16]`。

## 后果

- 缩放到个体级只是相机变换 + 选择高亮，模拟 LOD 不因镜头改变（PRD §3.2）。
- 新增图层必须同时定义 `LayerId`、`ui_layer()` 分组、来源字符串与单测，
  否则 `ui-002` 证据里会出现 `source` 缺失。
