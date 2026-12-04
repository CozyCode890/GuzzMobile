//! Unified native Rust engine for Guzz (`guzz_native`):
//! - Multi-threaded audio decoding & resampling (`read_audio`)
//! - Audio cleaning DSP (`bandpass_filter`, `reduce_noise`, `suppress_transients`, `level_loudness`, `boost_and_normalize`, `trim_silence`)
//! - Silence-aware chunk splitting (`find_split_points`)
//! - Hardware-accelerated ONNX speaker diarization (`diarize_samples`, `diarize_file`, `check_diarization_env`)

pub mod audio_io;
pub mod diarization;
pub mod dsp;
pub mod audio_io;
pub mod jni_api;
pub mod jni_speaker;
pub mod speaker;
