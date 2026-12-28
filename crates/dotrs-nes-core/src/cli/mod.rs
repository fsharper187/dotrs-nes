pub use help::{help_text, version_text};

pub mod help;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use dotrs::System::IO::PathBuf;

use crate::audio::{
    DEFAULT_BUFFER_FRAMES, DEFAULT_SAMPLE_RATE_HZ, DEFAULT_VOLUME_PERCENT, LinuxBackendArg,
    MAX_BUFFER_FRAMES, MAX_SAMPLE_RATE_HZ, MAX_VOLUME_PERCENT, MIN_BUFFER_FRAMES,
    MIN_SAMPLE_RATE_HZ, NesAudioConfig, NesAudioMode,
};
use crate::cui::input::ButtonHoldLatch;
use crate::cui::render::DisplayScale;
use crate::domain::{CpuAddr, CycleQuota, NesError, NesResult, TraceQuota};
use crate::joypad::InputScript;
use crate::memory::parse_hex_u16_strict;

/// オートフレームスキップ方針です。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameSkipPolicy {
    Auto,
    Fixed(u8),
}

impl FrameSkipPolicy {
    pub const MAX_FIXED: u8 = 10;
}

/// `--peek <HEX4[:LEN]>` 指定値です。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PeekSpec {
    pub addr: CpuAddr,
    pub len: usize,
}

/// `play` サブコマンドの解析済みオプションです。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayOptions {
    pub rom_path: Option<PathBuf>,
    pub demo: bool,
    pub scale: DisplayScale,
    pub frameskip: FrameSkipPolicy,
    pub hold_frames: u8,
    pub sram_path: Option<PathBuf>,
    pub state_path: Option<PathBuf>,
    pub wav_path: Option<PathBuf>,
    pub max_frames: Option<u32>,
    pub audio: NesAudioConfig,
}

/// `run` サブコマンドの解析済みオプションです。
#[derive(Clone, Debug)]
pub struct RunOptions {
    pub rom_path: PathBuf,
    pub frames: u32,
    pub input_p1: InputScript,
    pub input_p2: InputScript,
    pub out_ppm: Option<PathBuf>,
    pub wav_path: Option<PathBuf>,
    pub sram_path: Option<PathBuf>,
    pub load_state_path: Option<PathBuf>,
    pub save_state_path: Option<PathBuf>,
    pub ascii: bool,
    pub peeks: Vec<PeekSpec>,
}

/// `trace` サブコマンドの解析済みオプションです。
#[derive(Clone, Debug)]
pub struct TraceOptions {
    pub rom_path: PathBuf,
    pub pc_override: Option<CpuAddr>,
    pub max_steps: u64,
    pub max_cycles: Option<u64>,
    pub quiet: bool,
    pub events_only: bool,
    pub peeks: Vec<PeekSpec>,
}

/// `--audio-verify` / `audio-verify` の解析済みオプションです。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioVerifyOptions {
    pub frames: u32,
    pub rom_path: Option<PathBuf>,
    pub sample_rate: u32,
    pub buffer_frames: usize,
    pub volume_percent: u8,
    pub muted: bool,
}

/// 解析済み CLI サブコマンドです。
pub enum CliCommand {
    Help,
    Version,
    ListDevices { linux_backend: LinuxBackendArg },
    AudioVerify { options: AudioVerifyOptions },
    Play { options: PlayOptions },
    Run { options: RunOptions },
    Inspect { rom_path: PathBuf },
    Trace { options: TraceOptions },
    Selftest,
}

fn invalid_arg(msg: String) -> NesError {
    NesError::InvalidArgument(msg)
}

fn next_arg(args: &[String], idx: &mut usize, flag: &str) -> NesResult<String> {
    let val = args
        .get(*idx)
        .cloned()
        .ok_or_else(|| invalid_arg(format!("オプション {flag} の値が省略されています")))?;
    *idx = idx.saturating_add(1);
    Ok(val)
}

fn parse_u32_range(raw: &str, min: u32, max: u32, label: &str) -> NesResult<u32> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid_arg(format!(
            "{label} は {min}..={max} の整数で指定してください: {raw}"
        )));
    }
    let val = raw.parse::<u32>().map_err(|_| {
        invalid_arg(format!(
            "{label} は {min}..={max} の範囲で指定してください: {raw}"
        ))
    })?;
    if val < min || val > max {
        return Err(invalid_arg(format!(
            "{label} は {min}..={max} の範囲で指定してください: {val}"
        )));
    }
    Ok(val)
}

fn parse_u64_range(raw: &str, min: u64, max: u64, label: &str) -> NesResult<u64> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid_arg(format!(
            "{label} は {min}..={max} の整数で指定してください: {raw}"
        )));
    }
    let val = raw.parse::<u64>().map_err(|_| {
        invalid_arg(format!(
            "{label} は {min}..={max} の範囲で指定してください: {raw}"
        ))
    })?;
    if val < min || val > max {
        return Err(invalid_arg(format!(
            "{label} は {min}..={max} の範囲で指定してください: {val}"
        )));
    }
    Ok(val)
}

fn parse_scale(raw: &str) -> NesResult<DisplayScale> {
    if raw.eq_ignore_ascii_case("full") {
        Ok(DisplayScale::Full)
    } else if raw.eq_ignore_ascii_case("half") {
        Ok(DisplayScale::Half)
    } else if raw.eq_ignore_ascii_case("quarter") {
        Ok(DisplayScale::Quarter)
    } else {
        Err(invalid_arg(format!(
            "--scale は full|half|quarter で指定してください: {raw}"
        )))
    }
}

fn parse_frameskip(raw: &str) -> NesResult<FrameSkipPolicy> {
    if raw.eq_ignore_ascii_case("auto") {
        Ok(FrameSkipPolicy::Auto)
    } else {
        let v = parse_u32_range(raw, 0, FrameSkipPolicy::MAX_FIXED as u32, "--frameskip")?;
        Ok(FrameSkipPolicy::Fixed(v as u8))
    }
}

fn parse_linux_backend(raw: &str) -> NesResult<LinuxBackendArg> {
    LinuxBackendArg::parse(raw).ok_or_else(|| {
        invalid_arg(format!(
            "--linux-backend は auto|pulse|alsa で指定してください: {raw}"
        ))
    })
}

fn parse_peek_spec(raw: &str) -> NesResult<PeekSpec> {
    let (addr_raw, len) = match raw.split_once(':') {
        Some((a, l)) => {
            let parsed_len = parse_u32_range(
                l,
                TraceQuota::MIN_PEEK_LEN as u32,
                TraceQuota::MAX_PEEK_LEN as u32,
                "--peek 長さ",
            )? as usize;
            (a, parsed_len)
        }
        None => (raw, 1usize),
    };
    let addr = parse_hex_u16_strict(addr_raw)
        .ok_or_else(|| invalid_arg(format!("--peek アドレスが不正です: {raw}")))?;
    Ok(PeekSpec {
        addr: CpuAddr::new(addr),
        len,
    })
}

fn is_play_flag(flag: &str) -> bool {
    matches!(
        flag,
        "--rom"
            | "--demo"
            | "--scale"
            | "--ascii"
            | "--frameskip"
            | "--hold-frames"
            | "--sram"
            | "--state"
            | "--wav"
            | "--max-frames"
            | "--device"
            | "-d"
            | "--volume"
            | "--mute"
            | "--no-audio"
            | "--sample-rate"
            | "--buffer-frames"
            | "--linux-backend"
            | "--exclusive"
            | "--strict-audio"
    )
}

fn parse_list_devices(rest: &[String]) -> NesResult<CliCommand> {
    let mut linux_backend = LinuxBackendArg::Auto;
    let mut idx = 0usize;
    while let Some(flag) = rest.get(idx) {
        idx = idx.saturating_add(1);
        match flag.as_str() {
            "--linux-backend" => {
                linux_backend = parse_linux_backend(&next_arg(rest, &mut idx, "--linux-backend")?)?;
            }
            other => {
                return Err(invalid_arg(format!(
                    "--list-devices に未対応のオプションです: {other}"
                )));
            }
        }
    }
    Ok(CliCommand::ListDevices { linux_backend })
}

fn parse_audio_verify(rest: &[String]) -> NesResult<CliCommand> {
    let mut idx = 0usize;
    let frames_raw = next_arg(rest, &mut idx, "--audio-verify")?;
    let frames = parse_u32_range(
        &frames_raw,
        CycleQuota::MIN_RUN_FRAMES,
        CycleQuota::MAX_RUN_FRAMES,
        "--audio-verify",
    )?;
    let mut rom_path = None;
    let mut sample_rate = DEFAULT_SAMPLE_RATE_HZ;
    let mut buffer_frames = DEFAULT_BUFFER_FRAMES;
    let mut volume_percent = DEFAULT_VOLUME_PERCENT;
    let mut muted = false;

    while let Some(flag) = rest.get(idx) {
        idx = idx.saturating_add(1);
        match flag.as_str() {
            "--rom" => {
                rom_path = Some(PathBuf::from(next_arg(rest, &mut idx, "--rom")?));
            }
            "--sample-rate" => {
                sample_rate = parse_u32_range(
                    &next_arg(rest, &mut idx, "--sample-rate")?,
                    MIN_SAMPLE_RATE_HZ,
                    MAX_SAMPLE_RATE_HZ,
                    "--sample-rate",
                )?;
            }
            "--buffer-frames" => {
                buffer_frames = parse_u32_range(
                    &next_arg(rest, &mut idx, "--buffer-frames")?,
                    MIN_BUFFER_FRAMES as u32,
                    MAX_BUFFER_FRAMES as u32,
                    "--buffer-frames",
                )? as usize;
            }
            "--volume" => {
                volume_percent = parse_u32_range(
                    &next_arg(rest, &mut idx, "--volume")?,
                    0,
                    MAX_VOLUME_PERCENT as u32,
                    "--volume",
                )? as u8;
            }
            "--mute" => muted = true,
            other => {
                return Err(invalid_arg(format!(
                    "--audio-verify に未対応のオプションです: {other}"
                )));
            }
        }
    }

    Ok(CliCommand::AudioVerify {
        options: AudioVerifyOptions {
            frames,
            rom_path,
            sample_rate,
            buffer_frames,
            volume_percent,
            muted,
        },
    })
}

fn parse_play(initial_rom: Option<PathBuf>, rest: &[String]) -> NesResult<CliCommand> {
    let mut rom_path = initial_rom;
    let mut demo = false;
    let mut scale = DisplayScale::Full;
    let mut frameskip = FrameSkipPolicy::Auto;
    let mut hold_frames = ButtonHoldLatch::DEFAULT_HOLD_FRAMES;
    let mut sram_path = None;
    let mut state_path = None;
    let mut wav_path = None;
    let mut max_frames = None;
    let mut audio = NesAudioConfig::new();
    let mut idx = 0usize;

    while let Some(flag) = rest.get(idx) {
        idx = idx.saturating_add(1);
        match flag.as_str() {
            "--rom" => rom_path = Some(PathBuf::from(next_arg(rest, &mut idx, "--rom")?)),
            "--demo" => demo = true,
            "--scale" => scale = parse_scale(&next_arg(rest, &mut idx, "--scale")?)?,
            "--ascii" => scale = DisplayScale::PlainAscii,
            "--frameskip" => {
                frameskip = parse_frameskip(&next_arg(rest, &mut idx, "--frameskip")?)?;
            }
            "--hold-frames" => {
                hold_frames = parse_u32_range(
                    &next_arg(rest, &mut idx, "--hold-frames")?,
                    ButtonHoldLatch::MIN_HOLD_FRAMES as u32,
                    ButtonHoldLatch::MAX_HOLD_FRAMES as u32,
                    "--hold-frames",
                )? as u8;
            }
            "--sram" => sram_path = Some(PathBuf::from(next_arg(rest, &mut idx, "--sram")?)),
            "--state" => state_path = Some(PathBuf::from(next_arg(rest, &mut idx, "--state")?)),
            "--wav" => wav_path = Some(PathBuf::from(next_arg(rest, &mut idx, "--wav")?)),
            "--max-frames" => {
                max_frames = Some(parse_u32_range(
                    &next_arg(rest, &mut idx, "--max-frames")?,
                    CycleQuota::MIN_PLAY_MAX_FRAMES,
                    CycleQuota::MAX_PLAY_MAX_FRAMES,
                    "--max-frames",
                )?);
            }
            "--device" | "-d" => {
                let spec = next_arg(rest, &mut idx, flag.as_str())?;
                audio.device_spec = Some(spec);
            }
            "--volume" => {
                audio.volume_percent = parse_u32_range(
                    &next_arg(rest, &mut idx, "--volume")?,
                    0,
                    MAX_VOLUME_PERCENT as u32,
                    "--volume",
                )? as u8;
            }
            "--mute" => audio.muted = true,
            "--no-audio" => audio.mode = NesAudioMode::Disabled,
            "--sample-rate" => {
                audio.sample_rate = parse_u32_range(
                    &next_arg(rest, &mut idx, "--sample-rate")?,
                    MIN_SAMPLE_RATE_HZ,
                    MAX_SAMPLE_RATE_HZ,
                    "--sample-rate",
                )?;
            }
            "--buffer-frames" => {
                audio.buffer_frames = parse_u32_range(
                    &next_arg(rest, &mut idx, "--buffer-frames")?,
                    MIN_BUFFER_FRAMES as u32,
                    MAX_BUFFER_FRAMES as u32,
                    "--buffer-frames",
                )? as usize;
            }
            "--linux-backend" => {
                audio.linux_backend =
                    parse_linux_backend(&next_arg(rest, &mut idx, "--linux-backend")?)?;
            }
            "--exclusive" => audio.exclusive = true,
            "--strict-audio" => audio.strict_audio = true,
            other => {
                return Err(invalid_arg(format!(
                    "play に未対応のオプションです: {other}"
                )));
            }
        }
    }

    if demo && rom_path.is_some() {
        return Err(invalid_arg(String::from(
            "--rom と --demo は同時に指定できません",
        )));
    }
    if !demo && rom_path.is_none() {
        return Err(invalid_arg(String::from(
            "--rom <FILE.nes> または --demo を指定してください",
        )));
    }
    audio.validate()?;

    Ok(CliCommand::Play {
        options: PlayOptions {
            rom_path,
            demo,
            scale,
            frameskip,
            hold_frames,
            sram_path,
            state_path,
            wav_path,
            max_frames,
            audio,
        },
    })
}

fn parse_run(rest: &[String]) -> NesResult<CliCommand> {
    let mut rom_path = None;
    let mut frames = CycleQuota::DEFAULT_RUN_FRAMES;
    let mut input_p1 = InputScript::empty();
    let mut input_p2 = InputScript::empty();
    let mut out_ppm = None;
    let mut wav_path = None;
    let mut sram_path = None;
    let mut load_state_path = None;
    let mut save_state_path = None;
    let mut ascii = false;
    let mut peeks = Vec::new();
    let mut idx = 0usize;

    while let Some(flag) = rest.get(idx) {
        idx = idx.saturating_add(1);
        match flag.as_str() {
            "--rom" => rom_path = Some(PathBuf::from(next_arg(rest, &mut idx, "--rom")?)),
            "--frames" => {
                frames = parse_u32_range(
                    &next_arg(rest, &mut idx, "--frames")?,
                    CycleQuota::MIN_RUN_FRAMES,
                    CycleQuota::MAX_RUN_FRAMES,
                    "--frames",
                )?;
            }
            "--input" => input_p1 = InputScript::parse(&next_arg(rest, &mut idx, "--input")?)?,
            "--input-p2" => {
                input_p2 = InputScript::parse(&next_arg(rest, &mut idx, "--input-p2")?)?;
            }
            "--out" => out_ppm = Some(PathBuf::from(next_arg(rest, &mut idx, "--out")?)),
            "--wav" => wav_path = Some(PathBuf::from(next_arg(rest, &mut idx, "--wav")?)),
            "--sram" => sram_path = Some(PathBuf::from(next_arg(rest, &mut idx, "--sram")?)),
            "--load-state" => {
                load_state_path = Some(PathBuf::from(next_arg(rest, &mut idx, "--load-state")?));
            }
            "--save-state" => {
                save_state_path = Some(PathBuf::from(next_arg(rest, &mut idx, "--save-state")?));
            }
            "--ascii" => ascii = true,
            "--peek" => peeks.push(parse_peek_spec(&next_arg(rest, &mut idx, "--peek")?)?),
            other => {
                return Err(invalid_arg(format!(
                    "run に未対応のオプションです: {other}"
                )));
            }
        }
    }

    let rom_path = rom_path.ok_or_else(|| invalid_arg(String::from("--rom が必要です")))?;
    Ok(CliCommand::Run {
        options: RunOptions {
            rom_path,
            frames,
            input_p1,
            input_p2,
            out_ppm,
            wav_path,
            sram_path,
            load_state_path,
            save_state_path,
            ascii,
            peeks,
        },
    })
}

fn parse_inspect(rest: &[String]) -> NesResult<CliCommand> {
    let mut rom_path = None;
    let mut idx = 0usize;
    while let Some(flag) = rest.get(idx) {
        idx = idx.saturating_add(1);
        match flag.as_str() {
            "--rom" => rom_path = Some(PathBuf::from(next_arg(rest, &mut idx, "--rom")?)),
            other => {
                return Err(invalid_arg(format!(
                    "inspect に未対応のオプションです: {other}"
                )));
            }
        }
    }
    let rom_path = rom_path.ok_or_else(|| invalid_arg(String::from("--rom が必要です")))?;
    Ok(CliCommand::Inspect { rom_path })
}

fn parse_trace(rest: &[String]) -> NesResult<CliCommand> {
    let mut rom_path = None;
    let mut pc_override = None;
    let mut max_steps = TraceQuota::DEFAULT_MAX_STEPS;
    let mut max_cycles = None;
    let mut quiet = false;
    let mut events_only = false;
    let mut peeks = Vec::new();
    let mut idx = 0usize;

    while let Some(flag) = rest.get(idx) {
        idx = idx.saturating_add(1);
        match flag.as_str() {
            "--rom" => rom_path = Some(PathBuf::from(next_arg(rest, &mut idx, "--rom")?)),
            "--pc" => {
                let raw = next_arg(rest, &mut idx, "--pc")?;
                let addr = parse_hex_u16_strict(&raw)
                    .ok_or_else(|| invalid_arg(format!("--pc アドレスが不正です: {raw}")))?;
                pc_override = Some(CpuAddr::new(addr));
            }
            "--max-steps" => {
                max_steps = parse_u64_range(
                    &next_arg(rest, &mut idx, "--max-steps")?,
                    TraceQuota::MIN_STEPS_LIMIT,
                    TraceQuota::MAX_STEPS_LIMIT,
                    "--max-steps",
                )?;
            }
            "--max-cycles" => {
                max_cycles = Some(parse_u64_range(
                    &next_arg(rest, &mut idx, "--max-cycles")?,
                    0,
                    u64::MAX,
                    "--max-cycles",
                )?);
            }
            "--quiet" => quiet = true,
            "--events-only" => events_only = true,
            "--peek" => peeks.push(parse_peek_spec(&next_arg(rest, &mut idx, "--peek")?)?),
            other => {
                return Err(invalid_arg(format!(
                    "trace に未対応のオプションです: {other}"
                )));
            }
        }
    }

    let rom_path = rom_path.ok_or_else(|| invalid_arg(String::from("--rom が必要です")))?;
    Ok(CliCommand::Trace {
        options: TraceOptions {
            rom_path,
            pc_override,
            max_steps,
            max_cycles,
            quiet,
            events_only,
            peeks,
        },
    })
}

/// コマンドライン引数を解析します（第 1 引数がファイルパスまたは `--demo` 系フラグの場合は `play` として解釈）。
pub fn parse_cli(args: &[String]) -> NesResult<CliCommand> {
    let first = args
        .first()
        .ok_or_else(|| invalid_arg(String::from("サブコマンドまたは ROM パスが必要です")))?;
    let rest = args.get(1..).unwrap_or(&[]);
    match first.as_str() {
        "--help" | "-h" | "help" => Ok(CliCommand::Help),
        "--version" | "-V" | "version" => Ok(CliCommand::Version),
        "--list-devices" | "--list-speakers" | "list-devices" | "list-speakers" => {
            parse_list_devices(rest)
        }
        "--audio-verify" | "audio-verify" => parse_audio_verify(rest),
        "play" => parse_play(None, rest),
        "run" => parse_run(rest),
        "inspect" => parse_inspect(rest),
        "trace" => parse_trace(rest),
        "selftest" => {
            if rest.is_empty() {
                Ok(CliCommand::Selftest)
            } else {
                Err(invalid_arg(String::from(
                    "selftest は追加オプションを受け付けません",
                )))
            }
        }
        other if is_play_flag(other) => parse_play(None, args),
        other if other.starts_with('-') => {
            Err(invalid_arg(format!("不明なオプションです: {other}")))
        }
        other => parse_play(Some(PathBuf::from(other)), rest),
    }
}
