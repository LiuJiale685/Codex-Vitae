//! Stage 2 基线（`config/stage2_baseline.json`）：Stage 1 全部段 + 观察 UI 参数。
//!
//! 解析规则与 Stage 1 一致：缺键报错、未知键报错（含嵌套段），版本字段只复述
//! 编译期常量。Stage 2 新增参数全部落在本文件的 `ui` / `bridge` / `identity` /
//! `pedigree` / `runtime` 五段，代码默认值必须与基线逐项相等
//! （`stage2_defaults_match_repository_baseline` 测试即该断言的执行者）。

use std::path::Path;

use serde_json::Value;

use crate::{
    bool_of, f64_of, navigate, reject_unknown_nested, str_of, u32_of, u64_of, Stage1Baseline,
};

/// Stage 2 基线的额外根段。
pub const STAGE2_ROOT_KEYS: [&str; 5] = ["ui", "bridge", "identity", "pedigree", "runtime"];

/// 观察级别（VIEW-001~004）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoomLevel {
    Global,
    Region,
    Habitat,
    Organism,
}

impl ZoomLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            ZoomLevel::Global => "global",
            ZoomLevel::Region => "region",
            ZoomLevel::Habitat => "habitat",
            ZoomLevel::Organism => "organism",
        }
    }

    pub fn parse(name: &str) -> Result<Self, String> {
        match name {
            "global" => Ok(ZoomLevel::Global),
            "region" => Ok(ZoomLevel::Region),
            "habitat" => Ok(ZoomLevel::Habitat),
            "organism" => Ok(ZoomLevel::Organism),
            other => Err(format!("未知观察级别 `{other}`")),
        }
    }
}

/// 四级缩放预设（PRD §3.2 / 参数手册 VIEW-001~004）。
#[derive(Debug, Clone, PartialEq)]
pub struct ZoomPresets {
    /// 全球视野宽度（环境格）。VIEW-001 冻结为 128。
    pub global_cells: u32,
    /// 区域视野宽度（环境格）。VIEW-002 默认 32。
    pub region_cells: u32,
    /// 生境视野宽度（环境格）。VIEW-003 原型默认 4–16。
    pub habitat_cells: u32,
    /// 个体视野 = 2 × 感知半径 × 该系数。
    pub organism_perception_factor: f64,
}

impl Default for ZoomPresets {
    fn default() -> Self {
        Self {
            global_cells: 128,
            region_cells: 32,
            habitat_cells: 12,
            organism_perception_factor: 2.0,
        }
    }
}

/// UI 刷新与交互参数。
#[derive(Debug, Clone, PartialEq)]
pub struct UiParams {
    /// 发布帧轮询频率（Hz）。
    pub refresh_hz: f64,
    /// 环境图层刷新频率（Hz）；高倍率下只降刷新，不跳结算。
    pub layer_refresh_hz: f64,
    pub initial_zoom: ZoomLevel,
    /// 启动即暂停（玩家先观察，再按继续）。
    pub initial_paused: bool,
    pub event_page_size: usize,
    /// 生态统计趋势保留的采样点数（按 `runtime.stats_sample_interval_ticks` 采样）。
    pub stats_samples: usize,
    pub zoom: ZoomPresets,
}

impl Default for UiParams {
    fn default() -> Self {
        Self {
            refresh_hz: 10.0,
            layer_refresh_hz: 1.0,
            initial_zoom: ZoomLevel::Global,
            initial_paused: true,
            event_page_size: 50,
            stats_samples: 120,
            zoom: ZoomPresets::default(),
        }
    }
}

/// 桥接层编码参数。
#[derive(Debug, Clone, PartialEq)]
pub struct BridgeParams {
    /// 密度图层聚合桶数（每边），必须整除地图宽高。
    pub density_bins: u32,
    /// 图层变化格比例低于该值时发增量，否则发全量。
    pub layer_delta_max_ratio: f64,
    /// 单帧最大个体数（POP-001 口径）。
    pub max_organisms_per_frame: u32,
    /// 事件查询单次返回上限。
    pub event_query_limit: usize,
}

impl Default for BridgeParams {
    fn default() -> Self {
        Self {
            density_bins: 8,
            layer_delta_max_ratio: 0.3,
            max_organisms_per_frame: 5000,
            event_query_limit: 200,
        }
    }
}

/// 命名参数（词表在 `cv_world::identity::DEFAULT_VOCABULARY`，由 `vocabulary_id` 绑定）。
#[derive(Debug, Clone, PartialEq)]
pub struct IdentityParams {
    pub vocabulary_id: String,
    /// 序号位数；不足补零。
    pub name_digits: u32,
    /// 玩家改名允许的最大字符数（按 Unicode 字符计）。
    pub max_name_len: usize,
    /// 词与序号之间的分隔符。
    pub number_separator: String,
}

impl Default for IdentityParams {
    fn default() -> Self {
        Self {
            vocabulary_id: "cv-default-v1".to_string(),
            name_digits: 4,
            max_name_len: 32,
            number_separator: " ".to_string(),
        }
    }
}

/// 族谱查询参数（PED-006 待校准，默认值为 UI 原型口径）。
#[derive(Debug, Clone, PartialEq)]
pub struct PedigreeParams {
    pub default_generations: u32,
    pub page_size: usize,
    pub max_nodes: usize,
}

impl Default for PedigreeParams {
    fn default() -> Self {
        Self {
            default_generations: 3,
            page_size: 64,
            max_nodes: 256,
        }
    }
}

/// 引擎线程与发布节奏。
#[derive(Debug, Clone, PartialEq)]
pub struct RuntimeParams {
    /// 单批最多推进的 Tick 数（高倍率下缩小批次数而不是跳过结算）。
    pub max_ticks_per_batch: u64,
    /// 单个引擎迭代的 Tick 时间预算（毫秒）：到点即让出，保证命令/查询及时被处理。
    pub tick_budget_ms: u64,
    pub command_queue_capacity: usize,
    /// 自动快照间隔 Tick；0 表示关闭自动快照。
    pub snapshot_autosave_interval_ticks: u64,
    /// 统计趋势采样间隔 Tick（默认 60 = 1x 下每秒一个点）。
    pub stats_sample_interval_ticks: u64,
    /// 发布间隔（毫秒，墙钟；只影响 UI 帧，不影响模拟）。
    pub publish_interval_ms: u64,
}

impl Default for RuntimeParams {
    fn default() -> Self {
        Self {
            max_ticks_per_batch: 600,
            tick_budget_ms: 40,
            command_queue_capacity: 256,
            snapshot_autosave_interval_ticks: 20000,
            stats_sample_interval_ticks: 60,
            publish_interval_ms: 100,
        }
    }
}

/// Stage 2 基线：Stage 1 全量参数 + UI 参数。
#[derive(Debug, Clone, PartialEq)]
pub struct Stage2Baseline {
    pub stage1: Stage1Baseline,
    pub ui: UiParams,
    pub bridge: BridgeParams,
    pub identity: IdentityParams,
    pub pedigree: PedigreeParams,
    pub runtime: RuntimeParams,
}

impl Default for Stage2Baseline {
    fn default() -> Self {
        // 故意不提供「凭空构造」的整份默认值：Stage 1 段必须来自基线文件，
        // 否则会出现第二套参数默认值。Stage 2 五个新段各有自己的 Default。
        Self {
            stage1: Stage1Baseline::from_json(include_str!("../../../config/stage1_baseline.json"))
                .expect("仓库内 Stage 1 基线必须可解析"),
            ui: UiParams::default(),
            bridge: BridgeParams::default(),
            identity: IdentityParams::default(),
            pedigree: PedigreeParams::default(),
            runtime: RuntimeParams::default(),
        }
    }
}

impl Stage2Baseline {
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("读取配置失败 {}: {e}", path.display()))?;
        Self::from_json(&text)
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        Self::from_json_with_extra(text, &[])
    }

    /// 解析 Stage 2 段，并允许根节点出现额外段（Stage 3 基线在 Stage 2 段之上扩展）。
    ///
    /// 额外段只放宽**根键白名单**；其内部键由调用方自行校验。
    pub fn from_json_with_extra(
        text: &str,
        extra_root_keys: &[&str],
    ) -> Result<Self, String> {
        // Stage 1 段复用同一解析器：版本校验、缺键/未知键拒绝全部继承。
        let mut allowed = STAGE2_ROOT_KEYS.to_vec();
        allowed.extend_from_slice(extra_root_keys);
        let stage1 = Stage1Baseline::from_json_with_extra(text, &allowed)?;

        let root: Value =
            serde_json::from_str(text).map_err(|e| format!("配置不是合法 JSON: {e}"))?;
        let root = root
            .as_object()
            .ok_or_else(|| "配置根节点必须是对象".to_string())?;

        reject_unknown_nested(root, &["ui"], &[
            "refresh_hz",
            "layer_refresh_hz",
            "initial_zoom",
            "initial_paused",
            "event_page_size",
            "stats_samples",
            "zoom",
        ])?;
        reject_unknown_nested(root, &["ui", "zoom"], &[
            "global_cells",
            "region_cells",
            "habitat_cells",
            "organism_perception_factor",
        ])?;
        reject_unknown_nested(root, &["bridge"], &[
            "density_bins",
            "layer_delta_max_ratio",
            "max_organisms_per_frame",
            "event_query_limit",
        ])?;
        reject_unknown_nested(root, &["identity"], &[
            "vocabulary_id",
            "name_digits",
            "max_name_len",
            "number_separator",
        ])?;
        reject_unknown_nested(root, &["pedigree"], &[
            "default_generations",
            "page_size",
            "max_nodes",
        ])?;
        reject_unknown_nested(root, &["runtime"], &[
            "max_ticks_per_batch",
            "tick_budget_ms",
            "command_queue_capacity",
            "snapshot_autosave_interval_ticks",
            "stats_sample_interval_ticks",
            "publish_interval_ms",
        ])?;

        let ui = UiParams {
            refresh_hz: f64_of(root, &["ui", "refresh_hz"])?,
            layer_refresh_hz: f64_of(root, &["ui", "layer_refresh_hz"])?,
            initial_zoom: ZoomLevel::parse(str_of(root, &["ui", "initial_zoom"])?)?,
            initial_paused: bool_of(root, &["ui", "initial_paused"])?,
            event_page_size: usize_of(root, &["ui", "event_page_size"])?,
            stats_samples: usize_of(root, &["ui", "stats_samples"])?,
            zoom: ZoomPresets {
                global_cells: u32_of(root, &["ui", "zoom", "global_cells"])?,
                region_cells: u32_of(root, &["ui", "zoom", "region_cells"])?,
                habitat_cells: u32_of(root, &["ui", "zoom", "habitat_cells"])?,
                organism_perception_factor: f64_of(
                    root,
                    &["ui", "zoom", "organism_perception_factor"],
                )?,
            },
        };
        let bridge = BridgeParams {
            density_bins: u32_of(root, &["bridge", "density_bins"])?,
            layer_delta_max_ratio: f64_of(root, &["bridge", "layer_delta_max_ratio"])?,
            max_organisms_per_frame: u32_of(root, &["bridge", "max_organisms_per_frame"])?,
            event_query_limit: usize_of(root, &["bridge", "event_query_limit"])?,
        };
        let identity = IdentityParams {
            vocabulary_id: str_of(root, &["identity", "vocabulary_id"])?.to_string(),
            name_digits: u32_of(root, &["identity", "name_digits"])?,
            max_name_len: usize_of(root, &["identity", "max_name_len"])?,
            number_separator: str_of(root, &["identity", "number_separator"])?.to_string(),
        };
        let pedigree = PedigreeParams {
            default_generations: u32_of(root, &["pedigree", "default_generations"])?,
            page_size: usize_of(root, &["pedigree", "page_size"])?,
            max_nodes: usize_of(root, &["pedigree", "max_nodes"])?,
        };
        let runtime = RuntimeParams {
            max_ticks_per_batch: u64_of(root, &["runtime", "max_ticks_per_batch"])?,
            tick_budget_ms: u64_of(root, &["runtime", "tick_budget_ms"])?,
            command_queue_capacity: usize_of(root, &["runtime", "command_queue_capacity"])?,
            snapshot_autosave_interval_ticks: u64_of(
                root,
                &["runtime", "snapshot_autosave_interval_ticks"],
            )?,
            stats_sample_interval_ticks: u64_of(
                root,
                &["runtime", "stats_sample_interval_ticks"],
            )?,
            publish_interval_ms: u64_of(root, &["runtime", "publish_interval_ms"])?,
        };

        let baseline = Self {
            stage1,
            ui,
            bridge,
            identity,
            pedigree,
            runtime,
        };
        baseline.validate()?;
        Ok(baseline)
    }

    /// 参数区间与相互约束校验。未在参数手册冻结的项按「原型默认」处理，
    /// 但仍必须落在文档允许的范围内。
    pub fn validate(&self) -> Result<(), String> {
        let ui = &self.ui;
        if !(ui.refresh_hz > 0.0 && ui.refresh_hz <= 120.0) {
            return Err(format!("ui.refresh_hz 必须在 (0, 120]，当前 {}", ui.refresh_hz));
        }
        if !(ui.layer_refresh_hz > 0.0 && ui.layer_refresh_hz <= 60.0) {
            return Err(format!(
                "ui.layer_refresh_hz 必须在 (0, 60]，当前 {}",
                ui.layer_refresh_hz
            ));
        }
        if ui.event_page_size == 0 || ui.event_page_size > 1000 {
            return Err("ui.event_page_size 必须在 1..=1000".to_string());
        }
        if ui.stats_samples == 0 || ui.stats_samples > 2000 {
            return Err("ui.stats_samples 必须在 1..=2000".to_string());
        }
        let z = &ui.zoom;
        let width = self.stage1.world.map_width;
        if z.global_cells != width {
            return Err(format!(
                "ui.zoom.global_cells 必须等于地图宽度 {width}（VIEW-001 全球视野）"
            ));
        }
        if z.region_cells < 8 || z.region_cells > 64 {
            return Err("ui.zoom.region_cells 必须在 8..=64（VIEW-002 原型默认 32）".to_string());
        }
        if z.habitat_cells < 4 || z.habitat_cells > 16 {
            return Err("ui.zoom.habitat_cells 必须在 4..=16（VIEW-003 生境斑块）".to_string());
        }
        if z.organism_perception_factor <= 0.0 {
            return Err("ui.zoom.organism_perception_factor 必须为正".to_string());
        }
        let b = &self.bridge;
        if b.density_bins == 0 || width % b.density_bins != 0 {
            return Err(format!(
                "bridge.density_bins 必须整除地图宽度 {width}，当前 {}",
                b.density_bins
            ));
        }
        if !(b.layer_delta_max_ratio > 0.0 && b.layer_delta_max_ratio <= 1.0) {
            return Err("bridge.layer_delta_max_ratio 必须在 (0, 1]".to_string());
        }
        if b.max_organisms_per_frame == 0 {
            return Err("bridge.max_organisms_per_frame 必须 ≥ 1".to_string());
        }
        if b.event_query_limit == 0 {
            return Err("bridge.event_query_limit 必须 ≥ 1".to_string());
        }
        let id = &self.identity;
        if id.vocabulary_id != cv_world::identity::DEFAULT_VOCABULARY_ID {
            return Err(format!(
                "identity.vocabulary_id = `{}`，代码内词表为 `{}`；二者必须一致",
                id.vocabulary_id,
                cv_world::identity::DEFAULT_VOCABULARY_ID
            ));
        }
        if id.name_digits == 0 || id.name_digits > 8 {
            return Err("identity.name_digits 必须在 1..=8".to_string());
        }
        if id.max_name_len < 2 || id.max_name_len > 128 {
            return Err("identity.max_name_len 必须在 2..=128".to_string());
        }
        let p = &self.pedigree;
        if p.default_generations == 0 {
            return Err("pedigree.default_generations 必须 ≥ 1".to_string());
        }
        if p.page_size == 0 || p.page_size > p.max_nodes {
            return Err("pedigree.page_size 必须在 1..=max_nodes".to_string());
        }
        let r = &self.runtime;
        if r.max_ticks_per_batch == 0 {
            return Err("runtime.max_ticks_per_batch 必须 ≥ 1".to_string());
        }
        if r.tick_budget_ms == 0 || r.tick_budget_ms > 1000 {
            return Err("runtime.tick_budget_ms 必须在 1..=1000".to_string());
        }
        if r.command_queue_capacity == 0 {
            return Err("runtime.command_queue_capacity 必须 ≥ 1".to_string());
        }
        if r.stats_sample_interval_ticks == 0 {
            return Err("runtime.stats_sample_interval_ticks 必须 ≥ 1".to_string());
        }
        if r.publish_interval_ms == 0 {
            return Err("runtime.publish_interval_ms 必须 ≥ 1".to_string());
        }
        Ok(())
    }
}

fn usize_of(root: &serde_json::Map<String, Value>, path: &[&str]) -> Result<usize, String> {
    let v = navigate(root, path)?
        .as_u64()
        .ok_or_else(|| format!("配置键 `{}` 不是无符号整数", path.join(".")))?;
    usize::try_from(v).map_err(|_| format!("配置键 `{}` 超出 usize 范围", path.join(".")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAGE2: &str = include_str!("../../../config/stage2_baseline.json");
    const STAGE1: &str = include_str!("../../../config/stage1_baseline.json");

    #[test]
    fn stage2_defaults_match_repository_baseline() {
        // 代码默认值 == 基线文件，是本阶段「不得散落硬编码」的机器断言。
        let parsed = Stage2Baseline::from_json(STAGE2).expect("Stage 2 基线必须可解析");
        assert_eq!(parsed, Stage2Baseline::default());
    }

    #[test]
    fn stage2_stage1_sections_match_stage1_baseline() {
        let s2 = Stage2Baseline::from_json(STAGE2).unwrap();
        let s1 = Stage1Baseline::from_json(STAGE1).unwrap();
        assert_eq!(s2.stage1, s1);
    }

    #[test]
    fn rejects_unknown_root_section() {
        let broken = STAGE2.replace("\"ui\": {", "\"ui_typo\": {");
        let err = Stage2Baseline::from_json(&broken).unwrap_err();
        assert!(err.contains("未知键"), "实际错误: {err}");
    }

    #[test]
    fn rejects_unknown_nested_key() {
        let broken = STAGE2.replace("\"refresh_hz\": 10.0", "\"refresh_hzz\": 10.0");
        let err = Stage2Baseline::from_json(&broken).unwrap_err();
        assert!(err.contains("ui 存在未知键"), "实际错误: {err}");
    }

    #[test]
    fn rejects_missing_section() {
        let broken = STAGE2.replace("\"pedigree\": {", "\"pedigree_missing\": {");
        let err = Stage2Baseline::from_json(&broken).unwrap_err();
        assert!(err.contains("pedigree"), "实际错误: {err}");
    }

    #[test]
    fn rejects_out_of_range_habitat_zoom() {
        let broken = STAGE2.replace("\"habitat_cells\": 12", "\"habitat_cells\": 20");
        let err = Stage2Baseline::from_json(&broken).unwrap_err();
        assert!(err.contains("habitat_cells"), "实际错误: {err}");
    }

    #[test]
    fn rejects_global_zoom_not_matching_map_width() {
        let broken = STAGE2.replace("\"global_cells\": 128", "\"global_cells\": 96");
        let err = Stage2Baseline::from_json(&broken).unwrap_err();
        assert!(err.contains("global_cells"), "实际错误: {err}");
    }

    #[test]
    fn rejects_unknown_vocabulary_id() {
        let broken = STAGE2.replace("\"cv-default-v1\"", "\"cv-other-v9\"");
        let err = Stage2Baseline::from_json(&broken).unwrap_err();
        assert!(err.contains("vocabulary_id"), "实际错误: {err}");
    }
}
