//! Mã hoá FLAC mono 16-bit bằng `flacenc` (đoạn `doan_NNN.flac`, `sach.flac`, `am_thanh.flac`), thay bộ mã hoá FLAC
//! của MediaCodec (`FlacEncoder.kt`, vẫn giữ cho đường dự phòng).
//!
//! Không dùng `encode_with_fixed_block_size`: hàm đó giữ cả bài trong RAM (bản i32 + `Stream` chứa mọi khung), bài 2 giờ
//! thành cả GB trên điện thoại. Ở đây mã hoá theo lô [`BATCH_FRAMES`] khung song song (rayon), ghi khung ra tệp theo
//! thứ tự ngay khi xong lô, cuối cùng quay lại ghi STREAMINFO (tổng số mẫu, cỡ khung, MD5) như libFLAC.

use std::io::{Seek, SeekFrom, Write};
use std::path::Path;

use flacenc::bitsink::ByteSink;
use flacenc::component::{BitRepr, StreamInfo};
use flacenc::error::Verify;
use flacenc::source::{Context, Fill, FrameBuf};
use rayon::prelude::*;

use super::pcm16::to_pcm16_desktop;
use super::write_via_part;

/// Số khung mã hoá song song mỗi lô: đủ để mọi nhân bận, bộ nhớ chỉ cỡ 64 × 4096 mẫu.
const BATCH_FRAMES: usize = 64;
/// Byte bắt đầu khối STREAMINFO (sau "fLaC" + 4 byte đầu khối metadata).
const SI: usize = 8;
const STREAMINFO_LEN: usize = 34;

fn err<E: std::fmt::Debug>(what: &str) -> impl FnOnce(E) -> std::io::Error + '_ {
    move |e| std::io::Error::other(format!("FLAC: {what}: {e:?}"))
}

/// Ghi [`samples`] (float, đổi sang int16 như `Pcm16.fromFloatDesktop`) ra tệp FLAC mono 16-bit qua `.part`.
pub fn write_flac(samples: &[f32], sample_rate: u32, path: &Path) -> Result<(), String> {
    if samples.is_empty() {
        return Err("FLAC: không có mẫu nào để mã hoá".to_string());
    }
    if sample_rate == 0 {
        return Err("FLAC: tần số lấy mẫu 0".to_string());
    }
    let config = flacenc::config::Encoder::default()
        .into_verified()
        .map_err(|e| format!("FLAC: cấu hình flacenc lỗi: {e:?}"))?;
    let block = config.block_size;
    let mut info = StreamInfo::new(sample_rate as usize, 1, 16).map_err(|e| format!("FLAC: STREAMINFO lỗi: {e:?}"))?;

    write_via_part(path, |w| {
        // Đầu tệp tạm: "fLaC" + khối STREAMINFO (cờ khối cuối, loại 0, dài 34), nội dung điền lại khi xong.
        w.write_all(b"fLaC")?;
        w.write_all(&[0x80, 0, 0, STREAMINFO_LEN as u8])?;
        w.write_all(&[0u8; STREAMINFO_LEN])?;

        let mut ctx = Context::new(16, 1);
        let n_frames = samples.len().div_ceil(block);
        let mut first = 0;
        while first < n_frames {
            let last = (first + BATCH_FRAMES).min(n_frames);
            let info_ref = &info;
            let frames: Vec<std::io::Result<(Vec<i32>, flacenc::component::Frame, Vec<u8>)>> = (first..last)
                .into_par_iter()
                .map(|f| {
                    let a = f * block;
                    let b = (a + block).min(samples.len());
                    let ints: Vec<i32> = samples[a..b].iter().map(|&x| i32::from(to_pcm16_desktop(x))).collect();
                    let mut fb = FrameBuf::with_size(1, block).map_err(err("FrameBuf"))?;
                    fb.fill_interleaved(&ints).map_err(err("nạp khung"))?;
                    let frame =
                        flacenc::encode_fixed_size_frame(&config, &fb, f, info_ref).map_err(err("mã hoá khung"))?;
                    let mut sink = ByteSink::new();
                    frame.write(&mut sink).map_err(err("ghi khung"))?;
                    Ok((ints, frame, sink.into_inner()))
                })
                .collect();
            // Theo thứ tự khung: MD5 / đếm mẫu (Context) và cỡ khung (StreamInfo) phải đi tuần tự như libFLAC.
            for r in frames {
                let (ints, frame, bytes) = r?;
                ctx.fill_interleaved(&ints).map_err(err("MD5"))?;
                info.update_frame_info(&frame);
                w.write_all(&bytes)?;
            }
            first = last;
        }

        // update_frame_info hạ min_block_size xuống cỡ khung cuối (ngắn); libFLAC ghi cỡ khối cố định cho cả hai.
        info.set_block_sizes(block, block).map_err(err("cỡ khối"))?;
        info.set_total_samples(samples.len());
        info.set_md5_digest(&ctx.md5_digest());
        let mut sink = ByteSink::new();
        info.write(&mut sink).map_err(err("ghi STREAMINFO"))?;
        let si = sink.into_inner();
        if si.len() != STREAMINFO_LEN {
            return Err(std::io::Error::other(format!("FLAC: STREAMINFO dài {} byte, cần 34", si.len())));
        }
        w.seek(SeekFrom::Start(SI as u64))?;
        w.write_all(&si)?;
        w.seek(SeekFrom::End(0))?;
        Ok(())
    })
    .map_err(|e| format!("Ghi {} lỗi: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::read_audio::decode_file_rust;

    fn signal(n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| {
                let t = i as f32 / 16_000.0;
                let s = 0.6 * (2.0 * std::f32::consts::PI * 440.0 * t).sin() + 0.3 * ((i % 37) as f32 / 37.0 - 0.5);
                if i % 5000 < 50 { s * 3.0 } else { s }
            })
            .collect()
    }

    fn total_samples(bytes: &[u8]) -> u64 {
        (((bytes[SI + 13] & 0x0F) as u64) << 32)
            | u32::from_be_bytes([bytes[SI + 14], bytes[SI + 15], bytes[SI + 16], bytes[SI + 17]]) as u64
    }

    #[test]
    fn roundtrip_through_symphonia_gives_same_int16() {
        let dir = std::env::temp_dir().join(format!("guzz_flac_test_{}", std::process::id()));
        let path = dir.join("doan_001.flac");
        // Số mẫu lẻ, hơn một lô khung và không chia hết cỡ khối 4096: khối cuối ngắn.
        let samples = signal(4096 * BATCH_FRAMES + 50_001);
        write_flac(&samples, 16_000, &path).unwrap();
        assert!(!super::super::part_path(&path).exists());

        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[0..4], b"fLaC");
        assert_eq!(total_samples(&bytes), samples.len() as u64, "STREAMINFO tổng số mẫu");

        // Cùng tần số nên bộ giải mã của PC trả thẳng mẫu (int16 / 32768), không resample.
        let decoded = decode_file_rust(path.to_str().unwrap(), 16_000, None).expect("symphonia giải mã được");
        assert_eq!(decoded.len(), samples.len());
        for (i, (&d, &x)) in decoded.iter().zip(&samples).enumerate() {
            let got = (d * 32768.0).round() as i32;
            assert_eq!(got, to_pcm16_desktop(x) as i32, "mẫu {i}");
        }
        if std::env::var_os("GUZZ_KEEP_FLAC").is_none() {
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn empty_is_error() {
        let p = std::env::temp_dir().join("guzz_flac_empty.flac");
        assert!(write_flac(&[], 16_000, &p).is_err());
    }
}
