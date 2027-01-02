# AGENTS.md

このファイルは、**PocketPad**（スマートフォンをPCの超低遅延ワイヤレスタッチパッド化するソフトウェア。スマートフォンやタブレットを、ペンタブレットや、触れて操作できるサブモニター、左手デバイスとしても使える）の開発に携わるAIエージェントおよび開発者向けの行動指針・設計ルールを定めます。

詳細な仕様・要件は必ず `requirements.md` を参照してください。

---

## 0. 使用するAIモデル
- Claude Codeを使う場合は、設計・確認をOpus5.6 High、コーディングをSonnet5.6 Highを使用する。
- Antigravityを使う場合は、設計・確認をNeon High、コーディングをHelium Highを使用する。

---

## 1. プロダクトの絶対優先順位（判断基準）

設計・実装・UI変更でトレードオフが発生した場合は、以下の優先順位を絶対基準として判断すること。

1. **【最優先】遅延の少なさ**（通信RTT中央値 5ms以下、エンドツーエンド 15〜20ms以下目標）
2. **【第2優先】接続の簡単さ**（QRコード1スキャンで3秒以内に操作開始、IP手入力・ペアリング不要）
3. **【第3優先】登録・ダウンロードの少なさ**（アカウント不要、スマホ側はアプリ不要のブラウザ完結、PC側は単一ソフトのダウンロードのみ）

---

## 2. 技術スタック（厳守）

- **言語**: Rust + TypeScript + HTML/CSS のみ
- **PC側デスクトップ基盤**: Tauri v2（Windows 10/11 先行、macOS 13+ 対応可能な設計）
- **PC側コア（Rust）**:
  - `tokio` + `axum`（または `tokio-tungstenite`）：内蔵HTTP / WebSocketサーバー
  - `rust-embed`：スマホ側Webアセットのバイナリ内包
  - `str0m`：PC画面の映像の送信（WebRTC）。取り込みと圧縮はWindowsの標準機能（DXGI、Media Foundation）
  - OS低レベル入力API：Windowsは `windows` (`SendInput`)、macOSは `core-graphics` (`CGEventPost`)
  - 仮想モニター（サブモニターの「画面を広げる」）：同梱する署名済みの Virtual Display Driver と、Windowsの標準機能（SetupAPI、ディスプレイ設定）
  - `if-addrs`（LAN IP自動判別）、`qrcode`、`serde` / `serde_json`、`rand`
- **スマホ側クライアント**: **Vanilla TypeScript + Vite**（React/Vue等のフレームワーク禁止）
- **通信**: 同一LAN内ローカルHTTP + ローカルWebSocket（Binary Frame、`TCP_NODELAY` 有効）。PC画面の映像だけは、同一LAN内のWebRTC（UDP）で送る
- **外部サーバー・クラウド・DB**: 一切使用しない（完全ローカル完結）

---

## 3. 推奨リポジトリ構成

実装開始時は以下の構成を基準としてモジュール境界を保つこと。

```text
.
├── requirements.md          # 要件定義書（仕様の正）
├── AGENTS.md                # 本ガイドライン
├── src-mobile/              # スマホ側タッチパッドWeb UI（Vanilla TS + Vite）
│   ├── src/
│   │   ├── main.ts          # 初期化・フルスクリーン・接続管理
│   │   ├── touchpad.ts      # Pointer Events / ジェスチャー状態機械
│   │   ├── touch.ts         # サブモニターで画面に触れた指を、PCのタッチにする
│   │   ├── protocol.ts      # バイナリエンコード/デコード（Rust側と完全一致）
│   │   ├── screen.ts        # PC画面の映像の受信と表示
│   │   ├── background.ts    # 背景画像の表示と読み込み管理
│   │   ├── deck.ts          # 左手デバイスのボタン、ダイヤルの表示
│   │   ├── face.ts          # ボタンとダイヤルに、名前や画像を出す
│   │   ├── dial.ts          # ダイヤルを回す指を、段にする
│   │   └── ui.ts            # 操作専用ミニマルUI（ショートカットバー等）
│   └── dist/                # ビルド成果物（PC側バイナリへ rust-embed で内包）
├── src-desktop/             # PC側設定UI（Tauri WebView用：QR・感度・ショートカット・表示設定）
└── src-tauri/               # PC側Rustバックエンド
    ├── driver/              # 同梱する仮想モニターのドライバとライセンス（中身を変えない）
    └── src/
        ├── main.rs / lib.rs # Tauri起動・トレイ・グローバルホットキー
        ├── server/          # 内蔵HTTP / WebSocketサーバー（TCP_NODELAY必須）
        ├── protocol/        # バイナリプロトコル定義・パーサー（単体テスト必須）
        ├── input/           # OS入力抽象化レイヤー
        │   ├── mod.rs       # InputBackend トレイト、加速度・サブピクセル・フェイルセーフ
        │   ├── clipboard.rs # 文章を貼り付けるためのクリップボード（Clipboard トレイトとWindows実装）
        │   ├── windows.rs   # Windows SendInput 実装 (#[cfg(target_os = "windows")])
        │   └── macos.rs     # macOS CGEventPost 実装 (#[cfg(target_os = "macos")])
        ├── screen/          # PC画面の映像
        │   ├── mod.rs       # 映像の取得元の型、OSごとの選択
        │   ├── stream.rs    # WebRTCでの送信（OS非依存）
        │   └── windows/     # 取り込み・変換・圧縮 (#[cfg(windows)])
        ├── apps/            # ボタンで開くPCのアプリ
        │   ├── mod.rs       # 型と確かめ方、Launcher トレイト、OSごとの選択
        │   ├── opener.rs    # 順番に開く専用スレッド（OS非依存）
        │   ├── icon.rs      # アイコンの画素の変換（OS非依存）
        │   └── windows.rs   # 一覧、アイコン、ファイルの選択、起動 (#[cfg(windows)])
        ├── display/         # サブモニターで足す仮想モニター
        │   ├── mod.rs       # 型、Monitors トレイト、OSごとの選択
        │   ├── keeper.rs    # 出す・消す・待つの判断（OS非依存）
        │   ├── layout.rs    # 解像度選び、置く場所（OS非依存）
        │   ├── worker.rs    # 出し入れを行う専用スレッド
        │   ├── driver.rs    # 導入の結果と記録（OS非依存）
        │   └── windows/     # 出し入れ、ドライバの導入と削除 (#[cfg(windows)])
        ├── config/          # 設定永続化・OS別デフォルトショートカット管理
        └── network/         # LAN IP自動判別・ワンタイムトークン・QR生成
```

---

## 4. 絶対に守るべき開発ルール

### 4.1 低遅延ルール（最優先・ホットパス保護）
- **ホットパス（カーソル移動・クリック・スクロール・ショートカット送信）にJSONを絶対に使わないこと**。必ず5〜8バイトの固定長バイナリフレーム（Little Endian統一）を使用する。
- WebSocket接続確立時、ソケットに **`TCP_NODELAY = true`** を必ず設定する。
- PC側のイベント受信 → OS入力実行のホットパス上で、ファイルI/O・ブロッキング処理・長時間のロック保持・不要なヒープアロケーションを行わない。
- **初動遅延ゼロ**: 「タップか移動か」の判定待ちでカーソル移動を遅らせない。移動距離が微小閾値（3〜5px）を超えた瞬間に即座に移動送信へ移行する。
- **サブピクセル蓄積**: 移動量の小数端数を切り捨てず内部保持し、低速操作時のカクつきを防止する。
- スマホ側は `pointermove` の座標差分を送信し（`getCoalescedEvents()` と `Screen Wake Lock API` はローカルHTTPでは利用不可）、Wi-Fiバッファ詰まりを防ぐ適切な高頻度送信（最大120Hz相当）を維持する。

### 4.2 設定の一元化とスマホUIの誤操作防止ルール
- **スマホ画面に歯車ボタンや設定UIを絶対に置かない**。感度・加速度・スクロール設定・ショートカット登録・スマホ画面レイアウト切替（クリックボタンやショートカットバーの表示ON/OFF）はすべて **PC側ソフト（`src-desktop/`）に一元化** する。
- 設定同期（`0x07`）は **PC → スマホの片方向プッシュ** とし、PC側設定ファイルを唯一の正（Single Source of Truth）とする。
- `src-mobile/` にはReact/Vue等の重いフレームワークを導入しない。ビルド成果物（HTML+CSS+JS合計）は **100KB以下（目標50KB以下）** を厳守する。
- スマホ側CSS/イベントで以下を徹底し、ブラウザ内誤操作を完全にロックする：
  - `touch-action: none`、`overscroll-behavior: none`、`user-select: none`、`-webkit-touch-callout: none`
  - 画面端スワイプ誤爆防止のセーフマージン
  - Android Chromeでの `Fullscreen API` および画面回転ロック対応

### 4.3 クロスプラットフォーム・OS抽象化ルール
- Phase 1 は Windows 10/11 を先行実装するが、OS固有コード（`windows-rs` の `SendInput` 等）をサーバー層やジェスチャー処理に直接書いてはならない。
- 仮想モニターの出し入れと、ドライバの導入・削除のOS固有コードは `src-tauri/src/display/windows/` の中だけに置き、出し入れは `Monitors` トレイト経由で使う。
- アプリの一覧、アイコン、起動のOS固有コードは `src-tauri/src/apps/windows.rs` の中だけに置き、開くのは `Launcher` トレイト経由で行う。
- 画面の取り込みと圧縮のOS固有コードは `src-tauri/src/screen/` の中だけに置き、外からは `Source` として使う。入力は次のとおり。
- 必ず `src-tauri/src/input/mod.rs` の `InputBackend` トレイト経由で呼び出し、OS固有実装は `#[cfg(target_os = "windows")]` / `#[cfg(target_os = "macos")]` で分離する。
- ショートカット定義はOS非依存の論理キー表現を用い、Windows（`Ctrl`/`Alt`/`Win`）と macOS（`Cmd`/`Option`）の変換およびデフォルトプリセット自動切替を綺麗に行える構造にする。

### 4.4 安全性・信頼性・配布ルール
- **切断時フェイルセーフ（必須）**: WebSocket切断・タイムアウト・エラー発生時、押下状態にあるすべてのマウスボタンおよび修飾キーをPC側で即座に強制解放する（「クリック/Ctrl押しっぱなし」を絶対に起こさない）。
- **ワンタイムトークン認証**: 起動ごとに128bit以上のランダムトークンを生成し、未認証またはトークン不一致のWebSocket接続は即座に拒否する。
- **プライバシー**: 外部サーバーへの通信・アナリティクス・テレメトリ送信を一切実装しない。
- **単一配布維持**: 仮想マウスドライバや外部ランタイムの別途インストールを必要とする依存関係を追加しない。`src-mobile/dist` は必ず `rust-embed` でPCバイナリに内包する。例外：基本機能はドライバなしで動くこと。サブモニターの拡張だけは、同梱した署名済みドライバを使う人の操作で入れてよい。

---

## 5. プロトコル変更時の規約

バイナリパケット仕様を変更・追加する場合は、以下を必ず同時に実施すること：
1. `requirements.md`（第6章）の仕様表を更新する。
2. `src-tauri/src/protocol/`（Rust）と `src-mobile/src/protocol.ts`（TypeScript）を同一コミット／同一作業単位で更新する。
3. バイト長・エンディアン（Little Endian）・境界値（負の `int16` 移動量など）のラウンドトリップ単体テストを追加・実行する。

---

## 6. 開発・検証コマンド（目安）

プロジェクト初期化後は、コード変更のたびに該当するチェックをすべて通過させること。

```powershell
# 1. スマホ側フロントエンドの型チェック・ビルド・サイズ確認
cd src-mobile
pnpm exec tsc --noEmit
pnpm build

# 2. PC側設定UIの型チェック・ビルド
cd ../src-desktop
pnpm exec tsc --noEmit
pnpm build

# 3. PC側Rustバックエンドのテスト・静的解析
cd ../src-tauri
cargo test
cargo clippy --all-targets -- -D warnings
```

### 変更完了前のセルフレビュー基準
- [ ] ホットパスにJSONパースや不要な待ち時間が混入していないか
- [ ] スマホ画面に設定ボタンなど誤操作を招く要素が増えていないか
- [ ] `src-mobile/dist` の合計サイズが 100KB 以下か
- [ ] OS固有APIが `input/`・`screen/`・`display/`・`apps/` 抽象化層の外に漏れていないか
- [ ] 異常切断時のマウスボタン・修飾キー自動解放が壊れていないか
- [ ] Phase 1（MVP）のスコープを逸脱した過剰実装になっていないか

---

## 7. エージェント作業フロー

1. **要件確認**: 着手前に `requirements.md` の対象ID（F-01〜F-53等）とフェーズを確認する。
2. **設計先行**: 複数モジュールに跨る変更（プロトコル・状態機械・OS入力層）は、コードを書く前に対象ファイルとデータフローを簡潔に整理する。
3. **小さく実装・即検証**: 特にタッチパッドの操作感（加速度・タップ閾値・スクロール慣性）はパラメータ調整が重要なため、定数をハードコードせず設定構造体に集約する。
4. **ビルドとテストの確認**: 変更したすべてのターゲット（TS型チェック・Viteビルド・`cargo test`・`cargo clippy`）が通ることを確認してから完了報告を行う。
