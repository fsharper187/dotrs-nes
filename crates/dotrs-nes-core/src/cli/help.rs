/// CLI `--help` / `-h` / `help` で出力する日本語ヘルプ本文を返します。
pub fn help_text() -> &'static str {
    concat!(
        "dotrs-nes - 256x240 フル解像度 CUI・リアルタイム音声対応 NES エミュレータ\n\n",
        "使い方:\n",
        "  dotrs-nes <FILE.nes> [play オプション]          一発起動ショートカット\n",
        "  dotrs-nes --demo [play オプション]              内蔵 APU ショーケースデモ起動\n",
        "  dotrs-nes play --rom <FILE.nes> [オプション]    対話 CUI プレイ\n",
        "  dotrs-nes play --demo [オプション]              内蔵デモ対話 CUI プレイ\n",
        "  dotrs-nes run --rom <FILE.nes> [オプション]     ヘッドレス決定論実行・PPM/WAV 出力\n",
        "  dotrs-nes inspect --rom <FILE.nes>              カートリッジヘッダ診断\n",
        "  dotrs-nes trace --rom <FILE.nes> [オプション]   統合 CPU/PPU/APU/IRQ トレース\n",
        "  dotrs-nes --list-devices [オプション]           利用可能スピーカー一覧表示\n",
        "  dotrs-nes --audio-verify <FRAMES> [オプション]  決定論 PCM 検証（Memory 出力）\n",
        "  dotrs-nes selftest                              内蔵総合セルフテスト（全 8 スイート）\n",
        "  dotrs-nes --version / -V                        バージョン表示\n",
        "  dotrs-nes --help / -h                           このヘルプを表示\n\n",
        "256x240 フル解像度表示のコツ:\n",
        "  Windows Terminal / コマンドプロンプトで Ctrl + マウスホイール下（フォント縮小）\n",
        "  を使ってウィンドウを最大化すると、横 256 列 × 縦 120 行で全ドット等倍表示できます。\n\n",
        "主な play オプション:\n",
        "  --rom <FILE.nes>             起動する iNES / NES 2.0 ROM（--demo と排他）\n",
        "  --demo                       外部 ROM 不要で内蔵 APU ショーケースデモを起動\n",
        "  --scale <full|half|quarter>  表示スケール（既定: full = 256x240）\n",
        "  --ascii                      ANSI 不使用 64x30 プレーン ASCII 表示\n",
        "  --frameskip <auto|0..10>     フレームスキップ設定（既定: auto）\n",
        "  --hold-frames <1..30>        ボタン短フレーム保持数（既定: 6）\n",
        "  --sram <FILE.sav>            バッテリー SRAM 保存／読込先\n",
        "  --state <FILE.state>         クイックステート連携先\n",
        "  --wav <FILE.wav>             終了時に 44.1kHz RIFF WAV 保存\n",
        "  --max-frames <1..360000>     指定フレーム到達で自動終了\n\n",
        "スピーカー・オーディオオプション:\n",
        "  --list-devices               出力スピーカー一覧表示（--list-speakers 同義）\n",
        "  --device, -d <SPEC>          default / 番号 / ID / 名称で出力スピーカーを選択\n",
        "  --volume <0..100>            初期出力音量パーセント（既定: 80）\n",
        "  --mute                       ストリームを開いたまま初期ミュート開始\n",
        "  --no-audio                   音声出力を完全無効化（デバイス非オープン）\n",
        "  --sample-rate <HZ>           出力サンプルレート 8000..192000（既定: 48000）\n",
        "  --buffer-frames <N>          リングバッファ長 256..65536（既定: 4096）\n",
        "  --linux-backend <MODE>       Linux 出力方針 auto|pulse|alsa（既定: auto）\n",
        "  --exclusive                  排他モード要求（対応バックエンドのみ）\n",
        "  --strict-audio               既定デバイス不在時に Null 退避せずエラー終了\n",
        "  --audio-verify <FRAMES>      1..36000 フレームの決定論 PCM 検証を実行\n\n",
        "キーバインド:\n",
        "  移動: WASD / 矢印   B: Z / J   A: X / K\n",
        "  Select: C / Tab / Backspace   Start: V / Enter / Space\n",
        "  クイックセーブ: [ / F5   クイックロード: ] / F8\n",
        "  ミュート切替: M   音量 -5%: - / _   音量 +5%: + / =\n",
        "  表示切替: F   一時停止: P   リセット: R   終了: Q / Esc / Ctrl+C\n"
    )
}

/// CLI `--version` / `-V` / `version` で出力するバージョン文字列を返します。
pub fn version_text() -> &'static str {
    concat!("dotrs-nes v", env!("CARGO_PKG_VERSION"))
}
