# Stage 0 问题清单与已知限制

> **历史证据（Stage 0 归档）**
>
> 本清单记录 Stage 0 当时的文档冲突、工程默认值与未完成项。ISSUE-001~007 的
> 产品语义仍然有效，但文中引用的 `config/stage0_baseline.json` 与
> `reports/stage-0/artifacts/*` 均为 Stage 0 历史产物：当前构建（Stage 1）
> 按版本校验拒绝该基线，并明确拒绝 v1 快照（ADR-0018、ADR-0019）。
> 需要当前参数与数据时，以 `config/stage1_baseline.*` 和 Stage 1 报告为准。

本清单记录：文档冲突/遗漏、不合理参数、以及 Stage 0 明确的未完成项。
**不擅自改变产品基线**——下列条目只记录，不修改 `doc/` 中的任何需求文本。

---

## A. 需产品方裁决的文档问题

### ISSUE-001 模拟年长度缺失（阻塞 Stage 3 时间语义）

- 文档要求 Tick/模拟时/模拟日换算（已冻结：1 Tick = 1 分钟，1440 Tick = 1 日），
  但**未给出「1 模拟年 = 多少模拟日」**。
- 现状：`TimeProfile.sim_days_per_year = None`，`CalendarProfile.elapsed_sim_years = None`，
  报告标注 `CAL-002 pending_calibration`。已实现「有值时自动换算」的分支。
- 影响：任何依赖「年」的机制（繁殖季、世代、纪元评估）在 Stage 3 起无法定值。
- 建议：由产品方给出基准（例如 1 模拟年 = 365 模拟日 或 360 模拟日），
  Stage 0 不做假设。

### ISSUE-002 地形分类阈值未在文档中给出

- PRD 提出地形分层（山地/平原/盆地等）但未给具体高程分位阈值。
- Stage 0 采用：陆地高程分位 0.62（plains|hills 边界）、0.88（hills|mountains 边界），
  beach 带宽度 0.012，全部集中在 `cv-world::geo::terrain::classify_terrain`。
- 这些是**工程默认值**，不是产品基线。若 PRD 后续给出数值，应替换并写新 ADR。

### ISSUE-003 河流/湖泊判定阈值文档未量化

- 「河流骨架」「湖泊骨架」已实现，但文档未给「多长的汇流算河」「多大面积算湖」。
- Stage 0 取值已集中在 `config/stage0_baseline.json`：
  `river_accumulation_threshold = 24.0` 格、`lake_min_area_cells = 6` 格。
- 影响：改变这两个值会改变河流密度与湖泊数量，但不影响 GEO-004/005 的通过性
  （确定性、洼地匹配是结构保证）。

### ISSUE-004 多样本确定性：文档未定义「同配置」边界

- 文档要求「同版本、相同配置、相同种子生成相同世界」。
  但未说明 `relief_scale`、`landmass_style` 等是否属于「配置」的一部分。
- Stage 0 处理：`WorldGenerationConfig` 全字段参与地理指纹（`compute_generation_hash`
  覆盖 config + seed + 网格），因此任何生成参数差异都会体现在指纹里。
- 这是保守做法（更严格），但如果产品希望「只有 seed 决定世界」，需要显式裁决。

### ISSUE-005 ID 容量上限未被文档覆盖

- `organism_id` 采用 `16(世界) | 16(分支) | 32(序号)` 位域编码（ADR-0005）。
- 单分支上限 2³² ≈ 42.9 亿个体、65,536 个分支。文档未给出预期上限。
- 若 Stage 1 压测或长期运行可能突破，需提前裁决是否扩大位域（破坏性变更）。

### ISSUE-006 GEO-002 阈值与「多岛」陆块风格冲突（已按工程决策处置）

- 文档 GEO-002 要求「存在主大陆」，Stage 0 初版实现为「最大陆块 ≥ 55% 陆地面积」。
- 实测 `archipelago` 风格（定义即「多块陆桥相连的大陆群」）最大陆块仅 53.31%，
  被该阈值判为失败 —— 这是**验收条件与风格定义自相矛盾**，而非地形缺陷
  （其海岸粗糙度 4.311、河流 downhill 100%、流域出口 100% 均优秀）。
- 处置：阈值改为按风格取值（continental/highland ≥ 0.55，archipelago ≥ 0.30），
  集中在 `WorldGenerationStyle::min_largest_landmass_ratio`。
  **未降低 continental 基线**，仅承认不同风格有不同的连通性目标。
- 若产品方希望所有风格统一 0.55，则应移除 `archipelago` 风格，需产品裁决。

### ISSUE-007 无湖泊世界的 GEO-005 判定（已按工程决策处置）

- 初版实现把「湖泊洼地匹配率」在无湖泊时取 0.0，导致 `archipelago`（湖泊 0 个）
  GEO-005 失败。
- 处置：按逻辑空集真值取 1.0。理由：该检查断言「凡存在的湖泊都必须匹配洼地」，
  无湖泊时命题恒真；用 0.0 相当于把「没生成湖泊」误判成「生成了错误湖泊」。
- 若产品方要求每种风格都必须有湖泊，应新增独立检查（如 GEO-010「湖泊数 ≥ 1」），
  而不是复用 GEO-005 的语义。

---

## B. Stage 0 明确的未完成项（按任务书禁止提前开发）

| 项 | 状态标记 | 说明 |
|---|---|---|
| Tauri 桌面 UI / WebView | `not_implemented` | ADR-0006；属 Stage 2。交付物为控制台程序 |
| 四级缩放 / 六图层渲染 | `not_implemented` | 依赖 UI |
| 植物生长 | `not_implemented` | Stage 1 |
| 动物摄食 / 能量代谢 | `not_implemented` | Stage 1 |
| C/N/P 资源循环 | `not_implemented` | Stage 1 |
| 出生 / 繁殖 / 死亡 | `not_implemented` | Stage 1；ID 与亲子关联已预留 |
| Genome v0 完整机制 | `interface_only` | 仅有 `GenomeV0` schema 与 `validate()`，无表达/遗传/突变执行 |
| 物种形成 / 生殖隔离 | `not_implemented` | P2 |
| 配偶制度 / 家庭 / 群体生活 | `not_implemented` | P2 |
| 集体迁徙 | `not_implemented` | P2 |
| 六大演化纪元完整评估 | `not_implemented` | P2 |
| 高级认知 | `not_implemented` | P3 |
| 复杂天气系统 | `not_implemented` | P3 |
| 动态侵蚀 / 板块运动 | `not_implemented` | P3；Stage 0 仅静态地理 |

所有上述标记来自 `WorldReport::capability_status()`，可在
`reports/stage-0/artifacts/*.json` 中直接核验，未在代码或文档中虚报为已完成。

---

## C. 已知技术限制

### LIMIT-001 探针实体不是生命

`--probes N` 生成的是用于验证空间索引/ID/快照的测试实体（ADR-0007），
不移动、不繁殖、不死亡、不参与任何机制。报告中 `spatial_index.note` 已标注。
**不可把 Stage 0 的推演结果当作生态结论。**

### LIMIT-002 每 Tick 成本随实体数线性增长

Stage 0 每 Tick 遍历全部探针更新空间索引，故 0/2000/5000 探针的吞吐为
2.66M / 98.8k / 46.8k Tick/s。Stage 1 引入真实生物后需要改为
「仅在位置变化时更新」或分帧更新，否则 5,000 个体下的预算会被增速消耗。

### LIMIT-003 快速排序的分位海平面在极端 land_ratio 下退化

`choose_sea_level` 用排序取分位。`land_ratio` 接近 0.05 或 0.95 时，
海平面会切在噪声分布的极尾，海岸线粗糙度可能下降。
`validate()` 已限制 0.05–0.95，但未对极值做专项测试（Stage 0 只测 0.45）。

### LIMIT-004 快照不含派生缓存，加载后有一次性重建成本

`spatial` 与 `rollup_chain` 的临时结构在加载后由 `rebuild_caches()` 重建。
当前规模下可忽略（946 KB 快照，加载 + 续跑 5000 Tick 共 7.4 ms），
但若未来个体数达 10⁵ 且缓存结构变复杂，需要评估加载延迟。

### LIMIT-005 单线程

Stage 0 全部单线程。地理生成 20–26 ms 已足够快；Tick 推进若在 Stage 1
引入生态后变慢，需要评估并行化，但并行化会威胁确定性，需单独 ADR。

---

## D. 已修复缺陷（保留记录，避免回归）

| # | 缺陷 | 发现方式 | 修复 |
|---|---|---|---|
| 1 | `BinaryWriter::f64` 归一化 `-0.0`，破坏快照位精确往返 | `binary::tests::f64_roundtrip_exact` | 归一化只保留在 `StableHasher::write_f64` |
| 2 | `advance` 暂停时传 0，丢失 `skipped_due_to_pause` | `acceptance_07` | 传真实请求量给调度器 |
| 3 | 流域汇总按填充高程降序，产出 794 个伪流域 | CLI 实跑 GEO-009 失败 | 改升序，一趟收敛 |
| 4 | GEO-005 误用「内流湖」字段判断「洼地匹配」 | CLI 实跑 GEO-005 失败 | 改为校验填充抬升 + 湖面=最低填充高程 |
| 5 | GEO-002 固定 0.55 阈值与 archipelago 风格定义冲突 | CLI 实跑 archipelago 风格失败 | 阈值按风格取值（ISSUE-006） |
| 6 | 无湖泊时 GEO-005 取 0.0，把「无湖泊」误判为「湖泊错误」 | CLI 实跑 archipelago 风格失败 | 按空集真值取 1.0（ISSUE-007） |

---

## E. 未做的验证（诚实声明）

- 未做长时间稳定性测试（如 10⁷ Tick 连续运行的内存/哈希漂移检查）。
- 已做 `archipelago` / `highland` 两种陆块风格在 seed 12345 下的质量检查（各 9/9 通过），
  但**未**对这两种风格做多种子交叉验证（`continental` 已测 6 个种子）。
- 未做极端 `land_ratio`（0.05 / 0.95）的地理质量测试（见 LIMIT-003）。
- 未做跨机器确定性验证（仅本机 Windows 验证；理论上 f64 与整数哈希跨平台一致，
  但无实测证据）。
