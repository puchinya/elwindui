//! Issue #437: `#[computed]` fields follow the fields they depend on (docs/specs/dsl_spec.md §3,
//! §9), through chains of computed fields and through `format!` arguments, in view models, stores
//! and components.

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use std::cell::RefCell;
use std::rc::Rc;

#[elwindui::viewmodel]
mod chain_vm {
    pub struct ChainViewModel {
        #[observable(default = 0i32)]
        base: i32,

        // Declared before the fields it reads: neither construction nor updates may depend on the
        // declaration order.
        #[computed(expr = plus + doubled)]
        total: i32,

        #[computed(expr = base + 1)]
        plus: i32,

        #[computed(expr = plus * 2)]
        doubled: i32,

        #[async_computed(expr = ready(total))]
        total_later: i32,
    }
}

async fn ready(value: i32) -> Result<i32, String> {
    Ok(value)
}

struct InlineDispatcher;

impl elwindui::core::task::Dispatcher for InlineDispatcher {
    fn enqueue(&self, job: Box<dyn FnOnce() + Send + 'static>) {
        job();
    }
}

fn install_executor() {
    elwindui::core::task::set_current(elwindui::core::task::LocalExecutor::new(InlineDispatcher));
}

#[test]
fn a_viewmodel_computed_chain_follows_its_source() {
    install_executor();
    let vm = ChainViewModel::new();
    assert_eq!((vm.plus(), vm.doubled(), vm.total()), (1, 2, 3));

    vm.set_base(1);
    assert_eq!((vm.plus(), vm.doubled(), vm.total()), (2, 4, 6));
}

#[test]
fn each_computed_field_notifies_once_after_the_whole_chain_is_current() {
    install_executor();
    let vm = ChainViewModel::new();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let _subscription = vm.subscribe_property_changed({
        let vm = Rc::downgrade(&vm);
        let seen = seen.clone();
        move |property| {
            let vm = vm.upgrade().unwrap();
            assert_eq!((vm.plus(), vm.doubled(), vm.total()), (2, 4, 6));
            seen.borrow_mut().push(property);
        }
    });

    vm.set_base(1);
    assert_eq!(
        *seen.borrow(),
        [
            ChainViewModelProperty::plus,
            ChainViewModelProperty::doubled,
            ChainViewModelProperty::total,
            ChainViewModelProperty::total_later,
            ChainViewModelProperty::base,
        ]
    );
}

#[test]
fn an_async_computed_field_reruns_after_the_computed_field_it_reads() {
    use elwindui::core::reactive::AsyncComputed;

    install_executor();
    let vm = ChainViewModel::new();
    assert_eq!(vm.total_later(), AsyncComputed::Ready(3));
    vm.set_base(1);
    assert_eq!(vm.total_later(), AsyncComputed::Ready(6));
}

#[elwindui::store]
mod chain_store {
    pub struct ChainStore {
        #[observable(default = 0i32)]
        base: i32,

        #[computed(expr = base + 1)]
        plus: i32,

        #[computed(expr = plus * 2)]
        doubled: i32,

        #[computed(expr = format!("{doubled} of {}", base))]
        label: String,
    }
}

#[test]
fn a_store_computed_chain_follows_its_source() {
    let store = ChainStore::instance();
    store.set_base(1);
    assert_eq!((store.plus(), store.doubled()), (2, 4));
    assert_eq!(store.label(), "4 of 1");
}

#[elwindui::viewmodel]
mod format_vm {
    pub struct FormatViewModel {
        #[observable(default = 0i32)]
        count: i32,

        #[observable(default = String::from("items"))]
        unit: String,

        #[computed(expr = format!("{} items", count))]
        positional: String,

        #[computed(expr = format!("{count:>3} {unit}"))]
        inline: String,

        #[computed(expr = format!("{n} {count}", n = count + 1, count = unit.len()))]
        named: String,

        #[computed(expr = if count > 0 { format!("{}", format_args!("<{count}>")) } else { String::new() })]
        nested: String,

        #[computed(expr = vec![count, count + 1])]
        list: Vec<i32>,

        // The closure's own `count` hides the field.
        #[computed(expr = list.iter().map(|count| format!("{count}/{}", count)).collect::<Vec<_>>().join(","))]
        shadowed: String,

        #[computed(expr = { let unit = format!("[{unit}]"); format!("{unit}{unit}") })]
        shadowed_by_let: String,
    }
}

#[test]
fn a_viewmodel_computed_field_tracks_its_format_arguments() {
    let vm = FormatViewModel::new();
    assert_eq!(vm.positional(), "0 items");
    assert_eq!(vm.inline(), "  0 items");
    assert_eq!(vm.nested(), "");

    vm.set_count(7);
    assert_eq!(vm.positional(), "7 items");
    assert_eq!(vm.inline(), "  7 items");
    assert_eq!(vm.named(), "8 5");
    assert_eq!(vm.nested(), "<7>");
    assert_eq!(vm.list(), [7, 8]);
    assert_eq!(vm.shadowed(), "7/7,8/8");

    vm.set_unit("rows".to_string());
    assert_eq!(vm.inline(), "  7 rows");
    assert_eq!(vm.named(), "8 4");
    assert_eq!(vm.shadowed_by_let(), "[rows][rows]");
}

#[elwindui::component(inherits VerticalLayout)]
struct ChainView {
    #[prop(default = 0i32)]
    source: i32,

    #[computed(expr = source + 1)]
    plus: i32,

    #[computed(expr = plus * 2)]
    doubled: i32,

    #[computed(expr = format!("{doubled} of {}", source))]
    label: String,

    body: view! {
        #[id("text")]
        let text_block = TextBlock { text: label };
        text_block
    },
}

#[elwindui::component]
impl ChainView {}

#[test]
fn a_component_computed_chain_updates_its_view() {
    let view = ChainView::new();
    assert_eq!(view.text().text.borrow().as_str(), "2 of 0");

    view.set_source(1);
    assert_eq!((view.plus(), view.doubled()), (2, 4));
    assert_eq!(view.label(), "4 of 1");
    assert_eq!(view.text().text.borrow().as_str(), "4 of 1");
}

#[test]
fn a_component_computed_chain_follows_an_initial_value() {
    let view = elwindui::new!(ChainView(source: 4));
    assert_eq!((view.plus(), view.doubled()), (5, 10));
    assert_eq!(view.text().text.borrow().as_str(), "10 of 4");
}

/// A component with no `view!` is generated by a separate path.
#[elwindui::component]
struct ChainModel {
    #[prop(default = 0i32)]
    source: i32,

    #[computed(expr = source + 1)]
    plus: i32,

    #[computed(expr = plus * 2)]
    doubled: i32,

    #[computed(expr = format!("{doubled} of {}", source))]
    label: String,
}

#[elwindui::component]
impl ChainModel {}

#[test]
fn a_view_less_component_computed_chain_follows_its_source() {
    let model = ChainModel::new();
    assert_eq!(model.label(), "2 of 0");
    model.set_source(1);
    assert_eq!((model.plus(), model.doubled()), (2, 4));
    assert_eq!(model.label(), "4 of 1");
}
