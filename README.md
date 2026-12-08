# oop_toolkit

Ergonomic object-oriented programming macros for Rust—providing automatic field encapsulation, constructors, getters/setters, invariant validation, composition-based inheritance, and polymorphic trait delegation.

## Installation

Add `oop_toolkit` to your `Cargo.toml`:

    [dependencies]
    oop_toolkit = "0.1.0"

## Features

- **`#[class]`**: Automatically makes struct fields private and generates `new`, `get_<field>`, `get_<field>_mut`, `set_<field>`, and fluent `with_<field>` methods (plus `is_<variant>` predicates on enums).
- **Field Modifiers**:
  - `#[readonly]` — Generates `get_<field>()` only (no setters).
  - `#[skip]` — Keeps field completely internal (included in `new`, no getters/setters).
  - `#[default = expr]` — Omits field from `new()` parameters and initializes it with `expr`.
  - `#[validate(cond, "msg")]` — Enforces invariants in `new()` and `set_<field>()`, returning `Result`.
- **`#[extends(Parent)]` + `#[super_field]`**: Implements `Deref`, `DerefMut`, and `AsRef` for single-inheritance method and state delegation.
- **`#[virtual_trait]` + `#[delegate(Trait)]`**: Automatically forwards trait implementations from parent to child structs, with support for `skip(...)`, `override_methods { ... }`, and `self.super_<trait>()`.

## Quick Example

    use oop_toolkit::prelude::*;

    #[virtual_trait]
    pub trait Greetable {
        fn greet(&self) -> String;

        fn welcome(&self) -> String {
            format!("Welcome! {}", self.greet())
        }
    }

    #[class]
    #[derive(Clone)]
    pub struct Person {
        #[readonly]
        pub id: u64,
        pub name: String,
        #[default = 18]
        #[validate(age >= 18, "Must be at least 18")]
        pub age: u16,
    }

    impl Greetable for Person {
        fn greet(&self) -> String {
            format!("Hello, {} (ID: {})", self.get_name(), self.get_id())
        }
    }

    #[extends(Person)]
    #[delegate(Greetable, skip(greet), override_methods {
        fn greet(&self) -> String {
            format!("{} — {} Dept", self.super_greetable().greet(), self.get_department())
        }
    })]
    #[class]
    pub struct Manager {
        #[super_field]
        base: Person,
        pub department: String,
    }

    fn main() {
        let p = Person::new(1, "Alice".into()).unwrap();
        let m = Manager::new(p, "Engineering".into());
        assert_eq!(m.welcome(), "Welcome! Hello, Alice (ID: 1) — Engineering Dept");
    }

## Publishing Checklist

When you are ready to publish to crates.io:

    # 1. Run full test suite (unit, integration, doctests, and trybuild UI snapshots)
    cargo test --workspace

    # 2. Dry-run packaging (publish oop_toolkit_macros first, then oop_toolkit)
    cargo publish -p oop_toolkit_macros --dry-run

