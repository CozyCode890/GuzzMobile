package io.github.cozycode890.guzz.core.rust

/**
 * Hàm JNI làm mượt / đặt tên người nói của crate Rust `guzz_native` (`native/guzz-native/src/jni_speaker.rs`). Bản thử
 * Rust (nhánh `rust-core`).
 *
 * Dữ liệu qua chuỗi JSON; phần tử là `{"start":…, "end":…, "speaker":…}`, cài đặt là object khoá theo tên trường của
 * `SpeakerOptions`. Lỗi bên Rust thành `RuntimeException`. Dùng qua [RustSpeakers], không gọi thẳng.
 */
object GuzzSpeakerNative {
    init {
        System.loadLibrary("guzz_native")
    }

    /** Trả `{"turns":[{start,end,speaker}],"changed":n}`. */
    @JvmStatic external fun processTurns(turnsJson: String, optsJson: String): String

    /**
     * Trả `{"changes":[{"i":…, "speaker":…, "density":…}],"count":n}`: các lần đổi nhãn theo đúng thứ tự Kotlin gán;
     * `density` = đổi bởi quy tắc mật độ (bản Kotlin đặt thêm `Span.review = false`).
     */
    @JvmStatic external fun smooth(
        itemsJson: String,
        turnsJson: String,
        sandwichMax: Double,
        sandwichGap: Double,
        window: Double,
        minSec: Double,
        preferPrimary: Boolean,
    ): String

    /** Nhãn người nói lâu nhất, `null` khi không ai có nhãn. */
    @JvmStatic external fun findMainSpeaker(itemsJson: String): String?

    /** Trả `[[nhãn gốc, tên], …]` theo thứ tự chèn. */
    @JvmStatic external fun buildNameMap(itemsJson: String, optsJson: String, primary: String?): String
}
