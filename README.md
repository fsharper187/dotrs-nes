# dotrs-nes (v0.1.0)

`dotrs` と `dotrs-audio` を基盤とする、外部 crates.io 依存ゼロ・`#![no_std]` + `alloc`・`#![forbid(unsafe_code)]`・完全 Panic-Free のクロスプラットフォーム NES エミュレータです（Part 1：256×240 フル解像度 CUI + リアルタイム音声出力統合版）。

## 設計原則と最小リンク保証

- **外部依存ゼロ・Pure Safe Rust**：全 5 クレートで `edition = "2024"`、`panic = "abort"`、`#![no_std]`、`#![forbid(unsafe_code)]`、OS 条件分岐（`cfg(windows / unix / target_os / target_family / target_env)`）ゼロを厳守します。
- **完全 Panic-Free・境界安全**：全ソースファイルで `unwrap` / `expect` / `panic!` / `todo!` / `unimplemented!` / `unreachable!` / `assert!*` / `split_at`、直接添字 `buf[i]`、範囲スライス `&buf[a..b]`、未検証の除算・桁あふれ演算を排除し、3 環境自動監査ランナーで継続検証します。
- **最小リンク保証**：`dotrs-nes-link-probe` および実行バイナリ `dotrs-nes` に対する PE32+ / ELF64 インポート監査により、禁止 9 ライブラリ（`ws2_32`, `secur32`, `crypt32`, `ncrypt`, `bcrypt`, `libssl`, `libcrypto`, `libpulse`, `libasound`）の非リンクを常時保証します。
  - Windows (MSVC)：`KERNEL32.dll` / `ole32.dll` のみ（`dotrs-nes-link-probe` で `ole32.dll` 必須到達を確認）
  - Linux Debian (glibc)：`libc.so.6` のみ
  - Linux Alpine (musl)：`libc.musl-*` のみ

## ワークスペース構成

| パッケージ | 役割 |
| :--- | :--- |
| `crates/dotrs-nes-core` | `#![no_std]` エミュレータコア・APU/音声ルーティング・CLI/CUI ライブラリ |
| `crates/dotrs-nes` | 極薄 CLI 実行バイナリ（`dotrs-nes`） |
| `tests/link-probe` | 全公開モジュール到達・最小リンク監査用 `cdylib` プローブ |
| `tests/suite` | 3 環境共通 `#![no_std]` テストスイート（全 31 ケース） |
| `tests/runner` | 3 環境ビルド秒数計測・CLI スモーク・0 ULP 音声ダイジェスト突合・監査ハーネス |

## ハードウェア再現範囲

| サブシステム | 再現内容 |
| :--- | :--- |
| CPU（RP2A03） | 公式・非公式を含む全 256 オペコード（BCD 無効 `ADC`/`SBC`、間接 `JMP` ページ内折り返し、`*JAM`/`*KIL` 停止等） |
| PPU（RP2C02） | 256×240 ドット同期（262 スキャンライン × 341 ドット）、BG/Sprite 優先度合成、Sprite 0 Hit、Sprite Overflow、奇数フレームスキップ、標準 64 色 NTSC パレット |
| APU（RP2A03） | 5 チャンネル（Pulse 1 / Pulse 2 / Triangle / Noise / DMC）、4-step/5-step フレームカウンタ、Q32.32 固定小数点リサンプラによる決定論 48kHz `f32` PCM 出力（44.1kHz RIFF WAVE 保存対応） |
| カートリッジ / マッパー | iNES 1.0 / NES 2.0 解析、Mapper 0（NROM）/ 1（MMC1）/ 2（UxROM）/ 3（CNROM）/ 4（MMC3 スキャンライン IRQ・動的ミラーリング） |
| 永続化・診断 | バッテリーバックアップ SRAM（`.sav` 8,192 バイト・原子的保存）、`DNES` 形式クイックステート（`.state`・CRC-32 検証）、`inspect` / `trace` / `selftest` |

## ビルド・3 環境検証コマンド

ワークスペースルートで以下を実行します。

```sh
cargo fmt --all
cargo fmt --all -- --check
cargo test-all
```

Windows 環境では `cargo test-all` により、Windows (MSVC) / WSL `dotrs-debian` (glibc) / WSL `dotrs-alpine` (musl) の 3 環境すべてに対して以下を連続検証します。

- ソースコード機械品質監査（全ファイルの UTF-8 / LF / 禁止語 / ライセンス整合性、全 `.rs` の 800 行上限・`unsafe` / OS 条件分岐 / パニック系トークン / 直接添字ゼロ）
- Phase 1（`dotrs-nes-core` + `dotrs-nes` + `dotrs-nes-link-probe`）ビルド秒数計測（上限 `5.000` 秒）
- Phase 2（`dotrs-nes-suite`）ビルドおよび Phase 3 全 31 ケース実行
- 実バイナリ CLI スモーク（`--version`, `--help`, `--list-devices`, `--audio-verify 120`）と **3 環境間の `crc32` / `xxhash64` 0 ULP 完全一致突合**
- PE32+ / ELF64 バイナリの禁止 9 ライブラリ非リンクおよびホワイトリスト監査

## 起動方法と 256×240 等倍表示手順

### 256×240 フル解像度表示のコツ

既定スケール `full` は ANSI ハーフブロック文字を使い、横 256 列 × 縦 120 行で 256×240 全ドットを等倍表示します。Windows Terminal やコマンドプロンプト等で **フォントを縮小（`Ctrl` + マウスホイール下）してウィンドウを最大化** すると、スクロールなしで全体が鮮明に表示されます。端末が狭い場合は `--scale half` / `--scale quarter` または `--ascii`（64×30 プレーン ASCII）を利用できます。

### スピーカー出力と指定例

```sh
# 利用可能な出力スピーカー一覧を表示（番号・既定マーク・ID・バックエンド）
dotrs-nes --list-devices

# デフォルトスピーカーで ROM を起動
dotrs-nes game.nes

# 番号で出力スピーカーを指定して起動
dotrs-nes game.nes --device 0

# 既定スピーカーを明示指定して起動
dotrs-nes game.nes --device default

# 名称の部分一致（大小文字無視）＋初期音量 75% で起動
dotrs-nes game.nes --device Speakers --volume 75

# ストリームを開いたまま初期ミュート／音声出力完全無効化
dotrs-nes game.nes --mute
dotrs-nes game.nes --no-audio

# Linux 出力バックエンド方針指定・排他モード・厳格オーディオモード
dotrs-nes game.nes --linux-backend pulse
dotrs-nes game.nes --exclusive
dotrs-nes game.nes --strict-audio

# 外部 ROM 不要の内蔵クリーンルームデモ＋5ch BGM 起動
dotrs-nes --demo

# ヘッドレス 0 ULP 決定論波形検証（既定音量 80% / 48kHz / Memory 出力）
dotrs-nes --audio-verify 120
```

### ヘッドレス実行・診断サブコマンド例

```sh
# 内蔵総合セルフテスト（全 8 スイート）
dotrs-nes selftest

# iNES / NES 2.0 ヘッダ・ベクタ情報表示
dotrs-nes inspect --rom game.nes

# CPU / PPU / APU / IRQ 統合トレース
dotrs-nes trace --rom game.nes --max-steps 50 --peek 0010:4
dotrs-nes trace --rom game.nes --max-steps 5000 --events-only

# ヘッドレス実行と PPM P6（184,335B）/ RIFF WAVE（44.1kHz 16-bit Mono）出力
dotrs-nes run --rom game.nes --frames 120 --out frame.ppm --wav audio.wav
```

### 主なオーディオ・表示オプション

| オプション | 説明 |
| :--- | :--- |
| `--list-devices`, `--list-speakers` | 利用可能な出力スピーカー一覧を表示 |
| `--device`, `-d <SPEC>` | `default` / 番号 / デバイス ID / 表示名（完全・部分一致）で出力先を選択 |
| `--volume <0..100>` | 初期出力音量パーセント（既定：`80`） |
| `--mute` | 出力ストリームを開いたまま初期ミュート状態で開始 |
| `--no-audio` | 音声出力を完全無効化（オーディオデバイス非オープン） |
| `--sample-rate <HZ>` | 出力サンプルレート `8000..192000`（既定：`48000`） |
| `--buffer-frames <N>` | リングバッファ長 `256..65536`（既定：`4096`） |
| `--linux-backend <MODE>` | Linux 出力バックエンド方針 `auto\|pulse\|alsa`（既定：`auto`） |
| `--exclusive` | 排他モード要求（対応バックエンドのみ） |
| `--strict-audio` | 既定デバイス不在時に Null 退避せずエラー終了 |
| `--audio-verify <FRAMES>` | `1..36000` フレームの決定論 PCM 検証を実行 |
| `--scale <full\|half\|quarter>` | 表示スケール指定（既定：`full` = 256×240） |
| `--ascii` | ANSI 非使用 64×30 プレーン ASCII 表示 |

## キーバインド一覧

| 操作 | キー |
| :--- | :--- |
| 十字キー（上 / 下 / 左 / 右） | `W` `S` `A` `D` / 矢印キー |
| B ボタン | `Z` / `J` |
| A ボタン | `X` / `K` |
| Select | `C` / `Tab` / `Backspace` |
| Start | `V` / `Enter` / `Space` |
| クイックセーブ | `[` / `F5` |
| クイックロード | `]` / `F8` |
| ミュート切替 | `M` |
| 音量ダウン（`-5%`） | `-` / `_` |
| 音量アップ（`+5%`） | `+` / `=` |
| 表示スケール切替 | `F` |
| 一時停止 / 再開 | `P` |
| ソフトリセット | `R` |
| 終了 | `Q` / `Esc` / `Ctrl+C` |

## ライセンス

本ソフトウェアは **`MITNC-1.0 OR Commercial`** のデュアルライセンスで提供されます。

1. **MIT + NO CLAUDE License (Version 1.0 / MITNC-1.0)** — 全文は [LICENSE-MITNC](LICENSE-MITNC) を参照してください。
2. **個別商用ライセンス** — 契約および問い合わせ案内は [LICENSE-COMMERCIAL](LICENSE-COMMERCIAL) を参照してください。

選択条件の概要は [LICENSE](LICENSE) を参照してください。

> **注意**：本ソフトウェアは **標準 MIT ライセンスではありません**。MITNC-1.0 の除外対象に該当する組織・用途・システムでの利用、または非 OSI 条項および下流保持義務を回避した商用・プロプライエタリ組み込みには個別商用ライセンスが必要です。

## 外部 Pull Request 非受付について

単独著作権の明確な保持およびライセンス運用の整合性維持のため、**外部からの Pull Request は一切受け付けていません**。

## 商標免責

本プロジェクトは公開技術仕様のみに基づく独立したソフトウェアであり、Microsoft Corporation（`.NET`、`Windows` 等）、Google LLC（`Gemini` 等）、Anthropic, PBC、および任天堂株式会社（ファミリーコンピュータ / Family Computer / Nintendo Entertainment System / NES 等）その他いかなる企業・団体とも提携、承認、推奨、後援関係にありません。文中に記載されている会社名・製品名・規格名・サービス名は各権利者の商標または登録商標です。
