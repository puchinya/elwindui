# Context MenuとPopupSurfaceの構造

規範仕様: [`../../specs/ui_spec.md`](../../specs/ui_spec.md)

## 1. 概要

ElwindUI のコンテキストメニューおよびポップアップ基盤は、以下の2つの柱で構成される。

1. **プラットフォーム中立な `ContextRequest` による入力と処理の分離**:
   物理的なマウスボタン（右クリック）や特定のキーバインド（Shift+F10, Menuキー, Ctrl+Click等）を Core の発火条件として直接持たず、Backend による入力変換を経て platform-neutral な `ContextRequest` として `ContextMenuService` に集約する。
2. **Window 境界を越える汎用 `PopupSurface` 基盤**:
   メイン Window の client 領域に制約される `InWindowOverlay` とは異なり、OS の独立サーフェス（AppKit: borderless `NSPanel`/`NSWindow`, WinUI 3: `Popup` / secondary window）を利用して Window 外や `NativeControl` の前面に UIElement ツリーを表示・対話可能にする。

---

## 2. 階層と責務の分離

```text
[OS / Toolkit Input Layer]
(macOS: secondary click, Ctrl+Click, NSView menuForEvent)
(Windows: secondary click, ContextRequested, Shift+F10, Menu key, UIA)
(GTK4: toolkit-defined context action)
        │
        ▼ (Backend Input Translation)
[ContextRequest] (Core: platform-neutral UI semantics)
        │
        ▼
[ContextMenuService] (Core: target resolution & nearest ancestor lookup)
        │
   ┌────┴──────────────────────────┐
   ▼                               ▼
[Native Menu Presentation]    [PopupSurface (Custom Render)]
(NSMenu / MenuFlyout)         (Custom Menu Presenter / Custom Context Popup)
                                   │
                                   ▼
                              [PopupHost] (Backend capability trait)
```

### 責務境界

- **Backend (OS Input Translation)**:
  - 各 OS / ツールキットの固有入力を検知し、`ContextRequest` (`source`, `local_position`, `screen_anchor`) を生成して Core に渡す。
  - `local_position`: TreeHost-local 論理座標（`hit_test` によるターゲット要素解決用）。
  - `screen_anchor`: デスクトップ screen 論理座標アンカー（`PopupAnchor::Point` または `PopupAnchor::Rect`、ポップアップ配置計算用）。
  - OS 固有のキー組み合わせ（Windows: Shift+F10/Menuキー, macOS: Ctrl+Click）やマウスボタン割り当て（左右反転設定等）を Backend 内で解釈する。
- **Core (`ContextMenuService` & Target Resolution)**:
  - `ContextRequestSource::Pointer`: 指定された `local_position` に基づき `hit_test` を行いターゲット要素を決定し、`screen_anchor` を配置アンカーとして利用。
  - `ContextRequestSource::Keyboard`: `FocusTracker.focused()` から現在フォーカスを持つ要素を決定し、Backend が算出した `screen_anchor` を配置アンカーとして利用。
  - `ContextRequestSource::Accessibility` / `NativeControl`: 通知されたターゲット要素または owner identity を直接利用し、`screen_anchor` を配置アンカーとして利用。
  - ターゲット要素から `visual_parent` チェーンをルート方向へ探索し、**最も近い祖先（nearest ancestor）** に設定された `context_menu` または `context_popup` を解決する。
  - `screen_anchor` が与えられない場合、ローカル `arranged_offset` を screen 座標と誤認してフォールバックすることは行わず、安全に `None` を返す。
- **Presentation**:
  - `ContextMenuPresentation::Native`: `Menu` / `MenuItem` のセマンティックモデルを Backend のネイティブメニュー（`NSMenu` / `MenuFlyout`）に渡して表示。
  - `ContextMenuPresentation::Custom`: 標準 `Menu` モデルを `ContextMenuPresenter` により通常 UIElement ツリーとして構築し、`PopupSurface` 上で表示。
  - `context_popup`: 任意の UIElement を生成する `ViewFactory`（汎用 deferred View factory 型、`docs/design/runtime/view_factory_design.md`）を、ターゲットの有効な `EnvironmentContext` から `derive()` した popup 専用コンテキストで評価し、`PopupSurface` 上で表示。
  - `MenuItem.icon`(`IconSource`、規範仕様: [UI Specification §9 Menu](../../specs/ui_spec.md)、値型設計: [Icon Source Design](icon_source_design.md)): 同じ `MenuItem.icon` が presentation mode に関わらず表示される。
    - `Native`: `MenuItem.icon` を backend のネイティブ icon slot（`NSMenuItem.image` / `MenuFlyoutItem.Icon`）に渡す。`SystemIcon` は OS/toolkit のネイティブシステムアイコンとして表示する。
    - `Custom`: `ContextMenuPresenter` が構築する行に既存の `elwindui::ui::Image` コントロールを leading icon slot として配置する。`IconSource::Image` はそのまま `Image.source` に設定し、`IconSource::System` は Core 内部の canonical monochrome vector fallback（`system_icon_vector`）を経由して `Image.source` に設定する——backend native icon をこの UIElement ツリーへ注入しない。

---

## 3. Context Requestのデータモデル

```rust
pub enum ContextRequestSource {
    Pointer,
    Keyboard,
    Accessibility,
    Other,
}

pub struct ContextRequest {
    pub source: ContextRequestSource,
    pub local_position: Option<Point>,
    pub screen_anchor: Option<PopupAnchor>,
}
```

### targetと祖先の探索の流れ

```text
ContextRequest arrives
   │
   ├─ Source == Pointer  ──> hit_test(root, local_position) ──> target UIElement (anchor: screen_anchor)
   ├─ Source == Keyboard ──> FocusTracker.focused()         ──> target UIElement (anchor: screen_anchor)
   └─ NativeControl / UIA ──────────────────────────────────> target UIElement
   │
   ▼
Resolve nearest context owner:
       if current has context_menu or context_popup {
           return Some((current, definition));
       }
       current = current.visual_parent();
       if current is None { return None; }
   }
```

---

## 4. PopupSurfaceとhostのcontract

### 座標の層

| レイヤー | 原点 / 単位 | 用途 |
|---|---|---|
| **TreeHost-local Logical DIP** | View / Canvas 左上 (0,0), Y-down | 入力ルーティング、ヒットテスト、レイアウト |
| **Core Screen Logical DIP** | デスクトップ仮想スクリーン空間（Y-down、マルチモニター配置により負の X/Y 座標を取り得る） | ポップアップ配置計算 (`calculate_popup_placement`)、アンカー座標 |
| **OS Physical Pixels** | ディスプレイ物理座標系 | Windows `ContentCoordinateConverter`, `AppWindow.Position`, `DisplayArea.OuterBounds`/`WorkArea` 等のネイティブ境界 |
| **WinUI XAML Local DIP** | XamlRoot / Window Client 左上 (0,0), Y-down | `Popup.HorizontalOffset` / `VerticalOffset` の設定 |
| **AppKit Native Screen** | Primary Screen 左下 (0,0), Y-up | `NSWindow.setFrame`, `NSScreen.frame` のネイティブ境界 |

### InWindowOverlayとPopupSurfaceの比較

| 項目 | InWindowOverlay | PopupSurface |
|---|---|---|
| 描画領域 | メイン Window の client bounds 内のみ | Window 境界を越えてモニター全域に表示可能 |
| Z-order | 同一 RenderTree 内の最前面 | owner Window より前面かつ NativeControl より前面 |
| NativeControl との関係 | NativeControl の下（OS View の背後）に隠れる場合あり | NativeControl の上（前面）に確実に描画 |
| OS プリミティブ | 同一 NSView / XAML Panel 内のレイヤー | 独立した platform window/panel/surface |
| タスクバー表示 | 表示されない | 表示されない（tool/popup window 扱い） |
| Global Topmost | なし | なし（owner Window と Z-order 連動） |

### PopupHostの能力のtrait

```rust
pub enum PopupFocusPolicy {
    None,
    Root,
    FirstFocusable,
}

pub enum PopupDismissPolicy {
    LightDismiss,
    Explicit,
}

pub struct PopupRequest {
    pub content: Rc<dyn UIElementExt>,
    pub position: Point,
    pub size: Size,
    pub anchor: PopupAnchor,
    pub work_area: Rect,
    pub focus_policy: PopupFocusPolicy,
    pub dismiss_policy: PopupDismissPolicy,
    pub backdrop: SurfaceBackdrop,
    pub teardown_scope: Option<PopupTeardownScope>,
}

pub trait PopupHost {
    /// `None` if the backend could not show the popup (e.g. WinUI3 coordinate conversion or
    /// `Popup` construction failure). A backend must never return a handle wrapping a nonexistent
    /// native surface — the caller (`ContextMenuService::open_custom_popup`/`open_custom_menu`)
    /// unmounts `request.content` itself when this is `None`.
    fn show_popup(&self, request: PopupRequest) -> Option<Rc<dyn PopupSurfaceHandle>>;
}

pub trait PopupSurfaceHandle {
    fn close(&self);
    fn is_open(&self) -> bool {
        true
    }
    /// Updates the native backdrop of an already-open popup surface when supported by the backend.
    fn set_backdrop(&self, _backdrop: SurfaceBackdrop) {}
}
```

`anchor` / `work_area`（Issue #157）は、`position` の計算に使った入力を運ぶ。Coreは、native surfaceが存在する前にpopupのcontentを計測する。WinUI 3のnative controlは、popupの内側で `Loaded` になるまで自然サイズを報告しないため、計測した `size` が小さすぎることがある。このため、WinUI 3のpopup hostは、contentのhostが実体化後の自然サイズまで大きくなることを許し、そのサイズが変わるたびに `calculate_popup_placement(anchor, realized_size, work_area, AutoFlip)` を再実行する。これにより、最終的なサイズにも同じ配置規則（反転、作業領域への制限）を適用する。AppKitは、実体化した `NSView` を先に計測するため、これらのフィールドを無視する。

### hostをまたぐ右クリックでの置き換え（WinUI 3、Issue #157）

WinUI nativeのlight dismissは、`Popup` / `MenuFlyout` を閉じる押下を消費する。副ボタンを押した状態で閉じた場合、WinUI 3のhostは、次のdispatcherの番で、cursorの位置にポインタのcontext要求を再配送する。targetは、popupを開いたhostではない。backendは、WindowのXAML rootをhit testし（`VisualTreeHelper::FindElementsInHostCoordinatesPoint`）、最前面でヒットした要素を囲む、最も近い登録済みの `TreeHost` を選ぶ。すべての `TreeHost` は、weakなhandle（canvas、tree、keyboard、活性なpopupのslot、活性flag）をUI threadのregistryに登録する。破棄済み、不活性（選択していないtab）、または空のhostに解決されることはない。XAMLのhit testは、collapsedのcontentとclipされたcontentをすでに除外している。開いたhostのcanvasがなくなったとき、または閉じた後に別のcontext要求が配送されたとき（generationのcounter）は、再配送を捨てる。このため、WinUIが実際に配送したclickを二重に処理することはない。`PopupHost` / `TreeHost` の責務は変わらない。targetのhostは、同じ `dispatch_context_request` の経路で配送し、先に自身の活性なpopupを閉じる。

### 入れ子のcontentの退役（WinUI 3、Issue #157）

`TabView` のtabと `ScrollView` のcontentは、所有者のVisualの子の外にある、入れ子の `TreeHost` の木である。このため、所有者の `unmount_subtree` は届かない。`TreeHost::unmount_hosted_tree` は、公開中の入れ子の木を、次の順序で退役させる。hostの活性なpopupを閉じる → contentを `unmount_subtree` する → logical parentを消す → nativeの子とcompositionを切り離す（`clear_tree`）。所有者のnativeの切り離し（XAMLの `TabViewItem` の削除）は、その後である。

- **TabViewの削除**（`rebuild`、2段階）: 段階1は、取り除かれたすべてのtabのhostを、`TabViewItem` とnativeの子がまだ接続されている間に、コレクションの借用を保持せずに退役させる（利用者の `on_unmount` が再入しうる。そこで行われた削除は次のパスが拾い、再入した `rebuild` は早く戻る）。その後、段階2が、XAMLのtabを取り除き、新しいものを挿入する。
- **削除後の選択**: 残っている選択中のtabは、identityで選択を保つ。取り除かれた選択中のtabは、その添字に来たtab、または新しい最後のtabに置き換わる。nativeの `SelectedIndex`、`selected_index`、活性なhostは、nativeの選択イベントを抑止した状態で、その判断から設定する。変わった添字は、編集の後に、利用者・バインディングのcallbackへ1回報告する。nativeのtabの選択は、`selected_index` のバインディングの有無にかかわらず、`TabView` 自身の内側で、選択されたhostを活性化する。
- **hostするcontentの遷移**（`set_hosted_tree` / `unmount_hosted_tree`、`HostedPhase`）: hostの入れ子のcontentの変更は、すべて、明示的な状態を持つ1つの遷移である。
  - `Idle` → `Transition` は次の段階からなる。
    - (1) *退役*: 公開中の木を退役させる（popupを閉じる → `unmount_subtree` → 親を消す → `clear_tree`。このため、nativeの切り離しは最後のhookの後になる）。
    - (2) *置き換えられたものの後始末*: 待ち行列が空になり、保留中の要求がなくなるまで、contentを1つずつ処理する。個々のunmountの前に、最新の要求を候補として取り込み直し（以前の候補は、同じ `Rc` でない限り待ち行列に入れる）、次のcontentを選び直す。現在の候補、すでに破棄したcontent、別の所有者が引き取ったcontentは、待ち行列から外す。このため、待っている間に最新の要求になったcontentは、生かしたままにし、破棄しない。
    - (3) *最新のものの確定* → `Idle`: すべての破棄の後にだけ候補を接続する。または*終端の閉鎖* → `Closed`。
  - `Transition` の間、再入した `set_hosted_tree` は保留中の要求になるだけであり、再入した `unmount_hosted_tree` は遷移を終端にする。このため、hookが遷移の途中で木を公開することはない。
  - `unmount_hosted_tree`（所有者のunmount、取り除かれたtab）は終端である。候補を捨ててunmountし、hostは空で終わる。`Closed` では、以降のすべての要求を拒否する（接続せず、1回unmountする）。unmountは、所有するcontrolにとっても終端である。
  - 不変条件は、contentごとに最大1回のunmount、contentより先にpopup、公開中のcontentは生存しリンクされている、最新の要求が優先、閉じたhostは空、関係したすべてのcontentをちょうど1回だけ破棄、である。hostされたテストが、外側の要求・閉鎖と、contentごとに最大2つの `on_unmount` hookの操作（何もしない・任意のcontentを要求・閉鎖）の、すべての組み合わせについて網羅的に確認する。
  - hostは、unmountしたすべてのcontent（退役した公開中の木、置き換えられた要求、拒否した要求）を、そのunmountが始まる前に（weakに）記録する。そのcontentを再び接続することはない。それを名指しする最新の要求は、確定時に拒否され、hostは空のままになる。それを名指しする `Idle` での要求は無視する。UIElementに汎用のlifecycleのflagはないため、別の所有者がunmountしたcontentをここで検出することはできない。その所有者が、それを渡してはならない。
  - hostをまたぐ所有: 要求されたcontentのlogical parentが、要求したcontrol以外の生存中の所有者である場合、それは別の場所で引き取られている。引き継ぐことはない。`Idle` の要求としては拒否し（現在のcontentが残る）、確定時にも拒否し（hostは空のまま）、このhostがunmountすることもない（置き換えられたものの後始末は、すでにそれを飛ばす）。要求したcontrolと等しい親、または破棄済みの親は、引き取りではない。
  - 複数のhostが1つの所有者を共有しうるため（`TabView` のすべてのtabのhostはTabViewが所有する）、所有はhostごとにも判断する。別の生存中の登録済みhostが現在公開しているcontentは、別の場所で所有されており（`published_by_other_host`、context hostのregistryを通じて）、同じように拒否する。1つの `UIElement` rootを公開するhostは、最大1つである。
- 所有者・Windowを閉じるときは、まだ存在するhostだけをたどり、componentのunmount開始のguardが、すべての経路をちょうど1回に保つ。

`PopupHost::show_popup` は、Issue #161で、失敗しうるものになった（以前は、無条件に `-> Rc<dyn PopupSurfaceHandle>` だった）。それより前から、WinUI3の `InnerPopupSurface::show` は失敗することがあったが、`WinUI3PopupHost::show_popup` は、`surface: Option<Rc<InnerPopupSurface>>` を包むhandleでそれを隠していた。このため、native surfaceが存在しない場合でも、Coreにはpopupが正常に開いたように見えた。`WinUI3PopupHandle` に、もうその `Option` の層はない。常に生存中の `Rc<InnerPopupSurface>` を包み、`WinUI3PopupHost::show_popup` は、失敗時に直接 `None` を返す。

---

## 5. 配置と座標の計算

Placement 計算は Core 内の純粋関数（Pure logic）として実装され、Backend ごとに実装を複製しない。

### 純粋な配置ロジック

Core 座標系は **Top-Left (0, 0), +x: right, +y: down** に統一される。

```text
1. target anchor (Point or Rect in Core top-left screen coordinates)
2. desired popup content size (from measure pass)
3. monitor work area bounds (Rect in Core top-left, excluding dock/menubar/taskbar)
4. calculate ideal placement (Below / AutoFlip / Above / Right / Left)
5. test bounds against monitor work area:
   - if bottom overflows monitor work area -> flip upward (y = anchor.y - popup.height)
   - if right overflows monitor work area -> flip leftward (x = anchor.x - popup.width)
6. clamp within monitor work area bounds
```

### 座標変換の境界

- **Core Screen Coordinates**: プライマリモニター左上 (0, 0) を基準とした論理ピクセル座標（Top-Left, Y-down）。
- **AppKit Backend**: Core の Top-Left 座標系と AppKit の Bottom-Left (Y-up) 座標系との変換を Backend 境界で行う（`appkit_y = primary_screen_height - (core_y + height)`）。
- **WinUI 3 Backend**: Top-Left / Y-down セマンティクスをそのまま利用し、XamlRoot / Canvas 経由で配置。

---

## 6. lifecycleとEnvironmentの継承

`context_popup` の内容は、ターゲット要素の mount 時点ではなく、**表示要求（open）が発生した時点**で構築される。`ViewFactory::build`（`docs/design/runtime/view_factory_design.md`）は owner を `Weak` としてのみ捕捉し、owner が既に解放されていれば（factory クロージャを一切呼ばずに）`None` を返す — その場合 popup は表示されない（`ContextMenuService::open_custom_popup` も `Option<Rc<dyn PopupSurfaceHandle>>` を返す）。

`ContextMenuService::open_custom_popup` は、owner の有効な `EnvironmentContext` から `derive()` した popup 専用の `EnvironmentContext` を作る。この派生コンテキストに `PopupDismissAction`（`crate::ui::popup::PopupDismissActionKey`）を設定してから `ViewFactory::build` に渡す。owner 自身の Environment は変更しない。`PopupDismissActionKey` は `open_custom_popup` のみが設定するフレームワーク管理値であり、DSL 側（`EnvironmentScope`/`#[elwindui::theme]`）からは書き込めない——`#[environment(popup_dismiss)]` による読み取りのみが可能（`component_frontend::lookup_environment_key` は読み取り専用の resolver、`lookup_writable_environment_key` は `popup_dismiss` を含まない、`docs/specs/dsl_spec.md` §4/§13 参照）。ただの「上書き可能な通常の Environment 値」ではない点に注意。

`PopupDismissAction` は内部で `PopupDismissState`（`Building` → `Open(Weak<PopupSurfaceHandle>)` / `Dismissed`、`open_custom_popup` に private）という状態を持つ。これは build/mount 中（ネイティブサーフェスがまだ存在しない段階、将来 #162 の生成 Component root の `on_mount` を含む）に dismiss が呼ばれるケースを正しく扱うために必要——単純な weak-handle-slot だけでは、`show_popup` が返る前に dismiss された場合、そのリクエストが握りつぶされてしまう。

`Building` から `Open` への遷移は `host.show_popup` が返った**後**、一度の可変借用の下でアトミックに行う——`show_popup` 自体の中(バックエンドのネイティブ「表示」呼び出しが同期的に再入するケース)で dismiss が呼ばれた場合、状態は `show_popup` が返る前に `Building` → `Dismissed` へ遷移している。この遷移後の状態を確認せずに無条件で `Open` を代入すると、`Dismissed` が `Open` で上書きされ、dismiss 要求が失われる。正しい遷移は: 直前の状態が `Building` なら `Open(Weak(handle))` へ、`Dismissed` なら `Dismissed` のまま据え置いた上でこの `handle` 自体を即座に `close()` して `None` を返す（`Open` は決して経由しない）。

### Build / Mount / Unmountの順序

```text
Context Request
   │
   ▼
Resolve owner (nearest-ancestor context_popup/context_menu target)
   │
   ▼
Capture effective EnvironmentContext from owner, then derive() a popup-scoped EnvironmentContext
   │
   ▼
Install PopupDismissAction into the popup-scoped EnvironmentContext (PopupDismissState::Building)
   │
   ▼
ViewFactory::build(ViewBuildContext { owner: Weak<owner>, environment: popup-scoped })
   │  -> None if owner already dropped (enforced by ViewFactory::build itself, factory never runs):
   │     abort, nothing shown, nothing to unmount
   ▼
[content built; PopupDismissAction may already have been called during this step]
   │
   ├─ dismissed during build (PopupDismissState::Dismissed) ──> unmount_subtree(content) ──> abort,
   │                                                              return None, popup never shown
   ▼ (still Building)
Measure content, compute placement
   │
   ▼
PopupHost::show_popup(request) -> Option<Rc<dyn PopupSurfaceHandle>>
   │  (dismiss() may fire from *inside* this call — a backend's native "show" can reenter
   │   synchronously; state moves Building -> Dismissed here if so, still before any handle exists)
   │
   ├─ None (backend show failed, e.g. WinUI3 coordinate conversion) ──> PopupDismissState::Dismissed
   │                                                                     ──> unmount_subtree(content)
   │                                                                     ──> return None
   ▼ Some(handle)
Atomic check-and-transition on PopupDismissState (single mutable borrow):
   ├─ was Building  ──> PopupDismissState::Open(Weak::downgrade(handle)) ──> return Some(handle)
   │                     (dismiss() past this point upgrades and calls handle.close())
   └─ was Dismissed ──> stays Dismissed (never Open) ──> handle.close() ──> return None
      (dismiss() fired during show_popup itself, above; the handle it raced against is still
      closed here rather than left open or silently dropped)
   │
   ▼ Dismissal
   │
   ├─ ElwindUI-controlled close (PopupDismissAction, item selection, popup replacement, explicit
   │  PopupSurfaceHandle::close(), Drop, AppKit light-dismiss [own NSEvent monitors, ElwindUI-driven])
   │      │
   │      ▼
   │  internal close guard (idempotent, exactly-once — `begin_close`/`is_open`)
   │      │
   │      ▼
   │  unmount_subtree(content root) — child-first: on_unmount hooks, subscription cancellation
   │      │
   │      ▼
   │  native close/visibility detach (AppKit: removeChildWindow/orderOut; WinUI3: SetIsOpen(false))
   │      │
   │      ▼
   │  ElwindUI host clear/detach (TreeHost::clear_tree() — native resource release only)
   │
   └─ backend-native post-dismiss notification (WinUI3 Popup.Closed only — toolkit already changed
      visibility/IsOpen before ElwindUI is ever notified; see §7's WinUI3 subsection)
          │
          ▼
      internal close guard (same exactly-once guard as the ElwindUI-controlled path)
          │
          ▼
      unmount_subtree(content root) — child-first: on_unmount hooks, subscription cancellation
          │
          ▼
      ElwindUI host clear/detach (TreeHost::clear_tree()) — no further native visibility call here;
          the toolkit already performed its own close
   │
   ▼ (either branch)
Backend host releases its own strong reference to the content root (`InnerPopupSurface::content:
   RefCell<Option<Rc<..>>>`, taken during the close guard above) — a closed PopupSurfaceHandle must
   not keep the already-unmounted content subtree alive just because the handle itself is still
   reachable (e.g. via a host's active_popup field until replaced/dropped)
   │
   ▼
Restore focus to original target if necessary
```

**移植可能な不変条件の正確な内容**: `unmount_subtree` は、*すべての*backendの*すべての*閉じる経路で、ちょうど1回実行する。時点は、ElwindUIのpopup hostがcontentの木を切り離す・消す前であり、surfaceが自身のcontentの所有を解放する前である。より*強い*主張、つまりnativeの表示の変更・切り離しの操作より前にunmountすることは、ElwindUIが制御するすべての閉じる操作で成り立つ。ただし、toolkitが、自身で表示を変えた*後に*だけ閉じたことを報告する、backend nativeの事後通知では成り立たない（現在はWinUI3の `Popup.Closed` だけ。§7を参照）。`on_unmount` の実行中にnative popupがまだ見えている・開いていることを要求すると、文書に書いたり、仮定したりしてはならない。

**宣言的な `context_popup: view! { .. }` DSL（Declarative `context_popup: view! { .. }` DSL）**（Issue [#162](https://github.com/puchinya/elwindui/issues/162)。[#161](https://github.com/puchinya/elwindui/issues/161) から分割した。#161は、この設計が説明する `ViewFactory` のruntime・backendの基盤を所有する）は実装済みである。`context_popup` 属性には、通常の `ViewFactory` 型の式の代わりに、修飾なしの `view! { .. }` のblockを代入できる。通常のComponentの本体が使うのと同じ文法、AST、codegenのパイプラインである。完全にmacro展開時に脱糖するため、新しい*実行時の*バインディングの仕組みは導入しない。ただし、脱糖自体は、パイプラインの前ではなく途中で行う。最初に `validate::validate` が、loweringしていない*元の* `ViewExpr::DeferredView` のノードに対して実行される（このため、修飾なしの名前を、外側のlexical Component自身のscopeに照らして検証できる。`check_deferred_view_assignment`）。その*後で*、`lower_deferred_views_in_module` が、それを後述の隠しComponent・Viewの組へ抽出する。これは、`codegen::build_symbol_table` とコードの出力より前である。順序については手順1の説明も参照。

1. **lowering**（`elwindui-codegen::lower_deferred_views_in_module`。外側のmoduleごとに1回、`validate::validate` の後、`codegen::build_symbol_table` の前に実行する）: `context_popup` の位置にあるすべての `view! { .. }` のblockを、frameworkが合成する、独立した隠しの `ComponentDef`/`ViewDef` の組へ抽出する。`ContentControl` に基づき、名前は `__ElwinduiViewFactoryInstanceFor<Owner>_<ordinal>` である。合成フィールドを、ちょうど1つ、`#[param] __view_owner: Weak<Owner>` だけ持つ（`ViewDef::implicit_owner = Some(ImplicitOwnerDef { field_name: "__view_owner", readable_fields, writable_fields, reactive_fields, bindable_fields })`。PR #165、A2/A8/A9: 単なる所有者フィールド名の文字列ではなく、`Owner` 自身の有効なフィールドから1回計算する、明示的なschemaである。正確な導出規則は `docs/design/tools/codegen_design.md` §3.35を参照）。元の `context_popup` 属性の値は、隠しcomponentを名前で参照する `ViewExpr::DeferredView` のmarkerに置き換える。
2. **弱い所有者のcodegen**（templateの親の、宣言した別名による弱い所有者の仕組みを、複製せずに再利用する。`docs/design/runtime/view_factory_design.md` §3の、`Rc` ではなく必ず `Weak` を使う理由と、`is_template_or_deferred_scope` を参照）: 隠しcomponentの生成コードは、bindableの所有者とEnvironmentの伝播について、`__view_owner` をtemplateの親とまったく同じように扱う（`docs/agents/class-model.md` の「2つ目のバインディングの仕組みを作らない」原則。`synthesize_external_base_fields` の、明示的な `implicit_owner.is_some()` の除外も参照。これは、*外側の*Component自身のscopeに照らして解決した修飾なしの名前が、合成の必要な、未解決の外部の組み込み基底のフィールドと誤認されることを防ぐ）。
3. **factoryの出力**: `context_popup` の箇所は `ViewFactory::new(move |ctx| { .. })` を出力する（`docs/design/runtime/view_factory_design.md` §2。遅延view型の他のすべてのフィールドがすでに使うのと同じ `ViewFactory` である）。closureは、*lexicalな所有者*（`DeferredViewExpr::lexical_owner`。入れ子の深さにかかわらず、常に元のソースのComponentである。PR #165、A3）への弱い参照を、2つの方法のどちらかで取り戻す。どちらを使うかは、隠しcomponent自身の形ではなく、このfactoryの式を出力する時点で選ぶ。
   - **最上位**（`ctx.implicit_owner.is_none()`。このfactoryを、本物のlexicalな所有者自身の生成コードの内側に出力している）: `self.__self_weak.borrow().upgrade().and_then(|rc| rc.downcast::<Self>().ok()).map(|rc| Rc::downgrade(&rc))`（`__build_view` 自身のローカル変数 `__most_derived` がすでに使うのと同じ書き方である。すべての生成componentが持つとは限らない所有の形を仮定する `Rc::downgrade(self)` では*ない*）。
   - **入れ子**（`ctx.implicit_owner.is_some()`。*別の* `context_popup: view! { .. }` 自身の本体の内側に書いた `context_popup: view! { .. }` であり、このfactoryの式を、*外側の*隠しComponent自身のコードを生成する間に出力している）: 直接 `self.__view_owner.clone()`。外側の隠しComponent自身の `__view_owner` のフィールドは、すでに、ちょうど正しい `Weak<lexical_owner>` の値を保持している（入れ子のどの段階の `lexical_owner` も、同じ元のソースのComponentに等しく保つ、同じA3の保証による）。このため、導出し直さずに再利用する。前述の `__self_weak` のdowncastの方式は、ここでは機能しない。この出力の時点での `self` は、実際に外側の隠しComponent自身の型のインスタンスで*あり*、lexicalな所有者の型ではないため、`downcast::<lexical_owner>()` が成功することはない。

   どちらの場合も、取り戻した弱い参照は、その所有者がすでに破棄されていれば、直ちに `None` を返す。そうでなければ、**popupを開くたびに新しい隠しcomponentのインスタンス**を構築する（`__ElwinduiViewFactoryInstanceFor<Owner>_<ordinal>::__new_unmounted(owner_weak)`、次に `mount(ctx.environment)`）。
   - `view! { .. }` のblockの内側の修飾なしの名前は、外側のComponent自身の、schemaに載ったfield・state・param・computed・environmentの値と、`#[bindable]` の所有者で修飾したpathへ、直接解決される（`ImplicitOwnerDef` の `readable_fields`/`bindable_fields`）。任意のmethodでは*なく*、scopeにあるすべての名前でも*ない*。そのschemaの外の修飾なしの名前は、通常のRustのまま残す。blockの内側の明示的な `self` は、引き続き隠しComponent自身を指し、外側のComponentを指すことはない。
   - 値は、（外側のComponent自身のmount時ではなく）popupを実際に開いた時点で読む。
   - blockの内側で代入する、書き込み可能なschemaのフィールド（`writable_fields`、`Prop`/`State` だけ）は、外側のComponent自身の生成したsetterを経由する。
   - blockの内側のreactiveなバインディングは、通常の入れ子の `view!` の領域とまったく同じように、popupのインスタンスがmountされている間、更新され続ける。schemaのフィールドの直接の修飾なしの参照も、`#[bindable]` の所有者自身の修飾付きのpathも含む（PR #165、A9: 直接の修飾なしの参照と、`vm.field` で修飾した参照に一様に適用し、それぞれが、自身の本物の `ObservableExt` の購読に支えられる。`codegen::implicit_bind_owners`）。

Environmentは、隠しcomponentから*自身の*入れ子の子へ、`ControlTemplate` の置き換えた本体がすでに行うのと同じように伝播する（`node.environment_scope`、`implicit_owner.is_some()` を契機とする `is_template_or_deferred_scope`）。これがなければ、宣言的なpopupの内側の入れ子のComponentは、popupの実際のmount時のEnvironment（`#[environment(popup_dismiss)]` を含む）を継承せず、黙って `application_environment()` を使うことになる。この問題は、`context_popup` 固有の特別扱いではなく、同じ汎用の仕組みの中で解決している。

完全に手動で制御したい場合は、現在も、低レベルの `ViewFactory::new(|ctx| ...)` APIで、popupのcontentを直接書ける。その低レベルAPIが正確に何を保証し、何を保証しないかは、`docs/design/runtime/view_factory_design.md` §4を参照。どちらの形式も、同じ `ViewFactory` のruntimeの基本要素を共有するが、同等ではない。低レベルAPIは、作者が手で書く生のclosureにすぎず、外側の所有者を正しく解決・captureするための助けはない（古い値や、意図しない強い `Rc` をcaptureするものも書けてしまう）。宣言的な `context_popup: view! { .. }` の構文は、加えて、コンパイル時に次を提供する。外側のComponent自身のschemaに照らしたlexicalな所有者の解決、規律のある弱い所有者のcapture（意図しない強参照にはならない）、通常の `view!` の本体が得るのと同じ、バインディングと依存追跡のcodegen（更新の追従と購読の後始末を含む）。これらは、生のclosureのAPIだけでは強制できない保証である。

**所有する `Window` を閉じるときの関係**: 宣言的な（または手書きの `ViewFactory` の）popupがまだ開いている間に、その所有する `Window` を閉じると、Window自身のcontentをunmountする*前に*、そのpopupを閉じ、その `unmount_subtree` の破棄を実行しなければならない。native surfaceが消えて、popupが取り残されることがあってはならない。`Window::unmount_override`（`docs/design/runtime/component_lifecycle_design.md` の、Windowのmount_override/unmount_overrideのhook）は、ちょうどこの時点で、所有者自身のcontentの破棄に先立って、backend自身の `close_active_popup` を呼ぶ（`TreeHost`。§6の「Build / Mount / Unmountの順序」がすでに追跡する、同じ `active_popup` のslotに対する、薄い `take()` 後の `close()`）。この節が、単独のpopupを閉じる場合についてすでに確立したのと同じ移植可能な不変条件が、所有するWindowを閉じる場合にも成り立つ。

---

## 7. backendの実装方針

### AppKit backend
- **Native Context Menu**: `NSMenu` を `NSMenu::popUpContextMenu:withEvent:forView:` または `popUpMenuPositioningItem:atLocation:inView:` でポップアップ表示。
- **PopupSurface**: `NSPanel`（`NSWindowStyleMaskBorderless`, `NSFloatingWindowLevel`, `isFloatingPanel = true`, `hasShadow = true`）。
  - ContentView として `TreeHost` を配置し、メイン Window と全く同じ layout / render / input / focus パイプラインを再利用。
  - `NSEvent::addLocalMonitorForEventsMatchingMask:` または `makeFirstResponder` を用いて Outside Click を検出し、自動 dismiss。

### WinUI 3 backend
- **Native Context Menu**: `MenuFlyout` の `ShowAt(target_element, point)` を使用。
- **PopupSurface**: `Microsoft.UI.Xaml.Controls.Primitives.Popup` を使用して `TreeHost` をホスト。
- **Coordinate Conversion**:
  - `canvas_to_screen_point`: Canvas ローカル DIP -> `TransformToVisual(XamlRoot.Content)` による Window Client Local DIP -> `ContentCoordinateConverter::ConvertLocalToScreen` (または `+ (AppWindow.Position / scale)` fallback) による Desktop Screen Logical DIP。
  - `screen_logical_to_xaml_local`: Desktop Screen Logical DIP -> Screen Physical Px -> `ContentCoordinateConverter::ConvertScreenToLocal` (または `- (AppWindow.Position / scale)` fallback) による XamlRoot / Window Client Local DIP -> `Popup.SetHorizontalOffset` / `SetVerticalOffset`。
  - 変換失敗時に screen 座標を XAML ローカルオフセットとして誤認・再利用することは禁止し、安全にポップアップ表示を中断（`Option::None`）する。
- **Work Area**: `DisplayArea::GetFromPoint` -> `DisplayArea::GetFromWindowId` -> 明示的 screen 変換済み XamlRoot bounds の優先順で取得し、`display_area_to_core_work_area` (`outer_x + work_x`, `outer_y + work_y`) により必ずグローバル Screen Logical Rect (`Option<Rect>`) として返す。未変換のローカル Rect をスクリーン Rect として偽装返却することは禁止。
- **Focus & Lifetime**: `PopupFocusPolicy::Root` にて開いた popup の root UIElement にフォーカスを設定。`TreeHost` / `InnerPopupSurface` が `active_popup` として handle を保持し、新規 popup open 時に既存 popup を安全にクローズ。
- **Menu Realization Ownership**: `Menu` / `MenuItem` は論理セマンティックモデルであり、Context Menu 表示時は `InnerMenu::create_flyout` により専用の `MenuFlyoutItem` インスタンスを生成することで `MenuBarItem` とのネイティブインスタンス競合を回避。
- Outside pointer press および `ProcessKeyboardAccelerators` (Escape) で dismiss。
- **Native light-dismiss の close 経路**: `Popup.IsLightDismissEnabled = true` の場合、outside pointer press や Escape での dismiss は WinUI 自身が検出して自動的に `Popup.IsOpen` を `false` にする——ElwindUI はこの遷移を制御も事前通知も受けない。`Popup.Closed` イベントは `IsOpen` が `false` になった**後**にのみ発火する（[`Popup`](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.controls.primitives.popup)・[`Popup.Closed`](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.controls.primitives.popup.closed) 参照）。したがって `InnerPopupSurface` は native-originated close 用に専用の内部ハンドラ（`on_native_closed`、`crates/elwindui-backend-winui3/src/inner/popup.rs`）を持つ: `Popup.Closed` はこのハンドラへルーティングされ、`unmount_subtree` と `TreeHost::clear_tree()` のみを実行し、`SetIsOpen(false)` は呼ばない（WinUI が既に行っているため）。ElwindUI 主導の close（`PopupDismissAction` 等）が使う `close()` はこれとは別に、`unmount_subtree` を native visibility 変更（`SetIsOpen(false)`）より前に実行する、より強い順序を維持する。両者は同一の exactly-once guard（`begin_close`）を共有し、どちらの経路からも teardown は1回だけ実行される。**`Popup.Closed` を「close 前」に発火するイベントとして扱ってはならない** — 常に事後通知である。

### GTK4 backend
- 固有の設計はない。`PopupHost` と context menu は他の backend と同じ公開 API contract に従う。実装状況は [`docs/status/backend_status.md`](../../status/backend_status.md) を参照する。
