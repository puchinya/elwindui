//! The runtime half of a lazy `for` region (Issue #416). In a content property declared
//! `#[content(.., lazy)]`, a `for` region does not build one element per item: it places a single
//! [`LazyItems`] in the host's children, and the host builds the items it shows.
//!
//! This is internal machinery shared by generated code and the framework's own controls, not a
//! public extension point.

use super::*;

/// One item's identity: the `Rc` of a `Vec<Rc<U>>` item. Holding it keeps the address unique, so
/// two identities taken at different times can be compared.
#[doc(hidden)]
#[derive(Clone)]
pub struct LazyItemIdentity {
    address: *const (),
    /// The `Rc` of the item.
    _item: Rc<dyn Any>,
}

impl PartialEq for LazyItemIdentity {
    fn eq(&self, other: &Self) -> bool {
        self.address == other.address
    }
}

/// The items of one evaluation of a lazy `for` region, together with the builder for one item.
#[doc(hidden)]
#[derive(Clone)]
pub struct LazyItemsSource {
    items: Rc<dyn LazySourceItems>,
    children_per_item: usize,
}

trait LazySourceItems {
    fn len(&self) -> usize;
    fn identity(&self, index: usize) -> Option<LazyItemIdentity>;
    fn position(&self, identity: &LazyItemIdentity) -> Option<usize>;
    fn build(&self, index: usize) -> Option<DynamicChild<dyn UIElementExt>>;
}

struct RcItems<U: ?Sized, F> {
    items: Vec<Rc<U>>,
    render: F,
}

impl<U: ?Sized + 'static, F: Fn(&Rc<U>) -> Option<DynamicChild<dyn UIElementExt>>> LazySourceItems
    for RcItems<U, F>
{
    fn len(&self) -> usize {
        self.items.len()
    }
    fn identity(&self, index: usize) -> Option<LazyItemIdentity> {
        let item = Rc::clone(self.items.get(index)?);
        Some(LazyItemIdentity {
            address: Rc::as_ptr(&item) as *const (),
            _item: Rc::new(item),
        })
    }
    fn position(&self, identity: &LazyItemIdentity) -> Option<usize> {
        self.items
            .iter()
            .position(|item| Rc::as_ptr(item) as *const () == identity.address)
    }
    fn build(&self, index: usize) -> Option<DynamicChild<dyn UIElementExt>> {
        (self.render)(self.items.get(index)?)
    }
}

struct PlainItems<U, F> {
    /// Shared, so that a row can keep its item.
    items: Vec<Rc<U>>,
    render: F,
}

impl<U, F: Fn(&Rc<U>) -> Option<DynamicChild<dyn UIElementExt>>> LazySourceItems
    for PlainItems<U, F>
{
    fn len(&self) -> usize {
        self.items.len()
    }
    fn identity(&self, _index: usize) -> Option<LazyItemIdentity> {
        None
    }
    fn position(&self, _identity: &LazyItemIdentity) -> Option<usize> {
        None
    }
    fn build(&self, index: usize) -> Option<DynamicChild<dyn UIElementExt>> {
        (self.render)(self.items.get(index)?)
    }
}

impl LazyItemsSource {
    /// Items with a stable `Rc` identity, which survives reordering and filtering.
    pub fn from_rc_items<U: ?Sized + 'static>(
        items: &[Rc<U>],
        children_per_item: usize,
        render: impl Fn(&Rc<U>) -> Option<DynamicChild<dyn UIElementExt>> + 'static,
    ) -> Self {
        Self {
            items: Rc::new(RcItems {
                items: items.to_vec(),
                render,
            }),
            children_per_item,
        }
    }

    /// Items without a stable identity: every evaluation of the region rebuilds them.
    pub fn from_items<U: 'static>(
        items: impl IntoIterator<Item = U>,
        children_per_item: usize,
        render: impl Fn(&Rc<U>) -> Option<DynamicChild<dyn UIElementExt>> + 'static,
    ) -> Self {
        Self {
            items: Rc::new(PlainItems {
                items: items.into_iter().map(Rc::new).collect(),
                render,
            }),
            children_per_item,
        }
    }

    /// Number of items.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether there are no items.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Number of elements each item builds.
    pub fn children_per_item(&self) -> usize {
        self.children_per_item
    }

    /// Identity of item `index`, or `None` when the items have none.
    pub fn identity(&self, index: usize) -> Option<LazyItemIdentity> {
        self.items.identity(index)
    }

    /// Index of the first item with `identity`.
    pub fn position(&self, identity: &LazyItemIdentity) -> Option<usize> {
        self.items.position(identity)
    }

    /// Builds item `index`. `None` when the index is out of range or the component that declared
    /// the region is gone.
    pub fn build(&self, index: usize) -> Option<DynamicChild<dyn UIElementExt>> {
        self.items.build(index)
    }

    /// Whether `self` and `other` are the same evaluation of the region.
    pub fn is_same(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.items, &other.items)
    }
}

/// Applies a generated `for` renderer to `item`. Passing the renderer through a bound lets its
/// parameter type be inferred, as it is for an eager host.
#[doc(hidden)]
pub fn render_lazy_item<U: ?Sized, R>(item: &U, render: impl FnOnce(&U) -> R) -> R {
    render(item)
}

/// The placeholder a lazy `for` region occupies in its host's children. It is never placed in the
/// Visual tree: the host replaces it with the items it builds from [`Self::source`].
#[elwindui_macros::class(inherits = crate::ui::UIElement, sealed)]
#[doc(hidden)]
pub struct LazyItems {
    source: RefCell<Option<LazyItemsSource>>,
    changed: RefCell<Option<Rc<dyn Fn()>>>,
}

#[elwindui_macros::class]
impl LazyItems {
    /// The items of the region's latest evaluation.
    #[inherent]
    pub fn source(&self) -> Option<LazyItemsSource> {
        self.source.borrow().clone()
    }

    /// Replaces the items and tells the host.
    #[inherent]
    pub fn set_source(&self, source: LazyItemsSource) {
        *self.source.borrow_mut() = Some(source);
        let changed = self.changed.borrow().clone();
        if let Some(changed) = changed {
            changed();
        }
    }

    /// Sets the host's notification for later [`Self::set_source`] calls.
    #[inherent]
    pub fn set_changed_handler(&self, changed: Option<Rc<dyn Fn()>>) {
        *self.changed.borrow_mut() = changed;
    }

    fn construct() -> Self {
        Self {
            base: UIElement::construct(),
            source: RefCell::new(None),
            changed: RefCell::new(None),
        }
    }
}

/// The [`LazyItems`] `child` is, or `None` for an ordinary element.
#[doc(hidden)]
pub fn as_lazy_items(child: &Rc<dyn UIElementExt>) -> Option<&LazyItems> {
    (**child).as_any().downcast_ref::<LazyItems>()
}
