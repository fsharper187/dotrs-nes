pub use input::{ButtonHoldLatch, KeyAction, map_key_event};
pub use render::{CuiRenderer, DisplayScale, run_cui_renderer_selftest};

pub mod input;
pub mod render;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use dotrs::System::Diagnostics::{ShutdownSignal, Stopwatch};
use dotrs::System::Threading::sleep;
use dotrs::System::{Console, TimeSpan};

use crate::apu::encode_riff_wav;
use crate::audio::{
    NesAudioDriver, NesAudioMode, VOLUME_STEP_PERCENT, enumerate_speakers,
    format_resolve_error_with_hint, resolve_output_device,
};
use crate::cartridge::build_builtin_apu_showcase_rom;
use crate::cli::{FrameSkipPolicy, PlayOptions};
use crate::domain::{FrameOutcome, NesError, NesResult};
use crate::emulator::NesCore;
use crate::emulator::runner::{
    load_rom_bytes, load_sram_if_exists, load_state_bytes, save_sram_if_needed,
};

struct FramePacer;

impl FramePacer {
    const NTSC_FRAME_MICROS: i64 = 16_639;
    const MAX_AUTO_SKIP: u8 = 4;
    const MAX_CATCHUP_LAG_MICROS: i64 = 100_000;
}

struct TerminalGuard;

impl TerminalGuard {
    fn enter() -> Self {
        let _ = Console::enable_virtual_terminal();
        Console::set_cursor_visible(false);
        Console::clear_screen();
        let _ = Console::flush();
        Self
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        Console::reset_color();
        Console::set_cursor_visible(true);
        Console::write_line("");
        let _ = Console::flush();
    }
}

/// 対話 CUI の下部ステータス HUD 行を整形します。
pub fn format_play_hud(
    scale_label: &str,
    mapper_id: u16,
    rendered_frames: u64,
    audio_badge: &str,
    status_msg: &str,
) -> String {
    format!(
        " dotrs-nes [{scale_label}] M{mapper_id} F={rendered_frames} {audio_badge} {status_msg} | M:Mute -/+:Vol F:Scale [/]:State P:Pause R:Reset Q:Quit"
    )
}

/// 対話 256×240 CUI プレイを実行します。
pub fn run_play(opts: &PlayOptions) -> NesResult<()> {
    // 非 TTY 実行時でも明示 --device 不一致であれば利用可能スピーカーヒント付きで返す
    if opts.audio.mode == NesAudioMode::Hardware && opts.audio.device_spec.is_some() {
        let devices = enumerate_speakers(opts.audio.linux_backend)?;
        if let Err(err) = resolve_output_device(opts.audio.device_spec.as_deref(), &devices) {
            return Err(NesError::AudioDeviceNotFound(
                format_resolve_error_with_hint(&err, &devices),
            ));
        }
    }

    if !Console::is_terminal() {
        return Err(NesError::NonInteractiveTerminal);
    }

    let bytes = if opts.demo {
        build_builtin_apu_showcase_rom()
    } else if let Some(ref rom_path) = opts.rom_path {
        load_rom_bytes(rom_path)?
    } else {
        return Err(NesError::InvalidArgument(String::from(
            "--rom <FILE.nes> または --demo を指定してください",
        )));
    };

    let record_pcm = opts.audio.mode != NesAudioMode::Disabled;
    let record_wav = opts.wav_path.is_some();
    let mut core = NesCore::from_ines_bytes(&bytes)?;
    core.set_audio_sample_rate(opts.audio.sample_rate)?;
    core.set_record_audio(record_wav);
    core.set_record_pcm_f32(record_pcm);

    let default_sram_path = opts.rom_path.as_ref().map(|p| p.with_extension("sav"));
    if let Some(ref p) = opts.sram_path {
        load_sram_if_exists(&mut core, p)?;
    } else if !opts.demo
        && core.has_battery()
        && let Some(ref dp) = default_sram_path
    {
        load_sram_if_exists(&mut core, dp)?;
    }

    // RawMode 前にスピーカーを開くことで失敗時も端末状態を汚さず終了できる
    let mut audio = NesAudioDriver::open(&opts.audio, None)?;

    let _ = ShutdownSignal::install();
    let _raw_guard = Console::enable_raw_mode().map_err(NesError::from)?;
    let _term_guard = TerminalGuard::enter();

    let mut renderer = CuiRenderer::new(opts.scale);
    let mut latch = ButtonHoldLatch::new(opts.hold_frames);
    let mut quick_slot: Option<Vec<u8>> = None;
    let mut pcm_scratch: Vec<f32> = Vec::new();
    let mut paused = false;
    let mut status_msg = if opts.demo {
        String::from("DEMO")
    } else {
        String::from("READY")
    };
    let mut rendered_frames = 0u64;
    let mut skipped_streak = 0u8;
    let sw = Stopwatch::start_new();
    let mut next_deadline_us = sw.elapsed_micros();

    while !ShutdownSignal::is_requested() {
        let mut quit = false;
        while let Ok(Some(ev)) = Console::try_read_key() {
            match map_key_event(ev) {
                Some(KeyAction::PadPress(btn)) => latch.press(btn),
                Some(KeyAction::QuickSave) => {
                    let snap = core.save_state();
                    if let Some(ref sp) = opts.state_path {
                        if crate::emulator::runner::write_bytes_atomic_no_rng(sp, &snap).is_ok() {
                            status_msg = String::from("STATE SAVED (FILE)");
                        } else {
                            status_msg = String::from("STATE SAVE ERR");
                        }
                    } else {
                        status_msg = String::from("STATE SAVED");
                    }
                    quick_slot = Some(snap);
                }
                Some(KeyAction::QuickLoad) => {
                    let loaded = if let Some(ref snap) = quick_slot {
                        core.load_state(snap).is_ok()
                    } else if let Some(ref sp) = opts.state_path
                        && let Ok(snap) = load_state_bytes(sp)
                    {
                        core.load_state(&snap).is_ok()
                    } else {
                        false
                    };
                    if loaded {
                        core.set_record_audio(record_wav);
                        core.set_record_pcm_f32(record_pcm);
                        renderer.request_full_redraw();
                        status_msg = String::from("STATE LOADED");
                    } else {
                        status_msg = String::from("STATE LOAD ERR");
                    }
                }
                Some(KeyAction::CycleScale) => {
                    let next = renderer.cycle_scale();
                    status_msg = format!("SCALE {}", next.label());
                }
                Some(KeyAction::TogglePause) => {
                    paused = !paused;
                    status_msg = if paused {
                        String::from("PAUSED")
                    } else {
                        String::from("RUN")
                    };
                }
                Some(KeyAction::SoftReset) => {
                    core.soft_reset();
                    latch.clear();
                    status_msg = String::from("RESET");
                }
                Some(KeyAction::ToggleMute) => {
                    let muted = audio.toggle_mute();
                    status_msg = if muted {
                        String::from("MUTE ON")
                    } else {
                        String::from("MUTE OFF")
                    };
                }
                Some(KeyAction::VolumeDown) => {
                    let vol = audio.adjust_volume(-(VOLUME_STEP_PERCENT as i8));
                    status_msg = format!("VOL {vol}%");
                }
                Some(KeyAction::VolumeUp) => {
                    let vol = audio.adjust_volume(VOLUME_STEP_PERCENT as i8);
                    status_msg = format!("VOL {vol}%");
                }
                Some(KeyAction::Quit) => {
                    quit = true;
                    break;
                }
                None => {}
            }
        }
        if quit {
            break;
        }

        if !paused {
            core.set_pad1(latch.sample_and_decay());
            match core.step_frame() {
                FrameOutcome::FrameCompleted { .. } => {
                    rendered_frames = rendered_frames.saturating_add(1);
                    if record_pcm {
                        core.take_pcm_samples_f32(&mut pcm_scratch);
                        let _ = audio.submit_pcm_frames(&pcm_scratch);
                        pcm_scratch.clear();
                    }
                }
                FrameOutcome::CpuHalted { .. } => {
                    status_msg = String::from("CPU HALTED");
                    paused = true;
                }
                FrameOutcome::QuotaExceeded { .. } => {
                    status_msg = String::from("FRAME QUOTA");
                    paused = true;
                }
            }
        }

        let now_us = sw.elapsed_micros();
        let should_draw = match opts.frameskip {
            FrameSkipPolicy::Auto => {
                if now_us > next_deadline_us && skipped_streak < FramePacer::MAX_AUTO_SKIP {
                    skipped_streak = skipped_streak.saturating_add(1);
                    false
                } else {
                    skipped_streak = 0;
                    true
                }
            }
            FrameSkipPolicy::Fixed(n) => {
                if skipped_streak < n {
                    skipped_streak = skipped_streak.saturating_add(1);
                    false
                } else {
                    skipped_streak = 0;
                    true
                }
            }
        };

        if should_draw {
            let hud = format_play_hud(
                renderer.scale().label(),
                core.mapper_id().raw(),
                rendered_frames,
                &audio.status_badge(),
                &status_msg,
            );
            let output = renderer.render_frame_with_hud(core.frame_buffer(), &hud);
            Console::write(output);
            let _ = Console::flush();
        }

        if let Some(limit) = opts.max_frames
            && rendered_frames >= limit as u64
        {
            break;
        }

        next_deadline_us = next_deadline_us.saturating_add(FramePacer::NTSC_FRAME_MICROS);
        let after_us = sw.elapsed_micros();
        let remaining_us = next_deadline_us.saturating_sub(after_us);
        if remaining_us > 0 {
            sleep(TimeSpan::from_micros(remaining_us));
        } else if after_us.saturating_sub(next_deadline_us) > FramePacer::MAX_CATCHUP_LAG_MICROS {
            next_deadline_us = after_us;
        }
    }

    audio.close();
    if let Some(ref dp) = default_sram_path {
        save_sram_if_needed(&core, opts.sram_path.as_ref(), dp);
    } else if let Some(ref sp) = opts.sram_path {
        let _ = crate::emulator::runner::write_bytes_atomic_no_rng(sp, core.sram_bytes());
    }
    if let Some(ref wav_p) = opts.wav_path {
        let wav = encode_riff_wav(core.audio_samples());
        let _ = crate::emulator::runner::write_bytes_atomic_no_rng(wav_p, &wav);
    }
    Ok(())
}
