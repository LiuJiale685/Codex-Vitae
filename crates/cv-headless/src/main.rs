//! Headless CLI：无需 Tauri / WebView 即可创建世界、推进 Tick、导出报告与地图。
//!
//! 子命令：
//! - `create`   生成世界并输出概要与地图
//! - `run`      生成或加载世界，推进指定 Tick，输出报告
//! - `info`     加载快照或按种子重建，输出世界信息
//! - `snapshot` 生成并保存快照（可指定用后续跑验证恢复一致性）
//! - `verify`   执行“连续运行 vs 中断恢复”确定性对照
//!
//! 所有输出都带版本、种子与哈希，便于人工核对与 CI 门禁。

mod cli;
mod commands;
mod export;
mod util;

// 配置解析已迁到 `cv-config`（ADR-0024）：Headless 与桌面应用共用同一份解析器。
use cv_config as config;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match cli::parse(&args) {
        Ok(command) => match commands::dispatch(command) {
            Ok(code) => ExitCode::from(code),
            Err(err) => {
                eprintln!("错误: {err}");
                ExitCode::from(2)
            }
        },
        Err(err) => {
            if err == "HELP" {
                println!("{}", cli::USAGE);
                return ExitCode::SUCCESS;
            }
            eprintln!("参数错误: {err}");
            eprintln!();
            eprintln!("{}", cli::USAGE);
            ExitCode::from(64)
        }
    }
}
