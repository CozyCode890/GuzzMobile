//! Lớp JNI cho `speaker` (lớp Kotlin `io.github.cozycode890.guzz.core.rust.GuzzSpeakerNative`).
//!
//! Dữ liệu qua chuỗi JSON: vài nghìn lượt / từ mỗi bài, dựng object Java cho từng phần tử qua JNI vừa chậm vừa dễ sai
//! hơn. Số thực đọc bằng `speaker::json` (làm tròn đúng, xem ở đó) nên kết quả giống bản Kotlin từng bit.
//!
//! Mỗi hàm bọc thân trong `catch_unwind` như `jni_api.rs`: panic chạy qua ranh giới `extern "system"` làm chết cả
//! process, nên đổi thành `RuntimeException` cho Kotlin thấy.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;

use jni::JNIEnv;
use jni::objects::{JClass, JString};
use jni::sys::{jboolean, jdouble, jstring};

use crate::speaker::{self, json};

const RUNTIME_EXCEPTION: &str = "java/lang/RuntimeException";

/// Lỗi của một lời gọi JNI, đổi thành exception Java ở [run].
enum JniError {
    /// Lỗi thường: ném `RuntimeException`.
    Msg(String),
    /// Đã có exception Java đang chờ (ném từ chính JNI): để nguyên cho Kotlin thấy, không ném đè.
    Pending,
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

type JniResult<T> = Result<T, JniError>;

/// Chạy [body], bắt panic, đổi lỗi thành exception Java; khi lỗi trả [fallback] (Java bỏ qua giá trị này vì đã có
/// exception). Chép từ `jni_api.rs`, bỏ nhánh Dừng (các hàm ở đây chạy nhanh, không hỏi Dừng).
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
        JniError::Msg(m) => env.throw_new(RUNTIME_EXCEPTION, m),
    };
    fallback
}

/// Chuỗi Java bắt buộc khác null.
fn read_string(env: &mut JNIEnv<'_>, s: &JString<'_>, what: &str) -> JniResult<String> {
    if s.is_null() {
        return Err(JniError::Msg(format!("guzz_native: {what} null")));
    }
    Ok(env.get_string(s)?.into())
}

fn new_string(env: &mut JNIEnv<'_>, s: &str) -> JniResult<jstring> {
    Ok(env.new_string(s)?.into_raw())
}

fn items_arg(env: &mut JNIEnv<'_>, s: &JString<'_>, what: &str) -> JniResult<Vec<speaker::Item>> {
    let text = read_string(env, s, what)?;
    Ok(json::items_from(&json::parse(&text)?).map_err(|e| format!("{what}: {e}"))?)
}

fn options_arg(env: &mut JNIEnv<'_>, s: &JString<'_>) -> JniResult<speaker::Options> {
    let text = read_string(env, s, "optsJson")?;
    Ok(json::options_from(&json::parse(&text)?).map_err(|e| format!("optsJson: {e}"))?)
}

/// `processTurns(turnsJson, optsJson)` → `{"turns":[{start,end,speaker}],"changed":n}`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_cozycode890_guzz_core_rust_GuzzSpeakerNative_processTurns<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    turns_json: JString<'local>,
    opts_json: JString<'local>,
) -> jstring {
    run(&mut env, ptr::null_mut(), |env| {
        let raw = items_arg(env, &turns_json, "turnsJson")?;
        let opts = options_arg(env, &opts_json)?;
        let (turns, changed) = speaker::process_turns(&raw, &opts);
        new_string(env, &json::processed_to_string(&turns, changed))
    })
}

/// `smooth(itemsJson, turnsJson, …)` → `{"changes":[{"i","speaker","density"}],"count":n}`. `density` = đổi bởi quy tắc
/// mật độ: Kotlin phải đặt `Span.review = false` cho phần tử đó như bản gốc.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub extern "system" fn Java_io_github_cozycode890_guzz_core_rust_GuzzSpeakerNative_smooth<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    items_json: JString<'local>,
    turns_json: JString<'local>,
    sandwich_max: jdouble,
    sandwich_gap: jdouble,
    window: jdouble,
    min_sec: jdouble,
    prefer_primary: jboolean,
) -> jstring {
    run(&mut env, ptr::null_mut(), |env| {
        let items = items_arg(env, &items_json, "itemsJson")?;
        let turns = items_arg(env, &turns_json, "turnsJson")?;
        let s = speaker::smooth(&items, &turns, sandwich_max, sandwich_gap, window, min_sec, prefer_primary != 0);
        new_string(env, &json::smoothed_to_string(&s))
    })
}

/// `findMainSpeaker(itemsJson)` → nhãn, hoặc null khi không ai có nhãn.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_cozycode890_guzz_core_rust_GuzzSpeakerNative_findMainSpeaker<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    items_json: JString<'local>,
) -> jstring {
    run(&mut env, ptr::null_mut(), |env| {
        let items = items_arg(env, &items_json, "itemsJson")?;
        match speaker::find_main_speaker(&items) {
            Some(s) => new_string(env, &s),
            None => Ok(ptr::null_mut()),
        }
    })
}

/// `buildNameMap(itemsJson, optsJson, primary)` → `[[nhãn gốc, tên], …]` theo thứ tự chèn.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_cozycode890_guzz_core_rust_GuzzSpeakerNative_buildNameMap<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    items_json: JString<'local>,
    opts_json: JString<'local>,
    primary: JString<'local>,
) -> jstring {
    run(&mut env, ptr::null_mut(), |env| {
        let items = items_arg(env, &items_json, "itemsJson")?;
        let opts = options_arg(env, &opts_json)?;
        // primary null là hợp lệ (Kotlin `primary: String? = null`): tự tính trên items.
        let primary: Option<String> = if primary.is_null() { None } else { Some(env.get_string(&primary)?.into()) };
        let map = speaker::build_name_map(&items, &opts, primary.as_deref());
        new_string(env, &json::name_map_to_string(&map))
    })
}
