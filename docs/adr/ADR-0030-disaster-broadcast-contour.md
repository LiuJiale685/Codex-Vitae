# ADR-0030：灾害状态机、播报幂等与等高线派生

> 状态：已实施（Stage 3）。灾害阈值与等高距均为**原型默认**，未校准。

## 背景

Stage 1/2 没有区域灾害、没有世界播报，也没有地形等高线。Stage 3 需要
灾害五阶段、幂等播报与只读等高线派生。

## 决策

1. **灾害本地性**：灾害实例绑定一个天气区域（`region_cells × region_cells`），
   状态链 `Precursor → Active → Receding → Recovering → Idle`。
   每次阶段切换写 `EventKind::DisasterPhase` 事件，事实包含
   `disaster`、`phase`、`instance_id`、`region`。
2. **效果只改动态层**：热浪/寒潮改温度偏移，洪水改水分偏移，野火降光照；
   野火额外按比例燃烧碎屑：C 释放到大气、N/P 回可利用池、能量记耗散，
   保证元素与能量账闭合。静态地理与静态环境基准不被改写。
3. **播报幂等**：`BroadcastLog` 以 `(event_id, phase)` 为键从事件日志派生；
   事件被环形淘汰时播报同步移除。文案只承载「观测事实 / 待验证假设」，
   不生成因果句。家族灭绝只在 `confirmed_extinct` 时播报（沿用 Archive 四态）。
4. **等高线纯派生**：`cv_bridge::derive_contours` 读取只读高程场，
   用 Marching Squares 在格边线性插值；输出高程带、线段与地理指纹。
   不写世界状态、不进哈希、不参与决策；只在前端请求时计算。
5. **配置下发**：灾害、播报、等高线参数全部落在 `stage3_baseline.json`，
   经 `launch_info.stage3` 下发；前端不得硬编码等高距或阈值。

## 后果

- 灾害评估使用 `Disaster` RNG 子流，天气使用 `Environment` 子流，互不干扰。
- 播报条目有界（512），长跑不会线性增长。
- 等高线查询是 O(格数 × 等高线数)，只在用户请求时执行；本轮未做跨请求缓存，
  但派生本身无副作用且同参数逐位一致。
