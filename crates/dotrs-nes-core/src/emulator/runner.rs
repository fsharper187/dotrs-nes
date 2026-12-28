use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};
use dotrs::System::Diagnostics::Stopwatch;
use dotrs::System::IO::Hashing::Crc32;
use dotrs::System::IO::{File, IoErrorKind, Path, PathBuf, Write};
use dotrs::System::{Console, Environment};

use crate::apu::{encode_riff_wav, pcm_crc32, pcm_f32_crc32, pcm_f32_xxhash64};
use crate::audio::{
    LinuxBackendArg, NesAudioConfig, NesAudioDriver, NesAudioMode, enumerate_speakers,
    format_speaker_list,
};
use crate::cartridge::{Cartridge, ParsedInesImage, build_builtin_apu_showcase_rom};
use crate::cli::{
    AudioVerifyOptions, CliCommand, PeekSpec, RunOptions, TraceOptions, help_text, parse_cli,
    version_text,
};
use crate::cui::{run_cui_renderer_selftest, run_play};
use crate::domain::{
    CpuAddr, CpuRunState, FrameOutcome, NesError, NesResult, RomQuota, StateFormatSpec, StopReason,
};
use crate::emulator::NesCore;
use crate::memory::{RomBank, format_hex_bytes, format_hex_u8, format_hex_u16, format_hex_u32};
use crate::selftest::run_core_selftests;
use crate::trace::{format_trace_event, format_trace_line};

/// CLI 実行時の標準出力／標準エラー出力先を抽象化するトレイトです。
pub trait NesOutput {
    fn write_stdout(&mut self, text: &str);
    fn write_stdout_line(&mut self, line: &str);
    fn write_stderr_line(&mut self, line: &str);
}

/// 本番コンソール出力実装です。
pub struct ConsoleNesOutput;

impl NesOutput for ConsoleNesOutput {
    fn write_stdout(&mut self, text: &str) {
        Console::write(text);
    }

    fn write_stdout_line(&mut self, line: &str) {
        Console::write_line(line);
    }

    fn write_stderr_line(&mut self, line: &str) {
        Console::write_error_line(line);
    }
}

/// テスト用のメモリバッファ出力実装です。
#[derive(Clone, Debug, Default)]
pub struct BufferNesOutput {
    stdout: String,
    stderr: String,
}

impl BufferNesOutput {
    pub const fn new() -> Self {
        Self {
            stdout: String::new(),
            stderr: String::new(),
        }
    }

    pub fn stdout(&self) -> &str {
        self.stdout.as_str()
    }

    pub fn stderr(&self) -> &str {
        self.stderr.as_str()
    }

    pub fn clear(&mut self) {
        self.stdout.clear();
        self.stderr.clear();
    }
}

impl NesOutput for BufferNesOutput {
    fn write_stdout(&mut self, text: &str) {
        self.stdout.push_str(text);
    }

    fn write_stdout_line(&mut self, line: &str) {
        self.stdout.push_str(line);
        self.stdout.push('\n');
    }

    fn write_stderr_line(&mut self, line: &str) {
        self.stderr.push_str(line);
        self.stderr.push('\n');
    }
}

pub(crate) fn load_rom_bytes(path: &PathBuf) -> NesResult<Vec<u8>> {
    let meta = File::metadata(path).map_err(NesError::from)?;
    if meta.len() > RomQuota::MAX_TOTAL_FILE_BYTES as u64 {
        return Err(NesError::QuotaExceeded);
    }
    File::read_all_bytes(path).map_err(NesError::from)
}

pub(crate) fn load_state_bytes(path: &PathBuf) -> NesResult<Vec<u8>> {
    let meta = File::metadata(path).map_err(NesError::from)?;
    if meta.len() > StateFormatSpec::MAX_TOTAL_BYTES as u64 {
        return Err(NesError::InvalidStateData);
    }
    File::read_all_bytes(path).map_err(NesError::from)
}

pub(crate) fn load_sram_if_exists(core: &mut NesCore, path: &PathBuf) -> NesResult<()> {
    if !File::exists(path) {
        return Ok(());
    }
    let meta = File::metadata(path).map_err(NesError::from)?;
    if meta.len() > RomQuota::DEFAULT_PRG_RAM_BYTES as u64 {
        return Err(NesError::QuotaExceeded);
    }
    let data = File::read_all_bytes(path).map_err(NesError::from)?;
    core.load_sram(&data);
    Ok(())
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// OS 乱数（`bcrypt.dll` 等）を使用せず、一時ファイル作成＋リネームでバイト列を原子的に保存します。
pub(crate) fn write_bytes_atomic_no_rng(path: &PathBuf, bytes: &[u8]) -> NesResult<()> {
    static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);
    const MAX_ATTEMPTS: u64 = 16;

    if path.as_str().is_empty() {
        return Err(NesError::IoError(String::from(
            "保存先のファイルパスが空です",
        )));
    }
    let parent = match path.as_path().parent() {
        Some(p) if !p.as_str().is_empty() => p,
        _ => Path::new("."),
    };
    let pid = Environment::process_id() as u64;
    let sw = Stopwatch::start_new();

    for attempt in 0..MAX_ATTEMPTS {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = Stopwatch::get_timestamp() ^ sw.elapsed_nanos();
        let seed = nanos
            ^ seq.rotate_left(17)
            ^ pid.rotate_left(33)
            ^ attempt.wrapping_mul(0x517C_C1B7_2722_0A95);
        let token = splitmix64(seed);
        let tmp_name = format!(".tmp_{token:016x}.nes_tmp");
        let tmp_path = parent.join(tmp_name.as_str());

        let mut file = match File::create_new(&tmp_path) {
            Ok(f) => f,
            Err(err) if err.kind() == IoErrorKind::AlreadyExists => continue,
            Err(err) => return Err(NesError::from(err)),
        };

        if let Err(err) = file.write_all(bytes) {
            drop(file);
            let _ = File::delete(&tmp_path);
            return Err(NesError::from(err));
        }
        if let Err(err) = file.sync_all() {
            drop(file);
            let _ = File::delete(&tmp_path);
            return Err(NesError::from(err));
        }
        drop(file);

        if let Err(err) = File::rename(&tmp_path, path) {
            let _ = File::delete(&tmp_path);
            return Err(NesError::from(err));
        }
        return Ok(());
    }

    Err(NesError::IoError(String::from(
        "原子的保存用の一時ファイル作成に失敗しました（名前衝突上限超過）",
    )))
}

pub(crate) fn save_sram_if_needed(
    core: &NesCore,
    explicit: Option<&PathBuf>,
    default_path: &PathBuf,
) {
    if let Some(p) = explicit {
        let _ = write_bytes_atomic_no_rng(p, core.sram_bytes());
    } else if core.has_battery() {
        let _ = write_bytes_atomic_no_rng(default_path, core.sram_bytes());
    }
}

fn emit_peeks(core: &NesCore, peeks: &[PeekSpec], out: &mut dyn NesOutput) {
    for spec in peeks {
        let mut buf = Vec::with_capacity(spec.len);
        for i in 0..spec.len {
            buf.push(core.peek_cpu(spec.addr.wrapping_add(i as u16)));
        }
        out.write_stdout_line(&format!(
            "peek[{}:{}]={}",
            format_hex_u16(spec.addr.raw()),
            spec.len,
            format_hex_bytes(&buf)
        ));
    }
}

/// カートリッジヘッダとベクタ情報を診断出力します。
pub fn run_inspect(rom_path: &PathBuf, out: &mut dyn NesOutput) -> NesResult<()> {
    let bytes = load_rom_bytes(rom_path)?;
    let parsed = ParsedInesImage::parse(&bytes)?;
    let header = parsed.header;
    let supported = header.mapper_id.is_supported();
    let prg_crc32 = RomBank::from_slice(parsed.prg_rom).crc32();
    let chr_crc32 = Crc32::hash_to_u32(parsed.chr_rom);

    out.write_stdout_line(&format!("format={}", header.format.as_str()));
    out.write_stdout_line(&format!("mapper={}", header.mapper_id.raw()));
    out.write_stdout_line(&format!("mapper_name={}", header.mapper_id.mapper_name()));
    out.write_stdout_line(&format!("mapper_supported={supported}"));
    out.write_stdout_line(&format!("mirroring={}", header.mirroring.as_str()));
    out.write_stdout_line(&format!("battery={}", header.has_battery));
    out.write_stdout_line(&format!("trainer={}", header.has_trainer));
    out.write_stdout_line(&format!("prg_rom_bytes={}", header.prg_rom_bytes));
    out.write_stdout_line(&format!("chr_rom_bytes={}", header.chr_rom_bytes));
    out.write_stdout_line(&format!("chr_ram_bytes={}", header.chr_ram_bytes));
    out.write_stdout_line(&format!("prg_crc32={}", format_hex_u32(prg_crc32)));
    out.write_stdout_line(&format!("chr_crc32={}", format_hex_u32(chr_crc32)));

    if supported {
        let mut cart = Cartridge::from_ines_bytes(&bytes)?;
        let nmi_lo = cart.cpu_read(CpuAddr::NMI_VECTOR).unwrap_or(0);
        let nmi_hi = cart
            .cpu_read(CpuAddr::NMI_VECTOR.wrapping_add(1))
            .unwrap_or(0);
        let rst_lo = cart.cpu_read(CpuAddr::RESET_VECTOR).unwrap_or(0);
        let rst_hi = cart
            .cpu_read(CpuAddr::RESET_VECTOR.wrapping_add(1))
            .unwrap_or(0);
        let irq_lo = cart.cpu_read(CpuAddr::IRQ_VECTOR).unwrap_or(0);
        let irq_hi = cart
            .cpu_read(CpuAddr::IRQ_VECTOR.wrapping_add(1))
            .unwrap_or(0);
        out.write_stdout_line(&format!(
            "vector_nmi={}",
            format_hex_u16(CpuAddr::from_le_bytes(nmi_lo, nmi_hi).raw())
        ));
        out.write_stdout_line(&format!(
            "vector_reset={}",
            format_hex_u16(CpuAddr::from_le_bytes(rst_lo, rst_hi).raw())
        ));
        out.write_stdout_line(&format!(
            "vector_irq={}",
            format_hex_u16(CpuAddr::from_le_bytes(irq_lo, irq_hi).raw())
        ));
    }
    Ok(())
}

/// ヘッドレス決定論実行（PPM/WAV/SRAM/State 出力対応）を実行します。
pub fn run_headless(opts: &RunOptions, out: &mut dyn NesOutput) -> NesResult<()> {
    let bytes = load_rom_bytes(&opts.rom_path)?;
    let mut core = NesCore::from_ines_bytes(&bytes)?;
    core.set_record_audio(true);

    if let Some(ref sp) = opts.sram_path {
        load_sram_if_exists(&mut core, sp)?;
    }
    if let Some(ref lp) = opts.load_state_path {
        let snap = load_state_bytes(lp)?;
        core.load_state(&snap)?;
        core.set_record_audio(true);
    }

    let mut completed = 0u32;
    for _ in 0..opts.frames {
        let frame_idx = core.ppu().frame_count();
        core.set_pad1(opts.input_p1.buttons_for_frame(frame_idx));
        core.set_pad2(opts.input_p2.buttons_for_frame(frame_idx));
        match core.step_frame() {
            FrameOutcome::FrameCompleted { .. } => {
                completed = completed.saturating_add(1);
            }
            FrameOutcome::CpuHalted { .. } => break,
            FrameOutcome::QuotaExceeded { .. } => return Err(NesError::QuotaExceeded),
        }
    }

    if let Some(ref save_p) = opts.save_state_path {
        let snap = core.save_state();
        write_bytes_atomic_no_rng(save_p, &snap)?;
    }
    if let Some(ref sp) = opts.sram_path {
        write_bytes_atomic_no_rng(sp, core.sram_bytes())?;
    }
    if let Some(ref ppm_p) = opts.out_ppm {
        let ppm = core.frame_buffer().encode_ppm_p6();
        write_bytes_atomic_no_rng(ppm_p, &ppm)?;
    }
    if let Some(ref wav_p) = opts.wav_path {
        let wav = encode_riff_wav(core.audio_samples());
        write_bytes_atomic_no_rng(wav_p, &wav)?;
    }

    out.write_stdout_line(&format!("mapper={}", core.mapper_id().raw()));
    out.write_stdout_line(&format!("mirroring={}", core.mirroring().as_str()));
    out.write_stdout_line(&format!("frames={completed}"));
    out.write_stdout_line(&format!("cpu_cycles={}", core.cpu().cycles().raw()));
    out.write_stdout_line(&format!("cpu_state={}", core.cpu().run_state().as_str()));
    out.write_stdout_line(&format!("ppu_scanline={}", core.ppu().scanline()));
    out.write_stdout_line(&format!("ppu_dot={}", core.ppu().dot()));
    out.write_stdout_line(&format!(
        "frame_rgb_crc32={}",
        format_hex_u32(core.frame_buffer().rgb_crc32())
    ));
    out.write_stdout_line(&format!("audio_samples={}", core.audio_samples().len()));
    out.write_stdout_line(&format!(
        "audio_pcm_crc32={}",
        format_hex_u32(pcm_crc32(core.audio_samples()))
    ));
    out.write_stdout_line(&format!("sram_crc32={}", format_hex_u32(core.sram_crc32())));
    emit_peeks(&core, &opts.peeks, out);

    if opts.ascii {
        out.write_stdout_line("ascii_screen:");
        out.write_stdout_line(&core.frame_buffer().render_plain_ascii());
    }
    Ok(())
}

/// 統合 CPU/PPU/APU/IRQ トレースを実行します。
pub fn run_trace(opts: &TraceOptions, out: &mut dyn NesOutput) -> NesResult<()> {
    let bytes = load_rom_bytes(&opts.rom_path)?;
    let mut core = NesCore::from_ines_bytes(&bytes)?;
    core.set_record_audio(false);
    core.set_event_log_enabled(opts.events_only);
    if let Some(pc) = opts.pc_override {
        core.set_pc(pc);
    }

    let mut steps = 0u64;
    let stop_reason = loop {
        if let CpuRunState::Halted { opcode, pc } = core.cpu().run_state() {
            break StopReason::Halted { opcode, pc };
        }
        if steps >= opts.max_steps {
            break StopReason::StepLimitReached;
        }
        if let Some(limit) = opts.max_cycles
            && core.cpu().cycles().raw() >= limit
        {
            break StopReason::CycleLimitReached;
        }
        if !opts.quiet && !opts.events_only {
            out.write_stdout_line(&format_trace_line(&core));
        }
        let _ = core.step_instruction();
        if opts.events_only {
            for ev in core.drain_events() {
                out.write_stdout_line(&format_trace_event(&ev));
            }
        }
        steps = steps.saturating_add(1);
    };

    let regs = core.cpu().registers();
    out.write_stdout_line(&format!("stop_reason={}", stop_reason.as_str()));
    match stop_reason {
        StopReason::Halted { opcode, .. } => {
            out.write_stdout_line(&format!("halted_opcode={}", format_hex_u8(opcode)));
        }
        StopReason::StepLimitReached | StopReason::CycleLimitReached => {
            out.write_stdout_line("halted_opcode=NONE");
        }
    }
    out.write_stdout_line(&format!("steps={steps}"));
    out.write_stdout_line(&format!("cycles={}", core.cpu().cycles().raw()));
    out.write_stdout_line(&format!("final_pc={}", format_hex_u16(regs.pc.raw())));
    out.write_stdout_line(&format!("final_a={}", format_hex_u8(regs.a)));
    out.write_stdout_line(&format!("final_x={}", format_hex_u8(regs.x)));
    out.write_stdout_line(&format!("final_y={}", format_hex_u8(regs.y)));
    out.write_stdout_line(&format!("final_p={}", format_hex_u8(regs.p.raw())));
    out.write_stdout_line(&format!("final_sp={}", format_hex_u8(regs.sp)));
    emit_peeks(&core, &opts.peeks, out);
    Ok(())
}

/// 内蔵総合セルフテスト（全 8 スイート）を実行します。
pub fn run_selftest(out: &mut dyn NesOutput) -> NesResult<()> {
    let mut report = run_core_selftests()?;
    report.passed_suites.push(run_cui_renderer_selftest()?);
    for name in &report.passed_suites {
        out.write_stdout_line(&format!("PASS: {name}"));
    }
    out.write_stdout_line(&format!(
        "selftest=PASS total={}",
        report.passed_suites.len()
    ));
    Ok(())
}

/// 利用可能なオーディオ出力スピーカー一覧を出力します。
pub fn run_list_devices(linux_backend: LinuxBackendArg, out: &mut dyn NesOutput) -> NesResult<()> {
    let devices = enumerate_speakers(linux_backend)?;
    out.write_stdout_line(&format_speaker_list(&devices));
    Ok(())
}

/// `MemoryVerify` モードで決定論 PCM 出力検証を実行し、固定 1 行サマリを出力します。
pub fn run_audio_verify(opts: &AudioVerifyOptions, out: &mut dyn NesOutput) -> NesResult<()> {
    let bytes = if let Some(ref rom_path) = opts.rom_path {
        load_rom_bytes(rom_path)?
    } else {
        build_builtin_apu_showcase_rom()
    };

    let mut core = NesCore::from_ines_bytes(&bytes)?;
    core.set_audio_sample_rate(opts.sample_rate)?;
    core.set_record_audio(false);
    core.set_record_pcm_f32(true);

    let mut cfg = NesAudioConfig::new();
    cfg.mode = NesAudioMode::MemoryVerify;
    cfg.sample_rate = opts.sample_rate;
    cfg.buffer_frames = opts.buffer_frames;
    cfg.volume_percent = opts.volume_percent;
    cfg.muted = opts.muted;

    let mut audio = NesAudioDriver::open(&cfg, None)?;
    let mut pcm_scratch: Vec<f32> = Vec::new();
    let mut completed = 0u32;

    for _ in 0..opts.frames {
        match core.step_frame() {
            FrameOutcome::FrameCompleted { .. } => {
                completed = completed.saturating_add(1);
                core.take_pcm_samples_f32(&mut pcm_scratch);
                let _ = audio.submit_pcm_frames(&pcm_scratch)?;
                pcm_scratch.clear();
            }
            FrameOutcome::CpuHalted { .. } => break,
            FrameOutcome::QuotaExceeded { .. } => {
                audio.close();
                return Err(NesError::QuotaExceeded);
            }
        }
    }

    let captured = audio.captured_memory_samples();
    let pcm_frames = captured.len() / 2;
    let nonzero = captured.iter().any(|&s| s != 0.0);
    let crc32 = pcm_f32_crc32(captured);
    let xxhash64 = pcm_f32_xxhash64(captured);
    audio.close();

    out.write_stdout_line(&format!(
        "audio_verify=PASS frames={completed} sample_rate={} pcm_frames={pcm_frames} nonzero={nonzero} crc32={crc32:08X} xxhash64={xxhash64:016X}",
        opts.sample_rate
    ));

    if !nonzero && opts.rom_path.is_none() && !opts.muted {
        return Err(NesError::SelftestFailed("audio_verify_silence"));
    }
    Ok(())
}

/// 出力先抽象を指定して CLI 引数を解析・実行します。
pub fn dispatch_with_output(raw_args: &[String], out: &mut dyn NesOutput) -> NesResult<()> {
    if raw_args.is_empty() {
        out.write_stderr_line(help_text());
        return Err(NesError::InvalidArgument(String::from(
            "サブコマンドまたは ROM パスが必要です",
        )));
    }
    match parse_cli(raw_args)? {
        CliCommand::Help => {
            out.write_stdout(help_text());
            Ok(())
        }
        CliCommand::Version => {
            out.write_stdout_line(version_text());
            Ok(())
        }
        CliCommand::ListDevices { linux_backend } => run_list_devices(linux_backend, out),
        CliCommand::AudioVerify { options } => run_audio_verify(&options, out),
        CliCommand::Play { options } => run_play(&options),
        CliCommand::Run { options } => run_headless(&options, out),
        CliCommand::Inspect { rom_path } => run_inspect(&rom_path, out),
        CliCommand::Trace { options } => run_trace(&options, out),
        CliCommand::Selftest => run_selftest(out),
    }
}

/// 本番コンソール出力で CLI 引数を解析・実行します。
pub fn dispatch(raw_args: &[String]) -> NesResult<()> {
    let mut out = ConsoleNesOutput;
    dispatch_with_output(raw_args, &mut out)
}
