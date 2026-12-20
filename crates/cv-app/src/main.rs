//! Codex Vitae 桌面应用（Tauri 2 壳）。
//!
//! 职责边界（ADR-0020）：
//! - **只做 IPC 适配**：命令/查询转发给 `cv-runtime::EngineHandle`，不持有世界。
//! - 前端拿到的只有：发布快照（JSON）、个体帧（二进制）、图层（二进制）与
//!   按需查询结果；没有任何 `&mut World` 通道。
//! - 启动参数：`--config` / `--snapshot` / `--seed` / `--population` /
//!   `--evidence` / `--evidence-out`。

// 发布版本隐藏控制台（诊断用 debug 构建保留 stderr；release 的 panic 会写入证据日志）。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::Mutex;

use cv_bridge::command::{CommandEnvelope, CommandResult};
use cv_bridge::events::EventFilter;
use cv_bridge::layers::LayerId;
use cv_bridge::pedigree::PedigreeRequest;
use cv_config::stage3::Stage3Baseline;
use cv_config::stage4::Stage4Baseline;
use cv_runtime::{EngineHandle, Query, QueryResponse, RuntimeConfig};
use serde_json::{json, Value};
use tauri::State;

struct AppState {
    engine: Mutex<EngineHandle>,
    evidence_out: Option<PathBuf>,
    grid_size: u32,
    world_size_sbl: f64,
    snapshot_loaded: Option<String>,
    config_path: String,
    evidence: bool,
    /// 观察界面参数（来自 `config/stage3_baseline.json` 的 `ui`/`bridge` 段）。
    ui: Value,
    /// Stage 3 动态环境参数（来自同一基线，禁止前端硬编码）。
    stage3: Value,
    /// Stage 4 只读观察参数（附身容量、降速阈值、轮询节奏）。
    observation: Value,
}

#[derive(Debug, Default)]
struct Args {
    config: Option<PathBuf>,
    snapshot: Option<PathBuf>,
    seed: Option<u64>,
    population: Option<u32>,
    evidence: bool,
    evidence_out: Option<PathBuf>,
}

fn parse_args() -> Args {
    let mut args = Args::default();
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < raw.len() {
        match raw[i].as_str() {
            "--config" => {
                args.config = raw.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            "--snapshot" => {
                args.snapshot = raw.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            "--seed" => {
                args.seed = raw.get(i + 1).and_then(|s| s.parse().ok());
                i += 2;
            }
            "--population" => {
                args.population = raw.get(i + 1).and_then(|s| s.parse().ok());
                i += 2;
            }
            "--evidence" => {
                args.evidence = true;
                i += 1;
            }
            "--evidence-out" => {
                args.evidence_out = raw.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            other => {
                eprintln!("忽略未知参数: {other}");
                i += 1;
            }
        }
    }
    args
}

fn resolve_config(arg: Option<PathBuf>) -> Result<(PathBuf, Stage4Baseline), String> {
    if let Some(path) = arg {
        return Ok((path.clone(), load_stage4_or_stage3(&path)?));
    }
    let candidates = [
        PathBuf::from("config/stage4_baseline.json"),
        PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/stage4_baseline.json")),
    ];
    for path in candidates {
        if path.exists() {
            return Ok((path.clone(), load_stage4_or_stage3(&path)?));
        }
    }
    Err("找不到 config/stage4_baseline.json；请用 --config 指定".to_string())
}

/// 优先按 Stage 4 解析；若指向 Stage 3 基线，则沿用其全部参数并补 Stage 4 默认观察段。
fn load_stage4_or_stage3(path: &PathBuf) -> Result<Stage4Baseline, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("读取配置失败 {}: {e}", path.display()))?;
    match Stage4Baseline::from_json(&text) {
        Ok(baseline) => Ok(baseline),
        Err(stage4_err) => match Stage3Baseline::from_json(&text) {
            Ok(stage3) => Ok(Stage4Baseline {
                stage3,
                ..Stage4Baseline::default()
            }),
            Err(stage3_err) => Err(format!(
                "配置既不是合法 Stage 4 基线（{stage4_err}），也不是合法 Stage 3 基线（{stage3_err}）"
            )),
        },
    }
}

#[tauri::command]
async fn launch_info(state: State<'_, AppState>) -> Result<Value, String> {
    Ok(json!({
        "world_size_sbl": state.world_size_sbl,
        "grid_size": state.grid_size,
        "evidence": state.evidence,
        "evidence_out": state.evidence_out.as_ref().map(|p| p.display().to_string()),
        "snapshot_loaded": state.snapshot_loaded,
        "config_path": state.config_path,
        "ui": state.ui,
        "stage3": state.stage3,
        "observation": state.observation,
        // Stage 5A：社会面板不在本阶段暴露；查询 API 已就绪但前端不展示。
        "social": "not_exposed",
        "browser_only": false,
    }))
}

#[tauri::command]
async fn published(state: State<'_, AppState>) -> Result<Value, String> {
    let engine = state.engine.lock().expect("引擎锁中毒");
    Ok(serde_json::to_value(engine.published()).unwrap_or(Value::Null))
}

#[tauri::command]
async fn frame(state: State<'_, AppState>) -> Result<tauri::ipc::Response, String> {
    let engine = state.engine.lock().expect("引擎锁中毒");
    let published = engine.published();
    Ok(tauri::ipc::Response::new(published.frame))
}

#[tauri::command]
async fn submit(state: State<'_, AppState>, envelope: Value) -> Result<Value, String> {
    let parsed: CommandEnvelope = match serde_json::from_value(envelope) {
        Ok(e) => e,
        Err(err) => {
            return Ok(serde_json::to_value(CommandResult {
                seq: 0,
                kind: "unknown".to_string(),
                accepted: false,
                code: "invalid_payload".to_string(),
                message: format!("命令信封无法解析: {err}"),
                applied_at_tick: 0,
            })
            .unwrap_or(Value::Null));
        }
    };
    let engine = state.engine.lock().expect("引擎锁中毒");
    Ok(serde_json::to_value(engine.submit(parsed)).unwrap_or(Value::Null))
}

/// 只读 JSON 查询的返回标签：诊断查询与 Stage 3 面板共用 `Json` 通道。
fn tag_of_json(value: &Value) -> &'static str {
    if value.get("full_state_hash").is_some() {
        "diagnostics"
    } else {
        "stage3"
    }
}

#[tauri::command]
async fn query(state: State<'_, AppState>, request: Value) -> Result<Value, String> {    let kind = request.get("kind").and_then(|v| v.as_str()).unwrap_or("");
    let parsed = match kind {
        "individual" => {
            let id = request.get("id").and_then(|v| v.as_str()).unwrap_or("");
            Query::Individual { id: id.to_string() }
        }
        "pedigree" => {
            let id = request.get("id").and_then(|v| v.as_str()).unwrap_or("");
            let req = PedigreeRequest {
                direction: request
                    .get("direction")
                    .and_then(|v| v.as_str())
                    .unwrap_or("both")
                    .to_string(),
                generations: request
                    .get("generations")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as u32),
                offset: request.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize,
                ancestors_offset: request
                    .get("ancestors_offset")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as usize),
                descendants_offset: request
                    .get("descendants_offset")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as usize),
                page_size: request
                    .get("page_size")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as usize),
                alive_only: request
                    .get("alive_only")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
            };
            Query::Pedigree {
                id: id.to_string(),
                request: req,
            }
        }
        "events" => {
            let filter: EventFilter = request
                .get("filter")
                .cloned()
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();
            Query::Events(filter)
        }
        "env_cell" => Query::EnvCell {
            x: request.get("x").and_then(|v| v.as_u64()).unwrap_or(0) as u32,
            y: request.get("y").and_then(|v| v.as_u64()).unwrap_or(0) as u32,
        },
        "layer_catalogue" => Query::LayerCatalogue,
        "stage3" => Query::Stage3 {
            kind: request
                .get("query")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            interval: request.get("interval").and_then(|v| v.as_f64()),
            major_multiple: request
                .get("major_multiple")
                .and_then(|v| v.as_u64())
                .map(|v| v as u32),
        },
        "possession" => Query::Possession {
            id: request
                .get("id")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            limit: request
                .get("limit")
                .and_then(|v| v.as_u64())
                .map(|v| v as usize),
        },
        "diagnostics" => Query::Diagnostics,
        "layer" => {
            let id = request
                .get("id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "layer 查询缺少 id".to_string())?;
            Query::Layer {
                id: LayerId::parse(id)?,
                full: request.get("full").and_then(|v| v.as_bool()).unwrap_or(false),
            }
        }
        other => {
            return Ok(json!({
                "kind": "error",
                "value": { "message": format!("未知查询类型 `{other}`") },
            }))
        }
    };
    let engine = state.engine.lock().expect("引擎锁中毒");
    let result = engine.query(parsed);
    let meta = json!({
        "query_ms": result.query_ms,
        "tick": result.tick,
    });
    let (tag, value) = match result.response {
        QueryResponse::Individual(v) => ("individual", serde_json::to_value(v).unwrap_or(Value::Null)),
        QueryResponse::Pedigree(v) => ("pedigree", serde_json::to_value(v).unwrap_or(Value::Null)),
        QueryResponse::Events(v) => ("events", serde_json::to_value(v).unwrap_or(Value::Null)),
        QueryResponse::EnvCell(v) => ("env_cell", serde_json::to_value(v).unwrap_or(Value::Null)),
        QueryResponse::LayerCatalogue(v) => {
            ("layer_catalogue", serde_json::to_value(v).unwrap_or(Value::Null))
        }
        QueryResponse::Layer(_) => ("layer", Value::Null),
        QueryResponse::Possession(v) => {
            ("possession", serde_json::to_value(v).unwrap_or(Value::Null))
        }
        // Stage 5A：社会关系只读查询已就绪，但一期 UI 不展示（launch_info.social = not_exposed）。
        QueryResponse::Social(v) => ("social", serde_json::to_value(v).unwrap_or(Value::Null)),
        QueryResponse::SocialWindow(v) => {
            ("social_window", serde_json::to_value(v).unwrap_or(Value::Null))
        }
        QueryResponse::Json(v) => (tag_of_json(&v), v),
        QueryResponse::Error { message } => ("error", json!({ "message": message })),
    };
    Ok(json!({ "kind": tag, "value": value, "meta": meta }))
}

#[tauri::command]
async fn layer(
    state: State<'_, AppState>,
    id: String,
    full: Option<bool>,
) -> Result<tauri::ipc::Response, String> {
    let layer_id = LayerId::parse(&id)?;
    let engine = state.engine.lock().expect("引擎锁中毒");
    let result = engine.query(Query::Layer {
        id: layer_id,
        full: full.unwrap_or(false),
    });
    match result.response {
        QueryResponse::Layer(bytes) => Ok(tauri::ipc::Response::new(bytes)),
        QueryResponse::Error { message } => Err(message),
        _ => Err("图层查询返回了意外响应".to_string()),
    }
}

#[tauri::command]
async fn set_render_fps(state: State<'_, AppState>, fps: f64) -> Result<(), String> {
    let engine = state.engine.lock().expect("引擎锁中毒");
    engine.set_render_fps(fps);
    Ok(())
}

#[tauri::command]
async fn write_evidence(state: State<'_, AppState>, payload: Value) -> Result<String, String> {
    let path = match &state.evidence_out {
        Some(p) => p.clone(),
        None => {
            let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join("..")
                .join("reports")
                .join("stage-2")
                .join("artifacts");
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            dir.join("ui-evidence.json")
        }
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    Ok(path.display().to_string())
}

/// 前端诊断日志（证据脚本步骤与异常）。只写证据目录，不参与模拟。
#[tauri::command]
async fn log(message: String) -> Result<(), String> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("reports")
        .join("stage-2")
        .join("artifacts");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("ui-run.log");
    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "{}", message);
    }
    Ok(())
}

fn main() {
    // panic 必须留下可排查痕迹：GUI 无控制台，写证据日志而不是静默退出。
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let line = format!("[panic] {info}");
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("reports")
            .join("stage-2")
            .join("artifacts");
        let _ = std::fs::create_dir_all(&dir);
        use std::io::Write;
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("ui-run.log"))
        {
            let _ = writeln!(file, "{line}");
        }
        default_hook(info);
    }));

    let args = parse_args();
    let (config_path, baseline) = match resolve_config(args.config.clone()) {
        Ok(v) => v,
        Err(err) => {
            eprintln!("启动失败: {err}");
            std::process::exit(2);
        }
    };

    let mut cfg = RuntimeConfig::from_stage4_baseline(&baseline);
    let (world, snapshot_loaded) = match &args.snapshot {
        Some(path) => match cv_world::snapshot::load_snapshot(path) {
            Ok((world, _meta)) => {
                cfg.start_paused = true;
                (world, Some(path.display().to_string()))
            }
            Err(err) => {
                eprintln!("载入快照失败: {err}");
                std::process::exit(2);
            }
        },
        None => match RuntimeConfig::build_world_stage4(&baseline, args.seed, args.population) {
            Ok(world) => (world, None),
            Err(err) => {
                eprintln!("构建世界失败: {err}");
                std::process::exit(2);
            }
        },
    };

    // 证据模式关掉自动快照：证据采集期间不产生额外磁盘写入。
    cfg.autosave_path = if args.evidence {
        None
    } else {
        Some(std::env::temp_dir().join("codex-vitae-autosave.cvsnap"))
    };

    let grid_size = world.config().map_width;
    let world_size_sbl = world.config().bounds.width();
    let engine = match EngineHandle::spawn(world, cfg) {
        Ok(engine) => engine,
        Err(err) => {
            eprintln!("启动引擎失败: {err}");
            std::process::exit(2);
        }
    };

    let state = AppState {
        engine: Mutex::new(engine),
        evidence_out: args.evidence_out.clone(),
        grid_size,
        world_size_sbl,
        snapshot_loaded,
        config_path: config_path.display().to_string(),
        evidence: args.evidence,
        ui: json!({
            "refresh_hz": baseline.stage3.stage2.ui.refresh_hz,
            "layer_refresh_hz": baseline.stage3.stage2.ui.layer_refresh_hz,
            "initial_zoom": baseline.stage3.stage2.ui.initial_zoom.as_str(),
            "event_page_size": baseline.stage3.stage2.ui.event_page_size,
            "zoom": {
                "global_cells": baseline.stage3.stage2.ui.zoom.global_cells,
                "region_cells": baseline.stage3.stage2.ui.zoom.region_cells,
                "habitat_cells": baseline.stage3.stage2.ui.zoom.habitat_cells,
                "organism_perception_factor": baseline.stage3.stage2.ui.zoom.organism_perception_factor,
            },
        }),
        stage3: json!({
            "dynamic_environment": baseline.stage3.dynamic_environment,
            "diel": baseline.stage3.diel,
            "season": baseline.stage3.season,
            "weather": baseline.stage3.weather,
            "water": baseline.stage3.water,
            "behavior": baseline.stage3.behavior,
            "reproduction_r1": {
                "window_ticks": baseline.stage3.reproduction_r1.window_ticks,
                "min_sample_size": baseline.stage3.reproduction_r1.min_sample_size,
            },
            "dev_mode": baseline.stage3.dev_mode,
            "disaster": baseline.stage3.disaster,
            "broadcast": {
                "max_items": baseline.stage3.broadcast.max_items,
                "population_crash_drop_ratio": baseline.stage3.broadcast.population_crash_drop_ratio,
                "recovery_ratio": baseline.stage3.broadcast.recovery_ratio,
            },
            "contour": {
                "interval": baseline.stage3.contour.interval,
                "major_multiple": baseline.stage3.contour.major_multiple,
                "min_zoom": baseline.stage3.contour.min_zoom,
            },
        }),
        observation: json!({
            "possession": {
                "enabled": baseline.possession.enabled,
                "evidence_capacity": baseline.possession.evidence_capacity,
                "max_observed": baseline.possession.max_observed,
            },
            "auto_slowdown": baseline.observation.auto_slowdown,
            "slowdown_speed": baseline.observation.slowdown_speed,
            "slowdown_warn_speed": baseline.observation.slowdown_warn_speed,
            "follow_camera": baseline.observation.follow_camera,
            "query_interval_ms": baseline.observation.query_interval_ms,
            "history_limit": baseline.observation.history_limit,
        }),
    };

    tauri::Builder::default()
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            launch_info,
            published,
            frame,
            submit,
            query,
            layer,
            set_render_fps,
            write_evidence,
            log
        ])
        .run(tauri::generate_context!())
        .expect("Tauri 应用启动失败");
}
