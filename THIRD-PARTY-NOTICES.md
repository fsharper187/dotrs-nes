# THIRD-PARTY-NOTICES

## Clean-Room Implementation Statement / クリーンルーム実装声明

`dotrs-nes` (`v0.1.0`) is an independent, clean-room, Pure Safe Rust
(`#![no_std]` with `alloc`, `#![forbid(unsafe_code)]`, zero external crates.io
dependencies) NES emulator built on top of the local `dotrs` and `dotrs-audio`
libraries.

- External crates.io dependencies: **0**.
- GPL, LGPL, AGPL, or MPL licensed code referenced, copied, or included: **0**.
- Commercial ROM images, proprietary BIOS files, disassembled binaries, or
  third-party media assets bundled: **0**.

`dotrs-nes` (`v0.1.0`) は、ローカルの `dotrs` および `dotrs-audio` ライブラリを基盤とし、
外部 crates.io 依存ゼロ・`#![no_std]` + `alloc`・`#![forbid(unsafe_code)]` で
新規に書き起こした独立クリーンルーム実装です。

- 外部 crates.io 依存パッケージ：**0 件**
- GPL / LGPL / AGPL / MPL 等のコピーレフト・制限付きライセンスコードの参照および混入：**0 件**
- 商用 ROM データ、独自 BIOS、逆アセンブル結果、第三者のプロプライエタリなソースコード・バイナリアセットの同梱：**0 件**

## Local Workspace Foundations / ローカル基盤ライブラリ

本ワークスペースは、同一ワークスペース階層に配置された以下のローカル基盤ライブラリを
読み取り専用パス依存として利用します。

| ライブラリ | バージョン | パス | 役割 |
| :--- | :--- | :--- | :--- |
| `dotrs` | `v1.3` | `../dotrs/crates/dotrs` | `#![no_std]` 独自標準ライブラリ基盤（ファイル I/O・プロセス・コンソール・ハッシュ・時間計測・独立ランタイム） |
| `dotrs-audio` | `v0.1.12` | `../dotrs-audio/crates/dotrs-audio` | `#![no_std]` オーディオ出力基盤（PCM ストリーム・デバイス列挙・WASAPI / Linux 出力バックエンド隔離） |

各基盤ライブラリのライセンス条件・OS API 利用詳細・著作権表示については、それぞれの
リポジトリ直下に配置された `LICENSE` および `THIRD-PARTY-NOTICES.md` を参照してください。

## Public Technical Specifications Referenced / 参照した公開標準仕様

`dotrs-nes` のハードウェア再現・ROM コンテナ解析・画像および音声エクスポートは、
以下の公開されている一般的な技術仕様のみを参照して実装されています。

- **MOS Technology 6502 / Ricoh RP2A03 CPU**:
  MOS 6502 命令セットアーキテクチャおよび Ricoh RP2A03 公開ハードウェア仕様
  （BCD 演算無効化、割り込み・リセットベクタ、サイクル数、非公式命令の一般的挙動）。
- **Ricoh RP2C02 PPU**:
  NTSC 256×240 走査タイミング（262 スキャンライン × 341 ドット）、ネームテーブル・
  属性テーブル・パレット RAM・OAM・Sprite 0 Hit・スクロールレジスタの公開仕様。
- **Ricoh RP2A03 APU**:
  Pulse / Triangle / Noise / DMC の 5 チャンネルレジスタ構成、フレームカウンタ
  （4-step / 5-step）、非線形 DAC ミキシング式の公開仕様。
- **iNES 1.0 / NES 2.0 Cartridge Container Format**:
  16 バイトヘッダ構造、PRG/CHR サイズ符号化、ミラーリング、バッテリーフラグ、
  および一般的なマッパー番号（0: NROM / 1: MMC1 / 2: UxROM / 3: CNROM / 4: MMC3）の公開仕様。
- **Netpbm PPM (`P6`)**:
  Binary Portable Pixmap（`P6\n256 240\n255\n` + RGB 24-bit 生ピクセル）公開仕様。
- **RIFF WAVE**:
  Microsoft/IBM RIFF WAVE PCM フォーマット仕様（44 バイトヘッダ・44,100Hz / 16-bit / Mono）。
