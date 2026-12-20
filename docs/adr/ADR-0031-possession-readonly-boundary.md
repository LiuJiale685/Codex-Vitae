# ADR-0031：只读附身边界与观察元数据

- 状态：已接受（Stage 4）
- 关联：PRD §3.2/§3.3/§10.2、机制规格书 §6、ADR-0020/0021/0023

## 背景

Stage 4 要求玩家“附身”单个个体并查看决策证据。附身不得改变个体决策，
也不得提供任何 `&mut World` 通道；但它需要跨 Tick 记录证据，并在快照后继续观察。

## 决策

1. 附身是**观察元数据**，不是模拟状态：
   - 存放在 `World.possession`（`PossessionState`），与 `identity` 同型；
   - 不写入 `Organism`/`Population`，不消耗 RNG，不改变 Tick 相位与账本；
   - **不进入** `full_state_hash`，否则无法证明「附身前/后同 Tick 哈希一致」。
2. 附身通过命令设置：`EngineCommand::SetPossession { id: Option<String> }`：
   - 与 `SetWatch`/`SetFavorite` 同型，只在提交点执行；
   - 只接受当前存活个体；`None` 表示解除；
   - 不包含任何“控制/引导/修改决策”载荷，`cv-bridge` 仍只有 `&World`。
3. 个体死亡后：
   - 保留证据缓冲并记录死亡 Tick，移出观察集合；
   - 查询返回 `organism_dead` 与只读历史，不自动附身后代；
   - 每 Tick 兜底清理（遍历量 = 附身上限，默认 1）。
4. 快照：`possession` 作为**独立段**持久化（见 ADR-0032），不塞进 Stage 1 状态段。

## 后果

- 只读性可以被机器证明：同种子两个世界，一个附身，推进相同 Tick 后
  `full_state_hash` 与事件序列逐位一致（TEST-POSS-01）。
- 附身状态跨快照保留，恢复后可继续观察；旧档缺失该段时为空注册表。
- Stage 4 不新增任何“控制个体”的能力，后续有限引导必须另立 ADR 与命令类型。
