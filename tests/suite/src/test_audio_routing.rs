use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use dotrs_audio::{
    ActiveBackend, AudioDeviceInfo, DeviceDirection, DeviceSelector, VirtualDeviceBus,
};
use dotrs_nes_core::{
    DEFAULT_BUFFER_FRAMES, DEFAULT_SAMPLE_RATE_HZ, LinuxBackendArg, NesAudioConfig, NesAudioDriver,
    NesAudioMode, NesCore, NesError, SpeakerResolveError, build_builtin_apu_showcase_rom,
    enumerate_speakers, format_active_backend, format_resolve_error_with_hint, format_speaker_list,
    resolve_output_device,
};

fn build_mock_speakers() -> Result<Vec<AudioDeviceInfo>, String> {
    let d0 = AudioDeviceInfo::create(
        "dev-onboard",
        "Onboard Speakers",
        DeviceDirection::Output,
        ActiveBackend::Wasapi,
    )
    .map_err(|e| format!("模擬デバイス 0 作成失敗: {e}"))?
    .with_default(true);
    let d1 = AudioDeviceInfo::create(
        "dev-usb-dac",
        "USB DAC Headphones",
        DeviceDirection::Output,
        ActiveBackend::PulseSocket,
    )
    .map_err(|e| format!("模擬デバイス 1 作成失敗: {e}"))?;
    let d2 = AudioDeviceInfo::create(
        "dev-usb-studio",
        "USB Studio Monitor",
        DeviceDirection::Output,
        ActiveBackend::AlsaLib,
    )
    .map_err(|e| format!("模擬デバイス 2 作成失敗: {e}"))?;
    Ok(vec![d0, d1, d2])
}

pub fn test_resolve_output_device_all_5_modes() -> Result<(), String> {
    let devices = build_mock_speakers()?;

    let r_none =
        resolve_output_device(None, &devices).map_err(|e| format!("省略解決失敗: {e:?}"))?;
    if r_none.list_index != Some(0)
        || r_none.is_explicit
        || r_none.device_id.as_deref() != Some("dev-onboard")
    {
        return Err(format!("省略解決結果が不正です: {r_none:?}"));
    }

    for spec in ["default", "DEFAULT", " Default "] {
        let r_def = resolve_output_device(Some(spec), &devices)
            .map_err(|e| format!("default 解決失敗 ({spec}): {e:?}"))?;
        if r_def.list_index != Some(0) || r_def.is_explicit {
            return Err(format!("default 解決結果が不正です ({spec}): {r_def:?}"));
        }
    }

    let r_idx0 = resolve_output_device(Some("0"), &devices)
        .map_err(|e| format!("インデックス 0 解決失敗: {e:?}"))?;
    let r_idx2 = resolve_output_device(Some("2"), &devices)
        .map_err(|e| format!("インデックス 2 解決失敗: {e:?}"))?;
    if r_idx0.device_id.as_deref() != Some("dev-onboard")
        || !r_idx0.is_explicit
        || r_idx2.device_id.as_deref() != Some("dev-usb-studio")
        || r_idx2.list_index != Some(2)
        || !r_idx2.is_explicit
    {
        return Err(format!("インデックス解決結果不正: {r_idx0:?}, {r_idx2:?}"));
    }

    let r_id = resolve_output_device(Some("dev-usb-dac"), &devices)
        .map_err(|e| format!("ID 完全一致解決失敗: {e:?}"))?;
    if r_id.list_index != Some(1) || !r_id.is_explicit {
        return Err(format!("ID 完全一致解決結果不正: {r_id:?}"));
    }

    let r_name = resolve_output_device(Some("onboard speakers"), &devices)
        .map_err(|e| format!("表示名完全一致解決失敗: {e:?}"))?;
    if r_name.list_index != Some(0) || !r_name.is_explicit {
        return Err(format!("表示名完全一致解決結果不正: {r_name:?}"));
    }

    let r_part_name = resolve_output_device(Some("studio monitor"), &devices)
        .map_err(|e| format!("名称部分一致解決失敗: {e:?}"))?;
    if r_part_name.list_index != Some(2) || !r_part_name.is_explicit {
        return Err(format!("名称部分一致解決結果不正: {r_part_name:?}"));
    }

    let r_part_id = resolve_output_device(Some("dac"), &devices)
        .map_err(|e| format!("ID 部分一致解決失敗: {e:?}"))?;
    if r_part_id.list_index != Some(1) || !r_part_id.is_explicit {
        return Err(format!("ID 部分一致解決結果不正: {r_part_id:?}"));
    }

    let err_amb = resolve_output_device(Some("usb"), &devices);
    match err_amb {
        Err(SpeakerResolveError::AmbiguousMatch { candidates, .. }) if candidates.len() == 2 => {}
        other => return Err(format!("曖昧一致のエラーが不正です: {other:?}")),
    }

    let err_not_found = resolve_output_device(Some("nonexistent-device"), &devices);
    match err_not_found {
        Err(ref e @ SpeakerResolveError::NotFound { .. }) => {
            let hinted = format_resolve_error_with_hint(e, &devices);
            if !hinted.contains("dotrs-nes audio output devices:")
                || !hinted.contains("Onboard Speakers")
            {
                return Err(format!("ヒント文字列に一覧情報がありません: {hinted}"));
            }
        }
        other => return Err(format!("不存在名のエラーが不正です: {other:?}")),
    }

    let err_oor = resolve_output_device(Some("9"), &devices);
    if !matches!(
        err_oor,
        Err(SpeakerResolveError::IndexOutOfRange { index: 9, count: 3 })
    ) {
        return Err(format!("範囲外番号のエラーが不正です: {err_oor:?}"));
    }

    let err_overflow = resolve_output_device(Some("999999999999999999999999999999"), &devices);
    if !matches!(
        err_overflow,
        Err(SpeakerResolveError::IndexOutOfRange { count: 3, .. })
    ) {
        return Err(format!(
            "数値オーバーフロー時のエラーが不正です: {err_overflow:?}"
        ));
    }

    let err_empty = resolve_output_device(Some("   "), &devices);
    if !matches!(err_empty, Err(SpeakerResolveError::EmptySpec)) {
        return Err(format!("空文字列のエラーが不正です: {err_empty:?}"));
    }

    let empty_list: [AudioDeviceInfo; 0] = [];
    let r_empty_def = resolve_output_device(None, &empty_list)
        .map_err(|e| format!("空リスト default 解決失敗: {e:?}"))?;
    if r_empty_def.selector != DeviceSelector::SystemDefault
        || r_empty_def.is_explicit
        || r_empty_def.device_id.is_some()
    {
        return Err(format!("空リスト default 結果不正: {r_empty_def:?}"));
    }

    let err_empty_idx = resolve_output_device(Some("0"), &empty_list);
    if !matches!(
        err_empty_idx,
        Err(SpeakerResolveError::IndexOutOfRange { index: 0, count: 0 })
    ) {
        return Err(format!("空リスト範囲外エラー不正: {err_empty_idx:?}"));
    }

    let empty_fmt = format_speaker_list(&empty_list);
    if empty_fmt != "No audio output devices found (headless / null fallback available)." {
        return Err(format!("0 件一覧整形が不正です: {empty_fmt}"));
    }

    let list_fmt = format_speaker_list(&devices);
    if !list_fmt.contains("[0] * Onboard Speakers (id: dev-onboard, backend: wasapi)")
        || !list_fmt.contains("(* = default speaker)")
    {
        return Err(format!("スピーカー一覧整形が不正です: {list_fmt}"));
    }

    Ok(())
}

pub fn test_enumerate_output_devices_safe_headless() -> Result<(), String> {
    let devices =
        enumerate_speakers(LinuxBackendArg::Auto).map_err(|e| format!("列挙失敗: {e}"))?;
    let formatted = format_speaker_list(&devices);
    if devices.is_empty() {
        if formatted != "No audio output devices found (headless / null fallback available)." {
            return Err(format!("0 件整形不一致: {formatted}"));
        }
    } else if !formatted.contains("dotrs-nes audio output devices:")
        || !formatted.contains("(* = default speaker)")
    {
        return Err(format!("一覧整形ヘッダ/フッタ不足: {formatted}"));
    }

    let backends = [
        (ActiveBackend::Null, "null"),
        (ActiveBackend::Memory, "memory"),
        (ActiveBackend::Wasapi, "wasapi"),
        (ActiveBackend::PulseSocket, "pulse"),
        (ActiveBackend::AlsaLib, "alsa-lib"),
        (ActiveBackend::AlsaIoctl, "alsa-ioctl"),
    ];
    for (backend, expected) in backends {
        let got = format_active_backend(backend);
        if got != expected {
            return Err(format!("バックエンド名不一致: {got} != {expected}"));
        }
    }

    if LinuxBackendArg::parse("auto") != Some(LinuxBackendArg::Auto)
        || LinuxBackendArg::parse("PULSE") != Some(LinuxBackendArg::Pulse)
        || LinuxBackendArg::parse("Alsa") != Some(LinuxBackendArg::Alsa)
        || LinuxBackendArg::parse("other").is_some()
    {
        return Err(String::from("LinuxBackendArg::parse の結果が不正です"));
    }

    Ok(())
}

pub fn test_driver_memory_verify_and_mute_volume() -> Result<(), String> {
    let mut bad_rate = NesAudioConfig::new();
    bad_rate.sample_rate = 1_000;
    if !matches!(bad_rate.validate(), Err(NesError::InvalidArgument(_))) {
        return Err(String::from("異常サンプルレートが拒否されませんでした"));
    }
    let mut bad_buf = NesAudioConfig::new();
    bad_buf.buffer_frames = 16;
    if !matches!(bad_buf.validate(), Err(NesError::InvalidArgument(_))) {
        return Err(String::from("異常バッファ長が拒否されませんでした"));
    }
    let mut bad_vol = NesAudioConfig::new();
    bad_vol.volume_percent = 101;
    if !matches!(bad_vol.validate(), Err(NesError::InvalidArgument(_))) {
        return Err(String::from("異常音量が拒否されませんでした"));
    }

    let mut disabled_cfg = NesAudioConfig::new();
    disabled_cfg.mode = NesAudioMode::Disabled;
    let mut disabled_drv =
        NesAudioDriver::open(&disabled_cfg, None).map_err(|e| format!("Disabled 失敗: {e}"))?;
    if disabled_drv.status_badge() != "Audio: Off"
        || disabled_drv.submit_pcm_frames(&[0.5, -0.5]).ok() != Some(0)
    {
        return Err(String::from("Disabled モードの動作が不正です"));
    }
    disabled_drv.close();

    let rom = build_builtin_apu_showcase_rom();
    let mut core = NesCore::from_ines_bytes(&rom).map_err(|e| format!("ROM 読込失敗: {e}"))?;
    core.set_audio_sample_rate(DEFAULT_SAMPLE_RATE_HZ)
        .map_err(|e| format!("サンプルレート設定失敗: {e}"))?;
    core.set_record_pcm_f32(true);

    let mut cfg = NesAudioConfig::new();
    cfg.mode = NesAudioMode::MemoryVerify;
    cfg.volume_percent = 100;
    cfg.buffer_frames = DEFAULT_BUFFER_FRAMES;
    let mut driver =
        NesAudioDriver::open(&cfg, None).map_err(|e| format!("ドライバ開始失敗: {e}"))?;

    let mut all_input: Vec<f32> = Vec::new();
    let mut frame_buf: Vec<f32> = Vec::new();
    for _ in 0..4 {
        let _ = core.step_frame();
        frame_buf.clear();
        core.take_pcm_samples_f32(&mut frame_buf);
        all_input.extend_from_slice(&frame_buf);
        let expected_frames = frame_buf.len() / 2;
        let written = driver
            .submit_pcm_frames(&frame_buf)
            .map_err(|e| format!("PCM 送出失敗: {e}"))?;
        if written != expected_frames {
            driver.close();
            return Err(format!(
                "書込フレーム数不一致: {written} != {expected_frames}"
            ));
        }
    }

    let captured = driver.take_captured_memory_samples();
    if captured.len() != all_input.len() || captured.is_empty() {
        let got = captured.len();
        let exp = all_input.len();
        driver.close();
        return Err(format!("捕捉サンプル数不一致: {got} != {exp}"));
    }
    let has_nonzero = captured.iter().any(|&s| s.to_bits() != 0);
    if !has_nonzero {
        driver.close();
        return Err(String::from("MemoryVerify 捕捉波形がすべて無音です"));
    }

    driver.set_volume_percent(0);
    let _ = driver
        .submit_pcm_frames(&[0.5, -0.5, 0.25, -0.25])
        .map_err(|e| format!("音量 0% 送出失敗: {e}"))?;
    let zero_out = driver.take_captured_memory_samples();
    if zero_out.len() != 4 || zero_out.iter().any(|&s| s.to_bits() != 0) {
        driver.close();
        return Err(format!(
            "音量 0% 時の出力が厳密 +0.0 ではありません: {zero_out:?}"
        ));
    }

    driver.set_volume_percent(80);
    if !driver.toggle_mute() || !driver.is_muted() {
        driver.close();
        return Err(String::from("ミュート有効化に失敗しました"));
    }
    if !driver.status_badge().contains("(MUTED)") {
        let badge = driver.status_badge();
        driver.close();
        return Err(format!("ミュートバッジが不正です: {badge}"));
    }
    let _ = driver
        .submit_pcm_frames(&[0.6, -0.6, 0.3, -0.3])
        .map_err(|e| format!("ミュート時送出失敗: {e}"))?;
    let muted_out = driver.take_captured_memory_samples();
    if muted_out.len() != 4 || muted_out.iter().any(|&s| s.to_bits() != 0) {
        driver.close();
        return Err(format!(
            "ミュート時の出力が厳密 +0.0 ではありません: {muted_out:?}"
        ));
    }

    if driver.toggle_mute() || driver.is_muted() {
        driver.close();
        return Err(String::from("ミュート解除に失敗しました"));
    }
    if driver.adjust_volume(50) != 100 || driver.adjust_volume(-120) != 0 {
        driver.close();
        return Err(String::from("adjust_volume クランプが不正です"));
    }
    driver.set_volume_percent(200);
    if driver.volume_percent() != 100 {
        driver.close();
        return Err(String::from("set_volume_percent クランプが不正です"));
    }

    driver.close();
    Ok(())
}

pub fn test_driver_virtual_bus_speaker_selection_and_missing_error() -> Result<(), String> {
    let bus = VirtualDeviceBus::new();
    let id_a = bus
        .register_output_device("virt-a", "Desk Speakers", 48_000, 2, true)
        .map_err(|e| format!("仮想デバイス A 登録失敗: {e}"))?;
    let id_b = bus
        .register_output_device("virt-b", "Headset DAC", 48_000, 2, false)
        .map_err(|e| format!("仮想デバイス B 登録失敗: {e}"))?;

    let mut missing_cfg = NesAudioConfig::new();
    missing_cfg.device_spec = Some(String::from("no-such-speaker"));
    match NesAudioDriver::open(&missing_cfg, Some(bus.clone())) {
        Err(NesError::AudioDeviceNotFound(msg)) => {
            if !msg.contains("Desk Speakers") || !msg.contains("Headset DAC") {
                return Err(format!("不存在エラーに一覧ヒントがありません: {msg}"));
            }
        }
        Err(other) => return Err(format!("不存在エラー種別が不正です: {other}")),
        Ok(_) => {
            return Err(String::from(
                "不存在デバイスでオープンが成功してしまいました",
            ));
        }
    }

    let mut cfg = NesAudioConfig::new();
    cfg.device_spec = Some(String::from("headset"));
    cfg.volume_percent = 100;
    let mut driver = NesAudioDriver::open(&cfg, Some(bus.clone()))
        .map_err(|e| format!("仮想デバイス選択オープン失敗: {e}"))?;

    if driver.active_device_name() != Some("Headset DAC") {
        let got = driver.active_device_name().map(String::from);
        driver.close();
        return Err(format!("選択デバイス名が不正です: {got:?}"));
    }

    let mut wave: Vec<f32> = Vec::with_capacity(128);
    for i in 0..64usize {
        let s = ((i as f32) * 0.01) - 0.3;
        wave.push(s);
        wave.push(-s);
    }
    let written = driver
        .submit_pcm_frames(&wave)
        .map_err(|e| format!("仮想出力書込失敗: {e}"))?;
    if written != 64 {
        driver.close();
        return Err(format!("仮想書込フレーム数不一致: {written} != 64"));
    }

    let cap_a = bus.captured_output_samples(&id_a);
    let cap_b = bus.captured_output_samples(&id_b);
    if !cap_a.is_empty() || cap_b.len() != 128 {
        let len_a = cap_a.len();
        let len_b = cap_b.len();
        driver.close();
        return Err(format!("ルーティング先が不正です: a={len_a}, b={len_b}"));
    }

    let before_replug = cap_b.len();
    bus.unplug_device(&id_a);
    bus.unplug_device(&id_b);
    let _ = driver.submit_pcm_frames(&wave);
    if !driver.is_reconnecting() {
        driver.close();
        return Err(String::from("抜去後に再接続状態へ遷移しませんでした"));
    }

    bus.replug_device(&id_b);
    let reconnected = driver
        .try_reconnect_now()
        .map_err(|e| format!("再接続試行失敗: {e}"))?;
    if !reconnected || driver.reconnect_count() == 0 {
        let count = driver.reconnect_count();
        driver.close();
        return Err(format!(
            "再接続に失敗しました: ok={reconnected}, count={count}"
        ));
    }

    let _ = driver
        .submit_pcm_frames(&wave)
        .map_err(|e| format!("再接続後の書込失敗: {e}"))?;
    let after_replug = bus.captured_output_samples(&id_b).len();
    if after_replug <= before_replug {
        driver.close();
        return Err(format!(
            "再接続後にサンプルが届いていません: before={before_replug}, after={after_replug}"
        ));
    }

    driver.close();
    Ok(())
}

pub fn test_driver_hardware_fallback_to_null_safe() -> Result<(), String> {
    let mut cfg = NesAudioConfig::new();
    cfg.mode = NesAudioMode::Hardware;
    cfg.strict_audio = false;
    cfg.device_spec = None;

    let mut driver =
        NesAudioDriver::open(&cfg, None).map_err(|e| format!("Hardware オープン失敗: {e}"))?;

    let mut wave: Vec<f32> = Vec::with_capacity(128);
    for i in 0..64usize {
        let s = if i % 2 == 0 { 0.05 } else { -0.05 };
        wave.push(s);
        wave.push(s);
    }
    let _ = driver
        .submit_pcm_frames(&wave)
        .map_err(|e| format!("Hardware 書込失敗: {e}"))?;

    let badge = driver.status_badge();
    if !badge.starts_with("Audio: ") {
        driver.close();
        return Err(format!("ステータスバッジが不正です: {badge}"));
    }
    if driver.is_fallback_active() && badge != "Audio: Null (fallback)" {
        driver.close();
        return Err(format!("フォールバックバッジが不正です: {badge}"));
    }
    if format_active_backend(driver.active_backend()).is_empty() {
        driver.close();
        return Err(String::from("バックエンド識別子が空です"));
    }

    driver.close();
    driver.close();
    Ok(())
}
