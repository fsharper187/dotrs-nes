use alloc::format;
use alloc::string::String;
use dotrs_audio::{
    AudioOutputOptions, DeviceFallbackPolicy, DeviceSelector, LinuxBackendPolicy,
    LinuxOutputOptions, OutputTarget, ReconnectPolicy, ShareMode, VirtualDeviceBus,
    WindowsOutputOptions,
};

use crate::domain::{NesError, NesResult};

/// 既定の出力サンプルレート（Hz）です。
pub const DEFAULT_SAMPLE_RATE_HZ: u32 = 48_000;
/// 許容する最小サンプルレート（Hz）です。
pub const MIN_SAMPLE_RATE_HZ: u32 = 8_000;
/// 許容する最大サンプルレート（Hz）です。
pub const MAX_SAMPLE_RATE_HZ: u32 = 192_000;

/// 既定のリングバッファ長（フレーム数）です。
pub const DEFAULT_BUFFER_FRAMES: usize = 4_096;
/// 許容する最小リングバッファ長（フレーム数）です。
pub const MIN_BUFFER_FRAMES: usize = 256;
/// 許容する最大リングバッファ長（フレーム数）です。
pub const MAX_BUFFER_FRAMES: usize = 65_536;

/// 既定の出力音量（パーセント）です。
pub const DEFAULT_VOLUME_PERCENT: u8 = 80;
/// 最大出力音量（パーセント）です。
pub const MAX_VOLUME_PERCENT: u8 = 100;
/// 音量上下操作の 1 ステップ幅（パーセント）です。
pub const VOLUME_STEP_PERCENT: u8 = 5;

/// オーディオ出力サブシステムの動作モードです。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NesAudioMode {
    Hardware,
    Disabled,
    MemoryVerify,
}

/// CLI 引数から受け取る Linux オーディオバックエンド方針です。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinuxBackendArg {
    Auto,
    Pulse,
    Alsa,
}

impl LinuxBackendArg {
    /// `dotrs-audio` のバックエンド選択ポリシーへ変換します。
    pub const fn to_policy(self) -> LinuxBackendPolicy {
        match self {
            Self::Auto => LinuxBackendPolicy::PulseThenAlsa,
            Self::Pulse => LinuxBackendPolicy::PulseSocketOnly,
            Self::Alsa => LinuxBackendPolicy::AlsaOnly,
        }
    }

    /// 文字列（ASCII 大小文字無視）から方針を解析します。
    pub fn parse(raw: &str) -> Option<Self> {
        if raw.eq_ignore_ascii_case("auto") {
            Some(Self::Auto)
        } else if raw.eq_ignore_ascii_case("pulse") {
            Some(Self::Pulse)
        } else if raw.eq_ignore_ascii_case("alsa") {
            Some(Self::Alsa)
        } else {
            None
        }
    }
}

/// `NesAudioDriver` の起動設定です。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NesAudioConfig {
    pub mode: NesAudioMode,
    pub device_spec: Option<String>,
    pub sample_rate: u32,
    pub buffer_frames: usize,
    pub volume_percent: u8,
    pub muted: bool,
    pub linux_backend: LinuxBackendArg,
    pub exclusive: bool,
    pub strict_audio: bool,
}

impl Default for NesAudioConfig {
    fn default() -> Self {
        Self::new()
    }
}

impl NesAudioConfig {
    /// 既定値（Hardware / 48kHz / 4096 フレーム / 音量 80% / Auto）で構築します。
    pub const fn new() -> Self {
        Self {
            mode: NesAudioMode::Hardware,
            device_spec: None,
            sample_rate: DEFAULT_SAMPLE_RATE_HZ,
            buffer_frames: DEFAULT_BUFFER_FRAMES,
            volume_percent: DEFAULT_VOLUME_PERCENT,
            muted: false,
            linux_backend: LinuxBackendArg::Auto,
            exclusive: false,
            strict_audio: false,
        }
    }

    /// 設定値の範囲妥当性を検証します。
    pub fn validate(&self) -> NesResult<()> {
        if self.sample_rate < MIN_SAMPLE_RATE_HZ || self.sample_rate > MAX_SAMPLE_RATE_HZ {
            return Err(NesError::InvalidArgument(format!(
                "サンプルレートは {MIN_SAMPLE_RATE_HZ}..={MAX_SAMPLE_RATE_HZ} Hz の範囲で指定してください: {}",
                self.sample_rate
            )));
        }
        if self.buffer_frames < MIN_BUFFER_FRAMES || self.buffer_frames > MAX_BUFFER_FRAMES {
            return Err(NesError::InvalidArgument(format!(
                "バッファフレーム数は {MIN_BUFFER_FRAMES}..={MAX_BUFFER_FRAMES} の範囲で指定してください: {}",
                self.buffer_frames
            )));
        }
        if self.volume_percent > MAX_VOLUME_PERCENT {
            return Err(NesError::InvalidArgument(format!(
                "音量は 0..={MAX_VOLUME_PERCENT}% の範囲で指定してください: {}",
                self.volume_percent
            )));
        }
        Ok(())
    }
}

/// 共通設定・解決済みセレクタ・フォールバック方針から `AudioOutputOptions` を組み立てます。
pub fn build_output_options(
    config: &NesAudioConfig,
    selector: DeviceSelector,
    fallback: DeviceFallbackPolicy,
    virtual_bus: Option<VirtualDeviceBus>,
) -> AudioOutputOptions {
    let target = match config.mode {
        NesAudioMode::Disabled => OutputTarget::Null,
        NesAudioMode::MemoryVerify => OutputTarget::Memory,
        NesAudioMode::Hardware => OutputTarget::Hardware,
    };
    let share_mode = if config.exclusive {
        ShareMode::Exclusive
    } else {
        ShareMode::Shared
    };
    let windows = WindowsOutputOptions::new()
        .with_share_mode(share_mode)
        .with_exclusive_fallback_to_shared(false);
    let linux = LinuxOutputOptions::new().with_backend(config.linux_backend.to_policy());
    let reconnect = ReconnectPolicy::same_or_default().with_exhausted_fallback(fallback);

    let mut opts = AudioOutputOptions::new()
        .with_sample_rate(config.sample_rate)
        .with_channels(2)
        .with_buffer_frames(config.buffer_frames)
        .with_target(target)
        .with_fallback_policy(fallback)
        .with_windows(windows)
        .with_linux(linux)
        .with_device(selector)
        .with_reconnect_policy(reconnect);

    if config.mode == NesAudioMode::MemoryVerify {
        opts = opts.with_simulated_device_format(config.sample_rate, 2);
    }
    if let Some(bus) = virtual_bus {
        opts = opts.with_virtual_bus(bus);
    }
    opts
}
