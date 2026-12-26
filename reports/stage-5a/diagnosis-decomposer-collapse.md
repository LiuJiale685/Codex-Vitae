# 诊断：分解者灭绝与食物网连锁衰减

> 触发来源：桌面端试用反馈——「世界初始生产者 900 左右、消费者 100 左右、分解者几十个，
> 随着时间进展分解者死完了，生产者与消费者也在减少」。
> 结论对象：`config/stage4_baseline.json`（桌面端实际加载，`cv-app/src/main.rs`）与
> `config/stage5a_baseline.json`（同构参数，本文全部取证所用）。
> 取证方式：`codex-vitae.exe run --config ... --ticks N --report ...`，seed `12345`，
> 全部结论逐位可复现（同配置两次运行 `state_hash` 一致）。
> 本文件只记录诊断，**未修改任何源码或配置**。

## 1. 结论摘要

用户观察到的现象**真实存在且可复现**，但它不是随机异常，也不是账本/崩溃类 Bug：
**在现有参数下，分解者「首日大批饿死 → 数量退化到个位数 → 最终归零」是必然结果**，
其后生产者与消费者的持续减少是这条链的下游后果。

需要澄清的是：本文推翻了两个看起来合理、但实测不成立的假设。

| 假设 | 判定 | 证据 |
|---|---|---|
| 碎屑池初始为 0（`InitialPools::default` 全 0）导致分解者无食可吃 | **不成立** | t=1440 时全局 `detritus_c` 已达 527,402，`detritus_energy` 达 18,459,074（[mixed_t1440.json](artifacts/diagnosis-decomposer-collapse/mixed_t1440.json)） |
| 安全网只投元素不附赠能量，导致同化无能量可用 | **不成立** | [env/mod.rs](../../crates/cv-world/src/env/mod.rs) 的 `deposit_safety_net` 按 `detritus_energy_per_c` 同比例配送能量，实测 `detritus_energy / detritus_c ≈ 35`，与 `energy_density.detritus` 一致 |

同样需要澄清：分解者**不是「完全不繁殖」**。它们走卵生路径（`DevelopmentMode::Oviparity`，
`incubation_ticks = 4320`，即 3 模拟日），后代先在 `BroodPools` 中孵化，因此
`population.asexual_births` 计数为 0 并不代表没有繁殖。t=8640 时 `D=0`、t=10080 时 `D=10`，
正是卵孵化补员的结果——这条补员路径太慢，救不回种群。

## 2. 复现与时间序列

`config/stage5a_baseline.json`，seed 12345，初始 500（P=275 / C=150 / D=75）：

| Tick | 模拟时间 | 存活 | 生产者 | 消费者 | 分解者 | 可利用 N |
|---|---|---|---|---|---|---|
| 0 | 第 0 天 | 500 | 275 | 150 | 75 | 147,440 |
| 1440 | 第 1 天 | 472 | 275 | 150 | 47 | 147,801 |
| 2880 | 第 2 天 | 1022 | 825 | 150 | 47 | 148,155 |
| 5760 | 第 4 天 | 1020 | 844 | 131 | 45 | 148,887 |
| 6240 | 第 4.3 天 | 783 | 648 | 113 | 22 | — |
| 8640 | 第 6 天 | 629 | 560 | 69 | **0** | 149,004 |
| 10080 | 第 7 天 | 639 | 541 | 88 | 10 | 149,003 |
| 11520 | 第 8 天 | 608 | 542 | 64 | 2 | — |
| 12960 | 第 9 天 | 581 | 538 | 43 | **0** | — |
| 14400 | 第 10 天 | 534 | 500 | 34 | 0 | 149,255 |
| 20160 | 第 14 天 | 2 | 0 | 2 | 0 | 149,254 |

数据源：[mixed_t0](artifacts/diagnosis-decomposer-collapse/mixed_t0.json) …
[mixed_t20160](artifacts/diagnosis-decomposer-collapse/mixed_t20160.json)。

与用户描述对齐：t≈2880–5760 时约「生产者 800+、消费者 130+、分解者 45」，正是他看到的画面。
分解者在第 4～9 天之间反复触底（45 → 22 → 0 → 10 → 2 → 0），最终不可逆归零。

## 3. 关键否证实验：不是缺食物

用纯分解者配置（`detritivore = 1.0`，其余营养级权重 0）做单变量消融，跑 1440 Tick：

| 实验 | 变量 | 分解者存活 | 饥饿死亡 | 全局碎屑碳 |
|---|---|---|---|---|
| 供给 1× | 基线 | 84 | 416 | 524,736 |
| 供给 100× | `c_deposition_per_tick` 0.05 → 5.0 | **84** | **416** | 52,473,600 |

数据源：[onlydet_supply1x](artifacts/diagnosis-decomposer-collapse/onlydet_supply1x.json)、
[onlydet_supply100x](artifacts/diagnosis-decomposer-collapse/onlydet_supply100x.json)。

**碎屑总量提升 100 倍，死亡数一个不差。** 碎屑与能量在全局层面极度充裕，
分解者却仍精确死掉 416/500（83.2%）。这把「资源供给不足」从候选原因中排除。

同样的结论在密度维度上复现（默认参数，1440 Tick）：

| 初始数量 | 存活 | 存活率 |
|---|---|---|
| 20 | 6 | 30.0% |
| 60 | 9 | 15.0% |
| 120 | 16 | 13.3% |
| 250 | 43 | 17.2% |
| 500 | 84 | 16.8% |

数据源：[onlydet_n20](artifacts/diagnosis-decomposer-collapse/onlydet_n20.json) … `onlydet_n250`。
密度越低存活率越高，但即使只有 20 个个体（无拥挤、斑块分散），仍有 70% 饿死。
这说明主因不是拥挤，而是**单个个体层面的取食效率问题**。

## 4. 根因：取食比例是「自身体碳的固定比例」，不是「取到够用为止」

定位到 [decomposer.rs](../../crates/cv-world/src/life/decomposer.rs) 的取食段：

```rust
let demand_c = own_c * dec.max_detritus_fraction_per_tick;
let available_c = env.detritus_c_at(cell);
let fraction = if available_c > 0.0 {
    (demand_c / available_c).min(1.0)
} else {
    0.0
};
let (take_c, take_n, take_p, take_energy) =
    env.take_detritus(cell, fraction, dec.min_detritus_mass);
```

`demand_c` 的含义是「**我最多吃自身体碳的 20%**」，属于**上限**；
但它的值域必须与**同一格内可得的 `available_c`** 一起看。当某格的 `detritus_c` 远大于
`own_c × 0.2` 时，`fraction` 变得很小，实际取到的 `take_c` 精确等于 `demand_c`——
即「能吃多少」被自身体量锁死，与格内丰度无关。

再看能量结算（同文件 L139-142）：

```rust
let available_energy = (take_energy - take_energy_used).max(0.0);
let demand = maintenance_e * mass_scale;
let from_food = available_energy.min(demand);
let shortfall = (demand - from_food).max(0.0);
```

取到的碎屑能量要**先扣掉同化成结构能的部分**（`take_energy_used`），剩余才可用于维持。
问题在于同化效率只有 `assimilation_efficiency = 0.3`，且同化量还要被
`take_energy / living_biomass` 再次夹住（L104-109）。两级折损叠加后，
**按自身体碳 20% 的取食量所能提取的可用能量，低于维持代谢需求**，于是
`shortfall > 0` → 走 `starvation_health_loss_per_tick = 0.05` →
20 Tick 后健康归零 → 成批死亡。

这就是为什么死亡是**批次式**的（t=21 存活 500、t=25 剩 404），
也是为什么增加全局供给完全无效：`demand_c` 由自身体量决定，格内堆再多碎屑也吃不下。

### 4.1 取食比例扫描（决定性证据）

把 `max_detritus_fraction_per_tick` 从基线 0.2 往下调，跑 1440 Tick：

| `max_detritus_fraction_per_tick` | 分解者存活 | 饥饿死亡 |
|---|---|---|
| 0.001 | **465** | 35 |
| 0.0015 | 370 | 130 |
| 0.002 | 277 | 223 |
| 0.003 | 165 | 335 |
| 0.005 | 84 | 416 |
| 0.05 | 84 | 416 |
| 0.2（基线） | 84 | 416 |

数据源：[onlydet_cap0.001](artifacts/diagnosis-decomposer-collapse/onlydet_cap0.001.json) …
[onlydet_cap0.2](artifacts/diagnosis-decomposer-collapse/onlydet_cap0.2.json)。

**单调、可复现、方向明确：取食上限越小，存活越多。** 这与「取食量被自身体量锁死」
的解释完全一致，且与「缺食物」的假设互相矛盾——若是缺食物，降低取食上限只会更饿。

机制解释：`take_c` 被压低后，`take_energy` 也低，但 `take_energy_used`（同化消耗）
同步下降，`available_energy` 反而相对维持需求的**占比**上升；同时
`by_energy = take_energy / living_biomass` 的夹制不再成为瓶颈。
换言之，当前参数下「多吃」是净亏的：多取的部分主要转化为结构能（需付同化成本），
没有变成可用能量。

### 4.2 上游成因：`assimilation_efficiency` 与 `energy_density` 不匹配

`assimilation_efficiency = 0.3`、`energy_density.detritus = 35`、`living_biomass = 50`。
同化 1 单位碎屑碳，得到的结构能是 `0.3 × 50 = 15`，而投入的碎屑能量是 `1 × 35 = 35`。
**同化本身是纯能量亏损（35 进 15 出）**，差额 20 由 `mineralized` 一起回归大气。
真正可用的只有 `take_energy - take_energy_used`，而这部分被 0.3 的效率压得很薄。
这组数值在 `ecology.pending_calibration = true` 的标注下属于**未校准原型值**，
当前组合无法支撑分解者自养。

## 5. 为什么生产者与消费者也随之衰减

分解者归零后，碎屑停止矿化，但**这不是衰减的充分原因**——实测可利用 N 全程在增长
（147,440 → 149,255），未出现养分耗尽。真正的主因是**碎屑池单向膨胀**：

| Tick | 碎屑碳 | 碎屑能量 | 大气 CO₂ | 可利用 N |
|---|---|---|---|---|
| 0 | 0 | 0 | 1,000,000 | 147,440 |
| 5760 | 2,110,071 | 73,852,488 | 1,009,643 | 148,887 |
| 10080 | 3,706,178 | 129,716,245 | 1,010,422 | 149,003 |
| 20160 | **7,420,514** | **259,717,980** | 1,012,090 | 149,254 |

安全网每 Tick 按格投放 `0.05` 碳（×陆地格数），而分解者的消耗量与之同量级甚至更低
（纯分解者对照下，有/无分解者的碎屑碳差仅 ≈6,048，约为安全网同期投放量）。
于是碎屑池成为**只进不出的碳汇**：碳被安全网持续搬进碎屑池，矿化回路断开后无法返回大气与可利用池。

生产者侧：`producer.rs` L106-116 的固碳量受
`light_factor = light / (light + light_half_saturation)` 与 `water_factor` 联合约束，
碎屑堆积不直接压制光合；但生存空间与局部格位竞争（分解者腾出的格位被生产者占据、
`max_population = 5000` 的容量与 `PATCH` 落点机制）叠加养分再吸收效率下降，
表现为 t=5760 之后生产者从 844 缓慢滑向 500、再崩到 0。
消费者依赖生产者生物量，随之从 131 衰减到 2（t=20160）。

t=20160 时 `alive = 2`、`P = 0`，食物网已实质崩溃。这与
[decomposer.rs](../../crates/cv-world/src/life/decomposer.rs) L136-138 已记录的历史故障模式
（「分解者全体饿死 → 碎屑无人矿化 → 可利用 N/P 只减不增 → 整个食物网崩溃」）
在**后果**上同构，但在**触发路径**上不同：本次并非 N/P 短缺（实测 N 在涨），
而是能量同化效率不足 + 碎屑单向沉积。

## 6. 正常与否的判定

| 维度 | 判定 |
|---|---|
| 账本守恒 | **正常**。LEDGER-001～004 相对残差 1e-14 量级，全部通过；无负池（LEDGER-006 = 0 次） |
| 确定性 | **正常**。同配置两次运行 `state_hash` 完全一致（`4c35590dfab6f5a1`） |
| 代码缺陷 | **未见崩溃/漏算类缺陷**。死亡均按 `Starvation` 正常结算并降级到碎屑池 |
| 生态可用性 | **不正常**。当前参数下无稳态，崩溃时间只是被推到第 4～9 天 |

**一句话结论：机制按设计执行，但参数未校准，导致生态必然崩溃。**
这不是「这个版本有 Bug」，而是「这个版本的生态参数还不能用」——
`ecology.pending_calibration = true` 与 `stage-5a-open-issues.md` 已如实标注这一状态。

## 7. 未闭合项（如实标注）

1. **取食比例的最优区间未定**。扫描显示 0.001 时存活率最高（93%），但这是
   「少吃到几乎不进食」的退化方向，不能直接作为修订值。需要与
   `assimilation_efficiency`、`energy_density` 联合标定，本文不做参数推荐。
2. **安全网沉积速率与分解者消费速率的配平未做**。当前 `0.05/格/Tick` 的投放
   与分解者的实际消耗不同量级，长期看是净沉积；合理值取决于目标稳态，未标定。
3. **生产者中后期衰减的完整归因未拆解**。已确认不是 N/P 短缺，但
   「格位竞争 / 容量上限 / PATCH 落点几何」各自贡献多少，需要单独消融，
   本文只给出方向性判断。
4. **桌面端 `stage4_baseline.json` 与本文所用 `stage5a_baseline.json` 参数同构性**，
   基于配置比对；未在桌面端做逐 Tick 采样验证（`cv-headless` 不认 Stage 4 专属键
   `observation` / `possession`，无法直接复跑该文件）。

## 8. 待决策（未执行，等用户确认）

以下方向都涉及参数或实现改动，**本文档不代为执行**：

- **A. 修 `max_detritus_fraction_per_tick` 语义**：当前是「自身体碳的固定比例上限」，
  与其他营养级「吃到够用为止」的直觉不符。改为按维持需求反推目标取食量，
  可能比调数值更根本。
- **B. 重标定分解者的能量学三元组**：`assimilation_efficiency` /
  `energy_density.detritus` / `reserve.starting_fraction_of_maintenance` 联合标定，
  使「同化 1 单位碎屑」的净可用能量覆盖维持代谢。
- **C. 配平安全网沉积与矿化速率**：让碎屑池达到稳态而非单向膨胀，
  否则无论分解者参数怎么调，长期都是碳汇黑洞。
- **D. 缩短分解者孵化期或提高其繁殖频率**：当前 `incubation_ticks = 4320`（3 天），
  在个体首日就大批死亡的前提下，补员速度远跟不上损失速度。

## 9. 证据文件

全部位于 [artifacts/diagnosis-decomposer-collapse/](artifacts/diagnosis-decomposer-collapse/)：

| 文件 | 内容 |
|---|---|
| `mixed_t{0,1440,2880,5760,6240,8640,10080,11520,12960,14400,20160}.json` | 混合种群完整时间序列 |
| `mixed_t10080_rerun.json` | 确定性复现校验（与 `mixed_t10080` 哈希一致） |
| `onlydet_supply1x.json` / `onlydet_supply100x.json` | 供给 1× vs 100× 对照 |
| `onlydet_cap{0.001,0.0015,0.002,0.003,0.005,0.2}.json` | 取食上限扫描 |
| `onlydet_n{20,60,120,250}.json` | 初始密度对照 |

复跑命令（Windows PowerShell）：

```powershell
$exe = 'D:\cargo-target\CodexVitae\release\codex-vitae.exe'
& $exe run --config 'config/stage5a_baseline.json' --ticks 10080 `
    --report 'D:\cargo-target\cvdiag\lp10080.json' --quiet
```
