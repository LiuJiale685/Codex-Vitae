# ADR-0009：Tick 阶段顺序与运行控制层分离

- 状态：已采纳
- 日期：2026-12-18
- 相关需求：Stage 0「Tick 调度器」

## 背景

要求：全世界统一 Tick、1 Tick = 1 模拟分钟、暂停不推进、单步精确 1 Tick、
**时间倍率属于运行控制层不改变模拟规则**、相同输入下事件顺序必须确定。

## 决策

1. **阶段顺序冻结**，定义在 `TickPhase::ALL`：

```
TickBegin → Environment → Life → Ecology → TickEnd
```

   Stage 0 中 `Environment` / `Life` / `Ecology` / `TickEnd` 是**显式空实现**
   （函数存在、被调用、内部无逻辑），而不是「不存在」。这样 Stage 1 填充逻辑时
   不会改变既有阶段顺序，也不会让已生成的指纹链语义突变。

2. **运行控制与模拟规则分离**：

```rust
pub struct RunControl {
    pub paused: bool,
    pub speed_multiplier: f64,   // 仅决定每帧推进多少 Tick
}
```

   - `ticks_for_frame()` 把倍率换算成「这一帧要推进多少 Tick」，1x = 60 Tick/s。
   - `advance(n)` 与 `step_once()` **完全忽略** `speed_multiplier`。
   - 因此倍率不可能改变任何一个 Tick 内部的事件顺序或结果。

3. **暂停语义显式化**：暂停时 `advance(n)` 返回
   `AdvanceOutcome { advanced: 0, skipped_due_to_pause: true }`，
   而不是静默返回 0 —— CLI 与测试可据此断言。

4. **确定性链**：每 Tick 计算 `tick_fingerprint`（覆盖 Tick 号、RNG 各子流状态指纹、
   ID 分配器水位、探针位置/ID 摘要），再串成 `rollup_chain`。
   该链与「连续运行 vs 中断恢复」对照比对，是确定性验收的直接证据。

## 理由

- 冻结阶段顺序 + 空实现，是让 Stage 1「只填肉不换骨架」的唯一可靠做法。
- 倍率如果参与 `advance`，就会出现「4x 下物理步长变化」的经典 bug；分离后
  不存在这条路径。
- `tick_fingerprint` 只覆盖最小状态集，不做全网格遍历，避免 100,000 Tick ×
  131,072 格的 O(n²) 开销（实测 100k Tick 在 1.0 s 量级，见 `reports/stage-0/`）。

## 后果

- 新增阶段必须追加在 `TickEnd` 之前并递增相关版本号，否则指纹链语义漂移。
- `RunControl` 属于 UI/CLI 层可直接改写的状态，**不得**参与快照的模拟状态哈希
  （否则「暂停一下再恢复」会被误判为非确定性）。当前实现已按此处理。
