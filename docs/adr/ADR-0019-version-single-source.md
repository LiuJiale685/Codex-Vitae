# ADR-0019：版本号以编译期常量为唯一事实源

- 状态：已采纳
- 日期：2026-12-19
- 相关：ADR-0002（快照格式）、ADR-0018（快照 v2 不兼容）、`config/stage1_baseline.json`

## 背景

修复前存在三处版本声明且互不一致：

- `cv-core::version` 仍写 `SIM_VERSION = 0.1.0-stage0`、`SCHEMA_VERSION = 1`；
- `config/stage1_baseline.json` 已声明 `0.2.0-stage1`、`schema_version = 2`；
- 配置解析器把 `sim_version` / `schema_version` / `generation_version` 只放在
  白名单里，**从不读取赋值**；
- `WorldReport` 直接写编译期常量，因此用 Stage 1 基线运行，报告仍标成
  `0.1.0-stage0 / schema 1`。

这破坏了 Stage 0 定下的「同版本才要求同结果」前提：报告上的版本不能代表实际
运行的世界配置。

## 决策

1. `cv-core::version` 的常量是版本的**唯一事实源**：
   - `SIM_VERSION = "0.2.0-stage1"`
   - `SCHEMA_VERSION = 2`
   - `GENERATION_VERSION = 1`（地理算法未变）
   - `GENOME_VERSION = 0`（Genome v0 冻结）
2. 基线 JSON 中的 `sim_version` / `schema_version` / `generation_version`
   **必须复述常量值**；解析时逐项校验，不一致直接报错并提示基线已过期。
   不允许「配置文件覆盖版本」——否则同一二进制可产出不同版本标识的世界。
3. 解析成功后，把校验过的值写入 `WorldConfig`；
   `WorldReport` 的版本字段改为读取 `WorldConfig`（不再读常量），
   保证报告、快照、世界状态三处版本同源。
4. `genome_version` 仍取 `GENOME_VERSION` 常量：它不属于 `WorldConfig` 字段，
   且 Genome v0 在本阶段冻结。

## 理由

- 单一事实源让「报告版本 = 快照版本 = 实际运行为它盖章的版本」成为结构保证，
  而不是靠文档约定。
- 基线文件仍保留版本字段便于人读与审计，但退化为**断言**而非**输入**；
  任何漂移都会在加载时暴露。
- 版本字符串参与 `full_state_hash`，因此版本升级会改变哈希——这是有意的：
  不同内核版本本来就不应互相比对哈希。

## 后果

- `config/stage0_baseline.json`（`0.1.0-stage0 / 1`）会被版本校验拒绝，
  与 ADR-0018 的「历史证据」定位一致；已有测试
  `config::tests::stage0_baseline_is_rejected_as_historical_evidence`。
- 每次阶段版本升级必须同时改常量与基线 JSON，否则基线测试
  `loads_repository_baseline` 会失败。
- `reports/stage-1/artifacts/*` 是本次版本修复之前生成的，其中
  `sim_version` 仍为 `0.1.0-stage0`；它们同样只代表生成当时的行为，
  需要当前版本数据时应重新运行生成。
