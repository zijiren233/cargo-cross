use std::env;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=src/greeting.h");
    println!("cargo:rerun-if-changed=src/greeting.c");
    let bindings = bindgen::Builder::default()
        .header("src/greeting.h")
        .generate()
        .expect("the bindings of greeting.h");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    bindings
        .write_to_file(out.join("bindings.rs"))
        .expect("the file of the bindings");
    cc::Build::new().file("src/greeting.c").compile("greeting");
}
