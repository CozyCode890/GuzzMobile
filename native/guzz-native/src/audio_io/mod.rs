//! Vào / ra âm thanh cho Android (nhánh thử rust-core): giải mã (bộ giải mã của bản PC, `dsp::read_audio`) từ
//! đường dẫn hoặc bộ mô tả tệp, ghi PCM 16-bit, mã hoá FLAC, dựng bảng đổi thời gian (TimeMap).

pub mod decode;
pub mod flac;
pub mod pcm16;
pub mod time_map;

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

/// Đuôi tệp tạm khi ghi, như `Pcm16Writer.PART_SUFFIX` của Kotlin.
pub const PART_SUFFIX: &str = ".part";

/// `<path>.part`.
pub fn part_path(path: &Path) -> PathBuf {
    let mut s: OsString = path.as_os_str().to_owned();
    s.push(PART_SUFFIX);
    PathBuf::from(s)
}

/// Ghi vào `<path>.part` bằng [body], đồng bộ xuống đĩa rồi mới đổi tên thành [path] (đè tệp cũ, như `os.replace`): tắt
/// máy giữa chừng không để lại tệp hỏng mang tên thật. Lỗi thì xoá `.part`, không đụng tới [path].
pub fn write_via_part(
    path: &Path,
    body: impl FnOnce(&mut BufWriter<File>) -> io::Result<()>,
) -> io::Result<()> {
    let part = part_path(path);
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir)?;
        }
    }
    let result = (|| -> io::Result<()> {
        let mut w = BufWriter::with_capacity(1 << 16, File::create(&part)?);
        body(&mut w)?;
        w.flush()?;
        let file = w.into_inner().map_err(|e| e.into_error())?;
        file.sync_data()?;
        drop(file);
        std::fs::rename(&part, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}
