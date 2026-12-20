//! 初始可存活原型模板（机制规格书 §2.3、参数手册 §4.1）。
//!
//! 五个原型 ARCH-01…ARCH-05 是**启动种群的可存活初始条件**，不是固定物种结局。
//! 本模块只负责「原型 → Genome v0」的确定性映射与默认配比；
//! 具体投放位置、个体数量与随机抽样属于世界构建阶段（`cv-world`）。
//!
//! 参数手册明确要求 `thermal_optimum` / `thermal_tolerance` / `mutation_rate` /
//! `mutation_sigma` 在无校准实验前不得写成“真实默认值”。因此这些数值不写在
//! 原型里，而是由 [`GenomeDefaults`] 注入，并在配置文件中标记 `pending_calibration`。

use crate::genome::{
    CoreTraits, DevelopmentMode, GenomeModules, GenomeV0, MutationProfile, TrophicMode,
};

/// 待校准基因参数的集中载体。
///
/// 数值来自 `config/stage1_baseline.json` 的 `genome.pending_calibration` 段，
/// 在报告中必须原样标注为「原型探索值，未完成校准」。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GenomeDefaults {
    /// GEN-007 适宜温度中心（模拟温度单位）。
    pub thermal_optimum: f64,
    /// GEN-008 温度耐受宽度（模拟温差）。
    pub thermal_tolerance: f64,
    /// GEN-010 突变概率。
    pub mutation_rate: f64,
    /// GEN-011 突变幅度。
    pub mutation_sigma: f64,
    /// 突变开关（实验干预用）。
    pub mutation_enabled: bool,
}

impl Default for GenomeDefaults {
    fn default() -> Self {
        Self {
            thermal_optimum: 1.0,
            thermal_tolerance: 0.35,
            mutation_rate: 0.01,
            mutation_sigma: 0.05,
            mutation_enabled: true,
        }
    }
}

impl GenomeDefaults {
    pub fn validate(&self) -> Result<(), String> {
        if !(0.0..=1.0).contains(&self.mutation_rate) {
            return Err("mutation_rate 必须在 0–1".to_string());
        }
        if self.mutation_sigma < 0.0 || !self.mutation_sigma.is_finite() {
            return Err("mutation_sigma 必须为非负有限值".to_string());
        }
        if self.thermal_tolerance <= 0.0 || !self.thermal_tolerance.is_finite() {
            return Err("thermal_tolerance 必须为正".to_string());
        }
        if !self.thermal_optimum.is_finite() {
            return Err("thermal_optimum 必须为有限值".to_string());
        }
        Ok(())
    }
}

/// 五个初始原型之一。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Archetype {
    /// ARCH-01 快速生长生产者。
    FastProducer,
    /// ARCH-02 保水耐受生产者。
    HardyProducer,
    /// ARCH-03 小型初级消费者。
    SmallConsumer,
    /// ARCH-04 碎屑利用者。
    Detritivore,
    /// ARCH-05 机会型消费者（可选）。
    OpportunistConsumer,
}

impl Archetype {
    /// 参数手册中的原型 ID。
    pub fn id(self) -> &'static str {
        match self {
            Archetype::FastProducer => "ARCH-01",
            Archetype::HardyProducer => "ARCH-02",
            Archetype::SmallConsumer => "ARCH-03",
            Archetype::Detritivore => "ARCH-04",
            Archetype::OpportunistConsumer => "ARCH-05",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Archetype::FastProducer => "快速生长生产者",
            Archetype::HardyProducer => "保水耐受生产者",
            Archetype::SmallConsumer => "小型初级消费者",
            Archetype::Detritivore => "碎屑利用者",
            Archetype::OpportunistConsumer => "机会型消费者",
        }
    }

    /// 默认初始配比权重（POP-002 的 500 个体分摊）。
    ///
    /// 40% / 15% / 25% / 15% / 5%。权重之和为 1.0。
    pub fn default_weight(self) -> f64 {
        match self {
            Archetype::FastProducer => 0.40,
            Archetype::HardyProducer => 0.15,
            Archetype::SmallConsumer => 0.25,
            Archetype::Detritivore => 0.15,
            Archetype::OpportunistConsumer => 0.05,
        }
    }

    /// 全部原型，顺序固定（决定抽样顺序的确定性）。
    pub fn all() -> [Archetype; 5] {
        [
            Archetype::FastProducer,
            Archetype::HardyProducer,
            Archetype::SmallConsumer,
            Archetype::Detritivore,
            Archetype::OpportunistConsumer,
        ]
    }

    /// 按原型构造 Genome v0。`defaults` 提供待校准参数。
    pub fn genome(self, defaults: &GenomeDefaults) -> GenomeV0 {
        let (traits, modules) = match self {
            Archetype::FastProducer => (
                CoreTraits {
                    body_scale: 0.8,
                    maintenance_rate: 1.2,
                    activity_power: 0.8,
                    movement_efficiency: 1.0,
                    perception_range: 2.0,
                    water_retention: 0.35,
                    thermal_optimum: Some(defaults.thermal_optimum),
                    thermal_tolerance: Some(defaults.thermal_tolerance),
                    reproductive_investment: 0.35,
                },
                GenomeModules {
                    trophic_mode: TrophicMode::Producer,
                    motile: false,
                    sexual_reproduction: false,
                    detritus_processing: false,
                    photosynthesis: true,
                    development_mode: DevelopmentMode::Oviparity,
                },
            ),
            Archetype::HardyProducer => (
                CoreTraits {
                    body_scale: 1.0,
                    maintenance_rate: 0.9,
                    activity_power: 0.7,
                    movement_efficiency: 1.0,
                    perception_range: 2.0,
                    water_retention: 0.85,
                    thermal_optimum: Some(defaults.thermal_optimum),
                    thermal_tolerance: Some(defaults.thermal_tolerance),
                    reproductive_investment: 0.15,
                },
                GenomeModules {
                    trophic_mode: TrophicMode::Producer,
                    motile: false,
                    sexual_reproduction: false,
                    detritus_processing: false,
                    photosynthesis: true,
                    development_mode: DevelopmentMode::Oviparity,
                },
            ),
            Archetype::SmallConsumer => (
                CoreTraits {
                    body_scale: 0.6,
                    maintenance_rate: 1.0,
                    activity_power: 1.2,
                    movement_efficiency: 1.2,
                    perception_range: 8.0,
                    water_retention: 0.4,
                    thermal_optimum: Some(defaults.thermal_optimum),
                    thermal_tolerance: Some(defaults.thermal_tolerance),
                    reproductive_investment: 0.2,
                },
                GenomeModules {
                    trophic_mode: TrophicMode::Consumer,
                    motile: true,
                    sexual_reproduction: false,
                    detritus_processing: false,
                    photosynthesis: false,
                    development_mode: DevelopmentMode::Oviparity,
                },
            ),
            Archetype::Detritivore => (
                CoreTraits {
                    body_scale: 0.9,
                    maintenance_rate: 1.0,
                    activity_power: 0.9,
                    movement_efficiency: 1.0,
                    perception_range: 3.0,
                    water_retention: 0.6,
                    thermal_optimum: Some(defaults.thermal_optimum),
                    thermal_tolerance: Some(defaults.thermal_tolerance),
                    reproductive_investment: 0.2,
                },
                GenomeModules {
                    trophic_mode: TrophicMode::Decomposer,
                    motile: true,
                    sexual_reproduction: false,
                    detritus_processing: true,
                    photosynthesis: false,
                    development_mode: DevelopmentMode::Oviparity,
                },
            ),
            Archetype::OpportunistConsumer => (
                CoreTraits {
                    body_scale: 0.9,
                    maintenance_rate: 1.1,
                    activity_power: 1.0,
                    movement_efficiency: 1.0,
                    perception_range: 10.0,
                    water_retention: 0.45,
                    thermal_optimum: Some(defaults.thermal_optimum),
                    thermal_tolerance: Some(defaults.thermal_tolerance),
                    reproductive_investment: 0.18,
                },
                GenomeModules {
                    trophic_mode: TrophicMode::Consumer,
                    motile: true,
                    // 原型默认全部走无性路径；有性路径由繁殖配置显式开启，
                    // 这样「有性/无性两条条件路径」是可控实验变量而非原型差异。
                    sexual_reproduction: false,
                    detritus_processing: true,
                    photosynthesis: false,
                    development_mode: DevelopmentMode::Oviparity,
                },
            ),
        };

        GenomeV0 {
            genome_version: crate::version::GENOME_VERSION,
            core_traits: traits,
            modules,
            mutation_profile: MutationProfile {
                mutation_rate: Some(defaults.mutation_rate),
                mutation_sigma: Some(defaults.mutation_sigma),
                large_mutation_multiplier: 3.0,
                enabled: defaults.mutation_enabled,
            },
        }
    }
}

/// 一个原型配比项。权重用于按 POP-002 分配的确定性取整。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArchetypeMix {
    pub archetype: Archetype,
    pub weight: f64,
}

impl ArchetypeMix {
    /// 参数手册默认配比。
    pub fn defaults() -> [ArchetypeMix; 5] {
        [
            ArchetypeMix {
                archetype: Archetype::FastProducer,
                weight: Archetype::FastProducer.default_weight(),
            },
            ArchetypeMix {
                archetype: Archetype::HardyProducer,
                weight: Archetype::HardyProducer.default_weight(),
            },
            ArchetypeMix {
                archetype: Archetype::SmallConsumer,
                weight: Archetype::SmallConsumer.default_weight(),
            },
            ArchetypeMix {
                archetype: Archetype::Detritivore,
                weight: Archetype::Detritivore.default_weight(),
            },
            ArchetypeMix {
                archetype: Archetype::OpportunistConsumer,
                weight: Archetype::OpportunistConsumer.default_weight(),
            },
        ]
    }

    /// 按权重把 `total` 个个体分配到各原型。
    ///
    /// 使用「最大余数法」（Hare quota）：先按比例取整，再把剩余名额按小数部分
    /// 从大到小依次分配，余数相同则按原型顺序。这样结果是确定性的，
    /// 且各原型数量之和**恰好**等于 `total`，不会因四舍五入丢失个体。
    pub fn allocate_counts(mix: &[ArchetypeMix], total: u32) -> Vec<(Archetype, u32)> {
        if mix.is_empty() || total == 0 {
            return mix.iter().map(|m| (m.archetype, 0)).collect();
        }
        let sum: f64 = mix.iter().map(|m| m.weight.max(0.0)).sum();
        if sum <= 0.0 {
            return mix.iter().map(|m| (m.archetype, 0)).collect();
        }
        let mut counts: Vec<u32> = Vec::with_capacity(mix.len());
        let mut remainders: Vec<(f64, usize)> = Vec::with_capacity(mix.len());
        let mut assigned: u32 = 0;
        for (i, m) in mix.iter().enumerate() {
            let exact = m.weight.max(0.0) / sum * total as f64;
            let base = exact.floor();
            counts.push(base as u32);
            assigned += base as u32;
            remainders.push((exact - base, i));
        }
        let mut leftover = total.saturating_sub(assigned);
        // 小数部分降序；相等时索引升序，保证确定性。
        remainders.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.1.cmp(&b.1))
        });
        let mut idx = 0;
        while leftover > 0 {
            let target = remainders[idx % remainders.len()].1;
            counts[target] += 1;
            leftover -= 1;
            idx += 1;
        }
        mix.iter()
            .zip(counts)
            .map(|(m, c)| (m.archetype, c))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_genome_defaults_valid() {
        GenomeDefaults::default().validate().unwrap();
    }

    #[test]
    fn all_prototypes_produce_valid_genome() {
        let d = GenomeDefaults::default();
        for a in Archetype::all() {
            let g = a.genome(&d);
            g.validate()
                .unwrap_or_else(|e| panic!("{} 原型基因组非法: {e}", a.id()));
            assert_eq!(g.core_traits.thermal_optimum, Some(d.thermal_optimum));
            assert_eq!(g.mutation_profile.mutation_rate, Some(d.mutation_rate));
        }
    }

    #[test]
    fn prototypes_cover_all_three_functional_groups() {
        let d = GenomeDefaults::default();
        let modes: Vec<TrophicMode> = Archetype::all()
            .iter()
            .map(|a| a.genome(&d).modules.trophic_mode)
            .collect();
        assert!(modes.contains(&TrophicMode::Producer));
        assert!(modes.contains(&TrophicMode::Consumer));
        assert!(modes.contains(&TrophicMode::Decomposer));
    }

    #[test]
    fn weights_sum_to_one() {
        let sum: f64 = Archetype::all().iter().map(|a| a.default_weight()).sum();
        assert!((sum - 1.0).abs() < 1e-12);
    }

    #[test]
    fn allocation_sums_exactly_to_total() {
        let mix = ArchetypeMix::defaults();
        for total in [0u32, 1, 7, 100, 500, 5000] {
            let counts = ArchetypeMix::allocate_counts(&mix, total);
            let sum: u32 = counts.iter().map(|(_, c)| *c).sum();
            assert_eq!(sum, total, "total={total} 分配后总数不符");
        }
    }

    #[test]
    fn allocation_matches_documented_ratio_at_500() {
        let mix = ArchetypeMix::defaults();
        let counts = ArchetypeMix::allocate_counts(&mix, 500);
        let map: Vec<(Archetype, u32)> = counts;
        let get = |a: Archetype| map.iter().find(|(k, _)| *k == a).unwrap().1;
        assert_eq!(get(Archetype::FastProducer), 200);
        assert_eq!(get(Archetype::HardyProducer), 75);
        assert_eq!(get(Archetype::SmallConsumer), 125);
        assert_eq!(get(Archetype::Detritivore), 75);
        assert_eq!(get(Archetype::OpportunistConsumer), 25);
    }

    #[test]
    fn allocation_is_deterministic() {
        let mix = ArchetypeMix::defaults();
        let a = ArchetypeMix::allocate_counts(&mix, 333);
        let b = ArchetypeMix::allocate_counts(&mix, 333);
        assert_eq!(a, b);
    }

    #[test]
    fn archetype_ids_are_stable() {
        assert_eq!(Archetype::FastProducer.id(), "ARCH-01");
        assert_eq!(Archetype::OpportunistConsumer.id(), "ARCH-05");
    }
}
