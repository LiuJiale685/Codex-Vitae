//! 确定性整数哈希噪声（value noise + fBm）。
//!
//! 不使用任何浮点随机数生成器，因此完全由 `seed` 与坐标决定，
//! 与调用顺序无关，也不会破坏 RNG 子流独立性。

/// SplitMix64 混合。
#[inline]
fn mix64(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// 二维格点哈希 → [0,1)。
#[inline]
fn lattice(seed: u64, x: i32, y: i32) -> f64 {
    let xi = x as i64 as u64;
    let yi = y as i64 as u64;
    let h = mix64(seed ^ xi.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ yi.wrapping_mul(0xC2B2_AE3D_27D4_EB4F));
    // 取高 53 位，保证可精确表示为 f64。
    ((h >> 11) as f64) * (1.0 / ((1u64 << 53) as f64))
}

#[inline]
fn smoothstep(t: f64) -> f64 {
    t * t * (3.0 - 2.0 * t)
}

/// 二维 value noise，返回 [0,1)。
pub fn value_noise(seed: u64, x: f64, y: f64) -> f64 {
    let x0 = x.floor();
    let y0 = y.floor();
    let fx = smoothstep(x - x0);
    let fy = smoothstep(y - y0);
    let x0i = x0 as i32;
    let y0i = y0 as i32;
    let x1i = x0i.wrapping_add(1);
    let y1i = y0i.wrapping_add(1);

    let v00 = lattice(seed, x0i, y0i);
    let v10 = lattice(seed, x1i, y0i);
    let v01 = lattice(seed, x0i, y1i);
    let v11 = lattice(seed, x1i, y1i);

    let top = v00 + (v10 - v00) * fx;
    let bottom = v01 + (v11 - v01) * fx;
    top + (bottom - top) * fy
}

/// 分形布朗运动，返回 [0,1]。
///
/// `octaves` 决定细节层数；每层频率翻倍、振幅减半，最后归一化。
pub fn fbm(seed: u64, x: f64, y: f64, octaves: u32) -> f64 {
    let mut sum = 0.0;
    let mut amplitude = 1.0;
    let mut total_amplitude = 0.0;
    let mut freq = 1.0;
    for o in 0..octaves {
        let layer_seed = mix64(seed ^ (o as u64 + 1).wrapping_mul(0xD6E8_FEB8_6659_FD93));
        sum += value_noise(layer_seed, x * freq, y * freq) * amplitude;
        total_amplitude += amplitude;
        amplitude *= 0.5;
        freq *= 2.0;
    }
    if total_amplitude > 0.0 {
        sum / total_amplitude
    } else {
        0.0
    }
}

/// 脊状噪声（用于山脉），返回 [0,1]。
pub fn ridged(seed: u64, x: f64, y: f64, octaves: u32) -> f64 {
    let mut sum = 0.0;
    let mut amplitude = 1.0;
    let mut total_amplitude = 0.0;
    let mut freq = 1.0;
    for o in 0..octaves {
        let layer_seed = mix64(seed ^ (o as u64 + 7).wrapping_mul(0xA24B_AED4_963E_E407));
        let n = value_noise(layer_seed, x * freq, y * freq);
        // 折叠：把谷变成脊。
        let r = 1.0 - (n * 2.0 - 1.0).abs();
        sum += r * r * amplitude;
        total_amplitude += amplitude;
        amplitude *= 0.5;
        freq *= 2.0;
    }
    if total_amplitude > 0.0 {
        sum / total_amplitude
    } else {
        0.0
    }
}

/// 域扭曲：用两层噪声偏移输入坐标，产生更自然的大陆轮廓。
pub fn warp(seed: u64, x: f64, y: f64, strength: f64) -> (f64, f64) {
    let wx = fbm(mix64(seed ^ 0x1111), x, y, 3) * 2.0 - 1.0;
    let wy = fbm(mix64(seed ^ 0x2222), x, y, 3) * 2.0 - 1.0;
    (x + wx * strength, y + wy * strength)
}

/// 由种子派生的确定性伪随机标量序列（供大陆中心等结构参数使用）。
///
/// 与 `RngStream` 分离：这里只服务地理生成，不消耗运行态子流。
pub fn derive_unit(seed: u64, index: u32) -> f64 {
    let h = mix64(seed ^ (index as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    ((h >> 11) as f64) * (1.0 / ((1u64 << 53) as f64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_is_deterministic() {
        for i in 0..100 {
            let x = i as f64 * 0.37;
            let y = i as f64 * 0.11;
            assert_eq!(value_noise(123, x, y), value_noise(123, x, y));
            assert_eq!(fbm(123, x, y, 6), fbm(123, x, y, 6));
        }
    }

    #[test]
    fn noise_in_unit_range() {
        for i in 0..500 {
            let x = i as f64 * 0.13;
            let y = i as f64 * 0.29;
            let v = fbm(7, x, y, 6);
            assert!((0.0..=1.0).contains(&v), "fbm 越界: {v}");
            let r = ridged(7, x, y, 4);
            assert!((0.0..=1.0).contains(&r), "ridged 越界: {r}");
        }
    }

    #[test]
    fn different_seeds_differ() {
        let a = fbm(1, 3.5, 7.5, 5);
        let b = fbm(2, 3.5, 7.5, 5);
        assert_ne!(a, b);
    }

    #[test]
    fn noise_is_continuous() {
        // 相邻采样点的差值必须很小，证明不是散点拼接。
        let mut max_delta: f64 = 0.0;
        for i in 0..200 {
            let x = i as f64 * 0.05;
            let a = fbm(42, x, 10.0, 4);
            let b = fbm(42, x + 0.01, 10.0, 4);
            max_delta = max_delta.max((a - b).abs());
        }
        assert!(max_delta < 0.05, "噪声不连续，最大步进 {max_delta}");
    }
}
