//! Ghi PCM 16-bit little-endian mono không header (`goc.pcm`, `sach.pcm`).

use std::io::{self, Write};
use std::path::Path;

use super::write_via_part;

/// Float → int16 kiểu desktop khi ghi tệp: kẹp [-1, 1], nhân 32767 (float32), cắt phần lẻ về 0.
/// Port của `Pcm16.fromFloatDesktop` (Kotlin) / audio_io.py: `_to_pcm16`: mẫu int16 phải trùng bản Kotlin từng mẫu.
#[inline]
pub fn to_pcm16_desktop(x: f32) -> i16 {
    let c = if x > 1.0 {
        1.0
    } else if x < -1.0 {
        -1.0
    } else {
        x
    };
    // `as` cắt về 0 như `Float.toInt()` của Kotlin; NaN ra 0 ở cả hai.
    (c * 32767.0f32) as i16
}

/// Đổi một khoảng mẫu sang int16 ([to_pcm16_desktop]).
pub fn to_pcm16_vec(samples: &[f32]) -> Vec<i16> {
    samples.iter().map(|&x| to_pcm16_desktop(x)).collect()
}

/// Ghi [samples] ra [path] dạng int16 LE, qua `<path>.part` rồi đổi tên. Đổi theo khối để không giữ thêm bản int16 của
/// cả bài trong RAM.
pub fn write_pcm16(samples: &[f32], path: &Path) -> io::Result<()> {
    write_via_part(path, |w| {
        let mut block = vec![0u8; 1 << 16];
        for chunk in samples.chunks(block.len() / 2) {
            for (dst, &x) in block.chunks_exact_mut(2).zip(chunk) {
                dst.copy_from_slice(&to_pcm16_desktop(x).to_le_bytes());
            }
            w.write_all(&block[..chunk.len() * 2])?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding_and_clamping_like_kotlin() {
        // Giá trị tính tay theo Pcm16.fromFloatDesktop: (clamp(x) * 32767f).toInt().toShort().
        let cases: [(f32, i16); 11] = [
            (0.0, 0),
            (-0.0, 0),
            (1.0, 32767),
            (-1.0, -32767),
            (1.5, 32767),
            (-7.0, -32767),
            (0.5, 16383),   // 16383.5 cắt về 0
            (-0.5, -16383), // -16383.5 cắt về 0
            (0.99999, 32766),
            (f32::NAN, 0),
            (f32::INFINITY, 32767),
        ];
        for (x, want) in cases {
            assert_eq!(to_pcm16_desktop(x), want, "x = {x}");
        }
        // Công thức đúng nghĩa: nhân float32 rồi cắt, không làm tròn.
        for i in -1000..=1000 {
            let x = i as f32 / 997.0;
            let want = ((x.clamp(-1.0, 1.0) * 32767.0f32).trunc()) as i16;
            assert_eq!(to_pcm16_desktop(x), want);
        }
    }

    #[test]
    fn write_pcm16_writes_le_and_removes_part() {
        let dir = std::env::temp_dir().join(format!("guzz_pcm16_test_{}", std::process::id()));
        let path = dir.join("goc.pcm");
        let samples: Vec<f32> = (0..100_000).map(|i| ((i as f32) * 0.001).sin() * 1.2).collect();
        write_pcm16(&samples, &path).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(bytes.len(), samples.len() * 2);
        for (i, &x) in samples.iter().enumerate() {
            let got = i16::from_le_bytes([bytes[2 * i], bytes[2 * i + 1]]);
            assert_eq!(got, to_pcm16_desktop(x));
        }
        assert!(!super::super::part_path(&path).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
