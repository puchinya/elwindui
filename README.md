<div align="center">

<img src="images/elwind_chan.png" alt="ElwindUIのマスコット" width="200">

# ElwindUI

**Rustでネイティブデスクトップアプリを作る、宣言的UIフレームワーク**

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
![Platform: macOS | Windows](https://img.shields.io/badge/platform-macOS%20%7C%20Windows-lightgrey.svg)
![Status: under development](https://img.shields.io/badge/status-under%20development-orange.svg)

</div>

ElwindUIは、Rustのソースの中に `view!` マクロで画面を宣言し、状態をview modelに分けて書くUIフレームワークです。
ボタンやテキスト入力などのコントロールは、macOSではAppKit、WindowsではWinUI 3のものを使います。

> [!WARNING]
> 開発中のバージョン（0.1.0）です。APIは予告なく変わることがあります。crates.ioにはまだ公開していません。

## 特徴

- **宣言的なDSL**: 画面をRustのコードの中に書けます。`if`、`match`、`for` で表示を切り替えられます。
- **データバインディング**: view modelの値が変わると、それを使う表示が更新されます。双方向バインディングにも対応しています。
- **ネイティブコントロール**: 各OSの標準コントロールと、独自に描画する図形や画像を同じ画面に並べられます。
- **テーマ**: ライト/ダークの切り替えや、アプリ独自のテーマを定義できます。
- **デスクトップ向けの機能**: メニュー、コンテキストメニュー、ファイルダイアログ、システムトレイ、ドッキングを備えています。
- **アニメーション**: 値の変化や、表示の追加・削除をアニメーションにできます。

## 対応プラットフォーム

| OS | バックエンド | feature | 状態 |
|---|---|---|---|
| macOS | AppKit | `backend-appkit` | ✅ 主な対応先 |
| Windows | WinUI 3 | `backend-winui3` | 🚧 主要な機能は実装済み、開発中 |
| Linux | GTK4 | `backend-gtk4` | ⬜ 未実装（スタブのみ） |

機能ごとの対応状況は [docs/status](docs/status/README.md) にあります。

## はじめ方

### 必要なもの

- Rust 2024 editionに対応したstableツールチェイン
- macOS: Xcode Command Line Tools
- Windows: MSVCツールチェインと.NET SDK。最初に、アプリが依存しているElwindUIのチェックアウトで `tools/restore-winui3.ps1` を実行してWinUI 3のパッケージを取得します。

### インストール

`Cargo.toml` に依存を追加します。対象OSのfeatureは必須です。ほかのOSのfeatureを一緒に指定しても問題ありません。

```toml
[dependencies]
elwindui = { git = "https://github.com/puchinya/elwindui", features = ["backend-appkit", "backend-winui3"] }
```

### 最小のアプリ

ボタンを押すと数が増えるカウンターです。

```rust
// src/main.rs
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui::ui::WindowExt;

#[elwindui::viewmodel]
mod counter_vm {
    pub struct Counter {
        #[observable(default = 0i32)]
        count: i32,
    }

    impl Counter {
        fn increment(&self) {
            count = count + 1;
        }
    }
}

#[elwindui::component(inherits Window)]
struct MainWindow {
    #[bindable]
    vm: std::rc::Rc<Counter>,

    body: view! {
        title: "Counter"
        width: 320.0
        height: 200.0
        content: VerticalLayout {
            margin: 16.0
            spacing: 8.0
            TextBlock { text: format!("Count: {}", vm.count) }
            Button { text: "Add", on_click: vm.increment }
        }
    }
}

#[elwindui::component]
impl MainWindow {}

#[elwindui::main]
fn main() {
    let vm = Counter::new();
    let window = elwindui::new!(MainWindow(vm: vm));
    window.show();
}
```

```bash
cargo run
```

## サンプル

リポジトリをクローンして、`cargo run -p <名前>` で実行できます。

```bash
git clone https://github.com/puchinya/elwindui.git
cd elwindui
cargo run -p controls-demo
```

| 名前 | 内容 |
|---|---|
| [`controls-demo`](examples/controls-demo) | 標準コントロールの一覧 |
| [`notepad`](examples/notepad) | タブ付きのテキストエディタ |
| [`theme-demo`](examples/theme-demo) | テーマの定義と切り替え |
| [`animation-demo`](examples/animation-demo) | アニメーションとトランジション |
| [`graphics-demo`](examples/graphics-demo) | 図形、ブラシ、画像の描画 |
| [`docking-demo`](examples/docking-demo) | ドッキングレイアウト |
| [`tray-demo`](examples/tray-demo) | システムトレイ |

ほかのサンプルは [examples](examples) にあります。

## ドキュメント

| 内容 | 場所 |
|---|---|
| DSL、コントロール、APIの仕様 | [docs/specs](docs/specs/README.md) |
| 内部設計 | [docs/design](docs/design/README.md) |
| 実装状況 | [docs/status](docs/status/README.md) |
| AIエージェント向けのアプリ開発skill（英語） | [skills/elwindui](skills/elwindui/SKILL.md) |

skillは、アプリのリポジトリの `.claude/skills/elwindui/`（Claude Code）または `.agents/skills/elwindui/`（Codex）へ、ディレクトリごとコピーして使います。

## コントリビュート

不具合の報告や提案は [Issues](https://github.com/puchinya/elwindui/issues) へお寄せください。
変更はIssueで内容を決めてからPull Requestを作成します。開発の規則は [AGENTS.md](AGENTS.md)、検証の手順は [docs/agents/testing.md](docs/agents/testing.md) にあります。

## ライセンス

[MIT License](LICENSE)
