# ADR-0021：UI 数据通道、双缓冲与命令信封

- 状态：已采纳
- 日期：Stage 2
- 相关：技术架构 §3.2 / §8、PRD §8、ADR-0020、`cv-bridge`、`cv-runtime`

## 背景

需要在“5,000 个体 @ 128×128、10 Hz 刷新”的口径下发布 UI 数据，同时保证：
模拟确定性不被 UI 影响；UI 不能跳结算；所有玩家输入可审计、可拒绝。

## 决策

### 1. 双缓冲发布（读侧克隆）

引擎线程每 `publish_interval_ms` 组装一次 `Published`：

```text
Published { publish_seq, frame: Vec<u8>, status, stats, stage,
            layer_versions, last_result, last_query_ms, last_commit_ms }
```

- `frame` 是二进制个体帧（magic `CVFR`，76 字节头 + 29 字节/个体）；
- `status/stats/stage` 是 JSON DTO（总量、均值、资源、账本残差、阶段栏）；
- 前端用 `published()` 读 JSON、`frame()` 读二进制，两者都只是克隆，不阻塞模拟。

5,000 个体时单帧约 **221 KB**（76 + 5000×29），10 Hz 约 2.2 MB/s，全部在进程内拷贝，
不经过 Named Pipe，也不做磁盘中转。

### 2. 图层走独立、低频、可增量的通道

`Query::Layer { id }` → `LayerGrid`（量化 u16 + min/max + `data_version`）。
运行时保留上次网格：变化格比例 ≤ `bridge.layer_delta_max_ratio` 发增量
（`cell u32 + u16`），否则发全量或区间变化时退化为全量。
前端按 `ui.layer_refresh_hz` 拉取，**只降刷新率，不跳 Tick 结算**。

### 3. 命令信封（可审计、可拒绝）

```text
CommandEnvelope { seq: u64, branch_id: String, target_tick: Option<u64>, command }
```

提交点按固定顺序校验（`cv-bridge::command`）：

1. `branch_id` 必须等于 `main`（Stage 2 只有主分支；分支创建属后续阶段）；
2. `seq` 必须严格递增（重放/乱序拒绝）；
3. `target_tick` 若给出，必须 ≥ 当前 Tick（过期命令拒绝，不允许改历史）；
4. 载荷校验：倍率必须是 1/5/10/50/100；名称 ≤128 字符且无控制字符；ID 必须可解析；
   快照路径非空。

拒绝返回稳定字符串码：`branch_mismatch` / `stale_target_tick` / `seq_out_of_order` /
`invalid_payload` / `queue_full` / `unknown_target` / `not_implemented`。
`CommandResult` 同时带 `applied_at_tick`，UI 必须把拒绝码显示出来。

### 4. 查询在提交点执行

个体详情、族谱、事件、环境格、图层都是 `Query`，由引擎线程在两个 Tick 批次之间执行，
实测耗时写入 `Published.last_query_ms` 与 `last_commit_ms`。
超时（5 s）返回错误响应而不是挂死 UI；引擎不会为查询暂停模拟。

### 5. 墙钟边界

运行时可以用 `Instant` 测吞吐、控发布节奏、计时自动快照；这些值**不进入**
`World` 状态，也不参与任何决策或哈希。模拟内核仍然零墙钟、零系统 RNG。

## 后果

- UI 侧的“实际 Tick/s”是实测值，允许低于目标倍率；UI 不能把它显示成目标值。
- 事件面板只看到环形缓冲内的事件，`EventPage` 同时返回 `total_recorded`/`buffered`，
  前端必须标注截断。
- 未来把个体帧换成 mmap/共享内存只需替换 `frame()` 的实现，协议与校验不变。
