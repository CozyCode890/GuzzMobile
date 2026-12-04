//! Đọc / ghi JSON cho [super] (lớp JNI và golden test).
//!
//! serde_json mặc định (không bật tính năng `float_roundtrip`) đọc số thực nhiều chữ số có thể lệch 1 ULP, mà kết quả
//! phải giống Kotlin từng bit. Nên trước khi đưa cho serde_json, mọi số được bọc thành chuỗi ([quote_numbers]) rồi đọc
//! bằng `str::parse::<f64>` (làm tròn đúng). Chiều ghi thì serde_json dùng ryu (chuỗi ngắn nhất đọc lại đúng), Kotlin
//! `toDouble()` đọc lại được đúng từng bit.

use serde_json::{Map, Value, json};

use super::{Item, Options, Smoothed};

/// Bọc mọi số (ngoài chuỗi) của văn bản JSON trong dấu nháy: `[1.5, "a"]` → `["1.5", "a"]`.
///
/// Làm trên byte: mọi ký tự cấu trúc của JSON là ASCII, còn byte của ký tự UTF-8 nhiều byte luôn ≥ 0x80 nên không bị
/// nhầm.
pub fn quote_numbers(text: &str) -> String {
    let b = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len() + b.len() / 4);
    let mut in_str = false;
    let mut escaped = false;
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if in_str {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == b'\\' {
                escaped = true;
            } else if c == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if c == b'"' {
            in_str = true;
            out.push(c);
            i += 1;
            continue;
        }
        if c == b'-' || c.is_ascii_digit() {
            let s = i;
            while i < b.len() && matches!(b[i], b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E') {
                i += 1;
            }
            out.push(b'"');
            out.extend_from_slice(&b[s..i]);
            out.push(b'"');
            continue;
        }
        out.push(c);
        i += 1;
    }
    // Chỉ chèn dấu nháy ASCII ở ranh giới ký tự ASCII, nên vẫn là UTF-8 hợp lệ.
    String::from_utf8(out).expect("quote_numbers: UTF-8 hỏng")
}

/// Đọc văn bản JSON, số thành `Value::String` (xem [quote_numbers]).
pub fn parse(text: &str) -> Result<Value, String> {
    serde_json::from_str(&quote_numbers(text)).map_err(|e| format!("JSON lỗi: {e}"))
}

/// Số thực của một giá trị đã qua [parse] (chấp nhận cả số chưa bọc).
pub fn num(v: &Value) -> Result<f64, String> {
    match v {
        Value::String(s) => s.parse::<f64>().map_err(|e| format!("không đọc được số '{s}': {e}")),
        Value::Number(n) => n.as_f64().ok_or_else(|| format!("số lạ {n}")),
        other => Err(format!("cần số, gặp {other}")),
    }
}

/// Số nguyên không âm của một giá trị đã qua [parse].
pub fn uint(v: &Value) -> Result<usize, String> {
    match v {
        Value::String(s) => s.parse::<usize>().map_err(|e| format!("không đọc được số nguyên '{s}': {e}")),
        Value::Number(n) => n.as_u64().map(|x| x as usize).ok_or_else(|| format!("số nguyên lạ {n}")),
        other => Err(format!("cần số nguyên, gặp {other}")),
    }
}

/// Nhãn người nói: chuỗi hoặc `null`.
pub fn speaker(v: Option<&Value>) -> Result<Option<String>, String> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(other) => Err(format!("nhãn người nói lạ: {other}")),
    }
}

/// Danh sách `[{"start":…, "end":…, "speaker":…}, …]` (dạng Kotlin gửi qua JNI).
pub fn items_from(v: &Value) -> Result<Vec<Item>, String> {
    let arr = v.as_array().ok_or("cần mảng phần tử")?;
    arr.iter()
        .map(|e| -> Result<Item, String> {
            let o = e.as_object().ok_or("phần tử phải là object")?;
            Ok(Item {
                start: num(o.get("start").ok_or("thiếu start")?)?,
                end: num(o.get("end").ok_or("thiếu end")?)?,
                speaker: speaker(o.get("speaker"))?,
            })
        })
        .collect()
}

/// [Options] từ object JSON. Khoá theo tên Kotlin (`sandwichMaxSec`), hoặc theo tên desktop / golden
/// (`sandwich_max_sec`); thiếu khoá thì lấy mặc định.
pub fn options_from(v: &Value) -> Result<Options, String> {
    let o = v.as_object().ok_or("cài đặt phải là object")?;
    let get = |camel: &str, snake: &str| -> Option<Value> { o.get(camel).or_else(|| o.get(snake)).cloned() };
    let d = Options::default();
    let f = |camel: &str, snake: &str, def: f64| -> Result<f64, String> {
        match get(camel, snake) {
            Some(x) => num(&x),
            None => Ok(def),
        }
    };
    let b = |camel: &str, snake: &str, def: bool| -> Result<bool, String> {
        match get(camel, snake) {
            Some(Value::Bool(x)) => Ok(x),
            Some(other) => Err(format!("{camel}: cần true/false, gặp {other}")),
            None => Ok(def),
        }
    };
    let s = |camel: &str, snake: &str, def: &str| -> Result<String, String> {
        match get(camel, snake) {
            Some(Value::String(x)) => Ok(x),
            Some(other) => Err(format!("{camel}: cần chuỗi, gặp {other}")),
            None => Ok(def.to_string()),
        }
    };
    Ok(Options {
        smooth: b("smooth", "smooth", d.smooth)?,
        sandwich_max_sec: f("sandwichMaxSec", "sandwich_max_sec", d.sandwich_max_sec)?,
        sandwich_gap_sec: f("sandwichGapSec", "sandwich_gap_sec", d.sandwich_gap_sec)?,
        density_window_sec: f("densityWindowSec", "density_window_sec", d.density_window_sec)?,
        density_min_sec: f("densityMinSec", "density_min_sec", d.density_min_sec)?,
        merge_gap_sec: f("mergeGapSec", "merge_gap_sec", d.merge_gap_sec)?,
        label_main: b("labelMain", "label_main", d.label_main)?,
        main_label: s("mainLabel", "main_label", &d.main_label)?,
        other_label: s("otherLabel", "other_label", &d.other_label)?,
        generic_label: s("genericLabel", "generic_label", &d.generic_label)?,
    })
}

/// `[{"start":…, "end":…, "speaker":…}, …]`.
pub fn items_to_value(items: &[Item]) -> Value {
    Value::Array(
        items
            .iter()
            .map(|x| {
                let mut o = Map::new();
                o.insert("start".into(), json!(x.start));
                o.insert("end".into(), json!(x.end));
                o.insert("speaker".into(), json!(x.speaker));
                Value::Object(o)
            })
            .collect(),
    )
}

/// `{"turns":[…], "changed": n}` cho `processTurns`.
pub fn processed_to_string(turns: &[Item], changed: usize) -> String {
    json!({ "turns": items_to_value(turns), "changed": changed }).to_string()
}

/// `{"changes":[{"i":…, "speaker":…, "density":…}], "count": n}` cho `smooth`.
pub fn smoothed_to_string(s: &Smoothed) -> String {
    let changes: Vec<Value> = s
        .changes
        .iter()
        .map(|c| json!({ "i": c.index, "speaker": c.speaker, "density": c.density }))
        .collect();
    json!({ "changes": changes, "count": s.count }).to_string()
}

/// `[[nhãn gốc, tên], …]` theo thứ tự chèn, cho `buildNameMap`.
pub fn name_map_to_string(map: &[(String, String)]) -> String {
    Value::Array(map.iter().map(|(k, v)| json!([k, v])).collect()).to_string()
}
