//! 昼夜与季节：`tick` 的纯函数（ADR-0026）。
//!
//! 设计口径：
//! - 只依据 `tick` 与参数计算，**不持有状态、不消耗 RNG**，
//!   因此「存档恢复不跳时」天然成立；
//! - 输出的是**乘子/偏移**，静态派生数组（温度/光照/水分）不被原地改写；
//! - `CAL-002`（每年天数）未校准，`SeasonParams::days_per_year` 属原型默认，
//!   UI 与报告必须标注「原型默认，待校准」。
//!
//! 时间约定：`t_of_day = 0` 为午夜，`t_of_day = ticks_per_day / 2` 为正午。

use serde::{Deserialize, Serialize};

use crate::water::WaterParams;
use crate::weather::WeatherParams;

/// 昼夜参数（`diel` 段）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DielParams {
    /// 昼夜温差幅度（归一化温度单位）。
    pub amplitude: f64,
    /// 夜间最低光照乘子。
    pub min_light: f64,
    /// 日照曲线指数（>1 使白天更集中）。
    pub curve_exponent: f64,
}

impl Default for DielParams {
    fn default() -> Self {
        Self {
            amplitude: 0.35,
            min_light: 0.05,
            curve_exponent: 1.5,
        }
    }
}

impl DielParams {
    pub fn validate(&self) -> Result<(), String> {
        if !(self.amplitude.is_finite() && self.amplitude >= 0.0) {
            return Err("diel.amplitude 必须为非负有限值".to_string());
        }
        if !(0.0..=1.0).contains(&self.min_light) {
            return Err("diel.min_light 必须在 0–1".to_string());
        }
        if !(self.curve_exponent.is_finite() && self.curve_exponent > 0.0) {
            return Err("diel.curve_exponent 必须为正有限值".to_string());
        }
        Ok(())
    }
}

/// 季节参数（`season` 段）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SeasonParams {
    /// 每模拟年的模拟日数（CAL-002，原型默认 96，待校准）。
    pub days_per_year: u32,
    /// 年周期光照幅度。
    pub light_amplitude: f64,
    /// 年周期温度幅度。
    pub temperature_amplitude: f64,
    /// 温度相对光照的相位滞后（弧度）。
    pub phase_lag: f64,
}

impl Default for SeasonParams {
    fn default() -> Self {
        Self {
            days_per_year: 96,
            light_amplitude: 0.25,
            temperature_amplitude: 0.3,
            phase_lag: 0.2 * std::f64::consts::PI,
        }
    }
}

impl SeasonParams {
    pub fn validate(&self) -> Result<(), String> {
        if self.days_per_year == 0 {
            return Err("season.days_per_year 必须为正".to_string());
        }
        for (name, v) in [
            ("light_amplitude", self.light_amplitude),
            ("temperature_amplitude", self.temperature_amplitude),
            ("phase_lag", self.phase_lag),
        ] {
            if !v.is_finite() {
                return Err(format!("season.{name} 必须为有限值"));
            }
        }
        if !(0.0..=1.0).contains(&self.light_amplitude) {
            return Err("season.light_amplitude 必须在 0–1".to_string());
        }
        if !(0.0..=1.0).contains(&self.temperature_amplitude) {
            return Err("season.temperature_amplitude 必须在 0–1".to_string());
        }
        Ok(())
    }
}

/// 某一 Tick 的天体采样结果（纯输出，无状态）。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AstronomySample {
    /// 光照乘子（已含昼夜与季节）。
    pub light_multiplier: f64,
    /// 温度偏移（已含昼夜滞后与季节）。
    pub temperature_offset: f64,
    /// 白昼强度 [0,1]，用于天气选型（寒冷季节降水转雪）。
    pub daylight: f64,
    /// 季节相位 [0, 2π)。
    pub season_phase: f64,
}

/// 由 Tick 计算天体采样。`ticks_per_day` 取自 `TimeProfile`（CAL-001）。
pub fn sample(
    tick: u64,
    ticks_per_day: u64,
    diel: &DielParams,
    season: &SeasonParams,
) -> AstronomySample {
    use std::f64::consts::PI;
    let tpd = ticks_per_day.max(1);
    let t_of_day = tick % tpd;
    let fraction = t_of_day as f64 / tpd as f64;

    // 午夜为 0、正午为 0.5：`sin(2πf − π/2)` 在 f=0 取 −1、f=0.5 取 +1。
    let elevation = (2.0 * PI * fraction - PI / 2.0).sin();
    let daylight = elevation.max(0.0);
    let diel_light = diel.min_light + (1.0 - diel.min_light) * daylight.powf(diel.curve_exponent);

    // 温度滞后光照约 3 小时（0.125 个模拟日）。
    let delayed = (2.0 * PI * (fraction - 0.125) - PI / 2.0).sin();
    let diel_temp = diel.amplitude * 0.5 * delayed;

    let days = tick / tpd;
    let day_of_year = days % season.days_per_year as u64;
    let season_phase =
        2.0 * PI * day_of_year as f64 / season.days_per_year as f64;
    let season_light = 1.0 + season.light_amplitude * season_phase.sin();
    let season_temp = season.temperature_amplitude * (season_phase - season.phase_lag).sin();

    AstronomySample {
        light_multiplier: (diel_light * season_light).max(0.0),
        temperature_offset: diel_temp + season_temp,
        daylight,
        season_phase,
    }
}

/// 动态环境参数总成（`diel` / `season` / `weather` / `water` 四段）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DynamicsParams {
    pub diel: DielParams,
    pub season: SeasonParams,
    pub weather: WeatherParams,
    pub water: WaterParams,
}

impl Default for DynamicsParams {
    fn default() -> Self {
        Self {
            diel: DielParams::default(),
            season: SeasonParams::default(),
            weather: WeatherParams::default(),
            water: WaterParams::default(),
        }
    }
}

impl DynamicsParams {
    pub fn validate(&self) -> Result<(), String> {
        self.diel.validate()?;
        self.season.validate()?;
        self.weather.validate()?;
        self.water.validate()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_at(tick: u64) -> AstronomySample {
        sample(
            tick,
            TimeProfileDefaults::TICKS_PER_DAY,
            &DielParams::default(),
            &SeasonParams::default(),
        )
    }

    struct TimeProfileDefaults;
    impl TimeProfileDefaults {
        const TICKS_PER_DAY: u64 = 1440;
    }

    #[test]
    fn midnight_is_dark_and_noon_is_bright() {
        let midnight = sample_at(0);
        let noon = sample_at(720);
        assert!(midnight.light_multiplier < 0.2);
        assert!(noon.light_multiplier > midnight.light_multiplier);
        assert!((midnight.daylight - 0.0).abs() < 1e-12);
        assert!((noon.daylight - 1.0).abs() < 1e-12);
    }

    #[test]
    fn light_is_periodic_and_continuous_across_day_boundary() {
        let last = sample_at(1439);
        let next = sample_at(1440);
        assert!((last.light_multiplier - next.light_multiplier).abs() < 0.01);
    }

    #[test]
    fn season_cycle_repeats_after_one_year() {
        let ticks_per_year = 1440 * 96;
        let a = sample_at(500);
        let b = sample_at(500 + ticks_per_year);
        assert!((a.light_multiplier - b.light_multiplier).abs() < 1e-12);
        assert!((a.temperature_offset - b.temperature_offset).abs() < 1e-12);
    }

    #[test]
    fn temperature_offset_moves_continuously() {
        let mut prev = sample_at(0).temperature_offset;
        for tick in 1..3000 {
            let cur = sample_at(tick).temperature_offset;
            assert!((cur - prev).abs() < 0.05, "tick {tick} 温度偏移跳变过大");
            prev = cur;
        }
    }
}
