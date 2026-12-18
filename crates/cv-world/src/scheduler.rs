//! Tick 调度器（PRD §3.2、机制规格书 §1）。
//!
//! 规则（不得违反）：
//! - `1 Tick = 1 模拟分钟`，固定不变。
//! - 暂停时不推进；单步严格推进 1 Tick。
//! - 时间倍率属于**运行控制层**，只影响 UI 每帧请求推进多少个 Tick，
//!   不改变模拟规则、不改变事件顺序、不进入 `WorldConfig`。
//! - 同一状态下的事件顺序完全确定：固定阶段顺序 + 固定实体遍历顺序（按 ID 升序）。
//!
//! `1x = 60 Tick/s`、`100x = 6000 Tick/s` 是目标吞吐，不是硬编码步长；
//! 调度器只负责“推进多少个 Tick”，如何在真实时间里分摊由调用方决定。

use serde::{Deserialize, Serialize};

/// Tick 阶段顺序。Stage 0 只执行被动阶段，但顺序在此冻结，
/// 后续阶段只能往里插入明确的子阶段，不得重排既有顺序。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TickPhase {
    /// 世界时间推进、日历更新。
    TickBegin,
    /// 环境被动更新（Stage 0：空实现，仅占位）。
    Environment,
    /// 生命被动更新（Stage 0：空实现，仅占位）。
    Life,
    /// 生态结算（Stage 0：空实现）。
    Ecology,
    /// 事件聚合与快照提交。
    TickEnd,
}

impl TickPhase {
    pub const ALL: [TickPhase; 5] = [
        TickPhase::TickBegin,
        TickPhase::Environment,
        TickPhase::Life,
        TickPhase::Ecology,
        TickPhase::TickEnd,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            TickPhase::TickBegin => "tick_begin",
            TickPhase::Environment => "environment",
            TickPhase::Life => "life",
            TickPhase::Ecology => "ecology",
            TickPhase::TickEnd => "tick_end",
        }
    }
}

/// 运行控制状态。**不参与模拟结果**，可随时改变。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunControl {
    /// 是否暂停。
    pub paused: bool,
    /// 时间倍率（1x / 10x / 100x）。仅影响每帧请求的 Tick 数。
    pub speed_multiplier: f64,
}

impl Default for RunControl {
    fn default() -> Self {
        Self {
            paused: false,
            speed_multiplier: 1.0,
        }
    }
}

impl RunControl {
    pub fn pause(&mut self) {
        self.paused = true;
    }

    pub fn resume(&mut self) {
        self.paused = false;
    }

    /// 设置倍率。只允许正有限值；不合法时保持原值。
    pub fn set_speed(&mut self, multiplier: f64) -> Result<(), String> {
        if !multiplier.is_finite() || multiplier < 0.0 {
            return Err(format!("非法时间倍率 {multiplier}"));
        }
        self.speed_multiplier = multiplier;
        Ok(())
    }

    /// 给定真实时间步长（秒），折算应推进的 Tick 数。
    ///
    /// 基准：1x 时每秒 60 Tick。倍率只缩放这个数量。
    pub fn ticks_for_frame(&self, frame_seconds: f64) -> u64 {
        if self.paused || frame_seconds <= 0.0 {
            return 0;
        }
        let ticks = (60.0 * self.speed_multiplier * frame_seconds).floor();
        if ticks.is_finite() && ticks > 0.0 {
            ticks as u64
        } else {
            0
        }
    }
}

/// 调度器推进结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdvanceOutcome {
    /// 本次起点 Tick。
    pub start_tick: u64,
    /// 本次终点 Tick（已推进后的当前 Tick）。
    pub end_tick: u64,
    /// 实际推进的 Tick 数。
    pub advanced: u64,
    /// 是否因暂停而未推进。
    pub skipped_due_to_pause: bool,
}

impl AdvanceOutcome {
    pub fn did_advance(&self) -> bool {
        self.advanced > 0
    }
}

/// Tick 调度器。
///
/// 不持有世界状态，只负责“要不要推进、推进多少”以及阶段编排的调用次序。
/// 真正的状态推进由 `World` 实现，避免调度器与数据模型互相依赖。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TickScheduler {
    control: RunControl,
    /// 累计推进的 Tick 数（等于世界当前 Tick，冗余保存便于校验）。
    advanced_total: u64,
}

impl Default for TickScheduler {
    fn default() -> Self {
        Self::new()
    }
}

impl TickScheduler {
    pub fn new() -> Self {
        Self {
            control: RunControl::default(),
            advanced_total: 0,
        }
    }

    pub fn control(&self) -> &RunControl {
        &self.control
    }

    pub fn control_mut(&mut self) -> &mut RunControl {
        &mut self.control
    }

    pub fn is_paused(&self) -> bool {
        self.control.paused
    }

    pub fn advanced_total(&self) -> u64 {
        self.advanced_total
    }

    /// 单步推进 1 Tick。忽略暂停状态（这是“强制单步”语义）。
    pub fn step_once<F>(&mut self, mut tick_fn: F) -> AdvanceOutcome
    where
        F: FnMut(u64),
    {
        let start = self.advanced_total;
        tick_fn(start);
        self.advanced_total = start + 1;
        AdvanceOutcome {
            start_tick: start,
            end_tick: self.advanced_total,
            advanced: 1,
            skipped_due_to_pause: false,
        }
    }

    /// 连续推进 `ticks` 个 Tick。暂停时直接返回，不推进也不报错。
    pub fn advance<F>(&mut self, ticks: u64, mut tick_fn: F) -> AdvanceOutcome
    where
        F: FnMut(u64),
    {
        let start = self.advanced_total;
        if self.control.paused || ticks == 0 {
            return AdvanceOutcome {
                start_tick: start,
                end_tick: start,
                advanced: 0,
                skipped_due_to_pause: self.control.paused && ticks > 0,
            };
        }
        for offset in 0..ticks {
            tick_fn(start + offset);
        }
        self.advanced_total = start + ticks;
        AdvanceOutcome {
            start_tick: start,
            end_tick: self.advanced_total,
            advanced: ticks,
            skipped_due_to_pause: false,
        }
    }

    /// 恢复调度器计数（快照加载后调用）。
    pub fn restore_counter(&mut self, tick: u64) {
        self.advanced_total = tick;
    }

    /// 模拟日历视图。
    pub fn calendar(&self, time: &cv_core::TimeProfile) -> cv_core::CalendarProfile {
        cv_core::CalendarProfile::from_tick(self.advanced_total, time)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paused_does_not_advance() {
        let mut scheduler = TickScheduler::new();
        scheduler.control_mut().pause();
        let outcome = scheduler.advance(10, |_| panic!("暂停时不应调用推进回调"));
        assert_eq!(outcome.advanced, 0);
        assert!(outcome.skipped_due_to_pause);
        assert_eq!(scheduler.advanced_total(), 0);
    }

    #[test]
    fn step_once_is_exactly_one() {
        let mut scheduler = TickScheduler::new();
        let mut observed = Vec::new();
        scheduler.step_once(|t| observed.push(t));
        assert_eq!(observed, vec![0]);
        assert_eq!(scheduler.advanced_total(), 1);
    }

    #[test]
    fn continuous_advance_hits_every_tick_in_order() {
        let mut scheduler = TickScheduler::new();
        let mut observed = Vec::new();
        scheduler.advance(5, |t| observed.push(t));
        assert_eq!(observed, vec![0, 1, 2, 3, 4]);
        assert_eq!(scheduler.advanced_total(), 5);
    }

    #[test]
    fn resume_continues_from_where_it_stopped() {
        let mut scheduler = TickScheduler::new();
        scheduler.advance(3, |_| {});
        scheduler.control_mut().pause();
        scheduler.advance(3, |_| {});
        scheduler.control_mut().resume();
        let mut observed = Vec::new();
        scheduler.advance(2, |t| observed.push(t));
        assert_eq!(observed, vec![3, 4]);
        assert_eq!(scheduler.advanced_total(), 5);
    }

    #[test]
    fn speed_multiplier_only_affects_frames() {
        let mut control = RunControl::default();
        control.set_speed(100.0).unwrap();
        assert_eq!(control.ticks_for_frame(1.0), 6000);
        control.set_speed(1.0).unwrap();
        assert_eq!(control.ticks_for_frame(1.0), 60);
        control.pause();
        assert_eq!(control.ticks_for_frame(1.0), 0);
        assert!(control.set_speed(-1.0).is_err());
    }

    #[test]
    fn zero_ticks_is_noop() {
        let mut scheduler = TickScheduler::new();
        let outcome = scheduler.advance(0, |_| panic!("不应调用"));
        assert_eq!(outcome.advanced, 0);
        assert!(!outcome.skipped_due_to_pause);
    }

    #[test]
    fn phase_order_is_frozen() {
        // 顺序变更会破坏事件确定性，这里以断言锁死。
        assert_eq!(
            TickPhase::ALL,
            [
                TickPhase::TickBegin,
                TickPhase::Environment,
                TickPhase::Life,
                TickPhase::Ecology,
                TickPhase::TickEnd
            ]
        );
    }
}
