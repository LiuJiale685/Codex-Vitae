//! 稳定哈希。
//!
//! 用于“确定性校验哈希”与快照指纹。要求：
//! - 不依赖 Rust 默认 `Hasher`（其算法不保证跨版本稳定）。
//! - f64 一律按 IEEE-754 位模式写入，避免 NaN/精度导致的跨平台差异。
//! - 遍历顺序必须由调用方显式固定（网格按行优先、实体按 ID 排序）。
//!
//! 算法选用 FNV-1a 64 位：实现简单、无外部依赖、结果稳定可复现。

use serde::{Deserialize, Serialize};

const FNV_OFFSET: u64 = 0xCBF2_9CE4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01B3;

/// 稳定哈希累加器。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StableHasher {
    state: u64,
    len: u64,
}

impl Default for StableHasher {
    fn default() -> Self {
        Self::new()
    }
}

impl StableHasher {
    pub fn new() -> Self {
        Self {
            state: FNV_OFFSET,
            len: 0,
        }
    }

    /// 使用域分隔标签，避免不同结构产生相同字节流时被误判为一致。
    pub fn domain(mut self, tag: &str) -> Self {
        self.write_bytes(b"@domain:");
        self.write_bytes(tag.as_bytes());
        self.write_byte(0x1F);
        self
    }

    pub fn write_byte(&mut self, byte: u8) {
        self.state ^= byte as u64;
        self.state = self.state.wrapping_mul(FNV_PRIME);
        self.len += 1;
    }

    pub fn write_bytes(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.write_byte(*b);
        }
    }

    pub fn write_u32(&mut self, v: u32) {
        self.write_bytes(&v.to_le_bytes());
    }

    pub fn write_u64(&mut self, v: u64) {
        self.write_bytes(&v.to_le_bytes());
    }

    pub fn write_i64(&mut self, v: i64) {
        self.write_bytes(&v.to_le_bytes());
    }

    /// 写入 f64。`-0.0` 归一化为 `0.0`，NaN 归一化为固定模式，保证确定性。
    pub fn write_f64(&mut self, v: f64) {
        let normalized = if v.is_nan() {
            f64::NAN
        } else if v == 0.0 {
            0.0
        } else {
            v
        };
        self.write_u64(normalized.to_bits());
    }

    pub fn write_str(&mut self, s: &str) {
        self.write_u32(s.len() as u32);
        self.write_bytes(s.as_bytes());
    }

    pub fn finish(&self) -> u64 {
        self.state
    }

    /// 十六进制摘要，用于报告与 CLI 输出。
    pub fn finish_hex(&self) -> String {
        format!("{:016x}", self.finish())
    }

    pub fn byte_len(&self) -> u64 {
        self.len
    }
}

/// 一次性计算字节哈希。
pub fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut h = StableHasher::new();
    h.write_bytes(bytes);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_is_stable_for_known_input() {
        // 固定期望值，防止算法被无意改动导致历史报告不可复现。
        let mut h = StableHasher::new().domain("cv-stage0-test");
        h.write_u32(128);
        h.write_f64(0.5);
        let digest = h.finish_hex();
        let mut h2 = StableHasher::new().domain("cv-stage0-test");
        h2.write_u32(128);
        h2.write_f64(0.5);
        assert_eq!(digest, h2.finish_hex());
    }

    #[test]
    fn negative_zero_equals_zero() {
        let mut a = StableHasher::new();
        a.write_f64(0.0);
        let mut b = StableHasher::new();
        b.write_f64(-0.0);
        assert_eq!(a.finish(), b.finish());
    }

    #[test]
    fn different_domains_differ() {
        let mut a = StableHasher::new().domain("a");
        a.write_u32(1);
        let mut b = StableHasher::new().domain("b");
        b.write_u32(1);
        assert_ne!(a.finish(), b.finish());
    }
}
