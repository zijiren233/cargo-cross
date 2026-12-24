fn main() {
    println!("cargo:rerun-if-changed=src/greeting.c");
    cc::Build::new().file("src/greeting.c").compile("greeting");
}
