# 仕様書の一覧

`docs/specs` は、実装方法を変更しても守る必要がある規範的な公開contract（WHAT）の正本である。内部方式（HOW）は [`../design/README.md`](../design/README.md) に置く。

## WHATとHOWの判定基準

利用者が、公開API・DSL・画面・コンパイル結果から違いを観測できることはspecに書く。観測できない変更で書き直しが必要になる記述は、specに書かない。

| specに書く | designに書く |
|---|---|
| 公開型・公開method、DSL構文、既定値、エラーになる条件 | 生成macro、内部field、codegen関数、内部の型と経路 |
| 観測できる順序・回数・寿命の保証（例: 「1回だけunmountされる」） | その保証を実現する手順、参照の持ち方、borrowの規則 |
| 既知の制限とその範囲 | 制限が生じる内部の理由、採用しなかった案 |
| backendごとに観測できる差 | backendのnative APIの使い方 |

実装状況・検証結果・Issueの経過は、どちらにも書かず [`../status/README.md`](../status/README.md) とIssueに置く。同じ内容を両方に書かず、specからdesignへはリンクだけを置く。

## 言語

`docs/specs` と `docs/design` の文書は日本語で書く。型名、method名、DSLの構文、ファイルパスは原文のまま書く。見出しを変えるときは、アンカーや見出し名で参照しているソース・テスト・文書を確認し、参照がある場合は旧アンカーまたは元の見出し名を残す。

## 一覧

| 内容 | 仕様書 |
|---|---|
| DSLの構文、component、binding、制御構文、診断 | [`dsl_spec.md`](dsl_spec.md) |
| UIElement、layout、control、イベント、focus | [`ui_spec.md`](ui_spec.md) |
| Coreが所有する意味的なaccessibility treeと、backend間の同等性 | [`accessibility_spec.md`](accessibility_spec.md) |
| フォント、text style、継承、reset、fallback | [`text_style_spec.md`](text_style_spec.md) |
| `Color`、`Brush`、`Path`、`Image`、`VectorImage` | [`graphics_spec.md`](graphics_spec.md) |
| Theme、Environment、token、外観 | [`theme_environment_spec.md`](theme_environment_spec.md) |
| ControlTemplateの選択、宣言、contentの表示 | [`control_template_spec.md`](control_template_spec.md) |
| Dockingが使う再利用可能なカスタムコントロール | [`custom_controls_spec.md`](custom_controls_spec.md) |
| DockingControl、レイアウトモデル、配置、snapshot | [`docking_spec.md`](docking_spec.md) |
| File dialog等のOS service | [`platform_spec.md`](platform_spec.md) |
| `#[class]` の公開contract | [`macro_class_spec.md`](macro_class_spec.md) |
| animation、transition、presentation、reduced motion | [`animation_spec.md`](animation_spec.md) |

実装状況は [`../status/README.md`](../status/README.md)、内部方式は [`../design/README.md`](../design/README.md) を参照する。
