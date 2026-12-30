# 設計書の一覧

`docs/design` は、規範仕様（WHAT）を実現するための永続的な内部architecture（HOW）を扱う。specとの分担の判定基準は [`../specs/README.md`](../specs/README.md) に定める。

designには、現在の方式、その不変条件、採用理由と採用しなかった案を書く。公開contractはspecへ、検証記録とIssueの経過はstatusとIssueへ置く。

文書は日本語で書く。見出しを変えるときの扱いを含む言語の規則は [`../specs/README.md`](../specs/README.md) の「言語」に従う。

| 領域 | 設計書 |
|---|---|
| UI tree、所有、lifecycle | [`runtime/ui_tree_design.md`](runtime/ui_tree_design.md) |
| Measure、Arrange、invalidation、scrollの制約 | [`runtime/layout_design.md`](runtime/layout_design.md) |
| RenderTree、reconcile、backendでのreplay、cache | [`runtime/rendering_design.md`](runtime/rendering_design.md) |
| ポインタ、routed event、キーボード、focus | [`runtime/input_focus_design.md`](runtime/input_focus_design.md) |
| Coreのaccessibility runtime、意味snapshot、AX/UIAへの投影 | [`runtime/accessibility_design.md`](runtime/accessibility_design.md) |
| native widgetのhost、ownerとの対応、差分反映 | [`runtime/native_control_design.md`](runtime/native_control_design.md) |
| Core所有native Component、backend Peer / factory（#313） | [`runtime/native_peer_design.md`](runtime/native_peer_design.md) |
| textの継承、計測の境界 | [`runtime/text_design.md`](runtime/text_design.md) |
| IconSourceの値、IconElementの実体化、native・customのアイコン経路 | [`runtime/icon_source_design.md`](runtime/icon_source_design.md) |
| Theme・Environmentのruntime | [`runtime/theme_environment_design.md`](runtime/theme_environment_design.md) |
| ControlTemplateの選択と所有、ContentPresenter | [`runtime/control_template_design.md`](runtime/control_template_design.md) |
| CustomTabView・CustomGridSplitter・CustomListViewのruntime | [`runtime/custom_controls_design.md`](runtime/custom_controls_design.md) |
| Dockingの実体化、所有、transaction | [`runtime/docking_design.md`](runtime/docking_design.md) |
| Context Menu、PopupSurface、ContextRequest | [`runtime/popup_context_menu_design.md`](runtime/popup_context_menu_design.md) |
| TrayIcon、トレイメニュー・ポップアップ、アプリ終了ライフサイクル（#401） | [`runtime/tray_icon_design.md`](runtime/tray_icon_design.md) |
| ViewFactory（汎用 deferred View factory） | [`runtime/view_factory_design.md`](runtime/view_factory_design.md) |
| componentの状態、ViewModel、非同期処理 | [`runtime/state_management_design.md`](runtime/state_management_design.md) |
| AppKit backend | [`backends/appkit_backend_design.md`](backends/appkit_backend_design.md) |
| WinUI 3 backend | [`backends/winui3_backend_design.md`](backends/winui3_backend_design.md) |
| DSLのparserとcodegen | [`tools/codegen_design.md`](tools/codegen_design.md) |
| `#[class]` macroの内部 | [`tools/class_macro_design.md`](tools/class_macro_design.md) |
| Observableのowner path（store・environment・ネスト・束縛） | [`tools/observable_reference_design.md`](tools/observable_reference_design.md) |
| crateをまたぐEnvironment Keyのmacro | [`tools/environment_key_macro_design.md`](tools/environment_key_macro_design.md) |
| Language server | [`tools/languageserver_design.md`](tools/languageserver_design.md) |
| animationのruntime、transitionの所有、フレームの能力 | [`runtime/animation_design.md`](runtime/animation_design.md) |
| Native E2Eの実行管理、計画、証跡、testerの方針 | [`tools/native_e2e_orchestration_design.md`](tools/native_e2e_orchestration_design.md) |
| Windows UI driver（WindowsのNative E2E用adapter） | [`tools/windows_ui_driver_design.md`](tools/windows_ui_driver_design.md) |
| Preview | [`tools/preview_design.md`](tools/preview_design.md) |
| Hot reload | [`tools/hotreload_design.md`](tools/hotreload_design.md) |

各designは関連specへリンクし、公開contractを再定義しない。実装状態は [`../status/README.md`](../status/README.md) に置く。
