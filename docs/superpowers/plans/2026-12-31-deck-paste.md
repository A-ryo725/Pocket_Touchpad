# 切り替えタブの削除と文章のボタン Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 左手デバイスの配置をPCだけで切り替え、登録した文章を貼り付けるボタンを足す。

**Architecture:** 選んだ配置の番号は `deck.selected` として設定に持ち、`0x07` でスマホに送る。文章のボタンは、エンジンが文章を取り出し、ハブが専用スレッドに渡し、クリップボードに入ったあとでエンジンに `Ctrl + V` を押させる。

**Tech Stack:** Rust（Tauri v2、windows 0.62）、Vanilla TypeScript、Vitest、Playwright

**Spec:** `docs/superpowers/specs/2026-12-31-deck-paste-design.md`

## Global Constraints

- 値は設計書のとおり: 文章1〜1000文字、名前20文字、`selected` 0〜2、間隔16px、試す間隔10msと最長300ms、貼り付けの間150ms、待ち4つまで。待ち時間はハブの `Timing` のような設定構造体に置く。
- 入力の処理とハブのロックの中で、クリップボードの操作、待ち、ファイルの読み書き、JSONを行わない。文章は `Arc<str>` で渡し、写さない。
- 文章をスマホに送らない。ログにも出さない（`examples/dev_server.rs` の表示は別）。
- クリップボードのOS固有のコードは `src-tauri/src/input/` の中だけ。新しい依存を足さない（`windows` の機能の追加はよい）。
- 切断、応答なし、一時停止、使い方の変更、配置の変更と切り替え、アプリの終了で、押し続けているキーをすべて離す。
- タッチパッド、ペンタブ、サブモニターの動きを変えない。`src-mobile/dist` は100KB以下。
- コードのコメントは英語で、理由だけを短く。画面と文書は、中学生が読んで分かる日本語。

## Review Focus

- 文章のボタンを押した直後に切断や一時停止 → 貼り付かない。
- クリップボードをほかのソフトが使い続けている → 前にコピーしたものを貼り付けず、カーソルも止まらない。
- 2つの文章のボタンを素早く続けて押す → 1つ目に2つ目の文章が入らない。
- Shiftのボタンに触れたままPCで配置を切り替える → Shiftが離れ、指を離すまで何も押されない。
- 今の形の `deck`（`selected` なし、キーだけのボタン）→ そのまま読める。

---

### Task 1: 配置をPCで切り替える

**Files:** Modify: `src-tauri/src/config/deck.rs`、`config/mod.rs`、`input/engine.rs`、`src-tauri/examples/dev_server.rs`、`src-mobile/index.html`、`src-mobile/src/{deck,main,protocol}.ts`、`style.css`とテスト、`src-desktop/src/{api,deck}.ts`、`index.html`とテスト、`e2e/run.mjs`、`requirements.md`（6章の `0x07`）

**Interfaces — Produces:**
- Rust `Deck { selected: u8, layouts }`、JSONは `deck.selected`。`ClientConfig.layout: u8`、`ClientLayout` に `name` はない
- TS（スマホ）`ClientConfig.layout: number`、`DeckLayout` に `name` はない。`createDeck(out)` は保存先を受け取らない
- TS（PC）`Deck { selected: number; layouts: DeckLayout[] }`
- `dev_server` の命令 `layout 1`〜`layout 3`

- [ ] **Step 1: 失敗するテストを書く**
  - 設定: `selected` がない・`9`・`-1`・`"x"` のファイルは0になり、ほかの部分は残る。`2` は往復する。`reset_layout` は `selected` を変えない。`0x07` に `layout` があり、`layouts[].name` はない。
  - エンジン: 選んでいない配置の「押した」とダイヤルは何も起こさない。`selected` を変えると押し続けているキーが離れ、前の配置の「離した」はあとから届いても害がない。
  - スマホ: `layout` が変わると、その配置のボタンと役割が出て、押しているボタンの「離した」が先に送られる。役割は配置ごとに残る。`#deck-tabs` はない。`layout` が整数の0〜2でなければ設定を受け付けない。
  - PC: タブを選ぶと `change({ deck })` が `selected` だけを変えて呼ばれる。届いた状態の `selected` にタブが合う。名前の入力中にタブを押すと、名前は元の配置に入り、`selected` も変わる（2つとも残る）。
  - e2e: `layout 2` で中身が替わる。Shiftを押したまま `layout 2` で `key ShiftLeft up`。操作できるものはボタンとダイヤルだけ。一時停止中も `layout 2` で表示が替わる。
  - e2eの大きさ: ボタンの間とダイヤルとの間が16px（±1）。ボタンの高さとダイヤルの大きさは下の表の±2px、幅は表より広くならず、8pxより狭くならない。

    | 画面 | ダイヤル | ボタン |
    |---|---|---|
    | 390x760 | 333 | 117x78 |
    | 760x390 | 306 | 134x71 |
    | 1180x746 | 578 | 183x160 |

- [ ] **Step 2: 失敗を確かめる**
- [ ] **Step 3: 実装する** — スマホの配置の保存とその処理は消す。使われなくなるCSSと、タブのためのコメントも消す。設定画面の `#deck-tabs` の `aria-label` は「スマホに出す配置」、下に「選んだ配置が、スマホに出ます。」。
- [ ] **Step 4: 全部のテスト、tsc、clippy、fmt、e2eが通る。スクリーンショット（表の3つと360x640、640x320、820x1106）を見る**
- [ ] **Step 5: コミット** — `feat: the PC chooses the layout of the deck`

### Task 2: 文章を貼り付ける

**Files:** Create: `src-tauri/src/input/clipboard.rs` / Modify: `src-tauri/Cargo.toml`、`config/deck.rs`、`config/mod.rs`、`input/{mod,engine,windows}.rs`、`server/hub.rs`、`app/controller.rs`（型の変更に合わせる分だけ）、`src-tauri/examples/dev_server.rs`、`e2e/run.mjs`

**Interfaces — Produces:**
- `DeckButton { label: String, press: Press }`（`press` は flatten）、`#[serde(untagged)] enum Press { Text { text: Arc<str> か同等 }, Keys { modifiers, key, hold } }`。JSONは設計書の形
- `pub trait Clipboard: Send { fn set_text(&mut self, text: &str) -> Result<(), InputError>; }`、`InputBackend::clipboard(&self) -> Box<dyn Clipboard>`（既定は `Unsupported` を返すもの）
- エンジン: `take_paste(&mut self) -> Option<Arc<str>>`（最後の `handle` が貼り付けを求めたか）、`paste(&mut self, session: u64) -> bool`（同じ接続で左手デバイスのときだけ `Primary + V` を1回押し、押したかを返す）
- ハブ: 専用スレッド1本。`Hub` を弱い参照で持ち、`Hub` がなくなると終わる
- `dev_server`: `set_text` で `clipboard "…"`（`{:?}`）と表示。`--deck` のとき、3番目の配置の12番目を名前「あいさつ」、文章「お世話になっております。\nよろしくお願いします。」にする

- [ ] **Step 1: 失敗するテストを書く**
  - 設定: 文章のボタンの往復、`\r\n` と `\r` は `\n`、NULなどは消えタブは残る、1001文字は1000文字（文字単位、絵文字を含む）、空白だけは空き、名前が空なら最初の空でない行の20文字。キーのボタンは今の形のまま読める。`0x07` に文章が出ず、`hold` は `false`。
  - エンジン: 文章のボタンは `handle` ではキーを1つも押さず、`take_paste` が一度だけ返す。`paste` は `ControlLeft`、`KeyV` を押して離す。押し続けているShiftは残る。違う接続、違う使い方、離せないキーが残っているときは何も押さない。
  - ハブ（待ち時間を短くした `Timing` と、呼び出しを記録するクリップボードで）: 入れてから `Ctrl + V`。失敗が続いた間は押さず、途中で使えるようになれば押す。最長時間を過ぎたらあきらめ、次の貼り付けはできる。待つ間もカーソルが動く。入れている間の切断、一時停止、使い方の変更では押さない。2つ続けると「1つ目、V、間隔、2つ目、V」。待ちを超えた分は捨てる。
  - Windowsだけのテスト: `\n` は `\r\n` になり、終わりにNULが付いたUTF-16になる（変換の関数は、OSに触れない形で分ける）。
  - e2e: `layout 3` で「あいさつ」に触れると `clipboard "お世話に…\nよろしく…"`、`ControlLeft`、`KeyV` の順に出る。
- [ ] **Step 2: 失敗を確かめる**
- [ ] **Step 3: 実装する** — Windowsでは `OpenClipboard(None)`、`EmptyClipboard`、`GlobalAlloc(GMEM_MOVEABLE)`、`SetClipboardData(CF_UNICODETEXT)`、`CloseClipboard`。開いたあとはどの道でも閉じ、渡せなかったメモリは自分で解放する。窓は作らない（知らせを受け取らない窓は、ほかのソフトを待たせる）。
- [ ] **Step 4: テスト、clippy（Linuxと `x86_64-pc-windows-gnu`）、fmt、e2eが通る**
- [ ] **Step 5: コミット** — `feat(input): buttons of the deck that paste a text`

### Task 3: 文章の登録画面

**Files:** Modify: `src-desktop/src/{api,editor,deck}.ts`、`style.css`、`index.html` とそれぞれのテスト

**Interfaces:**
- Consumes: Task 2のJSONの形
- Produces: `api.ts` の `DeckButton = KeyButton | TextButton`（`TextButton { label: string; text: string }`）。`RecordOptions.takesText?: boolean`。`record` の `save` は、`takesText` のときだけ `{ label, text }` も返す

- [ ] **Step 1: 失敗するテストを書く**
  - `takesText` のときだけ「種類」が出る。新しいボタンは「キー」、文章のボタンは「文章」で開く。
  - 「文章」ではキー、動き、一覧が隠れ、欄が出てフォーカスが移る。キーの読み取り中に切り替えると、読み取りは終わり、`recording(false)` が伝わる。
  - 種類を行き来しても両方の入力が残り、保存した方だけが返る。次に開いたときには残っていない。
  - 空白だけでは保存できない。`maxlength` は1000。欄のEnterは改行で、保存しない。名前の欄のEnterは保存する（保存できるときだけ）。
  - 名前が空なら、最初の空でない行の20文字（文字単位）。
  - マスは名前と最初の空でない行を出し、読み上げは「ボタン5：あいさつ、文章を貼り付け」。入れ替え、空にする、初期状態に戻すが、文章のボタンでも動く。
- [ ] **Step 2: 失敗を確かめる**
- [ ] **Step 3: 実装する** — 注意書きは設計書の文のとおり。一番小さいウィンドウ（820x460）でも、ダイアログの「保存」まで届くこと。
- [ ] **Step 4: Webのテスト、tsc、ビルドが通る。明るい表示と暗い表示、通常と最小の大きさのスクリーンショットを見る**
- [ ] **Step 5: コミット** — `feat(desktop): register a text for a button of the deck`

### Task 4: 文書と全体の確認

**Files:** Modify: `requirements.md`、`AGENTS.md`、`README.md`、`docs/images/settings-window.png`、2つの設計書

- [ ] **Step 1: `requirements.md`** — 2章の例外（68行目）、F-43、F-47、F-48、F-29、9章を新しい動きに直す。文章のボタンはF-49として足す。
- [ ] **Step 2: `AGENTS.md`** — 4.2のタブの例外を消す。3章に `clipboard.rs` を足す。
- [ ] **Step 3: `README.md`** — 切り替え方、文章のボタン、気をつけること（コピーしていたものが置き換わる、パスワードを登録しない、`Ctrl + V` が効かないソフトでは使えない）。実機確認の一覧の21を直す。「お絵かき」の画面の画像を同じ大きさ（2160×1280）で撮り直す。
- [ ] **Step 4: 設計書** — この設計書の状態を「実装済み、実機は未確認」にし、前の設計書の状態の行に、この設計書で変わったことを書く。
- [ ] **Step 5: 全部を一度に確かめ、コミット** — `docs: layouts chosen on the PC, and buttons that paste`
