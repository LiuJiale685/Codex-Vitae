//! 生活史参数（机制规格书 §2.1 生活史参数、参数手册 §4.2）。
//!
//! 参数手册把成熟年龄、预期寿命、繁殖间隔、单次后代数列为**原型默认值**
//! （LIFE-001…004），单位是「模拟日」。本模块把它们换算成 Tick 是唯一入口，
//! 避免各模块各自写 `× 1440` 这类魔数。
//!
//! Stage 1 只按原型参数控制代际节奏；是否把这些参数变成遗传性状属于后续阶段问题。

use serde::{Deserialize, Serialize};

use crate::config::TimeProfile;

/// 生活史参数（原型级）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LifeHistoryParams {
    /// LIFE-001 成熟年龄（模拟日）。
    pub maturity_age_days: f64,
    /// LIFE-002 预期寿命（模拟日）。
    pub lifespan_days: f64,
    /// LIFE-003 繁殖间隔（模拟日）。
    pub reproduction_interval_days: f64,
    /// LIFE-004 单次繁殖后代数上限（个体）。
    pub offspring_count: u32,
}

impl Default for LifeHistoryParams {
    fn default() -> Self {
        Self {
            maturity_age_days: 2.0,
            lifespan_days: 12.0,
            reproduction_interval_days: 1.0,
            offspring_count: 2,
        }
    }
}

impl LifeHistoryParams {
    pub fn validate(&self) -> Result<(), String> {
        if !(self.maturity_age_days.is_finite() && self.maturity_age_days > 0.0) {
            return Err("maturity_age_days 必须为正".to_string());
        }
        if !(self.lifespan_days.is_finite() && self.lifespan_days > 0.0) {
            return Err("lifespan_days 必须为正".to_string());
        }
        if self.maturity_age_days > self.lifespan_days {
            return Err("maturity_age_days 不得大于 lifespan_days".to_string());
        }
        if !(self.reproduction_interval_days.is_finite() && self.reproduction_interval_days > 0.0) {
            return Err("reproduction_interval_days 必须为正".to_string());
        }
        if self.offspring_count == 0 {
            return Err("offspring_count 必须至少为 1".to_string());
        }
        Ok(())
    }

    /// 把模拟日换算为 Tick。向上取整保证「成熟不得早于名义年龄」。
    pub fn days_to_ticks(days: f64, time: &TimeProfile) -> u64 {
        let ticks = days * time.ticks_per_sim_day as f64;
        if ticks <= 0.0 || !ticks.is_finite() {
            return 0;
        }
        // 极小正数不应被截断为 0 个 Tick；取整后至少 1。
        let rounded = ticks.ceil();
        if rounded < 1.0 {
            1
        } else {
            rounded as u64
        }
    }

    /// 成熟年龄对应的 Tick 数。
    pub fn maturity_ticks(&self, time: &TimeProfile) -> u64 {
        Self::days_to_ticks(self.maturity_age_days, time)
    }

    /// 预期寿命对应的 Tick 数。
    pub fn lifespan_ticks(&self, time: &TimeProfile) -> u64 {
        Self::days_to_ticks(self.lifespan_days, time)
    }

    /// 繁殖间隔对应的 Tick 数。
    pub fn reproduction_interval_ticks(&self, time: &TimeProfile) -> u64 {
        Self::days_to_ticks(self.reproduction_interval_days, time)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_params_valid() {
        LifeHistoryParams::default().validate().unwrap();
    }

    #[test]
    fn day_to_tick_conversion_uses_time_profile() {
        let time = TimeProfile::default();
        let p = LifeHistoryParams::default();
        assert_eq!(p.maturity_ticks(&time), 2 * time.ticks_per_sim_day);
        assert_eq!(p.lifespan_ticks(&time), 12 * time.ticks_per_sim_day);
        assert_eq!(
            p.reproduction_interval_ticks(&time),
            time.ticks_per_sim_day
        );
    }

    #[test]
    fn sub_tick_age_rounds_up_to_one() {
        let time = TimeProfile::default();
        assert_eq!(LifeHistoryParams::days_to_ticks(0.0001, &time), 1);
    }

    #[test]
    fn maturity_after_lifespan_rejected() {
        let mut p = LifeHistoryParams::default();
        p.maturity_age_days = 20.0;
        assert!(p.validate().is_err());
    }

    #[test]
    fn zero_offspring_rejected() {
        let mut p = LifeHistoryParams::default();
        p.offspring_count = 0;
        assert!(p.validate().is_err());
    }

    #[test]
    fn non_finite_values_rejected() {
        let mut p = LifeHistoryParams::default();
        p.lifespan_days = f64::INFINITY;
        assert!(p.validate().is_err());
    }
}
