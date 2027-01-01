# Docking 仕様

`elwindui-docking` は、backendに依存しないドッキング機能である。ファサードの `elwindui` とは別のcrateであり、既存のCoreのlayout、入力、ContentControl、Window、カスタムコントロールのcontractを使う。

## 宣言

アプリケーションは、`DockGroup` または `DockSplitPanel` の木をcontentとする `DockingControl` を1つ宣言する。`DockGroup` は、安定した `DockGroupId`、tab stripの位置、宣言した重みを登録する。`DockGroup` と `DockSplitPanel` は、宣言した `DockSize`（省略可能なピクセル単位の `width`、`height`、軸ごとのmin/max）も受け付ける。親のsplitの中では、分割軸に沿った固定の長さを持つノードが固定サイズのtrackになり、他のノードは残りの空間を重みで分け合う。どちらの場合もmin/maxがtrackを制限する。split panelのサイズは、panel自身の軸に直交する方向で子に適用される。直交するsplitは、すべての子が固定のとき固定になる。固定のtrackをsplitterでリサイズすると、新しいピクセル長をruntimeの寿命の間保つ。`DockSize` は宣言の入力だけであり、`DockLayoutSnapshot` には決して入らない（V2は変わらない）。`DockItem` は、安定した `DockItemId`、タイトル、省略可能な `IconSource`、ページcontent、能力フラグ `can_close`、`can_pin`、`can_float`、`can_dock` を登録する。

宣言は有効なまま残るので、動的な `for` の変更は登録を追加・削除する。ただし宣言そのものは表示される作業領域ではなく、ページは現在のレイアウトが配置する場所にだけ表示される。空または重複したID、対応しない宣言ノード、空のsplit、有限でないまたは正でない重みは、宣言のエラーである。

## 値モデルとsourceの経路

`DockLayoutModel` は、中身を公開しない、cloneでき、`PartialEq` で比較できる値である。main root、floating root、auto-hideの項目、閉じた項目の復帰状態、選択、生成されたgroupのidentityを所有する。モデルの操作は新しい値を返し、変更の前に配置を検証する。

bindした `DockingControl.layout` プロパティが、sourceから代入する唯一の経路である。sourceの更新は、現在の宣言の登録に合わせて正規化し、一時的な操作を取り消し、作業領域を更新する。`set_on_layout_change` は決して呼ばない。再入したsourceの更新は、最新のものだけを適用する。最初に空のbind値は、宣言した既定値で初期化し、プロパティと `set_on_layout_change` を通じて1回だけ公開する。空でない復元値は優先され、最初の通知を行わない。

`DockingControl::set_on_group_created` を使うと、runtimeが作るgroup（ドロップ、float、unpinによる）の見せ方を、アプリケーションが選べる。hookは、groupを作ったDocument（`DockGroupCreatedArgs`）を受け取り、`DockGroupOptions`（tab stripの位置とcompactなtab）を返す。生成されたgroupごとに1回、runtimeが最初に実体化するときに実行する。hookがなければ、生成されたgroupは上のtabと等幅を使う。答えはruntimeの状態だけであり、`DockLayoutSnapshot` には決して入らない。このため、復元した生成groupについてはhookを再び呼ぶ。

## 実行時の操作

選択、クローズの要求、tabのドラッグ、splitterのリサイズ、auto-hide、floating、再ドッキングは、登録されたすべての項目のページcontentのidentityと状態を保つ。ページを作り直すことはない。

tabの選択、クローズ、ドラッグ（しきい値、capture、取り消し、位置）は `CustomTabView` のcontractに、splitterは `CustomGridSplitter` のcontractに従う（[`custom_controls_spec.md`](custom_controls_spec.md)）。splitの隣り合うpaneは12論理ピクセル離れ、その間隔全体がsplitterのhit対象である。splitterは、間隔の両側の2つのpaneを、それぞれのmin/maxの範囲でリサイズする。両側がどちらも固定サイズか、どちらも固定サイズでないときは、両側だけが大きさを変え、ほかのpaneは変わらない。片方だけが固定サイズのときは、固定サイズの側だけが動いた分の大きさを変え、残りの領域を、固定サイズでないすべてのpaneが重みに応じて分け合う。見えるgripは、列では4×24、行では24×4で、間隔の中央に置く。

Dockingのボタン（content headerと自動非表示paneのpin・クローズ、自動非表示のstripの項目）は、左ボタンを同じボタンの上で押して離したときに働く。外で離すと何もしない。pinとクローズは、押したときに表示していた項目に働く。離すまでに表示が別の項目に変わっていれば、何もしない。

リサイズが完了すると、モデルの重みを更新し、ちょうど1回公開する。両側がどちらも固定サイズでなければ、重みの合計を保ったまま、splitの各paneの重みを確定した大きさの比へ更新する。そうでなければ、両側のうち固定サイズのpaneの重みだけを、その大きさの変化に合わせて更新する。大きさが変わらなければ、重みを変えず、公開もしない。取り消したリサイズは以前のサイズを復元し、モデルの変更を公開しない。選択だけの変更と完了したリサイズが、変化していないDockのcontentを作り直すことはない。

documentとtoolのgroupは、宣言したtab stripの位置と、その位置に応じた装飾を示す。上tabのgroupは、contentの上にtabを描き、group専用のタイトルバーを持たない。下tabのgroupは、contentの下にtabを描き、選択中のDocumentのcontent headerを表示する。Documentがちょうど1つのときは、content headerとcontentを表示したまま、下のtab stripを畳む。選択中のtabは、contentと反対側の角が丸い1ピクセルの輪郭でcontentの枠とつながる。activeなDocumentのgroupはactive用の枠線を使い、そのtabは、headerの内側、先頭の余白とタイトルの間に、4×16のactive markerを持つ。activeなDocumentの状態は `DockLayoutModel::active_item()` だけから決まり、tabの選択とは独立している。activeな項目がないとき、選択だけではactiveの枠もmarkerも表示しない。Documentのtabを左ボタンで押すと、すでに選択中でもそのDocumentがactiveになる。ドッキング中のgroupの内側（tab strip、content header、ページ）のどこを左ボタンで押しても、contentがその押下を処理する場合も含めて、選択中のDocumentがactiveになる。activeなgroupの枠はaccent色（設定されていればthemeのPrimary、なければプラットフォームのaccent）で描き、下tabのgroupではcontent headerも囲む。activeなDocumentを閉じると、そのgroupの新しい選択がactiveになる。そのgroupが空になると、activeなDocumentはなくなる。別のgroupのDocumentがactiveになることはない。compactの計測には、active時のmarkerとタイトルを含めるため、タイトルは読める幅を保つ。active markerをページcontentの上に描くことはない。上tabのpin・closeの操作はポインタを重ねると現れる。下tabの操作はcontent headerに属する。下のcontent headerは、pin・closeの操作を、水平8、垂直6論理ピクセルの余白で末尾に置く。タイトルは残りの幅で折り返し、headerは40論理ピクセルの最小値から必要なだけ高くなり、操作と重ならない。ドッキング中のheader（tabのhover操作とcontent header）は、隣り合う24論理ピクセルの操作ボタンに、auto-hideの記号（小さなバッジ付きのピン）と10ピクセルの閉じる×印を、それぞれボタンの中央に置いて使う。auto-hide paneのheaderは、隣り合う28論理ピクセルのボタンに、単純な押しピン（再ドッキング）の記号と同じ×印を使う。操作ボタンは、控えめなhover・pressedの塗りを表示する。Dockingのドラッグ元は、すべて1つのDocumentを表す。tabのドラッグは、項目の能力の検査に従って、そのDocumentの並べ替え、group・rootへの移動、対象groupの分割、floatを行える。Dockingには、group単位のドラッグ、引き離し、ドッキング間の移動はない。下のcontent headerの操作とドラッグは、選択中のDocumentに作用し、それを含むgroupを動かすことはない。フローティングのnative windowは、プラットフォームが所有するタイトルのドラッグで動く。Windowsのフローティングウィンドウは、nativeのリサイズ枠を残し、標準のキャプションを隠し、Dockの面の上に32論理ピクセルの独自タイトル領域を確保する。このタイトルは中央揃えの16ピクセルの太字で、最小化・最大化・閉じる操作は持たない。tab・contentのクローズとシステムのクローズ（Alt+F4を含む）は、既存の能力の検査とクローズ拒否のlifecycleを保つ。他のbackendは、既存のnativeの装飾を保つ。対応するtabのコンテキスト操作は `Close`、`Close Others`、`Close Tabs to Left`、`Close Tabs to Right`、`Float`、`Auto Hide / Pin` である。各操作は、対応するポインタ操作と同じ能力の検査と、1つのモデルtransactionを使う。

宣言した空のgroupは、`show_when_empty` がtrueのときだけ表示され続ける。空のtab viewと枠を保ち、案内の文字は描かず、有効なドロップ先のままである。`show_when_empty` がなければ、空のgroupは取り除かれ、そのsplitは畳まれる。`compact_tabs` は、groupのtab viewに `Compact` の幅モードを選ぶ（`false` では `Equal`）。既定値は `true` である。各headerはcontentの幅を保ち、groupより広いtabはスクロールせずgroupの端でクリップされる。明示的に `false` にすると、使えるheaderの幅を200ピクセルの上限まで配分する。clear・resetの操作は、`can_close` を確認せずに表示中のpresentationを取り除き、宣言を保ち、宣言した既定値を決定的に復元する。

ドラッグの移動が変えるのは、独自のドロッププレビューの矩形と候補の対象だけである。ページcontentの親を変えたり、プレビュー用のモデルを反映したりすることはない。ドラッグ中のtabは自身のstripから離れ、それが選択中だった場合、groupは隣のDocumentを表示する。どちらも表示だけの変化でモデルを変えず、ドラッグを取り消すと両方とも元に戻る。ドラッグの途中で、項目のクローズ、選択、auto-hide paneの表示、フローティングウィンドウの移動などによってlayoutが変わると、利用者の操作でもアプリケーションの更新でも、ドラッグを取り消し、変わった後のlayoutを表示する。同じ押下の残りの移動と解放は何もしない。splitterのキー操作によるpaneの大きさの変更だけは例外で、ドラッグは続き、ドロップは変わった後のlayoutに適用する。完了すると、正規化した1つのモデルを確定する。すべての面の内外を問わず、対象が決まらないまま離すと、`can_float` が許せばDocumentをfloatし、そうでなければ取り消す。確定したドロップは、同じtransactionの中で、動かしたDocumentをモデルのactiveな項目にする。ドロップは、常にプレビューが示す場所に入る。対象は、描かれている場所でだけ決まる。rootのDock対象は、ポインタがmainの面の、4つの36論理ピクセルのroot端の対象矩形のいずれかの内側にある間だけ有効である（フローティングの面は、groupのコンパスだけを描き、解決する）。groupのCenterまたはSplitの対象は、ポインタを含む最も深いgroupの、5つのコンパスのセルのいずれかの内側にある間だけ有効である。ドラッグは、同じ `DockingControl` の別のウィンドウの面を対象にできる。スクリーン座標がない場合は、ドラッグ元の面だけが対象になる。

プレビューの形は、Centerでは対象group全体、Splitでは対応する半分、外側のDock対象では面の対応する半分であり、確定時の1:1のroot分割と一致する。見た目は、active/accentの塗り、既定の区切り線の枠、4論理ピクセルの枠の太さ、4論理ピクセル相当の角丸、0.4の不透明度を使う。hit testの対象にはならず、この装飾が解決した座標を変えることはない。

groupの5つの対象は、つながった124論理ピクセルの十字のコンパス（`SplitTop`、`SplitLeft`、`Center`、`SplitRight`、`SplitBottom`）で、36論理ピクセルの対象セルを5つ持つ。各36ピクセルの図は、4ピクセルの余白、既定の塗りと区切り線の枠、active/accentの線の文書の記号を持つ。Centerは文書全体を、Splitは分割方向の破線の中央線を持つ文書全体を、Dockはドッキングする側の半分の文書と、既存のcontentが移る場所の小さな四角を示す。root端の対象は、面の端に接し、各端の中央に置く。つながったコンパスの下地は、外側に2ピクセルの余白を持ち、5つのセルを枠線付きの1つの丸い十字としてつなぐ。対象の選択は、セルを選択色で大きく塗るのではなく、プレビューの矩形で示す。対象の図は入力を所有せず、ドロップを解決しない。コンパスは、面ではなく、解決した対象group（入れ子やフローティングのgroupを含む）の配置済みboundsの中央に置く。

root端の4つの対象（`DockLeft`、`DockTop`、`DockRight`、`DockBottom`）は、面を基準とする別の対象の集合である。root端の対象が、同じ向きのgroupのSplit対象と混同されたり、それを強調したりすることはない。どちらの集合もhit testの対象にならない。

個々のDocumentのドラッグでは、対象groupのtab stripの内側（headerのない余白を含む）にポインタがあると、そのgroupのCenterへの挿入に決まる。これにより、Centerへの挿入と同じgroup内の並べ替えで、実際のheaderの中点を使える。同じドラッグでも、コンパスの対象はセルの内側でだけ決まる。

Centerへのドロップは、tabの挿入位置も持てる。挿入位置は、表示中のheaderの中点から決まる。中点の左側ならそのheaderの前に挿入し、右側なら次のheaderへ進む。content本体の点には挿入位置がない。空のstripでは位置0になる。groupの唯一のtabをドラッグしている間の、そのgroupのstripも同じで、そこで離すとtabは元の場所に残る。stripの端とgroupの端の間の余白は、stripの端として扱う。ドラッグ中に隠れているtabは、この判定に加わらず、隣の表示中のheaderの端を境界に使う。同じgroup内の移動では、決まった位置を適用する前に、移動元を1回取り除く。プレビュー、強調、挿入marker、離したときの確定は、すべて同じ位置を使う。

Centerへのtabの挿入では、決まった境界の正確な位置に、2論理ピクセルの意味的なaccentのmarkerを1つ表示する。markerは、対象が変わったとき、またドラッグがどのように終わったときも消える。はみ出したheaderの境界がgroupの外にあるときは、groupの端に表示する。layoutやhit testingには参加しない。

## Auto-hideとフローティング

すべての面は、4つのauto-hide stripと1つの重ね表示paneを持つ。auto-hideの項目は、その1つのpaneに開く。別の項目を開くと、前の表示だけを閉じる。pinは、項目の実行時の優先側（最後にroot端へドロップした側、または最後にunpinした側）があればそれを使い、項目をその側のstripの末尾に加える。なければ、面の上での項目の配置済みboundsで側を決める。縦長の項目はLeftとRightの近い方、それ以外の項目はTopとBottomの近い方を選ぶ。paneのpin操作は、項目を同じ側のroot端にドッキングし、activeな項目にし、その側を優先側として記録する。優先側は実行時だけの状態である。V2のsnapshotの形は変わらず、保存された復帰状態のフィールドは引き続き受け付けるが、unpinでは参照しない。表示中のstripは、面のlayoutの中に自身の幅を確保する。面のmain rootはstripの内側に配置され、stripに覆われることはない。

auto-hide stripの項目は、タイトルを先頭にした、contentの大きさの側面tabである。項目の間隔は16論理ピクセルで、stripの外側の端に4論理ピクセルのmarkerを持つ。stripには背景がなく、markerは常に区切り線の色で表示する。markerとタイトルは、ポインタが項目の上にあるか押している間だけaccentのbrushになる。開いている項目やactiveな項目でも色は変わらない。LeftとRightのタイトルは時計回りに回転し、どちらも上から下へ読む。TopとBottomのタイトルは水平のままである。stripは文書のアイコンを表示しない。

Dockingのactive/accentの装飾（activeの枠とmarker、対象の記号、ドロッププレビュー、auto-hideのmarkerとpaneの枠）は、アプリケーションのThemeの `Primary` brushが値に解決される場合、それを使う。`Primary` が `PlatformDefault` に解決される場合は、プラットフォームのaccent色（Windowsの利用者のaccent、macOSのcontrol accent）を使い、themeの更新時に読み直す。

開いたpaneは、直交軸の方向では使える中央領域を満たす。Left/Rightの幅、Top/Bottomの高さの初期値は、使える中央の長さの3分の1である。ただし、現在の `DockingControl` がその項目の長さを記憶していれば、それを使う。リサイズ用のgripはpaneの内側の端にある。RightとBottomではリサイズの方向が反転する。長さは `DockItemId` ごとに保持し、`DockingControl` の寿命の間、閉じて開き直しても、pin・unpinしても保つ。paneの長さは、使える中央の長さから160論理ピクセルを引いた値（最小1）を超えない。この上限は表示だけを狭める。記憶した長さは変わらず、面が広がれば元の長さに戻る。初期値の3分の1が上限を超えるほど面が小さい間は、初期値を記憶せず、上限を超えない大きさになったときに決める。

stripの項目をクリックすると、paneが開き、その項目がactiveになる。同じ面でpaneの外側を押すと、項目を動かしたり閉じたりせずに表示を閉じる。stripも外側に含むが、stripの項目の左クリックは、その項目を開く操作である。その押下は下のcontentに届かない。paneの上で押したボタンを離すまでは、別のボタンをどこで押しても、外側の押下とはみなさない。閉じると、モデルでもその項目の表示が閉じる。アプリケーションがその項目を再びactiveにすれば、paneはまた開く。閉じた項目がactiveだった場合、モデルにはactiveな項目がなくなる。paneの閉じる操作は、`can_close` の能力に従って項目を閉じる。Escapeは、既存の入力経路がキーを届けられる場合に表示を閉じる。別の項目を開く、pinする、閉じる、ドラッグを始める操作は、前のpaneを閉じる。ドラッグが取り消されるか、何も動かさずに終わったときも、paneは閉じたままで、モデルでもその項目の表示が閉じる。ドロップによる変更をアプリケーションが `set_on_layout_change` の中で元に戻したときは、paneの表示は戻したモデルに従う。ドラッグの途中でlayoutか宣言が変わったときは、ドラッグを取り消し、paneの表示は変わった後のモデルに従う（開いていれば、また表示する）。`can_dock` が `false` の項目ではドラッグが始まらず、paneは開いたままである。paneの本体は、不透明な下地（ライトは#f3f3f3、ダークは#202020）に、半透明の白いdockの塗り（ライトは不透明度179/255、ダークは15/255）を重ねたもので、headerには同じ塗りをもう一度重ねる。paneは、activeの枠線、丸い外側の角、Documentの40論理ピクセルのタイトルheader（pin・closeの操作付き）を持ち、その下にページcontentを置く。headerの操作以外の部分からは、開いているDocumentだけのドラッグを始められる。

macOSとWindowsでは、floatingのモデルrootは、backendの実際の `Window` に載る。boundsは、モデルの正規化済みの論理デスクトップ `Rect` である。ウィンドウは、モデルの変更が確定した後にだけ表示する。対話操作で作るfloating rootは400×400論理ピクセルで、位置は個々のドラッグのポインタのオフセットから決まり、最小サイズは160×120である。作られたfloating rootに移るのは、ドラッグしたDocumentだけである。フローティングウィンドウの作成に失敗すると `DockLayoutError::FloatingHostUnavailable` を返し、元のレイアウトは変わらない。

nativeのクローズ要求は横取りする。閉じられない項目が1つでも含まれていれば、クローズを拒否する。そうでなければ、含まれるすべての項目を1つのモデルtransactionで閉じ、ウィンドウを取り除く。クローズ要求は、他のフローティングウィンドウが取り除かれた後でも、常に要求元のウィンドウに適用される。

現在のGTK4には、同等に使える `Window` の面がない。モデルだけのfloatingのsnapshotはGTK4でも有効だが、対話操作でnativeのフローティングウィンドウを作る要求は `FloatingHostUnavailable` を報告する。

## snapshotと寿命

`DockLayoutSnapshot::VERSION` は2である。snapshotは、全体でactiveな項目（省略可能）を含む、モデルの状態だけを持つ。宣言したcontrol、能力、native window、callback、記憶したauto-hide paneの長さは直列化しない。受け付けるのはversion 2のsnapshotだけである。古いversionと未知のversionは、型付きのエラーとして拒否する。version 1からの移行や既定値への置き換えはない。取り除かれた宣言のgroupは、正規化の間に修復する。残った項目は、閉じた状態とauto-hideの復帰状態を含めて、現在の宣言の既定値、または決定的に選ぶ代替のrootへ移る。

unmountは、操作を取り消し、プレビューを消し、フローティングウィンドウを閉じる。callbackが `DockingControl` の寿命を延ばすことはない。runtimeの構造、対象の解決、ウィンドウの扱いは [`docking_design.md`](../design/runtime/docking_design.md) で述べる。
