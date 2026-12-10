//! QuickJS and the renderer's recursion over deep trees need more than the 1 MiB stack
//! a wasm32 module gets by default (and there is no `stacker` on wasm32).
fn main() {
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        println!("cargo:rustc-link-arg-cdylib=-zstack-size={}", 16 << 20);
    }
}
