# Stage 5A 待决策 / 未验证 / 已知限制

> 范围：仅 Stage 5A（P2 社会生态基础）。
> 口径：只记录**未实现、未验证、需要产品裁决**的项；已实测通过的门禁见
> `reports/stage-5a/README.md`。所有社会参数均为**原型默认、待校准**。

## A. 需要产品裁决

| ID | 事项 | 当前处理 | 影响 |
|---|---|---|---|
| S5A-Q1 | 旧基线版本头是否机械更新 | 已确认：允许，仅改 `sim_version`/`schema_version` 两行 | Stage 1–4 参数数值未变；旧证据哈希不可逐位复现（语义版本变更，见 ADR-0034） |
| S5A-Q2 | `ReproductionEvent` 粒度 | 已确认：每繁殖批一条（同亲代集合同 Tick 合并） | 与 `BirthRecord`（每子代）、漏斗（每尝试）分层，报告带 `count_basis`，禁止相加 |
| S5A-Q3 | 社会性状存放位置 | 放 `Organism.social`（随种群快照/克隆） | 逐 Tick 指纹多 11 次字段写入；死亡后性状随个体移除，历史关系仍可查 |
| S5A-Q4 | 是否提供只读社会 UI | 已确认：不提供（`launch_info.social = "not_exposed"`） | 桌面端仍加载 Stage 4 基线，社会默认关闭；查询 API 已就绪 |
| S5A-Q5 | 照料默认开启导致生态曲线与 Stage 4 不可比 | 接受，默认成本保守（0.0005 E/关系/Tick） | 只允许「同参数开/关」对照，不跨阶段比较种群曲线 |
| S5A-Q6 | 社会注册表是否进入逐 Tick 指纹 | 不进入；只进 `full_state_hash`/快照/分支 | 逐 Tick 变更检测依赖窗口计数与事件播报 |
| S5A-Q7 | 关系历史保留上限 | 不设上限（规格要求历史不删除） | 长跑内存随关系数增长，未做 100k Tick 趋势验证 |
| S5A-Q8 | 社会纽带是否影响繁殖配偶选择 | 不影响（R1 选偶逻辑未改） | 社会关系与繁殖只在记录层面对接，避免扰动 Stage 1–4 生态证据 |
| S5A-Q9 | `ReproductionEvent` 是否记录失败 | 不记录；失败属 R1 漏斗 | 事件只表达成功产出，避免与漏斗重复计数 |

## B. 未实现（显式声明，不得当作已实现）

| 能力 | 状态 | 说明 |
|---|---|---|
| MigrationEpisode / 迁徙状态机 / 路线 / 掉队 | not_implemented（Stage 5B） | 性状 `migration_tendency`/`following_tendency` 仅保留字段，标 `unsupported` |
| 纪元目录 / 里程碑 / WorldProgress / IdleDigest | not_implemented（Stage 5B） | 5A 不伪造任何纪元状态 |
| `SocialUnitTransitionEvent`（分裂/融合） | not_implemented | 基础版只支持建立/加入/离开/解散，不实现分裂/融合 |
| 遗传排他（genetic exclusivity） | not_modeled | `genetic_exclusivity_modeled=false`；不得展示为「遗传单偶」 |
| 照料的风险成本 | not_modeled | 无捕食/伤害模型，`risk_ticks=0` 且 `risk_supported=false` |
| 家域几何（`home_range_ref` 多边形） | not_implemented | 家域按个体格子窗口统计，`SocialUnit.home_range_ref` 恒为 `None` |
| 社会关系事件独立持久化日志 | not_implemented | 关系事实表即历史；`EventLog` 仅播报，环形有界可被淘汰 |
| 社会 UI（关系网/伴侣/照料面板） | not_exposed | 见 S5A-Q4 |

## C. 已知限制

- 社会性状生长曲线只有「未成年 0.5 → 成熟 1.0」的线性原型表达；
  不做学习、文化传递或季节可塑性。
- 纽带类型由平均社会排他度分档（≥0.7 长期 / ≥0.35 季节性 / 其余短期），
  是策略空间的**原型映射**，不是现实分类。
- 共居晋升要求「证据跨度 ≥ `co_residence_min_ticks`」，当前以
  `window × min_windows` 近似；家域重叠用格子集合 Jaccard 近似，不是几何交集。
- 非亲代照料要求双方处于同一 `SocialUnit` 且亲和度达标；不模拟「收养」制度。
- 社会阶段与行为决策同为每 Tick 全量 `iter` 取模采样（与 Stage 3 行为层同型）；
  5,000 个体下实测见 `reports/stage-5a/README.md` 性能段。
- `SocialWindow` 为计算去重覆盖率新增 `sampled_ids`（`#[serde(default)]`，随社会段持久化），
  `SOCIAL_SCHEMA_VERSION` 仍为 1：该字段是 5A 开发期缺陷修复，带默认值可读旧档
  （旧档恢复后窗口去重集合为空，覆盖率只会偏保守）。正式发布后任何社会段字段变更
  必须按 ADR-0034 递增 `SOCIAL_SCHEMA_VERSION`。
- 关系终结优先级按 `BondEndReason::priority` 固定；同 Tick 多原因时只保留最高优先级，
  其余原因不另存。

## D. 未验证（明确声明，不写「已验证」）

- 100,000 Tick 长跑下关系/成员/照料历史的无界增长与内存趋势。
- 社会参数（SOC-001~013）的任何现实校准；本阶段全部为原型默认。
- §10.2 性能预算两项未达标：`p95 ≤ 0.5 ms` 与「相对 Stage 4 增幅 ≤ 10%」均未达成
  （release 两轮增量 p95 分别 +4.32 ms / +13.88 ms，约 +61% / +69%）。需压测后决定
  优化实现或调整目标，详见
  `reports/stage-5a/README.md` 性能段。
- 照料成本对种群长期动态的统计显著影响（需要同参数开/关长跑对照）。
- 社会关系对繁殖成功率的影响（5A 未让社会纽带参与配偶选择）。
- release 构建性能与 UI 截图证据（本阶段不提供社会 UI）。
