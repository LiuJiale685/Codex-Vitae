//! Stage 3 基线（`config/stage3_baseline.json`）：Stage 2 全部段 + 动态环境参数。
//!
//! 解析规则与 Stage 2 一致：缺键报错、未知键报错（含嵌套段），版本字段只复述
//! 编译期常量。Stage 3 新增参数落在 `diel` / `season` / `weather` / `water`
//! 四段，并以根键 `dynamic_environment` 显式开启动态环境；
//! 代码默认值必须与基线逐项相等（`stage3_defaults_match_repository_baseline`）。

use std::path::Path;

use cv_world::behavior::BehaviorParams;
use cv_world::disaster::DisasterParams;
use cv_world::env::{DielParams, SeasonParams};
use cv_world::reproduction::DevModeParams;
use cv_world::water::WaterParams;
use cv_world::weather::WeatherParams;
use serde_json::Value;

use crate::stage2::Stage2Baseline;
use crate::{bool_of, f64_of, reject_unknown_nested, str_of, u32_of, u64_of};

/// Stage 3 基线的额外根段（相对 Stage 2）。
pub const STAGE3_ROOT_KEYS: [&str; 11] = [
    "diel",
    "season",
    "weather",
    "water",
    "behavior",
    "reproduction_r1",
    "dev_mode",
    "disaster",
    "broadcast",
    "contour",
    "dynamic_environment",
];

/// R1 漏斗窗口参数。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReproductionR1Params {
    pub window_ticks: u64,
    pub min_sample_size: u64,
}

impl Default for ReproductionR1Params {
    fn default() -> Self {
        Self {
            window_ticks: 1440,
            min_sample_size: 30,
        }
    }
}

/// Stage 3 基线：Stage 2 全量参数 + 动态环境。
#[derive(Debug, Clone, PartialEq)]
pub struct Stage3Baseline {
    pub stage2: Stage2Baseline,
    /// 是否启用动态环境（昼夜/季节/天气/水量）。Stage 3 基线显式开启。
    pub dynamic_environment: bool,
    pub diel: DielParams,
    pub season: SeasonParams,
    pub weather: WeatherParams,
    pub water: WaterParams,
    pub behavior: BehaviorParams,
    pub reproduction_r1: ReproductionR1Params,
    pub dev_mode: DevModeParams,
    pub disaster: DisasterParams,
    pub broadcast: BroadcastParams,
    pub contour: ContourConfig,
}

/// 等高线配置（`contour` 段）。
#[derive(Debug, Clone, PartialEq)]
pub struct ContourConfig {
    pub interval: f64,
    pub major_multiple: u32,
    pub min_zoom: String,
}

impl Default for ContourConfig {
    fn default() -> Self {
        Self {
            interval: 0.05,
            major_multiple: 5,
            min_zoom: "region".to_string(),
        }
    }
}

impl ContourConfig {
    pub fn validate(&self) -> Result<(), String> {
        if !(self.interval.is_finite() && self.interval > 0.0) {
            return Err("contour.interval 必须为正有限值".to_string());
        }
        if self.major_multiple == 0 {
            return Err("contour.major_multiple 必须 ≥ 1".to_string());
        }
        if !["region", "habitat", "organism"].contains(&self.min_zoom.as_str()) {
            return Err("contour.min_zoom 必须是 region/habitat/organism".to_string());
        }
        Ok(())
    }
}

/// 播报参数（`broadcast` 段）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BroadcastParams {
    pub max_items: usize,
    pub population_crash_drop_ratio: f64,
    pub recovery_ratio: f64,
}

impl Default for BroadcastParams {
    fn default() -> Self {
        Self {
            max_items: 512,
            population_crash_drop_ratio: 0.5,
            recovery_ratio: 0.25,
        }
    }
}

impl Default for Stage3Baseline {
    fn default() -> Self {
        Self {
            stage2: Stage2Baseline::default(),
            dynamic_environment: true,
            diel: DielParams::default(),
            season: SeasonParams::default(),
            weather: WeatherParams::default(),
            water: WaterParams::default(),
            behavior: BehaviorParams {
                enabled: true,
                ..BehaviorParams::default()
            },
            reproduction_r1: ReproductionR1Params::default(),
            dev_mode: DevModeParams {
                enabled: true,
                sexual_archetypes: vec!["ARCH-05".to_string()],
                viviparity_archetypes: vec!["ARCH-05".to_string()],
                ..DevModeParams::default()
            },
            disaster: DisasterParams {
                enabled: true,
                ..DisasterParams::default()
            },
            broadcast: BroadcastParams::default(),
            contour: ContourConfig::default(),
        }
    }
}

impl Stage3Baseline {
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("读取配置失败 {}: {e}", path.display()))?;
        Self::from_json(&text)
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        Self::from_json_with_extra(text, &[])
    }

    /// 允许根节点出现额外段（Stage 4 基线在 Stage 3 段之上扩展）。
    ///
    /// 额外段只放宽**根键白名单**；Stage 3 全部段的解析与校验保持不变。
    pub fn from_json_with_extra(text: &str, extra_root_keys: &[&str]) -> Result<Self, String> {
        let mut root_keys: Vec<&str> = STAGE3_ROOT_KEYS.to_vec();
        root_keys.extend_from_slice(extra_root_keys);
        // Stage 2 段复用同一解析器：版本校验、缺键/未知键拒绝全部继承。
        let stage2 = Stage2Baseline::from_json_with_extra(text, &root_keys)?;

        let root: Value =
            serde_json::from_str(text).map_err(|e| format!("配置不是合法 JSON: {e}"))?;
        let root = root
            .as_object()
            .ok_or_else(|| "配置根节点必须是对象".to_string())?;

        reject_unknown_nested(root, &["diel"], &[
            "amplitude",
            "min_light",
            "curve_exponent",
        ])?;
        reject_unknown_nested(root, &["season"], &[
            "days_per_year",
            "light_amplitude",
            "temperature_amplitude",
            "phase_lag",
        ])?;
        reject_unknown_nested(root, &["weather"], &[
            "update_interval_ticks",
            "region_cells",
            "transition_ticks",
            "advection_probability",
            "snow_temperature_threshold",
            "drought_temperature_threshold",
        ])?;
        reject_unknown_nested(root, &["water"], &[
            "soil_capacity_per_cell",
            "initial_soil_fraction",
            "initial_vapor_per_region",
            "evaporation_rate",
            "surface_evaporation_rate",
            "infiltration_rate",
            "runoff_rate",
            "transpiration_rate",
            "drinking_rate",
            "max_precipitation_vapor_share",
            "region_cells",
            "boundary_exchange_per_region_tick",
        ])?;

        reject_unknown_nested(root, &["behavior"], &[
            "enabled",
            "decision_interval_ticks",
            "hysteresis_margin",
            "cooldown_base_ticks",
            "cooldown_max_ticks",
            "weight_need",
            "weight_gain",
            "weight_distance",
            "weight_risk",
            "weight_env",
            "window_ticks",
            "min_sample_size",
        ])?;

        reject_unknown_nested(root, &["reproduction_r1"], &[
            "window_ticks",
            "min_sample_size",
        ])?;
        reject_unknown_nested(root, &["dev_mode"], &[
            "enabled",
            "incubation_ticks",
            "gestation_ticks",
            "mode_switch_probability",
            "egg_min_temperature",
            "egg_max_temperature",
            "egg_min_moisture",
            "gestation_extra_maintenance",
            "sexual_archetypes",
            "viviparity_archetypes",
        ])?;

        reject_unknown_nested(root, &["disaster"], &[
            "enabled",
            "eval_interval_ticks",
            "min_duration_ticks",
            "precursor_ticks",
            "receding_ticks",
            "recovering_ticks",
            "max_active",
            "trigger_probability",
            "heatwave_temperature_offset",
            "coldwave_temperature_offset",
            "flood_moisture_offset",
            "wildfire_light_multiplier",
            "wildfire_burn_fraction",
        ])?;
        reject_unknown_nested(root, &["broadcast"], &[
            "max_items",
            "population_crash_drop_ratio",
            "recovery_ratio",
        ])?;
        reject_unknown_nested(root, &["contour"], &[
            "interval",
            "major_multiple",
            "min_zoom",
        ])?;

        let diel = DielParams {
            amplitude: f64_of(root, &["diel", "amplitude"])?,
            min_light: f64_of(root, &["diel", "min_light"])?,
            curve_exponent: f64_of(root, &["diel", "curve_exponent"])?,
        };
        let season = SeasonParams {
            days_per_year: u32_of(root, &["season", "days_per_year"])?,
            light_amplitude: f64_of(root, &["season", "light_amplitude"])?,
            temperature_amplitude: f64_of(root, &["season", "temperature_amplitude"])?,
            phase_lag: f64_of(root, &["season", "phase_lag"])?,
        };
        let weather = WeatherParams {
            update_interval_ticks: u64_of(root, &["weather", "update_interval_ticks"])?,
            region_cells: u32_of(root, &["weather", "region_cells"])?,
            transition_ticks: u64_of(root, &["weather", "transition_ticks"])?,
            advection_probability: f64_of(root, &["weather", "advection_probability"])?,
            snow_temperature_threshold: f64_of(
                root,
                &["weather", "snow_temperature_threshold"],
            )?,
            drought_temperature_threshold: f64_of(
                root,
                &["weather", "drought_temperature_threshold"],
            )?,
        };
        let water = WaterParams {
            soil_capacity_per_cell: f64_of(root, &["water", "soil_capacity_per_cell"])?,
            initial_soil_fraction: f64_of(root, &["water", "initial_soil_fraction"])?,
            initial_vapor_per_region: f64_of(root, &["water", "initial_vapor_per_region"])?,
            evaporation_rate: f64_of(root, &["water", "evaporation_rate"])?,
            surface_evaporation_rate: f64_of(
                root,
                &["water", "surface_evaporation_rate"],
            )?,
            infiltration_rate: f64_of(root, &["water", "infiltration_rate"])?,
            runoff_rate: f64_of(root, &["water", "runoff_rate"])?,
            transpiration_rate: f64_of(root, &["water", "transpiration_rate"])?,
            drinking_rate: f64_of(root, &["water", "drinking_rate"])?,
            max_precipitation_vapor_share: f64_of(
                root,
                &["water", "max_precipitation_vapor_share"],
            )?,
            region_cells: u32_of(root, &["water", "region_cells"])?,
            boundary_exchange_per_region_tick: f64_of(
                root,
                &["water", "boundary_exchange_per_region_tick"],
            )?,
        };
        let dynamic_environment = bool_of(root, &["dynamic_environment"])?;
        let behavior = BehaviorParams {
            enabled: bool_of(root, &["behavior", "enabled"])?,
            decision_interval_ticks: u64_of(
                root,
                &["behavior", "decision_interval_ticks"],
            )?,
            hysteresis_margin: f64_of(root, &["behavior", "hysteresis_margin"])?,
            cooldown_base_ticks: u64_of(root, &["behavior", "cooldown_base_ticks"])?,
            cooldown_max_ticks: u64_of(root, &["behavior", "cooldown_max_ticks"])?,
            weight_need: f64_of(root, &["behavior", "weight_need"])?,
            weight_gain: f64_of(root, &["behavior", "weight_gain"])?,
            weight_distance: f64_of(root, &["behavior", "weight_distance"])?,
            weight_risk: f64_of(root, &["behavior", "weight_risk"])?,
            weight_env: f64_of(root, &["behavior", "weight_env"])?,
            window_ticks: u64_of(root, &["behavior", "window_ticks"])?,
            min_sample_size: u64_of(root, &["behavior", "min_sample_size"])?,
        };

        let reproduction_r1 = ReproductionR1Params {
            window_ticks: u64_of(root, &["reproduction_r1", "window_ticks"])?,
            min_sample_size: u64_of(root, &["reproduction_r1", "min_sample_size"])?,
        };
        let sexual_archetypes = crate::navigate(root, &["dev_mode", "sexual_archetypes"])?
            .as_array()
            .ok_or_else(|| "配置键 `dev_mode.sexual_archetypes` 不是数组".to_string())?
            .iter()
            .map(|v| {
                v.as_str()
                    .map(|s| s.to_string())
                    .ok_or_else(|| "dev_mode.sexual_archetypes 只能包含字符串".to_string())
            })
            .collect::<Result<Vec<_>, _>>()?;
        let viviparity_archetypes =
            crate::navigate(root, &["dev_mode", "viviparity_archetypes"])?
                .as_array()
                .ok_or_else(|| "配置键 `dev_mode.viviparity_archetypes` 不是数组".to_string())?
                .iter()
                .map(|v| {
                    v.as_str()
                        .map(|s| s.to_string())
                        .ok_or_else(|| {
                            "dev_mode.viviparity_archetypes 只能包含字符串".to_string()
                        })
                })
                .collect::<Result<Vec<_>, _>>()?;
        let dev_mode = DevModeParams {
            enabled: bool_of(root, &["dev_mode", "enabled"])?,
            incubation_ticks: u64_of(root, &["dev_mode", "incubation_ticks"])?,
            gestation_ticks: u64_of(root, &["dev_mode", "gestation_ticks"])?,
            mode_switch_probability: f64_of(
                root,
                &["dev_mode", "mode_switch_probability"],
            )?,
            egg_min_temperature: f64_of(root, &["dev_mode", "egg_min_temperature"])?,
            egg_max_temperature: f64_of(root, &["dev_mode", "egg_max_temperature"])?,
            egg_min_moisture: f64_of(root, &["dev_mode", "egg_min_moisture"])?,
            gestation_extra_maintenance: f64_of(
                root,
                &["dev_mode", "gestation_extra_maintenance"],
            )?,
            sexual_archetypes,
            viviparity_archetypes,
        };

        let disaster = DisasterParams {
            enabled: bool_of(root, &["disaster", "enabled"])?,
            eval_interval_ticks: u64_of(root, &["disaster", "eval_interval_ticks"])?,
            min_duration_ticks: u64_of(root, &["disaster", "min_duration_ticks"])?,
            precursor_ticks: u64_of(root, &["disaster", "precursor_ticks"])?,
            receding_ticks: u64_of(root, &["disaster", "receding_ticks"])?,
            recovering_ticks: u64_of(root, &["disaster", "recovering_ticks"])?,
            max_active: u32_of(root, &["disaster", "max_active"])?,
            trigger_probability: f64_of(root, &["disaster", "trigger_probability"])?,
            heatwave_temperature_offset: f64_of(
                root,
                &["disaster", "heatwave_temperature_offset"],
            )?,
            coldwave_temperature_offset: f64_of(
                root,
                &["disaster", "coldwave_temperature_offset"],
            )?,
            flood_moisture_offset: f64_of(root, &["disaster", "flood_moisture_offset"])?,
            wildfire_light_multiplier: f64_of(
                root,
                &["disaster", "wildfire_light_multiplier"],
            )?,
            wildfire_burn_fraction: f64_of(
                root,
                &["disaster", "wildfire_burn_fraction"],
            )?,
        };
        let broadcast = BroadcastParams {
            max_items: u32_of(root, &["broadcast", "max_items"])? as usize,
            population_crash_drop_ratio: f64_of(
                root,
                &["broadcast", "population_crash_drop_ratio"],
            )?,
            recovery_ratio: f64_of(root, &["broadcast", "recovery_ratio"])?,
        };
        let contour = ContourConfig {
            interval: f64_of(root, &["contour", "interval"])?,
            major_multiple: u32_of(root, &["contour", "major_multiple"])?,
            min_zoom: str_of(root, &["contour", "min_zoom"])?.to_string(),
        };

        let baseline = Self {
            stage2,
            dynamic_environment,
            diel,
            season,
            weather,
            water,
            behavior,
            reproduction_r1,
            dev_mode,
            disaster,
            broadcast,
            contour,
        };
        baseline.validate()?;
        Ok(baseline)
    }

    /// 参数区间与相互约束校验。
    pub fn validate(&self) -> Result<(), String> {
        self.stage2.validate()?;
        self.diel.validate()?;
        self.season.validate()?;
        self.weather.validate()?;
        self.water.validate()?;
        self.behavior.validate()?;
        self.dev_mode.validate()?;
        self.disaster.validate()?;
        if !(self.broadcast.population_crash_drop_ratio > 0.0
            && self.broadcast.population_crash_drop_ratio <= 1.0)
        {
            return Err("broadcast.population_crash_drop_ratio 必须在 (0,1]".to_string());
        }
        if !(0.0..=1.0).contains(&self.broadcast.recovery_ratio) {
            return Err("broadcast.recovery_ratio 必须在 0–1".to_string());
        }
        self.contour.validate()?;
        if self.reproduction_r1.window_ticks == 0 || self.reproduction_r1.min_sample_size == 0 {
            return Err("reproduction_r1 窗口长度与最小样本量必须为正".to_string());
        }
        // 天气与水量共用同一区域网格；两者不一致会让区域索引错位，
        // 因此必须在配置入口拒绝，而不是等到运行时才发现湿度/降水串区。
        if self.weather.region_cells != self.water.region_cells {
            return Err(format!(
                "weather.region_cells = {} 与 water.region_cells = {} 必须一致（区域索引共用）",
                self.weather.region_cells, self.water.region_cells
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAGE3: &str = include_str!("../../../config/stage3_baseline.json");
    const STAGE2: &str = include_str!("../../../config/stage2_baseline.json");

    #[test]
    fn stage3_defaults_match_repository_baseline() {
        // 代码默认值 == 基线文件，是本阶段「不得散落硬编码」的机器断言。
        let parsed = Stage3Baseline::from_json(STAGE3).expect("Stage 3 基线必须可解析");
        assert_eq!(parsed, Stage3Baseline::default());
    }

    #[test]
    fn stage3_stage2_sections_match_stage2_baseline() {
        let s3 = Stage3Baseline::from_json(STAGE3).unwrap();
        let s2 = Stage2Baseline::from_json(STAGE2).unwrap();
        assert_eq!(s3.stage2, s2);
    }

    #[test]
    fn stage3_enables_dynamic_environment() {
        let parsed = Stage3Baseline::from_json(STAGE3).unwrap();
        assert!(parsed.dynamic_environment);
    }

    #[test]
    fn rejects_unknown_stage3_section() {
        let broken = STAGE3.replace("\"diel\": {", "\"diel_typo\": {");
        let err = Stage3Baseline::from_json(&broken).unwrap_err();
        assert!(err.contains("未知键"), "实际错误: {err}");
    }

    #[test]
    fn rejects_region_mismatch_between_weather_and_water() {
        // 检出可能为 CRLF，先归一化到 LF 再做精确替换。
        let source = STAGE3.replace("\r\n", "\n");
        let broken = source.replace(
            "\"weather\": {\n    \"update_interval_ticks\": 60,\n    \"region_cells\": 8,",
            "\"weather\": {\n    \"update_interval_ticks\": 60,\n    \"region_cells\": 4,",
        );
        assert_ne!(broken, source, "替换必须生效（检查基线格式）");
        // 只改 weather，必须被一致性校验拒绝。
        let err = Stage3Baseline::from_json(&broken).unwrap_err();
        assert!(err.contains("region_cells"), "实际错误: {err}");
    }
}
