use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use dotrs_audio::{
    ActiveBackend, AudioOutputStream, DeviceFallbackPolicy, DeviceSelector, OutputTarget,
    VirtualDeviceBus, sanitize_sample_f32,
};

use super::device_list::enumerate_speakers_with_bus;
use super::device_resolver::{format_resolve_error_with_hint, resolve_output_device};
use super::options::{MAX_VOLUME_PERCENT, NesAudioConfig, NesAudioMode, build_output_options};
use crate::domain::{NesError, NesResult};

const STATUS_NAME_MAX_CHARS: usize = 18;

/// 音量／ミュート・高水位ガード・Null 退避・検証出力を統合したオーディオドライバです。
pub struct NesAudioDriver {
    stream: Option<AudioOutputStream>,
    mode: NesAudioMode,
    sample_rate: u32,
    buffer_frames: usize,
    volume_percent: u8,
    muted: bool,
    target_label: String,
    fallback_active: bool,
    scaled_buf: Vec<f32>,
    dropped_frames: u64,
}

impl NesAudioDriver {
    /// 設定に従ってオーディオ出力ドライバを開きます。
    ///
    /// 明示指定された出力デバイスが解決できない場合は、無音退避で隠蔽せず
    /// 利用可能一覧ヒント付きの `NesError::AudioDeviceNotFound` を返します。
    pub fn open(config: &NesAudioConfig, virtual_bus: Option<VirtualDeviceBus>) -> NesResult<Self> {
        config.validate()?;
        let volume_percent = config.volume_percent.min(MAX_VOLUME_PERCENT);

        if config.mode == NesAudioMode::Disabled {
            return Ok(Self {
                stream: None,
                mode: config.mode,
                sample_rate: config.sample_rate,
                buffer_frames: config.buffer_frames,
                volume_percent,
                muted: config.muted,
                target_label: String::from("Off"),
                fallback_active: false,
                scaled_buf: Vec::new(),
                dropped_frames: 0,
            });
        }

        if config.mode == NesAudioMode::MemoryVerify {
            let opts = build_output_options(
                config,
                DeviceSelector::SystemDefault,
                DeviceFallbackPolicy::ReturnError,
                virtual_bus,
            );
            let stream = AudioOutputStream::create(&opts)?;
            return Ok(Self {
                stream: Some(stream),
                mode: config.mode,
                sample_rate: config.sample_rate,
                buffer_frames: config.buffer_frames,
                volume_percent,
                muted: config.muted,
                target_label: String::from("Memory"),
                fallback_active: false,
                scaled_buf: Vec::with_capacity(config.buffer_frames.saturating_mul(2)),
                dropped_frames: 0,
            });
        }

        let devices = enumerate_speakers_with_bus(config.linux_backend, virtual_bus.as_ref())?;
        let resolved = match resolve_output_device(config.device_spec.as_deref(), &devices) {
            Ok(resolved) => resolved,
            Err(err) => {
                let hint = format_resolve_error_with_hint(&err, &devices);
                return Err(NesError::AudioDeviceNotFound(hint));
            }
        };

        let fallback = if config.strict_audio || resolved.is_explicit {
            DeviceFallbackPolicy::ReturnError
        } else {
            DeviceFallbackPolicy::FallbackToNull
        };
        let opts = build_output_options(config, resolved.selector.clone(), fallback, virtual_bus);
        let stream = AudioOutputStream::create(&opts)?;
        let fallback_active = stream.is_fallback_active();
        let target_label = if fallback_active {
            String::from("Null")
        } else if let Some(name) = stream.active_device_name() {
            String::from(name)
        } else {
            resolved.display_name
        };

        Ok(Self {
            stream: Some(stream),
            mode: config.mode,
            sample_rate: config.sample_rate,
            buffer_frames: config.buffer_frames,
            volume_percent,
            muted: config.muted,
            target_label,
            fallback_active,
            scaled_buf: Vec::with_capacity(config.buffer_frames.saturating_mul(2)),
            dropped_frames: 0,
        })
    }

    fn sync_stream_status(&mut self) {
        let Some(stream) = self.stream.as_ref() else {
            return;
        };
        self.fallback_active = stream.is_fallback_active();
        if self.fallback_active {
            if self.target_label != "Null" {
                self.target_label.clear();
                self.target_label.push_str("Null");
            }
        } else if self.mode != NesAudioMode::MemoryVerify
            && let Some(name) = stream.active_device_name()
            && self.target_label != name
        {
            self.target_label.clear();
            self.target_label.push_str(name);
        }
    }

    /// ステレオインターリーブ `f32` PCM フレームを音量・ミュート・安全化後に送出します。
    pub fn submit_pcm_frames(&mut self, stereo_f32: &[f32]) -> NesResult<usize> {
        let even_len = stereo_f32.len() & !1usize;
        if even_len == 0 {
            return Ok(0);
        }
        let Some(stream) = self.stream.as_mut() else {
            return Ok(0);
        };
        let Some(src) = stereo_f32.get(..even_len) else {
            return Ok(0);
        };

        let gain = if self.muted {
            0.0f32
        } else {
            (self.volume_percent as f32) / 100.0f32
        };
        self.scaled_buf.clear();
        self.scaled_buf.reserve(even_len);
        for &sample in src {
            self.scaled_buf.push(sanitize_sample_f32(sample * gain));
        }

        let req_frames = self.scaled_buf.len() / 2;
        let avail = stream.available_write_frames();
        if avail == 0 {
            self.dropped_frames = self.dropped_frames.saturating_add(req_frames as u64);
            self.sync_stream_status();
            return Ok(0);
        }

        let send_frames = req_frames.min(avail);
        let dropped = req_frames.saturating_sub(send_frames);
        if dropped > 0 {
            self.dropped_frames = self.dropped_frames.saturating_add(dropped as u64);
        }
        let send_samples = send_frames.saturating_mul(2);
        let Some(slice) = self.scaled_buf.get(..send_samples) else {
            return Ok(0);
        };

        let written = stream.write_frames_f32(slice)?;
        if stream.active_target() != OutputTarget::Hardware {
            let dev_rate = stream.device_format().sample_rate();
            let app_rate = stream.app_format().sample_rate();
            let scaled = (written as u64).saturating_mul(dev_rate as u64);
            let pump_frames = match scaled.checked_div(app_rate as u64) {
                Some(frames) => frames as usize,
                None => written,
            };
            let _ = stream.pump_device_frames(pump_frames);
        }
        self.sync_stream_status();
        Ok(written)
    }

    /// ミュート状態を反転し、反転後の状態を返します。
    pub fn toggle_mute(&mut self) -> bool {
        self.muted = !self.muted;
        self.muted
    }

    /// 出力音量を `0..=100%` の範囲にクランプして設定します。
    pub fn set_volume_percent(&mut self, percent: u8) {
        self.volume_percent = percent.min(MAX_VOLUME_PERCENT);
    }

    /// 相対変化量（`delta`）で音量を調整し、調整後の値（`0..=100%`）を返します。
    pub fn adjust_volume(&mut self, delta: i8) -> u8 {
        let current = i16::from(self.volume_percent);
        let next = current
            .saturating_add(i16::from(delta))
            .clamp(0, i16::from(MAX_VOLUME_PERCENT));
        self.volume_percent = next as u8;
        self.volume_percent
    }

    pub const fn mode(&self) -> NesAudioMode {
        self.mode
    }

    pub const fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub const fn buffer_frames(&self) -> usize {
        self.buffer_frames
    }

    pub const fn is_muted(&self) -> bool {
        self.muted
    }

    pub const fn volume_percent(&self) -> u8 {
        self.volume_percent
    }

    pub const fn is_fallback_active(&self) -> bool {
        self.fallback_active
    }

    pub const fn dropped_frames(&self) -> u64 {
        self.dropped_frames
    }

    pub fn active_backend(&self) -> ActiveBackend {
        match self.stream.as_ref() {
            Some(stream) => stream.active_backend(),
            None => ActiveBackend::Null,
        }
    }

    pub fn active_device_name(&self) -> Option<&str> {
        self.stream
            .as_ref()
            .and_then(AudioOutputStream::active_device_name)
    }

    pub fn buffered_frames(&self) -> usize {
        match self.stream.as_ref() {
            Some(stream) => stream.buffered_frames(),
            None => 0,
        }
    }

    pub fn is_reconnecting(&self) -> bool {
        match self.stream.as_ref() {
            Some(stream) => stream.is_reconnecting(),
            None => false,
        }
    }

    pub fn reconnect_count(&self) -> u64 {
        match self.stream.as_ref() {
            Some(stream) => stream.reconnect_count(),
            None => 0,
        }
    }

    /// クールダウン待機をスキップして再接続を即時 1 回試行します。
    pub fn try_reconnect_now(&mut self) -> NesResult<bool> {
        let Some(stream) = self.stream.as_mut() else {
            return Ok(false);
        };
        let reconnected = stream.try_reconnect_now()?;
        self.sync_stream_status();
        Ok(reconnected)
    }

    /// ステータス表示用の短縮バッジ文字列を返します。
    pub fn status_badge(&self) -> String {
        if self.mode == NesAudioMode::Disabled {
            return String::from("Audio: Off");
        }
        if self.fallback_active {
            return String::from("Audio: Null (fallback)");
        }
        let short_name: String = self
            .target_label
            .chars()
            .take(STATUS_NAME_MAX_CHARS)
            .collect();
        if self.muted {
            format!("Audio: {short_name} (MUTED)")
        } else {
            format!("Audio: {short_name} ({}%)", self.volume_percent)
        }
    }

    pub fn captured_memory_samples(&self) -> &[f32] {
        match self.stream.as_ref() {
            Some(stream) => stream.captured_device_samples(),
            None => &[],
        }
    }

    pub fn take_captured_memory_samples(&mut self) -> Vec<f32> {
        match self.stream.as_mut() {
            Some(stream) => stream.take_captured_device_samples(),
            None => Vec::new(),
        }
    }

    /// 出力ストリームを安全に閉じます（複数回呼び出し可能）。
    pub fn close(&mut self) {
        if let Some(mut stream) = self.stream.take() {
            stream.close();
        }
    }
}

impl Drop for NesAudioDriver {
    fn drop(&mut self) {
        self.close();
    }
}
