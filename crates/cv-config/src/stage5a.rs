//! Stage 5A 基线（`config/stage5a_baseline.json`）：Stage 4 全部参数 + 社会生态段。
//!
//! 解析规则与 Stage 3/4 一致：缺键报错、未知键报错（含嵌套段），版本字段只复述
//! 编译期常量。Stage 5A **不改动任何 Stage 1–4 参数数值**，只追加 `social` 段；
//! `SIM_VERSION` / `SCHEMA_VERSION` 因模拟语义变更而递增（ADR-0034）。

use std::path::Path;

use cv_world::social::{SocialParams, TraitRange, TraitRanges};
use serde_json::Value;

use crate::stage4::Stage4Baseline;
use crate::{bool_of, f64_of, reject_unknown_nested, u32_of, u64_of};

/// Stage 5A 基线的额外根段（相对 Stage 4）。
pub const STAGE5A_ROOT_KEYS: [&str; 1] = ["social"];

/// Stage 5A 基线：Stage 4 全量参数 + 社会生态参数。
#[derive(Debug, Clone, PartialEq)]
pub struct Stage5ABaseline {
    pub stage4: Stage4Baseline,
    pub social: SocialParams,
}

impl Default for Stage5ABaseline {
    fn default() -> Self {
        Self {
            stage4: Stage4Baseline::default(),
            // 基线的社会生态默认开启；`WorldBuildOptions` 的默认值是关闭，
            // 以保持 Stage 0–4 的既有行为。
            social: SocialParams {
                enabled: true,
                ..SocialParams::default()
            },
        }
    }
}

impl Stage5ABaseline {
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("读取配置失败 {}: {e}", path.display()))?;
        Self::from_json(&text)
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        let stage4 =
            Stage4Baseline::from_json_with_extra(text, &STAGE5A_ROOT_KEYS)?;

        let root: Value =
            serde_json::from_str(text).map_err(|e| format!("配置不是合法 JSON: {e}"))?;
        let root = root
            .as_object()
            .ok_or_else(|| "配置根节点必须是对象".to_string())?;

        reject_unknown_nested(root, &["social"], &[
            "pending_calibration",
            "note",
            "enabled",
            "relationship_eval_interval_ticks",
            "aggregation_eval_interval_ticks",
            "bond_eval_interval_ticks",
            "bond_formation_threshold",
            "bond_weaken_threshold",
            "bond_recover_threshold",
            "bond_dissolve_threshold",
            "bond_strength_gain_per_window",
            "bond_distance_decay_per_window",
            "bond_min_duration_ticks",
            "bond_cooldown_ticks",
            "partner_search_radius_sbl",
            "bond_capacity_max",
            "seasonal_bond_days",
            "care_energy_cost_per_tick",
            "care_transfer_efficiency",
            "care_energy_floor",
            "care_time_cost_ticks",
            "care_max_recipient_age_fraction",
            "parental_care_threshold",
            "alloparental_care_threshold",
            "aggregation_radius_sbl",
            "aggregation_min_members",
            "co_residence_window_ticks",
            "co_residence_min_windows",
            "co_residence_min_ticks",
            "home_range_overlap_threshold",
            "home_range_max_cells",
            "social_unit_capacity",
            "social_window_ticks",
            "social_window_min_sample_size",
            "trait_mutation_sigma",
            "traits",
        ])?;
        reject_unknown_nested(root, &["social", "traits"], &[
            "pair_bond_tendency",
            "bond_maintenance_tendency",
            "mate_exclusivity",
            "mate_selectivity",
            "co_residence_tendency",
            "parental_investment",
            "group_affinity",
            "dispersal_tendency",
            "kin_preference",
        ])?;

        let social = SocialParams {
            enabled: bool_of(root, &["social", "enabled"])?,
            relationship_eval_interval_ticks: u64_of(
                root,
                &["social", "relationship_eval_interval_ticks"],
            )?,
            aggregation_eval_interval_ticks: u64_of(
                root,
                &["social", "aggregation_eval_interval_ticks"],
            )?,
            bond_eval_interval_ticks: u64_of(root, &["social", "bond_eval_interval_ticks"])?,
            bond_formation_threshold: f64_of(root, &["social", "bond_formation_threshold"])?,
            bond_weaken_threshold: f64_of(root, &["social", "bond_weaken_threshold"])?,
            bond_recover_threshold: f64_of(root, &["social", "bond_recover_threshold"])?,
            bond_dissolve_threshold: f64_of(root, &["social", "bond_dissolve_threshold"])?,
            bond_strength_gain_per_window: f64_of(
                root,
                &["social", "bond_strength_gain_per_window"],
            )?,
            bond_distance_decay_per_window: f64_of(
                root,
                &["social", "bond_distance_decay_per_window"],
            )?,
            bond_min_duration_ticks: u64_of(root, &["social", "bond_min_duration_ticks"])?,
            bond_cooldown_ticks: u64_of(root, &["social", "bond_cooldown_ticks"])?,
            partner_search_radius_sbl: f64_of(root, &["social", "partner_search_radius_sbl"])?,
            bond_capacity_max: u32_of(root, &["social", "bond_capacity_max"])? as u8,
            seasonal_bond_days: u32_of(root, &["social", "seasonal_bond_days"])?,
            care_energy_cost_per_tick: f64_of(root, &["social", "care_energy_cost_per_tick"])?,
            care_transfer_efficiency: f64_of(root, &["social", "care_transfer_efficiency"])?,
            care_energy_floor: f64_of(root, &["social", "care_energy_floor"])?,
            care_time_cost_ticks: u64_of(root, &["social", "care_time_cost_ticks"])?,
            care_max_recipient_age_fraction: f64_of(
                root,
                &["social", "care_max_recipient_age_fraction"],
            )?,
            parental_care_threshold: f64_of(root, &["social", "parental_care_threshold"])?,
            alloparental_care_threshold: f64_of(
                root,
                &["social", "alloparental_care_threshold"],
            )?,
            aggregation_radius_sbl: f64_of(root, &["social", "aggregation_radius_sbl"])?,
            aggregation_min_members: u32_of(root, &["social", "aggregation_min_members"])?,
            co_residence_window_ticks: u64_of(root, &["social", "co_residence_window_ticks"])?,
            co_residence_min_windows: u32_of(root, &["social", "co_residence_min_windows"])?,
            co_residence_min_ticks: u64_of(root, &["social", "co_residence_min_ticks"])?,
            home_range_overlap_threshold: f64_of(
                root,
                &["social", "home_range_overlap_threshold"],
            )?,
            home_range_max_cells: u32_of(root, &["social", "home_range_max_cells"])?,
            social_unit_capacity: u32_of(root, &["social", "social_unit_capacity"])?,
            social_window_ticks: u64_of(root, &["social", "social_window_ticks"])?,
            social_window_min_sample_size: u64_of(
                root,
                &["social", "social_window_min_sample_size"],
            )?,
            trait_mutation_sigma: f64_of(root, &["social", "trait_mutation_sigma"])?,
            traits: TraitRanges {
                pair_bond_tendency: range_of(root, &["social", "traits", "pair_bond_tendency"])?,
                bond_maintenance_tendency: range_of(
                    root,
                    &["social", "traits", "bond_maintenance_tendency"],
                )?,
                mate_exclusivity: range_of(root, &["social", "traits", "mate_exclusivity"])?,
                mate_selectivity: range_of(root, &["social", "traits", "mate_selectivity"])?,
                co_residence_tendency: range_of(
                    root,
                    &["social", "traits", "co_residence_tendency"],
                )?,
                parental_investment: range_of(
                    root,
                    &["social", "traits", "parental_investment"],
                )?,
                group_affinity: range_of(root, &["social", "traits", "group_affinity"])?,
                dispersal_tendency: range_of(root, &["social", "traits", "dispersal_tendency"])?,
                kin_preference: range_of(root, &["social", "traits", "kin_preference"])?,
            },
        };

        let baseline = Self {
            stage4,
            social,
        };
        baseline.validate()?;
        Ok(baseline)
    }

    pub fn validate(&self) -> Result<(), String> {
        self.stage4.validate()?;
        self.social.validate()?;
        Ok(())
    }
}

/// 读取 `[min, max]` 形式的性状区间。
fn range_of(
    root: &serde_json::Map<String, Value>,
    path: &[&str],
) -> Result<TraitRange, String> {
    let value = crate::navigate(root, path)?;
    let array = value.as_array().ok_or_else(|| {
        format!(
            "配置项 {} 必须是 [min, max] 数组",
            path.iter().map(|s| s.to_string()).collect::<Vec<_>>().join(".")
        )
    })?;
    if array.len() != 2 {
        return Err(format!(
            "配置项 {} 必须恰好包含两个数值",
            path.iter().map(|s| s.to_string()).collect::<Vec<_>>().join(".")
        ));
    }
    let min = array[0]
        .as_f64()
        .ok_or_else(|| format!("{}[0] 必须是数字", path.join(".")))?;
    let max = array[1]
        .as_f64()
        .ok_or_else(|| format!("{}[1] 必须是数字", path.join(".")))?;
    Ok(TraitRange::new(min, max))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cv_core::version::{SCHEMA_VERSION, SIM_VERSION};

    const STAGE5A: &str = include_str!("../../../config/stage5a_baseline.json");
    const STAGE4: &str = include_str!("../../../config/stage4_baseline.json");

    #[test]
    fn stage5a_defaults_match_repository_baseline() {
        let parsed = Stage5ABaseline::from_json(STAGE5A).expect("Stage 5A 基线必须可解析");
        assert_eq!(parsed, Stage5ABaseline::default());
    }

    #[test]
    fn stage5a_stage4_sections_match_stage4_baseline() {
        let s5 = Stage5ABaseline::from_json(STAGE5A).unwrap();
        let s4 = Stage4Baseline::from_json(STAGE4).unwrap();
        assert_eq!(s5.stage4, s4);
    }

    #[test]
    fn stage5a_declares_current_versions() {
        let parsed = Stage5ABaseline::from_json(STAGE5A).unwrap();
        assert_eq!(parsed.stage4.stage3.stage2.stage1.world.sim_version, SIM_VERSION);
        assert_eq!(
            parsed.stage4.stage3.stage2.stage1.world.schema_version,
            SCHEMA_VERSION
        );
    }

    #[test]
    fn rejects_unknown_social_key() {
        let broken = STAGE5A.replace("\"bond_capacity_max\": 3", "\"bond_capacity_maxx\": 3");
        let err = Stage5ABaseline::from_json(&broken).unwrap_err();
        assert!(err.contains("未知键"), "实际错误: {err}");
    }

    #[test]
    fn rejects_non_monotonic_thresholds() {
        let broken = STAGE5A.replace(
            "\"bond_dissolve_threshold\": 0.15",
            "\"bond_dissolve_threshold\": 0.9",
        );
        let err = Stage5ABaseline::from_json(&broken).unwrap_err();
        assert!(err.contains("dissolve"), "实际错误: {err}");
    }

    #[test]
    fn rejects_missing_trait_range() {
        // 检出可能为 CRLF，先归一化到 LF 再做精确替换。
        let source = STAGE5A.replace("\r\n", "\n");
        let broken = source.replace("      \"kin_preference\": [0.2, 0.8]\n", "");
        assert_ne!(broken, source, "替换必须生效（检查基线格式）");
        let err = Stage5ABaseline::from_json(&broken).unwrap_err();
        assert!(!err.is_empty());
    }
}
