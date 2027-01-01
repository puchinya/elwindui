# Docking runtimeの設計

## 投影の階層

Dockingは、意図的に分けた3つの層を持つ。

```text
authored DockGroup/DockSplitPanel/DockItem tree
    -> DefaultDockDefinition + StableItemRegistry
    -> DockLayoutModel
    -> retained DockSurfaceView projection
```

宣言した木は、登録の入力としてだけmountされ続ける。`DockingControl` は、それをcollapsedのpresenterを通じて保持し、見える投影のために非公開の `DockRuntimeHost` を1つ設置する。runtime hostはメインの `DockSurfaceView` を含み、各native floating hostは別のsurfaceを含む。宣言したcontrolを、対象の探索用surfaceとして登録することはない。

## 保持する所有関係

`StableItemRegistry` は、宣言した項目IDごとに1つの `CustomTabViewItem` を保つ。差分反映は、完全な目標の所有表を計算し、構造の子を作り直す前に古いgroup・overlayの親からwrapperを切り離し、同じwrapperを目標の親へ接続する。group view、splitterの集まり、分割Gridは、宣言・生成したgroupのidentityと `SplitAddress` で保持する。metadataの更新は、ページcontentを置き換えずに、見出し・アイコン・能力の装飾を更新する。動的なページの置き換えは、この設計の範囲外である。通常のtab選択は、高速経路の前提条件を満たすとき、既存のgroupの選択の記録と束縛した値だけを更新する。group、splitter、surface、wrapper、native hostを作り直すことはない。

通常の選択が成功すると、`last_applied_model`、束縛したlayout、layoutのcallbackの順に公開し、DockingControlを含むvisual部分木は無効にしない。選択したページを表示するのに必要な局所的なlayoutは、引き続き、保持した `CustomTabView` のcontent presenterが担う。構造または供給元のlayoutの更新は、nativeの子孫を置き換えることがあり、周囲のnativeの兄弟を再描画しなければならないため、それらを含む部分木のinvalidationを保つ。

runtimeが所有するのは表示だけである。wrapper、visualの親、native windowのhandle、callback、surfaceの登録を `DockLayoutSnapshot` に直列化することはない。

Dockingには、group単位のdrag sessionも、group単位の切り離し・再dockの操作もない。非公開のgroup hostに、独立したgroupのタイトルバーはない。Dockingのdrag元は、引き続き個々の `CustomTabViewItem` のdragだけであり、1つのDocumentを、並べ替え、Center、Split、root Dock、Floatのtransactionで移動する。Bottomのcontent headerは、選択中のDocumentに対する操作だけを示す。操作以外の領域はそのDocumentの項目のdragを始めてよいが、groupのdragを始めることはない。native floating windowは、引き続き、プラットフォームが所有するタイトルのdragで移動する。Windowsでは、doc-hiddenのbackend統合hookが、サイズ変更用の枠を保ったままOSのcaptionを非表示にし、32ピクセルの独自のタイトル領域を設ける。native windowの移動は、引き続きbackendが所有し、文書のdragの調整役とは分離する。floatingの本体のviewportと、client・screenの変換は、タイトルの余白をちょうど1回だけ考慮し、Dockのsurfaceを本体ローカルに保つ。native handleがCore・DockingのAPIに入ることはない。準備段階のhost、weakなclose・boundsのcallback、closeの拒否は、既存の所有を保つ。他のbackendは、nativeの装飾を保つ。tabのcontext menuは、能力を確認した上で、閉じる、添字を指定して閉じる、float、pinの操作を、ポインタによる同等の操作と同じモデルのtransactionの境界を通じて配送する。`show_when_empty` を指定した空の宣言groupは、案内文なしでgroup hostを保ち、それ以外の空のgroupは正規化で取り除く。groupごとの `compact_tabs` は、固定した版のWinUI.Dockの `TabView` に合わせてcompactを既定とし、wrapperやページcontentを置き換えずに、保持したtab viewへ適用する。宣言groupは、等幅の見出しを明示的に要求できる。

## メインsurfaceと分割の実体化

`DockSurfaceView` は、メインのrootとsurfaceの装飾を含む、保持された非公開のrootである。N個の子を持つsnapshotの分割は、N個のpaneトラックとN-1個のsplitter controlを持つpane Gridを保持する。水平の分割は、列、1つのStar行、`column_spacing = 12` を使い、垂直の分割は、行、1つのStar列、`row_spacing = 12` を使う。12ピクセルのGridの間隔が、隣り合うpaneのboundsを分ける。pane Gridは、paneの後に、splitterごとに1つの非公開の `SplitterHost` も持つ。このhostは次のpaneのセルを取り、splitterをそのセルの先頭に配置し、直交方向の範囲を満たし、分割軸に沿って-12ピクセル平行移動する。これにより、12ピクセルの当たり領域が、paneやsplitterのトラックを追加せずに間隔を占める。トラックを解決するGridが、hostを配置する要素でもある。このため、GridのDesiredSizeが変わらず、どの祖先も再配置されない場合でも、トラックの変化は同じlayoutパスでsplitterを動かす。Gridのセルは子をトラックのサイズに制限するため、その制限は、splitterではなくhostが受ける。次のpaneが0まで閉じてもsplitterは12ピクセルを保ち、hostは分割軸のサイズを要求しない。間隔はセルの外にあるため、hostは `clip_to_bounds` を継承せずfalseに設定する。clipする祖先は、引き続き自身のboundsでclipする。splitterは、hostを対象とし、`parent_level = 1` を通じてpane Gridのサイズを変える。各splitterは、非公開の `SplitAddress`（メイン・floatingのrootと子のpath）と、隣接する境界の添字を記録する。

実体化した各splitterは、明示的な `Columns`/`Rows` の方向と `PreviousAndCurrent` の挙動を持つ `CustomGridSplitter` である。hostのattachedな行・列は、pane Gridで前後のpaneトラックを解決するための、次のトラックの配置を記録する。12ピクセルの当たり領域が間隔を占め、見える4×24または24×4のgripは中央に保つ。実体化は、Dockingのpaneのmin/maxの規則を、pane Gridの添字付きトラック制約にコピーする。間隔とsplitterのvisualが、paneのトラックや制約になることはない。splitterは、Gridの正しい定義、解決済みサイズ、制約を取得し、すべてのその場のpreview、基準から求めた累積のサイズ変更、再layout、取り消し時の復元を所有する。

Dockingの `SplitterSession` は、分割のアドレス、境界と、開始時に配置済みだった各paneの大きさだけを保持する。開始と変化量のcallbackは、Gridのトラックを変更しない。取り消しの完了は、このモデルだけのsessionを破棄する。ドラッグの途中でモデルの更新が分割を実体化し直すときは、Dockingのsessionとともに `CustomGridSplitter` のsessionも `abandon_resize` で終え、元のトラックへ戻す。ドラッグは終わり、残りの移動と解放は何もしない。成功した完了は、開始時に配置済みだった各paneの大きさに累積変化量を加え、重みの合計を保ったまま、その比を分割の重みにする。最小サイズの合計が収まる限り、再び実体化しても、ドラッグで決めた大きさになる。1度に保存する操作は1つなので、ドラッグ中に別のsplitterがキー操作を受けても始めない。累積変化量がなければ、重みを変えない。その結果を既存の再入安全な値の経路に流す。変化量をGridへ2回目に適用することはない。検証がモデルの更新を拒否した場合は、正しい状態から再び実体化する既存の挙動に従う。

## callbackと供給元の流れ

dockingのデモのダーク比較用の配色は、固定した版の参照画像とそのWinUIのcontrol strokeの資源に合わせて、ウィンドウ・メニューの空間に黒、ページの塗りに#0f0f0f、副次的な塗りに#1f1f1f、既定の線に半透明の白（alpha 18）を使う。メニューのFile/Helpのlabelは、40ピクセルの中で縦中央に置き、先頭に14ピクセルの余白を取る。fixture用のツールは、引き続き末尾側で使える。これらのデモの資源は、applicationのtheme APIやDockingの所有を変えない。

runtimeのgroupのcallbackは1回だけ設置し、weakな `DockingControl` だけをcaptureする。選択、閉じる、3つのtab dragイベントのすべてを配送する。`CustomGridSplitter` のcallbackは、Gridの変更または復元の後に、開始・変化量・完了を配送する。ポインタのしきい値、capture、Gridのサイズ変更、取り消しの状態は、引き続きカスタムコントロールが所有する。Dockingは、監視と永続化のための利用側である。

生成groupは、tab stripの位置とcompact tabの指定を、所有者の `set_on_group_created` hookから得る。runtimeは、その生成groupを最初に計画するとき、groupの最初のDocumentを渡して問い合わせ、答えを、生成したgroup idをキーとするruntime専用の対応表に保つ。対応表は、実体化したgroupとともに整理する。

生成した `layout` の更新callbackは、内部の1つの供給元適用methodに流れる。このmethodは `last_applied_model` と比較し、一時的な状態を取り消し、宣言したmetadataを付け、正規化し、再入で保留された最新の値だけを適用する。利用者による構造の変更は `ReconcilePlan` を使う。準備段階では、確定した所有に触れずに、runtimeとnativeの候補の作業をすべて求める。失敗しない確定段階で、所有の移行を1回だけ行う。束縛したプロパティはruntimeの確定後に更新し、その後で利用者のcallbackをちょうど1回呼ぶ。共有のowner単位の仕上げ処理は、owner・runtimeと公開済みのモデルがまだ同じtransactionのものである場合だけ、準備したfloating hostの同期を確定し、そうでなければ準備した資源を破棄する。この順序は、供給元の適用、最初・既定の取得、登録の更新、利用者による構造の確定で使う。古いモデルに差分反映して戻す経路も、本番のruntimeの差分反映を省く経路もない。選択だけの変更と、隣り合う分割の重みの変更の完了は、所有も構造も変えないため、保持した値・layoutの高速経路を使う。その後に生成されるプロパティの更新は、`last_applied_model` と等しいことで抑止する。

選択の高速経路の判定は、snapshotを作らない。`DockLayoutModel` は、メインとfloatingのrootを再帰的に読み、有効にする項目が閉じられておらず、auto-hideでもなく、生存中のgroupに存在することを確認する。続いて `RuntimeRealization` が、要求されたgroupの項目、保持したtabの選択中の添字、表示の所有者を確認してから、選択の記録を更新する。閉じた項目とauto-hideの項目を有効にする処理は、引き続き、一般のモデル・差分反映の経路を通る。

共有のlayout・theme更新hookは、先にモデル・layoutの処理を適用し、次に、現在のtheme Environmentの署名を、保持したruntimeが最後に使った署名と比較する。署名は、primary、secondary、tertiary、foreground、background、window-background、tint、selection、separator、placeholder、linkの `BrushStyle` の値を含む。layoutだけの更新では署名が変わらないので、`RuntimeRealization::refresh_theme` を省く。変化した署名は、保持したruntimeを更新する前に保存し、同期的な更新が同じ更新を繰り返さないようにする。署名は、最初の実体化の後に取得し、そのruntimeを破棄するときに消す。

runtimeが描くaccentの装飾は、`support::accent_brush` で解決する。Themeの `Primary` が値に解決するときはそれを、そうでなければ `core::theme::platform_accent_color()` を使う。backendは、doc-hiddenの `set_platform_accent_provider` hookを通じて、`init()` でその問い合わせを登録する（Windowsは `UISettings` のaccent、macOSはsRGBの `controlAccentColor`）。このため、nativeの型がCore・Dockingを越えることはない。問い合わせは、装飾を作るときまたは更新するときに評価する。`CustomTabViewItem` のactiveの目印も同じ規則を使う。

宣言の登録callbackは、走査のたびに、現在のすべての宣言ノードに束縛する。再入を防ぎ、古いgestureを取り消し、項目・groupのmetadataを更新し、取り除かれた宣言groupへの参照を修復し、layoutの値が実際に変わったときだけ公開する。

## dragの対象とpreview

`SurfaceRegistry` は、weakなsurfaceの参照を、非公開の `RootKind` とともに保存する（floatingの添字は確定したモデルのvectorに従い、メインのsurfaceは、決定的な探索のために最後に登録する）。boundsは、配置済みの寸法と、host visual rootまでのvisualの親の連鎖から計算する。スクリーン座標による対象の探索は、`screen_to_root` でスクリーン -> host rootに変換し、登録したsurfaceの原点を差し引いてhost root -> surfaceローカルに変換する。スクリーン座標がない場合は、drag元のsurfaceのroot相対の点だけを対象とする。解決には、描いた対象の形状を使う。4つの36ピクセルのroot端の対象には `overlay::root_target_rect`、ポインタを含む最も深いgroupの5つの羅針盤セルには `overlay::group_target_rect` を使う。描画と解決はこれらの関数を共有するので、対象は描かれた場所でちょうど解決する。どちらの上にもない点は、対象なしになる。floatingのsurfaceは、root対象の層を非表示にし（`DockTargetOverlay::set_root_targets_hidden`）、そこでの解決はroot対象を飛ばす。

`StableItemRegistry` は、宣言した各groupの `DockSize` を、split panelの直交軸の範囲を継承して記録する。`apply_planned_node` は、分割軸に沿った範囲が固定の子に `Fixed` トラックを作り（直交する分割は、すべての子が固定のとき、最大の子の範囲で固定になる）、それ以外では `Star(weight)` トラックを作り、宣言したmin/maxを `GridTrackConstraint` とする。計画したgroup hostは、分割の木を適用する前に公開するため、この検索で見つかる。splitterの完了時に `remember_fixed_tracks` が、固定の子についてGridの結果のピクセル範囲を、runtime専用の `fixed_overrides` に保存する。snapshotは重みだけを保つ。

対象の探索は、非公開の `ResolvedDockTarget` を1つ返す。移動先の `RootKind`、`DockTarget`、省略可能なgroupのキーと配置済みのgroupの矩形、計算したsurfaceローカルのpreviewの矩形、省略可能なCenterのtab挿入位置を含む。外側のDock対象は、選んだsurfaceのrootを使う。groupの対象は、そのrootに属するgroupに絞る。previewは、groupのbounds、groupの半分の分割、または、確定時の1:1のroot端の包みに一致するsurfaceの半分である。`RuntimeRealization::resolve_drop` は、ポインタが乗っているgroupも報告する。このため、解決したセルがない間も、ポインタの移動はそのgroupの羅針盤とroot対象を表示したままにする。移動ごとの更新は冪等である。preview、目印、対象の状態が変わらなければinvalidationを行わない。overlayの表示状態が切り替わるのは、surfaceのoverlayが最初に現れるときと消えるときだけであり、消すのは、ポインタが乗っているsurface以外だけである。このため、移動中のdragは、木全体のMeasureではなく、配置だけの処理になる。どのoverlay要素を表示するかは、overlayの状態が変わったときに決め、配置の中では決めない。このため、最初の表示も1回のlayoutパスで落ち着く。解決した対象がないまま解放すると、floatingの経路に従う（`can_float` による）。dropを確定するモデルのtransactionは、移動したDocumentをactiveにもする。各group viewは、すべてのtabの押下を、doc-hiddenの `CustomTabView::set_on_tab_pressed` で報告する。このため、すでに選択中のtabを押してもactiveになる。各groupのコンテナは、処理済みイベントも受け取る `on_pointer_pressed` handlerも登録し、contentが消費した押下に対して、選択中のDocumentをactiveにする。各groupのコンテナは、自身のtab viewを持つ。下部tabのgroupのcontent headerは、WinUI.Dockの `ContentOptions` のように、content枠の内側で、ページの上にあるviewのcontent領域に渡す（`CustomTabView::set_content_header`）。

`DockTargetOverlay` は、surfaceごとに、保持された2つのvisualの層を持つ。root対象の層はsurfaceの座標に留まり、4つの端の対象を所有する。group羅針盤の層は、対象のgroupの配置済みの矩形をそのsurfaceの座標に変換し、36ピクセルのglyphセル5つを持つ、124ピクセルの連結した十字をgroupの中央に置く。2つの層は、独立した見た目の状態を持つ。root Dockの対象が、同じ向きのgroupのSplitと混同されることはない。対象のセルはすべてhit testの対象外であり、解決した対象を使うのは、drag元の調整役だけである。保持したpreviewは、解決したsurfaceローカルの矩形と、activeの塗り、既定の区切り線、4ピクセルのborder・角、0.4のopacityを使う。対象の意味を計算し直すことはない。

各対象のセルは、4ピクセルの余白、既定の塗り・区切り線、active・accentの文書の輪郭を持つ。Centerは文書全体のglyphを描き、Splitは分割方向に沿った破線の中央線を加え、Dockは反対側に小さな四角を持つ半分の文書のglyphを描く。root端の対象は、端の余白を0とする。羅針盤の背景は、外側に2ピクセルの余白を持つ、角丸で線を付けた1つの連結した十字である。選択中の対象は、previewの形状で伝える。対象のセルが大きなaccentの塊になることはない。これらのvisualは、参照元のpathデータを複製せず、既存のCoreの図形から構成する。

Centerの挿入は、等幅を推定したりtab viewを差分反映したりせず、保持した `CustomTabStripPresenter` の見出しの配置を、不等幅・compactの見出しを含めて問い合わせる。ポインタがgroupのstripの中にある間は、羅針盤セルの解決より優先し、実際の中点から求めた添字と、対応する保持済みの見出しの境界を返す。drag中で隠れているtabは数えず、最も近い表示中の見出しの端を境界にする。stripの手前の余白はstripの先頭とみなし、表示中の見出しがなければ空のstripと同じく添字0を返す。目印はgroupの範囲に収める。dragの各段階（開始、移動、解放）は配置済みの矩形を読むが、入力は保留中のlayoutより先に届くことがある。たとえばdragの開始はtabを隠し、stripの配置を無効にする。このため各段階の前に、`flush_interactive_relayout` で保留中のlayoutを済ませる。保留がなければ何もしない。配置済みの矩形を読むほかの操作（pin、tabのメニューからのfloat、自動非表示paneの外側を押して閉じる操作）も同じようにする。splitterのdragとキー操作は、基準のtrackの大きさを読む `CustomGridSplitter` が開始時に済ませる。保持した2論理ピクセルの挿入目印1つを、semantic accent brushを使ってその境界に配置する。対象、preview、目印、確定は、drag中のDocumentについて同じ解決済みの添字を使う。調整役に、groupを配置するdragの経路はない。

`begin_drag` は、drag中のDocumentのtab wrapperを畳む。それが選択中のtabだった場合は、選択のcallbackを呼ばずに、viewの表示上の `selected_index` を隣に設定する。`restore_drag_hidden_tab` は、すべてのdragの終了（確定、取り消し、宣言の更新、一時状態の取り消し、破棄）で両方を元に戻す。`CustomTabView::forward_selected_item_pointer_event` は、content headerのgestureを、押下を受けた項目に保つ。このため、隣を表示していても向き先は変わらない。

`DragSession` は、確定したモデル、drag元の `RootKind`、host root座標でのdrag元groupのbounds、個々のDocumentの400 x 400のfloating windowを置くためのポインタのoffset（そのサイズの内側に制限する）、runtime専用の候補の項目配置を保持する。tabの移動が更新するのは、`DropPreview`、対象の強調、保持した挿入目印だけである。候補の所有の適用、contentの付け替え、ページの計測、モデルの差分反映は行わない。取り消し、captureの喪失、drag元の削除、供給元の適用、unmountは、すべてのsurfaceのpreview、目印、sessionを消す。

## groupの装飾とtabのサイズ

`CustomTabView` が、tab stripの計測と、保持した選択・contentの表示を所有する。compactでない見出しは、利用可能な幅を、それぞれ200ピクセルまで分け合う。compactな見出しは、同じ上限の下で、文字・contentから計測する。どちらのmodeも、同じ32ピクセルのstripと32ピクセルの項目の高さを使う。activeとポインタが乗っているときの見出しの枠はtemplateの状態である。状態の変化は保持したvisualを更新し、tabのwrapperやページを置き換えることはない。

汎用のtab viewは、中立色のcontent枠を描き、選択中の見出しをその枠につなげる。tab行は、9ピクセルの先頭baselineと、compactな見出しの後ろの末尾baselineを持つ。見出しのcontentは、先頭12ピクセル、末尾8ピクセルの余白を使う。選択と、文書をactiveにすることは分離したままである。差分反映は、`DockLayoutModel::active_item()` だけからactiveの装飾を決め、選択中のtabで代用することはない。activeな項目がない場合、選択中の見出しは通常の輪郭を保つが、activeの目印もgroupの枠も持たない。activeな `CustomTabViewItem` は、見出しの中のtitleの前に4×16の目印を持つ。その固有幅は、titleと確保した操作の枠に加えて、activeの間だけ目印の枠を含めるので、compactな文書のlabelが見えたままになる。WinUI.Dockでは、TabViewが1つのBorderBrushを共有し、`IsActive` の状態がそれをaccentに切り替える。同じように、activeなgroupは `CustomTabView::set_active_chrome` で表示する。先頭とbaselineの線、content枠、activeで選択中の見出しの輪郭が、すべてaccentになり、ページの上には何も描かない。連結したtab項目は、1つの32ピクセルの行である。30ピクセルの見出しはstripの遠い端に置き、選択中の輪郭は行全体に広がるため、輪郭の裾はstripのbaselineの線で終わる。WinUI.Dockのcontent border（`BorderThickness="1,0,1,1"`、`CornerRadius="0,0,4,4"`）と同じく、stripのbaselineが枠のstrip側の端になる。連結したcontent枠は、strip側の角を直角にして側面と遠い端だけを描き、baselineは選択中の見出しの下で途切れ、9ピクセルの先頭の線が、最初のtabの輪郭を枠の端から13ピクセル内側に置く。このため輪郭は、2本目の線を作らずに、枠の端へまっすぐ続く。

Docking固有の装飾は、`DockGroupId` をキーとする、保持したgroupの実体化に留まる。独立したgroupのタイトルやgroupのdrag面はない。Bottomのgroupでは、選択中の項目のtitleとpin・閉じる操作は、同じ選択中のページの上にある非公開のcontent header行に置く。headerは、選択中の安定した項目wrapperを参照し、既存の項目のcallbackを通じて要求を流す。操作以外の領域は、その項目だけのdragを始めてよい。下部のtab stripは、項目が複数のとき操作可能なままであり、ちょうど1つのときは畳まれてhit testの対象外になる。どちらの経路も、第2のページpresenterを作らず、項目の所有も変えない。

差分反映は、古い木を切り離す前に、保持した見出しのtitleを更新する。これにより、新しい見出しの形状が同じ場合でも、hostはcache済みの文字の命令を置き換える通知を受け取る。

## auto-hideとnative floating host

下部のcontent headerは、固定した版の水平8ピクセル、垂直6ピクセルの余白を使い、隣り合う24ピクセルの操作と、titleと操作の間の8ピクセルの間隔を持つ。titleは14ピクセルのsemiboldで、残りのトラックの中で折り返す。headerの高さは少なくとも40ピクセルで、折り返したtitleに合わせて伸びる。このため、狭いgroupでも操作が文字の上に重ならない。titleと操作は、縦中央に保つ。WinUI.Dockの `ContentOptions` と同じく、headerはdockの塗り（`DockFillDefaultBrush`）を使い、下端に沿った1ピクセルの区切り線は、groupがactiveの間も中立色のままである。

`AutoHideOverlay` は、4つの独自のstrip Grid、titleを先頭に置く側面の項目、1つのoverlay pane、サイズ変更用のgrip、pin・閉じる操作を所有する。安定したwrapperをpaneに接続するため、auto-hideが第2のページを作ることはない。どの項目を開くかは、束縛したモデルが決める。pinは `RuntimeRealization::pin_side` を使う。その項目について、最後のroot端へのdropまたはunpinが記録したruntimeの優先側を使い、なければ、groupのsurfaceローカルのboundsに対する参照元の形の規則を使う。paneのpin操作は、auto-hideのrootと側へのroot端の配置を確定し、項目をactiveにする。外側の操作による解除は所有者へ通知し、所有者は `with_auto_hide_dismissed` を確定する（項目を閉じ、activeな項目がその項目だった場合は解除する）。優先側はruntime専用であり、runtimeとともに消える。

stripの項目は、titleからサイズを決める。titleは、非公開のlabelが通常のlayout中に1回計測し、回転前のtitleの矩形も保つ。Left/Rightでは回転し、Top/Bottomでは水平のままで、項目の間隔は16ピクセルとし、4ピクセルの区切りの目印を保つ。目印は、hoverまたは押下のときだけ、titleとともにaccentになる。開いた・activeの状態は、項目の色を変えない。paneは、直交軸で利用可能な中央領域を満たし、runtimeの範囲がない場合は、その軸の3分の1から始まる。paneの大きさは `DockSurfaceView` が自身のArrangeで、確定した面の大きさから決める。このため、最初のlayoutの前に開いた状態を復元しても、windowの大きさが変わっても、paneは面に合う。サイズ変更はpaneの端に局所的であり（Right/Bottomでは反転する）、利用可能な中央のcontentを残すように制限され、その項目と軸の一時的な範囲を更新する。

`RuntimeRealization` は、auto-hideの範囲のcacheを所有する。`DockItemId` をキーとし、幅と高さを別の値で持つため、側が変わっても、範囲を別の軸として解釈し直すことはない。各surfaceのoverlayは、所有者を保持せずに、同じ共有cacheを読み書きする。最初に開いたときの範囲と、サイズ変更の完了で決まった範囲を記憶する。サイズ変更の途中でモデルが更新されても、同じ項目が同じ側に開いたままなら、変更は続く。surfaceの大きさに合わせて狭めた表示中の範囲は記憶しないので、surfaceが元の大きさに戻れば範囲も戻る。surfaceが小さく、3分の1の範囲さえ収まらない間に最初に開いた場合も記憶せず、収まる大きさになったときの3分の1を最初の範囲とする。gripを動かさずに離したとき、元の位置に戻して離したとき、上限まで狭められたpaneをさらに広げようとしたときは、記憶した範囲を変えない。通常のモデルの更新、閉じて開き直す操作、pin・unpinは、これらの範囲を保つ。所有者のruntimeの初期化・破棄は消去する。範囲が `DockLayoutSnapshot` やV2の永続化に入ることはない。外側での解除は、共通のsurface rootが監視し、下のcontentに届く前に、解除を起こした押下を消費する。Escapeは、既存のrouted inputの経路だけで処理する。40ピクセルのpane headerが、Documentのtitleとpin・閉じる操作を所有する。操作以外の領域は、その開いたDocumentだけのdragを始めてよい。ページのwrapperは、その下で安定したままである。

`SurfaceRuntime` は、メインのrootと各floating rootについて、1つのsurface、auto-hideの制御、previewの制御、対象の集合、1つの挿入目印を保持する。surfaceのメインrootは、保持した3x3のhost Gridの中央のセルに置く。その端のトラックは、見えているstripの範囲と等しい。このためstripは、contentを覆わずにlayoutの領域を確保する。`FloatingHostRegistry` は、モデルのfloating rootの位置を、AppKitとWinUI3のnative windowに対応付ける。adapterは、content、論理bounds、表示、activation、close、nativeのcloseの横取りのための、非公開の `FloatingWindowHost` contractを実装する。nativeの移動・サイズ変更の通知は、同じ供給元・プロパティのtransactionの経路を通じて、モデルのfloating boundsを更新する。新しいhostは、準備 -> runtimeの確定 -> 所有者のモデル・プロパティの確定 -> callback -> registryの同期 -> 表示、の順に従う。このため、準備に失敗しても、確定済みのwrapperの所有を変える必要はない。GTKには、意図的にadapterがない。nativeのclose handlerは、weakなDockingの状態と、安定した非公開の `FloatingHostId` だけをcaptureする。所有者の破棄は、すべてのhostを閉じる前にhandlerを解除する。
