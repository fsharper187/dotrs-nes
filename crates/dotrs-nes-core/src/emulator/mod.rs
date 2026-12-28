pub use runner::{
    BufferNesOutput, ConsoleNesOutput, NesOutput, dispatch, dispatch_with_output, run_audio_verify,
    run_headless, run_inspect, run_list_devices, run_selftest, run_trace,
};

pub mod runner;

use alloc::vec::Vec;
use dotrs::System::IO::Hashing::Crc32;

use crate::apu::Apu;
use crate::bus::NesBus;
use crate::cartridge::Cartridge;
use crate::cpu::{Cpu, CpuBus, StepOutcome};
use crate::domain::{
    CpuAddr, CpuRunState, CycleQuota, FrameOutcome, MapperId, Mirroring, NesResult, TraceEvent,
};
use crate::joypad::PadButtons;
use crate::memory::{StateReader, StateWriter};
use crate::ppu::{FrameBuffer, Ppu};

/// 端末・ファイル I/O 非依存の純粋 `#![no_std]` NES 統合コアです。
pub struct NesCore {
    cpu: Cpu,
    bus: NesBus,
}

impl NesCore {
    /// iNES v1 / NES 2.0 バイト列からエミュレータを構築し、電源投入リセットを実行します。
    pub fn from_ines_bytes(rom_bytes: &[u8]) -> NesResult<Self> {
        let cartridge = Cartridge::from_ines_bytes(rom_bytes)?;
        let mut core = Self {
            cpu: Cpu::new(),
            bus: NesBus::new(cartridge),
        };
        core.cpu.power_on(&mut core.bus);
        Ok(core)
    }

    pub fn power_on(&mut self) {
        self.bus.reset_for_power_on();
        self.cpu.power_on(&mut self.bus);
    }

    pub fn soft_reset(&mut self) {
        self.cpu.soft_reset(&mut self.bus);
    }

    pub fn set_pc(&mut self, addr: CpuAddr) {
        self.cpu.set_pc(addr);
    }

    pub fn set_pad1(&mut self, state: PadButtons) {
        self.bus.set_pad1(state);
    }

    pub fn set_pad2(&mut self, state: PadButtons) {
        self.bus.set_pad2(state);
    }

    pub fn set_record_audio(&mut self, enabled: bool) {
        self.bus.set_record_audio(enabled);
    }

    pub fn set_event_log_enabled(&mut self, enabled: bool) {
        self.bus.set_event_log_enabled(enabled);
    }

    pub fn drain_events(&mut self) -> Vec<TraceEvent> {
        self.bus.drain_events()
    }

    pub fn peek_cpu(&self, addr: CpuAddr) -> u8 {
        self.bus.peek(addr)
    }

    pub fn write_cpu_for_test(&mut self, addr: CpuAddr, val: u8) {
        self.bus.write(addr, val);
    }

    pub const fn cpu(&self) -> &Cpu {
        &self.cpu
    }

    pub const fn ppu(&self) -> &Ppu {
        self.bus.ppu()
    }

    pub const fn apu(&self) -> &Apu {
        self.bus.apu()
    }

    pub fn mapper_id(&self) -> MapperId {
        self.bus.mapper_id()
    }

    pub fn mirroring(&self) -> Mirroring {
        self.bus.mirroring()
    }

    pub fn has_battery(&self) -> bool {
        self.bus.has_battery()
    }

    pub fn sram_bytes(&self) -> &[u8] {
        self.bus.sram_bytes()
    }

    pub fn load_sram(&mut self, data: &[u8]) {
        self.bus.load_sram(data);
    }

    pub fn sram_crc32(&self) -> u32 {
        Crc32::hash_to_u32(self.sram_bytes())
    }

    pub fn frame_buffer(&self) -> &FrameBuffer {
        self.bus.frame_buffer()
    }

    pub fn audio_samples(&self) -> &[i16] {
        self.bus.audio_samples()
    }

    pub fn take_audio_samples(&mut self, out: &mut Vec<i16>) {
        self.bus.take_audio_samples(out);
    }

    pub fn clear_audio_samples(&mut self) {
        self.bus.clear_audio_samples();
    }

    /// ステレオ `f32` PCM の出力サンプルレート（`8_000..=192_000 Hz`）を設定します。
    pub fn set_audio_sample_rate(&mut self, sample_rate_hz: u32) -> NesResult<()> {
        self.bus.set_audio_sample_rate(sample_rate_hz)
    }

    pub const fn audio_sample_rate(&self) -> u32 {
        self.bus.audio_sample_rate()
    }

    pub fn set_record_pcm_f32(&mut self, enabled: bool) {
        self.bus.set_record_pcm_f32(enabled);
    }

    /// 蓄積済みステレオインターリーブ `f32` PCM 列（`[L0, R0, L1, R1, ...]`）を返します。
    pub fn pcm_samples_f32(&self) -> &[f32] {
        self.bus.pcm_samples_f32()
    }

    /// 蓄積済みステレオ `f32` PCM を `out` 末尾へ移動します（上書きする場合は呼び出し側で事前に `out.clear()` してください）。
    pub fn take_pcm_samples_f32(&mut self, out: &mut Vec<f32>) {
        self.bus.take_pcm_samples_f32(out);
    }

    pub fn clear_pcm_samples_f32(&mut self) {
        self.bus.clear_pcm_samples_f32();
    }

    /// 1 CPU 命令（＋割り込み／OAM DMA／DMC DMA 分の PPU 3 倍ドット＆APU サイクル同期）を実行します。
    pub fn step_instruction(&mut self) -> StepOutcome {
        let outcome = self.cpu.step(&mut self.bus);
        self.bus.inc_step_index();
        outcome
    }

    /// PPU が次の新規フレーム完成に到達するか、停止／上限到達するまで進行します。
    pub fn step_frame(&mut self) -> FrameOutcome {
        self.bus.clear_frame_completed();
        let start_cycles = self.cpu.cycles().raw();
        let mut elapsed_in_frame: u64 = 0;

        loop {
            if let CpuRunState::Halted { opcode, pc } = self.cpu.run_state() {
                return FrameOutcome::CpuHalted {
                    opcode,
                    pc,
                    cycles: elapsed_in_frame,
                };
            }
            if self.bus.is_frame_completed() {
                return FrameOutcome::FrameCompleted {
                    cycles: elapsed_in_frame,
                };
            }
            if elapsed_in_frame >= CycleQuota::MAX_CYCLES_PER_FRAME {
                return FrameOutcome::QuotaExceeded {
                    cycles: elapsed_in_frame,
                };
            }
            let _ = self.step_instruction();
            elapsed_in_frame = self.cpu.cycles().raw().saturating_sub(start_cycles);
        }
    }

    /// 決定論クイックステートスナップショット（`DNES` マジック＋末尾 CRC-32）を生成します。
    ///
    /// ワイヤ順: `Header -> Cpu -> Bus body -> CRC32`
    pub fn save_state(&self) -> Vec<u8> {
        let mut writer = StateWriter::with_capacity(80_000);
        self.bus.write_state_header(&mut writer);
        self.cpu.save_state(&mut writer);
        self.bus.save_state_body(&mut writer);
        writer.finish_with_crc32()
    }

    /// マジック・版数・末尾 CRC-32・ROM 一致を検証した上で非破壊復元します。
    pub fn load_state(&mut self, snapshot: &[u8]) -> NesResult<()> {
        let mut reader = StateReader::open_verified(snapshot)?;
        self.bus.verify_state_header(&mut reader)?;

        let mut next_cpu = Cpu::new();
        next_cpu.load_state(&mut reader)?;

        self.bus.load_state_body(&mut reader)?;
        self.cpu = next_cpu;
        Ok(())
    }
}
