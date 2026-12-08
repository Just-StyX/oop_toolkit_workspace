use oop_toolkit::prelude::*;
#[class]
pub struct User { #[readonly] pub id: u64 }
fn main() {
    let mut u = User::new(1);
    u.set_id(2); // Must fail: no method named `set_id`
}
