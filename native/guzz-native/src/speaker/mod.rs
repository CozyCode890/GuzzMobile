//! Làm mượt bản đồ người nói và gán nhãn (port của speaker.py / Speaker.kt), nhánh thử rust-core.
//!
//! Chỉ gồm phần chạy sau bước tách giọng: người nói chính, làm mượt (quy tắc kẹp + quy tắc mật độ), gộp lượt, đặt tên
//! "Giảng viên / Người hỏi N". Kết quả phải giống hệt `Speakers` của Kotlin (cùng golden `speaker.json`), nên mọi phép
//! tính số thực giữ đúng thứ tự và cách so sánh của bản Kotlin (kể cả `Math.max` và `Double.compareTo` của Java).

pub mod json;
#[cfg(test)]
mod tests;

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

/// Một phần tử có người nói và mốc thời gian (giây trên âm thanh đã làm sạch): lượt nói hoặc từ. Port của
/// `SpeakerItem` (Speaker.kt); trường `content` / `review` của `Span` không cần cho các hàm ở đây.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub start: f64,
    pub end: f64,
    pub speaker: Option<String>,
}

impl Item {
    pub fn new(start: f64, end: f64, speaker: Option<&str>) -> Self {
        Item { start, end, speaker: speaker.map(str::to_string) }
    }
}

/// Phần cài đặt `[SPEAKERS]` (làm mượt, gộp lượt, đặt tên). Port của `SpeakerOptions`; mặc định như desktop.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub smooth: bool,
    pub sandwich_max_sec: f64,
    pub sandwich_gap_sec: f64,
    pub density_window_sec: f64,
    pub density_min_sec: f64,
    pub merge_gap_sec: f64,
    pub label_main: bool,
    pub main_label: String,
    pub other_label: String,
    pub generic_label: String,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            smooth: true,
            sandwich_max_sec: 3.0,
            sandwich_gap_sec: 1.0,
            density_window_sec: 60.0,
            density_min_sec: 15.0,
            merge_gap_sec: 1.0,
            label_main: true,
            main_label: "Giảng viên".to_string(),
            other_label: "Người hỏi".to_string(),
            generic_label: "Người nói".to_string(),
        }
    }
}

/// Một lần đổi nhãn của [smooth], theo đúng thứ tự Kotlin gán.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    /// Chỉ số phần tử trong danh sách `items` truyền vào [smooth].
    pub index: usize,
    /// Nhãn mới (quy tắc kẹp có thể gán `None` khi hai bên đều chưa có người nói).
    pub speaker: Option<String>,
    /// Đổi bởi quy tắc mật độ: bản Kotlin lúc đó còn đặt `Span.review = false`, bên gọi phải làm theo.
    pub density: bool,
}

/// Kết quả của [smooth]: các lần đổi nhãn và số phần tử đã đổi (đếm như Kotlin, một phần tử đổi hai lần thì tính hai).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Smoothed {
    pub changes: Vec<Change>,
    pub count: usize,
}

impl Smoothed {
    /// Áp các lần đổi lên chính danh sách đã truyền vào [smooth] (theo thứ tự, nên lần sau đè lần trước).
    pub fn apply(&self, items: &mut [Item]) {
        for c in &self.changes {
            items[c.index].speaker = c.speaker.clone();
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Số thực theo kiểu Java: bản Kotlin chạy trên JVM, muốn giống từng bit thì các ca biên (NaN, -0.0) cũng phải như Java.

/// `Math.max` của Java (Kotlin `maxOf(Double, Double)`): NaN lan ra, và max(-0.0, 0.0) = 0.0. `f64::max` của Rust bỏ
/// qua NaN nên không dùng được.
fn java_max(a: f64, b: f64) -> f64 {
    if a.is_nan() {
        return a;
    }
    if a == 0.0 && b == 0.0 && a.to_bits() == (-0.0f64).to_bits() {
        return b;
    }
    if a >= b { a } else { b }
}

/// `Double.compare` của Java (Kotlin `sortedBy` trên Double): -0.0 < 0.0, mọi NaN bằng nhau và lớn hơn mọi số.
fn java_compare(a: f64, b: f64) -> Ordering {
    if a < b {
        return Ordering::Less;
    }
    if a > b {
        return Ordering::Greater;
    }
    // Bằng nhau hoặc có NaN: Java so theo doubleToLongBits (NaN chuẩn hoá) dưới dạng số nguyên có dấu.
    let bits = |x: f64| -> i64 { if x.is_nan() { 0x7ff8_0000_0000_0000_i64 } else { x.to_bits() as i64 } };
    bits(a).cmp(&bits(b))
}

fn bisect_left(a: &[f64], x: f64) -> usize {
    let (mut lo, mut hi) = (0usize, a.len());
    while lo < hi {
        let mid = (lo + hi) / 2;
        if a[mid] < x { lo = mid + 1 } else { hi = mid }
    }
    lo
}

fn bisect_right(a: &[f64], x: f64) -> usize {
    let (mut lo, mut hi) = (0usize, a.len());
    while lo < hi {
        let mid = (lo + hi) / 2;
        if x < a[mid] { hi = mid } else { lo = mid + 1 }
    }
    lo
}

// ---------------------------------------------------------------------------------------------------------------------
// Người nói chính

/// Cộng thời gian nói theo thứ tự gặp, lấy người lâu nhất; hoà thì người gặp trước (như `maxByOrNull` trên
/// `LinkedHashMap`, tức `max` trên dict của Python).
fn main_speaker_of<'a>(items: impl Iterator<Item = (Option<&'a str>, f64)>) -> Option<&'a str> {
    let mut names: Vec<&'a str> = Vec::new();
    let mut totals: Vec<f64> = Vec::new();
    let mut index: HashMap<&'a str, usize> = HashMap::new();
    for (speaker, duration) in items {
        let Some(s) = speaker else { continue };
        match index.get(s) {
            Some(&k) => totals[k] += duration,
            None => {
                index.insert(s, names.len());
                names.push(s);
                // Kotlin: `(total[s] ?: 0.0) + d`; giữ phép cộng với 0.0 để -0.0 ra 0.0 như bản đó.
                totals.push(0.0 + duration);
            }
        }
    }
    if names.is_empty() {
        return None;
    }
    let mut best = 0;
    for k in 1..names.len() {
        // `maxByOrNull` chỉ thay khi lớn hơn hẳn (`maxValue < v`), nên hoà giữ người trước.
        if totals[best] < totals[k] {
            best = k;
        }
    }
    Some(names[best])
}

/// Người nói lâu nhất, hoà thì người gặp trước. Port của Speaker.kt: `findMainSpeaker` (speaker.py: `find_main_speaker`).
pub fn find_main_speaker(items: &[Item]) -> Option<String> {
    main_speaker_of(items.iter().map(|x| (x.speaker.as_deref(), x.end - x.start))).map(str::to_string)
}

// ---------------------------------------------------------------------------------------------------------------------
// Làm mượt

/// Các khoảng [đầu, cuối] liên tiếp cùng người nói. Port của Speaker.kt: `blocks`.
fn blocks(speakers: &[Option<String>]) -> Vec<(usize, usize)> {
    let mut results = Vec::new();
    let mut i = 0;
    while i < speakers.len() {
        let mut j = i;
        while j + 1 < speakers.len() && speakers[j + 1] == speakers[i] {
            j += 1;
        }
        results.push((i, j));
        i = j + 1;
    }
    results
}

/// Quy tắc 1: khối ngắn kẹp giữa cùng một người, hai bên nghỉ không quá `sandwich_gap` → trả về người đó; lặp tới khi
/// không còn khối kẹp. Port của Speaker.kt: `sandwichRule`. Sửa `speakers` (bản làm việc) và ghi từng lần gán vào
/// `changes`.
fn sandwich_rule(
    starts: &[f64],
    ends: &[f64],
    speakers: &mut [Option<String>],
    sandwich_max: f64,
    sandwich_gap: f64,
    changes: &mut Vec<Change>,
) -> usize {
    let mut num_changed = 0;
    let mut changed_any = true;
    while changed_any {
        changed_any = false;
        let block = blocks(speakers);
        let mut k = 1;
        // Kotlin: `k < block.size - 1`; viết `k + 1 < len` để không tràn usize khi danh sách rỗng.
        while k + 1 < block.len() {
            let (a, b) = block[k];
            let prev = block[k - 1].1;
            let after = block[k + 1].0;
            if speakers[prev] == speakers[after]
                && ends[b] - starts[a] < sandwich_max
                && starts[a] - ends[prev] <= sandwich_gap
                && starts[after] - ends[b] <= sandwich_gap
            {
                let s = speakers[prev].clone();
                for x in a..=b {
                    speakers[x] = s.clone();
                    changes.push(Change { index: x, speaker: s.clone(), density: false });
                }
                num_changed += b - a + 1;
                changed_any = true;
                k += 2; // khối kế tiếp đã nhập vào khối trước, tính lại ở vòng sau
            } else {
                k += 1;
            }
        }
    }
    num_changed
}

/// Quy tắc 2: phần tử của người phụ mà trong ±`window` người phụ nói tổng cộng < `min_sec` → trả về người nói chính.
/// Đo bằng thời gian nói của lượt gốc (`turns`), không bằng thời lượng các từ. Port của Speaker.kt: `densityRule`.
fn density_rule(
    starts: &[f64],
    ends: &[f64],
    speakers: &mut [Option<String>],
    turns: &[Item],
    window: f64,
    min_sec: f64,
    changes: &mut Vec<Change>,
) -> usize {
    let Some(primary) = find_main_speaker(turns) else { return 0 };
    // Lượt không có người nói cũng tính là "người phụ", như `it.speaker != primary` của Kotlin. Đã sắp theo bắt đầu.
    let minor: Vec<&Item> = turns.iter().filter(|t| t.speaker.as_deref() != Some(primary.as_str())).collect();
    let minor_starts: Vec<f64> = minor.iter().map(|l| l.start).collect();
    let mut cumsum = vec![0.0f64; minor.len() + 1];
    for (i, l) in minor.iter().enumerate() {
        cumsum[i + 1] = cumsum[i] + (l.end - l.start);
    }
    // Gom trước rồi mới đổi, như Kotlin: đổi giữa chừng không ảnh hưởng phép đo (đo trên lượt gốc), nhưng giữ đúng thứ tự.
    let mut to_change = Vec::new();
    for (i, speaker) in speakers.iter().enumerate() {
        match speaker.as_deref() {
            None => continue,
            Some(s) if s == primary => continue,
            Some(_) => {}
        }
        let lo = bisect_left(&minor_starts, starts[i] - window);
        let hi = bisect_right(&minor_starts, ends[i] + window);
        if cumsum[hi] - cumsum[lo] < min_sec {
            to_change.push(i);
        }
    }
    for &i in &to_change {
        speakers[i] = Some(primary.clone());
        changes.push(Change { index: i, speaker: Some(primary.clone()), density: true });
    }
    to_change.len()
}

/// Sửa nhãn người nói gốc theo hai quy tắc; quy tắc 2 chỉ chạy khi `prefer_primary` và `min_sec > 0`. Không sửa
/// `items`: trả về các lần đổi theo đúng thứ tự Kotlin gán, kèm số phần tử đã đổi như Kotlin đếm ([Smoothed::apply] để
/// áp). `turns` là lượt gốc, tách biệt với `items` (Kotlin `processTurns` cũng truyền bản sao). Port của Speaker.kt:
/// `smooth` (speaker.py: `smooth`).
pub fn smooth(
    items: &[Item],
    turns: &[Item],
    sandwich_max: f64,
    sandwich_gap: f64,
    window: f64,
    min_sec: f64,
    prefer_primary: bool,
) -> Smoothed {
    let starts: Vec<f64> = items.iter().map(|x| x.start).collect();
    let ends: Vec<f64> = items.iter().map(|x| x.end).collect();
    let mut speakers: Vec<Option<String>> = items.iter().map(|x| x.speaker.clone()).collect();
    let mut changes = Vec::new();
    let mut count = sandwich_rule(&starts, &ends, &mut speakers, sandwich_max, sandwich_gap, &mut changes);
    if prefer_primary && min_sec > 0.0 {
        count += density_rule(&starts, &ends, &mut speakers, turns, window, min_sec, &mut changes);
    }
    Smoothed { changes, count }
}

// ---------------------------------------------------------------------------------------------------------------------
// Gộp lượt

/// Gộp hai lượt liền nhau của cùng một người cách nhau không quá `max_gap` giây. Port của Speaker.kt: `mergeTurns`.
pub fn merge_turns(items: &[Item], max_gap: f64) -> Vec<Item> {
    let mut result: Vec<Item> = Vec::new();
    for l in items {
        if let Some(last) = result.last_mut() {
            if last.speaker == l.speaker && l.start - last.end <= max_gap {
                last.end = java_max(last.end, l.end);
                continue;
            }
        }
        result.push(l.clone());
    }
    result
}

/// Cách trên máy + prompt: làm mượt (nếu bật) rồi gộp lượt. Trả về (lượt mới, số lượt đã đổi nhãn). Port của
/// Speaker.kt: `processTurns`.
pub fn process_turns(raw_turns: &[Item], opts: &Options) -> (Vec<Item>, usize) {
    let mut items = raw_turns.to_vec();
    let mut n = 0;
    if opts.smooth {
        let s = smooth(
            &items,
            raw_turns,
            opts.sandwich_max_sec,
            opts.sandwich_gap_sec,
            opts.density_window_sec,
            opts.density_min_sec,
            opts.label_main,
        );
        s.apply(&mut items);
        n = s.count;
    }
    (merge_turns(&items, opts.merge_gap_sec), n)
}

// ---------------------------------------------------------------------------------------------------------------------
// Đặt tên

/// Nhãn gốc → tên để đọc, giữ thứ tự chèn như `LinkedHashMap` của Kotlin. `primary` có trong `items` thì là người
/// chính, không thì tính trên chính `items`; những người còn lại đánh số theo thứ tự xuất hiện (sắp theo bắt đầu, sắp
/// ổn định). Port của Speaker.kt: `buildNameMap`.
pub fn build_name_map(items: &[Item], opts: &Options, primary: Option<&str>) -> Vec<(String, String)> {
    let mut idx: Vec<usize> = (0..items.len()).collect();
    // sort_by của Rust ổn định như `sortedBy` của Kotlin; so sánh theo Double.compare để -0.0 / NaN xếp giống hệt.
    idx.sort_by(|&a, &b| java_compare(items[a].start, items[b].start));
    let mut order: Vec<&str> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for &i in &idx {
        if let Some(s) = items[i].speaker.as_deref() {
            if seen.insert(s) {
                order.push(s);
            }
        }
    }
    let mut name_map: Vec<(String, String)> = Vec::with_capacity(order.len());
    if opts.label_main && !order.is_empty() {
        let main: String = match primary {
            Some(p) if seen.contains(p) => p.to_string(),
            // order không rỗng nên luôn có người nói chính (Kotlin dùng `!!` ở đây).
            _ => find_main_speaker(items).expect("build_name_map: có người nói mà không tìm được người chính"),
        };
        name_map.push((main.clone(), opts.main_label.clone()));
        let mut i = 1;
        for n in order {
            if n == main {
                continue;
            }
            name_map.push((n.to_string(), format!("{} {}", opts.other_label, i)));
            i += 1;
        }
    } else {
        for (i, n) in order.iter().enumerate() {
            name_map.push((n.to_string(), format!("{} {}", opts.generic_label, i + 1)));
        }
    }
    name_map
}
