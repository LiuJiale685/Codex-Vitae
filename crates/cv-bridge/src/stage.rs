//! 世界阶段栏（PRD §6.2「世界阶段栏 P1 基础」、CAL-002）。
//!
//! 口径（不得放宽）：
//! - 世界年龄用**模拟日**（1 模拟日 = 1440 Tick，CAL-001）。
//! - 模拟年**未校准**：`sim_days_per_year = None` 时显示 `not_calibrated`，
//!   绝不编造“1 模拟年 = N 天”。
//! - 初始生命是 `founder / introduced / generated` 预设生态起点；
//!   不伪称生命起源、化学演化或纪元历史。
//! - 纪元与里程碑属 Stage 5B，这里显式 `not_implemented`。

use cv_world::archive::OriginType;
use cv_world::world::World;
use serde::{Deserialize, Serialize};

/// 世界阶段信息。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StageInfo {
    pub tick: u64,
    /// 已流逝模拟日（派生值，不持久化）。
    pub sim_days: f64,
    /// 已流逝模拟小时（= day 的小数部分 × 24，便于阅读）。
    pub sim_hours: f64,
    /// 模拟年：`None` 表示 CAL-002 未校准。
    pub sim_years: Option<f64>,
    /// 模拟年的显示口径：`not_calibrated` / `derived`。
    pub sim_year_status: String,
    /// 年龄展示文本，例如 `12.4 模拟日（模拟年：未校准）`。
    pub age_display: String,
    /// 起点来源：`founder/introduced` 预设生态。
    pub origin_label: String,
    pub founders: u64,
    pub introduced: u64,
    pub generated: u64,
    pub offspring: u64,
    /// 当前纪元：Stage 2 不实现，固定 `not_implemented`。
    pub era_status: String,
    pub era_note: String,
    /// 最近里程碑：Stage 2 不实现。
    pub milestone_status: String,
    /// 世界日历说明（来自 `CalendarProfile.note`，不映射地球年代）。
    pub calendar_note: String,
}

/// 构建阶段栏。
pub fn stage_info(world: &World) -> StageInfo {
    let calendar = world.config().calendar_at(world.tick());
    let sim_year_status = if calendar.elapsed_sim_years.is_some() {
        "derived"
    } else {
        "not_calibrated"
    };
    let age_display = match calendar.elapsed_sim_years {
        Some(years) => format!("{:.1} 模拟日（≈{:.2} 模拟年）", calendar.elapsed_sim_days, years),
        None => format!(
            "{:.1} 模拟日（模拟年：未校准，CAL-002）",
            calendar.elapsed_sim_days
        ),
    };

    let mut founders = 0u64;
    let mut introduced = 0u64;
    let mut generated = 0u64;
    let mut offspring = 0u64;
    for record in world.archive().birth_records() {
        match record.origin_type {
            OriginType::Founder => founders += 1,
            OriginType::Introduced => introduced += 1,
            OriginType::Generated => generated += 1,
            OriginType::Offspring => offspring += 1,
        }
    }

    StageInfo {
        tick: world.tick(),
        sim_days: calendar.elapsed_sim_days,
        sim_hours: calendar.elapsed_sim_days.fract() * 24.0,
        sim_years: calendar.elapsed_sim_years,
        sim_year_status: sim_year_status.to_string(),
        age_display,
        origin_label: "预设生态起点（founder/introduced），不表示生命起源".to_string(),
        founders,
        introduced,
        generated,
        offspring,
        era_status: "not_implemented".to_string(),
        era_note: "六大功能纪元与里程碑评估属 Stage 5B；本阶段不判定、不展示伪纪元".to_string(),
        milestone_status: "not_implemented".to_string(),
        calendar_note: calendar.note,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cv_core::WorldConfig;
    use cv_world::world::WorldBuildOptions;

    #[test]
    fn age_is_sim_days_and_year_is_uncalibrated() {
        let mut world = World::build(
            WorldBuildOptions::new(WorldConfig::new(12345)).with_initial_population(20),
        )
        .unwrap();
        world.advance(2880); // 2 个模拟日
        let info = stage_info(&world);
        assert!((info.sim_days - 2.0).abs() < 1e-9);
        assert_eq!(info.sim_year_status, "not_calibrated");
        assert!(info.sim_years.is_none());
        assert!(info.age_display.contains("未校准"));
        assert_eq!(info.origin_label.contains("founder"), true);
        assert_eq!(info.era_status, "not_implemented");
        // 播种按原型配比分配，实际播下的 founders 数量由配比取整决定，
        // 这里只断言「起点来源统计与档案总数一致」，不假设播下 20 个。
        assert!(info.founders > 0);
        assert_eq!(
            info.founders + info.introduced + info.generated + info.offspring,
            world.archive().birth_count() as u64
        );
    }
}
