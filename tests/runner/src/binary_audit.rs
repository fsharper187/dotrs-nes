use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use dotrs::System::Console;
use dotrs::System::IO::SliceCursor;

const FORBIDDEN_LINK_TOKENS: [&str; 9] = [
    "ws2_32",
    "secur32",
    "crypt32",
    "ncrypt",
    "bcrypt",
    "libssl",
    "libcrypto",
    "libpulse",
    "libasound",
];

const PE_MAGIC_PE32_PLUS: u16 = 0x020B;
const PE_DIR_IMPORT: usize = 1;
const PE_DIR_DELAY_IMPORT: usize = 13;
const MAX_IMPORT_ENTRIES: usize = 4_096;

const ELF_CLASS_64: u8 = 2;
const ELF_DATA_LE: u8 = 1;
const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
const DT_NULL: i64 = 0;
const DT_NEEDED: i64 = 1;
const DT_STRTAB: i64 = 5;
const DT_STRSZ: i64 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuditTargetKind {
    LinkProbeWindows,
    AppWindows,
    ElfDebianGlibc,
    ElfAlpineMusl,
    ElfAutoLinux,
}

#[derive(Clone, Copy)]
struct PeSection {
    virtual_size: u32,
    virtual_address: u32,
    size_of_raw_data: u32,
    pointer_to_raw_data: u32,
}

#[derive(Clone, Copy)]
struct ElfLoadSegment {
    vaddr: u64,
    offset: u64,
    filesz: u64,
}

fn rd_u16(cur: &mut SliceCursor<'_>, ctx: &str) -> Result<u16, String> {
    cur.read_u16_le().map_err(|_| format!("{ctx} 読み取り失敗"))
}

fn rd_u32(cur: &mut SliceCursor<'_>, ctx: &str) -> Result<u32, String> {
    cur.read_u32_le().map_err(|_| format!("{ctx} 読み取り失敗"))
}

fn rd_u64(cur: &mut SliceCursor<'_>, ctx: &str) -> Result<u64, String> {
    cur.read_u64_le().map_err(|_| format!("{ctx} 読み取り失敗"))
}

fn rd_i64(cur: &mut SliceCursor<'_>, ctx: &str) -> Result<i64, String> {
    cur.read_i64_le().map_err(|_| format!("{ctx} 読み取り失敗"))
}

fn seek_pos(cur: &mut SliceCursor<'_>, pos: usize, ctx: &str) -> Result<(), String> {
    cur.set_position(pos)
        .map_err(|_| format!("{ctx} が範囲外です"))
}

fn add_checked(a: usize, b: usize, ctx: &str) -> Result<usize, String> {
    a.checked_add(b).ok_or_else(|| format!("{ctx} 桁あふれ"))
}

fn entry_offset(base: usize, idx: usize, stride: usize, ctx: &str) -> Result<usize, String> {
    let delta = idx
        .checked_mul(stride)
        .ok_or_else(|| format!("{ctx} 桁あふれ"))?;
    add_checked(base, delta, ctx)
}

fn to_usize(val: u64, ctx: &str) -> Result<usize, String> {
    usize::try_from(val).map_err(|_| format!("{ctx} が範囲外です"))
}

fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() {
        return true;
    }
    if n.len() > h.len() {
        return false;
    }
    let limit = h.len().saturating_sub(n.len());
    let mut i = 0usize;
    while i <= limit {
        let end = i.saturating_add(n.len());
        if let Some(sub) = h.get(i..end)
            && sub.eq_ignore_ascii_case(n)
        {
            return true;
        }
        i = i.saturating_add(1);
    }
    false
}

fn push_unique(libs: &mut Vec<String>, name: &str) {
    if !name.is_empty() && !libs.iter().any(|existing| existing == name) {
        libs.push(String::from(name));
    }
}

fn read_c_string_ascii(slice: &[u8], offset: usize) -> Result<String, String> {
    let tail = slice
        .get(offset..)
        .ok_or_else(|| String::from("文字列オフセットが境界外です"))?;
    let nul_pos = tail
        .iter()
        .position(|&b| b == 0)
        .ok_or_else(|| String::from("NULL 終端文字列が見つかりません"))?;
    let raw = tail
        .get(..nul_pos)
        .ok_or_else(|| String::from("文字列スライス抽出に失敗しました"))?;
    let s =
        core::str::from_utf8(raw).map_err(|_| String::from("ライブラリ名が不正な UTF-8 です"))?;
    Ok(String::from(s))
}

fn rva_to_file_offset(sections: &[PeSection], rva: u32) -> Option<usize> {
    for sec in sections {
        let span = sec.virtual_size.max(sec.size_of_raw_data);
        let end = sec.virtual_address.checked_add(span)?;
        if rva >= sec.virtual_address && rva < end {
            let delta = rva.saturating_sub(sec.virtual_address);
            if delta < sec.size_of_raw_data {
                return sec
                    .pointer_to_raw_data
                    .checked_add(delta)
                    .map(|v| v as usize);
            }
        }
    }
    None
}

fn read_pe_data_dir(
    bytes: &[u8],
    data_dir_base: usize,
    dir_count: u32,
    index: usize,
) -> Result<Option<(u32, u32)>, String> {
    if index >= dir_count as usize {
        return Ok(None);
    }
    let off = entry_offset(data_dir_base, index, 8, "PE DataDirectory")?;
    let mut cur = SliceCursor::new(bytes);
    seek_pos(&mut cur, off, "PE DataDirectory")?;
    let rva = rd_u32(&mut cur, "PE DataDirectory RVA")?;
    let size = rd_u32(&mut cur, "PE DataDirectory Size")?;
    Ok(if rva == 0 || size == 0 {
        None
    } else {
        Some((rva, size))
    })
}

fn parse_pe_imports(bytes: &[u8]) -> Result<Vec<String>, String> {
    let mut cur = SliceCursor::new(bytes);
    seek_pos(&mut cur, 0x3C, "DOS ヘッダ")?;
    let pe_off = rd_u32(&mut cur, "e_lfanew")? as usize;

    seek_pos(&mut cur, pe_off, "PE ヘッダ位置")?;
    let sig = cur
        .read_exact_slice(4)
        .map_err(|_| String::from("PE シグネチャ読み取り失敗"))?;
    if sig != b"PE\0\0" {
        return Err(String::from("PE シグネチャが不正です"));
    }

    let _machine = rd_u16(&mut cur, "COFF machine")?;
    let num_sections = rd_u16(&mut cur, "COFF section 数")?;
    cur.skip(12)
        .map_err(|_| String::from("COFF ヘッダ読み取り失敗"))?;
    let size_of_opt = rd_u16(&mut cur, "COFF OptionalHeaderSize")? as usize;
    let _characteristics = rd_u16(&mut cur, "COFF characteristics")?;

    let opt_off = cur.position();
    let opt_magic = rd_u16(&mut cur, "PE OptionalHeader magic")?;
    if opt_magic != PE_MAGIC_PE32_PLUS {
        return Err(format!("PE32+ 以外の形式は未対応です: 0x{opt_magic:04X}"));
    }
    if size_of_opt < 112 {
        return Err(String::from("PE32+ OptionalHeader サイズが不足しています"));
    }

    seek_pos(
        &mut cur,
        add_checked(opt_off, 108, "PE ヘッダ")?,
        "PE NumberOfRvaAndSizes",
    )?;
    let dir_count = rd_u32(&mut cur, "PE NumberOfRvaAndSizes")?;
    let data_dir_base = add_checked(opt_off, 112, "PE ヘッダ")?;
    let section_base = add_checked(opt_off, size_of_opt, "PE セクションテーブル")?;

    let mut sections: Vec<PeSection> = Vec::with_capacity(num_sections as usize);
    for idx in 0..num_sections as usize {
        let off = entry_offset(section_base, idx, 40, "PE セクション位置")?;
        seek_pos(
            &mut cur,
            add_checked(off, 8, "PE セクション")?,
            "PE セクションヘッダ",
        )?;
        sections.push(PeSection {
            virtual_size: rd_u32(&mut cur, "PE virtual_size")?,
            virtual_address: rd_u32(&mut cur, "PE virtual_address")?,
            size_of_raw_data: rd_u32(&mut cur, "PE size_of_raw_data")?,
            pointer_to_raw_data: rd_u32(&mut cur, "PE pointer_to_raw_data")?,
        });
    }

    let mut libs: Vec<String> = Vec::new();
    if let Some((imp_rva, _)) = read_pe_data_dir(bytes, data_dir_base, dir_count, PE_DIR_IMPORT)? {
        let start = rva_to_file_offset(&sections, imp_rva)
            .ok_or_else(|| String::from("PE Import Table RVA 変換に失敗しました"))?;
        for idx in 0..MAX_IMPORT_ENTRIES {
            let off = entry_offset(start, idx, 20, "PE Import 位置")?;
            seek_pos(&mut cur, off, "PE Import Descriptor")?;
            let oft = rd_u32(&mut cur, "PE Import OFT")?;
            let tds = rd_u32(&mut cur, "PE Import TDS")?;
            let fwd = rd_u32(&mut cur, "PE Import Forwarder")?;
            let name_rva = rd_u32(&mut cur, "PE Import NameRVA")?;
            let ft = rd_u32(&mut cur, "PE Import FT")?;
            if oft == 0 && tds == 0 && fwd == 0 && name_rva == 0 && ft == 0 {
                break;
            }
            if name_rva != 0 {
                let name_off = rva_to_file_offset(&sections, name_rva)
                    .ok_or_else(|| String::from("PE Import DLL 名 RVA 変換失敗"))?;
                push_unique(&mut libs, &read_c_string_ascii(bytes, name_off)?);
            }
        }
    }

    if let Some((dimp_rva, _)) =
        read_pe_data_dir(bytes, data_dir_base, dir_count, PE_DIR_DELAY_IMPORT)?
    {
        let start = rva_to_file_offset(&sections, dimp_rva)
            .ok_or_else(|| String::from("PE DelayImport Table RVA 変換に失敗しました"))?;
        for idx in 0..MAX_IMPORT_ENTRIES {
            let off = entry_offset(start, idx, 32, "PE DelayImport 位置")?;
            seek_pos(&mut cur, off, "PE DelayImport Descriptor")?;
            let attrs = rd_u32(&mut cur, "PE DelayImport attrs")?;
            let dll_name_rva = rd_u32(&mut cur, "PE DelayImport NameRVA")?;
            let mod_handle = rd_u32(&mut cur, "PE DelayImport ModHandle")?;
            let iat = rd_u32(&mut cur, "PE DelayImport IAT")?;
            let int_rva = rd_u32(&mut cur, "PE DelayImport INT")?;
            let biat = rd_u32(&mut cur, "PE DelayImport BIAT")?;
            let uiat = rd_u32(&mut cur, "PE DelayImport UIAT")?;
            let tds = rd_u32(&mut cur, "PE DelayImport TDS")?;
            if attrs == 0
                && dll_name_rva == 0
                && mod_handle == 0
                && iat == 0
                && int_rva == 0
                && biat == 0
                && uiat == 0
                && tds == 0
            {
                break;
            }
            if (attrs & 1) != 0 && dll_name_rva != 0 {
                let name_off = rva_to_file_offset(&sections, dll_name_rva)
                    .ok_or_else(|| String::from("PE DelayImport DLL 名 RVA 変換失敗"))?;
                push_unique(&mut libs, &read_c_string_ascii(bytes, name_off)?);
            }
        }
    }
    Ok(libs)
}

fn elf_vaddr_to_offset(loads: &[ElfLoadSegment], vaddr: u64) -> Option<usize> {
    for seg in loads {
        let end = seg.vaddr.checked_add(seg.filesz)?;
        if vaddr >= seg.vaddr && vaddr < end {
            let delta = vaddr.saturating_sub(seg.vaddr);
            return usize::try_from(seg.offset.checked_add(delta)?).ok();
        }
    }
    None
}

fn parse_elf64_needed(bytes: &[u8]) -> Result<Vec<String>, String> {
    let mut cur = SliceCursor::new(bytes);
    let ei_class = bytes
        .get(4)
        .copied()
        .ok_or_else(|| String::from("ELF ヘッダが短すぎます"))?;
    let ei_data = bytes
        .get(5)
        .copied()
        .ok_or_else(|| String::from("ELF ヘッダが短すぎます"))?;
    if ei_class != ELF_CLASS_64 || ei_data != ELF_DATA_LE {
        return Err(format!(
            "未対応の ELF 形式です: class={ei_class}, data={ei_data}"
        ));
    }

    seek_pos(&mut cur, 0x20, "ELF e_phoff 位置")?;
    let e_phoff = rd_u64(&mut cur, "ELF e_phoff")?;
    seek_pos(&mut cur, 0x36, "ELF e_phentsize 位置")?;
    let e_phentsize = rd_u16(&mut cur, "ELF e_phentsize")? as usize;
    let e_phnum = rd_u16(&mut cur, "ELF e_phnum")? as usize;
    if e_phentsize < 56 {
        return Err(format!("ELF e_phentsize が小さすぎます: {e_phentsize}"));
    }

    let phoff_usize = to_usize(e_phoff, "ELF e_phoff")?;
    let mut loads: Vec<ElfLoadSegment> = Vec::new();
    let mut dynamic_seg: Option<(usize, usize)> = None;

    for idx in 0..e_phnum {
        let off = entry_offset(phoff_usize, idx, e_phentsize, "ELF ProgramHeader 位置")?;
        seek_pos(&mut cur, off, "ELF ProgramHeader")?;
        let p_type = rd_u32(&mut cur, "ELF p_type")?;
        let _p_flags = rd_u32(&mut cur, "ELF p_flags")?;
        let p_offset = rd_u64(&mut cur, "ELF p_offset")?;
        let p_vaddr = rd_u64(&mut cur, "ELF p_vaddr")?;
        let _p_paddr = rd_u64(&mut cur, "ELF p_paddr")?;
        let p_filesz = rd_u64(&mut cur, "ELF p_filesz")?;
        let _p_memsz = rd_u64(&mut cur, "ELF p_memsz")?;

        if p_type == PT_LOAD {
            loads.push(ElfLoadSegment {
                vaddr: p_vaddr,
                offset: p_offset,
                filesz: p_filesz,
            });
        } else if p_type == PT_DYNAMIC {
            dynamic_seg = Some((
                to_usize(p_offset, "ELF PT_DYNAMIC offset")?,
                to_usize(p_filesz, "ELF PT_DYNAMIC size")?,
            ));
        }
    }

    let Some((dyn_off, dyn_sz)) = dynamic_seg else {
        return Ok(Vec::new());
    };
    let mut strtab_vaddr: Option<u64> = None;
    let mut strtab_size: Option<u64> = None;
    let mut needed_offsets: Vec<u64> = Vec::new();

    for idx in 0..(dyn_sz / 16).min(MAX_IMPORT_ENTRIES) {
        let off = entry_offset(dyn_off, idx, 16, "ELF Dynamic 位置")?;
        seek_pos(&mut cur, off, "ELF Dynamic エントリ")?;
        let d_tag = rd_i64(&mut cur, "ELF d_tag")?;
        let d_val = rd_u64(&mut cur, "ELF d_val")?;
        match d_tag {
            DT_NULL => break,
            DT_NEEDED => needed_offsets.push(d_val),
            DT_STRTAB => strtab_vaddr = Some(d_val),
            DT_STRSZ => strtab_size = Some(d_val),
            _ => {}
        }
    }

    if needed_offsets.is_empty() {
        return Ok(Vec::new());
    }
    let strtab_addr =
        strtab_vaddr.ok_or_else(|| String::from("ELF DT_STRTAB が見つかりませんでした"))?;
    let strtab_off = elf_vaddr_to_offset(&loads, strtab_addr)
        .ok_or_else(|| String::from("ELF DT_STRTAB のオフセット変換に失敗しました"))?;
    let strtab_slice = match strtab_size {
        Some(sz) => {
            let end = add_checked(
                strtab_off,
                to_usize(sz, "ELF DT_STRSZ")?,
                "ELF DT_STRTAB 終端",
            )?;
            bytes
                .get(strtab_off..end)
                .ok_or_else(|| String::from("ELF DT_STRTAB がファイル境界外です"))?
        }
        None => bytes
            .get(strtab_off..)
            .ok_or_else(|| String::from("ELF DT_STRTAB がファイル境界外です"))?,
    };

    let mut libs: Vec<String> = Vec::new();
    for off_val in needed_offsets {
        let off = to_usize(off_val, "ELF DT_NEEDED オフセット")?;
        push_unique(&mut libs, &read_c_string_ascii(strtab_slice, off)?);
    }
    Ok(libs)
}

fn check_windows_libs(label: &str, libs: &[String], require_ole32: bool) -> Result<(), String> {
    let mut unexpected: Vec<String> = Vec::new();
    let mut has_ole32 = false;
    for lib in libs {
        if lib.eq_ignore_ascii_case("ole32.dll") {
            has_ole32 = true;
        } else if !lib.eq_ignore_ascii_case("kernel32.dll") {
            unexpected.push(lib.clone());
        }
    }
    if !unexpected.is_empty() {
        return Err(format!(
            "[{label}] 許可外 Windows DLL インポートが検出されました: {}",
            unexpected.join(", ")
        ));
    }
    if require_ole32 && !has_ole32 {
        return Err(format!(
            "[{label}] WASAPI COM 用の ole32.dll インポートが見つかりません（DCE 除去の疑い）"
        ));
    }
    let detail = if require_ole32 {
        "KERNEL32.dll / ole32.dll のみ（ole32.dll 必須確認）"
    } else {
        "{KERNEL32.dll, ole32.dll} 部分集合のみ"
    };
    Console::write_line(&format!(
        "[{label}] [PASS] Windows DLL 最小リンク監査: {detail}"
    ));
    Ok(())
}

fn check_elf_libs(
    label: &str,
    libs: &[String],
    target_kind: AuditTargetKind,
) -> Result<(), String> {
    let filtered: Vec<&String> = match target_kind {
        AuditTargetKind::ElfDebianGlibc | AuditTargetKind::ElfAutoLinux => libs
            .iter()
            .filter(|lib| !lib.starts_with("ld-linux"))
            .collect(),
        _ => libs.iter().collect(),
    };
    if filtered.is_empty() {
        return Err(format!(
            "[{label}] 監査対象の ELF NEEDED ライブラリが 0 件でした"
        ));
    }
    let mut unexpected: Vec<String> = Vec::new();
    for lib in &filtered {
        let allowed = match target_kind {
            AuditTargetKind::ElfDebianGlibc => lib.as_str() == "libc.so.6",
            AuditTargetKind::ElfAlpineMusl => lib.starts_with("libc.musl-"),
            AuditTargetKind::ElfAutoLinux => {
                lib.as_str() == "libc.so.6" || lib.starts_with("libc.musl-")
            }
            AuditTargetKind::LinkProbeWindows | AuditTargetKind::AppWindows => false,
        };
        if !allowed {
            unexpected.push((*lib).clone());
        }
    }
    if !unexpected.is_empty() {
        return Err(format!(
            "[{label}] 許可外 Linux NEEDED ライブラリが検出されました: {}",
            unexpected.join(", ")
        ));
    }
    let detail = match target_kind {
        AuditTargetKind::ElfDebianGlibc => "libc.so.6 のみ",
        AuditTargetKind::ElfAlpineMusl => "libc.musl-* のみ",
        AuditTargetKind::ElfAutoLinux => "標準 libc のみ",
        AuditTargetKind::LinkProbeWindows | AuditTargetKind::AppWindows => "",
    };
    Console::write_line(&format!(
        "[{label}] [PASS] Linux NEEDED 最小リンク監査: {detail}"
    ));
    Ok(())
}

/// バイナリバイト列を PE32+ / ELF64 として解析し、禁止 9 トークン非リンクとホワイトリストを検証します。
pub fn audit_binary_bytes(
    label: &str,
    bytes: &[u8],
    target_kind: AuditTargetKind,
) -> Result<Vec<String>, String> {
    let is_pe = bytes.starts_with(b"MZ");
    let is_elf = bytes.starts_with(b"\x7FELF");
    let libs = match (target_kind, is_pe, is_elf) {
        (AuditTargetKind::LinkProbeWindows | AuditTargetKind::AppWindows, true, _) => {
            parse_pe_imports(bytes)?
        }
        (
            AuditTargetKind::ElfDebianGlibc
            | AuditTargetKind::ElfAlpineMusl
            | AuditTargetKind::ElfAutoLinux,
            _,
            true,
        ) => parse_elf64_needed(bytes)?,
        _ => {
            return Err(format!(
                "[{label}] バイナリ形式が期待された種別 ({target_kind:?}) と一致しません"
            ));
        }
    };
    if libs.is_empty() {
        return Err(format!("[{label}] インポートライブラリが 0 件でした"));
    }

    let mut violations: Vec<String> = Vec::new();
    for lib in &libs {
        for &tok in &FORBIDDEN_LINK_TOKENS {
            if contains_ignore_ascii_case(lib, tok) {
                violations.push(format!("{lib} ({tok})"));
                break;
            }
        }
    }
    Console::write_line(&format!(
        "[{label}] インポート一覧 ({} 件): {}",
        libs.len(),
        libs.join(", ")
    ));
    if !violations.is_empty() {
        return Err(format!(
            "[{label}] 禁止ライブラリリンクが検出されました: {}",
            violations.join(", ")
        ));
    }

    match target_kind {
        AuditTargetKind::LinkProbeWindows => check_windows_libs(label, &libs, true)?,
        AuditTargetKind::AppWindows => check_windows_libs(label, &libs, false)?,
        AuditTargetKind::ElfDebianGlibc
        | AuditTargetKind::ElfAlpineMusl
        | AuditTargetKind::ElfAutoLinux => check_elf_libs(label, &libs, target_kind)?,
    }
    Console::write_line(&format!(
        "[{label}] [PASS] 禁止 9 ライブラリ非リンク監査: 0 件"
    ));
    Ok(libs)
}
