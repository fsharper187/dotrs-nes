use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use dotrs_audio::{
    ActiveBackend, AudioDeviceInfo, AudioOutputOptions, DeviceDirection, LinuxOutputOptions,
    OutputTarget, VirtualDeviceBus, enumerate_output_devices_with_options,
};

use super::options::LinuxBackendArg;
use crate::domain::{NesError, NesResult};

/// 稼働中バックエンド種別を人間可読な識別文字列へ変換します。
pub fn format_active_backend(backend: ActiveBackend) -> &'static str {
    match backend {
        ActiveBackend::Null => "null",
        ActiveBackend::Memory => "memory",
        ActiveBackend::Wasapi => "wasapi",
        ActiveBackend::PulseSocket => "pulse",
        ActiveBackend::AlsaLib => "alsa-lib",
        ActiveBackend::AlsaIoctl => "alsa-ioctl",
    }
}

/// ハードウェア出力スピーカー一覧を取得します（不在環境でも `Ok(Vec::new())` を返します）。
pub fn enumerate_speakers(linux_backend: LinuxBackendArg) -> NesResult<Vec<AudioDeviceInfo>> {
    enumerate_speakers_with_bus(linux_backend, None)
}

/// 仮想デバイスバス指定時は仮想一覧を、省略時はハードウェア一覧を取得します。
pub fn enumerate_speakers_with_bus(
    linux_backend: LinuxBackendArg,
    virtual_bus: Option<&VirtualDeviceBus>,
) -> NesResult<Vec<AudioDeviceInfo>> {
    if let Some(bus) = virtual_bus {
        return Ok(bus.enumerate_devices(DeviceDirection::Output));
    }
    let opts = AudioOutputOptions::new()
        .with_target(OutputTarget::Hardware)
        .with_linux(LinuxOutputOptions::new().with_backend(linux_backend.to_policy()));
    enumerate_output_devices_with_options(&opts).map_err(NesError::from)
}

/// 出力スピーカー一覧を決定論的で解析しやすいテキストへ整形します。
pub fn format_speaker_list(devices: &[AudioDeviceInfo]) -> String {
    if devices.is_empty() {
        return String::from("No audio output devices found (headless / null fallback available).");
    }
    let mut out = String::from("dotrs-nes audio output devices:\n");
    for (idx, info) in devices.iter().enumerate() {
        let default_mark = if info.is_default() { '*' } else { ' ' };
        let backend = format_active_backend(info.backend());
        let line = format!(
            "  [{idx}] {default_mark} {} (id: {}, backend: {backend})\n",
            info.name(),
            info.id().as_str()
        );
        out.push_str(&line);
    }
    out.push_str("(* = default speaker)");
    out
}
