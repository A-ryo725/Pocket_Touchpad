# PC画面の表示 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** ペンタブモードのとき、タブレットの枠の中にPCのメイン画面を映す。

**Architecture:** WebSocketの接続（`server/session.rs`）が映像 `screen::Mirror` を持ち、接続が終われば映像も終わる。`Mirror` は専用スレッドでWebRTC（str0m）を動かし、別のスレッドの `Source`（Windowsでは取り込みと圧縮）から絵を受け取る。始める・止めるは `Hub` が決め、ペン入力の処理とは鍵も待ち合わせも共有しない。

**Tech Stack:** Rust 1.100.1、str0m 0.26、`windows` 0.62（DXGI / D3D11 / Media Foundation）、Vanilla TypeScript、Vitest、Playwright

**Spec:** `docs/superpowers/specs/2026-12-27-screen-mirror-design.md`

**参考:** 実機で動いた試作はコミット `3091ba8` の `src-tauri/examples/mirror_spike/`。Taskで「試作」と書くときはこれを指す。

## Global Constraints

- 最大60枚/秒、1920×1080以内、上限10Mbps、Bフレームなし。止まった画面は0.3秒だけ圧縮を続ける。
- `playout-delay` は送らない（0を指定すると実機で映像が止まった）。
- `0x09` の1通は64KBまで。`retry` の間隔は1秒以上。取り込みのやり直しは500msごと。
- 操作の経路（`0x01`〜`0x06`、`0x08`）にJSON、待ち合わせ、鍵を足さない。
- 外部のSTUN/TURN、ドライバ、別のソフトは使わない。映像の行き先は、認証済みWebSocketの接続元だけ。
- スマホ側に設定UIを置かない。`src-mobile/dist` は100KB以下、`PocketPad.exe` は15MB以下。
- OS固有のコードは `input/` と `screen/windows/` の中だけ。
- 初期値はオフ。画面の文言は「PCの画面を映す」「タブレットの枠の中に、メインの画面を表示します」。
- 各Taskの終わりに `cargo test`、`cargo clippy --all-targets -- -D warnings`（Linuxと `--target x86_64-pc-windows-msvc`）、`pnpm -r exec tsc --noEmit`、`pnpm -r test` がすべて通ること。

## Review Focus

1. Media FoundationのないWindows（N）で起動する → アプリは普通に起動し、スイッチの下に理由が出る（Task 6）
2. 一時停止、オフ、切断の直後 → 最後の画面がタブレットに残らず、取り込みも止まる（Task 3、4）
3. Wi-Fiが混んで送信が詰まる → 古い絵をためず、次に送るのは最新の画面（Task 2）
4. 映像の接続だけが切れる、または最初からつながらない → ペンは動き続け、映像は1秒以上あけてやり直す（Task 3、4、8）
5. 画面の一部だけを映す状況（縦向き、拡大率、4K、奇数の幅） → 向きと縦横比が正しく、ペンの位置と合う（Task 5）

---

### Task 1: 設定と通信の形

**Files:**
- Modify: `src-tauri/src/config/mod.rs`, `src-tauri/src/protocol/mod.rs`, `src-mobile/src/protocol.ts`, `src-desktop/src/api.ts`, `requirements.md`
- Create: `src-tauri/src/protocol/screen.rs`
- Test: 各ファイルの既存のテスト

**Interfaces（Produces）:**
- `Settings::mirror_screen: bool`（JSONは `mirrorScreen`）
- `Settings::shows_screen(&self, paused: bool) -> bool` … `pen_mode && mirror_screen && !paused`
- `0x07` に `screen: boolean`（値は `shows_screen`）。TSの `ClientConfig.screen: boolean`
- Rust `protocol::screen`: `MAX_BYTES: usize = 64 * 1024`、`enum FromTablet { Answer { id: u32, sdp: String }, Retry }`、`parse(text: &str) -> Option<FromTablet>`、`offer(id: u32, sdp: &str) -> String`
- TS: `interface Offer { id: number; sdp: string }`、`parseOffer(text: string): Offer | null`、`encodeAnswer(id: number, sdp: string): string`、`RETRY = '{"type":"retry"}'`

- [ ] **Step 1: 失敗するテストを書く**
  - config: 初期値が `false`。`mirrorScreen` のない古いファイルも `false` で読め、他の設定は残る。`shows_screen` は8通りのうち `(pen, mirror, paused) = (true, true, false)` だけ `true`。
  - Rust: `parse(r#"{"type":"answer","id":3,"sdp":"v=0"}"#)` は `Answer { id: 3, sdp: "v=0" }`。`{"type":"retry"}` は `Retry`。壊れたJSON、別の `type`、負の `id`、`MAX_BYTES + 1` バイトは `None`。
  - TS: `parseOffer('{"type":"offer","id":3,"sdp":"v=0"}')` は `{ id: 3, sdp: 'v=0' }`。設定のJSONと `sdp` のないものは `null`。`screen` のない設定は `parseConfig` が `null`。
- [ ] **Step 2: 実行し、未定義で失敗することを見る** — `cargo test config protocol`、`pnpm -r test`
- [ ] **Step 3: 実装する**
- [ ] **Step 4: `requirements.md` に F-42、`0x07` の `screen`、`0x09` を追記する**（内容は設計書の「使い方」「通信の追加」）
- [ ] **Step 5: 全チェックを通してコミット** — `feat: add the setting and messages for showing the screen`

### Task 2: 映像の送信

**Files:**
- Create: `src-tauri/src/screen/{mod,stream,unsupported}.rs`
- Modify: `src-tauri/src/lib.rs`, `src-tauri/Cargo.toml`, `.github/workflows/ci.yml`
- Delete: `src-tauri/examples/mirror_spike/`、CIの「Temporary: the screen trial」以下の4ステップ、`Cargo.toml` の「Temporary」以下
- Test: `src-tauri/src/screen/stream.rs`

**Interfaces（Produces）:**
```rust
pub struct Picture { pub data: Vec<u8> /* Annex B */, pub at: Instant }
/// 絵を作る側への頼みごと。
pub struct Wanted { /* key, stop, bits: Atomic */ }
impl Wanted {
    pub fn take_key(&self) -> bool;      // キーフレームが要るか。読むと消える
    pub fn stopped(&self) -> bool;
    pub fn bits_per_second(&self) -> u32; // 始めは 10_000_000
}
pub struct Pictures(mpsc::Sender<Picture>); // 容量1
impl Pictures {
    pub fn ready(&self) -> bool;          // 前の絵が送られたか。圧縮の前に見る
    pub fn send(&self, picture: Picture) -> bool; // falseなら受け手がいない
}
/// 専用のスレッドで呼ばれ、`stopped` まで戻らない。Errは利用者に見せる理由。
pub type Source = Arc<dyn Fn(&Wanted, &Pictures) -> Result<(), String> + Send + Sync>;
pub fn platform_source() -> Source;

pub enum Event { Offer { sdp: String }, Playing, Failed(String) /* 終わり */ }
pub struct Mirror; // Dropで取り込みと送信が止まる
impl Mirror {
    pub fn start(tablet: IpAddr, source: Source) -> (Mirror, mpsc::UnboundedReceiver<Event>);
    pub fn answer(&self, sdp: String);
}
```

- [ ] **Step 1: 失敗するテストを書く**（相手役もstr0mで作り、127.0.0.1でつなぐ）
  - `a_picture_arrives`: 用意した1枚を送る `Source` で、相手に同じNALが届き、`Offer`、`Playing` の順にイベントが来る。
  - `the_source_waits_until_connected`: `answer` の前に `Source` は呼ばれない。
  - `dropping_it_stops_the_source`: `Mirror` を捨てると1秒以内に `Source` が戻る。
  - `a_slow_link_does_not_pile_up`: 受け取らない間、2枚目の前に `ready()` が `false`。
  - `a_key_picture_is_asked_for_again`: 相手のPLIで `take_key()` が一度だけ `true`。始めも `true`。
  - `no_answer_fails`: 5秒（テストでは時間を進める）で `Failed("タブレットと映像の接続ができませんでした")`。
  - `with_ip("candidate:1 1 udp 1 ab-c.local 5 typ host", ip)` は `.local` の語だけが `ip` になる。
  - `next_rate(bits, loss)`: 損失2%超で0.7倍（下限1,000,000）、それ以外は1.05倍（上限10,000,000）。
- [ ] **Step 2: 失敗を見る** — `cargo test screen`
- [ ] **Step 3: 実装する**
  - 依存: Windowsは `str0m` の `wincrypto`、それ以外は `rust-crypto`。どちらも `default-features = false`。
  - 自分のアドレスは、UDPソケットを `(tablet, 9)` に `connect` して `local_addr` で得る（何も送られない）。そのアドレスに空きポートで開く。
  - H.264だけ、送信のみ。`packetization_mode == 1` で `42e0xx` を優先する。
  - 混雑の判断はstr0mの1秒ごとの統計の損失で行う。str0mの帯域推定は送信を待たせるので使わない。
  - `unsupported.rs` は `Err("このOSでは映せません")`。
- [ ] **Step 4: 通ることを確かめる。試作とCIの一時的なステップが残っていないことを `grep -ri mirror_spike .github src-tauri` で確かめる**
- [ ] **Step 5: コミット** — `feat: send H.264 pictures over WebRTC, and remove the trial`

### Task 3: 接続に組み込む

**Files:**
- Modify: `src-tauri/src/server/{mod,hub,session}.rs`
- Test: `src-tauri/src/server/hub.rs`, `src-tauri/tests/server.rs`

**Interfaces:**
- Consumes: Task 1、2のすべて
- Produces: `Hub::set_screen_source(&self, source: Source)`（最初の1回だけ有効。なければ `platform_source()`）、`Status::screen_problem: Option<String>`、`Claim::screen: watch::Receiver<bool>`、`Timing::screen_restart: Duration`（初期値1秒）

- [ ] **Step 1: 失敗するテストを書く**
  - 条件がそろうと `offer` が届く。3つの条件を1つずつ外すと、それぞれ `Source` が止まり、`screen: false` の設定が届く。戻すと新しい `id` の `offer` が届く。
  - WebSocketを切ると `Source` が止まる。同じタブレットがつなぎ直すと、前のものが止まってから新しい `offer` が出る。
  - `id` の古い `answer`、64KBを超える文字、壊れた文字のあとも、ペンのフレームが入力に届く。
  - `retry` を続けて3回送っても、`offer` の間隔は `screen_restart` 以上。
  - `Source` が `Err("理由")` で終わると `status.screenProblem == "理由"`。再び映るか、オフにすると `null`。ペンはその間も届く。
  - 1024バイトを超えるバイナリは今までどおり入力にならない。
- [ ] **Step 2: 失敗を見る** — `cargo test --test server`、`cargo test hub`
- [ ] **Step 3: 実装する**
  - `Mirror` は `session::run` のローカル変数に置く。接続が終われば必ず捨てられる。
  - WebSocketの上限を `MAX_BYTES` に上げる。文字は `protocol::screen::parse` にだけ渡す。
  - `Hub` の鍵の中では `watch` に書くだけにし、`Mirror` を作ったり捨てたりしない。
- [ ] **Step 4: 通ることを確かめてコミット** — `feat: run the screen for as long as its connection`

### Task 4: タブレットの表示

**Files:**
- Create: `src-mobile/src/screen.ts`, `src-mobile/src/screen.test.ts`
- Modify: `src-mobile/src/{main,connection,ui}.ts`, `src-mobile/src/style.css`, `src-mobile/index.html`
- Test: `src-mobile/src/screen.test.ts`, `src-mobile/src/connection.test.ts`

**Interfaces（Produces）:**
```ts
export function createScreen(video: HTMLVideoElement, send: (text: string) => void,
  connect?: () => RTCPeerConnection): {
  setOn(on: boolean): void;          // falseで閉じて隠す
  offer(offer: Offer): Promise<void>;
  touched(): void;                   // 自動再生が止められていたら再生する
};
```
`LinkEvents` に `offer(offer: Offer): void`、`Connection` に `sendText(text: string): void`。

- [ ] **Step 1: 失敗するテストを書く**（`RTCPeerConnection` は偽物を渡す）
  - `offer` に、同じ `id` の `answer` を候補が集まってから返す。集まらなくても1.5秒で返す。
  - 映像は最初の絵が出る（`resize` で幅が0より大きい）まで `hidden`。
  - `setOn(false)` で、接続を閉じ、`srcObject` が `null`、`hidden` になる。あとから準備が終わった古い `offer` は `answer` を送らない。
  - `connectionState` が `failed` か `disconnected` になると隠し、`RETRY` を1回送る。
  - `play()` が拒まれたら `touched()` でもう一度呼ぶ。
  - `Connection` は `offer` の文字を `config` ではなく `offer` に渡す。
- [ ] **Step 2: 失敗を見る** — `pnpm --filter ./src-mobile test`
- [ ] **Step 3: 実装する**
  - `<video id="screen" autoplay playsinline muted hidden>` を `#sheet` の中に置く。`object-fit: fill`、`pointer-events: none`、枠いっぱい。
  - `receiver.jitterBufferTarget = 0`（ある場合だけ）。試作の「ふつう」と同じ。
  - `main.ts`: `config` で `setOn(next.screen)`、`closed` で `setOn(false)`。`pointerup` の捕捉段階で `touched()`。
- [ ] **Step 4: 通ることと、`pnpm build:web` の合計が100KB以下であることを確かめてコミット** — `feat(mobile): show the PC's screen in the frame`

### Task 5: Windowsの取り込みと変換

**Files:**
- Create: `src-tauri/src/screen/geometry.rs`（OSに依存しない計算）、`src-tauri/src/screen/windows/{capture,convert}.rs`
- Modify: `src-tauri/Cargo.toml`
- Test: 同じファイル

**Interfaces（Produces）:**
```rust
// geometry.rs
pub enum Turn { None, Quarter, Half, ThreeQuarters }
pub fn fit(surface: (u32, u32), turn: Turn) -> (u32, u32);        // 送る大きさ。偶数
pub fn surface_at(turn: Turn, x: f32, y: f32) -> (f32, f32);       // 映像の位置(0〜1) → 取り込んだ面の位置
pub enum CursorKind { Monochrome, Color, MaskedColor }
pub struct Cursor { pub width: u32, pub height: u32, pub bgra: Vec<u8>, pub invert: Vec<u8> }
pub fn cursor(kind: CursorKind, width: u32, height: u32, pitch: u32, bytes: &[u8]) -> Option<Cursor>;
// windows/capture.rs
impl Capture { pub fn new() -> Result<Self>; pub fn next(&mut self, wait: Duration) -> Result<bool>; }
// windows/convert.rs — NV12（BT.709、16〜235）
impl Converter { pub fn convert(&mut self, /* 画面とカーソル */) -> Result<ID3D11Texture2D>; }
```

- [ ] **Step 1: 失敗するテストを書く**
  - `fit`: (1920,1080)→同じ、(3840,2160)→(1920,1080)、(2560,1600)→(1728,1080)、(1366,768)→同じ、(1365,767)→(1364,766)、(1920,1080)+`Quarter`→(608,1080)、(3440,1440)→(1920,804)。
  - `surface_at`: 4つの向きそれぞれで左上 (0,0) と右上 (1,0) の行き先。`Quarter` は (0,0)→(0,1)、(1,0)→(0,0)。
  - `cursor`: 白黒（ANDとXORの4通り: 黒、白、透明、反転）、カラー（アルファを保つ）、マスク付きカラー（0xFFは反転、0はそのまま）。バイト数が足りない、または大きさ0は `None`。
  - Windowsだけ: WARPで、4色に塗り分けた面を変換し、読み戻した四隅のYUVが期待値±2。カーソルを重ねた位置だけ色が変わる。
- [ ] **Step 2: 失敗を見る** — `cargo test screen`（Windowsの分はCIで見る）
- [ ] **Step 3: 実装する**
  - 試作の `capture.rs` を元にする。座標が (0,0) の画面がつながっているGPUで `DuplicateOutput` を呼ぶ。
  - 向きは `DXGI_OUTDUPL_DESC.Rotation`。カーソルの位置は回転後の座標なので、映像の座標で重ねる。
  - カーソルだけが動いたときも `next` は `true`。絵のコピーは画面が変わったときだけ。
- [ ] **Step 4: 通ることを確かめてコミット** — `feat: capture the main screen with its cursor`

### Task 6: Windowsの圧縮と全体の流れ

**Files:**
- Create: `src-tauri/src/screen/windows/{mod,encode}.rs`, `src-tauri/src/screen/pace.rs`
- Modify: `src-tauri/build.rs`, `.github/workflows/ci.yml`
- Test: 同じファイル

**Interfaces（Produces）:**
```rust
// pace.rs — 時刻を渡して使う。OSに依存しない
pub struct Tuning { pub interval: Duration /* 1秒/60 */, pub refine: Duration /* 300ms */, pub retry: Duration /* 500ms */ }
impl Pace {
    pub fn changed(&mut self, now: Instant);
    pub fn due(&self, now: Instant, key: bool, ready: bool) -> bool;
    pub fn sent(&mut self, now: Instant);
    pub fn wait(&self, now: Instant, key: bool) -> Duration; // 取り込みを待つ長さ。最長100ms
}
// windows/mod.rs
pub fn source() -> Source;
```

- [ ] **Step 1: 失敗するテストを書く**
  - `Pace`: 変化がなければ `due` は `false`。変化のあとは `interval` ごとに `true`、最後の変化から300msで止まる。`key` は止まった画面でも `true`。`ready == false` の間は `false` で、`true` になれば古い分をためずに1回だけ。
  - Windowsだけ: 1920×1080のNV12を30枚圧縮する。どの絵もその回で出てくる。1枚目と、`key` を頼んだ絵にSPS・PPS・IDRがある。Bスライスと詰め物（NAL 12）がない。
  - `without_filler` は詰め物だけを取り除き、ほかのNALはそのまま返す。
- [ ] **Step 2: 失敗を見る**
- [ ] **Step 3: 実装する**
  - 試作の `encode.rs` を元にする。GPUの圧縮が途中で失敗したら、その接続の間はソフトウェア版を使う。`static` には覚えない。
  - ビットレートは `Wanted::bits_per_second` が変わったときだけ設定し直す。
  - 取り込みが切れたら500msごとにやり直す。理由を出すのは、一度も映せていないときか、3秒続けて失敗したときだけ。
  - `build.rs`: `mfplat.dll` と `d3dcompiler_47.dll` を `/DELAYLOAD` にし、`delayimp.lib` をつなぐ。`source` の最初に `LoadLibraryW` で有無を見て、なければ `Err("このWindowsには映像の機能（メディア機能パック）が入っていません")`。
- [ ] **Step 4: CIの `app` に確認を足す** — `dumpbin /imports PocketPad.exe` の通常の読み込み一覧に `mfplat.dll` がなく、遅延読み込みの一覧にある。どちらかが違えば失敗にする。
- [ ] **Step 5: CIまで通してコミット** — `feat: encode the screen with Media Foundation`

### Task 7: PC側の設定画面

**Files:**
- Modify: `src-desktop/index.html`, `src-desktop/src/{api,settings,main}.ts`, `src-desktop/src/style.css`
- Test: `src-desktop/src/settings.dom.test.ts`

**Interfaces（Consumes）:** `settings.mirrorScreen`、`status.screenProblem`

- [ ] **Step 1: 失敗するテストを書く**
  - 「PCの画面を映す」が「ペンタブモード」のすぐ下にあり、説明とスイッチが結び付いている。
  - `penMode` がオフなら `disabled`、オンなら押せて `{ mirrorScreen: true }` を送る。`penMode` をオフにしても `mirrorScreen` の値は変えない。
  - `screenProblem` があれば下に理由を出し、`null` なら隠す。
- [ ] **Step 2: 失敗を見る** — `pnpm --filter ./src-desktop test`
- [ ] **Step 3: 実装し、通ることを確かめてコミット** — `feat(desktop): add the switch for showing the screen`

### Task 8: 通しの確認と文書

**Files:**
- Create: `e2e/screen.h264`（ffmpegで作る。1920×1080、左半分が赤、右半分が青、AUD付き、2秒、100KB以下）
- Modify: `src-tauri/examples/dev_server.rs`, `e2e/run.mjs`, `README.md`, `AGENTS.md`, 設計書

- [ ] **Step 1: `dev_server` に `--screen FILE` を足す。** ファイルをAUDごとに区切り、60枚/秒で繰り返す `Source` を渡す。標準入力の `screen off` / `screen on` で設定を切り替える。
- [ ] **Step 2: E2Eを書く**
  - 枠の左が赤、右が青に見え、枠と映像の位置と大きさが同じ。
  - 映像の上のペンが、これまでと同じ座標で届く。
  - `pause` と `screen off` のあと1秒以内に映像が隠れ、戻すとまた映る。
  - ページ側で `RTCPeerConnection` を閉じても、ペンは届き、映像は戻る。
- [ ] **Step 3: 実行する** — `pnpm e2e`。期待: すべて成功
- [ ] **Step 4: 文書を直す。** `AGENTS.md`: OS固有コードの場所に `screen/`、通信の項に「映像だけWebRTC（UDP）」、構成図。`README.md`: 使い方と、下の実機の確認項目。
- [ ] **Step 5: 全チェックを通してコミット、プッシュし、CIの3つのジョブの成功を見る** — `test: cover showing the screen end to end`
- [ ] **Step 6: 利用者に実機で確かめてもらう**
  - **入力の往復p95を同じ条件で比べる**: 設定画面の表示で、映像オフのまま60秒描いた値と、映像オンで60秒描いた値。差は5ms未満が目標。
  - 書きやすさ、文字の読みやすさ、カーソルの表示。
  - アプリの切り替え、ロック画面、UACからの復帰。一時停止とオフで映像がすぐ消えること。
  - 30分続けたときの発熱と電池。

入力の差が5ms以上なら、枚数と通信量の上限を下げて測り直し、それでも届かなければ利用者に相談する。
