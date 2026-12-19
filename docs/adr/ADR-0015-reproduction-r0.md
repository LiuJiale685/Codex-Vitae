# ADR-0015：R0 繁殖与突变的实现边界

- 状态：已接受
- 日期：Stage 1
- 相关：ADR-0014（原型与初始种群）、机制规格书 §4.1、需求 R0

## 背景

Stage 1 要求「有性/无性两条路径条件正确，后代继承可验证」（TEST-008），
且禁止做 Stage 2 的繁殖机制（R1 局部候选搜索、接触率、配偶选择、繁殖窗口、
性别机制）。需要在「不做伪实现」与「不做 Stage 2」之间划清界线。

## 决策

### 1. 繁殖放在 `cv-world::reproduction`，不新增 crate

沿用 ADR-0010：生态内核全部在 `cv-world`。繁殖需要同时访问种群、空间索引、
ID 分配器、环境与账本，放在 `cv-world` 内部才能避免循环依赖。

### 2. 只有 R0：条件判定 + 遗传 + 突变

- **条件**（按顺序短路）：成熟 → 不在繁殖间隔 → 健康度 ≥ `min_health` →
  能量储备 ≥ `min_reserve_fraction_of_maintenance × maintenance_e`。
- **有性路径**额外要求：`genome.modules.sexual_reproduction == true`，
  且在 `mate_search_radius_sbl` 内存在**另一个**同样满足全部条件的同类型个体。
- **决不自交**：配偶必须满足 `id != self`。
- **找不到配偶就记 `no_mate` 失败，不退回无性**——静默退化会让
  TEST-008 的「两条路径条件正确」失去意义。

### 3. Genome v0 无性别字段，有性繁殖不区分雌雄

这是必须记入 open-issues 的简化：任意两个满足条件的成熟个体即可配对。
不得在报告或文档中声称「已实现性别机制」。

### 4. 遗传

- **无性**：后代基因组 = 亲代基因组克隆 + 可选突变。
- **有性**：每个连续性状独立等概率取自任一亲代；`thermal_optimum` /
  `thermal_tolerance` 在双方均已标定时取算术平均，一方为 `None` 时取另一方。
- **离散模块不重组**：`trophic_mode`、`motile`、`detritus_processing`、
  `photosynthesis` 全部继承自亲代 A。跨营养级杂交在 Stage 1 会造出
  「既是生产者又是消费者」这类无意义组合，明确不做。

### 5. 突变

- 每个连续性状独立以 `mutation_rate` 概率偏移 `N(0, sigma × 性状标称尺度)`。
- 正态样本用 Box–Muller，**只消费 `RngStream` 的 `next_f64`**，
  不引入外部随机源，同种子逐位一致。
- 偏移后按合法域夹紧（`body_scale ∈ [0.1,10]` 等），并断言
  `GenomeV0::validate()` 仍然通过——突变不能产出非法基因组。
- 温度性状为 `Option`：仅当亲代已标定值时才突变，避免把「待校准」
  变成伪造的确定值。
- **不新增 RNG 子流**：复用 `RngStreamId::Reproduction`（任务书硬约束）。

### 6. 物质与能量都是内部转移

亲代按 `reproductive_investment` 比例把自身碳（连同按化学计量配比的 N/P）
与能量储备转给后代。因此：

- 繁殖阶段**不产生任何 `external_input`**；
- 繁殖阶段**不产生额外 `dissipation`**（只有死亡与呼吸/矿化产生）；
- 断言：繁殖前后 `Population::element_totals()` 的 C/N/P 完全相等（1e-9）。

若亲代投资后剩余质量低于 `min_viable_mass_fraction × 目标质量`，
则整次繁殖被拒绝并记 `parent_would_die`，不做「先扣再死」。

### 7. 繁殖漏斗按六阶段统计，但只有三段是真实判定

`ReproductionFunnel` 保留机制规格书 §4.1 的六个槽位：

| 阶段 | Stage 1 状态 |
|---|---|
| potential_contacts | 已实现（有性路径配偶搜索命中数；无性路径恒 0） |
| eligible | 已实现（条件全通过数） |
| accepted | 已实现（Stage 1 视为恒真，仅统计） |
| conceived | **未实现**，恒 0 |
| born | 已实现（真实产出数） |
| matured_and_reproduced | **未统计**，恒 0 |

报告中必须把恒 0 的两项标注为「未实现」，不得用 0 冒充「已测量为零」。

### 8. 后代落点

亲代周围按 `offspring_dispersal_radius_sbl` 均匀半径 + 均匀角度采样，
坐标钳制到世界边界；若落在水体则退回亲代位置。这样保证：
不生成水中陆生个体，也不因为随机落点越界而丢弃后代。

### 9. 新个体本 Tick 不参与生命过程

繁殖阶段位于生产者/消费者/分解者之后、死亡之前。候选集在阶段开始时已固定，
因此本 Tick 出生的个体不会在同 Tick 内被摄食、繁殖或判定死亡。
这是可复现性的必要条件（否则结果依赖遍历顺序细节）。

## 后果

- TEST-008 可验证：两条路径条件正确、后代继承可验证（谱系与模块）。
- TEST-002 可验证：繁殖用 `Reproduction` 子流，同种子逐位一致。
- 性别机制、配偶选择、接触率模型留到 Stage 2；已在
  `docs/stage-1-open-issues.md` 记录。
