use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use dotrs::System::Diagnostics::{ProcessOutput, ProcessStartInfo, Stdio};
use dotrs::System::Environment;
use dotrs::System::IO::{File, PathBuf};

/// `dotrs-nes` 実行バイナリパスを 3 段フォールバックで解決します。
///
/// 探索順:
/// 1. `DOTRS_NES_BIN` 環境変数
/// 2. `CARGO_BIN_EXE_dotrs-nes` コンパイル時環境変数
/// 3. `Environment::current_exe()` の親・祖父ディレクトリ配下の実行ファイル
pub fn resolve_nes_binary_path() -> Result<PathBuf, String> {
    if let Some(raw) = Environment::get_var("DOTRS_NES_BIN") {
        let p = PathBuf::from(raw.as_str());
        if File::exists(&p) {
            return Ok(p);
        }
    }
    if let Some(raw) = option_env!("CARGO_BIN_EXE_dotrs-nes") {
        let p = PathBuf::from(raw);
        if File::exists(&p) {
            return Ok(p);
        }
    }
    let bin_name = if Environment::is_windows() {
        "dotrs-nes.exe"
    } else {
        "dotrs-nes"
    };
    if let Ok(exe) = Environment::current_exe()
        && let Some(dir) = exe.as_path().parent()
    {
        let direct = dir.join(bin_name);
        if File::exists(&direct) {
            return Ok(direct);
        }
        if let Some(parent) = dir.parent() {
            let sibling = parent.join(bin_name);
            if File::exists(&sibling) {
                return Ok(sibling);
            }
        }
    }
    Err(String::from("dotrs-nes バイナリパスを解決できませんでした"))
}

/// 指定引数で `dotrs-nes` を非対話サブプロセス実行します。
pub fn run_nes_bin(bin: &PathBuf, args: &[&str]) -> Result<ProcessOutput, String> {
    let mut psi = ProcessStartInfo::new(bin.as_str())
        .stdin(Stdio::Null)
        .stdout(Stdio::Piped)
        .stderr(Stdio::Piped)
        .create_no_window(true);
    for arg in args {
        psi = psi.arg(*arg);
    }
    psi.output()
        .map_err(|e| format!("サブプロセス起動に失敗しました: {e}"))
}

/// サブプロセス標準出力を UTF-8 文字列として取得します。
pub fn stdout_text(out: &ProcessOutput) -> Result<&str, String> {
    out.stdout_str()
        .map_err(|e| format!("stdout UTF-8 デコードに失敗しました: {e}"))
}

/// サブプロセス標準エラー出力を UTF-8 文字列として取得します。
pub fn stderr_text(out: &ProcessOutput) -> Result<&str, String> {
    out.stderr_str()
        .map_err(|e| format!("stderr UTF-8 デコードに失敗しました: {e}"))
}

/// 改行区切りの `key=value` 出力から指定キーの値を抽出します。
pub fn find_kv<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=')
            && k.trim() == key
        {
            return Some(v.trim());
        }
    }
    None
}

/// 空白区切りのインライン `key=value` 行から指定キーの値を抽出します。
pub fn find_inline_kv<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    for token in line.split_whitespace() {
        if let Some((k, v)) = token.split_once('=')
            && k == key
        {
            return Some(v);
        }
    }
    None
}

/// 指定バイトオフセットからリトルエンディアン `u16` を境界安全に読み取ります。
pub fn read_u16_le_at(bytes: &[u8], offset: usize) -> Option<u16> {
    let b0 = *bytes.get(offset)? as u16;
    let b1 = *bytes.get(offset.saturating_add(1))? as u16;
    Some(b0 | (b1 << 8))
}

/// 指定バイトオフセットからリトルエンディアン `u32` を境界安全に読み取ります。
pub fn read_u32_le_at(bytes: &[u8], offset: usize) -> Option<u32> {
    let b0 = *bytes.get(offset)? as u32;
    let b1 = *bytes.get(offset.saturating_add(1))? as u32;
    let b2 = *bytes.get(offset.saturating_add(2))? as u32;
    let b3 = *bytes.get(offset.saturating_add(3))? as u32;
    Some(b0 | (b1 << 8) | (b2 << 16) | (b3 << 24))
}

/// 256×240 PPM `P6` バイト列から指定座標の `(R, G, B)` を境界安全に読み取ります。
pub fn ppm_pixel_rgb(ppm: &[u8], x: usize, y: usize) -> Option<(u8, u8, u8)> {
    let header_len = 15usize;
    let idx = header_len.saturating_add(y.saturating_mul(256).saturating_add(x).saturating_mul(3));
    let r = *ppm.get(idx)?;
    let g = *ppm.get(idx.saturating_add(1))?;
    let b = *ppm.get(idx.saturating_add(2))?;
    Some((r, g, b))
}

/// 条件が偽の場合にエラー文字列を返します。
pub fn ensure(cond: bool, msg: &str) -> Result<(), String> {
    if cond { Ok(()) } else { Err(String::from(msg)) }
}

/// バイト列をファイルへ書き込みます。
pub fn write_file_checked(path: &PathBuf, data: &[u8]) -> Result<(), String> {
    File::write_all_bytes(path, data).map_err(|e| format!("ファイル書込失敗: {e}"))
}

/// ファイル全体を読み込みます。
pub fn read_file_checked(path: &PathBuf) -> Result<Vec<u8>, String> {
    File::read_all_bytes(path).map_err(|e| format!("ファイル読込失敗: {e}"))
}
