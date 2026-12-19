//! Stage 1 基线配置加载（`config/stage1_baseline.json`）。
//!
//! 设计取舍：JSON 结构与 `config/stage1_baseline.md` 一一对应，但**不**直接
//! 反序列化成内部参数结构。原因有三：
//! 1. 基线文件是给人读的「参数手册」，含注释性字段（`pending_calibration`、
//!    `note`），内部结构不应被这些字段污染；
//! 2. 个别键名与内部字段不同（如 `reproduction.min_energy_reserve` 对应
//!    `min_reserve_fraction_of_maintenance`），需要显式换算，静默错配是灾难；
//! 3. 缺键必须报错而不是回落默认值 —— 否则「改了配置没生效」极难发现。
//!
//! 因此这里做**逐字段显式映射 + 缺失即报错**，多出的未知键也报错。

use std::collections::BTreeSet;
use std::path::Path;

use cv_core::{
    AllometryCoefficients, WorldConfig, WorldGenerationConfig, WorldGenerationStyle,
    GENERATION_VERSION, SCHEMA_VERSION, SIM_VERSION,
};
use cv_world::env::{EnvironmentFieldParams, MoistureTable, SafetyNetParams};
use cv_world::life::{
    ConsumerParams, DecomposerParams, EnergyDensity, EcologyParams, MortalityParams, ProducerParams,
    ReserveParams, Stoichiometry,
};
use cv_world::reproduction::ReproductionParams;
use serde_json::Value;

/// 从基线配置装配出的完整构建参数。
#[derive(Debug, Clone)]
pub struct Stage1Baseline {
    pub world: WorldConfig,
    pub ecology: EcologyParams,
    pub environment: EnvironmentFieldParams,
    pub allometry: AllometryCoefficients,
    pub reproduction: ReproductionParams,
    pub initial_population: u32,
    pub max_population: u32,
    pub safety_net: SafetyNetParams,
}

impl Stage1Baseline {
    /// 从文件读取并校验。
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("读取配置失败 {}: {e}", path.display()))?;
        Self::from_json(&text)
    }

    /// 从 JSON 文本解析。
    pub fn from_json(text: &str) -> Result<Self, String> {
        let root: Value =
            serde_json::from_str(text).map_err(|e| format!("配置不是合法 JSON: {e}"))?;
        let root = root
            .as_object()
            .ok_or_else(|| "配置根节点必须是对象".to_string())?;

        reject_unknown(
            root.keys().map(|s| s.as_str()),
            &[
                "sim_version",
                "schema_version",
                "generation_version",
                "world",
                "generation",
                "run_control",
                "geo_checks",
                "genome",
                "allometry",
                "life_history",
                "population",
                "ecology",
                "safety_net",
                "ledger",
                "scheduler",
            ],
            "根节点",
        )?;

        // --- 版本：基线只能复述编译期常量，不允许形成第二事实源 ---
        // 常量定义在 cv-core::version（ADR-0019）。旧 Stage 0 基线因版本过期
        // 会在此被拒绝；这是有意为之，Stage 0 产物只作历史证据（ADR-0018）。
        let declared_sim_version = str_of(root, &["sim_version"])?;
        if declared_sim_version != SIM_VERSION {
            return Err(format!(
                "基线 sim_version = `{declared_sim_version}`，当前构建为 `{SIM_VERSION}`；\
                 该基线已过期（Stage 0 产物仅作历史证据，见 ADR-0018）"
            ));
        }
        let declared_schema_version = u32_of(root, &["schema_version"])?;
        if declared_schema_version != SCHEMA_VERSION {
            return Err(format!(
                "基线 schema_version = {declared_schema_version}，当前构建为 {SCHEMA_VERSION}；\
                 该基线已过期（Stage 0 产物仅作历史证据，见 ADR-0018）"
            ));
        }
        let declared_generation_version = u32_of(root, &["generation_version"])?;
        if declared_generation_version != GENERATION_VERSION {
            return Err(format!(
                "基线 generation_version = {declared_generation_version}，\
                 当前构建为 {GENERATION_VERSION}"
            ));
        }

        // --- world / generation ---
        let seed = u64_of(root, &["world", "seed"])?;
        let map_width = u32_of(root, &["world", "map_width"])?;
        let map_height = u32_of(root, &["world", "map_height"])?;
        let sbl_per_cell = f64_of(root, &["world", "sbl_per_cell"])?;
        let minutes_per_tick = u32_of(root, &["world", "minutes_per_tick"])?;

        let mut generation = WorldGenerationConfig::default().with_seed(seed);
        generation.land_ratio = f64_of(root, &["generation", "land_ratio"])?;
        generation.relief_scale = f64_of(root, &["generation", "relief_scale"])?;
        generation.landmass_style =
            style_of(&str_of(root, &["generation", "landmass_style"])?)?;
        generation.river_accumulation_threshold =
            f64_of(root, &["generation", "river_accumulation_threshold"])?;
        generation.lake_min_area_cells = u32_of(root, &["generation", "lake_min_area_cells"])?;
        generation.noise_octaves = u32_of(root, &["generation", "noise_octaves"])?;

        let mut world = WorldConfig::with_generation(seed, generation);
        // 版本写回世界配置：报告与快照都只读这一处（值与常量相同，已在上方校验）。
        world.sim_version = declared_sim_version.to_string();
        world.schema_version = declared_schema_version;
        world.generation.generation_version = declared_generation_version;
        world.map_width = map_width;
        world.map_height = map_height;
        world.unit_profile.sbl_per_cell = sbl_per_cell;
        world.unit_profile.cells_per_sbl = 1.0 / sbl_per_cell;
        world.bounds = cv_core::WorldBounds::from_grid(map_width, map_height, sbl_per_cell);
        world.time_profile.minutes_per_tick = minutes_per_tick as u64;
        world.time_profile.ticks_per_sim_day = u64_of(root, &["world", "ticks_per_sim_day"])?;
        world.simulation_profile.ecology_enabled = true;

        // --- ecology ---
        let ecology = EcologyParams {
            stoichiometry: Stoichiometry {
                n_per_c: f64_of(root, &["ecology", "stoichiometry", "n_per_c"])?,
                p_per_c: f64_of(root, &["ecology", "stoichiometry", "p_per_c"])?,
            },
            energy_density: EnergyDensity {
                living_biomass: f64_of(root, &["ecology", "energy_density", "living_biomass"])?,
                detritus: f64_of(root, &["ecology", "energy_density", "detritus"])?,
            },
            producer: ProducerParams {
                specific_fixation_per_tick: f64_of(
                    root,
                    &["ecology", "producer", "specific_fixation_per_tick"],
                )?,
                min_water_factor: f64_of(root, &["ecology", "producer", "min_water_factor"])?,
                light_half_saturation: f64_of(
                    root,
                    &["ecology", "producer", "light_half_saturation"],
                )?,
                solar_energy_multiplier: ProducerParams::default().solar_energy_multiplier,
            },
            consumer: ConsumerParams {
                assimilation_efficiency: f64_of(
                    root,
                    &["ecology", "consumer", "assimilation_efficiency"],
                )?,
                max_prey_mass_fraction_per_tick: f64_of(
                    root,
                    &["ecology", "consumer", "max_prey_mass_fraction_per_tick"],
                )?,
                min_prey_mass: f64_of(root, &["ecology", "consumer", "min_prey_mass"])?,
            },
            decomposer: DecomposerParams {
                assimilation_efficiency: f64_of(
                    root,
                    &["ecology", "decomposer", "assimilation_efficiency"],
                )?,
                max_detritus_fraction_per_tick: f64_of(
                    root,
                    &["ecology", "decomposer", "max_detritus_fraction_per_tick"],
                )?,
                min_detritus_mass: f64_of(
                    root,
                    &["ecology", "decomposer", "min_detritus_mass"],
                )?,
            },
            reserve: ReserveParams {
                storage_efficiency: f64_of(root, &["ecology", "reserve", "storage_efficiency"])?,
                starting_fraction_of_maintenance: f64_of(
                    root,
                    &["ecology", "reserve", "starting_fraction_of_maintenance"],
                )?,
                max_fraction_of_maintenance: f64_of(
                    root,
                    &["ecology", "reserve", "max_fraction_of_maintenance"],
                )?,
            },
            mortality: MortalityParams {
                starvation_health_loss_per_tick: f64_of(
                    root,
                    &["ecology", "mortality", "starvation_health_loss_per_tick"],
                )?,
                health_recovery_per_tick: f64_of(
                    root,
                    &["ecology", "mortality", "health_recovery_per_tick"],
                )?,
                min_viable_mass_fraction: f64_of(
                    root,
                    &["ecology", "mortality", "min_viable_mass_fraction"],
                )?,
                death_energy_dissipation_ratio: f64_of(
                    root,
                    &["ecology", "mortality", "death_energy_dissipation_ratio"],
                )?,
            },
        };
        ecology.validate()?;

        // --- environment field ---
        let moisture = |key: &str| -> Result<f64, String> {
            f64_of(root, &["ecology", "environment_field", "moisture", key])
        };
        // 基线文件只列出 6 个地形的水分；滩涂与盆地沿用默认值，
        // 并在 reports 中如实标注「未在基线文件中显式给定」。
        let default_moisture = MoistureTable::default();
        let environment = EnvironmentFieldParams {
            base_temperature: f64_of(root, &["ecology", "environment_field", "base_temperature"])?,
            latitude_temperature_gradient: f64_of(
                root,
                &["ecology", "environment_field", "latitude_temperature_gradient"],
            )?,
            elevation_lapse_rate: f64_of(
                root,
                &["ecology", "environment_field", "elevation_lapse_rate"],
            )?,
            base_light: f64_of(root, &["ecology", "environment_field", "base_light"])?,
            latitude_light_gradient: f64_of(
                root,
                &["ecology", "environment_field", "latitude_light_gradient"],
            )?,
            moisture: MoistureTable {
                ocean: moisture("ocean")?,
                lake: moisture("lake")?,
                river: moisture("river")?,
                beach: default_moisture.beach,
                plains: moisture("plains")?,
                basin: default_moisture.basin,
                hills: moisture("hills")?,
                mountains: moisture("mountains")?,
            },
        };
        environment.validate()?;

        // --- allometry ---
        let allometry = AllometryCoefficients {
            base_length: f64_of(root, &["allometry", "base_length"])?,
            mass_coefficient: f64_of(root, &["allometry", "mass_coefficient"])?,
            mass_exponent: f64_of(root, &["allometry", "mass_exponent"])?,
            metabolic_coefficient: f64_of(root, &["allometry", "metabolic_coefficient"])?,
            metabolic_exponent: f64_of(root, &["allometry", "metabolic_exponent"])?,
            movement_cost_factor: f64_of(root, &["allometry", "movement_cost_factor"])?,
        };
        allometry.validate()?;

        // --- reproduction ---
        let reproduction = ReproductionParams {
            min_health: f64_of(root, &["ecology", "reproduction", "min_health"])?,
            min_reserve_fraction_of_maintenance: f64_of(
                root,
                &["ecology", "reproduction", "min_energy_reserve"],
            )?,
            mate_search_radius_sbl: f64_of(
                root,
                &["ecology", "reproduction", "sexual_partner_radius_sbl"],
            )?,
            offspring_reserve_fraction_of_maintenance: f64_of(
                root,
                &["ecology", "reproduction", "offspring_energy_fraction"],
            )?,
            offspring_dispersal_radius_sbl: ReproductionParams::default()
                .offspring_dispersal_radius_sbl,
            mutation_enabled: bool_of(root, &["genome", "mutation_enabled"])?,
        };
        reproduction.validate()?;

        // --- population ---
        let initial_population = u32_of(root, &["population", "initial_count"])?;
        let max_population = u32_of(root, &["population", "max_count"])?;
        if initial_population > max_population {
            return Err(format!(
                "初始个体 {initial_population} 大于上限 {max_population}"
            ));
        }

        // --- safety net ---
        // 基线文件以「每 Tick 每格」为单位给出速率，与内部字段同义，仅键名不同。
        let safety_net = SafetyNetParams {
            enabled: bool_of(root, &["safety_net", "enabled"])?,
            c_deposition_per_land_cell_tick: f64_of(
                root,
                &["safety_net", "c_deposition_per_tick"],
            )?,
            n_deposition_per_land_cell_tick: f64_of(
                root,
                &["safety_net", "n_deposition_per_tick"],
            )?,
            p_deposition_per_land_cell_tick: f64_of(
                root,
                &["safety_net", "p_deposition_per_tick"],
            )?,
        };
        safety_net.validate()?;

        world.validate()?;

        Ok(Self {
            world,
            ecology,
            environment,
            allometry,
            reproduction,
            initial_population,
            max_population,
            safety_net,
        })
    }
}

// ----- 读取辅助：缺失即报错，不做静默回落 -----

fn navigate<'a>(root: &'a serde_json::Map<String, Value>, path: &[&str]) -> Result<&'a Value, String> {
    let mut cur = root
        .get(path[0])
        .ok_or_else(|| format!("配置缺少键 `{}`", path.join(".")))?;
    for key in &path[1..] {
        cur = cur
            .get(*key)
            .ok_or_else(|| format!("配置缺少键 `{}`", path.join(".")))?;
    }
    Ok(cur)
}

fn f64_of(
    root: &serde_json::Map<String, Value>,
    path: &[&str],
) -> Result<f64, String> {
    navigate(root, path)?
        .as_f64()
        .ok_or_else(|| format!("配置键 `{}` 不是数字", path.join(".")))
}

fn u32_of(root: &serde_json::Map<String, Value>, path: &[&str]) -> Result<u32, String> {
    let v = navigate(root, path)?
        .as_u64()
        .ok_or_else(|| format!("配置键 `{}` 不是无符号整数", path.join(".")))?;
    u32::try_from(v).map_err(|_| format!("配置键 `{}` 超出 u32 范围", path.join(".")))
}

fn u64_of(root: &serde_json::Map<String, Value>, path: &[&str]) -> Result<u64, String> {
    navigate(root, path)?
        .as_u64()
        .ok_or_else(|| format!("配置键 `{}` 不是无符号整数", path.join(".")))
}

fn bool_of(root: &serde_json::Map<String, Value>, path: &[&str]) -> Result<bool, String> {
    navigate(root, path)?
        .as_bool()
        .ok_or_else(|| format!("配置键 `{}` 不是布尔值", path.join(".")))
}

fn str_of<'a>(
    root: &'a serde_json::Map<String, Value>,
    path: &[&str],
) -> Result<&'a str, String> {
    navigate(root, path)?
        .as_str()
        .ok_or_else(|| format!("配置键 `{}` 不是字符串", path.join(".")))
}

fn style_of(name: &str) -> Result<WorldGenerationStyle, String> {
    match name {
        "continental" => Ok(WorldGenerationStyle::Continental),
        "archipelago" => Ok(WorldGenerationStyle::Archipelago),
        "highland" => Ok(WorldGenerationStyle::Highland),
        other => Err(format!("未知陆块风格 `{other}`")),
    }
}

/// 拒绝未知键，避免拼写错误被静默忽略。
fn reject_unknown<'a>(
    keys: impl Iterator<Item = &'a str>,
    allowed: &[&str],
    context: &str,
) -> Result<(), String> {
    let allowed: BTreeSet<&str> = allowed.iter().copied().collect();
    let mut unknown: Vec<&str> = keys.filter(|k| !allowed.contains(k)).collect();
    if unknown.is_empty() {
        Ok(())
    } else {
        unknown.sort_unstable();
        Err(format!(
            "{context} 存在未知键: {}",
            unknown.join(", ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASELINE: &str = include_str!("../../../config/stage1_baseline.json");

    #[test]
    fn loads_repository_baseline() {
        let b = Stage1Baseline::from_json(BASELINE).expect("基线配置必须可解析");
        assert_eq!(b.initial_population, 500);
        assert_eq!(b.max_population, 5000);
        assert_eq!(b.world.map_width, 128);
        assert_eq!(b.world.map_height, 128);
        assert_eq!(b.world.seed, 12345);
        assert!(b.safety_net.enabled);
        assert!((b.ecology.stoichiometry.n_per_c - 0.15).abs() < 1e-12);
        assert!((b.allometry.mass_exponent - 2.5).abs() < 1e-12);
        assert!(b.reproduction.mutation_enabled);
        // 版本只有编译期常量一个事实源，基线必须复述同一值（ADR-0019）。
        assert_eq!(b.world.sim_version, SIM_VERSION);
        assert_eq!(b.world.schema_version, SCHEMA_VERSION);
        assert_eq!(b.world.generation.generation_version, GENERATION_VERSION);
    }

    #[test]
    fn rejects_stale_version_declaration() {
        let broken = BASELINE.replace(
            "\"sim_version\": \"0.2.0-stage1\"",
            "\"sim_version\": \"0.1.0-stage0\"",
        );
        let err = Stage1Baseline::from_json(&broken).unwrap_err();
        assert!(err.contains("sim_version"), "实际错误: {err}");
    }

    #[test]
    fn stage0_baseline_is_rejected_as_historical_evidence() {
        let stage0 = include_str!("../../../config/stage0_baseline.json");
        let err = Stage1Baseline::from_json(stage0).unwrap_err();
        assert!(err.contains("历史证据"), "实际错误: {err}");
    }

    #[test]
    fn rejects_missing_key() {
        let broken = BASELINE.replace("\"mass_exponent\": 2.5,", "");
        let err = Stage1Baseline::from_json(&broken).unwrap_err();
        assert!(err.contains("mass_exponent"), "实际错误: {err}");
    }

    #[test]
    fn rejects_unknown_root_key() {
        let broken = BASELINE.replace("\"safety_net\":", "\"saftey_net\":");
        let err = Stage1Baseline::from_json(&broken).unwrap_err();
        assert!(err.contains("未知键"), "实际错误: {err}");
    }

    #[test]
    fn rejects_inconsistent_safety_net() {
        let broken = BASELINE.replace("\"enabled\": true", "\"enabled\": false");
        let err = Stage1Baseline::from_json(&broken).unwrap_err();
        assert!(err.contains("安全网已关闭"), "实际错误: {err}");
    }
}
