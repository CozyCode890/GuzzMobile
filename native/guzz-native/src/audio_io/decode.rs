//! Giải mã cho Android bằng bộ giải mã Rust của bản PC (`dsp::read_audio`, symphonia + rayon): từ đường dẫn hoặc từ bộ
//! mô tả tệp Kotlin mở (content://). `Ok(None)` = định dạng / luồng không hỗ trợ, Kotlin quay về MediaCodec.

use std::fs::File;
use std::io;

pub use crate::dsp::read_audio::{DecodeHooks, DecodeStopped};
use crate::dsp::read_audio::{DecodeInput, decode_input_rust};

/// Kết quả giải mã: `Ok(Some)` mẫu mono float [target_sr] Hz, `Ok(None)` không hỗ trợ, `Err` người dùng Dừng.
pub type DecodeOutcome = Result<Option<Vec<f32>>, DecodeStopped>;

/// Giải mã tệp ở [path]. [track] = thứ tự trong các luồng âm thanh (`AudioTrackInfo.index` của Kotlin).
pub fn decode_path(path: &str, target_sr: u32, track: usize, hooks: Option<&dyn DecodeHooks>) -> DecodeOutcome {
    decode_input_rust(DecodeInput::Path(path), target_sr, Some(track), hooks)
}

/// Giải mã từ một tệp đã mở; [ext_hint] = đuôi gợi ý cho bộ dò định dạng (vd "m4a").
pub fn decode_file(
    file: File,
    ext_hint: Option<&str>,
    target_sr: u32,
    track: usize,
    hooks: Option<&dyn DecodeHooks>,
) -> DecodeOutcome {
    decode_input_rust(DecodeInput::File { file, ext_hint }, target_sr, Some(track), hooks)
}

/// Mở [File] từ bộ mô tả tệp của Kotlin mà không lấy quyền sở hữu: `dup` ra fd riêng cho Rust đóng, Kotlin vẫn tự đóng
/// `ParcelFileDescriptor` của nó.
#[cfg(unix)]
pub fn file_from_borrowed_fd(fd: i32) -> io::Result<File> {
    use std::os::unix::io::FromRawFd;
    if fd < 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("fd không hợp lệ ({fd})")));
    }
    // SAFETY: dup chỉ đọc số fd; kết quả ≥ 0 là fd mới thuộc về ta.
    let dup = unsafe { libc::dup(fd) };
    if dup < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `dup` là fd mở, chưa ai sở hữu; File đóng nó khi drop.
    Ok(unsafe { File::from_raw_fd(dup) })
}

/// Chỉ Android / Unix truyền fd; bản PC dùng đường dẫn.
#[cfg(not(unix))]
pub fn file_from_borrowed_fd(fd: i32) -> io::Result<File> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        format!("giải mã từ fd ({fd}) chỉ có trên Unix / Android"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::io::Write;
    use std::path::PathBuf;

    /// WAV PCM 16-bit mono tối giản.
    fn write_wav(path: &PathBuf, samples: &[i16], sr: u32) {
        let data_len = (samples.len() * 2) as u32;
        let mut b = Vec::with_capacity(44 + data_len as usize);
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data_len).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes()); // PCM
        b.extend_from_slice(&1u16.to_le_bytes()); // mono
        b.extend_from_slice(&sr.to_le_bytes());
        b.extend_from_slice(&(sr * 2).to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data_len.to_le_bytes());
        for s in samples {
            b.extend_from_slice(&s.to_le_bytes());
        }
        std::fs::File::create(path).unwrap().write_all(&b).unwrap();
    }

    struct CountingHooks {
        stop: bool,
        stops_asked: Cell<usize>,
        progress: Cell<usize>,
        last: Cell<f64>,
    }

    impl DecodeHooks for CountingHooks {
        fn should_stop(&self) -> bool {
            self.stops_asked.set(self.stops_asked.get() + 1);
            self.stop
        }
        fn on_progress(&self, fraction: f64) {
            assert!((0.0..=1.0).contains(&fraction), "tiến độ {fraction}");
            self.progress.set(self.progress.get() + 1);
            self.last.set(fraction);
        }
    }

    fn hooks(stop: bool) -> CountingHooks {
        CountingHooks { stop, stops_asked: Cell::new(0), progress: Cell::new(0), last: Cell::new(-1.0) }
    }

    fn fixture(name: &str) -> (PathBuf, Vec<i16>) {
        let dir = std::env::temp_dir().join(format!("guzz_decode_test_{}_{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tieng.wav");
        let samples: Vec<i16> = (0..40_000).map(|i| (((i * 37) % 2000) as i16 - 1000) * 7).collect();
        write_wav(&path, &samples, 16_000);
        (path, samples)
    }

    #[test]
    fn file_input_matches_path_input() {
        let (path, samples) = fixture("same");
        let by_path = decode_path(path.to_str().unwrap(), 16_000, 0, None).unwrap().expect("WAV được hỗ trợ");
        let h = hooks(false);
        let file = File::open(&path).unwrap();
        let by_file = decode_file(file, Some("wav"), 16_000, 0, Some(&h)).unwrap().expect("WAV được hỗ trợ");
        assert_eq!(by_path, by_file);
        assert_eq!(by_file.len(), samples.len());
        for (i, (&d, &s)) in by_file.iter().zip(&samples).enumerate() {
            assert_eq!((d * 32768.0) as i32, s as i32, "mẫu {i}");
        }
        assert!(h.stops_asked.get() > 0);
        assert!(h.progress.get() > 0);
        assert_eq!(h.last.get(), 1.0);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn stop_is_not_unsupported() {
        let (path, _) = fixture("stop");
        let h = hooks(true);
        let file = File::open(&path).unwrap();
        assert_eq!(decode_file(file, Some("wav"), 16_000, 0, Some(&h)), Err(DecodeStopped));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn garbage_is_unsupported() {
        let dir = std::env::temp_dir().join(format!("guzz_decode_test_{}_garbage", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rac.bin");
        std::fs::write(&path, vec![0x5Au8; 10_000]).unwrap();
        assert_eq!(decode_path(path.to_str().unwrap(), 16_000, 0, None), Ok(None));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_track_is_unsupported() {
        let (path, _) = fixture("track");
        assert_eq!(decode_path(path.to_str().unwrap(), 16_000, 3, None), Ok(None));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
