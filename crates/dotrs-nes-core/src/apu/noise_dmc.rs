use super::pulse_tri::EnvelopeUnit;
use crate::apu::apu_domain::{ApuTiming, DMC_RATE_TABLE, NOISE_PERIOD_TABLE, lookup_length};
use crate::domain::{CpuAddr, NesResult};
use crate::memory::{StateReader, StateWriter};

/// 15-bit LFSR ノイズチャンネルです。
#[derive(Clone, Copy, Debug)]
pub struct NoiseChannel {
    enabled: bool,
    length_halt: bool,
    length_counter: u8,
    mode: bool,
    timer_period: u16,
    timer_counter: u16,
    lfsr: u16,
    envelope: EnvelopeUnit,
}

impl NoiseChannel {
    pub const fn new() -> Self {
        Self {
            enabled: false,
            length_halt: false,
            length_counter: 0,
            mode: false,
            timer_period: ApuTiming::NOISE_DEFAULT_PERIOD,
            timer_counter: 0,
            lfsr: ApuTiming::NOISE_LFSR_INIT,
            envelope: EnvelopeUnit::new(),
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.length_counter = 0;
        }
    }

    pub const fn length_active(&self) -> bool {
        self.length_counter > 0
    }

    pub fn write_reg(&mut self, reg_offset: u16, val: u8) {
        match reg_offset {
            0 => {
                self.length_halt = (val & ApuTiming::ENVELOPE_FLAG_LOOP) != 0;
                self.envelope.write_reg(val);
            }
            2 => {
                self.mode = (val & ApuTiming::NOISE_MODE_BIT) != 0;
                let idx = (val as usize) & ApuTiming::NOISE_PERIOD_MASK;
                self.timer_period = NOISE_PERIOD_TABLE
                    .get(idx)
                    .copied()
                    .unwrap_or(ApuTiming::NOISE_DEFAULT_PERIOD);
            }
            3 => {
                if self.enabled {
                    self.length_counter = lookup_length(val);
                }
                self.envelope.restart();
            }
            _ => {}
        }
    }

    pub fn clock_timer(&mut self) {
        if self.timer_counter == 0 {
            self.timer_counter = self.timer_period;
            let tap_shift = if self.mode {
                ApuTiming::NOISE_TAP_SHORT_SHIFT
            } else {
                ApuTiming::NOISE_TAP_LONG_SHIFT
            };
            let feedback = (self.lfsr & 1) ^ ((self.lfsr >> tap_shift) & 1);
            self.lfsr = (self.lfsr >> 1) | (feedback << ApuTiming::NOISE_FEEDBACK_SHIFT);
        } else {
            self.timer_counter = self.timer_counter.wrapping_sub(1);
        }
    }

    pub fn clock_quarter(&mut self) {
        self.envelope.clock();
    }

    pub fn clock_half(&mut self) {
        if !self.length_halt && self.length_counter > 0 {
            self.length_counter = self.length_counter.wrapping_sub(1);
        }
    }

    pub fn output(&self) -> u8 {
        if self.length_counter == 0 || (self.lfsr & 1) != 0 {
            0
        } else {
            self.envelope.output()
        }
    }

    pub fn save_state(&self, writer: &mut StateWriter) {
        writer.write_bool(self.enabled);
        writer.write_bool(self.length_halt);
        writer.write_u8(self.length_counter);
        writer.write_bool(self.mode);
        writer.write_u16_le(self.timer_period);
        writer.write_u16_le(self.timer_counter);
        writer.write_u16_le(self.lfsr);
        self.envelope.save_state(writer);
    }

    pub fn load_state(&mut self, reader: &mut StateReader<'_>) -> NesResult<()> {
        self.enabled = reader.read_bool()?;
        self.length_halt = reader.read_bool()?;
        self.length_counter = reader.read_u8()?;
        self.mode = reader.read_bool()?;
        self.timer_period = reader.read_u16_le()?;
        self.timer_counter = reader.read_u16_le()?;
        self.lfsr = reader.read_u16_le()?;
        self.envelope.load_state(reader)
    }
}

impl Default for NoiseChannel {
    fn default() -> Self {
        Self::new()
    }
}

/// デルタ変調チャンネル（DMC：DMA サンプルフェッチ・IRQ・ループ対応）です。
#[derive(Clone, Copy, Debug)]
pub struct DmcChannel {
    irq_enabled: bool,
    loop_flag: bool,
    pub irq_pending: bool,
    rate_period: u16,
    timer_counter: u16,
    output_level: u8,
    sample_addr_reg: u8,
    sample_len_reg: u8,
    current_addr: u16,
    bytes_remaining: u16,
    sample_buffer: Option<u8>,
    shift_reg: u8,
    bits_remaining: u8,
    silence: bool,
}

impl DmcChannel {
    pub const fn new() -> Self {
        Self {
            irq_enabled: false,
            loop_flag: false,
            irq_pending: false,
            rate_period: ApuTiming::DMC_DEFAULT_RATE,
            timer_counter: ApuTiming::DMC_DEFAULT_RATE,
            output_level: 0,
            sample_addr_reg: 0,
            sample_len_reg: 0,
            current_addr: ApuTiming::DMC_SAMPLE_BASE_ADDR,
            bytes_remaining: 0,
            sample_buffer: None,
            shift_reg: 0,
            bits_remaining: ApuTiming::DMC_BITS_PER_BYTE,
            silence: true,
        }
    }

    pub const fn bytes_remaining(&self) -> u16 {
        self.bytes_remaining
    }

    pub const fn needs_dma_addr(&self) -> Option<CpuAddr> {
        if self.sample_buffer.is_none() && self.bytes_remaining > 0 {
            Some(CpuAddr::new(self.current_addr))
        } else {
            None
        }
    }

    pub fn feed_dma_byte(&mut self, byte: u8) -> bool {
        self.sample_buffer = Some(byte);
        self.current_addr = if self.current_addr == CpuAddr::PRG_ROM_END {
            ApuTiming::DMC_ADDR_WRAP_RESET
        } else {
            self.current_addr.wrapping_add(1)
        };
        if self.bytes_remaining > 0 {
            self.bytes_remaining = self.bytes_remaining.wrapping_sub(1);
        }
        if self.bytes_remaining == 0 {
            if self.loop_flag {
                self.restart_sample();
            } else if self.irq_enabled {
                self.irq_pending = true;
                return true;
            }
        }
        false
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.irq_pending = false;
        if !enabled {
            self.bytes_remaining = 0;
        } else if self.bytes_remaining == 0 {
            self.restart_sample();
        }
    }

    fn restart_sample(&mut self) {
        self.current_addr = ApuTiming::DMC_SAMPLE_BASE_ADDR
            .wrapping_add((self.sample_addr_reg as u16) << ApuTiming::DMC_ADDR_SHIFT);
        self.bytes_remaining =
            ((self.sample_len_reg as u16) << ApuTiming::DMC_LEN_SHIFT).wrapping_add(1);
    }

    pub fn write_reg(&mut self, reg_offset: u16, val: u8) {
        match reg_offset {
            0 => {
                self.irq_enabled = (val & ApuTiming::DMC_IRQ_ENABLE_BIT) != 0;
                self.loop_flag = (val & ApuTiming::DMC_LOOP_BIT) != 0;
                let idx = (val as usize) & ApuTiming::DMC_RATE_MASK;
                self.rate_period = DMC_RATE_TABLE
                    .get(idx)
                    .copied()
                    .unwrap_or(ApuTiming::DMC_DEFAULT_RATE);
                if !self.irq_enabled {
                    self.irq_pending = false;
                }
            }
            1 => {
                self.output_level = val & ApuTiming::DMC_OUTPUT_MASK;
            }
            2 => {
                self.sample_addr_reg = val;
            }
            3 => {
                self.sample_len_reg = val;
            }
            _ => {}
        }
    }

    pub fn clock_timer(&mut self) {
        if self.timer_counter > 0 {
            self.timer_counter = self.timer_counter.wrapping_sub(1);
            return;
        }
        self.timer_counter = self.rate_period.saturating_sub(1);
        if !self.silence {
            if (self.shift_reg & 1) != 0 {
                if self.output_level <= ApuTiming::DMC_MAX_INC_LEVEL {
                    self.output_level = self.output_level.wrapping_add(ApuTiming::DMC_STEP_DELTA);
                }
            } else if self.output_level >= ApuTiming::DMC_MIN_DEC_LEVEL {
                self.output_level = self.output_level.wrapping_sub(ApuTiming::DMC_STEP_DELTA);
            }
        }
        self.shift_reg >>= 1;
        if self.bits_remaining > 1 {
            self.bits_remaining = self.bits_remaining.wrapping_sub(1);
        } else {
            self.bits_remaining = ApuTiming::DMC_BITS_PER_BYTE;
            if let Some(next_byte) = self.sample_buffer.take() {
                self.shift_reg = next_byte;
                self.silence = false;
            } else {
                self.silence = true;
            }
        }
    }

    pub const fn output(&self) -> u8 {
        self.output_level
    }

    pub fn save_state(&self, writer: &mut StateWriter) {
        writer.write_bool(self.irq_enabled);
        writer.write_bool(self.loop_flag);
        writer.write_bool(self.irq_pending);
        writer.write_u16_le(self.rate_period);
        writer.write_u16_le(self.timer_counter);
        writer.write_u8(self.output_level);
        writer.write_u8(self.sample_addr_reg);
        writer.write_u8(self.sample_len_reg);
        writer.write_u16_le(self.current_addr);
        writer.write_u16_le(self.bytes_remaining);
        match self.sample_buffer {
            Some(b) => {
                writer.write_bool(true);
                writer.write_u8(b);
            }
            None => writer.write_bool(false),
        }
        writer.write_u8(self.shift_reg);
        writer.write_u8(self.bits_remaining);
        writer.write_bool(self.silence);
    }

    pub fn load_state(&mut self, reader: &mut StateReader<'_>) -> NesResult<()> {
        self.irq_enabled = reader.read_bool()?;
        self.loop_flag = reader.read_bool()?;
        self.irq_pending = reader.read_bool()?;
        self.rate_period = reader.read_u16_le()?;
        self.timer_counter = reader.read_u16_le()?;
        self.output_level = reader.read_u8()?;
        self.sample_addr_reg = reader.read_u8()?;
        self.sample_len_reg = reader.read_u8()?;
        self.current_addr = reader.read_u16_le()?;
        self.bytes_remaining = reader.read_u16_le()?;
        self.sample_buffer = if reader.read_bool()? {
            Some(reader.read_u8()?)
        } else {
            None
        };
        self.shift_reg = reader.read_u8()?;
        self.bits_remaining = reader.read_u8()?;
        self.silence = reader.read_bool()?;
        Ok(())
    }
}

impl Default for DmcChannel {
    fn default() -> Self {
        Self::new()
    }
}
