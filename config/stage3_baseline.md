# Stage 3 基线（`config/stage3_baseline.json`）

> 状态：Stage 3 原型基线。除标注「冻结」外，数值均为**原型默认**，不是校准后的现实常数。
> 版本字段只复述 `cv-core::version` 常量；缺失键、未知键、区间越界一律拒绝加载。

## 1. 与 Stage 2 的关系

- `world` … `runtime` 共 18 段与 `stage2_baseline.json` **逐字段相同**（解析器复用 `Stage2Baseline::from_json_with_extra`）。
- 新增根键 `dynamic_environment`：显式开启昼夜/季节/天气/水量动态环境。
- 新增 4 段：`diel`、`season`、`weather`、`water`。
- `weather.region_cells` 与 `water.region_cells` 必须一致，否则加载即报错（区域索引共用）。

## 2. 动态环境参数

| 参数 | 值 | 口径 |
|---|---|---|
| `dynamic_environment` | `true` | Stage 3 基线显式开启 |
| `diel.amplitude` | 0.35 | 昼夜温差幅度（归一化温度） |
| `diel.min_light` | 0.05 | 夜间最低光照乘子 |
| `diel.curve_exponent` | 1.5 | 日照曲线指数 |
| `season.days_per_year` | 96 | **CAL-002 未校准**，原型默认（每季 24 模拟日） |
| `season.light_amplitude` | 0.25 | 年周期光照幅度 |
| `season.temperature_amplitude` | 0.3 | 年周期温度幅度 |
| `season.phase_lag` | 0.2π | 温度相对光照的相位滞后 |
| `weather.update_interval_ticks` | 60 | 区域目标天气抽样间隔 |
| `weather.region_cells` | 8 | 区域边长（格） |
| `weather.transition_ticks` | 60 | 天气过渡时长 |
| `weather.advection_probability` | 0.45 | 邻近平流概率 |
| `weather.snow_temperature_threshold` | -0.05 | 降水转雪阈值 |
| `weather.drought_temperature_threshold` | 0.1 | 干旱倾向阈值 |
| `water.soil_capacity_per_cell` | 100.0 | 土壤储水容量（WU/格） |
| `water.initial_soil_fraction` | 0.5 | 初始土壤储水比例 |
| `water.initial_vapor_per_region` | 20000.0 | 初始区域水汽（WU） |
| `water.evaporation_rate` | 0.001 | 土壤蒸发速率 |
| `water.surface_evaporation_rate` | 0.0005 | 地表水蒸发速率 |
| `water.infiltration_rate` | 0.01 | 地表入渗速率 |
| `water.runoff_rate` | 0.02 | 径流迁移速率 |
| `water.transpiration_rate` | 1e-5 | 生产者蒸腾速率 |
| `water.drinking_rate` | 1e-4 | 消费者饮水速率 |
| `water.max_precipitation_vapor_share` | 0.01 | 单次降水可抽取水汽比例上限 |
| `water.region_cells` | 8 | 必须与 `weather.region_cells` 一致 |
| `water.boundary_exchange_per_region_tick` | 0.0 | 边界交换（默认关闭） |
| `behavior.enabled` | true | Stage 3 基线启用效用行为 |
| `behavior.decision_interval_ticks` | 15 | 个体重新评分间隔（按 id 交错） |
| `behavior.hysteresis_margin` | 0.15 | 目标切换迟滞 |
| `behavior.cooldown_base_ticks` / `cooldown_max_ticks` | 60 / 1920 | 失败指数退避与上限 |
| `behavior.weight_*` | 1.0 / 0.6 / 0.4 / 0.2 / 0.3 | 需求/收益/距离/风险/环境权重 |
| `behavior.window_ticks` / `min_sample_size` | 1440 / 30 | 行为窗口与不足样本阈值 |
| `reproduction_r1.window_ticks` / `min_sample_size` | 1440 / 30 | R1 漏斗窗口与不足样本阈值 |
| `dev_mode.enabled` | true | 启用卵/妊娠延迟育幼 |
| `dev_mode.incubation_ticks` / `gestation_ticks` | 4320 / 2880 | 孵化与妊娠时长 |
| `dev_mode.mode_switch_probability` | 1e-5 | 重组时切换发育模式（DEV-011） |
| `dev_mode.egg_min_temperature` / `egg_max_temperature` / `egg_min_moisture` | 0.2 / 1.8 / 0.15 | 卵孵化条件 |
| `dev_mode.gestation_extra_maintenance` | 1.3 | 妊娠额外维持代谢 |
| `dev_mode.sexual_archetypes` | ARCH-05 | 显式开启有性路径的原型（其余保持无性） |
| `dev_mode.viviparity_archetypes` | ARCH-05 | 初始为胎生的原型（其余卵生） |
| `disaster.enabled` / `eval_interval_ticks` | true / 120 | 区域灾害评估 |
| `disaster.min_duration_ticks` / 各阶段时长 | 720 / 60 | 五阶段状态机 |
| `disaster.max_active` / `trigger_probability` | 2 / 0.02 | 并发上限与触发概率 |
| `broadcast.max_items` / 崩溃/恢复比例 | 512 / 0.5 / 0.25 | 播报有界与阈值（阈值判定待接入） |
| `contour.interval` / `major_multiple` / `min_zoom` | 0.05 / 5 / region | 等高距、主等高线与最低观察级别 |

## 3. 使用方式

- 桌面观察界面默认加载本文件（`--config` 可覆盖）。
- 所有参数通过 `launch_info.stage3` 下发给前端，前端不得硬编码。
- 快照恢复后参数随快照持久化；旧档迁移时缺失段回落代码默认值并标记 `migrated_from`。
