use alloc::string::String;
use dotrs::System::IO::Hashing::{Crc32, XxHash64};
use dotrs_audio::sanitize_sample_f32;

use crate::apu::apu_domain::ApuTiming;
use crate::domain::{NesError, NesResult};
use crate::memory::{StateReader, StateWriter};

const Q32_ONE: u64 = 1u64 << 32;
const DC_BLOCK_NUM: i64 = 255;
const DC_BLOCK_DEN: i64 = 256;
const LP_PREV_WEIGHT: i64 = 3;
const LP_DIV_DEN: i64 = 4;
const NEG_ZERO_BITS: u32 = 0x8000_0000;

fn compute_step_q32(output_rate_hz: u32) -> u64 {
    let numerator = (output_rate_hz as u128) << 32;
    let denominator = ApuTiming::CPU_HZ as u128;
    numerator.checked_div(denominator).unwrap_or(0) as u64
}

fn validate_output_rate(output_rate_hz: u32) -> bool {
    (ApuTiming::MIN_OUTPUT_SAMPLE_RATE_HZ..=ApuTiming::MAX_OUTPUT_SAMPLE_RATE_HZ)
        .contains(&output_rate_hz)
}

/// Q32.32 固定小数点ダウンサンプラ＋整数 DC ブロッカ＋1 次整数 LP＋0 ULP `f32` 変換器です。
#[derive(Clone, Copy, Debug)]
pub struct Q32PcmDownsampler {
    output_rate_hz: u32,
    step_q32: u64,
    phase_q32: u64,
    acc_sum: u64,
    acc_count: u64,
    prev_x: i64,
    prev_hp: i64,
    prev_lp: i64,
}

impl Q32PcmDownsampler {
    /// 指定サンプルレート（`8_000..=192_000 Hz`）を検証してダウンサンプラを構築します。
    pub fn create(output_rate_hz: u32) -> NesResult<Self> {
        if !validate_output_rate(output_rate_hz) {
            return Err(NesError::InvalidArgument(String::from(
                "出力サンプルレートが許容範囲（8000..=192000 Hz）外です",
            )));
        }
        Ok(Self {
            output_rate_hz,
            step_q32: compute_step_q32(output_rate_hz),
            phase_q32: 0,
            acc_sum: 0,
            acc_count: 0,
            prev_x: 0,
            prev_hp: 0,
            prev_lp: 0,
        })
    }

    /// 既定サンプルレート（`48_000 Hz`）でダウンサンプラを構築します。
    pub fn new_default() -> Self {
        let rate = ApuTiming::DEFAULT_OUTPUT_SAMPLE_RATE_HZ;
        Self {
            output_rate_hz: rate,
            step_q32: compute_step_q32(rate),
            phase_q32: 0,
            acc_sum: 0,
            acc_count: 0,
            prev_x: 0,
            prev_hp: 0,
            prev_lp: 0,
        }
    }

    pub const fn output_rate_hz(&self) -> u32 {
        self.output_rate_hz
    }

    pub fn reset(&mut self) {
        self.phase_q32 = 0;
        self.acc_sum = 0;
        self.acc_count = 0;
        self.prev_x = 0;
        self.prev_hp = 0;
        self.prev_lp = 0;
    }

    /// 出力サンプルレートを変更し、位相・フィルタ履歴をリセットします。
    pub fn set_output_rate(&mut self, output_rate_hz: u32) -> NesResult<()> {
        if !validate_output_rate(output_rate_hz) {
            return Err(NesError::InvalidArgument(String::from(
                "出力サンプルレートが許容範囲（8000..=192000 Hz）外です",
            )));
        }
        self.output_rate_hz = output_rate_hz;
        self.step_q32 = compute_step_q32(output_rate_hz);
        self.reset();
        Ok(())
    }

    /// 1 CPU サイクル分のミキサ整数値を投入し、出力位相到達時に正規化済み `f32` を返します。
    pub fn push_cpu_sample(&mut self, mixed_u32: u32) -> Option<f32> {
        self.acc_sum = self.acc_sum.saturating_add(mixed_u32 as u64);
        self.acc_count = self.acc_count.saturating_add(1);
        self.phase_q32 = self.phase_q32.saturating_add(self.step_q32);
        if self.phase_q32 < Q32_ONE {
            return None;
        }
        self.phase_q32 = self.phase_q32.saturating_sub(Q32_ONE);
        let x = self.acc_sum.checked_div(self.acc_count).unwrap_or(0) as i64;
        self.acc_sum = 0;
        self.acc_count = 0;

        // 起動直後の静止 DC バイアス（例：三角波初期中立レベル）によるステップ応答を防ぐ
        if x != 0 && self.prev_x == 0 && self.prev_hp == 0 && self.prev_lp == 0 {
            self.prev_x = x;
            return Some(f32::from_bits(0));
        }

        let hp_feedback = self
            .prev_hp
            .saturating_mul(DC_BLOCK_NUM)
            .checked_div(DC_BLOCK_DEN)
            .unwrap_or(0);
        let hp = x.saturating_sub(self.prev_x).saturating_add(hp_feedback);
        self.prev_x = x;
        self.prev_hp = hp;

        // ゼロ方向丸めの checked_div を使用して正負対称な 1 次整数 LP を構成する
        let lp = self
            .prev_lp
            .saturating_mul(LP_PREV_WEIGHT)
            .saturating_add(hp)
            .checked_div(LP_DIV_DEN)
            .unwrap_or(0);
        self.prev_lp = lp;

        let clamped = lp.clamp(i16::MIN as i64, i16::MAX as i64) as i16;
        let raw = (clamped as f32) * ApuTiming::PCM_INV_I16_SCALE;
        Some(sanitize_sample_f32(raw))
    }

    pub fn save_state(&self, writer: &mut StateWriter) {
        writer.write_u32_le(self.output_rate_hz);
        writer.write_u64_le(self.step_q32);
        writer.write_u64_le(self.phase_q32);
        writer.write_u64_le(self.acc_sum);
        writer.write_u64_le(self.acc_count);
        writer.write_i64_le(self.prev_x);
        writer.write_i64_le(self.prev_hp);
        writer.write_i64_le(self.prev_lp);
    }

    pub fn load_state(&mut self, reader: &mut StateReader<'_>) -> NesResult<()> {
        let output_rate_hz = reader.read_u32_le()?;
        if !validate_output_rate(output_rate_hz) {
            return Err(NesError::InvalidStateData);
        }
        let step_q32 = reader.read_u64_le()?;
        let phase_q32 = reader.read_u64_le()?;
        let acc_sum = reader.read_u64_le()?;
        let acc_count = reader.read_u64_le()?;
        let prev_x = reader.read_i64_le()?;
        let prev_hp = reader.read_i64_le()?;
        let prev_lp = reader.read_i64_le()?;

        self.output_rate_hz = output_rate_hz;
        self.step_q32 = step_q32;
        self.phase_q32 = phase_q32;
        self.acc_sum = acc_sum;
        self.acc_count = acc_count;
        self.prev_x = prev_x;
        self.prev_hp = prev_hp;
        self.prev_lp = prev_lp;
        Ok(())
    }
}

impl Default for Q32PcmDownsampler {
    fn default() -> Self {
        Self::new_default()
    }
}

/// ステレオインターリーブ `f32` PCM 列の決定論 CRC-32 を算出します。
/// 各サンプルは `sanitize_sample_f32` 正規化後の IEEE-754 LE ビット列で投入します。
pub fn pcm_f32_crc32(samples: &[f32]) -> u32 {
    let mut hasher = Crc32::new();
    for &s in samples {
        let bits = sanitize_sample_f32(s).to_bits();
        hasher.update(&bits.to_le_bytes());
    }
    hasher.finalize()
}

/// ステレオインターリーブ `f32` PCM 列の決定論 XxHash64 を算出します。
/// 各サンプルは `sanitize_sample_f32` 正規化後の IEEE-754 LE ビット列で投入します。
pub fn pcm_f32_xxhash64(samples: &[f32]) -> u64 {
    let mut hasher = XxHash64::new();
    for &s in samples {
        let bits = sanitize_sample_f32(s).to_bits();
        hasher.update(&bits.to_le_bytes());
    }
    hasher.finalize()
}

/// 全サンプルが有限かつ `[-1.0, 1.0]` 範囲内で、`-0.0`（`0x8000_0000`）を含まないか検証します。
pub fn validate_pcm_f32_buffer(samples: &[f32]) -> bool {
    samples
        .iter()
        .all(|&s| s.is_finite() && (-1.0..=1.0).contains(&s) && s.to_bits() != NEG_ZERO_BITS)
}
