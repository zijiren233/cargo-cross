//! The stack of the main thread. Windows gives it one megabyte, where the
//! other hosts give eight. The command line interface, with its commands and
//! their arguments, takes more than one in a build without optimization: the
//! binary overflowed its stack on its first run. The binary gets the stack of
//! the other hosts there.

use std::env;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=CARGO_CFG_TARGET_OS");
    println!("cargo:rerun-if-env-changed=CARGO_CFG_TARGET_ENV");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let flag = match env::var("CARGO_CFG_TARGET_ENV").as_deref() {
            Ok("msvc") => "/STACK:8388608",
            _ => "-Wl,--stack,8388608",
        };
        println!("cargo:rustc-link-arg-bins={flag}");
    }
}
