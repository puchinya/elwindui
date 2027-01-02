# ElwindUIL コード生成設計

本書は、ElwindUIL の Rust 属性マクロ入力を解析し、検証済みの Rust トークン列へ変換する `elwindui-codegen` の内部architectureを定める。公開構文と診断contractは [`dsl_spec.md`](../../specs/dsl_spec.md)、`#[class]` の展開方式は [`class_macro_design.md`](class_macro_design.md)を正本とする。

## 1. 責務

`elwindui-codegen` は次を担当する。

- `#[elwindui::component]`、`#[elwindui::viewmodel]`、`#[elwindui::dsl_enum]` の入力を共通ASTへ変換する
- `view! { ... }` の要素treeと式を解析する
- 名前、型、binding方向、動的領域などを静的に検証する
- dependencyと購読ownershipを解析する
- backend非依存のRustトークン列を生成する
- spanを保持し、公開contractに沿ったcompile-time diagnosticを返す

LSP、preview、hot reloadのプロセス制御は、それぞれの設計文書の責務である。

- [`languageserver_design.md`](languageserver_design.md)
- [`preview_design.md`](preview_design.md)
- [`hotreload_design.md`](hotreload_design.md)

## 2. 入出力境界

入力はRust compilerが属性macroへ渡すtoken streamである。属性frontendは `syn` のRust ASTと、`view!` field内のDSL tokenを共通ASTへ正規化する。

出力はmacro展開位置へ直接埋め込むRust token streamである。中間source fileは生成しない。生成物は共通runtime traitを参照し、使用backendはfacade crateのCargo featureとlink対象backend crateで決まる。code generator自身はbackendごとのsource branchを持たない。

## 3. パイプライン

```text
Rust attribute input / view! tokens
              ↓
frontend normalization
              ↓
common AST and registry resolution
              ↓
static validation and dependency analysis
              ↓
backend-independent Rust token generation
```

### 3.1 フロントエンドの正規化

`component_frontend` と `attr_frontend` は `struct`、`mod`、`enum` を共通ASTへ変換する。`view!` fieldの内側だけは `parser` がDSL grammarとして解析する。この境界より後のvalidationとgenerationは、どの属性macroから入力されたかに依存しない。

`parser`が読むのは`TokenStream::to_string()`の結果で、長い行は任意のtokenの間で折り返される。そのため、改行だけでは式の終わりとみなさない。そこまでが1つの式として完結し、次のtokenが式の続き(演算子、`::`、`{`、`as`、`else`など)でなく、末尾が`..`・`return`・`break`でもないときだけ終わりとする(`expr_ends_here`、#466)。

`template_view!(|alias: Target| { ... })`、componentの`template:` pseudo-field、通常のRust function
returning `ControlTemplate<T>`は同じView ASTとtemplate compilation contextへlowerする。contextは宣言された
parent alias、explicit target type、selected `ControlTemplateContext.environment`、template-root ownershipを
保持する。通常の`view!`とtemplateの両方が共有するplanner/emitterが、construction、metadata/property/content
lowering、event・two-way・lifecycle wiring、dynamic-region reconciliation、ContentPresenter、EnvironmentScope、
deferred view、let/reference、semantic Brush、cleanupを生成する。template-specific adapterはtyped parentの
取得、`TemplateProperty`/`WritableTemplateProperty` capability bound、factory wrapping、template-root
replacementだけを担当する。targetはRustのexpected typeから推論せず、componentの`template:`だけが`Self`を
許可し、standalone/reusable function formはconcrete targetをheaderに明記する。生成されたtemplate subtreeの
component descendantsはfactoryへ渡されたEnvironmentを明示的にmountへ伝播する。

host合成のcomponent（`inherits Window`、`inherits TrayIcon`、`inherits ApplicationMenu`）は、`new()` の後も `Created` のままで、最初の `show()` で初めて本体を構築する。このため、本体の子に対する生成済みの `#[id]` アクセサは、そのmountの後でだけ有効である。mount前のcontentは、コンストラクタのParam、または（`Window` では）最初の `content:` の変換を通じて渡し、対象component自身のmountより前に接続されるようにする。`TrayIcon` のhost合成は `TrayIconExt::mount_override` / `TrayIconExt::unmount_override` を使い、`Window` 専用の `content_element` と `WindowLifecycleHost` の接続を省く。`ApplicationMenu` は、`ApplicationMenuExt` の同じ名前のhookを使い、`TrayIcon` と同じ形で生成する。host合成の基底の名前は、生成と解析用shadowが共通の1つの関数で判定する。本体に属性名なしで書いた子要素は、ほかの要素と同じく、基底が `#[content(..)]` で指定したプロパティへ `@children` で渡す。その型が `Option<Rc<dyn ..>>` の場合は `Some` で包む。

Template propertyの`KEY`はfield-name literalから生成時に計算するcompile-time 64-bit FNV-1a-style token
であり、runtime registryやstring lookupは持たない。衝突は同一targetへの重複trait impl/associated type
としてRustのcompile-time errorになる。effective `#[prop]`/`#[state]`に実setterがある場合だけ
`WritableTemplateProperty<KEY>`を実装し、inherited fieldはcomposed baseの既存setterへ委譲する。

`ControlTemplate<C>`のtarget boundは有効なnon-`NativeControl` `ControlExt + 'static`を受け入れるため、
property-freeな`template_view!`はraw framework/class-managed `Control`/`ContentControl`にも使用できる。
一方、typed `<alias>.<property>`は`TemplateProperty<KEY>`、`<alias>.set_<property>(...)`とtwo-wayは
`WritableTemplateProperty<KEY>`を要求する。generated Control-derived `#[component]`はeffective property
metadataからこのbridgeをexportするが、raw framework/class-managed `ControlExt`に同じbridgeを要求しない。
explicit `template_view!` targetは常にbridgeを生成する。構造的にcomposeされたtarget(`composed_shape`)は、
既存のbridge tokenを直接baseの`__elwindui_template_capabilities_<Base>!(@if_capability template_properties { .. })`
で包み、baseのclass chainが`template_properties` capabilityを宣言している場合だけ展開させる(Issue #310)。
bridgeの対象はown fieldと、生成component祖先がbridgeする全key(option C)。継承keyは
`<Base>!(@delegate Target, BaseType, [own keys])`がcompile-timeに列挙し、`<BaseType as TemplateProperty<KEY>>`
へ`&self.base`経由で委譲する(get/set/subscribeとも、storage複製なし、購読はproperty単位)。生成componentは
自身のown keyとwritabilityを隠し引数`#[class(.., __template_bridge(name = bool, ..))]`で自classへ記録し、
classのcapability macroが`@delegate`/`@delegate_key`/`@unless_bridged` armを生成する。skip listには
target自身のkeyが入るため、`#[overrides]` computedで再宣言したkeyは祖先から二重に委譲されない。
手書き`#[class]`はbridgeを持たないため`@delegate`を止め、`@unless_bridged`はtokenを通す。
これにより、自前viewが参照したraw class所有property(`padding`等、変更通知なし)の per-target bridgeは
生成祖先がbridgeするkeyと重複しない。
viewを書かないcomponentのeffective viewは`resolve_view_for`が決める(Issue #310 addendum D1)。同一crateの
baseのeffective viewが通常viewならretargetし、typed templateならcross-crate(#166)と同じ空の合成`view! {}`を
合成するため、Control派生のviewless componentは常に`generate_view`で合成Controlとして生成される。
既定templateの継承(addendum D2)では、parserが`TemplateHeader::bridge_only`を求める。これはalias出現が
`alias.prop`読み取りと`alias.set_prop(..)`書き込みだけであることをtoken単位で判定し、shadowingは保守的に非bridge扱いとする。
判定は保守的で、`Ext` traitのmethod呼び出し(汎用targetでもcompileできる)も非bridge扱いになる(addendum D6、拡張は#377)。
bridge_onlyな既定templateは、bodyを`compile_template_body_for`で汎用target `__ElwinduiInheritedTemplateTarget`に対して
一度だけcompileする(具象factoryは出さない)。collection/content metadataの解決は宣言componentに対して行う。その結果を
`pub fn __elwindui_default_template<C>() -> ControlTemplate<C>`として出す。boundは`C: <Target>Ext + 'static`と、
factory tokenに現れる各keyの`TemplateProperty<KEY, Value = <Target as TemplateProperty<KEY>>::Value>`
(writable keyには`WritableTemplateProperty<KEY>`も)である。値型を宣言側に固定するため、汎用bodyは具象bodyと
同じように型検査される。宣言component自身の既定templateは`<Target>::__elwindui_default_template::<Target>()`である。
bridge_onlyでない既定templateは従来どおり具象factoryだけをcompileし、それを継承する自前templateなしの派生Controlは
`@default_template`のcompile_errorになる(D6)。
classには`__default_template = bridge_only`を記録する。自前templateを持たないgenerated Controlは、mountの
most-derived分岐で`<Base>!(@if_capability template_properties { if let Some(t) = <Base>!(@default_template Target, BaseType) { .. } })`
により自分の型のproviderを1つだけinstallする。embedded baseは`__self_weak`がmost-derivedを指すため、自身の
providerをinstallしない。Environment templateは従来どおりexact-typeで、選択順は
Self override → Self default → 継承defaultとなる。
この判定はclass名との文字列比較ではなく、query armは通常rustcと`cfg(rust_analyzer)`の両方に存在する。
したがってcapability不在はcompile-time boundaryであり、runtime reflection、string lookup、fake no-op
subscription/setter、または`#[class]`全体のreactive redesignで補完しない。

### 3.2 レジストリの解決

同一crate内のcomponent、viewmodel、DSL enumのmetadataはmacro展開中のregistryへ登録する。後続の展開はregistryから宣言済みmetadataを参照するため、DSLのcross-item検証は宣言順に依存する。

Rust pathそのものの最終的な名前解決は生成後のrustcへ委譲する。別crateの型情報をmacro process内registryへ複製しない。

#### 修飾された外部componentの解決（#191）

DSL elementの型pathは、各emitterが個別に推測せず、共通のtype-origin resolverで一度だけ分類する。
分類は`Builtin`、`Local`、`ExternalQualified`、`UnresolvedUnqualified`の4種類である。二つ以上のsegmentを
持つqualified pathでは、`elwindui`をbuiltin、`crate`/`self`/`super`をlocal、それ以外の最初のsegmentを
external crateまたはCargo aliasとして扱う。裸のunqualified nameは、同一crateのregistryに存在するときだけ
local、builtin metadataに一致するときはbuiltin、それ以外は既存のbuiltin fallbackを維持する。

このresolverはordinary view、template view、dynamic/template-dynamic regionのconstruction、props shape
macro、content shape/item、event/two-way wiring、resync、semantic-brush queryへ共通に適用する。qualified
external componentのconstruction/type/extension-trait pathはauthorが書いたRust pathを保持し、
`#[macro_export]`された`__elwindui_props_<Type>!`だけは定義crate rootへ写像する。例えば
`some_alias::widgets::Thing`は、型と`ThingExt`には中間moduleを残し、shape macroには
`some_alias::__elwindui_props_Thing!`を使う。control名や特定crate名によるdispatch tableは持たない。

外部生成componentの公開shapeは、定義crateが公開した`#[prop]`/`#[content]` metadataから構成される。
own fieldのwritable membershipとsetter parameter typeは`component_public_shape(...).writable_fields`を
唯一のsourceとし、source `FieldDef`は`two_way`/`routed`/`semantic_brush`などの属性を結合するためだけに
使う。生成shapeの内部`#[prop(owned, ..)]`はそのABIを伝送するためのclass-shape metadataであり、実際の
setter parameterが`String`の場合だけ著者値を`.to_string()`へ変換する。他の型にはbuiltin用のborrow/`into`
fallbackを適用しない。

`Vec<Rc<T>>`をcontentとして公開する生成componentでは、dynamic `if`/`for`/`match`のslot item typeは
`T`をそのまま保持し、生成component自身がframework-owned `DynamicChildHost<T>`(`insert`/`remove`/
`remove_at`/`dynamic_len`)を実装する。getterが返す
typed `Vec`を`ListExt`として扱ったり、`dyn Vec<...>`へ変換したりしない。framework classのlive collection
は従来通りgetterと`ListExt`を使う。このcollection shape queryも同じresolver/props macro protocolから
得られる。生成componentのhostはraw insert/removeをreconcile中だけ行い、slot stateのborrowを解放した後に
commit hookを一度だけ呼ぶ。commit hookは通常のcontent setterと同じdependent recompute/property notification
helperを使うため、computed/template/on_updateのresyncが一つのchildren変更として伝播する。同一の具体的な
sequenceには通知しない。content fieldを継承するだけのderived componentにはこのhostをforwardせず、merged PR #192
ではそのdynamic shapeをcompile-time boundaryとして扱う。no-op setter/subscriptionで補わない。継承Vec contentの
host forwardingはfollow-up Issue #194の範囲であり、PR #195では変更しない。

外部生成componentのnamed constructionは`elwindui::new!`と、定義crate rootへ`#[macro_export]`される
`__elwindui_ctor_<Type>!` ABI macroを組み合わせる。resolverはconstructor shapeを推測せず、定義側の
`ComponentPublicShape`/`TypeInfo`が分類したrequired Param/Bindable、defaulted Param、ordinary Prop、
writable contentをそのまま伝送する。qualified external pathでは最初のcrate/alias segmentのroot macroを
呼び、unqualified external inferenceは行わない。

`new!`のloweringは、重複・未知・non-writable・required欠落を式評価より先に検証し、required Param/Bindable
をABIの宣言順で渡す。ABIは内部の`__new_unmounted`を生成し、defaulted Param、ordinary Prop/contentの
mount前初期値をhidden initial setterで適用してからmountする。これらの初期setterは同じstorageを更新するが、
notification、resync、user callbackを発火しない。mount後のresyncはParam/Bindableを固定fieldとして扱い、
ordinary Propだけを通常のsetterへ委譲する。

#### 名前付き構築の計画（#193）

`elwindui::new!`のparserはtarget pathと`Ident: Expr`の列だけを受け取り、位置引数、`=`、children、dynamic
region、bindingを受け付けない。field名の重複はcodegenへ式を渡す前に診断するため、重複した引数のRust式は
評価されない。construction plannerは`view!`と同じtype-origin resolverを使い、same-crate registryにある
componentはlocal、既知のframework typeはbuiltin、qualifiedな外部pathはexternalへ振り分ける。unqualified
でregistryにもbuiltinにも無い名前は外部componentと推測しない。

local generated componentは定義側の`ComponentPublicShape`からconstructor/accessor membershipを得る。
`constructor_params`はrequired Param/Bindable、`defaulted_params`はdefault付きParam、
`writable_fields`はruntime-mutableなProp/contentであり、Propはconstructorへ暗黙に昇格させない。
Option fieldも宣言されたOption型のまま扱う。builtinは従来の`Type::new()`とbuiltin property protocolを
使い、externalはroot ABI macroを介して同じnamed shapeを伝送する。runtime metadataや文字列field lookupを
追加してcross-crate shapeを再構成しない。

継承元を持つlocal componentは、基底の入力の名前と型が展開側から見えないことがあるので、`view!`からの構築と同じく
constructor ABI macroで構築する（`new_local_expression`の`derived`、#464）。自分が宣言した入力は、型が分かる展開側で
変換し、`@typed`で渡すか、hidden initial setterで設定する。継承した入力は`@new`と`@initial_named`/
`@initial_named_typed`へ渡し、宣言した祖先のshape macroが設定する。`@new`は使用箇所の名前も受け取るので、途中のclassの
初期値に優先する。`Window`のように`UIElement`でないhostに合成したcomponentは、class連鎖のproperty shapeを持たないので、
従来の経路で構築し、mountしない。

別クレートのgenerated componentでは、どの名前がそのcomponent自身のものかを、定義側のconstructor ABIだけが知っている。
そのため、`@new`の後に使う`@new_initial_params`/`@new_initial_props`は、自分の入力を設定するほか、残りの名前を
`@new_inherited`から`@initial_named`へ渡し、宣言した祖先に設定させる(#464)。式の見た目で分かることは、使用箇所が値に
付けて渡す。文字列は`@text`(自分の`Option<String>`が`Some(..)`にできる)、`Option`かもしれない値は`@typed`である。
`@typed`の値は、宣言側が`T`と`Option<T>`を型で見分ける(`optional_value`)。受け取る側だけが型を決める値(closure、`Rc::new(|x| ..)`、`x.into()`など。`new_expr_takes_its_type_from_the_input`)には`@typed`を付けず、`Some(..)`の中と同じ位置で渡す。

文字列の入力への変換は`.to_string()`を使うが、`x.into()`のように受け取る側だけが型を決める値は、先に`.to_string()`を
呼ぶと型が決まらない。そこで、値を持つすべての分岐がそのような値のとき(`new_expr_is_destined`)は、先に`String`の変数で
受ける(#466)。対象は`into()`・`From::from`・`collect()`である。`parse().unwrap()`は、自作の`parse`が`String`以外を返すことがあるので含めない。文字列リテラルの分岐が混ざるときは、リテラルが型を決めるので、そのまま渡す。入力の型が使用箇所から見えない
とき(別クレートのcomponent、継承した入力)は、constructor ABI macroの`@if_text_input name, { 文字列のとき }, { それ以外 }`が
選ぶ。自分の入力は`String`だけを文字列とし、継承した入力はshape macroが`String`と`Option<String>`を文字列とする。

この境界はmacro processが外部crateの型metadataをregistryへ再構成するものではなく、pathと公開shape macroを
rustcへ渡すものである。したがって、外部componentのunqualified imported shorthandを自動的に定義crateへ
解決する機能は含まれない。

#### コンストラクタとcontentのABIの境界（#193）

`#[content(field)]`は`view!`内のbare childを通常のproperty/content protocolへ振り分けるためのmetadataであり、
constructor categoryではない。`elwindui::new!`はnamed `Param`/`Bindable`、defaulted `Param`、および公開された
writable `Prop`の値だけを受け取り、bare childrenや`children`引数を受け取らない。named content valueが通常の
writable `Prop`として存在する場合は、他のPropと同じ初期property ABIで格納する。`view!`のbare childは従来通り
`@children` protocolで処理し、constructor専用のcontent conversionやcontent argument macroを追加しない。

#### 生成componentのbasenameによる識別の境界

現在のsame-crate component identityは`same_crate_components()`の
`(compiling_crate_key(), bare component name)` keyと`registered_component_parts(...)`のbare-name
lookupに依存する。qualified external shape ABIもbasename-derivedな
`__elwindui_props_<Type>!`/`__elwindui_ctor_<Type>!`を使うため、異なるRust moduleに同じbasenameの
generated componentを複数定義した場合のshape resolutionは現時点で保証しない。これはRustの一般的な
制約ではなく、ElwindUIのcompile-time ABI/registry limitationである。

このpath identity問題はstruct/impl registration、sibling reconstruction、`SymbolTable`、#192の
property/content shape ABI、#193のconstructor shape ABI、rust-analyzerのpersistent proc-macro server、
qualified same-crate/cross-crate path、Cargo aliasを一貫して扱う設計が必要であり、
[follow-up Issue #196](https://github.com/puchinya/elwindui/issues/196)へ延期する。PR #195のfinal review
remediationでは、#192/#193のhidden ABIやregistryを部分的にmodule-scopedへ変更しない。

### 3.2a rust-analyzerとの二重展開境界(#146)

3.2のsame-crate registryは、「`cargo build`はクレートごとに新規プロセスでコンパイルし、宣言順に一度だけ展開されれば正しく埋まる」という通常rustcの前提の上でのみ機能する。rust-analyzerはワークスペース全体で1つの永続`proc-macro-srv`を使い、マクロ展開をインクリメンタル・オンデマンドに行うため、ソース上は正しい宣言順であってもregistry参照側が先に評価され、幽霊(ghost) diagnosticsを出すことがある(Component struct/impl pair、Theme→same-crate Environment Key参照が代表例)。

`#[class]`マクロが既に採用している[rust-analyzer shadow expansion](class_macro_design.md#registry-and-analysis)と同じ二重展開modelを、Component/Themeにも適用する。

```text
normal rustc/cargo
    -> 既存のstrict registry-backed expansion(3.2/3.3のまま)
    -> #[cfg(not(rust_analyzer))] real generated items

rust-analyzer
    -> source-local/self-contained shadow expansion
    -> #[cfg(rust_analyzer)] shadow items
```

境界となる原則は次のとおり。

- **通常rustc側のstrict semanticsは変更しない。** source上で本当にmissingなComponent struct/same-crate Environment Keyは、通常の`cargo build`/`cargo check`では引き続きcompile errorになる。「rust-analyzerで誤診断になるからstrict validationを削除する」は採らない。
- **validationをitem-localとregistry依存の2種類に分ける。** attribute構文、対応不能なtarget item、`view!`構文異常などitem単体で判定できるerrorは、RA/rustc問わず常時diagnosticのままにする。Component structの登録有無やTheme参照先Environment Keyの存在などcross-item registry依存のerrorだけを、`#[cfg(not(rust_analyzer))]`側のreal expansionへ限定する。
- **rust-analyzer shadowはIDEのname/type resolutionに必要な最小限の形状のみを提供する。** 型名、constructor/property/methodのsurfaceだけを生成し、runtime実装やcross-item semantic validationをshadow内で再現しない——それらの一部のcross-item errorはIDEではなくcargo checkでのみ確定するという意図的なtrade-offである。
- **`#[id]`アクセサもshadowに出す。** 通常の`view!`の`#[id("name")] let ..`ごとに、real側と同じ名前・可視性・戻り値型のメソッドを出す(`template_view!`の要素はreal側にもアクセサが無いため対象外)。修飾なしの要素型は、real側では`use elwindui::ui::*`を含むblockの中で構築される。そのため`elwindui::ui`にある名前は、同じmoduleに同名の普通の型・外部型のimport・生成componentがあってもbuiltinであり、それ以外の名前はmoduleから見える型になる。shadowもアクセサを同じ`use`を持つblockに置き、registryを引かずに同じ型へ解決する。`elwindui::ui`の名前と同名のcomponentは修飾なしでは構築できず(realがコンパイルエラーになる)、`self::Name`のようなpathで書く。
- **template capability shadowもsource-localな型形状だけを提供する。** `cfg(rust_analyzer)`側のComponent/class shadowは、通常のeffective property metadataから得た同じfield name/key/value typeを`TemplateProperty<KEY>`として公開し、通常のwritable fieldに限って`WritableTemplateProperty<KEY>`を追加する。shadowのassociated `Value`は実装側と一致させるが、getter/subscription/setter本体は`unreachable!()`の解析用形状であり、runtime construction・mount・subscription・lifecycleを実行しない。read-only fieldへwritable capabilityを与えず、name/key/typeを文字列反射や手書きのcomponent一覧で補わない。通常生成と同じくcapabilityは`template_properties` class capabilityを宣言または継承するbaseに限る(Issue #310)。source-localなshadowはsymbol tableを参照できないため、class階層のcapability macroが持つ`@if_capability template_properties { .. }` arm（`#[class(capabilities(template_properties))]`を宣言したclassで展開し、他のclassは親へ転送し、宣言のないrootで破棄する）で判定し、layoutなどのprivateな`#[state]`型が公開associated `Value`へ漏れないようにする。class名の比較や手書きbuiltin一覧は使わない。bridgeを持つかはreal側の*effective* view(`resolve_view_for`)で決まる。own view(通常viewまたはtyped template)を書いたcomponentは常に対象である。viewを書かず同一crateのbaseを継承するcomponentは、baseにeffective viewがあれば`generate_view`で合成Controlとして生成される(通常viewはretarget、typed templateは合成`view! {}`、Issue #310 addendum D1)。shadowはbaseのcapability macroの`@if_effective_view { yes } else { no }`を使う。own viewを書いたcomponentは`yes`、viewを書いていないcomponentは同一crateのbaseへ転送、raw classは`no`である。bridgeはこの`yes`と`@if_capability`の両方でgateする。constructor形状(`new() -> Rc<Self>`/`__new_unmounted`/`__mount`か、`new() -> Self`か)も同じ答えで選び、real側と一致させる(addendum D4)。effective viewが無いcomponentはreal側で`generate_component`がbase/classを持たない単純structとして生成するためbridgeを持たず、shadowもown/inheritedのcapability implを出さない。shadowの`@impl` chainはraw class所有propertyも含むため、それらについてはreal(参照されたものだけbridge)に対するsupersetとなる(変更通知が無いため)。
- **rust-analyzer検出はconsumer側生成Rust itemsの`cfg(rust_analyzer)`だけで行う。** proc-macroプロセス内でenvironment変数・process名等からRA/rustcを推測しない。同様にproc-macroからsource filesystemを走査してregistryの穴を埋めることもしない——両方ともincremental analysis・unsaved buffer・macro hygiene・workspace isolationを壊すため採用しない。
- **同じsource item -> 同じshadow shape。** rust-analyzerのproc-macro-srvが同じitemを複数回展開しても、shadowの正しさはprocess-local registryの過去の状態に依存してはならない。

Component struct halfとimpl halfは、runtime上「struct halfはmetadata登録のみ、impl halfが実型を生成する」という既存contractのまま変わらない。rust-analyzer shadowだけは例外で、struct half自身がown source fieldsから型・constructor・property shapeのshadowを出し(`build_component_struct_shadow`)、impl halfはregistry lookupより前のitem-local method parsingからmethod shadowを出す(`build_component_impl_shadow`)。両者が使うconstructor/getter/setter classificationは、real generatorとも共有する単一のsource-local helper(`component_public_shape`、`crates/elwindui-codegen/src/component_frontend.rs`)に集約し、別実装として複製しない。Themeはmarker型と`Theme` implの存在だけをIDEへ伝えれば十分なため、Environment Keyごとのreal `set::<K>()` bodyを再現しないno-op shadow(`build_theme_shadow`)を生成する。real側とshadow側のtop-level itemsは常に`cfg(not(rust_analyzer))`/`cfg(rust_analyzer)`で排他になるよう、`crates/elwindui-codegen/src/rust_analyzer_shadow.rs`の`gate_real_items_for_rustc`が一箇所でcfg付与を担う。

Component shadowのclass surfaceも解析に必要な最小形状として含める。base field、`{Component}Ext`のancestor bound、同一crate/external baseが公開するinherit macroを組み合わせ、通常の`#[class]` expansionが提供するDeref・ancestor trait forwarding・generated constructor補助(`__new_unmounted`/`__mount`)・初期property setterの名前解決を`cfg(rust_analyzer)`側だけで再現する。bare `Window`または`TrayIcon`をbaseにするhost componentだけは、backend concrete型とcoreの`WindowExt`/`TrayIconExt`が別pathであるため、対応する拡張トレイトのdispatch accessorを埋め込みbaseへforwardする。このshadowはtrait/method/type surfaceのためだけに存在し、実行時のclass dispatch、mount、subscription、lifecycleを実行しない。

Environment Key/ViewModel/Store/DSL enumのdefining expansion(`#[elwindui::environment_key]`等)はそれ自身のdefinitionにprevious sibling registry lookupを必要としないため、shadow化の対象外とし、既存のself-contained expansionをそのまま維持する。

#### item-local/registry依存の分類実装(PR #169レビュー是正)

「item-localとregistry依存の2種類に分ける」という原則は、`validate::validate_classified`(`crates/elwindui-codegen/src/validate.rs`)が**構造的**に分類する(PR #169レビュー是正、round 2)。診断を発行するヘルパー関数はすべて`errors: &mut ValidationErrors`という単一のsinkを引数に取り、その場で`.item_local(message)`か`.registry_dependent(message)`のどちらかを明示的に呼ぶ——`table.resolve`・`enum_variants`(全sibling moduleから構築)・`codegen::resolve_effective_fields`・same-crate Environment Key lookupのいずれかを経由する分岐は`registry_dependent`、componentの`fields`/`base`/自身のAST構造のみを見る分岐は`item_local`という基準で、61箇所の発行site全てを個別にタグ付けした。診断messageの文字列比較・複数回実行しての差分・部分文字列一致によるsubstring判定は一切行わない(round 1の`validate_classified`は挙動ベースの差分実装だったが、round 2レビューでcontract違反として指摘され、この構造的実装に置き換えられた)。返り値は分類済みの`Vec<ValidationDiagnostic>`(各要素が`ValidationDependency::{ItemLocal, RegistryDependent}`と`message`を持つ)であり、単一の`Result<(), Vec<String>>`へ折り畳む`validate::validate`はこの上に薄く被せた後方互換ラッパーに過ぎない。

この「発行siteごとの判断」という原則は、**ヘルパー関数の識別だけで一律に決めてはならない**——`resolve_effective_fields`のように一般にはsame-crate registryを参照し得る汎用ヘルパーを呼んでいても、*その特定の呼び出しの分岐*が実際にregistryへ触れているかどうかで判定する(PR #169レビュー是正、round 3、A1/AD-R3-1)。典型例が`#[content(field_name)]`の未知fieldチェックで、`codegen::content_field_knowledge(from, c, name, modules)`(`ContentFieldKnowledge::{KnownPresent, KnownMissingItemLocal, NeedsSameCrateRegistry}`)が事前に判定する: `name`がcomponent自身の`c.fields`にあれば`KnownPresent`(registry未参照)。無ければ、baseが無いなら`KnownMissingItemLocal`(`resolve_effective_fields`のbase無し分岐はまさに`c.fields.clone()`そのものでregistry非依存)。baseがあっても`codegen::find_component_and_module`がそのbaseを`modules`(same-crate同名module検索)の中に見つけられなければ、`codegen::synthesize_external_base_fields`(`c`・base名・自身のview以外を一切参照しない、既存のexternal-base合成ロジック)の結果だけで判定できるので、これも`KnownMissingItemLocal`。baseが`modules`内に実在する`ComponentDef`として見つかった場合のみ、そのsibling自身の(再帰的な)effective fieldsに依存するため`NeedsSameCrateRegistry`となり、初めて`resolve_effective_fields`本来の同名field検索を呼んでその結果を`registry_dependent`へ回す。base無しの単純な`#[content]`typoをregistry依存として誤ってgateしていた旧実装(round 2以前)は、このsite単位の分岐判定に置き換えられた。

`lib.rs`の`ComponentGenerationFailure`は`ItemLocal(String)`/`RegistryDependent(String)`(struct/impl半分それぞれの個別チェック——`same_crate_control_target`、`lookup_same_crate_environment_key`、struct-before-impl registry miss、base qualified-path解決——は元々1診断1発行siteなのでそのまま)に加えて、`Classified(Vec<ValidationDiagnostic>)`を持つ(round 2、AD-R2-3)。`classify_validate_result`は`validate_classified`の結果を**折り畳まずそのまま**この`Classified`に包んで返し、呼び出し元(`generate_component_from_item_struct_with_template`/`generate_component_from_item_impl`)は`validation_diagnostic_tokens`で診断ごとに個別ゲートする——`ItemLocal`は無条件の生成`compile_error!`、`RegistryDependent`は`#[cfg(not(rust_analyzer))]`付きの`compile_error!`——を shadow と並べて`Ok(..)`で返す。1回の`validate_classified`呼び出しでitem-localとregistry依存の両方が同時に出た場合でも、どちらも欠落・混同されずそれぞれ正しくgateされ、shadowも破棄されない(旧実装は「1件でもitem-localがあれば全体を無条件`Err`」という worst-case への折り畳みだったため、shadowごと失われていた)。

`ComponentPublicShape`(`component_frontend.rs`)は、own field単位のconstructor/getter/setter surfaceに加えて`constructor_return: ComponentConstructorReturn`(`SelfValue`/`RcSelf`)を持つ(round 2、AD-R2-4/B1是正)——view-lessなComponentのreal `new(..)`(`codegen::generate_component`)はbare `Self`を返し、`has_view`なComponent(`codegen::generate_view`)は常に`std::rc::Rc<Self>`を返すという実際の非対称性を、`view.is_some()`から機械的に導出する。rust-analyzer struct shadow(`build_component_struct_shadow`)はこの`constructor_return`を直接読み、`new(..)`の戻り値型を独自に再判定しない。`component_public_shape`はさらに、`has_view`な(`view: Some(..)`な)Componentの own `on_*`-named no-initializer fieldを`#[routed]`callbackとしてconstructor/accessor surfaceから除外する(round 2、AD-R2-5)。現在のown field分類はrequired `#[param]`/`#[bindable]`を`constructor_params`へ、default付きParamを`defaulted_params`へ、通常Propを`writable_fields`へ分ける。Propの`Option<T>`は宣言型のまま扱い、Optionであることを理由にconstructorへ昇格させたり別の遅延分類を行ったりしない——real generatorとshadowはこの同じ分類結果を共有し、互いに独立して食い違うことがない。

**`component_public_shape`はsource-localのみを入力として受け取る(PR #169レビュー是正、round 3、A2/AD-R3-2)。** `component: &ComponentDef`引数は、そのComponentの`struct`宣言が文字通り書いた自分自身のfieldのみを持つ、un-flattenedな`ComponentDef`でなければならない——`codegen::resolve_effective_fields`/`info.effective_fields`が返す、ancestorのfieldまで再帰的に合成された「有効field列」を絶対に渡してはならない。Round 2時点では、`codegen::generate_view`の呼び出し元(`Item::Component`のdispatch arm)が構築する*synthetic*な`ComponentDef`(`fields: info.effective_fields.clone()`)がそのままshapeへ渡っており、ancestorのfieldをこのComponent自身のfieldであるかのように分類してしまう構造的な誤りがあった——本来`component_public_shape`はsource-localな分類器としてのみ設計されている(この節の冒頭、および`component_public_shape`自身のdoc commentが元々明言していた契約)。Round 3で是正: `codegen.rs`の`generate_component`/`generate_view`はどちらも2つの`ComponentDef`を明示的に別引数として受け取る——文字通りのsource(`source_component`、`Item::Component(c) => { .. }`のdispatch armが持つ元の`c`をそのまま渡す)と、ancestor合成済みのeffective(`c`/`component`、これまで通りsynthetic)。`component_public_shape(source_component, Some(view))`は必ず前者から呼ぶ。own-field API membership(constructor/defaulted/readable/writable/`on_*`除外/constructor_return)はshapeが単独の真実源であり続けるが、inherited fieldのforwarding・storage・parameter-slicing(`forward_param_names`/`base_param_count`/`is_inherited_view_composition`等)は一切shapeを経由せず、これまで通りeffectiveな`component`/`c`から直接組み立てる——`source_component.fields`に無い名前(=inherited)は、`generate_view`のis_param_eligible等の継承forwarding判定へフォールバックする、という明示的な境界を持つ。`generate_component`(view-less)も同じ境界を`declared_own_field_names`(`source_component.fields`由来)で持つ。

`component_public_shape`は`view: Option<&ViewDef>`を受け取り、own fieldのconstructor/accessor membershipを一度だけ分類する。初期化式のない`#[param]`/`#[bindable]`はrequired `constructor_params`、`#[param(default = expr)]`は`defaulted_params`、通常の`#[prop]`はconstructor外の`readable_fields`/`writable_fields`となる。無属性fieldのProp既定化や、Propの`Option<T>`を理由にしたrequired/deferred分岐を別のgeneratorで再判定しない。`view.is_some()`からはconstructorの戻り値と`#[routed]`callbackの除外だけを導出し、real generatorとshadowはこのshapeを共有する。

**source-localなfieldについて、`ComponentPublicShape`は単なる並行記述ではなく、API membershipの唯一の権威である(PR #169レビュー是正、round 4、A/AD-R4-1)。** rust-analyzer shadowとreal generatorのどちらも、own fieldが「constructor引数を持つか」「getterを持つか」「setterを持つか」「そのvisibilityが`pub`か非`pub`か」を、`ComponentPublicShape`の`constructor_params`/`defaulted_params`/`readable_fields`/`writable_fields`から読む。`FieldDef`(`f.kind`/`f.initializer`等)は、shapeが既に決定した「APIが存在するかどうか」を左右せず、「そのAPIをどう実装するか」(storage、getter/setter本体、`recompute_<name>`のcompute式、property-change通知呼び出し)だけを選ぶ。own fieldのPropはconstructor外のまま、Paramのrequired/defaulted区分もreal generatorとshadowで再判定せず共有する。inherited fieldはsource-local shapeへ混ぜず、forwarding・storage・parameter slicingのeffective-field経路で扱うという境界を維持する。

**own fieldについて、`writable_fields`はsetterの存在・パラメータ型・visibilityすべての権威である(PR #169レビュー是正、round 5、AD-R5-1)。** `own_writable_fields`から得た型文字列を`syn::Type`としてparseし、setterの`value: #setter_ty`パラメータへ直接使う。Propの`Option<T>`をinner `T`へ変換する旧来のdeferred処理は行わず、同じ宣言型をstorage・getter・setterへ通す。`FieldDef`はCell/RefCell、`recompute_<name>`、property-change通知など実装機構だけを選び、setterの公開membership・型・visibilityはshapeの決定を上書きしない。

templateのRust入力は専用のnamed-template markerやRA shadowを生成しない。再利用したいtemplateは通常のRust functionとして定義し、関数本体で`template_view!(|alias: ConcreteTarget| { ... })`を呼び出す。component defaultは`template: template_view!(|alias: Self| { ... })`として生成され、standaloneと同じshared lowererへ入る。

真に外部(ローカル`TypeInfo`なし)なbaseを`inherits`し、自前の`view`内でbaseの属性を同名のまま裸参照している(`padding: padding`)component(Refs #90)については、baseの完全な field 一覧を持たないため、`resolve_effective_fields`は代わりにview自身の裸参照を唯一の証拠として当該fieldを合成する(`codegen.rs`の`synthesize_external_base_fields`)。合成されたfieldの型は具体的なRust型文字列ではなく、`{Base}!(@field_type {name})`という型位置macro呼び出し文字列——実際の型解決はconsumer crate側での`__elwindui_props_*!`展開(`class_macro_design.md`)まで遅延する、この節の冒頭の方針そのものの型情報版である。合成fieldの宣言元(`declaring_types`)は、辿れる祖先が存在しない以上、component自身とする。

### 3.3 静的検証

validatorは [`dsl_spec.md`](../../specs/dsl_spec.md) のcompile-time ruleをASTに適用する。代表的な対象は次である。

- property、event、binding targetの存在と型
- Once、OneWay、TwoWayの書込み可能性
- `#[param]`、`#[prop]`、`#[state]` の利用制約
- `for`、`if`、`match` など動的領域の構造
- DSL enumについてmacro展開時に判定できる網羅性
- content fieldの形状、native/virtual root互換性、shortcut targetと配置などの構造制約
- replaceable template内の`#[id]`、複数`ContentPresenter`、dynamic region内`ContentPresenter`

macro processで完全に解決できないRust型やpathは、生成するRust構文によってrustcのtype checkとpattern exhaustiveness checkへ引き継ぐ。正しさを隠す合成的なwildcard armは生成しない。

`for`のcollection pathに必要な静的DSL型解決は、`crates/elwindui-codegen/src/type_resolution.rs`
に集約し、validationとloweringの両方から共有する。このresolverの範囲はDSLが持つ
`SymbolTable`/`TypeInfo`のfield metadataに意図的に限定され、Rust一般のtype inferenceではない。
collection itemのidentityを静的に証明できない場合、loweringは保守的にrebuild semanticsへ
fallbackする。validation側はこのresolverのfactsを既存のdiagnosticと
`ValidationDependency`へ変換し、diagnosticの所有権は`validate.rs`に残す。
解決済みの型はbare nameではなく、実モジュールパスとitem nameからなる
`SymbolTable`のcanonical identityをmetadataとして保持するため、renderer boundaryを越えても
同名型を取り違えない。nested field/itemの解決はconsumerではなくownerのdefining-moduleと
その`use` metadataを使う。lexical module contextを持たないexpression-form frontendに限って
`resolve_unqualified`を使い、成功時は直ちにcanonical metadataへ変換する。

ControlTemplateのcross-crate target、Environment Key Value、declared parent alias getter、
`ContentPresenter` targetはそれぞれ生成した`ControlExt`、型一致、method resolution、`ContentControlExt` boundで検査する。

### 3.35 遅延viewの変換（`context_popup: view! { .. }`、#162）

`context_popup`属性に`ViewFactory`型の通常式ではなく裸の`view! { .. }`ブロックが与えられた場合、staticvalidation(3.3、`check_vm_references`をenclosing scopeの`vm_fields`/`component_name`/`table`で再利用して検証済み——validationは常に元の(lowering前の)`ViewExpr::DeferredView`ノードに対して行われ、enclosing lexical Componentのscopeに対する検証が可能)の直後、`codegen::build_symbol_table`より前に、`lower_deferred_views_in_module`が該当moduleを一度だけ走査し変換する。この変換は新しいruntime binding機構を導入せず、既存のComponent/View構築pipelineへ委譲する:

- 見つかった各`view! { .. }`ブロックを、独立した隠しComponent/View pair(`ContentControl`基底、`__ElwinduiViewFactoryInstanceFor<Owner>_<ordinal>`という決定的な名前)として抽出する。この隠しComponentは唯一の合成field `#[param] __view_owner: Weak<SourceComponent>`を持ち、`ViewDef::implicit_owner = Some(ImplicitOwnerDef { field_name: "__view_owner", readable_fields, writable_fields, reactive_fields, bindable_fields })`としてmarkされる(PR #165 final rereview remediation, A2、`reactive_fields`/`bindable_fields`はPR #165 post-final rereview remediation, A8/A9で追加)。`SourceComponent`は常に*元の*lexical source Componentであり、nesting深度に関わらず不変(`DeferredViewExpr::lexical_owner`、PR #165 A3)——`context_popup`の中にさらに`context_popup: view! { .. }`が入れ子になっている場合でも、両方の隠しComponentが同じ`SourceComponent`を`__view_owner`の型として持つ。schemaの4集合すべてがnesting深度に関わらず同一である(`codegen::implicit_owner_schema`がlowering前に一度だけ計算し、以降すべてのnesting levelへそのまま伝播する — 各levelの隠しComponent自身の(ほぼ空の)field listから再計算することは決してない)。生成された隠しComponent自身の名前だけがnesting levelごとに変わる。4集合は`SourceComponent`の*effective*field list(継承分を含む、`resolve_effective_fields`)から導出する: `readable_fields`は`Prop`/`State`/`Param`/`Computed`/`Environment`、`writable_fields`は`Prop`/`State`のみ、`reactive_fields`は`Prop`/`State`/`Computed`/`Environment`(`Param`は構築後に再代入されずPropertyChanged variantを持たないため除外——`generate_view`自身の`component_property_variants`構築が実際に検証済みの根拠)、`bindable_fields`は`Attr::Bindable`を持つfield(常に`FieldKind::Param`、`TypeInfo::bindable_fields`をそのまま再利用)。`Attached`(実体を持たないschema宣言)はいずれの集合にも含まれない。
- 元の`context_popup`属性値は、抽出した隠しComponent名を参照する`ViewExpr::DeferredView`markerへ置き換わる。
- 隠しComponentの本体のうち、通常の`view!`属性値・要素構築(DSL grammarの一部)は変換なしにそのまま既存pipelineへ流れる — 3.3のvalidation、3.4のdependency analysis、3.5のcode generationのいずれも、この隠しComponentを他の通常Componentと区別する特別な分岐を必要としない。唯一の例外は`__view_owner`(`implicit_owner.is_some()`)をtemplateのdeclared parentと同様にweak-owner/Environment伝播対象として扱う既存分岐(`is_template_or_deferred_scope`)であり、これもtemplate parent向けに既に存在する仕組みの一般化であって新設ではない。DSL属性値内の裸名解決(`emit_expr`の`ViewExpr::Path`分岐)自体も、`implicit_owner.readable_fields`に実際に含まれる名前だけをowner fallback対象とする——下記のraw Rustパスと同じmembership判定を共有する。
- 一方、`on_mount`/`on_unmount`/`on_update`ブロックとevent handler closureの本体は、DSL grammarではなく**任意のRust文**であり、`view!`の属性値resolutionとは別の`syn::visit_mut::VisitMut`パス(`ViewClosureRewriter`)で書き換えられる。裸の1segment名の解決順序は次の通り:①現在のlexical scope stack(`let`/`if let`/`while let`/`match`/`for`/nested closureのbindingを実際のRust scopingと同じ深さで追跡する`ViewClosureRewriter::scopes`)上の実local/closure parameter、②隠しComponent自身のfield、③`implicit_owner.readable_fields`に含まれる既知のsource-owner field(`resolved_implicit_owner_field`、`<owner>.field()`へ変換)、④それ以外は通常のRust名としてそのまま残す。raw Rustは`view!`のDSL grammarと異なり任意のネストしたscopeを持ちうるため、単一のblock全体に対するflatなshadow setではなく、実際のRust lexical scopingに従うscope stackで追跡する——block-wide flatなmodelは、同一block内でouter fieldの読み取りと同名localのshadowingが混在するケースで意味論を変えてしまう既知のバグを持っていた(PR #165 review remediation round 1)。さらに、`implicit_owner`が設定されていて①②に該当しないというだけで無条件にowner fallbackするmodelは、そのComponentのfieldでも何でもない自由なRust名(module定数、`None`、他所のfree function呼び出し等)まで誤って`__view_owner`経由のgetter呼び出しに書き換えてしまう欠陥を持っていた(PR #165 final rereview remediation, A2)——③のmembership判定はこれを防ぐ。書込み(`x = rhs`という代入の左辺が裸の1segment名の場合)も同じ優先順位で解決する: 隠しComponent自身のmutable own fieldなら`self.set_x(rhs)`、それ以外で`implicit_owner.writable_fields`に含まれる場合(`Prop`/`State`のみ)は`resolved_implicit_owner_setter`経由で`<owner>.set_x(rhs)`、どちらでもなければ通常のRust代入としてそのまま残す。

**PR #165 post-final rereview remediation、A8**(source-qualified 2segment path): 上記①〜④は裸の1segment名の話であり、`vm.label`/`vm.save`のような2segment pathには別の欠陥があった——`emit_path_get`/`emit_setter`は元々owner segment(`vm`)を無条件に`self.vm`(または裸の`vm`、construction mode時)として emitしていたため、隠しComponent自身が物理的に`vm` fieldを持たない場合(常にそう)、構文的には正しいが`rustc`が「no field `vm`」で拒否する不正なコードを生成していた(`assert_valid_rust`の`syn::parse2`のみのcheckでは検出できない)。共有resolver `path_owner_value_tokens`が両関数の前段に入り: ①`owner` segmentが現在生成中Component自身の実fieldなら(`ctx.own_fields`、`__view_owner`自身やtemplateのdeclared parent aliasを含む)従来通り、②実fieldでなくかつ`implicit_owner.bindable_fields`に含まれるなら`__view_owner`をupgradeしその`vm()` getterを経由してbridgeする(`<upgraded>.vm().label()`)、③どちらでもなければ元の(無条件)挙動へfall backする。raw Rust側(`ViewClosureRewriter`)の2segment `Expr::Path`分岐にも対称的な`resolved_implicit_bindable_owner`を追加している。

**PR #165 post-final rereview remediation、A9**(direct source-field/qualified-pathのreactive追跡): 依存追跡3関数(`collect_view_expr_owner_properties`/`view_expr_has_reactive_dependency`/`view_expr_depends_on`)は元々`ctx.mutable_own_fields`(隠しComponent自身のmutable own field、通常ほぼ空)しか見ておらず、直接の裸source field参照(`TextBlock { text: label }`)もsource-qualified path(`vm.label`)も、生成時点で正しく読めても`__resync___view_owner`/`__resync_vm`のmatch armに一切登録されないため、popupが開いている間ライブ更新されなかった。3関数それぞれへ`implicit_owner.reactive_fields`(裸の1segment名を`(__view_owner, field)`という正準dependency identityへ変換)と`implicit_owner.bindable_fields`(2segment pathの`owner`側判定)を考慮する分岐を追加した——`format!`マクロの inline capture分岐も同様に拡張済み。`vm`のような論理bindable ownerは物理fieldではないため、既存の`bind_owners`(物理field専用)には追加できない——別途`implicit_bind_owners`(`ctx.own_fields`に同名の実fieldが無い`bindable_fields`のみ)を導出し、`property_resync_methods_for`を*変更なしに*再利用して(この関数自体は`owner_name`を単純な文字列一致でしか見ておらず、物理fieldかどうかを区別しない)`__resync_vm`相当のmethodを生成し、`subscribe_stmts`側にのみ新しいbridging code(`__view_owner`をupgrade→`.vm()`→その値へ`ObservableExt::subscribe_property_changed`)を追加している——第二の購読engineではなく、既存機構の並行適用である。

`context_popup`の代入site自体では、`ViewExpr::DeferredView`から`ViewFactory::new(move |ctx| { .. })`を生成する(`docs/design/runtime/view_factory_design.md` §2の`ViewFactory`をそのまま利用)。生成closureがenclosing lexical ownerのweak参照を復元する方法は、このfactory式が実際にemitされる場所によって2通りある(PR #165 A3):トップレベル(`ctx.implicit_owner`が`None`、つまりこのfactoryが真のlexical owner自身の生成コード内でemitされる場合)では`self.__self_weak`(`__build_view`の`__most_derived` localと同じ復元手順)からdowncastして復元するが、nested(`ctx.implicit_owner`が`Some`、つまり別の隠しComponentの内部でemitされる場合)では`self`自体が真のlexical ownerとは異なる型のインスタンスであるため`__self_weak`downcastは使えず、代わりに外側の隠しComponent自身が既に保持している`self.__view_owner.clone()`をそのまま再利用する。いずれの経路でも、popup open毎に隠しComponentの新しいinstanceを`__new_unmounted`→`mount`する。詳細な実行時sequenceは`docs/design/runtime/popup_context_menu_design.md`の該当節を参照する。

`context_popup`のように`elwindui-codegen`内にlocal `TypeInfo`を持つ対象(このcrate自身のtest fixture)向けの代入は、`is_option`に基づき`factory`または`Some(factory)`を直接emitする(3.5のlocal-TypeInfo経路)。一方、実際の`TextBlock`/`Window`など real builtin(local `TypeInfo`を持たない)向けの代入は、`__elwindui_props_{Type}!(@field_type {field})`という既存のcross-crate field-type transport(Refs #90、`synthesize_external_base_fields`と共有)を通じて実際の宣言型を読み取り、`elwindui::core::ui::__coerce_deferred_view_assignment_target::<@field_type ...>(factory)`へ変換する(PR #165 A4)。この関数は`ViewFactory`/`Option<ViewFactory>`のみを実装するsealed trait `DeferredViewAssignmentTarget`の`from_view_factory`を呼び出し、宣言された型が受け付けない場合は`#[diagnostic::on_unimplemented]`付きのcompile-time errorとなる——`Some(factory)`を無条件でemitすることは決してない(型がまだ分かっていない段階で形を決め打ちしないため)。

### 3.4 依存解析

属性の値は、短い形（文字列、数値、path、配列、要素、closure、`t!`、`view!`）を先に読み、その後に演算子などの続きがあれば、全体を1つのRustの式として読む。`TokenStream::to_string()` は改行を保たないので、式の終わりは、次の属性・子要素・制御構文・`}`・`,` の始まりで決める（#468）。

binding式からdependencyを抽出し、initial assignment、sourceからtargetへのsubscription、必要ならtargetからsourceへのwrite-backを生成できる形へ正規化する。

動的 `for` のitem bindingでは、安定したitem identityと書込み可能fieldを検証する。生成したsubscriptionは各dynamic childが所有し、childの削除・置換と同時にdropされる。汎用runtime Binding objectへ意味論を移さず、静的に解決した型付き経路を生成する。

テンプレート本体の再同期は、本体が読むtemplated controlのpropertyが変わるたびに、本体の要素の属性を設定し直す。規則は次のとおりである(#458)。

- templated controlのproperty(`alias.property`、既定テンプレートの裸の名前)を読む属性は、宣言元のclassによらず設定し直す。attached property(`Grid::row`など)は、通常の`view!`と同じく構築時だけ設定する。
- 設定し直しは本体全体に及ぶ。要素の内部で変わった値を残す属性は、`<=>`で束縛する。
- テンプレート本体と`for`の行では、固定`#[param]`へ渡した値は要素を構築したときのまま保つ。行の外の通常の`view!`では、固定`#[param]`へのリアクティブな値はコンパイルエラーである。固定かどうかを知るのは宣言元のclassだけなので、props macroの`@set_unless_fixed`とconstructor ABIの`@resync_item_set`が決める。

後から設定する値は、構築時と同じ規則で宣言型へ変換する(`Option<T>`のpropへの`T`、`String`のpropへの`&str`など)。

`once!`の値は、通常の`view!`でもテンプレートでも一度だけ設定する。通常の`view!`ではmount時の`ResyncFilter::Once`がこれを担い、テーマの変更で走る全体の再同期(`ResyncFilter::Repeat`)には含めない。`once!(BrushStyle::Primary)`のように、式が変化する値を読まないbrushだけは、役割を現在のテーマで解決し直す。generated componentの要素では、どのpropertyがbrushかを宣言元のclassが知るので、`@refresh_brush`と`@initial_brush_with_environment`がbrushだけを設定する。

固定`#[param]`へは、変化しない値(作者自身の`#[param]`を含む)と`once!`の値を、行の外の通常の`view!`でも渡せる。型の変換はconstructor ABIの規則に従う。別クレートの`Option<T>`の`#[param]`は、`T`型のリテラルと式(`Some(..)`は不可)、`None`、作者自身の`Option<T>`型または`T`型のフィールドを受け取り、`Option<T>`型の定数は受け取らない。

view rootの要素(基底)は、作者自身の既定値付き`#[param]`と`#[prop]`の値が決まる前に構築する。そのため、rootが基底へ渡す値は3つに分かれる(#462)。

- 基底の必須入力は、構築に使う。まだ決まっていない値と変化する値は`fixed_root_input_errors`がコンパイルエラーにする。必須かどうかは、同じクレートの基底では`TypeInfo`で、別クレートの基底では`@required_params`で得た一覧で決まる。その名前は、どの再同期も設定しない(`ViewCtx::root_constructor_inputs`)。
- 作者自身のフィールドを読まない値は、基底を構築した直後に設定する(`shape_root_initial_sets`)。
- 作者自身のフィールドを読む値は、合成componentの`mount`が、environmentフィールドを解決した後、基底をmountする前に設定する(`root_values_before_base_mount`)。`mount`では作者自身のフィールドの値がすでに決まっている。設定済みの`once!`の値を、後の`ResyncFilter::Once`は繰り返さない。使用箇所の要素に構築時に渡した`once!`の値も同じである。`#[id]`で子要素を読む値は、子要素がまだないので、これまでどおりmountの再同期で設定する。
- 値を設定する経路は`@initial_with_environment`と`@initial_brush_with_environment`である。変化する値を固定の`#[param]`へ渡すと、再同期の経路`@update_chain_with_environment`がコンパイルエラーにする。

テンプレートを持つcomponentの`body:`の設定は、`construct`の最後に適用する。設定が既定値付きのフィールドを読む場合は、使用箇所の値を受け取る`__set_initial_*`と、mount前の`set_*`が`__elwindui_apply_settings_of_<field>`を呼び、そのフィールドを読む設定だけを適用し直す。`#[environment(..)]`のフィールドを読む設定は、`mount`がそのフィールドを解決した後、基底をmountする前に適用する(`__elwindui_apply_environment_settings`)。

初期値の優先順位は、内側の値の適用を止めて守る。内側の値は、外側の値より後に適用されることがあるためである。

- 外側(派生のrootと使用箇所)は、値を設定する前に、設定する名前を`EmbeddedViewSync::__elwindui_claim_initial_values`で伝える。各階層は受け取った名前を`__elwindui_claimed_values`に加え、自分の基底へ中継する。constructor ABIは、枠組みのpathを書かずに済むよう、`@new`の中で固有method`__elwindui_claim_use_site_values`を呼ぶ。
- 各階層は、基底が組み込みでもgeneratedでも、mountまでの適用とテーマの変更では、伝えられた名前を飛ばす。フィールドの変更による再同期(`ResyncFilter::Property`)は適用し、自分の値が外側の値を置き換えたことを記録する(`ClaimedValues::replace`)。置き換えた後のテーマの変更では、その名前のbrushだけを設定する。

viewを作っている間は、要素がそろっていないので、本来の購読をまだ始められない。その間に子の`on_mount`などが共有するviewmodelやstoreを書き換えると、先に作った要素に変更が届かない。`BuildChanges`がこの間の変更を記録する。

- `mount`は、基底をmountする前に、viewが読む値の元(自分のフィールド、基底、`#[bindable]`、store、入れ子のowner、`#[environment(..)]`、brushの役割)を観測し、変わったものの名前だけを記録する。
- 各階層は、自分の購読を終えた直後に、記録した変更を通常の変更と同じmethodで適用する(`__elwindui_apply_build_changes`)。自分の`on_update`は、その後に購読する。基底の`on_mount`が起こした変更も派生に届く。本来の購読がすでに適用した変更は、記録から取り除く(`BuildChanges::applied`)。
- 変わっていない値は設定し直さないので、子の`on_update`は余分に動かない。変わったかどうかはcomponentごとに記録するので、構築中のhookから変更された、mount済みの別のcomponentは、通常どおり動く。
- テンプレートは、構築の最初に`__elwindui_build_changed`を用意し(`template_build_observers`)、変わっていれば、最初の再同期の代わりに通常の再同期を行う。変わらなくなるまで繰り返す。

動的な領域の更新中は、領域のslotと分岐のcacheを借用している。領域が作る子が、viewの読む値を`on_mount`などで変えると、同じ更新に再び入ることになる。`RegionRefresh`がこれを順番に処理する。

- viewは、更新中に届いた変更を適用せず、値の元と名前だけを残す(`defer`)。更新が終わってから、`BuildChanges`と同じ`__elwindui_apply_changes`で適用する。更新中に求められた更新は、その更新の後にもう一度行う。
- viewが自分のroot(合成した基底)へ渡す値は、保留しない(`__elwindui_resync_root_*`)。rootはどの領域にも属さないので、更新中でも設定できる。後から適用すると、その間に届いた外側の値を置き換えてしまう。更新後の適用は、root以外の要素だけを設定する。
- 更新中にviewがunmountされたら、残りの領域も保留した変更も扱わない。そのとき作っていた領域の子は、viewのunmountでは見つからないので、更新の最後にunmountする(`DynamicRegionSlot::unmount_children`)。
- 分岐の値の束縛し直し(`__rebind_*`)が求める更新は、続く領域の更新が兼ねる(`bindings_ready`)。
- テンプレートは、変更ごとに本体全体を再同期するので、更新を繰り返すだけでよい。作りかけの行は通知を受け取れないため、`RowObservers`が通知された読み取りの番号を残し、繰り返しの更新でその番号だけを行へ伝える(`repeat_notified`)。すべての行へ伝えると、必須入力を読む行を作り直し、更新が終わらなくなる。
- `RegionRefresh::MAX_PASSES`回で落ち着かなければpanicにする。

mountの最後とテーマの変更で走る再同期は、generated componentにはbrushだけを設定する(`ResyncFilter::Repeat`)。同じ値をもう一度設定すると、その値を読む設定が適用し直されてしまう。そのため、generatedの基底に渡した変化しない値は、brushとしてだけ解決し直し、`BrushStyle`のまま受け取るpropertyには設定しない。`#[id]`の要素を読む値は設定する。

作者自身の`Option<T>`型のフィールドは、`@typed`を付けてclassの連鎖へ渡す。宣言元が既定値付きの`Option<T>`の`#[param]`かどうかは、`@if_option_param`で問い合わせる。

`None`や定数のように大文字で始まる名前は値であり、継承したpropertyの名前として扱わない。

テーマの変更は、次の経路で要素のbrushへ届く(#462)。

- 通常の`view!`の要素は、component自身の購読が全体の再同期で更新する。
- `if`/`match`の分岐の要素は、同じ購読が`__elwindui_refresh_scoped_brushes`で更新する。このmethodは`ResyncFilter::Brushes`を使い、semantic brushのpropertyだけを設定する。`EnvironmentScope`の値を書いた後にも呼び、scopeの中の要素を更新する。
- `for`の行とテンプレートのinstanceは、`emit_semantic_brush_observers`が自分の購読を作る。購読は要素が属する環境ごとに1組で、行の`__dynamic_item_subscriptions`、またはinstanceの`__subscriptions`が所有する。更新のclosureは要素と分岐のcacheを弱参照で持つので、要素を延命しない。
- 分岐の中の`EnvironmentScope`は分岐と共に作り直すので、購読は分岐の外側の環境に対して行う。

`for`の行の購読は、行が取り除かれたときのほか、componentがunmountしたときにも解放する(`DynamicRegionSlot::release_subscriptions`)。

view本体が外側から読む名前は、`free_names`が有効範囲をたどって求める(#464)。`for`のitem、`if let`/`match`の束縛、`let`、closureの引数、Rustの`let`は、それぞれの範囲の中だけで名前を隠す。`template_view!`が捕捉する値、deferred viewが継承したプロパティとして読む候補、分岐の外で読まれる束縛名のエラー(`binding_read_outside_its_arm`)が、この結果を使う。束縛は名前で引くので、分岐の外の読み取りを許すと、別の値を読むか、subjectの展開が終わらなくなる。このエラーは、codegenが実際に読み替える名前だけを数える。文法を知らないマクロの中では、式の位置にあるowner path(`doc.title`)の起点だけである。大文字で始まるpatternの名前(`None`、取り込んだvariant)は束縛ではない。

単独の`template_view!`が外側の関数の値を読むとき、更新のclosureは複製を持つ。要素の構築が元の値を消費することがあるので、複製は構築より前に作る(`with_own_captures`)。捕捉した値のフィールド(`th.on`)は、読む場所で複製する(#466)。捕捉した値かどうかは`ViewCtx::is_captured_value`が決め、同じ名前のitemや束縛があればそちらを読む。

ライフサイクルのhookがテンプレートの親を読むとき(`hook_reads_parent`)は、実行のたびに弱参照から親を得る。hookは親を延命しない。既定のテンプレートの`on_mount`はcomponentのmountの中で動くので、そこにあるcomponentの`Rc`を別名とする。

購読を作るのは、semantic brushのpropertyを持つ要素があるときだけである。どのpropertyがsemantic brushかは宣言元のclassに問い合わせる(`semantic_brush_query_for`)。リテラルと、変化する値を読む`once!`は対象にしない(`semantic_brush_attributes`)。

### 3.5 コード生成

generatorは検証済みASTから次を組み立てる。

- componentのconstruct、property初期化、child tree構築
- event wiringとtyped callback
- dependency subscriptionとlifetime ownership
- dynamic regionの生成、更新、reconciliation呼出し
- viewmodel actionとDSL enum連携に必要なRust構文

`if`/`match` のarmに直接置いた要素は、入れ子の動的領域で区切った連続部分ごとに、別のslotを持つ（#468）。1つの連続した範囲として差し替えると、間にある領域の要素を消し、古い要素を残す。armの中の `EnvironmentScope` は自分の要素を持たず、中身はarmに属するので、動的領域を含むscopeは、他の要素と並ぶとき、scopeごと1つの領域にする（`separate_interleaved_runs`）。

要素の添付プロパティは、`PlannedNode` の中では `Owner::field` という名前の属性として持つ（#468）。依存の収集、通知での再同期、`for` の項目の監視が、通常の属性と同じ経路を通る。違うのは代入だけで、`emit_attached_setters` が `set_attached` を呼ぶ。

フィールドの型の扱いは2つに分ける（#468）。`Cell` に格納するのは、型名から `Copy` とわかるRustの基本型だけである。それ以外は `RefCell` に格納し、getterが複製を返す。setterへ値で渡すか参照で渡すかは、格納とは別に決める。

値制約は、setterが値を書く前に検査する。違反した代入は書き込まず、標準エラー出力に出し、そのフィールドの通知だけを送る。通知によって、結び付いた入力欄が元の値へ戻る（#468）。mount前のsetterと `__set_initial_*`、コンストラクタの引数と既定値は、最初の値なのでpanicにする。宣言とリテラルの検査は `constraints.rs`、実行時の比較と警告は `elwindui_core::constraint` が持つ。

`view!` のリテラルの検査は `codegen/literal_checks.rs` が、書いたcomponentの要素を1回だけたどって行う（#468）。属性が色かどうかは宣言したclassだけが知っているので、props macroに `@if_color` で尋ねる。`impl` の展開に届くDSLの文字列は位置を失っているため、`struct` の展開が、不正な文字列ごとに元の位置でエラーを出すmacro（`__elwindui_literal_span_<Name>`）を生成しておく。

`view` を持たないcomponentの継承は、内部にbaseを持たず、祖先のフィールドとメソッドを1つの型へ並べる（#468）。上書きされた本体の残し方は、3.5の「componentのoverrideの橋渡し」と同じである。`#[overrides] #[computed]` は、並べたフィールドの式を差し替える。

event名とpayload型は宣言metadataから導出する。特定event名をcode generatorへ追加して意味を決める方式は採らない。

#### ビルトインと同じ名前のcomponent

`view!`の要素と`inherits`の裸の名前は、`BUILTIN_NAMES`(`elwindui-core`のclassの名前と一致することを単体テストで確かめる)に
あればビルトインである。symbol tableは型名で引くので、同じ名前のcomponentは、取り違えないように次のように登録する。

- 他のcomponentを生成するとき、`Grid`という名前のcomponentは`crate::Grid`として登録する(`table_name`)。そのpathを`inherits`に
  書いたcomponentの`ComponentDef::base`も`crate::Grid`になる。
- そのcomponent自身を生成するときは、自分は裸の名前のまま登録し、自分と兄弟のviewと`inherits`にある裸の同じ名前を、parserが
  `elwindui::ui::Grid`へ書き換える(`OwnNameScope`)。

#### Facadeと裸のビルトイン名

`elwindui`(`crates/elwindui/src/lib.rs`)は、有効なbackend crateと`elwindui_core::ui`を1つの`elwindui::ui`へ再エクスポートする。このため正準パスはbackendに依存しない。`view!`の中の裸のビルトイン名は、生成コードの各構築blockが先頭に持つ`use elwindui::ui::*;`で解決する。DSL独自の名前解決規則ではない。

componentはビルトインと同じ名前(`struct Grid`)でもよい。そのため、生成コードはcomponent自身の型とtraitを元の名前で書かない。componentの隣に別名`__ElwindUIOwn_<Name>`と`__ElwindUIOwn_<Name>Ext`を置き(`own_type_alias`)、それで指す。元の名前で書くのは、型の宣言と`#[class] impl`の対象だけである。

#### Attached property

`#[attached]`の値は、`UIElement`の`(owner, field)`をキーとする型消去された格納領域に入る。書き込みは、構築直後と、値が読むものが変わったときに、`emit_attached_setters`が`set_attached::<T>(..)`を出力して行う。`T`はownerの宣言から決め、同一crateのownerでは`TypeInfo::attached_field_types`、builtinのownerではそのprops macroの`@attached_set`を使う。読み出し側(例: Coreの`grid_cell_of`)は同じ型で`get_attached::<T>(..)`を呼ぶ。owner側のschemaだけで型が決まるので、新しいownerを追加しても`UIElement`とcodegenは変わらない。

値を書けるのは、生成コードが構築した要素の`UIElement`へ到達できる場合だけである。`inherits NativeControl`を宣言せずにviewのrootがnativeになるユーザー定義componentにはこの経路がなく、未対応である。invalidationは[`layout_design.md`](../runtime/layout_design.md)を参照する。

#### `#[id(..)]`アクセサと自分のプロパティの再同期

`#[id(..)]`を付けた束縛は、構築後も値を保持するnodeとして計画する。アクセサは保持した`Rc`をcloneして返す。実行時のid検索は持たない。

componentが自分で宣言したプロパティのsetterは、生成時に求めた依存関係に従い、該当する再同期を直接呼び出す。購読オブジェクトを経由するのは、祖先・ViewModel・store・Environmentなど、変更元が自分のsetterではない場合だけである([`observable_reference_design.md`](observable_reference_design.md))。

#### 有効なcontentの変換

裸の子要素の格納先は、要素の実効 `#[content(field)]` metadata と、その field の型だけから
決める。generator は型名 (`Control` など) を検査して lowering 経路を選択してはならない。

```text
effective #[content(field)] metadata
        + field type
        -> scalar or collection lowering
```

scalar field は静的にちょうど一つの子を検証し、`set_<field>(child)` へ lower する。
collection field は宣言された collection surface へ順序を保って挿入し、既存の dynamic
reconciliation を使う。dynamic な template child も同じ shape resolver を使い、scalar なら
active branch を setter で置換し、collection なら effective getter に対する
`DynamicChildSlot` で reconcile する。`LayoutExt` の有無は host shape の判定には使わない。

親の `#[content(field, lazy)]` は、直下の `for` を遅延させる。親が外部 crate の要素でも判定できるよう、refresh の生成コードは親の props macro の `@content_lazy { 遅延 } { 通常 }` に両方の lowering を渡して選ばせる。遅延側は item の renderer を `LazyItemsSource` に包んで `DynamicChildSlot::replace_lazy_items` へ渡し、host の children には代理要素 `LazyItems` を 1 つだけ置いて使い回す。renderer は後から何度も呼ばれるので、component と template の owner は `WiringWeak` で捕捉し（host が component を生かし続けない）、外側の `for` の item・Environment scope は clone で捕捉する。builtin の親は `lazy` を宣言しないため、生成コードは変わらない。

`for` の Rc item 購読は、TypeInfo を持たない要素（組込み要素と外部 generated component）でも構築時と同じ props macro 経路で値を再適用する。item が通知を持つかは `ItemObservation` の autoref dispatch が item 型の確定後に判定し、`ObservableExt` を持たない plain `Rc<T>` には購読しない。外部 generated component の field が runtime-writable かは定義側 ctor macro の `@resync_item_set` が判定し、固定 `#[param]` は何も展開しない。

`for` の行は `ViewCtx::rows`（外側からの item の列）を持つ文脈で生成する（#422）。item 名は component のフィールド・owner・束縛を隠す。行の構築は領域の refresh から後で実行され、`__build_view` のローカルは使えないため、component では値を receiver から読む（`ViewCtx::construction_mode`）。template はローカルを保持したままなので従来どおりである。

行の外の値（component の値、または外側の item）を読む属性は `emit_row_outside_observers` が属性ごとに更新関数を1つ作る。更新関数は `capture_scope` で owner と要素を弱参照、item を共有所有で捕捉する（遅延 `for` の renderer と共通）。`Rc` でない item は slot が `Rc` に包んで renderer へ渡し（`row_item_ident`）、行の中では従来どおり `&T` として見える。

- component の値は、読み取り箇所ごとに計画時に番号（`RowRead::id`）を振り、行が `elwindui_core::reactive::RowObservers` にその番号で登録する。`__resync_<property>` 系のメソッドは、その property に依存する番号だけを通知する。行の外を読まず、下記の revision も使わない view には、この登録簿も通知も生成しない。
- template では、どの番号がどの templated parent property・owner property に依存するかを `template_row_dependencies` が求め、該当する購読だけが通知する。`#[bindable]` の parent property は内部のどの変更でも通知するため、それを owner として読む箇所には owner が入れ替わったときだけ通知する。refresh 自体は行へ通知しない。
- `Rc` item は、自分の item も外側の item も `ItemObservation` で購読し、式が読む property（`item_properties`）以外の通知を無視する。型が生成時に分からない item は、実行時に observable な `Rc` かどうかを `BindingValue` で判定して購読する。
- `Rc` identity の無い collection は、それ自体も番号を持つ（`DynamicPlan::For::revision`）。`RowObservers` は番号ごとに通知回数を数え、slot は行を作ったときの回数を覚える。回数が同じなら、view の refresh は行に触れない。
- 分岐の binding（`if let` / `match`）を読む行は、binding の subject が読む property の変更で更新する（`read_depends_on` が subject をたどる）。領域の refresh は binding を毎回束縛し直し、`Rc` でない値は変わったかを判定できないため、束縛し直しただけでは行へ通知しない。binding が指す owner 自身の変更は、その購読（`__owner_dispatch_<binding>`）から通知する。

すべての購読は行の `DynamicChild` に属する。

**行の中の領域**（#468、`codegen/row_regions.rs`）: 行と、行の中の分岐の arm は、同じ `emit_row_body` が組み立てる。結果の `DynamicChild` は、要素・分岐・入れ子の `for` の並び（`RowContent`）を持つ。

- 分岐の実体は `RowBranch`、直下の `for` の実体は `RowList` で、どちらも選ばれた中身を覚えるだけで、host には触れない。`RowBranch::select` は、arm の番号か、取り出した値の identity（`BranchKey`。`Rc` は同一性、ほかの値は毎回別とみなす）が変わったときだけ arm を組み立て、前の arm の購読をその場で解放する。
- host へ書くのは、その行を置く `DynamicChildSlot` だけである。`reconcile` が、行の現在の中身を平らに並べ、host の自分の範囲と比べて、違う要素だけを出し入れする。出し入れの最中に別の変更が来たら、終わってからもう一度書く。
- 中身が変わった領域は、`RegionUpdater` で書き直しを頼む。行の要素が持つ領域では、その要素の slot（単一の content なら setter）を書き直す。view の `for` の直下の領域では、行の位置を知る view の refresh を呼ぶ。1回の通知で何行の分岐が変わっても、view の refresh は1回にまとめる（`RowObservers::run`）。updater は弱参照で、行が所有する `RegionUpdateOwner` とともに無効になるので、循環しない。
- arm の pattern が取り出す値は、行の item と同じ扱い（`ViewCtx::with_row_arm`）なので、読み取り・購読・ハンドラの捕捉は item の仕組みをそのまま使う。
- 遅延 `for` の host は、行を組み立てずに行数を知る必要がある。そこで、直下の領域を1つずつ `VerticalLayout` で包んだ body から、遅延用の renderer を別に作る（`lazy_host_entries`）。

行の `on_*` ハンドラは、分岐の要素と同じく共通の `emit_wiring_with_widget` で配線する（#425）。行の item は借用なので、`bind_row_items` / `capture_row_items` が、本体が読む item だけの `Rc`（`Rc` でない item は `row_item_ident`）を登録前に clone し、本体の中で同じ名前と型の参照として束縛し直す。どの item を読むかは `ViewClosureRewriter` が字句スコープに従って集める（`row_items`）。ローカル変数に隠された名前や、メソッド名・フィールド名は数えない。構文の分からない macro の中だけは、token に名前があれば読むとみなす。配線の receiver は、行の中でも外でも常に内部専用の名前（`wiring_receiver`）なので、item、ハンドラの引数、本体のローカル変数を `this` と名付けてもよい。本体が、それらに隠されていない `this` を読むときだけ、component 自身を `this` として束縛する。

template のハンドラは、templated parent と refresh cell を弱参照で捕捉する（`wiring_capture` / `refresh_capture`）。要素は templated parent が所有し、cell は refresh callback を通じて templated parent に届くため、強参照では循環する。cell はテンプレート instance の `__subscriptions` が保持し、unmount で解放する。refresh callback 自身も、cell、templated parent、root 要素を弱参照で持つ（`weak_refreshed_root`）。`let` を root に置くと、要素の binding と `let` の別名が同じ要素を指すため、その全部を弱参照にする（`LoweredTemplateBody::refreshed_root`）。instance を所有するのは templated parent（deferred view では root）の hook なので、強参照では unmount せずに drop したときに解放されない。
`Control` は内部 scalar `visual_root` content destination を宣言し、
setter が private `template_root` replacement path へ委譲するが、この runtime 実装は generic
lowering からは見えない。`Layout` の `children`、`ContentControl` の `content`、将来の
specialized control の typed `children` はすべて同じ metadata-driven rule を通る。

component自身のauthored presentationと、componentを使用する側のbare childは別のlowering siteである。
`template: template_view!`はshared semantic lowerer/planner/emitterを通じてtyped `ControlTemplate<Self>` factoryに
なり、generated mountは最終具象型に特化したproviderをインストールするだけである。Environmentのexact lookup、
default/override選択、prepare、factory build、template-root attachment、`on_apply_template`の順序とstateは
Core `Control`がfirst application時に一度だけ所有・実行する。使用側のbare childはtemplate lowererを経由せず、
effective `#[content(...)]`のscalar/collection loweringへ送られる。この区別はtype-name dispatchやhidden
presentation metadataではなく、authoring slotの種類から決まる。

テンプレートを持つgenerated componentがexternal shapeのscalar content slotを継承する場合、そのslotは
component自身のeffective field listに重複してコピーしない。使用側の名前付き`content:`値だけを、継承元
shapeのexported `@set` protocolへ渡し、generated componentが`__mount`する前にlogical contentを設定する。
値のtrait-object化は宣言側shape macroの型情報で一度だけ行うため、consumer側にreflectionや別の
content-binding engineは導入しない。

#### 派生viewから継承フィールドへのアクセス（#166）

自前の`view`を持つshape合成component(`is_shape_composition`)は、祖先が宣言したフィールドを
**宣言元が唯一所有する**(Model A)。派生側は継承フィールドについてgetter/setter・
`{Derived}Property` variant・constructor引数・格納領域を生成せず、`base`値経由で宣言元の
accessorを呼ぶ。

- `ViewCtx::inherited_fields`: effective fieldsからsource-localな宣言を除き、DSLの値位置で裸参照
  されている名前(祖先`#[state]`は`resolve_effective_fields`の時点で除外済み、root上の同名転送
  `padding: padding`は既存の転送意味論を保つため除外)。読み書きとも下の`inherited_props_macro`経由
  (`@inherited_get`/`@inherited_set`/`@inherited_op_assign`)へ lower し、`<recv>.base.<name>()`の
  直接呼び出しは生成しない。宣言元classのarmが`__elwindui_as_own_ext`(`class_macro_design`)を通じて呼ぶため、
  submoduleにある基底や
  別クレートの派生componentでも生成コード(独立したinherentの`__resync_inherited_<name>`を含む)が
  DSL作者のtrait importに依存しない。
- `ViewCtx::inherited_props_macro`: 直近のbaseの`__elwindui_props_<Base>!`。生のRust
  (イベントハンドラ本体・`format!`引数・hook)やDSLの値位置で他の規則で解決できなかった裸の
  snake_case名は、`@inherited_get`/`@inherited_set`へ渡す。shape macro連鎖が宣言元の
  getter/setterへ到達し、どの祖先も宣言していなければ元の裸の名前をそのまま返す。consumer側は
  同一クレート・別クレートを問わず祖先のschemaを分類しない(`@field_type`と同じ「rustcに委ねる」境界)。
  複合代入`name op= rhs`は、宣言元のgetterで取得した一時値へ**元の`op=`をそのまま**適用してから
  setterへ渡す(`@inherited_op_assign`)。値型に要求されるtraitは作者が書いたもの(`AddAssign<Rhs>`)の
  ままで、`Add`へ変わらない。未宣言名はfallbackで元の`name op= rhs`そのものに戻る。
- 変更伝播: 派生componentはmount時に`ItemObservation(&this.base)`経由で`base`の名前付き
  `ObservableExt`を購読し、プロパティ名で振り分ける。自分のフィールドの`__resync_<name>`と同じく、
  継承名ごとにinherentな`__resync_inherited_<name>`(その名前に依存する属性だけを再適用)を生成し、
  動的領域の条件・値・collectionが依存する名前のときだけ`__refresh_dynamic_regions`も呼ぶ。依存する
  属性・動的領域を持たない名前にはmethodも分岐も生成しないため、無関係な祖先プロパティの変更では
  何も再評価しない。依存候補は`collect_inherited_dependency_names`で集め、実際に依存のある名前だけを残す。`base`を持つ生成
  componentの`ObservableExt`は自分の`{Component}Property`購読と`base`の`ObservableExt`購読を
  1つの`Subscription`に束ねるため、祖先のプロパティ名も多段に伝わる(hand-writtenなbaseは
  `ItemObservation`のautorefで無購読)。継承フィールドを読む式は依存解析上reactiveとして扱う。
- 各生成componentは自分の`*Ext`に`__refresh_dynamic_regions`を持ち、派生型は祖先の`*Ext`も
  実装するため、生成コードの内部呼び出しは`<Target as TargetExt>::__refresh_dynamic_regions(..)`
  (`ViewCtx::refresh_call`)と`elwindui::core::ui::UIElementExt::invalidate(..)`で明示的に修飾する。
- 修飾パスで書かれ、ローカル`TypeInfo`を持たない外部生成componentを`inherits`した場合、合成rootの
  型パスは修飾パス(`ComponentDef::base_path`)のまま保持し、symbol tableを引く名前(`ComponentDef::base`)もパス全体とする。
  末尾の名前だけで引くと、同じ名前の自分のcrateのcomponentを基底と取り違えるためである。shape/ctor macro・`*Ext`パスを
  定義側クレートで解決させる(裸名のままだとbuiltinの`elwindui::core`/`elwindui::ui`へ誤って
  解決される)。そのような外部生成componentを`inherits`する**`view`を持たない**componentには、
  frontend(`component_frontend::component_and_view_from_item_struct`)が空の暗黙合成body
  (`view! {}`)を補う。同一クレートの基底なら`resolve_view_for`で基底のviewを継承できるが、外部基底の
  `ComponentDef`は見えないため、空bodyで外部基底そのものを合成rootにし(基底のview/contentは定義側が
  所有)、shape macroを持つ通常のshape合成`#[class]`参加者として、さらに継承できる中間hopにする。
  layout builtin(`VerticalLayout`/`HorizontalLayout`/`Grid`、`component_frontend::is_layout_builtin_base`)を
  直接`inherits`する`view`を持たないcomponentにも同じ空bodyを補う。補わないと`generate_component`の
  非UIなdata structとして生成され、`{Name}Ext`もshape macroも持たないため派生の基底になれない。
- 派生`view`のroot直下の子(静的・動的とも)は、基底の`view`がすでに置いた子の**後ろ**へ記述順に並び、
  さらに派生した階層の子はその後ろに続く。ユーザー定義(生成)componentを基底とするshape合成では
  `ViewCtx::composition_base_prefix_root`を設定し、root直下の動的領域の開始位置(`dynamic_region_start`)を
  「基底チェーンの現在のroot寄与数(`EmbeddedViewSync::__elwindui_root_content_span`) + 先行する自分の子の幅」
  として毎回計算する。各階層のroot寄与数は「自分の`base`の寄与数 + 自分のroot直下の子の幅(`total_span`)」。
  builtinを基底とする場合はprefixが常に0なので従来どおり。動的領域のhost取得(`@content_dynamic_host_into`)は
  宣言元classのgetterを`__elwindui_as_own_ext`を通じて呼ぶため、基底のcontentが祖先(`Layout`の`children`)で宣言されていても
  派生側のtrait importに依存しない。
- **埋め込まれた基底の`view`**: 派生の`base`値として埋め込まれた生成componentは`__self_weak`が最派生型を指すため、
  自分の型への`Rc`を持たない。そこで生成componentは`elwindui::core::reactive::EmbeddedViewSync`を実装し、
  最派生componentが基底チェーンを1階層ずつ駆動する。各階層には最派生の`Rc`から射影した`EmbeddedHandle<Self>`
  (保持用には弱参照の`WeakEmbeddedHandle<Self>`)を渡す。
  - **mount**: 埋め込まれた基底は自分の`on_constructed`ではmountしない(最派生でないことを`__self_weak`で判定)。
    埋め込む側の`mount`は、rootが基底へ渡す値を設定してから(§3.4)、ほかの処理より前に
    `__elwindui_mount_as_base(弱ハンドル, environment)`を呼び、基底は弱ハンドルを
    `__elwindui_embedded_self`へ記録してから自分をmountする。以後その階層は`__elwindui_self_handle()`で
    自分へのハンドルを得られるので、mount中に作る`for`要素の配線や遅延構築分岐の配線も埋め込み時に動く。
    `__new_unmounted`+明示`mount`の経路でも基底は同じ順でmountされる。
  - **配線とunmount hook**: 最派生の`__build_view`は自分の配線・unmount hookの登録の後で
    `__elwindui_wire_embedded`を中継し、各階層は自分の配線とunmount hookを登録してから`base`へ中継する。
    unmount hookは登録順に実行されるので、`on_unmount`は最派生から基底へ順に一度ずつ実行される。
  - **購読と`on_mount`**: 最派生は自分の購読(`#[bindable]`・Environment・semantic brush・`on_update`)と
    `on_mount`の前に`__elwindui_mount_embedded`を中継し、各階層は先に`base`へ中継してから自分の購読と
    `on_mount`を実行する。よって`on_mount`は基底から最派生へ順に一度ずつ実行される。購読は各階層の
    `__property_changed_subscriptions`に入り、その階層の`__unmount_local`で解放される。
  - **プロパティ変更**: `__elwindui_embedded_property_changed(name)`は自分の`base`へ中継してから自分の
    プロパティ・継承プロパティの再同期と動的領域の更新を行う。最派生は`base`の名前付き`ObservableExt`購読の
    中でこれを呼ぶ。
  - 基底がbuiltin/手書きの場合は`EmbeddedNotify`のautoref dispatchで何もしない。viewを持たない派生
    (inherited view composition)は基底の`view`と同じhookを持つため、自分では`on_mount`/`on_update`/
    `on_unmount`を展開せず基底側の実行に一本化する。生成componentを基底とするshape合成で
    `base::on_mount()`/`base::on_unmount()`を書くと二重実行になるため`compile_error!`にする。検出は`rewrite_base_calls`をprobe receiverで適用し、`__base_<hook>`呼び出しへlowerされた箇所(AST上の`ExprMethodCall`とマクロ引数token)だけを見る(`block_calls_base_hook`)。文字列リテラルや無関係なpathは検出しない。
- **保存されるcallbackの所有**: shape合成・inherited view compositionのcomponentは自分自身がUI treeの
  ノードなので、子要素に保存するイベントハンドラ・双方向バインディング・`for`要素のハンドラは
  `ViewCtx::weak_wiring`により所有者を弱参照(`WiringOwner::downgrade_wiring`)で捕捉し、実行時に
  `WiringWeak::upgrade_wiring`で取り直す(所有者が無ければ何もしない)。強参照で捕捉すると
  `所有者 → 子 → ハンドラ → 所有者`の循環で、drop・unmountの後も解放されない。購読・unmount hookの
  弱参照も同じtraitを使い、`Rc<Self>`と`EmbeddedHandle<Self>`の両方で同じ生成コードが動く。ホスト合成
  (`inherits Window`)も同じく弱参照にする。表示中はアプリケーション層のWindow registry(Issue #254)が
  所有者の強参照を持つので、`close()`後は子要素に残ったハンドラが所有者を延命しない。templateの保存先
  (`ViewCtx::is_template_storage`)はtemplated parentへの既存の弱参照経路を使う。
- `for`のitem factoryは計画(`plan_dynamic_entry`)の時点で生成されるため、計画の前に暫定の
  `ViewCtx::mutable_own_fields`を設定し、`for`要素のハンドラからも自分の可変Propを読み書きできるようにする。
  item購読内でウィジェットを束縛する名前は`__elwindui_item_widget`で、ループ変数名`item`と衝突しない。
- 自分の可変Propへの複合代入(`count += 1`)は、継承Propと同じく自分のgetterで取った一時値へ元の`op=`を
  適用してsetterへ渡す。
- **基底の必須入力の自動転送(A2)**: 既定値の無い基底の`#[param]`/`#[bindable]`のうち、派生の合成rootが
  設定していないものは、`resolve_effective_fields`が派生の実効フィールドに残し、`generate_view`が合成rootへ
  同名転送(`name: name`)の属性を合成する。以後は既存のroot同名転送と同じ扱いで、コンストラクタ引数には
  なるが派生側に格納領域・getterは作らない(`ViewCtx::forwarded_inherited_fields`。構築後の読み取りは
  `inherited_field_read`、継承した`#[bindable]`の購読は埋め込まれた基底自身)。各生成componentは自分の
  `#[param]`を`#[fixed(name)]`として`#[class]`へ宣言し、shape macroの`@inherited_get`が宣言元のgetterへ
  解決できるようにする。
- **継承した`#[bindable]`**(#464): 派生の`view`が読む祖先の`#[bindable]`は、派生が格納しない所有者のroot
  (`ViewCtx::inherited_bindables`)として、自分の`#[bindable]`と同じ`__resync_<name>`・購読・構築中の変更の記録を
  生成する。値は基底のshape macroの`@inherited_get`で読む。祖先の名前は、同一クレートの連鎖では
  `TypeInfo::chain_bindables`、別クレートなどで生成を延期した基底では`@required_params`の応答から得る。途中のclassが
  設定した入力は派生のコンストラクタ引数にも実効フィールドにもならないので、実効フィールドからは求めない。
  `view`が読まない名前は購読しない(`owner_properties_read`)。
  deferred viewの隠しComponentは、祖先の`#[bindable]`と、sourceのcomponentもその`TypeInfo`も知らない名前を
  `ImplicitOwnerDef::inherited`で受け取り、source componentの`base`へ`@inherited_get`/`@inherited_set`で問い合わせる。
  どの祖先も宣言していない名前は、書かれたまま残る。
- **別クレートの基底の必須入力**: 派生のproc-macro展開時には別クレートの基底の必須入力が見えないため、
  2段階で生成する。
  - 1段目(`generate_component_impl_real`)は、基底が別クレートのclass(`is_external_base`。修飾pathで
    tableにないもの)または`TypeInfo::deferred_constructor`な同一クレートのcomponentなら生成せず、基底の
    shape macro(props macro)の`@required_params`を呼ぶ。`#[class]`はすべてこのarmを持ち、
    `#[constructor_inputs(..)]`で宣言されたコンストラクタ引数名(生成componentが継承分を先頭にした
    コンストラクタ順で宣言する。builtinは宣言しないので空)を並べて`elwindui::__component_with_base_params!`を
    呼び戻す。基底が生成componentかbuiltinかはここで判定しない(`inherits elwindui::core::ui::VerticalLayout`
    のような修飾pathのbuiltinも、必須入力なしとして同じ経路を通る)。
    応答は、祖先が宣言した`#[bindable]`の名前の一覧も運ぶ(#464、下の「継承した`#[bindable]`」)。
  - 2段目(`generate_component_with_base_params`)は受け取った名前を`ExternalBaseParamsScope`に置いて通常の
    生成を行う。`synthesize_external_base_fields`はそれらを実効フィールドの先頭へ
    基底の型エイリアス`<基底のpath>::__elwindui_required__<N>_<Base>_<name>`型で加える
    (`required_param_alias_path`。`{Name}Ext`などと同じく、生成componentと同じ場所にある兄弟item)。
    継承の基底になれる生成component(shape合成・inherited view composition)は自分のコンストラクタ引数ごとに
    `#[doc(hidden)] pub type`のエイリアスを生成する。公開traitの関連型(implの`type Ty`)にすると、引数の型が
    componentより非公開なときにE0446(hard error)となり、既存のcomponentがコンパイルできなくなる。
    エイリアスなら`private_interfaces` lintで済み、生成側で`allow`する。別クレートの派生がそのエイリアスを
    使えるのは型が派生側から見える場合だけである。その他のcomponentにはエイリアスを生成しない。
    基底値は`Base::construct(..)`を直接呼び(`#[class]`の`construct`書き換えに見える形)、各引数の変換だけを
    基底ABIの`@__ctor_arg_<name>`に任せる。派生自身のconstructor ABI macroでも、エイリアス型の引数の変換は
    基底ABIへ委ねる(`forwarded_required_param_conversion`。エイリアス名から基底のpathを復元する)。
    `<N>`は`<Base>`の文字数である。型名にもフィールド名にも`_`や`__`を含められるので、区切り文字ではなく
    この長さで`<Base>`を一意に復元する(`required_param_alias_base`)。
  - shape合成のrootが基底に設定した静的な値(祖先の通常Prop・既定値付きParam、builtinの`spacing`・`margin`など)は、
    基底を構築した直後に`shape_root_initial_sets`で初期値として設定する(rootのresyncは`reactive = false`の値を
    設定しないため)。設定するのはauthorした通常の値だけで、reactiveな値・要素・closureは従来どおりmount時の経路で扱う。
    - 基底が同一クレートでも別クレートでも同じで、すべての名前を基底のprops macro(shape macro)の
      `@initial_with_environment &<root>, name, value, env`へ渡す。どのclassがその名前を宣言しているか
      (生成componentかbuiltinか、何段上か)をcodegenは判定しない。`#[class]`の属性で宣言された連鎖を
      macroがたどり、最終的な解決はコンパイラに任せる(`class_macro_design`の`@initial_with_environment`)。
    - semantic brushの値は同じ名前を`__build_view`からも`@initial_brush_with_environment &self.base, ..`へ渡し、
      mount時の環境で解決する。どの名前がsemantic brushかはclassの属性(`semantic_brush`)で決まる。
    - 生成componentは既定値付きParamを`#[fixed(name: Type, default)]`、必須Paramを`#[fixed(name)]`として宣言する。
    - これらの文は`construct()`の中で`Self { .. }`より前に実行される。値が派生自身のコンストラクタの
      ローカル(必須引数・既定値付きフィールド)を参照すると`Self`へ渡す前にmoveしてしまうので、
      参照するローカルだけをブロック内で`Clone::clone`した値に束縛し直す
      (`clone_referenced_construct_locals`)。
  - 2段目のtokenは基底クレートのmacro展開の中で作られるので、1段目のattribute展開が渡すanchor identの
    解決文脈へ付け替える(`resolve_tokens_at`)。これで生成する`macro_rules!`の`$crate`やlintの扱いが、
    直接生成した場合と同じになる。
  - 同一クレートでそのcomponentを使う側は`TypeInfo::deferred_constructor`を見て、継承するなら同じ2段階生成を、
    `view`から構築するなら`crate::__elwindui_ctor_<Name>!`による名前付き構築(外部生成componentと同じ経路)を使う。

#### 手書きストレージのcomponentとconstructor ABI(PR #312 contract v3)

- constructor ABI(`__elwindui_ctor_<Type>!`)の名前はidentで受け渡す(`new!`、外部構築の`@new`/`@initial_named`、
  `@__ctor_arg_*`、`@resync_named`、`@is_semantic_brush_named`)。ABIが列挙しない名前をclassのprops macroへ
  渡せるようにするためである(文字列リテラルはmacro_rulesでidentに変換できない)。
- 手書きストレージのcomponentのABIは`codegen::class_constructor_abi`が、生成componentと同じ
  `build_constructor_macro`で作る。列挙するのは`#[constructor_inputs]`の入力だけで、ほかの名前は
  `delegate_props`(自分のprops macro)の
  `@set_chain_with_environment`(値の設定)と`@field_type`(`new!`の名前検査)へ渡す。`new`はclassの`new`で、
  mountは取り付けた側が行う。抽象classと内部専用の`construct`は`unconstructible_class_abi`(どの使い方も
  compile error)になる。facadeはbuiltinのABIをルートで再エクスポートする(具象型を定義するcrateが一つの所有者)。
- 宣言的componentに`construct`がある場合(`CustomConstructScope`)、生成した初期化は`#[class]` implの外の
  `__elwindui_generated_construct(__self_weak, <入力>)`になり、`#[class]`が行う親の`construct`呼び出しの書き換え
  (`Parent::__class_construct(__self_weak.clone(), ..)`)は`ParentConstructRewriter`が同じ規則で行う。
  `construct`の引数名は生成したコンストラクタ入力と同じ順でなければならない。
- 手書きストレージの判定がimplまで決まらない形(view・フィールドのDSL属性・structの段のclass属性のいずれもない
  struct、case iii)は、struct側が宣言的componentとして登録したうえで、その出力(rust-analyzer shadow)を
  impl側まで保留する。implに`construct`があれば登録を外して`#[class]`として展開し、保留した出力は捨てる。
  なければ保留した出力をimplの出力と一緒に出す。rustcにもrust-analyzerにも正しい形だけが見える。
- constructor ABIの`@environment $target`は、型の隠し関連関数`<$target>::__elwindui_application_environment()`
  (`application_environment_fn`)を呼んでアプリケーション環境を返す。この関数は生成componentでも手書きストレージの
  componentでも型を定義したcrateで生成されるので、Coreへのパスはそのcrateで解決される。`new!`の展開は
  `elwindui::`を直接書かないので、facadeをCargoの別名で依存するcrateからも、生成componentも手書きストレージの
  componentも構築できる。
- 手書きストレージのcomponentは、`construct`からconstructor ABIを出したときに、その名前を
  `component_frontend::register_class_backed_constructor`(crateごとのレジストリ)へ登録する。同一クレートの型が
  constructor ABIを持つかどうかは、この登録だけで決める。修飾pathの形(`crate::`で始まり、symbol tableにない)から
  は推測しない。低レベルの`#[class]`はconstructor ABIを出さないので、従来どおり`Type::new()`とprops macroで構築する。
- 1段目の基底問い合わせ(`is_external_base`)は、symbol tableで解決できない修飾pathの基底を対象にし、そのshape
  macroの`@required_params`を正本にする。同一クレートの修飾pathは、上の登録がある手書きストレージcomponentだけを
  対象にする。viewの要素・resync・semantic brushの問い合わせも、そうした型はconstructor ABI
  (`element_ctor_macro_path`)を通す。`#[param]`を持つ生成componentを、viewの要素として修飾pathで書いたときも同じである
  (`#[param]`はconstructorでしか渡せない)。`new!`も、登録がある型なら修飾名でも裸名でも`crate::__elwindui_ctor_<Name>!`
  で構築する。登録は展開順に依存するので、同一クレートで使う側より前に型を定義する(生成componentの登録と同じ)。
  `#[fixed]`の入力はclassのshape macroでも`@is_semantic_brush`に`false`を返す。
- 手書きストレージのcomponentで`inherits`を持つものは、`EmbeddedViewSync`を自分の`base`へそのまま転送する
  実装を持つ。生成componentに埋め込まれたときは上の段から呼ばれる。自分が一番外側のときは、
  `on_constructed`で登録したmount hook(最初のvisual parentが付いたとき1回)で、自分を起点に
  `mount_as_base`/`wire_embedded`/`mount_embedded`を行う。これで生成→手書き→生成の多段でも、
  手書きの段の下の生成componentのviewが組み立てられる。

#### 生成macroの呼び出し経路（入口module、#143）

`#[class]`と`#[component]`は`#[macro_export]`のmacro(`__elwindui_props_*`、`__elwindui_ctor_*`、
`__elwindui_template_capabilities_*`、継承の連鎖の`__elwindui_inherit_*`など)を生成する。rustcの
`macro_expanded_macro_exports_accessed_by_absolute_paths`(既定でdeny)は、macroの展開で作られた`#[macro_export]`の
macroを、同じcrateの中からcrate rootのpath(`crate::N!`、定義crateの中での`$crate::N!`)で名指しすることを禁じる。
crate rootをglobで取り込んだmoduleを通す名指しは対象にならない。利用者にcrate rootの`#![allow(..)]`を書かせないため、
生成コードは次の形で呼ぶ。

- **入口**: 同一crateの生成macroを呼ぶ展開は、`mod __elwindui_root_<scope> { pub(crate) use crate::*; }`を1つ持ち、
  `__elwindui_root_<scope>::N!(..)`と呼ぶ。`<scope>`は属性名・`struct`/`impl`・型名で、同じmoduleの展開どうしで
  重ならない。式のmacro(`new!`、`template_view!`)は、展開をブロックにして、その中に入口を置く。
- **入口の受け渡し**: exportしたmacroの本体は、どの入口から呼ばれたかを知らない。そこで呼び出し側が入口を
  `(@name [入口] ..)`の形で渡し、本体は自分のcrateのmacroを`$($__elwindui_root)*::N!`で呼んで、同じ入口を渡していく。
  macroの本体に入口moduleを置かない。`$crate`を使う`use`が、型の位置や複数回の展開で使えないためである。
- **型の隣のmodule**: `__elwindui_shape_of_<Name>`は、propsとcapabilityのmacroを型と同じ場所で`pub use`し、そのcrateの
  入口`__elwindui_root`も持つ。別crateの親へは`<module>::N!(@name [<module>::__elwindui_root] ..)`で直接進む。中継の展開を
  挟まないので、エラーの位置は、値を書いたcomponentのままになる。継承の連鎖のmacroは入口を使わず、
  `__elwindui_macros_of_<Name>`をたどる([`class_macro_design.md`](class_macro_design.md)の「型の隣のmoduleの連鎖」)。
- **別crateのroot**: `new!`とviewの要素は、別crateのmacroを`some_crate::N!(@extern @name ..)`と呼ぶ。`some_crate`は、定義crateを
  再exportするだけのcrateのことがあるので、macroが`$crate`を入口として自分を呼び直す。別crateからの展開では`$crate`の名指しは
  禁止の対象にならない。`elwindui::core::N!`だけは、Coreが定義crateなので`[elwindui::core]`を直接渡し、呼び直しの1段を省く。
- **自分のcrateの別名**: crate rootに`extern crate self as me;`があると、`me::Foo`は自分のcrateの型か、このcrateが再exportする
  別crateの型である。rustcのcommand lineにあるcrate rootのsourceを1回読み、この形の宣言から別名を集める。別名のrootのmacroは、
  入口を通して`<入口>::N!(@extern __elwindui_crate_<呼び出し側のcrate名> [<入口>] @name ..)`と呼ぶ。macroは、生成時のcrate名と
  同じなら渡された入口を、違えば`$crate`を使う。`inherits`での別名は、基底が自分のcrateの型なら`#[class]`がエラーにする。
  `use crate as me;`のような`use`で付けた別名は集めないので、rustcの禁止にかかる。
- **2段階で生成するcomponentのspan**: 基底の必須入力を別crateのmacroに問い合わせるcomponentは、基底のmacroが
  `__component_with_base_params`を呼び返して生成する。書き換えは、生成したtokenを1段目の文脈に付け直す前に行う。後に行うと、
  追加したtokenの`$crate`が基底のcrateを指す。呼び返すmacroのpathには、入口と異なる位置のspanを付ける。同じspanだと、rustcが
  生成物の位置をcomponent自身とみなし、エラーの位置が、値を書いたcomponentではなく途中のcomponentになる。

- **必須入力の登録**: 基底の必須入力は、基底が同じcrateで生成済みなら、macroに問い合わせず、生成時の登録
  (`register_constructor_inputs`)から読む。問い合わせると派生のmacroの定義がrustcの次の展開roundへ遅れ、先に展開される
  `new!`が見つけられないためである。
- **`new!`の待ち合わせ**: rustcは、crate rootのmoduleに未展開のmacroがなければ、rootにないmacroをその場でエラーにする。別の
  moduleのcomponentがこれから定義する場合も同じである。そこで、`struct`だけが展開済みで`impl`がまだのcomponentの`new!`は、
  次のroundで展開される自分自身へ展開する(`new_waits`、最大32回)。

生成器は`crate::N!(..)`と`$crate::N!(..)`をそのまま書く。`macro_route`が、proc-macroの入口で、完成した展開を1回だけ
書き換える。利用者が書いた別名のmacroには触れない。生成した`#[class]`は2回この書き換えを通るので、すでに入口を渡している
呼び出しは変えない。

関数の中で定義した型のmacroも、入口から見つかる(`#[macro_export]`は常にcrate rootに置かれる)。ただし、型の隣の
moduleは`super`で型を指し、関数の中ではそれが関数の外のmoduleになるので、`inherits`を書いたcomponentは関数の中に定義できない。
rust-analyzerは、関数の中の型のmacroをcrate rootから見つけられない。

exportしたmacroの本体にある親のpathは、展開先のcrateで解決される。そのため、`libb`のcomponentが`liba`のcomponentを継承するとき、
`libb`のcomponentを使うcrateは`liba`にも依存する必要がある。

rust-analyzer用のshadowは、別crateの`new!`のために、値を使って結果の型だけを返す`__elwindui_ctor_<Name>!`を持つ。

#### componentのoverrideの橋渡し

`#[elwindui::component]` の companion `impl` にある `#[overridable]` / `#[overrides]` は
`ComponentDef.methods` / `MethodDef` の metadata として保持し、view を持つ component の
生成時に、合成された `#[class]` impl の同じ method itemへ再付与する。これは component
専用のvtableやmethod-name/type-name dispatchを追加する処理ではない。生成された class implを
`#[class]` macroへ渡し、ancestor Ext trait / `UIElementExt` の既存override chainを唯一の
runtime authorityとして利用する。viewを持たないcomponentの通常のcomponent override lowering
も同じmetadata semanticsを保ち、component-to-componentの既存挙動を変更しない。生成された
component型に残る同名のinherent compatibility methodは、既存の具象component APIを保つための
直接呼出し面であり、hostのtrait-object dispatchや別のoverride chainではない。

派生componentは、同じcrateの祖先のmethodの本体を写して持つ。写した本体の`self`は派生component自身なので、そこから呼ぶmethodは派生側の上書きになる(`resolve_effective_methods`)。

本体の`base::f()`は、その本体を書いたcomponentの基底の`f`を指す。そのため、写し先はprivate methodを書いたcomponentごとに持つ。自分の本体の`base::f()`は`__base_f`、祖先`A`から写した本体の`base::f()`は`__base_A_f`を呼ぶ。`f`を宣言する祖先が同じcrateになければ、別crateの基底のobject(`self.base.base`のように、同じcrateの段数だけ`base`をたどった先)の`f`を呼ぶ。

`#[overrides]`に対応する`#[overridable]`の検査は、同じcrateの宣言で行う。基底が別のcrateにあって宣言が見えないときは、rustcが生成物で検査する。

## 4. Diagnostic設計

各AST nodeは可能な限り元tokenのspanを保持する。parser、resolver、validatorのerrorは、原因となるDSL tokenまたはRust attributeへ関連付ける。複数の独立したerrorを収集できる場合はまとめて返すが、invalid ASTから意味を推測してgenerationを継続しない。

公開されるerror条件と意味はspecが定め、本書はそのerrorを安定して生成する内部経路だけを定める。

## 5. 他ツールとの境界

Language Serverはparserとvalidationを再利用できるが、document lifecycle、incremental analysis、editor protocolはLSP側が所有する。previewとhot reloadは検証済みcomponentまたは生成物を利用するが、codegen pipelineへ実行中applicationの状態を持ち込まない。

`#[class]` macroは別pipelineであり、token rewriting、継承metadata、rust-analyzer向け展開上の配慮は [`class_macro_design.md`](class_macro_design.md) が定める。

## 6. 不変条件

- 公開DSL semanticsは [`dsl_spec.md`](../../specs/dsl_spec.md) から導出する。
- backend固有APIやbackend選択を生成コードへ埋め込まない。
- event payloadやproperty typeを名前のhard-codeで決めない。
- validationをruntime panicへ遅延させない。
- subscriptionのownerとdrop境界を生成時に明示する。
- LSP、preview、hot reloadの状態をcompiler内部へ持ち込まない。
- 実際の `#[component]` の生成は、静的に到達不能な文を出力してはならない。生成する制御フローは、lintの抑止なしに、rustcの通常の警告が出ない状態でコンパイルできなければならない。rust-analyzer専用のshadow本体は解析専用であり、値を返さない仮の式を使ってよい。

## Animationとtransitionのmetadata

animation修飾は、宣言した動的領域のAST metadataとして、安定したscope ID、裸のtriggerフィールドのidentity、解析済みのanimation式とともに保持する。通常のUIプロパティに見せかけた変換は行わない。計画では、scopeごとにtriggerのcacheと依存する式の集合を持たせる。更新は、そのscopeと動的領域に対してだけ対応するtransactionに入る。入れ子のscopeは最も内側のtransactionを使い、無関係な兄弟を二重に更新しない。

transitionのmetadataは、リテラルの動的な `UIElement` の子に保持し、解決したcontentの能力とhost collectionの型に対して検証する。変換では、Coreのcollection lifecycleが使う挿入・削除のtransition記述子を出力する。静的な子や、visualでない・リスト用の項目は診断になり、実行時のfallbackにはならない。rust-analyzerのshadow生成も同じmetadataの形を保ち、第2の実行時変換経路は作らない。
