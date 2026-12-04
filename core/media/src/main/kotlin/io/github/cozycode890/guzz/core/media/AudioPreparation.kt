package io.github.cozycode890.guzz.core.media

import android.content.Context
import android.os.SystemClock
import io.github.cozycode890.guzz.core.audio.ChunkList
import io.github.cozycode890.guzz.core.audio.ChunkPreparer
import io.github.cozycode890.guzz.core.audio.ChunkSettings
import io.github.cozycode890.guzz.core.audio.CleanSettings
import io.github.cozycode890.guzz.core.audio.SampleRange
import io.github.cozycode890.guzz.core.audio.PrepareListener
import io.github.cozycode890.guzz.core.audio.PrepareStep
import io.github.cozycode890.guzz.core.audio.pcm.Pcm16File
import io.github.cozycode890.guzz.core.common.settings.SettingKeys
import io.github.cozycode890.guzz.core.common.settings.Settings
import java.io.File

/** Nghe cả bước giải mã lẫn các bước của [ChunkPreparer]; [checkCancelled] chung cho cả hai. */
interface PreparationListener : DecodeListener, PrepareListener {
    fun onTracks(tracks: List<AudioTrackInfo>, chosen: AudioTrackInfo) {}

    /** Một dòng nhật ký của bước làm sạch đầy đủ (Stage 7). */
    fun log(message: String) {}

    override fun checkCancelled() {}
}

/** Kết quả một lần chuẩn bị: luồng đã chọn, thông tin giải mã, danh sách đoạn, thời gian từng bước (ms). */
data class PreparationResult(
    val tracks: List<AudioTrackInfo>,
    val track: AudioTrackInfo,
    val decode: DecodeResult,
    val chunks: ChunkList,
    val decodeMs: Long,
    val prepareMs: Long,
)

/**
 * Từ một tệp âm thanh / video ra các đoạn FLAC + `danh_sach_doan.json` trong [folder]: chọn luồng âm thanh, kiểm chỗ
 * trống (D44), giải mã ra `goc.pcm`, rồi [ChunkPreparer] (làm sạch theo [CleanSettings], Stage 7). Phần "nguồn âm
 * thanh" + `prepare_chunks` của transcribe.py; dùng lại đoạn đã cắt (cache theo mã băm) là việc của `:core:pipeline`.
 */
class AudioPreparation(
    private val context: Context,
    /** Bản thử Rust (nhánh `rust-core`): DSP của `guzz_native`; `null` thì bản Kotlin. */
    private val nativeDsp: io.github.cozycode890.guzz.core.audio.NativeDsp? = null,
) {

    fun run(
        input: MediaInput,
        audioTrack: String,
        settings: ChunkSettings,
        folder: File,
        listener: PreparationListener = object : PreparationListener {},
        digest: String = "",
        clean: CleanSettings = CleanSettings.OFF,
        saveClean: Boolean = false,
        saveExtracted: Boolean = false,
    ): PreparationResult {
        folder.mkdirs()
        File(folder, ChunkPreparer.CHUNK_LIST_FILE).delete()
        val raw = File(folder, RAW_PCM_FILE)
        val t0 = SystemClock.elapsedRealtime()
        val (tracks, track, decoded) = input.open(context).use { media ->
            val tracks = AudioTracks.list(media.extractor)
            val track = AudioTracks.select(tracks, audioTrack)
                ?: throw NoAudioException("${input.name} không có luồng âm thanh nào.")
            listener.onTracks(tracks, track)
            StorageCheck.ensureSpace(folder, track.durationUs)
            Triple(tracks, track, AudioDecoder(SAMPLE_RATE).decode(media.extractor, track, raw, listener))
        }
        val t1 = SystemClock.elapsedRealtime()
        val chunks = Pcm16File(raw).use { pcm ->
            ChunkPreparer(settings, FlacEncoder(), nativeDsp = nativeDsp).prepare(
                pcm, SAMPLE_RATE, input.name, folder, listener, digest, clean = clean, log = listener::log,
            )
        }
        val cleanFlac = File(folder, CLEAN_AUDIO_FILE)
        cleanFlac.delete()
        if (saveClean) {
            // Như need_clean của desktop: âm thanh đã làm sạch (sau cắt lặng) ra sach.flac, chép cạnh bản chép lời sau.
            Pcm16File(File(folder, ChunkPreparer.CLEAN_PCM_FILE)).use { clean ->
                FlacEncoder().encode(clean, SampleRange(0, clean.size), SAMPLE_RATE, cleanFlac)
            }
        }
        val extracted = File(folder, EXTRACTED_AUDIO_FILE)
        extracted.delete()
        if (saveExtracted) {
            // save_extracted của desktop (Stage 8 G2): âm thanh đã giải mã, trước làm sạch. Mã hoá trước khi pipeline xoá
            // goc.pcm (D66). Desktop giữ tần số gốc; ở đây là 16 kHz một kênh như goc.pcm, đủ để nghe lại lời nói.
            Pcm16File(raw).use { pcm -> FlacEncoder().encode(pcm, SampleRange(0, pcm.size), SAMPLE_RATE, extracted) }
        }
        val t2 = SystemClock.elapsedRealtime()
        return PreparationResult(tracks, track, decoded, chunks, t1 - t0, t2 - t1)
    }

    companion object {
        const val RAW_PCM_FILE = "goc.pcm"
        const val CLEAN_AUDIO_FILE = "sach.flac"
        const val EXTRACTED_AUDIO_FILE = "am_thanh.flac"

        /** Tần số xử lý cố định (mục "Mặc định kỹ thuật" của Stage 2). */
        const val SAMPLE_RATE = 16_000

        /** Đọc [ChunkSettings] từ cài đặt của app. */
        suspend fun chunkSettings(settings: Settings) = ChunkSettings(
            targetDbfs = settings.get(SettingKeys.TARGET_DBFS),
            trimSilence = settings.get(SettingKeys.TRIM_SILENCE),
            minSilenceLen = settings.get(SettingKeys.MIN_SILENCE_LEN),
            silenceThreshOffset = settings.get(SettingKeys.SILENCE_THRESH_OFFSET),
            keepSilence = settings.get(SettingKeys.KEEP_SILENCE),
            chunkMinutes = settings.get(SettingKeys.CHUNK_MINUTES),
            searchSeconds = settings.get(SettingKeys.SEARCH_SECONDS),
            minLastChunkSeconds = settings.get(SettingKeys.MIN_LAST_CHUNK_SECONDS),
        )
    }
}

/** Để [PrepareStep] hiện được tên bước ở màn hình thử / log. */
val PrepareStep.label: String
    get() = when (this) {
        PrepareStep.BANDPASS -> "lọc dải tần"
        PrepareStep.TRANSIENTS -> "ghìm tiếng động"
        PrepareStep.DENOISE -> "khử ồn"
        PrepareStep.LEVEL -> "cân bằng âm lượng"
        PrepareStep.NORMALIZE -> "chuẩn hoá âm lượng"
        PrepareStep.TRIM -> "cắt lặng"
        PrepareStep.WRITE_CLEAN -> "ghi sach.pcm"
        PrepareStep.WRITE_CHUNKS -> "ghi đoạn FLAC"
    }
