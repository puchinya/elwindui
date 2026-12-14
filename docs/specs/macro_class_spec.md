# `#[elwindui_macros::class]` Specification

## 1. Scope

本仕様は `#[class]` を利用する側から観測できるclass形態、継承、生成API、override、construction、compile-time diagnosticsを定義する。macro expansionの内部方式は [`../design/tools/class_macro_design.md`](../design/tools/class_macro_design.md) を参照する。

## 2. Class forms

`#[class]` は次の形態を公開する。

| Form | Declaration | Meaning |
|---|---|---|
| ordinary class | paired `struct` and inherent `impl` | storageと公開extension surfaceを持つclass |
| root class | ordinary class without an ancestor | hierarchyのroot |
| abstract class | non-instantiable class declaration | descendantの共通contractを定義 |

同じclass名に必要な宣言が複数ある形態では、macroがそれらを一つのclass contractとして検証する。

**削除済み(Issue #313)**: `trait_only`・`struct_only`・`no_ancestor_forward`(および`#[component]`の`abi_props`)は削除された。これらを指定するとcompile-time errorになり、そのerrorは指定されたmode名を示す。`trait`項目に`#[class]`/`#[component]`を付けてもcompile-time errorになる。native builtinはCoreの単一concrete Componentとbackend Peerで構成され、公開型(`elwindui::ui::Button`など)、`view!`/`new!`、`inherits`による継承、`#[overrides]`は互換のまま維持される。backendの具象型(`elwindui::backend::Button`など)を直接名指しするコードと、利用者自身が書いた`trait_only`/`struct_only` classは移行対象外で、互換を保証しない。内部設計は[`native_peer_design.md`](../design/runtime/native_peer_design.md)を参照する。

## 3. Class arguments

- `inherits = Path` は一つの直接ancestorを指定する。
- `implements(...)` は追加interface contractを指定する。
- `supertrait(...)` は生成されるextension traitの公開supertrait制約を指定する。
- root/abstract/sealedに関する指定は互いに矛盾しない組み合わせでなければならない。
- `capabilities(name, ...)` はclassが宣言するcompile-time capabilityを指定する。現在定義されているcapabilityは
  `template_properties`だけで、生成componentの`TemplateProperty`/`WritableTemplateProperty` bridgeを
  そのclassとdescendantへ許可する([`control_template_spec.md`](control_template_spec.md) §2.2)。
  capabilityは宣言したclassから`inherits` chainを通じて継承され、class名では判定しない。未知のcapability名、
  同じcapabilityの重複、`capabilities(..)`の重複指定、空の`capabilities()`はcompile-time errorとなる。
- class、ancestor、interfaceはmacro expansion地点から解決可能なpathで指定する。

不明なargument、重複した単一値argument、矛盾するclass formはcompile-time errorとなる。

## 4. Generated public API

ordinary/root classは、classの公開操作をdyn dispatch可能にするextension traitと、そのclass storageへのaccess pathを生成する。ancestorの公開操作はdescendant handleから利用できる。

生成名はmacroのpublic contractの一部であり、利用側crateやmoduleを跨いでも同じclass chainとして解決されなければならない。

## 5. Methods and override semantics

- override可能な基底methodは `#[overridable]` として宣言する。
- descendant実装は `#[overrides]` を付け、同じ公開signatureでancestor slotを置き換える。
- sealed method/classはその地点より下でoverrideできない。
- override dispatchは最も具体的な実装を選び、明示的なancestor forwardingは次の実装へ委譲する。
- ordinary inherent methodでoverride chainへ参加しないものは通常のRust methodとして扱う。

`#[overridable]` / `#[overrides]` methodは `&self` receiverとmacroが対応するplain argumentを使う。generic、`where`、`async`、`unsafe`、trait `impl`等の非対応形はcompile-time errorとなる。

`#[elwindui::component]` の view component が companion `impl` に同じ属性を記述した場合も、
生成される `#[class]` impl へその metadata が渡される。したがって `Rc<dyn UIElementExt>`
からの通常の host dispatch は、この仕様の class-managed override chainを通り、component専用の
別vtableやmethod-nameごとの転送規則は存在しない。

override dispatchは任意のdescendant深さで成立し、ancestorの宣言crateとdescendantの宣言crateが異なっていても成立する。

root class の具象型は、trait method と同じ `as_ui_element(&self) -> &Self` を inherent method としても持つ。これにより、root class を直接 `inherits` する子孫が生成する `as_<root>()` は、宣言箇所で root の `..Ext` trait が scope になくても解決する(`UIElement` 以外の具象 root class、例: Core `Window`、Issue #313)。

## 6. Construction

- instantiable ordinary/root classは `construct` をconstructor inputの正本として宣言する。
- macroが公開 `new` を生成するため、同じclassでhand-written `new`を競合させてはならない。
- object identityとweak self handleは、`on_constructed`が呼ばれる時点で利用可能でなければならない。
- abstract classは直接構築できない。

required `construct`の欠落、競合する `new`、生成constructorと一致しない宣言はcompile-time errorとなる。

## 7. Inheritance and conversion

descendantは直接ancestorだけでなく完全なancestor chainの公開class contractを満たす。ancestor field/accessorの生成形は内部実装だが、次は公開上保証される。

- ancestor method/propertyがdescendant handleから利用できること;
- override dispatchがcrate/module境界で変化しないこと;
- sealed restrictionが境界を跨いでも維持されること;
- UIElement ancestorを持つclassだけがgeneric UIElement childとして変換可能であること。

## 8. Path and module requirements

macroが生成する公開itemは、宣言moduleの子moduleおよび別crateから通常のvisibility規則に従って利用できる。利用側は内部helper macroやregistryの存在を前提にしてはならない。

ancestor/interface pathが解決不能、必要なgenerated public itemがvisibility上利用不能、または異なるclass chainとして解釈される宣言はcompile-time errorとなる。

## 9. Diagnostics

macroは少なくとも次を宣言地点へ関連付けて診断する。

- unsupported target item or class form;
- missing/duplicate paired declaration;
- invalid or conflicting class arguments;
- unsupported method tag/signature;
- `#[overrides]` without a matching overridable ancestor;
- override of a sealed member;
- missing construction contract or conflicting constructor;
- unresolved/inaccessible ancestor or interface path.

rust-analyzer用shadow、token rewrite、registry、span propagationの実装は公開contractではない。
