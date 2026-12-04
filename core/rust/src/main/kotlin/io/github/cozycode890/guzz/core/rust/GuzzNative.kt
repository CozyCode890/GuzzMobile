package io.github.cozycode890.guzz.core.rust

/**
 * Hàm JNI của crate Rust `guzz_native` (`native/guzz-native/src/jni_api.rs`). Bản thử Rust (nhánh `rust-core`).
 *
 * Bộ đệm âm thanh nằm trong bộ nhớ native (handle `Long`), vì bài 2 giờ ở 16 kHz là 460 MB float, quá heap Java. Lỗi bên
 * Rust thành `RuntimeException`; Dừng tách giọng thành `java.util.concurrent.CancellationException("STOPPED")`.
 * Dùng qua [RustDsp] và [RustSpeakerDiarizer], không gọi thẳng.
 */
object GuzzNative {
    init {
        System.loadLibrary("guzz_native")
    }

    /** Mở bộ đệm rỗng, dự trù [capacity] mẫu. */
    @JvmStatic external fun alloc(capacity: Long): Long

    @JvmStatic external fun append(handle: Long, src: FloatArray, count: Int)

    @JvmStatic external fun size(handle: Long): Long

    @JvmStatic external fun read(handle: Long, start: Long, dst: FloatArray, offset: Int, count: Int)

    /** Giải phóng bộ đệm; gọi đúng một lần cho mỗi handle. */
    @JvmStatic external fun free(handle: Long)

    @JvmStatic external fun bandpass(handle: Long, sampleRate: Int, low: Int, high: Int, order: Int)

    /** Phẳng, 4 số mỗi vùng: bắt đầu, kết thúc, độ sâu dB, lúc to nhất (giây). */
    @JvmStatic external fun suppressTransients(handle: Long, sampleRate: Int, thresholdDb: Double): DoubleArray

    @JvmStatic external fun reduceNoise(handle: Long, sampleRate: Int, noiseSampleSec: Double, propDecrease: Double)

    @JvmStatic external fun levelLoudness(handle: Long, sampleRate: Int, windowSec: Double)

    @JvmStatic external fun boostAndNormalize(handle: Long, targetDbfs: Double)

    /** Cắt lặng tại chỗ; trả các khoảng giữ lại dạng phẳng [a0, b0, a1, b1, …] (mẫu, trên âm thanh trước khi cắt). */
    @JvmStatic external fun trimSilence(
        handle: Long,
        sampleRate: Int,
        silenceThreshOffset: Double,
        minSilenceLen: Int,
        keepSilence: Int,
    ): LongArray

    @JvmStatic external fun findSplitPoints(
        handle: Long,
        sampleRate: Int,
        chunkMinutes: Double,
        searchSeconds: Double,
        minLastChunkSeconds: Double,
    ): LongArray

    /**
     * Giải mã tệp ở [path] bằng bộ giải mã Rust của bản PC (symphonia), luồng âm thanh thứ [track] (thứ tự trong các luồng
     * âm thanh), ra mono float [sampleRate] Hz. Trả handle bộ đệm mới (đóng bằng [free]); 0 = định dạng không hỗ trợ.
     * Dừng ([DecodeCallback.shouldStop]) thành `CancellationException("STOPPED")`.
     */
    @JvmStatic external fun decodePath(path: String, track: Int, sampleRate: Int, callback: DecodeCallback): Long

    /**
     * Như [decodePath] nhưng đọc từ bộ mô tả tệp [fd] (content:// mở bằng ContentResolver). Rust `dup` fd nên nơi gọi vẫn
     * tự đóng `ParcelFileDescriptor` của mình. [extHint]: đuôi gợi ý (vd "m4a"), có thể null.
     */
    @JvmStatic external fun decodeFd(fd: Int, extHint: String?, track: Int, sampleRate: Int, callback: DecodeCallback): Long

    /** Ghi cả bộ đệm ra [path] dạng PCM 16-bit LE (công thức `Pcm16.fromFloatDesktop`), qua `.part` rồi đổi tên. */
    @JvmStatic external fun writePcm16(handle: Long, path: String)

    /** Ghi mẫu [start, end) ra FLAC mono 16-bit (crate `flacenc`), qua `.part` rồi đổi tên. */
    @JvmStatic external fun writeFlac(handle: Long, start: Long, end: Long, sampleRate: Int, path: String)

    /**
     * Bảng đổi thời gian từ các khoảng giữ lại [kept] = [a0, b0, a1, b1, …] (mẫu); JSON `segments` (đủ độ chính xác),
     * `orig_duration`, `clean_duration`, `json` (= `TimeMap.toJson()`).
     */
    @JvmStatic external fun timeMapJson(kept: LongArray, sampleRate: Int, origDuration: Double): String

    /**
     * Tách giọng cả tệp PCM 16-bit LE mono 16 kHz; trả JSON cùng khoá `diarization_worker.py` của desktop.
     * [numSpeakers] / [minSpeakers] / [maxSpeakers] = 0: tự đoán.
     */
    @JvmStatic external fun diarizePcm16(
        pcmPath: String,
        runtimeDir: String,
        segModel: String,
        embModel: String,
        threads: Int,
        threshold: Double,
        numSpeakers: Int,
        minSpeakers: Int,
        maxSpeakers: Int,
        callback: DiarizeCallback,
    ): String

    /** Kiểm ONNX Runtime và hai model; trả JSON. */
    @JvmStatic external fun checkEnv(runtimeDir: String, segModel: String, embModel: String): String
}

/** Rust gọi trên chính luồng đã gọi [GuzzNative.decodePath] / [GuzzNative.decodeFd], ở vài mốc thô và mỗi 200 ms. */
interface DecodeCallback {
    /** `true` thì Rust bỏ dở và ném `CancellationException("STOPPED")`. */
    fun shouldStop(): Boolean

    /** [fraction] trong [0, 1]. */
    fun onProgress(fraction: Double)
}

/** Rust gọi tuần tự trên chính luồng đã gọi [GuzzNative.diarizePcm16]. */
interface DiarizeCallback {
    /** `true` thì Rust dừng ở lần báo tiến độ kế tiếp và ném `CancellationException("STOPPED")`. */
    fun shouldStop(): Boolean

    /** [fraction] trong [0, 1]; [step] là tên bước của pipeline Rust (segmentation, embeddings, …). */
    fun onProgress(fraction: Double, step: String)
}
