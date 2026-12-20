//! 输出与构建世界的小工具。

use cv_config::stage3::Stage3Baseline;
use cv_core::{WorldConfig, WorldGenerationConfig};
use cv_world::env::DynamicsParams;
use cv_world::world::{World, WorldBuildOptions};

use crate::cli::Command;
use crate::config::Stage1Baseline;

/// 依据命令构造世界配置（不含 Stage 1 基线文件）。
pub fn build_config(cmd: &Command) -> Result<WorldConfig, String> {
    let mut generation = WorldGenerationConfig::default()
        .with_seed(cmd.seed)
        .clone();
    generation.land_ratio = cmd.land_ratio;
    generation.relief_scale = cmd.relief;
    generation.landmass_style = cmd.style;
    let config = WorldConfig::with_generation(cmd.seed, generation);
    config.validate()?;
    Ok(config)
}

/// 读取 `--config` 指定的基线（未指定则返回 None）。
pub fn load_baseline(cmd: &Command) -> Result<Option<Stage1Baseline>, String> {
    match &cmd.config_path {
        Some(path) => Ok(Some(Stage1Baseline::load(path)?)),
        None => Ok(None),
    }
}

/// 读取 `--config`；若文件是 Stage 3 基线，返回其 Stage 2 部分与动态环境参数。
fn load_stage3(cmd: &Command) -> Result<Option<Stage3Baseline>, String> {
    let Some(path) = &cmd.config_path else {
        return Ok(None);
    };
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("读取配置失败 {}: {e}", path.display()))?;
    if !text.contains("\"diel\"") {
        return Ok(None);
    }
    Ok(Some(Stage3Baseline::from_json(&text)?))
}

/// 读取 `--config`；若文件是 Stage 5A 基线（含 `social` 根段），返回完整 Stage 5A 基线。
fn load_stage5a(cmd: &Command) -> Result<Option<cv_config::stage5a::Stage5ABaseline>, String> {
    let Some(path) = &cmd.config_path else {
        return Ok(None);
    };
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("读取配置失败 {}: {e}", path.display()))?;
    if !text.contains("\"social\"") {
        return Ok(None);
    }
    Ok(Some(cv_config::stage5a::Stage5ABaseline::from_json(&text)?))
}

/// 构建世界。返回 (world, 生成耗时毫秒)。
///
/// 给了 `--config` 时，世界参数全部来自基线文件（种子仍可用 `--seed` 覆盖），
/// 并按 POP-002 播种初始种群；`--population` 显式给出时以命令行为准。
pub fn build_world(cmd: &Command) -> Result<(World, f64), String> {
    let started = std::time::Instant::now();
    let stage5a = load_stage5a(cmd)?;
    let stage3_owned = if stage5a.is_some() {
        None
    } else {
        load_stage3(cmd)?
    };
    let stage3: Option<&Stage3Baseline> = stage5a
        .as_ref()
        .map(|s| &s.stage4.stage3)
        .or(stage3_owned.as_ref());
    let baseline = if stage3.is_some() {
        None
    } else {
        load_baseline(cmd)?
    };

    let mut options = if let Some(s3) = stage3 {
        let b = &s3.stage2.stage1;
        let mut config = b.world.clone();
        if cmd.seed != config.seed {
            config = WorldConfig::with_generation(cmd.seed, config.generation.clone());
            config.map_width = b.world.map_width;
            config.map_height = b.world.map_height;
            config.bounds = b.world.bounds.clone();
            config.unit_profile = b.world.unit_profile.clone();
            config.time_profile = b.world.time_profile.clone();
            config.simulation_profile = b.world.simulation_profile.clone();
        }
        WorldBuildOptions::new(config)
            .with_ecology(b.ecology.clone())
            .with_allometry(b.allometry.clone())
            .with_reproduction(b.reproduction.clone())
            .with_life_history(b.life_history.clone())
            .with_genome_defaults(b.genome_defaults.clone())
            .with_archetype_mix(b.archetype_mix)
            .with_ledger_policy(b.ledger_policy)
            .with_safety_net(b.safety_net)
            .with_environment(b.environment.clone())
            .with_initial_population(initial_population_for(cmd, b))
            .with_max_population(b.max_population)
            .with_dynamic_environment(s3.dynamic_environment)
            .with_dynamics(DynamicsParams {
                diel: s3.diel,
                season: s3.season,
                weather: s3.weather,
                water: s3.water,
            })
            .with_behavior(s3.behavior)
            .with_dev_mode(s3.dev_mode.clone())
            .with_funnel_window(
                s3.reproduction_r1.window_ticks,
                s3.reproduction_r1.min_sample_size,
            )
            .with_disaster(s3.disaster)
    } else {
        match &baseline {
            Some(b) => {
                let mut config = b.world.clone();
                if cmd.seed != config.seed {
                    config = WorldConfig::with_generation(cmd.seed, config.generation.clone());
                    config.map_width = b.world.map_width;
                    config.map_height = b.world.map_height;
                    config.bounds = b.world.bounds.clone();
                    config.unit_profile = b.world.unit_profile.clone();
                    config.time_profile = b.world.time_profile.clone();
                    config.simulation_profile = b.world.simulation_profile.clone();
                }
                WorldBuildOptions::new(config)
                    .with_ecology(b.ecology.clone())
                    .with_allometry(b.allometry.clone())
                    .with_reproduction(b.reproduction.clone())
                    .with_life_history(b.life_history.clone())
                    .with_genome_defaults(b.genome_defaults.clone())
                    .with_archetype_mix(b.archetype_mix)
                    .with_ledger_policy(b.ledger_policy)
                    .with_safety_net(b.safety_net)
                    .with_environment(b.environment.clone())
                    .with_initial_population(initial_population_for(cmd, b))
                    .with_max_population(b.max_population)
            }
            None => {
                let config = build_config(cmd)?;
                WorldBuildOptions::new(config).with_initial_population(cmd.population)
            }
        }
    };
    options.probe_count = cmd.probes;
    // Stage 5A：社会生态参数与只读附身参数（存在时覆盖）。
    if let Some(s5) = &stage5a {
        options = options
            .with_possession(s5.stage4.possession)
            .with_social(s5.social);
    }

    let run_control = if let Some(s3) = stage3 {
        Some(s3.stage2.stage1.run_control.clone())
    } else {
        baseline.as_ref().map(|b| b.run_control.clone())
    };
    let mut world = World::build(options)?;
    if let Some(control) = run_control {
        // 基线里的运行控制必须真正作用到调度器，否则「paused=true 却照常推进」
        // 会让配置成为摆设。
        *world.scheduler_mut().control_mut() = control;
    }
    // 压测个体在初始种群之后补种：先有生态基线，再叠加载荷。
    if cmd.load_population > 0 {
        world.seed_population(cmd.load_population)?;
        world.reset_ledger_baseline();
    }
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    Ok((world, ms))
}

/// `--population` 优先；为 0 时用基线文件的 `population.initial_count`。
fn initial_population_for(cmd: &Command, baseline: &Stage1Baseline) -> u32 {
    if cmd.population > 0 {
        cmd.population
    } else {
        baseline.initial_population
    }
}

/// 人类可读的毫秒/秒格式化。
pub fn format_duration_ms(ms: f64) -> String {
    if ms >= 1000.0 {
        format!("{:.3} s", ms / 1000.0)
    } else {
        format!("{ms:.3} ms")
    }
}

/// 数字千分位（避免引入额外格式化依赖）。
pub fn thousands(n: u64) -> String {
    let s = n.to_string();
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in bytes.iter().enumerate() {
        if i > 0 && (bytes.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(*ch as char);
    }
    out
}
