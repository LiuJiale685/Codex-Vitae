//! 双账本：元素账（C/N/P）与能量账（ADR-0011、LEDGER-001~006）。
//!
//! 口径统一定义为：
//!
//! ```text
//! residual = (期末库存 + 累计耗散 + 累计迁出)
//!          − (期初库存 + 累计外部输入 + 累计内部生成)
//! relative = abs(residual) / max(abs(total_input), abs(total_initial), eps)
//! ```
//!
//! 其中：
//! - **耗散**（`dissipation`）只对能量账有意义（呼吸 + 死亡耗散）。
//! - **迁出**（`outflow`）为离开系统的量，Stage 1 恒为 0。
//! - **外部输入**（`external_input`）只允许来自显式开启的 `safety_net`。
//! - **内部生成**（`internal_generation`）为内部转移产生的量，Stage 1 恒为 0；
//!   呼吸、矿化属于内部转移，不改总量，因此不计入此栏。
//!
//! 呼吸与矿化的记账方式：活体 `element_c` → `atmosphere.co2_c`。
//! 两者都在「期末库存」里，所以净值不变，残差为 0 是正确结果，而不是巧合。

use serde::{Deserialize, Serialize};

/// 账本门禁策略（`config/stage1_baseline.md` §8）。
///
/// 阈值与 epsilon 必须由配置提供并进入世界状态，否则「改了基线阈值」
/// 不会改变门禁结论，报告与配置会各说各话。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LedgerPolicy {
    /// 相对残差阈值（LEDGER-001~004）。
    pub relative_residual_threshold: f64,
    /// 相对残差分母的下限，避免 0/0。
    pub epsilon: f64,
    /// 是否在每个 Tick 检查负资源池并立即中止（LEDGER-006）。
    pub check_negative_pools_every_tick: bool,
}

impl Default for LedgerPolicy {
    fn default() -> Self {
        Self {
            relative_residual_threshold: 1e-6,
            epsilon: 1e-12,
            check_negative_pools_every_tick: true,
        }
    }
}

impl LedgerPolicy {
    pub fn validate(&self) -> Result<(), String> {
        if !(self.relative_residual_threshold > 0.0 && self.relative_residual_threshold.is_finite())
        {
            return Err("ledger.relative_residual_threshold 必须为正有限值".to_string());
        }
        if !(self.epsilon > 0.0 && self.epsilon.is_finite()) {
            return Err("ledger.epsilon 必须为正有限值".to_string());
        }
        Ok(())
    }
}

/// C/N/P 三元素分账。
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct ElementTotals {
    pub c: f64,
    pub n: f64,
    pub p: f64,
}

impl ElementTotals {
    pub fn new(c: f64, n: f64, p: f64) -> Self {
        Self { c, n, p }
    }

    pub fn add(&mut self, other: &ElementTotals) {
        self.c += other.c;
        self.n += other.n;
        self.p += other.p;
    }
}

/// 单类量的账本结算结果。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AccountBalance {
    pub initial: f64,
    pub current: f64,
    pub dissipation: f64,
    pub outflow: f64,
    pub external_input: f64,
    pub internal_generation: f64,
    pub residual: f64,
    pub relative_residual: f64,
}

impl AccountBalance {
    /// 按统一口径结算。
    pub fn settle(
        initial: f64,
        current: f64,
        dissipation: f64,
        outflow: f64,
        external_input: f64,
        internal_generation: f64,
        epsilon: f64,
    ) -> Self {
        let residual = (current + dissipation + outflow)
            - (initial + external_input + internal_generation);
        let denominator = initial
            .abs()
            .max((external_input + internal_generation + initial).abs())
            .max(epsilon);
        Self {
            initial,
            current,
            dissipation,
            outflow,
            external_input,
            internal_generation,
            residual,
            relative_residual: residual.abs() / denominator,
        }
    }
}

/// 元素账本流水（C/N/P 各一条）。
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ElementLedger {
    pub initial: ElementTotals,
    /// 外部输入（只允许来自安全网，完全显式）。
    pub external_input: ElementTotals,
    /// 迁出系统（Stage 1 恒为 0）。
    pub outflow: ElementTotals,
    /// 内部生成（Stage 1 恒为 0，呼吸/矿化是转移而非生成）。
    pub internal_generation: ElementTotals,
    /// 当前全部池的合计。
    pub current: ElementTotals,
}

impl ElementLedger {
    pub fn new(initial: ElementTotals) -> Self {
        Self {
            initial,
            external_input: ElementTotals::default(),
            outflow: ElementTotals::default(),
            internal_generation: ElementTotals::default(),
            current: initial,
        }
    }

    /// 每 Tick 末重算 `current`（各池合计）。不做增量记账，避免漏项。
    pub fn update_current(&mut self, current: ElementTotals) {
        self.current = current;
    }

    pub fn record_external_input(&mut self, delta: &ElementTotals) {
        debug_assert!(delta.c >= 0.0 && delta.n >= 0.0 && delta.p >= 0.0);
        self.external_input.add(delta);
    }

    pub fn record_outflow(&mut self, delta: &ElementTotals) {
        debug_assert!(delta.c >= 0.0 && delta.n >= 0.0 && delta.p >= 0.0);
        self.outflow.add(delta);
    }

    /// 按统一口径结算出三条残差。
    pub fn settle(&self, epsilon: f64) -> ElementLedgerBalance {
        let c = AccountBalance::settle(
            self.initial.c,
            self.current.c,
            0.0,
            self.outflow.c,
            self.external_input.c,
            self.internal_generation.c,
            epsilon,
        );
        let n = AccountBalance::settle(
            self.initial.n,
            self.current.n,
            0.0,
            self.outflow.n,
            self.external_input.n,
            self.internal_generation.n,
            epsilon,
        );
        let p = AccountBalance::settle(
            self.initial.p,
            self.current.p,
            0.0,
            self.outflow.p,
            self.external_input.p,
            self.internal_generation.p,
            epsilon,
        );
        ElementLedgerBalance { c, n, p }
    }
}

/// 元素账结算结果。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ElementLedgerBalance {
    pub c: AccountBalance,
    pub n: AccountBalance,
    pub p: AccountBalance,
}

impl ElementLedgerBalance {
    pub fn max_relative_residual(&self) -> f64 {
        self.c
            .relative_residual
            .max(self.n.relative_residual)
            .max(self.p.relative_residual)
    }

    /// LEDGER-002/003/004 判据。
    pub fn all_within(&self, threshold: f64) -> bool {
        self.c.relative_residual <= threshold
            && self.n.relative_residual <= threshold
            && self.p.relative_residual <= threshold
    }
}

/// 能量账本。
///
/// 能量池只有两个：活体 `energy_reserve` 与累计 `metabolic_dissipation`。
/// 呼吸把储备搬到耗散，净值不变；因此 `current + dissipation` 才是可比的「期末总量」。
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct EnergyLedger {
    pub initial: f64,
    /// 累计耗散（呼吸 + 死亡）不可回收。
    pub dissipation: f64,
    pub outflow: f64,
    pub external_input: f64,
    pub internal_generation: f64,
    /// 当前活体能量储备总量。
    pub current: f64,
}

impl EnergyLedger {
    pub fn new(initial: f64) -> Self {
        Self {
            initial,
            dissipation: 0.0,
            outflow: 0.0,
            external_input: 0.0,
            internal_generation: 0.0,
            current: initial,
        }
    }

    pub fn update_current(&mut self, current: f64) {
        self.current = current;
    }

    pub fn record_dissipation(&mut self, amount: f64) {
        debug_assert!(amount >= 0.0 && amount.is_finite());
        self.dissipation += amount;
    }

    pub fn record_external_input(&mut self, amount: f64) {
        debug_assert!(amount >= 0.0 && amount.is_finite());
        self.external_input += amount;
    }

    pub fn settle(&self, epsilon: f64) -> AccountBalance {
        AccountBalance::settle(
            self.initial,
            self.current,
            self.dissipation,
            self.outflow,
            self.external_input,
            self.internal_generation,
            epsilon,
        )
    }
}

/// 水量账本（LEDGER-005，与 C/N/P/能量分账）。
///
/// 水没有「耗散」概念：蒸发是内部迁移（土壤/地表 → 大气水汽），
/// 因此 `dissipation` 恒为 0；只有边界交换才登记外部输入/迁出。
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct WaterLedger {
    pub initial: f64,
    pub current: f64,
    pub outflow: f64,
    pub external_input: f64,
    pub internal_generation: f64,
}

impl WaterLedger {
    pub fn new(initial: f64) -> Self {
        Self {
            initial,
            current: initial,
            outflow: 0.0,
            external_input: 0.0,
            internal_generation: 0.0,
        }
    }

    pub fn update_current(&mut self, current: f64) {
        self.current = current;
    }

    pub fn record_external_input(&mut self, amount: f64) {
        debug_assert!(amount >= 0.0 && amount.is_finite());
        self.external_input += amount;
    }

    pub fn record_outflow(&mut self, amount: f64) {
        debug_assert!(amount >= 0.0 && amount.is_finite());
        self.outflow += amount;
    }

    pub fn settle(&self, epsilon: f64) -> AccountBalance {
        AccountBalance::settle(
            self.initial,
            self.current,
            0.0,
            self.outflow,
            self.external_input,
            self.internal_generation,
            epsilon,
        )
    }
}

/// 账本总成：把元素账与能量账绑在一起，并统一结算。
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Ledger {
    pub elements: ElementLedger,
    pub energy: EnergyLedger,
    /// 水量账（Stage 3，LEDGER-005）。
    #[serde(default)]
    pub water: WaterLedger,
    /// 任一资源池出现负值的累计次数（LEDGER-006）。
    pub negative_pool_events: u64,
}

impl Ledger {
    pub fn new(elements: ElementTotals, energy: f64) -> Self {
        Self {
            elements: ElementLedger::new(elements),
            energy: EnergyLedger::new(energy),
            water: WaterLedger::default(),
            negative_pool_events: 0,
        }
    }

    /// 结算全部门类。
    pub fn settle(&self, epsilon: f64) -> LedgerBalance {
        LedgerBalance {
            elements: self.elements.settle(epsilon),
            energy: self.energy.settle(epsilon),
            water: self.water.settle(epsilon),
            negative_pool_events: self.negative_pool_events,
        }
    }
}

/// 全部门类的结算结果（报告与门禁使用）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LedgerBalance {
    pub elements: ElementLedgerBalance,
    pub energy: AccountBalance,
    pub water: AccountBalance,
    pub negative_pool_events: u64,
}

impl LedgerBalance {
    /// LEDGER-001~006 合并判据。
    pub fn passes(&self, threshold: f64) -> bool {
        self.elements.all_within(threshold)
            && self.energy.relative_residual <= threshold
            && self.water.relative_residual <= threshold
            && self.negative_pool_events == 0
    }

    /// 五类量的相对残差（E/C/N/P/W），供报告原样输出。
    pub fn relative_residuals(&self) -> [(&'static str, f64); 5] {
        [
            ("energy", self.energy.relative_residual),
            ("carbon", self.elements.c.relative_residual),
            ("nitrogen", self.elements.n.relative_residual),
            ("phosphorus", self.elements.p.relative_residual),
            ("water", self.water.relative_residual),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f64 = 1e-12;

    #[test]
    fn perfect_closure_has_zero_residual() {
        let ledger = ElementLedger::new(ElementTotals::new(1000.0, 100.0, 10.0));
        let b = ledger.settle(EPS);
        assert_eq!(b.c.residual, 0.0);
        assert_eq!(b.n.residual, 0.0);
        assert_eq!(b.p.residual, 0.0);
        assert!(b.all_within(1e-6));
    }

    #[test]
    fn external_input_is_credited() {
        let mut ledger = ElementLedger::new(ElementTotals::new(1000.0, 100.0, 10.0));
        ledger.record_external_input(&ElementTotals::new(50.0, 5.0, 0.5));
        // 若期末库存没有相应增加，残差应为 -50。
        let b = ledger.settle(EPS);
        assert!((b.c.residual + 50.0).abs() < 1e-9);
        assert!((b.c.relative_residual - 50.0 / 1050.0).abs() < 1e-12);

        // 期末库存同步增加后，残差归零。
        ledger.update_current(ElementTotals::new(1050.0, 105.0, 10.5));
        let b = ledger.settle(EPS);
        assert!(b.all_within(1e-9));
    }

    #[test]
    fn leak_is_detected() {
        let mut ledger = ElementLedger::new(ElementTotals::new(1000.0, 100.0, 10.0));
        ledger.update_current(ElementTotals::new(999.0, 100.0, 10.0));
        let b = ledger.settle(EPS);
        assert!(!b.all_within(1e-6));
        assert!((b.c.residual + 1.0).abs() < 1e-9);
    }

    #[test]
    fn energy_dissipation_is_internal_transfer() {
        // 100 储备 → 呼吸 30 → 耗散 30，期末储备 70。净值为 0。
        let mut ledger = EnergyLedger::new(100.0);
        ledger.record_dissipation(30.0);
        ledger.update_current(70.0);
        let b = ledger.settle(EPS);
        assert!(b.residual.abs() < 1e-12);
        assert!(b.relative_residual <= 1e-6);
    }

    #[test]
    fn zero_baseline_uses_epsilon_denominator() {
        let b = AccountBalance::settle(0.0, 0.0, 0.0, 0.0, 0.0, 0.0, EPS);
        assert_eq!(b.relative_residual, 0.0);
    }

    #[test]
    fn full_ledger_passes_when_closed() {
        let ledger = Ledger::new(ElementTotals::new(1000.0, 100.0, 10.0), 500.0);
        let b = ledger.settle(EPS);
        assert!(b.passes(1e-6));
        assert_eq!(b.negative_pool_events, 0);
        let residuals = b.relative_residuals();
        assert_eq!(residuals.len(), 5);
        assert!(residuals.iter().all(|(_, r)| *r == 0.0));
    }
}
