use std::ffi::CString;
use std::os::raw::c_char;

extern "C" {
    fn greeting_length(name: *const c_char) -> u32;
}

fn main() {
    let exe = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    // The strings of the version information are stored as UTF-16
    let marker: Vec<u8> = "cargo-cross resource fixture"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let found = exe.windows(marker.len()).any(|window| window == marker);
    let name = CString::new("world").unwrap();
    let length = unsafe { greeting_length(name.as_ptr()) };
    println!("Hello, {length} bytes!");
    println!("The executable carries its version information: {found}");
    if !found {
        std::process::exit(1);
    }
}
