use alloc::format;
use alloc::string::String;
use core::fmt;
use dotrs::System::IO::IoError;
use dotrs_audio::{AudioError, AudioErrorKind};

use super::CpuAddr;

/// エミュレータコア・CLI 境界の共通結果型です。
pub type NesResult<T> = Result<T, NesError>;

/// CPU の実行継続／停止状態です。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CpuRunState {
    Running,
    Halted { opcode: u8, pc: CpuAddr },
}

impl CpuRunState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Halted { .. } => "Halted",
        }
    }
}

/// 1 フレーム実行の結果です。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameOutcome {
    FrameCompleted {
        cycles: u64,
    },
    CpuHalted {
        opcode: u8,
        pc: CpuAddr,
        cycles: u64,
    },
    QuotaExceeded {
        cycles: u64,
    },
}

/// トレース実行ループの終了理由です。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    StepLimitReached,
    CycleLimitReached,
    Halted { opcode: u8, pc: CpuAddr },
}

impl StopReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::StepLimitReached => "StepLimitReached",
            Self::CycleLimitReached => "CycleLimitReached",
            Self::Halted { .. } => "Halted",
        }
    }
}

/// `trace --events-only` 等で記録する統合ハードウェアイベント種別です。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TraceEventKind {
    VblankNmi,
    Sprite0Hit,
    OamDma,
    Mmc3Irq,
    ApuFrameIrq,
    ApuDmcIrq,
}

impl TraceEventKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::VblankNmi => "VBLANK_NMI",
            Self::Sprite0Hit => "SPRITE0_HIT",
            Self::OamDma => "OAM_DMA",
            Self::Mmc3Irq => "MMC3_IRQ",
            Self::ApuFrameIrq => "APU_FRAME_IRQ",
            Self::ApuDmcIrq => "APU_DMC_IRQ",
        }
    }
}

/// 1 件の統合トレースイベントです。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TraceEvent {
    pub step: u64,
    pub cpu_cycle: u64,
    pub scanline: u16,
    pub dot: u16,
    pub kind: TraceEventKind,
}

/// コア層・CLI 境界で発生するドメインエラーです。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NesError {
    InvalidHeaderMagic,
    TruncatedRom,
    QuotaExceeded,
    UnsupportedMapper(u16),
    InvalidStateData,
    InvalidScript,
    InvalidArgument(String),
    NonInteractiveTerminal,
    AudioDeviceNotFound(String),
    AudioStreamError(String),
    IoError(String),
    SelftestFailed(&'static str),
}

impl fmt::Display for NesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidHeaderMagic => f.write_str("ROM ヘッダのマジックバイトが不正です"),
            Self::TruncatedRom => f.write_str("ROM データが途中で切れています"),
            Self::QuotaExceeded => f.write_str("設定されたリソース上限を超過しました"),
            Self::UnsupportedMapper(id) => {
                write!(f, "未対応のマッパー番号です: {id}")
            }
            Self::InvalidStateData => f.write_str("ステートデータが不正または破損しています"),
            Self::InvalidScript => f.write_str("スクリプト構文または内容が不正です"),
            Self::InvalidArgument(msg) => write!(f, "引数が不正です: {msg}"),
            Self::NonInteractiveTerminal => {
                f.write_str("対話端末が検出されないため処理を継続できません")
            }
            Self::AudioDeviceNotFound(msg) => {
                write!(f, "オーディオ出力デバイスが見つかりません: {msg}")
            }
            Self::AudioStreamError(msg) => write!(f, "オーディオストリームエラー: {msg}"),
            Self::IoError(msg) => write!(f, "入出力エラー: {msg}"),
            Self::SelftestFailed(detail) => write!(f, "自己診断に失敗しました: {detail}"),
        }
    }
}

impl From<IoError> for NesError {
    fn from(err: IoError) -> Self {
        Self::IoError(format!("{err}"))
    }
}

impl From<AudioError> for NesError {
    fn from(err: AudioError) -> Self {
        let msg = format!("{err}");
        if err.kind() == AudioErrorKind::DeviceNotFound {
            Self::AudioDeviceNotFound(msg)
        } else {
            Self::AudioStreamError(msg)
        }
    }
}
