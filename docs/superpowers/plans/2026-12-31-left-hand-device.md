# 左手デバイス Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** スマホやタブレットにダイヤルとボタンを出し、PC側で登録した3つの配置を手で切り替えて使う「左手デバイス」を、4つ目の使い方として作る。

**Architecture:** 配置は設定ファイルの `deck` に持ち、スマホには表示用の名前だけを `0x07` で送る。スマホは「どの配置の、どのマス・どの役割か」だけを新しいフレーム `0x0B` / `0x0C` で送り、キーに変えるのは `InputEngine`。押し続けるキーは、キーごとに「誰が押しているか」のビット集合で持ち、空になったら離す。

**Tech Stack:** Rust、Vanilla TypeScript、Vite、Vitest（happy-dom）、Playwright。依存は増やさない。

**Spec:** `docs/superpowers/specs/2026-12-31-left-hand-device-design.md`

## Global Constraints

- 配置は必ず3つ、ボタンは必ず12個（横3列、縦4行）、ダイヤルの役割は1〜4個。配置名は10文字まで、ボタンと役割の名前は20文字まで。
- `0x0B` は4バイト: `layout: uint8`（0〜2）, `slot: uint8`（0〜11）, `state: uint8`（0:離した, 1:押した）。`0x0C` は5バイト: `layout: uint8`（0〜2）, `role: uint8`（0〜3）, `steps: int16`（Little Endian、0以外で −32〜32、右が正）。範囲外は不正なフレーム。
- ダイヤルは15度で1段、中央は半径の35%、中央のタップは500msまで。値は `dial.ts` の設定構造体に置く。
- ダイヤルの段は最短8msでまとめる。詰まったら捨てる。ボタンは待たずに送る。
- 操作の経路にJSON、ファイルの読み書き、余計なヒープ確保を足さない。
- 切断、応答なし、一時停止、使い方の変更、配置の変更、アプリの終了で、押し続けているキーをすべて離す。
- 今ある3つの使い方の動きと、既存のテストの期待値を変えない。
- スマホに置くのは配置を選ぶタブだけ。編集はPC側だけ。スマホ側に振動と音を足さない。
- `src-mobile/dist` は合計100KB以下（変更前は約33KB）。
- 新しいOS固有コードは書かない。
- コード中のコメントは、今のコードに合わせて英語で、理由だけを短く書く。画面の文言は日本語。
- 各Taskの終わりに、触った側のテストがすべて通ること。Rust: `cd src-tauri && cargo test && cargo clippy --all-targets -- -D warnings`。Web: `pnpm -r exec tsc --noEmit && pnpm -r test`。Rustの前に `pnpm build:web` が要る。Linuxでは `libwebkit2gtk-4.1-dev libxdo-dev libayatana-appindicator3-dev librsvg2-dev` を入れておく。

## Review Focus

1. 押した直後に一時停止された → 遅れて届いた「押した」がPCに残らないよう、スマホは停止を知ったときに「離した」を送る（Task 5）
2. Shiftのボタンに触れたまま、別の指で配置のタブを押す → 前の配置のShiftが離れ、新しい配置では何も押されない（Task 5）
3. iPhoneなどで、指を離した知らせが届かない → 見張りがボタンを離す（Task 5）
4. 指がダイヤルの中央をまっすぐ横切る → 半周分の段が一度に出ない（Task 4）
5. ボタン1つだけが壊れた設定ファイル、`deck` のない前の版のファイル → 壊れた所だけ初期値になり、ほかの設定は残る（Task 1）

## ファイル

| 場所 | 役目 |
| --- | --- |
| Create `src-tauri/src/config/deck.rs` | 配置の型、初期値、読み込みと整え方 |
| Modify `src-tauri/src/config/mod.rs` | `Mode::Deck`、`Settings::deck`、`0x07` の `layouts` |
| Modify `src-tauri/src/protocol/mod.rs`、`src-mobile/src/protocol.ts` | `0x0B`、`0x0C` |
| Modify `src-tauri/src/input/engine.rs` | 押し続けるキー、ダイヤルの実行 |
| Modify `src-tauri/examples/dev_server.rs`、`e2e/run.mjs` | 通しテスト |
| Create `src-mobile/src/dial.ts` | 指の位置を段に変える（DOMなし） |
| Create `src-mobile/src/deck.ts` | タブ、ボタン、ダイヤルの表示と、押しているものの管理 |
| Modify `src-mobile/src/connection.ts`、`main.ts`、`ui.ts`、`style.css`、`index.html` | 送信とつなぎ込み |
| Modify `src-desktop/src/editor.ts`、`shortcuts.ts` | 修飾キーだけの登録、動きの選択、空にする |
| Create `src-desktop/src/deck.ts` | 配置の編集画面 |
| Modify `src-desktop/src/api.ts`、`main.ts`、`monitor.ts`、`style.css`、`index.html`、`src-tauri/src/app.rs`、`src-tauri/src/app/controller.rs` | つなぎ込みと「初期状態に戻す」 |

---

### Task 1: 配置を設定に持つ

**Files:** Create: `src-tauri/src/config/deck.rs` / Modify: `src-tauri/src/config/mod.rs`（テストは各ファイルの `mod tests`）

**Interfaces（Produces）:**

```rust
pub const LAYOUTS: usize = 3;
pub const SLOTS: usize = 12;
pub const MAX_ROLES: usize = 4;

pub struct Deck { pub layouts: [DeckLayout; LAYOUTS] }          // Default が設計書の初期配置
pub struct DeckLayout { pub name: String, pub dial: Vec<Role>, pub buttons: [Option<DeckButton>; SLOTS] }
pub struct DeckButton { pub label: String, pub modifiers: Vec<Modifier>, pub key: Key, pub hold: bool }
pub struct Role { pub label: String, #[serde(flatten)] pub turn: Turn }
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Turn { Scroll, ScrollSideways, Zoom, Keys { right: KeyCombo, left: KeyCombo } }
impl Deck { pub(super) fn sanitized(self) -> Self }
```

すべて `Clone, Debug, PartialEq, Serialize`（camelCase）。`Mode::Deck` は `"deck"`。`Settings` に `pub deck: Deck`。`ClientConfig` に `layouts`: `[{ "name": str, "dial": [str], "buttons": [null | { "label": str, "hold": bool }] }]`。

- [ ] **Step 1: 失敗するテストを書く**
  - `defaults_are_the_three_of_the_design`: 名前が `["お絵かき", "動画編集", "普段使い"]`。お絵かきの `buttons[1]` は「やり直す」`[Primary, Shift] + KeyZ`、`hold: false`。`buttons[9]` は「Space」、修飾なし、`Key::Space`、`hold: true`。`buttons[10]` の `key` は `Key::ShiftLeft`。`dial[1]` は「ブラシサイズ」、`right` が `BracketRight`、`left` が `BracketLeft`。動画編集の `dial[2].turn` は `ScrollSideways`。`Deck::default().sanitized() == Deck::default()`。
  - `a_file_from_before_the_deck_takes_the_default_one`: `changed()` のJSONから `deck` を消して読むと、`deck` だけが初期値、`.bak` はできない。
  - `one_broken_part_costs_only_itself`: 2番目の配置の `buttons[3]` を `{"key":"NoSuchKey"}` に、1番目の `dial[0]` を `{"type":"spin"}` に変えて読むと、その2か所だけが初期値の同じ位置のものになり、ほかの名前とボタンは元のまま。`null` のマスは空きのまま。
  - `counts_and_names_are_put_right`: 配置2つ、ボタン20個、役割0個のJSONでも3・12・1以上になる（役割0個は初期値のダイヤル）。役割6個は4個になる。名前 `"  あいうえおかきくけこさ "` は `"あいうえおかきくけこ"`、`"  "` は2番目なら `"配置2"`。
  - `the_phone_is_told_names_and_no_keys`: `client_config_json` の `layouts[0]` が `{"name":"お絵かき","dial":["ズーム","ブラシサイズ","元に戻す／やり直す","スクロール"],"buttons":[{"label":"元に戻す","hold":false}, …]}` で、12個あり、`"modifiers"` も `"key"` も含まない。空きは `null`。`mode` が `"deck"` のとき `screen` は `false`。
- [ ] **Step 2: `cargo test --lib config` で失敗を確かめる**（`Deck` がない）
- [ ] **Step 3: 実装する** — 読み込みは `Gestures` の `Deserialize` と同じく、`Value` から部分ごとに読む。初期配置は設計書の表のとおりで、Ctrlの組み合わせは `Primary`、`Ctrl+Tab` 系だけ `Ctrl`、「押している間」の修飾キーは `key` に `ControlLeft` / `ShiftLeft` / `AltLeft` を入れ `modifiers` は空。ボタンと役割の名前は `tidy_label` を使い、配置名は別の上限にする。`shows_screen` は `Mode::Deck => false`。テストの `changed()` に、初期値と違う `deck` を足す。
- [ ] **Step 4: `cargo test` と clippy が通る**
- [ ] **Step 5: コミット** — `feat(config): three layouts of buttons and a dial`

### Task 2: フレーム `0x0B` と `0x0C`

**Files:** Modify: `src-tauri/src/protocol/mod.rs`, `src-mobile/src/protocol.ts`, `src-mobile/src/protocol.test.ts`, `requirements.md`（6.1の表）, `src-tauri/src/input/engine.rs`（空の分岐だけ）

**Interfaces:**
- Consumes: `LAYOUTS`、`SLOTS`、`MAX_ROLES`（Task 1）
- Produces:
  - Rust: `ClientEvent::DeckButton { layout: u8, slot: u8, down: bool }`、`ClientEvent::Dial { layout: u8, role: u8, steps: i16 }`、`pub const MAX_STEPS: i16 = 32`
  - TS: `encodeDeckButton(layout: number, slot: number, down: boolean): ArrayBuffer`、`encodeDial(layout: number, role: number, steps: number): ArrayBuffer`、`MAX_STEPS = 32`

- [ ] **Step 1: 失敗するテストを書く**
  - Rust `every_event()` に `DeckButton`（`(0,0,true)`、`(2,11,false)`）と `Dial`（`(0,0,1)`、`(2,3,-32)`、`(1,2,32)`）を足す。往復と長さのテストは今あるものが拾う。
  - Rust `exact_bytes_are_little_endian` に `[0x0B,2,11,1]` と `[0x0C,1,3,0xE0,0xFF]`（−32）を足す。
  - Rust `the_deck_has_three_layouts_of_twelve_buttons_and_four_roles`: `[0x0B,3,0,1]`、`[0x0B,0,12,1]`、`[0x0B,0,0,2]`、`[0x0C,3,0,1,0]`、`[0x0C,0,4,1,0]`、`[0x0C,0,0,0,0]`、`[0x0C,0,0,33,0]`、`[0x0C,0,0,0xDF,0xFF]`（−33）、`[0x0C,0,0,0,0x80]`（`i16::MIN`）がすべて `DecodeError::Value`。
  - TS: `encodeDeckButton(2, 11, true)` が `[0x0b,2,11,1]`、`encodeDial(1, 3, -32)` が `[0x0c,1,3,0xe0,0xff]`。
- [ ] **Step 2: 両方のテストが失敗することを確かめる**
- [ ] **Step 3: 実装する** — 段の範囲は `unsigned_abs()` で見る（`i16::MIN` の `abs` はあふれる）。`engine.rs` の `match` には、Task 3まで何もしない分岐を置く。
- [ ] **Step 4: `requirements.md` 6.1に2行を足し、`0x07` に `mode` の `deck` と `layouts` を書く**（設計書「通信」のとおり。使い方が「左手デバイス」のときだけ受け付けることも書く）
- [ ] **Step 5: Rust、Web両方のテストとclippy、tscが通る**
- [ ] **Step 6: コミット** — `feat(protocol): frames for the buttons and the dial of the deck`

### Task 3: キーを押し続ける、ダイヤルを実行する

**Files:** Modify: `src-tauri/src/input/engine.rs`

**Interfaces:**
- Consumes: Task 1の型、Task 2の2つのイベント
- Produces: `InputEngine::handle` が使い方 `Mode::Deck` のときだけ2つのイベントを実行する。公開する関数は増やさない。

`Device::keys` を次に変える。今の「`keys` に残っているものは離すのに失敗したもの」という意味は、`by == 0` が受け継ぐ。

```rust
/// A key that is down on the OS.
struct Pressed {
    key: Key,
    /// Who wants it down, a bit each: the buttons of the deck, and `CHORD`
    /// while a combination is typed. 0 is waiting for a release.
    by: u64,
}
const CHORD: u64 = 1 << 63;
/// layout * SLOTS + slot, which is less than 36.
fn holder(layout: u8, slot: u8) -> u64
```

- `press_key(key, by)`: 押されていれば `by` を足すだけ、なければOSに送って加える。
- `let_go(by)`: 押した順の逆に、`by` を外して空になったものだけをOSで離す。失敗したら残る。
- `chord`: `by == 0` のキーがあれば何もしない。`CHORD` で押し、`let_go(CHORD)`。
- `has_pending`、`retry_pending`: `by == 0` のものだけを見る。`release_all`: すべての `by` を0にしてから離す。
- ズーム1段は `Device::zoom_step(delta)` にまとめ、ピンチと共用する。`by == 0` があれば何もしない。`Primary` のキーが押されていれば `scroll(0, delta)`、なければ今までどおり `zoom(delta)`。

- [ ] **Step 1: 失敗するテストを書く**（`mode_settings(Mode::Deck)` と、テスト用の配置を使う。配置0: スロット0=Shift hold、1=`Ctrl+Z` tap、2=Ctrl hold、3=`Ctrl+Space` hold、4=空き、5=Shift hold。役割0=Zoom、1=Scroll、2=ScrollSideways、3=Keys（右 `BracketRight`、左 `BracketLeft`））
  - `a_held_button_holds_its_keys_until_it_is_let_go`: 3を押すと `[Ctrl↓, Space↓]`、離すと `[Space↑, Ctrl↑]`。もう一度の「離した」は `[]`。
  - `a_tap_is_typed_on_landing`: 1を押すと `[Ctrl↓, Z↓, Z↑, Ctrl↑]`、離すと `[]`。
  - `a_tap_joins_what_is_held`: 0を押したまま1 → `[Ctrl↓, Z↓, Z↑, Ctrl↑]` で `Shift↑` がない。2を押したまま1 → `[Z↓, Z↑]` だけ。そのあと2を離すと `[Ctrl↑]`。
  - `two_buttons_of_one_key_hold_it_together`: 0、5を押し、0を離すと `[]`、5を離すと `[Shift↑]`。
  - `the_dial_turns_into_its_role`: 段2で、Zoomは `[Zoom(120), Zoom(120)]`、Scrollは `[Scroll(0,-240)]`、ScrollSidewaysは `[Scroll(240,0)]`、Keysは `]` を2回。段−1で、それぞれ `Zoom(-120)`、`Scroll(0,120)`、`Scroll(-120,0)`、`[` を1回。
  - `zooming_leaves_a_held_ctrl_down`: 2を押したままZoom段1 → `[Scroll(0,120)]`。そのあと2を離すと `[Ctrl↑]`。
  - `a_failed_release_is_retried_without_the_held_ones`: 0と2を押し、`Ctrl↑` を失敗させて2を離す。`retry_pending()` は `false` で `[Ctrl↑]` だけを試し、`Shift↑` は出ない。失敗をやめると `true`。
  - `a_failed_press_lets_go_of_its_own_keys`: `Space↓` を失敗させて3を押す → `[Ctrl↓, Space↓, Ctrl↑]`、離すと `[]`。
  - `everything_held_is_let_go`: 0と2を押し、`release_all`、`end_session`、`begin_session`、別の使い方の `apply_settings`、配置0の名前だけを変えた `apply_settings` のそれぞれで `[Ctrl↑, Shift↑]`。配置を変えない `apply_settings`（カーソル速度だけ変更）では `[]`。
  - `empty_slots_and_missing_roles_do_nothing`: 4、役割が1つの配置の `role: 3` → `[]`。
  - `every_change_of_mode_lets_go_of_what_is_held` の一覧に `Mode::Deck` を足す。`only_the_deck_takes_its_frames`: ほかの3つの使い方では2つのイベントが `[]`、`Mode::Deck` では `Move`、`Button`、`Pen`、`Touch` が `[]`。
- [ ] **Step 2: `cargo test --lib engine` で失敗を確かめる**
- [ ] **Step 3: 実装する** — 配置の参照は複製せず、`self.deck` と `self.device` を別々に借りる。`apply_settings` は `deck` が変わったときだけキーを離す。
- [ ] **Step 4: 今あるテストを1つも書き換えずに、`cargo test` とclippyが通る**（上の一覧への追加を除く）
- [ ] **Step 5: コミット** — `feat(input): keys held by the buttons of the deck, and its dial`

### Task 4: ダイヤルの計算

**Files:** Create: `src-mobile/src/dial.ts`, `src-mobile/src/dial.test.ts`

**Interfaces（Produces）:**

```ts
export const dialTuning = { stepDegrees: 15, centre: 0.35, tapMs: 500 };
export interface Circle { x: number; y: number; radius: number } // 中心と半径、CSS px
export interface DialOutput { turn(steps: number): void; tap(): void } // steps は右が正、0では呼ばない
export class Dial {
  constructor(out: DialOutput, tuning?: typeof dialTuning);
  /** Returns whether it took the pointer. */
  down(id: number, x: number, y: number, circle: Circle, now: number): boolean;
  move(id: number, x: number, y: number): void;
  up(id: number, now: number): void;
  cancel(id: number): void;
  readonly pointer: number | null;
}
```

- [ ] **Step 1: 失敗するテストを書く**（中心 `(100,100)`、半径100。指は角度で置く）
  - 1周を5度ずつ右に回すと合計24、左は−24。1度ずつでも同じ。
  - 350度から20度へ動かすと2段（0度をまたいでも逆に回らない）。14度では0、もう1度で1段。
  - 14度右、そのあと14度左に動かしても0。
  - 円の外（半径の1.0倍より外、四隅）で触れると `down` は `false`。回し始めたあと外に出ても続く。
  - 中央で触れて499msで離すと `tap` 1回。501msでは呼ばない。`cancel` では呼ばない。
  - 中央から外へ出ると `tap` は呼ばれず、出たところから数える（出た瞬間は0段）。
  - 回している途中で中央をまっすぐ横切り反対側へ出ても、段は0。
  - 2本目の指の `down` は `false` で、1本目は続く。`up` のあとは次の指を取る。
- [ ] **Step 2: `pnpm --filter pocketpad-mobile test dial` で失敗を確かめる**
- [ ] **Step 3: 実装する** — 前回の角度との差を −180〜180度に直して足し、15度ごとに切り捨てで段にして端数を残す。中央にいる間は前回の角度を捨てる。
- [ ] **Step 4: テストとtscが通る**
- [ ] **Step 5: コミット** — `feat(mobile): turn a finger going round into steps`

### Task 5: スマホの画面

**Files:** Create: `src-mobile/src/deck.ts`, `src-mobile/src/deck.test.ts` / Modify: `src-mobile/src/protocol.ts`, `connection.ts`, `main.ts`, `ui.ts`, `style.css`, `index.html`, 各 `*.test.ts`, `src-tauri/examples/dev_server.rs`, `e2e/run.mjs`

**Interfaces:**
- Consumes: Task 1の `layouts`、Task 2の `encodeDeckButton` / `encodeDial` / `MAX_STEPS`、Task 4の `Dial`
- Produces:
  - `protocol.ts`: `Mode` に `'deck'`。`interface DeckLayout { name: string; dial: string[]; buttons: ({ label: string; hold: boolean } | null)[] }`。`ClientConfig.layouts: DeckLayout[]`。`parseConfig` は、配置3つ、ボタン12個、役割1〜4個でなければ `null`。
  - `connection.ts`: `Sender.deckButton(layout: number, slot: number, down: boolean): void`、`Sender.dial(layout: number, role: number, steps: number): void`
  - `deck.ts`: `createDeck(out: { button(layout, slot, down): void; dial(layout, role, steps): void }, storage: Pick<Storage, 'getItem' | 'setItem'>)` が `{ apply(config: ClientConfig): void; letGo(): void; lift(pointerId: number): void; snapshot(): () => void; reset(): void }` を返す。`letGo` は押しているものの「離した」を送って忘れ、`reset` は送らずに忘れる。
  - `dev_server`: 引数 `--deck` と、入力 `mode deck`。

HTMLは `#app` の中に、`<div id="deck" hidden>` > `#deck-tabs`、`#dial`（`#dial-name`、`#dial-dots`、`#dial-mark`）、`#deck-buttons`。

- [ ] **Step 1: `Sender` の失敗するテストを書く** — `dial` は8ms以内の段を1フレームに足し合わせる。配置か役割が変わったら、先に前の分を送る。40段は32と8に分かれる。右1左1で0になったら送らない。`deckButton` はたまった段のあとに、すぐ送る。`bufferedAmount` が上限を超えると段は捨て、ボタンは送る。`clear()` で段が消える。
- [ ] **Step 2: `deck.ts` の失敗するテストを書く**（`ui.test.ts` と同じ偽の要素を使い、happy-domは足さない）
  - ボタンに触れると `button 0 3 down`、離すと `button 0 3 up`。離す前に指が外へずれても同じ。空きのマスは要素に `pointerdown` を持たない。
  - Shiftのボタンに触れたままタブ2を押すと `button 0 10 up` が先に出て、表示が2番目になり、そのあと最初の指を離しても何も出ない。
  - タブを押すと `storage` の `pocketpad.layout` が `"1"` になり、作り直した `createDeck` は2番目から始まる。`getItem` が例外を投げる、または `"9"` や `"x"` のときは1番目から。
  - 一時停止中は、ボタンとダイヤルが何も出さず、タブは切り替わる。
  - 触れたまま `paused: true` の設定が来ると `up` が出る。再開しても、触れたままの指からは何も出ない。
  - 触れたまま `layouts` の中身が変わると `up` が出て、新しい名前になる。`layouts` が同じ設定では、押しているものも要素もそのまま。
  - `snapshot()` のあと、まだ押されているものは返り値の呼び出しで `up`。`reset()` は何も出さない。
  - 中央のタップで役割が次へ進み、最後の次は最初に戻る。配置を行き来しても、それぞれの役割を覚えている。
  - 一番下の行がすべて空きなら `#deck-buttons` は3行、途中の行だけ空きなら4行のまま。
- [ ] **Step 3: 両方の失敗を確かめる**
- [ ] **Step 4: 実装する** — 押しているものは `pointerId` で持ち、離すのは `window` の `pointerup` / `pointercancel` で聞く（`ui.ts` と同じ）。`main.ts` は、`paused`、使い方の変更で `deck.letGo()`、`closed()` で `deck.reset()`、手のひらの取り消しで `deck.lift()`、`lostLiftCheck` に `deck.snapshot` を足す。`ui.ts` は使い方が `deck` のとき `#pad`、`#zone`、`#bar` を隠す。
- [ ] **Step 5: 見た目を作る** — 今の黒い画面の色をそのまま使う。横向きは左にダイヤル、右にボタン。縦向きは上にボタン、下にダイヤル。ダイヤルは入る限り大きい円。タブの高さは36px以上、選んでいるものを明るくする。`hold` のボタンは名前に下線。名前は2行まで折り返す（`#bar button` と同じ）。左手デバイスの `#status` は、サブモニターと同じ下地を付ける。
- [ ] **Step 6: 通しテストを足す**（`e2e/run.mjs`、`--deck` のサーバーを1つ）
  - スマホの縦（390×760）と横（760×390）、iPadの横で、3つのタブ、ダイヤル、ボタンが画面の中にあり、重ならず、ボタンの高さが44px以上。横（760×390）でも4行が入る。
  - 「Shift」を押し続けて「元に戻す」 → `key ShiftLeft down`、`Ctrl+Z` の4行、離して `key ShiftLeft up`。
  - ダイヤルを右に90度 → `zoom 120` が6行。中央をタップして右に30度 → `BracketRight` が2回。
  - 「Space」を押し続けたまま、`pause`、ページを隠す、ソケットを閉じる、`mode pen` のそれぞれで `key Space up` が出る。
  - 押し続けている指の `pointerup` を失わせ（`loseNextLift`）、すべての指を離すと `key Space up` が出る。
  - 配置を2番目にして再読み込みすると、2番目のまま。
- [ ] **Step 7: `pnpm -r test`、tsc、`pnpm e2e`（Playwrightがグローバルにあれば `NODE_PATH=$(npm root -g)`）が通り、`src-mobile/dist` が100KB以下**
- [ ] **Step 8: 縦と横のスクリーンショットを撮って見る** — 名前が切れていないか、指で押しにくい隙間がないか。直したら撮り直す。
- [ ] **Step 9: コミット** — `feat(mobile): the deck, its three layouts and its dial`

### Task 6: キーの登録ダイアログを広げる

**Files:** Modify: `src-desktop/src/editor.ts`, `shortcuts.ts`, `index.html`, `editor.test.ts`, `shortcuts.test.ts`

**Interfaces（Produces）:**

```ts
export type Named = Combo & { label: string; hold?: boolean };
export interface RecordOptions {
  keysOnly?: boolean;
  reject?(combo: Combo): string | null;
  /** Ctrl, Shift and Alt will do by themselves. */
  modifiersAlone?: boolean;
  /** Asks whether the keys are typed or held; the answer comes back in `hold`. */
  asksHold?: boolean;
  /** Offers 空にする. */
  clear?(): void;
}
// shortcuts.ts
export function modifierCombo(codes: string[]): Combo | null; // 押した順。最後のものが key、残りが modifiers
export function presets(os: Os, modifiersAlone?: boolean): (Combo & { label: string })[];
```

`record` の引数は今のまま（`title, initial, save, options`）。

- [ ] **Step 1: 失敗するテストを書く**
  - `modifierCombo(['ShiftLeft'])` は `{modifiers: [], key: 'ShiftLeft'}`、`['ControlRight','ShiftLeft']` は `{modifiers: ['ctrl'], key: 'ShiftLeft'}`、`['MetaLeft']` と `[]` は `null`、`['MetaLeft','ShiftLeft']` も `null`。右側のキーは左側の名前にする。
  - `format({modifiers: [], key: 'ShiftLeft'}, 'windows')` は `Shift`、`ControlLeft` は `Ctrl`、`AltLeft` は `Alt`。
  - `modifiersAlone` で Shift を押して離すと、`Shift` が記録されて記録が終わる。Shift、A の順に押すと、今までどおり `Shift + A`。
  - `modifiersAlone` なしでは、Shiftを押して離しても記録は続き、「続けて、もう1つのキーを押してください」のまま。`fromKeyboardEvent` は修飾キー単独で `null` のまま。
  - 記録中にウィンドウのフォーカスを失うと、押しかけの修飾キーは記録されない。
  - `presets('windows', true)` の先頭が `Space`、`Shift`、`Ctrl`、`Alt`。引数なしでは今と同じ一覧。
  - `asksHold` のとき「1回押す」「押している間」が出て、選んだ値が `save` に `hold` で渡る。`initial.hold` が初めの選択、なければ「1回押す」。ほかの呼び出しでは出ず、`hold` も渡らない。
  - `clear` のとき「空にする」が出て、押すと `clear` が1回呼ばれてダイアログが閉じ、`save` は呼ばれない。
- [ ] **Step 2: 失敗を確かめる → Step 3: 実装する → Step 4: 今あるテストを書き換えずに `pnpm --filter pocketpad-desktop test` とtscが通る**
- [ ] **Step 5: コミット** — `feat(desktop): record a modifier by itself, and whether it is held`

### Task 7: 配置の編集画面

**Files:** Create: `src-desktop/src/deck.ts`, `src-desktop/src/deck.test.ts` / Modify: `src-desktop/src/api.ts`, `main.ts`, `monitor.ts`, `style.css`, `index.html`, `main.test.ts`, `src-tauri/src/app.rs`, `src-tauri/src/app/controller.rs`

**Interfaces:**
- Consumes: Task 6の `record`、Task 1のJSONの形
- Produces:
  - `api.ts`: `Mode` に `'deck'`、`Deck` / `DeckLayout` / `DeckButton` / `Role`（Rustと同じ形）、`Settings.deck`、`resetLayout(index: number): Promise<AppState>`
  - Rust: `AppController::reset_layout(&self, index: usize)`（範囲外は何もしない）、コマンド `reset_layout`
  - `deck.ts`: `createDeckSettings(options: { change(patch: Partial<Settings>): void; reset(index: number): void; record: <Task 6の record> })` が `{ show(deck: Deck, os: Os): void; editing(): boolean }` を返す。`export function swap(layout: DeckLayout, a: number, b: number): DeckLayout`

- [ ] **Step 1: 失敗するテストを書く**
  - Rust `reset_restores_only_that_layout`: 3つとも変えて `reset_layout(1)` → 2番目だけ初期値（名前も）、`reset_layout(9)` は何も変えない。保存もされる。
  - 使い方が「左手デバイス」のときだけ `[data-deck-only]` が出て、`[data-touchpad-only]` は隠れる。隠れる場所にフォーカスがあれば、選ばれている使い方に移る。
  - 名前: 欄に「CLIP」と入れて `change` が起きると、選んでいる配置の `name` だけが変わる。入力の途中（`input` だけ）では送らない。欄を編集中に別の状態が届いても、打っている文字は消えない。`editing()` は編集中だけ `true`。保存後のタブの文字が新しい名前になる。`maxlength` は10。
  - マスを押すと `record` が今の内容で開く。保存でそのマスだけが変わる。`clear` で `null`。空きのマスには `clear` がない。
  - `swap` は空きとの入れ替えもできる。Ctrl+→ で右のマスと入れ替わり、フォーカスは動いた先のマスに移る。端では何もしない。ポインターで別のマスまで5px以上動かして離すと入れ替わり、ダイアログは開かない。5px未満はクリック。`pointercancel` では何も変わらない。
  - ダイヤル: 押すと役割の一覧が開き（`aria-expanded`）、追加、上へ、下へ、削除、名前、種類、「右に回す」「左に回す」のキーを変えられる。4個で追加が、1個で削除が押せない。種類を「キー」にすると `ArrowRight` / `ArrowLeft` で始まる。名前が前の種類の標準名のままなら、新しい種類の標準名（スクロール、横スクロール、ズーム、キー）に変わる。
  - 「初期状態に戻す」は確認を出し、「戻す」で `reset(選んでいる番号)`、「キャンセル」では呼ばれない。
  - 表示するタブを変えても `change` は呼ばれない。タブは矢印キーで移れる。
- [ ] **Step 2: 失敗を確かめる**
- [ ] **Step 3: 実装する**
  - 使い方の札は「サブモニター」のあとに置き、文言は「左手デバイス」「ダイヤルとボタンでソフトを操作します」。
  - ドラッグはポインターイベントで作る。TauriのウィンドウはWindowsでHTML5のドラッグ＆ドロップを受け取れないため。離した場所は `document.elementFromPoint` で調べる。
  - 隠す処理は `monitor.ts` の `padOnly` と同じ所に足す。
  - 見た目は今の札、ボタン、`kbd` に合わせる。ダークモードでも読めること。
  - `main.ts` の `keep` に `deck.editing()` を足す。
- [ ] **Step 4: Web、Rustのテスト、tsc、clippyが通る**
- [ ] **Step 5: 明るい表示と暗い表示のスクリーンショットを撮って見る** — ビルドしたページにTauriの呼び出しの代わりを差し込んで開く。最小のウィンドウ幅でも、マスの文字とキーの名前がはみ出さないこと。
- [ ] **Step 6: コミット** — `feat(desktop): name, fill and arrange the layouts of the deck`

### Task 8: 決まりごとと説明、全体の確認

**Files:** Modify: `requirements.md`, `AGENTS.md`, `README.md`, `docs/images/settings-window.png`, `docs/superpowers/specs/2026-12-31-left-hand-device-design.md`（状態）

- [ ] **Step 1: `requirements.md`** — F-43に「左手デバイス」を足す。F-47（左手デバイス: 画面、ボタン、ダイヤル、離す条件）とF-48（配置の登録: 3つ、名前、並び替え、初期状態に戻す）を、設計書の値で足す。F-29の「使い方」で隠れる設定の説明と、9章のPhase 3にも書く。
- [ ] **Step 2: `AGENTS.md`** — 4.2に例外「左手デバイスで、登録済みの配置を選ぶタブだけはスマホに置いてよい。編集はPC側だけ」。3章の構成に `deck.ts`、`dial.ts` を足す。7章の `F-01〜F-33等` は変えない。
- [ ] **Step 3: `README.md`** — 使い方の表と説明（4つになる）、つなげるのは1台だけでペンタブと同時には使えないこと、管理者として動くソフトには届かないこと、最初の配置のキーはソフトによって違うこと、実機ではまだ確かめていないこと。設定画面の画像を同じ大きさ（2160×1280）で撮り直す。
- [ ] **Step 4: 全部を一度に確かめる** — `pnpm build:web`、`pnpm -r exec tsc --noEmit`、`pnpm -r test`、`cargo test`、clippy、`pnpm e2e`、`src-mobile/dist` の大きさ。`AGENTS.md` のセルフレビュー基準を1つずつ見る。
- [ ] **Step 5: コミットしてpushし、CI（Windows）が通るのを確かめる** — `docs: the left-hand device`
- [ ] **Step 6: 利用者に実機での確認を頼む** — CIの成果物 `PocketPad.exe` を使い、設計書「確かめ方」の実機の項目を1行ずつ渡す。結果が出るまで、設計書の状態は「実装済み、実機は未確認」とする。
