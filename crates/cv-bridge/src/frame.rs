//! 个体帧的二进制编码（UI 每帧拉取，量最大，因此不走 JSON）。
//!
//! 布局（小端）：
//!
//! ```text
//! magic "CVFR" | version u32 | tick u64
//! population u32 | producers u32 | consumers u32 | decomposers u32
//! births_total u64 | deaths_total u64
//! ticks_per_sec f64 | tick_p50_ms f64 | tick_p95_ms f64
//! count u32
//! count × [ id u64 | x f32 | y f32 | mode u8 | mass f32 | health f32 | age u32 ]
//! ```
//!
//! `x/y` 用 f32 是有意的：坐标范围固定为 0..1280 SBL，f32 在该量级的精度
//! 约 1e-4 SBL，远小于渲染像素；模拟内核仍用 f64，不受影响。

use cv_core::{OrganismId, TrophicMode};
use cv_world::life::Organism;
use cv_world::world::World;

pub const FRAME_MAGIC: &[u8; 4] = b"CVFR";
pub const FRAME_FORMAT_VERSION: u32 = 1;
pub const SPRITE_BYTES: usize = 29;

/// 帧头：UI 顶部状态栏与自我校验用。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameHeader {
    pub tick: u64,
    pub population: u32,
    pub producers: u32,
    pub consumers: u32,
    pub decomposers: u32,
    pub births_total: u64,
    pub deaths_total: u64,
    /// 引擎实测吞吐（由 runtime 采集，不是目标倍率）。
    pub ticks_per_sec: f64,
    pub tick_p50_ms: f64,
    pub tick_p95_ms: f64,
}

impl FrameHeader {
    /// 从世界与运行时指标组装帧头。
    pub fn from_world(world: &World, metrics: &crate::stats::RuntimeMetrics) -> Self {
        let (producers, consumers, decomposers) = world.organisms().counts_by_trophic_mode();
        let population = world.organisms().alive_count() as u32;
        Self {
            tick: world.tick(),
            population,
            producers: producers as u32,
            consumers: consumers as u32,
            decomposers: decomposers as u32,
            births_total: world.archive().birth_count() as u64,
            deaths_total: world.archive().death_count() as u64,
            ticks_per_sec: metrics.actual_ticks_per_sec,
            tick_p50_ms: metrics.tick_p50_ms,
            tick_p95_ms: metrics.tick_p95_ms,
        }
    }
}

/// 单个体精灵。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrganismSprite {
    pub id: OrganismId,
    pub x: f32,
    pub y: f32,
    pub trophic_mode: TrophicMode,
    pub body_mass: f32,
    pub health: f32,
    pub age_ticks: u32,
}

impl OrganismSprite {
    pub fn from_organism(o: &Organism) -> Self {
        Self {
            id: o.id,
            x: o.x as f32,
            y: o.y as f32,
            trophic_mode: o.genome.modules.trophic_mode,
            body_mass: o.body_mass as f32,
            health: o.health as f32,
            age_ticks: o.age_ticks.min(u32::MAX as u64) as u32,
        }
    }
}

fn mode_code(mode: TrophicMode) -> u8 {
    match mode {
        TrophicMode::Producer => 0,
        TrophicMode::Consumer => 1,
        TrophicMode::Decomposer => 2,
    }
}

fn mode_from_code(code: u8) -> Option<TrophicMode> {
    Some(match code {
        0 => TrophicMode::Producer,
        1 => TrophicMode::Consumer,
        2 => TrophicMode::Decomposer,
        _ => return None,
    })
}

/// 编码一帧。
pub fn encode_organisms(header: &FrameHeader, sprites: &[OrganismSprite]) -> Vec<u8> {
    let mut out = Vec::with_capacity(64 + sprites.len() * SPRITE_BYTES);
    out.extend_from_slice(FRAME_MAGIC);
    out.extend_from_slice(&FRAME_FORMAT_VERSION.to_le_bytes());
    out.extend_from_slice(&header.tick.to_le_bytes());
    out.extend_from_slice(&header.population.to_le_bytes());
    out.extend_from_slice(&header.producers.to_le_bytes());
    out.extend_from_slice(&header.consumers.to_le_bytes());
    out.extend_from_slice(&header.decomposers.to_le_bytes());
    out.extend_from_slice(&header.births_total.to_le_bytes());
    out.extend_from_slice(&header.deaths_total.to_le_bytes());
    out.extend_from_slice(&header.ticks_per_sec.to_le_bytes());
    out.extend_from_slice(&header.tick_p50_ms.to_le_bytes());
    out.extend_from_slice(&header.tick_p95_ms.to_le_bytes());
    out.extend_from_slice(&(sprites.len() as u32).to_le_bytes());
    for s in sprites {
        out.extend_from_slice(&s.id.raw().to_le_bytes());
        out.extend_from_slice(&s.x.to_le_bytes());
        out.extend_from_slice(&s.y.to_le_bytes());
        out.push(mode_code(s.trophic_mode));
        out.extend_from_slice(&s.body_mass.to_le_bytes());
        out.extend_from_slice(&s.health.to_le_bytes());
        out.extend_from_slice(&s.age_ticks.to_le_bytes());
    }
    out
}

/// 解码（前端解码器与 Rust 测试共用同一口径；此处实现避免两端漂移）。
pub fn decode_organisms(bytes: &[u8]) -> Result<(FrameHeader, Vec<OrganismSprite>), String> {
    if bytes.len() < 4 || &bytes[0..4] != FRAME_MAGIC {
        return Err("帧 magic 不匹配".to_string());
    }
    let mut r = Reader::new(&bytes[4..]);
    let version = r.u32()?;
    if version != FRAME_FORMAT_VERSION {
        return Err(format!("帧版本 {version} 不受支持"));
    }
    let tick = r.u64()?;
    let population = r.u32()?;
    let producers = r.u32()?;
    let consumers = r.u32()?;
    let decomposers = r.u32()?;
    let births_total = r.u64()?;
    let deaths_total = r.u64()?;
    let ticks_per_sec = r.f64()?;
    let tick_p50_ms = r.f64()?;
    let tick_p95_ms = r.f64()?;
    let count = r.u32()? as usize;
    if r.remaining() != count * SPRITE_BYTES {
        return Err(format!(
            "帧长度不符：声明 {count} 个个体，剩余 {} 字节",
            r.remaining()
        ));
    }
    let mut sprites = Vec::with_capacity(count);
    for _ in 0..count {
        let id = OrganismId::from_raw(r.u64()?);
        let x = r.f32()?;
        let y = r.f32()?;
        let mode = mode_from_code(r.u8()?)
            .ok_or_else(|| "非法功能群编码".to_string())?;
        let body_mass = r.f32()?;
        let health = r.f32()?;
        let age_ticks = r.u32()?;
        sprites.push(OrganismSprite {
            id,
            x,
            y,
            trophic_mode: mode,
            body_mass,
            health,
            age_ticks,
        });
    }
    Ok((
        FrameHeader {
            tick,
            population,
            producers,
            consumers,
            decomposers,
            births_total,
            deaths_total,
            ticks_per_sec,
            tick_p50_ms,
            tick_p95_ms,
        },
        sprites,
    ))
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        if self.remaining() < n {
            return Err(format!("帧数据不足：需要 {n} 字节，剩余 {}", self.remaining()));
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, String> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn u64(&mut self) -> Result<u64, String> {
        let b = self.take(8)?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_bits(self.u32()?))
    }

    fn f64(&mut self) -> Result<f64, String> {
        Ok(f64::from_bits(self.u64()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stats::RuntimeMetrics;

    fn world() -> World {
        World::build(
            cv_world::world::WorldBuildOptions::new(cv_core::WorldConfig::new(12345))
                .with_initial_population(32),
        )
        .expect("测试世界必须可构建")
    }

    #[test]
    fn frame_roundtrip_is_exact() {
        let world = world();
        let header = FrameHeader::from_world(&world, &RuntimeMetrics::default());
        let sprites: Vec<OrganismSprite> = world
            .organisms()
            .iter()
            .map(OrganismSprite::from_organism)
            .collect();
        let bytes = encode_organisms(&header, &sprites);
        let (h2, s2) = decode_organisms(&bytes).unwrap();
        assert_eq!(h2, header);
        assert_eq!(s2, sprites);
        // 帧头固定 76 字节：magic4 + ver4 + tick8 + 四个计数16 + 出生/死亡16
        // + 三个 f64 指标24 + count4。
        assert_eq!(bytes.len(), 76 + sprites.len() * SPRITE_BYTES);
    }

    #[test]
    fn frame_is_deterministic_across_calls() {
        let world = world();
        let header = FrameHeader::from_world(&world, &RuntimeMetrics::default());
        let sprites: Vec<OrganismSprite> = world
            .organisms()
            .iter()
            .map(OrganismSprite::from_organism)
            .collect();
        let a = encode_organisms(&header, &sprites);
        let b = encode_organisms(&header, &sprites);
        assert_eq!(a, b);
    }

    #[test]
    fn truncated_frame_is_rejected() {
        let world = world();
        let header = FrameHeader::from_world(&world, &RuntimeMetrics::default());
        let sprites = vec![OrganismSprite {
            id: OrganismId::from_raw(7),
            x: 1.0,
            y: 2.0,
            trophic_mode: TrophicMode::Producer,
            body_mass: 3.0,
            health: 1.0,
            age_ticks: 5,
        }];
        let bytes = encode_organisms(&header, &sprites);
        assert!(decode_organisms(&bytes[..bytes.len() - 1]).is_err());
    }
}
