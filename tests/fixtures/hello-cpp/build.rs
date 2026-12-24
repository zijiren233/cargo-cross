fn main() {
    println!("cargo:rerun-if-changed=src/greeting.cpp");
    cc::Build::new().file("src/greeting.cpp").cpp(true).compile("greeting");
}
