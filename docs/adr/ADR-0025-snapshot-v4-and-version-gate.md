# ADR-0025：快照 v4、版本门禁与旧档迁移

- 状态：已采纳
- 日期：2026-12-20
- 相关需求：Stage 3（PRD §7.2、PED-TEST-012）、Stage 2 复检缺陷 #3

## 背景

Stage 1 的 `snapshot_from_bytes` 只比较容器头与 payload 内部的 `schema_version`，
既不与编译期 `SIM_VERSION` / `SCHEMA_VERSION` 比较，也不交叉校验 `sim_version`。
Stage 3 会向 Genome 增加 `development_mode` 并新增动态环境、天气、水量账本、
行为、漏斗、灾害与播报状态，必须先把版本门禁建立起来，否则旧档会被静默半读。

## 决策

1. **版本常量**升级：`SIM_VERSION = "0.3.0-stage3"`、`SCHEMA_VERSION = 3`、
   `SNAPSHOT_FORMAT_VERSION = 4`；`SNAPSHOT_MIN_READABLE_VERSION` 仍为 2。
2. **当前格式严格匹配**：`format_version == 4` 时，`schema_version` 与 `sim_version`
   必须分别等于编译期常量，且容器头与 payload 内配置一致；任一不符直接拒绝。
3. **旧格式走注册迁移**：v2 / v3 在 `SNAPSHOT_MIGRATABLE_VERSIONS` 白名单内，
   读取后迁移到 v4；v1 与白名单外版本拒绝。迁移只补缺失字段：
   - Genome 缺失 `development_mode` 时补 `Oviparity`；
   - 空气湿度由静态水分表派生，水量账本以「初值 = 当前」起步（残差从 0 开始）；
   - 行为/漏斗/灾害/播报状态初始化为空窗口或 Idle。
   迁移**不重编号 ID、不改写亲子边与历史事件**。
4. **迁移后版本对齐**：迁移完成后调用 `World::adopt_current_versions()`，
   把配置里的 `sim_version` / `schema_version` 更新为当前常量，避免再次保存时
   出现「v4 容器 + 旧 sim_version」的自相矛盾存档。
5. **`SnapshotMeta` 增加 `migrated_from`**：`format_version` 仍报告文件原本的容器版本，
   调用方可据此显示「由 v3 迁移」。当前格式为 `None`。

## 理由

- 版本不一致静默加载会让「账本/行为语义变了但存档照跑」成为不可发现的错误。
- 先宽后严会污染已有证据；把迁移做成白名单 + 显式元信息，既保留 PED-TEST-012
  要求的旧档可读，又让「不可迁移」变成明确失败而不是空世界。
- 迁移只补默认值，不生成任何历史事件，符合「历史事件不可改写」。

## 后果

- 任何后续 schema 字段必须带 `#[serde(default)]` 或提供迁移规则，否则旧档迁移会失败。
- `config/stage1_baseline.json` / `stage2_baseline.json` 的版本头同步为新常量
  （参数值不变），否则现有解析测试与 `--config stage2` 会因版本门禁拒绝。
- 证据报告必须记录快照 `migrated_from`，不得把迁移档说成原生 v4 档。
