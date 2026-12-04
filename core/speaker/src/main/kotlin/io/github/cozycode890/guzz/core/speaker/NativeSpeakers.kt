package io.github.cozycode890.guzz.core.speaker

/**
 * Bản cài khác (bản thử Rust, nhánh rust-core) cho bốn hàm làm mượt / đặt tên của [Speakers]. Gắn vào
 * [Speakers.native] thì các hàm đó chuyển sang đây; kết quả phải giống hệt bản Kotlin (cùng golden `speaker.json`).
 *
 * Bản cài không được gọi ngược lại các hàm này của [Speakers], vì chúng lại chuyển sang bản cài (vòng vô hạn).
 */
interface NativeSpeakers {
    /** Như [Speakers.processTurns]. */
    fun processTurns(rawTurns: List<SpeakerTurn>, opts: SpeakerOptions): Pair<List<SpeakerTurn>, Int>

    /**
     * Như [Speakers.smooth]: sửa nhãn của [items] tại chỗ, cùng tác dụng phụ (phần tử đổi bởi quy tắc mật độ mà là
     * [Span] thì `review = false`), trả về số phần tử đã đổi.
     */
    fun smooth(
        items: List<SpeakerItem>,
        turns: List<SpeakerTurn>,
        sandwichMax: Double,
        sandwichGap: Double,
        window: Double,
        minSec: Double,
        preferPrimary: Boolean,
    ): Int

    /** Như [Speakers.findMainSpeaker]. */
    fun findMainSpeaker(items: List<SpeakerItem>): String?

    /** Như [Speakers.buildNameMap]; thứ tự chèn của map giữ như bản Kotlin. */
    fun buildNameMap(items: List<SpeakerItem>, opts: SpeakerOptions, primary: String?): LinkedHashMap<String, String>
}
