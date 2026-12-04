//! Bảng đổi thời gian giữa âm thanh gốc và âm thanh đã cắt lặng.
//!
//! Port của audio_processing.py: `TimeMap` (qua bản Kotlin `core/common/.../audio/TimeMap.kt`, khớp từng bit với
//! desktop theo `testdata/golden/timemap/timemap.json`).

use serde_json::json;

/// Các đoạn `[bắt đầu, kết thúc]` (giây, trên âm thanh GỐC) được giữ lại sau khi cắt lặng, theo thứ tự. Đoạn có kết thúc
/// ≤ bắt đầu bị bỏ, như desktop.
#[derive(Debug, Clone)]
pub struct TimeMap {
    segments: Vec<(f64, f64)>,
    orig_duration: f64,
    /// Mốc bắt đầu của từng đoạn trên âm thanh đã cắt.
    clean_starts: Vec<f64>,
    clean_duration: f64,
}

impl TimeMap {
    /// [orig_duration] `None` thì lấy kết thúc của đoạn cuối (desktop: `orig_duration=None`).
    pub fn new(segments: &[(f64, f64)], orig_duration: Option<f64>) -> Self {
        let segments: Vec<(f64, f64)> = segments.iter().copied().filter(|&(a, b)| b > a).collect();
        let orig_duration = orig_duration.unwrap_or_else(|| segments.last().map_or(0.0, |s| s.1));
        // Cộng dồn đúng thứ tự như Python (total += b - a) để mốc trùng từng bit.
        let mut clean_starts = Vec::with_capacity(segments.len());
        let mut total = 0.0f64;
        for &(a, b) in &segments {
            clean_starts.push(total);
            total += b - a;
        }
        TimeMap {
            segments,
            orig_duration,
            clean_starts,
            clean_duration: total,
        }
    }

    /// Không cắt gì. Port của `TimeMap.untrimmed`.
    pub fn untrimmed(duration: f64) -> Self {
        Self::new(&[(0.0, duration)], None)
    }

    /// Từ các khoảng mẫu `[a0, b0, a1, b1, …]` giữ lại sau cắt lặng, như `prepareNative` của Kotlin dựng (a / sr).
    pub fn from_kept_samples(kept: &[i64], sample_rate: u32, orig_duration: f64) -> Self {
        let sr = sample_rate as f64;
        let segments: Vec<(f64, f64)> = kept
            .chunks_exact(2)
            .map(|p| (p[0] as f64 / sr, p[1] as f64 / sr))
            .collect();
        Self::new(&segments, Some(orig_duration))
    }

    pub fn segments(&self) -> &[(f64, f64)] {
        &self.segments
    }

    pub fn orig_duration(&self) -> f64 {
        self.orig_duration
    }

    pub fn clean_duration(&self) -> f64 {
        self.clean_duration
    }

    /// Mốc trên âm thanh đã cắt → mốc trên tệp gốc. Port của `TimeMap.to_original`.
    pub fn to_original(&self, t: f64) -> f64 {
        if self.segments.is_empty() {
            return t;
        }
        let k = bisect_right(&self.clean_starts, t).saturating_sub(1);
        let (a, b) = self.segments[k];
        let d = t - self.clean_starts[k];
        let v = a + if d > 0.0 { d } else { 0.0 };
        if v < b { v } else { b }
    }

    /// Mốc trên tệp gốc → mốc trên âm thanh đã cắt; rơi vào khoảng đã cắt thì lấy đầu đoạn kế tiếp.
    /// Port của `TimeMap.to_clean`.
    pub fn to_clean(&self, t: f64) -> f64 {
        if self.segments.is_empty() {
            return t;
        }
        let i = bisect_right_by(&self.segments, t);
        if i == 0 {
            return 0.0;
        }
        let k = i - 1;
        let (a, b) = self.segments[k];
        if t <= b {
            return self.clean_starts[k] + (t - a);
        }
        if k + 1 < self.segments.len() {
            self.clean_starts[k + 1]
        } else {
            self.clean_duration
        }
    }

    /// Port của `TimeMap.to_json`: `[[round(a, 3), round(b, 3)], …]`.
    pub fn to_json(&self) -> Vec<[f64; 2]> {
        self.segments
            .iter()
            .map(|&(a, b)| [py_round(a, 3), py_round(b, 3)])
            .collect()
    }

    /// JSON trả cho Kotlin (`NativeDsp.timeMap`): đoạn ĐỦ độ chính xác (Kotlin dựng lại `TimeMap` y như bản Kotlin tự
    /// dựng), thời lượng, và `json` = [to_json] để đối chiếu.
    pub fn to_kotlin_json(&self) -> String {
        let segments: Vec<[f64; 2]> = self.segments.iter().map(|&(a, b)| [a, b]).collect();
        json!({
            "segments": segments,
            "orig_duration": self.orig_duration,
            "clean_duration": self.clean_duration,
            "json": self.to_json(),
        })
        .to_string()
    }
}

/// Như `bisect.bisect_right`: số phần tử ≤ x.
fn bisect_right(sorted: &[f64], x: f64) -> usize {
    let (mut lo, mut hi) = (0usize, sorted.len());
    while lo < hi {
        let mid = (lo + hi) / 2;
        if x < sorted[mid] { hi = mid } else { lo = mid + 1 }
    }
    lo
}

/// [bisect_right] trên mốc bắt đầu của các đoạn (`origStarts` của Kotlin).
fn bisect_right_by(segments: &[(f64, f64)], x: f64) -> usize {
    let (mut lo, mut hi) = (0usize, segments.len());
    while lo < hi {
        let mid = (lo + hi) / 2;
        if x < segments[mid].0 { hi = mid } else { lo = mid + 1 }
    }
    lo
}

/// Như `round(x, ndigits)` của Python với số thực (và `pyRound` của Kotlin): làm tròn nửa về số chẵn trên GIÁ TRỊ NHỊ
/// PHÂN CHÍNH XÁC của x (`round(2.675, 2)` = 2.67), rồi lấy số thực gần nhất của kết quả thập phân.
///
/// Tính bằng số nguyên: x = m · 2^e, nên x · 10^n = m · 10^n / 2^s là phân số đúng, so phần dư với 1/2 không sai số.
/// Mốc mẫu ở 16 kHz hay rơi đúng điểm giữa (1000 mẫu = 0,0625 s), nên không dựa vào định dạng chuỗi.
pub fn py_round(x: f64, ndigits: u32) -> f64 {
    if !x.is_finite() || ndigits > 9 {
        return x;
    }
    let bits = x.to_bits();
    let negative = (bits >> 63) != 0;
    let exp_bits = ((bits >> 52) & 0x7FF) as i32;
    let frac = bits & ((1u64 << 52) - 1);
    let (m, e) = if exp_bits == 0 {
        (frac, -1074)
    } else {
        (frac | (1u64 << 52), exp_bits - 1075)
    };
    if m == 0 || e >= 0 {
        // Số nguyên (hoặc 0): làm tròn không đổi gì.
        return x;
    }
    let s = (-e) as u32;
    let scale = 10u128.pow(ndigits);
    let prod = (m as u128) * scale; // < 2^53 · 10^9 < 2^83
    let q: u128 = if s >= 100 {
        // prod < 2^83 ≤ 2^(s-1): nhỏ hơn 1/2, ra 0.
        0
    } else {
        let q = prod >> s;
        let r = prod & ((1u128 << s) - 1);
        let half = 1u128 << (s - 1);
        if r > half || (r == half && (q & 1) == 1) { q + 1 } else { q }
    };
    if q == 0 {
        // BigDecimal của Kotlin không có -0: kết quả 0 luôn dương (to_json phải giống Kotlin).
        return 0.0;
    }
    // q < 2^83 / 2 nhưng thực tế (mốc giây) nhỏ; q chính xác khi < 2^53, và phép chia IEEE làm tròn đúng q / 10^n.
    let v = (q as f64) / (scale as f64);
    if negative { -v } else { v }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn golden() -> Value {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/golden/timemap/timemap.json");
        let text = std::fs::read_to_string(path).expect("đọc timemap.json");
        serde_json::from_str(&text).unwrap()
    }

    fn f(v: &Value) -> f64 {
        v.as_f64().unwrap()
    }

    /// Cùng các ca như `TimeMapGoldenTest.kt`: so từng bit với desktop.
    #[test]
    fn timemap_golden() {
        let g = golden();
        let cases = g["cases"].as_array().unwrap();
        assert!(!cases.is_empty());
        for case in cases {
            let name = case["name"].as_str().unwrap();
            let segments: Vec<(f64, f64)> = case["segments"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| (f(&p[0]), f(&p[1])))
                .collect();
            let orig = case["orig_duration"].as_f64();
            let tm = TimeMap::new(&segments, orig);
            assert_eq!(tm.orig_duration().to_bits(), f(&case["expected_orig_duration"]).to_bits(), "{name}: orig_duration");
            assert_eq!(
                tm.clean_duration().to_bits(),
                f(&case["expected_clean_duration"]).to_bits(),
                "{name}: clean_duration"
            );
            let want_json: Vec<[f64; 2]> = case["expected_json"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| [f(&p[0]), f(&p[1])])
                .collect();
            assert_eq!(tm.to_json(), want_json, "{name}: to_json");
            let probes = case["probes"].as_array().unwrap();
            for (i, p) in probes.iter().enumerate() {
                let t = f(p);
                let want_o = f(&case["to_original"][i]);
                let want_c = f(&case["to_clean"][i]);
                assert_eq!(tm.to_original(t).to_bits(), want_o.to_bits(), "{name}: to_original({t})");
                assert_eq!(tm.to_clean(t).to_bits(), want_c.to_bits(), "{name}: to_clean({t})");
            }
        }
    }

    #[test]
    fn py_round_half_even_on_exact_binary() {
        // Điểm giữa đúng (biểu diễn chính xác): nửa về số chẵn.
        assert_eq!(py_round(0.0625, 3), 0.062);
        assert_eq!(py_round(0.1875, 3), 0.188);
        assert_eq!(py_round(2.5, 0), 2.0);
        assert_eq!(py_round(3.5, 0), 4.0);
        // 2.675 thật ra là 2.67499…: xuống.
        assert_eq!(py_round(2.675, 2), 2.67);
        assert_eq!(py_round(125.5, 3), 125.5);
        assert_eq!(py_round(2.0835625, 3), 2.084);
        assert_eq!(py_round(-0.0004, 3), 0.0);
        assert!(py_round(-0.0004, 3).is_sign_positive());
        assert_eq!(py_round(-1.2346, 3), -1.235);
        assert_eq!(py_round(1e-300, 3), 0.0);
        assert_eq!(py_round(1e20, 3), 1e20);
    }

    #[test]
    fn from_kept_samples_matches_kotlin_construction() {
        let tm = TimeMap::from_kept_samples(&[0, 16_000, 32_000, 48_000, 50_000, 50_000], 16_000, 4.0);
        assert_eq!(tm.segments(), &[(0.0, 1.0), (2.0, 3.0)]);
        assert_eq!(tm.orig_duration(), 4.0);
        assert_eq!(tm.clean_duration(), 2.0);
        let v: Value = serde_json::from_str(&tm.to_kotlin_json()).unwrap();
        assert_eq!(v["orig_duration"].as_f64(), Some(4.0));
        assert_eq!(v["segments"][1][0].as_f64(), Some(2.0));
        assert_eq!(v["json"].as_array().unwrap().len(), 2);
    }
}
