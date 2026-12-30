# UI treeとlifecycleの設計

関連仕様: [`../../specs/ui_spec.md`](../../specs/ui_spec.md)、[`../../specs/accessibility_spec.md`](../../specs/accessibility_spec.md)。

## 責務

`elwindui-core` は、backendに依存しないUIオブジェクトのgraphを所有する。`UIElement` が共通の状態を提供し、生成した `*Ext` traitが、native handleの型を共通APIへ漏らさずに、多態的な操作を公開する。

runtimeは次を区別する。

- logical parent: contentの所有と、継承可能な公開値。
- visual parent: layout、描画、hit test、Themeのcontext、backendのhost。
- native owner: backendのwidgetから、そのElwindUIの要素への対応付け。

backendが挿入するhelperは、visual treeに参加してもよいが、観察できるlogical parentになってはならない。

accessibilityは、hostされたVisual treeの上の、Coreが所有する独立した意味のgraphである。その安定した `AccessibilityId` の割り当てとsnapshotの走査は、保持する描画groupのidentityからも、backendのnativeの子からも独立している。[`accessibility_design.md`](accessibility_design.md) を参照。

## 所有

UIのノードは、所有者、親の走査、イベントの購読、backendのhostから参照されるため、共有handleである。親へのリンクはweak、または他の形で所有しないものとし、部分木を切り離すと、循環なしに解放される。

logicalとvisualの子の列挙は、要素の抽象に集約したままにする。コンテナは、同期されない2つ目の公開の子の一覧を持ってはならない。

トップレベルの `Window` 自身の生存期間を決める権限は、この木の下に重なる、backend固有の別の関心事であり、logical・visualの親の辺ではない。backendをまたぐ、application層でのWindowの保持の不変条件（Issue #254）は、[`component_lifecycle_design.md`](component_lifecycle_design.md) §4jを参照。

`Control` は公開の logical children collection を持たない。templateを有効にした表示では、componentの型レベル `template: template_view!(|alias: Self| { ... })` が生成した、単一のVisual template rootをprivateな格納領域で強参照により保持する。template rootのlogical parentは設定しない。`ContentControl` のlogical contentは常にtargetをlogical parentとし、`ContentPresenter` が同じcontentを自身のVisual childとして配置する。targetからtemplate rootへの辺は強参照、template instanceからtemplated parentへの辺はWeakであり、循環を作らない。詳細は [`control_template_design.md`](control_template_design.md) を参照する。

## lifecycle

構築は、オブジェクトとローカルの状態を確立する。mountは、部分木をhostに接続し、継承するcontextの解決、layout、描画、入力、nativeの差分反映を有効にする。unmountは、部分木に到達できなくなる前に、購読、hostの資源、focusの所有、描画の状態を取り除く。

Componentの `on_mount`、`on_update`、`on_unmount` のcallbackは、生成したcomponentの結線が呼び出す。木のruntimeは、安定した接続・切り離しの境界を提供し、componentの業務上の状態を解釈しない。

生成コードが構築・mount・unmountをどう実現するか（`new()`/`mount(environment)`/buildの分割、`#[class]` の `construct`/`on_constructed` のcontractとの関係、Environmentの解決をmount時へ移したこと）は、[`component_lifecycle_design.md`](component_lifecycle_design.md) が定める（追跡: [#80](https://github.com/puchinya/elwindui/issues/80)）。

`UIElement` のclass interfaceにはvirtualな `apply_template() -> bool` を置き、defaultは `false` とする。固定の `measure()` は、layoutへ参加する場合に限り、margin・制約の処理と `measure_override()` の前に `self.apply_template()` を呼ぶ。`Control` のoverrideは、この同じ地点でCore所有のtemplate適用を実行するため、最初に実体化されたtemplate rootは同じ計測パスで計測される。Collapsed・inactiveなど、参加しない計測では呼ばず、templateを実体化しない。`Control` でない要素はdefaultの `false` を継承し、templateの適用状態とproviderはControlだけが所有する。

## 参加（Participation）

存在していることと、活性な参加は別である。Collapsedまたは不活性なhostの部分木は、UIとnative controlの状態を保持したまま、layout、描画木の生成、hit test、focusの順序、ショートカットの配送、Coreの意味的なaccessibilityのsnapshotから除外されうる。`TabView` のページのように独立してhostされるcontentでは、hostの活性化がこの境界になる。`Exiting` のvisualは、描画のために保持するが、意味的なaccessibilityからは直ちに取り除く。

再活性化は、現在のviewportでのlayoutから始まり、backendの描画資源を再構築する。参加の判定は集約しているため、部分木が活性かどうかについて、サブシステムの判断が食い違うことはない。
