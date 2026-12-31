# ボタンの画像 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 左手デバイスのボタン、ダイヤルの役割、ショートカットバーのボタンに、自分の画像を付けられるようにする。

**Architecture:** 設定画面が画像を縮めてPCに渡し、PCは番号を名前にしてファイルに保存する。設定と `0x07` は番号だけを持ち、スマホは内蔵HTTPサーバーから画像を一度だけ取る。

**Tech Stack:** Rust（Tauri v2、axum 0.8）、Vanilla TypeScript、Vitest、Playwright

**Spec:** `docs/superpowers/specs/2026-12-31-button-images-design.md`

## Global Constraints

- 値は設計書のとおり: 縮めた大きさ256×256以内、元の画像30MBまで、保存する画像512KBまででPNGかWebP、番号は小文字の16進32文字（128ビットの乱数）。
- 画像のファイルの読み書きは、入力の経路、ハブのロック、`async` のスレッドの上で行わない（`spawn_blocking`）。
- `0x07` と設定ファイルに画像の中身を入れない。
- 番号の形でない名前では、ファイルに触らない。
- ボタン、ダイヤル、バーの大きさと間隔を変えない。タッチパッド、ペンタブ、サブモニターの動きを変えない。`src-mobile/dist` は100KB以下。
- 新しい依存を足さない。外部と通信しない。
- 今の設定ファイルをそのまま読む。壊れた `image` は、ボタンのほかの部分を消さない。
- コードのコメントは英語で、理由だけを短く。画面と文書は、中学生が読んで分かる日本語。

## Review Focus

- 画像のファイルが消えている、または読めない → スマホには名前が出て、ボタンは使える。
- 画像の上に指を置いて押し続ける、そのまま動かす → キーは指を離すまで押され、途中で切れない。
- 設定を読めなかった起動 → 画像を1つも消さない。
- 種類をキーから文章に変える、マスを入れ替える、役割の種類を変える → 画像が残る。
- 画像を選んで保存せずに閉じる → ボタンは前のまま。
- スマホで撮った縦向きの写真 → 横倒しにならない。

**途中の変更（2026-12-31）:** 画像を付けたボタンには名前を出さない。下のTaskにある `hideName`、「名前も」「画像だけ」の区別、チェックは作らない。Task 1と2で作った分は、Task 3のあとに消す。

---

### Task 1: 画像の保存と、PCからの送り出し

**Files:** Create: `src-tauri/src/config/images.rs`。Modify: `src-tauri/src/config/{mod,deck,shortcuts}.rs`、`src-tauri/src/server/mod.rs`、`src-tauri/src/app.rs`（と `app/`）、`src-tauri/examples/dev_server.rs`、`src-mobile/src/{protocol,deck}.ts` とテスト（新しい形を受け取るところまで）、`requirements.md`（6章の `0x07`）

**Interfaces — Produces:**
- `ImageId`（小文字の16進32文字だけを受け付ける型。`parse(&str) -> Option<ImageId>`、`Display`、serdeは文字列）
- `ImageStore::new(dir)`、`add(&self, bytes: &[u8]) -> io::Result<ImageId>`、`read(&self, &ImageId) -> io::Result<Vec<u8>>`、`clean(&self, keep: impl Fn(&ImageId) -> bool)`
- `Settings` の中の全部の番号を挙げる関数（片付けに使う）
- `DeckButton { label, image: Option<ImageId>, hide_name: bool, press }`、`Role { label, image, turn }`、`Shortcut { …, image, hide_name }`。JSONは `image`、`hideName`
- `0x07`: `shortcuts[]` は `{ id, label, image?, hideName? }`、`layouts[].dial[]` は `{ label, image? }`、`layouts[].buttons[]` は `{ label, hold, image?, hideName? }`
- `serve(listener, hub, images: Arc<ImageStore>)`、`GET /images/{id}`
- Tauriの命令 `add_image`（本文は画像そのもの。番号を返す）と `get_image { id }`（画像そのものを返す）。どちらも `spawn_blocking`
- `dev_server` の命令 `images`: `src-tauri/icons` のPNGを、選んでいる配置のボタン1（名前も）、ボタン2（画像だけ）、ボタン10（画像だけ、押している間）、役割1、ショートカット1（名前も）、2（画像だけ）に付ける。`images lost`: 保存したファイルだけを消す

- [ ] **Step 1: 失敗するテストを書く**
  - 番号: 31文字、大文字、`../x` は受け付けない。`add` を2回呼ぶと番号が違う。
  - 保存: PNGとWebPは入り、同じ中身が読める。GIF、空、513KBは断り、ファイルを残さない。
  - 片付け: 使われている番号、`.bak` に書かれた番号、`memo.txt` は残り、使われていない番号だけが消える。設定が読めなかったときは何も消えない。フォルダーがなくても失敗しない。
  - 設定: `image` のない今のファイルが読める。`image: "x"` と `image: 5` のボタンは、画像だけがなくなる。画像がなく `hideName: true` のものは `false` になる。`image` は往復し、ないときはJSONに出ない。文章のボタンでも同じ。
  - `0x07`: 上の形になる。画像のない設定では `image` も `hideName` も出ない。
  - HTTP: `/images/<番号>` は200で、`Content-Type` は中身に合い、`Cache-Control` と `nosniff` が付く。知らない番号と形の違う名前（`..%2Fsettings.json` など）は404。LANの外は403。
  - スマホの `parseConfig`: 新しい形を受け付け、`dial` が文字列の並びなら断る。`image` は32文字の16進だけを受け付ける。
- [ ] **Step 2: 失敗を確かめる**
- [ ] **Step 3: 実装する** — 書き込みは一時ファイルから名前を変える。片付けは起動時に、起動を待たせないスレッドで行う。スマホの画面の見た目は、このタスクでは変えない。
- [ ] **Step 4: 全部のテスト、tsc、clippy（LinuxとWindows）、fmt、e2eが通る**
- [ ] **Step 5: コミット** — `feat: images for buttons, kept and served by the PC`

### Task 2: スマホの画面

**Files:** Create: `src-mobile/src/face.ts` とテスト。Modify: `src-mobile/src/{deck,ui}.ts` とテスト、`index.html`、`style.css`、`e2e/run.mjs`

**Interfaces — Consumes:** Task 1の `0x07` の形と `dev_server` の命令。
**Produces:** `paint(target: HTMLElement, { label, image, hideName })` — 名前と画像を1つの要素に描く。ボタン、バー、ダイヤルで同じものを使う。

- [ ] **Step 1: 失敗するテストを書く**
  - 読み込みが終わるまで名前が出て、`load` のあと画像が出る。`hideName` なら名前が隠れ、`aria-label` は名前のまま。`error` のあとは名前だけになる。
  - 画像のないボタンのDOMは今と同じ。
  - 役割を中央のタップで替えると、画像も替わる。前の役割の画像があとから読み込まれても、今の役割には出ない。
  - 画像を変えた `0x07` で、配置を作り直し、押していたボタンの「離した」が先に出る（今の動きのまま）。
  - e2e: `images` のあと、6か所に画像が出る（`naturalWidth > 0`）。画像のあるボタン1を触れるとキーが1回押される。ボタン10の画像の上で押し続けて動かしても `Space` は離れず、指を離すと離れる。選んでいない配置の画像は取りに行かない。`images lost` のあと開き直すと名前が出る。画像を付ける前とあとで、ボタン、ダイヤル、バーの大きさが変わらない（±1px）。
- [ ] **Step 2: 失敗を確かめる**
- [ ] **Step 3: 実装する** — `<img>` は `alt=""`、`draggable=false`、`decoding="async"`、`loading="lazy"`、CSSで `pointer-events: none` と `object-fit: contain`。設計書の「スマホの画面」の表のとおり。
- [ ] **Step 4: 全部のテストとe2eが通る。`dist` の大きさを見る。スクリーンショット（左手デバイスは390x760、760x390、1180x746、640x320。バーは縦、横、ショートカット24個）を見る**
- [ ] **Step 5: コミット** — `feat(mobile): show the images of the buttons`

### Task 3: PCの設定画面

**Files:** Create: `src-desktop/src/image.ts` とテスト。Modify: `src-desktop/src/{api,editor,deck,main}.ts` とテスト、`index.html`、`style.css`

**Interfaces — Consumes:** Task 1の `add_image`、`get_image` とJSONの形。
**Produces:**
- `shrink(file: File): Promise<Blob>` — 256×256以内のWebPかPNG。開けない、大きすぎるときは、画面に出す文のエラー
- `thumbnail(id): HTMLElement` — 番号ごとに一度だけ `get_image` を呼ぶ小さな画像
- `createImageField(…)` — 見本、［画像を選ぶ］、［外す］、エラー。ダイアログと役割の行で同じものを使う
- `RecordOptions.takesImage`

- [ ] **Step 1: 失敗するテストを書く**
  - 大きさ: 4000×3000 → 256×192、100×50 → そのまま、30MBを超えるファイルは開かずに断る。
  - ダイアログ: 画像を選んで保存すると `image` が入る。保存せずに閉じると何も変わらない。外して保存すると `image` も `hideName` もない。保存している間は［保存］が押せない。失敗すると文が出て、前の画像が残る。続けて2つ選ぶと、あとのものになる。閉じたあとに終わった保存は、次に開いたダイアログに出ない。
  - キーから文章に変えても、マスを入れ替えても、役割の種類を変えても、回すキーを変えても、画像が残る。
  - ショートカットの並べ替えで画像が付いて動く。3本指、ホットキー、ダイヤルのキーのダイアログに「画像」は出ない。
  - 同じ番号で `get_image` は1回だけ。読めない画像は、一覧では何も出さない。
- [ ] **Step 2: 失敗を確かめる**
- [ ] **Step 3: 実装する** — CSPは変えない（`data:` を使う）。読み上げの名前とキーボードだけの操作を、今のほかの欄に合わせる。
- [ ] **Step 4: 全部のテスト、tsc、buildが通る。本物のChromiumで、透明なPNG、向きの情報（EXIF）のある縦の写真、SVG、GIF、壊れたファイルを `shrink` に通して中身を見る。スクリーンショット（1080x640と820x460、明るい表示と暗い表示）を見る。820x460でも［保存］に届き、下に続きがあると分かる**
- [ ] **Step 5: コミット** — `feat(desktop): choose an image for a button`

### Task 4: 文書と全体の確認

**Files:** Modify: `requirements.md`、`AGENTS.md`（3章の構成に足したファイルだけ）、`README.md`、設計書

- [ ] **Step 1: `requirements.md`** — F-50として足す。F-43〜F-49、F-29、ショートカットバーの項目、9章のうち、画像で変わるところを直す。
- [ ] **Step 2: `README.md`** — 画像の付け方、使える画像、保存される場所、実機確認の項目。
- [ ] **Step 3: 設計書** — 状態を「実装済み、実機は未確認」にする。
- [ ] **Step 4: 全部を一度に確かめ、コミット** — `docs: images on the buttons`
