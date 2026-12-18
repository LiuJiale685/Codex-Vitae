# ADR-0003：RNG 子流体系（PCG32 + SplitMix64 派生）

- 状态：已采纳
- 日期：2026-12-18
- 相关需求：Stage 0「随机数系统 RNG」

## 背景

硬约束：

- 至少区分 6 个子流：世界生成 / 环境 / 生命变异 / 繁殖 / 灾害 / 实验干预。
- **一个子系统新增随机调用，不得改变其他子系统的随机序列。**
- 随机状态可序列化与恢复。
- 禁止在模拟逻辑中随意调用不可控的系统随机数。
- 实验分支（branch）之间随机序列也要可分离。

## 决策

1. **算法**：PCG-XSH-RR 32 位变体，128 位状态（`state: u64` + `increment: u64`）。
   自行实现（约 40 行），不引入 `rand` crate。
2. **子流派生**：`SplitMix64(world_seed ^ mix(stream_id) ^ mix(branch_namespace))`
   生成 `(state, increment)`。每个子流有独立的 128 位状态，物理上互不影响。
3. **子流枚举**：`RngStreamId { WorldGeneration, Environment, LifeMutation, Reproduction, Disaster, Experiment }`，
   索引即派生输入，顺序冻结（`ALL` 数组顺序变更等价于破坏兼容性）。
4. **分支**：`RngRegistry::fork_branch(branch_namespace)` 用同一 `world_seed` 但不同
   `branch_namespace` 重新派生全部子流。分支与主线、分支与分支之间序列互不相关。
5. **地理生成不消耗运行态 RNG**：地形噪声全部走 `cv-world::geo::noise` 的整数哈希
   （`mix64`）。这是结构性保证——调整地理生成细节永远不会扰动生态子流。
6. **禁止系统随机**：workspace 内无任何 `std::time` / `SystemTime` / `RandomState` 参与
   模拟决策。`HashMap` 一律不用（用 `BTreeMap`）。CI 可用 `grep` 审计。

## 理由

- 「按子流分状态」而不是「按调用点拆种子」，是唯一能同时满足
  「独立」+「可恢复」+「分支」三者且实现简单的方案。
- 不引入 `rand`：`rand` 的 `StdRng` 算法随版本可能变化，且跨平台 `HashMap` 迭代顺序
  等细节不可控；自实现让字节级行为完全可审计。

## 后果

- 新增子流必须追加到 `RngStreamId` 末尾并递增 RNG 派生版本，否则旧档序列会漂移。
- `draws` 计数在构造期预热后归零，保证 `draws()` 等于「实际对外发放的随机数个数」。
