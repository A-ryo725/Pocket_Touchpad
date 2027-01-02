# 開発ガイド

[README に戻る](../README.md)

## 必要な環境

- Node.js 22、pnpm 10.28.0
- Rust 1.100.1（[`rust-toolchain.toml`](../rust-toolchain.toml) で固定。rustupで `rustup toolchain install` を実行すると入ります）
- OSごとの[Tauriの前提条件](https://v2.tauri.app/start/prerequisites/)（WindowsではVisual Studio C++ Build Tools）

## コマンド

```sh
pnpm install
pnpm build:app
```

`pnpm build:app` で `src-tauri/target/release/PocketPad.exe` ができます。

| コマンド | 内容 |
| --- | --- |
| `pnpm build:web` | スマホ側とPC側の画面をビルドする。**`cargo` のコマンドより先に必要です**（画面をバイナリに埋め込むため） |
| `pnpm check` | 型チェック、単体テスト、画面のビルド、`cargo test`、`cargo clippy` |
| `pnpm build:app` | 配布用の実行ファイルを作る |
| `pnpm e2e` | ブラウザを使ったE2Eテスト（下記） |

## 開発用サーバー

実際の入力操作をせずに、呼ばれる操作を画面に出すだけのサーバーもあります。`pnpm build:web` のあとに実行し、表示されたURLを開きます。

```sh
cd src-tauri
cargo run --example dev_server -- --show-buttons --show-bar
```

主なオプション:

| オプション | 内容 |
| --- | --- |
| `--show-buttons` | クリックボタンを表示 |
| `--show-bar` | ショートカットバーを表示 |
| `--bar-top` | ショートカットバーを上に配置 |
| `--ignore-palms` | 手のひらの誤反応対策を有効化 |
| `--pen` | ペンタブで起動 |
| `--monitor` | サブモニターで起動（画面は増やさず、触れる操作だけを試す） |
| `--extend` | 画面が増える動きも試す |
| `--screen FILE` | PC画面の代わりにH.264ファイル（例: `e2e/screen.h264`）を送る（`--pen`、`--monitor`、`--extend` のとき） |
| `--port N` | 待ち受けポートを指定 |
| `--host IP` | 待ち受けIPを指定 |

実行中に標準入力から次のコマンドを送れます:

- `pause` / `resume`: アプリの一時停止・再開と同じ動作
- `screen on` / `screen off`: 「PCの画面を映す」の切り替え
- `mode pen` / `mode monitor`: 使い方の切り替え

## Windows以外の環境での確認

Windows以外でWindows向けのコードを調べるには、`rustup target add x86_64-pc-windows-gnu` のあと、`src-tauri` で次を実行します（MinGWが必要です）。

```sh
cargo clippy --target x86_64-pc-windows-gnu --all-targets -- -D warnings
```

## E2Eテスト

[`e2e/run.mjs`](../e2e/run.mjs) は、スマホの大きさのChromiumでページを開いてタッチ操作を送り、`dev_server` が受けた操作を確かめます。移動、タップ、ドラッグ、スクロール、ピンチ、3本指の操作、クリックボタン、ショートカット、二台目の拒否、一時停止と再開、再読み込み、ページを隠したときや閉じたときのボタン解放、横向きとタブレットの大きさでの配置、回転、手のひらの大きさの接触、ペンタブ、PCの画面の表示、サブモニター（画面に触れる操作、一時停止や切断での解放）などが対象です。

- PlaywrightとChromiumはプロジェクトの依存に含めていません。グローバルにインストールし、`NODE_PATH` から読み込めるようにしてください。
- 実機と同じ条件にするため、PCのLANアドレスでページを開きます。ネットワークに接続していないと実行できません。
- CIでは実行しません。動作を確認しているのはLinuxだけです。

## 自動テストとCIの範囲

| 確認できる | 実機が必要 |
| --- | --- |
| 通信の形式、ジェスチャーの判定、感度と加速度の計算、接続と解放の処理、設定の保存 | Windowsへの実際の入力、実際の画面の取り込み、遅延と感触、iOS SafariとAndroid Chromeの挙動、SmartScreenとファイアウォールの画面 |

- GitHub Actionsの [`ci.yml`](../.github/workflows/ci.yml) は、プッシュ（とフォークからのプルリクエスト）のたびにWindows上でテストとビルドを行い、`PocketPad.exe` を保存します。使い捨ての環境では、ドライバの導入、仮想モニターの出し入れ、削除も行います。
- [`release.yml`](../.github/workflows/release.yml) は、`v` で始まるタグをプッシュしたときにCIを実行し、`PocketPad.exe` とそのSHA256を記載したリリースを作成します。

## リポジトリ構成と関連ドキュメント

| 場所 | 内容 |
| --- | --- |
| `src-mobile/` | スマホ側の画面（Vanilla TypeScript） |
| `src-desktop/` | PC側の設定ウィンドウ |
| `src-tauri/` | PC側の本体（Rust、Tauri v2） |
| `src-tauri/driver/` | 同梱する仮想モニターのドライバと、そのライセンス |
| `e2e/` | E2Eテスト |
| [`requirements.md`](../requirements.md) | 要件定義書 |
| [`docs/superpowers/specs/`](superpowers/specs/) | 設計書 |
| [`AGENTS.md`](../AGENTS.md) | 開発のルール |
| [`docs/verification-checklist.md`](verification-checklist.md) | 実機確認チェックリスト |
