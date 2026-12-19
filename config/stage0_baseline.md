# Codex Vitae — Stage 0 基线参数（集中管理，禁止散落硬编码）

> **历史证据（Stage 0 归档）**
>
> 本文件与 `stage0_baseline.json` 对应 `sim_version = 0.1.0-stage0`、
> `schema_version = 1`。当前构建（Stage 1，`0.2.0-stage1 / schema 2`）会按
> 版本校验拒绝该 JSON（ADR-0019），v1 快照也会被明确拒绝（ADR-0018）。
> 当前参数请使用 [`stage1_baseline.md`](stage1_baseline.md) 与
> [`stage1_baseline.json`](stage1_baseline.json)；本文件只用于追溯 Stage 0 基线。

本文件是「参数集中管理」的唯一权威来源。代码中的默认值必须与本表一致；
任何偏离都必须先改本文件，再改代码，并在 `docs/adr/` 记录决策。

加载方式：`cv_headless::config` 模块用 `--config <path>` 载入（JSON 结构见下），
未提供时使用编译期默认值（与本文件等价）。

## 1. 尺度常量（冻结，不可配置）

| 键 | 值 | 依据 |
|---|---|---|
| `map_width` | 128 | PRD 冻结环境网格 |
| `map_height` | 128 | PRD 冻结环境网格 |
| `sbl_per_cell` | 10.0 | 1 环境格 = 10 SBL |
| `minutes_per_tick` | 1 | 1 Tick = 1 模拟分钟 |
| `ticks_per_sim_day` | 1440 | 1 模拟日 = 24 模拟时 × 60 Tick |
| `sim_days_per_year` | 未校准 | 问题清单 ISSUE-002 |

## 2. 世界生成参数

```json
{
  "seed": 12345,
  "land_ratio": 0.45,
  "relief_scale": 1.0,
  "landmass_style": "continental",
  "generation_version": 1,
  "river_accumulation_threshold": 24.0,
  "lake_min_area_cells": 6,
  "noise_octaves": 6
}
```

| 参数 | 默认 | 含义 |
|---|---|---|
| `land_ratio` | 0.45 | 目标陆地比例，由「排序取分位定海平面」精确实现 |
| `relief_scale` | 1.0 | 地形起伏幅度倍率 |
| `landmass_style` | continental | `continental` / `archipelago` / `highland` |
| `river_accumulation_threshold` | 24.0 | 判定为河道的最小汇流累积（格） |
| `lake_min_area_cells` | 6 | 判定为湖泊的最小洼地面积（格） |
| `noise_octaves` | 6 | fBm 八度数，1–12 |

## 3. 地理质量阈值（GEO-001 – GEO-009）

| ID | 判定 | 阈值 |
|---|---|---|
| GEO-001 | 陆地比例 | \|land_ratio − 目标\| ≤ 0.06 |
| GEO-002 | 最大陆块占比 | ≥ 0.55 |
| GEO-003 | 海岸粗糙度 | ≥ 0.35 |
| GEO-004 | 河道 downhill 比 | ≥ 0.999 |
| GEO-005 | 湖泊洼地匹配率 | = 1.0 |
| GEO-006 | 平原+丘陵+山地占陆地 | ≥ 0.5 |
| GEO-007 | 河流最大落差 | > 0.05 |
| GEO-008 | 高程标准差 | ≥ 0.05 |
| GEO-009 | 流域出口可解析率 | ≥ 0.6 |

## 4. 运行控制参数（运行控制层，不改变模拟规则）

| 参数 | 默认 | 说明 |
|---|---|---|
| `speed_multiplier` | 1.0 | 仅决定每帧推进多少个 Tick（1x = 60 Tick/s） |
| `paused` | false | 暂停时 Tick 不推进 |

## 5. RNG 子流标识

`world_generation` / `environment` / `life_mutation` / `reproduction` / `disaster` / `experiment`

Stage 0 仅 `world_generation` 实际被消耗（且地理生成走独立整数哈希路径，不消耗它）；
其余子流已建立接口但零抽样，`reports/stage-0/` 中的报告可验证。
