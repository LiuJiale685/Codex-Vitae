//! Genome v0 异速联动（机制规格书 §2.2、参数手册 §4）。
//!
//! 公式：
//! - `body_length = base_length × body_scale`
//! - `body_mass = mass_coefficient × body_length ^ mass_exponent`
//! - `maintenance_E = metabolic_coefficient × body_mass ^ metabolic_exponent × environment_factor`
//! - `movement_cost_E = distance × body_mass_factor × movement_cost_factor / movement_efficiency`
//!
//! 系数与指数**全部**来自 [`AllometryCoefficients`]，不在公式内硬编码；
//! 参数手册规定系数「统一维护在参数手册」，因此这里只提供结构与推导，
//! 具体数值集中在 `config/stage1_baseline.json`。
//!
//! `body_mass_factor` 定义为 `body_mass / reference_mass`，其中
//! `reference_mass = mass_coefficient × base_length ^ mass_exponent`，
//! 即「标准体型个体」的干重。这样 `body_scale = 1.0` 的个体移动成本只由
//! `movement_cost_factor` 与 `movement_efficiency` 决定，便于校准。

use serde::{Deserialize, Serialize};

use crate::genome::CoreTraits;

/// 异速联动系数集（参数手册 §2.2 的「系数、指数和适用范围」）。
///
/// 所有数值均为**原型探索值**，必须通过 `config/stage1_baseline.json`
/// 集中管理并标记 `pending_calibration`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AllometryCoefficients {
    /// 标准体长（SBL）。`body_scale = 1.0` 时个体体长即此值。
    pub base_length: f64,
    /// 质量系数。
    pub mass_coefficient: f64,
    /// 质量指数。
    pub mass_exponent: f64,
    /// 代谢系数。
    pub metabolic_coefficient: f64,
    /// 代谢指数。
    pub metabolic_exponent: f64,
    /// 移动成本系数（单位距离、单位质量因子下的能量消耗）。
    pub movement_cost_factor: f64,
}

impl Default for AllometryCoefficients {
    fn default() -> Self {
        Self {
            base_length: 10.0,
            mass_coefficient: 0.02,
            mass_exponent: 2.5,
            metabolic_coefficient: 0.015,
            metabolic_exponent: 0.75,
            movement_cost_factor: 1.0,
        }
    }
}

impl AllometryCoefficients {
    /// 校验系数集，拒绝会导致 NaN/Inf 或质量非正的组合。
    pub fn validate(&self) -> Result<(), String> {
        if self.base_length <= 0.0 {
            return Err("base_length 必须为正".to_string());
        }
        if self.mass_coefficient <= 0.0 {
            return Err("mass_coefficient 必须为正".to_string());
        }
        if self.mass_exponent <= 0.0 {
            return Err("mass_exponent 必须为正".to_string());
        }
        if self.metabolic_coefficient < 0.0 {
            return Err("metabolic_coefficient 不得为负".to_string());
        }
        if self.metabolic_exponent <= 0.0 {
            return Err("metabolic_exponent 必须为正".to_string());
        }
        if self.movement_cost_factor < 0.0 {
            return Err("movement_cost_factor 不得为负".to_string());
        }
        Ok(())
    }

    /// 标准体型个体的干重，作为 `body_mass_factor` 的参考质量。
    pub fn reference_mass(&self) -> f64 {
        self.mass_coefficient * self.base_length.powf(self.mass_exponent)
    }

    /// 由性状推导表现型派生量。
    ///
    /// `environment_factor` 为环境适宜度乘子（1.0 = 完全适宜）。它只影响
    /// 维持代谢，不改变体长/质量等结构性派生量。
    pub fn derive(&self, traits: &CoreTraits, environment_factor: f64) -> PhenotypeDerived {
        let body_length = self.base_length * traits.body_scale;
        let body_mass = self.mass_coefficient * body_length.powf(self.mass_exponent);
        let reference_mass = self.reference_mass();
        let body_mass_factor = if reference_mass > 0.0 {
            body_mass / reference_mass
        } else {
            1.0
        };
        let maintenance_e = self.metabolic_coefficient
            * body_mass.powf(self.metabolic_exponent)
            * traits.maintenance_rate
            * environment_factor;
        PhenotypeDerived {
            body_length,
            body_mass,
            body_mass_factor,
            maintenance_e,
        }
    }
}

/// 由基因组与环境推导出的表现型派生量。
///
/// 这些量不进入基因组，也不逐 Tick 持久化为独立状态：
/// 它们是 `genome × 环境` 的确定性函数，随环境变化可重算。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PhenotypeDerived {
    /// 体长（SBL）。
    pub body_length: f64,
    /// 干物质质量。
    pub body_mass: f64,
    /// 相对标准体型的质量因子（无量纲）。
    pub body_mass_factor: f64,
    /// 单 Tick 维持能量消耗（完全适宜环境的基线值）。
    pub maintenance_e: f64,
}

impl PhenotypeDerived {
    /// 移动能量成本。`distance` 以 SBL 计。
    ///
    /// 公式固定为 `distance × body_mass_factor × movement_cost_factor / movement_efficiency`；
    /// 效率越低，成本越高。`movement_efficiency` 已由 [`crate::genome::GenomeV0::validate`]
    /// 保证为正。
    pub fn movement_cost_e(
        &self,
        distance: f64,
        traits: &CoreTraits,
        coefficients: &AllometryCoefficients,
    ) -> f64 {
        if distance <= 0.0 {
            return 0.0;
        }
        distance * self.body_mass_factor * coefficients.movement_cost_factor
            / traits.movement_efficiency
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::genome::GenomeV0;

    #[test]
    fn default_coefficients_valid() {
        AllometryCoefficients::default().validate().unwrap();
    }

    #[test]
    fn unit_scale_matches_reference() {
        let c = AllometryCoefficients::default();
        let traits = CoreTraits::default();
        let p = c.derive(&traits, 1.0);
        assert!((p.body_length - c.base_length).abs() < 1e-12);
        assert!((p.body_mass - c.reference_mass()).abs() < 1e-12);
        assert!((p.body_mass_factor - 1.0).abs() < 1e-12);
    }

    #[test]
    fn mass_and_maintenance_link_to_body_scale() {
        let c = AllometryCoefficients::default();
        let mut traits = CoreTraits::default();
        let small = c.derive(&traits, 1.0);
        traits.body_scale = 2.0;
        let large = c.derive(&traits, 1.0);
        assert!(large.body_length > small.body_length);
        assert!(large.body_mass > small.body_mass);
        assert!(large.maintenance_e > small.maintenance_e);
        // 体长翻倍 => 质量放大 2^2.5
        let ratio = large.body_mass / small.body_mass;
        assert!((ratio - 2.0_f64.powf(c.mass_exponent)).abs() < 1e-9);
    }

    #[test]
    fn environment_factor_scales_maintenance_only() {
        let c = AllometryCoefficients::default();
        let traits = CoreTraits::default();
        let base = c.derive(&traits, 1.0);
        let harsh = c.derive(&traits, 0.5);
        assert!((harsh.maintenance_e - base.maintenance_e * 0.5).abs() < 1e-12);
        assert!((harsh.body_mass - base.body_mass).abs() < 1e-12);
    }

    #[test]
    fn movement_cost_is_inverse_to_efficiency() {
        let c = AllometryCoefficients::default();
        let mut traits = CoreTraits::default();
        let p = c.derive(&traits, 1.0);
        let efficient = p.movement_cost_e(5.0, &traits, &c);
        traits.movement_efficiency = 0.5;
        let inefficient = p.movement_cost_e(5.0, &traits, &c);
        assert!((inefficient - efficient * 2.0).abs() < 1e-12);
        assert_eq!(p.movement_cost_e(0.0, &traits, &c), 0.0);
    }

    #[test]
    fn invalid_coefficients_rejected() {
        let mut c = AllometryCoefficients::default();
        c.mass_exponent = 0.0;
        assert!(c.validate().is_err());
        let mut c2 = AllometryCoefficients::default();
        c2.base_length = -1.0;
        assert!(c2.validate().is_err());
    }

    #[test]
    fn default_genome_derives_finite_values() {
        let c = AllometryCoefficients::default();
        let g = GenomeV0::default();
        let p = c.derive(&g.core_traits, 1.0);
        assert!(p.body_length.is_finite() && p.body_length > 0.0);
        assert!(p.body_mass.is_finite() && p.body_mass > 0.0);
        assert!(p.maintenance_e.is_finite() && p.maintenance_e >= 0.0);
    }
}
