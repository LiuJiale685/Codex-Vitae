# ADR-0010：Stage 1 生态内核的 crate 归属

- 状态：已采纳
- 日期：2026-12-19
- 相关需求：Stage 1「最小生态闭环与身份历史」

## 背景

Stage 0 的 workspace 是 `cv-core`（底座）/ `cv-world`（地理与 Tick 骨架）/
`cv-headless`（CLI）。Stage 1 要加入个体、能量与 C/N/P 账本、功能群过程、
繁殖、档案与事件日志。

三个候选：

- **A**：全部放进 `cv-world`，新增子模块。
- **B**：新建 `cv-sim` crate 承载生态内核，`cv-world` 只保留地理与调度。
- **C**：新建多个 crate（`cv-life`、`cv-ledger`、`cv-archive`）。

## 决策

采用 **A**。`cv-world` 内新增六个模块：

```
crates/cv-world/src/
  env/         环境场（温度/光照/水分，静态派生）
  ledger/      双账本（能量 E / 干物质 M）与 C/N/P 分账
  life/        功能群过程：producer / consumer / decomposer / mortality
  reproduction/ R0 繁殖与突变
  archive/     出生/亲子/死亡档案事务与谱系查询
  event/       事件日志
```

`cv-core` 只增加**与模拟机制无关**的纯数学与 schema：
`allometry`（异速公式）、`life_history`（生活史参数换算）、`prototypes`（原型模板）。

## 理由

- 生态过程需要读写同一个 `World`（空间索引、地理、RNG 子流、个体表）。
  B/C 方案要么产生跨 crate 的循环依赖，要么必须把 `World` 拆成多个半成品结构，
  在 Stage 1 的规模下纯属自伤。
- Stage 0 的 `TickPhase` 骨架（`Environment → Life → Ecology`）本来就在
  `cv-world`，生态逻辑贴着阶段走最容易保持「只填肉不换骨架」。
- `cv-sim` 的拆分动机是 Stage 3 之后「多套模拟规则并行 + 实验分支」，
  那时才有真实的边界需要。提前拆会把 Stage 1 拖入无收益的重构。

## 后果

- Stage 3 若真的需要 `cv-sim`，`env/ledger/life/reproduction/archive/event`
  可以整体平移，因为它们之间只通过 `World` 的公开方法与数据结构耦合。
- `cv-world` 的体积会显著增长，模块边界必须靠 `mod` 声明与可见性控制，
  不能靠 crate 边界强制。这要求后续每次新增能力都先确认归属模块。
- `cv-headless` 不直接依赖任何生态实现细节，只通过 `cv-world` 的公开 API 驱动。
