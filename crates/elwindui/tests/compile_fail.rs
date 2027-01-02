//! Issue #166 compile-fail fixtures (`tests/ui/*.rs`), checked against their exact rustc output.

#[test]
fn ancestor_state_is_not_inherited_by_a_derived_view() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/inherited_state_not_inherited.rs");
}

#[test]
fn explicit_base_hook_over_a_generated_base_is_rejected() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/explicit_base_hook_over_generated_base.rs");
}

#[test]
fn class_backed_components_without_a_public_constructor_reject_new() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/class_backed_unconstructible.rs");
}

#[test]
fn class_backed_construct_misuse_is_rejected() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/class_backed_construct_rules.rs");
}

#[test]
fn class_backed_and_declarative_shapes_are_never_mixed() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/class_backed_shape_mixing.rs");
}

#[test]
fn new_of_an_unknown_local_type_is_rejected() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/new_unknown_local_type.rs");
}

#[test]
fn invalid_class_capability_declarations_are_rejected() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/class_capability_args.rs");
}

#[test]
fn removed_class_modes_are_rejected_by_name() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/removed_class_modes.rs");
}

#[test]
fn observable_owner_path_rules_are_enforced() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/owner_path_rules.rs");
    cases.compile_fail("tests/ui/owner_path_non_store.rs");
}

#[test]
fn what_a_for_row_cannot_hold_is_rejected() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/for_body_region.rs");
    cases.compile_fail("tests/ui/dsl_struct_shape.rs");
}

#[test]
fn native_tab_view_add_and_close_surface_is_removed() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/native_tab_view_add_close_removed.rs");
}

#[test]
fn appearance_theme_field_rejects_a_wrong_value_type() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/appearance_wrong_value_type.rs");
}

#[test]
fn a_generated_accessor_shadowing_an_inherited_method_is_rejected() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/accessor_shadows_inherited_method.rs");
}

#[test]
fn a_template_less_control_over_a_non_inheritable_default_template_is_rejected() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/template_less_over_opaque_base.rs");
}

#[test]
fn unsupported_inherited_unresolved_properties_are_rejected() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/inherited_unresolved_property_errors.rs");
}

#[test]
fn shortcut_on_an_event_with_arguments_is_rejected() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/shortcut_on_event_with_arguments.rs");
}

#[test]
fn a_view_root_rejects_an_unsettled_value_for_a_fixed_param() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/ancestor_fixed_param_changing_value.rs");
    cases.compile_fail("tests/ui/root_fixed_param_unsettled_value.rs");
}

#[test]
fn new_names_the_wrong_input_of_a_derived_component() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/new_inherited_inputs.rs");
}

#[test]
fn a_binding_of_an_inherited_name_is_rejected() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/binding_shadows_inherited.rs");
}

#[test]
fn a_condition_whose_inputs_are_unknown_is_rejected() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/condition_unknown_inputs.rs");
}

/// Issue #468.
#[test]
fn computed_rules_are_reported() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/computed_rules.rs");
}

#[test]
fn view_expression_limits_are_reported() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/view_expression_limits.rs");
}

#[test]
fn constraints_that_mean_nothing_are_rejected() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/dsl_constraints.rs");
}

#[test]
fn literals_that_are_wrong_are_rejected() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/dsl_literal_values.rs");
}

#[test]
fn misused_enum_labels_are_rejected() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/dsl_enum_labels.rs");
}

#[test]
fn content_written_by_name_and_nested_is_rejected() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/content_written_twice.rs");
    cases.compile_fail("tests/ui/content_written_twice_local.rs");
}

#[test]
fn inherits_path_that_leads_to_no_base() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/inherits_path_rules.rs");
    cases.compile_fail("tests/ui/inherits_relative_path.rs");
}
