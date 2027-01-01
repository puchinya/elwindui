//! Issue #468: the functions of a viewmodel or a store read and assign fields by their bare names,
//! in every kind of assignment and in the macros of the standard library.
#![allow(dead_code)]

use std::fmt::Write as _;

#[elwindui::viewmodel]
mod counters {
    use super::*;

    pub struct Counter {
        #[observable(default = 1)]
        count: i32,
        #[observable(default = "a".to_string())]
        name: String,
        #[observable(default = vec![1, 2])]
        items: Vec<i32>,
        #[computed(expr = count * 2)]
        doubled: i32,
        // Declared before what it reads.
        #[computed(expr = last + 1)]
        after_last: i32,
        #[computed(expr = if matches!(items.last(), Some(last) if *last > 0) { items[items.len() - 1] } else { 0 })]
        last: i32,
    }

    impl Counter {
        fn assign(&self, by: i32) {
            count += by;
            count *= 2;
            count -= 1;
            name += "b";
        }

        fn twice(&self) -> i32 {
            count * 2
        }

        fn describe(&self, prefix: &str) -> String {
            let mut text = String::new();
            write!(text, "{prefix}{count}/{}", name).unwrap();
            assert!(count > 0, "{name}");
            assert_eq!(doubled, count * 2);
            println!("{text} {}", items.len());
            text
        }

        fn checked(&self, limit: i32) -> Result<i32, String> {
            if count > limit {
                return Err(format!("{count} > {limit}"));
            }
            Ok(dbg!(count))
        }

        fn shadow(&self) -> i32 {
            let count = 100;
            count + 1
        }

        fn is_large(&self) -> bool {
            matches!(count, large if large > 10)
        }
    }
}

#[elwindui::store]
mod totals {
    pub struct Totals {
        #[observable(default = 0)]
        sum: i64,
    }

    impl Totals {
        fn add(&self, value: i64) -> i64 {
            sum += value;
            sum
        }
    }
}

#[test]
fn functions_assign_return_and_use_the_standard_macros() {
    let counter = Counter::new();
    assert_eq!((counter.last(), counter.after_last()), (2, 3));
    counter.assign(2);
    assert_eq!((counter.count(), counter.doubled()), (5, 10));
    assert_eq!(counter.name(), "ab");
    assert_eq!(counter.twice(), 10);
    assert_eq!(counter.describe("> "), "> 5/ab");
    assert_eq!(counter.checked(9), Ok(5));
    assert_eq!(counter.checked(4), Err("5 > 4".to_string()));
    assert_eq!(counter.shadow(), 101);
    assert!(!counter.is_large());
    counter.set_items(Vec::new());
    assert_eq!((counter.last(), counter.after_last()), (0, 1));
}

#[test]
fn a_store_function_returns_its_value() {
    assert_eq!(Totals::instance().add(3), 3);
    assert_eq!(Totals::instance().add(4), 7);
}

#[test]
fn a_compound_assignment_notifies_the_field() {
    let counter = Counter::new();
    let notified = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = notified.clone();
    let _subscription = counter.subscribe_property_changed(move |property| {
        count.set(count.get() + i32::from(property == CounterProperty::count));
    });
    counter.assign(1);
    assert_eq!(notified.get(), 3);
}
