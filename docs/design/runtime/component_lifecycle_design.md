# Componentの構築、mount、buildのlifecycle

関連仕様: [`../../specs/dsl_spec.md`](../../specs/dsl_spec.md) §3「Lifecycle hooks」、§5「EnvironmentScope」。関連設計: [`ui_tree_design.md`](ui_tree_design.md)（Construction/Mounting/Unmountingの用語。ここでは生成コードの観点で定義する）、[`theme_environment_design.md`](theme_environment_design.md)（Environmentの解決）、[`../tools/class_macro_design.md`](../tools/class_macro_design.md)（`#[class]` の `construct`/`on_constructed` のcontract。以下で整合を取る）。

追跡Issue: [#80](https://github.com/puchinya/elwindui/issues/80)。以下の「CI-1」から「CI-9」は、その完了済みの子Issueを指す。「spec §N」は、`docs/specs/` のファイルではなく、そのIssueの要件を指す。

## 1. 現在の構築の流れ（直接のコンストラクタと `new!`）

Issue #193は、以下のlifecycleの状態モデルを変えずに、名前付き構築の境界を追加した。`elwindui::new!(Type(...))` は、viewを持つcomponentに対して、生成された内部の `__new_unmounted` の経路を使う。必須のParam・Bindableの値を宣言順に渡し、既定値を持つParamと、通常のProp・contentの初期値を、Created状態用の隠れたsetterで適用し、最後に `mount(environment)` を呼ぶ。これらの初期setterは、通常の格納領域を共有するが、通知の発行、実行時の再同期、利用者のcallbackの呼び出しを行わない。生成された直接の `Type::new(..)` は、引き続き、component自身のcrateのために生成する低水準のコンストラクタである。名前付きmacroは、出所をまたぐ公開面であり、修飾された外部のcomponentを、定義したcrateのコンストラクタABIにも流す。

このコードベースに `Component` traitはない。「component」はDSL・codegenの段階の概念であり、協調する2つのproc-macro crateで実現する。

- **`elwindui-codegen`** の `generate_view` は、要素の木を計画し、viewを持つcomponentの `construct`、`mount`、`__new_unmounted`、`__build_view` の経路を出力する。計画に基づく子孫は、所有者が `Mounted` に入った後、`__build_view` から構築する。通常の入れ子の `view!` の子は、引き続き生成された `Type::new(..)` の経路を使うため、直ちに自らmountする。
- **`elwindui-macros`** の `#[elwindui::class]` は、生成された外側の `new(..) -> Rc<Self>` と、対になる `__new_unmounted(..) -> Rc<Self>` を所有する。どちらも同じ `construct(..)` methodで割り当てる。自動の `on_constructed` のhookの連鎖を呼び出すのは `new` だけである。`__new_unmounted` は、`mount` の前に初期値を適用できるように、名前付き構築が使う内部の継ぎ目である。

`generate_view` は、`#[class]` が期待する `construct`/`on_constructed` の本体を提供する。`construct` は裸の格納領域と合成した基底を作り、`on_constructed` は `mount(application_environment())` を呼ぶ（最初の `show()` でmountする `Window` のhost合成を除く）。`mount` は、Environmentを確立し、mount overrideを実行し、`__build_view` をちょうど1回呼び出す。`__build_view` は、子孫を構築し、通常のcontentを接続し、イベントを配線し、最初の再同期・購読を行い、最後に `on_mount` を実行する。

`#[class]` でない通常のviewを持つ形では、`generate_view` が同じ公開の挙動を直接出力する。`new` は `__new_unmounted`、`mount` の順に呼び、名前付き構築は `__new_unmounted` を呼び、既定値を持つParamと、通常の書き込み可能なProp・contentを、隠れた初期setterで適用し、最後にmountする。`on_unmount` と `on_update` は、同じlifecycle・プロパティの仕組みの一部として生成し、それぞれ破棄と、以降のプロパティ通知で呼び出す。

**まとめ:** 生成された直接の `Type::new(..)` は、構築して直ちにmountする便利な入口のままである。`elwindui::new!(Type(...))` は明示的な名前付き構築の境界であり、必須・既定値付きのコンストラクタの値と、通常の初期Prop・contentを適用するのに必要な間だけCreatedの区間を保ち、その後1回mountする。組み込みの `Type::new()` と既存のプロパティ・contentのプロトコルは、引き続き、手書きのフレームワークの型に使う。

## 2. 目標とするlifecycleの状態モデル

```
Created
   │
   │ mount(environment)
   ▼
Mounted ──(ordinary view build / template-provider install)──▶ Built
   │
   ├─ layout / render / events / hide / show (existing reactive property updates continue to apply in place)
   │
   │ unmount (cascades to children; Window close is the concrete trigger — CI-8)
   ▼
Unmounted
```

内部表現では、すべての生成componentが文字どおりの `enum LifecycleState` のフィールドを持つ必要はない（§6の性能を参照）。成り立ち、区別できなければならないのは、次のことである。

- **Created**: `__new_unmounted()` が `Rc<Self>` を返し、`mount()` がまだ動いていない。`view!` は評価されていない。子孫のComponentは存在しない。Environmentは解決も購読もされていない。`__environment`（ある場合）は未設定である。これは、`new!` と、明示的なenvironment scopeの構築が使う一時的な状態である。直接の `Type::new(..)` は、通常、直ちにこの状態を通り過ぎる。
- **Mounted+Built**: `mount(environment)` が完了まで動いた。spec §5に従い、通常の `view!` の構築とmountの配線はこの段階で行う。一方、templateを持つ `Control` は型付きproviderだけを設置し、最初に参加する計測または明示的な `UIElement::apply_template()` まで、template rootなしのことがある。`__environment` は設定済みで、対象の `on_mount` は発火済みである。生成された直接の `Type::new(..)` は、この状態で戻る。
- **Unmounted**: 購読は取り消され、Visualの部分木は解放され、該当する場合はnativeのbackendのオブジェクトも解放された。unmount済みのComponentの再mountは、この取り組みの範囲に含まない（§80の対象外。Codexのタスク仕様のどこも復活を求めていない）。

これは、新しい名詞を作らず、`ui_tree_design.md` の既存の「Construction / Mounting / Unmounting」の用語（`ui_tree_design.md:23-27`）を直接再利用する。「Built」は、`ui_tree_design.md` がすでに暗に示す下位の状態（mountは、部分木をhostに接続し、layout、描画、入力を有効にする）として、別の公開段階を作らずに導入する。`__new_unmounted()` は内部の構築の継ぎ目であり、第2の公開lifecycleモデルではない。生成された初期化コードに対して、Createdの区間を意図的に公開する名前付きAPIは `new!` だけである。

## 3. 所有の規則（spec §23）

論理的なComponentは、Visualの部分木が存在する前に存在しうる。生成されたものも手書きのものも、コードベースのどのコードも `Component exists ⇒ visual root exists` を仮定してはならない。具体的には、`new()` が戻ってから `mount()` が完了するまでの間、およびtemplateを持つ `Control` では対象のmount後から最初のtemplate適用までの間、Componentの `#[prop]`/`#[state]` のアクセサは呼び出せなければならない（`Created` 以降に存在する格納フィールドに対して働くため）。一方、Visualの部分木に触れるアクセサ（生成された子要素のアクセサ、`visual_collection` を走査するものすべて）は、該当する部分木が構築されるまで不正であり、CI-3 §24の「mount前に合法」の一覧に従って、拒否または先送りしなければならない。

この規則は、Windowのhost合成のcomponentで観測できる。`Window::new()` は、最初の `show()` まで意図的にWindowを `Created` のままにするため、その間、`#[id]` の子のアクセサは使えない。このため、mount前の論理contentは、`show()` の前にその子のアクセサを読むのではなく、componentの最初のcontent・Propの構築経路（例えば、子の `content:` フィールドへ転送するコンストラクタのParam）を通じて与えなければならない。子は、自身のmountとtemplateの選択より前に、そのcontentを受け取る。Windowのデモのための、lifecycleやtemplate rootの所有の例外は導入しない。

## 4. `#[class]` の `construct`/`on_constructed` の継ぎ目の解決（#80の未解決の問いのspec §5）

以降の子Issueのcodegenの作業がすべてこれに依存するため、これは本書が下すべき中心的な構造の決定である。

**決定: `on_constructed()` の既存の役割は `mount()` に含める。並行して別に呼び出される概念としては残さない。** 具体的には次のとおり。

- `construct(..)` は「裸のstructの値を作る」という既存の意味を保つ。CI-4・CI-5が `construct_stmts` から、子孫の早期の構築と暗黙のEnvironmentの読み取りを取り除くと、新しいlifecycleの `new()`・Created段階の忠実な実装になる。`construct` がコンストラクタ引数の唯一の供給元であり、手書きの `new` を拒否するという `#[class]` のcontractは変わらない。
- `on_constructed(&self)` の現在の本体（contentの接続、配線、`__refresh_dynamic_regions`、`resync`、購読、`on_mount`）は、`mount()` が行うべき作業そのものである（Codexのタスク仕様 §5、§16）。構築後の第2の冗長なhookを作らず、（`#[class]` で合成したcomponentでは）生成された `mount()` methodが、この既存の本体を呼び出す。
- `new()`/`on_constructed()` は、自動的に直ちに `mount(environment)` を呼ぶ。このため、通常の `Type::new(..)` はmount済みのcomponentを返す。特定の `EnvironmentContext` に対してmountしなければならない呼び出し側は、別の `__new_unmounted` コンストラクタを使い、自ら `mount` を呼ぶ（§4f）。したがって、`#[class]` の自動の `on_constructed()` の呼び出しを、classによって条件付きにすることはない。
- 通常の（`#[class]` でない）`has_view == true` の形では、CI-2がすでに、同等の `construct`/`__build_view` の分割を、完全に `elwindui-codegen` の中で導入している。CI-3は、そこに同じ方法で `mount()` を加え、`new()` から `__build_view()` を直接呼ぶ代わりにそれを呼ぶ。この形は `#[class]` を通ったことがないため、引き続き `#[class]` は関与しない。

合成した基底は、派生の `mount()` がmountする。派生のrootが基底へ渡す値のうち、派生自身のフィールドやmount時のEnvironmentで決まるものは、`mount()` が基底をmountする直前に設定する（#462）。基底の `view!`、`on_mount`、購読は、渡された値から始まる。さらに外側が与えた名前は飛ばす。`mount()` の開始から購読までの間の変更は記録しておき、各階層が購読した直後に適用する（`docs/design/tools/codegen_design.md` の `BuildChanges`）。mount後に動的な領域が作る子の `on_mount` も、viewの更新の途中で動く。その中で起きた変更は、更新が終わってから画面の要素へ届くので、`on_mount` の中で処理を止めて待つ（modalのループなど）と、その間はviewが更新されない。unmountは、componentの購読と共に、`for` の行の購読も解放する。

### 4a. CI-3の具体的な仕組み（#80の未解決の問い #1「buildの冪等性の強制」の解決）

- 格納領域: 新しいフィールド `__mount_environment: std::cell::OnceCell<elwindui::core::environment::EnvironmentContext>` を、viewを持つすべてのcomponent（両方の形）に無条件で出力する。`#[environment(name)]` の解決が読む、条件付きで出力される既存の `__environment: EnvironmentContext` フィールド（CI-5の範囲であり、CI-3は触れない）とは別である。`OnceCell` は、追加のheap割り当て（spec §34）なしに「mount前はNone、後はSome」（spec §8）を実現する。
- 冪等性: `mount()` は `self.__mount_environment.set(environment).expect("mount: component is already mounted")` を呼ぶ。2回目の呼び出しで `OnceCell::set` が失敗すること*自体*が冪等性の保護であり、別の真偽値フラグは不要である。これは（呼び出し側へ返す `Result` でも、何もせず黙って済ませるものでもなく）panicである。lifecycleの誤用は「決定的に失敗」しなければならない（spec §27）。また、DSLの作者の操作で誤ってこれが起きることは現在ない（`mount()` を呼ぶのは生成コードだけである）ため、Visualの部分木が重複することはpanicより悪い。
- シグネチャ: `#[class]` で合成した形では `#[doc(hidden)] pub fn mount(&self, environment: EnvironmentContext)`（`on_constructed` 自身の `&self` のreceiverに合わせ、`mount` の境界で `Rc<Self>` を必要とせず、`__build_view` の中の既存の `__self_weak` の復元を再利用する）。通常の形では `#[doc(hidden)] fn mount(self: &std::rc::Rc<Self>, environment: EnvironmentContext)`（そこでの `__build_view` 自身の `Rc<Self>` のreceiverに合わせる）。合成した形を今 `pub` にするのは、CI-4がcomponentをまたぐ呼び出しを実際に必要とする前だが、可視性は観測できる挙動の変更ではないためである。
- 呼び出し箇所: `on_constructed(&self) { self.mount(EnvironmentContext::current()); }`（合成）、`new() { ...; this.mount(EnvironmentContext::current()); this }`（通常）。`EnvironmentContext::current()` の橋渡しは明示的に一時的なものであり（spec §7）、CI-6が暗黙のthreadローカルな伝播を削除すると取り除かれる。

名前付き構築のABIは、このlifecycleの継ぎ目の上に重ねる。生成された `__new_unmounted(..)` は、instanceがまだ `Created` の間に戻る。その後 `elwindui::new!` が、既定値を持つParamと、通常の書き込み可能なProp・contentを、隠れた初期setterで適用し、最後に `mount(application_environment())` を呼ぶ。これらの初期の書き込みは、通知、再同期、利用者のcallbackなしに、通常の格納領域を使う。`#[content(field)]` は、通常のcontent・プロパティの指定のままであり、コンストラクタ引数も、裸の子のコンストラクタのプロトコルも追加しない。継承した生成componentは、有効なコンストラクタの順序を再利用し、継承した必須のParam・Bindableと書き込み可能なPropを、既存の基底・classの公開面を通じて転送する。第2の公開の形を平坦化して作ることはない。

### 4b. CI-4の具体的な仕組み: 計画に基づく子孫の構築を `__build_view()` へ移す

CI-4（#107）は、§4・§4aですでに確定した範囲に従い、`elwindui-macros/src/class.rs` に触れずに（このIssueの差分で変更がないことを確認済み）、spec §6の「親がすでにmount済み → 子を構築」という順序を実現する。

- `plan_element` のノードごとの構築（以前は `construct()` の中、つまり `Rc::new_cyclic` より前、このcomponent自身の `Rc<Self>` が存在する前に動く `construct_stmts` に出力していた）を、別の `child_construct_stmts` のtoken列に出力し、`__build_view()` に差し込む。`Self` がすでに存在し、このcomponent自身の `mount()` が `__mount_environment` を設定した後である（§4a）。形状・host合成のroot自身の `base` フィールド（`stored` の `PlannedNode` ではなく、常に必要な別の仕組み）は、`construct_stmts` に留まる。
- すべての `stored` の `PlannedNode` のstructフィールド（`PlannedNode::stored` 自身のdoc commentのとおり、後で配線・再同期・名前付きアクセサ・contentの収集・attached property・動的領域のコードが値を読むノード）は、`Self { .. }` のstructリテラルの中でだけ設定できる、直接所有する `binding: std::rc::Rc<ConcreteType>` から、`binding: std::cell::OnceCell<std::rc::Rc<ConcreteType>>` に変わる。`child_construct_stmts` の中の `self.#binding.set(#binding.clone()).ok()` でちょうど1回設定する。`mount()` 自身の冪等性の保護（§4a）と同じ理由で、競合も二重設定も起きない。`__build_view()` は、component instanceごとに最大1回しか動かない。
- 単なる `Rc<ConcreteType>` のフィールドを仮定していた既存の読み取り箇所は、すべて `self.#binding.get().expect("<site>: component is not yet mounted")` を通じて読む。`#[id(..)]` の名前付きアクセサ、`into_any_view`/`into_node` のroot bindingの読み取り、動的領域のcontentフィールドの検索（`__refresh_dynamic_regions`、`lazy_leaf_or_field_value`、`emit_scalar_branch_value`）、`content_attach` のcontent bindingの読み取り、`emit_wiring` と `emit_resync` 自身のreceiver式のbuilderである。`child_construct_stmts` の中で、同じノード自身のローカルの `let #binding = ..`・`OnceCell::set` の直後に読む場合（構築したばかりで、すでに取り出した値をまだ持っている場合）は、`.get()` を往復せず、ローカルの束縛を直接使う。効果は同じだが、ローカルの読み取りのほうが軽く、設定したばかりのcellに対する冗長な `.expect()` を避けられる。
- 最終的な効果はテストで確認済みである（`crates/elwindui/tests/child_mount_and_on_update.rs`）。保存した子自身の `on_mount` は、引き続き、必ず親自身の `on_mount` より前に発火する（この変更の前と同じ下から上の順序。変わったのは、構築の文を*どのmethodの本体*が実行するかであり、*相対的な*順序ではない）。`#[id(..)]` のアクセサは、`new()` が戻った直後に、引き続き正しく読める。
- 子は、引き続き、自身の内部の `new()`→`on_constructed()`/`mount()` の連鎖で完全に自らmountし（変更なし。`elwindui-macros` には触れない）、CI-3と同じく、自身の `EnvironmentContext::current()` の読み取りで橋渡しする。明示的で暗黙でない値を通じた、親→子の本当のEnvironmentの受け渡しは、このIssueではなくCI-5・CI-6の作業である。

### 4c. CI-4の `on_update(field, ...)` のcodegen

`docs/specs/dsl_spec.md` §3は、すでに `on_update(field, ...): { .. }` と裸の `on_update: { .. }` のDSL構文を定めていた。以前のcodegenは、それを完全に無視していた（黙って何もしなかった。これは、Issue #80がこの追跡の取り組みの親になる前の、より狭い範囲の一部であり、そこに記録されたリポジトリ所有者の決定によりCI-4に組み込んだ）。

- 内部の `__resync_<field>` の配送のために `component_self_subscription` がすでに設置している、`subscribe_property_changed`/`#component_property_enum` の仕組みをそのまま再利用する。`on_update` は、内部の再同期methodではなくDSLの作者自身のblockを実行し、また任意である（ほとんどのcomponentは宣言しない）ため、それに組み込まず、第2の独立した購読とする。
- `on_update(field, ...)` は、列挙したフィールド名を、macro展開時に `#component_property_enum` のvariantと照合する。未知の名前は、実行時の失敗ではなく `compile_error!` になる。裸の `on_update: { .. }` はすべてのvariantに一致する（`_ => { #block }`）。
- `on_mount_stmt` と同じ、`__build_view()` の後の時点から設置する（`construct`・`child_construct_stmts` からは設置しない）。構築時の最初のフィールド値の設定を構造的に観測しないのは、このためである。その値は、単なる `Self { field: value, .. }` のstructリテラル（保存した子では§4bの `OnceCell::set`）で設定され、どちらも `self.on_property_changed(..)` を呼ばない。この購読が存在した後に呼ばれる、生成されたプロパティの*setter*だけが、これを起こせる。
- テストで確認済みである。最初の `new(...)` 時の値は数えない（構築直後は `ON_UPDATE_COUNT == 0`）。以降のsetterの呼び出しは、それぞれちょうど1回増やす。

### 4d. CI-5の具体的な仕組み: `#[environment(name)]` の解決をmount時へ移す

CI-5（#108）は、`theme_environment_design.md` に記録された2026-08-12の「接続時ではなく構築時」という決定を正式に置き換える（逆転の理由の全体は、その文書の書き直した「Alternatives considered」の節を参照。ここでは、生成コードに影響する点だけを要約する）。

- 暗黙にcaptureした旧来の `__environment: EnvironmentContext` フィールド（`#[environment(name)]` フィールドを1つ以上持つcomponentにだけ条件付きで出力）は、完全に削除する。viewを持つすべてのcomponentは、すでに `__mount_environment: OnceCell<EnvironmentContext>` を無条件で持つ（§4a、CI-3のbuildの冪等性の保護）。`#[environment(name)]` の解決、`recompute_<name>`、その場の更新の購読は、すべてこのフィールドを通じて読み、componentごとの新しい格納領域は追加しない。
- 各 `#[environment(name)]` フィールドの `Cell`/`RefCell` の格納領域の形は変わらない（これはCI-4のような `OnceCell` への再構成*ではない*。CI-4より前の `stored` の子要素のフィールドと違い、これらのフィールドはすでに内部可変だった）。変わったのは、実際の値を*いつ*、*どこから*書くかである。`construct()` は、実際の暗黙の読み取りの代わりに、cellを `K::default_value()`（未解決のKeyに対して `EnvironmentContext::get::<K>()` 自体が返すのと同じfallback）で初期化する。`child_construct_stmts` の直前に `own_environment_resolve_stmts` として差し込む `__build_view()` が、`self.__mount_environment.get().expect(..)` から読んだ実際の値で上書きする。
- 順序は重要であり、意図的である。`own_environment_resolve_stmts` は、`child_construct_stmts` *より前*に動く。`child_construct_stmts` 自身の、裸の名前を再宣言する前置き（CI-4が加えた `let #own_field_ident = self.#own_field_ident();`。§4bを参照）が、子孫の要素のコンストラクタ引数や属性が `#[environment(name)]` フィールドを名前で参照するときに、`construct()` 時の仮の値ではなく、解決済みの値を観測するためである。
- テストで確認済みである（`crates/elwindui/tests/environment_mount_time_resolution.rs`）。親自身の `#[environment(name)]` フィールドの値を、*入れ子の利用者component*の子自身の `#[param]` のコンストラクタ引数が正しく観測する（子の構築より前に解決するという順序が成り立つ場合だけ可能である）。また、その場の更新の購読は、削除した `__environment` フィールドの代わりに `self.__mount_environment` を通じて読み、引き続き正しく発火する。既存の `environment_field.rs`/`theme_field.rs` の統合テストは、変更なしで引き続き通る。`mount()` は、引き続き自身の `environment` 引数を `EnvironmentContext::current()` で橋渡しするためである（§4a）。CI-6はその橋渡しを取り除き、暗黙でない実際のcontextを渡す。このIssueが変えるのは、`#[environment(name)]` フィールド自体が何から読むかだけであり、`mount()` 自身の引数が現在どこから来るかではない。
- `elwindui-macros/src/class.rs` には触れない。このIssueの仕組みは、CI-2・CI-3と同じく、すべて `elwindui-codegen` にある。

### 4e. CI-6の具体的な仕組み: 暗黙のthreadローカルな伝播を取り除く

CI-6（#109）は、`crates/elwindui-core/src/environment.rs` から、`EnvironmentContext::current()`/`.enter()`/`EnvironmentContextGuard`/`CURRENT` のthreadローカルstackを完全に取り除く。`mount()` を橋渡しする2つの呼び出し箇所（合成した形の `on_constructed(&self)`、通常の形の `new()`。§4a）は、代わりに `elwindui::core::environment::application_environment()` を直接呼ぶ。本書でそれまで特定していなかった3つ目の呼び出し箇所、つまり*viewのない*componentの形での `#[environment(name)]` の解決（`generate_component`。`generate_view` の2つの形とは別の、`Rc`・`mount()` のないコードの経路。構築時に1回解決し、更新を購読するためのプロパティ変更の配送がないため、更新されることはない）も、同じ理由で `EnvironmentContext::current()` から `application_environment()` に移した。

**親のない構築**: `application_environment()` は、管理すべきguardの寿命を持たない単なる関数呼び出しである。このため、自然な親Componentのないコード（例えば、新しいdialogを開くボタンのhandler）は、他の構築と同じ方法で `mount()` に入る。別のcontextを受け取らなければならないcomponentは、mountせずに構築し、それに対して明示的にmountする（§4f）。

両方のbackendの `run()`（`crates/elwindui-backend-appkit/src/app.rs`、`crates/elwindui-backend-winui3/src/app.rs`）は、run loopの寿命の間 `application_environment()` に `.enter()` することをやめた。入るべき暗黙の状態は残っていない。

テストの移行: `crates/elwindui/tests/environment_field.rs`、`theme_field.rs`、`environment_mount_time_resolution.rs` は、以前 `let scoped = EnvironmentContext::root(); scoped.set::<Key>(v); let _guard = scoped.enter();` を使って、新しく構築したcomponentが解決する値を変えていた。`mount()` は `application_environment()`（テストごとの新しいcontextではなく、`thread_local!` の、1つの永続的なsingleton）を読むため、構築に影響を与える必要のある各テストは `application_environment().set::<Key>(v)` を直接呼ぶ。そのような各テストは、他のテスト関数が触れない専用の `#[elwindui::environment_key]` 型を使う。このため、threadを使い回す `cargo test` のharnessが、同じKeyを変更する2つのテストを交錯させることはない。単独の `EnvironmentContext::root()` だけを使う（`application_environment()` に触れない）テストには、この変更は不要だった。

### 4f. CI-7の具体的な仕組み: `EnvironmentScope` と `__new_unmounted` コンストラクタ（#100を閉じる）

CI-7（#110）は、この取り組みの中で、CI-3以降はじめて `crates/elwindui-macros/src/class.rs` に触れるIssueである。§4a・§4eは、これを「`#[class]`/`elwindui-macros` の自動呼び出しから外れる仕組み」として予想し、class単位のフラグを想定していた。実際の仕組みは、それと違ってより単純である。*class*が自動の `mount()` の呼び出しを省くフラグの代わりに、`#[class]` は、`new(args) -> Rc<Self>` と並べて、**第2のコンストラクタ** `__new_unmounted(args) -> Rc<Self>` を無条件で生成する。同じ `Rc::new_cyclic(|weak| Self::__class_construct(weak.clone(), args))` の構築を共有するが、`__elwindui_run_on_constructed()` は呼ばない。通常の（`#[class]` でない）形は、同じ対を `elwindui-codegen` から直接得る。これにより、`new()` と `__new_unmounted()` の選択は、*class*ではなく*呼び出し箇所*の性質になる。同じ再利用可能なcomponent（例えば `SettingsView`）を、アプリケーションのある場所では通常どおりに、別の場所では `EnvironmentScope` の中で構築することは正当であり、class単位のフラグではそれを表現できないためである。

`EnvironmentScope { key: value, ..; <children> }` は、完全に通常の `ElementNode` として解析する（`parser.rs` に新しい文法は不要だった。`if`/`match`/`for` に専用の文法が必要だったのは、構文が `Type { .. }` の形でないためであり、`EnvironmentScope { .. }` はすでにその形である）。`elwindui-codegen` の計画（`plan_element_in_scope`/`plan_children_in_scope`）は、子の項目の位置にあるリテラルの型名 `"EnvironmentScope"` を検出して分岐する。scope自身の属性を上書きの一覧として持つ、軽量な `ENVIRONMENT_SCOPE_MARKER` の `PlannedNode`（`DYNAMIC_CHILD_SLOT_MARKER` の「実際に解決される型ではない」という規約に倣う）を計画し、scope自身のどの子よりも*前*に、平坦な `plan` に入れる。これは、この計画が、他では常に守られる後順（子が親より前）の規約を破る唯一の場所である。派生contextのローカル変数は、それを参照する子の構築の文より前に存在しなければならないためである。`emit_construction` は、この目印を（通常の `table.resolve` による振り分けより前に確認して）特別扱いし、`let #binding = <outer>.derive(); #binding.set::<Key>((value).into()); ...;` を出力する。`<outer>` は、`self.__mount_environment.get().expect(..)`（最上位のscope）、または*外側*のscope自身のすでに `let` で束縛したローカル変数（入れ子のscope）である。`plan_children_in_scope` は新しいscopeの変数名で再帰するため、入れ子は、毎回componentのrootから派生し直すのではなく、正しく派生を連ねる。scopeの中の各子は、有効なscopeの変数名を持つ（`PlannedNode::environment_scope: Option<syn::Ident>`）。`emit_construction` の `has_view` の分岐はこれを読み、`Type::new(args)`（通常）と `Type::__new_unmounted(args); binding.mount(scope_var.clone());`（scope内）を選ぶ。

上書きの値は、そのまま渡さず `.into()` で包む（`#binding.set::<Key>((value).into())`）。DSLの作者は、他のDSLの属性値と同じように単なるリテラル（`locale: "en-US"`）を書き（`build_component_setters` の `wrap_prop_value` は、他の場所の `String`/`Brush`/`Color` 型のプロパティに同じ規約を適用する）、`EnvironmentContext::set` は所有する `K::Value` を必要とする。`.into()` は、リテラルの変換と、すでに型付きの場合（反射的な `impl<T> From<T> for T` による）の両方を一様に扱う。解決できない上書きのKey（`dsl_spec.md` §13 規則35の前半）は、`emit_environment_scope_construction` が出力する `compile_error!` になる。`#[environment(name)]` フィールドがすでに使う、同じcrateの `#[elwindui::environment_key]` のregistry検索を使う。型の合わない値（規則35の後半）には独自の診断を与えない。このコードベースで他のDSLの値の型の不一致を検出する方法と同じく、生成された `.set::<Key>(value)` の呼び出し自体に対する、通常の `rustc` の型エラーとして現れる。

**`if`/`match` への対応。** `environment_scope: Option<&syn::Ident>` は、`plan_children_in_scope` の動的領域の分岐を通じて `plan_dynamic_entry`/`plan_child_entry` に渡す。このため、`EnvironmentScope` 直下の `if`/`match` の分岐の中のリテラル要素は、（単なる `plan_element` ではなく）`plan_element_in_scope` で計画し、裸のリテラルの子と同じくscopeに対してmountする。元の早期構築のfallbackは、Issue #360が置き換えた。scopeの中の分岐も、他と同じく遅延して実体化する（`lazy_branch_plan` は、各分岐のリテラル要素を1つの単位として計画する）。後で `__refresh_dynamic_regions()` から構築するその末端は、mountの前に、scopeごとの `OnceCell<EnvironmentContext>` フィールドからscopeの `EnvironmentContext` を復元する。分岐の*中*のscopeは、分岐自身のものである（§4k「分岐の中のscope」）。

**scope内の `for` rendererの格納領域**（Issue #127）: `environment_scope` は、`plan_children_in_scope` と `plan_dynamic_entry` を通じて `emit_for_renderer` に渡す。componentのメインの計画は、派生した各scopeのcontextを、既存のscopeごとの `OnceCell<EnvironmentContext>` フィールドに保持する。一方、rendererローカルのscopeの目印は、永続的なその項目rendererが所有する、字句的な `EnvironmentContext` のローカルである。scope内の `for` rendererは、呼び出しのたびに、呼び出し側の方針で外側のscopeを解決し、rendererローカルの別名を束縛し、共有のscope付き計画で各項目のrootを計画する。このため、最初の項目にも後の項目にも、`__new_unmounted` と、有効なscopeに対するmountを使う。その項目の計画の中の入れ子の `EnvironmentScope` の目印は字句的なままであり、入れ子のrendererは、componentのフィールドを探さずに、その字句的な束縛を読む。rendererローカルの動的範囲は、項目の既存の動的項目の購読が保持する、ローカルの `DynamicChildSlot` の値を使う。共有の差分反映、購読、transitionの仕組みは変わらない。scopeの値は、contextオブジェクトを置き換えずにその場で再同期する。このため、既存の子は購読を保ち、後の項目は現在の上書きを観測する。独立したrendererの所有者や後始末の経路は導入しない。

### 4g. CI-8の具体的な仕組み: Windowの `show()` による暗黙のmountと、`hide()`/`close()`

**`on_constructed` は、host合成（`inherits Window`）のcomponentを自動mountしない。** 無条件に差し込んでいた `self.mount(application_environment())`（CI-6、§4e）を、`!is_host_composition`（他の目的ですでに計算している、codegen時の真偽値）で条件付ける。他のすべての合成componentでは変わらない。`Window` をrootとするcomponentの `new()` だけが、本当に何も構築しなくなった（spec §10）。

**`spec §31/§32` の `mount_root(component, environment)` に、新しい関数は不要だった。** `mount()`（CI-3、§4a）と `application_environment()`（CI-6、§4e）が、合わせてその役割をすでに果たす。`show()` 自身のmountの確認（後述）は、rootでないすべてのcomponentの `on_constructed` がすでに呼ぶのと同じ `mount()` を、同じ引数でrootから呼ぶものである。§15のWindow単位のEnvironmentの上書きにも、同様に新しいAPIは不要だった。DSLの作者は、CI-7ですでに実装した `EnvironmentScope`（§4f）を使って `Window { EnvironmentScope { tint: .., content } }` と書き、他の `EnvironmentScope` と同じように `application_environment()` から派生する。

**`show`/`hide`/`close` を横取りする仕組み（Issue #128で更新）。** 元の設計（この節の最初の草案）は、`Window::show`/`hide`/`close` に `#[overridable]` を付け（`crates/elwindui-core/src/ui/controls/window.rs`）、`generate_view` が、`on_mount`/`on_unmount` の `base::name()` の連鎖に倣って、host合成のcomponentに対応する `#[overrides]` を出力することを提案した。この節を最初に書いた時点では、それは動かなかった。`#[overridable]`/`#[overrides]` が、当時分割されていた連鎖（Coreの `Window` interface → 各backendの具象 `Window` → 生成されたhost合成のcomponent）を越えて伝播しなかったためである（実際に確認済み。traitに正しく `#[overridable]` を宣言しても `#[overrides]: no ancestor declared these methods #[overridable]` になった）。当初採用した回避策は、`show`/`hide`/`close` を `#[overridable]` でない通常のtrait methodのままにし、`generate_view` の `is_host_composition` の経路が、生成componentに通常の**固有の** `show`/`hide`/`close` を（`mark_inherent` で）出力し、overrideの連鎖の仕組みの代わりにUFCS（`<Self as elwindui::core::ui::WindowExt>::show(self)`）で実際の実装に届くものだった。

**Issue #128は、背後にあった `#[class]` の制限を汎用的に修正した。** Issue #313以降、`Window` は1つのCoreの具象classなので、連鎖は通常のものになる（`docs/specs/macro_class_spec.md` §5を参照）。`Window::show`/`hide`/`close` は、本当に `#[overridable]` になった。`generate_view` の `is_host_composition` の経路は、それらに通常の `#[overrides]` methodを出力し、`self.base.show()`/`self.base.hide()`/`self.base.close()` を直接呼ぶ。`#[class]` の層で他のすべての祖先の呼び出しがすでに使うのと同じ、唯一の仕組みである。この3つのmethodの `mark_inherent`・UFCSの回避策はなくなった。`__unmount_local`/`unmount`（フレームワーク内部のもので、`WindowExt` の一部だったことはない）は、以前と同じ通常の固有methodのままである。

具体的な `show()` の本体は次のとおり。`self.__mount_environment.get().is_none()`（このcomponentが一度もmountされていない）なら、`self.mount(application_environment())` を呼ぶ（Environmentを確立し、最初の `view!` の構築を行う。CI-3・CI-5の既存の仕組みで、変更なし）。その後、無条件に `self.base.show()` を呼ぶ（backendが提供する実際のnativeの表示。通常の祖先転送の連鎖で届く）。2回目・3回目の `show()` の呼び出しで、mountの確認の部分が何もしないのは、`mount()` の中の `OnceCell` に基づく冪等性の保護（§4a）による。`show()` 自身が別の「表示済み」フラグを持つ必要はなく、spec §11・§27を自然に満たす。`hide()` は、`self.base.hide()` への純粋で無条件の転送であり、mountの状態とは関係しない。spec §13の「表示状態だけ」というcontractにちょうど一致する。`close()` は `self.unmount()` に委ねる。これは、子の部分木へ再帰的に破棄を伝え（`elwindui::core::ui::unmount_subtree(&content)`、子が先）、componentが `on_unmount { .. }` のblockを宣言していれば先に `__run_on_unmount()` を実行し（spec §16の順序: 購読・資源を破棄する前に破棄のhook）、このcomponent自身のプロパティ変更・`on_update`・Environmentの購読を取り消し、プロパティhandlerを消す。その後、`self.base.close()` へ転送してnative windowを解放する。

**再帰的なComponentのunmount**（Issue #126）: viewを持つすべてのcomponent（合成、通常、host合成）と `UIElement` の部分木について、`elwindui_core::ui::unmount_subtree` で一様に実装する。子を先にする走査、`ComponentLifecycleState`（`Created` -> `Mounted` -> `Unmounting` -> `Unmounted`）による再入と冪等性の保護、2段階のUIElementのunmount hook（走査を中止するために `bool` を返す `add_begin_unmount_hook`/`begin_unmount` と、最後のローカルの破棄のための `add_unmount_hook`/`unmount`）、nativeのWindowのcloseの冪等性のための `__closed: Cell<bool>`、visual・logicalの切り離しより前に破棄する順序、動的な子の置き換え（`if`/`match`/`for` の `DynamicChildSlot::replace_at`/`clear`）からなる。`mount()` / `show()` より前（`Created` 状態）に `unmount()` または `Window::close()` が呼ばれると、componentは、`on_unmount` を実行せず、未構築の部分木にも触れずに、直接 `Created -> Unmounted` に遷移する。Windowは、nativeのbackendのcloseがちょうど1回呼ばれることを保証する。

**テスト**: `crates/elwindui/tests/recursive_unmount.rs` が再帰的なcomponentのlifecycleを、`crates/elwindui/tests/window_mount_hide_close.rs` がWindowのlifecycleを対象とする。通常のlibtestのharnessは、`NSWindow` を構築できないworker threadでテストを動かす。このため、nativeのAppKitのWindowの挙動は、main threadで動く `harness = false` の `window_lifetime_appkit` ターゲットが対象とする。現在の検証状態は [`docs/status/`](../../status/README.md) にある。

**PopupSurfaceの利用側**（Issue #161）: AppKitとWinUI3の `InnerPopupSurface`（`crates/elwindui-backend-appkit`/`-winui3` の `inner/popup.rs`）は、backendのhost自身のnativeの切り離し（`TreeHost::clear_tree()`）より前に、popupのcontent rootに対して `unmount_subtree` を呼ぶ。ここでの他のすべての利用側と同じ、切り離しより前に破棄する順序である。この汎用のlifecycleの仕組みが提供する移植可能な不変条件は、ElwindUIのhostの木の切り離しより前にunmountすることである。それ自体は、すべての経路で、nativeの表示状態のあらゆる変化より前にunmountすることを約束しない。両方のbackendの*フレームワークが始めた*close（`close()`）は、さらに、自身が発行するnativeの表示・切り離しの呼び出し（AppKitの `removeChildWindow`/`orderOut`、WinUI3の `SetIsOpen(false)`）より前にunmountする。WinUI3には、backend固有の例外が1つある。toolkitが起こした、閉じた後の通知（`Popup.Closed`、nativeのlight-dismiss）は、WinUIがすでに `Popup.IsOpen` を変えた*後*に届くことがある。ElwindUIは事前に通知を受けない。このため、その1つの経路（`close()` とは別の `on_native_closed`）は、より強いnativeの表示順序を提供できず、移植可能なhostの木の切り離しの順序だけを提供する。（この分岐を含む）順序の全体は `docs/design/runtime/popup_context_menu_design.md` §6・§7 を、popupのcontentを構築する遅延viewの型（`ViewFactory`）は `docs/design/runtime/view_factory_design.md` を参照。これは、上で述べた汎用のComponentのlifecycleの状態機械（`ComponentLifecycleState`、`unmount_subtree`）を変えるものではなく、*特定の* `PopupSurfaceHandle` の利用側が、その前後でどのように自身のnativeの呼び出しを並べるかだけを述べている。

### 4h. mount後のControlTemplateの適用

`template: template_view!(|alias: Self| { ... })`を宣言したcomponentは、own
Environmentを確定したmount中に、最終的な具象component型へspecializeした
`ControlTemplateProvider`だけを一度インストールする。mount中に
`ControlTemplateEnvironment<Self>`をlookupしたり、default/override factoryを
実行したり、template rootを構築したりはしない。したがってtargetの
`on_mount`は`__template_root() == None`のまま完了し得る。

template applicationは`UIElement::apply_template()`（`Control`のoverride）または参加する最初の
`measure()`がCoreのstate machineを通じて行う。providerはその時点のeffective
Environmentから最終具象型の`ControlTemplate<C>`を完全一致で選択し、
`__prepare_template_presentation()`、factory build、root attachment、
`on_apply_template`を所定順序で実行する。componentはMounted/Builtであっても
template stateがUnappliedであり得るが、これはpublic component lifecycleへ
新しい状態を追加するものではない。

`Some`/local `None`、Weak target、reentrancy、pre-commit terminal failure、
post-root hook panic、no-re-templateの詳細は
[`control_template_design.md`](control_template_design.md)と正本specを参照する。

### 4i. Issue #162: `Window` の `mount_override`/`unmount_override` hookと、nativeのcloseの経路

`Window` は、`#[overridable]` なフレームワークのhookを2つ持つ。`fn mount_override(&self, environment: EnvironmentContext)` と `fn unmount_override(&self)` であり、通常の `#[overridable]`/`#[overrides]` の仕組み（§4g）で届く。これらは、`on_mount`/`on_unmount` と並ぶ、DSLの作者向けの第2のlifecycleの公開面では**ない**。`mount()`/`unmount()` 自体は、§4a・§4gがすでに定めた、固定でオーバーライドできない手順のままである。`component_frontend.rs` は、利用者が書いた `#[overrides] fn mount_override`/`unmount_override` を拒否し、代わりに `on_mount`/`on_unmount` を使うよう案内する。hookは、フレームワークが通じるための通常のoverrideの地点を持つためだけに存在する。§4a・§4g自身の順序がすでに定めた同じ地点で、生成された `mount()`/`unmount()` に差し込む。`mount_override` は、`mount()` が `Mounted` 状態を設定した後、`__build_view()` が動く前。`unmount_override` は、`unmount()` が `Unmounting` 状態を設定した後、contentのunmountの前である。この差し込みを生成するのはhost合成（`inherits Window`）のcomponentだけなので、`is_host_composition` で条件付ける。

生成されたhost合成の `Window` 自身の `#[overrides] mount_override`/`unmount_override` は、新しい `#[doc(hidden)] pub trait WindowLifecycleHost { fn set_close_request_handler(&self, handler: Option<Rc<dyn Fn() -> bool>>); }` を使う。§4gの `is_host_composition` の経路が `self.base.show()`/`hide()`/`close()` に届くのと同じように、UFCS（`WindowLifecycleHost::set_close_request_handler(&self.base, ..)`）で呼ぶ。ただし、2つの方向の順序は対称では**ない**（PR #165）。どちらも「先に `self.base` へ連鎖する」わけではない。

- `mount_override`: **先に** `self.base.mount_override()` へ連鎖し（backendの実際の実装に届く。現在、両方のbackendの `mount_override` は何もしない）、**その後**、close要求のhandlerを設置する。
- `unmount_override`: **先に**close要求のhandlerを**消し**、**その後** `self.base.unmount_override()` へ連鎖する（有効なpopupを閉じる。AppKit・WinUI3自身の `close_active_popup()`。`docs/design/runtime/popup_context_menu_design.md` の、所有する `Window` のcloseとの相互作用の段落を参照）。自身の `unmount_override` がまだ動いている間に、backendのnativeのclose要求の格納領域が、このcomponentがこれから破棄するclosureを指し続けてはならない。先に消すことは、見落としではなく意図的である。

所有者のcontentのunmount（このcomponent自身の `content_element()` に対する `unmount_subtree`）は、`unmount_override`、したがってbackend自身の有効なpopupのcloseが、完全に戻るまで始まらない。これは、生成された `unmount()` method自身の固定の文の順序である（生成されたソースに対して `elwindui-codegen::codegen::tests::t19_generated_close_and_unmount_order_teardown_before_native_close`/`t25_generated_unmount_override_runs_before_owner_content_unmount_subtree` で直接確認済み）。

設置するclosureは、`self.__self_weak.borrow().clone()`（型を消した `Weak` であり、`Rc` ではない。このコードベース全体の、所有者・callbackのcaptureの規律）をcaptureし、呼び出し時に生成された具象型へdowncastする。このため、handler自体が、自身の属するcomponentへの強参照を持つことはない。

**backend→フレームワークの直接の呼び出しではなく、handlerを設置する能力とする理由**: nativeのclose操作（AppKitの `windowShouldClose:`、WinUI3の `AppWindow.Closing`）は、backend固有のnativeコードの奥深くから発生する。そこから `elwindui-core` の生成componentの層へ戻る経路は、component自身が設置したものを通じる以外にない。`WindowLifecycleHost` がその設置点である。他の `Window` の能力が必要としない、nativeのclose専用のmethodで `WindowExt` 自体を大きくせず、意図的に最小（1つのmethod、1つの方向）に保つ。

**設置したhandlerが呼ばれたときの動作**: 同じcomponentがプログラムからのcloseのためにすでに公開している、生成された `WindowExt::close()` を呼び出す（§4g）。このため、受理されたnativeのcloseは、第2の並行したcloseの実装ではなく、プログラムからのcloseがすでに通るのと*まったく*同じ、連鎖する `unmount()`/`self.base.close()` の経路に入る。handlerの戻り値（`bool`）は、フレームワークが受理してcloseを処理中であること（元のnativeの試みを拒否する。フレームワーク自身の `close()` が、lifecycleの完了後に実際のnativeのcloseを発行する）と、nativeの既定に任せること（生成された所有者がすでにない）を、nativeのoverrideに伝える。

**backend固有の再入の形**（具体的な実装の詳細は `docs/status/backend_status.md` のAppKit・WinUI3の差分の項目にある）: AppKitの `NSWindow::close` は、`windowShouldClose:` をまったく参照しない（Appleが文書化したcontract）。このため、フレームワーク自身の `close()` が `self.ns.close()` を呼んでも、overrideに再入することはなく、保護は不要である。WinUI3の `AppWindow.Closing` は、フレームワーク自身のものを含む*すべての*closeで発火する。このため `InnerWindow` には、登録したhandlerが自身のcloseに対して再び動くことを防ぐ、明示的な `framework_initiated_close` の保護（自身のnativeのcloseの呼び出しの間だけ設定する）が必要である。

### 4j. Issue #254: アプリケーション層のWindow保持の不変条件

§4iのnativeのclose要求handler（`WindowLifecycleHost`）は、closureが参照する生成されたWindowの所有者が、まだ生存していて参照を強くできることを前提とする。しかし、上で述べたもののどれも、最初の `show()` の成功からnativeのcloseの観測までの間、その所有者を実際に生かしてはいない。Issue #254は、§4g・§4iがすでに定めたものすべての下に重ねた、backendに共通する1つの不変条件でその隙間を閉じる（`mount`/`show`/`hide`/`close`、`mount_override`/`unmount_override`、`WindowLifecycleHost` のhandler設置のcontract自体は変えない）。

**backendの `Window` が最初に表示された後は、nativeのcloseが観測されるまで、そのbackendのアプリケーション層（`elwindui-core` ではなく `crate::app`）が、最も派生した最終的な `Rc<dyn WindowExt>` の寿命を強参照で保つ正本になる。** 各backendの `InnerWindow` が保存するのは、対応する `Weak<dyn WindowExt>` だけである。これは、`docs/agents/class-model.md` に従い、`#[class]` の既存の `__self_weak` から `construct()` 時に得る。最初の `show()` でそれを `crate::app::retain_window` に渡し、`retain_window` は参照を強くして `Rc` を保持し、保持IDを返す。両方のbackendは、このregistryをbackendローカルに保つ（`WINDOWS: RefCell<Vec<RetainedWindow>>` と、単調増加するIDのcounter）。nativeのcloseの検出とプロセス終了の方針はbackend固有のままなので（§4i自身の「backend固有の再入の形」の段落が、close要求handlerについて同じ分割をすでに定めている）、`elwindui-core` には移さない。

これにより、ViewModelのbindingのような外部からの偶然の保持なしに `let window = SomeWindow::new(); window.show();` として構築した最上位の `Window` が、呼び出し側の `Rc` がすべて破棄された後も、native windowが表示されている間、（`TreeHost` のポインタ・キーボード・context menuのcallback registryを含めて）完全に機能し続ける。これは、生成された最上位のWindow、裸の `elwindui::ui::Window::new()` の利用、`DockingControl` のfloating Windowに一様に当てはまる（最後のものは自動的に当てはまる。`elwindui-docking` の `PlatformFloatingHost` は、通常のCoreの `Window::new()`/`show()` の経路だけを呼び、backendの `WindowPeer` が保持を行うためである。`native_peer_design.md` §7。Docking固有の寿命のregistryは存在せず、必要もない）。

解放はbackend固有だが、1つの規則を共有する。取り除いた `RetainedWindow`（とそれが持つ `Rc<dyn WindowExt>`）は、registryの `RefCell` の借用が終わった後にだけ破棄する。所有者の破棄が、Windowのロジックに同期的に再入しうるためである。WinUI3は、nativeの `Window.Closed` イベントから反応的に解放し（このIssueの前からすでに解放の合図だった。変わったのは中身だけで、nativeのXAMLの `Window` から、最終的なRustの所有者になった）、破棄後にregistryが空かどうかを新しく確認し直してから `Application::Exit()` を呼ぶ。AppKitは、解放の地点として新しいdelegate method `ElwinduiWindow::windowWillClose:` を持つ。これは、生成されたWindowを自ら破棄してはならない、閉じる前の拒否hookである§4iの `windowShouldClose:` とは意図的に分けている（そのmethod自身のdoc commentを参照）。解放の呼び出しの間、nativeを一時的に強参照で保持し、AppKitがまだnativeのclose callbackの中にいる間に、Rustの所有者の解放が `InnerWindow` の `Retained<NSWindow>` を解放しないようにする。AppKitのプロセス終了の方針は、引き続き `applicationShouldTerminateAfterLastWindowClosed:` であり、このregistryの影響を受けない。

### 4k. Issue #360: viewの `let` 要素と動的領域の破棄

spec §5（「`if`/`match`」）は、離れた分岐を破棄し、再び選ばれた分岐を新しく構築する。一方、分岐に置いたviewの `let` 要素はviewに属し、identityを保つ。

- **所有。** `UIElement::region_owner`（`Weak<dyn UIElementExt>`）は、そのunmountがviewを終わらせる要素を記録する。形状の合成ではcomponent自身、通常のviewではroot要素、Windowのhostではそのcontent、ControlTemplateではtemplateを適用したcontrolである（`lower_template_body`。どの表示rootが現在のものであっても、templateはcontrolと同じ期間生きる）。生成コードは、構築後に、すべての `let` のrootについて `core::ui::set_view_let_owner(owner, let_root)` を呼ぶ。継承したviewの合成は何も出力しない。基底のfactoryが、自身の `let` 要素を構築して登録するためである。viewは、（`#[id]` の付いたものだけでなく）すべての `let` のrootをフィールドに保持する。後で作り直した領域が、それを再び配置できるようにするためである。
- **領域の破棄。** 動的領域の取り除かれた子（`DynamicChildSlot` が使う `teardown_dynamic_child`）、単一の枠が置き換えたcontent（`ContentControl::set_content`）、置き換えられたControlTemplateのroot（templateのroot自体が領域である場合の `Control::__set_template_root`）、退場transitionの完了（`finish_exit`）は、`unmount_subtree` ではなく `unmount_region_subtree` で破棄する。その中（`REGION_TEARDOWN_DEPTH > 0`）では、`region_owner` が生存し、進行中のunmountの経路（`UNMOUNT_PATH`。`unmount_subtree_inner` がノードごとに積む）にない子は、unmountせずに、visualとlogicalの親から切り離す。どちらのthreadローカルも、drop guardで元に戻す。
- **所有者のunmount。** `set_view_let_owner` は、所有者にunmount hookも登録する。このhookは、その時点で `let` 要素が切り離されていれば、それをunmountする。接続中のものには、通常の子を先にする走査が届く。その所有者が、そのときunmountの経路にあるためである。
- **分岐の作り直し。** `lazy_branch_plan` は、`EnvironmentScope` の中でも、兄弟が何であっても、各分岐のリテラル要素を、遅延して実体化する1つの単位として計画する（`observable_reference_design.md` のreceiver unitの仕組み）。分岐に直接置いた `let` の参照は、viewの要素のままである。入れ子の `if`/`match`/`for` は、共有の計画の中の目印であり、その分岐も同じ方法で計画する。単位の名前は、他の目印と重ならない、その目印の計画上の最終位置から付ける（`prefix_lazy_branch`）。分岐を切り替える更新は、選ばれなかったすべての分岐のcacheを、その中に置いた入れ子の領域を通じて再帰的に破棄する（`emit_drop_branch_caches`。単一の枠と、ControlTemplateの動的なrootを含む）。離れた分岐の入れ子の領域を消すとき（`emit_clear_dynamic_node`）も、その分岐のcacheを破棄する。このため、再び選ばれた分岐は、もう一度構築される。単位の中の `let` の参照は子が1つの領域なので、同じinstanceを再び配置する。
- **分岐の中のscope。** 分岐の単位の中で計画した `EnvironmentScope`（その要素の下にあるもの、または分岐に直接置かれ、透過のままで、その子が分岐自身の項目になるもの）は、viewではなく分岐のinstanceに属する。`plan_environment_scope` は、それを `ViewCtx::lazy_scopes` に記録する（単位は、`prefix_lazy_branch` を通じてviewの中で一意な名前を保つ。このため、`for` rendererの項目のscopeのように、先に計画した読み手も、その名前で見つけられる）。これはUI要素ではない。cacheは派生した `EnvironmentContext` を保持し（`lazy_cache_value_type`）、配線もsemantic brushの問い合わせも行わず、分岐の束縛の変化は、作り直さずにその場で再同期する（`binding_lazy_rebuilds`）。`environment_scope_value` は、単位のどの要素がそれに対して構築されるより前に、最初の使用時に派生する（`lazy_scope_value`: 先に外側のscope、次にreceiverを通じて読んだ上書きの値）。`emit_lazy_branch_resync` は、分岐が有効な間、変化した上書きをcache済みのcontextに書き込み、`emit_drop_lazy_caches` は単位とともにそれを破棄する。このため、有効な各分岐のinstanceは、1回だけ派生する。
- **格納領域のadapter。** 遅延して実体化する単位の各ノード（要素またはscope）は、1つのcacheを持つ。通常のviewでは `RefCell<Option<_>>` のcomponentフィールド、ControlTemplateでは `Rc<RefCell<Option<_>>>` のfactoryローカルの束縛である（`lazy_cache_expr`）。receiver unitの枠とhostのcellも、同じ分割に従う（`receiver_unit_storage`）。`for` の項目rendererは、遅延の単位を所有しない。spec §5は、属性値として与えた要素の中も含めて（`check_for_body_regions`）、項目templateのどこでも `if`/`match` を拒否する。このため、rendererローカルの計画が持つのは入れ子の `for` の領域だけであり、その枠はrendererローカルである（`emit_renderer_local_dynamic_slot_declarations`）。
- **遅延構築のscope。** 単位は、`__build_view` の自身のフィールドの前置き（§4b）の外にある `__refresh_dynamic_regions` から構築する。このため、各遅延構築の先頭に、前置き（`ViewCtx::own_field_locals`）を再び出力する。owner graphと分岐の束縛の表は、形に関係なくview rootの項目を走査する。このため、合成したviewのrootに直接置いた領域も、所有者と束縛を監視する。

## 5. 将来の互換性についての注記（実装なし。spec §19〜§22）

- **NativeControl**（§19）: このモデルでは、nativeのbackendのwidgetは、`Component::new()` の時点で存在する必要がない。Created状態のどれも、実体化したnative handleを必要としない。Environmentに依存する設定が `mount()` より前に行われない限り、backendがnativeオブジェクトを早期に割り当てるか（AppKitとWinUI3は、すでに `Window` のnativeの外枠についてそうしている。§5のWindowに関する議論のとおり、これは別の問題で、CI-8に委ねる）、mount・buildで遅延して割り当てるかは、このlifecycleモデルがどちらにも制約しない、backendの実装の選択である。
- **カスタムControlのStyle / native Style**（§20〜§21）: どちらも、styleを解決する前にEnvironmentが分かっている必要がある。`mount(environment)` は、最初の構築が動く前にそれが利用できることを保証する。上の§2の状態モデルのどれも、将来の `mount()` の実装が「Environmentの確立」と「自身のviewの構築」の間にstyleの解決を挿入することを妨げない。
- **遅延構築**（§22）: コンテナが、子の `new()` の直後にその子をmount・buildしないことを選んでも、Mounted+Builtとは独立に存在するCreated状態と両立する。CreatedとMounted+Builtを1つにまとめず、区別できる状態としてモデル化したのは、まさにこのためである。`ui_tree_design.md` の既存の「Participation」の節（collapsed・inactiveなhostの部分木が、状態を保ちながらlayout・描画から除外される）が最も近い既存の先例であり、上のどれもそれと矛盾しない。

上のどれも、この取り組みの一部としては実装しない（spec §44の対象外）。それぞれを「選んだlifecycleモデルが妨げない」こととしてだけ、ここで確認する。

## 6. 性能の制約（spec §34。以降のすべての子Issueに対する非機能要件として再掲）

このlifecycleの一部を実装するすべての子Issue（CI-2からCI-9）は、次を導入してはならない。バインディングごとのheap割り当て。`UIElement` ごとのEnvironmentのmap（identityで `Rc` を共有する既存の `EnvironmentContext`/`EnvironmentCell` の設計がすでにこれを避けており、CI-5のmount時への移行でも保たなければならない）。`show()` での木全体の作り直し（CI-8の冪等な再表示）。Environmentの値の変化での木全体の作り直し（CI-5・CI-6の反応的なcellの共有は、引き続き実際の購読者だけに届かなければならない）。Visualの部分木の格納領域の重複。Mounted+Builtとは独立に存在するCreated状態（§2、§3）は軽くなければならない。`new()` を呼ぶだけで、Visual・nativeの割り当てが起きることはない。

## 7. 作成済みの子Issueへの修正

廃止した。すべての子Issueが完了し、§4a〜§4kが結果の仕組みを述べている。後の節が番号で参照されているため、節番号は残す。

## 8. 必須の設計項目（`docs/agent-workflow/design.md` に従う）

- **公開API**: `mount(environment: EnvironmentContext)` と `__new_unmounted` は `#[doc(hidden)]` である。DSLの作者が使うのは `on_mount`/`on_update`/`on_unmount` だけである。
- **型とmoduleの責務**: `elwindui-codegen`（`generate_view`）と `elwindui-macros`（`class.rs`）が、生成された `new()`・mountの形を共同で所有する（§4、§4f）。
- **所有と寿命**: Visual treeは `Rc`/`Weak` による。`mount()` は `__self_weak` を強くする既存の方法を再利用し、新しい所有のprimitiveを導入しない。
- **データとイベントの流れ**: 構築は購読を意味しない。Environmentに依存する購読は、mount時に確立する（§4d）。
- **threadモデル**: UIの構築とmountは、UI threadだけで行う。
- **lifecycleの誤用**: 2回のmountやmount前の構築は、決定的にpanicする（§4a）。
- **性能**: 上の§6。
- **テスト**: §4gを参照。
- **検討した代替案**: (a) `on_constructed` と並行する、完全に新しい別のmount hookを導入する。冗長なので採用しない。`on_constructed` の既存の本体は、`mount()` に必要なことをすでにすべて行っており、必要な変更は*何を*するかではなく*いつ*発火するかだけである。(b) `#[class]` の自動の `on_constructed` の呼び出しには触れず、`view!` を持つcomponentのための第2の独立したmountの概念を、`elwindui-codegen` だけに作って、`#[class]` の継ぎ目を解決する。`on_constructed` が異なる意味で2回発火する（`#[class]` の既存のcontractに従って自動的に1回、新しいmountの呼び出しでもう1回）ことになり、spec §17が警告する「黙って重複する」危険そのものなので採用しない。
