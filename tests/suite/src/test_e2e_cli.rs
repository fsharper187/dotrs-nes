use alloc::format;
use alloc::string::String;
use dotrs::System::IO::TempDirectory;
use dotrs_nes_core::{
    CpuAddr, InesRomBuilder, MapperId, build_apu_5ch_rom, build_battery_sram_rom,
    build_cpu_precision_rom, build_joypad_echo_rom, build_mmc3_irq_rom, build_sprite0_split_rom,
};

use crate::e2e_helpers::{
    ensure, find_inline_kv, find_kv, ppm_pixel_rgb, read_file_checked, read_u16_le_at,
    read_u32_le_at, resolve_nes_binary_path, run_nes_bin, stderr_text, stdout_text,
    write_file_checked,
};

// 3 環境（Windows / Debian / Alpine）で確定した内蔵 ROM --audio-verify 120 期待ダイジェスト
const EXPECTED_BUILTIN_120_CRC32: &str = "438ACC87";
const EXPECTED_BUILTIN_120_XXHASH64: &str = "D3E5D967A344E3DE";

// 自己ヒット回避のため旧称文字列はバイト配列から復元する
const LEGACY_NAME_BYTES: [u8; 12] = [
    0x64, 0x6f, 0x74, 0x72, 0x73, 0x2d, 0x66, 0x63, 0x2d, 0x63, 0x75, 0x69,
];

fn legacy_name() -> Result<&'static str, String> {
    core::str::from_utf8(&LEGACY_NAME_BYTES)
        .map_err(|_| String::from("旧称バイト配列の UTF-8 変換に失敗しました"))
}

fn check_rejected_safely(code: i32, label: &str) -> Result<(), String> {
    ensure(
        code != 0 && code != 101,
        &format!("{label}: 非ゼロかつ非 101 終了が期待されます (code={code})"),
    )
}

pub fn test_e2e_help_and_version_branding() -> Result<(), String> {
    let bin = resolve_nes_binary_path()?;
    let legacy = legacy_name()?;

    let help = run_nes_bin(&bin, &["--help"])?;
    ensure(help.success(), "--help が終了コード 0 ではありません")?;
    let help_txt = stdout_text(&help)?;

    let ver = run_nes_bin(&bin, &["--version"])?;
    ensure(ver.success(), "--version が終了コード 0 ではありません")?;
    let ver_txt = stdout_text(&ver)?;

    let required = [
        "dotrs-nes",
        "--list-devices",
        "--device",
        "--volume",
        "--mute",
        "--no-audio",
        "--audio-verify",
        "256x240",
    ];
    for kw in required {
        ensure(
            help_txt.contains(kw),
            &format!("--help 出力に必須語 '{kw}' がありません"),
        )?;
    }
    ensure(
        ver_txt.contains("dotrs-nes"),
        "--version 出力に dotrs-nes がありません",
    )?;
    ensure(
        !help_txt.contains(legacy) && !ver_txt.contains(legacy),
        "旧称文字列がヘルプまたはバージョン出力に混入しています",
    )?;
    Ok(())
}

pub fn test_e2e_list_devices_and_nonexistent_speaker_hint() -> Result<(), String> {
    let bin = resolve_nes_binary_path()?;

    let list_out = run_nes_bin(&bin, &["--list-devices"])?;
    ensure(
        list_out.exit_code() == 0 && list_out.exit_code() != 101,
        &format!(
            "--list-devices が異常終了しました (code={})",
            list_out.exit_code()
        ),
    )?;
    let list_txt = stdout_text(&list_out)?;
    ensure(
        list_txt.contains("dotrs-nes audio output devices:")
            || list_txt.contains("No audio output devices found"),
        &format!("--list-devices 出力形式が想定外です: {list_txt}"),
    )?;

    let bad_dev = run_nes_bin(
        &bin,
        &["--demo", "--device", "__nonexistent_speaker_name__"],
    )?;
    check_rejected_safely(bad_dev.exit_code(), "不存在スピーカー指定")?;
    let err_txt = stderr_text(&bad_dev)?;
    ensure(
        err_txt.contains("見つかりません")
            || err_txt.contains("みつかりません")
            || err_txt.contains("dotrs-nes audio output devices:")
            || err_txt.contains("No audio output devices found"),
        &format!("不存在スピーカー時の stderr にヒントがありません: {err_txt}"),
    )?;
    Ok(())
}

pub fn test_e2e_audio_verify_builtin_and_custom_rom_0ulp() -> Result<(), String> {
    let bin = resolve_nes_binary_path()?;

    let r1 = run_nes_bin(&bin, &["--audio-verify", "120"])?;
    let r2 = run_nes_bin(&bin, &["--audio-verify", "120"])?;
    ensure(
        r1.success() && r2.success(),
        "内蔵 ROM --audio-verify 120 が失敗しました",
    )?;
    let l1 = stdout_text(&r1)?.trim();
    let l2 = stdout_text(&r2)?.trim();

    for (tag, line) in [("1回目", l1), ("2回目", l2)] {
        ensure(
            find_inline_kv(line, "audio_verify") == Some("PASS"),
            &format!("{tag}: audio_verify=PASS ではありません: {line}"),
        )?;
        ensure(
            find_inline_kv(line, "frames") == Some("120"),
            &format!("{tag}: frames=120 ではありません: {line}"),
        )?;
        let pcm_frames: usize = find_inline_kv(line, "pcm_frames")
            .ok_or_else(|| format!("{tag}: pcm_frames がありません: {line}"))?
            .parse()
            .map_err(|_| format!("{tag}: pcm_frames が数値ではありません: {line}"))?;
        ensure(pcm_frames > 0, &format!("{tag}: pcm_frames が 0 です"))?;
        ensure(
            find_inline_kv(line, "nonzero") == Some("true"),
            &format!("{tag}: nonzero=true ではありません: {line}"),
        )?;
    }

    let crc1 = find_inline_kv(l1, "crc32").ok_or("1回目 crc32 欠落")?;
    let crc2 = find_inline_kv(l2, "crc32").ok_or("2回目 crc32 欠落")?;
    let xx1 = find_inline_kv(l1, "xxhash64").ok_or("1回目 xxhash64 欠落")?;
    let xx2 = find_inline_kv(l2, "xxhash64").ok_or("2回目 xxhash64 欠落")?;

    ensure(
        crc1 == crc2 && xx1 == xx2,
        &format!("2 回の --audio-verify 120 が一致しません: ({crc1},{xx1}) != ({crc2},{xx2})"),
    )?;
    ensure(
        crc1 == EXPECTED_BUILTIN_120_CRC32,
        &format!("crc32 が固定期待値と不一致です: {crc1} != {EXPECTED_BUILTIN_120_CRC32}"),
    )?;
    ensure(
        xx1 == EXPECTED_BUILTIN_120_XXHASH64,
        &format!("xxhash64 が固定期待値と不一致です: {xx1} != {EXPECTED_BUILTIN_120_XXHASH64}"),
    )?;

    let temp = TempDirectory::create().map_err(|e| format!("一時ディレクトリ作成失敗: {e}"))?;
    let rom_path = temp.path().join("apu_verify.nes");
    write_file_checked(&rom_path, &build_apu_5ch_rom())?;
    let rc = run_nes_bin(&bin, &["--audio-verify", "24", "--rom", rom_path.as_str()])?;
    ensure(
        rc.success(),
        "カスタム ROM --audio-verify 24 が失敗しました",
    )?;
    let lc = stdout_text(&rc)?.trim();
    ensure(
        find_inline_kv(lc, "audio_verify") == Some("PASS")
            && find_inline_kv(lc, "frames") == Some("24")
            && find_inline_kv(lc, "nonzero") == Some("true"),
        &format!("カスタム ROM --audio-verify 24 出力不正: {lc}"),
    )?;
    Ok(())
}

pub fn test_e2e_inspect_trace_and_selftest() -> Result<(), String> {
    let bin = resolve_nes_binary_path()?;
    let temp = TempDirectory::create().map_err(|e| format!("一時ディレクトリ作成失敗: {e}"))?;

    let st = run_nes_bin(&bin, &["selftest"])?;
    ensure(st.success(), "selftest が失敗しました")?;
    ensure(
        stdout_text(&st)?.contains("selftest=PASS total=8"),
        "selftest=PASS total=8 が見つかりません",
    )?;

    let cpu_rom = temp.path().join("cpu.nes");
    write_file_checked(&cpu_rom, &build_cpu_precision_rom())?;

    let ins = run_nes_bin(&bin, &["inspect", "--rom", cpu_rom.as_str()])?;
    ensure(ins.success(), "inspect が失敗しました")?;
    let ins_txt = stdout_text(&ins)?;
    ensure(
        find_kv(ins_txt, "mapper_name") == Some("NROM")
            && find_kv(ins_txt, "mapper_supported") == Some("true")
            && find_kv(ins_txt, "vector_reset") == Some("8000"),
        &format!("inspect 出力が想定外です:\n{ins_txt}"),
    )?;

    let tr = run_nes_bin(
        &bin,
        &[
            "trace",
            "--rom",
            cpu_rom.as_str(),
            "--max-steps",
            "50",
            "--peek",
            "0010:4",
        ],
    )?;
    ensure(tr.success(), "trace が失敗しました")?;
    let tr_txt = stdout_text(&tr)?;
    ensure(
        find_kv(tr_txt, "stop_reason") == Some("Halted")
            && find_kv(tr_txt, "halted_opcode") == Some("02")
            && find_kv(tr_txt, "peek[0010:4]") == Some("0A090A0A")
            && tr_txt.contains("SL:")
            && tr_txt.contains("DOT:"),
        &format!("trace 出力が想定外です:\n{tr_txt}"),
    )?;

    let mmc3_rom = temp.path().join("mmc3.nes");
    write_file_checked(&mmc3_rom, &build_mmc3_irq_rom())?;
    let ev = run_nes_bin(
        &bin,
        &[
            "trace",
            "--rom",
            mmc3_rom.as_str(),
            "--max-steps",
            "5000",
            "--events-only",
        ],
    )?;
    ensure(ev.success(), "MMC3 trace --events-only が失敗しました")?;
    ensure(
        stdout_text(&ev)?.contains("MMC3_IRQ"),
        "trace --events-only に MMC3_IRQ が出力されませんでした",
    )?;
    Ok(())
}

pub fn test_e2e_headless_run_ppm_wav_sram_and_state() -> Result<(), String> {
    let bin = resolve_nes_binary_path()?;
    let temp = TempDirectory::create().map_err(|e| format!("一時ディレクトリ作成失敗: {e}"))?;

    // 1. Sprite 0 ラスタ分割 PPM P6 (184,335B)
    let spr_rom = temp.path().join("spr0.nes");
    let ppm_path = temp.path().join("frame.ppm");
    write_file_checked(&spr_rom, &build_sprite0_split_rom())?;
    let spr_out = run_nes_bin(
        &bin,
        &[
            "run",
            "--rom",
            spr_rom.as_str(),
            "--frames",
            "3",
            "--out",
            ppm_path.as_str(),
        ],
    )?;
    ensure(spr_out.success(), "Sprite 0 run が失敗しました")?;
    let ppm = read_file_checked(&ppm_path)?;
    ensure(
        ppm.len() == 184_335 && ppm.get(..15) == Some(b"P6\n256 240\n255\n".as_slice()),
        "PPM サイズまたは P6 ヘッダが不正です",
    )?;
    let top_px = ppm_pixel_rgb(&ppm, 40, 10).ok_or("PPM 上部画素欠落")?;
    let bot_px = ppm_pixel_rgb(&ppm, 40, 180).ok_or("PPM 下部画素欠落")?;
    ensure(top_px != bot_px, "PPM 上部・下部画素に差異がありません")?;

    // 2. Joypad P1/P2 スクリプト決定論
    let pad_rom = temp.path().join("pad.nes");
    write_file_checked(&pad_rom, &build_joypad_echo_rom())?;
    let p_a = run_nes_bin(
        &bin,
        &[
            "run",
            "--rom",
            pad_rom.as_str(),
            "--frames",
            "4",
            "--input",
            "4:Right+A",
            "--input-p2",
            "4:Left+B",
            "--peek",
            "6000:4",
        ],
    )?;
    let p_b = run_nes_bin(
        &bin,
        &[
            "run",
            "--rom",
            pad_rom.as_str(),
            "--frames",
            "4",
            "--input",
            "4:Start",
            "--input-p2",
            "4:Select",
            "--peek",
            "6000:4",
        ],
    )?;
    ensure(p_a.success() && p_b.success(), "Joypad run が失敗しました")?;
    let ta = stdout_text(&p_a)?;
    let tb = stdout_text(&p_b)?;
    ensure(
        find_kv(ta, "peek[6000:4]") != find_kv(tb, "peek[6000:4]")
            && find_kv(ta, "frame_rgb_crc32") != find_kv(tb, "frame_rgb_crc32"),
        "異なる入力スクリプトで peek[6000:4] または frame_rgb_crc32 が変化していません",
    )?;

    // 3. APU RIFF WAVE 44.1kHz / 16-bit / Mono 決定論
    let apu_rom = temp.path().join("apu.nes");
    let wav1 = temp.path().join("s1.wav");
    let wav2 = temp.path().join("s2.wav");
    write_file_checked(&apu_rom, &build_apu_5ch_rom())?;
    let w1 = run_nes_bin(
        &bin,
        &[
            "run",
            "--rom",
            apu_rom.as_str(),
            "--frames",
            "12",
            "--wav",
            wav1.as_str(),
        ],
    )?;
    let w2 = run_nes_bin(
        &bin,
        &[
            "run",
            "--rom",
            apu_rom.as_str(),
            "--frames",
            "12",
            "--wav",
            wav2.as_str(),
        ],
    )?;
    ensure(w1.success() && w2.success(), "APU WAV run が失敗しました")?;
    let c1 = find_kv(stdout_text(&w1)?, "audio_pcm_crc32").ok_or("WAV1 crc 欠落")?;
    let c2 = find_kv(stdout_text(&w2)?, "audio_pcm_crc32").ok_or("WAV2 crc 欠落")?;
    ensure(c1 == c2, "WAV audio_pcm_crc32 が 2 回で一致しません")?;
    let wav_bytes = read_file_checked(&wav1)?;
    ensure(
        wav_bytes.len() > 44
            && wav_bytes.get(..4) == Some(b"RIFF".as_slice())
            && wav_bytes.get(8..12) == Some(b"WAVE".as_slice())
            && read_u16_le_at(&wav_bytes, 22) == Some(1)
            && read_u32_le_at(&wav_bytes, 24) == Some(44_100)
            && read_u16_le_at(&wav_bytes, 34) == Some(16),
        "RIFF WAVE ヘッダ仕様が不正です",
    )?;
    let pcm = wav_bytes.get(44..).ok_or("WAV PCM 本文欠落")?;
    ensure(pcm.iter().any(|&b| b != 0), "WAV PCM 波形が無音です")?;

    // 4. バッテリー SRAM 引き継ぎ (05 -> 0A) & 連続 10F vs 5F+5F ステート決定論
    let sram_rom = temp.path().join("sram.nes");
    let sav = temp.path().join("game.sav");
    let state = temp.path().join("mid.state");
    write_file_checked(&sram_rom, &build_battery_sram_rom())?;
    let s1 = run_nes_bin(
        &bin,
        &[
            "run",
            "--rom",
            sram_rom.as_str(),
            "--frames",
            "2",
            "--sram",
            sav.as_str(),
            "--peek",
            "6000:1",
        ],
    )?;
    ensure(s1.success(), "SRAM 1回目実行が失敗しました")?;
    ensure(
        read_file_checked(&sav)?.len() == 8_192,
        "SRAM ファイルサイズが 8,192B ではありません",
    )?;
    let s2 = run_nes_bin(
        &bin,
        &[
            "run",
            "--rom",
            sram_rom.as_str(),
            "--frames",
            "2",
            "--sram",
            sav.as_str(),
            "--peek",
            "6000:1",
        ],
    )?;
    ensure(s2.success(), "SRAM 2回目実行が失敗しました")?;
    ensure(
        find_kv(stdout_text(&s1)?, "peek[6000:1]") == Some("05")
            && find_kv(stdout_text(&s2)?, "peek[6000:1]") == Some("0A"),
        "SRAM 引き継ぎ値が 05 -> 0A ではありません",
    )?;

    let full = run_nes_bin(&bin, &["run", "--rom", sram_rom.as_str(), "--frames", "10"])?;
    let part1 = run_nes_bin(
        &bin,
        &[
            "run",
            "--rom",
            sram_rom.as_str(),
            "--frames",
            "5",
            "--save-state",
            state.as_str(),
        ],
    )?;
    let part2 = run_nes_bin(
        &bin,
        &[
            "run",
            "--rom",
            sram_rom.as_str(),
            "--frames",
            "5",
            "--load-state",
            state.as_str(),
        ],
    )?;
    ensure(
        full.success() && part1.success() && part2.success(),
        "ステート連続/分割実行が失敗しました",
    )?;
    let ft = stdout_text(&full)?;
    let pt = stdout_text(&part2)?;
    ensure(
        find_kv(ft, "frame_rgb_crc32") == find_kv(pt, "frame_rgb_crc32")
            && find_kv(ft, "audio_pcm_crc32") == find_kv(pt, "audio_pcm_crc32")
            && find_kv(ft, "cpu_cycles") == find_kv(pt, "cpu_cycles"),
        "連続 10F と 5F+5F ステート再開の結果が一致しません",
    )?;
    Ok(())
}

pub fn test_e2e_invalid_roms_corrupt_state_and_non_tty_play() -> Result<(), String> {
    let bin = resolve_nes_binary_path()?;
    let temp = TempDirectory::create().map_err(|e| format!("一時ディレクトリ作成失敗: {e}"))?;

    check_rejected_safely(run_nes_bin(&bin, &[])?.exit_code(), "引数なし")?;
    check_rejected_safely(
        run_nes_bin(&bin, &["--no-such-flag"])?.exit_code(),
        "不正フラグ",
    )?;
    check_rejected_safely(
        run_nes_bin(&bin, &["run", "--unknown-flag"])?.exit_code(),
        "run --unknown-flag",
    )?;

    let bad_magic = temp.path().join("bad_magic.nes");
    write_file_checked(
        &bad_magic,
        b"BAD!\x01\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00",
    )?;
    check_rejected_safely(
        run_nes_bin(&bin, &["inspect", "--rom", bad_magic.as_str()])?.exit_code(),
        "破損マジック ROM",
    )?;

    let short_rom = temp.path().join("short.nes");
    write_file_checked(&short_rom, b"NES\x1A\x01\x00")?;
    check_rejected_safely(
        run_nes_bin(&bin, &["inspect", "--rom", short_rom.as_str()])?.exit_code(),
        "サイズ不足 ROM",
    )?;

    let m99_path = temp.path().join("m99.nes");
    let m99_bytes = InesRomBuilder::new(MapperId::new(99), 1, 0)
        .write_prg_at(CpuAddr::new(0x8000), &[0x02])
        .with_reset_vector(CpuAddr::new(0x8000))
        .build_bytes();
    write_file_checked(&m99_path, &m99_bytes)?;
    check_rejected_safely(
        run_nes_bin(&bin, &["run", "--rom", m99_path.as_str()])?.exit_code(),
        "未対応 Mapper 99",
    )?;

    let good_rom = temp.path().join("good.nes");
    write_file_checked(&good_rom, &build_cpu_precision_rom())?;
    let bad_state = temp.path().join("bad.state");
    write_file_checked(&bad_state, b"DNES\x01\x00\x00\x00corrupt_state_bytes")?;
    check_rejected_safely(
        run_nes_bin(
            &bin,
            &[
                "run",
                "--rom",
                good_rom.as_str(),
                "--load-state",
                bad_state.as_str(),
            ],
        )?
        .exit_code(),
        "破損 DNES ステート",
    )?;

    let non_tty_rom = run_nes_bin(&bin, &[good_rom.as_str()])?;
    check_rejected_safely(non_tty_rom.exit_code(), "非 TTY ROM 起動")?;
    ensure(
        !stderr_text(&non_tty_rom)?.trim().is_empty(),
        "非 TTY ROM 起動時の stderr が空です",
    )?;

    let non_tty_demo = run_nes_bin(&bin, &["--demo"])?;
    check_rejected_safely(non_tty_demo.exit_code(), "非 TTY --demo 起動")?;
    ensure(
        !stderr_text(&non_tty_demo)?.trim().is_empty(),
        "非 TTY --demo 起動時の stderr が空です",
    )?;
    Ok(())
}
