# Observableの参照の設計

関連仕様: [`../../specs/dsl_spec.md`](../../specs/dsl_spec.md) §3（store）、§4（`#[environment]`）、§5（`if let` / `match` のバインディング）、§9（所有者のpath、伝播）、§13 規則12–13、[`../../specs/theme_environment_spec.md`](../../specs/theme_environment_spec.md) §2。
関連設計: [`codegen_design.md`](codegen_design.md)、[`../runtime/state_management_design.md`](../runtime/state_management_design.md)。

この文書は、`elwindui-codegen` がObservableの所有者のpathをどうloweringするか（Issue #138）を説明する。公開contractを再定義しない。

## 1. 目標と境界

- viewがObservableに到達するすべての方法に、1つの依存モデルを使う。対象は、`#[bindable]` のフィールド、storeのsingleton、`#[environment]` の値、`if let` / `match` のバインディング、`for` の項目であり、任意に入れ子になったプロパティpathと、optional chainingを含むプロパティpathを扱う。
- 依存は**静的**なままである。codegenは、すべての属性と動的領域のsubjectについて、それが読む `(所有者のノード, プロパティ)` の組を正確に知っている。実行時のアクセス追跡はない。
- 通知の仕組みは1つである。`ObservableExt::subscribe_property_changed` / `Subscription` と、文字列をキーとする生成methodの `__resync_<owner>(property)` を使う。sourceごとのreactiveなengineはない。
- codegenは、すべての型が見えるとは仮定しない。別のcrateで宣言した型が必要な検査は、生成コードの形（traitの境界、getterとsetterの呼び出し）を通じてrustcに委ねる。

## 2. 表現

`crate::owner_path::OwnerPath` = root + segmentの列である。

- root: `Name(ident)`（後でcomponentに照らして決める）または `Store(型のpath)`。
- segment: プロパティ名 + `optional`（ソースがその後に `?` を書いたか）。

ドット区切りのDSLのpath（`ViewExpr::Path`）は、必要になったときに変換する（`OwnerPath::from_dotted`）。Rustの式（`ViewExpr::Expr`）の内側では、parserが、**最長**の所有者の連鎖をすべて、marker macro `__elwindui_owner_path!(name vm . document ? . title)` に置き換える（`lower_owner_paths`）。対象は、`ident(.field)+` または `TypePath::instance()(.field)+` であり、フィールドの間に `?` があってもよい。markerは、検証、依存の分析、出力を通じて、連鎖を1つの単位に保つ。外側の式は変えない（`vm.document?.title.unwrap_or_default()` は `.unwrap_or_default()` を保つ）。`format!` の引数の構造と、他のすべてのmacroのtokenも変えない。

rootが出力時に所有者でないmarker（closureの引数、ローカル変数、通常のフィールド）は、元のRustのフィールドアクセスとして出力し、他の式と同じように分析する。

ドット区切りのpathをこの仕組みで扱うのは、segmentが3つ以上のとき、または `#[environment]` のフィールドをrootとする2つのsegmentのときである。2つのsegmentの `#[bindable]` のpathは、以前からのコードの経路（`emit_path_get`）を保ち、同一のtokenを生成する。

## 3. 所有者のgraph

`codegen::OwnerGraph` は、生成するviewごとに、`once!` でないすべての属性（TwoWayのtargetを含む）と、`if` / `match` / `for` のすべてのsubjectから構築する。pathを解決すると、所有者のノードの連鎖になる。segment *i* はノード *i* が所有し、最後でないすべてのsegmentは、`<parent>__<segment>` という名前の、入れ子のノードを導入する。

| ノードの種類 | identity | 購読の所有者 |
|---|---|---|
| `Bindable` | 構築時に固定 | 以前からの `subscribe_stmts` → `__property_changed_subscriptions` |
| `Store`（`__store_<path>`） | プロセス全体 | 1つの購読 → `__property_changed_subscriptions` |
| `Environment` | 有効なEnvironmentのcellの値 | `OwnerSlot` |
| `Nested` | 親のプロパティの値 | `OwnerSlot` |

pathの依存の集合は、連鎖に沿ったすべての `(ノード, segment)` である。このため、`vm.document.title` を読む属性は、`__resync_vm("document")` と `__resync_vm__document("title")` の両方で再評価され、無関係なプロパティのために再評価される属性はない。

読み取りは、常にrootから連鎖を評価する（`self.vm.document().title()`）。slotが所有するのは購読だけである。optional chainingを含む連鎖は、`(|| -> Option<_> { Some(root.a()?.b()) })()` として出力する。

## 4. 置き換え可能な所有者: `OwnerSlot`

`elwindui_core::reactive::OwnerSlot`（`#[doc(hidden)]`）は、現在バインドしている `Rc`（比較している間にアドレスが再利用されないようにするため）、1つの `Subscription`、`OwnerSlotToken` として公開するgenerationのcounterを保持する。

slotのノードごとに、生成componentは、`__owner_slot_<node>`、dispatcherの `__owner_dispatch_<node>`（購読時に設置し、weakな結線のhandleだけをcaptureする）、`__rebind_<node>(&self, resync: bool)` を持つ。後者の処理は次のとおり。

1. ノードの所有者を、rootから `Option<Rc<_>>` として評価する。
2. `OwnerSlot::rebind`: 同じポインタなら何もしない。そうでなければ、generationを進め、古い購読を（`RefCell` の借用の外で）破棄し、新しい所有者をバインドし、`ItemObservation` のautorefを通じて購読する（`ObservableExt` でない所有者には購読がない）。
3. 変わったときは、ノードの子を再バインドする。`resync` のときは、それを通じて読むすべてのプロパティ `p` について `__resync_<node>(p)` を再び実行する。

dispatcherは、tokenが現在のものでない通知を無視する。このため、切り替えと競合した通知がviewに届くことはない。契機は次のとおり。

- 親プロパティの変更: 親の `__resync_<parent>(segment)` のarmが、再評価の前に `__rebind_<child>(false)` を呼ぶ（このarmが、すでにすべての依存先を再評価する）。
- Environmentの変更: フィールドの、既存のKeyのcellへの購読が、`recompute_<field>()`、次に `__rebind_<field>(true)` を呼ぶ。
- mount: dispatcherを設置し、親がslotを持たないすべてのslotのノードをバインドする（バインドは連鎖する）。
- unmount: 既存の購読の消去とともに、dispatcherを破棄し、すべてのslotを消す。

Observableからviewへの強参照はない。購読は、weakな結線のhandleをcaptureする。viewはslotを強参照で所有し、slotは観察対象の `Rc` を所有する。

<a id="5-stores"></a>

## 5. store（Stores）

`#[elwindui::store]` は、`elwindui_core::reactive::StoreInstance` も実装する。storeのrootは `<Path as elwindui::core::reactive::StoreInstance>::instance()` として出力するため、crate、別名、`use` にかかわらず、storeでない型はrustcが拒否する。storeのidentityが変わることはないため、storeのノードにslotは不要である。

## 6. TwoWay

所有者のpathであるTwoWayのtargetは、widget→modelのcallbackの中で、`owner_chain_evaluated_now.set_<last>(value)` を通じて書き込む。追加のresyncは行わない（setter自身の通知が、model→widgetの方向を動かす）。optional chainingを含む連鎖は、有効なtargetではない（検証、§13 規則12）。

## 7. 検証

`validate::check_owner_path` は、symbol tableから型が見える所有者のpathについて、規則12を実装する。対象は、未知のプロパティ、storeのrootがstoreであること、読み取り専用のtarget（`Computed` / `AsyncComputed`）、途中の型の形（`?` なしの `Rc<U>`、`?` 付きの `Option<Rc<U>>`）である。見えない最初の型で検査は終わり、その後は、生成したgetterとsetterの呼び出しをrustcが型検査する。所有者のpathのmarkerと、それに続くmethodの連鎖は、静的に分析できるviewの式として受け付ける。

<a id="8-if-let--match-bindings"></a>

## 8. `if let` / `match` のバインディング

parserは、`if let Some(name) = subject { A } else { B }` を `match subject { Some(name) => { A }, _ => { B } }` へ脱糖する。このため、1つの仕組みで両方を扱う。

- バインディング（`codegen::BindingInfo`: subject + 単一フィールドのtuple pattern）は、種類が `Binding` の所有者のrootであり、ノードは `__bind_<name>` である。バインディングは名前で指すため、viewごとに一意である。
- 読み取りのたびにsubjectを再びmatchする（`match subject { Some(name) => name, _ => return default }`）。このため、closureとTwoWayの書き込みは、常に現在の値に作用する。`return` は `guard_binding_reads` が閉じ込める。各resyncの属性を `BindingGuardSink` に集め、バインディングを読む場合は即時に呼び出すclosureで包む。これにより、バインドされていないarmは、それらの文だけを飛ばす。動的領域のrefreshも、条件やsubjectがバインディングを読むなら同じclosureで包む（#464）。templateのrefreshは複数の領域を1つの関数で更新するので、包まないと、値を返せない型の `return` になる。
- 早期の構築は、バインディングを読む属性を省く（`binding_free_node`）。バインディングの最初の再バインド（購読時の `__rebind___bind_<name>(true)`）が、それらを設定する。
- バインディングのslotは、`__refresh_dynamic_regions` の先頭で再バインドする（subjectの変更は、必ずその領域をrefreshする）。`BindingValue` のautorefは、`Rc` のpayloadをidentityでバインドして観察する。通常のpayloadにidentityはない。パスの実行中に要求された再バインド（自身のresyncが領域をrefreshした場合）は、`OwnerSlot::begin_rebind` が記録し、パスを繰り返す。繰り返しのパスでは、通常のpayloadが変わったとみなすのは、所有者との間の遷移のときだけである。このため、パスは終了し、それでも実際のsubjectの変更は適用される。
- identityは構造的である。variantが同じである間、armは維持する。planningの前に、`isolate_binding_receivers` は、バインディングを固定の `#[bindable]`/`#[param]` 入力として受け取るすべてのelementを、armの中の深さにかかわらず、同じsubjectとpatternを持つ、armが1つの領域に置き換える。このため、受け手は、それ自身の遅延実体化するleafになる。identityが変わると、バインディングの再バインドがそのleafのcacheを捨て、領域のrefreshがそれを作り直す（古いものはunmountする）。外側のlayoutと兄弟は、identityを保つ。型が分からないelementは、束縛そのものを読む式を渡された場合も受け手とみなす。ほかのelementの中にある、受け手でないelementは、その場で再同期する（cacheを捨てると、外側のelementが古いものを持ち続ける）。
- 領域のrefreshの途中で束縛が読めなくなることがある。先に構築したelementの`on_mount`が、armのsubjectを変えた場合である。`guard_region_refresh` は、そのrefreshを打ち切り、それまでにcacheへ入れたelementをunmountする。表示は、その変更が要求した次のrefreshが揃える。`for` の行も同じで、行を作るclosureは空の行（`DynamicChild::default`）を返して打ち切る。行が持つelementは、slotが置くまで `UnplacedElements` が所有し、置かれずに捨てられた行のelementはunmountする。打ち切った行は再利用せず、次のrefreshが作り直す。行は、要素を構築する前に、領域と属性が読む値の購読を始める（`RowUpdate`）。構築中や更新中に届いた変更は、それが終わってから反映する。semantic brushのテーマ変更も同じである。componentを構築する行では、行自身の項目だけを読む属性もこの仕組みを使う（`ViewCtx::row_builds_components`）。`match` のsubjectと `for` のcollectionが借用するフィールドは、armや行の構築前に借用を終える（`emit_match_subject`）。
  - 受け手は、部分木全体とともに、その場で1つの**受け手の単位**として実体化する（`lazy_branch_plan`。Issue #360は、兄弟が何であっても、すべての `if`/`match` の分岐のリテラルのelementをそうした単位にした）。受け手自身が、親の保持するelementである。このため、layoutの属性、添付プロパティ（`Grid::row`/`Grid::column`）、modifier、contentの行き先は意味を保ち、wrapperのelementは存在しない。単位のすべてのelementは自身の遅延cacheを持つため、他の遅延leafと同じように再同期する。作り直すときは、単位のすべてのcacheを捨てる（入れ子の領域の分岐と、内側の受け手の単位を含む）。
  - 部分木の内側の動的領域は、単位のmarkerのままである。それらのslotと、hostのelementごとに1つのcell（最後にrefreshした対象の、cacheしたelement）は、view自身のslotの隣に保存する。componentのフィールド、またはtemplateローカルのバインディング（`receiver_unit_storage`）である。view自身の領域の後、refreshのたびに、各単位のhostをたどる（`emit_receiver_unit_refreshes`、外側の単位が先）。cacheしたhostが前回と異なるelementのとき（受け手を作り直した、またはなくなった）は、まず、そのhostのすべての領域を、自身のslotを通じて古いelementから解放し、その後、すべての領域を新しいelementの中へ構築する。構築の前にすべての領域を解放することで、各領域の挿入位置が正しく保たれる。挿入位置は、先行する兄弟の現在の範囲を数えるためである。実体化していないhostは飛ばす。
  - 部分木のelementの子にある `let` の参照は、子が1つの領域として計画する（`desugar_receiver_refs`）。このため、単一の `let` のインスタンスは、identityとアクセサを保つ。新しい受け手が受け取る前に、古いhostがそれを解放する。contentがscalarかもしれないhostは、空のplaceholderを表示することで、それを返す。
  - elementを受け手にするのは、本物の固定入力（ここで既知の型の `#[bindable]`/`#[param]`）だけである。束縛そのものと、束縛を通して読む値のどちらも数える。複数の束縛を読む受け手は、どの束縛が変わっても作り直す。viewでは、それぞれの束縛の再バインドがcacheを捨てる。行では、束縛ごとのarmを重ねる。束縛が外れる間、このarmは要素を持たない。単一contentのhostは、そのとき前の要素を残す（`RowBranch::first_child`）。`EnvironmentScope` はelementではなく、その場で再同期するので、受け手にしない。バインディングが与える、通常の可変の `#[prop]` は、その場で更新する。ここで既知でない型では、バインドした値自体を渡すことを、受け手とみなす。
  - `EnvironmentScope` の内側では、領域は他と同じく遅延のままである。leafは、mountの前に、scopeが保持する `EnvironmentContext` を復元する。
  - 領域のもう一方のarm（`GONE_RECEIVER_PATTERN`）は、何も表示しない。contentが1つの親の下でも同じである。このarmを選ぶのは、同じpatternを持つ外側のarmを離れる途中だけなので、refreshを打ち切る。
  - componentの既定のControlTemplateの本体を分離するのは、`lower_template_body` だけである。
- `OwnerSlot::rebind` は、古い購読と所有者を解放する前に、新しいバインディングを確定する。その解放の間、または `subscribe` の間に再入した再バインド・消去が優先し（最後に開始した呼び出しが勝つ）、外側の呼び出しは、slotを入れ子の呼び出しが残した状態のままにする。`begin_rebind` は、再入した要求を記録し、生成したパスが繰り返す。このため、subjectの変更を失うことはない。

## 9. その他のloweringの文脈

- **`for` の項目:** closureの引数であるrootは、`OwnerNodeKind::Item` である。項目の入れ子の連鎖を読む属性は、項目ごとのobserver（`for_item_nested_observer`）を得る。これは、途中の所有者ごとに1つの `OwnerSlot` と、1つのrefresh closureからなる。refresh closureは、項目からすべての段階を再評価し、slotを再バインドし、属性を再適用する。項目と、すべてのslotの所有者が、その契機になる。observerは、項目の `DynamicChild` が所有する（`__dynamic_item_subscriptions`）。listenerは、refreshをweakに参照する。
- **遅延view:** 隠しcomponentは、元のcomponentの、バインド対象でないreactiveなフィールドを、暗黙の弱い所有者を通じて解決する（`counter.count` → `__view_owner.counter.count`）。このため、元のcomponent自身のプロパティの通知が、入れ子の所有者と同じように、それを再バインドする。storeとbindableのrootは、他のviewと同じように動く。
- **不透明なmacro:** `owner_path::rewrite_owner_paths_in_tokens` が、macroの引数の中から、所有者のpathのtoken列を見つける。依存の分析は、それらをmarkerと同じように扱い、書き換えの処理は、解決した各々を読み取りに置き換える（他のtokenは変えない）。イベント処理とhookでは、式の位置のmacroも文の位置のmacroも同じ処理（`rewrite_opaque_macro`）を通り、続けて `replace_name_in_tokens` が、テンプレートの親の別名を親の参照に置き換える（Issue #466）。フィールド（`x.control`）、フィールドの見出し（`control: 1`）、名前付き引数（`control = 1`）、pathの一部（`control::f`）は別のものなので、変えない。引数の中で束縛された名前は、`macro_scope::hide_bound_names` が有効範囲をたどって先に別名へ変え、置き換えの後に戻す。引数全体を式の並びとしても文としても読めないマクロでは、前から順に、pattern（`=>` の前、または `if` の条件付き）、item、式として読める部分を取り出し、どれでもないtokenは1つずつそのまま渡す。括弧の中は同じ手順で読む。itemの中では、storeのpathだけを置き換える。
- **`for` の項目の中の分岐:** 行の `if`/`match` は、行が持つ領域である。選ばれたarmの番号と、取り出した値のidentityが変わったときだけ、armの中身を作り直す。同じarmの間は、行のobserverが属性だけを更新する。armの購読はarmの `DynamicChild` が持ち、armとともに解放する。実体は [codegen_design.md](codegen_design.md) の「行の中の領域」を参照（Issue #468）。
- **`#[computed]` のowner path:** `view!` と同じ所有者のgraphに加える。所有者の変更は、再計算、通知、表示の更新の順に処理する。式の書き換えは `FieldRefRewriter` が行い、依存の収集と分けない（Issue #468）。
- **`if` の条件:** `parse_condition` が `{` までの全体を1つの式として読む。属性の値と同じ依存の分析を通るので、比較や論理式が読むすべてのpathとフィールドが、条件の依存になる（Issue #466）。
- **置き換え可能なControlTemplate:** templateの親のプロパティは、種類が `TemplateParent` のrootである（既存の `TemplateProperty` の橋渡しを通じて読む。それ自体が `Option<Rc<U>>` であるプロパティは、optional chainingができる。修飾なしの既定templateの形式では `OwnerPath::root_optional`）。`template_owner_observers` は、すべてのtemplateのインスタンスに、所有者のノードごとに1つの `OwnerSlot` を与える。それを `__elwindui_owner_rebind` が再バインドする（`BindingValue` を通じてidentityを確認する。再バインドしたバインディングを固定入力として受け取る、遅延armのleafは捨てる）。templateが読むプロパティへの通知は、templateの通常のrefreshを呼び、refreshは再バインドから始まる。すべてはインスタンスの `__subscriptions` が保持し、そのunmount hookが解放する。Coreの `TemplateProperty` のcontractは変わらない。

## 10. 採用しなかった代替案

- **実行時のアクセス追跡（SwiftUIのObservation）:** 静的な依存モデルと、部分更新の保証に反する。
- **`TypeName.field` というstoreの構文:** 型名に対するドットアクセスの例外を導入し、型名を推測する規則が必要になる。
- **store専用の `#[store]` フィールド属性:** bindableの概念と重複し、singletonに、本来持たない、componentごとのidentityを与える。
- **読み取りのために現在の所有者をcacheする:** 変更とその通知の間に、読み取りが古い所有者を観察する可能性がある。rootから読めば、常に一貫する。
