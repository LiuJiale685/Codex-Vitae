//! Genome v0 schema（机制规格书 §2.1、参数手册 §4）。
//!
//! Stage 0 只冻结**数据结构**与参数默认值，不实现基因表达、突变应用或生态效果。
//! 字段取值来自参数手册，待校准项显式标记为 `None` 或使用“原型探索值”，
//! 不允许在此写入伪装成已验证的“真实默认值”。

use serde::{Deserialize, Serialize};

use crate::version::GENOME_VERSION;

/// 营养功能群（能力开关，不是分类标签）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrophicMode {
    /// 初级生产者。
    Producer,
    /// 简单消费者。
    Consumer,
    /// 分解者。
    Decomposer,
}

impl TrophicMode {
    pub fn as_str(self) -> &'static str {
        match self {
            TrophicMode::Producer => "producer",
            TrophicMode::Consumer => "consumer",
            TrophicMode::Decomposer => "decomposer",
        }
    }
}

/// Genome v0 核心连续性状。
///
/// 字段一一对应参数手册 GEN-001–GEN-011；参数 ID 见每个字段注释。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CoreTraits {
    /// GEN-001 体型尺度（SBL 倍率），默认 1.0，建议范围 0.5–3.0。
    pub body_scale: f64,
    /// GEN-002 维持代谢倍率，默认 1.0。
    pub maintenance_rate: f64,
    /// GEN-003 活动功率倍率，默认 1.0。
    pub activity_power: f64,
    /// GEN-004 移动效率系数，默认 1.0。
    pub movement_efficiency: f64,
    /// GEN-005 感知范围（SBL），默认 5.0。
    pub perception_range: f64,
    /// GEN-006 水分保持归一化系数，默认 0.5。
    pub water_retention: f64,
    /// GEN-007 适宜温度中心（模拟温度单位）。`None` = 待校准。
    pub thermal_optimum: Option<f64>,
    /// GEN-008 温度耐受宽度（模拟温差）。`None` = 待校准。
    pub thermal_tolerance: Option<f64>,
    /// GEN-009 繁殖投入比例，默认 0.2。
    pub reproductive_investment: f64,
}

impl Default for CoreTraits {
    fn default() -> Self {
        Self {
            body_scale: 1.0,
            maintenance_rate: 1.0,
            activity_power: 1.0,
            movement_efficiency: 1.0,
            perception_range: 5.0,
            water_retention: 0.5,
            thermal_optimum: None,
            thermal_tolerance: None,
            reproductive_investment: 0.2,
        }
    }
}

/// 连续性状的突变钳制区间（`config/stage1_baseline.md` §1.3）。
///
/// 突变（GEN-010/011）产生的新值必须落在这些物理可行区间内：超出则钳制，
/// 而不是丢弃本次突变——否则「突变是否生效」在低概率事件上不可观察。
///
/// 区间集中在这里，禁止散落在各代谢函数中；基线文件 `genome.mutation_clamp`
/// 必须与本结构一致，加载时逐项校验。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MutationClamp {
    pub body_scale: [f64; 2],
    pub maintenance_rate: [f64; 2],
    pub activity_power: [f64; 2],
    pub movement_efficiency: [f64; 2],
    pub perception_range: [f64; 2],
    pub water_retention: [f64; 2],
    pub thermal_optimum: [f64; 2],
    pub thermal_tolerance: [f64; 2],
    pub reproductive_investment: [f64; 2],
}

impl Default for MutationClamp {
    fn default() -> Self {
        Self {
            body_scale: [0.5, 3.0],
            maintenance_rate: [0.5, 2.0],
            activity_power: [0.5, 2.0],
            movement_efficiency: [0.5, 1.5],
            perception_range: [1.0, 20.0],
            water_retention: [0.0, 1.0],
            thermal_optimum: [0.0, 2.0],
            thermal_tolerance: [0.05, 1.0],
            reproductive_investment: [0.05, 0.5],
        }
    }
}

impl MutationClamp {
    pub fn validate(&self) -> Result<(), String> {
        let pairs = [
            ("body_scale", self.body_scale),
            ("maintenance_rate", self.maintenance_rate),
            ("activity_power", self.activity_power),
            ("movement_efficiency", self.movement_efficiency),
            ("perception_range", self.perception_range),
            ("water_retention", self.water_retention),
            ("thermal_optimum", self.thermal_optimum),
            ("thermal_tolerance", self.thermal_tolerance),
            ("reproductive_investment", self.reproductive_investment),
        ];
        for (name, [lo, hi]) in pairs {
            if !(lo.is_finite() && hi.is_finite()) {
                return Err(format!("{name} 的钳制区间必须为有限值"));
            }
            if lo > hi {
                return Err(format!("{name} 的钳制下界 {lo} 大于上界 {hi}"));
            }
        }
        Ok(())
    }
}

/// 发育模式（Stage 3 唯一新增的 Genome v0 枚举开关）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DevelopmentMode {
    /// 卵生：先产卵，孵化后成为个体。
    #[default]
    Oviparity,
    /// 胎生：母体妊娠，分娩后成为个体。
    Viviparity,
}

impl DevelopmentMode {
    pub fn as_str(self) -> &'static str {
        match self {
            DevelopmentMode::Oviparity => "oviparity",
            DevelopmentMode::Viviparity => "viviparity",
        }
    }

    pub fn code(self) -> u8 {
        match self {
            DevelopmentMode::Oviparity => 0,
            DevelopmentMode::Viviparity => 1,
        }
    }

    pub fn from_code(code: u8) -> Option<Self> {
        Some(match code {
            0 => DevelopmentMode::Oviparity,
            1 => DevelopmentMode::Viviparity,
            _ => return None,
        })
    }

    pub fn flipped(self) -> Self {
        match self {
            DevelopmentMode::Oviparity => DevelopmentMode::Viviparity,
            DevelopmentMode::Viviparity => DevelopmentMode::Oviparity,
        }
    }
}

/// Genome v0 能力开关与模块。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GenomeModules {
    /// 营养获取功能群。
    pub trophic_mode: TrophicMode,
    /// 是否主动运动。
    pub motile: bool,
    /// 是否进行有性繁殖（false = 无性）。
    pub sexual_reproduction: bool,
    /// 是否能处理碎屑。
    pub detritus_processing: bool,
    /// 是否具备光合能力（生产者模块）。
    pub photosynthesis: bool,
    /// 发育模式（Stage 3）。
    #[serde(default)]
    pub development_mode: DevelopmentMode,
}

impl Default for GenomeModules {
    fn default() -> Self {
        Self {
            trophic_mode: TrophicMode::Producer,
            motile: false,
            sexual_reproduction: false,
            detritus_processing: false,
            photosynthesis: true,
            development_mode: DevelopmentMode::Oviparity,
        }
    }
}

/// 突变配置（GEN-010/011）。两值均待校准，`None` 表示未标定。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MutationProfile {
    /// GEN-010 每次遗传更新的突变概率。原型探索范围 0–0.1。
    pub mutation_rate: Option<f64>,
    /// GEN-011 连续性状突变幅度（按性状归一化的标准差）。
    pub mutation_sigma: Option<f64>,
    /// 低概率较大变异的倍率（结构预留，Stage 0 不应用）。
    pub large_mutation_multiplier: f64,
    /// 是否允许突变（实验干预开关）。
    pub enabled: bool,
}

impl Default for MutationProfile {
    fn default() -> Self {
        Self {
            mutation_rate: None,
            mutation_sigma: None,
            large_mutation_multiplier: 3.0,
            enabled: false,
        }
    }
}

/// Genome v0 完整结构。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GenomeV0 {
    /// Genome schema 版本。
    pub genome_version: u16,
    pub core_traits: CoreTraits,
    pub modules: GenomeModules,
    pub mutation_profile: MutationProfile,
}

impl Default for GenomeV0 {
    fn default() -> Self {
        Self {
            genome_version: GENOME_VERSION,
            core_traits: CoreTraits::default(),
            modules: GenomeModules::default(),
            mutation_profile: MutationProfile::default(),
        }
    }
}

impl GenomeV0 {
    /// 基础校验：拒绝明显的非法组合，避免“任意布尔值拼出无效器官”。
    pub fn validate(&self) -> Result<(), String> {
        if self.genome_version != GENOME_VERSION {
            return Err(format!(
                "不支持的 genome_version {}，当前构建仅支持 {}",
                self.genome_version, GENOME_VERSION
            ));
        }
        let t = &self.core_traits;
        if t.body_scale <= 0.0 {
            return Err("body_scale 必须为正".to_string());
        }
        if t.maintenance_rate <= 0.0 {
            return Err("maintenance_rate 必须为正".to_string());
        }
        if t.movement_efficiency <= 0.0 {
            return Err("movement_efficiency 必须为正".to_string());
        }
        if t.perception_range < 0.0 {
            return Err("perception_range 不得为负".to_string());
        }
        if !(0.0..=1.0).contains(&t.water_retention) {
            return Err("water_retention 必须在 0–1".to_string());
        }
        if !(0.0..=1.0).contains(&t.reproductive_investment) {
            return Err("reproductive_investment 必须在 0–1".to_string());
        }
        match self.modules.trophic_mode {
            TrophicMode::Producer => {
                if !self.modules.photosynthesis {
                    return Err("生产者必须启用 photosynthesis 模块".to_string());
                }
                if self.modules.detritus_processing {
                    return Err("Stage 0 原型中生产者不得同时是碎屑利用者".to_string());
                }
            }
            TrophicMode::Decomposer => {
                if !self.modules.detritus_processing {
                    return Err("分解者必须启用 detritus_processing".to_string());
                }
                if self.modules.photosynthesis {
                    return Err("分解者不得启用 photosynthesis".to_string());
                }
            }
            TrophicMode::Consumer => {
                if self.modules.photosynthesis {
                    return Err("消费者不得启用 photosynthesis".to_string());
                }
            }
        }
        if let Some(rate) = self.mutation_profile.mutation_rate {
            if !(0.0..=1.0).contains(&rate) {
                return Err("mutation_rate 必须在 0–1".to_string());
            }
        }
        if let Some(sigma) = self.mutation_profile.mutation_sigma {
            if sigma < 0.0 {
                return Err("mutation_sigma 不得为负".to_string());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_genome_is_valid() {
        GenomeV0::default().validate().unwrap();
    }

    #[test]
    fn producer_without_photosynthesis_is_rejected() {
        let mut g = GenomeV0::default();
        g.modules.photosynthesis = false;
        assert!(g.validate().is_err());
    }

    #[test]
    fn decomposer_requires_detritus_module() {
        let mut g = GenomeV0::default();
        g.modules.trophic_mode = TrophicMode::Decomposer;
        g.modules.photosynthesis = false;
        assert!(g.validate().is_err());
        g.modules.detritus_processing = true;
        g.validate().unwrap();
    }

    #[test]
    fn out_of_range_trait_rejected() {
        let mut g = GenomeV0::default();
        g.core_traits.water_retention = 1.5;
        assert!(g.validate().is_err());
    }
}
