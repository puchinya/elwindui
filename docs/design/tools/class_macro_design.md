# `#[class]` macroの実装設計

関連仕様: [`../../specs/macro_class_spec.md`](../../specs/macro_class_spec.md)。agent向けの実装の不変条件は [`../../agents/class-model.md`](../../agents/class-model.md) にある。

## 展開モデル

macroは、classの宣言と、対になる実装を解析し、公開のclass contractを検証する。その後、そのcontractが要求する、具象の格納領域の型、拡張traitの実装、ancestorへの転送の仕組み、コンストラクタ、生成アクセサを出力する。

通常のclassとroot classは、自身の拡張traitを生成する。classの形はこれだけである。`trait_only`（格納領域のないinterface）、`struct_only`（既存のtraitを実装する格納領域）、`abi_props`、`no_ancestor_forward` の各modeは、それらのためだけに存在した、class interfaceの橋渡しのmacroと `__elwindui_inherit_<Name>_skip!` の入口とともに、Issue #313が取り除いた。`#[class]` と `#[component]` の引数のparserは、取り除いた各modeを名前で拒否し（`REMOVED_CLASS_MODES`）、`trait` 項目はclassの形として拒否する。

生成した `#[class]` の実装へloweringされるviewのcomponentは、対になる `#[overridable]`/`#[overrides]` のmethodの情報を、この同じ展開の境界を通じて渡す。ancestorへの転送と実行時の仮想呼び出しを所有するのは、引き続きclass macroだけである。componentのcodegenが、並行するvtable、転送の表、method名ごとの経路を作ることはない。

## ancestorへの転送（Ancestor forwarding）

生成した `__elwindui_inherit_*!` macroが、moduleとcrateの境界をまたいでancestorの連鎖を運ぶ。`#[overridable]` は、転送が使う動的なアクセサを出力する。`#[overrides]` は、subclassの実装を経由させる。sealedなメンバーは、overrideの経路を省く。

**ancestorのtraitの解決: `__ElwindUIOwnExt`（PR #164のreviewの指摘A2）**: 各class自身の `macro_reexport_mod_ident` のwrapper module（`__elwindui_macros_of_<bare_name>`）は、安定した隠しの別名 `pub use <ClassName>Ext as __ElwindUIOwnExt;` を公開する。子孫は、ancestorのtraitを、この別名 `<ancestor's own module prefix>::__ElwindUIOwnExt` だけを通じて解決する。同じcrateのregistryの参照や、命名規約による推測は使わない。汎用引数の付け直し（子孫自身の `inherits = Parent<Concrete>` の末尾の型引数。通常の `use` 自体では運べない）は、以下の仕組みが扱う。

pathの解決も、全体を通じて同じ規律に従う。各呼び出し側が、*自身*が確実に持つ情報（自身の `inherits = ..` 引数の文字列。対象の既存のwrapper moduleを通じて到達する。`path_module_prefix`）から、その都度計算する。後に任意の第三のcrateから再展開されるmacroの本体へ、一度だけ埋め込むことはない。

**registryに依存しない汎用引数の付け直し: `__ElwindUIOwnExtBound`/`__elwindui_apply_own_ext`（PR #164の指摘A5）**: 子孫自身の `inherits = Ancestor<Args>` の末尾の汎用引数を、ancestor自身の `{Name}Ext` trait（`ParentExt<T>`）に付け直す。以前の版は、これを同じcrateのregistry（`same_crate_classes`）で決めていた。このregistryは、別の `cargo build` のプロセスでは空であるため、crateをまたぐと機能しない。そこで、proc-macro時とmacro展開時の2つの仕組みで置き換えた。2つに分けたのは、Rustが、supertraitの境界の位置でのmacro呼び出しを許さない（`trait X: some_macro!() {}` は構文解析のエラー）ためであり、単一のmacroのprotocolでは両方の呼び出し箇所を扱えない。
- **境界の位置**（子孫自身のsupertraitの境界）: classが管理するすべてのancestorは、`__ElwindUIOwnExtBound_<bare_name>` を生成する。これは、ancestor自身の汎用引数の一覧と*まったく同じ*一覧で宣言し、ancestorの本物の `{Name}Ext` traitをsupertraitの境界に持つ、`#[doc(hidden)]` のwrapper traitである。その本物のtraitを実装する*任意の*型への包括的なimplが、これを満たす（宣言したstructだけへの狭いimplではない。`Shape`/`Control` のような多段の子孫も、文字どおり `UIElement` ではないが、`UIElementExt` を実装する）。子孫自身の境界は、このwrapperを通じて解決する（`ancestor_own_trait_bound`）。macroではなく通常のtraitであるため、通常のRustの汎用の解決が期待するとおりに、境界の位置に参加する。
- **経路の振り分けの位置**（子孫自身の具体的な汎用引数のtokenを、再帰の先へ渡すかどうか）: classが管理するすべてのancestorは、`__elwindui_apply_own_ext_<bare_name>` も生成する。呼び出し側の具体的な汎用引数のtokenをそのまま返す、macro展開時の方針macroである。再帰の各段階は、他のすべてがすでに埋め込まれた、一意な名前の新しい継続macroを生成する。継続macroは、方針macroが解決したtokenだけを受け取り、最後の入口macroの呼び出しへ埋め込む。

どちらの仕組みも、`same_crate_classes` や、他の同じcrate専用のregistryを参照しない。また、再帰している特定のancestorと無関係に、汎用引数を一律に付け足すことも、落とすこともない。

**再帰的な転送も振り分けの方針を使う: `AncestorRoute`（PR #164の指摘A6）**: 前述のA5が扱うのは、*直近*の `inherits = ..` の辺だけである（`expand_impl` 自身の前置き。classごとに、そのclass自身の生成時に1回解決する）。しかし `build_inherit_macros` は、将来のあらゆる深さの子孫が*再利用*する、分類のmacroを生成する。class `D`（`inherits = Concrete<T>`）自身の分類の処理が、後の子孫 `E`（`inherits = D`）のために終端に達したとき、その終端は、`D` を*越えて*、`Concrete` 自身の本物のinterfaceへ転送する必要がある。以前の版は、そこでも、A5が直近の段について置き換えたのと同じ、同じcrateのregistryによる推測で、解決したtraitをリテラルのtokenとして埋め込んでいた。これは、`Concrete` がたまたま `D` と同じcrateにあるときだけ正しかった。
- `AncestorRoute` は、親の名前と `concrete_args`（`rewrite_crate_segment` で処理した、`inherits` の末尾の汎用引数）だけを持つ。親のtrait、型、macroのpathは埋め込まず、次の「型の隣のmoduleの連鎖」で到達する。
- `build_inherit_macros` は、それを使って、classごとに1回だけの固定の継続macro `__elwindui_continue_recursive_inherits_of_<bare_name>` を生成する。将来いくつの子孫が到達しても、classごとに*1回*だけ生成する。呼び出しごとの名前では、別の子孫が同じ段に2回目に到達したときに衝突する。
- 分類自身の終端の本体は、この継続macroを、`Concrete` 自身の方針macro `__elwindui_apply_own_ext_*!` を通じて呼び出す。方針macroは、継続のpathとともに、`D` 自身のmoduleのpath、`$SubType`、末尾のoverrideのtokenを受け付ける2つ目のarmを持つ。これらは、`D` 自身のproc-macro時ではなく、実際の子孫の連鎖がこの段に到達して初めて分かるためである。
- registryに依存した以前の解決 `ancestor_own_trait` は、完全に削除した。
- 回帰の対象範囲: `crates/elwindui/tests/class_chain_cross_crate.rs` の `GenericOrdinaryDeepDerived`（汎用の通常のancestorの下の*2つ目*の段、T20）と、生成した再帰の情報が、解決したtraitを埋め込まずに方針macroを呼ぶことを示す、macro展開レベルのテスト（`class.rs` 自身の `recursive_forwarding_metadata_uses_the_next_ancestors_own_policy_macro`、T21）。

**型の隣のmoduleの連鎖（#143）**: 継承の連鎖のmacroは、どれも先頭に `[そのclass自身のmoduleのpath]` を受け取る。classのpathがどこから見えるかは、呼び出し側だけが知っているためである。`__elwindui_macros_of_<Name>` は、連鎖のmacroに加えて次を再exportする。
- `__elwindui_parent`: 親の `__elwindui_macros_of_<Parent>`。
- `__ElwindUIConcrete`: class自身の型の別名（`pub type`）。再exportではないので、classの可視性がmoduleより狭くてもよい。

各段は `<module>::__elwindui_inherit_Name_classify!` のように自分のmacroを呼び、親へは `<module>::__elwindui_parent` を渡して進む。`__elwindui_parent`の元は、classの隣に置く`__elwindui_parent_of_<Name>`である。`inherits`のpathは、利用者が書いた場所でしか解決できないためである（`use some_crate as external;`の別名や、crateと同じ名前のmodule）。この`use`と、classの`__elwindui_macros_of_<Name>`は、親の方針macroの`@link`が書く。pathの最後のmoduleに基底がないとき、見つからない`__elwindui_macros_of_<Parent>`などの名前がエラーに出る。途中のmoduleがないときは、そのmoduleの名前を挙げる`unresolved import`も出る。

親が自分のcrateのclassかどうかは、`inherits`のpathが`crate`から始まり、かつ同じ名前のclassが自分のcrateに登録済みであることで決める。別のcrateに同じ名前のclassがあっても取り違えない。自分のcrateのclassを`self`、`super`、`extern crate self as me;`の別名から書いた誤りは、`#[class]`が報告する。`use`で付けた別名と、`w::Base`のような相対pathの`w`は、自分のcrateのmoduleか別のcrateかをmacroからは見分けられないので、別のcrateとして扱い、rustcに確かめさせる。各classの`__elwindui_macros_of_<Name>`は、`pub(crate)`の定数`OF_THIS_CRATE`を持つmodule `__elwindui_origin`を持つ。派生classは、このmoduleをglobで取り込む定数式を生成する。`OF_THIS_CRATE`が見えれば基底は自分のcrateのclassなので、`crate::`から書くように求めるエラーを、書いたpathの位置に出す(`base_path_check`)。別のcrateからは見えないので、別crateの別名は通る。

ただし、別crateの別名は、そのclassを`view!`の要素に使う場所でも同じ名前が見えている必要がある。props macroは親のpathを書かれたとおりに持ち、使う場所で解決するためである。

途中の型のpathを埋め込まないので、基底が非公開のmoduleにあっても、その派生が見える場所なら、同じcrateからも別のcrateからも継承できる。crate rootのpathも使わない。

**rootの子孫（PR #164の指摘C2）**: root class（`inherits` がまったくないclass。例えば `UIElement`）は、`as_ui_element(&self) -> &Self` を公開する。戻り値の型がroot自身の具象型に固定された、必須のtrait methodである。すべての子孫の分類macroは、別に受け渡す `$RootConcrete` macro引数（root自身の具象のpath。`#[macro_export]` した本体は自身でそれを名指しできないため、各呼び出し側が、自身の完全修飾の `inherits=` の文字列からその都度与える）を通じて、それを `self.base.as_ui_element()` へ転送する。実行時の対象範囲: `crates/elwindui/tests/class_chain_cross_crate.rs` の `BridgeFixtureRoot` -> `BridgeFixtureConcrete` -> `BridgeFixtureDerived`（crateをまたぐ）。

生成したmacroは、完全修飾のpathを使う。`$crate` は、宣言したcrateを指さなければならない箇所で保つ。意図して利用側のcrateを指すtokenは、展開の間に書き換える。

## 構築

`construct` が、コンストラクタ引数の唯一の源である。展開は、`new` を生成し、割り当ての後にweakな自己参照のhandleを初期化し、そのhandleを通じてオブジェクトを安全に強くできるようになった後にだけ、`on_constructed` を呼び出す。

展開は、無条件の2つ目のコンストラクタ `__new_unmounted` も生成する（elwinduiのlifecycleのrefactoringの追跡Issue #80のCI-7、`docs/design/runtime/component_lifecycle_design.md` §4f）。`new` と同じ割り当ての段階から、末尾の `on_constructed` の呼び出しを除いたものである。これは、呼び出し側（現在は `EnvironmentScope` 自身の生成コードだけ）が、構築に自動でmountさせるのではなく、オブジェクトを構築してから、特定の `EnvironmentContext` に対して `mount(environment)` を明示的に呼べるようにするために存在する。両方のコンストラクタを常に一緒に出力する。どちらかを選ぶclass単位のflagはない。この選択は、型ではなく呼び出し箇所に属するためである。

手書きの `new` または `__new_unmounted` は、生成した所有の手順と競合するため、拒否する。

<a id="registry-and-analysis"></a>

## registryと解析

項目をまたぐclassの情報は、コンパイル単位のregistryに保存する。別々の利用側のcrateが互いを汚染しないように、キーを付ける。ソースの順序への依存は最小にするが、rust-analyzerは、通常のrustcでは起きない順序で、不完全なファイルを展開することがある。

rust-analyzer用のshadowの展開は、rustcの出力を変えずに、名前解決に十分な生成の構造を提供する。利用者の宣言のspanは、可能な範囲で、生成した公開の項目と転送の呼び出しに維持する。このため、診断とbreakpointはソースを指す。

rust-analyzer用の`Deref`は`base_deref`が作る。基底は派生より可視性が狭くてもよいが、`type Target`に基底の型を直接書くと、その場合にE0446になる。そこで、基底の型はprivateなtraitの関連型に置き、`Target`にはそのtraitの境界で決まる型パラメータを書く。

## 形状macroのprotocol（`__elwindui_props_*!`）

すべてのclassは、`__elwindui_props_{Name}!` の宣言的macroも出力する。これは、`__elwindui_inherit_*!` がancestorの連鎖を運ぶのと同じcrateの境界をまたいで、DSLから見えるプロパティの範囲を運ぶ（`elwindui-codegen` は、本物の組み込みに対するローカルの `TypeInfo` を持たない。持つのは、テストの、同じcrateのDSLのfixtureだけである。このため、registryの項目の代わりに、このmacroに対して構築する）。各問い合わせは、2段の `@x`/`@x_from` の組である。入口が、`$origin` にこのclass自身の名前を入れ、`_from` の形式へ渡す。`_from` は、リテラルのプロパティごとのarmに一致するか、一致しない名前を、変更せずに親自身のmacroへ転送する。このため、終端の `compile_error!` または包括的なarmに達した時点でも、`$origin` は、使用箇所が実際に書いた型を指す。

- `@set`/`@set_from`: 通常の（添付でもcontentのコレクションでもない）プロパティに代入する。`wrap_prop_value` の、プロパティごとの変換を使う（`String` には `&`、`Brush`/`Color` には `.into()` と、宣言型に応じた `Some(..)` を付け、通常の型は変更せずに渡す）。
- `@set_with_environment`/`@set_with_environment_from`: ノードの有効な `EnvironmentContext` を運びながら、プロパティに代入する。`#[prop(semantic_brush, ..)]` のarmは、`BrushStyle` を解決し、`PlatformDefault` を `@clear` に対応付ける。通常のプロパティは、変更せずに `@set` へ委ねる。`#[text_style]` は、注入するフィールドに対応するarmを加え、`foreground` だけを意味的とする。
- `@is_semantic_brush`/`@is_semantic_brush_from`: `#[prop(semantic_brush, ..)]` または `#[text_style]` から得る、真偽値の能力の問い合わせに展開する。コード生成器の側にプロパティ名の一覧を持たずに、意味的なEnvironmentの購読を設置するために使う。
- `@clear`/`@clear_from`: プロパティを、宣言したプラットフォームまたはプロパティの既定値に戻す。意味的な `@set_with_environment` のarmは、Coreで具体的なbrushを作り出すのではなく、`ResolvedValue::PlatformDefault` をここに対応付ける。
- `@routed`/`@routed_from`: `#[routed]` のcallbackを登録する。DSLが与えた、そのままのclosureを包む、bubblingのadapterを構築する。
- `@attached_set`: `#[attached]` のプロパティのsetter。1段だけである（ancestorへの転送はない。DSLの `Owner::field` 構文は、常に所有するclassを明示的に名指しする）。
- `@children`/`@children_into`: 修飾なしの入れ子の子elementを、`#[content(..)]` が名指しするプロパティへ接続する。宣言したclassが見つかるまで連鎖を上へ転送する。
- `@children_erased`/`@children_erased_into`: すでに `Rc<dyn UIElementExt>`（または別の、型を消したcontentのtrait）である子のための、同じ情報から選ぶ行き先である。この経路は、値を変更せずに、宣言した拡張traitを呼ぶ。このため、crateをまたぐscalarのcontentが、trait objectに対して `into_ui_element_node()` の変換を試みることはない。これは受け渡しの詳細であり、2つ目のcontentモデルではない。
- `@content_shape`: 有効なcontentプロパティの宣言した形から、呼び出し側が与えた、scalar用・コレクション用のloweringのblockの1つを選ぶ。codegenがこれを使うのは、外部のclassにローカルのフィールドの表がないときだけである。判断は、引き続き `#[content(..)]` の情報とフィールドの型から得る。
- `@content_lazy`: 有効なcontentプロパティが `#[content(name, lazy)]` と宣言されていれば、呼び出し側が与えた2つのblockの1つ目を、そうでなければ2つ目を選ぶ。class自身の `#[content(..)]` が決め、なければ、問い合わせを親へ転送する。
- `@content_slot_type`: `@content_shape` に対応する、型の位置での問い合わせである。外部のscalarのcontentの行き先には `()`、コレクションの行き先には `DynamicChildSlot<T>` を選ぶ。宣言したclassがcodegenのcrateの外にあるときも、生成する格納領域を情報に基づいて決められる。
- `@field_type`/`@field_type_from`: **型の位置**で、宣言したプロパティに与えられた本物のRustの型に展開する（`elwindui-codegen` の `resolve_effective_fields`/`synthesize_external_base_fields`、Refs #90）。本当に外部の基底から継承した属性の値を、名前だけで転送する利用側のcomponent（`#[elwindui::component(inherits Control)]` での `padding: padding`、dsl_spec.md §3の `ContentControl` のパターン）は、`padding` の宣言型を読むローカルの `TypeInfo` を持たない。このため、合成したフィールド自身の `FieldDef::ty` は、代わりにリテラルの文字列 `elwindui::core::__elwindui_props_Control!(@field_type padding)` になる。`generate_view` の `syn::parse_str::<syn::Type>` は、型の位置の任意のmacro呼び出しを、通常の `syn::Type::Macro` としてすでに解析するため、下流での特別な扱いは不要である。プロパティごとのarm、転送、終端の `compile_error!` の形は `@set` と同じであり、同じ `takes_set_arm` の対象のプロパティの集合に限る（routed・添付・contentのコレクションのプロパティには、structのフィールドが保持できる、単一の設定可能な「値の型」がない）。
- `@content_item_dyn`/`@content_field_get`: ローカルの `TypeInfo` がない、contentのコレクションのフィールドに対する、動的（`for`/`if`/`match`）領域の差分反映を支える、crateをまたぐ問い合わせである。
- `@content_item_type`/`@content_dynamic_host`: 生成componentのコレクションの問い合わせである。具象の `Vec<Rc<T>>` は、`T` を動的slotの項目の型として維持し、生成componentの `DynamicChildHost<T>` のadapterを公開する。`dyn Vec<..>` へ型を消してはならない。frameworkが所有する生存中のコレクションは、引き続き `@content_item_dyn` とそのgetterを使う。この区別は、componentやcrateの名前ではなく、宣言したcontentの形から得る。生成するhostは、現在、直接宣言したcontentのフィールドに対してだけ出力する。継承だけの、生成したcontentのhostの転送は、後続のIssue #194で追跡する別の機能である。
- `@assert_undeclared`/`@assert_declared`: コンパイル時の、衝突と指定の検査である。使用箇所から参照するのではなく、classの宣言の隣の、項目の位置に出力する。

宣言したプロパティの本物のsetterに合うように値を整える方法を知るのは、`@set` の `wrap_prop_value` だけである。名前だけで転送したフィールドの値が、（通常の呼び出し箇所が与える、そのままの・リテラルの形ではなく）すでにその形になっている場合、`@set` を呼ぶ前に正規化するのは、`elwindui-codegen` 自身の責務である。`codegen.rs` の `emit_resync`/`emit_external_attribute_sets`/`build_component_args` 自身の `ty.contains('!')` の分岐を参照。

### 継承したプロパティへのアクセスのarm（#166）

`@inherited_get $recv, name` / `@inherited_set $recv, name, value` /
`@inherited_op_assign $recv, name, op, value` は、派生生成componentの`view`内の裸名を宣言元の祖先へ
解決するためのarmである。宣言した側のarmは、下の`__elwindui_as_own_ext`を通じて自classのaccessorを呼び、
呼び出し側のtrait importに依存しない。このclassが`@set`対象として宣言した(`routed`以外の)propertyは
`$recv.name()` / `$recv.set_name(value)` / 「getterで取得した一時値へ元の`op=`(単一token`$op:tt`)を
適用してsetterへ渡す」へ展開し、それ以外の名前は親classのshape macroへ転送する。親を持たない終端では、
元の裸の名前(`name` / `name = value` / `name op= value`)をそのまま返し、未宣言名をpropertyとして
推測しない。生成componentは公開writable Propだけをclass propertyとして
宣言するため、`#[state]`・computedはこの経路では解決されない。`#[param]`は`#[fixed(name)]`(読み取り専用の
コンストラクタ入力)として宣言され、`@inherited_get`だけが宣言元のgetterへ解決する(`@set`・`@field_type`等の
property protocolには参加しない)。派生componentへ自動転送された基底の必須入力を裸名で読むための経路である。

**`__elwindui_as_own_ext`(Issue #445)**: すべてのclassは、自分自身を`&dyn {Class}Ext`として返す隠しinherent
method `__elwindui_as_own_ext(&self)`を持つ(`codegen::own_ext_object_ident`)。shape macroのarmは、
`$recv.__elwindui_as_own_ext().name()`の形でaccessorを呼ぶ。exportしたmacroから自classの`{Class}Ext`を
pathで名指しすることはできない。proc macroは自分が展開されるmoduleを知らず、`$crate::{Class}Ext`は、traitが
たまたまcrate rootから見えるときにしか存在しないためである。trait objectのmethodは、supertraitのものも含めて
traitをscopeに入れずに解決でき、inherent methodも同じなので、基底がsubmoduleや別crateのsubmoduleにあっても、
何段上の祖先が宣言していても解決できる。crate rootでの再exportは要らない。

`@initial_with_environment $recv, name, value, environment`(Issue #166)は、派生componentの`view`のrootが、
埋め込んだ基底(`$recv`はその参照)にmount前の初期値を設定するための経路である。各classは自分が宣言した名前だけを、
自分の値に自分のtraitで設定し、それ以外の名前は自分の`base`(`&$recv.base`)と共に親classのshape macroへ転送する。
派生classは祖先のtraitをすべて実装しているわけではなく、隠しinitial setterも委譲されないため、受け手を宣言元の
値そのものにする。

- `#[prop]`・`#[text_style]`のpropertyは、そのclassの`@set_with_environment`で設定する。semantic brushの
  propertyはここでは設定しない(下の`@initial_brush_with_environment`で設定する)。
- `#[fixed(name: Type, default)]`(既定値付きのコンストラクタ入力)は、隠しinitial setter
  `__set_initial_param_<name>`で設定する。値はconstructor ABIと同じく宣言型で変換する
  (`String`/`Vec`は`.to_string()`/`.to_vec()`、`Option<T>`は`Some(..)`で包み、`None`はそのまま)。
  `Option<String>`は、文字列と`Option<String>`のどちらも受け取る(#464)。生成側はどちらかを知らないので、
  `Option<String>`にも`to_string`を与えるtrait `OptionalText`を取り込み、
  `Option::<String>::from(value.to_string())`とする。method探索が、`Deref`と固有methodも通常どおり扱う。
  `@typed`は、作者の値が`T`か`Option<T>`かを使用箇所が知らないことを表す。`Vec`は`OptionalItems`、その他の型は
  `OptionalValue`のmethod探索で見分け、`T`なら`Some(..)`と同じく宣言型への型強制が働く位置で渡す(`optional_value`)。
- `#[fixed(name)]`(必須のコンストラクタ入力)は、`compile_error!`にする(#462)。そのclassを直接継承するcomponentの必須入力は
  codegenがコンストラクタへ渡し、この経路には出さない。ここに届くのは、途中のclassがすでに渡した入力だけである。
- 親を持たない終端まで宣言元がなければ`compile_error!`にする。

`@required_params $cb, { .. }`(Issue #166)は、`#[constructor_inputs(a, b, ..)]`で宣言されたコンストラクタ
引数名を`$cb! { { .. } [a, b, ..] [x ..] }`として返す。宣言のないclass(builtin)は空のリストを返すので、別クレートの
派生componentはどの基底にも同じ形で問い合わせられる。2つ目のリストは、そのclassとすべての祖先が
宣言した`#[bindable]`の名前である(#464)。生成componentは`#[bindable_inputs(x, ..)]`で連鎖全体の名前を宣言し、
自分で答える。宣言のないclass(手書きのもの)だけが、`@bindables_from`で親へ問い合わせを渡す。生成componentの間で
渡さないのは、応答から生成したコードのエラーが、途中のcomponentの位置で報告されるようになるためである。

`@initial_brush_with_environment`は同じ連鎖を、派生componentがmountされた後(`__build_view`)にmount時の
環境で実行する。semantic brushのpropertyだけを設定し、それ以外の名前は何もしない(未宣言名の報告は構築時の
`@initial_with_environment`が行う)。semantic brushは派生componentが置かれた環境(`EnvironmentScope`など)で
解決する必要があり、構築時にはその環境がまだ決まっていないためである。

`@set_chain_with_environment $recv, name, value, environment`(PR #312 contract v3)は、
`@initial_with_environment`と同じく宣言元のclassを`&$recv.base`でたどり、そのclassの値に自分のtraitで設定する。
semantic brushもその場で`environment`で解決して設定する。手書きストレージのcomponentのconstructor ABIが、
自分では列挙しない名前(祖先やCore interfaceのproperty)をこの経路へ渡す。呼び出し側でtraitを
importしなくても設定できる。

`@set_unless_fixed $recv, name, value, environment`(#458)は同じ連鎖をたどるが、コンストラクタ入力(`#[fixed]`)には何もしない。
テンプレート本体と`for`の行で、値を設定し直すときに使う。

`@update_chain_with_environment $recv, name, value, environment`(#462)も同じ連鎖をたどり、値が変わったときに設定し直す。
コンストラクタ入力(`#[fixed]`)には`compile_error!`を出し、`once!(..)`と書くよう案内する。

`@if_option_param name, { A }, { B }`(#462)は、`name`が連鎖のどこかで既定値付きの`#[param]`として`Option<..>`型で宣言されていれば`A`に、そうでなければ`B`に展開する。`A`の中では、`@initial_with_environment`と`@set_chain_with_environment`の値に`@typed`を付けられる。その値は`Some(..)`で包まず、`Into`で宣言型へ変換する。

`@check_initial_name name`(#462)は、連鎖のどこかのclassが`name`を宣言しているかだけを調べる。constructor ABIの
`@validate_new`が、自分で列挙しない名前に使う。必須のコンストラクタ入力と未宣言の名前は`compile_error!`になる。

### `#[component]`のclass-backed形（PR #312 contract v3）

`elwindui_macros::component`は、手書きストレージを持つcomponent(structの段に`#[class]`の形の属性を持つ
struct、`construct`だけで判定されるstruct)を、引数を`#[class]`の形
(`inherits = Path`など)に変えてこの層(`class::expand`)へそのまま渡す(`component_class.rs`)。`#[class]`自体の
展開は変えない。struct側の情報(抽象か、`#[constructor_inputs]`)はimpl側でconstructor ABIを
生成するために保存する(トークンはマクロ呼び出しをまたいで保持できないので文字列で保存する)。
`#[constructor_inputs(..)]`は`@required_params`の答えにもなる。このため`#[constructor_inputs(..)]`(空の
`#[constructor_inputs()]`を含む)は、それだけでproperty-shape macro(`__elwindui_props_<Name>!`)を出力する
宣言として扱う。`inherits`のないrootでも同じで、constructor ABIと派生componentはこのmacroに問い合わせる
(Issue #313 review A1、回帰テストは`crates/elwindui/tests/constructor_inputs_only_root.rs`)。

## templateの能力のprotocol（`__elwindui_template_capabilities_*!`）

修飾なしの名前を所有するすべてのclass（と、プロパティ、親、または能力を宣言する、同じcrateの後の宣言）は、`__elwindui_template_capabilities_{Name}!` も出力する（Issue #310）。

- `@if_capability template_properties { tokens }`: `#[class(capabilities(template_properties))]` を宣言したclassは `tokens` を展開する。他のclassは、問い合わせを親のmacroへ転送する。宣言のないrootは `tokens` を捨てる。通常のrustcと `cfg(rust_analyzer)` の両方に存在するため、本物の `generate_view` は、`TemplateProperty` の橋渡しをこれで制御する。class名の比較も、registryの参照も行わない。
- `@impl $target`: `cfg(rust_analyzer)` だけ。class自身のプロパティに対する、`unreachable!()` の `TemplateProperty`/`WritableTemplateProperty` の形であり、親へ転送する。通常のビルドには存在しない。
- `@if_effective_view { yes } else { no }`: `cfg(rust_analyzer)` だけ。手書きのclassは `no` を展開する（componentのviewを所有しない）。生成componentのshadowは、自身の有効なviewから答える（`codegen_design.md` を参照）。
- `@default_template $target, $via`: 通常のrustcでは、`Option<ControlTemplate<$target>>` に評価される（Issue #310の追補D2）。`$via` は、呼び出し側が書いた、このclassの型である。生成componentは、自身の既定templateを、隠し引数 `__default_template = inheritable` で記録する。
  - 引数が `true` のとき、armは `Some(<$via>::__elwindui_default_template::<$target>())` を返す。
  - `false` のとき（追補D6）、armは、派生componentに自身のtemplateを宣言するよう求める `compile_error!` である。
  - 引数がないとき、armは親へ転送し、親の型へは `<$via as __InheritedTemplateBase>::Base` を通じて到達する。class macroは、この隠しのCoreのtraitを、`inherits` のpathが有効な、自身のcrateのすべての生成componentに対して実装する。
  - 手書きのclassは `None` を答える。`cfg(rust_analyzer)` のmacroも `None` を答える。
- `@delegate $target, $via, [skip..]` / `@delegate_key` / `@unless_bridged name { tokens }`: 通常のrustcだけ（Issue #310の選択肢C）。生成componentは、自身が橋渡ししたキーを、隠し引数 `__template_bridge(name = writable, ..)` で記録する。その `@delegate` のarmは、`skip` にない自身のキーごとに、`&self.base` を通じて `$via` へ委ねる、`$target` に対する本物の `TemplateProperty`/`WritableTemplateProperty` のimplを出力する。その後、自身のキーを `skip` に追加して、親へ転送する。`@unless_bridged` は、生成した連鎖が橋渡しするキーについて、`tokens` を捨てる。手書きのclassは、`@delegate` を終端し、`@unless_bridged` のtokenをそのまま通す。

親への転送は、同じcrateの親には `$crate::` を、外部の親には、このmacroを再exportする、親の `__elwindui_shape_of_{Name}` moduleを使う。継承の連鎖は `__elwindui_macros_of_{Name}` moduleを使う。moduleを分けるのは、前者をstructの展開が、後者をimplの展開が出力するためである。`crate::`/`$crate::` の呼び出しは、最後に入口moduleの経路へ書き換わる（[`codegen_design.md`](codegen_design.md) の「生成macroの呼び出し経路」）。生成componentは、両方のarmを、自身の `#[class]` の展開（通常のrustc）またはcomponentのshadow（rust-analyzer）を通じて、直近の基底へ転送する。

## 検証の境界

公開に観察できる、受理・拒否される形式は、仕様に置く。parserの表現、tokenの生成、registryの構成、shadowの展開、debugの方針は、ここだけに属する。

## crateの境界をまたぐ生成componentの形状の転送

`#[component]` がControlから派生したclassを生成するとき、componentのコード生成器は、component自身の公開の `#[prop]` と `#[content(...)]` の宣言を、生成したclassの形状へ再び出力する。このため、できあがる `__elwindui_props_<Name>!` macroは、定義したcrateのrootを通じて、下流の `view!` の展開から使える。プロパティのsetter、contentの形の問い合わせ、イベントと双方向の結線、resyncを含む。これは形状の情報の転送であり、実行時のreflectionでも、2つ目のプロパティの仕組みでもない。

転送する範囲は、公開の構築・contentの情報に、意図して限定する。内部の `#[computed]`、`#[state]`、`#[environment]` の値が、書き込み可能な外部のプロパティになることはない。外部のDSLは、引き続き、修飾されたRustのpathで生成componentを名指しする。生成した拡張traitは、作者が書いたその型のpath（途中のmoduleを含む）からimportする。一方、`#[macro_export]` の形状macroは、常に定義したcrateのrootにある。生成した形状が、定義したcrateに互換用の `pub mod ui` 名前空間があると仮定することはない。exportした形状の内側で使う、frameworkの安定した支援のpathは、引き続き `elwindui::core::ui::...` である。

ソースローカルの自身のフィールドについては、外部のclassの形状が書き込み可能なプロパティを含むかどうかと、setterの引数の型の、唯一の基準は `ComponentPublicShape::writable_fields` である。ソースの `FieldDef` は、`two_way`、`routed`、semantic brushの挙動のような、宣言の属性のためだけに結合する。内部の `#[prop(owned, ..)]` のmarkerは、生成したsetterの規約を維持する。実際に `String` を取るsetterの引数だけが `.to_string()` を受け、それ以外の実際のsetterの型は、変更せずに渡す。別に生成するコンストラクタABIは、`elwindui::new!` が使う。必須・既定値付きのParamの形は `ComponentPublicShape`/`TypeInfo` が与える。通常のPropは、mount前の省略可能な初期値のままであり、コンストラクタの引数に昇格しない。

`owned` は、生成componentの情報が、値を所有するsetterの規約を維持しなければならないときだけに使う、内部のclass形状のflagである（例: `#[prop(owned, title: String)]`）。利用者向けのDSL構文としては推奨しない。生成した形状は、作者が書いた文字列の値を、生成したsetterが期待する、所有する `String` へ変換する。手書きの組み込みの宣言は、既存の、借用する `String`/`&str` のsetterの規約を保つ。所有するString以外の値は、String固有の変換なしに、宣言した型を保つ。両方の場合を、macroの直接のテストが対象とする。
