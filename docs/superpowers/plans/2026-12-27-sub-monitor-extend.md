# サブモニター（画面を広げる） Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 端末をつなぐとPCの画面が1枚増え、触れて操作できるようにする。必要なドライバは、使う人がPocketPadの画面から入れたり消したりできる。

**Architecture:** OSに依存しない `display/` が「いつ出すか・消すか」を決め、専用のスレッドで動く。結果（どの画面に向けるか）をHubに知らせ、Hubが映像の取り込み先、タッチとペンの向き先、端末の枠の形をまとめて切り替える。ドライバの導入と削除は、同じexeを管理者として起動し直した別プロセスだけが行う。

**Tech Stack:** Rust、`windows` 0.62（SetupAPI、Display CCD）、`rust-embed`、Vanilla TypeScript、Vitest、Playwright

**Spec:** `docs/superpowers/specs/2026-12-27-sub-monitor-design.md`（F-43〜F-46）

## この計画の範囲

設計書の「進め方」の3（拡張）と4（配る準備）。複製とタッチは実装済み。

お手本は、ブランチ `claude/monitor-spike` の `1a69b2d` にある `src-tauri/examples/monitor_spike/`。実機で動き、レビュー済み。安全のための順番（記録を先に書く、失敗したら戻す、自分のものだけ消す）はそのまま引き継ぐ。`println!` と試験用の `MONITOR_SPIKE_TEST_RESTORE` は持ち込まない。このブランチはmainに入れない。

## 設計書にない点で、この計画で決めたこと

- 今の設定ファイルで使い方が「サブモニター」の人は、「メイン画面と同じ」のまま開く。新しく選ぶ人の初期値は「画面を広げる」。
- ドライバがない間は、「画面を広げる」を選んでも設定を保存しない。入れ終わったら保存する。やめたら元の使い方のまま。
- 仮想モニターを「メインの画面」にしていた場合、外すときは残りの画面をメインに戻す。試作は外さずに断っていたが、それでは見えない画面にタスクバーが残る。
- ほかの方法で入れたドライバのモニターが、つなぐ前から出ていたら、そのまま映し、切断しても外さない。
- 使っている途中で、使う人がWindowsの操作（Win+Pなど）でモニターを外したら、勝手に付け直さない。理由を出し、次の接続でまた出す。
- ARM版Windowsでは「画面を広げる」を選べない。

## Global Constraints

- ドライバは26.12.3。`MttVDD.dll` / `.inf` / `.cat` は1バイトも変えない。ハードウェアIDは `Root\MttVDD`。
- **使う人がボタンを押すまで、ドライバを入れない。すでにある同じドライバには、入れ直し・設定変更・削除をしない。**
- 証明書、署名の設定、Windowsの確認画面には手を出さない。発行元を信頼済みにするのは、使い捨てのCIの環境だけ。
- 管理者で動くのは `--install-display` と `--remove-display` のプロセスだけ。ファイルの場所などを引数で受け取らない。普段のPocketPadは管理者にしない。
- ドライバの名前付きパイプは使わない。外部と通信しない。
- 外した状態は保存し、加えた状態は保存しない。
- 出し入れ、導入、削除の前後で、ほかの画面の位置、大きさ、リフレッシュレート、向き、拡大縮小を比べ、違えば元に戻す。
- 解像度は60Hzの6つ: 1440×1080、1544×1080、1616×1080、1728×1080、1920×1080、1920×888。長い辺÷短い辺が一番近いものを選ぶ。
- 切断後は10秒待って外す。使い方の変更、PC側からの切断（QRの再発行）、アプリの終了では待たない。
- 操作の経路に、JSON、待ち合わせ、画面の構成を調べる呼び出しを足さない。`SetDisplayConfig` はHubのロックを持ったまま呼ばない。
- スマホ側に設定UIを置かない。`src-mobile/dist` は100KB以下、`PocketPad.exe` は15MB以下。
- OS固有のコードは `input/`、`screen/windows/`、`display/windows/` の中だけ。
- 各Taskの終わりに `cargo test`、`cargo clippy --all-targets -- -D warnings`（ホストと `x86_64-pc-windows-msvc`）、`cargo fmt --check`、`pnpm -r exec tsc --noEmit`、`pnpm -r test` がすべて通ること。Windowsだけの部分はCIで確かめる。

## Review Focus

1. 発行元の確認で「インストールしない」を選ぶ → 途中まで入れた分がすべて消え、もう一度押せる（Task 2、6）
2. Wi-Fiが切れて10秒以内に、縦横比の違う別の端末がつながる → 新しい端末の形で出し直す（Task 1）
3. 仮想モニターをメインの画面にしたまま切断する → 残りの画面がメインになる（Task 2）
4. 使っている途中でWindowsの操作でモニターを外す、または場所を動かす → 外したら理由が出る。動かしたらタッチが新しい位置に届く（Task 1、4、5）
5. ドライバをWindowsのデバイスマネージャーで消したあとにつなぐ → 黒い画面のまま待たせず、理由と［片付ける］が出て、片付けると入れ直せる（Task 5、6）

## ファイルの分担

| ファイル | 役目 |
| --- | --- |
| `src-tauri/driver/` | 同梱する4ファイル、`LICENSE`、`LICENSE-Microsoft`、`.gitattributes`（`* -text`） |
| `src-tauri/src/display/mod.rs` | 型、`Monitors` トレイト、OSの選択 |
| `src-tauri/src/display/layout.rs` | 解像度選び、置く場所、設定の比較、番号の振り直し（計算だけ） |
| `src-tauri/src/display/keeper.rs` | 出す・消す・待つの判断（計算だけ） |
| `src-tauri/src/display/worker.rs` | `Keeper` を動かすスレッド |
| `src-tauri/src/display/driver.rs` | 導入の結果の型、記録ファイルの読み書き、終了コード |
| `src-tauri/src/display/windows/{config,monitors,watch,devices,install}.rs` | ディスプレイ設定、出し入れ、変化の知らせ、デバイス、導入と削除 |
| `src-tauri/src/display/unsupported.rs` | Windows以外 |

---

### Task 1: 出す・消すの判断と `view`

**Files:**
- Create: `src-tauri/src/display/{mod,layout,keeper}.rs`
- Modify: `src-tauri/src/lib.rs`, `src-tauri/src/protocol/screen.rs`, `src-mobile/src/protocol.ts`, `requirements.md`（6章の `0x09`）
- Test: 各ファイルの `mod tests`、`src-mobile/src/protocol.test.ts`

**Interfaces:**
- Produces（`display`）:
  - `struct Size { width: u32, height: u32 }`、`struct Area { x: i32, y: i32, width: u32, height: u32 }`（どちらも `Copy + PartialEq + Debug`）
  - `const SIZES: [Size; 6]`
  - `fn nearest(view: Size, sizes: &[Size]) -> Option<Size>`
  - `fn place(size: Size, others: &[Area], remembered: Option<(i32, i32)>) -> (i32, i32)`
  - `struct Setting { at: Area, rate: Rate, rotation: i32, scaling: i32, signal: Signal }`、`fn changes(before: &[(String, Setting)], after: &[(String, Setting)]) -> Vec<String>`、`struct Kept<M>`（いずれも試作の `logic.rs` から）
  - `fn new_origin(staying: &[Area]) -> (i32, i32)`: 残りの画面に(0, 0)があれば(0, 0)、なければ(0, 0)に一番近い画面の左上
- Produces（`keeper`）:
  - `enum Input { Wanted(Size), Lost, Stop, Attached, Failed, Detached, Removed }`
  - `enum Order { Attach(Size), Detach }`
  - `Keeper::new(linger: Duration)`, `fn take(&mut self, input: Input, now: Instant) -> Option<Order>`, `fn due(&self) -> Option<Instant>`, `fn tick(&mut self, now: Instant) -> Option<Order>`
- Produces（`protocol::screen`）: `FromTablet::View { width: u32, height: u32 }`。TypeScript側は `encodeView(width: number, height: number): string`

- [ ] **Step 1: 失敗するテストを書く（layout）**

```rust
#[test]
fn the_nearest_shape_is_chosen_whichever_way_it_is_held() {
    let of = |w, h| nearest(Size { width: w, height: h }, &SIZES).unwrap();
    assert_eq!(of(1024, 768), size(1440, 1080));
    assert_eq!(of(768, 1024), size(1440, 1080));
    assert_eq!(of(1194, 834), size(1544, 1080));
    assert_eq!(of(1280, 800), size(1728, 1080));
    assert_eq!(of(412, 915), size(1920, 888));
    assert_eq!(of(1, 16384), size(1920, 888));
    assert_eq!(nearest(size(4, 3), &[]), None);
}

#[test]
fn a_remembered_place_is_used_only_while_it_fits() {
    let main = [area(0, 0, 1920, 1080)];
    let s = size(1440, 1080);
    assert_eq!(place(s, &main, None), (1920, 0));
    assert_eq!(place(s, &main, Some((-1440, 200))), (-1440, 200));
    assert_eq!(place(s, &main, Some((100, 0))), (1920, 0)); // 重なる
    assert_eq!(place(s, &main, Some((5000, 0))), (1920, 0)); // 離れている
    assert_eq!(place(s, &main, Some((1920, 1080))), (1920, 0)); // 角だけ触れる
}

#[test]
fn another_screen_becomes_the_main_one_if_the_virtual_one_was() {
    assert_eq!(new_origin(&[area(0, 0, 9, 9), area(-9, 0, 9, 9)]), (0, 0));
    assert_eq!(new_origin(&[area(-1920, 0, 1920, 1080)]), (-1920, 0));
}
```

  `changes`、`Kept`、`right_of` のテストは試作の `logic.rs` のものを移す。

- [ ] **Step 2: 失敗するテストを書く（keeper）**

  `linger` は10秒、時刻は手で進める。次を1つずつテストにする。

```rust
// 名前 → 確かめること
a_monitor_comes_when_wanted        // Wanted(A) → Attach(A)
one_order_at_a_time                // Attach(A)の返事の前の Wanted(B) は None。Attached のあと Detach、Detached のあと Attach(B)
it_stays_ten_seconds_after_a_loss  // Lost → None、due = +10s、tick(9.9s) → None、tick(10s) → Detach
the_same_shape_back_in_time_keeps_it // Lost → Wanted(A) → None、due = None
another_shape_back_in_time_replaces_it // Lost → Wanted(B) → Detach、Detached → Attach(B)
stop_does_not_wait                 // Stop → Detach。待っている間の Stop → Detach
stop_while_it_is_coming            // Wanted(A)、Stop、Attached → Detach
a_failure_is_not_tried_again_by_itself // Failed のあと None。次の Wanted(A) → Attach(A)
taken_away_by_the_user_is_left_so  // Attached、Removed → None、Lost → None、次の Wanted(A) → Attach(A)
stop_without_a_monitor_is_nothing  // Stop → None
```

- [ ] **Step 3: 失敗するテストを書く（view）**

```rust
#[test]
fn reads_the_size_of_the_tablet() {
    let view = |w: &str, h: &str| parse(&format!(r#"{{"type":"view","width":{w},"height":{h}}}"#));
    assert_eq!(view("1024", "768"), Some(FromTablet::View { width: 1024, height: 768 }));
    assert_eq!(view("1", "16384"), Some(FromTablet::View { width: 1, height: 16384 }));
    for (w, h) in [("0", "768"), ("1024", "16385"), ("-1", "768"), ("1.5", "768")] {
        assert_eq!(view(w, h), None, "{w} {h}");
    }
}
```
```ts
it('says how large the screen is, in whole pixels', () => {
  expect(JSON.parse(encodeView(1024.4, 767.6))).toEqual({ type: 'view', width: 1024, height: 768 });
});
```

- [ ] **Step 4:** `cargo test display protocol::screen` と `pnpm --dir src-mobile test` を走らせ、失敗を確かめる
- [ ] **Step 5:** 実装する。範囲の確認は `parse` の中で行い、呼ぶ側に任せない
- [ ] **Step 6:** `requirements.md` 6章の `0x09` に `view` を書く
- [ ] **Step 7:** 同じテストと Global Constraints のチェックが通ることを確かめ、`feat(display): decide when the extra monitor comes and goes` でコミット

---

### Task 2: ドライバを入れる・消す

**Files:**
- Create: `src-tauri/driver/*`, `src-tauri/src/display/driver.rs`, `src-tauri/src/display/unsupported.rs`, `src-tauri/src/display/windows/{mod,config,devices,install}.rs`
- Modify: `src-tauri/src/main.rs`, `src-tauri/src/lib.rs`, `src-tauri/Cargo.toml`（試作で足した `windows` の機能だけ）, `.github/workflows/ci.yml`

**Interfaces:**
- Consumes: Task 1の `Setting`、`changes`、`Kept`、`new_origin`
- Produces:
  - `enum Driver { None, Ours, Other, Unfinished, Unsupported }`（`Serialize`、camelCase）、`fn driver() -> Driver`（管理者でなくても呼べる）
  - `enum Installed { Done, Restart }`、`enum Problem { Declined, Existing, Folder, Failed(u32), Screens }`、`Problem::text(&self) -> String`
  - `fn install() -> Result<Installed, Problem>` / `fn remove() -> Result<Installed, Problem>`: 管理者の子プロセスを起動し、終わるまで待つ。専用の待てるスレッドから呼ぶ
  - `fn helper(args: impl Iterator<Item = OsString>) -> Option<i32>`: `--install-display` / `--remove-display` のときだけ処理して終了コードを返す
  - `config::{Config, Active, current() -> io::Result<(Config, Vec<Active>)>, detach() -> Result<(), String>, restore(..)}`

終了コード: 0 = 完了、10 = 完了・再起動が必要、11 = `Existing`、12 = `Folder`、13 = `Screens`（ドライバは入ったが画面を戻しきれない）、14 = `Declined`（発行元の確認で断った）、それ以外 = `Failed`。管理者の確認で断ったとき（`ERROR_CANCELLED` 1223）も `Declined`。

`Driver` の決め方: 記録もデバイスもない → `None`。記録にあるデバイスがある → `Ours`。記録があるのにデバイスがない → `Unfinished`。記録にないデバイスだけ → `Other`。CPUがx64でない → `Unsupported`。

- [ ] **Step 1: 失敗するテストを書く**

```rust
#[test]
fn the_driver_is_the_one_that_was_released() {
    for (name, hash) in [
        ("MttVDD.dll", "b0e39e6ea01171f1dca7b047d09100400f40883ce6a4fe1b37eb80ac095d7828"),
        ("MttVDD.inf", "2cb2bbf71a3174bc37e5e12be245eb8b767b6b3aac0ab2b36da55ccc61f943b9"),
        ("MttVDD.cat", "ee3501e3120210e16cf198b57cac55b23f4ad41a58f597199d99c47d6a5f5ac8"),
        ("LICENSE", "c2285c867ddc9b88f43b4f8fa2c77a9eec66207166c1217b37353a2ccd62ac03"),
    ] { assert_eq!(sha256(embedded(name)), hash, "{name}"); }
}
```

  そのほか: `the_settings_offer_exactly_our_sizes`（XMLの `<count>` が1、解像度が `SIZES` と同じ順で全部60Hz）、`every_problem_survives_the_exit_code`（全種類の往復と、知らないコードが `Failed`）、`the_marker_reads_back`（デバイス、前からあったINF、`WUDF` のキーが前からあったか）、`what_is_there_is_told_apart`（上の決め方の6通り）。SHA-256は開発用の依存（`sha2`、`[dev-dependencies]`）で計算する。

- [ ] **Step 2:** `cargo test display::driver` が失敗することを確かめる
- [ ] **Step 3: 導入を実装する。** 順番は次のとおり。4以降で失敗したら、削除と同じ手順で戻す
  1. 管理者かを確かめる。同じハードウェアIDのデバイスがあれば `Existing`。`%ProgramFiles%\PocketPad\display` に知らないファイルがあるか、`VDDPATH` がほかを指していれば `Folder`
  2. ほかの画面の設定を覚える
  3. 記録ファイル `installed-by-pocketpad.txt` を書く。ここから先は戻す対象
  4. exeの中のファイルを出し、`VDDPATH` を書き、デバイスを作り（番号を先に記録）、`UpdateDriverForPlugAndPlayDevicesW` で入れる
  5. 最大10秒、仮想モニターが自動でつながるのを待ち、つながったら外して保存する
  6. ほかの画面を比べ、違えば `restore` し、もう一度比べる
- [ ] **Step 4: `restore` を実装する。** まず覚えた構成をそのまま当てる。受け付けられなければ、画面をモニターのデバイスパスで探し直し、位置、大きさ、リフレッシュレート、向きを当てる。直ったら保存する（入れる前の状態なので）
- [ ] **Step 5: 外す処理を実装する。** 試作の2段階（保存せずに外す → 比べる → 保存）。仮想モニターがメインなら `new_origin` の分だけ全体をずらし、比べるときもずらした位置で比べる。残る画面が1枚もなければ外さず、理由を返す
- [ ] **Step 6: 削除を実装する。** 仮想モニターを外す → 記録にあるデバイスだけを消す → 前からあったもの以外の、同じ中身のINFを消す → `VDDPATH` と空になったキーを消す → 入れる前になかった場合だけ `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\WUDF\Services\MttVDD` を消す → ファイル、`display`、空なら `PocketPad` のフォルダーを消す → ほかの画面を比べて戻す。デバイスを消せなければ、ほかは残して `Restart` を返す
- [ ] **Step 7:** `main.rs` で、Tauriより前に `helper` を呼ぶ。1つしか起動しない仕組みに止められないようにするため
- [ ] **Step 8: CIの `display` ジョブを作る。** リリースビルドのexeを使い、発行元を信頼済みにする（試作の手順と注意書きを移す。使い捨ての環境だけ）→ 画面の設定を記録 → `--install-display`（コード0）→ 仮想モニターが外れている、ほかの画面が同じ → もう一度 `--install-display`（コード11、何も変わらない）→ `--remove-display`（コード0）→ デバイス、INF、レジストリの2か所、フォルダーがどれも残っていない。前からあったデバイスに手を出さない確認として、`devcon` 相当の手順で先に同じIDのデバイスを作った状態の `--install-display` がコード11になり、そのデバイスが残ることも見る
- [ ] **Step 9:** pushして `display` ジョブが通ることを確かめ、`feat(display): install and remove the bundled driver` でコミット

---

### Task 3: モニターを出す・外す（Windows）

**Files:**
- Create: `src-tauri/src/display/worker.rs`, `src-tauri/src/display/windows/{monitors,watch}.rs`
- Modify: `src-tauri/src/display/{mod,unsupported}.rs`, `src-tauri/src/display/windows/config.rs`, `.github/workflows/ci.yml`

**Interfaces:**
- Consumes: Task 1の `Keeper`、`nearest`、`place`。Task 2の `config`、`driver`
- Produces:

```rust
/// 映す画面。
pub struct Shown { pub name: Option<String>, pub area: Area }   // name: `\\.\DISPLAY3`。None はメイン
/// 画面の構成。origin は仮想デスクトップの左上。
pub struct Layout { pub main: Area, pub origin: (i32, i32), pub extra: Option<Shown> }

pub trait Monitors: Send {
    fn attach(&mut self, view: Size, at: Option<(i32, i32)>) -> Result<Shown, String>;
    fn detach(&mut self) -> Result<(), String>;
    /// 前回の異常終了で残ったものを外す。自分のドライバのときだけ。
    fn tidy(&mut self) -> Result<(), String>;
    fn layout(&self) -> Layout;
    /// 画面の構成が変わるたびに呼ぶ。
    fn watch(&mut self, changed: Box<dyn Fn() + Send>);
}
pub fn platform_monitors() -> Box<dyn Monitors>;

pub enum News { Extra(Shown), Gone, Failed(String), Moved(Layout) }
pub struct Display;  // Clone。スレッドへの送り口
impl Display {
    pub fn start(monitors: Box<dyn Monitors>, linger: Duration, tell: Box<dyn Fn(News) + Send>) -> Display;
    pub fn want(&self, view: Size, at: Option<(i32, i32)>);
    pub fn lost(&self);
    pub fn stop(&self);
    /// 外し終わるまで、最大3秒待つ。アプリの終了用。
    pub fn close(&self);
}
```

- [ ] **Step 1: 失敗するテストを書く（worker、にせの `Monitors`）。** `it_tidies_up_before_anything_else`、`a_wanted_monitor_is_told_of`、`a_failure_gives_its_reason`、`closing_waits_until_it_is_gone`、`closing_gives_up_after_a_while`（`detach` が返らなくても終わる）、`a_monitor_taken_away_outside_is_told_as_a_failure`（文は「仮想モニターが外れました。つなぎ直すとまた出ます。」）、`moving_it_is_told`。待ち時間は短い `linger` で試す
- [ ] **Step 2:** `cargo test display::worker` が失敗することを確かめ、`worker.rs` を実装して通す
- [ ] **Step 3: `attach` を実装する。** 試作の `attach` に大きさと `place` を加える。まずそのままの構成で当て、断られたときだけ `SDC_ALLOW_CHANGES`。前後を比べ、違えば戻してエラー。保存しない。加えたら `Shown.name` にGDIの名前を入れる
- [ ] **Step 4: ほかの方法で入れたドライバに対応する。** `Driver::Other` のときは、すでにつながっていればその画面を返し、`detach` は何もしない。つながっていなければモニターの推奨の大きさで加え、`EnumDisplaySettingsW` の一覧から `nearest` で選び直す。複数枚あれば最初の1枚
- [ ] **Step 5: `watch.rs` を実装する。** 見えないトップレベルウィンドウで `WM_DISPLAYCHANGE` と `WM_SETTINGCHANGE`（作業領域）を受ける。メッセージ専用ウィンドウには届かないので使わない
- [ ] **Step 6: CIで確かめる。** `display` ジョブの導入と削除の間に、`#[ignore]` を付けたテスト `the_monitor_comes_and_goes` を動かす: 6つの大きさすべてで出し入れでき、場所と大きさが頼んだとおり、ほかの画面が同じ、`(-1440, 0)` にも置ける、メインにした状態から外すと残りがメインになる、外した状態だけが保存される、`watch` が呼ばれる
- [ ] **Step 7:** `feat(display): attach and detach the extra monitor` でコミット

---

### Task 4: 選んだ画面を映し、そこへ入力する

**Files:**
- Modify: `src-tauri/src/screen/{mod,stream,unsupported}.rs`, `src-tauri/src/screen/windows/{mod,gpu}.rs`, `src-tauri/src/input/{mod,engine,unsupported}.rs`, `src-tauri/src/input/windows.rs`, `src-tauri/src/input/windows/{pen,touch}.rs`, `src-tauri/src/testing.rs`, `src-tauri/examples/dev_server.rs`

**Interfaces:**
- Consumes: `Area`
- Produces:
  - `Wanted::screen(&self) -> Option<&str>`、`Mirror::start(tablet: IpAddr, source: Source, screen: Option<String>)`
  - `struct Aim { pub screen: Area, pub origin: (i32, i32) }`、`InputBackend::aim(&mut self, aim: Option<Aim>)`
  - `InputEngine::aim(&mut self, aim: Option<Aim>)`: 画面が変わるとき（`screen` か `origin` が違う）は、先に指とペンを取り消す。`None` の間はペンと指を捨てる。マウス、キー、スクロールは今までどおり
  - `input::screen_aspect` はこのTaskでは残す。Task 5で `Layout` から出すように変え、そこで消す

- [ ] **Step 1: 失敗するテストを書く。** engine: `another_screen_takes_every_finger_and_the_pen_away`、`the_same_aim_again_leaves_them`、`without_a_screen_touches_and_the_pen_are_dropped`、`without_a_screen_the_mouse_still_works`。windows: `pixel_at` の既存のテストを `Aim` に合わせ、左（負の座標）と右のサブモニターの四隅を足す
- [ ] **Step 2:** 失敗を確かめる
- [ ] **Step 3:** `Gpu::of_main_screen` を `Gpu::of_screen(name: Option<&str>)` に変える。名前は `DXGI_OUTPUT_DESC.DeviceName` と比べる。見つからなければ取り込みの失敗として今の再試行に任せる
- [ ] **Step 4:** ペンとタッチは `Aim` の値だけを使い、送るたびの `GetSystemMetrics` をなくす
- [ ] **Step 5:** CIの `the_monitor_comes_and_goes` の続きで、仮想モニターを取り込めること、5か所（四隅から100pxと中央）のタッチが、右と左に置いたどちらでも1px以内で届くことを確かめる
- [ ] **Step 6:** チェックを通し、`feat: film and touch the chosen screen` でコミット

---

### Task 5: つないだら広がるようにする

**Files:**
- Modify: `src-tauri/src/config/mod.rs`, `src-tauri/src/server/{hub,mirror,session}.rs`, `src-tauri/src/app.rs`, `src-tauri/src/app/controller.rs`, `src-tauri/src/input/mod.rs`, `src-tauri/examples/dev_server.rs`, `src-mobile/src/{main,connection,screen}.ts`, `e2e/run.mjs`

**Interfaces:**
- Consumes: Task 1〜4
- Produces:
  - `enum MonitorKind { Extend, Mirror }`、`Settings.monitor_kind`（初期値 `Extend`）、`Settings.monitor_at: Option<(i32, i32)>`
  - `Settings::extends(&self) -> bool`（使い方が「サブモニター」で `Extend`）
  - `Timing.monitor_linger`（10秒）
  - `Hub::set_monitors(monitors: Box<dyn Monitors>)`: 最初の1回だけ。`Hub::on_monitor_moved(tell)`: 新しい位置を保存させる
  - `dev_server --extend`: にせの `Monitors` が `display attach 1440x1080 at 1920,0` と `display detach` を出力する

流れ:

```text
view ──→ Hub ──→ Display::want ──→（専用スレッドで出す）
                       │
          News::Extra ─┘→ Hub: engine.aim → 端末へ screenAspect → 映像を始める
切断 ──→ Display::lost ──→ 10秒 ──→ 外す
```

- [ ] **Step 1: 失敗するテストを書く**
  - config: `a_file_with_a_sub_monitor_and_no_kind_stays_a_mirror`（`mode: "monitor"` だけのファイル → `Mirror`）、`a_new_file_extends`、`monitor_at` が保存と読み直しで変わらない
  - hub（にせの `Monitors`）:
    - `the_picture_waits_for_the_monitor`: `view` の前と出す途中は映像を始めない。出たら1回だけ始まり、`Mirror::start` に画面の名前が渡り、`screenAspect` がその画面の形になる
    - `a_lost_phone_keeps_the_monitor_for_a_while`、`another_mode_takes_it_away_at_once`、`a_new_code_takes_it_away_at_once`、`shutting_down_takes_it_away`
    - `a_pause_leaves_the_monitor_and_the_picture`
    - `switching_to_the_same_as_main_shows_the_main_screen`: 指を離し、映像と縦横比をメインに変える
    - `why_there_is_no_monitor_is_said`: `screen_problem` に理由が入り、直ったら消える。ドライバがない、途中で止まっている、Windowsに断られた、の3通り
    - `moving_the_monitor_moves_the_touches_and_is_remembered`
    - `a_second_view_on_one_connection_is_ignored`
    - `input_does_not_wait_for_the_monitor`: `attach` が1秒かかる間も、カーソル移動が今と同じ時間で処理される
- [ ] **Step 2:** 失敗を確かめる
- [ ] **Step 3:** Hubを実装する。`News` は `Display` のスレッドから届き、Hubのロックは状態の更新の間だけ取る。`Layout` が変わるたびに、メイン画面を映しているときの `screenAspect` と `Aim` も更新する（今は、つないだ途中で解像度を変えると映像が伸びる）
- [ ] **Step 4:** 端末は、つながって最初の設定を受けたときに `encodeView(screen.width, screen.height)` を1回送る。画面が出るまでは、今の「準備中」の表示のままにする
- [ ] **Step 5:** アプリ: 起動時に `platform_monitors()` を渡し、終了時に `Display::close` を待つ。動かした位置は `Saver` で保存する。画面から届く設定で `monitor_at` を上書きしない（`preferred_ip` と同じ扱い）
- [ ] **Step 6: E2Eを足す。** `--extend` で、つなぐ → `display attach` → 映像が出る → 触れると `touch` が届く → 切断から約10秒で `display detach`。10秒以内につなぎ直すと `detach` が出ない。使い方を変えるとすぐ `detach`
- [ ] **Step 7:** `requirements.md` のF-44に拡張を書く
- [ ] **Step 8:** チェックとE2Eを通し、`feat: a connected tablet widens the desktop` でコミット

---

### Task 6: 設定画面

**Files:**
- Modify: `src-desktop/index.html`, `src-desktop/src/{api,main,settings,style}.*`（既存の分け方に従う）, `src-tauri/src/app.rs`, `src-tauri/src/app/{controller,view}.rs`
- Create: `src-desktop/src/monitor.ts`, `src-desktop/src/monitor.test.ts`, `src-tauri/driver/LICENSE-Microsoft`

**Interfaces:**
- Consumes: `Driver`、`install`、`remove`、`MonitorKind`
- Produces:
  - `AppState.display: { driver: 'none' | 'ours' | 'other' | 'unfinished' | 'unsupported', busy: boolean, restart: boolean }`
  - コマンド `install_display`、`remove_display`（どちらも `Result<AppState, String>`、待てるスレッドで動かす）、`licenses() -> Vec<{ name, text }>`
  - `install_display` が成功したら、使い方を「サブモニター」「画面を広げる」にして保存する

- [ ] **Step 1: 失敗するテストを書く**
  - `monitor.test.ts`: ドライバなしでサブモニターを選ぶと説明とボタンが出て、設定は送られない。ほかの使い方を選ぶと説明が消える。`ours` は「入っています」と［削除］、`other` は「ほかの方法で入っています」で［削除］なし、`unfinished` は「途中で止まっています」と［片付ける］、`unsupported` は「画面を広げる」を選べない。`busy` の間はどのボタンも押せない。削除は確認の1回を挟む
  - controller: 断ったら使い方が元のまま、理由が返る。成功したら `monitor` / `extend`。`ours` を使用中に削除すると、先に使い方が「メイン画面と同じ」になり、モニターが外れてから消す。導入中に2回目を押しても1つしか動かない
- [ ] **Step 2:** 失敗を確かめる
- [ ] **Step 3: 画面を作る。** 文は次のとおり

```text
サブモニター   端末の画面をPCの画面として使い、触れて操作できます
  (•) 画面を広げる        作業スペースが1枚増えます
  ( ) メイン画面と同じ    同じ内容を映します
  ドライバ: 入っています   [削除]

（ドライバがないとき）
  画面を広げるには、最初に1回だけドライバを入れます。
  ・入れるもの: Virtual Display Driver 26.12.3（作者: VirtualDrivers、無料）
  ・Windowsの確認が2回出ることがあります。管理者の許可と、発行元「SignPath Foundation」の確認です
  ・いつでもこの画面から削除できます
  ・まれに、入れたあと画面が映らなくなることがあります。直し方はREADMEにあります
  [ドライバを入れる]
```

  結果の文: 断った「ドライバを入れませんでした。使い方は前のままです。」、`Existing`「同じドライバがすでに入っています。そのまま使います。」（失敗にせず、使い方を保存する）、`Screens`「ドライバは入りましたが、ほかの画面の設定が変わりました。Windowsの設定の「ディスプレイ」で確かめてください。」、`Restart`「PCを再起動すると終わります。」

- [ ] **Step 4:** 画面の一番下に「使用しているソフト」を足し、ドライバのMITと、もとになったMicrosoftのサンプルのライセンス文をexeの中から出す。Microsoftの分は `microsoft/Windows-driver-samples` の `LICENSE` をそのまま使う
- [ ] **Step 5:** 960×640と最小の760×460、明るい・暗い配色でスクリーンショットを撮り、はみ出しと文の切れがないことを見る。キーボードだけで操作できることも見る
- [ ] **Step 6:** チェックを通し、`feat(desktop): choose to widen the desktop and manage its driver` でコミット

---

### Task 7: 文書と配る準備

**Files:**
- Modify: `README.md`, `requirements.md`（F-43〜F-46）, `AGENTS.md`, 設計書（状態と、この計画で決めたこと）

- [ ] **Step 1:** `AGENTS.md`: 「単一配布維持」に「基本機能はドライバなしで動くこと。サブモニターの拡張だけは、同梱した署名済みドライバを使う人の操作で入れてよい」を例外として加える。2章、3章、4.3、6章のOS固有コードの置き場所に `display/` を加える
- [ ] **Step 2:** `README.md`: 使い方、確認画面が2回出ること、削除のしかた、画面が映らなくなったときの直し方（Win+Ctrl+Shift+B → 再起動 → セーフモードのデバイスマネージャーで削除）、ドライバの名前と作者とライセンス。設定画面の画像を撮り直す
- [ ] **Step 3:** `requirements.md`: F-45を加え、F-43、F-44、F-46を今の動きに合わせる
- [ ] **Step 4:** CIの成果物の `PocketPad.exe` が15MB以下、`src-mobile/dist` が100KB以下であることを確かめ、`docs: the extra monitor and its driver` でコミット

---

### Task 8: 実機で確かめる（利用者と一緒に）

CIでは確かめられないもの。exeを渡し、1つずつ手順を書いて頼む。

- [ ] **Step 1:** 始める前に、試作のドライバの残り（パッケージ、`VDDPATH`、`C:\Program Files\PocketPad\display`）を調べる。残っていたら、消し方を案内してから始める
- [ ] **Step 2:** 設定画面からドライバを入れる。確認画面の出方、終わった直後と再起動後のメイン画面が165Hzのままか
- [ ] **Step 3:** 端末をつなぐ。画面が増える、つぶれない、触れた位置が合う、左側に動かしても合い、次も同じ場所に出る
- [ ] **Step 4:** Wi-Fiを数秒切る → ウィンドウが動かない。10秒以上切る → 画面が消え、ウィンドウがメインに戻る
- [ ] **Step 5:** タスクマネージャーで強制終了 → 起動し直すと、残った画面が消える。スリープからの復帰。管理者の確認で断る
- [ ] **Step 6:** 30分続けて使い、端末の熱と電池、遅れの感じを見る。30fpsの映像で遅れを測れるなら測る（目標: 中央値100ms以下）
- [ ] **Step 7:** 削除する → 165Hzのまま、ドライバ、フォルダー、レジストリが残らない。複製とタッチパッドが今までどおり動く

## 配る前に、別に決めること

この計画では作らない: PocketPad本体の署名、SignPathの利用規約の確認、ウイルス対策ソフトでの確認、ドライバを入れたことのない別のPC（Windows 10を含む）での確認。
