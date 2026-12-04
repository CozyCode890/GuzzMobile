# Keep rules cho bản release (R8), đi theo module tới :app.

# Rust (jni_api.rs) gọi GuzzNative bằng tên hàm JNI cố định và gọi shouldStop / onProgress của DiarizeCallback theo tên:
# đổi tên hay bỏ đi là app chết lúc chạy, chỉ ở bản release.
-keep class io.github.cozycode890.guzz.core.rust.** { *; }
