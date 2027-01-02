# サブモニターを「画面を広げる」だけにする Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** サブモニターから「メイン画面と同じ」をなくし、ドライバを必須にする。

**Architecture:** `MonitorKind` / `monitorKind` を消し、「広げる」は `mode == Monitor` だけで決まるようにする。ドライバの削除では、映し方の代わりに使い方を切り替える。設定画面は、サブモニターの中にあった結果の文を外に出す。

**Tech Stack:** Rust、TypeScript（vitest + happy-dom）

**Spec:** [2027-01-02-sub-monitor-extend-only-design.md](../specs/2027-01-02-sub-monitor-extend-only-design.md)

## Global Constraints

- ドライバは、使う人がボタンを押すまで入れない。タッチパッドとペンタブはドライバなしで動く。
- スマホ側（`src-mobile/`）と通信の形式は変えない。
- OS固有のコードは `display/windows/` の外に出さない。

## Review Focus

- 新しい版で保存した「サブモニター」の設定が、次の起動でタッチパッドに戻らないこと（Task 1）
- 作業中に届いた古い設定で、削除したドライバを使う使い方に戻らないこと（Task 1）
- 使い方がタッチパッドになっても、削除の結果と「再起動が必要」が見えること（Task 2）
- 前に済んだ作業の文が、関係のない使い方でいつまでも出ないこと（Task 2）
- 対応しないPCで、理由が見え、サブモニターを選べないこと（Task 2）

### Task 1: PC側の設定とドライバの削除

**Files:** `src-tauri/src/config/mod.rs`、`src-tauri/src/app/controller.rs`、`src-tauri/src/server/hub.rs`（テスト）、`src-tauri/src/display/{windows/monitors,unsupported}.rs`（文）、`src-tauri/examples/dev_server.rs`、`src-tauri/tests/screen.rs`

**Interfaces:** Produces: `Settings` から `monitor_kind` が消える。`Settings::extends(&self) -> bool` は `mode == Mode::Monitor`。JSONに `monitorKind` はない。

- [ ] テスト（config）: `{"mode":"monitor"}` と `{"mode":"monitor","monitorKind":"mirror","monitorAt":null}` は `Touchpad`。`{"mode":"monitor","monitorKind":"extend"}` は `Monitor`。`{"mode":"pen","monitorKind":"mirror"}` は `Pen`。`Monitor` を保存して読むと `Monitor` のままで、ファイルに `monitorKind` がない
- [ ] テスト（controller）: 使用中の削除のあとは `Mode::Touchpad`（ファイルも）。断られてドライバが残れば `Mode::Monitor`。削除中に届いた古い設定で `Monitor` に戻らない
- [ ] 落ちることを確かめてから実装する: `parse` の読み替え、`remove_display`、`use_mode(Mode)`、`update_settings` は作業中の `mode` を保つ
- [ ] 複製への切り替えを使っていたテストは、画面を映すペンタブへの切り替えに置き換える
- [ ] `cargo test --locked`、`cargo clippy --locked --all-targets -- -D warnings`。Windows向けは `--target x86_64-pc-windows-gnu` の `clippy` で確かめる
- [ ] コミット

### Task 2: 設定画面

**Files:** `src-desktop/index.html`、`src-desktop/src/{api,monitor}.ts`、`src-desktop/src/style.css`、テスト `src-desktop/src/{monitor,settings}*.test.ts`

**Interfaces:** Consumes: Task 1の `Settings`（`monitorKind` なし）。

- [ ] テスト: 映し方の選択がない。削除のあと、タッチパッドが選ばれ、「ドライバを削除しました。」が見え、別の使い方を選ぶと消える。再起動が必要なときも同じ。`unsupported` ではサブモニターが選べず、「このPCではサブモニターを使えません。」が見える
- [ ] 落ちることを確かめてから実装する: `#driver-note` を `#monitor` の外（直後）に出す。`waiting` は真偽値にする。焦点は、押したボタンが消えたら選ばれている使い方に移す
- [ ] サブモニターの説明は「作業スペースが1枚増え、触れて操作できます」。削除の確認は「サブモニターを使えなくなります。今使っているときは、「タッチパッド」に変わります。あとで、もう一度入れられます。」
- [ ] `pnpm -r exec tsc --noEmit`、`pnpm -r test`、`pnpm build:web`、`pnpm e2e`。画面を撮って見た目を確かめる
- [ ] コミット

### Task 3: 文書

**Files:** `requirements.md`（F-42〜F-45、64・84・310行）、`README.md`、`AGENTS.md`、`docs/images/settings-window.png`、前の設計書の「状態」

- [ ] 「メイン画面と同じ」「画面を広げる」を選ぶ説明をなくし、この版の動きに合わせる。実機で確認したことは、どの版でのことかを変えずに残す
- [ ] `git grep -nE 'メイン画面と同じ|monitorKind|MonitorKind'` で、残りが過去の設計書・計画と、古い設定の読み替えだけであることを確かめる
- [ ] コミット
