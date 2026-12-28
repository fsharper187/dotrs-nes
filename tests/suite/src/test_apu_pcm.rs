use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use dotrs::System::Console;
use dotrs_audio::sanitize_sample_f32;
use dotrs_nes_core::{
    Apu, ApuTiming, CpuAddr, InesRomBuilder, NesCore, NesError, PULSE_DAC_LUT, Q32PcmDownsampler,
    TND_DAC_LUT, build_apu_5ch_rom, build_builtin_apu_showcase_rom, encode_riff_wav,
    mix_channels_integer, pcm_crc32, pcm_f32_crc32, pcm_f32_xxhash64, pulse_dac_value,
    tnd_dac_value, validate_pcm_f32_buffer,
};

fn run_cycles(apu: &mut Apu, cycles: usize) {
    for _ in 0..cycles {
        let _ = apu.tick_cpu_cycle();
    }
}

fn check_active_channel(name: &str, apu: &Apu) -> Result<(), String> {
    let pcm = apu.pcm_samples_f32();
    if pcm.is_empty() {
        return Err(format!("{name}: f32 PCM 出力が空です"));
    }
    if !validate_pcm_f32_buffer(pcm) {
        return Err(format!("{name}: f32 PCM 境界/有限/-0.0 検証に失敗しました"));
    }
    if !pcm.iter().any(|&s| s != 0.0) {
        return Err(format!("{name}: 発音有効なのに全サンプル無音でした"));
    }
    Ok(())
}

/// Pulse 1/2・Triangle・Noise・DMC の各単体発音と全無効時の厳密 `+0.0` 無音を検証します。
pub fn test_apu_5ch_register_activity_and_silence() -> Result<(), String> {
    // 1. 全チャンネル無効 ($4015 = 0x00) -> ビット厳密 +0.0
    let mut silent = Apu::new();
    silent.write_reg(CpuAddr::new(0x4015), 0x00);
    run_cycles(&mut silent, 30_000);
    if silent.pcm_samples_f32().is_empty() {
        return Err(String::from("無音ケースで f32 PCM 出力が空です"));
    }
    if let Some(&bad) = silent.pcm_samples_f32().iter().find(|&&s| s.to_bits() != 0) {
        return Err(format!(
            "全チャンネル無効時に非 +0.0 サンプルを検出しました: 0x{:08X}",
            bad.to_bits()
        ));
    }

    // 2. Pulse 1 単体
    let mut p1 = Apu::new();
    p1.write_reg(CpuAddr::new(0x4015), 0x01);
    p1.write_reg(CpuAddr::new(0x4000), 0xBF);
    p1.write_reg(CpuAddr::new(0x4002), 0x80);
    p1.write_reg(CpuAddr::new(0x4003), 0x08);
    run_cycles(&mut p1, 30_000);
    check_active_channel("Pulse1", &p1)?;

    // 3. Pulse 2 単体
    let mut p2 = Apu::new();
    p2.write_reg(CpuAddr::new(0x4015), 0x02);
    p2.write_reg(CpuAddr::new(0x4004), 0x7F);
    p2.write_reg(CpuAddr::new(0x4006), 0xA0);
    p2.write_reg(CpuAddr::new(0x4007), 0x08);
    run_cycles(&mut p2, 30_000);
    check_active_channel("Pulse2", &p2)?;

    // 4. Triangle 単体
    let mut tri = Apu::new();
    tri.write_reg(CpuAddr::new(0x4015), 0x04);
    tri.write_reg(CpuAddr::new(0x4008), 0xFF);
    tri.write_reg(CpuAddr::new(0x400A), 0x50);
    tri.write_reg(CpuAddr::new(0x400B), 0x08);
    run_cycles(&mut tri, 30_000);
    check_active_channel("Triangle", &tri)?;

    // 5. Noise 単体
    let mut noise = Apu::new();
    noise.write_reg(CpuAddr::new(0x4015), 0x08);
    noise.write_reg(CpuAddr::new(0x400C), 0x3F);
    noise.write_reg(CpuAddr::new(0x400E), 0x03);
    noise.write_reg(CpuAddr::new(0x400F), 0x08);
    run_cycles(&mut noise, 30_000);
    check_active_channel("Noise", &noise)?;

    // 6. DMC 単体（DMA サンプル供給付き）
    let mut dmc = Apu::new();
    dmc.write_reg(CpuAddr::new(0x4010), 0x4F); // ループ ON・最速レート
    dmc.write_reg(CpuAddr::new(0x4011), 0x20);
    dmc.write_reg(CpuAddr::new(0x4012), 0x10);
    dmc.write_reg(CpuAddr::new(0x4013), 0x01);
    dmc.write_reg(CpuAddr::new(0x4015), 0x10);
    for step in 0..30_000usize {
        if dmc.needs_dmc_dma_addr().is_some() {
            let byte = if (step & 1) == 0 { 0xFF } else { 0x00 };
            let _ = dmc.feed_dmc_dma_byte(byte);
        }
        let _ = dmc.tick_cpu_cycle();
    }
    check_active_channel("DMC", &dmc)?;

    // build_apu_5ch_rom() も実際に 5ch 発音・安定動作することを確認
    let rom = build_apu_5ch_rom();
    let mut core = NesCore::from_ines_bytes(&rom).map_err(|e| format!("5ch ROM 読込失敗: {e}"))?;
    for _ in 0..4 {
        let _ = core.step_frame();
    }
    let status = core.apu().peek_status();
    if (status & 0x1F) != 0x1F {
        return Err(format!(
            "build_apu_5ch_rom 全 5ch アクティブビット不一致: 0x{status:02X}"
        ));
    }
    check_active_channel("build_apu_5ch_rom", core.apu())?;
    Ok(())
}

/// 4-step Frame IRQ / 5-step IRQ 非発火 / DMC DMA 4 サイクルストール＆DMC IRQ を検証します。
pub fn test_apu_frame_counter_4step_5step_and_dmc_irq() -> Result<(), String> {
    // 4-step: IRQ 発火 & $4015 読取クリア
    let mut apu4 = Apu::new();
    apu4.write_reg(CpuAddr::new(0x4017), 0x00);
    run_cycles(&mut apu4, 30_000);
    if !apu4.frame_irq_pending() {
        return Err(String::from("4-step Frame IRQ が発火しませんでした"));
    }
    let st = apu4.read_status();
    if (st & ApuTiming::STATUS_FRAME_IRQ_BIT) == 0 {
        return Err(String::from("$4015 に FRAME_IRQ ビットが立っていません"));
    }
    if apu4.frame_irq_pending() {
        return Err(String::from("$4015 読取後も Frame IRQ が残っています"));
    }

    // 5-step: IRQ 非発火
    let mut apu5 = Apu::new();
    apu5.write_reg(CpuAddr::new(0x4017), 0x80);
    run_cycles(&mut apu5, 45_000);
    if apu5.frame_irq_pending() {
        return Err(String::from("5-step モードで Frame IRQ が誤発火しました"));
    }

    // DMC DMA 4 サイクルストール & DMC IRQ 発火（総サイクル数で比較計測）
    let rom_no_dmc = InesRomBuilder::nrom_128()
        .write_prg_at(
            CpuAddr::new(0x8000),
            &[
                0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA,
                0xEA, 0x02,
            ],
        )
        .with_reset_vector(CpuAddr::new(0x8000))
        .build_bytes();
    let rom_dmc = InesRomBuilder::nrom_128()
        .write_prg_at(
            CpuAddr::new(0x8000),
            &[
                0xA9, 0x8F, 0x8D, 0x10, 0x40, // IRQ ON・最速レート (2+4=6)
                0xA9, 0x10, 0x8D, 0x12, 0x40, // addr $C400 (2+4=6)
                0xA9, 0x00, 0x8D, 0x13, 0x40, // len 1B (2+4=6)
                0xA9, 0x10, 0x8D, 0x15, 0x40, // DMC 起動 (2+4=6)
                0xEA, 0xEA, 0xEA, 0x02, // 3 NOPs (6) + JAM (計 30 cyc + DMA 4 cyc)
            ],
        )
        .with_reset_vector(CpuAddr::new(0x8000))
        .build_bytes();

    let mut base_core =
        NesCore::from_ines_bytes(&rom_no_dmc).map_err(|e| format!("ROM 読込失敗: {e}"))?;
    let base_start = base_core.cpu().cycles().raw();
    for _ in 0..16 {
        let _ = base_core.step_instruction();
        if base_core.cpu().is_halted() {
            break;
        }
    }
    let base_total_cycles = base_core.cpu().cycles().raw().saturating_sub(base_start);

    let mut dmc_core =
        NesCore::from_ines_bytes(&rom_dmc).map_err(|e| format!("DMC ROM 読込失敗: {e}"))?;
    let dmc_start = dmc_core.cpu().cycles().raw();
    for _ in 0..20 {
        let _ = dmc_core.step_instruction();
        if dmc_core.cpu().is_halted() {
            break;
        }
    }
    if !dmc_core.apu().dmc_irq_pending() {
        return Err(String::from("DMC IRQ が発火しませんでした"));
    }
    let dmc_total_cycles = dmc_core.cpu().cycles().raw().saturating_sub(dmc_start);
    if dmc_total_cycles < base_total_cycles.saturating_add(4) {
        return Err(format!(
            "DMC DMA ストールが不足しています: dmc_total={dmc_total_cycles}, base_total={base_total_cycles}"
        ));
    }
    Ok(())
}

/// 8k/44.1k/48k/96k Hz のサンプル数範囲・境界・`-0.0` ゼロ確認・不正レート拒否を検証します。
pub fn test_apu_pcm_f32_bounds_no_neg_zero_and_rates() -> Result<(), String> {
    let rom = build_builtin_apu_showcase_rom();
    let rates: [u32; 4] = [8_000, 44_100, 48_000, 96_000];
    let frames: u64 = 10;

    for &rate in &rates {
        let mut core = NesCore::from_ines_bytes(&rom).map_err(|e| format!("ROM 読込失敗: {e}"))?;
        core.set_audio_sample_rate(rate)
            .map_err(|e| format!("サンプルレート設定失敗 ({rate}Hz): {e}"))?;
        if core.audio_sample_rate() != rate {
            return Err(format!(
                "取得レート不一致: {} != {rate}",
                core.audio_sample_rate()
            ));
        }
        for _ in 0..frames {
            let _ = core.step_frame();
        }
        let pcm = core.pcm_samples_f32();
        if (pcm.len() % ApuTiming::STEREO_CHANNELS) != 0 {
            return Err(format!("ステレオサンプル数が奇数です ({rate}Hz)"));
        }
        let actual_frames = pcm.len() / ApuTiming::STEREO_CHANNELS;
        let total_cpu = core.cpu().cycles().raw();
        let expected_frames = (total_cpu as u128)
            .saturating_mul(rate as u128)
            .checked_div(ApuTiming::CPU_HZ as u128)
            .unwrap_or(0) as usize;
        let diff = actual_frames.abs_diff(expected_frames);
        if diff > 4 {
            return Err(format!(
                "サンプルフレーム数誤差過大 ({rate}Hz): actual={actual_frames}, expected={expected_frames}"
            ));
        }
        if !validate_pcm_f32_buffer(pcm) {
            return Err(format!(
                "f32 PCM 境界/有限/-0.0 検証に失敗しました ({rate}Hz)"
            ));
        }
    }

    let invalid_rates: [u32; 3] = [0, 7_999, 192_001];
    let mut core = NesCore::from_ines_bytes(&rom).map_err(|e| format!("ROM 読込失敗: {e}"))?;
    for &bad_rate in &invalid_rates {
        if !matches!(
            Q32PcmDownsampler::create(bad_rate),
            Err(NesError::InvalidArgument(_))
        ) {
            return Err(format!(
                "Q32PcmDownsampler::create({bad_rate}) が InvalidArgument を返しませんでした"
            ));
        }
        if !matches!(
            core.set_audio_sample_rate(bad_rate),
            Err(NesError::InvalidArgument(_))
        ) {
            return Err(format!(
                "set_audio_sample_rate({bad_rate}) が InvalidArgument を返しませんでした"
            ));
        }
    }
    Ok(())
}

/// 120 フレーム 48kHz の 0 ULP 決定論（連続 vs 60+60 ステート再開）と WAV 一致を検証します。
pub fn test_apu_pcm_f32_0ulp_determinism_and_state_resume() -> Result<(), String> {
    let rom = build_builtin_apu_showcase_rom();

    // 連続 120 フレーム
    let mut continuous =
        NesCore::from_ines_bytes(&rom).map_err(|e| format!("ROM 読込失敗: {e}"))?;
    for _ in 0..120 {
        let _ = continuous.step_frame();
    }
    let raw_pcm = continuous.pcm_samples_f32();
    if raw_pcm.is_empty() || !validate_pcm_f32_buffer(raw_pcm) {
        return Err(String::from("連続 120 フレーム f32 PCM が不正です"));
    }
    let raw_crc32 = pcm_f32_crc32(raw_pcm);
    let raw_xxh64 = pcm_f32_xxhash64(raw_pcm);

    let mut gain80_buf = Vec::with_capacity(raw_pcm.len());
    for &s in raw_pcm {
        gain80_buf.push(sanitize_sample_f32(s * 0.80f32));
    }
    let gain80_crc32 = pcm_f32_crc32(gain80_buf.as_slice());
    let gain80_xxh64 = pcm_f32_xxhash64(gain80_buf.as_slice());

    Console::write_line(&format!(
        "APU_SHOWCASE_120F_48K: samples={} raw_crc32=0x{raw_crc32:08X} raw_xxh64=0x{raw_xxh64:016X} gain80_crc32=0x{gain80_crc32:08X} gain80_xxh64=0x{gain80_xxh64:016X}",
        raw_pcm.len()
    ));

    // 60 + 60 フレーム ステートセーブ／ロード再開
    let mut split = NesCore::from_ines_bytes(&rom).map_err(|e| format!("ROM 読込失敗: {e}"))?;
    for _ in 0..60 {
        let _ = split.step_frame();
    }
    let snapshot = split.save_state();
    let mut resumed = NesCore::from_ines_bytes(&rom).map_err(|e| format!("ROM 読込失敗: {e}"))?;
    resumed
        .load_state(&snapshot)
        .map_err(|e| format!("ステート復元失敗: {e}"))?;
    for _ in 0..60 {
        let _ = resumed.step_frame();
    }

    let resumed_pcm = resumed.pcm_samples_f32();
    if resumed_pcm.len() != raw_pcm.len() {
        return Err(format!(
            "ステート再開後の f32 サンプル数不一致: {} != {}",
            resumed_pcm.len(),
            raw_pcm.len()
        ));
    }
    if pcm_f32_crc32(resumed_pcm) != raw_crc32 {
        return Err(String::from("ステート再開後の pcm_f32_crc32 不一致"));
    }
    if pcm_f32_xxhash64(resumed_pcm) != raw_xxh64 {
        return Err(String::from("ステート再開後の pcm_f32_xxhash64 不一致"));
    }

    // 44.1kHz i16 WAV ヘッダ 44B と pcm_crc32 の一致確認
    let wav_a = encode_riff_wav(continuous.audio_samples());
    let wav_b = encode_riff_wav(resumed.audio_samples());
    if wav_a.len() != ApuTiming::WAV_HEADER_TOTAL_BYTES + continuous.audio_samples().len() * 2 {
        return Err(String::from("RIFF WAV バイト長が不正です"));
    }
    if wav_a.get(0..4) != Some(b"RIFF".as_slice())
        || wav_a.get(8..12) != Some(b"WAVE".as_slice())
        || wav_a.get(12..16) != Some(b"fmt ".as_slice())
        || wav_a.get(36..40) != Some(b"data".as_slice())
    {
        return Err(String::from("RIFF WAV ヘッダ識別子が不正です"));
    }
    if pcm_crc32(continuous.audio_samples()) != pcm_crc32(resumed.audio_samples()) {
        return Err(String::from("ステート再開後の i16 pcm_crc32 不一致"));
    }
    if wav_a != wav_b {
        return Err(String::from(
            "連続実行と再開実行の WAV バイト列が不一致です",
        ));
    }

    // take_pcm_samples_f32 の挙動確認（呼び出し側で clear する追記仕様）
    let mut taken = Vec::new();
    resumed.take_pcm_samples_f32(&mut taken);
    if taken.len() != raw_pcm.len() || !resumed.pcm_samples_f32().is_empty() {
        return Err(String::from("take_pcm_samples_f32 の移動仕様が不正です"));
    }
    Ok(())
}

/// 事前計算 DAC LUT 全要素と基準整数計算式・ミキサ出力の一致を検証します。
pub fn test_apu_lut_matches_reference_formula() -> Result<(), String> {
    if PULSE_DAC_LUT.len() != 31 {
        return Err(format!("PULSE_DAC_LUT 長不正: {}", PULSE_DAC_LUT.len()));
    }
    if TND_DAC_LUT.len() != 203 {
        return Err(format!("TND_DAC_LUT 長不正: {}", TND_DAC_LUT.len()));
    }

    for (i, &lut_val) in PULSE_DAC_LUT.iter().enumerate() {
        let expected = if i == 0 {
            0
        } else {
            let n = i as u64;
            ((9_552u64 * 65_536u64 * n) / (812_800u64 + 10_000u64 * n)) as u32
        };
        if lut_val != expected || lut_val != pulse_dac_value(i) {
            return Err(format!(
                "PULSE_DAC_LUT idx={i} 不一致: lut={lut_val}, expected={expected}"
            ));
        }
    }

    for (i, &lut_val) in TND_DAC_LUT.iter().enumerate() {
        let expected = if i == 0 {
            0
        } else {
            let k = i as u64;
            ((16_367u64 * 65_536u64 * k) / (2_432_900u64 + 10_000u64 * k)) as u32
        };
        if lut_val != expected || lut_val != tnd_dac_value(i) {
            return Err(format!(
                "TND_DAC_LUT idx={i} 不一致: lut={lut_val}, expected={expected}"
            ));
        }
    }

    let cases: [(u8, u8, u8, u8, u8); 5] = [
        (0, 0, 0, 0, 0),
        (15, 15, 15, 15, 127),
        (10, 5, 7, 3, 64),
        (1, 0, 0, 0, 0),
        (0, 0, 15, 15, 127),
    ];
    for &(p1, p2, tri, noise, dmc) in &cases {
        let expected = pulse_dac_value((p1 as usize) + (p2 as usize)).saturating_add(
            tnd_dac_value((tri as usize) * 3 + (noise as usize) * 2 + (dmc as usize)),
        );
        let actual = mix_channels_integer(p1, p2, tri, noise, dmc);
        if actual != expected {
            return Err(format!(
                "mix_channels_integer({p1},{p2},{tri},{noise},{dmc}) 不一致: {actual} != {expected}"
            ));
        }
    }
    Ok(())
}
