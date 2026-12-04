package io.github.cozycode890.guzz.core.audio

import io.github.cozycode890.guzz.core.common.audio.TimeMap
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.double
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import java.io.Closeable
import java.io.File

/**
 * Bản thử Rust (nhánh `rust-core`): các hàm DSP của `guzz_native` (crate Rust của desktop) chạy trên cả bài nằm trong bộ
 * nhớ native, như desktop gọi trên mảng NumPy. Kotlin vẫn giữ thứ tự bước, nhật ký, tiến độ và Dừng (giữa các bước).
 * Bản Android ở `:core:rust` (JNI); để `null` thì [ChunkPreparer] chạy bản Kotlin như cũ.
 */
interface NativeDsp {
    /** Mở một bộ đệm rỗng, dự trù [capacity] mẫu. */
    fun open(capacity: Long): Buffer

    /**
     * Giải mã bằng bộ giải mã Rust của bản PC (symphonia) ra bộ đệm mono [sampleRate] Hz. Nguồn là [path] nếu khác null,
     * không thì bộ mô tả tệp [fd] (nơi gọi vẫn tự đóng fd của mình) với đuôi gợi ý [extHint]. [audioTrack] = thứ tự
     * trong các luồng âm thanh. `null` = định dạng không hỗ trợ (nơi gọi dùng bộ giải mã khác). Dừng: [progress] trả
     * `true` ở [DecodeProgress.shouldStop] thì ném `CancellationException`.
     */
    fun decode(path: String?, fd: Int, extHint: String?, audioTrack: Int, sampleRate: Int, progress: DecodeProgress): Buffer?

    /**
     * Bảng đổi thời gian từ các khoảng [kept] (mẫu, trên âm thanh trước khi cắt), dựng bằng Rust. Port của
     * audio_processing.py: `TimeMap`; kết quả như `TimeMap(kept.map { a / sr to b / sr }, origDuration)`.
     */
    fun timeMap(kept: List<SampleRange>, sampleRate: Int, origDuration: Double): TimeMap

    /** Móc của [decode]; Rust gọi trên chính luồng đã gọi [decode]. */
    interface DecodeProgress {
        fun shouldStop(): Boolean
        fun onProgress(fraction: Double)
    }

    /** Bộ đệm float32 mono trong bộ nhớ native; mỗi hàm biến đổi tại chỗ như hàm cùng tên của audio_processing.py. */
    interface Buffer : Closeable, io.github.cozycode890.guzz.core.audio.pcm.SampleSource {
        fun append(src: FloatArray, count: Int)
        fun bandpass(sampleRate: Int, low: Int, high: Int, order: Int = 5)

        /** Vùng đã ghìm: (bắt đầu, kết thúc, độ sâu dB, lúc to nhất), giây. */
        fun suppressTransients(sampleRate: Int, thresholdDb: Double): List<ClampRegion>
        fun reduceNoise(sampleRate: Int, noiseSampleSec: Double, propDecrease: Double)
        fun levelLoudness(sampleRate: Int, windowSec: Double)
        fun boostAndNormalize(targetDbfs: Double)

        /** Cắt lặng tại chỗ; trả các khoảng [a, b) (mẫu, trên âm thanh trước khi cắt) được giữ. */
        fun trimSilence(sampleRate: Int, silenceThreshOffset: Double, minSilenceLen: Int, keepSilence: Int): List<SampleRange>
        fun findSplitPoints(sampleRate: Int, chunkMinutes: Double, searchSeconds: Double, minLastChunkSeconds: Double): List<Long>

        /** Cả bộ đệm ra [out] dạng PCM 16-bit LE (công thức `Pcm16.fromFloatDesktop`), qua `.part` rồi đổi tên. */
        fun writePcm16(out: File)

        /** Mẫu [range] ra FLAC mono 16-bit (cùng công thức int16), qua `.part` rồi đổi tên. */
        fun writeFlac(range: SampleRange, sampleRate: Int, out: File)
    }

    companion object {
        /** Đọc JSON bảng đổi thời gian của Rust (`timeMapJson`): đoạn đủ độ chính xác nên dựng lại y như bản Kotlin. */
        fun parseTimeMap(json: String): TimeMap {
            val o = Json.parseToJsonElement(json).jsonObject
            val segments = o.getValue("segments").jsonArray.map {
                val p = it.jsonArray
                p[0].jsonPrimitive.double to p[1].jsonPrimitive.double
            }
            return TimeMap(segments, o.getValue("orig_duration").jsonPrimitive.double)
        }
    }
}
