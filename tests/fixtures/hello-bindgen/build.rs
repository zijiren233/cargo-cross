use std::env;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=src/greeting.h");
    println!("cargo:rerun-if-changed=src/greeting.c");
    let bindings = bindgen::Builder::default()
        .header("src/greeting.h")
        // Every header brings this type in for size_t; bindgen maps a long
        // double that is not 16 bytes wide to f64, and the layout test of the
        // type fails to compile on i686
        .blocklist_type("max_align_t")
        .generate()
        .expect("the bindings of greeting.h");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    bindings
        .write_to_file(out.join("bindings.rs"))
        .expect("the file of the bindings");
    cc::Build::new().file("src/greeting.c").compile("greeting");
}
