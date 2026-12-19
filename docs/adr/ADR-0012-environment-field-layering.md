# ADR-0012：环境场的静态派生分层

- 状态：已采纳
- 日期：2026-12-19
- 相关需求：Stage 1「生产者固碳受温度/水分/最小限制因子约束」

## 背景

Stage 1 需要一个环境场，提供温度、光照、水分，供生产者固碳与代谢适宜度使用。
Stage 2 之后才会引入昼夜、季节、动态天气（`SimulationProfile.dynamic_environment`）。

问题：环境量应该存成独立模拟状态，还是从地理派生？

## 决策

**分层**：

1. **静态派生层**（Stage 1 唯一实现）：温度 / 光照 / 水分由 `Geography`
   （高程、纬度、地形类型、水体标记）确定性计算，不占独立可变状态。
   每次需要时按格计算，或在世界构建时算一次缓存；二者结果必须位相同。
2. **动态层**（Stage 2+）：昼夜/季节/天气作为**乘子**叠加在静态派生层之上。
   届时新增 `dynamic_environment` 状态，但静态层公式不变。

公式（参数见 `config/stage1_baseline.json` → `ecology.environment_field`）：

```
归一化纬度项 lat(y) = |2y/H − 1|          // 0 = 赤道，1 = 极地
temperature = base_temperature + latitude_temperature_gradient × (1 − lat) − elevation_lapse_rate × elevation
light       = base_light × (1 − latitude_light_gradient × lat)
moisture    = 按 TerrainType 查表
```

水分查表：`ocean 1.0 / lake 0.9 / river 0.9 / plains 0.6 / hills 0.45 / mountains 0.3`。

## 理由

- Stage 1 的验收指标里没有「环境随时间变化」，把环境量变成可变状态只会增加
  快照体积与不确定性面，却不带来任何 Stage 1 能力。
- 派生而非存储，保证「同 `Geography` + 同参数 ⇒ 同环境场」，可被指纹覆盖验证。
- Stage 2 的昼夜/季节天然是乘子（`× diurnal_factor × seasonal_factor`），
  与分层设计兼容，不需要重写公式。

## 后果

- 环境场**不进入** `full_state_hash` 的独立状态集合，但 `Geography` 与参数进入，
  因此环境场仍然是确定性的、可复现的。
- 若未来需要「地形被生物改造」（Stage 3+），改造后的地形必须进入显式状态，
  不能再当静态派生层。届时需要新增 ADR。
- 温度单位是**归一化模拟温度**，不映射摄氏度；报告中必须标注这一点（沿用
  Stage 0 的「游戏时间不映射地质年代」同类约定）。
