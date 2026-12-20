//! 运行状态与环境信息格 DTO。
//!
//! 状态栏必须同时给出「目标倍率」与「实际 Tick/s」：只显示倍率标签属于
//! 隐瞒模拟吞吐（PRD §8.7 / UI-003），这里在类型层面把它们分成不同字段。

use cv_world::world::World;
use serde::{Deserialize, Serialize};

use crate::stats::RuntimeMetrics;

/// 引擎运行状态。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorldStatus {
    pub tick: u64,
    pub paused: bool,
    /// 目标倍率（玩家选择）。
    pub target_speed: f64,
    /// 引擎实测 Tick/s。
    pub actual_ticks_per_sec: f64,
    pub tick_p50_ms: f64,
    pub tick_p95_ms: f64,
    /// 前端渲染帧率（由前端测量回读；与模拟吞吐分开显示）。
    pub render_fps: f64,
    /// 当前倍率是否跑满（实测吞吐 / 目标吞吐 ≥ 0.95 视为跑满）。
    pub speed_saturated: bool,
    pub population: u32,
    pub branch_id: String,
    /// 上一个被处理命令的序号（UI 用来核对命令是否被接受）。
    pub last_command_seq: u64,
    /// 命令队列中待处理数量（不含已处理的）。
    pub queued_commands: usize,
    /// 自动快照路径（未启用为 None）。
    pub autosave_path: Option<String>,
    /// 最近一次自动快照失败原因；成功后清空。UI 必须显示，不得静默忽略。
    pub autosave_error: Option<String>,
    /// 引擎致命错误（例如账本不变量被破坏）。非空时模拟已停止推进。
    pub fatal_error: Option<String>,
}

/// 组装状态。
#[allow(clippy::too_many_arguments)]
pub fn status(
    world: &World,
    metrics: &RuntimeMetrics,
    paused: bool,
    branch_id: &str,
    last_command_seq: u64,
    queued_commands: usize,
    autosave_path: Option<String>,
    autosave_error: Option<String>,
    fatal_error: Option<String>,
) -> WorldStatus {
    let target_ticks = 60.0 * metrics.target_speed.max(0.0);
    let speed_saturated = !paused
        && target_ticks > 0.0
        && metrics.actual_ticks_per_sec >= target_ticks * 0.95;
    WorldStatus {
        tick: world.tick(),
        paused,
        target_speed: metrics.target_speed,
        actual_ticks_per_sec: metrics.actual_ticks_per_sec,
        tick_p50_ms: metrics.tick_p50_ms,
        tick_p95_ms: metrics.tick_p95_ms,
        render_fps: metrics.render_fps,
        speed_saturated,
        population: world.organisms().alive_count() as u32,
        branch_id: branch_id.to_string(),
        last_command_seq,
        queued_commands,
        autosave_path,
        autosave_error,
        fatal_error,
    }
}

/// 环境信息格（环境信息面板）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnvCellInfo {
    pub x: u32,
    pub y: u32,
    pub terrain: String,
    pub is_land: bool,
    /// 归一化模拟温度（非摄氏度）。
    pub temperature: f64,
    pub light: f64,
    /// 土壤水分（归一化；动态环境启用时由土壤储水派生）。
    pub soil_moisture: f64,
    /// 空气湿度（归一化）；动态环境未启用时为 None。
    pub air_humidity: Option<f64>,
    /// 空气湿度口径说明（未实现时明确标注，不用土壤水分冒充）。
    pub humidity_status: String,
    /// 土壤储水（WU）；动态环境未启用时为 0。
    pub soil_water: f64,
    /// 该格区域天气（类型 + 强度）；未启用时为晴朗 0。
    pub weather: String,
    pub available_n: f64,
    pub available_p: f64,
    pub detritus_c: f64,
    pub detritus_n: f64,
    pub detritus_p: f64,
    pub detritus_energy: f64,
    /// 全球大气碳库（不摊到格子上）。
    pub atmosphere_c: f64,
    /// 该格活体数量（按当前位置聚合）。
    pub organisms: u32,
}

/// 构建环境信息格。越界返回 None。
pub fn env_cell(world: &World, x: u32, y: u32) -> Option<EnvCellInfo> {
    let env = world.environment();
    if x >= env.width() || y >= env.height() {
        return None;
    }
    let cell = y as usize * env.width() as usize + x as usize;
    let terrain = world
        .terrain_at_cell(x, y)
        .map(|t| format!("{:?}", t).to_lowercase())
        .unwrap_or_else(|| "unknown".to_string());
    let mut organisms = 0u32;
    let sbl = world.config().unit_profile.sbl_per_cell;
    for o in world.organisms().iter() {
        if let Some(c) = env.cell_of_world(o.x, o.y) {
            if c == cell {
                organisms += 1;
            }
        }
    }
    let _ = sbl;
    let dynamic = world.config().simulation_profile.dynamic_environment;
    let (weather_kind, weather_intensity) = world.weather().kind_intensity_at(x, y);
    Some(EnvCellInfo {
        x,
        y,
        terrain,
        is_land: env.is_land_cell(cell),
        temperature: env.ambient_temperature_at(cell),
        light: env.ambient_light_at(cell),
        soil_moisture: env.ambient_moisture_at(cell),
        air_humidity: if dynamic {
            Some(env.air_humidity_at(cell))
        } else {
            None
        },
        humidity_status: if dynamic {
            "measured（env.air_humidity_at：区域水汽 + 温度 + 天气派生）".to_string()
        } else {
            "not_implemented（动态环境未启用）".to_string()
        },
        soil_water: env.soil_water_at(cell),
        weather: if dynamic {
            format!("{}（强度 {:.2}）", weather_kind.as_str(), weather_intensity)
        } else {
            "not_implemented（动态环境未启用）".to_string()
        },
        available_n: env.available_n_at(cell),
        available_p: env.available_p_at(cell),
        detritus_c: env.detritus_c_at(cell),
        detritus_n: env.detritus_n_at(cell),
        detritus_p: env.detritus_p_at(cell),
        detritus_energy: env.detritus_energy_at(cell),
        atmosphere_c: env.atmosphere_co2_c(),
        organisms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cv_core::WorldConfig;
    use cv_world::world::WorldBuildOptions;

    #[test]
    fn status_separates_target_speed_and_actual_throughput() {
        let world = World::build(
            WorldBuildOptions::new(WorldConfig::new(12345)).with_initial_population(10),
        )
        .unwrap();
        let metrics = RuntimeMetrics {
            target_speed: 100.0,
            actual_ticks_per_sec: 1000.0,
            ..Default::default()
        };
        let s = status(&world, &metrics, false, "main", 3, 0, None, None, None);
        assert_eq!(s.target_speed, 100.0);
        assert_eq!(s.actual_ticks_per_sec, 1000.0);
        assert!(!s.speed_saturated, "100x 目标 6000 Tick/s，实测 1000 未跑满");
    }

    #[test]
    fn env_cell_reports_humidity_not_implemented() {
        let world = World::build(
            WorldBuildOptions::new(WorldConfig::new(12345)).with_initial_population(10),
        )
        .unwrap();
        let info = env_cell(&world, 5, 5).unwrap();
        assert_eq!(info.humidity_status.contains("not_implemented"), true);
        assert!(info.atmosphere_c > 0.0);
        assert!(env_cell(&world, 9999, 0).is_none());
    }
}
