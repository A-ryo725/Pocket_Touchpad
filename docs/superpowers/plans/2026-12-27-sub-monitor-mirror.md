# サブモニター（試作と複製） Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 仮想モニターが実機で使えるかを確かめ、並行して、ドライバなしの「サブモニター（メイン画面と同じ）」を、触れて操作できる形で作る。

**Architecture:** 設定の `pen_mode` を3つの使い方 `Mode` に置き換え、映像はF-42の `screen::Mirror` をそのまま使う。端末の指は新しいフレーム `0x0A` で届き、`InputEngine` が触れている指を持ち、`InputBackend` がWindowsのタッチとして注入する。

**Tech Stack:** Rust、`windows` 0.62、Vanilla TypeScript、Vitest、Playwright

**Spec:** `docs/superpowers/specs/2026-12-27-sub-monitor-design.md`

## この計画の範囲

設計書の「進め方」の1（試作）と2（使い方の選択と複製）。3（拡張: ドライバの導入画面、モニターの出し入れ、`view`、解像度選び、10秒待ち）と4（配る準備）は、Task 2の結果を受けて別の計画にする。結果で方法が変わるため。

- **Task 1〜2** は捨てるブランチ `claude/monitor-spike` で行う。土台は `origin/claude/charming-thompson-yocmki`。F-42のマージを待たない。mainには入れない。
- **Task 3〜7** は、F-42が実機で確認され、mainに入ってから始める。Task 2とは互いに待たない。

## Global Constraints

- `0x0A` は7バイト固定、Little Endian: `id: uint8`（0〜9）, `phase: uint8`（0:離れた, 1:触れた, 2:動いた, 3:取り消し）, `x: uint16`, `y: uint16`。範囲外は不正なフレーム。
- 指の動きは、指ごとに最新だけを最大120Hz（8ms間隔）で送る。触れた・離れた・取り消しは、まとめず順番どおりに送る。
- 触れている間は50msごとに注入し直す。
- 操作の経路にJSON、待ち合わせ、ファイルの読み書きを足さない。
- 切断、タイムアウト、一時停止、使い方の変更で、触れている指とペンをすべて取り消す。
- 使い方の初期値は「タッチパッド」。スマホ側に設定UIを置かない。
- `src-mobile/dist` は100KB以下、`PocketPad.exe` は15MB以下。
- OS固有のコードは `input/` と `screen/windows/` の中だけ。Windows 10 1809以降。
- 各Taskの終わりに `cargo test`、`cargo clippy --all-targets -- -D warnings`、`pnpm -r exec tsc --noEmit`、`pnpm -r test` がすべて通ること。Windowsだけの部分はCIで確かめる。

## Review Focus

1. 前の版で `penMode: true` にしていた人が更新する → ペンタブのまま開き、ほかの設定も消えない（Task 3）
2. 指を置いたままWi-Fiが切れる → PCでタッチが押しっぱなしにならない（Task 5）
3. 2本の指のうち1本だけ離す、または1本が手のひらとして取り消される → 残りの指は続く（Task 5、6）
4. メイン画面の左や上に別のモニターがある → タッチとペンが正しい位置に届く（Task 5）
5. 触れた指が映像の外へ出る、余白から始まる → 外に出たら端で止まり、余白から始まったものは送らない（Task 6）

---

### Task 1: 仮想モニターの試作（捨てる）

**Files（`claude/monitor-spike` だけ）:**
- Create: `src-tauri/examples/monitor_spike/main.rs`, `src-tauri/examples/monitor_spike/driver/`（26.12.3のx64パッケージの4ファイルと `LICENSE`）
- Modify: `src-tauri/Cargo.toml`（`windows` の機能: `Win32_Devices_DeviceAndDriverInstallation`, `Win32_Devices_Display`, `Win32_Security`）, `src-tauri/src/screen/windows/gpu.rs`, `.github/workflows/ci.yml`

**Interfaces（Produces）:** コマンド `monitor_spike <install|uninstall|status|attach|detach|touch>`。成功は終了コード0、失敗は0以外と、Windowsのエラー番号。

- [ ] **Step 1: ドライバを置く** — `https://github.com/VirtualDrivers/Virtual-Display-Driver/releases/download/26.12.3/VirtualDisplayDriver-x64.Driver.Only.zip`。zipのSHA-256が `9238068c6288e05445381e7bfb111d71e1a554d44f5f9293d5156d181c83c066` と一致しなければ止める。`vdd_settings.xml` だけを、枚数1、60Hz、設計書の6つの解像度に書き換える。
- [ ] **Step 2: `install` / `uninstall` を作る**（管理者で実行）
  - `%ProgramFiles%\PocketPad\display` に4ファイルを出し、`HKLM\SOFTWARE\MikeTheTech\VirtualDisplayDriver` の `VDDPATH` に書く。
  - `Root\MttVDD` のデバイスがすでにあれば、何も変えず「すでにあります」と出して終わる。
  - `SetupDiCreateDeviceInfoW`（Displayクラス、`DICD_GENERATE_ID`）→ `SPDRP_HARDWAREID` → `DIF_REGISTERDEVICE` → `UpdateDriverForPlugAndPlayDevicesW`。証明書は登録しない。
  - `uninstall` はデバイス、ドライバパッケージ、フォルダー、レジストリの値を消す。
- [ ] **Step 3: `status` / `attach` / `detach` を作る**（管理者にしない）
  - `QueryDisplayConfig(QDC_ALL_PATHS)` と `DISPLAYCONFIG_ADAPTER_NAME` で、アダプターのパスに `MttVDD` を含むものを探す。
  - `attach` は右端に1440×1080で加え、`SDC_SAVE_TO_DATABASE` を付けない。`detach` はその経路だけを外し、付ける。
  - `status` は、見つかったか、つながっているか、`\\.\DISPLAYn`、位置、大きさを1行ずつ出す。
- [ ] **Step 4: `touch` を作る** — 仮想モニターの四隅から100pxと中央の5か所を、1秒おきにタッチする。座標は、画面の位置から仮想デスクトップの左上（`SM_XVIRTUALSCREEN` / `SM_YVIRTUALSCREEN`）を引いた値。
- [ ] **Step 5: 取り込む画面を選べるようにする** — `Gpu::of_main_screen` は、環境変数 `POCKETPAD_SPIKE_DISPLAY`（例 `\\.\DISPLAY3`）があれば `DXGI_OUTPUT_DESC::DeviceName` がそれと同じ画面を返す。
- [ ] **Step 6: CIで動かす** — Windowsのジョブで `install`、`status`、`attach`、`status`、`detach`、`status`、`uninstall` の順に動かし、出力を残す。確認画面で止まる可能性があるので、このステップは5分で打ち切り、失敗してもジョブは続ける。`monitor_spike.exe` と、`film` 用の `PocketPad.exe` を成果物に上げる。
- [ ] **Step 7: コミットしてpushし、CIの出力を読む** — `test: try out a virtual monitor with a throwaway example`

### Task 2: 実機で確かめる（ここで一度止まる）

**Files:** Modify: `docs/superpowers/specs/2026-12-27-sub-monitor-design.md`（「試作の結果」を加える。これは作業ブランチに入れる）

利用者のPCと端末で行う。手順を1行ずつのコマンドで渡し、結果を聞く。始める前に、画面が黒くなったときの直し方（セーフモードで「Virtual Display Driver」を削除）を伝える。

- [ ] **Step 1: 入れる** — 出た確認画面の種類と文言、ドライバが動いたか
- [ ] **Step 2: 出し入れ** — 管理者でなくてもできるか。ほかの画面の位置が変わらないか。`detach` のあとに再起動しても外れたままか。`attach` のまま再起動するとどうなるか
- [ ] **Step 3: 映す** — `attach` のあと `status` で出た名前を `POCKETPAD_SPIKE_DISPLAY` に入れてPocketPadを起動し、ペンタブモードと「PCの画面を映す」をオンにする。映るか、文字が読めるか、遅れがF-42のときと同じくらいか
- [ ] **Step 4: 触れる** — `touch` の5か所が正しいか。仮想モニターを左側に動かしても正しいか
- [ ] **Step 5: 端末の画面** — 10分触らずに映し続けて、自動で消えないか（iPadとAndroid。使う端末だけ）
- [ ] **Step 6: 消す** — `uninstall` のあと、デバイス マネージャーに残っていないか
- [ ] **Step 7: 結果を設計書に書き、利用者に見せる** — だめだった項目は、設計書の「だめだったとき」の案を示して選んでもらう。**選んでもらうまで拡張の計画は書かない。**

### Task 3: 使い方の選択

**Files:**
- Modify: `src-tauri/src/config/mod.rs`, `src-tauri/src/input/engine.rs`, `src-tauri/examples/dev_server.rs`, `src-tauri/tests/{server,screen}.rs`, `src-mobile/src/{protocol,ui,main}.ts`, `src-desktop/index.html`, `src-desktop/src/{api,settings}.ts`, `src-desktop/src/style.css`, `requirements.md`
- Test: 同じ場所の既存のテスト

**Interfaces（Produces）:**
- Rust `pub enum Mode { Touchpad, Pen, Monitor }`（JSONは小文字、初期値 `Touchpad`）、`Settings::mode: Mode`。`pen_mode` は消す
- `Settings::shows_screen(&self, paused: bool) -> bool`: `Touchpad` は常に `false`、`Pen` は `mirror_screen && !paused`、`Monitor` は常に `true`
- TS `type Mode = 'touchpad' | 'pen' | 'monitor'`、`ClientConfig.mode: Mode`、デスクトップの `Settings.mode: Mode`。`penMode` は消す

- [ ] **Step 1: 失敗するテストを書く**
  - `{"penMode":true,"pointerSpeed":2.0}` は `Mode::Pen` で、`pointer_speed` は2.0。`{"penMode":false}` と `{}` は `Touchpad`。`{"penMode":true,"mode":"monitor"}` は `Monitor`。保存したJSONに `penMode` がない。
  - `shows_screen` は、`Mode` × `mirror_screen` × `paused` の12通りが上の決まりどおり。
  - engine: `Pen` → `Monitor` など、どの切り替えでも押しているボタンとペンが離れる。
  - TS: `mode` のない設定と、知らない `mode` は `parseConfig` が `null`。
  - 設定画面: 3つの選択肢から選ぶと `{ mode: 'monitor' }` を送る。「PCの画面を映す」は `mode` が `pen` のときだけ押せる。
- [ ] **Step 2: 実行し、失敗を見る** — `cargo test`、`pnpm -r test`
- [ ] **Step 3: 実装する**
  - 前の設定は、`Settings` にする前のJSONで直す: `mode` がなく `penMode` が `true` のときだけ `mode` を `"pen"` にする。
  - 設定画面は「使い方」の `fieldset` を作り、`penMode` のスイッチを3つのラジオボタンに置き換える。文言は「タッチパッド／指でカーソルを動かします」「ペンタブ／ペンだけで描けます」「サブモニター／メインの画面を映し、触れて操作できます」。「PCの画面を映す」と `#screen-problem` もここに移す。
  - `bindControls` / `showSettings` はラジオボタンに対応させる。
  - スマホ側は `penMode` を見ている所を `mode` に変える。`#sheet` の文字は `pen` が「ペンタブモード」、`monitor` が「サブモニター」。クリックボタンは `touchpad` のときだけ出す。
- [ ] **Step 4: `requirements.md`** — F-43を加え、F-41、F-42、`0x07` の `penMode` を `mode` に直す
- [ ] **Step 5: 全チェックを通してコミット** — `feat: choose between touchpad, pen tablet and second monitor`

### Task 4: タッチのフレーム

**Files:**
- Modify: `src-tauri/src/protocol/mod.rs`, `src-mobile/src/protocol.ts`, `requirements.md`
- Test: `src-tauri/src/protocol/mod.rs`, `src-mobile/src/protocol.test.ts`

**Interfaces（Produces）:**
```rust
pub enum TouchPhase { Up, Down, Move, Cancel } // 0, 1, 2, 3
pub struct TouchSample { pub id: u8, pub phase: TouchPhase, pub x: u16, pub y: u16 }
ClientEvent::Touch(TouchSample)
pub const MAX_TOUCHES: usize = 10;
```
```ts
export const enum TouchPhase { Up, Down, Move, Cancel }
export function encodeTouch(id: number, phase: TouchPhase, x: number, y: number): ArrayBuffer
```

- [ ] **Step 1: 失敗するテストを書く** — RustとTSで同じ値を使う: `id 9, Down, x 0x1234, y 0xFFFF` は `0A 09 01 34 12 FF FF`。4つの `phase` と `x`/`y` の0と65535の往復。`id` 10と `phase` 4は `DecodeError::Value`。6バイトと8バイトは `DecodeError::Length`。
- [ ] **Step 2: 失敗を見る** — `cargo test protocol`、`pnpm --dir src-mobile test`
- [ ] **Step 3: 実装する**（engineは、この時点では `Touch` を無視する）
- [ ] **Step 4: `requirements.md` に `0x0A` とF-46を加える**
- [ ] **Step 5: 全チェックを通してコミット** — `feat: add the frame for touches`

### Task 5: タッチの注入

**Files:**
- Create: `src-tauri/src/input/windows/touch.rs`
- Modify: `src-tauri/src/input/{mod,engine,windows,unsupported}.rs`, `src-tauri/src/input/windows/pen.rs`, `src-tauri/src/server/{hub,session}.rs`, `src-tauri/examples/dev_server.rs`, `src-tauri/tests/{server,screen}.rs`

**Interfaces:**
- Consumes: Task 3の `Mode`、Task 4の `TouchSample`
- Produces:
```rust
pub struct Contact { pub id: u8, pub x: u16, pub y: u16, pub phase: TouchPhase }
// InputBackend に加える
/// 触れている指すべて。変わらない指は `Move`。Errのあとは、どの指も触れていない。
fn touch(&mut self, contacts: &[Contact]) -> Result<(), InputError>;
/// 触れている指をすべて取り消す。失敗しない。
fn touch_cancel(&mut self);
```
- `InputEngine::pen_active` → `pointer_active`、`refresh_pen` → `refresh_pointers`、`Timing::pen_refresh` → `pointer_refresh`。ペンとタッチの両方を扱う。値が50msより長ければ50msにする
- `dev_server` の出力: `touch 0 down 100 200`（`down`/`move`/`up`/`cancel`。変わった指だけ）と `touch cancel`

- [ ] **Step 1: 失敗するテストを書く（engine）**
  - `Down(0)`、`Down(1)`、`Up(0)`: 3回目の `contacts` は `[0: Up, 1: Move]`。続く `Move(1)` は `[1: Move]` だけ。`Up(0)` を `Cancel(0)` に変えても指1は続く。
  - 触れていない指の `Move` / `Up` / `Cancel` は何も呼ばない。触れている指への `Down` は `Move` として扱う。
  - `Touch` は `Monitor` のときだけ受け付ける。`Pen` は `Pen` と `Monitor`。`Move`、`Button`、`Scroll`、`Pinch`、`Gesture` は `Touchpad` だけ。
  - `end_session`、`release_all`、使い方の変更で `touch_cancel` が1回呼ばれ、触れていなければ呼ばれない。
  - `touch` が失敗したあとの `Move` は無視され、次の `Down` から戻る。
- [ ] **Step 2: 失敗するテストを書く（サーバー）** — 指を置いたまま接続を切る、黙る、一時停止する: どれも `touch cancel` になる。動かさない指は送り直される。`Monitor` で一時停止しても、映像は続く。
- [ ] **Step 3: 失敗を見る** — `cargo test`
- [ ] **Step 4: engineとサーバーを実装する** — 指は `[Option<(u16, u16)>; MAX_TOUCHES]` で持ち、渡す配列もスタックに置く。セッションの `pen_said` は `Touch` でも更新する。
- [ ] **Step 5: Windowsの注入を実装する**
  - `CreateSyntheticPointerDevice(PT_TOUCH, 10, POINTER_FEEDBACK_DEFAULT)` を最初のタッチで作る。`Down` は `INRANGE|INCONTACT|DOWN`、`Move` は `INRANGE|INCONTACT|UPDATE`、`Up` は `UP`、`Cancel` は `UP|CANCELED`。取り消しに失敗したらデバイスを捨てる。
  - 位置の計算は `input/windows.rs` の `fn pixel_at(x: u16, y: u16, screen: Rect, origin: (i32, i32)) -> POINT` にまとめ、ペンも使う。`screen` はメイン画面、`origin` は `SM_XVIRTUALSCREEN` / `SM_YVIRTUALSCREEN`。
  - テスト: 1920×1080、`origin (0, 0)` で両端が0と1919、0と1079。`origin (-1280, -200)` なら左上は `(1280, 200)`。`TouchPhase` ごとのフラグ。
- [ ] **Step 6: 全チェックを通し、CIのWindowsも見てコミット** — `feat: inject touches, and place the pen by the whole desktop`

### Task 6: 端末で触れる

**Files:**
- Create: `src-mobile/src/touch.ts`, `src-mobile/src/touch.test.ts`
- Modify: `src-mobile/src/{main,pen,connection,ui}.ts`, `src-mobile/src/style.css`、それぞれのテスト

**Interfaces:**
- Consumes: Task 3の `Mode`、Task 4の `encodeTouch` / `TouchPhase`
- Produces:
```ts
export function createTouch(
  frame: () => Pick<DOMRect, 'left' | 'top' | 'width' | 'height'>,
  out: (id: number, phase: TouchPhase, x: number, y: number) => void,
): {
  down(e: PointerEvent): void; move(e: PointerEvent): void; up(e: PointerEvent): void;
  cancel(pointerId: number): void; reset(): void; snapshot: Snapshot;
};
// Sender
touch(id: number, phase: TouchPhase, x: number, y: number): void
// createPen: setMode(mode: Mode)、takes(e) … このポインターをペンとして扱うか
```

- [ ] **Step 1: 失敗するテストを書く**
  - `touch.ts`: 枠の左上は0,0、右下は65535,65535。余白で始まった指は、枠に入っても何も送らない。枠の外に出た指は端の値になる。`id` は空いている一番小さい番号で、離した番号は使い直す。11本目は無視する。`cancel` はその指だけ `Cancel` を送る。`reset` は何も送らず、続く `move` も無視する。
  - `Sender.touch`: 8msの間の `Move` は指ごとに最新の1つになる。`Down` / `Up` / `Cancel` は、たまっている動きを先に出してからすぐ送る。`clear` でたまった動きが消える。
  - `pen`: `monitor` では、ペンは `takes` が `true`、指は `false` で、`blocks` はどちらも `false`。`pen` では今までどおり指を止める。
- [ ] **Step 2: 失敗を見る** — `pnpm --dir src-mobile test`
- [ ] **Step 3: 実装する**
  - `main.ts` は、`pad` の各イベントを「`pen.takes(e)` ならペン、`monitor` なら `touch`、それ以外は `machine`」に分ける。一時停止と使い方の変更では、ペンと同じ所で `touch.reset()` を呼ぶ。手のひらと判断されたら `touch.cancel`。`lostLiftCheck` に `touch.snapshot` を足す。
  - `monitor` のときは `#app[data-mode='monitor']` で、余白を `env(safe-area-inset-*)` だけにし、`#sheet` の枠線を消す。縦横比は保つ。
- [ ] **Step 4: 全チェックを通し、`pnpm build:web` の `src-mobile/dist` が100KB以下かを見てコミット** — `feat(mobile): touch the PC's screen`

### Task 7: 通しの確認と文書

**Files:** Modify: `e2e/run.mjs`, `src-tauri/examples/dev_server.rs`（`--monitor` を加える）, `README.md`, `AGENTS.md`, `requirements.md`

- [ ] **Step 1: E2Eを足す**（`--monitor --screen e2e/screen.h264`）
  - `video` が見え、1本指のタップで `touch 0 down` と `touch 0 up` が出て、`button` は出ない。
  - 2本の指で `touch 0` と `touch 1` が出る。
  - 指を置いたままページを閉じると、1秒以内に `touch cancel` が出る。
  - `pause` で映像は残り、触れても何も出ない。`resume` で戻る。
- [ ] **Step 2: 動かす** — `pnpm build:web`、`node e2e/run.mjs`。すべて通ること
- [ ] **Step 3: 文書** — READMEに3つの使い方。`requirements.md` にF-44を、今は「メイン画面と同じ」だけと書く。製品の説明を広げる。`AGENTS.md` はスマホ側の構成に `touch.ts` を足す。ドライバの例外は、拡張の計画で書く。
- [ ] **Step 4: コミットし、CIがすべて通るのを見る** — `test: cover the second monitor end to end`
- [ ] **Step 5: 実機で確かめる（利用者）** — タップ、長押し、スクロール、ピンチ、2本指。モニターを左に置いた配置。拡大率の違う画面。端末をスリープさせたとき。タッチパッドの往復遅延が前と変わらないこと。合図からの遅れがF-42の値（中央値100ms以下）と同じこと。
