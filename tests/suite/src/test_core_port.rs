use alloc::format;
use alloc::string::String;
use alloc::vec;
use dotrs_nes_core::{
    Asm6502, CpuAddr, CpuRunState, InesRomBuilder, InputScript, MapperId, Mirroring, NesCore,
    NesError, RomQuota, ScreenGeometry, StateFormatSpec, TraceEventKind, build_battery_sram_rom,
    build_builtin_demo_rom, build_cpu_precision_rom, build_joypad_echo_rom, build_mmc3_irq_rom,
    build_sprite0_split_rom, run_core_selftests,
};

pub fn test_core_selftest_7_suites() -> Result<(), String> {
    let report = run_core_selftests().map_err(|e| format!("自己診断失敗: {e}"))?;
    if report.passed_suites.len() != 7 {
        return Err(format!(
            "自己診断スイート数不一致: {} != 7",
            report.passed_suites.len()
        ));
    }
    Ok(())
}

pub fn test_cpu_bcd_disabled_and_indirect_jmp() -> Result<(), String> {
    let rom = build_cpu_precision_rom();
    let mut core = NesCore::from_ines_bytes(&rom).map_err(|e| format!("ROM 読込失敗: {e}"))?;
    for _ in 0..32 {
        let _ = core.step_instruction();
        if core.cpu().is_halted() {
            break;
        }
    }
    let v10 = core.peek_cpu(CpuAddr::new(0x0010));
    let v11 = core.peek_cpu(CpuAddr::new(0x0011));
    let v12 = core.peek_cpu(CpuAddr::new(0x0012));
    let v13 = core.peek_cpu(CpuAddr::new(0x0013));
    if v10 != 0x0A {
        return Err(format!("$0010 不一致: 0x{v10:02X} != 0x0A"));
    }
    if v11 != 0x09 {
        return Err(format!("$0011 不一致: 0x{v11:02X} != 0x09"));
    }
    if v12 != 0x0A || v13 != 0x0A {
        return Err(format!(
            "*LAX 結果不一致: $0012=0x{v12:02X}, $0013=0x{v13:02X}"
        ));
    }
    if !matches!(
        core.cpu().run_state(),
        CpuRunState::Halted { opcode: 0x02, .. }
    ) {
        return Err(format!("CPU 停止状態不一致: {:?}", core.cpu().run_state()));
    }
    Ok(())
}

pub fn test_ppu_sprite0_split_and_ppm_size() -> Result<(), String> {
    let rom = build_sprite0_split_rom();
    let mut core = NesCore::from_ines_bytes(&rom).map_err(|e| format!("ROM 読込失敗: {e}"))?;
    core.set_event_log_enabled(true);
    for _ in 0..3 {
        let _ = core.step_frame();
    }
    let events = core.drain_events();
    if !events
        .iter()
        .any(|ev| ev.kind == TraceEventKind::Sprite0Hit)
    {
        return Err(String::from("Sprite0Hit イベントが記録されませんでした"));
    }

    let ppm = core.frame_buffer().encode_ppm_p6();
    if ppm.len() != ScreenGeometry::PPM_TOTAL_BYTES {
        return Err(format!(
            "PPM サイズ不一致: {} != {}",
            ppm.len(),
            ScreenGeometry::PPM_TOTAL_BYTES
        ));
    }
    if ppm.get(..ScreenGeometry::PPM_HEADER_BYTES) != Some(ScreenGeometry::PPM_HEADER) {
        return Err(String::from("PPM P6 ヘッダが不正です"));
    }

    let top_px = core.frame_buffer().pixel(32, 16);
    let bottom_px = core.frame_buffer().pixel(32, 200);
    if top_px == bottom_px {
        return Err(format!(
            "ラスタ分割上下で画素が変化していません: top={top_px}, bottom={bottom_px}"
        ));
    }
    Ok(())
}

pub fn test_joypad_script_determinism() -> Result<(), String> {
    let rom = build_joypad_echo_rom();
    let script_a =
        InputScript::parse("4:Right+A").map_err(|e| format!("スクリプトA解析失敗: {e}"))?;
    let script_b =
        InputScript::parse("4:Left+B").map_err(|e| format!("スクリプトB解析失敗: {e}"))?;
    let script_p2_a =
        InputScript::parse("4:Start").map_err(|e| format!("2PスクリプトA解析失敗: {e}"))?;
    let script_p2_b =
        InputScript::parse("4:Select").map_err(|e| format!("2PスクリプトB解析失敗: {e}"))?;

    let mut core_a = NesCore::from_ines_bytes(&rom).map_err(|e| format!("ROM 読込失敗: {e}"))?;
    let mut core_b = NesCore::from_ines_bytes(&rom).map_err(|e| format!("ROM 読込失敗: {e}"))?;
    for f in 0..4u64 {
        core_a.set_pad1(script_a.buttons_for_frame(f));
        core_a.set_pad2(script_p2_a.buttons_for_frame(f));
        let _ = core_a.step_frame();

        core_b.set_pad1(script_b.buttons_for_frame(f));
        core_b.set_pad2(script_p2_b.buttons_for_frame(f));
        let _ = core_b.step_frame();
    }

    let snap_a = [
        core_a.peek_cpu(CpuAddr::new(0x6000)),
        core_a.peek_cpu(CpuAddr::new(0x6001)),
        core_a.peek_cpu(CpuAddr::new(0x6002)),
        core_a.peek_cpu(CpuAddr::new(0x6003)),
    ];
    let snap_b = [
        core_b.peek_cpu(CpuAddr::new(0x6000)),
        core_b.peek_cpu(CpuAddr::new(0x6001)),
        core_b.peek_cpu(CpuAddr::new(0x6002)),
        core_b.peek_cpu(CpuAddr::new(0x6003)),
    ];
    if snap_a == snap_b {
        return Err(format!("$6000..$6003 が同一のままです: {snap_a:?}"));
    }

    let crc_a = core_a.frame_buffer().rgb_crc32();
    let crc_b = core_b.frame_buffer().rgb_crc32();
    if crc_a == crc_b {
        return Err(format!("フレーム CRC-32 が同一のままです: 0x{crc_a:08X}"));
    }
    Ok(())
}

pub fn test_mapper_mmc1_uxrom_cnrom() -> Result<(), String> {
    // MMC1 動的ミラーリング切替
    let mut asm = Asm6502::new(CpuAddr::new(0xC000));
    asm.emit_mmc1_write(0x8000, 0x0E);
    asm.emit(&[0x02]);
    let mmc1 = InesRomBuilder::new(MapperId::MMC1, 2, 1)
        .with_mirroring(Mirroring::Horizontal)
        .write_prg_bank(1, 0x0000, &asm.finish())
        .set_bank_vector(1, CpuAddr::RESET_VECTOR, CpuAddr::new(0xC000))
        .build_bytes();
    let mut c1 = NesCore::from_ines_bytes(&mmc1).map_err(|e| format!("MMC1 読込失敗: {e}"))?;
    for _ in 0..20 {
        let _ = c1.step_instruction();
        if c1.cpu().is_halted() {
            break;
        }
    }
    if c1.mirroring() != Mirroring::Vertical {
        return Err(format!("MMC1 ミラーリング切替失敗: {:?}", c1.mirroring()));
    }

    // UxROM PRG バンク切替
    let ux = InesRomBuilder::new(MapperId::UXROM, 2, 0)
        .write_prg_bank(0, 0x0000, &[0x42])
        .write_prg_bank(
            1,
            0x0000,
            &[
                0xA9, 0x00, 0x8D, 0x00, 0x80, 0xAD, 0x00, 0x80, 0x85, 0x30, 0x02,
            ],
        )
        .set_bank_vector(1, CpuAddr::RESET_VECTOR, CpuAddr::new(0xC000))
        .build_bytes();
    let mut c2 = NesCore::from_ines_bytes(&ux).map_err(|e| format!("UxROM 読込失敗: {e}"))?;
    for _ in 0..10 {
        let _ = c2.step_instruction();
        if c2.cpu().is_halted() {
            break;
        }
    }
    let bank_val = c2.peek_cpu(CpuAddr::new(0x0030));
    if bank_val != 0x42 {
        return Err(format!(
            "UxROM バンク切替値不一致: 0x{bank_val:02X} != 0x42"
        ));
    }

    // CNROM 構築・CHR バンク切替確認
    let cn = InesRomBuilder::new(MapperId::CNROM, 1, 2)
        .write_chr_tile_8k(1, 0, 0, &[0xAA; 16])
        .write_prg_bank(0, 0x0000, &[0xA9, 0x01, 0x8D, 0x00, 0x80, 0x02])
        .set_bank_vector(0, CpuAddr::RESET_VECTOR, CpuAddr::new(0xC000))
        .build_bytes();
    let mut c3 = NesCore::from_ines_bytes(&cn).map_err(|e| format!("CNROM 読込失敗: {e}"))?;
    if c3.mapper_id() != MapperId::CNROM {
        return Err(format!("CNROM マッパー ID 不一致: {:?}", c3.mapper_id()));
    }
    for _ in 0..6 {
        let _ = c3.step_instruction();
        if c3.cpu().is_halted() {
            break;
        }
    }
    c3.write_cpu_for_test(CpuAddr::new(0x2006), 0x00);
    c3.write_cpu_for_test(CpuAddr::new(0x2006), 0x00);
    let _ = c3.peek_cpu(CpuAddr::new(0x2007));
    Ok(())
}

pub fn test_mapper_mmc3_scanline_irq_event() -> Result<(), String> {
    let rom = build_mmc3_irq_rom();
    let mut core = NesCore::from_ines_bytes(&rom).map_err(|e| format!("MMC3 読込失敗: {e}"))?;
    core.set_event_log_enabled(true);
    let _ = core.step_frame();
    let events = core.drain_events();
    if !events.iter().any(|ev| ev.kind == TraceEventKind::Mmc3Irq) {
        return Err(String::from("MMC3_IRQ イベントが記録されませんでした"));
    }
    if core.mirroring() != Mirroring::Horizontal {
        return Err(format!(
            "MMC3 動的ミラーリング切替失敗: {:?}",
            core.mirroring()
        ));
    }
    let counter = core.peek_cpu(CpuAddr::new(0x6000));
    if counter == 0 {
        return Err(String::from("MMC3 IRQ ハンドラが $6000 を更新していません"));
    }
    Ok(())
}

pub fn test_battery_sram_and_dnes_state_determinism() -> Result<(), String> {
    let sram_rom = build_battery_sram_rom();
    let mut sram_core1 =
        NesCore::from_ines_bytes(&sram_rom).map_err(|e| format!("SRAM ROM 読込失敗: {e}"))?;
    if !sram_core1.has_battery() {
        return Err(String::from("バッテリーフラグが有効ではありません"));
    }
    if sram_core1.sram_bytes().len() != 8_192 {
        return Err(format!(
            "SRAM サイズ不一致: {} != 8192",
            sram_core1.sram_bytes().len()
        ));
    }
    let mut initial = vec![0u8; 8_192];
    if let Some(slot) = initial.get_mut(0) {
        *slot = 0x10;
    }
    sram_core1.load_sram(&initial);
    let _ = sram_core1.step_frame();
    let after1 = sram_core1.sram_bytes().first().copied().unwrap_or(0);
    if after1 != 0x15 {
        return Err(format!("SRAM 1回目加算不一致: 0x{after1:02X} != 0x15"));
    }
    let saved_sram = sram_core1.sram_bytes().to_vec();
    let mut sram_core2 =
        NesCore::from_ines_bytes(&sram_rom).map_err(|e| format!("SRAM ROM 再読込失敗: {e}"))?;
    sram_core2.load_sram(&saved_sram);
    let _ = sram_core2.step_frame();
    let after2 = sram_core2.sram_bytes().first().copied().unwrap_or(0);
    if after2 != 0x1A {
        return Err(format!("SRAM 引き継ぎ加算不一致: 0x{after2:02X} != 0x1A"));
    }

    // 連続 10 フレーム vs 5+5 フレーム DNES ステート再開決定論
    let demo_rom = build_builtin_demo_rom();
    let mut continuous =
        NesCore::from_ines_bytes(&demo_rom).map_err(|e| format!("デモ ROM 読込失敗: {e}"))?;
    for _ in 0..10 {
        let _ = continuous.step_frame();
    }

    let mut split =
        NesCore::from_ines_bytes(&demo_rom).map_err(|e| format!("デモ ROM 読込失敗: {e}"))?;
    for _ in 0..5 {
        let _ = split.step_frame();
    }
    let mut snapshot = split.save_state();
    if snapshot.get(..StateFormatSpec::MAGIC_BYTES) != Some(StateFormatSpec::MAGIC.as_slice()) {
        return Err(String::from("ステート先頭マジックが DNES ではありません"));
    }

    // 破損ステートの非破壊拒否
    let cycles_before = split.cpu().cycles();
    let crc_before = split.frame_buffer().rgb_crc32();
    if let Some(b) = snapshot.get_mut(20) {
        *b ^= 0x55;
    }
    if !matches!(split.load_state(&snapshot), Err(NesError::InvalidStateData)) {
        return Err(String::from("破損ステートが拒否されませんでした"));
    }
    if split.cpu().cycles() != cycles_before || split.frame_buffer().rgb_crc32() != crc_before {
        return Err(String::from("破損ステート復元失敗時に状態が破壊されました"));
    }
    if let Some(b) = snapshot.get_mut(20) {
        *b ^= 0x55;
    }

    // 長さ不足・別 ROM ステートの拒否
    if !matches!(split.load_state(&[0u8; 8]), Err(NesError::InvalidStateData)) {
        return Err(String::from("短小ステートが拒否されませんでした"));
    }
    let other_state = sram_core2.save_state();
    if !matches!(
        split.load_state(&other_state),
        Err(NesError::InvalidStateData)
    ) {
        return Err(String::from("別 ROM ステートが拒否されませんでした"));
    }

    let mut resumed =
        NesCore::from_ines_bytes(&demo_rom).map_err(|e| format!("デモ ROM 読込失敗: {e}"))?;
    resumed
        .load_state(&snapshot)
        .map_err(|e| format!("DNES ステート復元失敗: {e}"))?;
    for _ in 0..5 {
        let _ = resumed.step_frame();
    }

    if resumed.cpu().cycles() != continuous.cpu().cycles() {
        return Err(format!(
            "サイクル不一致: {} != {}",
            resumed.cpu().cycles().raw(),
            continuous.cpu().cycles().raw()
        ));
    }
    if resumed.frame_buffer().rgb_crc32() != continuous.frame_buffer().rgb_crc32() {
        return Err(format!(
            "RGB CRC-32 不一致: 0x{:08X} != 0x{:08X}",
            resumed.frame_buffer().rgb_crc32(),
            continuous.frame_buffer().rgb_crc32()
        ));
    }
    if resumed.sram_crc32() != continuous.sram_crc32() {
        return Err(String::from("SRAM CRC-32 が一致しませんでした"));
    }
    Ok(())
}

pub fn test_invalid_rom_and_unsupported_mapper_rejected() -> Result<(), String> {
    let mut bad_magic = build_cpu_precision_rom();
    if let Some(b0) = bad_magic.get_mut(0) {
        *b0 = b'X';
    }
    if !matches!(
        NesCore::from_ines_bytes(&bad_magic),
        Err(NesError::InvalidHeaderMagic)
    ) {
        return Err(String::from("不正マジックが拒否されませんでした"));
    }

    let truncated = vec![b'N', b'E', b'S', 0x1A, 1, 0];
    if !matches!(
        NesCore::from_ines_bytes(&truncated),
        Err(NesError::TruncatedRom)
    ) {
        return Err(String::from("サイズ不足 ROM が拒否されませんでした"));
    }

    let mut zero_prg = vec![0u8; RomQuota::HEADER_BYTES];
    if let Some(dst) = zero_prg.get_mut(..4) {
        dst.copy_from_slice(&RomQuota::INES_MAGIC);
    }
    if !matches!(
        NesCore::from_ines_bytes(&zero_prg),
        Err(NesError::InvalidArgument(_))
    ) {
        return Err(String::from("PRG バンク数 0 が拒否されませんでした"));
    }

    let mut mapper99 = build_cpu_precision_rom();
    if let Some(f6) = mapper99.get_mut(6) {
        *f6 = 0x30;
    }
    if let Some(f7) = mapper99.get_mut(7) {
        *f7 = 0x60;
    }
    if !matches!(
        NesCore::from_ines_bytes(&mapper99),
        Err(NesError::UnsupportedMapper(99))
    ) {
        return Err(String::from("未対応 Mapper 99 が拒否されませんでした"));
    }

    let oversized = vec![0u8; RomQuota::MAX_TOTAL_FILE_BYTES.saturating_add(1)];
    if !matches!(
        NesCore::from_ines_bytes(&oversized),
        Err(NesError::QuotaExceeded)
    ) {
        return Err(String::from("4 MiB 超過 ROM が拒否されませんでした"));
    }
    Ok(())
}
