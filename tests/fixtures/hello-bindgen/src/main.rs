#![allow(dead_code, non_camel_case_types, non_snake_case)]

use std::ffi::CString;

include!(concat!(env!("OUT_DIR"), "/bindings.rs"));

fn main() {
    let name = CString::new("world").unwrap();
    let size = unsafe { greeting_size(name.as_ptr()) };
    // The types came from the headers of the target, as the library uses them
    assert_eq!(std::mem::size_of::<greeting_ref>(), 2 * std::mem::size_of::<usize>());
    println!("Hello from bindgen, {size} bytes!");
}
