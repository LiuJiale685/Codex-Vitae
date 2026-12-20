//! 基线配置加载：Stage 1（`config/stage1_baseline.json`）与
//! Stage 2（`config/stage2_baseline.json`，见 `stage2` 模块）。
//!
//! 本 crate 由 `cv-headless::config` 迁出（ADR-0024），供 Headless CLI 与
//! 桌面应用（`cv-runtime` / `cv-app`）共用同一份解析与校验逻辑——
//! 参数只有一个事实源，不允许两套解析器各自漂移。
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
    AllometryCoefficients, Archetype, ArchetypeMix, GenomeDefaults, LifeHistoryParams,
    MutationClamp, WorldConfig, WorldGenerationConfig, WorldGenerationStyle, GENERATION_VERSION,
    SCHEMA_VERSION, SIM_VERSION,
};
use cv_world::env::{EnvironmentFieldParams, MoistureTable, SafetyNetParams};
use cv_world::ledger::LedgerPolicy;
use cv_world::life::{
    ConsumerParams, DecomposerParams, EnergyDensity, EcologyParams, MortalityParams, ProducerParams,
    ReserveParams, Stoichiometry,
};
use cv_world::reproduction::ReproductionParams;
use cv_world::scheduler::{RunControl, TickPhase};
use cv_world::world::WorldBuildOptions;
use serde_json::Value;

pub mod stage2;
pub mod stage3;
pub mod stage4;
pub mod stage5a;

/// 从基线配置装配出的完整构建参数。
#[derive(Debug, Clone, PartialEq)]
pub struct Stage1Baseline {
    pub world: WorldConfig,
    pub ecology: EcologyParams,
    pub environment: EnvironmentFieldParams,
    pub allometry: AllometryCoefficients,
    pub reproduction: ReproductionParams,
    pub initial_population: u32,
    pub max_population: u32,
    pub safety_net: SafetyNetParams,
    pub life_history: LifeHistoryParams,
    pub genome_defaults: GenomeDefaults,
    pub archetype_mix: [ArchetypeMix; 5],
    pub run_control: RunControl,
    pub ledger_policy: LedgerPolicy,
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
        Self::from_json_with_extra(text, &[])
    }

    /// 解析基线，并允许根节点出现额外段（Stage 2 基线在 Stage 1 段之上扩展）。
    ///
    /// 额外段只放宽**根键白名单**；它们的内部键由调用方自行校验，
    /// 版本校验与全部 Stage 1 段的行为完全不变。
    pub fn from_json_with_extra(text: &str, extra_root_keys: &[&str]) -> Result<Self, String> {
        let root: Value =
            serde_json::from_str(text).map_err(|e| format!("配置不是合法 JSON: {e}"))?;
        let root = root
            .as_object()
            .ok_or_else(|| "配置根节点必须是对象".to_string())?;

        // --- 版本：基线只能复述编译期常量，不允许形成第二事实源 ---
        // 版本检查必须先于键白名单：Stage 0 基线含已废弃的 `geo_checks` 段，
        // 若先做未知键检查，过期基线会得到「未知键」而非「已过期」的误导性错误。
        // 常量定义在 cv-core::version（ADR-0019）；Stage 0 产物仅作历史证据（ADR-0018）。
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

        let mut allowed_root = vec![
            "sim_version",
            "schema_version",
            "generation_version",
            "world",
            "generation",
            "run_control",
            "genome",
            "allometry",
            "life_history",
            "population",
            "ecology",
            "safety_net",
            "ledger",
            "scheduler",
        ];
        allowed_root.extend_from_slice(extra_root_keys);
        reject_unknown(
            root.keys().map(|s| s.as_str()),
            &allowed_root,
            "根节点",
        )?;

        // 嵌套段同样拒绝未知键：只校验根节点会让「拼错的子键」被静默忽略，
        // 例如把 `offspring_mass_fraction` 拼错后行为完全不变却无人发现。
        reject_unknown_nested(root, &["world"], &[
            "seed", "map_width", "map_height", "sbl_per_cell", "minutes_per_tick",
            "ticks_per_sim_day",
        ])?;
        reject_unknown_nested(root, &["generation"], &[
            "land_ratio", "relief_scale", "landmass_style", "river_accumulation_threshold",
            "lake_min_area_cells", "noise_octaves",
        ])?;
        reject_unknown_nested(root, &["run_control"], &["speed_multiplier", "paused"])?;
        reject_unknown_nested(root, &["genome"], &[
            "pending_calibration", "note", "thermal_optimum", "thermal_tolerance",
            "mutation_rate", "mutation_sigma", "mutation_enabled", "mutation_clamp",
        ])?;
        for trait_name in [
            "body_scale",
            "maintenance_rate",
            "activity_power",
            "movement_efficiency",
            "perception_range",
            "water_retention",
            "thermal_optimum",
            "thermal_tolerance",
            "reproductive_investment",
        ] {
            // `mutation_clamp` 的每个值必须是二元区间，长度与数值由后续解析校验。
            let v = navigate(root, &["genome", "mutation_clamp", trait_name])?;
            let pair = v
                .as_array()
                .ok_or_else(|| format!("genome.mutation_clamp.{trait_name} 必须是二元数组"))?;
            if pair.len() != 2 {
                return Err(format!("genome.mutation_clamp.{trait_name} 必须是二元数组"));
            }
        }
        reject_unknown_nested(root, &["genome", "mutation_clamp"], &[
            "body_scale",
            "maintenance_rate",
            "activity_power",
            "movement_efficiency",
            "perception_range",
            "water_retention",
            "thermal_optimum",
            "thermal_tolerance",
            "reproductive_investment",
        ])?;
        reject_unknown_nested(root, &["allometry"], &[
            "pending_calibration", "base_length", "mass_coefficient", "mass_exponent",
            "metabolic_coefficient", "metabolic_exponent", "movement_cost_factor",
        ])?;
        reject_unknown_nested(root, &["life_history"], &[
            "maturity_age_days", "lifespan_days", "reproduction_interval_days", "offspring_count",
        ])?;
        reject_unknown_nested(root, &["population"], &["initial_count", "max_count", "mix"])?;
        reject_unknown_nested(root, &["population", "mix"], &[
            "fast_producer", "hardy_producer", "small_consumer", "detritivore",
            "opportunist_consumer",
        ])?;
        reject_unknown_nested(root, &["ecology"], &[
            "pending_calibration", "stoichiometry", "energy_density", "environment_field",
            "producer", "consumer", "decomposer", "reserve", "mortality", "reproduction",
        ])?;
        reject_unknown_nested(root, &["ecology", "stoichiometry"], &["n_per_c", "p_per_c"])?;
        reject_unknown_nested(root, &["ecology", "energy_density"], &[
            "living_biomass", "detritus",
        ])?;
        reject_unknown_nested(root, &["ecology", "environment_field"], &[
            "base_temperature", "latitude_temperature_gradient", "elevation_lapse_rate",
            "base_light", "latitude_light_gradient", "moisture",
        ])?;
        reject_unknown_nested(root, &["ecology", "environment_field", "moisture"], &[
            "ocean", "lake", "river", "plains", "hills", "mountains",
        ])?;
        reject_unknown_nested(root, &["ecology", "producer"], &[
            "specific_fixation_per_tick", "min_water_factor", "light_half_saturation",
        ])?;
        reject_unknown_nested(root, &["ecology", "consumer"], &[
            "assimilation_efficiency", "reserve_share_of_digestive_loss",
            "max_prey_mass_fraction_per_tick", "min_prey_mass",
        ])?;
        reject_unknown_nested(root, &["ecology", "decomposer"], &[
            "assimilation_efficiency", "max_detritus_fraction_per_tick", "min_detritus_mass",
        ])?;
        reject_unknown_nested(root, &["ecology", "reserve"], &[
            "storage_efficiency", "starting_fraction_of_maintenance",
            "max_fraction_of_maintenance",
        ])?;
        reject_unknown_nested(root, &["ecology", "mortality"], &[
            "starvation_health_loss_per_tick", "health_recovery_per_tick",
            "min_viable_mass_fraction", "death_energy_dissipation_ratio",
        ])?;
        reject_unknown_nested(root, &["ecology", "reproduction"], &[
            "min_energy_reserve", "min_health", "offspring_energy_fraction",
            "offspring_mass_fraction", "sexual_partner_radius_sbl",
        ])?;
        reject_unknown_nested(root, &["safety_net"], &[
            "enabled", "c_deposition_per_tick", "n_deposition_per_tick",
            "p_deposition_per_tick", "deposition_target", "note",
        ])?;
        reject_unknown_nested(root, &["ledger"], &[
            "relative_residual_threshold", "epsilon", "check_negative_pools_every_tick",
        ])?;
        reject_unknown_nested(root, &["scheduler"], &["tick_phase_order"])?;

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
                reserve_share_of_digestive_loss: f64_of(
                    root,
                    &["ecology", "consumer", "reserve_share_of_digestive_loss"],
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

        // --- genome：待校准参数与突变钳制区间 ---
        let genome_defaults = GenomeDefaults {
            thermal_optimum: f64_of(root, &["genome", "thermal_optimum"])?,
            thermal_tolerance: f64_of(root, &["genome", "thermal_tolerance"])?,
            mutation_rate: f64_of(root, &["genome", "mutation_rate"])?,
            mutation_sigma: f64_of(root, &["genome", "mutation_sigma"])?,
            mutation_enabled: bool_of(root, &["genome", "mutation_enabled"])?,
        };
        genome_defaults.validate()?;

        let clamp_pair = |trait_name: &str| -> Result<[f64; 2], String> {
            let path = ["genome", "mutation_clamp", trait_name];
            let pair = navigate(root, &path)?
                .as_array()
                .ok_or_else(|| format!("genome.mutation_clamp.{trait_name} 必须是二元数组"))?;
            let lo = pair[0]
                .as_f64()
                .ok_or_else(|| format!("genome.mutation_clamp.{trait_name}[0] 不是数字"))?;
            let hi = pair[1]
                .as_f64()
                .ok_or_else(|| format!("genome.mutation_clamp.{trait_name}[1] 不是数字"))?;
            Ok([lo, hi])
        };
        let mutation_clamp = MutationClamp {
            body_scale: clamp_pair("body_scale")?,
            maintenance_rate: clamp_pair("maintenance_rate")?,
            activity_power: clamp_pair("activity_power")?,
            movement_efficiency: clamp_pair("movement_efficiency")?,
            perception_range: clamp_pair("perception_range")?,
            water_retention: clamp_pair("water_retention")?,
            thermal_optimum: clamp_pair("thermal_optimum")?,
            thermal_tolerance: clamp_pair("thermal_tolerance")?,
            reproductive_investment: clamp_pair("reproductive_investment")?,
        };
        mutation_clamp.validate()?;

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
            offspring_mass_fraction: f64_of(
                root,
                &["ecology", "reproduction", "offspring_mass_fraction"],
            )?,
            mutation_clamp,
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
        let weight = |key: &str| -> Result<f64, String> {
            f64_of(root, &["population", "mix", key])
        };
        let archetype_mix = [
            ArchetypeMix {
                archetype: Archetype::FastProducer,
                weight: weight("fast_producer")?,
            },
            ArchetypeMix {
                archetype: Archetype::HardyProducer,
                weight: weight("hardy_producer")?,
            },
            ArchetypeMix {
                archetype: Archetype::SmallConsumer,
                weight: weight("small_consumer")?,
            },
            ArchetypeMix {
                archetype: Archetype::Detritivore,
                weight: weight("detritivore")?,
            },
            ArchetypeMix {
                archetype: Archetype::OpportunistConsumer,
                weight: weight("opportunist_consumer")?,
            },
        ];

        // --- life_history（LIFE-001~004）---
        let life_history = LifeHistoryParams {
            maturity_age_days: f64_of(root, &["life_history", "maturity_age_days"])?,
            lifespan_days: f64_of(root, &["life_history", "lifespan_days"])?,
            reproduction_interval_days: f64_of(
                root,
                &["life_history", "reproduction_interval_days"],
            )?,
            offspring_count: u32_of(root, &["life_history", "offspring_count"])?,
        };
        life_history.validate()?;

        // --- run_control（不参与模拟结果，但必须真正作用到调度器）---
        let mut run_control = RunControl::default();
        run_control.set_speed(f64_of(root, &["run_control", "speed_multiplier"])?)?;
        run_control.paused = bool_of(root, &["run_control", "paused"])?;

        // --- ledger 门禁策略 ---
        let ledger_policy = LedgerPolicy {
            relative_residual_threshold: f64_of(
                root,
                &["ledger", "relative_residual_threshold"],
            )?,
            epsilon: f64_of(root, &["ledger", "epsilon"])?,
            check_negative_pools_every_tick: bool_of(
                root,
                &["ledger", "check_negative_pools_every_tick"],
            )?,
        };
        ledger_policy.validate()?;

        // --- scheduler：阶段顺序是冻结契约，只能声明不能改 ---
        let phases = navigate(root, &["scheduler", "tick_phase_order"])?
            .as_array()
            .ok_or_else(|| "scheduler.tick_phase_order 必须是数组".to_string())?;
        let declared: Vec<&str> = phases
            .iter()
            .map(|v| v.as_str().ok_or_else(|| "阶段名必须是字符串".to_string()))
            .collect::<Result<_, _>>()?;
        let expected: Vec<&str> = TickPhase::ALL.iter().map(|p| p.as_str()).collect();
        if declared != expected {
            return Err(format!(
                "scheduler.tick_phase_order = {declared:?} 与冻结顺序 {expected:?} 不一致（ADR-0009）"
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
            life_history,
            genome_defaults,
            archetype_mix,
            run_control,
            ledger_policy,
        })
    }

    /// 由基线装配 `WorldBuildOptions`。
    ///
    /// Headless 与桌面应用共用这一入口：参数只在这一个地方从基线流进世界，
    /// 避免两套装配顺序导致「同一基线、两个世界」。
    pub fn world_options(&self) -> WorldBuildOptions {
        WorldBuildOptions::new(self.world.clone())
            .with_ecology(self.ecology.clone())
            .with_allometry(self.allometry.clone())
            .with_reproduction(self.reproduction.clone())
            .with_life_history(self.life_history.clone())
            .with_genome_defaults(self.genome_defaults.clone())
            .with_archetype_mix(self.archetype_mix)
            .with_ledger_policy(self.ledger_policy)
            .with_safety_net(self.safety_net)
            .with_environment(self.environment.clone())
            .with_initial_population(self.initial_population)
            .with_max_population(self.max_population)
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

/// 拒绝嵌套对象中的未知键。路径不存在时不报错（缺键由各字段读取处报错），
/// 这样「段整体缺失」与「段内拼错」都会得到明确错误。
fn reject_unknown_nested(
    root: &serde_json::Map<String, Value>,
    path: &[&str],
    allowed: &[&str],
) -> Result<(), String> {
    let mut cur: &Value = match root.get(path[0]) {
        Some(v) => v,
        None => return Ok(()),
    };
    for key in &path[1..] {
        match cur.get(*key) {
            Some(v) => cur = v,
            None => return Ok(()),
        }
    }
    match cur.as_object() {
        Some(obj) => reject_unknown(
            obj.keys().map(|s| s.as_str()),
            allowed,
            &path.join("."),
        ),
        None => Err(format!("配置键 `{}` 必须是对象", path.join("."))),
    }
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
            &format!("\"sim_version\": \"{SIM_VERSION}\""),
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
    fn loads_life_history_genome_and_mix() {
        let b = Stage1Baseline::from_json(BASELINE).expect("基线配置必须可解析");
        assert_eq!(b.life_history.maturity_age_days, 2.0);
        assert_eq!(b.life_history.lifespan_days, 12.0);
        assert_eq!(b.life_history.offspring_count, 2);
        assert_eq!(b.genome_defaults.mutation_rate, 0.01);
        assert!(b.genome_defaults.mutation_enabled);
        assert_eq!(b.archetype_mix[0].archetype, Archetype::FastProducer);
        assert!((b.archetype_mix[0].weight - 0.40).abs() < 1e-12);
        assert_eq!(b.ledger_policy.relative_residual_threshold, 1e-6);
        assert_eq!(b.reproduction.offspring_mass_fraction, 0.35);
        // 突变钳制区间必须与基线 §1.3 一致。
        assert_eq!(b.reproduction.mutation_clamp.body_scale, [0.5, 3.0]);
        assert_eq!(b.reproduction.mutation_clamp.perception_range, [1.0, 20.0]);
    }

    #[test]
    fn rejects_unknown_nested_key() {
        let broken = BASELINE.replace("\"offspring_mass_fraction\"", "\"offspring_mass_fractoin\"");
        let err = Stage1Baseline::from_json(&broken).unwrap_err();
        assert!(err.contains("未知键"), "实际错误: {err}");
        assert!(err.contains("offspring_mass_fractoin"), "实际错误: {err}");
    }

    #[test]
    fn rejects_inverted_mutation_clamp() {
        let broken = BASELINE.replace("\"body_scale\": [0.5, 3.0]", "\"body_scale\": [3.0, 0.5]");
        let err = Stage1Baseline::from_json(&broken).unwrap_err();
        assert!(err.contains("下界"), "实际错误: {err}");
    }

    #[test]
    fn enforces_frozen_tick_phase_order() {
        let broken = BASELINE.replace(
            "\"tick_phase_order\": [\"tick_begin\", \"environment\", \"life\"",
            "\"tick_phase_order\": [\"tick_begin\", \"environment\", \"growth\"",
        );
        let err = Stage1Baseline::from_json(&broken).unwrap_err();
        assert!(err.contains("冻结顺序"), "实际错误: {err}");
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
