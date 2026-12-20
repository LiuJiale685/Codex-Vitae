//! R1 六阶段漏斗窗口（`reproduction_r1` 段）。
//!
//! 口径：
//! - 窗口长度 `window_ticks`（默认 1440 = 1 模拟日），窗口结束提交到
//!   `last_completed_window`，进行中的窗口可查询；
//! - `sample_size` 小于 `min_sample_size` 时覆盖度为 `insufficient_sample`，
//!   前端与报告必须显示「样本不足」而不是 0；
//! - 第 6 阶段用「出生 Tick + 成熟后再次繁殖」计数，不做全历史扫描；
//! - 普通失败只计数，不写事件。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{FailureReason, ReproductionStats};

/// 窗口覆盖度。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FunnelCoverage {
    #[default]
    Complete,
    InsufficientSample,
    Partial,
}

impl FunnelCoverage {
    pub fn as_str(self) -> &'static str {
        match self {
            FunnelCoverage::Complete => "complete",
            FunnelCoverage::InsufficientSample => "insufficient_sample",
            FunnelCoverage::Partial => "partial",
        }
    }
}

/// 卵生分账。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct OviparityStats {
    pub laid: u64,
    pub hatched: u64,
    pub hatch_fail_temperature: u64,
    pub hatch_fail_moisture: u64,
    pub hatch_fail_unfertilized: u64,
    pub hatch_fail_lost: u64,
}

/// 胎生分账。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ViviparityStats {
    pub pregnancies: u64,
    pub delivered: u64,
    pub gestation_fail_energy: u64,
    pub gestation_fail_health: u64,
    pub gestation_fail_disaster: u64,
}

/// R1 漏斗窗口。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct FunnelWindow {
    pub window_start_tick: u64,
    pub window_end_tick: u64,
    /// 窗口内参与繁殖判定的个体样本量。
    pub sample_size: u64,
    pub contact: u64,
    pub eligible: u64,
    pub accepted: u64,
    pub fertilized: u64,
    pub viable_offspring: u64,
    pub reproductive_offspring: u64,
    pub failures: BTreeMap<FailureReason, u64>,
    pub oviparity: OviparityStats,
    pub viviparity: ViviparityStats,
    /// 生产者孢子/种子口径，不与动物模式合并。
    pub external_seed: u64,
    pub coverage: FunnelCoverage,
}

impl FunnelWindow {
    pub fn new(start_tick: u64, window_ticks: u64) -> Self {
        Self {
            window_start_tick: start_tick,
            window_end_tick: start_tick + window_ticks.max(1),
            sample_size: 0,
            contact: 0,
            eligible: 0,
            accepted: 0,
            fertilized: 0,
            viable_offspring: 0,
            reproductive_offspring: 0,
            failures: BTreeMap::new(),
            oviparity: OviparityStats::default(),
            viviparity: ViviparityStats::default(),
            external_seed: 0,
            coverage: FunnelCoverage::Complete,
        }
    }

    /// 累计本 Tick 的繁殖统计。
    pub fn record_tick(&mut self, stats: &ReproductionStats) {
        self.sample_size += stats.considered;
        self.contact += stats.funnel.potential_contacts;
        self.eligible += stats.funnel.eligible;
        self.accepted += stats.funnel.accepted;
        self.fertilized += stats.funnel.conceived;
        self.viable_offspring += stats.funnel.born;
        self.reproductive_offspring += stats.matured_and_reproduced;
        for reason in FailureReason::all() {
            if let Some(n) = stats.failures.get(reason.as_str()) {
                *self.failures.entry(reason).or_insert(0) += *n;
            }
        }
    }

    pub fn finish(&mut self, min_sample_size: u64) {
        self.coverage = if self.sample_size < min_sample_size {
            FunnelCoverage::InsufficientSample
        } else {
            FunnelCoverage::Complete
        };
    }

    pub fn state_hash(&self) -> u64 {
        let mut h = cv_core::hash::StableHasher::new().domain("cv.funnel.window.v1");
        h.write_u64(self.window_start_tick);
        h.write_u64(self.window_end_tick);
        h.write_u64(self.sample_size);
        for v in [
            self.contact,
            self.eligible,
            self.accepted,
            self.fertilized,
            self.viable_offspring,
            self.reproductive_offspring,
            self.external_seed,
        ] {
            h.write_u64(v);
        }
        for reason in FailureReason::all() {
            h.write_u64(self.failures.get(&reason).copied().unwrap_or(0));
        }
        let o = &self.oviparity;
        for v in [
            o.laid,
            o.hatched,
            o.hatch_fail_temperature,
            o.hatch_fail_moisture,
            o.hatch_fail_unfertilized,
            o.hatch_fail_lost,
        ] {
            h.write_u64(v);
        }
        let v = &self.viviparity;
        for n in [
            v.pregnancies,
            v.delivered,
            v.gestation_fail_energy,
            v.gestation_fail_health,
            v.gestation_fail_disaster,
        ] {
            h.write_u64(n);
        }
        h.write_byte(match self.coverage {
            FunnelCoverage::Complete => 0,
            FunnelCoverage::InsufficientSample => 1,
            FunnelCoverage::Partial => 2,
        });
        h.finish()
    }
}
