# ADR-0026 昼夜与季节：Tick 的纯函数环境乘子

- 状态：已采纳（Stage 3 批次 2）
- 相关：ADR-0009（Tick 相位）、ADR-0012（环境场分层）、PRD §4.2-1、CAL-001/002

## 决策

1. 昼夜与季节只由 `tick` 与参数计算（`env/dynamic.rs::sample`），**不持有状态、不消耗 RNG**。
   因此存档恢复不跳时：恢复后的 Tick 直接得到与不间断推进相同的光照/温度偏移。
2. 输出为**乘子与偏移**，静态派生数组（`temperature` / `light` / `moisture`）不改写；
   动态层单独存放（`ambient_temperature` / `ambient_light` / `ambient_moisture`），进快照。
3. 生态读取路径改用动态访问器（`ambient_*_at`）；静态访问器保留给地图/验收对照。
4. 时间约定：`t_of_day = 0` 为午夜，正午为半个模拟日；`ticks_per_sim_day` 取自
   `WorldConfig.time_profile`（CAL-001），不在 `diel` 段重复定义。
5. `CAL-002` 每模拟年天数未校准：`season.days_per_year = 96` 是**原型默认**，
   报告与 UI 必须标注「原型默认，待校准」。

## 后果

- 动态环境由 `simulation_profile.dynamic_environment` 门控；默认关闭时 Stage 0–2 语义不变。
- 首 Tick 一致性：构建时按 Tick 0 应用一次天体采样，避免「静态初值 → 午夜值」跳变。

## 验证

- 单元：`env::dynamic::tests`（午夜/正午、跨日连续、年周期重复、温度连续）。
- 集成：`crates/cv-world/tests/stage3_environment.rs`。
