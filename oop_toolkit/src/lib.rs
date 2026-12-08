//! # oop_toolkit
//!
//! Object-oriented encapsulation, inheritance, and trait delegation macros for Rust.
//!
//! ## Quick Start
//! ```rust
//! use oop_toolkit::prelude::*;
//!
//! #[virtual_trait]
//! pub trait Greetable {
//!     fn greet(&self) -> String;
//! }
//!
//! #[class]
//! #[derive(Clone)]
//! pub struct Person {
//!     #[readonly]
//!     pub id: u64,
//!     pub name: String,
//!     #[default = 18]
//!     pub age: u16,
//! }
//!
//! impl Greetable for Person {
//!     fn greet(&self) -> String {
//!         format!("Hello, {} (ID: {})", self.get_name(), self.get_id())
//!     }
//! }
//!
//! #[extends(Person)]
//! #[delegate(Greetable, skip(greet), override_methods {
//!     fn greet(&self) -> String {
//!         format!("{} — {} Dept", self.super_greetable().greet(), self.get_department())
//!     }
//! })]
//! #[class]
//! pub struct Manager {
//!     #[super_field]
//!     base: Person,
//!     pub department: String,
//! }
//!
//! let p = Person::new(1, "Alice".into());
//! let m = Manager::new(p, "Engineering".into());
//! assert_eq!(m.greet(), "Hello, Alice (ID: 1) — Engineering Dept");
//! ```

pub use oop_toolkit_macros::{class, delegate, extends, virtual_trait};

#[doc(hidden)]
pub use oop_toolkit_macros::__filter_method;

pub mod prelude {
    pub use oop_toolkit_macros::{class, delegate, extends, virtual_trait};
}
