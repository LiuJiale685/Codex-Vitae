# Stage 5A（P2 社会生态基础）只读审查与实施方案

> 状态：**已实施**（B1–B7 全部落地；证据与限制见 `reports/stage-5a/` 与 `docs/stage-5a-open-issues.md`）
> 基线：`HEAD = 04a2525`（`feat(stage4): 只读附身观察、证据通道与快照 v5`），开发起点工作区干净。
> 依据：`doc/00` §4 Stage 5A / §5 / §6、`doc/01` §5.8 / §10.5、`doc/02` §6.3 / §7 / §9、
> `doc/03` §8.4、`doc/04` §10 / TEST-013~017、`doc/05` §8.1、
> `docs/stage-3-plan.md`、`docs/stage-4-plan.md`、`docs/stage-4-open-issues.md`、
> `reports/stage-4/README.md`、`docs/adr/ADR-0031/0032`。
> 口径：文中所有数值除标注「冻结」外均为**原型默认、待校准**，不是现实遗传率或校准常数。

---

## 0. 审查结论摘要

1. **基线全绿**：本轮在 `D:\rustlang` 工具链（GNU stable）下执行
   `cargo test --workspace`，8 个测试二进制全部通过，无 `FAILED`/`failures:`；
   其中 `stage3_reproduction` 单项耗时约 74 s、`stage3_environment` 约 15 s（符合任务书预期）。
2. **版本策略必须从「只升容器」改为「升语义版本」**：Stage 4 只升快照容器 v5 且
   明确不递增 `SIM_VERSION`/`SCHEMA_VERSION`（ADR-0032）。Stage 5A 新增持久化模拟状态
   （社会关系参与决策与账本），必须递增两者，否则「同版本可复现」承诺失真。
3. **版本门槛会连带影响既有基线文件**：`Stage1Baseline::from_json` 要求基线
   `sim_version`/`schema_version` 严格等于编译期常量（[lib.rs L87-L100](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-config/src/lib.rs#L87-L100)，
   ADR-0019）。递增版本后 `config/stage1~4_baseline.json` 的头两行会过期，
   必须做**只改版本号的机械对齐**（不动任何参数数值），并同步一处测试内的硬编码字符串
   （[lib.rs L727-L734](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-config/src/lib.rs#L727-L734)）。
   这是版本语义变更的预期副作用，不是「顺手改 Stage 1–4 行为」。见 §7 与待确认问题 S5A-Q1。
4. **社会关系必须放在世界级注册表，且进入 `full_state_hash`**：与 `identity`/`possession`
   的「只读元数据、不入哈希」完全相反（[world.rs L2040-L2042](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/world.rs#L2040-L2042)）。
   社会关系是模拟状态：影响照料成本、成员有效期与后续关系决策，必须入哈希、入快照、随分支。
5. **不需要新增 TickPhase**：`TickPhase::ALL` 固定 5 个且「不得重排」
   （[scheduler.rs L32-L39](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/scheduler.rs#L32-L39)）。
   社会阶段作为 `Life` 相位内的两个子钩子（繁殖前/死亡后）执行，不改相位表。
6. **繁殖侧不可直接复用现有配对逻辑**：R1 现状「邻近 + 最小 ID」选偶
   （[reproduction/mod.rs L436-L458](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/reproduction/mod.rs#L436-L458)），
   且无 `ReproductionEvent`。Stage 5A 只**旁挂记录**实际出生，不改变既有配偶选择与漏斗，
   以保住 Stage 1–4 生态证据的可解释性；`ReproductionEvent` 与 `BirthRecord` 分层记录、不重复计数（§6）。
7. **照料成本是唯一会反向影响生态的新增项**：能量在 caregivers/recipients 之间转移，
   转移余量按耗散入能量账（[ledger/mod.rs L1-L20](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/ledger/mod.rs#L1-L20)），
   总量闭合；默认参数取保守值并标注待校准，`social.enabled=false` 时与 Stage 4 完全一致。
8. **旧快照迁移有额外一处必须显式处理**：新增 `RngStreamId::Social` 会让 RNG 注册表
   从 6 条变 7 条（[rng.rs L17-L65](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-core/src/rng.rs#L17-L65)），
   而 v2–v5 快照里的 RNG 是 JSON 序列化的 6 条流
   （[snapshot.rs L90-L96](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/snapshot.rs#L90-L96)），
   恢复时按索引取流会越界。迁移必须补派生缺失子流（§7.3）。

---

## 1. 现状审查（文件 / 行号）与 Stage 5A 缺口

| 子系统 | 现状 | 关键位置 | Stage 5A 要动的地方 |
|---|---|---|---|
| 世界状态 | `World` 持有种群/环境/账本/行为/育幼/灾害/天气/水量/档案/身份/附身 | [world.rs L58-L153](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/world.rs#L58-L153) | 新增 `social: SocialState`、`social_params`、`pending_births` |
| Tick 管线 | 5 相位固定；Life 相位内 behavior→producer→consumer→decomposer→reproduction→broods→mortality | [world.rs L1215-L1274](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/world.rs#L1215-L1274)、[L1687-L1882](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/world.rs#L1687-L1882) | 在 Life 相位内加 `advance_social_pre_birth()` / `advance_social_post_birth()` 两个子钩子 |
| 行为决策 | `plan_behaviors` 交错决策、迟滞、9 类失败；确定性、无随机 | [behavior/mod.rs L587-L740](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/behavior/mod.rs#L587-L740) | 不改语义；社会阶段只读行为状态（照料期冷却） |
| 繁殖 R1 | 六阶段漏斗计数；无 `ReproductionEvent`；无社会配偶概念 | [reproduction/mod.rs L193-L252](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/reproduction/mod.rs#L193-L252)、[L396-L648](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/reproduction/mod.rs#L396-L648) | 只旁挂记录实际出生；不改漏斗口径 |
| 发育/育幼池 | 即时出生可转卵/妊娠，孵化/分娩在 `advance_broods` | [world.rs L1396-L1559](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/world.rs#L1396-L1559) | 出生列表汇总到 `pending_births`，供社会阶段建 `ReproductionEvent` |
| 出生档案 | `BirthRecord` + `ParentChildEdge` 唯一事实源；`record_birth` 原子写档案 | [archive/mod.rs L54-L104](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/archive/mod.rs#L54-L104)、[L291-L370](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/archive/mod.rs#L291-L370) | 不改；社会记录**只引用** organism_id，不写伪亲子边 |
| 死亡 | 档案/事件/空间索引移除/体水回收；附身注册表剪枝 | [world.rs L1830-L1881](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/world.rs#L1830-L1881) | 死亡列表交给社会阶段终止债券/照料/成员关系 |
| 事件日志 | 9 类 `EventKind`，有界 4096 环形 | [event/mod.rs L38-L87](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/event/mod.rs#L38-L87)、[L185-L270](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/event/mod.rs#L185-L270) | 新增 `Reproduction`/`SocialTransition` 播报类；关系历史**不以事件日志为事实源** |
| 世界哈希 | 覆盖配置/Tick/RNG/分配器/空间/种群/环境/天气/水量/行为窗口/育幼池/灾害/播报/总量/档案/事件日志 | [world.rs L1960-L2045](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/world.rs#L1960-L2045) | 新增 `social.state_hash()` 与参数；`identity`/`possession` 继续排除 |
| Tick 指纹（每 Tick） | RNG draws + 分配器 + 空间条目数 + 探针 + 种群哈希 | [world.rs L2418-L2444](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/world.rs#L2418-L2444) | 不把社会注册表放入逐 Tick 指纹（O(关系数)），见 S5A-Q6 |
| 快照 | 容器 v5；Stage1State JSON + identity 段 + possession 段；v2–v4 可迁移 | [snapshot.rs L34-L58](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/snapshot.rs#L34-L58)、[L76-L305](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/snapshot.rs#L76-L305) | v6 + `social` 段；v5 可迁移（空社会注册表） |
| 个体 | `Organism` 含身份/元素/能量/水/基因组/生活史/行为；`state_hash` 字段级 | [life/mod.rs L383-L417](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/life/mod.rs#L383-L417)、[L522-L542](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/life/mod.rs#L522-L542) | 新增 `#[serde(default)] social: SocialTraitProfile` 并入 `state_hash` |
| 配置 | 分层基线 Stage1→Stage4；缺键/未知键/一致性校验；版本只复述常量 | [stage4.rs L90-L149](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-config/src/stage4.rs#L90-L149)、[lib.rs L87-L107](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-config/src/lib.rs#L87-L107) | 新增 `stage5a.rs` + `config/stage5a_baseline.json`（Stage 4 全量 + `social`） |
| 运行时 | 查询/命令只在提交点；`Query` 枚举 | [cv-runtime/lib.rs L233-L266](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-runtime/src/lib.rs#L233-L266)、[L961-L1000](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-runtime/src/lib.rs#L961-L1000) | 新增 `Query::Social`/`Query::SocialWindow`；`build_world_stage5a` |
| 桥接 | 只读投影；个体/族谱/附身 | [cv-bridge/lib.rs L12-L46](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-bridge/src/lib.rs#L12-L46) | 新增 `social.rs` DTO（当前/历史伴侣、照料、成员、事件、窗口统计） |
| Headless | `create/run/info/snapshot/verify`；世界报告 | [cli.rs L18-L55](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-headless/src/cli.rs#L18-L55)、[commands.rs L88-L245](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-headless/src/commands.rs#L88-L245) | 报告新增 `social` 段；证据脚本输出 TEST-013~017 JSON |
| 应用层 | 只加载 Stage 4 基线并下发 `ui/stage3/observation` | [main.rs L95-L139](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-app/src/main.rs#L95-L139) | 5A 不接社会 UI：`launch_info.social = "not_exposed"`（见 §9） |

**编辑注意（沿用 Stage 4 实测字节头）**

- `crates/cv-app/src/main.rs`、`app/src/main.ts`、`app/src/worldmap.ts` 为 UTF-8 BOM + LF。
- `crates/cv-world/src/world.rs` 为 **CRLF**，其余 Rust 文件 LF；编辑时保持原行尾，避免整文件 diff。
- 不依赖 `cargo fmt`（未安装）。

---

## 2. 范围

### 2.1 本阶段交付

| # | 交付 | 落点（建议） |
|---|---|---|
| 1 | 版本化 `SocialTraitProfile`（不追加 Genome v0） | `cv-world/src/social/traits.rs` + `Organism.social` |
| 2 | `PairBond`（多类型/多状态/一对多/死亡终止） | `cv-world/src/social/bond.rs` |
| 3 | `ReproductionEvent`（与出生路径对接、分层不重复） | `cv-world/src/social/reproduction_event.rs` |
| 4 | 共同居住 `Aggregation` + 家域窗口 | `cv-world/src/social/residence.rs` |
| 5 | `CareRelationship` + 成本入账 | `cv-world/src/social/care.rs` |
| 6 | `SocialUnit` + `SocialMembership`（有效期、加入/离开/解散） | `cv-world/src/social/unit.rs` |
| 7 | 关系读路径（bridge/runtime/headless 报告） | `cv-bridge/src/social.rs`、`cv-runtime`、`cv-headless` |
| 8 | 快照 v6 + 迁移 + 哈希 + 版本递增 | `snapshot.rs`、`version.rs`、`world.rs` |
| 9 | 配置 `stage5a` | `cv-config/src/stage5a.rs`、`config/stage5a_baseline.json` |
| 10 | 证据与报告（TEST-013~017、账本、性能、确定性、快照续跑） | `cv-runtime/tests/stage5a_evidence.rs`、`reports/stage-5a/`、ADR、open issues |

### 2.2 明确不做（Stage 5A 边界，禁止提前实现）

- Stage 5B：`MigrationEpisode`、迁徙状态机/路线/目的地/成员跟随/掉队、`MilestoneDefinition`/`MilestoneState`、
  `EraCatalog`、`WorldProgress`、纪元时间轴、`IdleDigest`、纪元播报。
  → `SocialTraitProfile.migration_tendency`/`following_tendency` **只建 schema 字段并标 `unsupported`**，
    不读入任何逻辑，不产生迁徙行为。
- P3：化学起源、复制子、原核/真核/多细胞模型、认知/工具/技术圈。
- 飞行、R2/R3、生殖隔离、动态物种形成、地貌侵蚀、离线补算。
- 纪元状态伪造、按 Tick 解锁科技树。
- 顺手修 Stage 3/4 遗留（`weight_risk` 未接线、生产者/分解者意图执行器、三类不可达失败、
  妊娠能量终止、卵被捕食、灭绝阈值、等高线缓存）。除非某条被确认是 5A 硬依赖，本方案判定：**无硬依赖**。
- 通过 UI/脚本/静态配置伪造社会关系、照料成本或演化事实。
- 不新增 Genome v0 字段（`SocialTraitProfile` 是独立版本化扩展）。

---

## 3. 数据模型与字段

### 3.1 模块划分

```text
crates/cv-world/src/social/
  mod.rs        SocialParams、SocialState 聚合、advance 入口、窗口统计
  traits.rs     SocialTraitProfile（schema 版本、派生/继承/突变/表达）
  bond.rs       PairBond、PairBondType、PairBondState、EndReason、CourtshipIntent
  reproduction_event.rs  ReproductionEvent、Outcome、Source
  residence.rs  Aggregation、HomeRangeWindow、共居证据
  care.rs       CareRelationship、CareType、CareCostSummary
  unit.rs       SocialUnit、SocialMembership、SocialUnitState、Join/LeaveReason
  id.rs         SocialIdAllocator（计数器）
```

`SocialState` 汇总（**入 `full_state_hash`、入快照 v6、随分支**）：

```text
SocialState {
  params: SocialParams,
  profiles 不在此处（在 Organism，见 3.2）,
  bonds: BTreeMap<u64 /*bond_id*/, PairBond>,
  bond_index: BTreeMap<u64 /*organism*/, BTreeSet<u64 /*bond_id*/>>,   // 派生索引，随快照重建
  repro_events: BTreeMap<u64, ReproductionEvent>,
  repro_index: BTreeMap<u64, BTreeSet<u64>>,                            // organism → event
  cares: BTreeMap<u64, CareRelationship>,
  care_index: BTreeMap<u64, BTreeSet<u64>>,
  units: BTreeMap<u64, SocialUnit>,
  memberships: BTreeMap<u64, SocialMembership>,
  membership_index: BTreeMap<u64 /*organism*/, BTreeSet<u64>>,
  aggregations: BTreeMap<u64, Aggregation>,                             // 只保留当前窗口 + 最近完成窗口
  home_ranges: BTreeMap<u64, HomeRangeWindow>,
  window: SocialWindow,
  last_window: Option<SocialWindow>,
  ids: SocialIdAllocator,
  last_eval_tick: u64,
}
```

- 全部关系集合用 `BTreeMap`/`BTreeSet`，禁止 `HashMap` 迭代顺序影响仲裁（技术架构 §7.2）。
- 索引是派生结构：快照只存事实表，恢复时 `rebuild_indexes()`（与 `EventLog::rebuild_indexes` 同型，
  [event/mod.rs L295](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/event/mod.rs#L295)）。
- 关系历史不删除：`DISSOLVED` 的 `PairBond`、已结束的 `CareRelationship`、
  `valid_to_tick` 已填的 `SocialMembership` 都保留在事实表里（`SocialUnit` 解散只置状态）。

### 3.2 `SocialTraitProfile`（版本化，不追加 Genome v0）

| 字段 | 类型 | 语义 | 状态 |
|---|---|---|---|
| `schema_version` | `u16` | `SOCIAL_TRAIT_SCHEMA_VERSION = 1` | 冻结（本阶段） |
| `pair_bond_tendency` | `f64 [0,1]` | 形成伴侣纽带倾向（SOC-001） | 原型默认、待校准 |
| `bond_maintenance_tendency` | `f64 [0,1]` | 维持纽带倾向（SOC-002） | 待校准 |
| `mate_exclusivity` | `f64 [0,1]` | **社会**排他倾向（SOC-003；遗传排他未建模） | 待校准 |
| `mate_selectivity` | `f64 [0,1]` | 择偶门槛（SOC-004） | 待校准 |
| `co_residence_tendency` | `f64 [0,1]` | 共居/成组倾向（SOC-005） | 待校准 |
| `parental_investment` | `f64 [0,1]` | 照料投入强度（SOC-006） | 待校准 |
| `group_affinity` | `f64 [0,1]` | 群体亲和（SOC-007） | 待校准 |
| `dispersal_tendency` | `f64 [0,1]` | 成年离群（SOC-008，5A 只影响离群判定候选） | 待校准 |
| `kin_preference` | `f64 [0,1]` | 亲属偏好（SOC-013） | 待校准 |
| `migration_tendency` | `f64 [0,1]` | **预留** | `unsupported`（Stage 5B） |
| `following_tendency` | `f64 [0,1]` | **预留** | `unsupported`（Stage 5B） |

**存放位置：`Organism` 新增 `#[serde(default)] pub social: SocialTraitProfile`。**

- 理由：它是逐个体模拟状态（参与决策/成本），随 `Population` 一起进快照与克隆回滚；
  不必额外维护「死亡后遗留的 profile 表」，也不会在热路径上多一次 map 查找。
- 代价：`Organism::state_hash` 增加约 11 次写入（[life/mod.rs L522-L542](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/life/mod.rs#L522-L542)），
  进入每 Tick 的 `tick_fingerprint`（[world.rs L2442](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/world.rs#L2442)）；
  1,000 个体量级可忽略，5,000 个体需在性能预算中实测（§10）。
- 备选方案（不采用，记录理由）：放世界级 registry。好处是逐 Tick 指纹不涨；
  坏处是死亡后要么遗留无界 map、要么删除后历史个体查不到自身 profile，且热路径多一次查找。

**遗传 / 突变 / 可塑性策略（明确、可审计，不宣称现实遗传率）**

1. **种子个体（founder/introduced）**：由 `stable_hash(seed, genome_hash, organism_id, "cv.social.trait.v1")`
   派生的确定性伪随机序列，把 9 个启用维度映射到 `[0,1]`。
   不消耗任何 RNG 子流 → 播种路径与 Stage 1–4 的随机序列完全解耦。
2. **后代继承**：`base = midparent_mean`（双亲取均值；单亲/无性取亲代值），
   叠加 `N(0, trait_mutation_sigma)` 扰动，clamp 到 `[0,1]`；
   随机数来自**新增的固定子流** `RngStreamId::Social`，仅在社会启用且发生出生时抽取。
   出生列表按 `BirthRecord` 生成顺序（种群 id 升序）遍历，抽取顺序确定。
3. **可塑性（表达层，不落库）**：
   `expressed = clamp(base × age_factor × condition_factor)`；
   `age_factor`：未成熟 1.0→成熟 1.0（本阶段不引入发育曲线，仅 0.5 起步、成熟时到 1.0）；
   `condition_factor = 0.5 + 0.5 × health`。
   表达值只在关系评估与查询时计算，**不回写**存档字段，保证「同快照同输入同结果」。
4. **报告口径**：所有社会参数在配置与报告中标注 `pending_calibration=true`；
   查询 DTO 同时给 `base` 与 `expressed`，并声明「本阶段不实现学习/文化传递」。

### 3.3 `PairBond`

| 字段 | 类型 | 说明 |
|---|---|---|
| `bond_id` | `u64` | 世界内单调唯一（`SocialIdAllocator`） |
| `member_a_id` / `member_b_id` | `OrganismId` | 稳定排序：`member_a_id.raw() < member_b_id.raw()`，保证同一对只可能有一条「活跃」键 |
| `bond_type` | `LongTerm` / `Seasonal` / `ShortTerm` | 策略空间，不是 Taxon 标签 |
| `state` | `Courting` / `Bonded` / `Weakened` / `Dissolved` | `UNBONDED` 即「无活跃 bond」 |
| `start_tick` | `u64` | 进入 `Courting` 的 Tick |
| `bonded_tick` | `Option<u64>` | 进入 `Bonded` 的 Tick（`start_tick` 仍为接触起点） |
| `end_tick` | `Option<u64>` | 终结 Tick（`Dissolved` 时必填） |
| `strength` | `f64 [0,1]` | 窗口增量更新，不逐 Tick 抖动 |
| `exclusivity_summary` | 结构体 | `social_exclusive: bool`、`max_concurrent_bonds: u8`、`genetic_exclusivity: "not_modeled"`（**冻结字符串**，禁止伪造遗传排他） |
| `end_reason` | `Option<EndReason>` | `PartnerDeath` / `DistanceExceeded` / `StrengthBelowThreshold` / `PartnerDisplaced` / `TypeExpired`（Seasonal 结束） / `VoluntaryLeave` |
| `season_index` | `Option<u32>` | 仅 Seasonal：绑定创建时的季节序号，用于到期 |

- **一对多**：多条 `PairBond` 表示；个体并发活跃 bond 上限由 `mate_exclusivity` 派生
  （`max_bonds = 1 + round((1 - exclusivity) × (bond_capacity_max - 1))`）。
- **死亡终止**：`EndReason::PartnerDeath` 独立于 `VoluntaryLeave`，且不可被「强度衰减」覆盖（优先级见 §4.3）。

### 3.4 `ReproductionEvent`

| 字段 | 类型 | 说明 |
|---|---|---|
| `event_id` | `u64` | 单调唯一 |
| `participants` | `Vec<OrganismId>`（1 或 2） | 实际参与繁殖的个体 |
| `actual_parent_ids` | `Vec<OrganismId>` | 与同 Tick 的 `BirthRecord.parent_a/parent_b` **逐项一致** |
| `tick` | `u64` | 后代**实际出生**（或孵化/分娩）的 Tick |
| `outcome` | `Offspring{count}` | 本阶段只记录成功产出；失败留在 R1 漏斗 |
| `source` | `Immediate` / `BroodHatch` | 即时出生 vs 育幼池孵化/分娩 |
| `offspring_ids` | `Vec<OrganismId>` | 与该事件绑定的子代 |
| `bond_id` | `Option<u64>` | 若该亲代对当时存在活跃 `PairBond`，只作**引用**，不构成因果 |

- 组装来源：`record_birth_records` 的同一批 `BirthRecord`（[world.rs L1351-L1394](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/world.rs#L1351-L1394)）
  与 `advance_broods` 的孵化出生列表（[L1396-L1559](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/world.rs#L1396-L1559)）。
  事件在出生**提交时**创建，不另起随机过程。
- **不生成**：`PairBond` 不自动产生事件；无 bond 的繁殖照常记录；社会单配偶 ≠ 遗传排他。

### 3.5 `Aggregation` 与家域窗口

| 类型 | 字段 | 说明 |
|---|---|---|
| `Aggregation` | `aggregation_id`、`member_refs`、`start_tick`、`end_tick`、`kind`（`Foraging`/`Resting`/`Transit`）、`cell`、`sample_size` | 临时聚集，**不建立家庭** |
| `HomeRangeWindow` | `organism_id`、`cells: BTreeMap<u32,u32>`（访问计数，最多 `home_range_max_cells`）、`window_start`、`samples`、`coverage` | 低频采样位置，派生统计；容量有界 |

稳定共居判定（`ResidenceEvidence`）：满足全部三条才允许创建/维持 `SocialUnit`：

1. 共同活动窗口数 ≥ `co_residence_min_windows`（同一成员对在连续窗口内都进入同一 Aggregation）；
2. 家域重叠比 ≥ `home_range_overlap_threshold`（双方 cell 计数集合的 Jaccard 近似）；
3. 持续成员关系 ≥ `co_residence_min_ticks`。

### 3.6 `CareRelationship`

| 字段 | 类型 | 说明 |
|---|---|---|
| `care_id` | `u64` | 单调唯一 |
| `caregiver_id` / `recipient_id` | `OrganismId` | 照料者**不一定是亲代**（用 `archive.parents()` 只做标注，不做资格判断） |
| `care_type` | `ParentalFeeding` / `AlloparentalFeeding` | 两类都支持 |
| `start_tick` / `end_tick` | `u64` / `Option<u64>` | 有效期；结束必填原因 |
| `end_reason` | `Option<CareEndReason>` | `RecipientMatured` / `RecipientDeath` / `CaregiverDeath` / `EnergyExhausted` / `DistanceExceeded` / `SwitchedUnit` |
| `cost_summary` | `CareCostSummary` | 累计值（见 §5）：`energy_transferred`、`energy_dissipated`、`time_ticks`、`food_opportunity_lost_ticks`、`risk_ticks`（0 + `supported=false`）、`ticks` |
| `pending_energy` | `f64` | 本 Tick 待转移能量（实现细节，结算后归零） |

### 3.7 `SocialUnit` 与 `SocialMembership`

| 类型 | 字段 | 说明 |
|---|---|---|
| `SocialUnit` | `social_unit_id`、`unit_type`（`PairFamily`/`CoreFamily`/`KinGroup`/`CooperativeBreeding`/`NonKinAggregation`）、`created_tick`、`dissolved_tick`、`home_range_ref: Option<u64>`、`state`（`Active`/`Dissolved`）、`founder_ids` | 与族谱 `FamilyDefinition` 无关；成员可无亲缘 |
| `SocialMembership` | `membership_id`、`social_unit_id`、`organism_id`、`valid_from_tick`、`valid_to_tick`、`join_reason`、`leave_reason` | 历史与有效期**不得删除** |

- 支持建立、扩张（新成员加入）、加入、离开、解散；**不实现**分裂/融合
  （`SocialUnitTransitionEvent` 只在实现分裂/融合时引入；本阶段在 open issues 标 `not_implemented`）。
- 群体**不提供**任何资源/保护加成：成员的摄食、代谢、受伤、死亡仍走既有生命结算。
- 不设领袖/等级；成员意见不要求一致。
- 群体容量：`social_unit_capacity`（SOC-011，原型默认 8，待定）。

### 3.8 关系事件与 ID

- `ReproductionEvent` 事实源在 `social.repro_events`；`EventLog` 只写一条轻量播报
  `EventKind::Reproduction`（环形有界，可丢失，不承担历史事实）。
- 关系状态变化写入 `EventKind::SocialTransition`（`bond_formed`/`bond_dissolved`/`care_started`/
  `care_ended`/`unit_created`/`unit_dissolved`/`member_joined`/`member_left`），同样只是播报。
- `SocialIdAllocator`：`next_bond_id`、`next_care_id`、`next_unit_id`、`next_membership_id`、
  `next_reproduction_event_id`、`next_aggregation_id`，随快照保存；分支继承计数器，
  分支内新 ID 不与已有冲突（与 `OrganismIdAllocator` 同口径，ADR-0005/0023）。
- 幂等：每个窗口的评估有 `window_start` 键；同一窗口重复评估不重复写入（测试覆盖）。

---

## 4. 状态机与生命周期、稳定仲裁顺序

### 4.1 `PairBond` 状态机

```text
(无) --courtship accepted--> COURTING --bond commit--> BONDED
BONDED --strength < weaken_threshold 连续 N 窗口--> WEAKENED
WEAKENED --strength 回升 >= recover_threshold--> BONDED
WEAKENED --strength < dissolve_threshold 或 type 到期 或 死亡--> DISSOLVED
COURTING --超时未提交--> DISSOLVED(VoluntaryLeave)
```

- 创建条件（双方独立计算，取交集）：双方 `is_alive`、成熟、
  `pair_bond_tendency × expressed` ≥ `bond_formation_threshold`、
  对方满足 `mate_selectivity` 门槛（健康/体况/距离）、双方均未达并发 bond 上限、
  同一对存在 `bond_cooldown_ticks` 冷却（解除后）。
- 强度更新：每 `bond_eval_interval_ticks` 一次，
  `strength += maintenance_gain`（同域且双方存活）或 `-= distance_decay`；
  `bond_maintenance_tendency` 缩放增益。带 `weaken/recover` 双阈值 → 防抖动。
- 禁止每 Tick 抖动：状态只在窗口评估点改变，且 `bond_min_duration_ticks` 内不允许 `DISSOLVED→新建`。

### 4.2 照料与成员生命周期

- 照料启动：`recipient.age_ticks < care_max_recipient_age` 且
  （`caregiver` 为亲代且 `parental_investment × expressed ≥ parental_care_threshold`）
  或（非亲代且 `(kin_preference 或 group_affinity) × expressed ≥ alloparental_care_threshold`
  且同一 `SocialUnit` 或亲属标注存在）。
- 照料结束：受照料者成熟、任一方死亡、照料者能量低于 `care_energy_floor`、距离超阈值、单位解散。
- 成员加入：共居证据成立（§3.5）→ 若无活跃 unit 则创建 `PairFamily`/`KinGroup`，再写 membership；
  离开：成员死亡、持续不满足共居窗口、`dispersal_tendency` 触发成年离群（本阶段仅作为离群候选规则）。
- 解散：活跃成员为 0 → `Dissolved`，`dissolved_tick` 必填，不删除 memberships。

### 4.3 稳定仲裁顺序（每评估窗口固定）

1. 收集候选（Vec，不修改共享关系）：
   - `bond_intents`：`(score, member_a_raw, member_b_raw)`；
   - `care_intents`：`(score, caregiver_raw, recipient_raw)`；
   - `unit_intents`：`(score, unit_kind, founder_raw, partner_raw)`。
2. 排序键（全部升/降序固定）：`score` 降序 → `member_a_raw` 升序 → `member_b_raw` 升序。
3. 依序提交：每次提交前重新读取双方当前状态（活跃 bond 数、是否已终结、是否存活），
   不满足则丢弃该候选（不做二次回填）。
4. 终结优先级（同 Tick 冲突时）：`PartnerDeath` > `RecipientDeath/CaregiverDeath` > `StrengthBelowThreshold`
   > `TypeExpired` > `VoluntaryLeave`；死亡终结一旦写入，窗口内不再创建新 bond。
5. 死亡批量终结在 `advance_social_post_birth` 内、出生记录之前完成，保证「本 Tick 出生的个体
   不会与同 Tick 死亡的个体建立关系」。

---

## 5. 成本与账本接线

### 5.1 照料成本（唯一新增真实资源流）

每 Tick 对每条活跃 `CareRelationship`：

```text
budget      = care_energy_cost_per_tick × parental_investment(expressed)   // 原型默认、待校准
paid        = min(budget, max(0, caregiver.energy_reserve - care_energy_floor))
transferred = paid × care_transfer_efficiency
dissipated  = paid − transferred
caregiver.energy_reserve -= paid
recipient.add_energy_reserve(transferred, ecology.reserve.max_fraction_of_maintenance)
if dissipated > 0: ledger.energy.record_dissipation(dissipated)
cost_summary.energy_transferred += transferred
cost_summary.energy_dissipated  += dissipated
cost_summary.ticks += 1
```

- **内部转移不产生净资源**：总量不变，只有 `dissipated` 记为耗散（与呼吸同口径，
  [ledger/mod.rs L1-L20](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/ledger/mod.rs#L1-L20)）。
  `transferred` 超出发放对象储备上限的部分**计入 dissipated**（不得凭空消失）。
- **时间/食物机会成本**：照料期间把照料者 `behavior.cooldown_until_tick` 推到
  `tick + care_time_cost_ticks`，并计 `cost_summary.food_opportunity_lost_ticks += care_time_cost_ticks`。
  这是「机会成本」而非第二笔资源扣除——避免与小节 5.1 的能量成本重复计量。
  该写入走既有行为状态，行为窗口会如实记录 `cooldown`，**不伪造**新失败类别。
- **风险成本**：本阶段无捕食者-伤害模型，`risk_ticks` 恒 0 且 `supported=false`，禁止展示为「零风险」。
- 账本测试：照料前后 `total_energy()` 的变化量 == `−Σdissipated`（浮点容差内）；
  `total_elements()` 不变；`ledger.last_balance()` 残差仍在门禁内。

### 5.2 群体/聚集/关系管理

- `Aggregation`、`HomeRangeWindow`、`PairBond`、`SocialMembership`、`SocialUnit` 维护
  **不消耗**资源，也不产生能量/质量（避免「群体保护光环」）。
- 因此这些子系统不写账本，但报告必须显式声明 `resource_effect = none`。

### 5.3 与既有时间预算

- 社会阶段只做 O(采样个体数 × 邻域) 的局部查询；禁止每 Tick 全量遍历关系/事件历史。
- 低频窗口：`relationship_eval_interval_ticks`、`aggregation_eval_interval_ticks`，
  按 `id % interval == tick % interval` 交错（与行为决策同型，
  [behavior/mod.rs L606-L613](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/behavior/mod.rs#L606-L613)）。

---

## 6. 与既有 R1 / 出生档案 / 事件日志的接线（不重复计数）

| 事实 | 唯一事实源 | Stage 5A 行为 |
|---|---|---|
| 生物学亲子 | `ParentChildEdge`（[archive/mod.rs L97-L104](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/archive/mod.rs#L97-L104)） | **不改写、不新增伪边**；社会关系只按 organism_id 引用 |
| 单次出生 | `BirthRecord` | 不变；`ReproductionEvent.offspring_ids` 引用同一批 `child_id` |
| 实际繁殖事件 | `ReproductionEvent`（新增） | 由出生列表按「同一父代集合 + 同一 Tick」聚合，**每批一条**（即时出生按 `(parent_a,parent_b,tick)`；孵化按 brood 一条） |
| 繁殖尝试/漏斗 | `FunnelWindow`（[reproduction/mod.rs L193-L206](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/reproduction/mod.rs#L193-L206)） | **完全不变**；报告把漏斗计数与事件计数**分栏**，禁止相加 |
| 社会配偶 | `PairBond`（新增） | 不推断亲子；不作为繁殖前置 |
| 照料 | `CareRelationship`（新增） | 不推断亲子；不写亲子边 |
| 群体成员 | `SocialMembership`（新增） | 不推断亲子；不等于 `FamilyDefinition` |

**「记录一次 vs 分层记录」结论（S5A-Q2）**：采用**分层记录**——

- `BirthRecord`：每个子代一条（既有，已冻结）；
- `ReproductionEvent`：每个「繁殖批」一条（同亲代集合同 Tick 的多个子代合并），只记录成功产出；
- `FunnelWindow`：只记录阶段计数，不产生事件。
- 三者**语义层次不同**：后代数只从 `BirthRecord` 汇总；事件数是「批次数」；漏斗是「尝试阶段数」。
  报告与查询 DTO 均带 `count_basis` 字段（`per_child` / `per_batch` / `per_attempt`）防止误读。

**与育幼池（卵生/胎生）的接线**：`ReproductionEvent.tick` 取**实际出生 Tick**
（卵孵化/分娩发生在 `advance_broods`，[world.rs L1396-L1559](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/world.rs#L1396-L1559)），
`source=BroodHatch`；`funnel_window.conceived` 的既有提前计数不改，沿用 Stage 3 口径（S3 已有「conceived 提前」语义）。

**事件日志**：新增 `EventKind::Reproduction` 与 `EventKind::SocialTransition`（仅播报，幂等键
`(kind, tick, refs)`），环形有界，不承担历史查询；关系历史查询走 `social` 事实表。

---

## 7. 快照 v6、迁移、`full_state_hash`、版本递增

### 7.1 版本决策

| 常量 | 现值 | 新值 | 理由 |
|---|---|---|---|
| `SIM_VERSION` | `0.3.0-stage3` | `0.4.0-stage5a` | 新增持久化模拟语义（关系参与决策、照料改能量流） |
| `SCHEMA_VERSION` | `3` | `4` | 数据字典新增社会实体与 `Organism.social` 字段 |
| `SNAPSHOT_FORMAT_VERSION` | `5` | `6` | 新增独立 `social` 段 |
| `SOCIAL_SCHEMA_VERSION` | — | `1` | 社会段内部 schema（独立演进） |
| `SOCIAL_TRAIT_SCHEMA_VERSION` | — | `1` | 社会性状 schema |
| `GENERATION_VERSION` | `1` | `1`（不变） | 地理生成算法未改 |

**旧证据哈希不再逐位复现**：`full_state_hash` 含 `config.sim_version`/`schema_version`
（[world.rs L1961-L1965](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/world.rs#L1961-L1965)），
且新增社会状态参与哈希。Stage 1–4 证据中的哈希**必然变化**。处理方式：

- 在 `reports/stage-5a/README.md` 与 ADR 中**显式声明**「语义版本变更导致的预期不可复现」，
  不用新哈希冒充旧结论；
- Stage 1–4 报告与 artifacts **不回填、不改写**，只追加说明链接；
- 回归口径改为：同版本（`0.4.0-stage5a`）/ 同配置 / 同种子 / 固定线程数下事件级一致（TEST-002/SOC-06）。

### 7.2 快照 v6 结构

在 `write_possession_state` 之后追加 `write_social_state`：

```text
[u32 SOCIAL_SCHEMA_VERSION = 1][str JSON(SocialState)]
```

- `SocialState` 序列化时**不写派生索引**（`#[serde(skip)]`），恢复后 `rebuild_indexes()`；
- 写文件仍用临时文件 + `sync_all` + 原子重命名（[snapshot.rs L307-L332](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/snapshot.rs#L307-L332)，冻结）；
- `SNAPSHOT_MIGRATABLE_VERSIONS` 扩为 `[2,3,4,5]`；v2–v5 缺失 `social` 段 →
  `SocialState::new(&SocialParams::default())`（空注册表、`enabled=false`），
  **不补造任何关系**；再次保存时按当前 header 写出（`adopt_current_versions` 已存在，
  [world.rs L659-L662](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/world.rs#L659-L662)）。
- 迁移**不重编号 ID、不改写亲子边/事件**；`ids` 计数器原样恢复，缺失时从 1 起步。

### 7.3 RNG 子流迁移（新增）

- 新增 `RngStreamId::Social`（index 6，`COUNT=7`，`ALL` 追加在末尾）。
  既有 6 条子流的派生与状态不受影响（`derive` 用 `(seed, id, branch)`）。
- **旧档恢复补流**：`World::repair_rng_streams()`（新增，仅在恢复路径调用）：
  若 `rng.streams().len() < RngStreamId::COUNT`，按 `RngStreamId::ALL` 缺失项
  用 `(config.seed, id, allocator.branch_namespace())` 派生补齐；
  已存在流的状态不触碰。结果：旧档可推进，且社会随机过程独立。
- 该补流使旧档的 `full_state_hash` 与新版运行不同（预期，见 7.1）。

### 7.4 `full_state_hash` 新增项

新增（均在一次 `full_state_hash()` 调用内，O(关系数)，仅报告/验收使用）：

```text
h.write_u64(self.social.state_hash());        // 关系事实表 + 窗口 + ID 计数器 + 参数摘要
h.write_byte(u8::from(self.social.params.enabled));
h.write_u8(self.social.params.eval_interval_ticks ...);  // 影响后续结果的关键参数
```

`SocialState::state_hash` 覆盖：`bonds`（按 `bond_id` 升序遍历全部字段）、
`repro_events`、`cares`、`units`、`memberships`、`aggregations`、`home_ranges`、
`window`/`last_window`、`ids`；**不覆盖**派生索引。
`Organism.social` 由 `Population::state_hash` 覆盖（`Organism::state_hash` 内新增
`write_social_hash`，字段顺序固定、`Option` 用 `u64::MAX` 占位）。

`identity`/`possession` 继续排除（[world.rs L2040-L2042](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/world.rs#L2040-L2042)）。
逐 Tick `tick_fingerprint` **不**加入社会注册表（避免每 Tick O(关系数)），
在 ADR 中说明：社会状态经 `full_state_hash`/快照/分支保证确定性，逐 Tick 变化由
`SocialWindow` 计数与事件体现。见 S5A-Q6。

---

## 8. 配置与 Headless 报告设计

### 8.1 `crates/cv-config/src/stage5a.rs`

```rust
pub const STAGE5A_ROOT_KEYS: [&str; 1] = ["social"];

pub struct Stage5ABaseline { pub stage4: Stage4Baseline, pub social: SocialParams }
```

- `from_json`：复用 `Stage3Baseline::from_json_with_extra(text, &["possession","observation","social"])`
  路径，再 `reject_unknown_nested(root, &["social"], [...])`（含 `traits` 子段白名单）。
- 校验：倾向值 `[0,1]`、阈值单调（`dissolve < weaken < recover`）、窗口/间隔 > 0、
  容量 ≥ 1、`care_transfer_efficiency ∈ [0,1]`。
- `Stage5ABaseline::default()` 必须与 `config/stage5a_baseline.json` 逐项相等（与 Stage 3/4 同型测试）。
- `config/stage5a_baseline.json` = **Stage 4 全量数值原样复制** + 版本头更新 + `social` 段。

`social` 段（原型默认，全部待校准）：

```json
"social": {
  "enabled": true,
  "relationship_eval_interval_ticks": 120,
  "aggregation_eval_interval_ticks": 60,
  "bond_eval_interval_ticks": 240,
  "bond_formation_threshold": 0.55,
  "bond_weaken_threshold": 0.35,
  "bond_recover_threshold": 0.55,
  "bond_dissolve_threshold": 0.15,
  "bond_strength_gain_per_window": 0.08,
  "bond_distance_decay_per_window": 0.12,
  "bond_min_duration_ticks": 240,
  "bond_cooldown_ticks": 1440,
  "partner_search_radius_sbl": 50.0,
  "bond_capacity_max": 3,
  "seasonal_bond_days": 12,
  "care_energy_cost_per_tick": 0.0005,
  "care_transfer_efficiency": 0.8,
  "care_energy_floor": 0.02,
  "care_time_cost_ticks": 30,
  "care_max_recipient_age_fraction": 0.25,
  "parental_care_threshold": 0.4,
  "alloparental_care_threshold": 0.6,
  "aggregation_radius_sbl": 30.0,
  "aggregation_min_members": 3,
  "co_residence_window_ticks": 1440,
  "co_residence_min_windows": 3,
  "co_residence_min_ticks": 2880,
  "home_range_overlap_threshold": 0.4,
  "home_range_max_cells": 64,
  "social_unit_capacity": 8,
  "social_window_ticks": 1440,
  "social_window_min_sample_size": 30,
  "trait_mutation_sigma": 0.05,
  "traits": { "pair_bond_tendency": [0.2, 0.8], "...": "各维度 [min,max] 原型区间" }
}
```

- `traits` 段只用于 founder/新个体的**区间约束**（落在 `[min,max]`），不是现实分布参数。
- `migration_tendency`/`following_tendency` 在 `traits` 中允许出现，但报告的
  `unsupported_traits` 列表必须列出它们（`doc/00` §5「未启用不得显示为已达成」）。

### 8.2 Headless 报告

`EcologyReport` / `WorldReport`（[report.rs L101-L137](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-world/src/report.rs#L101-L137)）新增：

```text
social: Option<SocialReport> {
  enabled, params_pending_calibration,
  window: { start_tick, end_tick, sample_size, coverage_state },
  bonds: { active, by_type, by_state, formed, dissolved, ended_by_death },
  reproduction_events: { count, offspring_total, by_source, count_basis: "per_batch" },
  care: { active, started, ended, energy_transferred, energy_dissipated,
          time_ticks, food_opportunity_lost_ticks, risk_ticks, risk_supported: false },
  units: { active, by_type, created, dissolved, memberships_active, joins, leaves },
  aggregations: { observed, promoted_to_units },
  unsupported_traits: ["migration_tendency", "following_tendency"],
  resource_effect: "none_except_care",
}
```

- 顺从「统计必须带窗口/样本量/覆盖率」：`coverage_state ∈ {insufficient_evidence, partial, complete}`，
  由 `SocialWindow.samples` 与活体采样分母计算，禁止只给单点数字。
- Headless `run` 打印社会摘要；JSON 报告同步写入。
- 新增证据测试 `crates/cv-runtime/tests/stage5a_evidence.rs`（`#[ignore]`，与 Stage 3/4 同型），
  输出 `reports/stage-5a/artifacts/stage5a_evidence.json`：TEST-013~017 场景结果、
  账本前后对照、性能 p50/p95、快照续跑、确定性对比。
- 不改 `create/info/snapshot/verify` 语义；`--config config/stage5a_baseline.json` 自动识别
  （在 `load_stage3` 旁增加「含 `"social"` 根键 → Stage5A」判定，[util.rs L33-L43](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-headless/src/util.rs#L33-L43)）。

### 8.3 运行时与桥接

- `RuntimeConfig::from_stage5a_baseline` / `build_world_stage5a`（与 `build_world_stage4` 同型，
  [cv-runtime/lib.rs L131-L143](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-runtime/src/lib.rs#L131-L143)）。
- `Query::Social { id, limit }`、`Query::SocialWindow` → `cv-bridge::social::{social_view, social_window}`，
  只接受 `&World`（[handle_query L961](file:///d:/workspaces/trae/Codex-Vitae/crates/cv-runtime/src/lib.rs#L961)）。
- DTO 字段（节选）：`profiles{base, expressed, schema_version, unsupported[]}`、
  `bonds_current[]`、`bonds_history[]`（分页）、`cares_given[]/cares_received[]`、
  `memberships[]`、`units[]`、`reproduction_events[]`、`stats{window,sample_size,coverage_state}`、
  `count_basis`。
- 不新增命令：Stage 5A 社会关系由引擎自动演化，`EngineCommand` 不变（避免「玩家定制关系」造假）。

---

## 9. 是否提供只读社会 UI：建议与取舍

**建议：Stage 5A 不提供社会面板 UI，明确写 "not exposed"。**

| 方案 | 优点 | 代价/风险 | 结论 |
|---|---|---|---|
| A. 不接 UI（推荐） | 与任务书「5A 以 Headless 原型为主」一致；避免前端为未校准统计做展示承诺；少一次前端回归 | 玩家暂时看不到关系网 | ✅ 采用 |
| B. 最小只读面板（个体社会摘要） | 便于人工观察 | 需新增大量 DTO 渲染、空态/覆盖率文案、截图证据；且 5B 迁徙/纪元 UI 会重排信息架构 | ❌ 推迟 |
| C. 完整关系网图 | 演示效果好 | 远超 5A 范围，且易让「未校准关系统计」看起来像结论 | ❌ 禁止 |

落地方式：

- `launch_info` 增加 `"social": "not_exposed"`（不硬编码参数；不把社会参数下发给前端）。
- `cv-app` 继续加载 `config/stage4_baseline.json`（社会默认 `enabled=false`），
  **桌面应用行为不变**；Stage 5A 仅通过 Headless + 查询 API 验证。
- 若后续要在 UI 展示，必须以 `Query::Social` 为唯一数据源，且展示 `coverage_state` 与
  `risk_supported=false` 等限定，不得显示「家庭保护」「忠诚度」等未建模语义。

---

## 10. 测试映射、性能预算、风险与待确认问题

### 10.1 验收映射

| 验收 | 测试文件 | 关键断言 |
|---|---|---|
| SOC-01 语义分离 | `cv-world/tests/stage5a_social.rs` | 有 bond 无繁殖事件；有繁殖无 bond；`archive.edge_count()` 不因社会记录增加；照料不产生亲子边 |
| SOC-02 策略空间 | 同上（4 组参数变体） | 长期/季节性/多配偶/无长期伴侣均能运行；关系数/类型/持续时间不同；**不判断优劣** |
| SOC-03 共同居住 | 同上 | 单 Tick 邻近 → 只有 `Aggregation`，无 `SocialUnit/Membership`；满足窗口后才有 membership 且带 `sample_size/windows` |
| SOC-04 照料成本 | 同上 + 账本断言 | 亲代/非亲代两类可追溯；`energy_transferred+dissipated == caregiver 减少量`；`total_energy` 变化 == `−dissipated`；`time_ticks/food_opportunity_lost_ticks` 非零；`risk_supported=false` |
| SOC-05 群体动态 | 同上 | 建立/加入/离开/解散；死亡后无悬空引用；`SocialUnitTransitionEvent` 明确 `not_implemented` |
| SOC-06 存档与确定性 | `cv-world/tests/stage5a_snapshot.rs` | v6 往返哈希一致、关系逐条一致；v5 旧档 → 空社会注册表 + `migrated_from=Some(5)`；同种子两次运行社会事件序列一致；分批推进一致 |
| TEST-013 | `stage5a_evidence.rs` | 社会/遗传配偶分离证据（含反例） |
| TEST-014 | 同上 | 配偶策略矩阵输出（关系数/持续时间/事件数，不排序优劣） |
| TEST-015 | 同上 | 生命周期状态转移序列 + 历史完整性 + 幂等 |
| TEST-016 | 同上 | 共居/照料对照（成本、幼体收益比较） |
| TEST-017 | 同上 | 成员动态 + 无悬空引用 |
| 回归 | `cargo test --workspace` | Stage 1–4 既有测试全绿 |
| 账本 | `stage5a_social.rs` | E/C/N/P/水量闭合；外部通量与内部转移分列 |
| 性能 | `stage5a_perf.rs`（`#[ignore]`） | 5,000 个体 / 128×128：社会开启 vs 关闭的 p50/p95 Tick、相位耗时、内存；评估候选数随 registry 增长不呈线性全扫 |

### 10.2 性能预算（原型目标，待压测）

- 社会阶段单 Tick 目标：`p95 ≤ 0.5 ms`（5,000 个体、debug），release 另测；
- 相对 Stage 4 同配置 Tick 耗时增幅 ≤ 10%（社交样本交错 + 低频窗口）；
- 每 Tick 评估候选数 ≤ `活跃个体数 / eval_interval + 常数`（用计数器断言，不用墙钟）；
- 关系历史增长：5A 不设上限（规格要求历史不删除），在 open issues 标「100,000 Tick 内存趋势未验证」，
  并提供 `social.stats` 计数便于外部监控。

> 实施结果：前两项**未达标**（release 增量 p95 约 +61%~+69%，debug p95 百毫秒量级）。
> 已作为已知偏差记入 `reports/stage-5a/README.md` 性能段与 `stage-5a-open-issues.md` §D，
> 待基准机压测后决定「优化实现」或「调整本节目标」，不以其他指标替换结论。

### 10.3 风险

| 风险 | 影响 | 缓解 |
|---|---|---|
| 版本递增使旧证据哈希不可复现 | Stage 1–4 报告数字「对不上」 | §7.1 显式声明；旧 artifacts 不改写；回归改同版本口径 |
| 基线 JSON 版本头过期 | 所有旧基线解析失败、测试红 | 只改 `sim_version`/`schema_version` 两行 + 一处测试字符串；参数零改动（S5A-Q1） |
| 新 RNG 子流 | 旧档越界 panic | `repair_rng_streams` 迁移 + v5 旧档测试 |
| 照料成本扰动生态 | 种群曲线与 Stage 4 不可比 | 默认成本保守 + 基线声明差异；对照实验只比较「同参数开/关」 |
| 关系历史无界 | 长跑内存增长 | 计数监控 + open issue；不违反「历史不得删除」 |
| 关系统计被误读为结论 | 产品语义造假 | DTO/报告强制带窗口/样本/覆盖率；`unsupported`/`not_modeled` 显式字段 |
| 社会状态与逐 Tick 指纹脱节 | 变更检测粒度变粗 | `full_state_hash` + 窗口计数 + 事件播报；ADR 说明（S5A-Q6） |
| 在并行遍历中改关系 | 不确定 | 候选收集/排序/单线程提交三段式（§4.3） |

### 10.4 待确认问题（需产品/架构裁决）

| ID | 问题 | 建议 |
|---|---|---|
| S5A-Q1 | 版本递增后，是否允许把 `config/stage1~4_baseline.json` 的版本头机械更新到新常量？ | **建议允许**：只改版本两行 + 一处测试字符串，参数零改动；否则旧基线全部过期、回归无法运行 |
| S5A-Q2 | `ReproductionEvent` 粒度 | **建议**每繁殖批一条（同亲代集合同 Tick 合并），与 `BirthRecord` 分层不重复 |
| S5A-Q3 | `SocialTraitProfile` 放 `Organism` 还是独立 registry | **建议**放 `Organism`（随种群快照/克隆；无死亡遗留 map） |
| S5A-Q4 | 是否在 5A 提供只读社会 UI | **建议不提供**，`launch_info.social = "not_exposed"`（§9） |
| S5A-Q5 | 照料默认开启且产生能量流，是否可接受与 Stage 4 生态曲线不可比 | **建议接受**并声明；默认成本保守、待校准 |
| S5A-Q6 | 社会注册表是否进入逐 Tick `rollup`/`tick_fingerprint` | **建议不进入**（O(关系数) 每 Tick）；只进 `full_state_hash` 与快照，ADR 记录 |
| S5A-Q7 | 关系历史是否需要保留上限 | **建议不设上限**（规格硬约束），以计数监控 + open issue 兜底 |
| S5A-Q8 | 5A 是否让 `PairBond` 影响繁殖配偶选择 | **建议不影响**（保 Stage 1–4 生态可比）；仅记录与照料成本生效 |
| S5A-Q9 | `ReproductionEvent` 是否也记录流产/孵化失败 | **建议不记录**；失败属漏斗，事件只表达成功产出（避免与漏斗重复） |

---

## 11. 分批实施顺序

> 每批完成立即 `cargo test --workspace`；涉及前端才追加 `cd app; npm run build`（本阶段预计不涉及）。

| 批次 | 内容 | 出口 |
|---|---|---|
| B1 | 版本常量、`SocialState` 骨架（空注册表）、`SocialParams`、快照 v6 + 迁移 + RNG 补流、`stage5a` 配置、`build_world_stage5a` | 编译通过；旧档 v2–v5 可读；配置测试绿；社会关闭时哈希与行为等价于 Stage 4 结构 |
| B2 | `SocialTraitProfile` + 派生/继承/突变/表达 + `Organism.social` + 哈希 + 查询 DTO（最小） | TEST-013 预备；特性单调性/范围测试 |
| B3 | `PairBond` 生命周期 + 仲裁 + 事件播报 + 历史查询 | SOC-01/02、TEST-014/015 |
| B4 | `ReproductionEvent` 接线（即时 + 孵化）+ 不重复计数断言 | TEST-013 完整 |
| B5 | `Aggregation`/`HomeRangeWindow`/`SocialUnit`/`SocialMembership` + 死亡终止 | SOC-03/05、TEST-016（共居部分）/017 |
| B6 | `CareRelationship` + 成本结算 + 行为冷却机会成本 + 账本断言 | SOC-04、TEST-016 |
| B7 | bridge/runtime/headless 报告 + 证据脚本 + 性能测试 + 报告/ADR/open issues | SOC-06、TEST-013~017、性能与账本证据 |

### 交付物清单

- 代码：`cv-world/src/social/*`、`world.rs`、`life/mod.rs`、`snapshot.rs`、`report.rs`、
  `cv-core/src/version.rs`、`cv-core/src/rng.rs`、`cv-config/src/stage5a.rs`、
  `cv-runtime/src/lib.rs`、`cv-bridge/src/social.rs` + `lib.rs`、`cv-headless/src/{util,commands}.rs`。
- 配置：`config/stage5a_baseline.json`（+ `stage1~4` 版本头机械对齐）。
- 测试：`cv-world/tests/stage5a_social.rs`、`stage5a_snapshot.rs`、`stage5a_perf.rs`、
  `cv-bridge/tests/stage5a_social.rs`、`cv-runtime/tests/stage5a_social.rs`、`stage5a_evidence.rs`、
  `cv-config/src/stage5a.rs` 内单测。
- 文档/证据：`reports/stage-5a/README.md` + `artifacts/`、`docs/stage-5a-open-issues.md`、
  `docs/adr/ADR-0033-social-relations-semantics.md`、`docs/adr/ADR-0034-snapshot-v6-and-version-bump.md`。
- 不新增/不修改：`cv-app` 交互、前端页面、`config/stage*_baseline.md` 的既有参数说明（仅版本相关说明可追加）。

---

## 12. 实施前置检查（确认后执行）

1. `git status` 确认工作区干净（`HEAD 04a2525`）。
2. 记录当前 `full_state_hash` 基线（便于报告「旧版本哈希」对照）。
3. 先落 B1（无社会语义），跑全量测试确认「空社会段」不改变任何 Stage 1–4 结果。
4. B2 起每条新增语义都必须有对应测试，不允许「先实现后补测」。
5. 全程不 `git commit` / `git push`（未获授权）。
