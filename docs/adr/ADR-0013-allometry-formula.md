# ADR-0013：异速联动公式与系数集中化

- 状态：已采纳
- 日期：2026-12-19
- 相关需求：Stage 1「Genome v0 冻结 + 异速联动（§2.1/§2.2）」

## 背景

机制规格书 §2.2 要求体长、体重、维持代谢、移动成本之间存在**联动关系**，
且「系数、指数与适用范围」由参数手册集中维护。Stage 0 的 `GenomeV0` 只有性状，
没有任何「性状 → 表现型」的推导，也没有系数容器。

风险：把这些公式写进生态过程模块，会出现两处 0.75、三处 2.5 的魔数，
改一个数要全仓搜索，且无法在报告中说明「用的是哪套系数」。

## 决策

1. 在 `cv-core::allometry` 定义 [`AllometryCoefficients`]（6 个字段）与
   [`PhenotypeDerived`]（4 个派生量），以及唯一推导入口 `derive(traits, env_factor)`。
2. 公式固定为：

```
body_length      = base_length × body_scale
body_mass        = mass_coefficient × body_length ^ mass_exponent
body_mass_factor = body_mass / reference_mass
maintenance_E    = metabolic_coefficient × body_mass ^ metabolic_exponent
                   × maintenance_rate × environment_factor
movement_cost_E  = distance × body_mass_factor × movement_cost_factor / movement_efficiency
```

3. `reference_mass = mass_coefficient × base_length ^ mass_exponent`，即
   `body_scale = 1.0` 的标准个体干重。这样 `body_scale = 1.0` 时
   `body_mass_factor = 1.0`，移动成本的量纲可以直接由 `movement_cost_factor` 校准。
4. 系数默认值集中在 `config/stage1_baseline.json` → `allometry` 段，
   并标记 `pending_calibration: true`。

### 探索值

| 系数 | 值 |
|---|---|
| `base_length` | 10.0 SBL |
| `mass_coefficient` | 0.02 |
| `mass_exponent` | 2.5 |
| `metabolic_coefficient` | 0.015 |
| `metabolic_exponent` | 0.75 |
| `movement_cost_factor` | 1.0 |

## 理由

- 公式与系数放进 `cv-core`（无状态纯函数），`cv-world` 只调用，不复制。
  这样任何模块拿到的 `maintenance_e` 都来自同一处。
- `environment_factor` 只乘在 `maintenance_E` 上，**不改变**体长/质量。
  结构性状是基因型的函数，环境只调制代谢速率——这条边界必须显式，
  否则「环境变差导致个体变小」会变成隐式质量问题。
- `mass_exponent = 2.5` 与 `metabolic_exponent = 0.75` 是经典的尺度关系量级，
  但**未在本项目校准**，只能作为探索起点。报告必须标注。

## 后果

- 所有需要「体重/代谢率」的地方必须调用 `derive()`，不得自行 `powf`。
- 系数改动会让历史快照的派生量不一致。由于派生量不持久化（见 ADR-0002 的
  「派生缓存不写入」原则），旧快照加载后会用**新系数**重算，因此
  **系数属于版本语义的一部分**，改动必须递增 `SIM_VERSION`。
- 若后续引入「体型影响感知范围」等更多联动，应扩充 `PhenotypeDerived`，
  而不是在调用点拼装。
