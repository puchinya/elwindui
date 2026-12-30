# 入力とfocusの設計

関連仕様: [`../../specs/ui_spec.md`](../../specs/ui_spec.md)。

## 入力の経路

backendは、ポインタとキーボードのmessageを、backendに依存しないイベント引数へ正規化する。hit testingは、配置済みで表示中のactiveなrootから始め、visualの子を描画順の逆にたどる。NativeControlのmessageは、先に対応するElwindUIのownerを解決する。

自前描画のhostは、それぞれ1つの `PointerDispatcher` を所有する。nativeのpressed/moved/released/canceledイベントは、root相対の点と、省略可能な正規化済みのスクリーン座標の両方をこのdispatcherに渡す。dispatcherは暗黙のcaptureを行う。押下の後は、押されているすべてのボタンが離されるまで、moved/releasedを押下した要素へ届ける。hoverの遷移は、引き続き現在のhit testを使う。

取り消しは、captureした対象へ `on_pointer_canceled` をbubbleする前に、有効な押下の状態を不可分に取り出し、保留中のtap・double-tapの認識を消す。payloadには、最後に観測したroot・スクリーン座標と修飾キーを使い、`button = None` とする。先に状態を取り出すので、取り消しは冪等であり、handlerが取り消しに再入しても安全である。次の移動は、新しいhit testを使う。

`PointerGestureHost` は、他のhostの能力と並んでhost rootに設定し、backendへのweakな参照だけを持つ。`unmount_subtree` は、lifecycleの破棄の前にこれを確認する。captureが部分木に含まれる場合は取り消し、いずれかの要素がunmountされる前に、backendがnativeのcaptureを解放する。木の置き換え、hostのクリア、hostの非活性化も同じ順序を使う。

AppKitは、`NSView` のマウスのoverrideを直接転送し、Escape、ウィンドウ・アプリケーションの非活性化、hostの切り離し、木の置き換え・クリアで取り消す。WinUI3は、root `Canvas` で待ち受ける。そこでは、hostが所有する恒久的な透明の入力面が、空白や自前描画のcontentのためのnativeのhit test元になる。captureしていない入力列では、`OriginalSource` の分類が、root Canvas自身またはその入力面だけを受け入れる。nativeのXAMLの子と無関係なXAMLの子孫は、nativeの所有のままである。自前描画の押下を受理してnativeのcaptureに成功した後は、captureした同じpointer IDを、移動・解放までCoreが所有する。後でnativeの子が `OriginalSource` になっても、解放、取り消し、captureの喪失、破棄まで続く。nativeの子から届く無関係なpointer IDは、nativeの所有のままである。nativeのpointer captureにより、Canvasの外でも移動・解放が届く。`PointerCanceled`/`PointerCaptureLost` は、nativeのcaptureを解放する前に共通の取り消し経路へ入る。hostの非活性化は、先に取り消し・解放を行い、その後root Canvasのhit testingを止める。再活性化は、再layoutの前にhit testingを戻す。入力面は、`Window.transparent` とは独立に、接続されたままhit test可能である。

ホイールの変化量は、論理ピクセルでCoreへ届く。AppKitは精密なスクロール量をそのまま渡し、行単位の量を16倍する。WinUI3は120単位の1段を48に換算する。`PointerDispatcher::handle` は、ホイールのhandlerが `handled` を設定したかどうかを返す。どちらのbackendも木を先に処理させ、処理されなかったときだけ外側のnativeのscroll viewへイベントを渡す（AppKitは `super` を呼び、WinUI3は `Handled` を設定しない）。このため、ホイールの1段が2つの階層をスクロールすることはない。

`CoordinateHost` は、`RelayoutHost` や `FocusHost` と並んでhost rootに設定する。子孫はVisualの親の連鎖をたどって見つける。プラットフォームの変換はすべてhostが所有する。Coreとカスタムコントロールが扱うのは、左上原点でYが下向きの論理デスクトップ座標だけであり、変換に失敗すると `None` を受け取る。同じbackendの変換をContext Menuの配置と共有する。Windowの位置やタイトルバーを推定することは禁止する。

routed eventは、事前に計算した1つの経路を使うため、handlerの途中で木が変わっても現在の配送は変わらない。tunnelはrootから対象へ、directは対象だけへ、bubbleは対象からrootへ進む。`handled` は以降の通常のhandlerを止めるが、処理済みイベントの監視を明示的に選んだものは動くことがある。

## Focus

hostごとに1つのfocus trackerが、focus中の要素と、それを得た方法を示す `FocusState` を所有する。focusの変更は、対象がactiveで、フォーカス可能で、接続されていることを検証し、獲得より前に喪失を配送し、native widgetがあれば同期する。backendが第2のfocusの所有者を作ることはない。

WinUI3のnativeの獲得方法は、同期的な `GettingFocusEventArgs.FocusState` の通知から得る。`GettingFocus` は、一時的なイベントのmetadataだけを記録する。移動はまだ取り消し・転送されうるため、Coreのfocusを確定しない。`GotFocus` が移動を確認し、そのmetadataを消費し、同じCoreのownerを解決し、nativeのfocusの遷移を配送する。対応付けが見つからない場合、backendは後から読んだnativeのプロパティを、診断のための互換fallbackとしてだけ使ってよい。後から読む `UIElement.FocusState` の値が、Coreのプログラムからの要求と一致する必要はない。

nativeのfocusのcallbackは、同じowner対応表で解決する。プログラムからのnativeのfocusが起こす再入callbackは、第2の遷移を起こさず、すでに選ばれたownerへ収束しなければならない。同じ対象への要求は冪等であり、獲得方法を書き換えず、喪失・獲得の組を再び配送しない。

AppKitは、1つのイベントの中で、first responderをウィンドウ自身へ移し、すぐ同じnativeの末端へ戻すことがある（テキストフィールドがReturnで編集を終えて再開する場合）。このため、（別のviewではなく）ウィンドウへのfocus-outは、main queueの次の回に通知し、その時点で同じownerが再びfirst responderなら破棄する。別のviewへのfocus-outは同期のままである。

AppKitでは、native controlへのCoreのfocus要求が、そのnative viewをfirst responderにする（自前描画の対象は、first responderをhostへ戻す）。橋渡しは、その獲得を `Programmatic` として報告する。hostが処理するTabとShift+Tabの移動も、focusした要素に対して同じことを行う。先にCoreがfocusを動かし（`Keyboard`）、次にfirst responderが従い、橋渡しからの再入は同じ対象なので何も起こさない（[#383](https://github.com/puchinya/elwindui/issues/383)）。nativeのテキストcontrol（`TextBox`、`PasswordBox`、`TextArea`）がfirst responderの間に入力されたTabとShift+Tabは、キーイベントではなく、editorの `insertTab:`/`insertBacktab:` コマンドとして届く。controlのdelegateはそれを最も近い外側のhostへ渡し、hostはhost上のTabと同じ経路を実行する（先に `on_key_down`、処理されなければ `move_focus`、その後first responderが従う）。AppKit自身のkey-viewの巡回とtabの挿入は動かない（[#381](https://github.com/puchinya/elwindui/issues/381)）。`keyDown:` で移動キーを消費しないnative control（矢印キーを受けた `NSSlider`）は、キーをhostへbubbleさせる。Coreはこれまでどおりそれを受け取り、その後、矢印、Home/End、Page Up/Downは直接ウィンドウへ渡す。ウィンドウはそれをcontrolのコマンド（`moveRight:` など）に変える。途中の祖先hostは飛ばす。そのCoreのfocusが同じキーを再び見てはならないためである。TabはCoreのfocus移動に、Returnは既定ボタンへの転送に留まるので、どちらも二重に処理されない。

## キーボード移動

tabの順序は、activeなvisualの走査と、`is_tab_stop`、明示的な順序のmetadataから決まる。collapsedまたはinactiveな部分木は除外する。doc-hiddenの `skips_descendant_tab_stops` を持つ要素は、自身の位置を保ち、子孫を除外する（WinUIの `TabNavigation="Once"`。`CustomListView` が使う）。その子孫がfocusを持つ間、`Tab` はその要素の次へ進み、`Shift+Tab` はその要素へ移る。方向キーとショートカットの配送は、同じ参加の判定を共有する。focus自体も同じである。`FocusTracker::set_focus`（したがって、プログラム、accessibility、nativeからのすべてのfocus要求）は、WinUIの `Control.Focus` と同じく、collapsedの対象、またはcollapsedの祖先の下にある対象を拒否する。focus中の要素が後でcollapsedになった場合は、次のキーまたはテキスト入力を配送する前にfocusを解除する。このため、入力が非表示の要素に届くことはなく、`Tab` は到達可能な順序から再開する（[#350](https://github.com/puchinya/elwindui/issues/350)）。クリッピングは表示だけのもので、focusの可否を変えない。

ショートカットの登録は、mountされたhostに属する。部分木をunmountまたは非活性化すると、componentの状態を破棄せずに、そのショートカットが使えなくなる。ショートカットは、payloadなしでイベントを発生させる（`ShortcutRegistry::try_dispatch` は `()` を配送する）。WinUIの `KeyboardAccelerator` が、TappedではなくClickを起こすのと同じである。このためcodegenは、payloadを持つイベント（宣言した `fn(T)`、`on_tapped` のような共通の型付き `UIElement` イベント、引数を持つhandlerのclosure）への `#[shortcut]` を、コンパイルエラーで拒否する。最初のキー入力で、routed handlerのpayload型の検査に失敗することを防ぐためである（[#362](https://github.com/puchinya/elwindui/issues/362)）。

backend別のキー表記は、ビルド対象のOS（`target_os`）で選び、1つのビルドに1つだけ登録する。`elwindui` は対象OSごとにbackendを1つに固定するので、対象OSがコンパイルされたbackendを表す。生成コードはアプリのcrateで展開されるため、`backend-*` のfeatureを条件に使ってはならない。それは `elwindui` ではなくアプリ自身のfeatureを指す（[#443](https://github.com/puchinya/elwindui/issues/443)）。

## Accessibility

Coreが所有する意味的なaccessibility runtimeは、[`accessibility_design.md`](accessibility_design.md) と [`../../specs/accessibility_spec.md`](../../specs/accessibility_spec.md) で定める。accessibilityのfocusは、上で述べたhostごとのCoreのfocus trackerを使い、第2のfocusの所有者を作らない。意味の走査はnative widgetの階層とは独立しており、collapsed、inactive、退場中、accessibilityで非表示の部分木を直ちに除外する。backendだけの補助viewは、Coreが独立した意味を持つ要素として公開しない限り、非表示のままである。
