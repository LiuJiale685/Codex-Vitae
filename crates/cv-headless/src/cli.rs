//! 命令行解析（手写，不引入 clap：减少依赖体积与编译时间）。
//!
//! 支持两种等价写法：
//! - 子命令：`codex-vitae run --seed 12345 --ticks 1000`
//! - 旧式一键：`codex-vitae --seed 12345 --ticks 100000 --headless --report report.json`

use std::path::PathBuf;

use cv_core::WorldGenerationStyle;

pub const USAGE: &str = "\
Codex Vitae Headless CLI（Stage 1）

用法:
  codex-vitae <子命令> [选项]
  codex-vitae --seed <u64> --ticks <u64> [--headless] [--report <path>]

子命令:
  create     生成世界，输出概要；可导出地图
  run        生成或加载世界，推进 Tick，输出报告
  info       加载快照或按种子重建，输出世界信息
  snapshot   生成世界并保存快照
  verify     对照验证：连续运行 vs 中断恢复，检查确定性

通用选项:
  --seed <u64>                世界种子（默认 12345）
  --ticks <u64>               推进/对照的 Tick 数（默认 0）
  --config <path>             读取 Stage 1 基线配置（如 config/stage1_baseline.json）
  --population <u32>          初始生态个体数（POP-002，默认 0 = 不播种）
  --load-population <u32>     额外播种压测个体数（POP-001，默认 0）
  --perf                      逐 Tick 计时，报告中给出 p50/p95
  --snapshot-out <path>       生成的快照保存路径
  --load <path>               加载已有快照作为起点
  --report <path>             报告输出路径（默认标准输出）
  --map-out <path>            地图导出路径（.json / .txt / .ppm）
  --map-format <fmt>          地图格式：json | txt | ppm（默认按扩展名推断）
  --probes <u32>              创建用于空间索引验证的探针数量（默认 0）
  --style <name>              陆块风格：continental | archipelago | highland
  --land-ratio <f64>          目标陆地比例（默认 0.45）
  --relief <f64>              地形起伏尺度（默认 1.0）
  --verify-ticks-2 <u64>      仅 verify：第二次运行的总 Tick（等价于 --ticks）
  --quiet                     只输出关键摘要
  --headless                  兼容参数，等同于默认无 UI 模式
  -h, --help                  显示帮助

Stage 1 生态模式示例:
  codex-vitae run --config config/stage1_baseline.json --ticks 1000 \\
      --population 500 --perf --report reports/stage-1/run.json

退出码:
  0  成功且全部检查通过
  1  成功但存在未通过的质量检查（或确定性不一致）
  2  运行错误
  64 参数错误
";

/// 地图导出格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapFormat {
    Json,
    Txt,
    Ppm,
}

/// 子命令。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubCommand {
    Create,
    Run,
    Info,
    Snapshot,
    Verify,
}

/// 解析后的命令。
#[derive(Debug, Clone)]
pub struct Command {
    pub sub: SubCommand,
    pub seed: u64,
    pub ticks: u64,
    pub snapshot_out: Option<PathBuf>,
    pub load: Option<PathBuf>,
    pub report: Option<PathBuf>,
    pub map_out: Option<PathBuf>,
    pub map_format: Option<MapFormat>,
    pub probes: u32,
    pub style: WorldGenerationStyle,
    pub land_ratio: f64,
    pub relief: f64,
    pub quiet: bool,
    /// Stage 1 基线配置路径（`config/stage1_baseline.json`）。
    pub config_path: Option<PathBuf>,
    /// 初始生态个体数（POP-002）。
    pub population: u32,
    /// 额外压测个体数（POP-001）。
    pub load_population: u32,
    /// 是否逐 Tick 计时。
    pub perf: bool,
}

impl Default for Command {
    fn default() -> Self {
        Self {
            sub: SubCommand::Run,
            seed: 12345,
            ticks: 0,
            snapshot_out: None,
            load: None,
            report: None,
            map_out: None,
            map_format: None,
            probes: 0,
            style: WorldGenerationStyle::Continental,
            land_ratio: 0.45,
            relief: 1.0,
            quiet: false,
            config_path: None,
            population: 0,
            load_population: 0,
            perf: false,
        }
    }
}

/// 解析参数。
pub fn parse(args: &[String]) -> Result<Command, String> {
    let mut cmd = Command::default();
    let mut idx = 0usize;
    let mut saw_sub = false;

    // 若第一个参数不是以 `-` 开头，视为子命令。
    if let Some(first) = args.first() {
        if !first.starts_with('-') {
            cmd.sub = match first.as_str() {
                "create" => SubCommand::Create,
                "run" => SubCommand::Run,
                "info" => SubCommand::Info,
                "snapshot" => SubCommand::Snapshot,
                "verify" => SubCommand::Verify,
                other => return Err(format!("未知子命令 `{other}`")),
            };
            saw_sub = true;
            idx = 1;
        }
    }

    // 无子命令但只有 --help 时也输出帮助。
    while idx < args.len() {
        let arg = &args[idx];
        match arg.as_str() {
            "-h" | "--help" => {
                return Err("HELP".to_string());
            }
            "--headless" => {
                idx += 1;
            }
            "--quiet" => {
                cmd.quiet = true;
                idx += 1;
            }
            "--seed" => {
                cmd.seed = parse_value(args, idx, "--seed")?.parse::<u64>()
                    .map_err(|e| format!("--seed 不是合法 u64: {e}"))?;
                idx += 2;
            }
            "--ticks" => {
                cmd.ticks = parse_u64(args, idx, "--ticks")?;
                idx += 2;
            }
            "--verify-ticks-2" => {
                cmd.ticks = parse_u64(args, idx, "--verify-ticks-2")?;
                idx += 2;
            }
            "--snapshot-out" => {
                cmd.snapshot_out = Some(PathBuf::from(parse_value(args, idx, "--snapshot-out")?));
                idx += 2;
            }
            "--load" => {
                cmd.load = Some(PathBuf::from(parse_value(args, idx, "--load")?));
                idx += 2;
            }
            "--report" => {
                cmd.report = Some(PathBuf::from(parse_value(args, idx, "--report")?));
                idx += 2;
            }
            "--map-out" => {
                cmd.map_out = Some(PathBuf::from(parse_value(args, idx, "--map-out")?));
                idx += 2;
            }
            "--map-format" => {
                let v = parse_value(args, idx, "--map-format")?;
                cmd.map_format = Some(match v.as_str() {
                    "json" => MapFormat::Json,
                    "txt" => MapFormat::Txt,
                    "ppm" => MapFormat::Ppm,
                    other => return Err(format!("未知地图格式 `{other}`")),
                });
                idx += 2;
            }
            "--probes" => {
                cmd.probes = parse_value(args, idx, "--probes")?
                    .parse::<u32>()
                    .map_err(|e| format!("--probes 不是合法 u32: {e}"))?;
                idx += 2;
            }
            "--style" => {
                let v = parse_value(args, idx, "--style")?;
                cmd.style = match v.as_str() {
                    "continental" => WorldGenerationStyle::Continental,
                    "archipelago" => WorldGenerationStyle::Archipelago,
                    "highland" => WorldGenerationStyle::Highland,
                    other => return Err(format!("未知陆块风格 `{other}`")),
                };
                idx += 2;
            }
            "--land-ratio" => {
                cmd.land_ratio = parse_value(args, idx, "--land-ratio")?
                    .parse::<f64>()
                    .map_err(|e| format!("--land-ratio 不是合法浮点数: {e}"))?;
                idx += 2;
            }
            "--relief" => {
                cmd.relief = parse_value(args, idx, "--relief")?
                    .parse::<f64>()
                    .map_err(|e| format!("--relief 不是合法浮点数: {e}"))?;
                idx += 2;
            }
            "--config" => {
                cmd.config_path = Some(PathBuf::from(parse_value(args, idx, "--config")?));
                idx += 2;
            }
            "--population" => {
                cmd.population = parse_value(args, idx, "--population")?
                    .parse::<u32>()
                    .map_err(|e| format!("--population 不是合法 u32: {e}"))?;
                idx += 2;
            }
            "--load-population" => {
                cmd.load_population = parse_value(args, idx, "--load-population")?
                    .parse::<u32>()
                    .map_err(|e| format!("--load-population 不是合法 u32: {e}"))?;
                idx += 2;
            }
            "--perf" => {
                cmd.perf = true;
                idx += 1;
            }
            other => {
                return Err(format!("未知参数 `{other}`"));
            }
        }
    }

    if !saw_sub && cmd.probes == 0 && cmd.ticks == 0 && cmd.map_out.is_none() && cmd.report.is_none()
        && cmd.snapshot_out.is_none()
        && cmd.load.is_none()
    {
        return Err("未提供任何操作，请使用 --help 查看用法".to_string());
    }

    if let Some(path) = &cmd.map_out {
        if cmd.map_format.is_none() {
            cmd.map_format = Some(infer_format(path));
        }
    }

    if cmd.snapshot_out.is_none() && cmd.sub == SubCommand::Snapshot {
        cmd.snapshot_out = Some(PathBuf::from("world.cvsnap"));
    }

    Ok(cmd)
}

fn parse_value(args: &[String], idx: usize, name: &str) -> Result<String, String> {
    args.get(idx + 1)
        .cloned()
        .ok_or_else(|| format!("{name} 缺少取值"))
}

fn parse_u64(args: &[String], idx: usize, name: &str) -> Result<u64, String> {
    parse_value(args, idx, name)?
        .parse::<u64>()
        .map_err(|e| format!("{name} 不是合法 u64: {e}"))
}

fn infer_format(path: &std::path::Path) -> MapFormat {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "txt" => MapFormat::Txt,
        "ppm" => MapFormat::Ppm,
        _ => MapFormat::Json,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_subcommand_form() {
        let cmd = parse(&args(&["run", "--seed", "42", "--ticks", "100"])).unwrap();
        assert_eq!(cmd.sub, SubCommand::Run);
        assert_eq!(cmd.seed, 42);
        assert_eq!(cmd.ticks, 100);
    }

    #[test]
    fn parses_legacy_form() {
        let cmd = parse(&args(&[
            "--seed",
            "12345",
            "--ticks",
            "1000",
            "--headless",
            "--report",
            "report.json",
        ]))
        .unwrap();
        assert_eq!(cmd.sub, SubCommand::Run);
        assert_eq!(cmd.seed, 12345);
        assert_eq!(cmd.ticks, 1000);
        assert_eq!(cmd.report, Some(PathBuf::from("report.json")));
    }

    #[test]
    fn infers_map_format() {
        let cmd = parse(&args(&["create", "--map-out", "m.txt"])).unwrap();
        assert_eq!(cmd.map_format, Some(MapFormat::Txt));
        let cmd = parse(&args(&["create", "--map-out", "m.ppm"])).unwrap();
        assert_eq!(cmd.map_format, Some(MapFormat::Ppm));
        let cmd = parse(&args(&["create", "--map-out", "m.json"])).unwrap();
        assert_eq!(cmd.map_format, Some(MapFormat::Json));
    }

    #[test]
    fn rejects_unknown_flag() {
        assert!(parse(&args(&["run", "--nope"])).is_err());
    }

    #[test]
    fn empty_invocation_rejected() {
        assert!(parse(&args(&[])).is_err());
    }
}
