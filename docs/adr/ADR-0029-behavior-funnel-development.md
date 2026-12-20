# ADR-0029：效用行为、R1 漏斗窗口与发育模式

> 状态：已实施（Stage 3）。数值均为**原型默认**，未校准。

## 背景

Stage 1/2 的繁殖漏斗只有 5 个计数槽位，行为目标选择直接写在消费者过程里；
Genome v0 没有发育模式，动物出生是即时的。Stage 3 需要：
行为评分与失败冷却、R1 六阶段窗口、卵生/胎生两种发育路径。

## 决策

1. **行为只决策不结算**：`behavior` 模块按 `id % decision_interval_ticks` 交错决策，
   写入 `Organism.behavior`（意图/目标/锁定/冷却/连续失败）；摄食量、固碳、呼吸与账本
   仍在原三个生态过程里。消费者在锁定 `Feed` 目标时优先朝目标移动，目标失效回退最近猎物。
2. **迟滞与冷却**：新候选必须超过当前目标 `hysteresis_margin` 才切换；失败分 9 类，
   指数退避 `min(base × 2^(n−1), max)`。普通失败只计数，不写事件。
3. **R1 漏斗窗口**：`FunnelWindow` 按 `window_ticks` 提交；样本量低于阈值时覆盖度为
   `insufficient_sample`，不把「样本不足」显示为 0。第 6 阶段用
   「窗口内出生且成熟后再次繁殖」计数，不做全历史扫描。
4. **发育模式**：`GenomeModules.development_mode ∈ {Oviparity, Viviparity}`，
   是 Genome v0 唯一新增字段。有性重组从双亲等概率继承。
   消费者/分解者的出生在 `dev_mode.enabled` 时进入 `BroodPools`：
   - 卵生：`incubation_ticks` 后孵化；温度/水分不满足则失败；
   - 胎生：`gestation_ticks` 后分娩；每 Tick 支付额外维持代谢，支付不起则终止；
   - 失败时 C/N/P 与能量进入同格碎屑、水回土壤/地表；
   - 生产者保留即时出生，单列 `external_seed`。
5. **账本口径**：育幼池中的 C/N/P、能量、水全部计入世界总量；
   能量包含「结构能 + 储备能」，孵化时结构能由体质量重新体现，避免能量账出现残差。

## 后果

- Stage 1/2 默认路径保持 `dev_mode.enabled=false`、`behavior.enabled=false`，
  旧测试与旧证据不被改写。
- Stage 3 基线显式开启两项；参数全部来自 `stage3_baseline.json` 并经 `launch_info` 下发。
- 卵被捕食仍只保留计数槽位（`hatch_fail_lost`），未引入未评审的交互仲裁。
