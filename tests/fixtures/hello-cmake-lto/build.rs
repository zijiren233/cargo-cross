fn main() {
    println!("cargo:rerun-if-changed=src/greeting.cc");
    println!("cargo:rerun-if-changed=src/CMakeLists.txt");

    let dst = cmake::Config::new("src").build();
    println!("cargo:rustc-link-search=native={}", dst.join("lib").display());
    println!("cargo:rustc-link-lib=static=greeting");
}
