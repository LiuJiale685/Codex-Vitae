//! 地图导出：JSON / TXT / PPM。
//!
//! 全部导出纯由地理数据生成，不包含任何伪造内容；
//! JSON 带完整数组，便于外部脚本与后续 UI 复用。

use std::fmt::Write as _;
use std::path::Path;

use cv_world::geo::{FlowDir, Geography, TerrainType};
use cv_world::world::World;

/// 导出地图。返回写入字节数。
pub fn write_map(world: &World, path: &Path, format: crate::cli::MapFormat) -> Result<usize, String> {
    let content = match format {
        crate::cli::MapFormat::Json => map_json(world),
        crate::cli::MapFormat::Txt => map_txt(world.geography()),
        crate::cli::MapFormat::Ppm => return write_ppm(world.geography(), path),
    };
    std::fs::write(path, content.as_bytes())
        .map_err(|e| format!("写入地图失败 {}: {e}", path.display()))?;
    Ok(content.len())
}

/// 单字符地形图例。
fn terrain_char(t: TerrainType) -> char {
    match t {
        TerrainType::Ocean => '~',
        TerrainType::Lake => 'O',
        TerrainType::River => '=',
        TerrainType::Beach => '.',
        TerrainType::Plains => ',',
        TerrainType::Basin => '_',
        TerrainType::Hills => 'n',
        TerrainType::Mountains => '^',
    }
}

/// 文本地图（逐行，便于终端查看）。
pub fn map_txt(geo: &Geography) -> String {
    let mut out = String::with_capacity((geo.width as usize + 1) * geo.height as usize + 512);
    let _ = writeln!(
        out,
        "# Codex Vitae 地形图 {}x{}  海平面 {:.6}  生成指纹 {:016x}",
        geo.width, geo.height, geo.sea_level, geo.generation_hash
    );
    let _ = writeln!(
        out,
        "# 图例: ~ 海洋  O 湖泊  = 河流  . 海滩  , 平原  _ 盆地  n 丘陵  ^ 山地"
    );
    for y in 0..geo.height {
        for x in 0..geo.width {
            let i = geo.idx(x, y);
            out.push(terrain_char(geo.terrain[i]));
        }
        out.push('\n');
    }
    out
}

/// JSON 地图：地形网格 + 高程 + 流向 + 湖泊/流域元数据。
pub fn map_json(world: &World) -> String {
    let geo = world.geography();
    let mut out = String::with_capacity(2 * 1024 * 1024);
    let _ = write!(
        out,
        "{{\n  \"schema_version\": {},\n  \"world_id\": \"{}\",\n  \"seed\": {},\n  \"tick\": {},\n",
        world.config().schema_version,
        world.config().world_id,
        world.config().seed,
        world.tick()
    );
    let _ = write!(
        out,
        "  \"width\": {},\n  \"height\": {},\n  \"sea_level\": {:.10},\n  \"generation_hash\": \"{:016x}\",\n",
        geo.width, geo.height, geo.sea_level, geo.generation_hash
    );

    // terrain 以字符行存储，兼顾可读性与体积。
    out.push_str("  \"terrain_rows\": [\n");
    for y in 0..geo.height {
        out.push_str("    \"");
        for x in 0..geo.width {
            out.push(terrain_char(geo.terrain[geo.idx(x, y)]));
        }
        out.push('"');
        if y + 1 < geo.height {
            out.push(',');
        }
        out.push('\n');
    }
    out.push_str("  ],\n");

    out.push_str("  \"elevation\": [\n");
    for y in 0..geo.height {
        out.push_str("    [");
        for x in 0..geo.width {
            let v = geo.elevation[geo.idx(x, y)];
            let _ = write!(out, "{v:.6}");
            if x + 1 < geo.width {
                out.push(',');
            }
        }
        out.push(']');
        if y + 1 < geo.height {
            out.push(',');
        }
        out.push('\n');
    }
    out.push_str("  ],\n");

    out.push_str("  \"flow_direction\": [\n");
    for y in 0..geo.height {
        out.push_str("    \"");
        for x in 0..geo.width {
            let d = geo.flow_dir[geo.idx(x, y)];
            out.push(match d {
                FlowDir::None => '-',
                FlowDir::E => '>',
                FlowDir::SE => '\\',
                FlowDir::S => 'v',
                FlowDir::SW => '/',
                FlowDir::W => '<',
                FlowDir::NW => '\\',
                FlowDir::N => '^',
                FlowDir::NE => '/',
            });
        }
        out.push('"');
        if y + 1 < geo.height {
            out.push(',');
        }
        out.push('\n');
    }
    out.push_str("  ],\n");

    out.push_str("  \"lakes\": [\n");
    for (i, lake) in geo.lakes.iter().enumerate() {
        let _ = write!(
            out,
            "    {{\"lake_id\": {}, \"cells\": {}, \"surface\": {:.6}, \"depth_max\": {:.6}, \"centroid_cell\": {}, \"outlet_cell\": {}, \"in_closed_depression\": {}}}",
            lake.lake_id, lake.cell_count, lake.surface_elevation, lake.depth_max,
            lake.centroid_cell, lake.outlet_cell, lake.in_closed_depression
        );
        if i + 1 < geo.lakes.len() {
            out.push(',');
        }
        out.push('\n');
    }
    out.push_str("  ],\n");

    out.push_str("  \"watersheds\": [\n");
    for (i, ws) in geo.watersheds.iter().enumerate() {
        let _ = write!(
            out,
            "    {{\"watershed_id\": {}, \"cells\": {}, \"outlet_cell\": {}, \"outlet_kind\": \"{}\", \"max_accumulation\": {:.1}}}",
            ws.watershed_id, ws.cell_count, ws.outlet_cell, ws.outlet_kind, ws.max_accumulation
        );
        if i + 1 < geo.watersheds.len() {
            out.push(',');
        }
        out.push('\n');
    }
    out.push_str("  ]\n}\n");
    out
}

/// PPM 彩色高程图（P6 二进制）。无压缩，可用任意看图器打开。
fn write_ppm(geo: &Geography, path: &Path) -> Result<usize, String> {
    let mut header = format!("P6\n{} {}\n255\n", geo.width, geo.height).into_bytes();
    let mut pixels = Vec::with_capacity(geo.height as usize * geo.width as usize * 3);
    for y in 0..geo.height {
        for x in 0..geo.width {
            let i = geo.idx(x, y);
            let (r, g, b) = color_of(geo.terrain[i], geo.elevation[i], geo.sea_level);
            pixels.push(r);
            pixels.push(g);
            pixels.push(b);
        }
    }
    header.extend_from_slice(&pixels);
    std::fs::write(path, &header)
        .map_err(|e| format!("写入 PPM 失败 {}: {e}", path.display()))?;
    Ok(header.len())
}

fn color_of(t: TerrainType, elevation: f64, sea_level: f64) -> (u8, u8, u8) {
    match t {
        TerrainType::Ocean => {
            let depth = ((sea_level - elevation) / sea_level.max(1e-6)).clamp(0.0, 1.0);
            let v = (70.0 - 45.0 * depth) as u8;
            (10, v / 2, (120.0 - 40.0 * depth) as u8)
        }
        TerrainType::Lake => (40, 110, 200),
        TerrainType::River => (60, 150, 235),
        TerrainType::Beach => (222, 208, 160),
        TerrainType::Plains => {
            let k = ((elevation - sea_level) / (1.0 - sea_level).max(1e-6)).clamp(0.0, 1.0);
            ((90.0 + 60.0 * k) as u8, (140.0 + 50.0 * k) as u8, (70.0 + 30.0 * k) as u8)
        }
        TerrainType::Basin => (120, 130, 95),
        TerrainType::Hills => (150, 140, 100),
        TerrainType::Mountains => {
            let k = elevation.clamp(0.0, 1.0);
            let v = (140.0 + 100.0 * k) as u8;
            (v, v, (v as f64 * 0.98) as u8)
        }
    }
}
