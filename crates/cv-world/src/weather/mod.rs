//! 区域天气：16×16 派生分区上的简化时空过程（ADR-0027）。
//!
//! 口径：
//! - 区域不是新实体，不参与身份/族谱；每 `region_cells×region_cells` 格一个区域；
//! - 抽样只使用 `Environment` 子流，禁止墙钟与系统 RNG；
//! - 逐格值由「区域中心双线性插值 + 时间插值」得到，保证空间与时间连续；
//! - 效果只作用于读取路径（光照乘子、温度偏移、湿度目标、降水、蒸发、移动成本），
//!   静态派生数组不被改写。
//!
//! 原型默认参数未校准，报告必须标注。

use serde::{Deserialize, Serialize};

use cv_core::RngStream;

/// 天气类型（8 种，PRD §4.2-5）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WeatherKind {
    Clear,
    Cloudy,
    Rain,
    Snow,
    Wind,
    Fog,
    Thunderstorm,
    Drought,
}

impl WeatherKind {
    pub fn as_str(self) -> &'static str {
        match self {
            WeatherKind::Clear => "clear",
            WeatherKind::Cloudy => "cloudy",
            WeatherKind::Rain => "rain",
            WeatherKind::Snow => "snow",
            WeatherKind::Wind => "wind",
            WeatherKind::Fog => "fog",
            WeatherKind::Thunderstorm => "thunderstorm",
            WeatherKind::Drought => "drought",
        }
    }

    pub fn code(self) -> u8 {
        match self {
            WeatherKind::Clear => 0,
            WeatherKind::Cloudy => 1,
            WeatherKind::Rain => 2,
            WeatherKind::Snow => 3,
            WeatherKind::Wind => 4,
            WeatherKind::Fog => 5,
            WeatherKind::Thunderstorm => 6,
            WeatherKind::Drought => 7,
        }
    }

    pub fn from_code(code: u8) -> Option<Self> {
        Some(match code {
            0 => WeatherKind::Clear,
            1 => WeatherKind::Cloudy,
            2 => WeatherKind::Rain,
            3 => WeatherKind::Snow,
            4 => WeatherKind::Wind,
            5 => WeatherKind::Fog,
            6 => WeatherKind::Thunderstorm,
            7 => WeatherKind::Drought,
            _ => return None,
        })
    }

    /// 给定强度 [0,1] 的效果向量。数值均为原型默认。
    pub fn effect(self, intensity: f64) -> WeatherEffect {
        let i = intensity.clamp(0.0, 1.0);
        match self {
            WeatherKind::Clear => WeatherEffect {
                light_multiplier: 1.0,
                temperature_offset: 0.05 * i,
                humidity_bias: 0.0,
                precipitation: 0.0,
                evaporation_multiplier: 1.0 + 0.2 * i,
                movement_cost_multiplier: 1.0,
            },
            WeatherKind::Cloudy => WeatherEffect {
                light_multiplier: 0.80 - 0.15 * i,
                temperature_offset: -0.05 * i,
                humidity_bias: 0.10 * i,
                precipitation: 0.0,
                evaporation_multiplier: 0.85,
                movement_cost_multiplier: 1.0,
            },
            WeatherKind::Rain => WeatherEffect {
                light_multiplier: 0.60 - 0.20 * i,
                temperature_offset: -0.12 * i,
                humidity_bias: 0.35 * i,
                precipitation: 0.05 * i,
                evaporation_multiplier: 0.5,
                movement_cost_multiplier: 1.1,
            },
            WeatherKind::Snow => WeatherEffect {
                light_multiplier: 0.65 - 0.10 * i,
                temperature_offset: -0.25 * i,
                humidity_bias: 0.20 * i,
                precipitation: 0.03 * i,
                evaporation_multiplier: 0.3,
                movement_cost_multiplier: 1.3,
            },
            WeatherKind::Wind => WeatherEffect {
                light_multiplier: 0.95,
                temperature_offset: -0.02 * i,
                humidity_bias: -0.05 * i,
                precipitation: 0.0,
                evaporation_multiplier: 1.5,
                movement_cost_multiplier: 1.4,
            },
            WeatherKind::Fog => WeatherEffect {
                light_multiplier: 0.55 - 0.10 * i,
                temperature_offset: -0.03 * i,
                humidity_bias: 0.45 * i,
                precipitation: 0.0,
                evaporation_multiplier: 0.2,
                movement_cost_multiplier: 1.2,
            },
            WeatherKind::Thunderstorm => WeatherEffect {
                light_multiplier: 0.45 - 0.10 * i,
                temperature_offset: -0.10 * i,
                humidity_bias: 0.40 * i,
                precipitation: 0.12 * i,
                evaporation_multiplier: 0.4,
                movement_cost_multiplier: 1.6,
            },
            WeatherKind::Drought => WeatherEffect {
                light_multiplier: 1.05,
                temperature_offset: 0.15 * i,
                humidity_bias: -0.30 * i,
                precipitation: 0.0,
                evaporation_multiplier: 1.8,
                movement_cost_multiplier: 1.0,
            },
        }
    }
}

/// 天气对环境的可解释效果（全部为乘子/偏移，不做隐式换算）。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct WeatherEffect {
    pub light_multiplier: f64,
    pub temperature_offset: f64,
    pub humidity_bias: f64,
    /// 降水通量（水量单位/格/Tick）。
    pub precipitation: f64,
    pub evaporation_multiplier: f64,
    pub movement_cost_multiplier: f64,
}

impl WeatherEffect {
    pub fn lerp(a: &WeatherEffect, b: &WeatherEffect, t: f64) -> WeatherEffect {
        let t = t.clamp(0.0, 1.0);
        let mix = |x: f64, y: f64| x + (y - x) * t;
        WeatherEffect {
            light_multiplier: mix(a.light_multiplier, b.light_multiplier),
            temperature_offset: mix(a.temperature_offset, b.temperature_offset),
            humidity_bias: mix(a.humidity_bias, b.humidity_bias),
            precipitation: mix(a.precipitation, b.precipitation),
            evaporation_multiplier: mix(a.evaporation_multiplier, b.evaporation_multiplier),
            movement_cost_multiplier: mix(a.movement_cost_multiplier, b.movement_cost_multiplier),
        }
    }
}

/// 天气参数（`weather` 段）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WeatherParams {
    /// 目标天气抽样间隔（Tick）。
    pub update_interval_ticks: u64,
    /// 每个区域覆盖的格数（边长）。
    pub region_cells: u32,
    /// 天气过渡时长（Tick）。
    pub transition_ticks: u64,
    /// 相邻区域平流概率（0–1），用于避免逐格独立随机。
    pub advection_probability: f64,
    /// 寒冷阈值：季节温度偏移低于此值时降水转雪。
    pub snow_temperature_threshold: f64,
    /// 高温阈值：季节温度偏移高于此值时更易出现干旱。
    pub drought_temperature_threshold: f64,
}

impl Default for WeatherParams {
    fn default() -> Self {
        Self {
            update_interval_ticks: 60,
            region_cells: 8,
            transition_ticks: 60,
            advection_probability: 0.45,
            snow_temperature_threshold: -0.05,
            drought_temperature_threshold: 0.10,
        }
    }
}

impl WeatherParams {
    pub fn validate(&self) -> Result<(), String> {
        if self.update_interval_ticks == 0 {
            return Err("weather.update_interval_ticks 必须为正".to_string());
        }
        if self.region_cells == 0 {
            return Err("weather.region_cells 必须为正".to_string());
        }
        if self.transition_ticks == 0 {
            return Err("weather.transition_ticks 必须为正".to_string());
        }
        if !(0.0..=1.0).contains(&self.advection_probability) {
            return Err("weather.advection_probability 必须在 0–1".to_string());
        }
        if !self.snow_temperature_threshold.is_finite()
            || !self.drought_temperature_threshold.is_finite()
        {
            return Err("weather 温度阈值必须为有限值".to_string());
        }
        Ok(())
    }
}

/// 单个区域的天气状态。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RegionWeather {
    pub current: WeatherKind,
    pub target: WeatherKind,
    pub current_intensity: f64,
    pub target_intensity: f64,
    pub transition_start_tick: u64,
}

impl Default for RegionWeather {
    fn default() -> Self {
        Self {
            current: WeatherKind::Clear,
            target: WeatherKind::Clear,
            current_intensity: 0.0,
            target_intensity: 0.0,
            transition_start_tick: 0,
        }
    }
}

impl RegionWeather {
    /// 时间插值后的效果。
    pub fn effect_at(&self, tick: u64, transition_ticks: u64) -> WeatherEffect {
        let elapsed = tick.saturating_sub(self.transition_start_tick) as f64;
        let t = (elapsed / transition_ticks.max(1) as f64).clamp(0.0, 1.0);
        let a = self.current.effect(self.current_intensity);
        let b = self.target.effect(self.target_intensity);
        WeatherEffect::lerp(&a, &b, t)
    }

    /// 过渡完成后把 `target` 固定为 `current`。
    pub fn commit_if_done(&mut self, tick: u64, transition_ticks: u64) {
        if tick.saturating_sub(self.transition_start_tick) >= transition_ticks {
            self.current = self.target;
            self.current_intensity = self.target_intensity;
            self.transition_start_tick = tick;
        }
    }
}

/// 天气场：区域状态 + 尺寸信息（进快照）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WeatherField {
    width: u32,
    height: u32,
    region_cells: u32,
    region_side: u32,
    regions: Vec<RegionWeather>,
    last_update_tick: u64,
}

impl Default for WeatherField {
    fn default() -> Self {
        Self {
            width: 0,
            height: 0,
            region_cells: 0,
            region_side: 0,
            regions: Vec::new(),
            last_update_tick: 0,
        }
    }
}

impl WeatherField {
    /// 新天气场：全部区域初始为晴朗（过渡完成状态）。
    pub fn new(width: u32, height: u32, params: &WeatherParams) -> Self {
        let region_cells = params.region_cells.max(1);
        let side = region_side(width, height, region_cells);
        Self {
            width,
            height,
            region_cells,
            region_side: side,
            regions: vec![RegionWeather::default(); (side * side) as usize],
            last_update_tick: 0,
        }
    }

    /// 恢复后修复尺寸/区域数（旧快照无天气状态时调用）。
    pub fn repair(&mut self, width: u32, height: u32, params: &WeatherParams) {
        let region_cells = params.region_cells.max(1);
        let side = region_side(width, height, region_cells);
        let expected = (side * side) as usize;
        let mismatch = self.width != width
            || self.height != height
            || self.region_cells != region_cells
            || self.region_side != side
            || self.regions.len() != expected;
        if mismatch {
            *self = Self::new(width, height, params);
        }
    }

    pub fn region_side(&self) -> u32 {
        self.region_side
    }

    /// 某格所属区域的天气状态（供桥接层展示）。
    pub fn region_weather_at(&self, x: u32, y: u32) -> RegionWeather {
        if self.regions.is_empty() {
            return RegionWeather::default();
        }
        self.regions[self.region_of_cell(x, y)]
    }

    /// 某格的天气类型与强度（按过渡进度取当前主态，仅供展示）。
    pub fn kind_intensity_at(&self, x: u32, y: u32) -> (WeatherKind, f64) {
        let r = self.region_weather_at(x, y);
        if r.target != r.current {
            (r.target, r.target_intensity)
        } else {
            (r.current, r.current_intensity)
        }
    }

    pub fn regions(&self) -> &[RegionWeather] {
        &self.regions
    }

    pub fn region_of_cell(&self, x: u32, y: u32) -> usize {
        let rx = (x / self.region_cells).min(self.region_side.saturating_sub(1));
        let ry = (y / self.region_cells).min(self.region_side.saturating_sub(1));
        (ry * self.region_side + rx) as usize
    }

    /// 推进天气：按固定间隔抽取新目标，并做一次邻近平流。
    ///
    /// `season_temperature_offset` 来自昼夜季节采样，只用于雨/雪与干旱倾向，
    /// 不参与任何「因果」叙事。
    pub fn advance(
        &mut self,
        tick: u64,
        params: &WeatherParams,
        rng: &mut RngStream,
        season_temperature_offset: f64,
    ) {
        if self.regions.is_empty() {
            return;
        }
        // 先提交已完成的过渡，再判断是否抽取新目标。
        for region in &mut self.regions {
            region.commit_if_done(tick, params.transition_ticks);
        }
        if tick.saturating_sub(self.last_update_tick) < params.update_interval_ticks {
            return;
        }
        let cold = season_temperature_offset < params.snow_temperature_threshold;
        let hot = season_temperature_offset > params.drought_temperature_threshold;
        for i in 0..self.regions.len() {
            let mut kind = pick_weather(rng, cold, hot);
            // 邻近平流：与前一个区域目标相同，保证空间上成片而非逐格跳变。
            if i > 0 && rng.next_f64() < params.advection_probability {
                kind = self.regions[i - 1].target;
            }
            let intensity = rng.range_f64(0.3, 1.0);
            let region = &mut self.regions[i];
            region.target = kind;
            region.target_intensity = intensity;
            region.transition_start_tick = tick;
        }
        self.last_update_tick = tick;
    }

    /// 某格的时间插值效果（未做空间插值）。
    pub fn region_effect_at(&self, x: u32, y: u32, tick: u64, params: &WeatherParams) -> WeatherEffect {
        if self.regions.is_empty() {
            return WeatherEffect {
                light_multiplier: 1.0,
                evaporation_multiplier: 1.0,
                movement_cost_multiplier: 1.0,
                ..WeatherEffect::default()
            };
        }
        let idx = self.region_of_cell(x, y);
        self.regions[idx].effect_at(tick, params.transition_ticks)
    }

    /// 某格的天气效果：区域中心双线性插值，保证相邻格连续。
    pub fn effect_at(&self, x: u32, y: u32, tick: u64, params: &WeatherParams) -> WeatherEffect {
        if self.regions.is_empty() || self.region_side <= 1 {
            return self.region_effect_at(x, y, tick, params);
        }
        let side = self.region_side as f64;
        let rc = self.region_cells as f64;
        let gx = ((x as f64 + 0.5) / rc - 0.5).clamp(0.0, side - 1.0);
        let gy = ((y as f64 + 0.5) / rc - 0.5).clamp(0.0, side - 1.0);
        let x0 = gx.floor() as u32;
        let y0 = gy.floor() as u32;
        let x1 = (x0 + 1).min(self.region_side - 1);
        let y1 = (y0 + 1).min(self.region_side - 1);
        let fx = gx - x0 as f64;
        let fy = gy - y0 as f64;

        let sample = |rx: u32, ry: u32| -> WeatherEffect {
            let idx = (ry * self.region_side + rx) as usize;
            self.regions[idx].effect_at(tick, params.transition_ticks)
        };
        let e00 = sample(x0, y0);
        let e10 = sample(x1, y0);
        let e01 = sample(x0, y1);
        let e11 = sample(x1, y1);
        let top = WeatherEffect::lerp(&e00, &e10, fx);
        let bottom = WeatherEffect::lerp(&e01, &e11, fx);
        WeatherEffect::lerp(&top, &bottom, fy)
    }

    pub fn state_hash(&self) -> u64 {
        let mut h = cv_core::hash::StableHasher::new().domain("cv.weather.v1");
        h.write_u32(self.width);
        h.write_u32(self.height);
        h.write_u32(self.region_cells);
        h.write_u32(self.region_side);
        h.write_u64(self.last_update_tick);
        for r in &self.regions {
            h.write_byte(r.current.code());
            h.write_byte(r.target.code());
            h.write_f64(r.current_intensity);
            h.write_f64(r.target_intensity);
            h.write_u64(r.transition_start_tick);
        }
        h.finish()
    }
}

fn region_side(width: u32, height: u32, region_cells: u32) -> u32 {
    let max_dim = width.max(height).max(1);
    (max_dim + region_cells - 1) / region_cells
}

/// 按固定权重抽取天气；寒冷时雨转雪，高温时提高干旱权重。
fn pick_weather(rng: &mut RngStream, cold: bool, hot: bool) -> WeatherKind {
    let u = rng.next_f64();
    // 累积权重表（顺序固定，保证同 RNG 状态同结果）。
    let drought_weight = if hot { 0.10 } else { 0.02 };
    let rain_weight = if cold { 0.0 } else { 0.16 };
    let snow_weight = if cold { 0.16 } else { 0.0 };
    let weights = [
        (WeatherKind::Clear, 0.34 - drought_weight),
        (WeatherKind::Cloudy, 0.26),
        (WeatherKind::Rain, rain_weight),
        (WeatherKind::Snow, snow_weight),
        (WeatherKind::Wind, 0.12),
        (WeatherKind::Fog, 0.06),
        (WeatherKind::Thunderstorm, 0.04),
        (WeatherKind::Drought, drought_weight),
    ];
    let mut acc = 0.0;
    for (kind, w) in weights {
        acc += w;
        if u < acc {
            return kind;
        }
    }
    WeatherKind::Clear
}

#[cfg(test)]
mod tests {
    use super::*;
    use cv_core::{RngStream, RngStreamId};

    fn field() -> WeatherField {
        WeatherField::new(128, 128, &WeatherParams::default())
    }

    #[test]
    fn initial_weather_is_clear_everywhere() {
        let f = field();
        assert_eq!(f.region_side(), 16);
        assert!(f.regions().iter().all(|r| r.current == WeatherKind::Clear));
    }

    #[test]
    fn advance_is_deterministic_for_same_rng_state() {
        let params = WeatherParams::default();
        let mut a = field();
        let mut b = field();
        let mut ra = RngStream::derive(7, RngStreamId::Environment, 0);
        let mut rb = RngStream::derive(7, RngStreamId::Environment, 0);
        a.advance(60, &params, &mut ra, 0.1);
        b.advance(60, &params, &mut rb, 0.1);
        assert_eq!(a, b);
    }

    #[test]
    fn effect_is_spatially_continuous() {
        let params = WeatherParams::default();
        let mut f = field();
        let mut rng = RngStream::derive(11, RngStreamId::Environment, 0);
        f.advance(60, &params, &mut rng, 0.2);
        for y in 0..128 {
            for x in 0..127 {
                let a = f.effect_at(x, y, 70, &params);
                let b = f.effect_at(x + 1, y, 70, &params);
                assert!((a.light_multiplier - b.light_multiplier).abs() < 0.2);
                assert!((a.temperature_offset - b.temperature_offset).abs() < 0.15);
            }
        }
    }

    #[test]
    fn effect_changes_continuously_in_time() {
        let params = WeatherParams::default();
        let mut f = field();
        let mut rng = RngStream::derive(13, RngStreamId::Environment, 0);
        f.advance(60, &params, &mut rng, 0.2);
        let mut prev = f.effect_at(10, 10, 60, &params);
        for tick in 61..200 {
            let cur = f.effect_at(10, 10, tick, &params);
            assert!((cur.temperature_offset - prev.temperature_offset).abs() < 0.1);
            assert!((cur.light_multiplier - prev.light_multiplier).abs() < 0.1);
            prev = cur;
        }
    }
}
