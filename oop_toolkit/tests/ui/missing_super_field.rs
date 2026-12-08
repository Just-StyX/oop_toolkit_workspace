use oop_toolkit::prelude::*;
#[class]
pub struct Base { pub x: i32 }

#[extends(Base)]
#[class]
pub struct BrokenChild { pub y: i32 } // Missing #[super_field]
fn main() {}
