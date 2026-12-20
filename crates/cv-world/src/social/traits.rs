//! 版本化社会性状（Stage 5A，P2 §8.4.7）。
//!
//! 边界（ADR-0033）：
//! - 社会性状**不追加**到冻结的 Genome v0，而是独立的版本化 `SocialTraitProfile`；
//! - 遗传底层与当代表达分离：存档只保存 `base`，`expressed` 在评估/查询时按
//!   年龄与健康折算，不落库；
//! - 迁移/跟随倾向属于 Stage 5B，本阶段只保留 schema 字段并标记 `unsupported`，
//!   不参与任何逻辑；
//! - 所有数值为**原型默认、待校准**，不得宣称现实遗传率。

use serde::{Deserialize, Serialize};

use cv_core::hash::StableHasher;
use cv_core::OrganismId;

/// 社会性状 schema 版本（独立演进，不随快照容器版本变化）。
pub const SOCIAL_TRAIT_SCHEMA_VERSION: u16 = 1;

/// 单个维度的原型取值范围（不是现实分布参数）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TraitRange {
    pub min: f64,
    pub max: f64,
}

impl TraitRange {
    pub const fn new(min: f64, max: f64) -> Self {
        Self { min, max }
    }

    pub fn validate(&self, name: &str) -> Result<(), String> {
        if !(self.min.is_finite() && self.max.is_finite()) {
            return Err(format!("social.traits.{name} 的上下限必须为有限值"));
        }
        if !(0.0..=1.0).contains(&self.min) || !(0.0..=1.0).contains(&self.max) {
            return Err(format!("social.traits.{name} 的上下限必须在 [0,1]"));
        }
        if self.min > self.max {
            return Err(format!("social.traits.{name}.min 不得大于 max"));
        }
        Ok(())
    }

    pub fn map(&self, u: f64) -> f64 {
        (self.min + (self.max - self.min) * u.clamp(0.0, 1.0)).clamp(0.0, 1.0)
    }
}

/// 九个启用维度的原型区间（迁移/跟随不在其中，见 `UNSUPPORTED_TRAITS`）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TraitRanges {
    pub pair_bond_tendency: TraitRange,
    pub bond_maintenance_tendency: TraitRange,
    pub mate_exclusivity: TraitRange,
    pub mate_selectivity: TraitRange,
    pub co_residence_tendency: TraitRange,
    pub parental_investment: TraitRange,
    pub group_affinity: TraitRange,
    pub dispersal_tendency: TraitRange,
    pub kin_preference: TraitRange,
}

impl Default for TraitRanges {
    fn default() -> Self {
        // 原型默认区间：待校准，不是现实分布。
        Self {
            pair_bond_tendency: TraitRange::new(0.2, 0.8),
            bond_maintenance_tendency: TraitRange::new(0.2, 0.8),
            mate_exclusivity: TraitRange::new(0.1, 0.9),
            mate_selectivity: TraitRange::new(0.2, 0.8),
            co_residence_tendency: TraitRange::new(0.2, 0.8),
            parental_investment: TraitRange::new(0.2, 0.9),
            group_affinity: TraitRange::new(0.1, 0.9),
            dispersal_tendency: TraitRange::new(0.1, 0.7),
            kin_preference: TraitRange::new(0.2, 0.8),
        }
    }
}

impl TraitRanges {
    pub fn validate(&self) -> Result<(), String> {
        self.pair_bond_tendency.validate("pair_bond_tendency")?;
        self.bond_maintenance_tendency
            .validate("bond_maintenance_tendency")?;
        self.mate_exclusivity.validate("mate_exclusivity")?;
        self.mate_selectivity.validate("mate_selectivity")?;
        self.co_residence_tendency
            .validate("co_residence_tendency")?;
        self.parental_investment.validate("parental_investment")?;
        self.group_affinity.validate("group_affinity")?;
        self.dispersal_tendency.validate("dispersal_tendency")?;
        self.kin_preference.validate("kin_preference")?;
        Ok(())
    }
}

/// 本阶段不支持的性状（只保留 schema 字段）。
pub const UNSUPPORTED_TRAITS: [&str; 2] = ["migration_tendency", "following_tendency"];

/// 版本化社会性状档（每个个体一份，随 `Organism` 进入快照与哈希）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SocialTraitProfile {
    pub schema_version: u16,
    pub pair_bond_tendency: f64,
    pub bond_maintenance_tendency: f64,
    /// 社会排他倾向；遗传排他本阶段**未建模**。
    pub mate_exclusivity: f64,
    pub mate_selectivity: f64,
    pub co_residence_tendency: f64,
    pub parental_investment: f64,
    pub group_affinity: f64,
    pub dispersal_tendency: f64,
    pub kin_preference: f64,
    /// 预留：Stage 5B 迁徙倾向（当前 unsupported，逻辑不读取）。
    pub migration_tendency: f64,
    /// 预留：Stage 5B 跟随倾向（当前 unsupported，逻辑不读取）。
    pub following_tendency: f64,
}

impl Default for SocialTraitProfile {
    fn default() -> Self {
        // 旧快照缺失该字段时的占位值：全 0 + 当前 schema。
        // 旧档恢复时社会默认关闭（`social.enabled=false`），因此不参与任何判定。
        Self {
            schema_version: SOCIAL_TRAIT_SCHEMA_VERSION,
            pair_bond_tendency: 0.0,
            bond_maintenance_tendency: 0.0,
            mate_exclusivity: 0.0,
            mate_selectivity: 0.0,
            co_residence_tendency: 0.0,
            parental_investment: 0.0,
            group_affinity: 0.0,
            dispersal_tendency: 0.0,
            kin_preference: 0.0,
            migration_tendency: 0.0,
            following_tendency: 0.0,
        }
    }
}

/// 表达层（不落库）：`base` 经年龄与健康折算后的当前表达值。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExpressedTraits {
    pub pair_bond_tendency: f64,
    pub bond_maintenance_tendency: f64,
    pub mate_exclusivity: f64,
    pub mate_selectivity: f64,
    pub co_residence_tendency: f64,
    pub parental_investment: f64,
    pub group_affinity: f64,
    pub dispersal_tendency: f64,
    pub kin_preference: f64,
    /// 表达系数（`age_factor × condition_factor`），用于解释折算幅度。
    pub factor: f64,
}

impl SocialTraitProfile {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != SOCIAL_TRAIT_SCHEMA_VERSION {
            return Err(format!(
                "社会性状 schema 版本 {} 不受支持，本构建为 {}",
                self.schema_version, SOCIAL_TRAIT_SCHEMA_VERSION
            ));
        }
        for (name, value) in self.dimensions() {
            if !(value.is_finite() && (0.0..=1.0).contains(&value)) {
                return Err(format!("社会性状 {name} 必须在 [0,1]，当前 {value}"));
            }
        }
        Ok(())
    }

    /// 全部维度（含预留下来的两个）。
    pub fn dimensions(&self) -> [(&'static str, f64); 11] {
        [
            ("pair_bond_tendency", self.pair_bond_tendency),
            ("bond_maintenance_tendency", self.bond_maintenance_tendency),
            ("mate_exclusivity", self.mate_exclusivity),
            ("mate_selectivity", self.mate_selectivity),
            ("co_residence_tendency", self.co_residence_tendency),
            ("parental_investment", self.parental_investment),
            ("group_affinity", self.group_affinity),
            ("dispersal_tendency", self.dispersal_tendency),
            ("kin_preference", self.kin_preference),
            ("migration_tendency", self.migration_tendency),
            ("following_tendency", self.following_tendency),
        ]
    }

    /// 种子个体：由（种子、基因组指纹、个体 ID）确定性派生，**不消耗 RNG**。
    ///
    /// 这样播种路径与 Stage 1–4 的随机序列完全解耦。
    pub fn founder(
        seed: u64,
        genome_hash: u64,
        id: OrganismId,
        ranges: &TraitRanges,
    ) -> Self {
        let mut dim = 0u64;
        let mut next = |range: TraitRange| {
            let u = uniform01(seed, genome_hash, id.raw(), dim);
            dim += 1;
            range.map(u)
        };
        Self {
            schema_version: SOCIAL_TRAIT_SCHEMA_VERSION,
            pair_bond_tendency: next(ranges.pair_bond_tendency),
            bond_maintenance_tendency: next(ranges.bond_maintenance_tendency),
            mate_exclusivity: next(ranges.mate_exclusivity),
            mate_selectivity: next(ranges.mate_selectivity),
            co_residence_tendency: next(ranges.co_residence_tendency),
            parental_investment: next(ranges.parental_investment),
            group_affinity: next(ranges.group_affinity),
            dispersal_tendency: next(ranges.dispersal_tendency),
            kin_preference: next(ranges.kin_preference),
            // Stage 5B 预留：与启用维度同分布派生，但逻辑不读取。
            migration_tendency: next(TraitRange::new(0.0, 1.0)),
            following_tendency: next(TraitRange::new(0.0, 1.0)),
        }
    }

    /// 后代继承：双亲均值 + 正态扰动（`sigma`），clamp 到原型区间。
    ///
    /// 随机数来自固定的 `Social` 子流；调用顺序由出生列表顺序决定。
    pub fn inherit(
        parent_a: &Self,
        parent_b: Option<&Self>,
        rng: &mut cv_core::RngStream,
        sigma: f64,
        ranges: &TraitRanges,
    ) -> Self {
        let mut draw = || sigma.max(0.0) * standard_normal(rng);
        let mix = |a: f64, b: Option<f64>| match b {
            Some(b) => 0.5 * (a + b),
            None => a,
        };
        let b = parent_b;
        let clamped = |value: f64, range: TraitRange| value.clamp(range.min, range.max);
        Self {
            schema_version: SOCIAL_TRAIT_SCHEMA_VERSION,
            pair_bond_tendency: clamped(
                mix(parent_a.pair_bond_tendency, b.map(|p| p.pair_bond_tendency))
                    + draw(),
                ranges.pair_bond_tendency,
            ),
            bond_maintenance_tendency: clamped(
                mix(
                    parent_a.bond_maintenance_tendency,
                    b.map(|p| p.bond_maintenance_tendency),
                ) + draw(),
                ranges.bond_maintenance_tendency,
            ),
            mate_exclusivity: clamped(
                mix(parent_a.mate_exclusivity, b.map(|p| p.mate_exclusivity)) + draw(),
                ranges.mate_exclusivity,
            ),
            mate_selectivity: clamped(
                mix(parent_a.mate_selectivity, b.map(|p| p.mate_selectivity)) + draw(),
                ranges.mate_selectivity,
            ),
            co_residence_tendency: clamped(
                mix(
                    parent_a.co_residence_tendency,
                    b.map(|p| p.co_residence_tendency),
                ) + draw(),
                ranges.co_residence_tendency,
            ),
            parental_investment: clamped(
                mix(parent_a.parental_investment, b.map(|p| p.parental_investment)) + draw(),
                ranges.parental_investment,
            ),
            group_affinity: clamped(
                mix(parent_a.group_affinity, b.map(|p| p.group_affinity)) + draw(),
                ranges.group_affinity,
            ),
            dispersal_tendency: clamped(
                mix(parent_a.dispersal_tendency, b.map(|p| p.dispersal_tendency)) + draw(),
                ranges.dispersal_tendency,
            ),
            kin_preference: clamped(
                mix(parent_a.kin_preference, b.map(|p| p.kin_preference)) + draw(),
                ranges.kin_preference,
            ),
            migration_tendency: clamped(
                mix(parent_a.migration_tendency, b.map(|p| p.migration_tendency)) + draw(),
                TraitRange::new(0.0, 1.0),
            ),
            following_tendency: clamped(
                mix(parent_a.following_tendency, b.map(|p| p.following_tendency)) + draw(),
                TraitRange::new(0.0, 1.0),
            ),
        }
    }

    /// 表达层：年龄与健康折算（原型函数，待校准；不做学习/文化传递）。
    pub fn expressed(&self, age_ticks: u64, maturity_ticks: u64, health: f64) -> ExpressedTraits {
        let age_factor = if maturity_ticks == 0 {
            1.0
        } else {
            (0.5 + 0.5 * (age_ticks as f64 / maturity_ticks as f64)).clamp(0.5, 1.0)
        };
        let condition_factor = (0.5 + 0.5 * health.clamp(0.0, 1.0)).clamp(0.5, 1.0);
        let factor = age_factor * condition_factor;
        let scale = |v: f64| (v * factor).clamp(0.0, 1.0);
        ExpressedTraits {
            pair_bond_tendency: scale(self.pair_bond_tendency),
            bond_maintenance_tendency: scale(self.bond_maintenance_tendency),
            mate_exclusivity: scale(self.mate_exclusivity),
            mate_selectivity: scale(self.mate_selectivity),
            co_residence_tendency: scale(self.co_residence_tendency),
            parental_investment: scale(self.parental_investment),
            group_affinity: scale(self.group_affinity),
            dispersal_tendency: scale(self.dispersal_tendency),
            kin_preference: scale(self.kin_preference),
            factor,
        }
    }

    /// 字段级哈希（顺序冻结）。
    pub fn state_hash(&self, h: &mut StableHasher) {
        h.write_u32(self.schema_version as u32);
        for (_, value) in self.dimensions() {
            h.write_f64(value);
        }
    }
}

fn uniform01(seed: u64, genome_hash: u64, id: u64, dim: u64) -> f64 {
    let mut h = StableHasher::new().domain("cv.social.trait.founder.v1");
    h.write_u64(seed);
    h.write_u64(genome_hash);
    h.write_u64(id);
    h.write_u64(dim);
    let v = h.finish();
    // 取高 53 位映射到 [0,1)。
    (v >> 11) as f64 / ((1u64 << 53) as f64)
}

/// Box-Muller 标准正态（每次消耗 2 个 u64）。
fn standard_normal(rng: &mut cv_core::RngStream) -> f64 {
    let a = (rng.next_u64() >> 11) as f64 / ((1u64 << 53) as f64);
    let b = (rng.next_u64() >> 11) as f64 / ((1u64 << 53) as f64);
    let u1 = a.max(1e-12);
    (-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * b).cos()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn founder_derivation_is_deterministic_and_in_range() {
        let ranges = TraitRanges::default();
        let id = OrganismId::from_raw(42);
        let a = SocialTraitProfile::founder(7, 0xDEAD_BEEF, id, &ranges);
        let b = SocialTraitProfile::founder(7, 0xDEAD_BEEF, id, &ranges);
        assert_eq!(a, b, "同输入必须同结果");
        for (name, value) in a.dimensions() {
            assert!((0.0..=1.0).contains(&value), "{name} 越界: {value}");
        }
        let c = SocialTraitProfile::founder(7, 0xDEAD_BEEF, OrganismId::from_raw(43), &ranges);
        assert_ne!(a.pair_bond_tendency, c.pair_bond_tendency, "不同个体应有差异");
    }

    #[test]
    fn inheritance_stays_within_ranges() {
        let ranges = TraitRanges::default();
        let a = SocialTraitProfile::founder(1, 2, OrganismId::from_raw(1), &ranges);
        let b = SocialTraitProfile::founder(1, 3, OrganismId::from_raw(2), &ranges);
        let mut stream = cv_core::RngStream::derive(1, cv_core::RngStreamId::Social, 0);
        let child = SocialTraitProfile::inherit(&a, Some(&b), &mut stream, 0.05, &ranges);
        for (name, value) in child.dimensions() {
            assert!((0.0..=1.0).contains(&value), "{name} 越界: {value}");
        }
        // 均值回归：子代应接近双亲均值（sigma 很小）。
        let mean = 0.5 * (a.pair_bond_tendency + b.pair_bond_tendency);
        assert!((child.pair_bond_tendency - mean).abs() < 0.2);
    }

    #[test]
    fn expression_scales_with_age_and_health() {
        let ranges = TraitRanges::default();
        let p = SocialTraitProfile::founder(5, 6, OrganismId::from_raw(9), &ranges);
        let young = p.expressed(0, 1000, 0.5);
        let adult = p.expressed(1000, 1000, 1.0);
        assert!(adult.factor > young.factor);
        assert!(adult.pair_bond_tendency >= young.pair_bond_tendency);
    }

    #[test]
    fn validate_rejects_out_of_range_and_wrong_schema() {
        let mut p = SocialTraitProfile::default();
        assert!(p.validate().is_ok());
        p.group_affinity = 1.5;
        assert!(p.validate().is_err());
        p.group_affinity = 0.5;
        p.schema_version = 9;
        assert!(p.validate().is_err());
    }
}
