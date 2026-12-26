use std::ffi::CString;
use std::os::raw::c_char;

extern "C" {
    fn greeting_length(name: *const c_char) -> u32;
}

fn main() {
    let name = CString::new("world").unwrap();
    let length = unsafe { greeting_length(name.as_ptr()) };
    println!("Hello, {length} bytes!");
    if length != 5 {
        std::process::exit(1);
    }
}
