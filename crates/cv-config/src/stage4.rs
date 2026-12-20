//! Stage 4 基线（`config/stage4_baseline.json`）：Stage 3 全部段 + 只读观察参数。
//!
//! 解析规则与 Stage 3 一致：缺键报错、未知键报错（含嵌套段），版本字段只复述
//! 编译期常量。Stage 4 只追加 `possession` / `observation` 两段，不改变任何
//! Stage 1–3 参数数值，也不递增 `SIM_VERSION` / `SCHEMA_VERSION`（Stage 4 是
//! 只读观察层，不改变模拟语义）。

use std::path::Path;

use cv_world::possession::PossessionParams;
use serde_json::Value;

use crate::stage3::Stage3Baseline;
use crate::{bool_of, f64_of, reject_unknown_nested, u32_of, u64_of};

/// Stage 4 基线的额外根段（相对 Stage 3）。
pub const STAGE4_ROOT_KEYS: [&str; 2] = ["possession", "observation"];

/// 观察界面参数（`observation` 段）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ObservationConfig {
    /// 高倍率附身时是否自动降速（默认只提示）。
    pub auto_slowdown: bool,
    /// 自动降速目标倍率（必须是合法档位）。
    pub slowdown_speed: f64,
    /// 触发提示的目标倍率阈值。
    pub slowdown_warn_speed: f64,
    /// 附身时镜头是否跟随个体。
    pub follow_camera: bool,
    /// 观察面板轮询间隔（毫秒，仅 UI 节奏，不进入模拟）。
    pub query_interval_ms: u64,
    /// 证据历史返回条数上限（UI 列表）。
    pub history_limit: u64,
}

impl Default for ObservationConfig {
    fn default() -> Self {
        Self {
            auto_slowdown: false,
            slowdown_speed: 10.0,
            slowdown_warn_speed: 10.0,
            follow_camera: true,
            query_interval_ms: 250,
            history_limit: 128,
        }
    }
}

impl ObservationConfig {
    pub fn validate(&self) -> Result<(), String> {
        const SPEEDS: [f64; 5] = [1.0, 5.0, 10.0, 50.0, 100.0];
        for (name, value) in [
            ("slowdown_speed", self.slowdown_speed),
            ("slowdown_warn_speed", self.slowdown_warn_speed),
        ] {
            if !SPEEDS.iter().any(|s| (*s - value).abs() < 1e-9) {
                return Err(format!(
                    "observation.{name} 必须是合法档位 {SPEEDS:?}，收到 {value}"
                ));
            }
        }
        if self.query_interval_ms == 0 {
            return Err("observation.query_interval_ms 必须为正".to_string());
        }
        if self.history_limit == 0 {
            return Err("observation.history_limit 必须为正".to_string());
        }
        Ok(())
    }
}

/// Stage 4 基线：Stage 3 全量参数 + 只读观察参数。
#[derive(Debug, Clone, PartialEq)]
pub struct Stage4Baseline {
    pub stage3: Stage3Baseline,
    pub possession: PossessionParams,
    pub observation: ObservationConfig,
}

impl Default for Stage4Baseline {
    fn default() -> Self {
        Self {
            stage3: Stage3Baseline::default(),
            possession: PossessionParams::default(),
            observation: ObservationConfig::default(),
        }
    }
}

impl Stage4Baseline {
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("读取配置失败 {}: {e}", path.display()))?;
        Self::from_json(&text)
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        Self::from_json_with_extra(text, &[])
    }

    /// 解析 Stage 4 基线，并允许调用方追加根段（Stage 5A 复用）。
    pub fn from_json_with_extra(text: &str, extra_root_keys: &[&str]) -> Result<Self, String> {
        let mut keys: Vec<&str> = STAGE4_ROOT_KEYS.to_vec();
        keys.extend_from_slice(extra_root_keys);
        let stage3 = Stage3Baseline::from_json_with_extra(text, &keys)?;

        let root: Value =
            serde_json::from_str(text).map_err(|e| format!("配置不是合法 JSON: {e}"))?;
        let root = root
            .as_object()
            .ok_or_else(|| "配置根节点必须是对象".to_string())?;

        reject_unknown_nested(root, &["possession"], &[
            "enabled",
            "evidence_capacity",
            "max_observed",
        ])?;
        reject_unknown_nested(root, &["observation"], &[
            "auto_slowdown",
            "slowdown_speed",
            "slowdown_warn_speed",
            "follow_camera",
            "query_interval_ms",
            "history_limit",
        ])?;

        let possession = PossessionParams {
            enabled: bool_of(root, &["possession", "enabled"])?,
            evidence_capacity: u32_of(root, &["possession", "evidence_capacity"])? as usize,
            max_observed: u32_of(root, &["possession", "max_observed"])? as usize,
        };
        let observation = ObservationConfig {
            auto_slowdown: bool_of(root, &["observation", "auto_slowdown"])?,
            slowdown_speed: f64_of(root, &["observation", "slowdown_speed"])?,
            slowdown_warn_speed: f64_of(root, &["observation", "slowdown_warn_speed"])?,
            follow_camera: bool_of(root, &["observation", "follow_camera"])?,
            query_interval_ms: u64_of(root, &["observation", "query_interval_ms"])?,
            history_limit: u64_of(root, &["observation", "history_limit"])?,
        };

        let baseline = Self {
            stage3,
            possession,
            observation,
        };
        baseline.validate()?;
        Ok(baseline)
    }

    pub fn validate(&self) -> Result<(), String> {
        self.stage3.validate()?;
        self.possession.validate()?;
        self.observation.validate()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAGE4: &str = include_str!("../../../config/stage4_baseline.json");
    const STAGE3: &str = include_str!("../../../config/stage3_baseline.json");

    #[test]
    fn stage4_defaults_match_repository_baseline() {
        let parsed = Stage4Baseline::from_json(STAGE4).expect("Stage 4 基线必须可解析");
        assert_eq!(parsed, Stage4Baseline::default());
    }

    #[test]
    fn stage4_stage3_sections_match_stage3_baseline() {
        let s4 = Stage4Baseline::from_json(STAGE4).unwrap();
        let s3 = Stage3Baseline::from_json(STAGE3).unwrap();
        assert_eq!(s4.stage3, s3);
    }

    #[test]
    fn rejects_unknown_possession_key() {
        let broken = STAGE4.replace("\"evidence_capacity\": 512", "\"evidence_capcity\": 512");
        let err = Stage4Baseline::from_json(&broken).unwrap_err();
        assert!(err.contains("未知键"), "实际错误: {err}");
    }

    #[test]
    fn rejects_illegal_slowdown_speed() {
        let broken = STAGE4.replace("\"slowdown_speed\": 10.0", "\"slowdown_speed\": 3.0");
        let err = Stage4Baseline::from_json(&broken).unwrap_err();
        assert!(err.contains("合法档位"), "实际错误: {err}");
    }
}
