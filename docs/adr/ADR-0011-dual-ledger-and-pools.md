# ADR-0011：双账本与资源池模型

- 状态：已采纳
- 日期：2026-12-19
- 相关需求：Stage 1「能量与 C/N/P」、LEDGER-001 – 006

## 背景

需求有三个容易互相污染的量：

1. **能量**（焦耳当量的归一化单位）
2. **干物质质量**（`body_mass`）
3. **元素分账**（C / N / P）

如果用一个「资源」数轴同时表示它们，就会出现「能量折算成质量再折算回能量」
的隐式汇率，账本残差将永远对不上，而且无法判断到底是哪一类量在泄漏。

## 决策

**能量与质量不互换**，C/N/P 是干物质的**内部分账**，不是并列的质量项。

### 池清单

| 池 | 位置 | 单位 | 说明 |
|---|---|---|---|
| `atmosphere.co2_c` | 全局单值 | C 质量 | 大气碳库 |
| `available_n` / `available_p` | 逐格 | N / P 质量 | 可利用养分 |
| `detritus_c/n/p` | 逐格 | C / N / P 质量 | 碎屑三元素分账 |
| `element_c/n/p` | 逐个体 | C / N / P 质量 | 活体三元素分账 |
| `energy_reserve` | 逐个体 | 能量 | 可动用能量储备 |
| `metabolic_dissipation` | 全局累计 | 能量 | 呼吸/死亡耗散（不可回收） |

### 三条硬约束

1. `body_mass` 是干物质**总量**。`element_c + element_n + element_p ≠ body_mass`
   是正常的：C/N/P 是同一份干物质的成分分析，不是三个可相加的仓库。
   三者按 `n_per_c` / `p_per_c` 与 C 挂钩：
   `element_n = element_c × n_per_c`，`element_p = element_c × p_per_c`。
2. `water_store` 独立于 `body_mass`，不计入干物质。
3. `energy_reserve` 不是质量，**不得**折算进 `body_mass`；死亡时储备能量全额
   计入 `metabolic_dissipation`，体现「能量不可无损回收」。

### 账本结构

```rust
pub struct ElementLedger {
    pub initial: ElementTotals,
    pub external_input: ElementTotals,   // 仅安全网，显式登记
    pub dissipation: f64,                // 能量耗散（能量账本）
    pub current: ElementTotals,
}
```

每类量（E / C / N / P）独立结算：

```
residual = (期末库存 + 已耗散 + 已迁出) − (期初库存 + 外部输入 + 内部生成)
relative = abs(residual) / max(abs(total_input), abs(total_initial), eps)
```

**呼吸与矿化是内部转移**，不是外部输出：

- 能量：活体 `energy_reserve` → `metabolic_dissipation`（同一本能量账）
- 碳：活体 `element_c` → `atmosphere.co2_c`（同一本碳账）

因此它们出现在「期末库存」里，不出现在「已迁出」里。

### 负库存

`LEDGER-006`：任一资源池出现 `< 0` 的次数必须为 0。
**不得静默截断**。所有取用路径统一走「可支付上限」检查：

```rust
let take = requested.min(pool);
pool -= take;
// 并把 take 记入账本流水
```

`min` 之后必须断言 `pool >= 0`，出现负值立即 panic 或返回错误，
而不是靠 `max(0.0)` 掩盖——后者会让残差凭空消失。

## 理由

- 三本账分开记，残差报告才能指出「是能量漏了还是 N 漏了」。
- 显式 `external_input` 让「安全网是否开启」成为可审计的开关，
  杜绝「系统暗中补资源」这类无法在报告里发现的作弊。

## 后果

- 每个个体保存 3 个元素量 + 1 个能量储备 + 1 个水量，共 5 个 f64，
  5000 个体时约 200 KB，可接受。
- 环境场逐格保存 2 个可利用养分池 + 3 个碎屑池，128×128 时约 640 KB，
  快照体积会显著上升（Stage 0 快照 946 KB → Stage 1 预计 2–3 MB）。
- 任何新增资源都必须先在本 ADR 的池清单里登记，并说明归属哪本账。
