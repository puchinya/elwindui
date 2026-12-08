// Issue #370: a Theme field writing the built-in `appearance` key must use `Appearance`.

#[elwindui::theme]
struct WrongAppearanceTheme {
    #[theme(value = true)]
    appearance: bool,
}

fn main() {}
