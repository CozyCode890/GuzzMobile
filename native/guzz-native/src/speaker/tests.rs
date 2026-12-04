//! So bản Rust với golden `testdata/golden/speaker/speaker.json` (do `tools/golden/gen_speaker.py` tạo từ speaker.py
//! của desktop), đúng các ca mà `SpeakerGoldenTest.kt` kiểm cho findMainSpeaker / smooth / processTurns / buildNameMap.
//! Số thực so từng bit, như test Kotlin.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use serde_json::Value;

use super::json::{self, num, parse, uint};
use super::*;

const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/golden/speaker/speaker.json");

fn golden() -> Value {
    let text = std::fs::read_to_string(GOLDEN).unwrap_or_else(|e| panic!("không đọc được {GOLDEN}: {e}"));
    parse(&text).expect("golden speaker.json")
}

fn opt_str(v: Option<&Value>) -> Option<String> {
    json::speaker(v).expect("chuỗi hoặc null")
}

/// Lượt nói golden: `[bắt đầu, kết thúc, người nói]`.
fn turns(v: &Value) -> Vec<Item> {
    v.as_array()
        .expect("mảng lượt")
        .iter()
        .map(|e| {
            let a = e.as_array().expect("lượt là mảng");
            Item { start: num(&a[0]).unwrap(), end: num(&a[1]).unwrap(), speaker: opt_str(a.get(2)) }
        })
        .collect()
}

/// Span golden: `[bắt đầu, kết thúc, nội dung, người nói, xem lại]`; chỉ lấy phần [Item].
fn spans(v: &Value) -> Vec<Item> {
    v.as_array()
        .expect("mảng span")
        .iter()
        .map(|e| {
            let a = e.as_array().expect("span là mảng");
            Item { start: num(&a[0]).unwrap(), end: num(&a[1]).unwrap(), speaker: opt_str(a.get(3)) }
        })
        .collect()
}

fn string_map(v: &Value) -> BTreeMap<String, String> {
    v.as_object()
        .expect("object")
        .iter()
        .map(|(k, x)| (k.clone(), x.as_str().expect("tên là chuỗi").to_string()))
        .collect()
}

/// Golden ghi dict của Python với khoá đã sắp, nên chỉ so được như map (Kotlin cũng so `Map.equals`, không theo thứ tự).
/// Thêm kiểm không có khoá trùng, vì bản Rust trả danh sách cặp.
fn as_map(pairs: &[(String, String)], what: &str) -> BTreeMap<String, String> {
    let m: BTreeMap<String, String> = pairs.iter().cloned().collect();
    assert_eq!(m.len(), pairs.len(), "{what}: khoá trùng trong {pairs:?}");
    m
}

/// So từng bit như `data class equals` của Kotlin (Double.compare): -0.0 khác 0.0.
fn assert_items_eq(expected: &[Item], got: &[Item], what: &str) {
    assert_eq!(expected.len(), got.len(), "{what}: số phần tử");
    for (i, (e, g)) in expected.iter().zip(got).enumerate() {
        assert!(
            e.start.to_bits() == g.start.to_bits() && e.end.to_bits() == g.end.to_bits() && e.speaker == g.speaker,
            "{what}[{i}]: cần {e:?}, được {g:?}"
        );
    }
}

fn cases<'a>(root: &'a Value, key: &str) -> &'a Vec<Value> {
    root[key].as_array().unwrap_or_else(|| panic!("golden thiếu {key}"))
}

fn turn_set(root: &Value, name: &str) -> Vec<Item> {
    turns(&root["turn_sets"][name])
}

#[test]
fn speaker_process_golden() {
    let root = golden();
    let cs = cases(&root, "process");
    assert!(!cs.is_empty());
    for c in cs {
        let name = c["name"].as_str().unwrap();
        let raw = turn_set(&root, c["set"].as_str().unwrap());
        let opts = json::options_from(&c["options"]).unwrap();
        let (processed, n) = process_turns(&raw, &opts);
        assert_items_eq(&turns(&c["processed"]), &processed, &format!("{name}: process_turns"));
        assert_eq!(uint(&c["num_changed"]).unwrap(), n, "{name}: số lượt đổi nhãn");
        let primary = find_main_speaker(&raw);
        assert_eq!(opt_str(c.get("primary")), primary, "{name}: find_main_speaker");
        let names = build_name_map(&processed, &opts, primary.as_deref());
        assert_eq!(string_map(&c["name_map"]), as_map(&names, name), "{name}: build_name_map");
        let names_self = build_name_map(&processed, &opts, None);
        assert_eq!(string_map(&c["name_map_self"]), as_map(&names_self, name), "{name}: build_name_map tự tính");
    }
}

#[test]
fn speaker_words_golden() {
    let root = golden();
    let cs = cases(&root, "words");
    assert!(!cs.is_empty());
    for c in cs {
        let name = c["name"].as_str().unwrap();
        let turns_in = turn_set(&root, c["set"].as_str().unwrap());
        let opts = json::options_from(&c["options"]).unwrap();
        // `assigned` là span sau assign_speakers, đúng đầu vào của smooth trong SpeakerGoldenTest.
        let mut items = spans(&c["assigned"]);
        let s = smooth(
            &items,
            &turns_in,
            opts.sandwich_max_sec,
            opts.sandwich_gap_sec,
            opts.density_window_sec,
            opts.density_min_sec,
            opts.label_main,
        );
        assert_eq!(uint(&c["smooth_changed"]).unwrap(), s.count, "{name}: smooth");
        assert_eq!(s.changes.len(), s.count, "{name}: số lần đổi ghi lại");
        s.apply(&mut items);
        let primary = find_main_speaker(&turns_in);
        assert_eq!(opt_str(c.get("primary")), primary, "{name}: find_main_speaker");
        let names = build_name_map(&items, &opts, primary.as_deref());
        assert_eq!(string_map(&c["name_map"]), as_map(&names, name), "{name}: build_name_map");
    }
}

#[test]
fn speaker_name_map_keeps_insertion_order() {
    let items = vec![
        Item::new(5.0, 6.0, Some("B")),
        Item::new(0.0, 1.0, Some("C")),
        Item::new(10.0, 40.0, Some("A")),
        Item::new(2.0, 3.0, None),
    ];
    let opts = Options::default();
    let got = build_name_map(&items, &opts, None);
    let want = vec![
        ("A".to_string(), "Giảng viên".to_string()),
        ("C".to_string(), "Người hỏi 1".to_string()),
        ("B".to_string(), "Người hỏi 2".to_string()),
    ];
    assert_eq!(want, got);
    let generic = build_name_map(&items, &Options { label_main: false, ..Options::default() }, Some("A"));
    assert_eq!(
        vec![
            ("C".to_string(), "Người nói 1".to_string()),
            ("B".to_string(), "Người nói 2".to_string()),
            ("A".to_string(), "Người nói 3".to_string()),
        ],
        generic
    );
    assert!(build_name_map(&[Item::new(0.0, 1.0, None)], &opts, Some("A")).is_empty());
}

#[test]
fn speaker_main_speaker_tie_keeps_first() {
    let items = vec![Item::new(0.0, 2.0, Some("X")), Item::new(2.0, 4.0, Some("Y")), Item::new(4.0, 5.0, None)];
    assert_eq!(Some("X".to_string()), find_main_speaker(&items));
    assert_eq!(None, find_main_speaker(&[Item::new(0.0, 1.0, None)]));
}

#[test]
fn speaker_smooth_marks_density_changes() {
    // Quy tắc kẹp đổi B (phần tử 1) về A; quy tắc mật độ đổi C (phần tử 3, người phụ nói quá ít) về A.
    let items = vec![
        Item::new(0.0, 10.0, Some("A")),
        Item::new(10.5, 11.0, Some("B")),
        Item::new(11.5, 30.0, Some("A")),
        Item::new(100.0, 101.0, Some("C")),
    ];
    let turns = items.clone();
    let s = smooth(&items, &turns, 3.0, 1.0, 60.0, 15.0, true);
    assert_eq!(2, s.count);
    assert_eq!(
        vec![
            Change { index: 1, speaker: Some("A".into()), density: false },
            Change { index: 3, speaker: Some("A".into()), density: true },
        ],
        s.changes
    );
    // prefer_primary = false: chỉ quy tắc kẹp.
    assert_eq!(1, smooth(&items, &turns, 3.0, 1.0, 60.0, 15.0, false).count);
}

#[test]
fn speaker_java_number_semantics() {
    assert_eq!(0.0f64.to_bits(), java_max(-0.0, 0.0).to_bits());
    assert_eq!(0.0f64.to_bits(), java_max(0.0, -0.0).to_bits());
    assert!(java_max(f64::NAN, 1.0).is_nan());
    assert!(java_max(1.0, f64::NAN).is_nan());
    assert_eq!(Ordering::Less, java_compare(-0.0, 0.0));
    assert_eq!(Ordering::Greater, java_compare(f64::NAN, f64::INFINITY));
    assert_eq!(Ordering::Equal, java_compare(f64::NAN, -f64::NAN));
}

#[test]
fn speaker_json_numbers_exact() {
    let v = parse(r#"{"a":[4095.1090000000004,-1.0E-5,"x\"1.5",null,true],"b":"2"}"#).unwrap();
    assert_eq!(4095.1090000000004f64.to_bits(), num(&v["a"][0]).unwrap().to_bits());
    assert_eq!((-1.0e-5f64).to_bits(), num(&v["a"][1]).unwrap().to_bits());
    assert_eq!(Some("x\"1.5"), v["a"][2].as_str());
    assert!(v["a"][3].is_null());
    assert_eq!(Some(true), v["a"][4].as_bool());
    // Nhãn người nói dạng chuỗi số vẫn là chuỗi, không bị đọc thành số.
    assert_eq!(Some("2"), v["b"].as_str());

    let items = vec![Item::new(0.1 + 0.2, 1.0 / 3.0, Some("Giảng viên")), Item::new(-0.0, 5e-324, None)];
    let text = json::items_to_value(&items).to_string();
    let back = json::items_from(&parse(&text).unwrap()).unwrap();
    assert_items_eq(&items, &back, "khứ hồi JSON");
}
