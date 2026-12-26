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

バックエンドの `TrayIconPeer` は OS 固有のイベントを platform-neutral な `TrayClickEvent { kind: TrayClickKind, anchor: PopupAnchor, work_area: Rect }` に変換して Core へ通知する。ルーティング規則は Core の `TrayIcon::handle_click` に一元化する:

1. **`TrayClickKind::Primary`**:
   - `popup` が `Some`: 現在開いているトレイポップアップがあれば閉じてトグル終了（`on_click` があれば発火）。閉じていれば `on_click`（設定時）の後に `ContextMenuService::open_custom_popup_for_host` でポップアップを開く。
   - `popup` が `None`: 開いているアクティブポップアップを閉じた上で、`on_click` があれば発火、無ければ `menu` があれば `menu_presentation` に従って表示する。
2. **`TrayClickKind::Secondary`**:
   - 開いているアクティブポップアップを先に閉じる。
   - `menu` が `Some` なら `Native`（`peer.show_native_menu`）または `Custom`（`ContextMenuService::open_custom_menu`）で表示する。

## 3. Non-`UIElement` `ViewFactory` & Popup Lifecycle

- `ViewBuildContext { owner: Weak<dyn UIElementExt>, environment }` と `ViewFactory::build` は既存契約を維持する。
- 非 `UIElement` ホスト（`TrayIcon`）向けに `ViewFactory::build_for_any_owner(&self, owner: &Weak<dyn Any>, environment: EnvironmentContext)` を追加し、`owner.upgrade()?` による機械的な生存保証を維持する。宣言的 `popup: view! { .. }` は `context_popup: view! { .. }` と同一の `elwindui-codegen` lowering 経路を使い、`Weak<LexicalOwner>` を直接捕捉する。
- `ContextMenuService::open_custom_popup_for_host` は `open_custom_popup` と同一の `PopupDismissState`（`Building` → `Open` / `Dismissed`）・`PopupDismissAction`・`calculate_popup_placement`・失敗時 `unmount_subtree` 経路を共有する。
- `PopupSurfaceHandle::is_open(&self) -> bool` により、トレイアイコン再クリック時にネイティブ light-dismiss 済みか現在表示中かを正確に判定する。
- `TrayIcon::unmount_override()` と `TrayIcon::hide()` はアクティブなトレイポップアップを閉じる。`TrayIcon::close()` は `unmount_override()` → 生成コンポーネントの unmount → peer の `close()` / `dispose()` の順に実行する。

## 4. Application Retention & Termination

- AppKit / WinUI 3 の双方が `WINDOWS` と並列に `TRAYS: RefCell<Vec<RetainedTrayIcon>>` を管理する（Issue #254 と同一の strong retention + 短借用取り出し後 drop 規則）。
- 自動終了条件は **`WINDOWS.is_empty() && TRAYS.is_empty()`** とする。
  - `TrayIcon` を持たないアプリは従来どおり最後の `Window` クローズで自動終了する。
  - 1 つ以上の保持中 `TrayIcon` がある間は全 `Window` を閉じても常駐を継続する。
- `elwindui::application::exit()` は保持中の全 `TrayIcon`（および `Window`）をクローズ・破棄してからネイティブイベントループを終了し、ゴーストアイコン残存を防ぐ。
- `elwindui::application::set_activation_policy(ActivationPolicy)` / `activation_policy()` は `elwindui-core` が定義するプラットフォーム中立 enum `ActivationPolicy::{Regular, Accessory}` を受け取り、AppKit では `NSApplication::setActivationPolicy`（`Regular` / `Accessory`）へ反映して macOS Dock 表示を制御し、WinUI 3 では論理値を保持する（Windows では通常ウィンドウ 0 個＋`IsShownInSwitchers = false` ポップアップで既にタスクバー非表示となる）。

## 5. Backend Realization

### AppKit (`crates/elwindui-backend-appkit`)

- `NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength)` を `show()` 時に生成し、`hide()` / `close()` / `dispose()` で `removeStatusItem:` により確実に除去する。
- ボタンは `LeftMouseDown | RightMouseDown` でアクションを受け取り、トレイ用 `InnerPopupSurface` のローカル監視からステータスアイテム自身の `windowNumber` を除外することで、ポップアップ表示中のトレイアイコン再クリックが「light-dismiss → 即再オープン」せず確実にトグルクローズされるようにする。
- `IconSource::System` は SF Symbol `NSImage`（`setTemplate(true)`）を、`IconSource::Image` は既存の `resolve_cgimage` / `rasterize_vector_image_to_cgimage` を 18×18pt の `NSImage` に変換して再利用する。
- Native メニューは `statusItem.popUpStatusItemMenu:` を都度呼び出し（`setMenu:` の常時固定を行わないことで Core の左/右クリック振り分けを維持）、Popup / Custom メニューは既存の ownerless `NSPanel` ベース `InnerPopupSurface` を利用する。

### WinUI 3 (`crates/elwindui-backend-winui3`)

- UI スレッド上にメッセージ受信用隠し HWND を生成し、`Shell_NotifyIconW`（`NIM_ADD` / `NIM_MODIFY` / `NIM_DELETE` / `NOTIFYICON_VERSION_4`）でトレイアイコンを管理する。`RegisterWindowMessageW("TaskbarCreated")` を監視し、Explorer 再起動時に可視トレイアイコンを再登録する。
- `IconSource` は既存 Win2D パイプライン（`IconSource::System` は Core の `system_icon_vector` 経由）で DPI 対応サイズ（`SM_CXSMICON`/`SM_CYSMICON`）の RGBA8 へラスタライズし、`CreateIconIndirect` で `HICON` を生成する（差し替え・破棄時に `DestroyIcon`）。
- アンカー矩形は `Shell_NotifyIconGetRect`（失敗時は `GetCursorPos` フォールバック）から Core Screen Logical 座標へ変換し、`DisplayArea::GetFromPoint` で作業領域を取得する。
- Native メニューは可視 XAML ウィンドウ 0 個でも動作するよう Win32 `CreatePopupMenu` + `TrackPopupMenuEx` で `Menu` の項目（テキスト・有効状態・`on_select`）を構築・実行する。
- `popup` / `Custom` メニュー用の `PopupHost`（`inner/tray_popup.rs`）は、親 `Window` の `XamlRoot` に依存しない枠なし独立 WinUI `Window`（`AppWindow` の `OverlappedPresenter` でタイトルバー/枠なし・`IsShownInSwitchers = false`・`IsAlwaysOnTop = true`）上に `TreeHost` を載せ、`SizeChanged` 再配置・Escape / `Activated(Deactivated)` による light-dismiss・トレイ矩形内クリック時のトグル再オープン抑止・`begin_close` 1 回 `unmount_subtree` 契約を守る。

### GTK4 (`crates/elwindui-backend-gtk4`)

- 現状スタブバックエンドのため `NativePeerFactory::create_tray_icon` は既定の unsupported panic を維持し、`application::exit()` のみスタブを提供する。
