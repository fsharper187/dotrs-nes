use alloc::format;
use alloc::string::String;
use dotrs::System::Console;
use dotrs::System::Diagnostics::{ProcessOutput, ProcessStartInfo, Stdio};
use dotrs::System::IO::PathBuf;

// 自己ヒット回避のため旧称文字列はバイト配列から復元する
const LEGACY_NAME_BYTES: [u8; 12] = [
    0x64, 0x6f, 0x74, 0x72, 0x73, 0x2d, 0x66, 0x63, 0x2d, 0x63, 0x75, 0x69,
];

/// `--audio-verify 120` の決定論ダイジェスト出力です。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioVerifyDigest {
    pub crc32: String,
    pub xxhash64: String,
}

fn find_inline_kv<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    for token in line.split_whitespace() {
        if let Some((k, v)) = token.split_once('=')
            && k == key
        {
            return Some(v);
        }
    }
    None
}

fn legacy_name() -> Result<&'static str, String> {
    core::str::from_utf8(&LEGACY_NAME_BYTES)
        .map_err(|_| String::from("旧称バイト配列の UTF-8 変換に失敗しました"))
}

fn run_app_local(
    app_bin: &PathBuf,
    repo_root: &PathBuf,
    args: &[&str],
) -> Result<ProcessOutput, String> {
    let mut psi = ProcessStartInfo::new(app_bin.as_str())
        .working_dir(repo_root)
        .stdin(Stdio::Null)
        .stdout(Stdio::Piped)
        .stderr(Stdio::Piped)
        .create_no_window(true);
    for arg in args {
        psi = psi.arg(*arg);
    }
    psi.output()
        .map_err(|e| format!("dotrs-nes CLI スモーク起動失敗: {e}"))
}

/// `--audio-verify` の標準出力から `crc32` と `xxhash64` を厳密抽出します。
pub fn parse_audio_verify_digest(stdout: &str) -> Result<AudioVerifyDigest, String> {
    for raw_line in stdout.lines() {
        let line = raw_line.trim();
        if !line.contains("audio_verify=PASS") {
            continue;
        }
        let crc32 = find_inline_kv(line, "crc32")
            .ok_or_else(|| format!("--audio-verify 出力に crc32 がありません: {line}"))?;
        let xxhash64 = find_inline_kv(line, "xxhash64")
            .ok_or_else(|| format!("--audio-verify 出力に xxhash64 がありません: {line}"))?;
        if crc32.len() != 8 || !crc32.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("crc32 形式が不正です: {crc32}"));
        }
        if xxhash64.len() != 16 || !xxhash64.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("xxhash64 形式が不正です: {xxhash64}"));
        }
        return Ok(AudioVerifyDigest {
            crc32: String::from(crc32),
            xxhash64: String::from(xxhash64),
        });
    }
    Err(format!(
        "--audio-verify 出力に audio_verify=PASS 行がありません: {}",
        stdout.trim()
    ))
}

/// 4 つの CLI スモーク実行結果を共通検証し、音声ダイジェストを返します。
pub fn verify_cli_smoke_outputs(
    label: &str,
    ver_out: &ProcessOutput,
    help_out: &ProcessOutput,
    list_out: &ProcessOutput,
    verify_out: &ProcessOutput,
) -> Result<AudioVerifyDigest, String> {
    let legacy = legacy_name()?;

    if !ver_out.success() {
        return Err(format!(
            "[{label}] --version が異常終了しました (code={})",
            ver_out.exit_code()
        ));
    }
    let ver_txt = String::from_utf8_lossy(&ver_out.stdout);
    if !ver_txt.contains("dotrs-nes") || ver_txt.contains(legacy) {
        return Err(format!(
            "[{label}] --version 出力が不正です: {}",
            ver_txt.trim()
        ));
    }

    if !help_out.success() {
        return Err(format!(
            "[{label}] --help が異常終了しました (code={})",
            help_out.exit_code()
        ));
    }
    let help_txt = String::from_utf8_lossy(&help_out.stdout);
    if !help_txt.contains("dotrs-nes") || help_txt.contains(legacy) {
        return Err(format!("[{label}] --help 出力が不正です"));
    }

    if !list_out.success() {
        return Err(format!(
            "[{label}] --list-devices が異常終了しました (code={})",
            list_out.exit_code()
        ));
    }

    if !verify_out.success() {
        return Err(format!(
            "[{label}] --audio-verify 120 が異常終了しました (code={})",
            verify_out.exit_code()
        ));
    }
    let verify_txt = String::from_utf8_lossy(&verify_out.stdout);
    let digest = parse_audio_verify_digest(&verify_txt).map_err(|e| format!("[{label}] {e}"))?;
    Console::write_line(&format!(
        "[{label}] [PASS] CLI スモーク (--version/--help/--list-devices/--audio-verify 120): crc32={} xxhash64={}",
        digest.crc32, digest.xxhash64
    ));
    Ok(digest)
}

/// ローカル実行バイナリに対して 4 つの CLI スモーク検証を実行します。
pub fn verify_cli_smoke_local(
    label: &str,
    app_bin: &PathBuf,
    repo_root: &PathBuf,
) -> Result<AudioVerifyDigest, String> {
    let ver_out = run_app_local(app_bin, repo_root, &["--version"])?;
    let help_out = run_app_local(app_bin, repo_root, &["--help"])?;
    let list_out = run_app_local(app_bin, repo_root, &["--list-devices"])?;
    let verify_out = run_app_local(app_bin, repo_root, &["--audio-verify", "120"])?;
    verify_cli_smoke_outputs(label, &ver_out, &help_out, &list_out, &verify_out)
}

/// 全環境の `--audio-verify 120` ダイジェストが 1 ビット誤差なく完全一致しているか突合します。
pub fn verify_audio_digests_match(results: &[(String, AudioVerifyDigest)]) -> Result<(), String> {
    let Some((base_label, base)) = results.first() else {
        return Err(String::from("突合対象の音声ダイジェストが 0 件です"));
    };
    for (label, digest) in results.iter().skip(1) {
        if digest.crc32 != base.crc32 || digest.xxhash64 != base.xxhash64 {
            return Err(format!(
                "環境間で --audio-verify 120 ダイジェストが不一致です: {base_label}=({}, {}) != {label}=({}, {})",
                base.crc32, base.xxhash64, digest.crc32, digest.xxhash64
            ));
        }
    }
    Console::write_line(&format!(
        "[PASS] 全 {} 環境 0 ULP 音声ダイジェスト完全一致: crc32={} xxhash64={}",
        results.len(),
        base.crc32,
        base.xxhash64
    ));
    Ok(())
}
