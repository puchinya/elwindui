//! The value constraints of a field: `#[range]`, `#[step]` and `#[length]`
//! (`docs/specs/dsl_spec.md` §6). The generated setters and constructors call these.

use std::fmt::Debug;

/// Whether `value` lies between `start` and `end`. A value that compares with nothing (`NaN`)
/// does not.
pub fn in_range<T: PartialOrd>(value: T, start: T, end: T, includes_end: bool) -> bool {
    start <= value && (value < end || (includes_end && value == end))
}

/// Whether `value` is a whole number of steps away from `start`.
pub fn on_integer_step(value: i128, start: i128, step: i128) -> bool {
    value.wrapping_sub(start).wrapping_rem(step) == 0
}

/// [`on_integer_step`] for a floating point type whose precision is `epsilon`. `0.1 + 0.2` is on
/// a step of `0.1`, though it is not the number written `0.3`.
pub fn on_float_step(value: f64, start: f64, step: f64, epsilon: f64) -> bool {
    let nearest = start + ((value - start) / step).round() * step;
    let magnitude = value.abs().max(start.abs()).max(step);
    (value - nearest).abs() <= epsilon * 64.0 * magnitude
}

/// Tells that an assignment was ignored because of `constraint`.
pub fn warn_ignored(component: &str, field: &str, value: &dyn Debug, constraint: &str) {
    eprintln!(
        "elwindui: ignored the assignment `{component}.{field} = {}`: the value must satisfy `{constraint}`",
        shown(value)
    );
}

/// Panics because a field has no earlier value to keep.
pub fn reject_initial(component: &str, field: &str, value: &dyn Debug, constraint: &str) -> ! {
    panic!(
        "`{component}.{field}` cannot start as `{}`: the value must satisfy `{constraint}`",
        shown(value)
    );
}

/// The value, shortened if it is a long text.
fn shown(value: &dyn Debug) -> String {
    const LONGEST: usize = 80;
    let text = format!("{value:?}");
    match text.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_end_of_a_range_belongs_to_it_only_when_written_so() {
        assert!(in_range(0, 0, 10, true) && in_range(10, 0, 10, true));
        assert!(!in_range(10, 0, 10, false) && in_range(9, 0, 10, false));
        assert!(!in_range(-1, 0, 10, true) && !in_range(11, 0, 10, true));
        assert!(!in_range(f64::NAN, 0.0, 1.0, true));
    }

    #[test]
    fn steps_count_from_the_start_of_the_range() {
        assert!(on_integer_step(-7, -10, 3) && !on_integer_step(0, -10, 3));
        assert!(on_integer_step(i128::MAX, i128::MIN, 1));
        assert!(on_float_step(0.1 + 0.2, 0.0, 0.1, f64::EPSILON));
        assert!(on_float_step(
            f64::from(0.7_f32),
            0.0,
            f64::from(0.1_f32),
            f64::from(f32::EPSILON)
        ));
        assert!(!on_float_step(0.25, 0.0, 0.1, f64::EPSILON));
        assert!(!on_float_step(0.300_001, 0.0, 0.1, f64::EPSILON));
    }

    #[test]
    fn a_long_value_is_shortened() {
        assert_eq!(shown(&5), "5");
        assert_eq!(shown(&"あ".repeat(200)).chars().count(), 81);
    }
}
