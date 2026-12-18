# ADR-0006：Stage 0 暂不引入 Tauri 与 WebView

- 状态：已采纳
- 日期：2026-12-18
- 相关需求：Stage 0「工程初始化」；PRD Stage 2 才需要观察 UI

## 背景

用户任务书要求「Windows 桌面容器：Tauri」，同时要求 Stage 0 交付一个
**不启动 Tauri、不打开 WebView 也能运行** 的 Headless CLI，并且不得把未实现能力
标记为已完成。

技术架构文档把观察 UI 排在 Stage 2（Stage 0 只要求「Headless 骨架」）。

## 决策

Stage 0 **不创建** Tauri 工程、不引入任何前端依赖。仅：

1. 在 workspace 中为未来 `cv-app` 预留依赖方向（`cv-app` → `cv-world`，单向）；
2. 在 `WorldReport.capability_status()` 中把 `tauri_ui` 显式标记为 `not_implemented`；
3. 在 ADR 中固定未来选型：Tauri 2.x + 前端只做只读渲染，**不得直接改引擎状态**
   （所有变更走命令 → 内核 → 快照/事件回读）。

## 理由

- 引入 Tauri 会立刻带来 `node_modules`、WebView2 运行时、跨平台构建链，
  与「Stage 0 只需可复现内核 + CLI」直接冲突，且会拖慢每次编译验证。
- 用户明确要求「不得把尚未实现的能力标记为已完成」。建一个空 Tauri 壳并宣称
  「桌面容器已完成」属于虚报。
- 先做 Headless 使确定性、性能、快照三条硬指标可以在纯命令行下被反复验证，
  这是 UI 的前提。

## 后果

- 交付物中没有可双击运行的桌面程序；`codex-vitae.exe` 是控制台程序。
  这一点在最终交付说明与 `capability_status` 中均如实标注。
- Stage 2 开工时需要新增 `cv-app` crate 与 `tauri.conf.json`，并在 ADR-0007+ 记录选型。
- 若用户要求 Stage 0 同时交付 UI 壳，需要可作为独立决策变更（会显著扩大本批范围）。
