//! 冻结的空间与时间尺度（对应参数手册 §2 的 WORLD-001/002、SCALE-001/002、TIME-001、CAL-001）。
//!
//! 这些常量是产品基线，不得在代码中被局部覆盖。任何修改都必须同时升级
//! 尺度版本并在参数手册中记录迁移策略。

/// 环境网格宽度（环境格）。参数 ID：WORLD-001，MVP 固定 128。
pub const MAP_WIDTH: u32 = 128;

/// 环境网格高度（环境格）。参数 ID：WORLD-002，MVP 固定 128。
pub const MAP_HEIGHT: u32 = 128;

/// 每个环境格对应的标准体长数。参数 ID：SCALE-001，MVP 固定 10。
pub const SBL_PER_CELL: f64 = 10.0;

/// 每个标准体长对应的环境格数。参数 ID：SCALE-002，MVP 固定 0.1。
pub const CELLS_PER_SBL: f64 = 0.1;

/// 单个 Tick 对应的模拟分钟数。参数 ID：TIME-001，MVP 固定 1。
pub const MINUTES_PER_TICK: u64 = 1;

/// 每模拟小时的 Tick 数（由 TIME-001 推导）。
pub const TICKS_PER_SIM_HOUR: u64 = 60 / MINUTES_PER_TICK;

/// 每模拟日的 Tick 数。参数 ID：CAL-001，原型默认 1440。
pub const TICKS_PER_SIM_DAY: u64 = 1440;

/// 环境格 → 标准体长。世界坐标单位为 SBL。
pub fn cells_to_sbl(cells: f64) -> f64 {
    cells * SBL_PER_CELL
}

/// 标准体长 → 环境格。
pub fn sbl_to_cells(sbl: f64) -> f64 {
    sbl * CELLS_PER_SBL
}

/// Tick → 模拟分钟。
pub fn ticks_to_sim_minutes(ticks: u64) -> f64 {
    (ticks * MINUTES_PER_TICK) as f64
}

/// Tick → 模拟日。
pub fn ticks_to_sim_days(ticks: u64) -> f64 {
    ticks as f64 / TICKS_PER_SIM_DAY as f64
}

/// Tick → 模拟小时。
pub fn ticks_to_sim_hours(ticks: u64) -> f64 {
    ticks as f64 / TICKS_PER_SIM_HOUR as f64
}
