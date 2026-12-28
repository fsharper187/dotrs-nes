use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use dotrs::System::{KeyCode, KeyEvent, KeyModifiers};
use dotrs_nes_core::{
    BufferNesOutput, CliCommand, DisplayScale, FrameSkipPolicy, LinuxBackendArg, NesAudioMode,
    NesError, dispatch_with_output, format_play_hud, help_text, map_key_event, parse_cli,
    run_cui_renderer_selftest, version_text,
};

fn args_from(items: &[&str]) -> Vec<String> {
    items.iter().map(|&s| String::from(s)).collect()
}

fn check_err_invalid(items: &[&str], label: &str) -> Result<(), String> {
    let args = args_from(items);
    match parse_cli(&args) {
        Err(NesError::InvalidArgument(_)) => Ok(()),
        Ok(_) => Err(format!("{label}: 成功してしまいました")),
        Err(other) => Err(format!("{label}: 想定外エラー {other:?}")),
    }
}

pub fn test_cli_parse_all_options_and_reject_invalid() -> Result<(), String> {
    // 1. 基本サブコマンド群
    if !matches!(parse_cli(&args_from(&["--help"])), Ok(CliCommand::Help))
        || !matches!(parse_cli(&args_from(&["-h"])), Ok(CliCommand::Help))
        || !matches!(parse_cli(&args_from(&["help"])), Ok(CliCommand::Help))
    {
        return Err(String::from("Help 解析不一致"));
    }
    if !matches!(
        parse_cli(&args_from(&["--version"])),
        Ok(CliCommand::Version)
    ) || !matches!(parse_cli(&args_from(&["-V"])), Ok(CliCommand::Version))
        || !matches!(parse_cli(&args_from(&["version"])), Ok(CliCommand::Version))
    {
        return Err(String::from("Version 解析不一致"));
    }
    if !matches!(
        parse_cli(&args_from(&["selftest"])),
        Ok(CliCommand::Selftest)
    ) {
        return Err(String::from("Selftest 解析不一致"));
    }

    // 2. list-devices / list-speakers
    match parse_cli(&args_from(&["--list-devices", "--linux-backend", "alsa"])) {
        Ok(CliCommand::ListDevices { linux_backend }) if linux_backend == LinuxBackendArg::Alsa => {
        }
        _ => return Err(String::from("--list-devices 解析不一致")),
    }
    if !matches!(
        parse_cli(&args_from(&["--list-speakers"])),
        Ok(CliCommand::ListDevices { .. })
    ) {
        return Err(String::from("--list-speakers 解析不一致"));
    }

    // 3. audio-verify
    match parse_cli(&args_from(&[
        "--audio-verify",
        "120",
        "--sample-rate",
        "44100",
        "--buffer-frames",
        "2048",
        "--volume",
        "65",
        "--mute",
    ])) {
        Ok(CliCommand::AudioVerify { options }) => {
            if options.frames != 120
                || options.sample_rate != 44_100
                || options.buffer_frames != 2_048
                || options.volume_percent != 65
                || !options.muted
                || options.rom_path.is_some()
            {
                return Err(format!("--audio-verify 値不一致: {options:?}"));
            }
        }
        _ => return Err(String::from("--audio-verify 解析不一致")),
    }

    // 4. ショートカット起動（<FILE.nes> + オーディオオプション）
    match parse_cli(&args_from(&[
        "game.nes",
        "--device",
        "0",
        "--volume",
        "70",
        "--frameskip",
        "2",
        "--scale",
        "half",
    ])) {
        Ok(CliCommand::Play { options }) => {
            if options.demo
                || options.rom_path.is_none()
                || options.audio.device_spec.as_deref() != Some("0")
                || options.audio.volume_percent != 70
                || options.frameskip != FrameSkipPolicy::Fixed(2)
                || options.scale != DisplayScale::Half
            {
                return Err(format!("ショートカット play 値不一致: {options:?}"));
            }
        }
        _ => return Err(String::from("ショートカット play 解析不一致")),
    }

    // 5. --demo 単独起動＋全オーディオオプション
    match parse_cli(&args_from(&[
        "--demo",
        "-d",
        "speaker-a",
        "--mute",
        "--sample-rate",
        "96000",
        "--buffer-frames",
        "8192",
        "--linux-backend",
        "pulse",
        "--exclusive",
        "--strict-audio",
        "--no-audio",
        "--ascii",
        "--hold-frames",
        "10",
        "--max-frames",
        "300",
    ])) {
        Ok(CliCommand::Play { options }) => {
            if !options.demo
                || options.rom_path.is_some()
                || options.audio.device_spec.as_deref() != Some("speaker-a")
                || !options.audio.muted
                || options.audio.sample_rate != 96_000
                || options.audio.buffer_frames != 8_192
                || options.audio.linux_backend != LinuxBackendArg::Pulse
                || !options.audio.exclusive
                || !options.audio.strict_audio
                || options.audio.mode != NesAudioMode::Disabled
                || options.scale != DisplayScale::PlainAscii
                || options.hold_frames != 10
                || options.max_frames != Some(300)
            {
                return Err(format!("--demo play 値不一致: {options:?}"));
            }
        }
        _ => return Err(String::from("--demo play 解析不一致")),
    }

    // 6. run / inspect / trace
    if !matches!(
        parse_cli(&args_from(&[
            "run", "--rom", "t.nes", "--frames", "10", "--input", "2:A", "--peek", "0010:4",
            "--ascii",
        ])),
        Ok(CliCommand::Run { .. })
    ) {
        return Err(String::from("run 解析不一致"));
    }
    if !matches!(
        parse_cli(&args_from(&["inspect", "--rom", "t.nes"])),
        Ok(CliCommand::Inspect { .. })
    ) {
        return Err(String::from("inspect 解析不一致"));
    }
    if !matches!(
        parse_cli(&args_from(&[
            "trace",
            "--rom",
            "t.nes",
            "--pc",
            "8000",
            "--max-steps",
            "50",
            "--max-cycles",
            "500",
            "--quiet",
            "--events-only",
            "--peek",
            "0000:2",
        ])),
        Ok(CliCommand::Trace { .. })
    ) {
        return Err(String::from("trace 解析不一致"));
    }

    // 7. 異常値・排他違反・末尾値欠落の拒否
    check_err_invalid(&[], "引数なし")?;
    check_err_invalid(&["play", "--demo", "--volume", "101"], "--volume 101")?;
    check_err_invalid(&["play", "--demo", "--volume", "-1"], "--volume -1")?;
    check_err_invalid(
        &["play", "--demo", "--sample-rate", "500"],
        "--sample-rate 500",
    )?;
    check_err_invalid(
        &["play", "--demo", "--buffer-frames", "1"],
        "--buffer-frames 1",
    )?;
    check_err_invalid(
        &["play", "--demo", "--linux-backend", "bad"],
        "--linux-backend bad",
    )?;
    check_err_invalid(&["--unknown"], "--unknown")?;
    check_err_invalid(&["--audio-verify", "0"], "--audio-verify 0")?;
    check_err_invalid(&["play", "--demo", "--device"], "--device 値欠落")?;
    check_err_invalid(
        &["play", "--demo", "--rom", "a.nes"],
        "--demo と --rom 同時指定",
    )?;
    check_err_invalid(&["play"], "play で --rom/--demo 両省略")?;
    check_err_invalid(&["selftest", "extra"], "selftest 追加引数")?;
    Ok(())
}

pub fn test_cui_keymap_no_collision_and_audio_keys() -> Result<(), String> {
    use dotrs_nes_core::KeyAction;

    let checks: &[(KeyEvent, KeyAction)] = &[
        (
            KeyEvent::new(KeyCode::Char('['), KeyModifiers::NONE),
            KeyAction::QuickSave,
        ),
        (
            KeyEvent::new(KeyCode::F(5), KeyModifiers::NONE),
            KeyAction::QuickSave,
        ),
        (
            KeyEvent::new(KeyCode::Char(']'), KeyModifiers::NONE),
            KeyAction::QuickLoad,
        ),
        (
            KeyEvent::new(KeyCode::F(8), KeyModifiers::NONE),
            KeyAction::QuickLoad,
        ),
        (
            KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE),
            KeyAction::ToggleMute,
        ),
        (
            KeyEvent::new(KeyCode::Char('M'), KeyModifiers::NONE),
            KeyAction::ToggleMute,
        ),
        (
            KeyEvent::new(KeyCode::Char('-'), KeyModifiers::NONE),
            KeyAction::VolumeDown,
        ),
        (
            KeyEvent::new(KeyCode::Char('_'), KeyModifiers::NONE),
            KeyAction::VolumeDown,
        ),
        (
            KeyEvent::new(KeyCode::Char('+'), KeyModifiers::NONE),
            KeyAction::VolumeUp,
        ),
        (
            KeyEvent::new(KeyCode::Char('='), KeyModifiers::NONE),
            KeyAction::VolumeUp,
        ),
    ];

    for &(ev, expected) in checks {
        let got = map_key_event(ev);
        if got != Some(expected) {
            return Err(format!(
                "キー割当不一致: ev={ev:?} got={got:?} expected={expected:?}"
            ));
        }
    }
    Ok(())
}

pub fn test_cui_renderer_selftest_and_hud_branding() -> Result<(), String> {
    let suite_name =
        run_cui_renderer_selftest().map_err(|e| format!("CUI レンダラ自己診断失敗: {e}"))?;
    if suite_name.is_empty() {
        return Err(String::from("自己診断スイート名が空です"));
    }

    let help = help_text();
    let ver = version_text();
    let hud = format_play_hud("256x240", 0, 42, "Audio: Off", "READY");
    let legacy_bytes: [u8; 12] = [
        0x64, 0x6f, 0x74, 0x72, 0x73, 0x2d, 0x66, 0x63, 0x2d, 0x63, 0x75, 0x69,
    ];
    let legacy = core::str::from_utf8(&legacy_bytes)
        .map_err(|_| String::from("旧称バイト列の UTF-8 変換失敗"))?;

    let required = [
        "dotrs-nes",
        "--list-devices",
        "--device",
        "--volume",
        "--mute",
        "--no-audio",
        "--sample-rate",
        "--buffer-frames",
        "--linux-backend",
        "--exclusive",
        "--strict-audio",
        "--audio-verify",
        "--demo",
        "256x240",
    ];
    for kw in required {
        if !help.contains(kw) {
            return Err(format!("help_text に必須キーワードがありません: {kw}"));
        }
    }
    if !ver.contains("dotrs-nes") || !hud.contains("dotrs-nes") {
        return Err(String::from("version/hud に dotrs-nes がありません"));
    }
    if help.contains(legacy) || ver.contains(legacy) || hud.contains(legacy) {
        return Err(String::from("旧称文字列が混入しています"));
    }
    Ok(())
}

pub fn test_dispatch_with_output_list_and_audio_verify() -> Result<(), String> {
    let mut out = BufferNesOutput::new();

    // --version
    dispatch_with_output(&args_from(&["--version"]), &mut out)
        .map_err(|e| format!("--version 失敗: {e}"))?;
    if !out.stdout().contains("dotrs-nes v") {
        return Err(format!("--version 出力不正: {}", out.stdout()));
    }

    // --help
    out.clear();
    dispatch_with_output(&args_from(&["--help"]), &mut out)
        .map_err(|e| format!("--help 失敗: {e}"))?;
    if !out.stdout().contains("dotrs-nes") || !out.stdout().contains("--audio-verify") {
        return Err(String::from("--help 出力不正"));
    }

    // --list-devices
    out.clear();
    dispatch_with_output(&args_from(&["--list-devices"]), &mut out)
        .map_err(|e| format!("--list-devices 失敗: {e}"))?;
    if out.stdout().trim().is_empty() {
        return Err(String::from("--list-devices 出力が空です"));
    }

    // --audio-verify 30
    out.clear();
    dispatch_with_output(&args_from(&["--audio-verify", "30"]), &mut out)
        .map_err(|e| format!("--audio-verify 30 失敗: {e}"))?;
    let verify_line = out.stdout().trim();
    for token in [
        "audio_verify=PASS",
        "frames=30",
        "sample_rate=48000",
        "pcm_frames=",
        "nonzero=true",
        "crc32=",
        "xxhash64=",
    ] {
        if !verify_line.contains(token) {
            return Err(format!(
                "--audio-verify 出力に {token} がありません: {verify_line}"
            ));
        }
    }

    // selftest (8 スイート)
    out.clear();
    dispatch_with_output(&args_from(&["selftest"]), &mut out)
        .map_err(|e| format!("selftest 失敗: {e}"))?;
    if !out.stdout().contains("selftest=PASS total=8") {
        return Err(format!("selftest 出力不正: {}", out.stdout()));
    }
    Ok(())
}
