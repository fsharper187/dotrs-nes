use crate::apu::apu_domain::{ApuTiming, PULSE_DUTY_TABLE, TRIANGLE_SEQ_TABLE, lookup_length};
use crate::domain::NesResult;
use crate::memory::{StateReader, StateWriter};

/// エンベロープ生成器（Pulse 1/2・Noise 共通）です。
#[derive(Clone, Copy, Debug)]
pub struct EnvelopeUnit {
    start: bool,
    divider: u8,
    decay: u8,
    param: u8,
    loop_flag: bool,
    constant_volume: bool,
}

impl EnvelopeUnit {
    pub const fn new() -> Self {
        Self {
            start: false,
            divider: 0,
            decay: 0,
            param: 0,
            loop_flag: false,
            constant_volume: false,
        }
    }

    pub fn write_reg(&mut self, val: u8) {
        self.loop_flag = (val & ApuTiming::ENVELOPE_FLAG_LOOP) != 0;
        self.constant_volume = (val & ApuTiming::ENVELOPE_FLAG_CONST) != 0;
        self.param = val & ApuTiming::ENVELOPE_PARAM_MASK;
    }

    pub fn restart(&mut self) {
        self.start = true;
    }

    pub fn clock(&mut self) {
        if !self.start {
            if self.divider == 0 {
                self.divider = self.param;
                if self.decay == 0 {
                    if self.loop_flag {
                        self.decay = ApuTiming::ENVELOPE_MAX_VOLUME;
                    }
                } else {
                    self.decay = self.decay.wrapping_sub(1);
                }
            } else {
                self.divider = self.divider.wrapping_sub(1);
            }
        } else {
            self.start = false;
            self.decay = ApuTiming::ENVELOPE_MAX_VOLUME;
            self.divider = self.param;
        }
    }

    pub const fn output(&self) -> u8 {
        if self.constant_volume {
            self.param
        } else {
            self.decay
        }
    }

    pub fn save_state(&self, writer: &mut StateWriter) {
        writer.write_bool(self.start);
        writer.write_u8(self.divider);
        writer.write_u8(self.decay);
        writer.write_u8(self.param);
        writer.write_bool(self.loop_flag);
        writer.write_bool(self.constant_volume);
    }

    pub fn load_state(&mut self, reader: &mut StateReader<'_>) -> NesResult<()> {
        self.start = reader.read_bool()?;
        self.divider = reader.read_u8()?;
        self.decay = reader.read_u8()?;
        self.param = reader.read_u8()?;
        self.loop_flag = reader.read_bool()?;
        self.constant_volume = reader.read_bool()?;
        Ok(())
    }
}

impl Default for EnvelopeUnit {
    fn default() -> Self {
        Self::new()
    }
}

/// 矩形波チャンネル（Pulse 1: 1 の補数スイープ / Pulse 2: 2 の補数スイープ）です。
#[derive(Clone, Copy, Debug)]
pub struct PulseChannel {
    is_pulse1: bool,
    enabled: bool,
    duty: u8,
    seq_pos: u8,
    length_halt: bool,
    length_counter: u8,
    timer_period: u16,
    timer_counter: u16,
    sweep_enabled: bool,
    sweep_period: u8,
    sweep_negate: bool,
    sweep_shift: u8,
    sweep_divider: u8,
    sweep_reload: bool,
    envelope: EnvelopeUnit,
}

impl PulseChannel {
    pub const fn new(is_pulse1: bool) -> Self {
        Self {
            is_pulse1,
            enabled: false,
            duty: 0,
            seq_pos: 0,
            length_halt: false,
            length_counter: 0,
            timer_period: 0,
            timer_counter: 0,
            sweep_enabled: false,
            sweep_period: 0,
            sweep_negate: false,
            sweep_shift: 0,
            sweep_divider: 0,
            sweep_reload: false,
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
                self.duty = (val >> ApuTiming::DUTY_SHIFT) & (ApuTiming::DUTY_MASK as u8);
                self.length_halt = (val & ApuTiming::ENVELOPE_FLAG_LOOP) != 0;
                self.envelope.write_reg(val);
            }
            1 => {
                self.sweep_enabled = (val & ApuTiming::SWEEP_ENABLE_BIT) != 0;
                self.sweep_period =
                    (val >> ApuTiming::SWEEP_PERIOD_SHIFT) & ApuTiming::SWEEP_PERIOD_MASK;
                self.sweep_negate = (val & ApuTiming::SWEEP_NEGATE_BIT) != 0;
                self.sweep_shift = val & ApuTiming::SWEEP_SHIFT_MASK;
                self.sweep_reload = true;
            }
            2 => {
                self.timer_period =
                    (self.timer_period & ApuTiming::TIMER_HIGH_KEEP_MASK) | (val as u16);
            }
            3 => {
                let hi =
                    ((val as u16) & ApuTiming::TIMER_HIGH_3BIT_MASK) << ApuTiming::TIMER_HIGH_SHIFT;
                self.timer_period = (self.timer_period & ApuTiming::TIMER_LOW_KEEP_MASK) | hi;
                if self.enabled {
                    self.length_counter = lookup_length(val);
                }
                self.seq_pos = 0;
                self.envelope.restart();
            }
            _ => {}
        }
    }

    pub fn clock_timer(&mut self) {
        if self.timer_counter == 0 {
            self.timer_counter = self.timer_period;
            self.seq_pos = self.seq_pos.wrapping_add(1) & ((ApuTiming::PULSE_SEQ_LEN - 1) as u8);
        } else {
            self.timer_counter = self.timer_counter.wrapping_sub(1);
        }
    }

    pub fn clock_quarter(&mut self) {
        self.envelope.clock();
    }

    fn sweep_target_period(&self) -> u16 {
        let change = self.timer_period >> self.sweep_shift;
        if self.sweep_negate {
            let sub = if self.is_pulse1 {
                change.saturating_add(1)
            } else {
                change
            };
            self.timer_period.saturating_sub(sub)
        } else {
            self.timer_period.wrapping_add(change)
        }
    }

    fn is_muted(&self) -> bool {
        if self.length_counter == 0 || self.timer_period < ApuTiming::PULSE_MIN_PERIOD {
            return true;
        }
        let target = self.sweep_target_period();
        !self.sweep_negate && target > ApuTiming::TIMER_11BIT_MASK
    }

    pub fn clock_half(&mut self) {
        if !self.length_halt && self.length_counter > 0 {
            self.length_counter = self.length_counter.wrapping_sub(1);
        }
        let target = self.sweep_target_period();
        let muting = self.timer_period < ApuTiming::PULSE_MIN_PERIOD
            || (!self.sweep_negate && target > ApuTiming::TIMER_11BIT_MASK);
        if self.sweep_divider == 0 && self.sweep_enabled && self.sweep_shift > 0 && !muting {
            self.timer_period = target;
        }
        if self.sweep_divider == 0 || self.sweep_reload {
            self.sweep_divider = self.sweep_period;
            self.sweep_reload = false;
        } else {
            self.sweep_divider = self.sweep_divider.wrapping_sub(1);
        }
    }

    pub fn output(&self) -> u8 {
        if self.is_muted() {
            return 0;
        }
        let seq = PULSE_DUTY_TABLE
            .get(self.duty as usize)
            .and_then(|row| row.get(self.seq_pos as usize))
            .copied()
            .unwrap_or(0);
        if seq == 0 { 0 } else { self.envelope.output() }
    }

    pub fn save_state(&self, writer: &mut StateWriter) {
        writer.write_bool(self.enabled);
        writer.write_u8(self.duty);
        writer.write_u8(self.seq_pos);
        writer.write_bool(self.length_halt);
        writer.write_u8(self.length_counter);
        writer.write_u16_le(self.timer_period);
        writer.write_u16_le(self.timer_counter);
        writer.write_bool(self.sweep_enabled);
        writer.write_u8(self.sweep_period);
        writer.write_bool(self.sweep_negate);
        writer.write_u8(self.sweep_shift);
        writer.write_u8(self.sweep_divider);
        writer.write_bool(self.sweep_reload);
        self.envelope.save_state(writer);
    }

    pub fn load_state(&mut self, reader: &mut StateReader<'_>) -> NesResult<()> {
        self.enabled = reader.read_bool()?;
        self.duty = reader.read_u8()?;
        self.seq_pos = reader.read_u8()?;
        self.length_halt = reader.read_bool()?;
        self.length_counter = reader.read_u8()?;
        self.timer_period = reader.read_u16_le()?;
        self.timer_counter = reader.read_u16_le()?;
        self.sweep_enabled = reader.read_bool()?;
        self.sweep_period = reader.read_u8()?;
        self.sweep_negate = reader.read_bool()?;
        self.sweep_shift = reader.read_u8()?;
        self.sweep_divider = reader.read_u8()?;
        self.sweep_reload = reader.read_bool()?;
        self.envelope.load_state(reader)
    }
}

/// 三角波チャンネル（停止時値保持・超音波域中立値 `7`）です。
#[derive(Clone, Copy, Debug)]
pub struct TriangleChannel {
    enabled: bool,
    control_flag: bool,
    linear_reload_val: u8,
    linear_counter: u8,
    linear_reload_flag: bool,
    length_counter: u8,
    timer_period: u16,
    timer_counter: u16,
    seq_pos: u8,
}

impl TriangleChannel {
    pub const fn new() -> Self {
        Self {
            enabled: false,
            control_flag: false,
            linear_reload_val: 0,
            linear_counter: 0,
            linear_reload_flag: false,
            length_counter: 0,
            timer_period: 0,
            timer_counter: 0,
            seq_pos: 0,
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
                self.control_flag = (val & ApuTiming::TRIANGLE_CONTROL_BIT) != 0;
                self.linear_reload_val = val & ApuTiming::TRIANGLE_LINEAR_MASK;
            }
            2 => {
                self.timer_period =
                    (self.timer_period & ApuTiming::TIMER_HIGH_KEEP_MASK) | (val as u16);
            }
            3 => {
                let hi =
                    ((val as u16) & ApuTiming::TIMER_HIGH_3BIT_MASK) << ApuTiming::TIMER_HIGH_SHIFT;
                self.timer_period = (self.timer_period & ApuTiming::TIMER_LOW_KEEP_MASK) | hi;
                if self.enabled {
                    self.length_counter = lookup_length(val);
                }
                self.linear_reload_flag = true;
            }
            _ => {}
        }
    }

    pub fn clock_timer(&mut self) {
        if self.timer_counter == 0 {
            self.timer_counter = self.timer_period;
            if self.length_counter > 0
                && self.linear_counter > 0
                && self.timer_period >= ApuTiming::TRIANGLE_ULTRASONIC_MIN_PERIOD
            {
                self.seq_pos = self.seq_pos.wrapping_add(1) & ((ApuTiming::TRI_SEQ_LEN - 1) as u8);
            }
        } else {
            self.timer_counter = self.timer_counter.wrapping_sub(1);
        }
    }

    pub fn clock_quarter(&mut self) {
        if self.linear_reload_flag {
            self.linear_counter = self.linear_reload_val;
        } else if self.linear_counter > 0 {
            self.linear_counter = self.linear_counter.wrapping_sub(1);
        }
        if !self.control_flag {
            self.linear_reload_flag = false;
        }
    }

    pub fn clock_half(&mut self) {
        if !self.control_flag && self.length_counter > 0 {
            self.length_counter = self.length_counter.wrapping_sub(1);
        }
    }

    pub fn output(&self) -> u8 {
        if self.timer_period < ApuTiming::TRIANGLE_ULTRASONIC_MIN_PERIOD {
            return ApuTiming::TRIANGLE_NEUTRAL_LEVEL;
        }
        TRIANGLE_SEQ_TABLE
            .get(self.seq_pos as usize)
            .copied()
            .unwrap_or(ApuTiming::TRIANGLE_NEUTRAL_LEVEL)
    }

    pub fn save_state(&self, writer: &mut StateWriter) {
        writer.write_bool(self.enabled);
        writer.write_bool(self.control_flag);
        writer.write_u8(self.linear_reload_val);
        writer.write_u8(self.linear_counter);
        writer.write_bool(self.linear_reload_flag);
        writer.write_u8(self.length_counter);
        writer.write_u16_le(self.timer_period);
        writer.write_u16_le(self.timer_counter);
        writer.write_u8(self.seq_pos);
    }

    pub fn load_state(&mut self, reader: &mut StateReader<'_>) -> NesResult<()> {
        self.enabled = reader.read_bool()?;
        self.control_flag = reader.read_bool()?;
        self.linear_reload_val = reader.read_u8()?;
        self.linear_counter = reader.read_u8()?;
        self.linear_reload_flag = reader.read_bool()?;
        self.length_counter = reader.read_u8()?;
        self.timer_period = reader.read_u16_le()?;
        self.timer_counter = reader.read_u16_le()?;
        self.seq_pos = reader.read_u8()?;
        Ok(())
    }
}

impl Default for TriangleChannel {
    fn default() -> Self {
        Self::new()
    }
}
