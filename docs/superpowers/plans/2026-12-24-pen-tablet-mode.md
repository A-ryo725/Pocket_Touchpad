# ペンタブモード Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** PC側のスイッチで、タブレットをペンだけに反応する筆圧つきペンタブレットにする。

**Architecture:** スマホ側でペン以外のポインターを止め、枠内の位置と筆圧を8バイトのフレーム（`0x08`）で送る。PC側は `InputEngine` がモードと解放を管理し、`InputBackend` のWindows実装が合成ペンデバイスに渡す。

**Tech Stack:** Rust（`windows` 0.62、axum、tokio）、Vanilla TypeScript、Vite、vitest。新しい依存クレートはなく、`windows` のfeatureだけを足す。

**Spec:** `docs/superpowers/specs/2026-12-24-pen-tablet-mode-design.md`

## Global Constraints

- ホットパスにJSONを使わない。`0x08` は8バイト固定、Little Endian。
- OS固有のコードは `src-tauri/src/input/` の外に出さない。
- `src-mobile/dist` は合計100KB以下。フレームワークを入れない。
- スマホ側に設定UIを置かない。
- 切断、一時停止、モード切り替え、終了で、必ずペンを離す。
- `penMode` の初期値は `false`。オフのときの動きを変えない。
- コーディングは Sonnet 5.6 High、設計と確認は Opus 5.6 High（AGENTS.md 0章）。
- コミットごとに、変更した側の型チェック、テスト、clippyを通す。

## Review Focus

1. 線を描いている途中でモードをオフにする、または一時停止する → ペンが離れ、その後届いたフレームで線が再開しない（Task 3、4）。
2. ペンを触れたまま動かさない → 線が切れない（Task 4）。
3. 手のひらを先に置いてからペンで描く、描きながら手のひらを離す → 線に影響しない（Task 5、6）。
4. 送信が詰まっている間にペンを離す → 「離れた」が捨てられず届く（Task 5）。
5. 描きながら枠の外に出る → 端に留まり、戻れば続きを描ける（Task 5）。

---

### Task 1: 実機で確かめる試作（捨てる）

**Files:**
- Create: `src-tauri/examples/pen_spike.rs`（確認後に削除し、mainに残さない）
- Modify: `src-tauri/Cargo.toml`（`windows` のfeatureに `Win32_UI_Controls`、`Win32_UI_Input_Pointer`）

**Interfaces:**
- Produces: 40msの送り直しが必要か、`ptPixelLocation` の原点、フラグの組み合わせが正しいか。結果は設計書の「先に確かめること」に追記する。

- [ ] **Step 1: 試作を書く。** 1ファイルで、全画面の `<div>` だけのHTMLを `GET /` で返し、WebSocketで `0x08` 相当の8バイトを受けて注入する。`--no-refresh` で40msの送り直しを止められるようにする。1秒ごとに受信回数と最大の筆圧を表示する。Windows以外では `main` がメッセージを出して終わる。
- [ ] **Step 2: コンパイルを確かめる。** pushし、CIの `rust` ジョブの `cargo clippy --all-targets` が通ること。
- [ ] **Step 3: 利用者が実機で動かす。** `cd src-tauri; cargo run --example pen_spike`。設計書の3項目を、`--no-refresh` の有無とあわせて確かめる。画面が複数あり、メインの左に別の画面があれば、位置のずれも見る。
- [ ] **Step 4: 結果を設計書に書き、試作を消してコミットする。** 筆圧が届かない、または線が切れる問題が解決しなければ、ここで止めて方式を選び直す。

### Task 2: プロトコル

**Files:**
- Modify: `requirements.md`（第6.1の表に `0x08`、`0x07` の項目に `penMode` と `screenAspect`。4.2に F-41）
- Modify: `src-tauri/src/protocol/mod.rs`、`src-mobile/src/protocol.ts`
- Test: 同ファイルの `tests`、`src-mobile/src/protocol.test.ts`

**Interfaces:**
- Produces (Rust): `enum PenPhase { Leave, Hover, Contact }`、`struct PenSample { phase: PenPhase, x: u16, y: u16, pressure: u16 }`（どちらも `Clone, Copy, Debug, PartialEq, Eq`）、`ClientEvent::Pen(PenSample)`。`encode` の戻り値は `([u8; 8], usize)` になる。
- Produces (TS): `const enum PenPhase { Leave, Hover, Contact }`、`encodePen(phase: PenPhase, x: number, y: number, pressure: number): ArrayBuffer`、`ClientConfig` に `penMode: boolean` と `screenAspect: number`。

- [ ] **Step 1: 失敗するテストを書く。** 両言語で同じバイト列を使う。

```rust
let sample = PenSample { phase: PenPhase::Contact, x: 0x1234, y: 65535, pressure: 1024 };
let bytes = [0x08, 2, 0x34, 0x12, 0xff, 0xff, 0x00, 0x04];
assert_eq!(decode(&bytes), Ok(ClientEvent::Pen(sample)));
assert_eq!(encode(&ClientEvent::Pen(sample)), (bytes, 8));
// 状態3、接触で筆圧0、接触で1025、浮いていて筆圧1
for bad in [[8, 3, 0, 0, 0, 0, 0, 0], [8, 2, 0, 0, 0, 0, 0, 0],
            [8, 2, 0, 0, 0, 0, 1, 4], [8, 1, 0, 0, 0, 0, 1, 0]] {
    assert_eq!(decode(&bad), Err(DecodeError::Value));
}
assert_eq!(decode(&bytes[..7]), Err(DecodeError::Length));
```

```ts
expect([...new Uint8Array(encodePen(PenPhase.Contact, 0x1234, 65535, 1024))]).toEqual([
  0x08, 2, 0x34, 0x12, 0xff, 0xff, 0x00, 0x04,
]);
expect(parseConfig(frame({ penMode: undefined }))).toBeNull();
expect(parseConfig(frame({ screenAspect: 0 }))).toBeNull();
```

- [ ] **Step 2: 失敗を確かめる。** `cargo test protocol`、`pnpm --dir src-mobile test`。
- [ ] **Step 3: 上のInterfacesのとおり実装する。** `parseConfig` は `screenAspect` が有限の正の数であることを確かめる。`InputEngine::handle` の `Pen` はこの時点では何もしない。
- [ ] **Step 4: 通ることを確かめ、コミットする。** `feat: add the pen frame`

### Task 3: 設定と入力エンジン

**Files:**
- Modify: `src-tauri/src/config/mod.rs`、`src-tauri/src/input/mod.rs`、`src-tauri/src/input/engine.rs`、`src-tauri/src/input/unsupported.rs`、`src-tauri/examples/dev_server.rs`、`src-tauri/tests/server.rs`（`InputBackend` の実装すべて）
- Test: `config/mod.rs` と `input/engine.rs` の `tests`

**Interfaces:**
- Consumes: Task 2の `PenSample`、`PenPhase`。
- Produces:
  - `Settings::pen_mode: bool`、`Settings::client_config_json(&self, paused: bool, screen_aspect: f64) -> String`
  - `InputBackend::pen(&mut self, sample: PenSample) -> Result<(), InputError>`。`Hover` と `Contact` だけを受ける。`Err` を返したときは、ペンはすでに離れている。
  - `InputBackend::pen_leave(&mut self)`。必ず離す。離れていれば何もしない。
  - `input::screen_aspect() -> f64`。Windows以外は `16.0 / 9.0`。
  - `InputEngine::pen_active(&self) -> bool`、`InputEngine::refresh_pen(&mut self, session: u64)`

- [ ] **Step 1: 失敗するテストを書く。** `Recorder` に `Call::Pen(PenSample)` と `Call::PenLeave` を足す。

| テスト名 | 確かめること |
| :--- | :--- |
| `pen_mode_is_off_by_default_and_in_older_files` | `penMode` のないファイルは `false` |
| `the_phone_is_told_pen_mode_and_aspect` | `client_config_json(false, 1.6)` に `penMode: true` と `screenAspect: 1.6` |
| `a_pen_is_ignored_outside_pen_mode` | オフで `Pen` を送ると呼び出しは空 |
| `only_the_pen_works_in_pen_mode` | オンで移動、ボタン、スクロール、ピンチ、ジェスチャーは空。`Shortcut` は動く |
| `leaving_pen_mode_lifts_the_pen` | 接触中に `apply_settings`（オフ）→ `PenLeave`。続く `Pen` は無視 |
| `entering_pen_mode_releases_buttons` | 左ボタン押下中に `apply_settings`（オン）→ 左ボタンが上がる |
| `release_all_lifts_the_pen` | 接触中の `release_all` と `end_session` で `PenLeave` が1回 |
| `refresh_repeats_the_last_sample` | 接触後の `refresh_pen` は同じ `PenSample`。`Leave` の後、`Err` の後、古いセッションでは空 |

- [ ] **Step 2: 失敗を確かめる。** `cargo test`。
- [ ] **Step 3: 実装する。** エンジンは最後の `PenSample` を `Option` で持ち、`Ok` で更新、`Err` と `Leave` で `None` にする。`apply_settings` は `pen_mode` が変わったときだけ `release_all` を呼ぶ。`dev_server` は `--pen` で `pen_mode` をオンにし、`pen contact X Y P`、`pen hover X Y`、`pen leave` を表示する。
- [ ] **Step 4: `cargo test` と `cargo clippy --all-targets -- -D warnings` を通し、コミットする。** `feat: take pen input in the engine`

### Task 4: ハブの送り直しとWindowsの注入

**Files:**
- Modify: `src-tauri/src/server/hub.rs`、`src-tauri/src/server/session.rs`、`src-tauri/src/input/mod.rs`、`src-tauri/src/input/windows.rs`、`src-tauri/Cargo.toml`（Task 1と同じfeature）
- Create: `src-tauri/src/input/windows/pen.rs`
- Test: `src-tauri/tests/server.rs`、`src-tauri/src/input/windows/pen.rs` の `tests`

**Interfaces:**
- Consumes: Task 3の `pen`、`pen_leave`、`pen_active`、`refresh_pen`、`screen_aspect`、`client_config_json`。
- Produces: `Timing::pen_refresh: Duration`（初期値40ms）、`Hub::pen_active(&self, session: u64) -> bool`、`Hub::refresh_pen(&self, session: u64)`、`windows::pen::Pen`（`Default`。`send(PenSample) -> Result<(), InputError>`、`leave()`）。

- [ ] **Step 1: サーバーの失敗するテストを書く。**

| テスト名 | 確かめること |
| :--- | :--- |
| `a_resting_pen_is_repeated` | 接触を1回送ると、同じ `Call::Pen` が3回以上届く |
| `a_lost_connection_lifts_the_pen` | 接触中にソケットを落とすと `Call::PenLeave` |
| `pausing_lifts_the_pen_and_stops_repeating` | `set_paused(true)` で `PenLeave`、その後 `QUIET` の間は何も届かない |
| `turning_pen_mode_off_reaches_the_phone` | `update_settings` で `penMode: false` のフレームが届く |

- [ ] **Step 2: 失敗を確かめ、ハブを実装する。** `session.rs` の `select!` に `_ = pen.tick(), if hub.pen_active(claim.session)` を足す。送り直しは `heard` を更新しない。縦横比は `claim`、`update_settings`、`pause` で `screen_aspect()` から読む。`update_settings` ではロックの前に読む。
- [ ] **Step 3: 注入の失敗するテストを書く。** 純粋な関数 `fn steps(before: PenPhase, now: PenPhase) -> &'static [POINTER_FLAGS]` と `fn pixel(at: u16, size: i32) -> i32` に分けて確かめる。

| 前 → 今 | 送るフラグ |
| :--- | :--- |
| Leave → Hover、Hover → Hover | `INRANGE \| UPDATE` |
| Leave → Contact、Hover → Contact | `INRANGE \| INCONTACT \| DOWN` |
| Contact → Contact | `INRANGE \| INCONTACT \| UPDATE` |
| Contact → Hover | `INRANGE \| UP` |
| Hover → Leave | `UPDATE` |
| Contact → Leave | `INRANGE \| UP`、続けて `UPDATE` |
| Leave → Leave | なし |

`pixel(0, 1920) == 0`、`pixel(65535, 1920) == 1919`。Task 1で別の組み合わせが必要と分かっていれば、そちらを正とする。

- [ ] **Step 4: `Pen` を実装する。** デバイスは最初の `send` で `CreateSyntheticPointerDevice(PT_PEN, 1, POINTER_FEEDBACK_NONE)` で作る。`penMask` は `PEN_MASK_PRESSURE`。大きさは `GetSystemMetrics(SM_CXSCREEN / SM_CYSCREEN)` を送るたびに読む。`send` と `leave` は失敗したら `DestroySyntheticPointerDevice` を呼んで状態を `Leave` に戻し、`Drop` でも破棄する。`WindowsBackend` は `Pen` を持つ構造体にする。ハンドルのための `unsafe impl Send` には理由を書く。
- [ ] **Step 5: Linuxで `cargo test`、WindowsはCIで通し、コミットする。** `feat: inject pen input on Windows`

### Task 5: スマホ側のペンの処理と送信

**Files:**
- Create: `src-mobile/src/pen.ts`、`src-mobile/src/pen.test.ts`
- Modify: `src-mobile/src/connection.ts`、`src-mobile/src/connection.test.ts`

**Interfaces:**
- Consumes: Task 2の `PenPhase`、`encodePen`。
- Produces:

```ts
type PenEvent = Pick<PointerEvent, 'pointerId' | 'pointerType' | 'clientX' | 'clientY' | 'pressure'>;
type Frame = Pick<DOMRect, 'left' | 'top' | 'width' | 'height'>;
/** x and y are 0 to 65535, pressure 0 to 1024. */
type PenOut = (phase: PenPhase, x: number, y: number, pressure: number) => void;

export function createPen(frame: () => Frame, out: PenOut): {
  setMode(on: boolean): void;      // 変わったら覚えている接触を忘れる。送信はしない
  readonly on: boolean;
  blocks(e: Pick<PointerEvent, 'pointerType'>): boolean; // オンで、ペン以外なら true
  down(e: PenEvent): void;
  move(e: PenEvent): void;
  up(e: PenEvent): void;           // 接触していれば Hover
  leave(e: PenEvent): void;        // pointerleave と pointercancel。Leave
  reset(): void;
  snapshot: Snapshot;              // lifts.ts の型。返した関数は、まだ同じ接触なら Leave を送る
};
// Sender
pen(phase: PenPhase, x: number, y: number, pressure: number): void;
```

- [ ] **Step 1: `pen.test.ts` に失敗するテストを書く。** 枠は `{ left: 100, top: 50, width: 800, height: 450 }`。

| テスト名 | 確かめること |
| :--- | :--- |
| `maps the frame to the whole range` | (100, 50) → 0, 0。(900, 500) → 65535, 65535。(500, 275) → 32768, 32768 |
| `scales pressure and never sends 0 in contact` | 0.5 → 512、1 → 1024、0 → 1。浮いているときは0 |
| `ignores a stroke that starts outside` | 枠外の `down` とその `move`、`up` は何も送らない |
| `holds a stroke at the edge` | 接触中に (950, 275) → x は65535で `Contact` のまま。戻れば続く |
| `leaves when hovering out` | 浮いたまま枠外へ → `Leave` を1回 |
| `ignores a second pen` | 別の `pointerId` は無視 |
| `blocks fingers and mice only while on` | `touch` と `mouse` はオンで `true`、オフで `false`。`pen` は常に `false` |
| `forgets the stroke when the mode changes` | 接触中に `setMode(false)`、`setMode(true)` の後、同じIDの `move` は `Hover` で、`Contact` ではない |

- [ ] **Step 2: `connection.test.ts` に失敗するテストを書く。** 8ms以内の接触の移動3回は、次のフレームで最後の1つだけ送る。状態の変化は、待っている移動を先に送ってからすぐ送る。`bufferedAmount` が上限を超えている間は、同じ状態の移動を捨て、状態の変化は送る。`clear()` は待っている移動を捨てる。
- [ ] **Step 3: 失敗を確かめ、実装する。** `pen.ts` はDOMに触れない。
- [ ] **Step 4: `pnpm --dir src-mobile test` と `tsc --noEmit` を通し、コミットする。** `feat(mobile): turn pen events into frames`

### Task 6: スマホ画面とPC設定の結線

**Files:**
- Modify: `src-mobile/index.html`、`src-mobile/src/style.css`、`src-mobile/src/ui.ts`、`src-mobile/src/ui.test.ts`、`src-mobile/src/main.ts`
- Modify: `src-desktop/index.html`、`src-desktop/src/api.ts`、`src-desktop/src/settings.dom.test.ts`
- Modify: `e2e/run.mjs`、`README.md`

**Interfaces:**
- Consumes: Task 5の `createPen` と `Sender.pen`、Task 3の `dev_server --pen`。

- [ ] **Step 1: 失敗するテストを書く。** `ui.test.ts`: `penMode: true` なら `showButtons: true` でも `zone.hidden` が `true`、`sheet.hidden` が `false`。オフでは逆。`settings.dom.test.ts`: `[data-setting="penMode"]` を切り替えると `{ penMode: true }` が届く。
- [ ] **Step 2: 枠を作る。** `#pad` の中に `<div id="sheet" hidden>ペンタブモード</div>`。`#pad` を `container-type: size` にし、`#sheet` は中央寄せ、`width: min(100cqw, 100cqh * var(--aspect))`、`aspect-ratio: var(--aspect)`、細い枠線、文字色は `#333`。`--aspect` は `ui.apply` で `screenAspect` から入れる。
- [ ] **Step 3: `main.ts` をつなぐ。**
  - 既存の捕捉段階の `pointerdown`、`pointermove`、`pointerup`、`pointercancel` で、手のひらの判定より先に `pen.blocks(e)` を見て、`true` なら `stopPropagation()` する。`pointerup` での全画面化は残るように、その処理を捕捉段階に移す。
  - `#pad` の各イベントは、`pen.on` なら `pen`、そうでなければ `machine` に渡す。`pointerleave` を足す。
  - 設定の受信: `penMode` が変わったときも、`paused` と同じく `sender`、`arbiter`、`lostLifts` を消し、`machine.reset()` を呼ぶ。一時停止と切断では `pen.reset()` も呼ぶ。一時停止中はペンを送らない。
  - `lostLifts` に `pen.snapshot` を加える。モードがオンのときは、`changedTouches` に `touchType === 'stylus'` があるか、残りのタッチがなければ `lostLifts.touchesEnded()` を呼ぶ。手のひらが残っていてもペンの離し忘れを拾うため。
- [ ] **Step 4: PCの設定にスイッチを足す。** 「手のひらの誤反応を防ぐ」の下に、既存の `card toggle` の形で置く。文言は「ペンタブモード」、説明は「指には反応せず、ペンだけで描けます」。アイコンは既存の `<symbol>` と同じ描き方で `i-pen` を足す。
- [ ] **Step 5: e2eを足す。** CDPの `Input.dispatchMouseEvent` に `pointerType: 'pen'` と `force` を付け、`dev_server --pen` で確かめる: 枠の中央で押すと `pen contact` のxとyが32768±200、離すと接触が終わる。指のタッチでは何も表示されない。指を置いたままでもペンで描ける。バーのボタンはペンで動き、指では動かない。
- [ ] **Step 6: READMEを更新する。** 使い方、Windows 10 1809以降であること、Windows Ink対応ソフトが必要なこと、iPad Air（第4世代）では触れるまで位置が分からないこと、実機確認の項目（下のStep 8）。
- [ ] **Step 7: すべてのチェックを通し、コミットする。** `pnpm check`、`pnpm e2e`、`src-mobile/dist` が100KB以下。`feat: add pen tablet mode`
- [ ] **Step 8: 利用者が実機で確かめる。** CIの `PocketPad` を使う: 筆圧、手のひらを置いた描画、1秒止めた線、描画中のモード切り替えと一時停止とWi-Fi切断で線が残らないこと、オフに戻すと指の操作が元どおりなこと。
