# Environment Keyのcrateをまたぐmacroの設計（Issue #129）

関連仕様: [`../../specs/theme_environment_spec.md`](../../specs/theme_environment_spec.md) §2、[`../../specs/dsl_spec.md`](../../specs/dsl_spec.md) §4/§5/§13 規則34/35。関連設計: [`class_macro_design.md`](class_macro_design.md) の「形状macroのprotocol」。この設計は、それをより小さな範囲で踏襲する。

## 問題

`#[environment(name)]`/`EnvironmentScope { name: value }` は、`name` を `component_frontend::same_crate_environment_keys()` に対して解決する。これは `(compiling_crate_key(), name)` をキーとする、プロセスローカルのregistryである。各crateのproc-macro展開は、それぞれ独立したコンパイラのプロセスであるため、このregistryからは、別のcrateが登録したKeyが見えない。このため、`#[elwindui::environment_key]` は、宣言したcrateからしか解決できなかった。

## 解決方法: Keyごとのmacroのexport

`environment_frontend::generate_environment_key_from_item_struct` は、既存のregistryへの登録と `EnvironmentKey` のimplに加えて、`#[macro_export] macro_rules! __elwindui_environment_key_{name}` を出力する。その唯一の展開は `$crate::#ident`（Keyの型自身のpath）である。`$crate` メタ変数を使うため、どこから呼び出しても、常に*宣言した*crateに解決される。`class_macro_design.md` の「ancestorへの転送」の節が、同じ理由で使うのと同じ技法である。

`#[class]` の `__elwindui_props_*!` と違い、これはKeyごとに1つの平坦なmacroであり、展開のarmは**1つ**である。`@verb` による振り分けも、ancestorの連鎖への転送もなく、したがって包括的なarmもない。Environment Keyにはancestorの連鎖がないためである（`#[class]` の転送は、subclassのmacroから、あるプロパティを実際に宣言したancestorまでたどるためにある。Keyは、ちょうど1つのmacroがちょうど1回宣言する）。

## DSLの構文と振り分け

`#[environment(name)]`/`EnvironmentScope { name: value }` は、2つの形式を受け付ける。

- **修飾なし**（`locale`）: 変更なし。同じcrateのregistryを通じて解決する。`validate.rs` の規則34/35が、解決できない名前を、仕様を参照する `compile_error!` でproc-macroの時点で拒否する。
- **修飾付き**（`some_crate::locale`）: crateをまたぐmacroを通じて解決する。早期の検証はない。proc-macroは、実際のコンパイルが走る前に、別のcrateが特定の名前のmacroをexportしているかを確認できないためである。このため、解決できない修飾付きの名前は、`compile_error!` ではなく、生成コードを実際にコンパイルしたときの、`rustc` 自身の「cannot find macro」のエラーとして現れる。これは、意図して受け入れた非対称性である（`dsl_spec.md` §13 規則34/35）。`#[class]` 自身の包括的な `compile_error!` も、検証するのはすでに解決済みのmacroの*内側*（既存のclassに対する、間違ったプロパティ名）だけであり、「このmacroがそもそも存在するか」は検証しない。ここにも同じ限界が当てはまる。

2つの形式は排他的であり、修飾なしから修飾付きへのfallbackはない。

`#[environment(..)]` の修飾付きの形式は、本物の `syn::Path` として解析する（`attr_frontend::split_environment_key_path`）。proc-macroの属性の解析であるため、任意の深さのpath（`some_crate::nested::locale`）を受け付け、最後のsegmentをKeyの登録済みの `name`、それより前のすべてをmacroの呼び出しの接頭辞とする。

一方、`EnvironmentScope { some_crate::locale: value }` の修飾付きの形式は、手書きのDSL parserにある、既存の添付プロパティの文法 `Owner::field: value`（`parser.rs`）を再利用する。`EnvironmentScope` の本体には専用の文法がなく（`plan_environment_scope` のdocコメント）、これだけのために作ると、`Owner::field` がすでに解析するものと重複するためである。このため、任意の深さを受け付ける `#[environment(..)]` の形式と違い、`::` は**ちょうど1つ**（crateまたは別名のsegment + キー名）に限られる。`validate.rs` の `check_attached_properties`（通常は `Owner::field` を、本物の `#[attached]` のフィールドと照合する）は、`EnvironmentScope` のelementについて、この一覧全体を読み飛ばす。ここでの `owner` はcrateのpathであり、componentや組み込みの型ではなく、（上記のとおり）いずれにせよ早期に検証*できる*ものがないためである。

## `macro_expanded_macro_exports_accessed_by_absolute_paths` を避ける

`#[class]` 自身の `__elwindui_inherit_*!`/`__elwindui_props_*!` の呼び出し箇所は、絶対pathによるmacroの呼び出しを生成コードへ直接埋め込み（`elwindui::core::#props_macro!(..)`）、そのために `#[allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]` を付ける。これは既定でdenyの、将来の非互換に関するlintである。macroが生成したコードが、（それ自体もmacroが生成したコードの中で定義された）`macro_export` 宣言の `macro_rules!` を絶対pathで参照すると発火する。Issue #129は、crateをまたぐ新しい仕組みが、同じallowに依存しないことを要求する。

方式を決める前に作った、独立した複数crateの再現コードで、素朴な等価の方式が、この既定でdenyのlintに実際に抵触し、`cargo build` をエラーにすることを確認した。素朴な方式では、`environment_key_type` が、`#[class]` のパターンにならって、`some_crate::__elwindui_environment_key_locale!()` を型の位置へ直接埋め込んでいた。対策は、macroを絶対pathで参照しないことである。代わりに、`environment_key_type`/`environment_key_type_by_name` は `(preamble, key_type)` を返す。

```rust
use some_crate::__elwindui_environment_key_locale;
type __ElwindEnvKeyAlias_locale = __elwindui_environment_key_locale!();
```

つまり、`use` によるimport（lintが対象とする旧来の絶対pathの解決ではなく、Rust 2018以降の通常のpathによるmacroのimport）の後に、**修飾なし**のmacroの呼び出しを置き、ローカルの `type` 項目として別名を付ける。呼び出し側は、`key_type` を使う（修飾がなくなり、`__ElwindEnvKeyAlias_locale` 型になった）箇所と同じローカルのblockで、その使用より前に `preamble` を埋め込む。これも同じ再現コードで確認した。`use` の後に修飾なしで呼ぶ形式は、lintなしでコンパイルできる。

`alias_seed`（ローカルの別名を一意にする接尾辞。通常はフィールド名、`EnvironmentScope` のoverrideでは `"{owner}_{field}"`）は、いくつかの呼び出し箇所が、複数のフィールドのpreambleを1つの共通の外側のscopeに集めるために存在する（`generate_component` の `default_let_stmts`、`emit_environment_scope_construction` の `sets`）。同じscopeの2つの修飾付きの参照が、同じローカルの `type` 別名で衝突してはならない。

## crateをまたぐ到達性

`__elwindui_macros_of_{Name}` のような、再exportのためのwrapper moduleは不要である（これを必要とする、`class_macro_design.md` の「ancestorへの転送」と対照的である。そちらでは、型自身の入れ子のmodule pathに合う、任意の `pub use module::*` の再exportの連鎖を通じて、classのprops macroへ到達できる必要がある）。Environment Keyのmacroは、常に `<crate-root-resolvable-prefix>::__elwindui_environment_key_{name}` として呼び出す。`#[macro_export]` のmacroは、`#[elwindui::environment_key]` のstruct自身がどのmoduleにあっても、常に*定義した*crateのrootに置かれる。このため、DSLに現れる修飾付きのpathは、そのcrateのrootに解決されればよく、struct自身の（入れ子かもしれない）moduleに解決される必要はない。

## テストの対象範囲

- `elwindui-codegen` の `environment_key_tests`（ソース文字列の検査）: 登録、同じcrateでの解決と拒否、`qualified_cross_crate_key_bypasses_the_same_crate_registry`（修飾付きの名前では規則34が発火しないことと、生成される形が、絶対pathの呼び出しではなく `use` + 別名の形式であることを示す）。
- `crates/elwindui-environment-key-fixture`: `pub` なKeyを1つ宣言する本物の2つ目のcrateであり、`crates/elwindui` へdev-dependencyの循環で戻す（Cargoが対応するパターンであり、dev-dependencyがlibraryのビルドに影響することはない）。`crates/elwindui/tests/environment_field_cross_crate.rs` と `environment_scope_cross_crate.rs` を支え、DSLの両方の形式を、実際の `rustc` でend-to-endに対象とする。
