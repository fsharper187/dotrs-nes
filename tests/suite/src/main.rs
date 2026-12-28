#![no_std]
#![no_main]
#![forbid(unsafe_code)]
#![allow(non_snake_case)]
#![windows_subsystem = "console"]

extern crate alloc;

mod e2e_helpers;
mod test_apu_pcm;
mod test_audio_routing;
mod test_cli_cui;
mod test_core_port;
mod test_e2e_cli;
mod test_foundation;

use alloc::format;
use alloc::string::String;
use dotrs::System::Console;

type TestFn = fn() -> Result<(), String>;

const TEST_CASES: &[(&str, TestFn)] = &[
    (
        "アプリ名・バージョンメタデータ確認",
        test_foundation::test_app_metadata,
    ),
    (
        "NesError 日本語表示および IoError/AudioError From 変換",
        test_foundation::test_error_conversions_japanese,
    ),
    (
        "dotrs-audio OutputTarget::Memory 64フレーム疎通・値一致確認",
        test_foundation::test_audio_memory_stream_smoke,
    ),
    (
        "コア内蔵自己診断 7 スイート全件通過確認",
        test_core_port::test_core_selftest_7_suites,
    ),
    (
        "CPU BCD無効 ADC/SBC・間接JMP折り返し・*JAM停止確認",
        test_core_port::test_cpu_bcd_disabled_and_indirect_jmp,
    ),
    (
        "PPU Sprite 0 Hit ラスタ分割と PPM P6 サイズ確認",
        test_core_port::test_ppu_sprite0_split_and_ppm_size,
    ),
    (
        "Joypad スクリプト入力の決定論と画面変化確認",
        test_core_port::test_joypad_script_determinism,
    ),
    (
        "マッパー MMC1/UxROM/CNROM 切替と構築確認",
        test_core_port::test_mapper_mmc1_uxrom_cnrom,
    ),
    (
        "マッパー MMC3 スキャンライン IRQ イベントと動的ミラー確認",
        test_core_port::test_mapper_mmc3_scanline_irq_event,
    ),
    (
        "バッテリー SRAM 引き継ぎと DNES クイックステート決定論確認",
        test_core_port::test_battery_sram_and_dnes_state_determinism,
    ),
    (
        "不正 ROM および未対応マッパーの安全拒否確認",
        test_core_port::test_invalid_rom_and_unsupported_mapper_rejected,
    ),
    (
        "APU 5ch 各チャンネル発音と全無効時厳密 +0.0 無音確認",
        test_apu_pcm::test_apu_5ch_register_activity_and_silence,
    ),
    (
        "APU フレームカウンタ 4-step/5-step と DMC DMA/IRQ 確認",
        test_apu_pcm::test_apu_frame_counter_4step_5step_and_dmc_irq,
    ),
    (
        "APU Q32.32 f32 PCM 境界・-0.0 ゼロ・サンプルレート検証",
        test_apu_pcm::test_apu_pcm_f32_bounds_no_neg_zero_and_rates,
    ),
    (
        "APU 120フレーム 48kHz 0 ULP 決定論とステート再開・WAV 一致確認",
        test_apu_pcm::test_apu_pcm_f32_0ulp_determinism_and_state_resume,
    ),
    (
        "APU 事前計算 DAC LUT 全要素と基準整数計算式一致確認",
        test_apu_pcm::test_apu_lut_matches_reference_formula,
    ),
    (
        "オーディオ出力デバイス 5 段スマート解決とエラーヒント確認",
        test_audio_routing::test_resolve_output_device_all_5_modes,
    ),
    (
        "ヘッドレス安全なスピーカー列挙・バックエンド表示確認",
        test_audio_routing::test_enumerate_output_devices_safe_headless,
    ),
    (
        "MemoryVerify ドライバ PCM 送出と音量・ミュート厳密 +0.0 確認",
        test_audio_routing::test_driver_memory_verify_and_mute_volume,
    ),
    (
        "仮想バス スピーカー選択・不存在エラー・抜去再接続確認",
        test_audio_routing::test_driver_virtual_bus_speaker_selection_and_missing_error,
    ),
    (
        "Hardware モード既定出力および Null 安全退避確認",
        test_audio_routing::test_driver_hardware_fallback_to_null_safe,
    ),
    (
        "CLI 全オプション解析・ショートカット互換・異常値拒否確認",
        test_cli_cui::test_cli_parse_all_options_and_reject_invalid,
    ),
    (
        "CUI キーバインド非衝突と音量・ミュート操作キー確認",
        test_cli_cui::test_cui_keymap_no_collision_and_audio_keys,
    ),
    (
        "CUI 差分レンダラ自己診断と dotrs-nes 名称統一確認",
        test_cli_cui::test_cui_renderer_selftest_and_hud_branding,
    ),
    (
        "dispatch_with_output による list-devices・audio-verify・selftest 確認",
        test_cli_cui::test_dispatch_with_output_list_and_audio_verify,
    ),
    (
        "E2E: --help / --version ブランド統一と旧称不在確認",
        test_e2e_cli::test_e2e_help_and_version_branding,
    ),
    (
        "E2E: --list-devices と不存在スピーカー指定ヒント確認",
        test_e2e_cli::test_e2e_list_devices_and_nonexistent_speaker_hint,
    ),
    (
        "E2E: --audio-verify 固定ダイジェスト照合とカスタム ROM 0 ULP 確認",
        test_e2e_cli::test_e2e_audio_verify_builtin_and_custom_rom_0ulp,
    ),
    (
        "E2E: selftest / inspect / trace（CPU・MMC3 IRQ）確認",
        test_e2e_cli::test_e2e_inspect_trace_and_selftest,
    ),
    (
        "E2E: run ヘッドレス PPM・Joypad・WAV・SRAM・ステート決定論確認",
        test_e2e_cli::test_e2e_headless_run_ppm_wav_sram_and_state,
    ),
    (
        "E2E: 不正 ROM・破損 DNES ステート・非 TTY 起動安全拒否確認",
        test_e2e_cli::test_e2e_invalid_roms_corrupt_state_and_non_tty_play,
    ),
];

fn run_case(name: &str, func: TestFn, passed: &mut usize, failed: &mut usize) {
    match func() {
        Ok(()) => {
            *passed = passed.saturating_add(1);
            Console::write_line(&format!("PASS: {name}"));
        }
        Err(reason) => {
            *failed = failed.saturating_add(1);
            Console::write_line(&format!("FAIL: {name}: {reason}"));
        }
    }
}

fn suite_main() -> i32 {
    let mut passed = 0usize;
    let mut failed = 0usize;

    for &(name, func) in TEST_CASES {
        run_case(name, func, &mut passed, &mut failed);
    }

    Console::write_line(&format!("テスト集計: {passed} 件 PASS / {failed} 件 FAIL"));
    if failed == 0 { 0 } else { 1 }
}

dotrs::entry!(suite_main);
