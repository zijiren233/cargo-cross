use std::env;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=src/greeting.c");
    println!("cargo:rerun-if-changed=src/table.c");
    println!("cargo:rerun-if-changed=src/table.h");
    println!("cargo:rerun-if-changed=src/CMakeLists.txt");

    // A library built for the target with the cc crate, laid out as a prefix
    // and handed to CMake as a dependency: the way libz-sys hands its zlib to
    // the CMake build of librdkafka. The cmake crate names the prefix in
    // CMAKE_PREFIX_PATH, a list of paths in the form of the host, which the
    // search of CMake has to follow out of the sysroot
    let prefix = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    cc::Build::new()
        .file("src/table.c")
        .include("src")
        .out_dir(prefix.join("lib"))
        .compile("table");
    std::fs::create_dir_all(prefix.join("include")).unwrap();
    std::fs::copy("src/table.h", prefix.join("include/table.h")).unwrap();

    let mut config = cmake::Config::new("src");
    env::set_var("DEP_TABLE_ROOT", &prefix);
    config.register_dep("table");
    let dst = config.build();
    println!("cargo:rustc-link-search=native={}", dst.join("lib").display());
    println!("cargo:rustc-link-lib=static=greeting");
    // The greeting needs the table, and the linker of GNU resolves a static
    // library by what came before it on the command line: the table is named
    // again behind the greeting
    println!("cargo:rustc-link-lib=static=table");
}
