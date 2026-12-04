import io.github.cozycode890.guzz.buildlogic.GuzzDeps
import org.gradle.process.ExecOperations
import javax.inject.Inject

plugins {
    alias(libs.plugins.guzz.android.library)
}

// Bản thử Rust (nhánh rust-core): lõi âm thanh và tách giọng của crate `guzz_native` (native/guzz-native) gọi qua JNI,
// để so với bản Kotlin / sherpa-onnx hiện tại. RustDsp cài NativeDsp của :core:audio, RustSpeakerDiarizer cài
// SpeakerDiarizer của :core:speaker.
android {
    namespace = "io.github.cozycode890.guzz.core.rust"
    ndkVersion = "30.0.16248370"

    defaultConfig {
        // Rust tìm class / method của GuzzNative và DiarizeCallback theo tên qua JNI: R8 không được đổi tên.
        consumerProguardFiles("consumer-rules.pro")
    }
}

/**
 * Build `libguzz_native.so` bằng `cargo ndk` cho các ABI cần, ra thư mục dạng jniLibs (`<abi>/libguzz_native.so`).
 * Input chỉ gồm src/, Cargo.toml, Cargo.lock (không gồm target/ của cargo) nên sửa mã Rust thì build lại, còn không thì
 * Gradle bỏ qua.
 */
abstract class CargoNdkBuild : DefaultTask() {
    @get:Inject
    abstract val execOps: ExecOperations

    @get:InputFiles
    @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val sources: ConfigurableFileCollection

    @get:Internal
    abstract val crateDir: DirectoryProperty

    @get:Input
    abstract val abis: ListProperty<String>

    @get:Input
    abstract val ndkDir: Property<String>

    @get:Input
    abstract val platform: Property<Int>

    @get:OutputDirectory
    abstract val outputDir: DirectoryProperty

    @TaskAction
    fun run() {
        val out = outputDir.get().asFile
        // Xoá trước để ABI bỏ khỏi danh sách không còn sót .so cũ.
        out.deleteRecursively()
        out.mkdirs()
        val args = mutableListOf("cargo", "ndk")
        abis.get().forEach { args += listOf("-t", it) }
        args += listOf("--platform", platform.get().toString(), "-o", out.absolutePath, "build", "--release")
        execOps.exec {
            workingDir = crateDir.get().asFile
            environment("ANDROID_NDK_HOME", ndkDir.get())
            commandLine(args)
        }
    }
}

val crate = rootProject.layout.projectDirectory.dir("native/guzz-native")

val cargoNdkBuild = tasks.register<CargoNdkBuild>("cargoNdkBuild") {
    sources.from(crate.dir("src"), crate.file("Cargo.toml"), crate.file("Cargo.lock"))
    crateDir.set(crate)
    // arm64-v8a: điện thoại thật; x86_64: máy ảo guzz_15t.
    abis.set(listOf("arm64-v8a", "x86_64"))
    ndkDir.set(androidComponents.sdkComponents.ndkDirectory.map { it.asFile.absolutePath })
    platform.set(26)
    outputDir.set(layout.buildDirectory.dir("generated/rust-jniLibs"))
}

// Model của bản Rust: segmentation-3.0 và CAM++ zh_en advanced bản HuggingFace (dòng emb-hf của guzz-deps.txt), lấy từ
// cache của plugin guzz.deps. Đặt dưới assets/rust/ để không đụng model sherpa-onnx của :core:diarization.
val depsDir = GuzzDeps.cacheDir(providers.gradleProperty(GuzzDeps.DIR_PROPERTY).orNull, gradle.gradleUserHomeDir)

/** Chép tệp từ cache vào thư mục sinh ra của assets, dưới [prefix] (chép lại từ :core:diarization). */
abstract class CopyAssets : DefaultTask() {
    @get:InputFiles
    @get:PathSensitive(PathSensitivity.NAME_ONLY)
    abstract val files: ConfigurableFileCollection

    @get:Input
    abstract val prefix: Property<String>

    @get:OutputDirectory
    abstract val outputDir: DirectoryProperty

    @TaskAction
    fun run() {
        val d = outputDir.get().asFile
        d.deleteRecursively()
        val into = File(d, prefix.get()).apply { mkdirs() }
        for (f in files) {
            check(f.isFile) { "Thiếu $f: plugin guzz.deps chưa tải (xem gradle/guzz-deps.txt)" }
            f.copyTo(File(into, f.name))
        }
    }
}

val copyModels = tasks.register<CopyAssets>("copyRustModels") {
    files.from(File(depsDir, "models/segmentation-3.0.onnx"), File(depsDir, "models/campplus_zh_en_advanced.hf.onnx"))
    prefix.set("rust")
    outputDir.set(layout.buildDirectory.dir("generated/rust-models"))
}

androidComponents {
    onVariants { variant ->
        variant.sources.jniLibs?.addGeneratedSourceDirectory(cargoNdkBuild, CargoNdkBuild::outputDir)
        variant.sources.assets?.addGeneratedSourceDirectory(copyModels, CopyAssets::outputDir)
    }
}

dependencies {
    api(project(":core:audio"))
    api(project(":core:speaker"))
    implementation(libs.kotlinx.coroutines.core)
    implementation(libs.kotlinx.serialization.json)
}
