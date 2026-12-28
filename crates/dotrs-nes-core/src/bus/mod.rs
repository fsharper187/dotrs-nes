use alloc::vec::Vec;

use crate::apu::{Apu, ApuTiming};
use crate::cartridge::Cartridge;
use crate::cpu::CpuBus;
use crate::domain::{
    CpuAddr, CpuCycle, MapperId, Mirroring, NesError, NesResult, StateFormatSpec, TraceEvent,
    TraceEventKind,
};
use crate::joypad::{JoypadBusSpec, JoypadPair, PadButtons};
use crate::memory::{FixedRam, StateReader, StateWriter};
use crate::ppu::{FrameBuffer, Ppu};

/// 64KB CPU バス・DMA・PPU 3倍ドット／APU／Cartridge 同期を統括する内部バスです。
pub(crate) struct NesBus {
    wram: FixedRam,
    ppu: Ppu,
    apu: Apu,
    joypads: JoypadPair,
    cartridge: Cartridge,
    bus_cycles: CpuCycle,
    pending_dma_stall: CpuCycle,
    last_cpu_data_bus: u8,
    in_dmc_dma: bool,
    prev_mmc3_irq: bool,
    frame_completed_flag: bool,
    event_log_enabled: bool,
    current_step_index: u64,
    events: Vec<TraceEvent>,
}

impl NesBus {
    pub(crate) fn new(cartridge: Cartridge) -> Self {
        Self {
            wram: FixedRam::new(CpuAddr::WRAM_BYTES),
            ppu: Ppu::new(),
            apu: Apu::new(),
            joypads: JoypadPair::new(),
            cartridge,
            bus_cycles: CpuCycle::ZERO,
            pending_dma_stall: CpuCycle::ZERO,
            last_cpu_data_bus: JoypadBusSpec::POWER_ON_DATA_BUS,
            in_dmc_dma: false,
            prev_mmc3_irq: false,
            frame_completed_flag: false,
            event_log_enabled: false,
            current_step_index: 0,
            events: Vec::new(),
        }
    }

    pub(crate) fn reset_for_power_on(&mut self) {
        self.wram.clear();
        self.ppu.reset();
        self.apu.reset();
        self.joypads.reset();
        self.bus_cycles = CpuCycle::ZERO;
        self.pending_dma_stall = CpuCycle::ZERO;
        self.last_cpu_data_bus = JoypadBusSpec::POWER_ON_DATA_BUS;
        self.in_dmc_dma = false;
        self.prev_mmc3_irq = false;
        self.frame_completed_flag = false;
        self.current_step_index = 0;
        self.events.clear();
    }

    pub(crate) fn set_pad1(&mut self, state: PadButtons) {
        self.joypads.p1.set_buttons(state);
    }

    pub(crate) fn set_pad2(&mut self, state: PadButtons) {
        self.joypads.p2.set_buttons(state);
    }

    pub(crate) fn set_record_audio(&mut self, enabled: bool) {
        self.apu.set_record_samples(enabled);
    }

    pub(crate) fn set_event_log_enabled(&mut self, enabled: bool) {
        self.event_log_enabled = enabled;
        if !enabled {
            self.events.clear();
        }
    }

    pub(crate) fn drain_events(&mut self) -> Vec<TraceEvent> {
        core::mem::take(&mut self.events)
    }

    pub(crate) const fn ppu(&self) -> &Ppu {
        &self.ppu
    }

    pub(crate) const fn apu(&self) -> &Apu {
        &self.apu
    }

    pub(crate) fn mapper_id(&self) -> MapperId {
        self.cartridge.mapper_id()
    }

    pub(crate) fn mirroring(&self) -> Mirroring {
        self.cartridge.mirroring()
    }

    pub(crate) fn has_battery(&self) -> bool {
        self.cartridge.header().has_battery
    }

    pub(crate) fn sram_bytes(&self) -> &[u8] {
        self.cartridge.sram_slice()
    }

    pub(crate) fn load_sram(&mut self, data: &[u8]) {
        self.cartridge.load_sram(data);
    }

    pub(crate) fn frame_buffer(&self) -> &FrameBuffer {
        &self.ppu.frame_buffer
    }

    pub(crate) fn audio_samples(&self) -> &[i16] {
        self.apu.audio_samples()
    }

    pub(crate) fn take_audio_samples(&mut self, out: &mut Vec<i16>) {
        self.apu.take_audio_samples(out);
    }

    pub(crate) fn clear_audio_samples(&mut self) {
        self.apu.clear_audio_samples();
    }

    pub(crate) fn set_audio_sample_rate(&mut self, sample_rate_hz: u32) -> NesResult<()> {
        self.apu.set_output_sample_rate(sample_rate_hz)
    }

    pub(crate) const fn audio_sample_rate(&self) -> u32 {
        self.apu.output_sample_rate()
    }

    pub(crate) fn set_record_pcm_f32(&mut self, enabled: bool) {
        self.apu.set_record_pcm_f32(enabled);
    }

    pub(crate) fn pcm_samples_f32(&self) -> &[f32] {
        self.apu.pcm_samples_f32()
    }

    pub(crate) fn take_pcm_samples_f32(&mut self, out: &mut Vec<f32>) {
        self.apu.take_pcm_samples_f32(out);
    }

    pub(crate) fn clear_pcm_samples_f32(&mut self) {
        self.apu.clear_pcm_samples_f32();
    }

    pub(crate) fn inc_step_index(&mut self) {
        self.current_step_index = self.current_step_index.saturating_add(1);
    }

    pub(crate) fn clear_frame_completed(&mut self) {
        self.frame_completed_flag = false;
    }

    pub(crate) const fn is_frame_completed(&self) -> bool {
        self.frame_completed_flag
    }

    pub(crate) fn write_state_header(&self, writer: &mut StateWriter) {
        writer.write_bytes(&StateFormatSpec::MAGIC);
        writer.write_u32_le(StateFormatSpec::VERSION);
        writer.write_u16_le(self.cartridge.mapper_id().raw());
        writer.write_u32_le(self.cartridge.prg_crc32());
        writer.write_u32_le(self.cartridge.chr_len());
    }

    pub(crate) fn save_state_body(&self, writer: &mut StateWriter) {
        writer.write_bytes(self.wram.as_slice());
        writer.write_u64_le(self.bus_cycles.raw());
        writer.write_u64_le(self.pending_dma_stall.raw());
        writer.write_u8(self.last_cpu_data_bus);
        writer.write_bool(self.in_dmc_dma);
        writer.write_bool(self.prev_mmc3_irq);
        writer.write_bool(self.frame_completed_flag);
        writer.write_u64_le(self.current_step_index);

        self.ppu.save_state(writer);
        self.apu.save_state(writer);
        self.joypads.save_state(writer);
        self.cartridge.save_state(writer);
    }

    pub(crate) fn verify_state_header(&self, reader: &mut StateReader<'_>) -> NesResult<()> {
        let magic = reader.read_exact_slice(StateFormatSpec::MAGIC_BYTES)?;
        if magic != StateFormatSpec::MAGIC.as_slice() {
            return Err(NesError::InvalidStateData);
        }
        let version = reader.read_u32_le()?;
        if version != StateFormatSpec::VERSION {
            return Err(NesError::InvalidStateData);
        }
        let mapper_raw = reader.read_u16_le()?;
        let prg_crc = reader.read_u32_le()?;
        let chr_len = reader.read_u32_le()?;
        if mapper_raw != self.cartridge.mapper_id().raw()
            || prg_crc != self.cartridge.prg_crc32()
            || chr_len != self.cartridge.chr_len()
        {
            return Err(NesError::InvalidStateData);
        }
        Ok(())
    }

    pub(crate) fn load_state_body(&mut self, reader: &mut StateReader<'_>) -> NesResult<()> {
        let wram_bytes = reader.read_exact_slice(self.wram.len())?;
        let mut next_wram = FixedRam::new(self.wram.len());
        next_wram.copy_from_exact(wram_bytes)?;

        let bus_cycles = CpuCycle::new(reader.read_u64_le()?);
        let pending_dma_stall = CpuCycle::new(reader.read_u64_le()?);
        let last_cpu_data_bus = reader.read_u8()?;
        let in_dmc_dma = reader.read_bool()?;
        let prev_mmc3_irq = reader.read_bool()?;
        let frame_completed_flag = reader.read_bool()?;
        let current_step_index = reader.read_u64_le()?;

        let mut next_ppu = Ppu::new();
        next_ppu.load_state(reader)?;

        let mut next_apu = Apu::new();
        next_apu.load_state(reader)?;

        let mut next_joypads = JoypadPair::new();
        next_joypads.load_state(reader)?;

        // カートリッジ復元や EOF 検証に失敗した際にも既存状態を壊さないよう退避する
        let mut backup_writer = StateWriter::with_capacity(16_384);
        self.cartridge.save_state(&mut backup_writer);
        let cart_backup = backup_writer.finish_with_crc32();

        if let Err(err) = self.cartridge.load_state(reader) {
            if let Ok(mut restore_reader) = StateReader::open_verified(&cart_backup) {
                let _ = self.cartridge.load_state(&mut restore_reader);
            }
            return Err(err);
        }
        if let Err(err) = reader.ensure_eof() {
            if let Ok(mut restore_reader) = StateReader::open_verified(&cart_backup) {
                let _ = self.cartridge.load_state(&mut restore_reader);
            }
            return Err(err);
        }

        self.wram = next_wram;
        self.bus_cycles = bus_cycles;
        self.pending_dma_stall = pending_dma_stall;
        self.last_cpu_data_bus = last_cpu_data_bus;
        self.in_dmc_dma = in_dmc_dma;
        self.prev_mmc3_irq = prev_mmc3_irq;
        self.frame_completed_flag = frame_completed_flag;
        self.current_step_index = current_step_index;
        self.ppu = next_ppu;
        self.apu = next_apu;
        self.joypads = next_joypads;
        self.events.clear();
        Ok(())
    }

    fn record_event(&mut self, kind: TraceEventKind) {
        if self.event_log_enabled {
            self.events.push(TraceEvent {
                step: self.current_step_index,
                cpu_cycle: self.bus_cycles.raw(),
                scanline: self.ppu.scanline(),
                dot: self.ppu.dot(),
                kind,
            });
        }
    }

    fn perform_oam_dma(&mut self, page: u8) {
        self.record_event(TraceEventKind::OamDma);
        let base = CpuAddr::from_le_bytes(0, page);
        for offset in 0..CpuCycle::OAM_DMA_BYTES {
            let src_addr = base.wrapping_add(offset as u16);
            let data = self.read(src_addr);
            self.ppu.regs.write_oam_dma_byte(offset as u8, data);
        }
        let penalty = if self.bus_cycles.is_odd() {
            CpuCycle::OAM_DMA_ODD_PENALTY
        } else {
            0
        };
        let stall = CpuCycle::OAM_DMA_BASE_CYCLES.saturating_add(penalty);
        self.pending_dma_stall = self.pending_dma_stall.saturating_add(stall);
        self.advance_cpu_cycles(stall);
    }

    fn tick_single_cpu_cycle(&mut self) {
        self.bus_cycles = self.bus_cycles.saturating_add(1);

        for _ in 0..CpuCycle::PPU_DOTS_PER_CPU_CYCLE {
            let ppu_out = self.ppu.tick_dot(&mut self.cartridge);
            if ppu_out.frame_completed {
                self.frame_completed_flag = true;
            }
            if ppu_out.vblank_nmi_triggered {
                self.record_event(TraceEventKind::VblankNmi);
            }
            if ppu_out.sprite_zero_hit_edge {
                self.record_event(TraceEventKind::Sprite0Hit);
            }
        }

        let apu_out = self.apu.tick_cpu_cycle();
        if apu_out.frame_irq_edge {
            self.record_event(TraceEventKind::ApuFrameIrq);
        }
        if apu_out.dmc_irq_edge {
            self.record_event(TraceEventKind::ApuDmcIrq);
        }

        self.cartridge.tick_cpu_cycle();
        let mmc3_now = self.cartridge.mapper_id() == MapperId::MMC3 && self.cartridge.irq_pending();
        if !self.prev_mmc3_irq && mmc3_now {
            self.record_event(TraceEventKind::Mmc3Irq);
        }
        self.prev_mmc3_irq = mmc3_now;

        if !self.in_dmc_dma
            && let Some(dmc_addr) = self.apu.needs_dmc_dma_addr()
        {
            self.in_dmc_dma = true;
            let sample_byte = self.cartridge.cpu_read(dmc_addr).unwrap_or(0);
            if self.apu.feed_dmc_dma_byte(sample_byte) {
                self.record_event(TraceEventKind::ApuDmcIrq);
            }
            self.pending_dma_stall = self
                .pending_dma_stall
                .saturating_add(CpuCycle::DMC_DMA_STALL_CYCLES);
            for _ in 0..CpuCycle::DMC_DMA_STALL_CYCLES {
                self.tick_single_cpu_cycle();
            }
            self.in_dmc_dma = false;
        }
    }
}

impl CpuBus for NesBus {
    fn peek(&self, addr: CpuAddr) -> u8 {
        let raw = addr.raw();
        if raw <= CpuAddr::WRAM_END {
            self.wram.read(addr.wram_offset())
        } else if raw <= CpuAddr::PPU_REG_END {
            self.ppu.peek_reg(addr.ppu_reg_index())
        } else if raw == ApuTiming::REG_STATUS {
            self.apu.peek_status()
        } else if raw == CpuAddr::JOYPAD1_REG {
            self.joypads.peek_port1(self.last_cpu_data_bus)
        } else if raw == CpuAddr::JOYPAD2_FRAME_REG {
            self.joypads.peek_port2(self.last_cpu_data_bus)
        } else if raw <= CpuAddr::APU_TEST_END {
            0
        } else {
            self.cartridge.cpu_peek(addr).unwrap_or(0)
        }
    }

    fn read(&mut self, addr: CpuAddr) -> u8 {
        let raw = addr.raw();
        let val = if raw <= CpuAddr::WRAM_END {
            self.wram.read(addr.wram_offset())
        } else if raw <= CpuAddr::PPU_REG_END {
            self.ppu.read_reg(addr.ppu_reg_index(), &mut self.cartridge)
        } else if raw == ApuTiming::REG_STATUS {
            self.apu.read_status()
        } else if raw == CpuAddr::JOYPAD1_REG {
            self.joypads.read_port1(self.last_cpu_data_bus)
        } else if raw == CpuAddr::JOYPAD2_FRAME_REG {
            self.joypads.read_port2(self.last_cpu_data_bus)
        } else if raw <= CpuAddr::APU_TEST_END {
            0
        } else {
            self.cartridge.cpu_read(addr).unwrap_or(0)
        };
        self.last_cpu_data_bus = val;
        val
    }

    fn write(&mut self, addr: CpuAddr, val: u8) {
        self.last_cpu_data_bus = val;
        let raw = addr.raw();
        if raw <= CpuAddr::WRAM_END {
            self.wram.write(addr.wram_offset(), val);
        } else if raw <= CpuAddr::PPU_REG_END {
            self.ppu
                .write_reg(addr.ppu_reg_index(), val, &mut self.cartridge);
        } else if raw == CpuAddr::OAM_DMA_REG {
            self.perform_oam_dma(val);
        } else if raw == CpuAddr::JOYPAD1_REG {
            let _ = self.joypads.write_strobe(val);
        } else if raw == ApuTiming::REG_FRAME_COUNTER || raw <= CpuAddr::APU_STATUS_REG {
            self.apu.write_reg(addr, val);
        } else if raw <= CpuAddr::APU_TEST_END {
            // APU テスト領域は通常無効
        } else {
            let _ = self.cartridge.cpu_write(addr, val);
        }
    }

    fn advance_cpu_cycles(&mut self, cycles: u64) {
        for _ in 0..cycles {
            self.tick_single_cpu_cycle();
        }
    }

    fn take_dma_stall_cycles(&mut self) -> CpuCycle {
        let stall = self.pending_dma_stall;
        self.pending_dma_stall = CpuCycle::ZERO;
        stall
    }

    fn poll_nmi(&mut self) -> bool {
        self.ppu.take_nmi()
    }

    fn irq_active(&self) -> bool {
        self.apu.irq_pending() || self.cartridge.irq_pending()
    }
}
