use alloc::string::String;
use core::hint::black_box;
use dotrs::System::IO::PathBuf;
use dotrs::System::{KeyCode, KeyEvent, KeyModifiers};
use dotrs_audio::{ActiveBackend, DeviceFallbackPolicy, DeviceSelector};
use dotrs_nes_core::{
    AudioVerifyOptions, BufferNesOutput, ButtonHoldLatch, CliCommand, ConsoleNesOutput, CpuAddr,
    CuiRenderer, DEFAULT_BUFFER_FRAMES, DEFAULT_SAMPLE_RATE_HZ, DEFAULT_VOLUME_PERCENT,
    DisplayScale, InputScript, JoypadButton, JoypadPort, LinuxBackendArg, MAX_BUFFER_FRAMES,
    MAX_SAMPLE_RATE_HZ, MAX_VOLUME_PERCENT, MIN_BUFFER_FRAMES, MIN_SAMPLE_RATE_HZ, MapperId,
    Mirroring, NesAudioConfig, NesAudioDriver, NesAudioMode, NesCore, NesError, NesOutput,
    NesResult, NesSystemPalette, PULSE_DAC_LUT, PadButtons, PlayOptions, PpuAddr, PpuTiming,
    Q32PcmDownsampler, RunOptions, SpeakerResolveError, StateReader, StateWriter, TND_DAC_LUT,
    TraceEvent, TraceEventKind, TraceOptions, VOLUME_STEP_PERCENT, apu, audio, build_apu_5ch_rom,
    build_battery_sram_rom, build_builtin_apu_showcase_rom, build_builtin_demo_rom,
    build_cpu_precision_rom, build_joypad_echo_rom, build_mmc3_irq_rom, build_output_options,
    build_sprite0_split_rom, cartridge, cli, cpu, cui, decode_opcode, disassemble_at, dispatch,
    dispatch_with_output, domain, emulator, encode_riff_wav, enumerate_speakers,
    enumerate_speakers_with_bus, format_active_backend, format_play_hud,
    format_resolve_error_with_hint, format_speaker_list, format_trace_event, format_trace_line,
    help_text, joypad, map_key_event, memory, mix_channels_integer, parse_cli,
    parse_hex_u16_strict, pcm_crc32, pcm_f32_crc32, pcm_f32_xxhash64, ppu, resolve_output_device,
    run_audio_verify, run_cli, run_core_selftests, run_cui_renderer_selftest, run_headless,
    run_inspect, run_list_devices, run_play, run_selftest, run_trace, selftest, trace,
    validate_pcm_f32_buffer, version_text,
};

pub(crate) fn probe_core_modules() {
    let rom = black_box(build_builtin_demo_rom());
    if let Ok(mut core) = NesCore::from_ines_bytes(&rom) {
        let _ = black_box(core.step_instruction());
        let _ = black_box(core.peek_cpu(CpuAddr::RESET_VECTOR));
        let _ = black_box(disassemble_at(&core, CpuAddr::new(0x8000)));
        let _ = black_box(format_trace_line(&core));
        let state = black_box(core.save_state());
        let _ = black_box(core.load_state(&state));
        let _ = black_box(core.frame_buffer().rgb_crc32());
        let _ = black_box(pcm_crc32(core.audio_samples()));
        let _ = black_box(encode_riff_wav(core.audio_samples()).len());
        let _ = black_box(pcm_f32_crc32(core.pcm_samples_f32()));
        let _ = black_box(pcm_f32_xxhash64(core.pcm_samples_f32()));
        let _ = black_box(validate_pcm_f32_buffer(core.pcm_samples_f32()));
    }
    if let Ok(mut ds) = Q32PcmDownsampler::create(48_000) {
        let mixed = black_box(mix_channels_integer(15, 7, 10, 5, 32));
        let _ = black_box(ds.push_cpu_sample(mixed));
    }
    let _ = black_box(PULSE_DAC_LUT.len());
    let _ = black_box(TND_DAC_LUT.len());
    let _ = black_box(build_apu_5ch_rom().len());
    let _ = black_box(build_builtin_apu_showcase_rom().len());
    let _ = black_box(build_cpu_precision_rom().len());
    let _ = black_box(build_sprite0_split_rom().len());
    let _ = black_box(build_joypad_echo_rom().len());
    let _ = black_box(build_mmc3_irq_rom().len());
    let _ = black_box(build_battery_sram_rom().len());
    let _ = black_box(InputScript::parse("1:A"));
    let _ = black_box(run_core_selftests());
    probe_domain_memory_ppu_joypad();
    probe_audio_module();
    probe_cli_cui_modules();
}

fn probe_domain_memory_ppu_joypad() {
    let _ = black_box((
        MapperId::NROM,
        Mirroring::Horizontal,
        PpuAddr::new(0x2000),
        PpuTiming::DOTS_PER_SCANLINE,
        NesSystemPalette::lookup(0),
        JoypadPort::new(),
        PadButtons::NONE,
        TraceEventKind::Sprite0Hit,
        NesError::NonInteractiveTerminal,
    ));
    let _ = black_box(decode_opcode(0xA9));
    let _ = black_box(parse_hex_u16_strict("8000"));
    let mut writer = StateWriter::with_capacity(16);
    writer.write_u8(0x42);
    let buf = writer.finish_with_crc32();
    if let Ok(mut reader) = StateReader::open_verified(&buf) {
        let _ = black_box(reader.read_u8());
    }
    let _ = black_box((
        core::any::type_name::<apu::Apu>(),
        core::any::type_name::<audio::NesAudioDriver>(),
        core::any::type_name::<cartridge::Cartridge>(),
        core::any::type_name::<cli::CliCommand>(),
        core::any::type_name::<cpu::Cpu>(),
        core::any::type_name::<cui::CuiRenderer>(),
        core::any::type_name::<domain::NesError>(),
        core::any::type_name::<emulator::NesCore>(),
        core::any::type_name::<joypad::JoypadPair>(),
        core::any::type_name::<memory::FixedRam>(),
        core::any::type_name::<ppu::Ppu>(),
        core::any::type_name::<selftest::SelftestReport>(),
        core::any::type_name::<trace::DisasmLine>(),
    ));
    let _ = black_box((
        format_trace_event as fn(&TraceEvent) -> String,
        dispatch as fn(&[String]) -> NesResult<()>,
        run_cli as fn(&[String]) -> NesResult<()>,
        run_inspect as fn(&PathBuf, &mut dyn NesOutput) -> NesResult<()>,
        run_headless as fn(&RunOptions, &mut dyn NesOutput) -> NesResult<()>,
        run_trace as fn(&TraceOptions, &mut dyn NesOutput) -> NesResult<()>,
        run_selftest as fn(&mut dyn NesOutput) -> NesResult<()>,
        run_list_devices as fn(LinuxBackendArg, &mut dyn NesOutput) -> NesResult<()>,
        run_audio_verify as fn(&AudioVerifyOptions, &mut dyn NesOutput) -> NesResult<()>,
        run_play as fn(&PlayOptions) -> NesResult<()>,
        core::any::type_name::<ConsoleNesOutput>(),
    ));
}

fn probe_cli_cui_modules() {
    let _ = black_box(help_text().len());
    let _ = black_box(version_text().len());
    let _ = black_box(run_cui_renderer_selftest());
    let _ = black_box(format_play_hud("256x240", 0, 1, "Audio: Off", "READY").len());
    let ev = KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE);
    let _ = black_box(map_key_event(ev));
    let mut latch = ButtonHoldLatch::new(ButtonHoldLatch::DEFAULT_HOLD_FRAMES);
    latch.press(JoypadButton::A);
    let _ = black_box(latch.sample_and_decay());
    let renderer = CuiRenderer::new(DisplayScale::Full);
    let _ = black_box(renderer.scale());
    let args = alloc::vec![alloc::string::String::from("--version")];
    let parsed = parse_cli(&args);
    let _ = black_box(matches!(parsed, Ok(CliCommand::Version)));
    let mut out = BufferNesOutput::new();
    let _ = black_box(dispatch_with_output(&args, &mut out));
    let _ = black_box(out.stdout().len());
    let _ = black_box(out.stderr().len());
}

fn probe_audio_module() {
    let _ = black_box((
        DEFAULT_SAMPLE_RATE_HZ,
        MIN_SAMPLE_RATE_HZ,
        MAX_SAMPLE_RATE_HZ,
        DEFAULT_BUFFER_FRAMES,
        MIN_BUFFER_FRAMES,
        MAX_BUFFER_FRAMES,
        DEFAULT_VOLUME_PERCENT,
        MAX_VOLUME_PERCENT,
        VOLUME_STEP_PERCENT,
    ));
    let _ = black_box(LinuxBackendArg::parse("auto"));
    let _ = black_box(LinuxBackendArg::Auto.to_policy());
    let _ = black_box(format_active_backend(ActiveBackend::Null));

    let mut cfg = NesAudioConfig::new();
    cfg.mode = NesAudioMode::Disabled;
    let _ = black_box(cfg.validate());
    let _ = black_box(build_output_options(
        &cfg,
        DeviceSelector::SystemDefault,
        DeviceFallbackPolicy::FallbackToNull,
        None,
    ));
    let _ = black_box(enumerate_speakers(LinuxBackendArg::Auto));
    let _ = black_box(enumerate_speakers_with_bus(LinuxBackendArg::Auto, None));
    let _ = black_box(format_speaker_list(&[]));
    let _ = black_box(resolve_output_device(None, &[]));
    let _ = black_box(format_resolve_error_with_hint(
        &SpeakerResolveError::EmptySpec,
        &[],
    ));
    if let Ok(mut drv) = NesAudioDriver::open(&cfg, None) {
        let _ = black_box(drv.submit_pcm_frames(&[0.0, 0.0]));
        let _ = black_box(drv.toggle_mute());
        drv.set_volume_percent(50);
        let _ = black_box(drv.adjust_volume(5));
        let _ = black_box(drv.mode());
        let _ = black_box(drv.sample_rate());
        let _ = black_box(drv.buffer_frames());
        let _ = black_box(drv.is_muted());
        let _ = black_box(drv.volume_percent());
        let _ = black_box(drv.is_fallback_active());
        let _ = black_box(drv.dropped_frames());
        let _ = black_box(drv.active_backend());
        let _ = black_box(drv.active_device_name());
        let _ = black_box(drv.buffered_frames());
        let _ = black_box(drv.is_reconnecting());
        let _ = black_box(drv.reconnect_count());
        let _ = black_box(drv.try_reconnect_now());
        let _ = black_box(drv.status_badge());
        let _ = black_box(drv.captured_memory_samples().len());
        let _ = black_box(drv.take_captured_memory_samples().len());
        drv.close();
    }
}
