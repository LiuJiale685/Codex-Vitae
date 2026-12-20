# ADR-0028 水量账本：独立水库与通量（LEDGER-005）

- 状态：已采纳（Stage 3 批次 2）
- 相关：ADR-0011（账本）、PRD §4.2-6/§5.2、参数手册 §6.4

## 决策

1. 水量**独立分账**：`Ledger.water`（`WaterLedger`）复用 `AccountBalance::settle` 同一口径，
   阈值与 epsilon 沿用 `ledger_policy`；新增相对残差项 `water`（报告第 5 项）。
2. 水库：大气水汽（每区域）、土壤储水（逐格）、地表水（逐格）、生物体水（`water_store` 合计）。
   干物质 `body_mass = C + N + P` 不包含水，严格分账。
3. 通量（全部显式累计，`WaterFluxes`）：降水、入渗、径流、蒸发、蒸腾、饮用、边界交换、
   死亡体水回土壤。内部迁移只改分布，不改水库合计，因此残差应恒为 0。
4. 取用一律走「可支付上限」，禁止 `max(0)` 截断（LEDGER-006）；土壤/地表水为负计入负池事件。
5. 蒸发不登记能量耗散：水不是能量；报告标注「水-能量耦合未建模」。
6. 边界交换默认 0；开启时显式登记 `WaterLedger.external_input`，不得静默加水。
7. 繁殖的后代体水来自亲代 `water_store`（按可支付量分摊），不凭空生成；
   死亡个体体水回到所在格土壤/地表，保持闭合。

## 后果

- 快照体积增加逐格数组（土壤/地表/动态层），预算 ≤ +2 MB 已由实测覆盖（见 Stage 3 报告）。
- 旧档（v2/v3）没有水量状态：恢复时按静态水分派生土壤储水，并以当前库存重建
  `WaterLedger.initial`，残差从 0 开始；历史通量不伪造。

## 验证

- 单元：`water::tests`（初始派生、蒸发闭合、边界输入）。
- 集成：`stage3_environment.rs::water_ledger_stays_closed_during_dynamic_run`。
