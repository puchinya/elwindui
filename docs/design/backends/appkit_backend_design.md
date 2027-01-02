# AppKit backendの設計

関連仕様: [`../../specs/ui_spec.md`](../../specs/ui_spec.md)、[`../../specs/graphics_spec.md`](../../specs/graphics_spec.md)、[`../../specs/theme_environment_spec.md`](../../specs/theme_environment_spec.md)。

## 階層

backendは `native_ui -> inner -> host -> render -> ffi` の順に依存する。

- `native_ui` は、公開controlのプロパティとイベントを変換する。
- `inner` は、Objective-Cのtarget・delegateオブジェクトと、viewの低水準の挙動を所有する。
- `host` は、rootの木、viewport、layoutの予約、activeの状態、ownerの対応を所有する。
- `render` は、保持したgroupをCore GraphicsとCore Animationで再生する。
- `ffi` は、安全なwrapperが提供しないObjective-C・runtimeの呼び出しを、狭い範囲で持つ。

nativeのAppKitの型が、共通の `elwindui-core` APIを越えることはない。

## アプリケーションとhost

アプリケーションの起動はmain threadで行う。ウィンドウと木のhostはAppKitのviewを所有し、layout・描画のパスをまとめて同じthreadに予約する。TabViewのcontentのように独立したhostを持つ部分木は、自身の `TreeHost` とactiveの状態を持つ。

### メニューバー

`NSApplication.mainMenu` はアプリケーションに1つだけである。`inner/main_menu.rs` が、各 `Window` と `ApplicationMenu` に付いた `NSMenu`、手前の `Window`、表示の対象である `ApplicationMenu` の順序を持ち、`ui_spec.md` の「表示されるメニューバー」の規則で1つを選ぶ。`mainMenu` を変更するのは、このmoduleだけである。

- 手前の `Window` は、`windowDidBecomeMain:` と、メインウィンドウになれる `Window` の `show()`・`activate()` で決まる。`hide()` と `close()`・破棄は、その `Window` が手前である場合だけ、手前をなくす。このため、次の `Window` の通知が先に届いても後に届いても、結果は同じである。
- Dockingのfloating host（`configure_floating_host`）は、手前の `Window` として扱わない。ペインが前に来ても、表示中のmenu barとショートカットを変えないためである。ペインの元の `Window` のmenu barへ切り替えることもしない。別の `Window` が手前のときにペインを操作すると、その別の `Window` のmenu barが表示されたままになる。
- `windowDidResignMain:` は使わない。別のアプリケーションへ切り替えたときにも届くためである。
- 所有者は、プロセス内で再利用しない番号で識別する。破棄した `Window` への遅れた通知が、別の `Window` を指すことはない。

`Window.backdrop`（および、Coreが有効な `SurfaceBackdrop` に解決する旧来の `Window.transparent`）と `PopupSurface`（`Window` が所有する枠なしの `NSWindow` と、`TrayIcon` が所有する `ElwinduiTrayPopupPanel` の両方のための `InnerPopupSurface`）は、`inner::backdrop` を共有する（Issue #405）。macOS 26+では、`System` と `Glass` は `NSGlassEffectView` を実行時に動的に解決し（OSのメジャーversionが `>= 26` のときの `AnyClass::get(c"NSGlassEffectView")`。固定のlink依存を避けるため）、`NSWindow.opaque = false` と `NSColor::clearColor()` の下で、`TreeHost` をその `contentView` として載せる。それより古いmacOS、または `Translucent` では、`BehindWindow` のblendingを使う `NSVisualEffectView` へ切り替える（`Window` では `UnderWindowBackground` + `FollowsWindowActiveState`、`Popup` では `Popover` + `Active`）。枠なしのpopupは、`Glass`/`Translucent`/`Solid` で `12.0pt` の連続的な角丸と影を適用する。角丸は、`NSGlassEffectView`、`NSVisualEffectView`、`SolidPopupContainerView` の `kCACornerCurveContinuous` + `masksToBounds = true` と、`NSGlassEffectView.cornerRadius = 12.0` で設定する。これにより、効果とWindowServerのkey panelの影の縁の両方が、四角い輪郭を出さずに丸い角に沿う（Issue #410）。`Solid` は、外観に追従する `SolidPopupContainerView` と、背景を透明にした `NSWindow` を使い、角を丸いまま保つ。`Transparent` は、透明な背景と `hasShadow = false` を使う。動的な `set_backdrop` の切り替えは、ウィンドウ単位の付け替えguardを使う。これにより、そのウィンドウのすべての `TreeHost`（最上位と、`TabView`/`ScrollView` に入れ子のもの）は、同じウィンドウ内の見かけ上の切り離しによる取り消しとfocusの喪失を避ける。focusが `TreeHost` の中にあった場合は、AppKitのfield editorと `firstResponder` を外して元に戻し、frameを同期したまま、`invalidateShadow()` を呼ぶ。`Window.always_on_top` は、同じnative windowを `NSFloatingWindowLevel` と `NSNormalWindowLevel` の間で切り替える。このため、backdropとウィンドウのlevelは、どちらも表示の前後に、hostの木を作り直さずに変えられる。

nativeの外観（`theme_environment_spec.md` §6a）: `init()` は、application Environmentの `appearance` を購読し、`NSApp.appearance` を設定する（`System` では `nil`、ほかはAqua、DarkAqua）。購読はmain threadの寿命の間続く。ウィンドウ、popup、menuは、アプリケーションの外観をnativeに継承する。適用のたび、および `AppleInterfaceThemeChangedNotification`（プロセスについてmainのoperation queueで監視）を受けたときに `notify_platform_appearance_changed()` を呼び、自前描画の装飾が配色を選び直す（Issue #370）。`foreground` を持たない自前描画の文字は、hostごとに同じ外観に従う（Issue #384）。再生のパスごとに、`TreeHost` 自身の `effectiveAppearance` の下で `NSColor::labelColor()` を具体的なsRGBに解決し、`CATextLayer` の文字列に焼き込む。解決した色は `GroupCacheKey` の一部なので、変化すると全groupを1回作り直し、変化しなければcacheが有効なままになる。`viewDidChangeEffectiveAppearance`（OSの変化と、強制した `NSApp.appearance` の両方で届く）は、paintだけのパスを要求する。`relayout()` の中では、再入した `request_relayout` と同じく `needs_another_pass` で先送りする。保持済みの描画木を持たないrootは常に先に計測するため、保留中のpaintだけの要求が、新しいrootの最初の `Measure` を飛ばすことはない。動的な色をlayerに残さないのは、`CATextLayer` がそれを解決する時点を制御できないためである。

ownerの対応表は、native viewとイベントのtargetを、ElwindUIのownerへのweak参照と対応付ける。破棄では、viewを解放する前に、delegate、notification、対応を取り除く。

`crate::app` の `WINDOWS` registry（Issue #254）は、`Window` が最初に表示された後、最も派生した型の最終的な `Rc<dyn WindowExt>` の寿命を強参照で保つ、アプリケーション層の正本である。最初の `show()` で `retain_window` により保持し（`Window::construct()` で取得した `__self_weak` を使う）、保持IDを `ElwinduiWindowIvars` に保存する。解放は、delegate methodの `ElwinduiWindow::windowWillClose:` で行う。これは、閉じる前の拒否hook（後述の `windowShouldClose:`）とは意図的に分けている。`windowWillClose:` は、解放の呼び出しの間、nativeを一時的に強参照で保持する。このため、AppKitがまだnativeのclose callbackの中にいる間に、Rustのownerの解放が `InnerWindow` の `Retained<NSWindow>` を解放することはない。アプリケーションの終了は引き続き `applicationShouldTerminateAfterLastWindowClosed:` が扱い、このregistryの影響を受けない。backendに共通する不変条件と理由は `docs/design/runtime/component_lifecycle_design.md` §4j を参照。

`TreeHost` は、自前描画のマウスの押下・移動・解放を、共通の `PointerDispatcher` へ転送する。AppKitのdragイベントのoverrideは、押下中の配送を保つ。自前描画の押下は、hostをウィンドウのfirst responderにもするため、操作の間のEscapeは同じhostに届く。Escape、key window・アプリケーションの非活性化、hostの抑止、viewの切り離し・ウィンドウの移動、hostの木の置き換え・クリアは、破棄の前にCoreのgestureを取り消す。weakな `AppKitPointerGestureHost` により、共通の部分木のunmountも、native viewを保持せずに、同じ順序の取り消しを行える。

weakな `AppKitCoordinateHost` は、上下を反転したview rootの座標と、左上原点でYが下向きのCoreの論理デスクトップ座標を、`NSWindow` の点の変換と主画面の高さによる反転を使って変換する。context requestと通常のポインタのpayloadは、この変換を共有する。

## layoutとnative control

共通のlayoutは、native controlをAppKitのfitting・intrinsicサイズで計測し、配置した矩形をhostの座標で適用する。scrollのcontentは、nativeのscroll viewとElwindUIのcontent rootで包む。公開するcontentの木はbackendに依存しないままである。

native controlのプロパティは、ローカル、text style、Themeのrevisionから同期する。Themeに基づくプロパティを解除すると、共通の固定値を代入するのではなく、システムのfont、label色、外観など、AppKitの既定値に戻る。

`NSSecureTextField` は、システムのsecure入力用のfont cascadeを使う。secureの伏せ字を壊す可能性がある場合、通常のtext styleの合成は適用しない。

AppKitの `TabView` は、上tabの埋め込み枠を持つ標準の `NSTabView` である（Issue #334。#167で採用した独自のchip stripを置き換えた）。nativeのTabViewはページの切り替えだけを行うため、独自stripの理由だった追加・閉じる操作はもうない。文書には `CustomTabView` を使う。`NSWindow` のウィンドウtabや、描画による模倣は使わず、tabの外観、省略、あふれの扱いはAppKitに任せる。

- **content領域。** `NSTabView` は、選択されていない項目の `view` をウィンドウから取り除く。そのままでは、切り替えのたびにページの `TreeHost` が切り離され、再接続される。このため、各 `NSTabViewItem` は空の代理viewを持ち、content用のコンテナを、root viewの中で `NSTabView` の兄弟として上に重ねる。rootの `layout`/`resizeSubviewsWithOldSize:` は、コンテナのframeを、ページのサイズの正本である `NSTabView.contentRect` に一致させる。すべてのページは、そのコンテナに恒久的な `TreeHost` を持つ。表示されてactiveなのは選択中のhostだけで、他は非表示かつ抑止されたままである。`measure` は `NSTabView.minimumSize` である。
- **選択。** `NSTabView` は、空のcontrolに項目を挿入したとき、選択中の項目を取り除いたとき、再挿入したときに、自ら選択を行い、delegateのcallbackを同期的に呼ぶ。peerが構造の変更（挿入、削除、並べ替え。移動の操作がないため、並べ替えは削除と挿入で行う）またはプログラムからの選択を行う間、`tabView:shouldSelectTabViewItem:` は、peerが許可した1項目以外の選択をすべて拒否する。このため、表示される選択は常にCoreの選択だけであり、`didSelect` は利用者の選択だけを報告する（ページは表示せず、Coreが `set_selected_index` で表示させる。[`native_peer_design.md`](../runtime/native_peer_design.md) §7c）。`selectTabViewItem(nil)` は無視される。空または範囲外の添字は、選択を拒否したまま選択中の項目を再挿入し、native controlに何も選択されていない状態にすることで、選択なしとして表示する。
- **寿命。** delegateはpeerの状態への `Weak` だけを持ち、`NSTabView.delegate` がdelegateを保持しないため、peerが所有する。`dispose` とdropは、delegateと利用者の選択のcallbackを切り離す。
- AppKitの `unmount_content` は、引き続き何もしない（#313から変わらない）。stripの置き換えは、hostに載ったcontentの退役を追加していない。

## 描画とcacheの寿命

描画groupは、clip、transform、opacityの状態の対応を保って、Core Graphics・layerへ再生する。layerと画像の資源は対応する描画ノードが所有し、reconcileがノードを取り除くか非活性化すると破棄する。継承した `clip_to_bounds` のclipの外にあるgroupは非表示にし、clipの端をまたぐgroupは、その端に矩形のlayer maskを付ける。重ならないclipを組み合わせると空のclipになる。presentation transformの下で端をまたぐgroupは、外接矩形による除外だけを行う。clipをlayoutの空間で保持するためである。

`CAShapeLayer` の線はlayerの座標で描かれるため、輪郭に掛けた変換が線には掛からない。再生は、線幅・破線の間隔・破線の開始位置に同じ変換の倍率を掛ける。縦横の倍率が異なる変換では、変換前の座標で求めた線の輪郭を変換して塗る（Issue #456）。controlの側で線幅を補正しない。

メモリの計測報告はIssueの証跡であり、永続的なarchitectureではない。永続的なcacheの所有の決定はここに置き、現在の計測結果はbackendのstatusに置く。

## animationの投影

hostの既存のnative islandのコンテナが、`NativeControl` のtransformと入力の境界になる。Coreはpresentation transformと有効なopacityを渡す。AppKitは、共通のanimationモデルを変えず、すべてのnative controlを恒久的にlayer-backedにすることもなく、それをislandに適用する。paintとnativeのZ順の反映は、既存の走査順のままである。

退場中、islandは描画のために表示されたままだが、ポインタ、既定の動作、accessibility、focusへの参加を抑止する。抑止は同期的である。nativeの抑止の操作に失敗した場合、hostは操作可能な退場中のcontrolを残さず、islandを直ちに取り除く。

再生のパスで有効でない（描画されない）native controlは、以前のframeに残さない。例えば、そのcontrolまたは祖先がcollapsedの場合や、選択されていない `CustomTabView` のページの場合である。Coreのownerがまだhostの木にある間、islandは接続したまま、その場で非表示にする（`setHidden`。先にfirst responderをhostへ移す）。非表示の `NSView` と同じくnativeの状態を保ち、描画されるときに再び表示する。ownerが木を離れたislandは、直ちに切り離す（[#350](https://github.com/puchinya/elwindui/issues/350)）。native islandは、常にpaintの上に重なる。paintのコンテナを並べ替えるときは、各islandを再び追加し、その背後のlayerをhostのlayerの最上部へ戻す。既存のsubviewへの `addSubview:` は、そのlayerを並べ替えないためである（Issue #334）。

各native islandは、Active -> Exiting -> 削除という寿命全体を通じて、backendが所有する安定した `NativeIslandView` オブジェクトである。transform、入力、nativeの格納の境界であり続けるが、`TreeHost` の公開の意味的な子ではない。`TreeHost` は、Coreの `AccessibilityId` をキーとする、cache済みの合成 `NSAccessibilityElement` オブジェクトを公開する。その子、順序、role・名前・値・状態、bounds、focus、hit testing、actionは、Coreのsnapshotだけから得る。islandは、ActiveとExitingのどちらの状態でも公開のaccessibilityの子を返さないため、内側の生のnative controlがCoreの意味と重複することはない。AXのfocusも同じ規則に従う。islandの中のnative view（またはそのfield editor）がfirst responderの間、`ElwinduiWindow.accessibilityFocusedUIElement`、したがってアプリケーションのそれは、ownerの合成要素を報告する。ownerに現在のノードがなければhostを報告し、非表示のnative viewを報告することはない（[#387](https://github.com/puchinya/elwindui/issues/387)）。Exitingは、引き続きaccessibilityとhit testingを同期的に抑止し、transitionの見た目の形状を保つ。cacheの整理と通知は、有効なsnapshotの変化に従う。cacheとcallbackの破棄は、nativeのhostの解放より前に行う。

CVDisplayLinkは、フレームの供給元にすぎない。そのcallbackは、main threadでのhostのtickを予約するだけで、main threadの外でCoreのUI状態を変えることはない。hostごとのruntimeがidleになるか、hostが破棄されると、linkを止めて解放する。
