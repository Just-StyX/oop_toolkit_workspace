mod models {
    use oop_toolkit::prelude::*;
    #[class]
    pub struct Secret { pub code: u32 }
}
fn main() {
    let s = models::Secret::new(42);
    let _ = s.code; // Must fail: field `code` is private
}
