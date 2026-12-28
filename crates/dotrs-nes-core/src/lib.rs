#![no_std]
#![forbid(unsafe_code)]
#![allow(non_snake_case)]

extern crate alloc;

pub use apu::{
    Apu, ApuCycleOutcome, ApuTiming, DMC_RATE_TABLE, DmcChannel, EnvelopeUnit, IntegerDownsampler,
    LENGTH_TABLE, NOISE_PERIOD_TABLE, NoiseChannel, PULSE_DAC_LUT, PULSE_DUTY_TABLE, PulseChannel,
    Q32PcmDownsampler, TND_DAC_LUT, TRIANGLE_SEQ_TABLE, TriangleChannel, encode_riff_wav,
    lookup_length, mix_channels_integer, pcm_crc32, pcm_f32_crc32, pcm_f32_xxhash64,
    pulse_dac_value, tnd_dac_value, validate_pcm_f32_buffer,
};
pub use audio::{
    DEFAULT_BUFFER_FRAMES, DEFAULT_SAMPLE_RATE_HZ, DEFAULT_VOLUME_PERCENT, LinuxBackendArg,
    MAX_BUFFER_FRAMES, MAX_SAMPLE_RATE_HZ, MAX_VOLUME_PERCENT, MIN_BUFFER_FRAMES,
    MIN_SAMPLE_RATE_HZ, NesAudioConfig, NesAudioDriver, NesAudioMode, ResolvedSpeaker,
    SpeakerResolveError, VOLUME_STEP_PERCENT, build_output_options, enumerate_speakers,
    enumerate_speakers_with_bus, format_active_backend, format_resolve_error_with_hint,
    format_speaker_list, resolve_output_device,
};
pub use cartridge::{
    Asm6502, Cartridge, CnromMapper, InesHeader, InesRomBuilder, Mapper, Mmc1Mapper, Mmc3Mapper,
    Mmc3Spec, NromMapper, ParsedInesImage, SOLID_TILE_1, UxromMapper, build_apu_5ch_rom,
    build_battery_sram_rom, build_builtin_apu_showcase_rom, build_builtin_demo_rom,
    build_cpu_precision_rom, build_joypad_echo_rom, build_mmc3_irq_rom, build_sprite0_split_rom,
    resolve_bank_offset,
};
pub use cli::{
    AudioVerifyOptions, CliCommand, FrameSkipPolicy, PeekSpec, PlayOptions, RunOptions,
    TraceOptions, help_text, parse_cli, version_text,
};
pub use cpu::{AddrMode, Cpu, CpuBus, Mnemonic, OpcodeInfo, StepOutcome, decode_opcode};
pub use cui::{
    ButtonHoldLatch, CuiRenderer, DisplayScale, KeyAction, format_play_hud, map_key_event,
    run_cui_renderer_selftest, run_play,
};
pub use domain::{
    ByteConst, CpuAddr, CpuCycle, CpuRunState, CycleQuota, FrameOutcome, InesFormatVariant,
    MapperId, Mirroring, NesError, NesResult, PpuAddr, Registers, RomQuota, StackPointer,
    StateFormatSpec, StatusFlags, StopReason, TraceEvent, TraceEventKind, TraceQuota,
};
pub use emulator::{
    BufferNesOutput, ConsoleNesOutput, NesCore, NesOutput, dispatch, dispatch_with_output,
    run_audio_verify, run_headless, run_inspect, run_list_devices, run_selftest, run_trace,
};
pub use joypad::{
    InputScript, InputSegment, JoypadBusSpec, JoypadButton, JoypadPair, JoypadPort, PadButtons,
};
pub use memory::{
    FixedRam, RomBank, StateReader, StateWriter, format_hex_bytes, format_hex_u8, format_hex_u16,
    format_hex_u32, parse_hex_u16_strict,
};
pub use ppu::{
    ActiveSprite, FrameBuffer, LoopyRegisters, NesSystemPalette, OamEntry, Ppu, PpuCtrl,
    PpuDotOutcome, PpuMask, PpuMemoryMap, PpuRegIndex, PpuRegs, PpuStatus, PpuTiming, RgbColor,
    ScreenGeometry, SpriteAttr, SpriteDotEvents, SpriteEngine, SpritePixel, SpriteSize,
    SpriteTimingSpec, Vram,
};
pub use selftest::{SelftestReport, run_core_selftests};
pub use trace::{DisasmLine, disassemble_at, format_trace_event, format_trace_line};

pub mod apu;
pub mod audio;
pub mod cartridge;
pub mod cli;
pub mod cpu;
pub mod cui;
pub mod domain;
pub mod emulator;
pub mod joypad;
pub mod memory;
pub mod ppu;
pub mod selftest;
pub mod trace;

pub(crate) mod bus;

use alloc::string::String;

pub const APP_NAME: &str = "dotrs-nes";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// CLI 起動エントリポイントです。
pub fn run_cli(raw_args: &[String]) -> NesResult<()> {
    emulator::runner::dispatch(raw_args)
}
