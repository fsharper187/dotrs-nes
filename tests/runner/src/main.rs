#![no_std]
#![no_main]
#![forbid(unsafe_code)]
#![allow(non_snake_case)]
#![windows_subsystem = "console"]

extern crate alloc;

mod audit;
mod binary_audit;
mod cli_smoke;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use binary_audit::AuditTargetKind;
use cli_smoke::AudioVerifyDigest;
use dotrs::System::Console;
use dotrs::System::Diagnostics::{ProcessOutput, ProcessStartInfo, Stdio, Stopwatch};
use dotrs::System::Environment;
use dotrs::System::IO::{Directory, File, Path, PathBuf};

const MAX_LIB_BUILD_MS: i64 = 5_000;
const DEFAULT_DEBIAN_DISTRO: &str = "dotrs-debian";
const DEFAULT_DEBIAN_TARGET: &str = "/home/dotrs/.cache/dotrs-nes-target";
const DEFAULT_ALPINE_DISTRO: &str = "dotrs-alpine";
const DEFAULT_ALPINE_TARGET: &str = "/home/dotrs/.cache/dotrs-nes-musl-target";

struct EnvMetrics {
    label: String,
    phase1_ms: i64,
    phase2_ms: i64,
    phase3_ms: i64,
    pass_count: usize,
    probe_libs: Vec<String>,
    app_libs: Vec<String>,
    audio_digest: AudioVerifyDigest,
}

struct WslConfig {
    primary_distro: String,
    musl_distro: String,
    debian_target_dir: String,
    alpine_target_dir: String,
}

fn format_secs(ms: i64) -> String {
    let safe = if ms < 0 { 0 } else { ms };
    format!("{}.{:03}", safe / 1000, safe % 1000)
}

fn windows_path_to_wsl(win_path: &str) -> String {
    let clean = win_path.strip_prefix("\\\\?\\").unwrap_or(win_path);
    let mut chars = clean.chars();
    if let (Some(drive), Some(':')) = (chars.next(), chars.next())
        && drive.is_ascii_alphabetic()
    {
        let rest = chars
            .as_str()
            .trim_start_matches(['\\', '/'])
            .replace('\\', "/");
        let lower = drive.to_ascii_lowercase();
        if rest.is_empty() {
            return format!("/mnt/{lower}");
        }
        return format!("/mnt/{lower}/{rest}");
    }
    clean.replace('\\', "/")
}

fn shell_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

fn parse_json_string(src: &str, start_quote: usize) -> Option<(String, usize)> {
    let rest = src.get(start_quote..)?;
    let mut chars = rest.char_indices();
    if chars.next()?.1 != '"' {
        return None;
    }
    let mut out = String::new();
    while let Some((off, ch)) = chars.next() {
        match ch {
            '"' => return Some((out, start_quote.saturating_add(off).saturating_add(1))),
            '\\' => {
                let (_, esc) = chars.next()?;
                match esc {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    other => out.push(other),
                }
            }
            c => out.push(c),
        }
    }
    None
}

fn extract_json_string_field(src: &str, key: &str) -> Option<String> {
    let marker = format!("\"{key}\"");
    let key_pos = src.find(&marker)?;
    let after_key = key_pos.saturating_add(marker.len());
    let rest = src.get(after_key..)?;
    let colon_rel = rest.find(':')?;
    let val_area = rest.get(colon_rel.saturating_add(1)..)?;
    let quote_rel = val_area.find('"')?;
    let abs_quote = after_key
        .saturating_add(colon_rel)
        .saturating_add(1)
        .saturating_add(quote_rel);
    parse_json_string(src, abs_quote).map(|(v, _)| v)
}

fn load_wsl_config(repo_root: &PathBuf) -> WslConfig {
    let mut cfg = WslConfig {
        primary_distro: String::from(DEFAULT_DEBIAN_DISTRO),
        musl_distro: String::from(DEFAULT_ALPINE_DISTRO),
        debian_target_dir: String::from(DEFAULT_DEBIAN_TARGET),
        alpine_target_dir: String::from(DEFAULT_ALPINE_TARGET),
    };
    let env_path = repo_root.join("../dotrs/target/wsl-env.json");
    if let Ok(raw) = File::read_all_text(&env_path) {
        if let Some(p) = extract_json_string_field(&raw, "primary_distro")
            && !p.is_empty()
        {
            cfg.primary_distro = p;
        }
        if let Some(m) = extract_json_string_field(&raw, "musl_distro")
            && !m.is_empty()
        {
            cfg.musl_distro = m;
        }
    }
    cfg
}

fn search_repo_root(start: Path<'_>) -> Option<PathBuf> {
    let mut cur: Option<Path<'_>> = Some(start);
    for _ in 0..8 {
        let p = cur?;
        let manifest = p.join("Cargo.toml");
        let core_dir = p.join("crates").join("dotrs-nes-core");
        if File::exists(&manifest) && Directory::exists(&core_dir) {
            return Some(p.to_path_buf());
        }
        cur = p.parent();
    }
    None
}

fn resolve_repo_root() -> Result<PathBuf, String> {
    if let Ok(cwd) = Environment::current_dir()
        && let Some(found) = search_repo_root(cwd.as_path())
    {
        return Ok(found);
    }
    if let Ok(exe) = Environment::current_exe()
        && let Some(found) = search_repo_root(exe.as_path())
    {
        return Ok(found);
    }
    Err(String::from(
        "dotrs-nes リポジトリルートを特定できませんでした",
    ))
}

fn verify_suite_output(label: &str, out: &ProcessOutput) -> Result<usize, String> {
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    Console::write(&stdout);
    if !out.success() {
        return Err(format!(
            "[{label}] テストスイートが異常終了しました (code={})\nstderr: {}",
            out.exit_code(),
            stderr.trim()
        ));
    }
    if stdout.lines().any(|line| line.starts_with("FAIL:")) {
        return Err(format!("[{label}] FAIL 項目が検出されました"));
    }
    let pass_count = stdout
        .lines()
        .filter(|line| line.starts_with("PASS:"))
        .count();
    if pass_count == 0 {
        return Err(format!("[{label}] PASS 出力が 0 件でした"));
    }
    Ok(pass_count)
}

fn run_local_env(label: &str, repo_root: &PathBuf, is_windows: bool) -> Result<EnvMetrics, String> {
    Console::write_line(&format!("\n=== [{label}] ビルド・テスト・非リンク監査 ==="));

    let sw1 = Stopwatch::start_new();
    let p1 = ProcessStartInfo::new("cargo")
        .arg("build")
        .arg("-p")
        .arg("dotrs-nes-core")
        .arg("-p")
        .arg("dotrs-nes")
        .arg("-p")
        .arg("dotrs-nes-link-probe")
        .working_dir(repo_root)
        .stdin(Stdio::Null)
        .stdout(Stdio::Piped)
        .stderr(Stdio::Piped)
        .create_no_window(true)
        .output()
        .map_err(|e| format!("[{label}] Phase 1 cargo build 起動失敗: {e}"))?;
    let phase1_ms = sw1.elapsed_millis();
    if !p1.success() {
        return Err(format!(
            "[{label}] Phase 1 ビルド失敗:\n{}",
            String::from_utf8_lossy(&p1.stderr)
        ));
    }
    Console::write_line(&format!(
        "[{label}] Phase 1 (core + app + link-probe): {} 秒 (上限 5.000 秒)",
        format_secs(phase1_ms)
    ));
    if phase1_ms > MAX_LIB_BUILD_MS {
        return Err(format!(
            "[{label}] Phase 1 ビルド秒数が上限 5.000 秒を超過しました: {} 秒",
            format_secs(phase1_ms)
        ));
    }

    let sw2 = Stopwatch::start_new();
    let p2 = ProcessStartInfo::new("cargo")
        .arg("build")
        .arg("--bin")
        .arg("dotrs-nes-suite")
        .arg("-p")
        .arg("dotrs-nes-suite")
        .working_dir(repo_root)
        .stdin(Stdio::Null)
        .stdout(Stdio::Piped)
        .stderr(Stdio::Piped)
        .create_no_window(true)
        .output()
        .map_err(|e| format!("[{label}] Phase 2 cargo build 起動失敗: {e}"))?;
    let phase2_ms = sw2.elapsed_millis();
    if !p2.success() {
        return Err(format!(
            "[{label}] Phase 2 ビルド失敗:\n{}",
            String::from_utf8_lossy(&p2.stderr)
        ));
    }
    Console::write_line(&format!(
        "[{label}] Phase 2 (suite build): {} 秒",
        format_secs(phase2_ms)
    ));

    let target_base = match Environment::get_var("CARGO_TARGET_DIR") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => repo_root.join("target"),
    };
    let (suite_bin, app_bin, probe_bin, probe_kind, app_kind) = if is_windows {
        (
            target_base.join("debug").join("dotrs-nes-suite.exe"),
            target_base.join("debug").join("dotrs-nes.exe"),
            target_base.join("debug").join("dotrs_nes_link_probe.dll"),
            AuditTargetKind::LinkProbeWindows,
            AuditTargetKind::AppWindows,
        )
    } else {
        (
            target_base.join("debug").join("dotrs-nes-suite"),
            target_base.join("debug").join("dotrs-nes"),
            target_base.join("debug").join("libdotrs_nes_link_probe.so"),
            AuditTargetKind::ElfAutoLinux,
            AuditTargetKind::ElfAutoLinux,
        )
    };

    let sw3 = Stopwatch::start_new();
    let p3 = ProcessStartInfo::new(suite_bin.as_str())
        .working_dir(repo_root)
        .env("DOTRS_NES_BIN", app_bin.as_str())
        .stdin(Stdio::Null)
        .stdout(Stdio::Piped)
        .stderr(Stdio::Piped)
        .create_no_window(true)
        .output()
        .map_err(|e| format!("[{label}] Phase 3 suite 実行失敗: {e}"))?;
    let phase3_ms = sw3.elapsed_millis();
    let pass_count = verify_suite_output(label, &p3)?;
    Console::write_line(&format!(
        "[{label}] Phase 3 (suite run): {} 秒 ({pass_count} 件 PASS)",
        format_secs(phase3_ms)
    ));

    let probe_bytes = File::read_all_bytes(&probe_bin)
        .map_err(|e| format!("[{label}] link-probe バイナリ読み取り失敗: {e}"))?;
    let probe_libs = binary_audit::audit_binary_bytes(
        &format!("{label} / link-probe"),
        &probe_bytes,
        probe_kind,
    )?;

    let app_bytes = File::read_all_bytes(&app_bin)
        .map_err(|e| format!("[{label}] dotrs-nes バイナリ読み取り失敗: {e}"))?;
    let app_libs =
        binary_audit::audit_binary_bytes(&format!("{label} / dotrs-nes"), &app_bytes, app_kind)?;
    let audio_digest = cli_smoke::verify_cli_smoke_local(label, &app_bin, repo_root)?;

    Ok(EnvMetrics {
        label: String::from(label),
        phase1_ms,
        phase2_ms,
        phase3_ms,
        pass_count,
        probe_libs,
        app_libs,
        audio_digest,
    })
}

fn wsl_run_sh(distro: &str, script: &str) -> Result<ProcessOutput, String> {
    ProcessStartInfo::new("wsl.exe")
        .env("WSL_UTF8", "1")
        .arg("-d")
        .arg(distro)
        .arg("--")
        .arg("sh")
        .arg("-lc")
        .arg(script)
        .stdin(Stdio::Null)
        .stdout(Stdio::Piped)
        .stderr(Stdio::Piped)
        .create_no_window(true)
        .output()
        .map_err(|e| format!("wsl.exe '{distro}' 実行失敗: {e}"))
}

/// バイナリ生バイト列取得のため `WSL_UTF8` を設定せずに実行する。
fn wsl_read_binary_bytes(distro: &str, remote_path: &str) -> Result<Vec<u8>, String> {
    let q_path = shell_single_quote(remote_path);
    let out = ProcessStartInfo::new("wsl.exe")
        .arg("-d")
        .arg(distro)
        .arg("--")
        .arg("sh")
        .arg("-c")
        .arg(format!("cat {q_path}"))
        .stdin(Stdio::Null)
        .stdout(Stdio::Piped)
        .stderr(Stdio::Piped)
        .create_no_window(true)
        .output()
        .map_err(|e| format!("wsl.exe '{distro}' バイナリ取得失敗: {e}"))?;
    if !out.success() {
        return Err(format!(
            "wsl.exe '{distro}' cat '{remote_path}' 失敗: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(out.stdout)
}

fn run_wsl_env(
    distro: &str,
    label: &str,
    repo_root: &PathBuf,
    target_dir: &str,
    elf_kind: AuditTargetKind,
) -> Result<EnvMetrics, String> {
    Console::write_line(&format!("\n=== [{label}] ビルド・テスト・非リンク監査 ==="));
    let warmup = wsl_run_sh(distro, "true")?;
    if !warmup.success() {
        return Err(format!(
            "[{label}] WSL ディストロ '{distro}' の起動に失敗しました: {}",
            String::from_utf8_lossy(&warmup.stderr)
        ));
    }

    let ws_wsl = windows_path_to_wsl(repo_root.as_str());
    let q_ws = shell_single_quote(&ws_wsl);
    let q_target = shell_single_quote(target_dir);

    let p1_script = format!(
        "export PATH=\"$HOME/.cargo/bin:/usr/local/bin:$PATH\" && cd {q_ws} && CARGO_TARGET_DIR={q_target} cargo build -p dotrs-nes-core -p dotrs-nes -p dotrs-nes-link-probe"
    );
    let sw1 = Stopwatch::start_new();
    let p1 = wsl_run_sh(distro, &p1_script)?;
    let phase1_ms = sw1.elapsed_millis();
    if !p1.success() {
        return Err(format!(
            "[{label}] Phase 1 ビルド失敗:\n{}",
            String::from_utf8_lossy(&p1.stderr)
        ));
    }
    Console::write_line(&format!(
        "[{label}] Phase 1 (core + app + link-probe): {} 秒 (上限 5.000 秒)",
        format_secs(phase1_ms)
    ));
    if phase1_ms > MAX_LIB_BUILD_MS {
        return Err(format!(
            "[{label}] Phase 1 ビルド秒数が上限 5.000 秒を超過しました: {} 秒",
            format_secs(phase1_ms)
        ));
    }

    let p2_script = format!(
        "export PATH=\"$HOME/.cargo/bin:/usr/local/bin:$PATH\" && cd {q_ws} && CARGO_TARGET_DIR={q_target} cargo build --bin dotrs-nes-suite -p dotrs-nes-suite"
    );
    let sw2 = Stopwatch::start_new();
    let p2 = wsl_run_sh(distro, &p2_script)?;
    let phase2_ms = sw2.elapsed_millis();
    if !p2.success() {
        return Err(format!(
            "[{label}] Phase 2 ビルド失敗:\n{}",
            String::from_utf8_lossy(&p2.stderr)
        ));
    }
    Console::write_line(&format!(
        "[{label}] Phase 2 (suite build): {} 秒",
        format_secs(phase2_ms)
    ));

    let base_dir = target_dir.trim_end_matches('/');
    let suite_bin = format!("{base_dir}/debug/dotrs-nes-suite");
    let app_bin = format!("{base_dir}/debug/dotrs-nes");
    let probe_so = format!("{base_dir}/debug/libdotrs_nes_link_probe.so");
    let q_suite = shell_single_quote(&suite_bin);
    let q_app = shell_single_quote(&app_bin);

    let sw3 = Stopwatch::start_new();
    let p3 = wsl_run_sh(distro, &format!("DOTRS_NES_BIN={q_app} exec {q_suite}"))?;
    let phase3_ms = sw3.elapsed_millis();
    let pass_count = verify_suite_output(label, &p3)?;
    Console::write_line(&format!(
        "[{label}] Phase 3 (suite run): {} 秒 ({pass_count} 件 PASS)",
        format_secs(phase3_ms)
    ));

    let probe_bytes = wsl_read_binary_bytes(distro, &probe_so)?;
    let probe_libs =
        binary_audit::audit_binary_bytes(&format!("{label} / link-probe"), &probe_bytes, elf_kind)?;

    let app_bytes = wsl_read_binary_bytes(distro, &app_bin)?;
    let app_libs =
        binary_audit::audit_binary_bytes(&format!("{label} / dotrs-nes"), &app_bytes, elf_kind)?;

    let ver_out = wsl_run_sh(distro, &format!("exec {q_app} --version"))?;
    let help_out = wsl_run_sh(distro, &format!("exec {q_app} --help"))?;
    let list_out = wsl_run_sh(distro, &format!("exec {q_app} --list-devices"))?;
    let verify_out = wsl_run_sh(distro, &format!("exec {q_app} --audio-verify 120"))?;
    let audio_digest =
        cli_smoke::verify_cli_smoke_outputs(label, &ver_out, &help_out, &list_out, &verify_out)?;

    Ok(EnvMetrics {
        label: String::from(label),
        phase1_ms,
        phase2_ms,
        phase3_ms,
        pass_count,
        probe_libs,
        app_libs,
        audio_digest,
    })
}

fn print_summary(results: &[EnvMetrics], audit_summary: &audit::SourceAuditSummary) {
    Console::write_line("\n=== 全環境検証・監査サマリー ===");
    for r in results {
        Console::write_line(&format!(
            "  [PASS] {} ({} 件) | P1: {}s | P2: {}s | P3: {}s | probe: {} 件 / app: {} 件 | crc32={} xxhash64={}",
            r.label,
            r.pass_count,
            format_secs(r.phase1_ms),
            format_secs(r.phase2_ms),
            format_secs(r.phase3_ms),
            r.probe_libs.len(),
            r.app_libs.len(),
            r.audio_digest.crc32,
            r.audio_digest.xxhash64
        ));
    }
    Console::write_line(&format!(
        "  [PASS] ソース監査: {} ファイル / 最大 .rs {} 行 ({})",
        audit_summary.total_files_checked, audit_summary.max_rs_lines, audit_summary.max_rs_path
    ));
    Console::write_line("\n=== .rs ファイル別行数一覧 ===");
    for (path, lines) in &audit_summary.rs_files {
        Console::write_line(&format!("  {lines:>4} 行 : {path}"));
    }
}

fn run_all() -> Result<(), String> {
    let repo_root = resolve_repo_root()?;
    let audit_summary = audit::run_source_quality_audit(&repo_root)?;
    let mut results: Vec<EnvMetrics> = Vec::new();

    if Environment::is_windows() {
        let cfg = load_wsl_config(&repo_root);
        results.push(run_local_env("Windows MSVC", &repo_root, true)?);
        let deb_label = format!("WSL Debian glibc ({})", cfg.primary_distro);
        results.push(run_wsl_env(
            &cfg.primary_distro,
            &deb_label,
            &repo_root,
            &cfg.debian_target_dir,
            AuditTargetKind::ElfDebianGlibc,
        )?);
        let alp_label = format!("WSL Alpine musl ({})", cfg.musl_distro);
        results.push(run_wsl_env(
            &cfg.musl_distro,
            &alp_label,
            &repo_root,
            &cfg.alpine_target_dir,
            AuditTargetKind::ElfAlpineMusl,
        )?);
    } else {
        results.push(run_local_env("Linux Native", &repo_root, false)?);
    }

    let digest_pairs: Vec<(String, AudioVerifyDigest)> = results
        .iter()
        .map(|r| (r.label.clone(), r.audio_digest.clone()))
        .collect();
    cli_smoke::verify_audio_digests_match(&digest_pairs)?;

    print_summary(&results, &audit_summary);
    Ok(())
}

fn runner_main() -> i32 {
    match run_all() {
        Ok(()) => 0,
        Err(msg) => {
            Console::write_error_line(&format!("FAIL: {msg}"));
            1
        }
    }
}

dotrs::entry!(runner_main);
