# layoutの設計

関連仕様: [`../../specs/ui_spec.md`](../../specs/ui_spec.md)。

## パイプライン

layoutは2つのパスからなる。

1. `measure(available)` は、ローカルの制約と計測済みの子から `DesiredSize` を計算する。
2. `arrange(final_rect)` は、最終的なboundsと子のoffsetを割り当てる。

共通の幅、高さ、alignment、margin、表示状態、min/max、コンテナの規則は、要素固有の `measure_override` / `arrange_override` の前後で適用する。描画は配置済みのboundsを使い、layoutを行わない。

Arrangeでは、明示的な幅と高さは、親が割り当てた枠を縮めずに、要素自身の配置サイズを制約する。alignmentは、残りの枠の中でそのサイズの位置を決める。明示的なサイズと `Stretch` の組み合わせは、その軸で先頭側の配置（`Left` / `Top`）を使う。

## 制約

制約のない軸は、任意の大きな数ではなく、明示的に表現する。`ScrollView` は、スクロール可能な軸ではviewportの制約なしに、直交軸では制約してcontentを計測する。nativeの計測adapterは、このcontractを各toolkitの自然サイズの仕組みに変換する。

Arrangeは、位置決めのためにnativeの幅・高さを明示的に設定することがある。nativeの計測が配置済みの値をcacheするbackendは、次の自然サイズの計測の前に、それを `Auto` の目印へ戻さなければならない。

## Gridの計測

`Grid::measure_override` は、WinUIの `CGrid::MeasureOverride` に従う（`crate::layout::grid_measure`）。

- 定義がない場合は、暗黙のAutoトラックになる。無限の空間で計測する軸では、StarトラックをAutoとして扱う。
- 各トラックは、有効な最小サイズから始まる。制約の `min`、Fixedトラックでは制約で制限したサイズである。計測した各セルは、トラックの有効な最小サイズを自身のDesiredSizeまで引き上げる。ただし、セルを計測したサイズを上限とする。WinUIの `CLayoutElement::MeasureCore` が、DesiredSizeを利用可能なサイズに制限するためである。このため、StarのセルがトラックをStarの解決済みサイズより大きくすることはなく、Fixedトラックはサイズを保つ。
- セルは、Autoの軸では無限、Fixedの軸では固定サイズ、Starの軸では解決済みサイズで計測する。Starトラックは、FixedのサイズとAutoの有効な最小サイズを除いた残りから解決し、有効な最小サイズを下回らず、最大サイズを上回らない。
- セルは、行 × 列の種類で分類する。group 1 = 非Star × 非Star、group 2 = Star × Auto、group 3 = 非Star × Star、group 4 = Star × (Star または Fixed)。group 1を最初に、group 4を最後に計測する。Auto行 × Star列のセルがない場合は、Star行を解決してからgroup 2を計測し、次にStar列を解決してgroup 3を計測する。そのようなセルとgroup 2のセルの両方がある場合（循環する場合）は、group 2を無限の高さで計測し（幅だけを反映する）、Star列を解決し、group 3を計測し、Star行を解決し、幅を反映せずにgroup 2を再び計測する。2回計測されうるのはgroup 2のセルだけであり、他のセルはすべて1回だけ計測する。
- GridのDesiredSizeは、Starトラックを含む、トラックの有効な最小サイズの合計に間隔を加えたものである。このため、StarのGridはcontentのサイズを報告し、親が引き伸ばしたときだけ枠を満たす。

Arrangeは、WinUIの `CGrid::SetFinalSize` が各定義の `EffectiveMinSize` を読むのと同じく、最終サイズと、最後のMeasureが保持した有効な最小サイズからトラックを解決する。Fixedトラックは自身のサイズ、Autoトラックは有効な最小サイズを取り、Starトラックは残りを重みで分け合い、有効な最小サイズを下回らない。利用者のmin/max制約は、Starでないトラックを制限する。子の最新のDesiredSizeではなく、保持した最小サイズを読むことは、循環するgroup 2のセルで重要になる。そのAuto列は、幅を反映する最初の計測の幅を保ち、Measureが幅を無視する2回目の計測の幅は使わない。現在の定義に対するMeasureの結果を持たないGridは、子のDesiredSizeへ切り替える。

Starの空間は、MeasureとArrangeの両方で、WinUIの `DistributeStarSpace` に従う。Starトラックを、最大サイズと重みの比の昇順（安定な順序）で訪問し、それぞれが残りのうち重みに応じた分を取り、有効な最小サイズと利用者の最大サイズで制限する。重み0のStarは、有効な最小サイズを取る。その結果トラックが最終サイズを超える場合、Arrangeは、有効な最小サイズまでの余裕の昇順（安定な順序。`SortDefinitionsForOverflowSizeDistribution`）で差を取り除き、トラックの有効な最小サイズを下回らせない。Fixedトラックの有効な最小サイズは制限済みのサイズであり、Autoトラックは有効な最小サイズにあるため、縮むのは最小サイズを上回るStarトラックだけである。それ以外の場合、Gridははみ出す。

## Gridのトラック間隔

`Grid.row_spacing` と `Grid.column_spacing` は、端の余白ではなく、隣り合うトラックの間隔を表す。N個のトラックを持つ軸では、MeasureとArrangeは、利用可能なトラック領域から `(N - 1) * spacing` を確保する。希望サイズはその間隔の合計を含み、配置した子の原点は、そのトラックより前の間隔を含む。解決済みのトラックサイズの問い合わせは、トラックの範囲だけを報告する。このため、トラックのサイズを変えたり制約したりする呼び出し側が、誤って間隔をpaneのサイズに含めることはない。間隔の値は、負または有限でない場合に0へ正規化する。既定は0であり、既存のGridのlayoutを保つ。

## Invalidation

プロパティの変化は、measure、arrange、paintのどれに影響するかを宣言する。`RelayoutHost` は、繰り返された要求をまとめて新しいrootパスを実行する。要素がsetterからlayoutへ同期的に再帰することはない。rootパスは、まだ有効な結果をすべて再利用する。「Layout result reuse（layout結果の再利用）」を参照。

inactiveな部分木は、独立したlayoutを予約しない。再活性化は、そのhostの境界から無効にする。

## layout結果の再利用（Layout result reuse）

各 `UIElement` は、WinUIの要素ごとのlayoutフラグに従う `LayoutCacheState`（`crates/elwindui-core/src/ui/layout_cache.rs`）を所有する。

- `measure_valid` / `arrange_valid` と、最後の `available`、希望サイズ、`final_rect`。
- `measure_dirty_path` / `arrange_dirty_path`: Visualの子孫のどれかが無効である。
- `text_backend_generation()` と、`invalidate_all_layout_caches()` による加算を組み合わせたgenerationの印。backend全体の寸法の変化が、木を走査せずにすべての結果を古くする。

`measure(available)` は、要素が有効で、generationが現在のもので、`available` が前回とbit単位で同じなら、直ちに戻る（WinUIの `MeasureInternal` の同じ制約での省略）。計測のdirty path上にある有効な要素は、無効な子だけを、それぞれその子自身の前回の制約で計測し直す。WinUIの `CUIElement::Measure` / `Arrange` と同じく、pathのフラグは子を走査する前に消し、走査中に起きたinvalidation（例えば、子のoverrideが前の兄弟を無効にする）がフラグを再び立てた場合は走査を繰り返す。このため、そのinvalidationは失われない。自身の `measure_override` を実行するのは、無効な子が一度も計測されていないか、異なるDesiredSizeを報告したときだけである（WinUIの `OnChildDesiredSizeChanged` → `InvalidateMeasure`）。完全なMeasureは、常に要素の配置を無効にする。`arrange` は、前回の `final_rect` と配置のdirty pathで同じことを行う。WinUIの `ArrangeInternal` と同じく、保留中のMeasureは、Arrangeの前に、要素の前回の制約（一度も計測されていなければ最終サイズ）で実行する。保留中のMeasureとは、計測がないか無効であること、または下に計測のdirty pathがあることをいう。そのMeasureが、すでに使われたDesiredSizeを変えた場合、親のMeasureが無効になる。再利用を無効にした場合、Arrangeが計測するのは計測のない要素だけであり、#288より前の完全なパスと同じく最終サイズを使う。

`layout_root` は、WinUIの `UpdateLayout` と同じく、rootに保留中の作業がある間、計測と配置のパスを最大8回まで繰り返す。繰り返しの対象は、Arrange中のMeasureで見つかったDesiredSizeの変化など、パスの間に起きたinvalidationである。再利用を無効にした場合は、完全なパスを1回だけ実行する。

invalidationの規則は次のとおり。

- `invalidate_measure` は、要素を計測・配置とも無効にし、すべてのVisualの祖先を両方のdirty pathに載せる。
- attached propertyの設定（`set_attached`、および値が変わったときの `set_attached_if_changed`）は、要素のMeasureと、そのVisualの親のMeasureを無効にする。親が値を所有して読むためである（`Grid` は `Grid::row` / `Grid::column` で子を配置する）。WinUIの `CFrameworkElement::OnPropertyChanged` が、`Grid.Row` / `Grid.Column` の変化で親のGridを無効にするのと同じである。`invalidate_arrange` は、配置だけについて同じことを行う。`invalidate()` は、WPFの `InvalidateVisual` と同じく配置だけである。計測に影響する変更は `invalidate_measure` を呼ぶ（#288で点検済み）。祖先が受け取るのはフラグだけであり、観測できる `measured_size` / `arranged_*` はそのまま残る。
- Visual treeを通じて継承する入力は、部分木全体を古いものとする。`Foreground` 以外のtext styleの変化、`set_environment_context`、新しいVisualの親への接続が該当する。退場transitionの開始は、保持した配置を消さずに、要素の計測を無効にする。
- backendの準備完了イベントの後で初めて得られるnativeの計測は、そのイベントの発生時に、所有する要素を無効にしなければならない。WinUI 3のLoadedの待ち合わせは、rootだけでなく、Loadedになったすべてのnativeのowner（Loaded前の計測は0だった）を無効にする。AppKitでは、controlの `fittingSize` がウィンドウのbacking scaleに丸められるのは、control自身の `layout` がそのウィンドウで動いた後だけであり、contentが変わると再び暫定値になる。このため `TreeHost` は、各パスの前後で、前回の確認以降に計測したnative controlをlayoutし、サイズが変わったownerを無効にする。パスの後に見つかった変化は、何かを描く前にもう1回パスを実行し、その計測も同じ方法で確認する。このため、更新はすべての計測を確認した状態で終わり、次の変化のないパスはnativeのサイズを読まない。固定回数のパスの後も変わり続けるサイズは1回報告し、そのownerは次の更新まで計測が無効のままになる。その間に他の要素が先送りした要求は、引き続き自身の後続の更新を得る。確認はbacking scaleごとに記憶するため、scaleが変わった後、またはそのとき非表示だったページが再び表示されたときに、controlを再び確認する。ウィンドウの外では、AppKitは暫定のサイズに戻る。そのためhostは、controlがウィンドウを離れる時点で、Coreがcontentを計測済みのcontrolについてだけ、その読み取り値を確定サイズと対にする。Measureは、その読み取り値に対して確定サイズを報告する。これにより、ウィンドウに戻る前に計測したページが、完全なパスと一致する。
- 要素が自身を計測している間（templateの適用と `measure_override`）、その要素のinvalidationは無視し、dirty pathの伝播もそこで止まる（WinUIの `GetIsMeasuringSelf`）。進行中のMeasureが現在の結果を作るためである。無効な子のないdirty pathのフラグは古いもの（子孫が無効になり、同じパスの後で計測された）であり、消す。Visualの親の辺はすべてVisual collectionから来るため、この省略は、オーバーライド可能な `visual_children()` ではなく、そのcollectionを走査する。

WinUIと同じく、親のMeasureは子のDesiredSizeだけに依存する。overrideが孫の形状を読むことはない。例えば `CustomTabViewItem` は、見出しの自然な幅を自身のDesiredSizeとして報告し、`CustomGridSplitter` は、templateのGridのDesiredSizeを報告する。

診断: `ELWINDUI_LAYOUT_CACHE=off` は完全なパスに戻す。`ELWINDUI_LAYOUT_CACHE=verify` は、`layout_root` のたびに完全なパスを再実行し、形状が1つでも異なればpanicする。`ELWINDUI_PERF_TRACE` の下では、各 `layout_root` が、実行したoverrideの数を報告する。

## hostの境界

すべてのroot、または独立したhostを持つ部分木は、1つのlayout hostを持つ。このhostが、現在のviewport、保留中のinvalidation、最終矩形のbackendへの適用を所有する。`TabView` のようなコンテナの実装は、2つのrootの座標系を混ぜず、ページのlayoutをその境界に委ねる。

hostは、所有者が与えたviewportを使う。同じhost自身のlayout・表示が起こしたnativeのサイズの変化を、自身へのviewportのinvalidationとして戻してはならない。入れ子のhostがviewportの変化を受け取るのは、親・nativeコンテナの正本（ウィンドウ、tab strip、scrollのviewport、popupの配置など）からだけであり、自身のnativeの出力の観測からではない。host自身の表示サイズを次のlayoutの入力に流用するbackendは、同じhostでの循環を作る。各layoutのサイズの出力が、イベントループの1回ごとに同じhostの次のlayoutを起こし、自然に終わることがない。
