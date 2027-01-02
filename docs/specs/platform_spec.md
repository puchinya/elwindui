# ElwindUI Platform 仕様

本仕様書は、ElwindUI のnative runtime起動と、UIElement 階層に属さない OS サービス（ファイルダイアログ等）の公開仕様を定義する規範仕様（Normative Specification）である。

---

## 1. 範囲

本書は facade crate が公開するnative runtime初期化・application loopと、`elwindui::platform` 名前空間配下の OS プラットフォーム固有サービスの契約を規定する。

なお、UI要素自身のドラッグ＆ドロップイベント等（UIツリー上のイベントハンドリング）は [UI Specification](ui_spec.md) の対象であり、本書の対象外である。

---

## 2. 名前空間と正準パス

Runtime起動 API の正準パスは `elwindui::{init, InitError}`、`elwindui::application::{run, exit, ActivationPolicy, set_activation_policy, activation_policy}`、`#[elwindui::main]` である。OSサービス API の正準パスは以下の通りである。

```rust
elwindui::platform::<module>::<function>()
```

利用時は通常の Rust モジュールインポートに従う。

```rust
use elwindui::platform::file_dialog;

let path = file_dialog::open().await;
```

---

## 3. runtimeの初期化とapplication loop

- `elwindui::init() -> Result<(), elwindui::InitError>` は、選択されたnative backendが必要とするprocess-wide初期化を行う。同一processでWindowを作成する前にUI threadから呼び出す。
- `elwindui::application::run(startup)` はnative application loopを開始し、そのUI thread上で `startup: FnOnce()` を呼び出す。`init()` と `run()` は同じOS threadから呼び出す。
- `elwindui::application::exit()` は UI thread から呼び出し、保持中の全 `TrayIcon`、`Window`、`ApplicationMenu` を安全にクローズ・破棄（ネイティブのトレイアイコン残存を防ぐ）した上で native application loop を終了する。終了処理の中で新しく表示されたものも閉じる。`TrayIcon`、`Window`、`ApplicationMenu` の `close()` の途中（`on_unmount` など）から呼んだ場合は、その `close()` が終わってから application loop を終了する。`exit()` の後、その `close()` が終わるまでに新しく表示されたものも、終了の前に閉じる。
- `elwindui::application::set_activation_policy(policy: ActivationPolicy)` / `activation_policy() -> ActivationPolicy` は、プロセス全体の Dock / アプリスイッチャー表示ポリシー（`ActivationPolicy::Regular` [既定] / `ActivationPolicy::Accessory`）を切り替える。macOS では `NSApplicationActivationPolicy` へ反映し、`Accessory` によりトレイ常駐専用アプリを Dock から非表示にできる。Windows ではタスクバー表示がウィンドウ単位でありウィンドウ 0 個の時点でタスクバーに表示されないため、論理値を保持する no-op とする。UI thread から呼び出す。
- 自動終了契約: 保持中の `Window` と `TrayIcon` がともに 0 個になったときにアプリケーションは自動終了する（`TrayIcon` を使わない既存アプリケーションの終了動作と完全互換）。`ApplicationMenu` はこの数に含めない。
- `#[elwindui::main]` は引数を取らない通常のRust `main` 関数に適用し、関数本体を `init()` 成功後に `application::run` へ渡す。初期化失敗時はapplication loopを開始しない。
- `#[elwindui::main]` で起動したアプリケーションでは、`elwindui::core::task::spawn_background(future)` が使える。`'static + Send` のfutureをUI thread以外で実行し、結果を `.await` できる `JoinHandle` を返す。`#[elwindui::main]` を使わず、background runtimeも用意していない場合の呼び出しはpanicする。
- 対象OSに対応するbackend featureが有効でない構成はcompile errorとする。

---

<a id="3-file-dialogs"></a>
## 4. ファイルダイアログ

`elwindui::platform::file_dialog` モジュールは、OS標準のモーダルファイル選択・保存ダイアログ機能を提供する。

### 4.1 `open`

OS標準のファイルオープンパネルを表示し、ユーザーが選択したファイルのパスを返す。

#### シグネチャ

```rust
pub async fn open() -> Option<std::path::PathBuf>
```

#### 挙動と意味
- アプリケーションのUIスレッドから呼び出される。
- キャンセルされた場合、またはファイルが選択されなかった場合は `None` を返す。
- ユーザーがファイルを選択して確定した場合は `Some(PathBuf)` を返す。

---

### 4.2 `save`

OS標準のファイル保存パネルを表示し、ユーザーが指定した保存先ファイルのパスを返す。

#### シグネチャ

```rust
pub async fn save() -> Option<std::path::PathBuf>
```

#### 挙動と意味
- アプリケーションのUIスレッドから呼び出される。
- キャンセルされた場合は `None` を返す。
- 保存先パスが確定した場合は `Some(PathBuf)` を返す。

---

## 5. 関連仕様

- [UI Specification](ui_spec.md) - UI要素とコントロールの規範仕様
- [DSL Specification](dsl_spec.md) - DSLにおける非同期コマンド・ハンドラ呼び出しの仕様
