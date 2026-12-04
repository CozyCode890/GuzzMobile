package io.github.cozycode890.guzz.core.audio

import java.io.Closeable

/**
 * Bản thử Rust (nhánh `rust-core`): các hàm DSP của `guzz_native` (crate Rust của desktop) chạy trên cả bài nằm trong bộ
 * nhớ native, như desktop gọi trên mảng NumPy. Kotlin vẫn giữ thứ tự bước, nhật ký, tiến độ và Dừng (giữa các bước).
 * Bản Android ở `:core:rust` (JNI); để `null` thì [ChunkPreparer] chạy bản Kotlin như cũ.
 */
interface NativeDsp {
    /** Mở một bộ đệm rỗng, dự trù [capacity] mẫu. */
    fun open(capacity: Long): Buffer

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
    }
}
