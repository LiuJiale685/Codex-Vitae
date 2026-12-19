//! 输出与构建世界的小工具。

use cv_core::{WorldConfig, WorldGenerationConfig};
use cv_world::world::{World, WorldBuildOptions};

use crate::cli::Command;

/// 依据命令构造世界配置。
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

/// 构建世界。返回 (world, 生成耗时毫秒)。
pub fn build_world(cmd: &Command) -> Result<(World, f64), String> {
    let config = build_config(cmd)?;
    let started = std::time::Instant::now();
    let options = WorldBuildOptions {
        config,
        probe_count: cmd.probes,
        initial_population: 0,
    };
    let world = World::build(options)?;
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    Ok((world, ms))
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
