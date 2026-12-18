//! 确定性二进制编解码（快照底层格式，技术架构 §9）。
//!
//! Stage 0 的快照采用“固定头 + 版本化二进制段”的简单格式而不是引入第三方序列化库，
//! 原因是：
//! - 避免依赖生态膨胀（本机磁盘紧张、编译慢）。
//! - 字节布局完全由本文件决定，天然满足“同版本字节级可复现”。
//! - 版本号与校验和显式写入头部，加载时可拒绝不兼容文件。
//!
//! 所有多字节整数使用小端序；f64 使用 IEEE-754 位模式。

/// 读写游标错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinaryError(pub String);

impl std::fmt::Display for BinaryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "二进制编解码错误: {}", self.0)
    }
}

impl std::error::Error for BinaryError {}

type Result<T> = std::result::Result<T, BinaryError>;

/// 写入器。
#[derive(Debug, Default, Clone)]
pub struct BinaryWriter {
    buf: Vec<u8>,
}

impl BinaryWriter {
    pub fn new() -> Self {
        Self { buf: Vec::new() }
    }

    pub fn with_capacity(cap: usize) -> Self {
        Self {
            buf: Vec::with_capacity(cap),
        }
    }

    pub fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    pub fn bool(&mut self, v: bool) {
        self.buf.push(u8::from(v));
    }

    pub fn u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn i64(&mut self, v: i64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn f64(&mut self, v: f64) {
        // 注意：这里**不做** -0.0/NaN 归一化。快照必须位精确往返，
        // 否则恢复后的状态与原状态在 `to_bits()` 层面不等，破坏“恢复即同态”。
        // 归一化只发生在 `hash::StableHasher::write_f64`（哈希语义层）。
        self.buf.extend_from_slice(&v.to_bits().to_le_bytes());
    }

    /// 长度前缀字符串（u32 字节长度 + UTF-8）。
    pub fn str(&mut self, s: &str) {
        self.u32(s.len() as u32);
        self.buf.extend_from_slice(s.as_bytes());
    }

    /// 长度前缀原始字节块。
    pub fn bytes(&mut self, b: &[u8]) {
        self.u32(b.len() as u32);
        self.buf.extend_from_slice(b);
    }

    /// 定长原始字节（无长度前缀），用于文件头魔数等已知长度字段。
    pub fn raw_bytes(&mut self, b: &[u8]) {
        self.buf.extend_from_slice(b);
    }

    /// 定长 f64 数组（无长度前缀，调用方必须已知长度）。
    pub fn f64_slice(&mut self, values: &[f64]) {
        for v in values {
            self.f64(*v);
        }
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.buf
    }

    pub fn into_vec(self) -> Vec<u8> {
        self.buf
    }
}

/// 读取器。
#[derive(Debug, Clone)]
pub struct BinaryReader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> BinaryReader<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    pub fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }

    pub fn position(&self) -> usize {
        self.pos
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.remaining() < n {
            return Err(BinaryError(format!(
                "读取越界：需要 {n} 字节，剩余 {}",
                self.remaining()
            )));
        }
        let slice = &self.buf[self.pos..self.pos + n];
        self.pos += n;
        Ok(slice)
    }

    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    pub fn bool(&mut self) -> Result<bool> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(BinaryError(format!("非法布尔值 {other}"))),
        }
    }

    pub fn u16(&mut self) -> Result<u16> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    pub fn u32(&mut self) -> Result<u32> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn u64(&mut self) -> Result<u64> {
        let b = self.take(8)?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    pub fn i64(&mut self) -> Result<i64> {
        Ok(self.u64()? as i64)
    }

    pub fn f64(&mut self) -> Result<f64> {
        Ok(f64::from_bits(self.u64()?))
    }

    pub fn str(&mut self) -> Result<String> {
        let len = self.u32()? as usize;
        let bytes = self.take(len)?;
        String::from_utf8(bytes.to_vec())
            .map_err(|e| BinaryError(format!("字符串不是合法 UTF-8: {e}")))
    }

    pub fn bytes(&mut self) -> Result<Vec<u8>> {
        let len = self.u32()? as usize;
        Ok(self.take(len)?.to_vec())
    }

    /// 定长原始字节（无长度前缀）。
    pub fn raw_bytes(&mut self, len: usize) -> Result<&'a [u8]> {
        self.take(len)
    }

    pub fn f64_vec(&mut self, count: usize) -> Result<Vec<f64>> {
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            out.push(self.f64()?);
        }
        Ok(out)
    }

    pub fn u32_vec(&mut self, count: usize) -> Result<Vec<u32>> {
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            out.push(self.u32()?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_scalars() {
        let mut w = BinaryWriter::new();
        w.u8(200);
        w.bool(true);
        w.u16(65535);
        w.u32(123456789);
        w.u64(u64::MAX);
        w.i64(-42);
        w.f64(3.25);
        w.str("你好 Codex Vitae");
        w.bytes(&[1, 2, 3, 4]);

        let buf = w.into_vec();
        let mut r = BinaryReader::new(&buf);
        assert_eq!(r.u8().unwrap(), 200);
        assert!(r.bool().unwrap());
        assert_eq!(r.u16().unwrap(), 65535);
        assert_eq!(r.u32().unwrap(), 123456789);
        assert_eq!(r.u64().unwrap(), u64::MAX);
        assert_eq!(r.i64().unwrap(), -42);
        assert_eq!(r.f64().unwrap(), 3.25);
        assert_eq!(r.str().unwrap(), "你好 Codex Vitae");
        assert_eq!(r.bytes().unwrap(), vec![1, 2, 3, 4]);
        assert_eq!(r.remaining(), 0);
    }

    #[test]
    fn out_of_bounds_is_error() {
        let buf = [1u8, 2];
        let mut r = BinaryReader::new(&buf);
        assert!(r.u32().is_err());
    }

    #[test]
    fn f64_roundtrip_exact() {
        let values = [0.0, -0.0, 1.0 / 3.0, f64::MIN, f64::MAX, 1e-300];
        let mut w = BinaryWriter::new();
        for v in values {
            w.f64(v);
        }
        let buf = w.into_vec();
        let mut r = BinaryReader::new(&buf);
        for v in values {
            assert_eq!(r.f64().unwrap().to_bits(), v.to_bits());
        }
    }
}
