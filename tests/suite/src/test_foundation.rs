use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use dotrs::System::IO::{IoError, IoErrorKind};
use dotrs_audio::{
    AudioError, AudioErrorKind, AudioOutputOptions, AudioOutputStream, OutputTarget,
};
use dotrs_nes_core::{APP_NAME, APP_VERSION, NesError};

pub fn test_app_metadata() -> Result<(), String> {
    if APP_NAME != "dotrs-nes" {
        return Err(format!("APP_NAME 不一致: {APP_NAME}"));
    }
    if APP_VERSION != "0.1.0" {
        return Err(format!("APP_VERSION 不一致: {APP_VERSION}"));
    }
    Ok(())
}

pub fn test_error_conversions_japanese() -> Result<(), String> {
    let cases = [
        NesError::InvalidHeaderMagic,
        NesError::TruncatedRom,
        NesError::QuotaExceeded,
        NesError::UnsupportedMapper(4),
        NesError::InvalidStateData,
        NesError::InvalidScript,
        NesError::InvalidArgument(String::from("bad")),
        NesError::NonInteractiveTerminal,
        NesError::AudioDeviceNotFound(String::from("none")),
        NesError::AudioStreamError(String::from("err")),
        NesError::IoError(String::from("io")),
        NesError::SelftestFailed("check"),
    ];
    for err in cases {
        let msg = format!("{err}");
        if msg.is_empty() || msg.is_ascii() {
            return Err(format!("日本語エラー文言が空または ASCII のみです: {msg}"));
        }
    }

    let io_err = IoError::new(IoErrorKind::NotFound, "見つかりません");
    let converted_io: NesError = io_err.into();
    if !matches!(converted_io, NesError::IoError(_)) {
        return Err(format!("IoError 変換先が不正です: {converted_io:?}"));
    }

    let dev_err = AudioError::from_kind(AudioErrorKind::DeviceNotFound);
    let converted_dev: NesError = dev_err.into();
    if !matches!(converted_dev, NesError::AudioDeviceNotFound(_)) {
        return Err(format!(
            "DeviceNotFound 変換先が不正です: {converted_dev:?}"
        ));
    }

    let stream_err = AudioError::from_kind(AudioErrorKind::StreamClosed);
    let converted_stream: NesError = stream_err.into();
    if !matches!(converted_stream, NesError::AudioStreamError(_)) {
        return Err(format!(
            "StreamClosed 変換先が不正です: {converted_stream:?}"
        ));
    }
    Ok(())
}

pub fn test_audio_memory_stream_smoke() -> Result<(), String> {
    let opts = AudioOutputOptions::new()
        .with_sample_rate(48_000)
        .with_channels(2)
        .with_buffer_frames(4_096)
        .with_target(OutputTarget::Memory)
        .with_simulated_device_format(48_000, 2);
    let mut stream =
        AudioOutputStream::create(&opts).map_err(|e| format!("ストリーム生成失敗: {e}"))?;

    let frames = 64usize;
    let mut input: Vec<f32> = Vec::with_capacity(frames.saturating_mul(2));
    for i in 0..frames {
        let l = (i as f32) * 0.005 - 0.16;
        let r = -l;
        input.push(l);
        input.push(r);
    }

    let written = stream
        .write_frames_f32(&input)
        .map_err(|e| format!("書き込み失敗: {e}"))?;
    if written != frames {
        stream.close();
        return Err(format!("書込フレーム数不一致: {written} != {frames}"));
    }

    let pumped = stream
        .pump_device_frames(frames)
        .map_err(|e| format!("ポンプ送出失敗: {e}"))?;
    if pumped != frames {
        stream.close();
        return Err(format!("送出フレーム数不一致: {pumped} != {frames}"));
    }

    let captured = stream.captured_device_samples();
    let expected_len = frames.saturating_mul(2);
    if captured.len() != expected_len {
        let got = captured.len();
        stream.close();
        return Err(format!(
            "キャプチャサンプル数不一致: {got} != {expected_len}"
        ));
    }

    for (idx, (&actual, &expected)) in captured.iter().zip(input.iter()).enumerate() {
        let diff = if actual >= expected {
            actual - expected
        } else {
            expected - actual
        };
        if diff > 1.0e-6 {
            stream.close();
            return Err(format!(
                "サンプル値不一致 index={idx}: actual={actual} expected={expected}"
            ));
        }
    }

    stream.close();
    Ok(())
}
