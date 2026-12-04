package io.github.cozycode890.guzz.core.rust

import io.github.cozycode890.guzz.core.speaker.NativeSpeakers
import io.github.cozycode890.guzz.core.speaker.Span
import io.github.cozycode890.guzz.core.speaker.SpeakerItem
import io.github.cozycode890.guzz.core.speaker.SpeakerOptions
import io.github.cozycode890.guzz.core.speaker.SpeakerTurn
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.double
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put

/**
 * Bản thử Rust của [NativeSpeakers]: làm mượt và đặt tên người nói bằng `guzz_native` ([GuzzSpeakerNative]). Gắn bằng
 * `Speakers.native = RustSpeakers`.
 *
 * Số thực đi qua JSON dạng `Double.toString()` (đủ chữ số để đọc lại đúng từng bit), Rust đọc bằng parse làm tròn đúng;
 * chiều về Rust in chuỗi ngắn nhất đọc lại đúng, Kotlin `toDouble()` đọc lại. Nên kết quả giống bản Kotlin từng bit.
 *
 * Không gọi lại `Speakers.findMainSpeaker` / `smooth` / `processTurns` / `buildNameMap`: các hàm đó chuyển sang đây khi
 * đã gắn (vòng vô hạn).
 */
object RustSpeakers : NativeSpeakers {
    private fun itemsJson(items: List<SpeakerItem>): String = buildJsonArray {
        for (x in items) {
            add(
                buildJsonObject {
                    put("start", x.start)
                    put("end", x.end)
                    put("speaker", x.speaker)
                },
            )
        }
    }.toString()

    private fun optionsJson(o: SpeakerOptions): String = buildJsonObject {
        put("smooth", o.smooth)
        put("sandwichMaxSec", o.sandwichMaxSec)
        put("sandwichGapSec", o.sandwichGapSec)
        put("densityWindowSec", o.densityWindowSec)
        put("densityMinSec", o.densityMinSec)
        put("mergeGapSec", o.mergeGapSec)
        put("labelMain", o.labelMain)
        put("mainLabel", o.mainLabel)
        put("otherLabel", o.otherLabel)
        put("genericLabel", o.genericLabel)
    }.toString()

    private fun speakerOf(e: JsonElement?): String? = e?.jsonPrimitive?.contentOrNull

    override fun processTurns(rawTurns: List<SpeakerTurn>, opts: SpeakerOptions): Pair<List<SpeakerTurn>, Int> {
        val root = Json.parseToJsonElement(GuzzSpeakerNative.processTurns(itemsJson(rawTurns), optionsJson(opts))).jsonObject
        val turns = root.getValue("turns").jsonArray.map {
            val o = it.jsonObject
            SpeakerTurn(o.getValue("start").jsonPrimitive.double, o.getValue("end").jsonPrimitive.double, speakerOf(o["speaker"]))
        }
        return turns to root.getValue("changed").jsonPrimitive.int
    }

    override fun smooth(
        items: List<SpeakerItem>,
        turns: List<SpeakerTurn>,
        sandwichMax: Double,
        sandwichGap: Double,
        window: Double,
        minSec: Double,
        preferPrimary: Boolean,
    ): Int {
        // Rust đọc bản chụp của items và turns rồi trả các lần đổi; bên gọi luôn truyền hai danh sách tách biệt (Kotlin
        // processTurns cũng truyền bản sao), nên đổi items không làm khác phép đo trên turns.
        val text = GuzzSpeakerNative.smooth(
            itemsJson(items), itemsJson(turns), sandwichMax, sandwichGap, window, minSec, preferPrimary,
        )
        val root = Json.parseToJsonElement(text).jsonObject
        for (c in root.getValue("changes").jsonArray) {
            val o = c.jsonObject
            val item = items[o.getValue("i").jsonPrimitive.int]
            item.speaker = speakerOf(o["speaker"])
            // Như densityRule của Kotlin: từ được trả về người nói chính thì bỏ dấu xem lại.
            if (o.getValue("density").jsonPrimitive.boolean && item is Span) item.review = false
        }
        return root.getValue("count").jsonPrimitive.int
    }

    override fun findMainSpeaker(items: List<SpeakerItem>): String? = GuzzSpeakerNative.findMainSpeaker(itemsJson(items))

    override fun buildNameMap(items: List<SpeakerItem>, opts: SpeakerOptions, primary: String?): LinkedHashMap<String, String> {
        val pairs: JsonArray = Json.parseToJsonElement(
            GuzzSpeakerNative.buildNameMap(itemsJson(items), optionsJson(opts), primary),
        ).jsonArray
        val out = LinkedHashMap<String, String>()
        for (p in pairs) {
            val a = p.jsonArray
            out[a[0].jsonPrimitive.content] = a[1].jsonPrimitive.content
        }
        return out
    }
}
