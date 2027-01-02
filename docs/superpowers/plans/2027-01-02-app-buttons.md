# アプリを開くボタン Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 左手デバイスのボタンにPCのアプリを登録し、押すとそのアプリが開く。

**Architecture:** ボタンの中身 `Press` に `App` を足す。エンジンは押されたアプリを「開くもの」として残すだけで、ハブがロックの外で `on_open` に渡し、専用スレッドの `Opener` が `Launcher` で順に開く。Windowsの一覧・アイコン・ファイルを選ぶ画面・起動は `src-tauri/src/apps/windows.rs` だけに置き、設定画面はTauriのコマンドで使う。

**Tech Stack:** Rust（`windows` 0.62）、Tauri v2、Vanilla TypeScript、Vitest、Playwright

**Spec:** `docs/superpowers/specs/2027-01-02-app-buttons-design.md`

## Global Constraints

- 遅延が最優先。入力の通り道、ハブのロックの中、`async` のスレッドで、ファイル、COM、起動などの待つ処理をしない。
- 新しい依存を足さない（`windows` クレートの features を足すのはよい）。外部と通信しない。
- スマホのページ（`src-mobile/`）と、`0x07`・`0x0B` の形を変えない。スマホにアプリの `name`、`id`、`path` を送らない。
- OS固有のコードは `src-tauri/src/apps/windows.rs` の中だけ。
- `id` と `path` は、それぞれ1〜1000文字で制御文字を含まない。`path` は完全な場所で、拡張子は `.exe` か `.lnk`（大文字小文字は問わない）。両方あれば `id` を使う。合わないボタンは空きにする。
- 名前（`label`）は20文字まで。同じアプリは、前に開いてから1秒たつまで開かない。待たせるのは4つまで。
- 文言は設計書のとおり：「アプリを選ぶ」「ファイルから選ぶ」「アプリを開く」「アプリの一覧を読み込めませんでした。ファイルから選んでください。」「「〇〇」を開けませんでした。」
- ログや標準出力に、アプリの名前や場所を出さない（`dev_server` は除く）。
- コードのコメントは英語で、今のコードの書き方に合わせる。コミットにモデル名を書かない（決まった末尾の行は除く）。
- cargo は2つ同時に動かさない。遅い確認は、pnpm側とcargo側を同時に動かして短くする。

## Review Focus

- ボタンを続けて何度も押す：アプリは1つだけ開き、押した分が後からまとめて開かない（Task 1）。
- 起動に時間がかかる、管理者の許可を待っている：その間もカーソルとほかのボタンが動く（Task 1）。
- 登録した後でアプリが消えた：何も壊れず、通知が1つ出る（Task 2）。
- アイコンを読んでいる途中で、別のアプリを選ぶ、種類を変える、ダイアログを閉じる：前のアプリのアイコンが付かない（Task 3）。
- 一覧が200個あっても、開いた直後から検索と選択ができる（Task 3）。

---

### Task 1: 設定、押したときの流れ、順番に開くスレッド（OS非依存）

**Files:**
- Create: `src-tauri/src/apps/mod.rs`（型、確かめ方、`Launcher`、OSの選択）、`src-tauri/src/apps/opener.rs`、`src-tauri/src/apps/unsupported.rs`
- Modify: `src-tauri/src/lib.rs`、`src-tauri/src/config/deck.rs`、`src-tauri/src/config/mod.rs`（テスト）、`src-tauri/src/input/engine.rs`、`src-tauri/src/server/hub.rs`、`src-tauri/examples/dev_server.rs`、`e2e/run.mjs`

**Interfaces — Produces:**

```rust
// apps/mod.rs
/// An app a button opens: by `id` as Windows lists it, or by the place of its file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct App {
    #[serde(default)] pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub path: Option<String>,
    /// The button's image is the icon of this app, and goes when another is chosen.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub icon: bool,
}
impl App {
    /// Cleans the name; false if there is nothing that may be opened.
    pub fn tidy(&mut self) -> bool;
    /// Of a file the user chose: the name is that of the file without its extension.
    pub fn of_file(path: &str) -> Option<App>;
    /// The same app, whatever it is called.
    pub fn is_same(&self, other: &App) -> bool;
}
pub enum Failure { /** The user said no to Windows. */ Refused, Failed }   // Debug, Clone, Copy, PartialEq, Eq
pub trait Launcher: Send { fn open(&mut self, app: &App) -> Result<(), Failure>; }
pub fn platform_launcher() -> Box<dyn Launcher>;    // 今は unsupported だけ。いつも Err(Failure::Failed)

// apps/opener.rs
pub struct Opener { .. }        // Send + Sync
impl Opener {
    pub fn start(launcher: Box<dyn Launcher>, failed: impl Fn(&App) + Send + 'static) -> Opener;
    /// Never waits.
    pub fn open(&self, app: Arc<App>);
}

// config/deck.rs: Press の先頭に
App { app: Arc<App> },
// input/engine.rs
pub fn take_open(&mut self) -> Option<Arc<App>>;
// server/hub.rs — navigated / on_navigation と同じ形（OnceLock、最初の1つだけ）
pub fn on_open(&self, tell: impl Fn(Arc<App>) + Send + Sync + 'static);
```

- [ ] **Step 1: 失敗するテストを書く**（それぞれのファイルの `mod tests`）
  - `apps`: `tidy` が受けるもの — `id` `Microsoft.WindowsNotepad_8wekyb3d8bbwe!App`、`{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\notepad.exe`、`path` `C:\Tools\a.EXE`、`c:\x\b.lnk`、`\\server\share\a.exe`。断るもの — どちらもない、空、1001文字、`\n` を含む、`a.exe`、`\a.exe`、`C:a.exe`、`C:/a.exe`、`\\?\C:\a.exe`、`\\.\pipe\a.exe`、`C:\a.bat`、`C:\a.exe.txt`、`C:\a`。1000文字（文字数で数える）は受ける。両方あれば `path` が `None` になる。`http://` か `https://` で始まる `id`（大文字小文字を問わない）は断る。`steam://` は受ける。
  - `apps`: `of_file(r"C:\Tools\My Tool.lnk")` の `name` は `My Tool`。名前は前後の空白と制御文字を取り、100文字まで。空なら `アプリ`。
  - `opener`（時間は `with_timing` で短くし、`Launcher` は数を数える偽物）: 順に開く。同じアプリを続けて押すと1回だけ。**前の起動が終わってから**1秒以内に押された同じアプリは開かない（起動が遅い間に押された分も開かない）。別のアプリは開く。`name` だけ違う同じ `id` は同じアプリ。`open` はふさがっている `Launcher` の間も戻る。5つ目の待ちは捨てる。5秒より長く待った分は開かない。`Failed` は `failed` が1回呼ばれ、`Refused` は呼ばれない。`Launcher` がパニックしても、次のアプリは開く。
  - `config/deck`: 設計書の2つのJSONの往復（フィールドの順は `label`、`image`、`join`、`app`）。`app` と `text` やキーがあるときは `app`。合わない `app` のボタンは `None`。空の `label` は `app.name` の先頭20文字。`image` のないボタンの `icon` は `false` に直る。
  - `config/mod`: `0x07` のJSONに、`app`、`id`、`path` の中身が出ない。ラベル、画像、`join` は出る。
  - `engine`: 押すと `take_open` が1回だけ返し、キーも `take_paste` も出ない。離しても出ない。別の接続、選んでいない配置、ほかの使い方、隠れたマスでは返さない。次の出来事の `handle` で前の分は消える。
  - `hub`: 押すと `on_open` が1回呼ばれ、呼ばれている間に状態のロックが空いている（中で `hub.status()` と `hub.settings()` を呼ぶ）。一時停止中は呼ばれない。
- [ ] **Step 2: 失敗を確かめる** — `cd src-tauri && cargo test --lib apps deck`（コンパイルできないのも失敗に数える）
- [ ] **Step 3: 実装する**
  - 制御文字が入った `id`・`path` は、取り除かずに断る（別の場所になるため）。
  - `Opener` は `sync_channel(4)` と1本のスレッド。送るのは押した時刻つき、`try_send`。比べるのは「押した時刻」と「前の起動が終わった時刻＋1秒」。値は `struct Timing { gap: Duration, patience: Duration }`（1秒、5秒）。
  - `Hub::handle` は、`take_paste` と並べて `take_open` を取り、ロックを放した後に `opened` を呼ぶ。
  - `deck.rs` のコメント（"tells the two apart"）も3つに合わせて直す。
- [ ] **Step 4: `dev_server` と e2e**
  - `dev_server`: `open "<name>"` と1行書く `Launcher` を `Opener` に入れ、`hub.on_open` につなぐ。標準入力の `app` で、選んでいる配置の3番目のボタンを、ラベル `メモ帳`、`id` `Microsoft.WindowsNotepad_8wekyb3d8bbwe!App` のアプリにし、`set app` と書く。先頭の説明も直す。
  - e2e: 今の「つなげたボタン」の後に、新しい接続を増やさない形で1つ足す。`app` → ボタン3に2回続けて触れる → `open "メモ帳"` が1行だけ。続けて指を動かさずにほかのキーのボタンが動く。スマホが受けた `0x07` に `WindowsNotepad` がない。全体で75秒の制限に収める（今は約63秒）。
- [ ] **Step 5: 全部を確かめる** — `pnpm build:web`、`cargo test`、`cargo clippy --all-targets -- -D warnings`、`cargo fmt --check`、Windows向けclippy（`CARGO_TARGET_DIR=/tmp/claude-0/s/674254826392/scratchpad/target-win cargo clippy --target x86_64-pc-windows-gnu --all-targets -- -D warnings`）、e2e（`e2e/run.mjs`）
- [ ] **Step 6: コミット** — `feat: open an app from a button of the left-hand device`

---

### Task 2: Windowsの一覧、アイコン、ファイルを選ぶ画面、起動

**Files:**
- Create: `src-tauri/src/apps/windows.rs`、`src-tauri/src/apps/icon.rs`（OS非依存の画素の変換）
- Modify: `src-tauri/src/apps/mod.rs`、`src-tauri/src/apps/unsupported.rs`、`src-tauri/src/app.rs`、`src-tauri/Cargo.toml`（featuresだけ）

**Interfaces:**
- Consumes: Task 1の `App`、`Launcher`、`Failure`、`Opener::start`、`Hub::on_open`
- Produces:

```rust
// apps（Windowsとunsupportedの両方。どれも待つので spawn_blocking で呼ぶ）
pub fn list() -> Result<Vec<App>, Failure>;                 // id のあるものだけ。並べ替えは画面がする
pub fn icon(app: &App, side: u32) -> Result<Icon, Failure>;
pub fn choose(owner: isize) -> Result<Option<App>, Failure>; // None はキャンセル
// apps/icon.rs
pub struct Icon { pub width: u32, pub height: u32, pub rgba: Vec<u8> }
/// From Windows' premultiplied BGRA. Without any alpha at all it is taken as opaque.
pub fn from_bgra(width: u32, height: u32, bgra: &[u8]) -> Option<Icon>;   // 長さが合わなければ None
impl Icon { /** width, height (u32, Little Endian), then RGBA. */ pub fn to_bytes(&self) -> Vec<u8>; }
```

Tauriのコマンド（`generate_handler!` に足す）:

```rust
async fn list_apps() -> Result<Vec<App>, ()>
async fn app_icon(app: App, side: u32) -> Result<Response, ()>   // side は 16..=256 に収める。app は tidy してから使う
async fn choose_app(window: WebviewWindow) -> Result<Option<App>, ()>
```

- [ ] **Step 1: 失敗するテストを書く**
  - `icon`（OS非依存）: 不透明、半透明（前もって掛けた色を元に戻し、255で止める）、全部のアルファが0なら不透明、長さ違いは `None`、`to_bytes` の並び。
  - `windows.rs` の `#[cfg(test)]`（CIのWindowsで動く。ここではWineで動かせるものを動かす）: `list()` が空でなく、どれも `tidy` を通り、URLのものがない。`%SystemRoot%\System32\notepad.exe` のアイコンが64×64で、すべて透明ではない。ない `path` とない `id` は `open` で `Failed`、画面を出さずに返る。一覧にある場所の外を指す `id`（`..\`、絶対の場所）は `Failed`。**テストでアプリを実際に開かない。**
  - Wineが `shell:AppsFolder` を持たないなどでできないものは、テストを消さず、`#[ignore]` もせず、報告に「Wineではこの理由で動かない」と書く。
- [ ] **Step 2: 実装する**（COMは、そのスレッドで初期化し、`Drop` で戻す小さな型にまとめる。`display/windows/mod.rs` の `elevated` が手本）
  - 一覧: `SHGetKnownFolderItem(FOLDERID_AppsFolder)` → `BindToHandler(BHID_EnumItems)`。`id` は `SIGDN_PARENTRELATIVEPARSING`、名前は `SIGDN_NORMALDISPLAY`。1つ読めなくても、残りは返す。WebページのURL（`http(s)://` の `id`、または `PKEY_Link_TargetParsingPath` が `http(s)://`）は外す。
  - 起動（`id`）: AppsFolderの中の項目として解決し、**親がAppsFolderそのもので、`SIGDN_PARENTRELATIVEPARSING` が `id` と同じ（大文字小文字は問わない）**ことを確かめてから、その項目のID一覧を `SEE_MASK_IDLIST` で `ShellExecuteExW` に渡す。URLのものは断る。起動の前に `tidy` と同じ確かめをする。
  - 起動（`path`）: `lpFile` に場所、`lpDirectory` にその親。引数は渡さない。
  - どちらも `SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI`、`SW_SHOWNORMAL`、verb なし。`ERROR_CANCELLED` は `Refused`。
  - アイコン: `IShellItemImageFactory::GetImage(side, SIIGBF_ICONONLY)` → `GetDIBits`（上から下、32bit）→ `from_bgra`。`HBITMAP` とDCは必ず放す。
  - ファイルを選ぶ: `IFileOpenDialog`。`FOS_NODEREFERENCELINKS | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR`、種類は「アプリ」`*.exe;*.lnk`、タイトルは「アプリを選ぶ」。STAで動かし、`owner` は設定画面の `hwnd`。キャンセルは `Ok(None)`。
  - `app.rs` の `start`: `Opener::start(platform_launcher(), 通知)` を作り、`hub.on_open` につなぐ。通知は `announce` と同じ出し方で、本文は `「{name}」を開けませんでした。`（文を作る所は関数にしてテストする）。
- [ ] **Step 3: 確かめる** — Task 1の Step 5 と同じ全部。加えて、`x86_64-pc-windows-gnu` でビルドしたテストをWineで動かす（`WINEPREFIX` はスクラッチの下。`CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUNNER=wine`）。
- [ ] **Step 4: コミット** — `feat: list, show and open the apps of Windows`

---

### Task 3: 設定画面（種類「アプリ」とアプリの一覧）

**Files:**
- Create: `src-desktop/src/apps.ts`、`src-desktop/src/apps.test.ts`
- Modify: `src-desktop/index.html`、`src-desktop/src/{api,editor,deck,image}.ts`、`src-desktop/src/style.css`、`src-desktop/src/{editor,deck}.test.ts`

**Interfaces:**
- Consumes: コマンド `list_apps`、`app_icon`（`{ app, side }`、応答は幅と高さ（u32、Little Endian）とRGBA）、`choose_app`
- Produces:

```ts
// api.ts
export interface App { name: string; id?: string; path?: string; icon?: boolean }
export interface AppButton { label: string; image?: string; join?: Join; app: App }
export type DeckButton = KeyButton | TextButton | AppButton;
export const listApps, appIcon, chooseApp   // get_image と同じく、応答は ArrayBuffer か number[]
// apps.ts
export function appIcon(app: App, side: number): Promise<HTMLCanvasElement>; // 壊れた応答は失敗にする
export function createAppPicker(): { choose(): Promise<App | null> };
// image.ts（draw の終わりの圧縮を取り出す。動きは変えない）
export function encode(canvas: HTMLCanvasElement): Promise<Blob>;
```

- [ ] **Step 1: 失敗するテストを書く**
  - 一覧（`#app-picker`、見出し「アプリを選ぶ」、`showModal`）: 開くと検索の欄にフォーカス、読み込み中は「読み込み中…」。名前の順（`Intl.Collator('ja')`）。検索は大文字小文字、全角半角（NFKC）、ひらがなとカタカナを区別せず、空白で区切った語をすべて含むもの。合うものがなければ「見つかりません」。↓で最初の項目、↑↓で移動、先頭で↑は検索の欄、Enterとクリックで選ぶ。検索の欄のEnterは、合うものが1つのときだけ選び、それ以外は何もしない。Escと［キャンセル］は `null`、後ろの編集ダイアログは開いたまま。読み込みに失敗したら、決まった文。［ファイルから選ぶ］は `chooseApp`、`null` なら一覧に残る。選ぶ画面が開いている間は、ほかのボタンを押せない。閉じた後に届いた一覧や応答は、次に開いた一覧に混ざらない。
  - 項目のアイコンは32px（`side` は `32 * devicePixelRatio` を切り上げ）。見えている分から1つずつ読む（`IntersectionObserver`。ない環境では上から順）。読めないときは `#i-app` のマーク。同じアプリは2回聞かない（失敗は覚えない）。
  - 編集ダイアログ: 「種類」に「アプリ」（`#editor-kind-app`）。アプリを選ぶまで［保存］は押せない。選ぶと名前とアイコンが出て、名前の欄の薄い文字がアプリの名前（20文字まで）になる。保存の形は `{ label, image?, join?, app }` で、`app` は `name`、`id` か `path`、`icon`（trueのときだけ）の順。種類を行き来しても、キー、文章、アプリの入力と、それぞれの名前が残る。
  - 画像: 自分で選んだ画像がないときだけ、256pxのアイコンを `encode` → `addImage` して付け、`icon: true`。別のアプリを選ぶと新しいアイコンに変わる。自分で選んだ画像は変わらず `icon` は付かない。［外す］で、どちらもなくなる。キーや文章に切り替えると自動の画像は見えず、保存もされない。読んでいる間は［保存］を押せず、別のアプリを選ぶ、［外す］、閉じるで、前の読み込みは捨てる。読めなければ画像なしで保存できる。
  - マス: アイコン、名前、「アプリを開く」。読み上げは `ボタンN：メモ帳、アプリを開く`。入れ替え、つなげる、空にするが、ほかのボタンと同じに動く。
- [ ] **Step 2: 失敗を確かめる** — `pnpm --filter ./src-desktop test`
- [ ] **Step 3: 実装する**
  - 画像は2つに分けて持つ：自分で選んだ `own` と、自動の `auto`。見せて保存するのは `own ?? (種類がアプリなら auto)`。開いたとき、`app.icon` が `true` なら `image` は `auto`、そうでなければ `own`。
  - ショートカットバーの編集とダイヤルでは、「アプリ」を出さない（`takesApp` を足す）。
  - 一覧は `<ul>` の中の `<button type="button">`。見た目は今のダイアログに合わせ、アイコンは `index.html` の `<symbol>` に足す。低いウィンドウでも、検索の欄と下のボタンが見え、一覧だけが巻き取れる。
- [ ] **Step 4: 見た目を確かめる** — `src-desktop` をVite等で開き、Tauriの呼び出しを偽物に替えて、Chromiumで編集ダイアログと、200個の一覧の画面を撮って見る（幅は普段の大きさと最小の大きさ）。画像は報告に場所を書く。
- [ ] **Step 5: 全部を確かめる** — 両方の `tsc --noEmit`、Vitest、`pnpm build:web`、`cargo test`
- [ ] **Step 6: コミット** — `feat: choose an app for a button in the settings window`

---

### Task 4: 文書と全体の確認

**Files:** `requirements.md`、`README.md`、`AGENTS.md`、`docs/superpowers/specs/2027-01-02-app-buttons-design.md`

- [ ] `requirements.md`: F-53「アプリを開くボタン」を足し、F-47、F-48、F-50、F-29、`0x07` と `0x0B` の説明、スコープの一覧を合わせる。
- [ ] `AGENTS.md`: 第3章に `apps/`（`mod.rs`、`opener.rs`、`icon.rs`、`windows.rs`）と `src-desktop` の説明、4.3と6章のチェックに `apps/`、第7章のF番号の範囲。
- [ ] `README.md`: 使い方、`dev_server` の `app`、実機での確認リストの24番（開いたアプリが前に出るか：閉じているとき、開いているとき、全画面のソフトの上。Storeのアプリ、普通のアプリ、`.exe`、`.lnk`。消したアプリの通知。管理者の許可がいるアプリ。一覧の速さ）。**実機ではまだ確かめていない**と書く。
- [ ] 設計書: 状態を「実装済み、実機は未確認」にし、作りながら決めた点（`icon` の印、5秒より長く待った分は開かない、`Launcher` は開くことだけ）を足す。
- [ ] 全部のチェックをもう一度動かす。
- [ ] コミット — `docs: buttons that open an app`
