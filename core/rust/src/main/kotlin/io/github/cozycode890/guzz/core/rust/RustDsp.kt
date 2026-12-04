package io.github.cozycode890.guzz.core.rust

import io.github.cozycode890.guzz.core.audio.ClampRegion
import io.github.cozycode890.guzz.core.audio.NativeDsp
import io.github.cozycode890.guzz.core.audio.SampleRange
import io.github.cozycode890.guzz.core.common.audio.TimeMap
import java.io.File
import java.util.concurrent.atomic.AtomicLong

/** [NativeDsp] chạy các hàm `*_core` của `guzz_native` qua JNI ([GuzzNative]). */
object RustDsp : NativeDsp {
    override fun open(capacity: Long): NativeDsp.Buffer = RustBuffer(GuzzNative.alloc(capacity))

    override fun decode(
        path: String?,
        fd: Int,
        extHint: String?,
        audioTrack: Int,
        sampleRate: Int,
        progress: NativeDsp.DecodeProgress,
    ): NativeDsp.Buffer? {
        val callback = object : DecodeCallback {
            override fun shouldStop(): Boolean = progress.shouldStop()
            override fun onProgress(fraction: Double) = progress.onProgress(fraction)
        }
        val handle = if (path != null) {
            GuzzNative.decodePath(path, audioTrack, sampleRate, callback)
        } else {
            GuzzNative.decodeFd(fd, extHint, audioTrack, sampleRate, callback)
        }
        return if (handle == 0L) null else RustBuffer(handle)
    }

    override fun timeMap(kept: List<SampleRange>, sampleRate: Int, origDuration: Double): TimeMap {
        val flat = LongArray(kept.size * 2)
        kept.forEachIndexed { i, r ->
            flat[2 * i] = r.start
            flat[2 * i + 1] = r.end
        }
        return NativeDsp.parseTimeMap(GuzzNative.timeMapJson(flat, sampleRate, origDuration))
    }

    private class RustBuffer(handle: Long) : NativeDsp.Buffer {
        // AtomicLong: close có thể bị gọi lại (use + finally của nơi gọi); getAndSet(0) bảo đảm free đúng một lần, và
        // dùng sau khi đóng thì Rust nhận handle 0 và ném lỗi thay vì đọc bộ nhớ đã giải phóng.
        private val handle = AtomicLong(handle)

        private val h: Long get() = handle.get()

        // Hỏi lại native mỗi lần: sau cắt lặng số mẫu đổi.
        override val size: Long get() = GuzzNative.size(h)

        override fun read(start: Long, dst: FloatArray, offset: Int, count: Int) =
            GuzzNative.read(h, start, dst, offset, count)

        override fun append(src: FloatArray, count: Int) = GuzzNative.append(h, src, count)

        override fun bandpass(sampleRate: Int, low: Int, high: Int, order: Int) =
            GuzzNative.bandpass(h, sampleRate, low, high, order)

        override fun suppressTransients(sampleRate: Int, thresholdDb: Double): List<ClampRegion> {
            val f = GuzzNative.suppressTransients(h, sampleRate, thresholdDb)
            return List(f.size / 4) { i -> ClampRegion(f[4 * i], f[4 * i + 1], f[4 * i + 2], f[4 * i + 3]) }
        }

        override fun reduceNoise(sampleRate: Int, noiseSampleSec: Double, propDecrease: Double) =
            GuzzNative.reduceNoise(h, sampleRate, noiseSampleSec, propDecrease)

        override fun levelLoudness(sampleRate: Int, windowSec: Double) = GuzzNative.levelLoudness(h, sampleRate, windowSec)

        override fun boostAndNormalize(targetDbfs: Double) = GuzzNative.boostAndNormalize(h, targetDbfs)

        override fun trimSilence(
            sampleRate: Int,
            silenceThreshOffset: Double,
            minSilenceLen: Int,
            keepSilence: Int,
        ): List<SampleRange> {
            val f = GuzzNative.trimSilence(h, sampleRate, silenceThreshOffset, minSilenceLen, keepSilence)
            return List(f.size / 2) { i -> SampleRange(f[2 * i], f[2 * i + 1]) }
        }

        override fun findSplitPoints(
            sampleRate: Int,
            chunkMinutes: Double,
            searchSeconds: Double,
            minLastChunkSeconds: Double,
        ): List<Long> = GuzzNative.findSplitPoints(h, sampleRate, chunkMinutes, searchSeconds, minLastChunkSeconds).toList()

        override fun writePcm16(out: File) = GuzzNative.writePcm16(h, out.path)

        override fun writeFlac(range: SampleRange, sampleRate: Int, out: File) =
            GuzzNative.writeFlac(h, range.start, range.end, sampleRate, out.path)

        override fun close() {
            val old = handle.getAndSet(0L)
            if (old != 0L) GuzzNative.free(old)
        }
    }
}
