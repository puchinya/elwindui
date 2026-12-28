# TrayIcon Runtime & Backend Architecture

規範仕様: [`../../specs/ui_spec.md`](../../specs/ui_spec.md) §4 `TrayIcon`, [`../../specs/platform_spec.md`](../../specs/platform_spec.md) §3, [`../../specs/dsl_spec.md`](../../specs/dsl_spec.md)

関連 Issue: [#401](https://github.com/puchinya/elwindui/issues/401)

## 1. Core Component & Peer Boundary

`elwindui::ui::TrayIcon` (`crates/elwindui-core/src/ui/controls/tray_icon.rs`) は `Window` と同格の Core 所有トップレベル host component（非 `UIElement`）であり、遅延実現される [`TrayIconPeer`](../../../crates/elwindui-core/src/ui/native.rs) を持つ。

- **3 相遅延実現（`Window` と同一順序）**:
  1. `NativePeerFactory::create_tray_icon(self.self_weak.clone())` で peer を 1 回だけ生成。
  2. 保持中の論理状態（`icon`, `tooltip`）を peer へ反映。
  3. ネイティブクリックコールバック（`Weak<dyn TrayIconExt>` のみ捕捉）を最後に登録。
- Core は peer 呼び出しやユーザーコールバック（`on_click`, `MenuItem::on_select`, `ViewFactory`, `on_unmount`）をまたいで `RefCell` 借用を保持しない。

## 2. Click Routing (Core Single Source of Truth)

バックエンドの `TrayIconPeer` は OS 固有のイベントを platform-neutral な `TrayClickEvent { kind: TrayClickKind, anchor: PopupAnchor, work_area: Rect, popup_dismissed_by_this_click: bool }` に変換して Core へ通知する。ルーティング規則は Core の `TrayIcon::handle_click` に一元化する:

1. **`TrayClickKind::Primary`**:
   - `popup` が `Some`: 現在開いているトレイポップアップがあるか、`popup_dismissed_by_this_click == true`（Windows の deactivation-before-click のように同一クリックで既に light-dismiss 済み）の場合は閉じてトグル終了（`on_click` があれば 1 回だけ発火し、再オープンしない）。閉じていれば `on_click`（設定時）の後に、トレイが依然可視かつ未クローズであることを再確認してから `ContextMenuService::open_custom_popup_for_host_with_cancel` でポップアップを開く。
   - `popup` が `None`: 開いているアクティブポップアップを閉じた上で、`on_click` があれば発火、無ければ `self.menu` の借用を解放してから `menu` を `menu_presentation` に従って表示する。
2. **`TrayClickKind::Secondary`**:
   - 開いているアクティブポップアップを先に閉じる。
   - `self.menu` の借用を解放してから、`menu` が `Some` なら `Native`（`peer.show_native_menu`）または `Custom`（`ContextMenuService::open_custom_menu_with_cancel`）で表示する。

## 3. Non-`UIElement` `ViewFactory` & Popup Lifecycle

- `ViewBuildContext { owner: Weak<dyn UIElementExt>, environment }` と `ViewFactory::build` は既存契約を維持する。
- 非 `UIElement` ホスト（`TrayIcon`）向けに `ViewFactory::build_for_any_owner(&self, owner: &Weak<dyn Any>, environment: EnvironmentContext)` を追加し、`owner.upgrade()?` による機械的な生存保証を維持する。宣言的 `popup: view! { .. }` は `context_popup: view! { .. }` と同一の `elwindui-codegen` lowering 経路を使い、`Weak<LexicalOwner>` を直接捕捉する。
- `ContextMenuService::open_custom_popup_for_host_with_cancel` / `open_custom_menu_with_cancel` は `open_custom_popup` と同一の `PopupDismissState`（`Building` → `Open` / `Dismissed`）・`PopupDismissAction`・`calculate_popup_placement`・失敗時 `unmount_subtree` 経路を共有し、build 開始前に `TrayIcon` へ取消ハンドルを登録することで `hide()` / `close()` / `close_popup()` が生成中・表示中のポップアップを確実にキャンセルし、1 回のみ `unmount_subtree` して遅れた handle を閉じる。
- `PopupSurfaceHandle::is_open(&self) -> bool` により、トレイアイコン再クリック時にネイティブ light-dismiss 済みか現在表示中かを正確に判定する。
- `TrayIcon::close()` は最初に終端状態（`TrayCloseState::Closing`）へ遷移し、`close()` 後の `show()` や peer 生成を禁止する。`TrayIcon::unmount_override()` と `TrayIcon::hide()` はアクティブまたは生成中のトレイポップアップを閉じる。ポップアップの生成中・表示中・通常 dismiss/teardown 中（Core 起点・バックエンド起点の双方を `PopupRequest::teardown_scope` で括る）に `TrayIcon::close()` が呼ばれた場合、終端・取消状態を即座に確定しつつ最終 teardown（`tray:on_unmount` → `peer.close()` / 保持解除）はポップアップの全 `unmount_subtree` とネイティブ detach 完了後まで遅延し、常に `popup:child_unmount` → `popup:root_unmount` → `popup:native_detach` → `tray:on_unmount` → `peer:close` の順序を維持する。`TrayCloseState::Closing` の全期間（`__is_close_in_progress() == true`）を通じて AppKit / WinUI 3 の `application::exit()` は当該トレイを強制除去・早期終了せず、実際の `release_tray_icon` 完了後に終了する。
- バックエンドが `content` をアタッチした後に同期ネイティブクローズが発生した場合は `is_open() == false` のハンドルを返すことで「バックエンド側で 1 回 `unmount_subtree` 済み」であることを Core へ伝達し、Core の失敗時 `unmount_subtree`（未アタッチ時のみ）との二重 traversal を防ぐ。

## 4. Application Retention & Termination

- AppKit / WinUI 3 の双方が `WINDOWS` と並列に `TRAYS: RefCell<Vec<RetainedTrayIcon>>` を管理する（Issue #254 と同一の strong retention + 短借用取り出し後 drop 規則）。
- 自動終了条件は **`WINDOWS.is_empty() && TRAYS.is_empty()`** とする。
  - `TrayIcon` を持たないアプリは従来どおり最後の `Window` クローズで自動終了する。
  - 1 つ以上の保持中 `TrayIcon` がある間は全 `Window` を閉じても常駐を継続する。
  - WinUI 3 では `startup_trampoline()`（`App::OnLaunched` から `startup()` 実行前）で `Application::Current()` に `DispatcherShutdownMode::OnExplicitShutdown` を設定し、`InnerTrayPopupSurface` や一時 `Window` の `XamlWindow::Close()` が既定の `OnLastWindowClose` でイベントループを早期終了させないようにした上で、終了判定を `app.rs` の `exit_if_idle()` および `application::exit()`（`Application::Current().Exit()`）へ一元化する（Issue #413）。
- `elwindui::application::exit()` は保持中の全 `TrayIcon`（および `Window`）をクローズ・破棄してからネイティブイベントループを終了し、ゴーストアイコン残存を防ぐ。
- `elwindui::application::set_activation_policy(ActivationPolicy)` / `activation_policy()` は `elwindui-core` が定義するプラットフォーム中立 enum `ActivationPolicy::{Regular, Accessory}` を受け取り、AppKit では `NSApplication::setActivationPolicy`（`Regular` / `Accessory`）へ反映して macOS Dock 表示を制御し、WinUI 3 では論理値を保持する（Windows では通常ウィンドウ 0 個＋`IsShownInSwitchers = false` ポップアップで既にタスクバー非表示となる）。

## 5. Backend Realization

### AppKit (`crates/elwindui-backend-appkit`)

- `NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength)` を `show()` 時に生成し、`hide()` / `close()` / `dispose()` で `removeStatusItem:` により確実に除去する。
- ボタンは `LeftMouseDown | RightMouseDown` でアクションを受け取り、トレイ用 `InnerPopupSurface` のローカル監視からステータスアイテム自身の `windowNumber` を除外することで、ポップアップ表示中のトレイアイコン再クリックが「light-dismiss → 即再オープン」せず確実にトグルクローズされるようにする。
- `IconSource::System` は SF Symbol `NSImage`（`setTemplate(true)`）を、`IconSource::Image` は既存の `resolve_cgimage` / `rasterize_vector_image_to_cgimage` を 18×18pt の `NSImage` に変換して再利用する。
- Native メニューは `NSStatusBarButton` 上で `NSMenu::popUpMenuPositioningItem_atLocation_inView` を都度呼び出し（`setMenu:` の常時固定を行わないことで Core の左/右クリック振り分けを維持）、Popup / Custom メニューは `owner_window == None` の場合に ownerless `NSPanel` サブクラス（`ElwinduiTrayPopupPanel`: `NonactivatingPanel`, `canBecomeKeyWindow == YES`, `hidesOnDeactivate == false`, `NSPopUpMenuWindowLevel`, `CanJoinAllSpaces | FullScreenAuxiliary | Transient`）を使用する。既存の `Window` 所有ポップアップは従来どおり平の `NSWindow`（`canBecomeKeyWindow == NO`）を維持してフォーカス契約を不変に保つ。

### WinUI 3 (`crates/elwindui-backend-winui3`)

- UI スレッド上にメッセージ受信用隠し HWND を生成し、`Shell_NotifyIconW`（`NIM_ADD` / `NIM_SETVERSION` / `NIM_MODIFY` / `NIM_DELETE` / `NOTIFYICON_VERSION_4` + `NIF_SHOWTIP`）でトレイアイコンと標準 tooltip を管理する。`RegisterWindowMessageW("TaskbarCreated")` を監視し、Explorer 再起動時に可視トレイアイコンと tooltip を再登録する。
- `IconSource` は既存 Win2D パイプライン（`IconSource::System` は Core の `__system_icon_vector` 経由）で DPI 対応サイズ（`Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi}` による `SM_CXSMICON`/`SM_CYSMICON`）の BGRA8 へラスタライズし、`CreateIconIndirect` で `HICON` を生成する（変換成功時のみ旧 `HICON` を差し替え `DestroyIcon` し、変換失敗時は既存の有効 `HICON` または初期既定 `HICON` を保持する。明示的な `None` 指定のみクリアする）。
- アンカー矩形は `Shell_NotifyIconGetRect`（失敗時は `GetCursorPos` フォールバック）から Core Screen Logical 座標へ変換し、`DisplayArea::GetFromPoint` で作業領域を取得する。
- Native メニューは可視 XAML ウィンドウ 0 個でも動作するよう Win32 `CreatePopupMenu` + `InsertMenuItemW`（`MENUITEMINFOW` でテキスト・ショートカット・有効状態・`MIIM_BITMAP` による premultiplied 32bpp `HBITMAP` アイコンを設定）+ `TrackPopupMenuEx`（`anchor` 変換座標と `TPMPARAMS.rcExclude` を使用）で構築・実行し、選択・キャンセル・失敗の全経路で RAII ガードにより `DestroyMenu` と全 `HBITMAP` を解放する。
- `popup` / `Custom` メニュー用の `PopupHost`（`inner/tray_popup.rs`）は、親 `Window` の `XamlRoot` に依存しない枠なし独立 WinUI `Window`（`AppWindow` の `OverlappedPresenter` でタイトルバー/枠なし・`IsShownInSwitchers = false`・`IsAlwaysOnTop = true`）上に `TreeHost` を載せ、`Activate()` 後の未アタッチ早期失敗返却と `set_tree()` 後の既クローズハンドル返却による 1 回 `unmount_subtree` 境界、`SizeChanged` 再配置、Escape / `Activated(Deactivated)` による light-dismiss、`WM_LBUTTONDOWN`・物理主ボタン押下状態・`NIN_SELECT` を用いた決定的トグル判定（`popup_dismissed_by_this_click` 通知により `on_click` を失わず再オープンのみ抑止）を守る。

### GTK4 (`crates/elwindui-backend-gtk4`)

- 現状スタブバックエンドのため `NativePeerFactory::create_tray_icon` は既定の unsupported panic を維持し、`application::exit()` のみスタブを提供する。
