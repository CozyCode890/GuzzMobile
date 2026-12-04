package io.github.cozycode890.guzz.core.rust

import android.content.Context
import io.github.cozycode890.guzz.core.speaker.DiarizationJson
import io.github.cozycode890.guzz.core.speaker.DiarizeRequest
import io.github.cozycode890.guzz.core.speaker.SpeakerDiarizer
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.job
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.double
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import java.util.Locale

/**
 * Bản thử Rust của [SpeakerDiarizer]: tách giọng cả bài một lượt bằng `guzz_native` (segmentation-3.0 + CAM++ bản HF,
 * phân cụm AHC centroid như desktop), không chia phần như [io.github.cozycode890.guzz.core.speaker.ChunkedDiarization].
 * Chạy ngay trong process app (không qua `:diarize`); huỷ coroutine thì Rust dừng ở lần báo tiến độ kế tiếp.
 *
 * @param threshold ngưỡng AHC (khoảng cách Euclid trên embedding chuẩn hoá), mặc định của desktop.
 */
class RustSpeakerDiarizer(
    context: Context,
    private val threshold: Double = 0.72,
    private val log: (String) -> Unit = {},
) : SpeakerDiarizer {
    private val appContext = context.applicationContext

    override suspend fun diarize(request: DiarizeRequest, onProgress: (Double) -> Unit): DiarizationJson =
        withContext(Dispatchers.Default) {
            val models = RustModels.ensure(appContext)
            val bounds = request.bounds
            // min == max > 0: số người cố định; còn lại để Rust đoán trong [min, max] (≤ 0 = không giới hạn).
            val fixed = bounds.min == bounds.max && bounds.min > 0
            val num = if (fixed) bounds.min else 0
            val min = if (fixed) 0 else bounds.min.coerceAtLeast(0)
            val max = if (fixed) 0 else bounds.max.coerceAtLeast(0)

            val job = coroutineContext.job
            val report = onProgress
            val callback = object : DiarizeCallback {
                private var lastStep: String? = null

                // Rust hỏi ở mỗi lần báo tiến độ: coroutine bị huỷ thì dừng ngay ở đó.
                override fun shouldStop(): Boolean = !job.isActive

                override fun onProgress(fraction: Double, step: String) {
                    if (step != lastStep) {
                        lastStep = step
                        log("Rust: bước $step")
                    }
                    report(fraction.coerceIn(0.0, 1.0))
                }
            }

            // Rust ném java.util.concurrent.CancellationException("STOPPED") khi dừng: chính là CancellationException
            // của coroutine, nên để nó đi ra như huỷ bình thường.
            val text = GuzzNative.diarizePcm16(
                request.pcm.absolutePath,
                appContext.applicationInfo.nativeLibraryDir,
                models.segmentation.absolutePath,
                models.embedding.absolutePath,
                0,
                threshold,
                num,
                min,
                max,
                callback,
            )

            val root = Json.parseToJsonElement(text).jsonObject
            val device = root["thiet_bi"]?.jsonPrimitive?.contentOrNull ?: "cpu"
            val duration = root.getValue("thoi_luong_giay").jsonPrimitive.double
            val processing = root["giay_xu_ly"]?.jsonPrimitive?.doubleOrNull ?: 0.0
            val raw = root["doan"]?.jsonArray.orEmpty().map {
                val o = it.jsonObject
                Triple(
                    o.getValue("bat_dau").jsonPrimitive.double,
                    o.getValue("ket_thuc").jsonPrimitive.double,
                    o.getValue("nguoi_noi").jsonPrimitive.content,
                )
            }.sortedBy { it.first }
            // Nhãn SPEAKER_NN của Rust → số theo thứ tự xuất hiện; DiarizationJson.build đánh lại SPEAKER_NN từ đó.
            val ids = LinkedHashMap<String, Int>()
            val turns = raw.map { (a, b, label) -> Triple(a, b, ids.getOrPut(label) { ids.size }) }

            val result = DiarizationJson.build(
                model = "guzz_native (Rust): segmentation-3.0 + campplus_zh_en_advanced HF a8055d6, " +
                    "AHC centroid t=$threshold",
                durationSec = duration,
                processingSec = processing,
                turns = turns,
                sherpa = buildJsonObject {
                    put("engine", "guzz_native")
                    put("thiet_bi", device)
                    put("nguong", threshold)
                    put("num", num)
                    put("min", min)
                    put("max", max)
                },
            ).copy(device = device)
            DiarizationJson.write(request.outFile, result)
            log(
                "Rust: tách giọng xong: ${result.numSpeakers} người, ${result.turns.size} lượt, " +
                    "${String.format(Locale.ROOT, "%.1f", processing)} s xử lý",
            )
            report(1.0)
            result
        }
}
