package io.github.cozycode890.guzz.core.rust

import android.content.Context
import java.io.File
import java.io.InputStream

/** Hai model ONNX của bản Rust, đã nằm trên đĩa. */
data class RustModelFiles(val segmentation: File, val embedding: File)

/**
 * Chép model từ assets `rust/` ra `noBackupFilesDir/rust-models/`: ONNX Runtime của Rust đọc model theo đường dẫn tệp,
 * không đọc được từ trong APK. `noBackupFilesDir` vì model lấy lại được từ APK, không cần sao lưu.
 */
object RustModels {
    const val SEGMENTATION = "segmentation-3.0.onnx"
    const val EMBEDDING = "campplus_zh_en_advanced.hf.onnx"
    private const val ASSET_DIR = "rust"

    /** Chép khi thiếu hoặc khác cỡ (APK mới đổi model); ghi `.part` rồi đổi tên để chết giữa chừng không để tệp dở. */
    @Synchronized
    fun ensure(context: Context): RustModelFiles {
        val dir = File(context.noBackupFilesDir, "rust-models").apply { mkdirs() }
        return RustModelFiles(ensureOne(context, dir, SEGMENTATION), ensureOne(context, dir, EMBEDDING))
    }

    private fun ensureOne(context: Context, dir: File, name: String): File {
        val asset = "$ASSET_DIR/$name"
        val out = File(dir, name)
        val expected = assetSize(context, asset)
        if (out.isFile && out.length() == expected) return out
        val part = File(dir, "$name.part")
        context.assets.open(asset).use { input -> part.outputStream().use { input.copyTo(it, 1 shl 20) } }
        check(part.length() == expected) { "Chép $asset thiếu: ${part.length()} / $expected byte" }
        if (!part.renameTo(out)) {
            out.delete()
            check(part.renameTo(out)) { "Không đổi tên được $part → $out" }
        }
        return out
    }

    /** Cỡ của asset. openFd chỉ chạy với asset không nén (.onnx thường bị nén trong APK), không được thì đọc đếm byte. */
    private fun assetSize(context: Context, asset: String): Long =
        runCatching { context.assets.openFd(asset).use { it.length } }.getOrNull()?.takeIf { it >= 0 }
            ?: context.assets.open(asset).use(::countBytes)

    private fun countBytes(input: InputStream): Long {
        val buf = ByteArray(1 shl 16)
        var total = 0L
        while (true) {
            val n = input.read(buf)
            if (n < 0) return total
            total += n
        }
    }
}
