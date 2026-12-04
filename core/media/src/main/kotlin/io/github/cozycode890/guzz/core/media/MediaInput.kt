package io.github.cozycode890.guzz.core.media

import android.content.Context
import android.content.res.AssetFileDescriptor
import android.media.MediaExtractor
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.webkit.MimeTypeMap
import java.io.Closeable
import java.io.File

/**
 * Tệp đầu vào: đường dẫn tuyệt đối (có quyền "Truy cập mọi tệp", hoặc tệp trong thư mục riêng của app) hoặc content://
 * URI từ trình chọn tệp / SAF (D6). Cả hai đều mở MediaExtractor qua file descriptor.
 */
sealed class MediaInput {
    /** Tên hiển thị và ghi vào `nguon` của `danh_sach_doan.json`. */
    abstract val name: String

    data class Path(val file: File) : MediaInput() {
        override val name: String get() = file.path
    }

    data class Content(val uri: Uri) : MediaInput() {
        override val name: String get() = uri.toString()
    }

    /** Mở extractor; đóng [OpenedMedia] để giải phóng cả extractor lẫn file descriptor. */
    fun open(context: Context): OpenedMedia {
        val extractor = MediaExtractor()
        var afd: AssetFileDescriptor? = null
        try {
            when (this) {
                is Path -> {
                    if (!file.isFile) throw MediaReadException("Không thấy tệp ${file.path}")
                    extractor.setDataSource(file.path)
                }
                is Content -> {
                    afd = context.contentResolver.openAssetFileDescriptor(uri, "r")
                        ?: throw MediaReadException("Không mở được $uri")
                    // Không dùng setDataSource(fd, startOffset, declaredLength): provider của trình chọn tệp trả
                    // declaredLength = UNKNOWN_LENGTH (−1), extractor nhận độ dài âm thì báo "Failed to instantiate
                    // extractor" (gặp ở D4 với Download). Bản nhận AssetFileDescriptor tự xử lý trường hợp đó.
                    extractor.setDataSource(afd)
                }
            }
        } catch (e: MediaReadException) {
            extractor.release()
            afd?.close()
            throw e
        } catch (e: Exception) {
            // setDataSource ném IOException / IllegalArgumentException khi tệp hỏng hoặc không phải âm thanh / video.
            extractor.release()
            afd?.close()
            throw MediaReadException("Không đọc được $name: ${e.message ?: e.javaClass.simpleName}", e)
        }
        return OpenedMedia(extractor, afd)
    }

    /**
     * Bộ mô tả tệp chỉ đọc cho bộ giải mã Rust (nhánh thử `rust-core`): Content mở bằng ContentResolver (Rust `dup` fd,
     * nơi gọi tự đóng PFD); Path trả `null` vì Rust tự mở bằng đường dẫn.
     */
    fun openFileDescriptor(context: Context): ParcelFileDescriptor? = when (this) {
        is Path -> null
        is Content -> context.contentResolver.openFileDescriptor(uri, "r")
            ?: throw MediaReadException("Không mở được $uri")
    }

    /**
     * Đuôi gợi ý (không dấu chấm, chữ thường) cho bộ dò định dạng của Rust: từ tên tệp, hoặc từ MIME của provider (URI
     * content:// thường không có đuôi). `null` khi không đoán được; Rust vẫn dò theo nội dung.
     */
    fun extensionHint(context: Context): String? = when (this) {
        is Path -> file.extension.lowercase().ifEmpty { null }
        is Content -> {
            val fromMime = runCatching { context.contentResolver.getType(uri) }.getOrNull()
                ?.let { MimeTypeMap.getSingleton().getExtensionFromMimeType(it) }
            fromMime?.lowercase()
                ?: uri.lastPathSegment?.substringAfterLast('.', "")?.lowercase()?.takeIf { it.length in 1..5 }
        }
    }
}

class OpenedMedia(val extractor: MediaExtractor, private val afd: AssetFileDescriptor?) : Closeable {
    override fun close() {
        extractor.release()
        afd?.close()
    }
}
