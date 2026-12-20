//! 引擎线程、双缓冲发布、命令队列与实测指标（ADR-0020 / ADR-0021）。
//!
//! 线程模型：
//! ```text
//! UI 线程 ──submit(CommandEnvelope)──► 命令通道 ─┐
//!          ──query(Query)─────────────► 查询通道 ─┤
//!                                                  ▼
//!                                        引擎线程（独占 &mut World）
//!                                          ├─ 提交点：处理命令/查询
//!                                          ├─ 推进 Tick 批
//!                                          └─ 发布 Published（RwLock）
//! UI 线程 ◄──published()── 只读快照 ───────────┘
//! ```
//!
//! 硬约束：
//! - `World` 只存在于引擎线程栈上，`EngineHandle` 不提供任何 `&mut World`；
//! - 命令/查询只在「上一批 Tick 已提交、下一批未开始」的提交点执行，
//!   不会打断 Tick 中段的双缓冲结算；
//! - 命令必须通过 `CommandEnvelope` 校验（分支 / 序号 / 目标 Tick / 载荷），
//!   越界一律返回稳定拒绝码；
//! - 本层可以用墙钟（度量吞吐、发布节奏），但墙钟**不进入**模拟状态，
//!   也不影响任何决策，因此不破坏确定性。

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, Sender, SyncSender};
use std::sync::{Arc, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cv_bridge::command::ValidationContext;
use cv_bridge::{
    command::{CommandEnvelope, CommandReject, CommandResult, EngineCommand},
    events::{query_events, EventFilter, EventPage},
    individual::IndividualDetail,
    layers::{build_layer, encode_layer, layer_payload, LayerGrid, LayerId, LayerStatus},
    pedigree::{PedigreeRequest, PedigreeView},
    possession::PossessionView,
    stats::{collect_stats, RuntimeMetrics, TrendPoint},
    status::{status as build_status, EnvCellInfo},
    FrameHeader, OrganismSprite, StageInfo, WorldStatus,
};
use cv_config::stage2::Stage2Baseline;
use cv_config::stage3::Stage3Baseline;
use cv_config::stage4::Stage4Baseline;
use cv_config::stage5a::Stage5ABaseline;
use cv_core::WorldConfig;
use cv_world::env::DynamicsParams;
use cv_world::possession::PossessionParams;
use cv_world::world::World;

/// 运行时配置（由 Stage 2 基线与启动参数合成）。
#[derive(Debug, Clone)]
pub struct RuntimeConfig {
    pub branch_id: String,
    pub target_speed: f64,
    pub start_paused: bool,
    pub publish_interval_ms: u64,
    pub max_ticks_per_batch: u64,
    /// 单个引擎迭代的 Tick 时间预算：到点就让出控制权给命令/查询。
    pub tick_budget_ms: u64,
    pub command_capacity: usize,
    pub stats_sample_interval_ticks: u64,
    pub stats_samples: usize,
    pub autosave_interval_ticks: u64,
    pub autosave_path: Option<PathBuf>,
    pub density_bins: u32,
    pub layer_delta_max_ratio: f64,
    pub event_query_limit: usize,
    /// 单帧个体上限（POP-001 口径）；超过部分不进入该帧，但模拟状态不受影响。
    pub max_organisms_per_frame: usize,
    pub pedigree_default_generations: u32,
    pub pedigree_page_size: usize,
    pub pedigree_max_nodes: usize,
}

impl RuntimeConfig {
    /// 由 Stage 2 基线生成运行时配置（历史证据与 Stage 2 回归使用）。
    pub fn from_baseline(baseline: &Stage2Baseline) -> Self {
        Self {
            branch_id: "main".to_string(),
            target_speed: baseline.stage1.run_control.speed_multiplier,
            start_paused: baseline.ui.initial_paused,
            publish_interval_ms: baseline.runtime.publish_interval_ms,
            max_ticks_per_batch: baseline.runtime.max_ticks_per_batch,
            tick_budget_ms: baseline.runtime.tick_budget_ms,
            command_capacity: baseline.runtime.command_queue_capacity,
            stats_sample_interval_ticks: baseline.runtime.stats_sample_interval_ticks,
            stats_samples: baseline.ui.stats_samples,
            autosave_interval_ticks: baseline.runtime.snapshot_autosave_interval_ticks,
            autosave_path: None,
            density_bins: baseline.bridge.density_bins,
            layer_delta_max_ratio: baseline.bridge.layer_delta_max_ratio,
            event_query_limit: baseline.bridge.event_query_limit,
            max_organisms_per_frame: baseline.bridge.max_organisms_per_frame.max(1) as usize,
            pedigree_default_generations: baseline.pedigree.default_generations,
            pedigree_page_size: baseline.pedigree.page_size,
            pedigree_max_nodes: baseline.pedigree.max_nodes,
        }
    }

    /// 由 Stage 3 基线生成运行时配置（动态环境参数进入世界）。
    pub fn from_stage3_baseline(baseline: &Stage3Baseline) -> Self {
        Self::from_baseline(&baseline.stage2)
    }

    /// 由 Stage 4 基线生成运行时配置（Stage 4 不改变模拟语义，只追加观察参数）。
    pub fn from_stage4_baseline(baseline: &Stage4Baseline) -> Self {
        Self::from_stage3_baseline(&baseline.stage3)
    }

    /// 由 Stage 5A 基线生成运行时配置（社会生态不改变 UI 运行参数）。
    pub fn from_stage5a_baseline(baseline: &Stage5ABaseline) -> Self {
        Self::from_stage4_baseline(&baseline.stage4)
    }

    /// 由基线构建世界（种子/种群可用命令行覆盖）。
    pub fn build_world(
        baseline: &Stage2Baseline,
        seed: Option<u64>,
        population: Option<u32>,
    ) -> Result<World, String> {
        Self::build_world_inner(baseline, seed, population, None, None, None)
    }

    /// 由 Stage 3 基线构建世界：开启动态环境并下发 diel/season/weather/water 参数。
    pub fn build_world_stage3(
        baseline: &Stage3Baseline,
        seed: Option<u64>,
        population: Option<u32>,
    ) -> Result<World, String> {
        Self::build_world_inner(&baseline.stage2, seed, population, Some(baseline), None, None)
    }

    /// 由 Stage 4 基线构建世界：Stage 3 全量参数 + 只读附身参数。
    pub fn build_world_stage4(
        baseline: &Stage4Baseline,
        seed: Option<u64>,
        population: Option<u32>,
    ) -> Result<World, String> {
        Self::build_world_inner(
            &baseline.stage3.stage2,
            seed,
            population,
            Some(&baseline.stage3),
            Some(baseline.possession),
            None,
        )
    }

    /// 由 Stage 5A 基线构建世界：Stage 4 全量参数 + 社会生态参数。
    pub fn build_world_stage5a(
        baseline: &Stage5ABaseline,
        seed: Option<u64>,
        population: Option<u32>,
    ) -> Result<World, String> {
        Self::build_world_inner(
            &baseline.stage4.stage3.stage2,
            seed,
            population,
            Some(&baseline.stage4.stage3),
            Some(baseline.stage4.possession),
            Some(baseline.social),
        )
    }

    fn build_world_inner(
        baseline: &Stage2Baseline,
        seed: Option<u64>,
        population: Option<u32>,
        stage3: Option<&Stage3Baseline>,
        possession: Option<PossessionParams>,
        social: Option<cv_world::social::SocialParams>,
    ) -> Result<World, String> {
        let mut options = baseline.stage1.world_options();
        if let Some(seed) = seed {
            if seed != baseline.stage1.world.seed {
                options.config = with_seed(&baseline.stage1.world, seed);
            }
        }
        if let Some(pop) = population {
            options.initial_population = pop;
        }
        options.naming_rule = naming_rule_of(baseline);
        if let Some(s3) = stage3 {
            options.dynamic_environment = s3.dynamic_environment;
            options.dynamics = DynamicsParams {
                diel: s3.diel,
                season: s3.season,
                weather: s3.weather,
                water: s3.water,
            };
            options.behavior = s3.behavior;
            options.dev_mode = s3.dev_mode.clone();
            options.funnel_window_ticks = s3.reproduction_r1.window_ticks;
            options.funnel_min_sample_size = s3.reproduction_r1.min_sample_size;
            options.disaster = s3.disaster;
        }
        if let Some(possession) = possession {
            options.possession = possession;
        }
        if let Some(social) = social {
            options.social = social;
        }
        let mut world = World::build(options)?;
        if let Some(control) = Some(baseline.stage1.run_control.clone()) {
            if control.paused {
                *world.scheduler_mut().control_mut() = control;
            }
        }
        Ok(world)
    }
}

fn naming_rule_of(baseline: &Stage2Baseline) -> cv_world::identity::NamingRule {
    cv_world::identity::NamingRule {
        vocabulary_id: baseline.identity.vocabulary_id.clone(),
        digits: baseline.identity.name_digits,
        number_separator: baseline.identity.number_separator.clone(),
        max_name_len: baseline.identity.max_name_len,
    }
}

fn with_seed(base: &WorldConfig, seed: u64) -> WorldConfig {
    // 与 Headless 的 `--seed` 覆盖保持一致：只换种子与生成配置，
    // 尺寸/边界/单位/时间/模拟档位全部沿用基线。
    let mut config = WorldConfig::with_generation(seed, base.generation.clone().with_seed(seed));
    config.map_width = base.map_width;
    config.map_height = base.map_height;
    config.bounds = base.bounds.clone();
    config.unit_profile = base.unit_profile.clone();
    config.time_profile = base.time_profile.clone();
    config.simulation_profile = base.simulation_profile.clone();
    config
}

/// 最近一次发布给 UI 的只读快照（双缓冲的“读侧”）。
#[derive(Debug, Clone, serde::Serialize)]
pub struct Published {
    pub publish_seq: u64,
    /// 个体帧二进制（`cv_bridge::encode_organisms`）。走独立二进制命令传输。
    #[serde(skip)]
    pub frame: Vec<u8>,
    pub status: WorldStatus,
    pub stats: cv_bridge::EcologyStats,
    pub stage: StageInfo,
    /// 已查询过的图层版本（UI 判断是否需要重新拉取）。
    pub layer_versions: Vec<(String, u64, String)>,
    /// 最近一次命令处理结果（含拒绝码）。
    pub last_result: Option<CommandResult>,
    /// 最近一次查询耗时（ms），PED-TEST-010 证据。
    pub last_query_ms: f64,
    /// 最近一次提交点处理（命令 + 查询）耗时（ms）。
    pub last_commit_ms: f64,
}

/// 查询请求（只读）。
#[derive(Debug, Clone)]
pub enum Query {
    Individual { id: String },
    Pedigree { id: String, request: PedigreeRequest },
    Events(EventFilter),
    EnvCell { x: u32, y: u32 },
    Layer { id: LayerId, full: bool },
    LayerCatalogue,
    /// Stage 3 只读查询：`weather` / `funnel` / `broadcast` / `contour` / `behavior` / `development`。
    Stage3 {
        kind: String,
        interval: Option<f64>,
        major_multiple: Option<u32>,
    },
    /// Stage 4 只读附身证据。`id=None` 使用当前观察对象；`Some` 可查死亡对象历史。
    Possession {
        id: Option<String>,
        limit: Option<usize>,
    },
    /// Stage 5A 只读社会关系视图（当前/历史伴侣、照料、成员、繁殖事件）。
    Social { id: String, limit: Option<usize> },
    /// Stage 5A 世界级社会窗口统计。
    SocialWindow,
    /// 诊断快照（只读）：世界哈希与 Tick，用于只读性/降速语义证据。
    Diagnostics,
}

/// 查询响应。
#[derive(Debug, Clone)]
pub enum QueryResponse {
    Individual(Option<IndividualDetail>),
    Pedigree(Option<PedigreeView>),
    Events(EventPage),
    EnvCell(Option<EnvCellInfo>),
    Layer(Vec<u8>),
    LayerCatalogue(Vec<LayerInfo>),
    Possession(PossessionView),
    Social(Option<cv_bridge::SocialView>),
    SocialWindow(cv_bridge::SocialWindowDto),
    Json(serde_json::Value),
    Error { message: String },
}

/// 图层目录项（UI 图例/可追溯性）。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LayerInfo {
    pub id: String,
    pub ui_layer: u8,
    pub status: String,
    pub source: String,
    pub unit: String,
}

/// 查询结果包装（含实测耗时）。
#[derive(Debug, Clone)]
pub struct QueryResult {
    pub response: QueryResponse,
    pub query_ms: f64,
    pub tick: u64,
}

enum Input {
    Command(CommandEnvelope, Sender<CommandResult>),
    Query(Query, Sender<QueryResult>),
    RenderFps(f64),
    Shutdown,
}

/// 引擎句柄。Drop 时会请求线程退出并等待其结束。
pub struct EngineHandle {
    shared: Arc<RwLock<Published>>,
    tx: SyncSender<Input>,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
    branch_id: String,
}

impl EngineHandle {
    /// 启动引擎线程。`world` 移入线程，外部不再持有可变引用。
    pub fn spawn(world: World, cfg: RuntimeConfig) -> Result<Self, String> {
        let shared = Arc::new(RwLock::new(empty_published(&world, &cfg)));
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = sync_channel::<Input>(cfg.command_capacity.max(8));
        let thread_shared = Arc::clone(&shared);
        let thread_stop = Arc::clone(&stop);
        let thread_cfg = cfg.clone();
        let join = std::thread::Builder::new()
            .name("cv-engine".to_string())
            .spawn(move || engine_loop(world, thread_cfg, thread_shared, rx, thread_stop))
            .map_err(|e| format!("启动引擎线程失败: {e}"))?;
        Ok(Self {
            shared,
            tx,
            stop,
            join: Some(join),
            branch_id: cfg.branch_id,
        })
    }

    pub fn branch_id(&self) -> &str {
        &self.branch_id
    }

    /// 读取最近一次发布（只读克隆，不阻塞引擎写侧超过一次拷贝）。
    pub fn published(&self) -> Published {
        self.shared.read().expect("发布锁中毒").clone()
    }

    /// 提交命令并等待处理结果（在提交点执行）。
    pub fn submit(&self, envelope: CommandEnvelope) -> CommandResult {
        let seq = envelope.seq;
        let kind = envelope.command.kind().to_string();
        let (tx, rx) = std::sync::mpsc::channel();
        // 不用阻塞 `send`：队列满时必须立刻返回稳定拒绝码，
        // 否则 `queue_full` 永远不可达，UI 线程会被引擎拖住（Stage 2 复检缺陷）。
        match self.tx.try_send(Input::Command(envelope, tx)) {
            Ok(()) => {}
            Err(std::sync::mpsc::TrySendError::Full(_)) => {
                return CommandResult {
                    seq,
                    kind,
                    accepted: false,
                    code: "queue_full".to_string(),
                    message: "命令队列已满，请稍后重试".to_string(),
                    applied_at_tick: 0,
                }
            }
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                return CommandResult {
                    seq,
                    kind,
                    accepted: false,
                    code: "engine_stopped".to_string(),
                    message: "引擎线程已停止".to_string(),
                    applied_at_tick: 0,
                }
            }
        }
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(result) => result,
            Err(_) => CommandResult {
                seq,
                kind,
                accepted: false,
                code: "engine_timeout".to_string(),
                message: "命令处理超时（引擎繁忙）".to_string(),
                applied_at_tick: 0,
            },
        }
    }

    /// 只读查询，在提交点执行；超时返回错误响应而不是挂死 UI。
    pub fn query(&self, query: Query) -> QueryResult {
        let (tx, rx) = std::sync::mpsc::channel();
        match self.tx.try_send(Input::Query(query, tx)) {
            Ok(()) => {}
            Err(std::sync::mpsc::TrySendError::Full(_)) => {
                return QueryResult {
                    response: QueryResponse::Error {
                        message: "查询队列已满（engine busy）".to_string(),
                    },
                    query_ms: 0.0,
                    tick: 0,
                }
            }
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                return QueryResult {
                    response: QueryResponse::Error {
                        message: "引擎线程已停止".to_string(),
                    },
                    query_ms: 0.0,
                    tick: 0,
                }
            }
        }
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(result) => result,
            Err(_) => QueryResult {
                response: QueryResponse::Error {
                    message: "查询超时（引擎繁忙）".to_string(),
                },
                query_ms: 0.0,
                tick: 0,
            },
        }
    }

    /// 前端回读渲染帧率（只用于显示，不进入模拟）。
    pub fn set_render_fps(&self, fps: f64) {
        // 渲染帧率只是展示指标，队列满时直接丢弃，不阻塞 UI。
        let _ = self.tx.try_send(Input::RenderFps(fps));
    }

    pub fn shutdown(mut self) {
        self.stop_internal();
    }

    fn stop_internal(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // 停止信号只是唤醒手段：队列满也不阻塞退出，循环用 stop 标志判定终止。
        let _ = self.tx.try_send(Input::Shutdown);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for EngineHandle {
    fn drop(&mut self) {
        self.stop_internal();
    }
}

fn empty_published(world: &World, cfg: &RuntimeConfig) -> Published {
    let metrics = RuntimeMetrics {
        target_speed: cfg.target_speed,
        ..Default::default()
    };
    Published {
        publish_seq: 0,
        frame: Vec::new(),
        status: build_status(
            world,
            &metrics,
            world.scheduler().is_paused(),
            &cfg.branch_id,
            0,
            0,
            cfg.autosave_path.as_ref().map(|p| p.display().to_string()),
            None,
            None,
        ),
        stats: collect_stats(world),
        stage: cv_bridge::stage::stage_info(world),
        layer_versions: Vec::new(),
        last_result: None,
        last_query_ms: 0.0,
        last_commit_ms: 0.0,
    }
}

struct MetricsState {
    metrics: RuntimeMetrics,
    tick_window: VecDeque<(Instant, u64)>,
    tick_durations: VecDeque<f64>,
    trends: VecDeque<TrendPoint>,
    last_sample_tick: u64,
}

impl MetricsState {
    fn new(target_speed: f64) -> Self {
        Self {
            metrics: RuntimeMetrics {
                target_speed,
                ..Default::default()
            },
            tick_window: VecDeque::new(),
            tick_durations: VecDeque::new(),
            trends: VecDeque::new(),
            last_sample_tick: 0,
        }
    }

    fn record_ticks(&mut self, now: Instant, ticks: u64) {
        if ticks == 0 {
            return;
        }
        self.tick_window.push_back((now, ticks));
        let cutoff = now.checked_sub(Duration::from_secs(1)).unwrap_or(now);
        while let Some((t, _)) = self.tick_window.front() {
            if *t < cutoff {
                self.tick_window.pop_front();
            } else {
                break;
            }
        }
        let total: u64 = self.tick_window.iter().map(|(_, n)| *n).sum();
        let span = self
            .tick_window
            .back()
            .map(|(t, _)| t.duration_since(cutoff).as_secs_f64())
            .unwrap_or(1.0)
            .max(0.05);
        self.metrics.actual_ticks_per_sec = total as f64 / span;
    }

    fn record_tick_duration(&mut self, ms: f64) {
        self.tick_durations.push_back(ms);
        if self.tick_durations.len() > 256 {
            self.tick_durations.pop_front();
        }
    }

    fn refresh_percentiles(&mut self) {
        if self.tick_durations.is_empty() {
            return;
        }
        let mut sorted: Vec<f64> = self.tick_durations.iter().copied().collect();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        self.metrics.tick_p50_ms = percentile(&sorted, 0.50);
        self.metrics.tick_p95_ms = percentile(&sorted, 0.95);
    }
}

fn percentile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() - 1) as f64 * q).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

/// 把 panic payload 转成可读文本（引擎遇到不变量破坏时写入 status）。
fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "未知 panic（payload 无法解码）".to_string()
    }
}

fn engine_loop(
    mut world: World,
    cfg: RuntimeConfig,
    shared: Arc<RwLock<Published>>,
    rx: Receiver<Input>,
    stop: Arc<AtomicBool>,
) {
    if cfg.start_paused {
        world.scheduler_mut().control_mut().pause();
    }
    world
        .scheduler_mut()
        .control_mut()
        .set_speed(cfg.target_speed)
        .ok();

    let mut metrics = MetricsState::new(cfg.target_speed);
    let mut last_seq = 0u64;
    let mut last_result: Option<CommandResult> = None;
    let mut layer_cache: HashMap<LayerId, LayerGrid> = HashMap::new();
    let mut layer_versions: Vec<(String, u64, String)> = Vec::new();
    let mut last_query_ms = 0.0f64;
    let mut last_publish = Instant::now() - Duration::from_secs(1);
    let mut last_iteration = Instant::now();
    let mut tick_accumulator = 0.0f64;
    let mut last_autosave_tick = world.tick();
    let mut autosave_error: Option<String> = None;
    let mut fatal: Option<String> = None;
    let mut last_validation_ctx = ValidationContext {
        current_tick: world.tick(),
        branch_id: cfg.branch_id.clone(),
        last_seq: 0,
    };

    while !stop.load(Ordering::SeqCst) {
        // 倍率以世界调度器为唯一事实源（SetSpeed 只改它，UI 只读发布帧）。
        metrics.metrics.target_speed = world.scheduler().control().speed_multiplier;
        // ---- 提交点：命令与查询都在这里执行 ----
        let commit_start = Instant::now();
        loop {
            match rx.try_recv() {
                Ok(Input::Command(envelope, reply)) => {
                    last_validation_ctx.current_tick = world.tick();
                    last_validation_ctx.last_seq = last_seq;
                    let result = apply_command(
                        &mut world,
                        &envelope,
                        &last_validation_ctx,
                        &mut layer_cache,
                        &mut layer_versions,
                        fatal.as_deref(),
                    );
                    if result.accepted {
                        last_seq = envelope.seq;
                        // 载入快照后，与新世界绑定的运行时状态必须同步重置，
                        // 否则 fatal 会永久阻止推进，趋势/采样/自动快照会按旧 Tick 计算。
                        if matches!(envelope.command, EngineCommand::LoadSnapshot { .. }) {
                            fatal = None;
                            autosave_error = None;
                            last_autosave_tick = world.tick();
                            metrics.last_sample_tick = world.tick();
                            metrics.trends.clear();
                        }
                    }
                    last_result = Some(result.clone());
                    let _ = reply.send(result);
                }
                Ok(Input::Query(query, reply)) => {
                    let q_start = Instant::now();
                    let tick = world.tick();
                    let response = handle_query(&world, &cfg, query, &mut layer_cache, &mut layer_versions);
                    let query_ms = q_start.elapsed().as_secs_f64() * 1000.0;
                    last_query_ms = query_ms;
                    let _ = reply.send(QueryResult {
                        response,
                        query_ms,
                        tick,
                    });
                }
                Ok(Input::RenderFps(fps)) => {
                    metrics.metrics.render_fps = fps;
                }
                Ok(Input::Shutdown) => break,
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    return;
                }
            }
        }
        let commit_ms = commit_start.elapsed().as_secs_f64() * 1000.0;
        // ---- 推进 Tick ----
        let now = Instant::now();
        let dt = now.duration_since(last_iteration).as_secs_f64().min(0.25);
        last_iteration = now;
        let mut advanced = 0u64;
        if fatal.is_none() && !world.scheduler().is_paused() {
            let target = 60.0 * metrics.metrics.target_speed.max(0.0);
            tick_accumulator += target * dt;
            let want = tick_accumulator.floor().max(0.0) as u64;
            let capped = want.min(cfg.max_ticks_per_batch);
            if capped > 0 {
                let budget = Duration::from_millis(cfg.tick_budget_ms.max(1));
                let batch_started = Instant::now();
                // 批前备份：panic 时回滚到本批起点（起点本身是完整提交 Tick）。
                // 每批只克隆一次（≤ max_ticks_per_batch），不是每 Tick 克隆；
                // 成本在 Stage 3 证据报告中实测。克隆失败不可能发生（World: Clone）。
                let mut rollback = Some(world.clone());
                let mut done = 0u64;
                while done < capped {
                    if done > 0 && batch_started.elapsed() >= budget {
                        // 时间预算到：先把控制权还给命令/查询，剩余 Tick 留在累积器里，
                        // 下一轮继续（不跳结算，也不假装跑满倍率）。
                        break;
                    }
                    let t = Instant::now();
                    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        world.tick_once();
                    }));
                    match outcome {
                        Ok(_) => {
                            metrics.record_tick_duration(t.elapsed().as_secs_f64() * 1000.0);
                            advanced += 1;
                            done += 1;
                        }
                        Err(payload) => {
                            // 模拟不变量被破坏：回滚本批已推进的 Tick，只保留最后一个
                            // 完整提交的批次起点（PRD §7.2），随后停止推进。
                            if let Some(backup) = rollback.take() {
                                world = backup;
                            }
                            fatal = Some(panic_message(payload));
                            world.scheduler_mut().control_mut().pause();
                            last_autosave_tick = world.tick();
                            advanced = 0;
                            tick_accumulator = 0.0;
                            break;
                        }
                    }
                }
                drop(rollback);
                tick_accumulator -= done as f64;
                // 高倍率下积压过多时丢弃累计量，避免“补偿性冲刺”掩盖吞吐不足。
                if tick_accumulator > (cfg.max_ticks_per_batch as f64) * 4.0 {
                    tick_accumulator = 0.0;
                }
            }
        } else if world.scheduler().is_paused() || fatal.is_some() {
            tick_accumulator = 0.0;
            metrics.metrics.actual_ticks_per_sec = 0.0;
        }
        metrics.record_ticks(Instant::now(), advanced);
        metrics.refresh_percentiles();

        // ---- 统计采样 ----
        if world.tick().saturating_sub(metrics.last_sample_tick)
            >= cfg.stats_sample_interval_ticks.max(1)
        {
            metrics.last_sample_tick = world.tick();
            let env = world.environment();
            metrics.trends.push_back(TrendPoint {
                tick: world.tick(),
                population: world.organisms().alive_count() as u32,
                atmosphere_c: env.atmosphere_co2_c(),
                available_n: env.total_available_n(),
                available_p: env.total_available_p(),
                births_total: world.archive().birth_count() as u64,
                deaths_total: world.archive().death_count() as u64,
            });
            while metrics.trends.len() > cfg.stats_samples.max(1) {
                metrics.trends.pop_front();
            }
        }

        // ---- 自动快照（可选）----
        // fatal 状态下禁止写盘：此时世界可能不可信，覆盖最后一个有效快照是灾难（PRD §7.2）。
        if fatal.is_none() && cfg.autosave_interval_ticks > 0 {
            if let Some(path) = &cfg.autosave_path {
                if world.tick().saturating_sub(last_autosave_tick) >= cfg.autosave_interval_ticks {
                    // 无论成败都推进调度点，避免失败时每次迭代重试刷盘；
                    // 失败原因进入发布状态，由 UI 显示（PRD §12 存档失败必须提示）。
                    last_autosave_tick = world.tick();
                    autosave_error = match cv_world::snapshot::save_snapshot(&world, path) {
                        Ok(_) => None,
                        Err(err) => {
                            eprintln!("自动快照失败: {err}");
                            Some(err)
                        }
                    };
                }
            }
        }

        // ---- 发布 ----
        if last_publish.elapsed() >= Duration::from_millis(cfg.publish_interval_ms.max(1)) {
            last_publish = Instant::now();
            publish(
                &world,
                &cfg,
                &shared,
                &metrics,
                &layer_versions,
                last_result.clone(),
                last_query_ms,
                commit_ms,
                last_seq,
                autosave_error.clone(),
                fatal.clone(),
            );
        }

        // 留出时间给 UI 读帧；也避免空转占满一个核心。
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[allow(clippy::too_many_arguments)]
fn publish(
    world: &World,
    cfg: &RuntimeConfig,
    shared: &Arc<RwLock<Published>>,
    metrics: &MetricsState,
    layer_versions: &[(String, u64, String)],
    last_result: Option<CommandResult>,
    last_query_ms: f64,
    last_commit_ms: f64,
    last_seq: u64,
    autosave_error: Option<String>,
    fatal: Option<String>,
) {
    let header = FrameHeader::from_world(world, &metrics.metrics);
    let sprites: Vec<OrganismSprite> = world
        .organisms()
        .iter()
        .take(cfg.max_organisms_per_frame)
        .map(OrganismSprite::from_organism)
        .collect();
    let frame = cv_bridge::encode_organisms(&header, &sprites);

    let mut stats = collect_stats(world);
    stats.trends = metrics.trends.iter().copied().collect();
    if stats.trends.len() >= 2 {
        let prev = stats.trends[stats.trends.len() - 2];
        let last = stats.trends[stats.trends.len() - 1];
        let dtick = last.tick.saturating_sub(prev.tick).max(1) as f64;
        stats.birth_rate_per_ktick =
            (last.births_total.saturating_sub(prev.births_total)) as f64 / dtick * 1000.0;
        stats.death_rate_per_ktick =
            (last.deaths_total.saturating_sub(prev.deaths_total)) as f64 / dtick * 1000.0;
    }
    let status = build_status(
        world,
        &metrics.metrics,
        world.scheduler().is_paused(),
        &cfg.branch_id,
        last_seq,
        0,
        cfg.autosave_path.as_ref().map(|p| p.display().to_string()),
        autosave_error,
        fatal,
    );
    let mut published = shared.write().expect("发布锁中毒");
    published.publish_seq += 1;
    published.frame = frame;
    published.status = status;
    published.stats = stats;
    published.stage = cv_bridge::stage::stage_info(world);
    published.layer_versions = layer_versions.to_vec();
    if let Some(result) = last_result {
        published.last_result = Some(result);
    }
    published.last_query_ms = last_query_ms;
    published.last_commit_ms = last_commit_ms;
}

fn apply_command(
    world: &mut World,
    envelope: &CommandEnvelope,
    ctx: &ValidationContext,
    layer_cache: &mut HashMap<LayerId, LayerGrid>,
    layer_versions: &mut Vec<(String, u64, String)>,
    fatal: Option<&str>,
) -> CommandResult {
    let seq = envelope.seq;
    let kind = envelope.command.kind();
    let tick = world.tick();
    if let Err(reject) = envelope.validate(ctx) {
        return CommandResult::rejected(seq, kind, &reject, tick);
    }
    let reject = |code: &str, message: String| CommandResult {
        seq,
        kind: kind.to_string(),
        accepted: false,
        code: code.to_string(),
        message,
        applied_at_tick: tick,
    };
    match &envelope.command {
        EngineCommand::Pause => {
            world.scheduler_mut().control_mut().pause();
        }
        EngineCommand::Resume => {
            world.scheduler_mut().control_mut().resume();
        }
        EngineCommand::StepOnce => {
            // 单步语义：无论是否暂停都推进 1 Tick；由循环在提交点执行。
            // 单步同样需要回滚能力：panic 后世界必须回到推进前状态。
            let backup = world.clone();
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                world.tick_once();
            }));
            if let Err(payload) = outcome {
                *world = backup;
                world.scheduler_mut().control_mut().pause();
                return reject(
                    "fatal_error",
                    format!("模拟不变量被破坏，已停止推进：{}", panic_message(payload)),
                );
            }
        }
        EngineCommand::SetSpeed { multiplier } => {
            if let Err(e) = world.scheduler_mut().control_mut().set_speed(*multiplier) {
                return reject("invalid_payload", e);
            }
        }
        EngineCommand::Rename { id, name } => {
            let id = match cv_bridge::parse_id(id) {
                Ok(id) => id,
                Err(e) => return reject("invalid_payload", e),
            };
            if world.birth_tick_of(id).is_none() && world.organisms().get(id).is_none() {
                return CommandResult::rejected(
                    seq,
                    kind,
                    &CommandReject::UnknownTarget {
                        id: cv_bridge::id_text(id),
                    },
                    tick,
                );
            }
            if let Err(e) = world.rename_organism(id, name) {
                return reject("invalid_payload", e.to_string());
            }
        }
        EngineCommand::SetWatch { id, on } => {
            let id = match cv_bridge::parse_id(id) {
                Ok(id) => id,
                Err(e) => return reject("invalid_payload", e),
            };
            world.set_watched(id, *on);
        }
        EngineCommand::SetFavorite { id, on } => {
            let id = match cv_bridge::parse_id(id) {
                Ok(id) => id,
                Err(e) => return reject("invalid_payload", e),
            };
            world.set_favorite(id, *on);
        }
        EngineCommand::SetPossession { id } => {
            let parsed = match id {
                Some(id) => match cv_bridge::parse_id(id) {
                    Ok(id) => Some(id),
                    Err(e) => return reject("invalid_payload", e),
                },
                None => None,
            };
            if let Err(e) = world.set_possession(parsed) {
                return reject("invalid_payload", e);
            }
        }
        EngineCommand::SaveSnapshot { path } => {
            // fatal 状态下世界可能处于「半提交」语义边界：禁止把不可信状态写盘，
            // 否则最后一个有效快照会被覆盖（PRD §7.2）。
            if let Some(reason) = fatal {
                return reject(
                    "fatal_error",
                    format!("模拟已停止推进，拒绝保存快照：{reason}"),
                );
            }
            if let Err(e) = cv_world::snapshot::save_snapshot(world, path) {
                return reject("io_error", e);
            }
        }
        EngineCommand::LoadSnapshot { path } => {
            match cv_world::snapshot::load_snapshot(path) {
                Ok((loaded, _meta)) => {
                    if loaded.config().map_width != world.config().map_width
                        || loaded.config().map_height != world.config().map_height
                    {
                        return reject(
                            "invalid_payload",
                            "快照地图尺寸与当前世界不一致".to_string(),
                        );
                    }
                    let paused = world.scheduler().is_paused();
                    let speed = world.scheduler().control().speed_multiplier;
                    *world = loaded;
                    if paused {
                        world.scheduler_mut().control_mut().pause();
                    } else {
                        world.scheduler_mut().control_mut().resume();
                    }
                    world.scheduler_mut().control_mut().set_speed(speed).ok();
                    layer_cache.clear();
                    layer_versions.clear();
                }
                Err(e) => return reject("io_error", e),
            }
        }
    }
    CommandResult::ok(seq, kind, world.tick())
}

fn handle_query(
    world: &World,
    cfg: &RuntimeConfig,
    query: Query,
    layer_cache: &mut HashMap<LayerId, LayerGrid>,
    layer_versions: &mut Vec<(String, u64, String)>,
) -> QueryResponse {
    match query {
        Query::Individual { id } => {
            let parsed = match cv_bridge::parse_id(&id) {
                Ok(id) => id,
                Err(e) => return QueryResponse::Error { message: e },
            };
            QueryResponse::Individual(cv_bridge::individual::individual_detail(world, parsed))
        }
        Query::Pedigree { id, request } => {
            let parsed = match cv_bridge::parse_id(&id) {
                Ok(id) => id,
                Err(e) => return QueryResponse::Error { message: e },
            };
            QueryResponse::Pedigree(cv_bridge::pedigree::pedigree_view(
                world,
                parsed,
                &request,
                cfg.pedigree_default_generations,
                cfg.pedigree_page_size,
                cfg.pedigree_max_nodes,
            ))
        }
        Query::Events(mut filter) => {
            if filter.limit == 0 {
                filter.limit = cfg.event_query_limit;
            }
            QueryResponse::Events(query_events(world, &filter))
        }
        Query::EnvCell { x, y } => QueryResponse::EnvCell(cv_bridge::env_cell(world, x, y)),
        Query::Possession { id, limit } => {
            let parsed = match id {
                Some(id) => match cv_bridge::parse_id(&id) {
                    Ok(id) => Some(id),
                    Err(e) => return QueryResponse::Error { message: e },
                },
                None => None,
            };
            QueryResponse::Possession(cv_bridge::possession_view(world, parsed, limit.unwrap_or(64)))
        }
        Query::Social { id, limit } => {
            let parsed = match cv_bridge::parse_id(&id) {
                Ok(id) => id,
                Err(e) => return QueryResponse::Error { message: e },
            };
            QueryResponse::Social(cv_bridge::social_view(world, parsed, limit.unwrap_or(64)))
        }
        Query::SocialWindow => QueryResponse::SocialWindow(cv_bridge::social_window(world)),
        Query::Diagnostics => QueryResponse::Json(serde_json::json!({
            "tick": world.tick(),
            "full_state_hash": world.full_state_hash(),
            "possession_enabled": world.possession().enabled,
            "observed": world.possession().observed.iter().copied().collect::<Vec<_>>(),
        })),
        Query::Layer { id, full } => {
            let grid = build_layer(world, id, cfg.density_bins);
            let previous = if full { None } else { layer_cache.get(&id) };
            let payload = layer_payload(grid.clone(), previous, cfg.layer_delta_max_ratio);
            let version = grid.data_version;
            let status = match &grid.status {
                LayerStatus::Ok => "ok".to_string(),
                LayerStatus::NotImplemented { .. } => "not_implemented".to_string(),
            };
            layer_cache.insert(id, grid);
            layer_versions.retain(|(name, _, _)| name != id.as_str());
            layer_versions.push((id.as_str().to_string(), version, status));
            QueryResponse::Layer(encode_layer(&payload))
        }
        Query::LayerCatalogue => {
            let mut items = Vec::new();
            for id in [
                LayerId::Terrain,
                LayerId::Temperature,
                LayerId::Humidity,
                LayerId::SoilMoisture,
                LayerId::Carbon,
                LayerId::Nitrogen,
                LayerId::Phosphorus,
                LayerId::ProducerDensity,
                LayerId::ConsumerDensity,
                LayerId::DecomposerDensity,
            ] {
                let grid = build_layer(world, id, cfg.density_bins);
                let status = match &grid.status {
                    LayerStatus::Ok => "ok".to_string(),
                    LayerStatus::NotImplemented { .. } => "not_implemented".to_string(),
                };
                items.push(LayerInfo {
                    id: id.as_str().to_string(),
                    ui_layer: id.ui_layer(),
                    status,
                    source: grid.source,
                    unit: grid.unit,
                });
            }
            QueryResponse::LayerCatalogue(items)
        }
        Query::Stage3 {
            kind,
            interval,
            major_multiple,
        } => {
            let value = match kind.as_str() {
                "weather" => {
                    let side = world.weather().region_side();
                    let regions: Vec<serde_json::Value> = world
                        .weather()
                        .regions()
                        .iter()
                        .enumerate()
                        .map(|(idx, r)| {
                            serde_json::json!({
                                "region": idx,
                                "x": (idx as u32) % side.max(1),
                                "y": (idx as u32) / side.max(1),
                                "current": r.current.as_str(),
                                "target": r.target.as_str(),
                                "current_intensity": r.current_intensity,
                                "target_intensity": r.target_intensity,
                            })
                        })
                        .collect();
                    serde_json::json!({
                        "region_side": side,
                        "enabled": world.config().simulation_profile.dynamic_environment,
                        "regions": regions,
                    })
                }
                "funnel" => serde_json::to_value(serde_json::json!({
                    "current": world.funnel_window(),
                    "last_completed": world.last_funnel_window(),
                    "window_ticks": world.funnel_window_ticks(),
                    "min_sample_size": world.funnel_min_sample_size(),
                }))
                .unwrap_or(serde_json::Value::Null),
                "broadcast" => serde_json::to_value(world.broadcasts())
                    .unwrap_or(serde_json::Value::Null),
                "behavior" => serde_json::to_value(serde_json::json!({
                    "current": world.behavior_window(),
                    "last_completed": world.last_behavior_window(),
                    "enabled": world.behavior_params().enabled,
                }))
                .unwrap_or(serde_json::Value::Null),
                "development" => serde_json::json!({
                    "enabled": world.dev_mode_params().enabled,
                    "active_broods": world.broods().len(),
                    "pending_offspring": world.broods().pending_offspring(),
                    "oviparity": world.funnel_window().oviparity,
                    "viviparity": world.funnel_window().viviparity,
                }),
                "contour" => {
                    let interval = interval.unwrap_or(0.05);
                    let major = major_multiple.unwrap_or(5);
                    serde_json::to_value(cv_bridge::derive_contours(world, interval, major))
                        .unwrap_or(serde_json::Value::Null)
                }
                other => serde_json::json!({ "error": format!("未知 Stage 3 查询 `{other}`") }),
            };
            QueryResponse::Json(value)
        }
    }
}
