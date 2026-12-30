# Design index

`docs/design` は、規範仕様（WHAT）を実現するための永続的な内部architecture（HOW）を扱う。specとの分担の判定基準は [`../specs/README.md`](../specs/README.md) に定める。

designには、現在の方式、その不変条件、採用理由と採用しなかった案を書く。公開contractはspecへ、検証記録とIssueの経過はstatusとIssueへ置く。

| Area | Design |
|---|---|
| UI tree、ownership、lifecycle | [`runtime/ui_tree_design.md`](runtime/ui_tree_design.md) |
| Measure、Arrange、invalidation、scroll constraint | [`runtime/layout_design.md`](runtime/layout_design.md) |
| RenderTree、reconcile、backend replay、cache | [`runtime/rendering_design.md`](runtime/rendering_design.md) |
| Pointer、routed event、keyboard、focus | [`runtime/input_focus_design.md`](runtime/input_focus_design.md) |
| Core accessibility runtime、semantic snapshots、AX/UIA projection | [`runtime/accessibility_design.md`](runtime/accessibility_design.md) |
| Native widget host、owner mapping、reconciliation | [`runtime/native_control_design.md`](runtime/native_control_design.md) |
| Core所有native Component、backend Peer / factory（#313） | [`runtime/native_peer_design.md`](runtime/native_peer_design.md) |
| Text cascade、measurement seam | [`runtime/text_design.md`](runtime/text_design.md) |
| IconSource value、IconElement realization、native/custom icon paths | [`runtime/icon_source_design.md`](runtime/icon_source_design.md) |
| Theme / Environment runtime | [`runtime/theme_environment_design.md`](runtime/theme_environment_design.md) |
| ControlTemplate selection、ownership、ContentPresenter | [`runtime/control_template_design.md`](runtime/control_template_design.md) |
| CustomTabView / CustomGridSplitter runtime | [`runtime/custom_controls_design.md`](runtime/custom_controls_design.md) |
| Docking realization, ownership, and transactions | [`runtime/docking_design.md`](runtime/docking_design.md) |
| Context Menu、PopupSurface、ContextRequest | [`runtime/popup_context_menu_design.md`](runtime/popup_context_menu_design.md) |
| TrayIcon、トレイメニュー・ポップアップ、アプリ終了ライフサイクル（#401） | [`runtime/tray_icon_design.md`](runtime/tray_icon_design.md) |
| ViewFactory（汎用 deferred View factory） | [`runtime/view_factory_design.md`](runtime/view_factory_design.md) |
| Component state、ViewModel、async | [`runtime/state_management_design.md`](runtime/state_management_design.md) |
| AppKit backend | [`backends/appkit_backend_design.md`](backends/appkit_backend_design.md) |
| WinUI 3 backend | [`backends/winui3_backend_design.md`](backends/winui3_backend_design.md) |
| DSL parser / codegen | [`tools/codegen_design.md`](tools/codegen_design.md) |
| `#[class]` macro internals | [`tools/class_macro_design.md`](tools/class_macro_design.md) |
| Observable owner paths（store / environment / nested / bindings） | [`tools/observable_reference_design.md`](tools/observable_reference_design.md) |
| Environment Key cross-crate macro | [`tools/environment_key_macro_design.md`](tools/environment_key_macro_design.md) |
| Language server | [`tools/languageserver_design.md`](tools/languageserver_design.md) |
| Animation runtime, transition ownership, and frame capabilities | [`runtime/animation_design.md`](runtime/animation_design.md) |
| Native E2E orchestration, plans, evidence, and tester policy | [`tools/native_e2e_orchestration_design.md`](tools/native_e2e_orchestration_design.md) |
| Windows UI driver（Windows native E2E adapter） | [`tools/windows_ui_driver_design.md`](tools/windows_ui_driver_design.md) |
| Preview | [`tools/preview_design.md`](tools/preview_design.md) |
| Hot reload | [`tools/hotreload_design.md`](tools/hotreload_design.md) |

各designは関連specへリンクし、公開contractを再定義しない。実装状態は [`../status/README.md`](../status/README.md) に置く。
