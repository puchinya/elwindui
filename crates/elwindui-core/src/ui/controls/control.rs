//! `elwindui::ui::Control` — the templated-control base, and its local text-style storage.

use super::control_template::ControlTemplateProvider;
use super::*;
use std::cell::OnceCell;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TemplateApplyState {
    Unapplied,
    Applying,
    Applied,
    Failed,
}

struct TemplateApplyGuard<'a> {
    state: &'a Cell<TemplateApplyState>,
    committed: bool,
}

impl Drop for TemplateApplyGuard<'_> {
    fn drop(&mut self) {
        if !self.committed {
            self.state.set(TemplateApplyState::Failed);
        }
    }
}

/// A composable, templated component base (WinUI3's `Control`). `Control` has no public collection
/// content slot: its visual presentation is owned by the private template-root path. A component
/// declaring `template: template_view!(|alias: Self| { ... })` supplies one typed default visual root, which is
/// attached through that path; caller content remains independent and collection content belongs
/// to `Layout`, while a single logical content slot belongs to `ContentControl`. `padding` shrinks the area its visual root is arranged into, the
/// `Control`-level analog of `margin` on an individual element.
///
/// Scope note: this is intentionally minimal for now — `content_horizontal_alignment`/
/// `content_vertical_alignment` are stored but not yet consulted by `arrange_override` (each
/// child's *own* `horizontal_alignment`/`vertical_alignment`, applied generically by `arrange`
/// below, already governs its placement within the padded content area).
/// `Control`'s own class trait (docs/design/runtime/ui_tree_design.md) — exposes the fields a
/// DSL-level subclass composed via `base: Control` (e.g. `elwindui::ui::ContentControl`,
/// `elwindui-core::ui`) delegates to.
#[elwindui_macros::class(inherits = crate::ui::UIElement, capabilities(template_properties))]
#[text_style]
#[content(visual_root)]
#[prop(padding: Option<f32>)]
#[prop(visual_root: std::rc::Rc<dyn crate::ui::UIElementExt>)]
pub struct Control {
    pub padding: Cell<f32>,
    pub content_horizontal_alignment: Cell<HorizontalAlignment>,
    pub content_vertical_alignment: Cell<VerticalAlignment>,
    template_root: RefCell<Option<Rc<dyn UIElementExt>>>,
    template_provider: OnceCell<ControlTemplateProvider>,
    template_apply_state: Cell<TemplateApplyState>,
    /// `Control`-level font/foreground properties (指示書 §10: "Control派生型からも、基底の
    /// フォントプロパティをDSLで直接指定できること") — inherited by any Visual descendant via
    /// [`TextStyleOwner`], regardless of whether the elements in between are themselves owners.
    pub text_style: crate::graphics::TextStyleStorage,
}

#[elwindui_macros::class]
impl Control {
    /// Applies this control's typed template exactly once.
    ///
    /// Returns `true` only when the first application succeeds.  The method returns `false` when
    /// the control is not mounted, has no generated provider, is already applying/applied, or has
    /// entered the terminal failed state.  A pre-commit panic leaves the control failed; a panic
    /// from [`on_apply_template`](Self::on_apply_template) occurs after the root is committed and
    /// leaves the control applied.
    #[overrides]
    fn apply_template(&self) -> bool {
        let Some(_environment) = self.environment_context() else {
            return false;
        };

        match self.template_apply_state.get() {
            TemplateApplyState::Unapplied => {}
            TemplateApplyState::Applying
            | TemplateApplyState::Applied
            | TemplateApplyState::Failed => return false,
        }

        let Some(provider) = self.template_provider.get() else {
            return false;
        };

        self.template_apply_state.set(TemplateApplyState::Applying);
        let mut guard = TemplateApplyGuard {
            state: &self.template_apply_state,
            committed: false,
        };

        provider.prepare();
        let root = provider.build(
            self.environment_context()
                .expect("mounted Control lost its Environment during template application"),
        );
        match catch_unwind(AssertUnwindSafe(|| self.__set_template_root(root.clone()))) {
            Ok(()) => {}
            Err(payload) => {
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    self.__rollback_failed_template_root(&root);
                }));
                resume_unwind(payload);
            }
        }
        self.template_apply_state.set(TemplateApplyState::Applied);
        guard.committed = true;
        provider.on_applied();
        true
    }

    /// Installs the generated typed provider without realizing its template.
    #[doc(hidden)]
    fn __set_control_template_provider(&self, provider: ControlTemplateProvider) {
        if self.template_provider.set(provider).is_err() {
            panic!("ControlTemplate provider was installed more than once");
        }
    }

    /// Called once after a successful template root installation and descendant mount.
    #[overridable]
    fn on_apply_template(&self) {}

    #[overrides]
    fn measure_override(&self, available: Size) -> Size {
        let inner = self
            .visual_children()
            .iter()
            .fold(Size::default(), |acc, c| {
                c.measure(available);
                let s = c.measured_size().unwrap_or_default();
                Size {
                    width: acc.width.max(s.width),
                    height: acc.height.max(s.height),
                }
            });
        grow_by_margin(inner, self.padding.get())
    }
    #[overrides]
    fn arrange_override(&self, final_size: Size) -> Size {
        let full = Rect {
            x: 0.0,
            y: 0.0,
            width: final_size.width,
            height: final_size.height,
        };
        let content_area = shrink_rect_by_margin(full, self.padding.get());
        for child in self.visual_children().iter() {
            child.arrange(content_area);
        }
        final_size
    }
    fn padding(&self) -> f32 {
        self.padding.get()
    }
    fn content_horizontal_alignment(&self) -> HorizontalAlignment {
        self.content_horizontal_alignment.get()
    }
    fn content_vertical_alignment(&self) -> VerticalAlignment {
        self.content_vertical_alignment.get()
    }
    /// `Control`/`ContentControl` have no `Background`/`Fill` concept either — see
    /// `Layout::hit_test_content`'s own doc comment for the identical rationale.
    #[overrides]
    fn hit_test_content(&self) -> bool {
        false
    }
    #[overrides]
    fn as_text_style_owner(&self) -> Option<&dyn TextStyleOwner> {
        Some(self)
    }
    fn set_padding(&self, padding: f32) {
        self.padding.set(padding);
        self.invalidate_measure();
    }
    /// Installs the authored visual root through the same private template-root ownership path
    /// used by selected [`ControlTemplate`](crate::ui::ControlTemplate) presentations. This is an
    /// internal scalar content-property surface for DSL/codegen lowering, not a second root store
    /// or a public generic child collection.
    #[doc(hidden)]
    fn set_visual_root(&self, root: Rc<dyn UIElementExt>) {
        self.__set_template_root(root);
    }
    fn set_content_horizontal_alignment(&self, alignment: HorizontalAlignment) {
        self.content_horizontal_alignment.set(alignment);
        self.invalidate_arrange();
    }
    fn set_content_vertical_alignment(&self, alignment: VerticalAlignment) {
        self.content_vertical_alignment.set(alignment);
        self.invalidate_arrange();
    }
    /// Lets `ContentControl` descendants detach direct content before a template root is built.
    #[doc(hidden)]
    #[overridable]
    fn __prepare_template_presentation(&self) {}
    /// Returns the selected template root, if this control is template-enabled and mounted.
    #[doc(hidden)]
    fn __template_root(&self) -> Option<Rc<dyn UIElementExt>> {
        self.template_root.borrow().clone()
    }
    /// Exposes only logical/projected content from a private template to Core accessibility
    /// traversal. Template chrome remains a rendering detail under Automatic; `Contain` uses the
    /// ordinary Visual children path so controls may intentionally publish their child structure.
    #[overrides]
    fn __accessibility_template_children(&self) -> Option<Vec<Rc<dyn UIElementExt>>> {
        let owner = self.as_ui_element().visual_collection.owner_rc()?;
        let root = self.__template_root()?;
        Some(crate::accessibility::template_accessibility_children(
            &owner, &root,
        ))
    }
    /// Replaces the Visual template root without adding it to the logical tree.
    ///
    /// A replaced root is torn down like the content a dynamic region removed (Issue #360): it is
    /// unmounted, except a template `let` element, which is only detached and stays owned by the
    /// templated control.
    #[doc(hidden)]
    fn __set_template_root(&self, root: Rc<dyn UIElementExt>) {
        let old = self.template_root.borrow_mut().take();
        if let Some(old) = old {
            if Rc::ptr_eq(&old, &root) {
                *self.template_root.borrow_mut() = Some(old);
                return;
            }
            self.as_ui_element().visual_collection.remove(&old);
            crate::ui::unmount_region_subtree(&old);
        }
        self.as_ui_element().visual_collection.add(root.clone());
        *self.template_root.borrow_mut() = Some(root);
        self.invalidate_measure();
    }
    /// Restores the Visual-tree invariants after a template root failed while being attached.
    ///
    /// `UIElementVisualCollection::add` installs the parent edge and stores the child before it
    /// runs deferred mount hooks, so a hook panic can leave either a stored child or only a stale
    /// parent edge. This helper is deliberately scoped to the Control template transaction; the
    /// collection's global panic semantics remain unchanged.
    fn __rollback_failed_template_root(&self, failed_root: &Rc<dyn UIElementExt>) {
        let owner = self.as_ui_element().visual_collection.owner_rc();
        let is_self_parent = || {
            failed_root
                .visual_parent()
                .as_ref()
                .zip(owner.as_ref())
                .is_some_and(|(parent, owner)| Rc::ptr_eq(parent, owner))
        };
        let is_visual_child = || {
            self.visual_children()
                .iter()
                .any(|child| Rc::ptr_eq(child, failed_root))
        };

        if is_visual_child() || is_self_parent() {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                crate::ui::unmount_subtree(failed_root);
            }));
        }
        if is_visual_child() {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                self.as_ui_element().visual_collection.remove(failed_root);
            }));
        }
        if !is_visual_child() && is_self_parent() {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                *failed_root.as_ui_element().visual_parent.borrow_mut() = None;
            }));
        }
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let should_clear = self
                .template_root
                .borrow()
                .as_ref()
                .is_some_and(|root| Rc::ptr_eq(root, failed_root));
            if should_clear {
                self.template_root.borrow_mut().take();
            }
        }));
    }
    fn construct() -> Self {
        Self {
            base: UIElement::construct(),
            padding: Cell::new(0.0),
            content_horizontal_alignment: Cell::new(HorizontalAlignment::Stretch),
            content_vertical_alignment: Cell::new(VerticalAlignment::Stretch),
            template_root: RefCell::new(None),
            template_provider: OnceCell::new(),
            template_apply_state: Cell::new(TemplateApplyState::Unapplied),
            text_style: crate::graphics::TextStyleStorage::new(),
        }
    }
}

impl TextStyleOwner for Control {
    fn text_style_storage(&self) -> &crate::graphics::TextStyleStorage {
        &self.text_style
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testsupport::*;

    #[test]
    fn control_padding_shrinks_the_slot_its_children_are_arranged_into() {
        let control = ContentControl::new();
        control.set_padding(10.0);
        control.set_content(native("a", size(10.0, 20.0)));
        let tree: Rc<dyn UIElementExt> = control;
        let (natives, _) = split(layout_tree::<FakeHandle>(&tree, size(100.0, 100.0)));
        assert_eq!(
            natives[0].1,
            Rect {
                x: 10.0,
                y: 10.0,
                width: 80.0,
                height: 80.0
            }
        );
    }

    #[test]
    fn template_root_replacement_is_visual_only_and_invalidates_measure() {
        let control = Control::new();
        let owner: Rc<dyn UIElementExt> = control.clone();
        let first = TextBlock::new();
        let first_node: Rc<dyn UIElementExt> = first.clone();

        control.measure(Size {
            width: 100.0,
            height: 100.0,
        });
        assert!(control.measured_size().is_some());
        control.__set_template_root(first_node.clone());
        assert!(control.measured_size().is_none());
        assert!(first.as_ui_element().parent.borrow().is_none());
        assert!(
            first
                .visual_parent()
                .is_some_and(|parent| Rc::ptr_eq(&parent, &owner))
        );

        let second = TextBlock::new();
        let second_node: Rc<dyn UIElementExt> = second.clone();
        control.__set_template_root(second_node.clone());
        assert!(first.visual_parent().is_none());
        assert!(second.as_ui_element().parent.borrow().is_none());
        assert_eq!(control.visual_children().len(), 1);
        assert!(Rc::ptr_eq(
            &control.__template_root().expect("template root"),
            &second_node
        ));

        control.__set_template_root(second_node);
        assert_eq!(control.visual_children().len(), 1);
    }

    #[test]
    fn template_root_parent_links_do_not_form_a_strong_cycle() {
        let control = Control::new();
        let root = TextBlock::new();
        let weak_root = Rc::downgrade(&root);
        control.__set_template_root(root.clone());
        drop(root);
        drop(control);
        assert!(weak_root.upgrade().is_none());
    }
}
