//! Lớp JNI cho app Android (io.github.cozycode890.guzz.core.rust.GuzzNative).
//!
//! Bộ đệm âm thanh là một `Vec<f32>` sống trong bộ nhớ native, Kotlin giữ con trỏ dưới dạng `long` (handle): bài 2 giờ ở
//! 16 kHz là 460 MB float, không chép qua lại heap Java được. Mỗi hàm DSP gọi đúng hàm `*_core` của desktop trên Vec đó.
//!
//! Mọi hàm bọc thân trong `catch_unwind`: panic chạy qua ranh giới `extern "system"` làm chết cả process, nên đổi thành
//! `RuntimeException` cho Kotlin thấy. `PipelineError::Stopped` thành `CancellationException("STOPPED")` để coroutine
//! bị huỷ đi đúng đường huỷ.

use std::cell::{Cell, RefCell};
use std::fs::File;
use std::io::{BufReader, Read};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::ptr;

use jni::JNIEnv;
use jni::objects::{JClass, JFloatArray, JLongArray, JObject, JString, JValue};
use jni::sys::{jdouble, jdoubleArray, jint, jlong, jlongArray, jsize, jstring};

use crate::audio_io::decode::{
    DecodeHooks, DecodeOutcome, DecodeStopped, decode_file, decode_path, file_from_borrowed_fd,
};
use crate::audio_io::flac::write_flac;
use crate::audio_io::pcm16::write_pcm16;
use crate::audio_io::time_map::TimeMap;
use crate::diarization::pipeline::{DiarizeParams, PipelineError};
use crate::diarization::{build_params, check_diarization_env_core, diarize_samples_core};
use crate::dsp::bandpass_filter::bandpass_filter_core;
use crate::dsp::boost_and_normalize::boost_and_normalize_core;
use crate::dsp::find_split_points::find_split_points_core;
use crate::dsp::level_loudness::level_loudness_core;
use crate::dsp::reduce_noise::reduce_noise_inplace_core;
use crate::dsp::suppress_transients::suppress_transients_core;
use crate::dsp::trim_silence::trim_silence_core;

const RUNTIME_EXCEPTION: &str = "java/lang/RuntimeException";
const CANCELLATION_EXCEPTION: &str = "java/util/concurrent/CancellationException";

/// Lỗi của một lời gọi JNI, đổi thành exception Java ở [run].
enum JniError {
    /// Lỗi thường: ném `RuntimeException`.
    Msg(String),
    /// Người dùng Dừng: ném `CancellationException("STOPPED")`.
    Stopped,
    /// Đã có exception Java đang chờ (ném từ callback hay từ chính JNI): để nguyên cho Kotlin thấy, không ném đè.
    Pending,
}

impl JniError {
    fn msg(m: impl Into<String>) -> Self {
        JniError::Msg(m.into())
    }
}

impl From<String> for JniError {
    fn from(m: String) -> Self {
        JniError::Msg(m)
    }
}

impl From<jni::errors::Error> for JniError {
    fn from(e: jni::errors::Error) -> Self {
        match e {
            jni::errors::Error::JavaException => JniError::Pending,
            other => JniError::Msg(format!("JNI: {other}")),
        }
    }
}

impl From<PipelineError> for JniError {
    fn from(e: PipelineError) -> Self {
        match e {
            PipelineError::Stopped => JniError::Stopped,
            other => JniError::Msg(other.to_string()),
        }
    }
}

impl From<std::io::Error> for JniError {
    fn from(e: std::io::Error) -> Self {
        JniError::Msg(e.to_string())
    }
}

type JniResult<T> = Result<T, JniError>;

/// Chạy [body], bắt panic, đổi lỗi thành exception Java; khi lỗi trả [fallback] (Java bỏ qua giá trị này vì đã có
/// exception).
fn run<'local, T>(env: &mut JNIEnv<'local>, fallback: T, body: impl FnOnce(&mut JNIEnv<'local>) -> JniResult<T>) -> T {
    let outcome = catch_unwind(AssertUnwindSafe(|| body(&mut *env)));
    let err = match outcome {
        Ok(Ok(v)) => return v,
        Ok(Err(e)) => e,
        Err(payload) => {
            let m = if let Some(s) = payload.downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = payload.downcast_ref::<String>() {
                s.clone()
            } else {
                "panic không rõ nội dung".to_string()
            };
            JniError::Msg(format!("guzz_native panic: {m}"))
        }
    };
    // Gọi JNI khi đã có exception đang chờ là sai đặc tả; có rồi thì giữ exception đó.
    if env.exception_check().unwrap_or(true) {
        return fallback;
    }
    let _ = match err {
        // Báo "đang có exception" mà thực ra không có: vẫn phải ném gì đó, không thì Kotlin nhận null ở kiểu không-null.
        JniError::Pending => env.throw_new(RUNTIME_EXCEPTION, "guzz_native: lỗi JNI không rõ"),
        JniError::Stopped => env.throw_new(CANCELLATION_EXCEPTION, "STOPPED"),
        JniError::Msg(m) => env.throw_new(RUNTIME_EXCEPTION, m),
    };
    fallback
}

/// Bộ đệm sau handle. Handle 0 (đã giải phóng / chưa mở) thì báo lỗi thay vì đọc địa chỉ 0.
///
/// An toàn dựa vào Kotlin: handle chỉ đến từ [alloc] và không dùng sau [free] (`RustDsp` đóng đúng một lần).
fn buffer<'a>(handle: jlong) -> JniResult<&'a mut Vec<f32>> {
    if handle == 0 {
        return Err(JniError::msg("guzz_native: handle 0 (bộ đệm chưa mở hoặc đã đóng)"));
    }
    // SAFETY: handle là Box<Vec<f32>> từ alloc, còn sống, chỉ một luồng dùng tại một lúc (xem trên).
    Ok(unsafe { &mut *(handle as *mut Vec<f32>) })
}

fn check_len(n: usize) -> JniResult<jsize> {
    jsize::try_from(n).map_err(|_| JniError::msg(format!("guzz_native: mảng kết quả quá lớn ({n})")))
}

fn sr_of(sample_rate: jint) -> JniResult<i64> {
    if sample_rate <= 0 {
        return Err(JniError::msg(format!("guzz_native: tần số lấy mẫu không hợp lệ ({sample_rate})")));
    }
    Ok(sample_rate as i64)
}

// ---------------------------------------------------------------------------------------------------------------------
// Bộ đệm

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_cozycode890_guzz_core_rust_GuzzNative_alloc<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    capacity: jlong,
) -> jlong {
    run(&mut env, 0, |_| {
        if capacity < 0 {
            return Err(JniError::msg(format!("guzz_native: capacity âm ({capacity})")));
        }
        let mut v: Vec<f32> = Vec::new();
        // try_reserve: thiếu bộ nhớ thì báo lỗi cho Kotlin thay vì abort cả process.
        v.try_reserve_exact(capacity as usize)
            .map_err(|e| JniError::msg(format!("guzz_native: không cấp được {capacity} mẫu: {e}")))?;
        Ok(Box::into_raw(Box::new(v)) as jlong)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_cozycode890_guzz_core_rust_GuzzNative_append<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
    src: JFloatArray<'local>,
    count: jint,
) {
    run(&mut env, (), |env| {
        let v = buffer(handle)?;
        let len = env.get_array_length(&src)?;
        if count < 0 || count > len {
            return Err(JniError::msg(format!("guzz_native: append count {count} ngoài [0, {len}]")));
        }
        let n = count as usize;
        let old = v.len();
        v.try_reserve(n)
            .map_err(|e| JniError::msg(format!("guzz_native: không nới được bộ đệm thêm {n} mẫu: {e}")))?;
        v.resize(old + n, 0.0);
        if let Err(e) = env.get_float_array_region(&src, 0, &mut v[old..]) {
            v.truncate(old);
            return Err(e.into());
        }
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_cozycode890_guzz_core_rust_GuzzNative_size<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
) -> jlong {
    run(&mut env, 0, |_| Ok(buffer(handle)?.len() as jlong))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_cozycode890_guzz_core_rust_GuzzNative_read<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
    start: jlong,
    dst: JFloatArray<'local>,
    offset: jint,
    count: jint,
) {
    run(&mut env, (), |env| {
        let v = buffer(handle)?;
        let dst_len = env.get_array_length(&dst)? as i64;
        let (start_i, offset_i, count_i) = (start, offset as i64, count as i64);
        let end_i = start_i.saturating_add(count_i);
        if start_i < 0 || offset_i < 0 || count_i < 0 || end_i > v.len() as i64 || offset_i + count_i > dst_len {
            return Err(JniError::msg(format!(
                "guzz_native: đọc [{start}, {end_i}) ngoài [0, {}) hoặc offset {offset} + {count} quá mảng {dst_len}",
                v.len()
            )));
        }
        let a = start_i as usize;
        env.set_float_array_region(&dst, offset, &v[a..a + count as usize])?;
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_cozycode890_guzz_core_rust_GuzzNative_free<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
) {
    run(&mut env, (), |_| {
        if handle != 0 {
            // SAFETY: handle từ alloc, Kotlin giải phóng đúng một lần.
            drop(unsafe { Box::from_raw(handle as *mut Vec<f32>) });
        }
        Ok(())
    })
}

// ---------------------------------------------------------------------------------------------------------------------
// DSP: mỗi hàm gọi hàm `*_core` cùng tên trên cả bài, tại chỗ.

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_cozycode890_guzz_core_rust_GuzzNative_bandpass<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
    sample_rate: jint,
    low: jint,
    high: jint,
    order: jint,
) {
    run(&mut env, (), |_| {
        let v = buffer(handle)?;
        bandpass_filter_core(&mut v[..], sr_of(sample_rate)?, low as i64, high as i64, order as i64)?;
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_cozycode890_guzz_core_rust_GuzzNative_suppressTransients<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
    sample_rate: jint,
    threshold_db: jdouble,
) -> jdoubleArray {
    run(&mut env, ptr::null_mut(), |env| {
        let v = buffer(handle)?;
        let regions = suppress_transients_core(&mut v[..], sr_of(sample_rate)?, Some(threshold_db))?;
        // Phẳng 4 số mỗi vùng: đỡ phải dựng object Java cho từng vùng qua JNI.
        let flat: Vec<jdouble> = regions.iter().flat_map(|&(a, b, depth, at)| [a, b, depth, at]).collect();
        let arr = env.new_double_array(check_len(flat.len())?)?;
        env.set_double_array_region(&arr, 0, &flat)?;
        Ok(arr.into_raw())
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_cozycode890_guzz_core_rust_GuzzNative_reduceNoise<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
    sample_rate: jint,
    noise_sample_sec: jdouble,
    prop_decrease: jdouble,
) {
    run(&mut env, (), |_| {
        let v = buffer(handle)?;
        // Ghi đè thẳng vào bộ đệm: không cấp bản ra thứ hai cả bài (kết quả như reduce_noise_core từng bit).
        reduce_noise_inplace_core(&mut v[..], sr_of(sample_rate)?, noise_sample_sec, prop_decrease)?;
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_cozycode890_guzz_core_rust_GuzzNative_levelLoudness<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
    sample_rate: jint,
    window_sec: jdouble,
) {
    run(&mut env, (), |_| {
        let v = buffer(handle)?;
        level_loudness_core(&mut v[..], sr_of(sample_rate)?, Some(window_sec))?;
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_cozycode890_guzz_core_rust_GuzzNative_boostAndNormalize<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
    target_dbfs: jdouble,
) {
    run(&mut env, (), |_| {
        let v = buffer(handle)?;
        boost_and_normalize_core(&mut v[..], target_dbfs)?;
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_cozycode890_guzz_core_rust_GuzzNative_trimSilence<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
    sample_rate: jint,
    silence_thresh_offset: jdouble,
    min_silence_len: jint,
    keep_silence: jint,
) -> jlongArray {
    run(&mut env, ptr::null_mut(), |env| {
        let v = buffer(handle)?;
        let kept = trim_silence_core(
            v,
            sr_of(sample_rate)?,
            silence_thresh_offset,
            min_silence_len as i64,
            keep_silence as i64,
        )?;
        let mut flat: Vec<jlong> = Vec::with_capacity(kept.len() * 2);
        for r in &kept {
            if r.len() != 2 {
                return Err(JniError::msg(format!("guzz_native: khoảng cắt lặng lạ {r:?}")));
            }
            flat.push(r[0]);
            flat.push(r[1]);
        }
        let arr = env.new_long_array(check_len(flat.len())?)?;
        env.set_long_array_region(&arr, 0, &flat)?;
        Ok(arr.into_raw())
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_cozycode890_guzz_core_rust_GuzzNative_findSplitPoints<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
    sample_rate: jint,
    chunk_minutes: jdouble,
    search_seconds: jdouble,
    min_last_chunk_seconds: jdouble,
) -> jlongArray {
    run(&mut env, ptr::null_mut(), |env| {
        let v = buffer(handle)?;
        let points =
            find_split_points_core(&v[..], sr_of(sample_rate)?, chunk_minutes, search_seconds, min_last_chunk_seconds)?;
        let arr = env.new_long_array(check_len(points.len())?)?;
        env.set_long_array_region(&arr, 0, &points)?;
        Ok(arr.into_raw())
    })
}

// ---------------------------------------------------------------------------------------------------------------------
// Vào / ra âm thanh: giải mã, ghi PCM 16-bit / FLAC, bảng đổi thời gian

/// Móc dừng / tiến độ của bộ giải mã gọi `DecodeCallback` của Kotlin. Bộ giải mã chỉ gọi móc trên luồng JNI đã gọi vào
/// (luồng rayon không gắn JVM), nên dùng bản sao env của chính luồng này.
struct JniDecodeHooks<'a, 'local> {
    env: RefCell<JNIEnv<'local>>,
    callback: &'a JObject<'local>,
    /// Callback đã ném exception: mọi lời gọi JNI sau đó đều sai đặc tả, nên coi như Dừng và không gọi thêm.
    failed: Cell<bool>,
}

impl DecodeHooks for JniDecodeHooks<'_, '_> {
    fn should_stop(&self) -> bool {
        if self.failed.get() {
            return true;
        }
        let mut e = self.env.borrow_mut();
        match e.call_method(self.callback, "shouldStop", "()Z", &[]).and_then(|v| v.z()) {
            Ok(stop) => stop,
            Err(_) => {
                self.failed.set(true);
                true
            }
        }
    }

    fn on_progress(&self, fraction: f64) {
        if self.failed.get() {
            return;
        }
        let mut e = self.env.borrow_mut();
        if e.call_method(self.callback, "onProgress", "(D)V", &[JValue::Double(fraction)]).is_err() {
            self.failed.set(true);
        }
    }
}

/// Phần chung của decodePath / decodeFd: trả handle bộ đệm mới, 0 = không hỗ trợ (Kotlin dùng MediaCodec).
fn decode_with_callback<'local>(
    env: &mut JNIEnv<'local>,
    callback: &JObject<'local>,
    track: jint,
    sample_rate: jint,
    decode: impl FnOnce(u32, usize, &dyn DecodeHooks) -> DecodeOutcome,
) -> JniResult<jlong> {
    if callback.is_null() {
        return Err(JniError::msg("guzz_native: callback null"));
    }
    let sr = sr_of(sample_rate)? as u32;
    if track < 0 {
        return Err(JniError::msg(format!("guzz_native: luồng âm thanh âm ({track})")));
    }
    // SAFETY: bản sao chỉ dùng trong hàm này, trên cùng luồng, không sống quá frame JNI hiện tại.
    let hooks = JniDecodeHooks {
        env: RefCell::new(unsafe { env.unsafe_clone() }),
        callback,
        failed: Cell::new(false),
    };
    let outcome = decode(sr, track as usize, &hooks);
    if hooks.failed.get() {
        // Exception của callback đang chờ: run() để nguyên cho Kotlin thấy.
        return Err(JniError::Pending);
    }
    match outcome {
        Err(DecodeStopped) => Err(JniError::Stopped),
        // Rỗng cũng coi như không hỗ trợ: để MediaCodec quyết định (nó báo "không có dữ liệu âm thanh").
        Ok(None) => Ok(0),
        Ok(Some(v)) if v.is_empty() => Ok(0),
        Ok(Some(v)) => Ok(Box::into_raw(Box::new(v)) as jlong),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_cozycode890_guzz_core_rust_GuzzNative_decodePath<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    path: JString<'local>,
    track: jint,
    sample_rate: jint,
    callback: JObject<'local>,
) -> jlong {
    run(&mut env, 0, |env| {
        let p: String = env.get_string(&path)?.into();
        decode_with_callback(env, &callback, track, sample_rate, |sr, t, h| decode_path(&p, sr, t, Some(h)))
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_cozycode890_guzz_core_rust_GuzzNative_decodeFd<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    fd: jint,
    ext_hint: JString<'local>,
    track: jint,
    sample_rate: jint,
    callback: JObject<'local>,
) -> jlong {
    run(&mut env, 0, |env| {
        let hint: Option<String> = if ext_hint.is_null() {
            None
        } else {
            Some(env.get_string(&ext_hint)?.into())
        };
        let file = file_from_borrowed_fd(fd).map_err(|e| JniError::msg(format!("guzz_native: dup fd {fd}: {e}")))?;
        decode_with_callback(env, &callback, track, sample_rate, |sr, t, h| {
            decode_file(file, hint.as_deref(), sr, t, Some(h))
        })
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_cozycode890_guzz_core_rust_GuzzNative_writePcm16<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
    path: JString<'local>,
) {
    run(&mut env, (), |env| {
        let v = buffer(handle)?;
        let p: String = env.get_string(&path)?.into();
        write_pcm16(&v[..], Path::new(&p)).map_err(|e| JniError::msg(format!("Ghi {p} lỗi: {e}")))?;
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_cozycode890_guzz_core_rust_GuzzNative_writeFlac<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
    start: jlong,
    end: jlong,
    sample_rate: jint,
    path: JString<'local>,
) {
    run(&mut env, (), |env| {
        let v = buffer(handle)?;
        let p: String = env.get_string(&path)?.into();
        if start < 0 || end < start || end > v.len() as i64 {
            return Err(JniError::msg(format!(
                "guzz_native: khoảng FLAC [{start}, {end}) ngoài [0, {})",
                v.len()
            )));
        }
        let sr = sr_of(sample_rate)? as u32;
        write_flac(&v[start as usize..end as usize], sr, Path::new(&p))?;
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_cozycode890_guzz_core_rust_GuzzNative_timeMapJson<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    kept: JLongArray<'local>,
    sample_rate: jint,
    orig_duration: jdouble,
) -> jstring {
    run(&mut env, ptr::null_mut(), |env| {
        let n = env.get_array_length(&kept)?;
        if n % 2 != 0 {
            return Err(JniError::msg(format!("guzz_native: mảng khoảng giữ lại lẻ ({n} số)")));
        }
        let mut flat: Vec<jlong> = vec![0; n as usize];
        env.get_long_array_region(&kept, 0, &mut flat)?;
        let tm = TimeMap::from_kept_samples(&flat, sr_of(sample_rate)? as u32, orig_duration);
        Ok(env.new_string(tm.to_kotlin_json())?.into_raw())
    })
}

// ---------------------------------------------------------------------------------------------------------------------
// Tách giọng

/// Đọc PCM 16-bit LE mono thành float32 thang int16 / 32768 như `read_audio` của desktop. Đọc theo khối để không giữ
/// cùng lúc cả bản byte lẫn bản float của bài dài.
fn read_pcm16(path: &str) -> JniResult<Vec<f32>> {
    let file = File::open(path).map_err(|e| JniError::msg(format!("Không mở được {path}: {e}")))?;
    let bytes = file.metadata()?.len();
    let n = usize::try_from(bytes / 2).map_err(|_| JniError::msg(format!("{path} quá lớn")))?;
    let mut samples: Vec<f32> = Vec::new();
    samples
        .try_reserve_exact(n)
        .map_err(|e| JniError::msg(format!("Không cấp được {n} mẫu cho {path}: {e}")))?;
    let mut reader = BufReader::with_capacity(1 << 20, file);
    // Cỡ khối chẵn nên mỗi khối là số nguyên mẫu; byte lẻ cuối tệp (nếu có) bỏ như numpy.frombuffer theo int16.
    let mut block = vec![0u8; 1 << 16];
    let mut remaining = n * 2;
    while remaining > 0 {
        let take = remaining.min(block.len());
        reader
            .read_exact(&mut block[..take])
            .map_err(|e| JniError::msg(format!("Đọc {path} lỗi: {e}")))?;
        samples.extend(
            block[..take]
                .chunks_exact(2)
                .map(|p| i16::from_le_bytes([p[0], p[1]]) as f32 / 32768.0),
        );
        remaining -= take;
    }
    Ok(samples)
}

#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub extern "system" fn Java_io_github_cozycode890_guzz_core_rust_GuzzNative_diarizePcm16<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    pcm_path: JString<'local>,
    runtime_dir: JString<'local>,
    seg_model: JString<'local>,
    emb_model: JString<'local>,
    threads: jint,
    threshold: jdouble,
    num_speakers: jint,
    min_speakers: jint,
    max_speakers: jint,
    callback: JObject<'local>,
) -> jstring {
    run(&mut env, ptr::null_mut(), |env| {
        let pcm: String = env.get_string(&pcm_path)?.into();
        let runtime: String = env.get_string(&runtime_dir)?.into();
        let seg: String = env.get_string(&seg_model)?.into();
        let emb: String = env.get_string(&emb_model)?.into();
        if callback.is_null() {
            return Err(JniError::msg("guzz_native: callback null"));
        }

        let samples = read_pcm16(&pcm)?;
        // Mặc định như `diarization.py` của desktop; chỉ ngưỡng, số người và số luồng lấy từ Kotlin.
        let params = build_params(
            &runtime,
            &seg,
            &emb,
            None,
            "cpu",
            threads.max(0) as usize,
            0.1,
            threshold as f32,
            0.20,
            12,
            num_speakers.max(0) as usize,
            min_speakers.max(0) as usize,
            max_speakers.max(0) as usize,
            "centroid",
            true,
            0.0,
            0.0,
            16,
        );

        // Hai closure của diarize_samples_core đều cần JNIEnv (&mut) và được gọi tuần tự trên chính luồng này (không từ
        // luồng rayon), nên dùng chung một bản sao env trong RefCell là an toàn.
        // SAFETY: bản sao chỉ dùng trong hàm này, trên cùng luồng, không sống quá frame JNI hiện tại.
        let cb_env = RefCell::new(unsafe { env.unsafe_clone() });
        // Callback Java đã ném exception: mọi lời gọi JNI sau đó đều sai đặc tả, nên coi như Dừng và không gọi thêm.
        let java_failed = Cell::new(false);

        let should_stop = || -> bool {
            if java_failed.get() {
                return true;
            }
            let mut e = cb_env.borrow_mut();
            match e.call_method(&callback, "shouldStop", "()Z", &[]).and_then(|v| v.z()) {
                Ok(stop) => stop,
                Err(_) => {
                    java_failed.set(true);
                    true
                }
            }
        };
        let on_progress = |fraction: f64, step: &str| {
            if java_failed.get() {
                return;
            }
            let mut e = cb_env.borrow_mut();
            let result = (|| -> jni::errors::Result<()> {
                let s = e.new_string(step)?;
                let r = e.call_method(
                    &callback,
                    "onProgress",
                    "(DLjava/lang/String;)V",
                    &[JValue::Double(fraction), JValue::Object(&*s)],
                );
                // Xoá local ref ngay: bài dài gọi hàng nghìn lần, bảng local ref của JNI có hạn.
                let _ = e.delete_local_ref(s);
                r.map(|_| ())
            })();
            if result.is_err() {
                java_failed.set(true);
            }
        };

        let outcome = diarize_samples_core(&samples, &params, &should_stop, &on_progress);
        drop(samples);
        if java_failed.get() {
            // Exception từ callback (hay lỗi JNI) đã/chưa nằm sẵn: run() thấy exception đang chờ thì để nguyên.
            return Err(JniError::Pending);
        }
        let json = outcome?;
        Ok(env.new_string(json)?.into_raw())
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_cozycode890_guzz_core_rust_GuzzNative_checkEnv<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    runtime_dir: JString<'local>,
    seg_model: JString<'local>,
    emb_model: JString<'local>,
) -> jstring {
    run(&mut env, ptr::null_mut(), |env| {
        let runtime: String = env.get_string(&runtime_dir)?.into();
        let seg: String = env.get_string(&seg_model)?.into();
        let emb: String = env.get_string(&emb_model)?.into();
        let params = DiarizeParams {
            runtime_dir: runtime.into(),
            seg_model: seg.into(),
            emb_model: emb.into(),
            device: "cpu".to_string(),
            threads: 0,
            ..Default::default()
        };
        let json = check_diarization_env_core(&params)?;
        Ok(env.new_string(json)?.into_raw())
    })
}
