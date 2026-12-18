//! 世界配置与生成配置。
//!
//! 依据技术架构 §6 的 `World`, `WorldConfig`, `WorldGenerationConfig` 实体，
//! 以及 PRD §3.1/§3.1.1、§3.3 与参数手册 §2 的冻结尺度。
//!
//! 设计约束：
//! - 全局配置不复制到每个网格（PRD §5.2 状态分层）。
//! - 时间倍率属于运行控制状态，不是 `WorldConfig` 字段，避免成为影响模拟结果的隐变量。
//! - 生成配置与运行态配置分离，便于“同种子重建地理”。

use serde::{Deserialize, Serialize};

use crate::units::{MAP_HEIGHT, MAP_WIDTH, SBL_PER_CELL};
use crate::version::{GENERATION_VERSION, SCHEMA_VERSION, SIM_VERSION};

/// 世界唯一标识。由种子与配置派生，但作为独立字段持久化，便于跨分支引用。
pub type WorldId = String;

/// 单位配置。Stage 0 冻结，仅允许读取，不允许运行时改动。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnitProfile {
    /// 尺度版本，与参数手册 §2 的冻结尺度对应。
    pub scale_version: u32,
    /// 每个环境格的 SBL 数（SCALE-001）。
    pub sbl_per_cell: f64,
    /// 每个 SBL 的环境格数（SCALE-002）。
    pub cells_per_sbl: f64,
}

impl Default for UnitProfile {
    fn default() -> Self {
        Self {
            scale_version: 1,
            sbl_per_cell: SBL_PER_CELL,
            cells_per_sbl: 1.0 / SBL_PER_CELL,
        }
    }
}

impl UnitProfile {
    /// 校验互逆关系，防止配置被改坏。
    pub fn validate(&self) -> Result<(), String> {
        if self.sbl_per_cell <= 0.0 || self.cells_per_sbl <= 0.0 {
            return Err("sbl_per_cell 与 cells_per_sbl 必须为正".to_string());
        }
        let product = self.sbl_per_cell * self.cells_per_sbl;
        if (product - 1.0).abs() > 1e-9 {
            return Err(format!(
                "SCALE-001/SCALE-002 必须互逆，当前乘积为 {product}"
            ));
        }
        Ok(())
    }
}

/// 时间配置。Stage 0 冻结 `1 Tick = 1 模拟分钟`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimeProfile {
    /// 时间尺度版本。
    pub scale_version: u32,
    /// 每 Tick 的模拟分钟数（TIME-001）。
    pub minutes_per_tick: u64,
    /// 每模拟日的 Tick 数（CAL-001）。
    pub ticks_per_sim_day: u64,
    /// 每模拟年的模拟日数（CAL-002）。`None` 表示待校准，报告必须显式标注。
    pub sim_days_per_year: Option<u32>,
}

impl Default for TimeProfile {
    fn default() -> Self {
        Self {
            scale_version: 1,
            minutes_per_tick: 1,
            ticks_per_sim_day: 1440,
            sim_days_per_year: None,
        }
    }
}

impl TimeProfile {
    pub fn validate(&self) -> Result<(), String> {
        if self.minutes_per_tick == 0 {
            return Err("minutes_per_tick 必须为正".to_string());
        }
        if self.ticks_per_sim_day == 0 {
            return Err("ticks_per_sim_day 必须为正".to_string());
        }
        if let Some(days) = self.sim_days_per_year {
            if days == 0 {
                return Err("sim_days_per_year 若存在必须为正".to_string());
            }
        }
        Ok(())
    }
}

/// 模拟日历派生视图。由 Tick 与 `TimeProfile` 换算，不持久化。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CalendarProfile {
    pub tick: u64,
    pub elapsed_sim_minutes: f64,
    pub elapsed_sim_days: f64,
    pub elapsed_sim_years: Option<f64>,
    /// 世界年龄口径说明，随报告输出，避免把游戏时间映射为地球年代。
    pub note: String,
}

impl CalendarProfile {
    pub fn from_tick(tick: u64, time: &TimeProfile) -> Self {
        let minutes = tick.saturating_mul(time.minutes_per_tick) as f64;
        let days = minutes / (time.minutes_per_tick as f64 * time.ticks_per_sim_day as f64);
        let years = time.sim_days_per_year.map(|d| days / d as f64);
        Self {
            tick,
            elapsed_sim_minutes: minutes,
            elapsed_sim_days: days,
            elapsed_sim_years: years,
            note: "游戏内部归一化时间，不映射地球地质年代".to_string(),
        }
    }
}

/// 世界坐标范围（以 SBL 为单位）。Stage 0 为有限边界，不环绕。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorldBounds {
    pub min_x: f64,
    pub min_y: f64,
    pub max_x: f64,
    pub max_y: f64,
}

impl WorldBounds {
    pub fn from_grid(width: u32, height: u32, sbl_per_cell: f64) -> Self {
        Self {
            min_x: 0.0,
            min_y: 0.0,
            max_x: width as f64 * sbl_per_cell,
            max_y: height as f64 * sbl_per_cell,
        }
    }

    pub fn width(&self) -> f64 {
        self.max_x - self.min_x
    }

    pub fn height(&self) -> f64 {
        self.max_y - self.min_y
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.min_x && x <= self.max_x && y >= self.min_y && y <= self.max_y
    }
}

/// 世界初始参数（行星级基线）。Stage 0 只保存与派生，不驱动动态过程。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InitialWorldParams {
    /// 基础重力（归一化单位，不映射 SI）。
    pub gravity: f64,
    /// 自转周期（模拟小时）。
    pub rotation_period_hours: f64,
    /// 公转周期（模拟日）。`None` 表示待校准（CAL-002）。
    pub orbital_period_days: Option<f64>,
    /// 轴倾角（度）。
    pub axial_tilt_degrees: f64,
    /// 大气压基线（归一化单位）。
    pub atmosphere_pressure_baseline: f64,
    /// 大气 CO2 碳库初值（C 质量单位）。
    pub atmospheric_co2_c: f64,
}

impl Default for InitialWorldParams {
    fn default() -> Self {
        Self {
            gravity: 1.0,
            rotation_period_hours: 24.0,
            orbital_period_days: None,
            axial_tilt_degrees: 23.5,
            atmosphere_pressure_baseline: 1.0,
            atmospheric_co2_c: 1.0e6,
        }
    }
}

/// 世界生成风格。影响陆块形态，不改变冻结尺度。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorldGenerationStyle {
    /// 单一大陆 + 若干岛屿（默认原型）。
    Continental,
    /// 多块陆桥相连的大陆群。
    Archipelago,
    /// 以高原/盆地为主的内陆型。
    Highland,
}

impl WorldGenerationStyle {
    pub fn as_str(&self) -> &'static str {
        match self {
            WorldGenerationStyle::Continental => "continental",
            WorldGenerationStyle::Archipelago => "archipelago",
            WorldGenerationStyle::Highland => "highland",
        }
    }

    /// GEO-002 的「主大陆占比」阈值。
    ///
    /// 该阈值必须随风格变化：`archipelago` 的定义就是「多块陆桥相连的大陆群」，
    /// 用「单一陆块 ≥ 55%」去要求它与 `continental` 同标准是自相矛盾的验收条件。
    pub fn min_largest_landmass_ratio(&self) -> f64 {
        match self {
            WorldGenerationStyle::Continental => 0.55,
            WorldGenerationStyle::Archipelago => 0.30,
            WorldGenerationStyle::Highland => 0.55,
        }
    }
}

/// 世界生成配置。与运行态分离（技术架构 §6）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorldGenerationConfig {
    /// 生成用种子。必须与运行态 RNG 子流分离。
    pub seed: u64,
    /// 目标陆地比例（GEO-001），原型默认 0.45。
    pub land_ratio: f64,
    /// 地形起伏尺度（GEO-002），归一化高程。
    pub relief_scale: f64,
    /// 陆块形态风格。
    pub landmass_style: WorldGenerationStyle,
    /// 生成算法版本，改动必须递增。
    pub generation_version: u32,
    /// 河流提取的最小汇流累积阈值（格数）。
    pub river_accumulation_threshold: f64,
    /// 湖泊识别的最小洼地面积（格数）。
    pub lake_min_area_cells: u32,
    /// 分形噪声的八度数量。
    pub noise_octaves: u32,
}

impl Default for WorldGenerationConfig {
    fn default() -> Self {
        Self {
            seed: 0,
            land_ratio: 0.45,
            relief_scale: 1.0,
            landmass_style: WorldGenerationStyle::Continental,
            generation_version: GENERATION_VERSION,
            river_accumulation_threshold: 24.0,
            lake_min_area_cells: 6,
            noise_octaves: 6,
        }
    }
}

impl WorldGenerationConfig {
    pub fn with_seed(mut self, seed: u64) -> Self {
        self.seed = seed;
        self
    }

    pub fn with_style(mut self, style: WorldGenerationStyle) -> Self {
        self.landmass_style = style;
        self
    }

    pub fn validate(&self) -> Result<(), String> {
        if !(0.05..=0.95).contains(&self.land_ratio) {
            return Err(format!(
                "land_ratio 必须在 0.05–0.95 内，当前 {}",
                self.land_ratio
            ));
        }
        if self.relief_scale <= 0.0 {
            return Err("relief_scale 必须为正".to_string());
        }
        if self.noise_octaves == 0 || self.noise_octaves > 12 {
            return Err(format!(
                "noise_octaves 必须在 1–12 内，当前 {}",
                self.noise_octaves
            ));
        }
        if self.river_accumulation_threshold <= 1.0 {
            return Err("river_accumulation_threshold 必须大于 1".to_string());
        }
        if self.lake_min_area_cells == 0 {
            return Err("lake_min_area_cells 必须为正".to_string());
        }
        Ok(())
    }
}

/// 模拟运行档位。仅表达“本版本支持哪些系统”，不开启任何机制实现。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SimulationProfile {
    /// 是否启用动态环境（P1）。Stage 0 固定 false，报告显式声明。
    pub dynamic_environment: bool,
    /// 是否启用生态机制（Stage 1）。Stage 0 固定 false。
    pub ecology_enabled: bool,
    /// 是否启用社会生态（P2）。
    pub social_ecology_enabled: bool,
    /// 是否启用纪元评估（P2）。
    pub era_evaluation_enabled: bool,
}

impl Default for SimulationProfile {
    fn default() -> Self {
        Self {
            dynamic_environment: false,
            ecology_enabled: false,
            social_ecology_enabled: false,
            era_evaluation_enabled: false,
        }
    }
}

/// 世界配置（`WorldConfig`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorldConfig {
    /// 世界唯一标识。
    pub world_id: WorldId,
    /// 运行态主种子。与生成种子分离使用，但 Stage 0 默认同源。
    pub seed: u64,
    /// 模拟内核版本。
    pub sim_version: String,
    /// schema 版本。
    pub schema_version: u32,
    /// 环境网格宽度（环境格）。
    pub map_width: u32,
    /// 环境网格高度（环境格）。
    pub map_height: u32,
    /// 世界坐标范围（SBL）。
    pub bounds: WorldBounds,
    pub unit_profile: UnitProfile,
    pub time_profile: TimeProfile,
    pub initial_world_params: InitialWorldParams,
    pub simulation_profile: SimulationProfile,
    pub generation: WorldGenerationConfig,
}

impl WorldConfig {
    /// 用种子构造默认 Stage 0 世界配置。
    pub fn new(seed: u64) -> Self {
        Self::with_generation(seed, WorldGenerationConfig::default().with_seed(seed))
    }

    pub fn with_generation(seed: u64, generation: WorldGenerationConfig) -> Self {
        let unit_profile = UnitProfile::default();
        Self {
            world_id: format!("world-{seed:016x}"),
            seed,
            sim_version: SIM_VERSION.to_string(),
            schema_version: SCHEMA_VERSION,
            map_width: MAP_WIDTH,
            map_height: MAP_HEIGHT,
            bounds: WorldBounds::from_grid(MAP_WIDTH, MAP_HEIGHT, unit_profile.sbl_per_cell),
            unit_profile,
            time_profile: TimeProfile::default(),
            initial_world_params: InitialWorldParams::default(),
            simulation_profile: SimulationProfile::default(),
            generation,
        }
    }

    pub fn cell_count(&self) -> usize {
        self.map_width as usize * self.map_height as usize
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.map_width == 0 || self.map_height == 0 {
            return Err("地图尺寸必须为正".to_string());
        }
        if self.world_id.trim().is_empty() {
            return Err("world_id 不能为空".to_string());
        }
        self.unit_profile.validate()?;
        self.time_profile.validate()?;
        self.generation.validate()?;

        let expected_w = self.map_width as f64 * self.unit_profile.sbl_per_cell;
        let expected_h = self.map_height as f64 * self.unit_profile.sbl_per_cell;
        if (self.bounds.width() - expected_w).abs() > 1e-9
            || (self.bounds.height() - expected_h).abs() > 1e-9
        {
            return Err(format!(
                "世界坐标范围与网格尺寸不一致：期望 {expected_w}x{expected_h}，实际 {}x{}",
                self.bounds.width(),
                self.bounds.height()
            ));
        }
        Ok(())
    }

    /// 世界年龄视图（由 Tick 派生，不持久化）。
    pub fn calendar_at(&self, tick: u64) -> CalendarProfile {
        CalendarProfile::from_tick(tick, &self.time_profile)
    }
}
