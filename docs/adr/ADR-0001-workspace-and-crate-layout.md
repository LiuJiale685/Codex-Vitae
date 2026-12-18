# ADR-0001：工程结构与 crate 划分

- 状态：已采纳
- 日期：2026-12-18
- 相关需求：Stage 0「工程初始化」；技术架构 §2 分层

## 背景

Stage 0 需要同时满足「可复现内核」「Headless CLI」「后续 Tauri 桌面 UI」三类消费方。
架构文档要求目录上分离：模拟内核、世界数据模型、随机数系统、空间索引、Tick 调度、
配置管理、序列化存档、Headless CLI、自动化测试、桌面 UI。

## 决策

采用 Cargo workspace，单一仓库，按**依赖方向**而非按功能堆切分 crate：

| crate | 职责 | 依赖 |
|---|---|---|
| `cv-core` | 底座：单位、版本、WorldConfig、RNG、ID 分配器、稳定哈希、二进制编解码、Genome v0 骨架 | 仅 `serde` |
| `cv-world` | 世界层：地理生成（noise/terrain/hydrology/metrics）、空间索引、Tick 调度、世界聚合、快照、报告 | `cv-core` |
| `cv-headless` | CLI 可执行文件 `codex-vitae` | `cv-core`、`cv-world` |

未来 `cv-app`（Tauri 壳）只依赖 `cv-world`，不反向被依赖；`cv-world` 不感知任何 UI 类型。

用户任务书列的 10 个目录主题，通过**模块**而非 crate 实现，避免 crate 数量膨胀
（每次编译都要重新链接）。映射关系：

- 模拟内核 → `cv-world::world`
- 世界数据模型 → `cv-core::config` + `cv-core::genome`
- 随机数系统 → `cv-core::rng`
- 空间索引 → `cv-world::spatial`
- Tick 调度 → `cv-world::scheduler`
- 配置管理 → `cv-core::config` + 仓库根 `config/`
- 序列化与存档 → `cv-core::binary` + `cv-world::snapshot`
- Headless CLI → `cv-headless`
- 自动化测试 → 各 crate 内联单测 + `cv-headless/tests/`
- 桌面 UI → 预留 `cv-app`，Stage 0 不实现

## 理由

1. **依赖方向可强制**：crate 边界由 Cargo 在编译期强制，比目录约定可靠。
2. **编译增量友好**：改 `cv-core` 只重编两个下游；改 CLI 不重编内核测试。
3. **无生态膨胀**：仅 `serde` + `serde_json`。不使用 `rand`、`nalgebra`、`clap`，
   避免把「可复现」交给第三方默认行为（见 ADR-0003）。

## 后果

- 新增系统（生态、社会）应按依赖方向新增 `cv-sim` 之类 crate，而不是往 `cv-world` 塞。
- `cv-core` 必须保持「无世界语义」，否则会反向依赖 `cv-world`。
