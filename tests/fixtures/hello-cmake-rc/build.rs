fn main() {
    println!("cargo:rerun-if-changed=src/greeting.c");
    println!("cargo:rerun-if-changed=src/version.rc");
    println!("cargo:rerun-if-changed=src/CMakeLists.txt");

    let dst = cmake::Config::new("src").build();
    println!("cargo:rustc-link-search=native={}", dst.join("lib").display());
    println!("cargo:rustc-link-lib=static=greeting");

    // The linker takes the members of a static library by their symbols, and
    // a resource has none: the object of the resource goes to the linker
    // by itself, as CMake installed it
    let objects = std::fs::read_dir(dst.join("obj")).expect("the object of the resource");
    for object in objects.flatten() {
        println!("cargo:rustc-link-arg-bins={}", object.path().display());
    }
}
