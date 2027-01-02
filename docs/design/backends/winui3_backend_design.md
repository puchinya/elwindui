# WinUI 3 backendの設計

関連仕様: [`../../specs/ui_spec.md`](../../specs/ui_spec.md)、[`../../specs/graphics_spec.md`](../../specs/graphics_spec.md)、[`../../specs/theme_environment_spec.md`](../../specs/theme_environment_spec.md)。

## projectionと起動

DockingのWindowsのfloating hostは、nativeのサイズ変更用の枠を持ち、システムのcaptionを非表示にしたOverlappedPresenterを使う。保持したnativeのGridが、本体の上に32pxのタイトル領域を確保する。その透明なThumbは、カーソルとウィンドウの物理的なoffsetを使ってAppWindowを動かし、中央の16pxの太字のタイトルTextBlockはhit testの対象外である。これらのイベントが、Coreの文書dragの調整役に入ることはない。dragのcallbackは、AppWindowのhandleを持つ、ウィンドウ所有のRustのRcをweakに借用する。これにより、nativeのAppWindowのweak参照の対応を必要としない。themeのcallbackは、nativeのXAMLのweak参照を使う。イベントの登録は既存のウィンドウcallback registryが所有し、closeはAppWindowの保持とタイトルのtheme購読を解除する。32pxの論理的な余白が、viewportとclient座標の唯一のoffsetであり、タイトルの幅はnativeのviewportとともに更新する。拒否は、引き続き既存のウィンドウのclose横取りが扱う。

`build.rs` は、WinUI 3 / Win2Dのbindingと、別の `Windows.UI.Xaml.Interop` のprojectionを生成する。Windows App SDKのbootstrapとSTAのCOM初期化は、アプリケーションの起動前にUI threadで行う。

アプリケーションのhostには、`cpp/app_host.cpp` にある小さなC++/WinRTのshim `ApplicationT<App, IXamlMetadataProvider>` を意図的に使う。shimは `XamlControlsResources` を設定し、exportされたRustの起動callbackを1つ呼ぶ。ウィンドウの作成、control、layout、描画、イベント、taskの実行はRustに残る。

この境界には必要な理由がある。shimを置き換えるには、WinRTの合成可能classの正しい挙動と `Application.Resources` の初期化を示す、別途承認された設計が必要である。

### nativeの成果物の製造（Native artifact manufacturing）

nativeのshim（`cpp/` → `elwindui_winui3_app_host.lib`、accessibilityのcomponent `Elwindui.WinUI3.Accessibility.winmd`、bootstrapの `resources.pri`）は、2つのbuild modeのどちらかで得る。modeは、環境変数 `ELWINDUI_WINUI3_BUILD_NATIVE` だけで選ぶ（Issue #294。Cargo featureは依存グラフ全体で統合されるため、意図的に使わない）。

- **prebuilt**（未設定または `0`。すべての利用者と開発者のbuildの既定）: `build.rs` は `native/prebuilt/<TARGET>/elwindui_winui3_app_host.lib` をlinkし、同じディレクトリの `resources.pri` とaccessibilityのWinMDを `target/<profile>/` と `target/<profile>/deps/` に配置する。MIDL、C++/WinRT、MSVCコンパイラ、makepriは動かない。targetがない、または対応しない場合は、対処方法を示すメッセージでbuildを失敗させる。ソースからのコンパイルへのfallbackはない。
- **source**（`1`）: MIDL → `cppwinrt.exe` → `cc`/MSVC と、makepriの処理を `cpp/` から実行する。それ以外の値は失敗する。`ELWINDUI_WINUI3_PREBUILT_EXPORT_DIR` を指定すると、3つの出力を `<dir>/<TARGET>/` にコピーする。この変数はsource mode以外では拒否し、どのbuildも、追跡対象の `native/prebuilt/` の木に書き込むことはない。作業を始める前、ディレクトリを作る前に、出力先を解決する（存在する最も近い祖先を正規化してsymlinkとjunctionをたどり、残りの構成要素を加える）。追跡対象の木そのもの、その内側、それを含む場所である場合は拒否する。

prebuiltのtargetは、正確に `x86_64-pc-windows-msvc` と `aarch64-pc-windows-msvc` であり、Cargoの `TARGET` で選ぶ（hostのarchitectureは使わない）。targetごとに `.winmd`/`.pri` を複製するのは意図的である。modeとtargetの純粋なロジックは `build_support.rs` にある。`windows-bindgen` のRust projection、Win2D / Windows App RuntimeのbootstrapのDLLの配置、`WindowsApp` のlinkは、両方のmodeで共通である。**NuGetの選択は固定する。** どちらのmodeも、Microsoft.WindowsAppSDK / Microsoft.WindowsAppSDK.WinUI / Microsoft.Graphics.Win2Dを、正確に `build_nuget.rs` のversionで読む。テストが、これを `tools/restore-winui3.ps1` と一致させる。Foundation、InteractiveExperiences、WebView2のversionは、固定した `.nuspec` ファイルが宣言するものである。cacheにある他のversionを使うことはなく、固定したpackageがなければbuildは失敗する。`WINDOWS_APP_SDK_WINMD` / `WIN2D_WINMD` / `WEBVIEW2_WINMD` の上書きは、存在する `.winmd` ファイルでなければならず、解決したpath（`..`、symlink、junctionを解決したもの）が `<package>/<pinned version>/` ディレクトリの内側になければならない。buildは、その解決したpathを読む。字面だけに現れる、固定versionに見える区間は拒否する。これにより、binding、C++/WinRTの参照、配置するDLLが、prebuiltの一式を製造したときのpackageの組に揃う。buildは、選択を `OUT_DIR/elwindui-winui3-nuget-packages.txt` に記録する。prebuiltの成果物はreleaseのnative buildであり、debugとreleaseの両方のRust buildが使う。ABIを越えるのは、C互換の値だけである。最終的な実行ファイルのbuildには、引き続き通常のMSVC linkerとWindows SDKのimport libraryが必要であり、どちらも同梱しない。

**ABI generationの固定点。** `cpp/app_host.cpp` は `elwindui_winui3_native_abi_v5` をexportし、`src/app.rs` は `elwindui_winui3_run` の前にそれを呼ぶ。このため、古いlibraryはlink時に失敗する。exportされたC関数の名前・シグネチャ・呼び出し規約、`ElwinduiAccessibilityNodeRecord`、`ElwinduiAccessibilityCallbacks`、またはRustの呼び出し箇所が使う他のnative ABIの前提が、互換性なく変わるときは、接尾辞（C++、Rust、`build_support.rs` の `NATIVE_ABI_VERSION`）を上げる。境界を保つ内部の変更では上げない。実行時の交渉や動的なloadはない。

**所有と出所。** `native/prebuilt/` は、`.github/workflows/winui3-prebuilt.yml` が所有する、追跡対象のバイナリのrelease成果物である。nativeの `windows-2025-vs2026`（x64）と `windows-11-vs2026-arm`（ARM64）のrunnerが、それぞれ自身のtargetをソースからbuildし（`tools/build-winui3-prebuilt.ps1`）、1つのjobが両方を組み立てて検証し（`tools/assemble-winui3-prebuilt.ps1`、`tools/verify-winui3-prebuilt.ps1`）、両方のrunnerがprebuilt modeで候補に対して `custom-controls-demo` を最終linkする。その後で初めて `winui3-prebuilt-verified` をuploadする。workflowは読み取り専用である。メンテナーが、確認した成果物を `tools/promote-winui3-prebuilt.ps1` で昇格させる。これは、追跡対象の木をtransactionとして置き換える。`native/prebuilt/manifest.json`（schema 1）は、ソースのcommit、`source_inputs_sha256`（`tools/winui3-prebuilt-common.ps1` に列挙したnative生成の入力のdigest）、固定したWindows App SDK/WinUI/Win2Dのversion、native ABIのgeneration、CIの実行、targetごとのrunner label、Windows SDK/MSVC/Rustのversion、成果物のSHA-256を記録する。検証ツールは、現在のcheckoutとdigestが一致しない場合、一式を古いものとして扱う。`build.rs` はmanifestを解析しない。

`crate::app` の `WINDOWS` と `TRAYS` のregistry（Issue #254、#401）は、表示された `Window`（`Rc<dyn WindowExt>`）と `TrayIcon`（`Rc<dyn TrayIconExt>`）のownerの寿命を強参照で保つ、アプリケーション層の正本である。`startup_trampoline()` の間（利用者の `startup()` が動く前）に、backendは `Application::Current().SetDispatcherShutdownMode(DispatcherShutdownMode::OnExplicitShutdown)` を設定する（Issue #413）。これにより、`TrayIcon` が保持されている間に、一時的な `Window` や独立した `InnerTrayPopupSurface` の `XamlWindow` を閉じても、WinUI 3の既定の `OnLastWindowClose` による終了は起きない。アプリケーションの終了は、`crate::app::exit_if_idle()`（`WINDOWS.is_empty() && TRAYS.is_empty()`）と、明示的な `elwindui::application::exit()` に統一し、どちらも `Application::Current().Exit()` で終了する。backendに共通する不変条件と理由は、`docs/design/runtime/component_lifecycle_design.md` §4j と `docs/design/runtime/tray_icon_design.md` §4 を参照。`ApplicationMenu` は別の `APP_MENUS` に保持する。表示するものがないため、終了の判定には含めず、`exit()` が閉じる。

**menu bar。** `InnerWindow` は、menu barがある間だけ、menu barと `content_host` を外枠の `Canvas` に入れて `Window.Content` にする。変更は、前の外枠から両方を外し、新しい外枠（`None` では `content_host` そのもの）を `Window.Content` にする順で行う。XAMLの要素は親を1つしか持てないため、外す操作を必ず先に行う。native windowがすでに閉じている場合は、外枠から外すだけで `Window.Content` は変えない。`MenuBarItem` の `submenu` の差し替えは、前の `Menu` の項目を `Items` から `RemoveAt` で1つずつ取り除いてから、新しい `Menu` の項目を追加する。`Clear` は使わない。表示済みの `MenuBarItem` は、`Items` の追加と削除だけを自身のflyoutへ写し、`Clear` が通知する `Reset` を無視するため、前の項目がflyoutに残る。これらの構造の操作の失敗は、操作名を示して直ちに止める。ただし、破棄と、閉じたwindowの片付けでは無視する。

## nativeのhostとlayout（Native hosting and layout）

木のhostは、XAMLのroot、ElwindUIのownerの対応、viewportのlayout、活性状態、nativeの子の差分反映を所有する。WinUIのwidgetは、共通のNativeControlの設計が選んだ末端のままである。

`TreeHost` はviewportを*使う側*であり、自身のviewportを作る側になることはない（Issue #261）。明示的な `TreeHostViewport`（`Some(width)`/`Some(height)` は制約あり、`None` は制約なし）を1つ保存し、それを設定するのは、`TreeHost::set_viewport` を通じた所有者だけである。`relayout_static_pass` は、保存した値だけに対して計測・配置する。`Canvas.Width`/`Height`/`ActualWidth`/`ActualHeight` を使うことはなく、`TreeHost` は自身の `Canvas.SizeChanged` を監視しない。自身のlayoutが作ったnativeのサイズをhostが自ら監視することは、正当な再layoutのきっかけではなく、同じhostでの循環である。これは直接確認している。修正前の `docking-demo` の実際の動作では、`Canvas.SizeChanged` を同じhostの予約へ戻すと、1つのhostで595回以上の再layoutが予約され、文字の計測の累積時間が112.5秒以上になった。

backendの各hostの境界は、`set_viewport` を呼ぶ、宣言されたviewportの正本をちょうど1つ持つ。

- 最上位の `Window`: `Window.Bounds`（構築時、`set_content` 時、`Activate()` の直後に同期的に）と `Window.SizeChanged`（以降継続的に。`InnerWindow::new` で1回登録する）が、制約された幅とcontentの高さを渡す（`set_menu_bar` を使う場合は `MENU_BAR_HEIGHT` の余白を引く）。floatingの `Docking` ウィンドウも同じ正本を使い、Docking固有のサイズの経路はない。
- `TabView` のページのhost: nativeの `TabView` 自身のcontentのviewportから動く `InnerTabView::resize_content_host`。nativeの `TabView` はページの切り替えだけを行う（Issue #334。`IsAddTabButtonVisible`、各項目の `IsClosable`、`CanDragTabs`、`CanReorderTabs` はfalseで、追加・閉じるイベントは登録しない。#304の非表示のaccelerator配置は残す）。layoutするのは選択中のページのhostだけであり、選択されていないページのhostは、layoutせずにviewportを保存する（`set_viewport` のinactive・抑止時の省略）。
- `ScrollView` のcontentのhost: nativeの `ScrollViewer` 自身のviewportから動く `sync_scroll_view_cross_axis`。スクロールしない軸は制約し、スクロールする軸は `None`（制約なし）とする。その軸の自然サイズの伸びは表示の出力であり、新しいviewportとして戻すことはない。
- `Popup` のhost: `PopupRequest.size`。popupのcontentの木を接続する前に1回渡す。

将来、入れ子の `TreeHost` を所有するnative controlも、同じ方法で自身のviewportの正本を宣言し、`set_viewport` だけを通じて子を更新しなければならない。同じ子のnativeのサイズ変更通知を通じて更新してはならない。

`Window.backdrop`（および、Coreが有効な `SurfaceBackdrop` に解決する旧来の `Window.transparent`）とpopupのsurfaceは、`inner::backdrop` を共有する（Issue #405）。`XamlWindow` に基づくhost（`InnerWindow` と `InnerTrayPopupSurface`）では、`System`/`Glass`/`Translucent` は、`MicaBackdrop`（`Window` の `System`）または `DesktopAcrylicBackdrop`（`Popup` の `System` と、明示的な `Glass`/`Translucent`）で `Window.SystemBackdrop` を設定し、システムの素材が透けて見えるようにroot `Canvas` の背景を透明にする。OS・WinRTの呼び出しが失敗した場合は、安全に切り替える。`Solid` は `SystemBackdrop` を解除し、既定の `Canvas` の背景に戻す。`Transparent` は `SystemBackdrop` を解除し、装飾やhostの入力面を変えずに、root `Canvas` にalpha 0の `SolidColorBrush` を設定する。XAMLの `Popup` に基づく `InnerPopupSurface` には `Window.SystemBackdrop` がないため、`System`/`Glass`/`Translucent`、`Solid`、`Transparent` を、外観に追従する半透明・不透明のbrushで `TreeHost` のroot `Canvas` の背景に対応付ける。開いている間はプラットフォームの外観の変化を監視し（`Transparent` は除く。閉じるときに購読を解除する）、安全に切り替える。`Window.always_on_top` は `InnerWindow` が保持し、`AppWindow` の `OverlappedPresenter` に適用する。`show()` はそれを再び適用するため、nativeのpresenterが確立する間に、activation前のsetterが失われることはない。

Arrangeは、Canvasでの位置決めのために `Width` / `Height` を明示的に書き込む。自然サイズの `Measure` のたびに、adapterは先に両方の値を `NaN`（`Auto`）へ戻し、nativeの計測を無効にしてから、現在の制約で計測する。これにより、配置時のサイズが、自身を強化し続ける自然サイズのcacheになることを防ぐ。

NativeControlの自然サイズの計測は、最初の表示で2段階のlifecycleを持つ。最初のCore・描画のパスは準備だけを行う。まだ `IsLoaded` でない、新しく投影したFrameworkElementは、暫定的に0の自然サイズを返し、その間に再生がそれを実際のXAMLのCanvasへ追加する。その後、本当に新しいnative controlを含む再生のまとまりごとに、明示的なLoadedの待ち合わせを1つ持つ。待ち合わせが完了し、1つ以上のcontrolがLoadedに達していれば、rootのMeasureのinvalidationと、対話的なRelayoutHostのflushを1回行う。すべて取り消されたまとまりは、準備完了の再layoutを起こさない。このため、controlが1つのまとまりも多数のまとまりも、準備完了の再layoutは同じく1回であり、保持済みのcontrolと、描画だけのTextBlockの投影には、新しいLoadedの配線を行わない。nativeの子の破棄は、Loadedのtokenを取り除き、未解決の参加を取り消す。このため、木の置き換えがまとまりを取り残すことはない。

待ち合わせは、Coreのrootをweakに持つだけで、hostごとの既存の保留・ticketと `RelayoutCycleState` の仕組みを通じて解決する。予約、対話的、dispatcherのfallbackによる実行は、まとめたパスが実際に動いたかどうかを報告する。形状に影響するパスが成功すると、Coreが所有するaccessibilityのsnapshotを1回更新する。同期的な強制の経路は、パス後の1回の再構築を保つ。この公開は、個々のLoadedの通知ではなく、確定した形状に従う。Canvasのサイズの循環も、繰り返すlayoutのきっかけも追加しない。

最初のlayoutを限定的に検証するため、`ELWINDUI_WINUI3_DIAGNOSTICS` は、新しいnativeのまとまりごとのhost idと数、その完了、再layoutの供給元・種類と実行結果、変化したNativeControlの投影の矩形を報告する。これらの記録は診断のための観測だけであり、公開APIも、繰り返すlayoutのきっかけも追加しない。

root Canvasは、自前描画のポインタの押下・移動・解放・取り消しイベントを、共通の `PointerDispatcher` に転送する。すべての `TreeHost` は、透明でhit test可能な `Rectangle` 1つを、`Canvas.Children()[0]` に恒久的に所有する。制約のない軸の自然な配置サイズを含む、再layoutの最終範囲に広がり、動的な差分反映の対象にはならない。描画だけのXAMLの投影は入力を透過するため、空白・自前描画のhit testingはこの面に解決し、root Canvasへbubbleする。新しい、またはcaptureしていないポインタの列では、供給元の境界はidentityの完全一致である。root Canvas、またはそのhost自身の入力面だけをCoreへ転送し、nativeのXAMLの子と無関係な子孫は、nativeの所有のままである。自前描画の押下を受理してnativeのcaptureに成功した後は、captureしたpointer IDを、移動と解放までCoreが所有する。後のrouted eventがnativeのXAMLの子を `OriginalSource` と報告しても、解放、取り消し、captureの喪失、hostの破棄が既存のcaptureのlifecycleを終えるまで続く。無関係なpointer IDは、nativeの所有のままである。解放に成功すると、nativeのポインタを手放す。`PointerCanceled` は、Canvasがnativeのcaptureを解放する前に、Coreのcaptureを消して通知する。その結果の `PointerCaptureLost`、または独立に起きたcaptureの喪失は、同じ冪等なCoreの取り消し経路に入る。weakな `WinUI3PointerGestureHost` は、部分木のunmount、hostの非活性化、木の置き換え・クリアに、Coreを先にする順序を適用する。

非公開のE2E用の観測は、`ELWINDUI_WINUI3_POINTER_TRACE_PATH` で有効にする。設定すると、nativeのroot Canvasの橋渡しが、イベント、pointer id、供給元の分類、Coreへの転送、root・スクリーンの位置、単調増加する順序、captureの成功、解放の呼び出し後に記録したnativeのcapture解放の実際の成否を含むJSONLの記録を、追記してflushする。traceが、見せかけの `CoreCancellation` のcallbackの印を出力することはない。Coreの取り消しがちょうど1回であることは、転送したnativeの取り消しイベントと、アプリケーションのProbeの取り消し回数を組み合わせて確認する。traceの失敗は本番の挙動では無視し、`Handled` を変えない。traceのpathと `ELWINDUI_WINUI3_E2E_RELEASE_CAPTURE_ON_PRESS=1` の両方がある場合、`CapturePointer` に成功した、Coreが受理した押下は、同じnativeのポインタを直ちに解放し、実際の解放結果を記録する。このhookはCoreの取り消しを行わず、その結果のnativeの `PointerCaptureLost` が既存のcallbackを通る。どちらの仕組みも既定では存在せず、公開APIやDSLのプロパティとして公開しない。

実際の `NativeControl` の子は、nativeの入力の所有者のままであり、したがってhit test可能なままである。hostの活性状態は、root Canvasを制御する。非活性化は、先に既存の取り消し・nativeのcapture解放を行い、恒久的な面を保ったまま、rootのhit testingを無効にする。再活性化は、既存の再layoutの前に、rootのhit testingを戻す。面のidentity、塗り、位置、サイズの経路、自身のhit testの可否は、`Window.transparent` とは独立である。`WinUI3CoordinateHost` は、Canvasをweakに参照し、rootからスクリーン、スクリーンからrootの両方の変換に、既存の `ContentCoordinateConverter`・rasterization scaleの経路を使う。CanvasとXamlRootのcontentの間のtransformも含む。

## 描画

Win2Dは、path、画像、gradient、brush、クリッピング、opacity、線、対応するblendの操作について、保持したprimitiveの再生を扱う。Compositionの資源と画像のcacheは、それを作った描画groupまたはhostが所有し、削除・非活性化のときに解放する。

nativeのXAMLの子と、Win2D/Compositionのislandは、同じactiveなvisual treeから差分反映する。選択されていないhostの部分木は、UI・native controlの状態を保つが、描画資源は解放する。

描画木は、`engine.rs` のhit testingと同じCoreの座標規則で平坦化する。groupのローカルからrootへのtransformは、親のもの、次にlayoutのoffset、次にローカルのpresentation transformである。命令、groupのclip、Compositionのノードは、そのtransformとともに、groupローカルの座標で表す。投影した `Text`/`NativeControl` の子は、変換後の左上角（`Canvas.Left/Top`）に置き、線形部分だけを `RenderTransform` とする。このため、純粋な平行移動は、変換のない子とまったく同じ位置になる。groupの `clip_to_bounds` のclipは、group自身の命令とすべての子孫を囲む（[#350](https://github.com/puchinya/elwindui/issues/350)）。Compositionのノードは、命令単位のclipとともに、islandのclip stackを通じて正確にclipする。投影した子は、clipしたislandに加われない。そのため、XAMLの `UIElement.Clip`（描画に加えてXAMLのhit testingもclipする `RectangleGeometry`）で、有効なclipの軸に平行な共通部分へclipし、要素のローカル空間に変換する（角丸、path、回転したclipは外接矩形を使う。面積のないclipは、どう変換しても空である）。完全にclipされた子は、空のclipを持ち、hit testingとtab stopを失い、XAMLまたはCoreのキーボードfocusをhostのCanvasへ渡す。collapsedにしたり切り離したりすることはない。nativeの計測はXAMLの `Measure()` を使い、collapsedの要素は0を返すためであり、またCanvasの子の構造は `set_tree` が所有し続けるためである。

自身または祖先がcollapsedであるために（例えば、選択されていない `CustomTabView` のページ上で）再layoutのパスで描画されないnative controlは、切り離さずに非表示にする。Coreのownerがまだhostの木にある間、同じXAML要素を接続したままにし、完全にclipされたものと同じ方法でその場で非表示にする（空のclip、hit testingとtab stopなし、focusはhostへ渡す）。再び描画されるとその場に戻る。切り離しも作り直しもしないため、nativeの状態が残る。切り離すのは、ownerが木を離れたcontrolだけである。hostの非活性化や木の置き換えは、引き続きすべてを切り離す。collapsedのownerへのCoreのfocus要求は、XAMLのfocusを試みる前に拒否する（[#350](https://github.com/puchinya/elwindui/issues/350)）。

islandのclip形状は、hostの座標で作り、islandの原点だけ平行移動する。clipの指定が同じままislandが移動した場合、古い平行移動を残さず、cacheしたclipを新しい原点に固定し直す（[#350](https://github.com/puchinya/elwindui/issues/350)）。

Compositionのノードがvisualを作り直した場合（例えば、描画先が変わったベクター画像）、安定したノードIDとその順序が変わらなくても、islandは子visualを接続し直す。接続したvisualは、移動またはサイズ変更の後、保持したノードの現在の資源と一致しなければならない。

## Themeとtext（Theme and text）

明示的に有効にする `ELWINDUI_PERF_TRACE` の起動の節目は、bootstrapの開始、アプリケーションcallbackの開始、ウィンドウのactivation・layoutの完了、実体化したcontentを持つ最初のXAMLの描画callbackについて、Unixミリ秒を記録する。最初のフレームの観測は、hostが所有するRenderingの登録を再利用し、診断のときだけ有効にし、報告後に無効にする。破棄は、通常どおり登録を解除する。これらの節目は、アプリケーションの起動とdriverの探索の負荷を区別し、描画callbackの準備完了と、表示されたピクセルを確認するスクリーンショットを区別する。`ELWINDUI_STARTUP_TRACE` は、プロパティごとの詳細な性能の記録なしに、これらの節目だけを有効にする。受け入れの計時は、build/check/testを同時に動かさずに、このmodeを使う。

brushとtextのadapterは、dependency propertyを設定または解除する。nativeの外観（`theme_environment_spec.md` §6a）は `src/appearance.rs` にある。`init()` は、`elwindui_core::theme::observe_application_appearance` を通じて、application Environmentの `appearance` を1回購読し、最後のウィンドウを解放するときに購読を破棄する。themeのrootは、各ウィンドウのroot content（ウィンドウがmenu barまたはfloatingのタイトルバーのためにcontentを置き換えるたびに登録し直す）と、windowedな各 `Popup` の子である。visual treeの外にある `Popup` は、所有者のthemeを継承しないためである。rootは、登録時と変化のたびに、現在の `ElementTheme`（`System` → `Default`）を受け取る。外側の適用パスは、`ActualThemeChanged` から起きた入れ子の変化に追い越されると直ちに止まる。書き込むのは `RequestedTheme` だけで、木の構造は変えない。menuのflyoutとtooltipは、配置先のthemeを自ら転送する。rootはweakに保持し、適用前に一覧をコピーするため、`ActualThemeChanged` のhandlerが別のrootを登録してもよい。同じmoduleは、`platform_prefers_dark()` のprovider（強制した値、または `System` では `UISettings` の背景から得るOSのアプリmode）を登録し、適用のたびに自前描画の装飾へ通知する。最初のrootの登録時に `UISettings::ColorValuesChanged` を購読する。このイベントはworker threadで発生するため、handlerはUI threadの `DispatcherQueue` に積むだけであり、`notify_platform_appearance_changed()` はそこで動く。tokenは破棄時に解除する。`WinUi3TextBackend::default_text_style` は、有効な外観が分かる場合、Fluentの `TextFillColorPrimary`（`#E4000000` / `#FFFFFFFF`）を使う。木の外にある作業用の `TextBlock` は、アプリケーションが起動したときのthemeを保つためである。

文字の計測は、描画する文字と同じ変換を使う、作業用のXAML `TextBlock` で行う。`PlatformDefault` は、ClearValueと同等の挙動を使う。

Windows環境の設定と問題解決のコマンドは [`../../agents/winui3.md`](../../agents/winui3.md) に、対応状況と検証は [`../../status/backend_status.md`](../../status/backend_status.md) に置く。

## animationの投影

`CompositionTarget.Rendering` は、フレームの供給元にすぎない。Coreのpresentation transform（均等な拡大縮小、回転、平行移動、原点）と有効なopacityを、共通とnativeの入力の境界を保って、nativeのXAMLの子に投影する。退場中の子は、Coreがtransitionを完了するまで見えたままだが、ポインタ、focus、既定のactivationを抑止する。

Renderingイベントのtokenは、runtimeがidleになったときと、hostの破棄のときに解除する。投影の失敗は、Coreの安全な後始末の経路に従い、操作可能な退場中のnativeの子を残すことはできない。

## accessibilityの投影

WinUIのaccessibilityは、Coreの意味snapshotの投影であり、nativeの子のcontrolの状態を読むものではない。`TreeHost` の実際の背後の要素は、Canvas互換のC++/WinRTのXAML派生classであり、その `OnCreateAutomationPeer` が独自のroot peerを返す。`GetChildrenCore` と仮想の子peerは、狭いRust C ABIを通じてCoreの値を読む。peerは、整数の `AccessibilityId` でcacheする。

C++が所有するのは、合成可能なhostの派生、AutomationPeerの仕組み、コピーした値の変換、callback contextの寿命だけである。Rust・Coreが、role、走査、状態、ID、actionの配送、利用者のcallbackを所有する。bridgeは、hostの破棄より前に切り離し、遅れて届いた呼び出しには空または利用不可のデータを返す。nativeのXAMLの投影の子には、公開の重複を避けるのに必要な最小限のaccessibility viewの抑止を使う。HWND全体に対する生の `WM_GETOBJECT` providerは使わない。

root peerは、Coreの名前、control type、rootからスクリーンへ変換したbounds、有効状態、キーボードfocus、意味的な子、focusを公開する。Invoke、Toggle、RangeValue、Value、SelectionItem、ExpandCollapseのpatternは、Coreのノードが対応する実行可能なactionを公開する場合だけ公開する。

snapshotは、形状に影響する、予約または対話的な再layoutが成功した後に再構築する。dispatcherへの追加ができない、または拒否されたときの即時のfallbackも含む。Loadedの通知は待ち合わせの入力であり、accessibilityの公開のきっかけではない。このため、1つの差分反映のまとまりが起こすlayout後のsnapshotの更新は、最大1回である。TreeHostの同期的な強制の経路は、パス後の1回の再構築を保つ。このため、同じ形状の変化を2回公開することはない。
