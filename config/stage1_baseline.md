# Codex Vitae — Stage 1 基线参数（集中管理，禁止散落硬编码）

本文件是 Stage 1「最小生态闭环与身份历史」的参数权威来源。
Stage 0 的尺度常量与地理参数继续沿用 [`stage0_baseline.md`](stage0_baseline.md)，
本文件只补充 Stage 1 新增的基因组、异速、生活史、种群、生态、安全网与账本参数。

规则：**代码默认值必须与本表一致**。任何偏离必须先改本文件，再改代码，并在
`docs/adr/` 记录决策。结构化版本见 [`stage1_baseline.json`](stage1_baseline.json)。

加载器对根节点与所有嵌套段执行**未知键拒绝**：拼错的键不会被静默忽略。
本文件列出的每一段（`world`/`generation`/`run_control`/`genome`/`allometry`/
`life_history`/`population`/`ecology`/`safety_net`/`ledger`/`scheduler`）都实际
参与世界构建或校验，不存在「写了但不生效」的参数。

## 0. 版本

| 键 | 值 | 说明 |
|---|---|---|
| `sim_version` | `0.2.0-stage1` | Stage 1 模拟内核 |
| `schema_version` | 2 | 快照 schema 升级（新增环境场/个体/档案/事件/账本/分支） |
| `generation_version` | 1 | 地理生成算法未变 |

版本号以 `cv-core::version` 的编译期常量为唯一事实源（ADR-0019）。本表与
`stage1_baseline.json` 中的版本字段是**断言**：加载时会逐项校验，不一致直接报错，
不允许用配置覆盖版本。

## 1. 基因组参数（GEN-001 – GEN-011）

### 1.1 已由文档给出默认值

| ID | 性状 | 默认 | 范围 |
|---|---|---|---|
| GEN-001 | `body_scale` | 1.0 | 0.5 – 3.0 |
| GEN-002 | `maintenance_rate` | 1.0 | — |
| GEN-003 | `activity_power` | 1.0 | — |
| GEN-004 | `movement_efficiency` | 1.0 | > 0 |
| GEN-005 | `perception_range` | 5.0 (SBL) | ≥ 1.0 |
| GEN-006 | `water_retention` | 0.5 | 0 – 1 |
| GEN-009 | `reproductive_investment` | 0.2 | 0 – 1 |

### 1.2 待校准（原型探索值，报告中必须标注 `pending_calibration`）

| ID | 性状 | 探索值 | 说明 |
|---|---|---|---|
| GEN-007 | `thermal_optimum` | 1.0 | 模拟温度单位；无校准实验 |
| GEN-008 | `thermal_tolerance` | 0.35 | 模拟温差 |
| GEN-010 | `mutation_rate` | 0.01 | 每次遗传更新的突变概率 |
| GEN-011 | `mutation_sigma` | 0.05 | 按性状归一化的标准差 |

参数手册明确禁止把这些值说成「真实默认值」；`reports/stage-1/` 必须原样标注。

### 1.3 突变钳制区间

突变后必须落入物理可行区间，超出则钳制（不是丢弃，保证突变生效可观察）：

```json
"body_scale": [0.5, 3.0], "maintenance_rate": [0.5, 2.0],
"activity_power": [0.5, 2.0], "movement_efficiency": [0.5, 1.5],
"perception_range": [1.0, 20.0], "water_retention": [0.0, 1.0],
"thermal_optimum": [0.0, 2.0], "thermal_tolerance": [0.05, 1.0],
"reproductive_investment": [0.05, 0.5]
```

## 2. 异速联动（§2.2）

```
body_length     = base_length × body_scale
body_mass       = mass_coefficient × body_length ^ mass_exponent
maintenance_E   = metabolic_coefficient × body_mass ^ metabolic_exponent × maintenance_rate × env_factor
movement_cost_E = distance × body_mass_factor × movement_cost_factor / movement_efficiency
body_mass_factor = body_mass / reference_mass
reference_mass  = mass_coefficient × base_length ^ mass_exponent
```

| 系数 | 探索值 | 待校准 |
|---|---|---|
| `base_length` | 10.0 SBL | 是 |
| `mass_coefficient` | 0.02 | 是 |
| `mass_exponent` | 2.5 | 是 |
| `metabolic_coefficient` | 0.015 | 是 |
| `metabolic_exponent` | 0.75 | 是 |
| `movement_cost_factor` | 1.0 | 是 |

系数集中在 `cv_core::AllometryCoefficients`，公式内**不得**出现魔数。

## 3. 生活史参数（LIFE-001 – LIFE-004）

| ID | 参数 | 值 | 换算 |
|---|---|---|---|
| LIFE-001 | 成熟年龄 | 2 模拟日 | 2880 Tick |
| LIFE-002 | 预期寿命 | 12 模拟日 | 17280 Tick |
| LIFE-003 | 繁殖间隔 | 1 模拟日 | 1440 Tick |
| LIFE-004 | 单次后代数上限 | 2 | — |

这些是**原型参数**，不是遗传性状。

## 4. 初始种群（POP-002）

| 键 | 值 |
|---|---|
| `initial_count` | 500（可配） |
| `max_count` | 5000（POP-001 硬上限） |

配比（最大余数法分配，保证总数精确）：

| 原型 | ID | 权重 | 500 个体时数量 |
|---|---|---|---|
| 快速生长生产者 | ARCH-01 | 0.40 | 200 |
| 保水耐受生产者 | ARCH-02 | 0.15 | 75 |
| 小型初级消费者 | ARCH-03 | 0.25 | 125 |
| 碎屑利用者 | ARCH-04 | 0.15 | 75 |
| 机会型消费者 | ARCH-05 | 0.05 | 25 |

## 5. 生态过程参数（全部待校准）

### 5.1 化学计量

| 键 | 值 | 说明 |
|---|---|---|
| `n_per_c` | 0.15 | 干物质中 N/C 比 |
| `p_per_c` | 0.02 | 干物质中 P/C 比 |

C/N/P 是**干物质内部分账**，三者不得相加当质量，也不得与 `body_mass` 重复计入。

### 5.2 能量密度（能量质量不互换）

| 键 | 值 | 说明 |
|---|---|---|
| `living_biomass` | 50.0 | 活体单位干重的能量当量 |
| `detritus` | 35.0 | 碎屑单位干重的能量当量（低于活体，体现能量耗散） |

### 5.3 环境场（静态派生量，不占独立模拟状态）

温度 = `base_temperature + latitude_gradient × (1 − |2y/H − 1|) − elevation_lapse_rate × elevation`
光照 = `base_light × (1 − latitude_light_gradient × |2y/H − 1|)`
水分按地形查表：`ocean 1.0 / lake 0.9 / river 0.9 / plains 0.6 / hills 0.45 / mountains 0.3`

### 5.4 生产者固碳

`fixation = specific_fixation_per_tick × body_mass × light_factor × water_factor × min(N_factor, P_factor)`

- `light_factor = light / (light + light_half_saturation)`
- `water_factor = max(min_water_factor, water × water_retention_normalized)`，温度按 `thermal_tolerance` 做高斯衰减
- **最小限制因子**：N、P 二者取小，任一枯竭立即限制固碳（TEST-004/005/006）

### 5.5 消费者摄取与同化

- 同化效率 0.6；未同化部分（消化损失）按 `reserve_share_of_digestive_loss` 分为
  「进入能量储备」与「进入同格碎屑」两部分，两部分之和等于消化损失（不丢失、不凭空增加）
  - 储备份额的碳随呼吸离体（储备不计入元素总量），能量按活体能量密度转入储备；
  - 碎屑份额按碎屑能量密度进入同格碎屑池；活体 50 与碎屑 35 的密度差记为耗散。
- 单 Tick 最多摄取猎物体重的 25%；猎物质量不足以支撑一场有效摄食时跳过

### 5.6 分解者矿化

- 同化效率 0.3
- 矿化 `C → atmosphere.co2_c`，`N/P → 同格可利用池`
- 未同化部分全部矿化回大气与可利用池；分解者的摄入对象是碎屑而非活体，
  因此不适用 `reserve_share_of_digestive_loss`（该键只存在于 consumer 段）
- **能量不得无损回收**：分解者只能从碎屑中获得 `detritus` 能量密度对应的能量，
  且同化效率 < 1，剩余能量以 `metabolic_dissipation` 记账

### 5.7 能量储备

| 键 | 值 |
|---|---|
| `storage_efficiency` | 0.8 |
| `starting_fraction_of_maintenance` | 5.0（初始储备 = 5 Tick 维持量） |
| `max_fraction_of_maintenance` | 200.0 |

### 5.8 死亡与分解

| 键 | 值 |
|---|---|
| `starvation_health_loss_per_tick` | 0.05 |
| `health_recovery_per_tick` | 0.02 |
| `min_viable_mass_fraction` | 0.25 |
| `death_energy_dissipation_ratio` | 1.0（死亡时储备能量全额记入耗散） |

## 6. 繁殖（R0）

| 键 | 值 |
|---|---|
| `min_energy_reserve` | 0.02（占维持量比例） |
| `min_health` | 0.5 |
| `offspring_energy_fraction` | 0.35 |
| `offspring_mass_fraction` | 0.35（单后代质量占成体目标质量的上限；实际质量取 `min(亲代投资可支撑质量, 本上限)`） |
| `sexual_partner_radius_sbl` | 50.0 |

R0 只做：有性/无性两条基础路径 + 遗传继承 + 突变。
**R1 候选搜索、R2 隔离统计、R3 杂交适合度属 P1/P2，本阶段不做。**

## 7. 资源安全网（§3.3）

| 键 | 值 |
|---|---|
| `enabled` | true |
| `c_deposition_per_tick` | 0.05 |
| `n_deposition_per_tick` | 0.0075 |
| `p_deposition_per_tick` | 0.001 |
| `deposition_target` | 逐格碎屑库 |

**必须登记为外部通量**：账本独立记 `external_input_c/n/p`，关闭后允许生态崩溃，
系统不得在任何代码路径暗中补资源。

## 8. 账本门禁

| 键 | 值 |
|---|---|
| `relative_residual_threshold` | 1e-6（LEDGER-001 – 004） |
| `epsilon` | 1e-12 |
| `check_negative_pools_every_tick` | true（LEDGER-006） |

残差口径统一为：

```
relative_residual = abs(residual) / max(abs(total_input), abs(total_initial), eps)
```

`residual = (期末库存 + 已耗散 + 已迁出) − (期初库存 + 外部输入 + 内部生成)`

呼吸与矿化是**内部转移**（能量从活体到耗散、C 从活体到大气），不算外部输出。

本段三个键全部进入世界状态：阈值与 `epsilon` 驱动逐 Tick 门禁与报告，
`check_negative_pools_every_tick=false` 时只累计负池次数、不立即中止（默认 true）。

## 9. 变更记录

| 日期 | 变更 |
|---|---|
| 2026-12-19 | 建立 Stage 1 基线；新增 genome / allometry / life_history / population / ecology / safety_net / ledger 段 |
