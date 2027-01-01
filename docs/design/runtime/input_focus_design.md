# 入力とfocusの設計

関連仕様: [`../../specs/ui_spec.md`](../../specs/ui_spec.md)。

## 入力の経路

backendは、ポインタとキーボードのmessageを、backendに依存しないイベント引数へ正規化する。hit testingは、配置済みで表示中のactiveなrootから始め、visualの子を描画順の逆にたどる。layoutが保留中の要素には当たる矩形がない。このため `PointerDispatcher` は、取り消し以外のイベントで、hit testの前に `flush_interactive_relayout` を呼び、保留中のlayoutを済ませる。保留がなければ何もしない。AppKitでは、大きさが安定せず前回の更新が計測をあきらめたnative controlの無効化だけが残っている場合と、描画だけの無効化が残っている場合も、保留に数えない。どちらも配置を変えない。NativeControlのmessageは、先に対応するElwindUIのownerを解決する。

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

### 入れ子のhostとfocus

nativeの `TabView` のページとnativeの `ScrollView` のcontentは、自身のfocus trackerを持つ入れ子の `TreeHost` にある。trackerはhostごとのまま統合せず、Coreが1つのWindowの木としてつなぐ（[#342](https://github.com/puchinya/elwindui/issues/342)）。

つなぎ目はCoreが持つ。backendは、入れ子のcontentのrootと所有するcontrolの組を、content・ownerの設定、差し替え、退役のたびにCoreへ登録・解除する。Coreは、ownerからcontentのroot、rootからownerの両方向をweakに保持する。この登録はfocusだけに使い、logical parentとEnvironmentの継承は変えない。hostの能力は、rootに設定済みの `FocusHost` から得る。`FocusHost` は次のものを追加で提供する。

- hostがactiveかどうか。
- そのhostのfocus tracker。
- キーボード移動の後にnativeのfocusを対象へ合わせ、対象を表示範囲へ入れる処理。

**一意性:** `FocusTracker::set_focus` は、対象から最も外側のhostまでたどり、そこからつながるすべてのhost（inactiveを含む）のtrackerを調べ、対象のhost以外が持つfocusを先に解除する。Window単位の「現在のfocus」は別に保存しない。hostのつなぎ替えで古くなる状態を作らないためである。喪失のhandlerが新しいfocusを要求した場合はその要求が勝ち、元の `set_focus` は対象を設定せず `false` を返す。nativeのfocusを先に動かすhostは、その同期の間に別の要素がCoreのfocusを得た場合、続けて対象を設定しない。喪失のhandlerが元の要素へfocusを戻した場合も含めるため、前後の要素の比較ではなく、獲得のたびに進む番号で判定する（`FocusWatch`）。木の走査中とtrackerの借用中には、handlerを呼ばない。

**到達可能性:** focusの可否は、visualの祖先に加えて、すべての入れ子のhostがactiveであることと、各ownerとその祖先が参加していることを要求する。

**非活性化:** 非活性化されるhost、またはその中にさらに入れ子になったhost（ページ内の `ScrollView` など）がfocusを持つ場合、Coreのfocusはownerへ移る（ownerがfocusを受け取れなければ解除する）。first responderまたはXAMLのfocusも、非表示になるhostに残さず、ownerまたはownerを含むhostへ移す。残すと、次のキーがどのhostにも届かないためである。退役で所有側も外れる場合は、解除だけを行う。部分木のunmountと退場によるfocusの解除も、その部分木の要素が所有する入れ子のhostまで対象にする。

**AppKit:** nativeのcontrolがfirst responderになることを拒否した場合（キーボードナビゲーションがOFFのときの `NSSlider` や `NSTabView`）は、対象のhostをfirst responderにする。移動元のhostに残すと、次のキーが移動元へ届くためである。Coreのfocusは対象のままである。クリックは、クリックされたhostをfirst responderにする。その結果Coreのfocusが別のhostの要素に残った場合（focusを受け取らない場所のクリック）は、first responderをその要素のhostへ戻す。同じhostの中のクリックと同じく、focusを保ったままキーを届けるためである。自身がfirst responderになるnativeのcontrolには戻さない。クリックで編集が終わり、喪失が後のターンで届くためである。非表示になった要素にfocusが残っている場合は、戻さずに解除する（[#454](https://github.com/puchinya/elwindui/issues/454)）。

**WinUI 3:** `KeyDown`、`GettingFocus`、`GotFocus`、`LostFocus` は、入れ子のhostの中から外側のhostの要素へbubbleする。

- 修飾キーなし、またはShiftだけのTabの `KeyDown` は、最も内側のhostがCoreへ渡した後に必ず `Handled` にする。外側のhostのCoreとXAML自身のTab移動が、同じキーで再び動くことを防ぐためである。他のキーは `Handled` にしない。
- nativeのfocusの橋渡しは、`OriginalSource` からXAMLの木をさかのぼり、自身の要素より先に別の `TreeHost` のCanvasへ達した場合、その通知を無視し、記録した獲得方法も捨てる。無視しないと、ページ内のcontrolの獲得や喪失が、外側の `TabView` のものとして扱われる。
- XAMLは `GotFocus` と `LostFocus` をfocusの移動より後に発生させる。通知元が現在focusを持つかを確かめ、持たない要素の獲得と、持つ要素の喪失は、過ぎた状態の通知として無視する。
- Coreが処理した押下は `Handled` にするので、XAMLはfocusを動かさない。押下の後にCoreのfocusがそのhostの自前描画の要素にあり、CanvasがXAMLのfocusを持たない場合は、Canvasへ移す。
- 自前描画の対象へのfocusでは、対象のhostのCanvasにXAMLのfocusを移す。キーボード移動では `FocusState.Keyboard` を使う。

採用しなかった案は次のとおり。

- **1つのtrackerをWindow内で共有する案:** 入れ子のhostはownerのWindowへの接続より先に作られ、後から移ることもある。接続のたびにtrackerを差し替え、既存の橋渡しが持つ参照も更新する必要がある。
- **accessibilityの `hosted_anchor` を使う案:** snapshotの直前の再構築に依存し、意味ノードを持たない部分木も除外するため、focusの到達可能性と一致しない。
- **入れ子のcontentを `visual_children` に含める案:** 描画、layout、hit testing、unmountまで外側のhostが扱うことになる。

## キーボード移動

tabの順序は、Window内のhostを再帰的に連結した1つの列である。まずhostごとに、tab stopと、activeな入れ子のcontentを持つownerを集め、`focus_order`、次に行きがけ順で並べる。次に、各ownerの位置を「owner自身（tab stopの場合）、続けて入れ子のhostの列」に置き換える。並べ替えを展開より先に行うので、内側の `focus_order` は外側へ影響しない。列はTabのたびに最も外側のhostから計算し直し、cacheしない。focus trapがある場合は、キーを受けたhostから外側へたどって最初に見つかったtrapの範囲を列とする。

移動の起点は、Window内のいずれかのhostでfocus中の要素である。どのhostにもfocusがない場合は、キーを受けたのが最も外側のhostなら列の端から、入れ子のhostならそのhostのまとまりの先頭の境界から始める（`Tab` はまとまりの最初、`Shift+Tab` はまとまりの直前）。移動させるのは、修飾キーなしまたはShiftだけのTabに限る。Ctrl、Alt、Commandを伴うTabはfocusを動かさず、ショートカットに残す。

Coreは、対象のfocusを確定した後、対象のhostへ通知する。hostは、nativeのfocusを対象に合わせ、続けて対象を表示範囲へ入れる。`on_key_down` のhandlerが `focus()` で移した場合はこの通知を行わず、通常のプログラムからの経路に任せる。

`tab_order` の走査では、collapsedまたはinactiveな部分木を除外する。doc-hiddenの `skips_descendant_tab_stops` を持つ要素は、自身の位置を保ち、子孫と、自身または子孫が所有する入れ子のcontentを除外する（WinUIの `TabNavigation="Once"`。`CustomListView` が使う）。その子孫がfocusを持つ間、`Tab` はその要素の次へ進み、`Shift+Tab` はその要素へ移る。方向キーとショートカットの配送は、同じ参加の判定を共有する。focus自体も同じである。`FocusTracker::set_focus`（したがって、プログラム、accessibility、nativeからのすべてのfocus要求）は、WinUIの `Control.Focus` と同じく、collapsedの対象、またはcollapsedの祖先の下にある対象を拒否する。focus中の要素が後でcollapsedになった場合は、次のキーまたはテキスト入力を配送する前に、Window内のすべてのhostを調べてfocusを解除する。このため、入力が非表示の要素に届くことはなく、`Tab` は到達可能な順序から再開する（[#350](https://github.com/puchinya/elwindui/issues/350)）。クリッピングは表示だけのもので、focusの可否を変えない。

### 移動先を表示範囲へ入れる

スクロール量の計算は、Coreの純粋な関数が持つ。表示範囲と対象の矩形、有効な軸から、対象の全体が見える最小の移動量を返す。対象が表示範囲より大きい軸では、先頭の端を合わせる。計算の前に、保留中のlayoutを完了させる。対象の矩形は、accessibilityのboundsと同じ、変換を適用したroot相対の矩形である。

- **AppKit:** 対象のhostから外側へ順に、hostをdocument viewとして持つ `NSScrollView` のclip viewを動かし、矩形を外側のhostの座標へ変換して続ける。`scrollRectToVisible:` は、最も近いclip viewだけを動かし、表示範囲より大きい矩形での位置も保証しないため使わない。
- **外側へ渡す矩形:** 両backendとも、内側の表示範囲に切り詰めた矩形を渡す（Coreの `visible_part`）。対象が範囲の外に残る場合は、最も近い端の空の矩形とする。
- **WinUI 3:** `ScrollView` のpeerは `ScrollViewer.BringIntoViewOnFocusChange` を無効にし、XAML標準のfocus連動スクロールを使わない。標準の動作は、自前描画の対象をCanvas全体とみなし、Tab以外のfocus移動でもスクロールするためである。対象のhostのCanvasから外側へ順に、`ScrollViewer` ごとに `TransformToVisual` で矩形を変換し、`ChangeView` をanimationなしで呼ぶ。`ChangeView` は次のlayoutで適用されるので、外側へ渡す矩形は移動後の位置を計算で求める。

### ショートカット

ショートカットの登録は、mountされたhostに属する。部分木をunmountまたは非活性化すると、componentの状態を破棄せずに、そのショートカットが使えなくなる。ショートカットは、payloadなしでイベントを発生させる（`ShortcutRegistry::try_dispatch` は `()` を配送する）。WinUIの `KeyboardAccelerator` が、TappedではなくClickを起こすのと同じである。このためcodegenは、payloadを持つイベント（宣言した `fn(T)`、`on_tapped` のような共通の型付き `UIElement` イベント、引数を持つhandlerのclosure）への `#[shortcut]` を、コンパイルエラーで拒否する。最初のキー入力で、routed handlerのpayload型の検査に失敗することを防ぐためである（[#362](https://github.com/puchinya/elwindui/issues/362)）。

backend別のキー表記は、ビルド対象のOS（`target_os`）で選び、1つのビルドに1つだけ登録する。`elwindui` は対象OSごとにbackendを1つに固定するので、対象OSがコンパイルされたbackendを表す。生成コードはアプリのcrateで展開されるため、`backend-*` のfeatureを条件に使ってはならない。それは `elwindui` ではなくアプリ自身のfeatureを指す（[#443](https://github.com/puchinya/elwindui/issues/443)）。

## Accessibility

Coreが所有する意味的なaccessibility runtimeは、[`accessibility_design.md`](accessibility_design.md) と [`../../specs/accessibility_spec.md`](../../specs/accessibility_spec.md) で定める。accessibilityのfocusは、上で述べたhostごとのCoreのfocus trackerを使い、第2のfocusの所有者を作らない。意味の走査はnative widgetの階層とは独立しており、collapsed、inactive、退場中、accessibilityで非表示の部分木を直ちに除外する。backendだけの補助viewは、Coreが独立した意味を持つ要素として公開しない限り、非表示のままである。
