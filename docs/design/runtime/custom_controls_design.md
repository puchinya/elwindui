# カスタムコントロールのruntimeの設計

`elwindui-custom-controls` は、Dockingの前提となるcomponent層である。Coreの木、lifecycle、プロパティ、layout、描画木、routed eventの仕組みを使う。第2の監視の仕組みも、backend固有のコードも持たない。

## templateを持つcomponentの構成

`CustomTabView` と `CustomGridSplitter` は `#[component(inherits = Control)]` のcontrolである。`CustomTabViewItem` は `#[component(inherits = ContentControl)]` である。宣言した `template: template_view! { ... }` が既定の視覚の合成であり、通常の `view!` と共通のview文法を使う。標準の `Grid`、`HorizontalLayout`、`Rectangle`、`TextBlock`、`IconSourceElement` のノードが装飾を構成する。これらのcontrolも、その非公開presenterも、`RenderContext` で装飾を描くために `render()` を実装することはない。

`CustomTabViewItem` は、継承した `ContentControl::content` を、唯一の論理的なページcontentのプロパティとして保つ。宣言した `template_view!` は見出しの表示だけを担い、Controlのtemplate rootの経路で設置する。継承した `#[content(content)]` の宛先を置き換えず、第2のcontentプロパティも導入しない。このため、template rootと、継承した論理contentの枠は、別々の所有の経路のままである。

生成したclass宣言は、component自身の `#[prop]` フィールドと `#[content]` の指定を、crateをまたぐclass形状macroへ転送する。これはmetadataの受け渡しだけである。`#[computed]`、`#[state]`、environmentのフィールドを通常の書き込み可能なプロパティとして公開せず、実行時のプロパティregistryも導入しない。生成したcomponentのsetterは、所有するRustのフィールド型を保つ。形状のmetadataは、その変換の境界を、手書きの組み込みcontrolが借用した文字列を受け取るsetterとは別に示す。

`elwindui-custom-controls` の各 `#[component]` は、それぞれのソースファイルで管理する。`lib.rs` は公開の窓口でありmodule rootである。`types.rs` は、公開する共有の値・イベントの型と、その公開別名だけを含む。componentとpresenterの非公開の状態は、それを使う実装ファイルが所有する。`custom_tab_view.rs` はtabのgestureの状態と項目のポインタイベントを、`custom_tab_content_presenter.rs` は `ContentEntry` を、`custom_grid_splitter.rs` は非公開のサイズ変更sessionを所有する。これらの実装moduleは非公開のままであり、状態の型はcrate rootのAPIではない。窓口は、moduleのワイルドカードを再exportせず、公開する `types.rs` の名前を明示的に列挙する。componentでない横断的な実装の補助は `support.rs` に限る。

汎用のtab viewは40ピクセルのstrip行（8ピクセルの外側の余白と32ピクセルの項目）を使い、Dockingは連結した32ピクセルの表示を使う。doc-hiddenの `set_on_tab_pressed` 統合hookは、選択を変えない選択中の見出しへの押下も含めて、見出しの左ボタンの押下をすべて報告する。doc-hiddenの `CustomTabView::set_connected_chrome` 統合setter 1つが、DSLのプロパティを公開せず、Dockingにも依存せずに、保持したstripと項目へ表示方法を伝える。汎用のhostへ移した項目は、この状態を元に戻す。表示方法は寸法と描画を変えるが、ページの所有、callbackの権限、選択のinvalidationは変えない。通常の汎用の幅は100〜240ピクセル、閉じる操作は32×24である。連結表示の幅は、最大200ピクセルを保つ。見出しの輪郭は、nativeのXAML pathの複製ではなく、独自に構築したベクター形状である。WinUI TabViewの `TabGeometry` と同じく、stripが見出しの幅を決めるたびに輪郭を作り直し、標準の `Path` 2つ（塗りと線）で描く（Issue #456）。`Path.stretch` は角と裾を歪めるので使わない。輪郭は選択中の見出しだけ、stripのMeasureの中で合わせ、直後にその見出しを計測し直す。このときの変更は `update_during_layout` で包み、hostへ次のlayoutを要求しない。要求すると、幅が変わるたびにlayoutが2回走るためである。見出しの大きさを変えない選択ではstripの計測結果を再利用するので、選択の反映時に最後の幅へ合わせる。角2つ分より狭い見出しでは角を小さくし、両側の線も入らない幅では輪郭を描かず基線も開かない。輪郭を部品に分けないので、端数ピクセルの位置でも内部に継ぎ目が見えない。`Path` を包む非公開の `SelectedTabOutline` は、WinUIの `Canvas` と同じく子を本来のサイズで配置し、自身のDesiredSizeは0を返す。輪郭は見出しの幅から作るので、その幅が固有幅の計測に戻ってはならないためである。汎用のstripのhostは、8ピクセルの先頭の余白から始める。等幅の見出しの幅は整数ピクセルに切り捨て、compactな見出しの幅は整数ピクセルに切り上げて、輪郭と基線が接する位置を画素に合わせる。汎用のstripは、末尾の見出しの裾のために4ピクセルを確保してから幅を配分し、はみ出しを判断する。汎用の各見出しは、両側に4ピクセルずつ広く配置する。このはみ出しが、選択中の輪郭の裾を論理的な端の外まで運ぶ。見出しの余白、hoverの塗り、固有幅、挿入の境界は、これを差し引くので、contentと挿入の形状は論理的な位置を保つ。隣り合う見出しの4ピクセルの重なりでは、後の見出しがポインタ入力を受け取る。2つの表示方法は、それぞれの半径と継ぎ目の寸法を保つ。Dockingは、安定した各項目に、文書のpin用のweakなcallbackを設定する。汎用のhostはその操作を非表示にする。閉じる・pinの入力は、tabのgestureの経路より前に消費する。applicationのforegroundのEnvironmentの変化は、項目を置き換えたり古い色を残したりせず、componentの通知を通じてライト・ダークの配色を選ぶ。applicationのforegroundが具体的な色の場合は、その明るさで配色を決める。プラットフォーム既定のforegroundの場合は `core::theme::platform_prefers_dark()` に従い、それを提供するbackendがない場合だけ、text backendの既定のforegroundへ切り替える。閉じる・追加・pinのglyphは、text backendの固定の既定色ではなく、配色の具体的な文字色で描く（Issue #347）。Dockingのruntimeの装飾は、両方の判断を共有する。ライト・ダークの規則は `chrome_palette_is_dark()` を、glyphの色はforegroundなしの `chrome_icon` / `repaint_chrome_icon` を通じて使う（Issue #398）。明示的な `CustomTabView::refresh_theme` は、view自身の配色、すべての項目とその閉じる・pinボタン、追加ボタンを再評価する。このため、foregroundのstyleが変わらなくても、更新時にプラットフォームの外観の変化が反映される。collapsedの表示部分木は、計測していない子孫に寸法がないというだけでは、計測済みのstripのパスを無効にしない。表示状態にすると、通常の表示状態のsetterを通じて、引き続き計測を無効にする。stripが表示されているとき、content枠は、連結（Docking）でも汎用でもstrip側が開いている。WinUI.Dockのcontent border（`BorderThickness="1,0,1,1"`、`CornerRadius="0,0,4,4"`）と同じく、stripのbaselineの線がその端になる。非公開の `Image` 派生の `OpenContentFrame` が、側面と遠い端を、strip側の角を直角にして描く。連結では線だけをページの上に、汎用では塗りも含めてページの背後に描く。そのベクターの輪郭は、サイズ、側、線と塗りのbrushが変わったときだけ描画中に作り直し、themeが変わったときは `#[environment(separator)]` フィールドが記録し直す。collapsedのstripは、閉じた角丸の枠を保つ。Dockingは、doc-hiddenの `set_active_chrome` でactiveなgroupを示す。これは、連結したstripの線と両方の枠をaccentに切り替える。またdoc-hiddenの `set_content_header` で、content headerを、枠の内側でページの上にあるcontent領域のAuto行に置く。content presenterは、選択中のidentityに加えて、最後に配置したcontentのサイズを保持する。同じ選択のままviewportやstyleが変わると、選択中のページを1回だけ再配置し、変化のない非表示のページは再訪問しない。選択だけの更新は、引き続き以前と現在のページだけを配置する。同じサイズのときの省略は、選択中のページで参加しているvisual部分木全体の配置が有効であることも条件とする。splitterの確定後に無効になった部分木は、最終サイズが最後のpreviewと同じでも、再び配置しなければならない。

連結したtab viewのtemplateは、32ピクセルのstrip行とcontent行を持つ `Grid` である。既定のtab titleのtemplateは、固定した版のWinUI TabViewの見出しの資源に合わせて、12ピクセルのfontを使う。ページの文字と下部のcontent headerの文字は、それぞれ独立に継承したstyleを保つ。宣言的なcontentフィールドは、正確に `#[content(children)] children: Vec<Rc<CustomTabViewItem>>` である。非公開の `CustomTabStripPresenter` は、順序付きの項目controlを所有する `HorizontalLayout` である。自身の宣言したrootを持たないため、lifecycleだけの通常の `body: view!` を保つ。stripのhostは、先頭baseline区間の列を、幅が限られた1つのstarトラックの隣に置く。baselineの線はpresenterだけが所有する。Arrangeで、選択中の見出しの両裾の外側に2区間を置き、先頭の区間はhostの先頭の列まで伸ばす。線は半透明なので、輪郭とは重ねない。選択中の見出しが見えないときは1本の連続した線にする。presenterはもう1つ、選択中の見出しとcontentの境界をまたぐ2ピクセルの帯を、汎用・連結とも選択中の見出しの塗りの色で、ページの下に敷く。両方の塗りが端数ピクセルで終わるとき、背後の色が細い線として見えるためである。帯は、線の下で明るく見えないように裾の部分を除く。スクロールで切れた側には裾がないので、見えている端まで敷く。これらの線と帯は項目一覧、挿入位置、accessibility、ポインタ入力に含まれない。presenter自身はclipせず、見出しは `TabStripViewport` が、それ以外は `CustomTabView` がclipする。presenterは、有限の幅の中で見出しを計測・配置する。これにより、compactでない見出しは等幅を保ち、空のstripは全体の当たり領域を保ち、compactな見出しの後ろにbaselineが続く。非公開の `CustomTabContentPresenter` は、現在のすべての項目のcontentの視覚的な表示を所有し、角丸の枠は、外側のborderと、選択中のtabの上の輪郭を合成する。Topは `Fixed(32)`、`Star(1)` の順、Bottomは `Star(1)`、`Fixed(32)` の順に使う。ただし、項目がちょうど1つで追加ボタンのないBottomのviewは、strip行に `Fixed(0)` を使う。presenterのattachedな `Grid::row` の値は同時に更新するため、そのstripが畳まれると、選択中のcontentが利用可能な矩形全体を占める。

追加ボタン（Issue #334）は、`Add` の装飾glyphを持つ非公開の `CustomTabCloseButton` である。strip presenterは、`show_add_button` がtrueの間だけ、それを最後のvisualの子として保つ。これはtabではない。presenterの項目一覧、content presenter、選択、drag、挿入位置に含まれることはない。MeasureとArrangeは、見出しが残りを分け合う前に、その間隔と枠の幅をstripから差し引き、最後の見出しの論理的な端の後に配置する。論理的な親は所有する `CustomTabView` なので、visualの子である間、templateのaccessibilityの走査がそれを公開する（`add_button_label` を名前とするButtonで、Activateは同じ要求へ転送する）。非表示のボタンはvisualの子ではなく、公開もされない。

見出しの項目も同じ規則に従う（Issue #359）。stripは、各 `CustomTabViewItem` を自身のvisualの子として追加するため、stripが項目の論理的な親になる。その後 `reconcile_items` が、すべての項目を所有する `CustomTabView` の下へ付け直す（`adopt_items`）。これにより、templateのaccessibilityの走査は項目を見つけ、その論理的な辺を通じて選択中のページのcontentを見つける。Environmentの解決とrouted eventはvisualの親に従うため、変わらない。項目は自身の `Tab` の意味（見出し、選択状態、`select_index` を呼ぶowner callbackを通じたActivate/Select）を提供する。`sync_close_button` は、項目を閉じるボタンの論理的な親とする。ボタンは「Close <header>」という名前のButtonの意味を持ち（同期のたびに再評価するため、見出しを編集すると名前も変わる）、Activateは現在のcloseのcallbackを実行する。非表示の閉じる枠は `accessibility_hidden` である。選択されていないページは、Coreのtemplateの走査がcollapsedのwrapperの下へ降りないため、snapshotに含まれない。追加ボタンの状態が変わらなければ、stripの計測を無効にしない。クリックは、presenterを通じて `CustomTabView` の追加callbackへ転送され、そこでは通知だけを行う。`on_add_request` と `on_close_request` のイベントフィールドはcomponentのclass形状でexportする（格納領域は生成しない）。このため、他のcrateの `view!` の呼び出し側は、それらを `set_on_add_request`/`set_on_close_request` に接続する。

strip presenterは、各パスの項目の幅を、そのパスで利用可能な幅または最終的な幅から求め、結果を子の `measure`/`arrange` に渡す。layout中に、項目の `min_width` や `max_width` という永続的なプロパティへ書き込むことはない。これらのsetterは計測を無効にし、一時的な親の制約から求めた値は、保持した木が有限と無限の計測を行き来するときに循環しうるためである。

stripは、WinUI TabViewの幅の規則に従う（Issue #288）。見出しを、収めるために縮めることはない。見出しは、非公開のclip用viewport（`TabStripViewport`）のVisualの子であり、そのMeasureとArrangeがstripの見出しのlayoutになる。Measureは、表示中の各見出しを、Arrangeが与えるのと同じ制約で1回計測する。折りたたまれた見出しも計測して大きさを0にし、再び表示したときの変化がstripに届くようにする。項目の `width` にDesiredSizeと同じ値を明示したときは大きさが変わらないので、項目のMeasureがviewportの計測を無効にして伝える。compactな見出しは固定の上限（連結は200ピクセル、汎用は240）に対して、等幅の見出しはその等幅で計測する（連結: 200を上限とする均等な割り当て、汎用: `clamp(floor(width / count), 100, 240)`）。見出しの幅は、そのDesiredSizeになる。このため、見出しの変化はCoreのDesiredSizeの通知を通じてstripに届き、固有幅のcacheは持たない。Arrangeが計測することはなく、その幅で見出しを左から右へ配置する。連結したstripは、WinUI.Dockのtemplate（ScrollViewerなし）と同じく、contentの全幅を報告し、所有するtab viewがはみ出しをclipする。汎用のstripは、はみ出しを、実際に割り当てられた幅からArrangeで判断する（WinUIは、items presenterの配置後のサイズからボタンを更新する）。このため、MeasureとArrangeの幅が違っても、スクロールできないまま見出しが取り残されることはない。はみ出している間は、2つのスクロールボタンを表示し、その間にviewportを配置する。viewportは、`[0, content − viewport]` に保つスクロールoffsetだけずらす。Measureがボタンを切り替えることはない。端に達したボタンは、WinUIの `IsEnabled(false)` と同じく無効にする（ポインタ入力とActivateを無視し、accessibilityは `disabled`、薄く描く）。スクロールは配置だけを変える（viewportの `invalidate_arrange`）。選択中の見出しは、選択、項目の一覧、strip幅、viewport幅、いずれかの見出しの幅が変わったときに、Arrangeで表示範囲へ入れる（WinUIの `OnItemsPresenterSizeChanged`）。幅は見出しごとに前回の配置と比べる。合計や選択中の見出しの位置だけでは、複数の見出しが同時に変わって同じ値になる場合を見落とす（Issue #371）。合計が同じ場合はviewportもstripも大きさが変わらず、stripのArrangeが省かれるため、見出しのMeasureがstripの配置を無効にする。折りたたまれた選択中の見出しには合わせない。Arrangeの中でのこの移動は、直後にviewportを配置するので、hostに次のlayoutを要求しない。スクロールボタンの表示・非表示か有効・無効が変わったときだけは、ボタンを反映するために要求する。基線の切れ目も同じArrangeで動く。幅のmodeまたは装飾の変化は、stripの計測に加えてviewportの計測も無効にする。viewportの見出しの計測が、それらをstripから読むためである。見出しのhit testingと挿入点は、viewportのoffsetと見出し自身のoffsetの和を使う。各見出しは、固定の端の余白の間に、Starのtitle列とAutoの目印・アイコン・操作列を持つGridを使う。これによりArrangeは、水平に積んだ無制限の幅を残さず、titleを残りのtab幅に制約する。見出しのboundsは装飾もclipするので、labelと操作の枠が隣のtabの上に描かれることはない。

## CustomGridSplitterのtransactionの所有

splitterの入力によってGridをその場で変更するのは、`CustomGridSplitter` だけである。transactionの開始時に、`parent_level` に従ってvisualの親の連鎖をたどり、対象のサイズ変更用Gridを解決し、対象のattachedな `Grid::row` または `Grid::column` から配置を読む。通常、サイズ変更用Gridは対象のvisualの親のGridである。Dockingの全幅のsplitterのoverlayは、pane Gridへのweak参照を与える。これにより、重ねて置いた当たり領域が、分割トラックを所有するGridの寿命を延ばさずに、そのGridのサイズを変えられる。splitterは、そのGridから、対象軸の定義、Gridが所有する制約、解決済みの正しいサイズをそのまま記録する。方向、挙動、添字、有効な増分は、非公開のsessionの中で固定する。

ポインタの移動では、最初の押下からの累積した軸方向の変化量を1つ計算し、有効なdrag増分に切り捨て、基準となる2つの実サイズとその有効なmin/maxで制限し、基準の定義から完全なpreviewを求める。純粋な定義の変換は、すべてのStarトラックの基準の解決済みサイズを重みの基準に使うことで、Star/Starの意味を保つ。有効なpreviewは、変化量のcallbackを呼ぶ前に、定義を更新し、Gridを無効にし、既存の対話的な再layoutの経路を使う。このため、callbackは通知であり、previewの所有者にはならない。

取り消しは、sessionを消してから元の定義をそのまま復元し、Gridを再layoutし、取り消しの完了を1回発行する。解放は、必要なら最後の累積位置を適用し、sessionを消し、previewを残し、取り消しでない完了を1回発行する。遅れて届いた解放や取り消しは何もしない。キーボードの矢印は、ポインタの位置なしで、1つの不可分なtransactionの中で同じ純粋な変換を呼ぶ。ポインタのsessionが有効な間は、キーボードによるサイズ変更を抑止する。routed handlerとcallbackのclosureはweakなownerを使い、sessionとGridの可変借用は通知の前に解放する。

splitterの外観も、通常のtemplateのvisualから構成する。中央のgripは、行のサイズ変更では24×4、列のサイズ変更では4×24の論理ピクセルであり、controlは当たり領域を満たす。Dockingは、12ピクセルの `Grid` の行・列の間隔に、12ピクセルの当たり領域を置く。次のpaneのトラックに置き、分割軸に沿って-12ピクセル平行移動する。splitter用の追加のトラックはなく、間隔は隣り合うpaneのboundsの間に残る。`Auto` は、明示的な方向が選ばれるまで、中央の6×6のgripを保つ。templateは、gripの下に全面の状態背景（角4ピクセル）を持つ、1セルのStarのGridであり、WinUI 3 CommunityToolkit Sizersの `GridSplitter` に従う。背景は、静止時は透明、ポインタが乗っているときまたはfocus時はsubtle secondaryの塗り、押下中はsubtle tertiaryの塗りを使い、gripはcontrol strongの塗りを保つ。ライト・ダークの値は、カスタムtabの配色と同じく、その時点のforegroundから得る。`measure_override` はgripの希望サイズを報告するため、背景がsplitterの自然サイズを膨らませることはない。これらの見た目の状態は、非公開のcomponentの状態であり、サイズ変更のtransactionや公開APIを変えない。backendのカーソル、nativeのGridSplitterのwrapper、VisualStateManagerは使わない。

## visualの所有と差分反映

`CustomTabView` は、順序付きの `Rc<CustomTabViewItem>` の一覧を強参照で所有する。strip presenterは、項目controlを作り直さずに接続する。項目のcontentの論理的な所有者は、引き続き `CustomTabViewItem` である。content presenterは、現在の各contentのvisualをちょうど1回接続し、選択が変わる間も接続したままにする。`CustomTabView` は、template適用後に、非公開のstrip presenterとcontent presenterへのweak参照を保存する。項目のidentityと順序が変わらない場合、選択と表示の更新はその参照を使い、presenterの項目一覧の書き換え、visual treeの再探索、構造の検証・差分反映を行わない。構造の変更では、再束縛の前に、引き続き重複したidentityとvisualの親の所有を検証する。選択中のcontentは、presenterの矩形全体に配置する。各ページは、それをclipする非公開のページwrapper（contentのVisualの親。論理的な親は項目のまま）に載せる。選択されていないwrapperは、空の矩形に配置するのではなく、すべて `Visibility::Collapsed` にする。tabを保持する一般的な方式である。これによりCoreは、そのページをlayout、描画、hit testing、tab順序、focus要求から除外し、backendは、native controlを作り直さずその場で非表示にする（[#350](https://github.com/puchinya/elwindui/issues/350)）。contentの置き換えは、新しいvisualを接続する前に古いvisualを切り離し、構造の形状パスを1回必要とする印を付け、presenterと無関係なページの項目を保つ。項目の削除は、外部の `Rc` の所有を破棄せずに、そのweakな購読を解除し、contentを切り離す。

content presenterが計測するのは、選択中のページだけである。項目・contentの構造の変更は、次の配置で、非表示の全ページを0の矩形に配置するパスが必要という印を付ける。以降の選択だけの配置は、以前と現在の選択中のページだけを更新する。非表示のページは接続・購読されたままだが、保持しているという理由で、選択の処理中に計測されることはない。

すべての差分反映は、visualの所有者が1つであることと、項目のidentityに重複がないことを検証する。callbackとcontentの購読は、weakなownerをcaptureする。取り消しまたはcontentのcallbackが、公開のchildren・contentプロパティを変更する場合、callbackの前に内部の状態を確定し、その時点の正しい値から差分反映をやり直す。

## 見出しのtemplateと閉じる操作

各項目の見出しは、合成した `Grid` である。先頭12ピクセル、末尾8ピクセルの余白を持つ見出し行、省略可能な `IconSourceElement`、左揃えで束縛した `TextBlock`、非公開の `CustomTabCloseButton`、区切り線を含む。明示的にactiveな項目の見出しは、2ピクセルの角丸を持つ4×16のactiveの目印を、先頭12ピクセルの余白の後、titleの前に持つ。inactiveのとき、目印とその後の間隔は畳む。compactな幅の計測は、計測したtitleの文字に加えて、activeの間だけ目印の枠を含めるため、配置した幅で文書のlabelが見えたままになる。目印を、ページcontentの上のgroupのoverlayで配置することはない。選択されていない見出しは、下の区切り線と、ポインタが乗っているときの背景を保つ。閉じるhelperは、汎用のtabでは、先頭に4ピクセルの間隔を置いた32×24ピクセルのボタン、Dockingの連結した装飾では24×24ピクセルのボタンの中で、ベクターglyphを使う。`Always` と `OnPointerOver` は同じ幅を確保し、hoverは枠を変えずにglyphの描画だけを変える。glyphは、非表示の間も透明なbrushで構造に残る。`Never` は枠を畳み、通常の計測・配置の状態を無効にする。閉じるglyphの形状は、非公開のベクターhelperが所有する。

項目は、見出しのrootにrouted pointer handlerを束縛する。閉じるhelperは、自身の押下・解放を先に処理し、routed eventを処理済みにする。このため、閉じる押下がtabを選択したり、dragを始めたりすることはない。Coreの `PointerDispatcher` が暗黙のcaptureを提供する。外側での解放と取り消しは、閉じる要求を出さずにhelperの状態を消す。親のcallbackは、cacheした矩形や添字ではなく、項目のidentityを運ぶ。

## 選択とgesture

供給元からの `selected_index` の代入は、折り返して通知しない。利用者の選択は、数値が変わったときだけ1回書き戻す。範囲外の値は保持し、選択中のページなしとする。tabのdragの状態は `CustomTabView` が所有する。項目のidentityが正本であり、添字は配送時に解決する。しきい値を越えたときのcallbackは、外部のコードを呼ぶ前に `Dragging` を設定し、`moved` を発行する前にgestureの状態と現在の添字を読み直す。削除または取り消しは、取り消しの完了を1回発行する。Grid splitterの方向、挙動、添字、増分は、transactionごとに固定する。ポインタの変化量は基準から求めた累積値であり、キーボード入力も同じ処理を使う。Gridの変更または復元と、sessionの消去は、通知より前に行う。

## CustomListViewの仮想化

3つの層からなり（Issue #416）、公開するのは最後の層だけである。

1. **遅延 `for`**（codegenとCore。doc-hidden）。`#[content(children, lazy)]` を指定すると、生成コードは、構築済みの要素の代わりに `LazyItemsSource`（項目の列と、1項目用のbuilder）をリストに渡す。これは `children` の中の1つの `LazyItems` の代理として届くため、順序、固定要素、`if`/`match` の領域は、他のコンテナと同じように働く。[`../tools/codegen_design.md`](../tools/codegen_design.md) を参照。
2. **行の範囲**（`row_window.rs`。非公開で、要素を持たない）。`RowHeights` は計測した高さを保持し、残りをその平均で推定する。`row_window` は、スクロール位置を表示すべき行に変換する。位置は、ピクセルのoffsetではなく「行の添字とその行の中のoffset」である。このため、viewportより上で推定値を計測値に置き換えても、画面に見えているものは動かない。
3. **`CustomListView`**（`custom_list_view.rs`。非公開のvisualは `list_rows.rs`）。

```text
CustomListView -> template Grid -> ListViewport (clips) -> ListRow* , ListScrollBar
                                                            `-> item content
```

行の実体化は、viewportのMeasureの中だけで行う。項目、スクロール位置、高さの変化は、そのMeasureを無効にするだけである。Coreは、要素が計測中に自ら行ったinvalidationを無視する。そのため、選択のcallbackがリストを変えた場合、`measure_again` が（回数を制限して）パスを繰り返す。ArrangeがMeasureの想定と違う高さを与えた場合、その高さを次のMeasureのために保持する。

`Segments` は、行番号を子と項目に対応付ける。項目が変わると、古い `Segments` と新しい `Segments` を比較する。行は、その子要素、または項目の `Rc` で追跡し、実体化済みの行は作り直さずに整理し直す。入力は、先に保留中の変更を確定するため、アプリケーションに報告する番号は、常に現在の項目を指す。次のlayoutまで、実体化済みの行は、移動または消えた項目を表していることがある。このため、実体化済みの行を指す入力（タップ、`Activate`、`Select`）は、すべて `resolve_row` で解決する。項目を記憶し（`RowTarget`）、確定し、項目を再び検索する。callbackが項目を変えた場合、同じ入力の以降の報告も再び検索する。

アプリケーションのコード（行のbuilderまたはcallback）は、リストの `RefCell` をどれも借用していない状態で動かす。範囲外の固定要素は待避させる。所有者が再び配置することがあるため、その行はunmountせずに切り離す。待避中の固定要素と、一度も表示されていない固定要素は、リスト自身のunmount hookがunmountする。このhookは、実体化した項目の記録と、したがってその購読も破棄する。行を切り離すか待避させる前に、`release_input_in_subtree` が、そのポインタgestureを取り消し、focusを解除する。Coreは両方のhostをVisualの祖先を通じて見つけるため、行がまだ木にある間に実行しなければならない。

行の論理的な親はリストなので、accessibilityの木は `List -> ListItem` になる。スクロールバーとtemplateのGridは、非公開の装飾のままである。

## 範囲の境界

共通のポインタの取り消し・captureの喪失の意味は、Issue #179/PR #181が扱う。これらのcontrolはCoreの取り消しイベントを使い、capture用のAPIを追加しない。Dockingは下流のcrateのままであり、このcrateからの依存はない。
