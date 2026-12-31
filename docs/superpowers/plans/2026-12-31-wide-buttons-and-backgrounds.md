# つなげたボタンと、背景の画像：引き継ぎと実装計画

作成: 2026-12-31。状態: **1行も実装していない**（設計書だけがある）。
この会話を知らないAIや開発者が、このファイルから始められるように書いてある。

**作るもの:** 左手デバイスのボタンを2つつなげて長方形にする機能と、タッチパッド、ペンタブ（映像を出さないとき）、左手デバイスの背景に好きな画像を出す機能。

## 1. 最初に読むもの（この順で）

1. `AGENTS.md`: 守る決まり。使うモデルは0章、遅延は4.1、プロトコルを変えるときは5章、検証は6章。
2. `docs/superpowers/specs/2026-12-31-wide-buttons-and-backgrounds-design.md`: **この機能の仕様の正。** このファイルと食い違ったら、設計書を優先する。
3. `docs/superpowers/specs/2026-12-31-button-images-design.md`: 背景は、この「ボタンの画像」の仕組みに乗せる。
4. `requirements.md` の F-41〜F-43、F-47〜F-50 と、6章の `0x07`、`0x0B`。

設計はまだ「この内容で作ってよい」という返事をもらっていない。利用者の修正（ペンタブの背景）は反映済み。ペンタブの背景をタッチパッドと別の画像にしたのは、設計した側の判断。

## 2. 作業のしかた

- ブランチは `claude/keen-tesla-885p76`。始める前に `git fetch`。プルリクエストは、利用者に頼まれるまで作らない。
- 利用者への返事と画面の文言は、中学生が読んで分かる日本語。コードのコメントは英語で、理由だけを短く。
- 1つのタスクごとに、テストを先に書く、作る、全部の確認を通す、コミットする。
- `requirements.md` とプロトコルの変更は、同じコミットに入れる（AGENTS.md 5章）。

確認のコマンド（リポジトリの一番上で）:

```bash
pnpm install
pnpm -r exec tsc --noEmit
pnpm -r test
pnpm build:web
```

```bash
cd src-tauri && cargo test && cargo clippy --all-targets -- -D warnings && cargo fmt --check
```

```bash
pnpm e2e
```

- `pnpm e2e` は、Playwright とChromiumがいる。全体で75秒の制限（`e2e/run.mjs` の `TIME_LIMIT_MS`）があり、今は約62秒かかる。足すステップは短くする。
- `cargo` を同時に2つ動かさない（e2eも中で `cargo` を使う）。
- 始めたときの数: スマホ425件、設定画面306件、Rust 537+9+53件が成功。`src-mobile/dist` は約42KB（上限100KB）。
- GitHubの自動チェックは、支払い設定の問題で2026-12-29から動いていない。手元の確認だけが頼りになる。

## 3. 参考にする所

**一番の手本は、ボタンの画像を作ったときのコミット。** 背景の設定、保存、送信、登録、表示は、どれも同じ流れになる。

| 見るもの | コマンド |
|---|---|
| PC側（保存、`0x07`、HTTP） | `git show 56ba8c0 dfa416b` |
| スマホ側（表示、取り直し） | `git show b58f17f 2bd84d1 c781213` |
| 設定画面（選ぶ、縮める） | `git show 7a03d37 9c23dba` |
| 暗い画像と白い画像のふち | `git show c6a063d` |
| 説明の書き方 | `git show bbf6c28` |

| 作るもの | 手本になる所 |
|---|---|
| `join` と `background` の読み書き | `src-tauri/src/config/deck.rs` の `DeckButton.image`、`config/images.rs` の `read_image`（壊れた値を「なし」にして、ほかを残す） |
| 重なりとはみ出しを直す | `config/deck.rs` の `Deck::sanitized` |
| 使っている画像の一覧 | `config/mod.rs` の `Settings::images`。**背景も必ず足す** |
| `0x07` | `config/mod.rs` の `ClientConfig`、`ClientLayout`、`ClientButton`。スマホ側は `src-mobile/src/protocol.ts` の `isFace`、`isLayout`、`ClientConfig` |
| 映像を出すかどうか | `config/mod.rs` の `Settings::shows_screen`、`mirror_screen` |
| 隠れたマスの「押した」を無視 | `src-tauri/src/input/engine.rs` の `deck_button` |
| 画像の上限 | `config/images.rs` の `MAX_IMAGE_BYTES`。`app.rs` の `sent_image` も同じ値を見る |
| 画像の配信 | `src-tauri/src/server/mod.rs` の `/images/{*name}`。変更はいらない |
| スマホのボタンの並び | `src-mobile/src/deck.ts` の `slotElement`、`used`、`build`、`show`。大きさは `style.css` の `#deck-buttons` |
| 読み込みと取り直し | `src-mobile/src/face.ts` の `pictureOf` と `retry`、`main.ts` の `dropped` |
| 案内の文字の下地 | `style.css` の最後の `#status:not(:empty)` |
| ペンタブの枠 | `src-mobile/index.html` と `style.css` の `#sheet`、`ui.ts` の `apply` |
| 画像を選ぶ欄 | `src-desktop/src/image.ts` の `createImageField` と `shrink`。使い方は `deck.ts` のダイヤルの役割の行 |
| ボタンのダイアログ | `src-desktop/src/editor.ts`（`takesImage`、`asksHold` などの指定で欄を出し分ける）と `index.html` の `editor-…` |
| マスの入れ替え | `src-desktop/src/deck.ts` の `swap`、`slotUnder`、`mark`、`keydown` |
| 使い方ごとに欄を隠す | `index.html` の `data-touchpad-only`、`data-deck-only` と `monitor.ts`、`settings.ts` の `mirrorScreen` |
| e2eの見本 | `e2e/run.mjs` の「images show on the bar…」の前後。PC側の操作は `src-tauri/examples/dev_server.rs` の命令（`images`、`mode pen`、`screen on` など） |

## 4. 決めた形

```rust
// config/deck.rs
#[serde(rename_all = "camelCase")]
pub enum Join { Right, Below }
// DeckButton: label, image, join: Option<Join>, press（この順）
// DeckLayout: name, background: Option<ImageId>, dial, buttons
// Settings: touchpad_background: Option<ImageId>, pen_background: Option<ImageId>
```

```ts
// src-mobile/src/protocol.ts と src-desktop/src/api.ts
type Join = 'right' | 'below';
// ClientConfig.background?: string           今の使い方の背景。PCが選ぶ
// DeckLayout.background?: string
// DeckButton.join?: Join                     隠れたマスはスマホに null で届く
```

マスの番号は、左上から右へ0〜11。横3列。「右」の相手は `at + 1`、「下」の相手は `at + 3`。

**つなげたボタンを動かす計算。** 設計書の「ドラッグか `Ctrl` + 矢印キーで動かすと」の決まりを、次の形で確かめてある（約490万通りで、重なり、はみ出し、中身の消失、隠れた中身のずれがないことを確認）。`from` と `to` は、見えているボタンの左か上のマス。`at` は、動かしたボタンの着いた所（キーボードのとき、ここにフォーカスを移す）。

```js
const COLUMNS = 3, SLOTS = 12, STEP = { right: 1, below: COLUMNS };

function cells(at, join) {
  if (!join) return [at];
  const other = at + STEP[join];
  if (at < 0 || other >= SLOTS || (join === 'right' && other % COLUMNS === 0)) return null;
  return [at, other];
}

/** The slot whose button covers `cell`, or `cell` itself. */
function originOf(buttons, cell) {
  const origin = buttons.findIndex((b, at) => b?.join && at + STEP[b.join] === cell);
  return origin < 0 ? cell : origin;
}

function move(buttons, from, to) {
  if (from === to) return null;
  const join = buttons[from]?.join, other = buttons[to]?.join;
  if (other && other !== join) {
    if (join) return null; // joined the other way round
    const back = move(buttons, to, from); // the joined one goes to the small one's place
    return back && { ...back, at: back.moved[from] };
  }
  const own = cells(from, join);
  for (const origin of other || !join ? [to] : [to, to - STEP[join]]) {
    const place = cells(origin, join);
    if (!place || origin === from) continue;
    const pushed = place.filter((c) => !own.includes(c));
    const freed = own.filter((c) => !place.includes(c));
    if (!other && join && pushed.some((c) => buttons[c]?.join || originOf(buttons, c) !== c)) continue;
    const next = [...buttons], moved = {};
    freed.forEach((c, i) => { next[c] = buttons[pushed[i]]; moved[pushed[i]] = c; });
    place.forEach((c, i) => (next[c] = buttons[own[i]]));
    return { buttons: next, at: origin, moved };
  }
  return null;
}
```

`Ctrl` + 矢印キーの行き先は、押した向きの、自分のマスの外の最初のマス（右とつなげたボタンの→は `at + 2`、下とつなげたボタンの↓は `at + 6`）。そこを `originOf` に通す。

## 5. タスク

### タスク1: PC側の設定と `0x07`（Rust、`protocol.ts`、`requirements.md` 6章）

- [ ] `Join`、`join`、`background`、`touchpad_background`、`pen_background` を足す。どれも、ないときは書かず、壊れた値は「なし」として読む。
- [ ] `sanitized` で、マスの番号の順に見て、はみ出す `join`、相手が隠れているかつなげたボタンである `join`、隠れているマスの `join` を消す。中身は消さない。
- [ ] `Settings::images` に背景を足す。
- [ ] `ClientConfig.background` をPC側で選ぶ。ペンタブは `mirror_screen` がオフのときだけ。**`screen` や `shows_screen(paused)` で決めない**（映像がオンのまま一時停止すると、背景が出てしまう）。
- [ ] 隠れているマスはスマホに `null` で送り、「押した」を無視する。「離した」は受ける。
- [ ] `MAX_IMAGE_BYTES` を4MBにする。
- [ ] `protocol.ts` の型と検査を合わせる。
- [ ] `dev_server.rs` に、つなげたボタンと背景を用意する命令（例: `joined`、`backgrounds`）を足す。
- テスト: 今の設定ファイルがそのまま読める。知らない `join` でボタンが消えない。直し方の各場合。使い方と `mirror_screen` ごとの `background`。`0x07` のJSON。「初期状態に戻す」で背景と `join` が消える。背景の画像が片付けで消えない。

### タスク2: スマホの画面

- [ ] つなげたボタンを、`grid-area` で場所と大きさを決めて置く。間の16pxも含めた大きさにする。ほかのボタンの位置と大きさは1pxも変えない。
- [ ] `used` で、下とつなげたボタンの下半分も数える。
- [ ] 背景の部品を新しいファイル（例: `background.ts`）に作る。`#app` の後ろに、画面いっぱいの1枚（`object-fit: cover`、`pointer-events: none`）。左手デバイスでは `layouts[layout].background`、ほかは `config.background`。
- [ ] 読み込めなかったら黒。つなぎ直したら取り直す。使い方や配置を続けて変えたとき、遅れて届いた前の画像を出さない。
- [ ] 背景があるときの、案内の文字の下地と、ペンタブの枠の色と文字の下地。
- テスト: 390x760、760x390、640x320、1180x746での位置と大きさ。空いた行の詰め方。使い方、配置、「PCの画面を映す」の切り替え。背景の上でのカーソルとペンの操作。
- 計測: 大きい背景があるときとないときで、指を動かしてから送るまでの時間とコマ落ちを比べ、結果を書き残す。**遅くなるなら、直すまで先に進まない**（遅延は、この製品の最優先）。

### タスク3: 設定画面で、ボタンをつなげる

- [ ] ダイアログの「画像」の下に「つなげる」（「つなげない」「右のボタン」「下のボタン」）。左手デバイスのボタンだけに出す。選べないものは押せない。
- [ ] マスをつなげた形で出し、隠れたマスは出さない。
- [ ] `swap` を、4章の `move` に置き換える。置けない所では印を出さず、離しても何も起きない。
- [ ] 保存するボタンの項目は、PCと同じ順（`label`、`image`、`join`、残り）で書く。違うと、PCの返事のたびにマスが描き直される。
- テスト: 4章の計算を、でたらめな配置でも確かめる。種類や画像を変えても `join` が残る。「空にする」で隠れた中身が出る。

### タスク4: 設定画面で、背景を選ぶ

- [ ] `shrink` と `createImageField` に、縮める大きさを渡せるようにする。背景は長い辺2560px。4MBを超えたら、画質を下げて作り直す。ボタンの画像は256のまま。
- [ ] 欄を3か所に足す: タッチパッドの「スマホの画面」、ペンタブの「PCの画面を映す」の下（オフのときだけ）、左手デバイスの配置の名前の下。
- [ ] 画像を保存している間に配置を切り替えても、別の配置に付かない（ダイヤルの役割の `picture.reset()` と同じ考え方）。
- テスト: 上限、切り替え中の保存、外す、欄の出し分け。設定ウィンドウの820x460でも使える。

### タスク5: 説明と全体の確認

- [ ] `requirements.md` に F-51（つなげたボタン）と F-52（背景の画像）を足し、F-41、F-42、F-47、F-48、F-50、9章を合わせる。
- [ ] `README.md` に使い方と、実機の確認の項目を足す。`AGENTS.md` 3章に新しいファイルを足す。設計書の状態を直す。
- [ ] 全部の確認を通し、変更の全体を見直す。

## 6. 間違えやすい所

- 設定画面には、PCの状態が1秒に2回届く。中身が変わったときだけ描き直す（`refill`）。
- スマホの `0x07` も、設定を1つ変えるたびに全部届く。画像を作り直すと、ちらつく。
- 触れている指があるボタンの要素を、ページから外さない。離したことが分からなくなり、キーが押しっぱなしになる（`deck.ts` の `build` のコメント）。
- 設定ウィンドウのCSPは `blob:` の画像を許さない。`data:` を使う。CSPは変えない。
- `loading="lazy"` の画像は、大きさがないと読み込まれない。
- 画像のファイルの読み書きを、入力の通り道、ハブのロックの中、`async` のスレッドで行わない（`spawn_blocking`）。
- スマホの画面に、設定や切り替えのボタンを置かない。

## 7. 前の機能から残っていること

実機での確認は、まだ何もしていない（README の確認リスト）。次の小さな点は、直さないと決めて残してある。

- 画像の保存が終わる前に役割を動かしたり配置を切り替えたりすると、選んだ画像は何も言わずに捨てられる。
- 820x460では、文章のボタンの注意書きがスクロールしないと見えない。
- ダイヤルの長い名前の「…」が「..」に見えることがある。
- `add_image` と `get_image` のコマンドそのもののテストはない。
- `viewBox=",0 24 24"` のような壊れたSVGは、崩れたまま登録される。
