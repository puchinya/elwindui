# ControlTemplate のruntimeとcodegenの設計

規範となる仕様: [`../../specs/control_template_spec.md`](../../specs/control_template_spec.md)

追跡Issue: [#187](https://github.com/puchinya/elwindui/issues/187)

## 1. 実行時の値と所有

`ControlTemplate<C>` は、遅延された型付きfactory `ControlTemplateContext<C> -> Rc<dyn UIElementExt>` を非公開で保持する。対象は `C: ControlExt + 'static` で静的に制約され、対象の文字列、`Any`、reflection、downcastは使わない。contextは、factoryの実行中だけ対象を強参照で運び、有効な `EnvironmentContext` も運ぶ。

`Control` は、非公開の `template_root` 1つ、1回だけ代入できる型付きprovider、非公開の適用状態 `Unapplied`/`Applying`/`Applied`/`Failed` を所有する。設置は引き続き `__set_template_root()` に集約し、新しいVisualの辺を接続する前に古い辺を取り除く。`__prepare_template_presentation()` は引き続き仮想hookであり、ContentControlのoverrideはtemplate modeを有効にして論理contentを保つ。providerは `Weak<C>` だけをcaptureし、Core内部の準備、構築、適用後の操作を公開する。対象を強参照で所有することはない。

## 2. 宣言の処理経路

componentのフロントエンドは、表示用の擬似フィールドを2つ認識する。両者は排他だが、最上位の設定だけを持つ `body:` は `template:` と並べてよい。

```text
body: view! { ... }
    -> ordinary component composition

template: template_view!(|alias: Self| { ... })
    -> typed ControlTemplate<Self> default factory

body: view! { settings only } + template: template_view!(..)
    -> the Control's own top-level settings, applied to the Control itself,
       and its typed ControlTemplate<Self> default factory
```

設定だけの `body:` は、runtimeも予約名も追加しない。フロントエンドは、通常のview本体のparserでそれを解析し、その設定を、templateの `ViewDef` のroot階層の属性として保存する。これは、合成する `body: view!` での位置と同じである。このため、合成componentの構築時にroot階層の設定をcomponent自身に適用する、合成rootの配線（`construct` での初期値、フィールドの再同期、`on_*` と `#[shortcut]` の配線）が、唯一の適用経路になる。templateのコンパイラは、visual tree（`template_visual_body`）だけを受け取る。template componentの `__build_view` は、template providerを設置した後に戻る。そのため、生成した基底の階層へ転送した後、合成root自身のノード（それだけ）をそこで配線し、自身と基底のプロパティの変化を購読する。埋め込まれたtemplateの階層は、同じノードを `__elwindui_wire_embedded` から配線する。その再同期methodは、そのノードだけに触れる。template本体のノードはtemplate instanceが所有するためである。フィールドを読む設定は、読む値がその時点で初めて存在するため、`construct` の最後に、その再同期methodを通じて初期値を得る。設定が自身の既定値付きフィールドを読む場合は、利用箇所や `elwindui::new!` がそのフィールドに初期値を与えたときに、そのフィールドを読む設定だけを適用し直す（#462）。基底の必須入力は、templateを持つcomponentでも自動でコンストラクタ引数になり、`body:` が値を与えればその値で基底を構築する（#462）。したがって、基底の設定は派生の設定より前に適用され、利用箇所の設定は両方の後に適用される。

これらの設定は、合成のすべての階層で、通常のrootの仕組みで供給元を監視する。

- `#[bindable]` とstoreのowner pathは、`body:` の設定だけから構築したowner graphを通じて、購読、再束縛、解放する。
- `#[environment(..)]` フィールドは、mount時に解決して購読する。Controlは、解決した直後、基底をmountする前に、それを読む設定を適用する（`once!` も含む。#462）。以降の変化は、そのフィールド自身のプロパティの再同期で適用する。このため、それを読む設定は、通常の合成rootと同じく、mountされた（scopeを持つこともある）値を取り、unmountまで以降の変化に従う。
- semantic brushの設定は、構築時の適用から除く。`__elwindui_apply_control_brushes` が、mount時と、themeが変わるたびに、mountのEnvironmentに対して解決する。themeの変化は、これらのbrushの設定だけを更新する。他の設定を再適用することはないので、利用箇所の値は、自身の供給元が変わるまで優先される。
- 設定がsemantic brushかどうかは、プロパティが、展開が解決できない祖先から継承されている場合、宣言したclassのprops macroに問い合わせる。setterと同じ経路である。

展開が解決できないプロパティ（classに基づく祖先または外部の祖先から継承したもの）は、通常の要素でも `for` の項目でも、宣言したclassのprops macroを通る。再同期は `@set_with_environment` を、双方向バインディングは連鎖を上へ転送される `@set_on_change` を使う。どの祖先も宣言していない名前と、双方向でないプロパティへの `<=>` は、引き続きコンパイルエラーである。

template本体は、最上位の設定を持てない。#362より前は、設定がtemplate rootに畳み込まれ、Controlにも適用されていた。このため、自前描画のControlが2つのtab stopを持ち、handlerはtemplate rootだけで動いた。Tabはrootに届き、`focus()` はgot-focusなしでControlに届いた。WinUIでは、`ControlTemplate` はvisual treeだけであり、`IsTabStop` と入力のhandlerはControlに属する。それに合わせて、変換処理は、componentの既定値でも単独のtemplateでも同じようにこれらを拒否し、両方の移動先を示す診断を出す。

生成componentの `TypeInfo` は、現在の展開が解決した祖先だけを知っている。自身が宣言していない属性（`UIElement` から継承した `tab_stop` や `on_got_focus` など）は、外部の要素とまったく同じく、宣言した祖先に届くcomponentのprops macroを通じて適用する。捨てることはない。

`template_view!` は、既存のView AST・parserを再利用し、通常の `view!` と同じ意味planner・emitterに入る。共有の変換処理が、構築、metadata・プロパティとcontentの変換、イベント・lifecycleの配線、動的領域、ContentPresenterの処理、所有、Environmentの伝播を担う。再帰的な `TemplateBackend` コンパイラはない。異なるのはtemplate用のadapterだけである。型付きの親を取得し、`TemplateProperty`/`WritableTemplateProperty` の能力境界を記録し、コンパイルした本体を遅延factoryで包み、template rootの置き換えを行う。単独の式は、同じlambdaの頭部で対象を宣言する: `template_view!(|alias: ConcreteTarget| { ... })`。componentの既定値は、その位置で `Self` を使う。再利用可能なtemplateは、`ControlTemplate<ConcreteTarget>` を返す通常のRust関数であり、名前付きtemplate用の別のフロントエンドや目印の属性はない。どの形も同じ遅延factoryの意味になり、Rustの期待型から対象を推論することはない。

template本体は、宣言した親の別名を使う。そのプロパティの読み取りは、明示的な対象に対する、静的にキー付けされた `TemplateProperty` 境界である。更新は、componentの既定値と単独のtemplateで同じ購読・再同期のcontractを使う。書き込み箇所は、より強い `WritableTemplateProperty` 境界を加えるため、読み取り専用の対象はコンパイル時に失敗する。動的な `if`/`match`/対応する `for` の領域、rootの置き換え、ContentPresenterの検証、lifecycle hook、入れ子のcomponentのmountは、単独の形に固有のruntime機能ではない。

`on_update(field, ...)` は、既存の修飾なしの選択子の一覧を保つ。`field` は `label` のようなプロパティ名であり、`alias.label` のような親の別名のpathではない。別名で修飾したpathは、引き続きtemplate本体での読み取り、setter、バインディングの構文である。

対象の境界は、`NativeControl` でない有効な対象すべてについて `C: ControlExt + 'static` のままである。このため、プロパティを使わないtemplateは、フレームワークが提供する生の、またはclassで管理する `Control` や `ContentControl` を対象にできる。型付きの `<alias>.<property>` pathは、さらに対応する `TemplateProperty<KEY>` を必要とし、`<alias>.set_<property>(...)` と双方向バインディングは `WritableTemplateProperty<KEY>` を必要とする。生成したControl派生の `#[component]` 型は、有効なプロパティmetadataからこれらの橋渡しを提供する。フレームワークの生の、またはclassで管理する `ControlExt` 型は、#187では提供する必要がない。反応しない見せかけの橋渡し、実行時reflection、class全体の反応的プロパティの再設計は導入しない。

生成と実行時の流れは次のとおり。

```text
component parser
  template pseudo-field
      -> shared semantic lowerer/planner/emitter
      -> ControlTemplate<Self> default factory

mount
  effective Environment
      -> install provider specialized to the final concrete component type
      -> target wiring and on_mount
      -> template remains Unapplied

first explicit apply_template() or participating measure()
  Control state machine
      -> provider.prepare()
      -> exact typed Environment lookup at application time
      -> selected factory (or default)
      -> provider.build(environment)
      -> __set_template_root(root)
      -> mount/wire subtree
      -> provider.on_applied() / on_apply_template
```

Environmentの上書きが `Some` を与える場合、既定のfactoryは実行しない。軽量なfactoryの値を生成した型のmetadataに保存してよいが、templateのノード、バインディング、動的領域、購読を作るのは、選択されたfactoryだけである。生成したmountの経路はproviderを設置するだけで、template rootの選択、構築、接続は行わない。

## 3. Environmentによる選択

`EnvironmentContext` は、値が `Option<ControlTemplate<C>>` である汎用の `ControlTemplateEnvironment<C>` の項目を保存する。キーは型付きの `C`/`TypeId` で区別するため、完全一致の検索に基底型へのfallbackや共変性はない。`set_control_template::<C>(None)` は実際のローカル項目であり、祖先の `Some` を隠す。ローカルのcellを取り除かずに、componentの既定値を選ぶ。

選択は、mount後の最初に成功した適用のときに1回行う。providerは、Coreの汎用コードで `C` の完全一致の検索を行い、ローカルの `None` による隠蔽と、既存の `Environment::derive()` の継承を保つ。template枠を、実行時の置き換えのために購読することはない。最初の適用より前のEnvironmentの変化は選択に影響しうるが、適用後の変化が、確定したrootを置き換えたり、factoryを再実行したりすることはない。

## 4. ContentControlの表示

生のContentControlは直接表示を使い、論理contentはVisualの子でもある。template modeは、論理的な親を保ったまま、その直接の辺を取り除く。`ContentPresenter` は、継承したcontentの変化を購読し、Visualの辺を所有し、論理的な所有を変えることはない。既存の検証は、静的なpresenterを0または1つ許可し、複数または動的なpresenterを拒否する。contentの置き換えとmount前の遷移は、引き続き既存のweakで取り消し可能な購読とtemplate rootの経路が扱う。

`__prepare_template_presentation()` は、providerのfactoryの構築と配線より前に動く。これにより、`ContentPresenter` がVisualの辺を得る前に、論理contentの直接表示が終わる。rootの接続は `on_apply_template` より前に確定する。このため、接続が起こす子孫のmount hookは、通常のオーバーライド可能なそのhookが動く前に完了する。

templateの適用では、`__set_template_root()` が正常に戻る時点がrootの確定の境界である。接続が起こすmount hookは、確定前の操作の一部である。そのいずれかがunwindした場合、Controlローカルのtransactionは、既存の部分木の破棄を行い、失敗したrootを取り除き、古い親またはtemplate rootの参照を消し、元のpanicを再開する。適用状態は終端の `Failed` になる。`on_apply_template` は、その確定の後にだけ始まる。

対象がWindowのhost合成の本体に入れ子になっている場合、Windowは最初の `show()` までmountされず、その間、生成した名前付きの子アクセサは読めない。mount前に論理contentが必要なデモやアプリケーションは、最初の `content:`/Paramの構築経路でそれを渡す。対象は、このtemplateのproviderの設置と最初の適用より前に、それを受け取る。mount前専用のtemplateアクセサの経路を追加せずに、lifecycleの境界を保つためである。

単一のcontent枠が外部の基底の形状から与えられる生成componentでは、codegenは、生成componentがmountされる前に、名前付きの `content:` の値を、その形状がexportしたsetterのプロトコルを通じて転送する。枠をローカルのcomponent metadataに複製せず、具象型からtraitへの変換は、定義した形状が1回だけ行う。

## 5. 検証の境界

フロントエンドの検証は、templateと並んだ合成本体、ControlでないかNativeControlである対象へのtemplate、単独のtemplateでの `Self`、旧式の `#[component(template = key)]`、不正なContentPresenterの配置、template本体の最上位の設定、`template:` と並んだ `body:` が最上位の設定以外を含む場合を拒否する。Control派生の `body` 宣言には、移行の診断を出す。crateをまたぐtraitとgetterの解決は、引き続き、生成したRustとrustcの通常の制約であり、型名による振り分けは導入しない。

## 6. 取り除いたプロトコル

`component_body_presentation` は、休眠した互換層として残さずに削除した。class macroは表示の問い合わせの分岐を出力せず、生成したprops metadataは本体の表示modeを含まない。そのプロトコルのためだけに追加した転送macroの基盤は取り除く。独立した汎用の用途が示された場合は、別のIssueに移す。

## 7. 寿命と動的content

template instanceは、既存のweakなownerの依存と、プロパティの再同期の仕組みを使う。宣言した親の別名に `.foo` を続けたものは型付きgetterであり、通常のviewのバインディングと同じ通知の配線を持つ。対応する `WritableTemplateProperty<KEY>` のsetterの能力は、有効なプロパティが実際のsetterを持つ場合だけ出力する。動的な `if`/`match` と対応する `for` の部分木は、確立済みのControlTemplateの差分反映を使う。動的領域でのContentPresenterは、引き続き禁止する。有効なtemplate rootは1つであり、実行時にtemplateを付け直す操作はない。生成したすべての子孫は、暗黙のapplication contextではなく、選択されたfactoryに渡した `ControlTemplateContext.environment` でmountする。

動的な子のhostは、hostの有効な `#[content(...)]` metadataとフィールドの形から解決する。単一のcontentは、有効な分岐をちょうど1つ実体化し、有効なsetterで置き換える。collectionのcontentは、有効なcollectionのgetterと `DynamicChildSlot` を使う。これは、exportされたprops metadataから選んだ外部の形状を含め、`Layout` のcollection hostとそれ以外のcollection hostに等しく適用する。ノードがtemplateに入れ子になっているという理由だけで、動的なtemplateの経路が `LayoutExt::children` を仮定することはない。

`Vec<Rc<T>>` のcontentフィールドを直接宣言する生成componentでは、生成した `DynamicChildHost<T>` は、枠が差分を反映している間だけ格納領域を変更し、枠の借用をすべて解放した後に、hostの唯一の確定hookを呼ぶ。このhookは、生成したcontent setterの変更後helperを共有する。依存するcomputedフィールドを再計算し、contentプロパティを1回公開する。具体的な並びが変わらなければ公開しない。そのようなフィールドを継承するだけの派生componentは、生成した転送hostを持たない。継承した形は意図的にこの実装の範囲外であり、[後続のIssue #194](https://github.com/puchinya/elwindui/issues/194) で追跡する。見せかけの通知の橋渡しで動かしてはならない。
