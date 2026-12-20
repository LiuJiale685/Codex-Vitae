# ADR-0034：快照 v6、社会段与语义版本递增

- 状态：已接受（Stage 5A）
- 关联：技术架构 §7/§9、`docs/stage-5a-plan.md`、ADR-0018/0025/0032/0033

## 背景

Stage 4 明确采用「只升快照容器 v4→v5、不动 `SIM_VERSION`/`SCHEMA_VERSION`」的口径，
因为附身是只读观察层。Stage 5A 不同：新增持久化社会状态，且照料成本改变能量流，
属于模拟语义变更。若继续只升容器版本，「同版本可复现」承诺与旧证据对照都会失真。

此外，新增 `RngStreamId::Social` 让 RNG 注册表从 6 条变 7 条，而 v2–v5 快照中的
RNG 是固定长度 JSON 数组，恢复时按索引取流会越界。

## 决策

1. **版本递增**：
   - `SIM_VERSION`：`0.3.0-stage3` → `0.4.0-stage5a`；
   - `SCHEMA_VERSION`：`3` → `4`；
   - `SNAPSHOT_FORMAT_VERSION`：`5` → `6`；
   - `SOCIAL_SCHEMA_VERSION = 1`、`SOCIAL_TRAIT_SCHEMA_VERSION = 1`（段内独立演进）。
2. **基线版本头机械对齐**：`config/stage1~4_baseline.json` 只改 `sim_version`/
   `schema_version` 两行（参数数值零改动），否则版本门槛会让全部旧基线过期。
   这是 ADR-0019「版本唯一事实源」的直接后果，不是修改 Stage 1–4 行为。
3. **快照 v6 新段**：`[u32 SOCIAL_SCHEMA_VERSION][JSON SocialState]`，追加在
   `possession` 段之后；派生索引用 `#[serde(skip)]`，恢复后重建。
4. **迁移**：
   - `SNAPSHOT_MIGRATABLE_VERSIONS = [2,3,4,5]`；
   - v2–v5 缺失 `social` 段 → 空社会注册表（`enabled=false`），不补造关系；
   - 恢复后 `repair_rng_streams()` 按 `(seed, id, branch_namespace)` 补齐缺失子流，
     已存在子流状态不变；
   - 迁移不重编号 ID，不改写亲子边/事件。
5. **哈希**：`full_state_hash` 新增 `social.state_hash()`；`Organism.social` 经
   `Population::state_hash` 自然覆盖。逐 Tick `tick_fingerprint` 不加入社会注册表，
   避免每 Tick O(关系数) 扫描；社会确定性由 `full_state_hash`、快照与窗口计数保证。
6. **旧证据不可逐位复现**：`full_state_hash` 含 `config.sim_version`，旧哈希必然变化。
   Stage 1–4 报告与 artifacts 不回填、不改写；`reports/stage-5a/README.md` 显式声明
   这是语义版本变更的预期结果，回归口径改为同版本/同配置/同种子/固定线程数。

## 后果

- 旧档可读（空社会段），但恢复后社会默认关闭；需要社会行为时必须用 Stage 5A 基线重开。
- 新增基线 `config/stage5a_baseline.json`（Stage 4 全量数值 + `social` 段）。
- 任何未来社会段字段变更都必须递增 `SOCIAL_SCHEMA_VERSION` 或 `SCHEMA_VERSION`，
  不得静默改语义。
