# カスタムコントロールの仕様

本書は、`elwindui-custom-controls` の再利用可能なcontrolの規範的な公開contractである。Dockingの前提になるが、Dockingのレイアウトや永続化は定めない。

## 宣言と継承

これらのcontrolは、通常の宣言的componentである。

```rust
#[elwindui::component(inherits Control)]
pub struct CustomTabView { /* ... */ }

#[elwindui::component(inherits ContentControl)]
pub struct CustomTabViewItem { /* ... */ }

#[elwindui::component(inherits Control)]
pub struct CustomGridSplitter { /* ... */ }

#[elwindui::component(inherits Control)]
pub struct CustomListView { /* ... */ }
```

どのbackendでも自前描画であり、backendのnativeな公開型は持たない。

どのcrateの通常の `view!` からも、カスタムコントロールの型付きプロパティと裸の子を宣言的に使える。computed・stateのフィールドは、書き込み可能な構築用プロパティとしては公開しない。controlの構成方法は [`custom_controls_design.md`](../design/runtime/custom_controls_design.md) で述べる。

## CustomTabView

`CustomTabView` は、順序を持つ `Rc<CustomTabViewItem>` の型付きリスト `#[content(children)] children` を所有する。公開プロパティは次のとおり。

- `selected_index: usize`。既定値 `0`、TwoWay。
- `tab_strip_position: TabStripPosition`。既定値 `Top`。
- `tab_width_mode: TabWidthMode`。既定値 `Equal`。`Equal` は、すべてのheaderを同じ幅にする。`SizeToContent` はheaderごとのcontentの幅を保つ。`Compact` は `SizeToContent` と同じだが、選択されていないheaderはタイトルを畳んでアイコンだけを表示し、選択中のheaderはタイトルを表示する。connected presentationでは、`Compact` でも選択されていないheaderのタイトルを残す。
- `close_button_presentation: CloseButtonPresentation`。既定値 `Always`。
- `show_add_button: bool`。既定値 `false`。
- `add_button_label: String`。既定値 `"Add tab"`。追加ボタンのアクセシブルな名前である。ライブラリは翻訳を持たないので、アプリケーションが翻訳済みの文字列を渡す。

宣言的な要求callbackは `on_add_request: fn()` と `on_close_request: fn(usize)` である。プログラムから使う同等のAPIは `set_on_add_request(Box<dyn Fn()>)` と、既存の `set_on_close_request` / `set_on_close_requested` である。それぞれの組は1つのcallback枠を共有する。

順序付きリストの操作は、`children(&self) -> &dyn ListExt<dyn CustomTabViewItemExt>` と、既存の `ListExt` の変更操作で行う。`set_children(Vec<Rc<CustomTabViewItem>>)` は、宣言とプログラムの両方が使う、リスト全体を置き換える簡易APIである。

source側のsetterは、変化した `selected_index` を保存するが、書き戻しcallbackを呼ばない。同じ値の代入は何もしない。利用者の有効な選択は新しい添字を保存し、`set_on_selected_index_change` をちょうど1回呼ぶ。すでに選択中の項目を選択しても何も起きない。範囲外のsource値はそのまま保持され、選択中のcontentを持つ項目がないことを意味する。子リストの変更は、選択の数値を書き換えず、TwoWayのcallbackも呼ばない。

`set_on_close_request` は通知であり、実行を強制しない。`closable` が `false` の項目への要求は拒否する。`CloseButtonPresentation::Never` はポインタ用のボタンを隠すだけで、アプリケーションが発行するクローズ通知を無効にはしない。受理した要求は `TabCloseRequestedEventArgs`・添字の通知を1回発行する。controlが子を自動的に取り除くことはない。

`show_add_button = true` は、最後のtab headerの後ろに追加ボタンを表示する。これはtabではない。添字を持たず、選択や子リストを変えず、ドラッグ元にならず、tabの挿入位置からも除外される。ボタンの主クリックが1回完了する（ボタン内で押して離す）と、`on_add_request` を1回発行する。追加するかどうか、何を追加するかはアプリケーションが決める。既定のpresentationは、32×24論理ピクセル（Dockingのconnected presentationでは24×24）のボタンを、最後のheaderから4論理ピクセル後ろに、stripの上下中央へ置く。ベクターのプラス記号と、閉じるボタンと同じhover・pressedの背景で描く。ボタンの幅と間隔は、stripの残りの幅をheaderへ配分する前に確保する。非表示のときは何も確保しない。項目が0個でも表示する。項目がちょうど1つのBottomのviewは、追加ボタンを表示するときstripを残す。

表示中の追加ボタンは、`add_button_label` を名前とし、Activateを公開するButtonとしてaccessibilityに公開される。これはtemplate内部の装飾ではなく、`CustomTabView` の公開contentである。1回のActivateは `on_add_request` を1回発行し、暗黙の変更を行わない規則も同じである。非表示の追加ボタンは公開しない。

`CustomTabView` 自身は `TabList` としてaccessibilityに公開され（[`accessibility_spec.md`](accessibility_spec.md) 参照）、次のtab、追加ボタン、選択中のページはその子になる。各項目は、`header` を名前とする `Tab` としてaccessibilityに公開され、選択中の項目では `selected` が設定される。tabへのActivateまたはSelectは、利用者の選択と同じ経路でtabを選択するため、選択が変わると `on_selected_index_change` が1回通知される。表示中の閉じる枠は、そのtabの子のButtonとして公開される。名前は "Close <header>" なので、tabごとの閉じるボタンを名前で区別でき、headerが変わると名前も変わる。1回のActivateは、その添字の `on_close_request` を1回発行し、リストは変更しない。公開するcontentは選択中のページだけで、選択されていないページは公開しない。tab、tabの閉じるボタン、追加ボタン、選択中のページは、template内部の装飾ではなく `CustomTabView` の公開contentである。

tabのドラッグcallbackは `TabDragStartedEventArgs`、`TabDragMovedEventArgs`、`TabDragCompletedEventArgs` を使う。それぞれ、現在の子の添字、root相対の位置、省略可能な正規化済み論理デスクトップ座標 `screen_position` を持ち、完了通知は `canceled` も持つ。headerの左ボタンの押下は、4論理ピクセル動くとドラッグになる。このしきい値に満たない押下は、ドラッグcallbackを発行しない。Coreによる取り消しは、canceledの完了通知を1回発行する。ドラッグの途中で左ボタンがもう一度押されると、そのドラッグを取り消して同じ通知を発行し、新しい押下を始める。項目を取り除くと、切り離す前に実行中のドラッグを取り消す。

既定のpresentationは次のとおりである。高さ40論理ピクセルのstripは、8ピクセルの外側余白と32ピクセルの項目headerからなり、最初のheaderも先頭の端から8ピクセル後ろに始まる。通常のheaderは、100〜240ピクセルの範囲でstripを等分し、整数の論理ピクセルに丸める。headerをこの範囲や、compact時のcontentの幅より縮めることはない。headerの幅はstripだけが決める。項目に `width` を明示しても、どの幅のmodeでもheaderの幅は変わらない。headerの `margin`、`min_width`、`max_width` は対応しない。headerの合計がstripより広い場合、stripは横にスクロールする。戻る・進むのスクロールボタン（各32ピクセル、アクセシブルな名前は "Scroll tab list backward" / "Scroll tab list forward"）が、stripがあふれている間だけ先頭と末尾に現れる。クリックまたはホイールの1段ごとに、スクロール可能な範囲内でheaderを50ピクセル動かす。戻るボタンは先頭で、進むボタンは末尾で無効になる。選択、項目の一覧、stripの幅、headerの幅のどれかが変わると、選択中のheader全体が見える位置まで、必要な分だけスクロールする。利用者がスクロールして選択中のheaderから離れていても同じである。選択中のheaderが見える領域より広いときは、その先頭を合わせる。ボタンの下に入ったheaderはクリップする。追加ボタンは、見えているtab領域の後ろに留まる。選択中の輪郭の下端は、headerの論理的な端から左右に4ピクセルはみ出す。stripは末尾にもこの4ピクセルを確保するため、先頭と末尾のどちらを選んでも輪郭は切れない。タイトルは12ピクセルの文字で、選択中のタイトルはsemiboldである。閉じられるheaderは、先頭8・末尾4ピクセルの余白と、32×24の閉じるボタン枠を使う。選択中のheaderとcontentの背景は、間に線を挟まずつながる。1ピクセルの基線はstripの端を1本だけ通り、選択中のheaderの両側で輪郭の曲線へ続く。contentの枠は、stripが見えている間はstrip側が開いて基線がその辺になり、反対側の角だけが丸い。stripが隠れているときは、閉じた角丸の枠になる。この関係はTopとBottomで上下対称である。hoverとpressedは控えめな背景を使う。色は、プラットフォームのライト・ダークのどちらでも読める。

Dockingは、headerと枠を1本の基線でつなぐ独自のconnected presentationを使う。このpresentationでは、`TabStripPosition::Top` はcontentの上に32論理ピクセルのstripを確保する。`Bottom` は下に確保するが、項目がちょうど1つのBottomのviewではstripの高さが0になる。どちらの位置でも、stripとheaderの高さは `tab_width_mode` によらず同じである。選択中のcontentは残りの矩形を占める。選択されていない項目は、状態とnative controlを保ったまま接続され続けるが、選択されていないページはlayout、描画、hit testing、focus、accessibilityに参加しない。ページcontent自身のvisibilityとclipを変えることはない。headerの幅は `Always` と `OnPointerOver` で同じ閉じる枠を確保するため、hoverしてもtabの大きさは変わらない。compactの幅の計測には、タイトル、先頭・末尾の余白、アイコン、確保した操作枠を含める。計測したcompactのtabは、アイコンだけ、操作だけの表示に潰れず、タイトルを表示できる幅を保たなければならない。

connectedのstripの基線は、9論理ピクセルの先頭の線から始まり、compactなtab headerの右側へ続く。headerの文字の余白は、先頭12、末尾8論理ピクセルとする。選択中のheaderは、上側の角が丸い1ピクセルの輪郭を持ち、その下端は両側で基線につながる。選択中のheaderの下では基線が途切れ、headerとcontentの背景がつながる。Bottomの位置では、stripとheaderの関係を上下反転し、文字の向きは正立のままにする。

選択中のheaderは、対応する丸い輪郭で選択中contentの枠とつながる。選択されていないheaderは、区切り線と下線の構造を保つ。ポインタを重ねると、選択を変えずにtab headerのhover背景を表示する。これらの見た目の状態の変化が、ページのcontentを作り直すことはない。

connected presentationでは、`Equal` は使えるstripの幅を現在の項目へ配分し、各headerを200論理ピクセルまでに制限する。`SizeToContent` と `Compact` は、各headerをcontentから計測し、200論理ピクセルまでに制限する。このため長いタイトルがstrip全体を占めることはない。connectedのstripはheaderを縮めず、スクロールもしない。stripより広いheaderはstripの外へ伸び、tab viewの端でクリップされる。Compactモードが変えるのは幅の挙動だけで、stripの高さ、headerの高さ、選択、contentの配置は変えない。

stripは、先頭の線、compactなtab header、末尾の基線をこの順に表示する。Topは、stripを選択中contentとその丸い枠の上に置き、Bottomは下に置く。

## CustomTabViewItem

`CustomTabViewItem` は `ContentControl` を継承し、次を公開する。

- `header: String`。既定値 `""`。
- `icon: Option<elwindui::core::graphics::IconSource>`。既定値 `None`。
- `closable: bool`。既定値 `true`。
- 継承した `content`。唯一の論理content要素である。

項目が宣言する既定templateの部分木は、tab headerである。`TextBlock`、省略可能な `IconSourceElement`、固定の閉じる枠、選択中の枠を含む。継承した `content` はheaderでは描画せず、tab viewのcontent領域に表示する。その間も、項目は論理的なownerのままである。選択によってcontentの親が変わることはない。既定の項目は `32` ピクセルのheaderを使い、独立したindicatorのtrackは持たない。Dockingのconnected presentationでは、項目headerのtrackは、`Top` でheader `30` 論理ピクセルとindicator `2`、`Bottom` でindicator `2` に続けてheader `30` である。項目全体の高さは、compactでもそうでなくても `32` のままである。

既定の閉じるボタンは、4ピクセルの間隔に続く32×24ピクセルの枠と、ベクターの閉じる記号を使う。connectedの装飾では、12ピクセルのアイコン枠の周囲に6ピクセルの操作余白を取り、24×24ピクセルの枠を使う。`Always` と `OnPointerOver` は同じ幅の枠を確保し、`Never` は枠を取り除く。クローズの要求には、枠の中で押して離すことが必要である。

同じ値の `header` と `closable` の代入は何もしない。`header`、`icon`、`closable` を変更すると、表示中のtabを更新する。利用者の画像の色は変えない。

## CustomGridSplitter

`CustomGridSplitter` は `Control` を継承し、子のcollectionを宣言しない、backendに依存しない合成controlである。公開プロパティは `resize_direction: GridResizeDirection`（既定値 `Auto`）、`resize_behavior: GridResizeBehavior`（既定値 `BasedOnAlignment`）、`parent_level: usize`（既定値 `0`）、`drag_increment: f32`（既定値 `1.0`）、`keyboard_increment: f32`（既定値 `8.0`）である。orientationプロパティや互換用の別名はない。

対象のGrid、影響を受けるtrackの組、方向は、リサイズのたびに開始時に決まり、終わるまで変わらない。`Auto` は、水平方向のalignmentが `Stretch` でなければ列、垂直方向のalignmentが `Stretch` でなければ行、配置後の幅が高さ以下なら列、それ以外は行を選ぶ。`BasedOnAlignment` は、stretchでない端を隣接する組に対応させ、中央・stretchのalignmentを前後の組に対応させる。祖先、Grid、解決したサイズ、組の添字が不正な場合、transactionは作られない。

Gridの実際の変更はsplitterが所有する。ポインタの変化量は最初の押下からの累積であり、有効なdrag incrementの単位に切り捨て、影響を受ける両trackのGridが持つmin/max制約で制限し、元のtrackのsnapshotから計算する。Fixed/Autoの組はリサイズするとFixedになる。Starを含む混合の組は、Starでない側だけを、変化量の分だけ大きさの変わったFixedにする。Starのtrackの定義は変えず、残りの領域を元の重みで分け合う。このため、ほかにもStarのtrackがあれば、そのサイズも重みに応じて変わる。Starのtrackが最大サイズに達していて、残りの領域に余りがある間は、Starのtrackのサイズは変わらず、余りが増減する。Star/Starの組はStar定義を保ち、開始時に解決したサイズをすべてのStarの重みの基準に使うので、trackの最小サイズの合計がGridに収まる限り、組の外のtrackのサイズは変わらない。ポインタを取り消すと、完了通知の前に元の定義を正確に復元する。有効な累積変化量が0に戻ったときも、元の定義を復元する。リサイズの途中でアプリケーションがGridのtrackの数を変えた場合、splitterはそのGridを変更しない。左ボタンの操作は左ボタンを離すまで続き、ほかのボタンを離しても終わらない（tabのドラッグと閉じるボタンも同じ）。通常の完了では、リサイズ後の定義を保つ。

`CustomGridSplitter` はフォーカス可能である。対応する矢印キーは、同じ解決・制約・変更の仕組みを使って、分割できないキーボードtransactionを1つ作る。キーボードの位置は `None` であり、ポインタのtransactionが有効な間はキーボード入力を無視する。不正なincrementは `1.0` と `8.0` に置き換える。

公開する通知は `GridSplitterResizeStartedEventArgs`、`GridSplitterResizeDeltaEventArgs`、`GridSplitterResizeCompletedEventArgs` であり、`set_on_resize_started`、`set_on_resize_delta`、`set_on_resize_completed` で受け取る。通知は、方向、対象と隣の添字、入力の種類、省略可能な位置、有効な累積変化量を示す。通知は、Gridを変更または復元した後に送られる。既定templateは、中央に `Rows` では24×4論理ピクセル、`Columns` では4×24のgripを持つ。gripは、親が割り当てたsplitterのhit対象の内側に収まる。Dockingは、`Grid.column_spacing` または `Grid.row_spacing` でpane間に12論理ピクセルの間隔を作り、splitterを次のpaneのtrackから平行移動して、12ピクセルのhit対象をその間隔に置く。このためsplitter専用のtrackは増えない。`Auto` は、方向が明示的に選ばれるまで中央の6×6のgripを使う。静止時の表面は透明で、gripはcontrol strong fillと2ピクセルの角丸を使う。ポインタが重なっている間とフォーカスがある間は、hit対象全体をsubtle secondary fillで、押下・ドラッグ中はsubtle tertiary fillで塗り、どちらも角丸は4ピクセルとする。gripはcontrol strong fillのまま見える。色（RGBA）は、ライトではgripが#00000072、secondaryが#00000009、tertiaryが#00000006、ダークではgripが#ffffff8b、secondaryが#ffffff0f、tertiaryが#ffffff0aである。

## CustomListView

`CustomListView` は、表示する行だけを構築する縦スクロールのリストである（Issue #416）。

```rust
CustomListView {
    selected_index <=> vm.selected
    TextBlock { text: "Plugins" }
    for plugin in vm.plugins {
        PluginRow { name: plugin.name }
    }
}
```

| 項目 | 型、既定値 | contract |
|---|---|---|
| 裸の子 | `for` の領域とその他の要素の混在 | 1要素が1行になる。行の添字は、固定行を含むすべての行を数える |
| `item_height` | `Option<f32>`、`None` | `None` は各行をcontentの大きさにする。`Some` は全行の高さを固定する |
| `show_separators` | `bool`、`true` | 行の間の区切り線 |
| `selection_mode` | `ListSelectionMode`（`None` / `Single`）、`Single` | |
| `selected_index` | `Option<usize>`、`None` | TwoWay |
| `on_item_click` | `fn(usize)` | 行がタップされた、または現在行でEnterが押された |
| `on_selection_changed` | `fn(Option<usize>)` | controlが選択を変更した |
| `scroll_to_index(usize)` | method | 行全体が見える最小限のスクロールを行う。末尾を超える値は最後の行を意味する |

### 行

- 表示中の行と、その前後4行ずつだけが存在する。この範囲を出た `for` の項目の行は、購読ごとunmountされて破棄され、戻ってきたときに作り直される。行の中だけに持つ状態は失われるので、項目側に持たせること。
- 固定の要素（`for` が生成したもの以外）はアプリケーションに属する。範囲外では木から外れるだけで、リスト、または自身の `if`/`match` の分岐とともにunmountされる。
- 複数の要素を持つ `for` の本体は、それぞれを1行にする。それらはまとめて構築・破棄される。
- 行の高さは、行を構築したときに計測する。まだ構築していない行の高さは計測済みの行から推定するため、スクロールバーはリストをスクロールするにつれて落ち着く。
- 高さの制約がない場合、リストは最初の10行分（それより少なければその分）の高さを要求し、その高さの中でスクロールする。全行を構築することはない。
- 行はスクロールによっても出入りするため、`for` の本体に付けたtransition修飾は、ここでは効果がない。

### 選択と項目

- `selected_index` に代入すると、選択を表示し、callbackは呼ばない。controlが選択を変えるときは、実際の変化ごとに1回、TwoWayのsourceへ書き込み、`on_selection_changed` を呼ぶ。
- `Vec<Rc<T>>` の `for` の項目が並べ替え、絞り込み、置き換えされると、選択、現在行、スクロール位置は同じ `Rc` を追う。選択中の項目がなくなると、選択は `None` になる。どちらも利用者による変更と同じように通知する。新しい項目と同時に行われた代入が優先される。
- `Rc` でない項目はidentityを持たない。選択の番号はそのまま残り、範囲外の間は何も示さない。
- `ListSelectionMode::None` は、項目が移動・消滅した場合も含めて `selected_index` を変えない。クリックは通知する。

### 入力

- リストは、行の内容によらず1つのtab stopである。行のcontentは、押下またはコードからfocusを受け取れる。その場合、Tabはリストの外へ移り、Shift+Tabはリスト自身へ移る。
- Up/Down、Page Up/Down、Home/Endは現在行を動かし、見える位置へスクロールして選択する。Spaceは選択する。Enterはクリックを通知する。タップは選択してからクリックを通知する。選択のcallbackが項目を変更した場合、クリックは同じ項目の現在の行を通知し、その項目がなければ何も通知しない。identityのない項目は番号を保つ。
- 行のaccessibility action、`Select`（クリックなしの選択）と `Activate`（タップと同じ）も、最後のlayoutの後に項目が変わった場合は行の項目を追う。項目がなくなっている場合は失敗し、その行について何も通知しない。
- 押下中の行がリストから離れる（削除、またはスクロールで範囲外になる）と、その押下は取り消される。
- focusの枠は、キーボードでfocusを得たか、キーボードを使った後にだけ現在行へ描く。
- ホイールイベントは、リストをスクロールしたときだけ処理済みになる。このため、両端では外側のscroll viewが引き継ぐ。
- スクロールバーは、行があふれている間だけ表示する。つまみはドラッグでき、溝はページ単位で動く。どちらも行を選択しない。

### 外観

hover、pressed、selectedの表面は、行の左右4、上下2論理ピクセル内側に、角丸4で描く。塗り（RGBA）は、hoverだけ、またはselectedだけのときは、ライトで#00000009、ダークで#ffffff0f、pressedのときと、selectedの行にhoverしたときは、ライトで#00000006、ダークで#ffffff0aである。accentの棒は3×16論理ピクセルで、表面の先頭の端の上下中央に置く。focusの枠は太さ2論理ピクセルで、表面の外側に描く。ライトとダークは、`CustomTabView` の配色と同じ方法で選ぶ。accentと区切り線は `accent` と `separator` のstyleから得る。

## 所有と入力

content要素のVisual ownerはそれぞれ1つである。重複した項目や、すでに別のtab viewが所有する項目は、奪わずに拒否する。選択によってcontentが切り離されたりunmountされたりすることはない。取り除く操作は切り離すだけである。callbackがcontrolの寿命を延ばすことはない。

ポインタ入力は、通常のrouted eventの規則に従う。`PointerEventArgs.position` はroot相対であり、`screen_position` は変更せずに渡す。

## 範囲の境界

このcrateはDockingに依存せず、DockingのID、レイアウトモデル、フローティングウィンドウ、永続化形式を含まない。取り消しとcaptureの喪失は、共通の `on_pointer_canceled` のcontract（[`ui_spec.md`](ui_spec.md) §2.6）に従う。
