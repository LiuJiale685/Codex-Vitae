# ADR-0020：桌面容器与线程边界（Tauri 2 + 引擎线程 + 只读桥接）

- 状态：已采纳
- 日期：Stage 2
- 相关：技术架构 §2–3、PRD §8、ADR-0006（此前推迟 Tauri）、ADR-0021（数据通道）

## 背景

Stage 0–1 交付的是 Headless CLI；Stage 2 需要 Windows 桌面窗口。
PRD/技术架构要求：模拟内核运行在应用进程内的工作线程，UI 通过命令/事件拿摘要快照，
**不默认使用 Named Pipe 跨进程序列化 1–3 万实体**；UI 不得直接写 `WorldState`。

## 决策

### 1. 进程与 crate 分层

```text
cv-app (bin, Tauri 2)      仅 IPC 适配：invoke 命令 → EngineHandle / 查询回包
cv-runtime (lib)           引擎线程、双缓冲发布、命令队列、指标、自动快照
cv-bridge  (lib)           只读 &World → UI DTO（二进制/JSON）
cv-world   (lib)           模拟内核（World/Archive/Identity/Snapshot）
cv-config  (lib)           基线解析（ADR-0024）
```

`cv-runtime` 不依赖 Tauri：线程与命令语义可以在普通 `cargo test` 里验证，
GUI 只是薄壳。这一点让 UI-004（只读隔离/越界拒绝）成为自动化门禁而不是人工检查。

### 2. 单写者模型

- `World` 由 `EngineHandle::spawn(world, cfg)` **移入**引擎线程栈；
  外部只拿到 `EngineHandle`（`&self` 方法）与 `Published` 只读克隆。
- 没有 `Arc<Mutex<World>>`、没有 `&mut World` 出货路径：
  结构上不存在“UI 直接改状态”的代码可写点。
- 命令与查询在引擎循环的**提交点**处理（上一批 Tick 已提交、下一批未开始），
  不会打断 Tick 中段的双缓冲结算。

### 3. 发布节奏与模拟解耦

- `runtime.publish_interval_ms`（墙钟）决定 UI 帧刷新；Tick 推进按目标倍率累积，
  高倍率下受 `max_ticks_per_batch` 限制。
- 吞吐不足时：`Published.status` 同时带 `target_speed` 与 `actual_ticks_per_sec`，
  `speed_saturated` 标记是否跑满；UI 必须并列显示，不许只显示倍率。
- 渲染帧率由前端 `requestAnimationFrame` 测量后经 `set_render_fps` 回读，
  与模拟吞吐分列展示。

### 4. 前端技术

TypeScript + Vite + PixiJS（WebGL）；地图热力图为 GPU 纹理（CanvasSource），
个体为精灵容器（Stage 2 规模 5,000；后续若需要可换 ParticleContainer，不改协议）。

## 后果

- 应用崩溃不会把半提交状态写回磁盘（提交点之外没有写路径）。
- `cargo test --workspace` 会编译 Tauri 依赖；这换来的是 GUI 之外的全部契约可测。
- 引擎线程独占 CPU 一个核心的少量时间片（循环 sleep 2ms），高倍率下吞吐由
  Tick 成本决定，不由 UI 决定。
