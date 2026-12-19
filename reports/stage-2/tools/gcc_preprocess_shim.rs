// 本机构建辅助：`gcc.exe` 薄封装，供 `windres` 预处理 RC 文件使用。
//
// 背景：本机 Rust 目标为 `x86_64-pc-windows-gnu`，rustup 自带 sysroot 里的
// gcc 驱动缺少 `cc1`，无法真正执行 C 预处理；而 `windres`（tauri-build 生成
// Windows 资源时调用）默认用 `gcc -E` 预处理 `.rc`。
//
// 本机生成的 `.rc` 只有 `#pragma code_page` 与资源语句、**没有 `#include`**，
// 因此这里实现为：
// - 参数含 `-E`：按 `-o <out>` 写出输入文件原始字节（等价于空预处理）；
// - 其它情况：原样转发给 sysroot 的真实 gcc 驱动（链接仍由它完成）。
//
// 仅构建环境使用，不参与模拟语义、不进入交付产物。

use std::path::PathBuf;
use std::process::Command;

const REAL_GCC: &str =
    r"D:\rustlang\rustup\toolchains\stable-x86_64-pc-windows-gnu\lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained\x86_64-w64-mingw32-gcc.exe";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-E") {
        let mut input: Option<PathBuf> = None;
        let mut output: Option<PathBuf> = None;
        let mut i = 0;
        while i < args.len() {
            if args[i] == "-o" {
                output = args.get(i + 1).map(PathBuf::from);
                i += 2;
                continue;
            }
            let arg = &args[i];
            if !arg.starts_with('-') && input.is_none() {
                let p = PathBuf::from(arg);
                if p.exists() {
                    input = Some(p);
                }
            }
            i += 1;
        }
        let Some(input) = input else {
            std::process::exit(1);
        };
        let data = std::fs::read(&input).unwrap_or_default();
        match output {
            Some(path) => {
                let _ = std::fs::write(path, data);
            }
            None => {
                use std::io::Write;
                let _ = std::io::stdout().write_all(&data);
            }
        }
        return;
    }
    let status = Command::new(REAL_GCC)
        .args(&args)
        .status()
        .expect("无法启动真实 gcc 驱动");
    std::process::exit(status.code().unwrap_or(1));
}
