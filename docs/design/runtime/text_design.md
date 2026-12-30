# textの実装設計

関連仕様: [`../../specs/text_style_spec.md`](../../specs/text_style_spec.md)。

## 格納領域と解決

各 `#[text_style]` のclassは `TextStyleStorage` を所有する。その省略可能なローカルのフィールドが、未設定と明示的な値を区別する。解決は、visual parentの連鎖をたどり、プロパティを1つずつ独立に重ねて `ComputedTextStyle` を作る。計測と描画は、完全に解決した値だけを使う。

`TextStyleOwner` と `as_text_style_owner()` が、内部の参照の接合面を提供する。text styleの解決は、常に `InheritanceKind::Visual` を要求する。logicalな継承は、他の継承可能な関係のために引き続き利用できるが、textのcascadeを変えることはない。

## 変更の伝播

setterは、古いローカル値と新しいローカル値を比較する。計測に関わるプロパティが変わると、計測と描画を無効にし、foregroundが変わると、描画を無効にする。変わったプロパティを継承する子孫は、ancestorの値を先にコピーするのではなく、木を通じて無効にする。

Themeに基づくプロパティは、最後の同期に使ったThemeのrevisionを記録する。revisionが変わったとき、再び訪れるのは、Themeの値を参照するノードだけである。

## 計測の接合面

`TextBackend` は、backendに依存しない、計測の接合面である。AppKitはattributed stringの計測を使い、WinUI 3は計測用のXAMLのtext要素を使う。プラットフォームのbackendが登録されていないときのCoreのテストは、決定的なダミーのbackendが支える。

計測の入力は、文字、制約、`ComputedTextStyle` である。backendのadapterは、計測と描画に同じ変換を使わなければならない。

WinUI3は、プラットフォームの既定のstyle値を読むために、他の用途で変更しない専用のthreadローカルのXAML TextBlockを保つ。これは、要求ごとにプロパティを上書きする計測用のものとは別である。既定styleの解決は、毎回nativeのプロパティを読む。新しいnativeオブジェクトを構築することも、theme・言語の既定値を解決済みstyleのcacheに固定することもない。

`TextBlock` は、1つの文字、解決済みstyle、揃え、登録済みtext backendのgenerationの中で、利用可能なサイズの制約について、最大8個の計測済みサイズを保持する。ヒットした項目は、最も最近使った位置へ移る。9個目の制約を挿入すると、最も古い項目を追い出す。これにより、自然サイズと、解決済みのcellのサイズを交互に調べるGridの計測が、互いを追い出さずに、それぞれのfontの計測結果を再利用できる。文字、継承またはローカルのstyle、揃え、backendの置き換えは、ローカルの集合全体を消す。これまでにない制約は、それ自身のサイズの項目だけがミスになる。`UIElement::measure` は引き続き通常どおり動き、現在のdesired sizeを保存する。このcacheは、backendの決定的なfontの計測の繰り返しを避けるだけであり、arrangeや描画をcacheしない。

## native control

`TextBlock.text_wrapping` の既定値は `NoWrap` であり、計測cacheのキーに含まれる。textの計測と `RenderCommand::Text` は、同じ `TextWrapping` の値を運ぶ。既存のRenderContextのtextのhelperはNoWrapを保ち、折り返しを明示するhelperが、要求された値を渡す。WinUI3は、計測用と保持する描画用の両方のTextBlockにTextWrappingを設定する。AppKitは、対応する段落の改行modeと、CATextLayerの折り返しの設定を使う。Dockingの選択中のdocumentのcontentの見出しは、WrapとAutoの中央の行を明示的に使う。このため、ページの所有を置き換えずに、保持したtitleが、見出しを40pxの最小値より高くする。

native controlは、解決済みのfontとforegroundの値を、backendのadapterを通じて受け取る。`PlatformDefault` は、固定のfont familyや色を割り当てるのではなく、nativeのプロパティを解除する。

秘匿入力は、別のadapterの経路である。AppKitの `NSSecureTextField` は、システムのfont cascadeと、マスク文字の描画を保つ。任意のfamily、字間、italicのような、対応しない合成のために、通常のテキストフィールドに合わせる目的だけで、秘匿用のglyphのcascadeを置き換えてはならない。
