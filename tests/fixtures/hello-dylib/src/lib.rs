#![allow(non_snake_case, unsafe_op_in_unsafe_fn)]

use std::ffi::c_char;

extern "C" {
    fn greeting_length(name: *const c_char) -> u32;
}

/// The length of the greeting for `name`, in bytes
///
/// # Safety
///
/// `name` has to point to a string that ends with a null byte.
#[no_mangle]
pub unsafe extern "C" fn greeting(name: *const c_char) -> u32 {
    unsafe { greeting_length(name) }
}
