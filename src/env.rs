//! Environment variable management for cargo-cross

use std::collections::HashMap;
use std::ffi::OsString;
use std::fmt::Display;
use std::path::{Path, PathBuf};

use crate::config::{target_name_for_env, HostPlatform};
use crate::platform::to_cmake_path;

/// CMake toolchain configuration strategy
#[derive(Debug, Clone)]
pub enum CMakeToolchain {
    /// Generate a generic toolchain file from the configured cross environment
    Generic,
    /// Use a pre-existing toolchain file path
    Custom(PathBuf),
}

/// Cross-compilation environment
#[derive(Debug, Clone, Default)]
pub struct CrossEnv {
    /// Target C compiler
    pub cc: Option<String>,
    /// Target C++ compiler
    pub cxx: Option<String>,
    /// Target archiver
    pub ar: Option<String>,
    /// The archiver of CMake when it is not the one of the cc crate: a target
    /// of the MSVC ABI gets the command line of lib
    pub cmake_ar: Option<PathBuf>,
    /// Target ranlib, which the cmake crate, openssl-src and other build
    /// systems look up under this name, and which would be the one of the
    /// host otherwise
    pub ranlib: Option<String>,
    /// Target linker (for Cargo)
    pub linker: Option<String>,
    /// Target runner (for test/run commands), the program and its arguments,
    /// one word per entry
    pub runner: Option<Vec<String>>,
    /// Additional paths to prepend to PATH
    pub path: Vec<PathBuf>,
    /// Rustflags for the target, one flag per entry
    pub rustflags: Vec<String>,
    /// SDKROOT for Apple platforms
    pub sdkroot: Option<PathBuf>,
    /// Sysroot for cross toolchains
    pub sysroot: Option<PathBuf>,
    /// `LD_LIBRARY_PATH` / `DYLD_LIBRARY_PATH` additions
    pub library_path: Vec<PathBuf>,
    /// CFLAGS additions
    pub cflags: Vec<String>,
    /// CXXFLAGS additions
    pub cxxflags: Vec<String>,
    /// LDFLAGS additions
    pub ldflags: Vec<String>,
    /// Use build-std (crates to build)
    pub build_std: Option<String>,
    /// CMake toolchain strategy for CMake-based builds
    pub cmake_toolchain: Option<CMakeToolchain>,
    /// Flags for the linkers of CMake: where the libraries of the target are,
    /// which the compiler of a toolchain without a sysroot does not know
    pub cmake_link_flags: Vec<String>,
    /// The configuration the tests of the compiler of CMake build in; the SDK
    /// of a target of the MSVC ABI has the libraries of the release one alone
    pub cmake_try_compile_configuration: Option<String>,
    /// The runtime library of CMake for a target of the MSVC ABI, the one
    /// rustc links
    pub cmake_msvc_runtime_library: Option<String>,
    /// Flags of the C++ compiler of CMake that the ones of the cc crate do
    /// not reach
    pub cmake_cxx_flags: Vec<String>,
    /// The resource compiler of CMake for a target of Windows
    pub cmake_rc_compiler: Option<String>,
    /// The archiver and the indexer of CMake for a library built with
    /// interprocedural optimization: they have to read the bitcode of its
    /// members, and CMake looks for them under names of LLVM behind the
    /// prefix of the target, which a toolchain may not have
    pub cmake_compiler_ar: Option<String>,
    pub cmake_compiler_ranlib: Option<String>,
    /// The target of the compiler as CMake passes it itself
    /// (CMAKE_<LANG>_COMPILER_TARGET): the tests of CMake build in projects
    /// of their own, which do not get the flags of the cc crate
    pub cmake_compiler_target: Option<String>,
    /// Additional target-specific environment variables
    pub extra_env: HashMap<String, String>,
}

impl CrossEnv {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Set C compiler
    pub fn set_cc(&mut self, cc: impl Into<String>) {
        self.cc = Some(cc.into());
    }

    /// Set C++ compiler
    pub fn set_cxx(&mut self, cxx: impl Into<String>) {
        self.cxx = Some(cxx.into());
    }

    /// Set archiver
    pub fn set_ar(&mut self, ar: impl Into<String>) {
        self.ar = Some(ar.into());
    }

    /// Set the archiver of CMake
    pub fn set_cmake_ar(&mut self, ar: impl Into<PathBuf>) {
        self.cmake_ar = Some(ar.into());
    }

    /// Set ranlib
    pub fn set_ranlib(&mut self, ranlib: impl Into<String>) {
        self.ranlib = Some(ranlib.into());
    }

    /// Set linker
    pub fn set_linker(&mut self, linker: impl Into<String>) {
        self.linker = Some(linker.into());
    }

    /// Set the runner: the program and its arguments, one per entry
    pub fn set_runner(&mut self, runner: impl IntoIterator<Item = impl Into<String>>) {
        self.runner = Some(runner.into_iter().map(Into::into).collect());
    }

    /// Set the runner from the value of its variable, as the user wrote it:
    /// the program and its arguments separated by spaces, the way cargo
    /// reads that variable
    pub fn set_runner_from_value(&mut self, runner: impl AsRef<str>) {
        self.set_runner(
            runner
                .as_ref()
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>(),
        );
    }

    /// Add path to PATH
    pub fn add_path(&mut self, path: impl Into<PathBuf>) {
        self.path.push(path.into());
    }

    /// Add rustflag
    pub fn add_rustflag(&mut self, flag: impl Into<String>) {
        self.rustflags.push(flag.into());
    }

    /// Set SDKROOT
    pub fn set_sdkroot(&mut self, path: impl Into<PathBuf>) {
        self.sdkroot = Some(path.into());
    }

    /// Set sysroot
    pub fn set_sysroot(&mut self, path: impl Into<PathBuf>) {
        self.sysroot = Some(path.into());
    }

    /// Add library path
    pub fn add_library_path(&mut self, path: impl Into<PathBuf>) {
        self.library_path.push(path.into());
    }

    /// Add CFLAG
    pub fn add_cflag(&mut self, flag: impl Into<String>) {
        self.cflags.push(flag.into());
    }

    /// Add CXXFLAG
    pub fn add_cxxflag(&mut self, flag: impl Into<String>) {
        self.cxxflags.push(flag.into());
    }

    /// Add LDFLAG
    pub fn add_ldflag(&mut self, flag: impl Into<String>) {
        self.ldflags.push(flag.into());
    }

    /// Add a library search path for rustc and the linker
    pub fn add_library_search(&mut self, path: impl AsRef<Path>) {
        self.rustflags.push("-L".to_string());
        self.rustflags.push(path.as_ref().display().to_string());
    }

    /// Add an argument for the linker
    pub fn add_link_arg(&mut self, arg: impl Display) {
        self.rustflags.push("-C".to_string());
        self.rustflags.push(format!("link-arg={arg}"));
    }

    /// Add a flag for the linkers of CMake
    pub fn add_cmake_link_flag(&mut self, flag: impl Into<String>) {
        self.cmake_link_flags.push(flag.into());
    }

    /// Set the configuration the tests of the compiler of CMake build in
    pub fn set_cmake_try_compile_configuration(&mut self, configuration: impl Into<String>) {
        self.cmake_try_compile_configuration = Some(configuration.into());
    }

    /// Set the runtime library of CMake for a target of the MSVC ABI
    pub fn set_cmake_msvc_runtime_library(&mut self, library: impl Into<String>) {
        self.cmake_msvc_runtime_library = Some(library.into());
    }

    /// Add a flag for the C++ compiler of CMake
    pub fn add_cmake_cxx_flag(&mut self, flag: impl Into<String>) {
        self.cmake_cxx_flags.push(flag.into());
    }

    /// Set the resource compiler of CMake
    pub fn set_cmake_rc_compiler(&mut self, compiler: impl Into<String>) {
        self.cmake_rc_compiler = Some(compiler.into());
    }

    /// Set the archiver of CMake for interprocedural optimization
    pub fn set_cmake_compiler_ar(&mut self, ar: impl Into<String>) {
        self.cmake_compiler_ar = Some(ar.into());
    }

    /// Set the indexer of CMake for interprocedural optimization
    pub fn set_cmake_compiler_ranlib(&mut self, ranlib: impl Into<String>) {
        self.cmake_compiler_ranlib = Some(ranlib.into());
    }

    /// Set the target of the compiler of CMake
    pub fn set_cmake_compiler_target(&mut self, target: impl Into<String>) {
        self.cmake_compiler_target = Some(target.into());
    }

    /// Set build-std crates
    pub fn set_build_std(&mut self, crates: impl Into<String>) {
        self.build_std = Some(crates.into());
    }

    /// Use a generated generic CMake toolchain file
    pub fn set_generic_cmake_toolchain(&mut self) {
        self.cmake_toolchain = Some(CMakeToolchain::Generic);
    }

    /// Use a custom CMake toolchain file path
    pub fn set_custom_cmake_toolchain(&mut self, path: impl Into<PathBuf>) {
        self.cmake_toolchain = Some(CMakeToolchain::Custom(path.into()));
    }

    /// Set extra environment variable
    pub fn set_env(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.extra_env.insert(key.into(), value.into());
    }

    /// Set an environment variable the user left unset: a value in the
    /// environment of cargo-cross itself stays, it is what the user chose
    pub fn set_default_env(&mut self, key: impl Into<String>, value: impl Into<String>) {
        let key = key.into();
        if std::env::var_os(&key).is_none_or(|value| value.is_empty()) {
            self.extra_env.insert(key, value.into());
        }
    }

    /// Set the arguments bindgen hands to clang for the target, one entry per
    /// argument. The arguments the user set in the environment follow, where
    /// a later argument wins.
    pub fn set_bindgen_args(
        &mut self,
        rust_target: &str,
        args: impl IntoIterator<Item = impl AsRef<str>>,
    ) {
        let key = format!("BINDGEN_EXTRA_CLANG_ARGS_{}", rust_target.replace('-', "_"));
        let line = bindgen_args_line(shell_join(args), &key, |name| std::env::var_os(name));
        self.extra_env.insert(key, line);
    }

    /// Build environment variables for a target. `shell_escaped_flags` says
    /// whether the cc crate reads the flags the way a shell does, see
    /// `CC_SHELL_ESCAPED_FLAGS`: then a flag with a space in it goes in
    /// quotes.
    #[must_use]
    pub fn build_env(
        &self,
        target: &str,
        host: &HostPlatform,
        shell_escaped_flags: bool,
    ) -> HashMap<String, String> {
        let mut env = HashMap::new();

        // Target name variants for environment variables
        // CC crate uses lowercase (CC_<target>), Cargo uses uppercase (CARGO_TARGET_<TARGET>_*)
        let target_name = target_name_for_env(target);
        let target_lower = target_name.replace('-', "_");
        let target_upper = target_name.to_uppercase().replace('-', "_");

        // Set target-specific CC/CXX/AR variables for the cc crate.
        if let Some(ref cc) = self.cc {
            env.insert(format!("CC_{target_lower}"), cc.clone());
        }
        if let Some(ref cxx) = self.cxx {
            env.insert(format!("CXX_{target_lower}"), cxx.clone());
        }
        if let Some(ref ar) = self.ar {
            env.insert(format!("AR_{target_lower}"), ar.clone());
        }
        if let Some(ref ranlib) = self.ranlib {
            env.insert(format!("RANLIB_{target_lower}"), ranlib.clone());
        }

        // Set linker (Cargo uses uppercase)
        if let Some(ref linker) = self.linker {
            env.insert(
                format!("CARGO_TARGET_{target_upper}_LINKER"),
                linker.clone(),
            );
        }

        // Set runner (Cargo uses uppercase); a runner the user set for the
        // target in the environment stays. A runner with a space in one of
        // its words does not travel that way, cargo splits the variable on
        // spaces: it goes through the configuration instead, see
        // `runner_config`
        if let Some(ref runner) = self.runner {
            let key = format!("CARGO_TARGET_{target_upper}_RUNNER");
            if std::env::var_os(&key).is_none() && !runner_has_space(runner) {
                env.insert(key, runner.join(" "));
            }
        }

        // Build PATH
        if !self.path.is_empty() {
            let sep = host.path_separator();
            let current_path = std::env::var("PATH").unwrap_or_default();
            let new_path = self
                .path
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(sep);
            env.insert("PATH".to_string(), format!("{new_path}{sep}{current_path}"));
        }

        // Set SDKROOT
        if let Some(ref sdkroot) = self.sdkroot {
            env.insert("SDKROOT".to_string(), sdkroot.display().to_string());
        }

        // Build library path
        if !self.library_path.is_empty() {
            let sep = host.path_separator();
            let lib_path = self
                .library_path
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(sep);

            let lib_var = if host.is_darwin() {
                "DYLD_LIBRARY_PATH"
            } else {
                "LD_LIBRARY_PATH"
            };

            let current = std::env::var(lib_var).unwrap_or_default();
            if current.is_empty() {
                env.insert(lib_var.to_string(), lib_path);
            } else {
                env.insert(lib_var.to_string(), format!("{lib_path}{sep}{current}"));
            }
        }

        // Set CFLAGS/CXXFLAGS/LDFLAGS. The cc crate splits a line of flags on
        // whitespace, unless CC_SHELL_ESCAPED_FLAGS is set: then it reads it
        // the way a shell does, the one way a path with a space in it gets
        // through. The other way round a backslash is kept as it is
        let join = |flags: &[String]| {
            if shell_escaped_flags {
                shell_join(flags)
            } else {
                flags.join(" ")
            }
        };
        if !self.cflags.is_empty() {
            let flags = join(&self.cflags);
            env.insert(format!("CFLAGS_{target_lower}"), flags.clone());
            env.insert("CFLAGS".to_string(), flags);
        }
        if !self.cxxflags.is_empty() {
            let flags = join(&self.cxxflags);
            env.insert(format!("CXXFLAGS_{target_lower}"), flags.clone());
            env.insert("CXXFLAGS".to_string(), flags);
        }
        if !self.ldflags.is_empty() {
            let flags = join(&self.ldflags);
            env.insert(format!("LDFLAGS_{target_lower}"), flags.clone());
            env.insert("LDFLAGS".to_string(), flags);
        }

        // Add extra environment variables
        for (key, value) in &self.extra_env {
            env.insert(key.clone(), value.clone());
        }

        env
    }

    /// The runner as an entry of the cargo configuration, when it cannot
    /// travel as the variable of the environment: cargo splits that on
    /// spaces and has no way to quote a word, so a program or an argument
    /// with a space in it has to be given as the array the configuration
    /// takes. Nothing when the runner fits the variable, or when the user
    /// set a runner for the target in the environment.
    #[must_use]
    pub fn runner_config(&self, target: &str) -> Option<String> {
        let runner = self.runner.as_ref()?;
        if !runner_has_space(runner) {
            return None;
        }
        let key = format!(
            "CARGO_TARGET_{}_RUNNER",
            target.to_uppercase().replace('-', "_")
        );
        if std::env::var_os(&key).is_some() {
            return None;
        }
        let name = toml::Value::String(crate::config::target_name_for_env(target).to_string());
        let words = toml::Value::Array(
            runner
                .iter()
                .map(|word| toml::Value::String(word.clone()))
                .collect(),
        );
        Some(format!("target.{name}.runner={words}"))
    }
}

/// Whether a word of the runner has a space in it
fn runner_has_space(runner: &[String]) -> bool {
    runner.iter().any(|word| word.contains(' '))
}

/// The arguments as one line that `shlex` splits into the arguments they
/// were: bindgen reads its variable that way. An argument is quoted where a
/// line would not give it back as it is: one with a space in it, one as
/// Windows writes it, since on its own a backslash is taken for the escape
/// of the character after it, one with a quote in it. Every other argument
/// goes in as it is.
fn shell_join(args: impl IntoIterator<Item = impl AsRef<str>>) -> String {
    args.into_iter()
        .map(|arg| shell_word(arg.as_ref()))
        .collect::<Vec<_>>()
        .join(" ")
}

fn shell_word(arg: &str) -> String {
    if arg
        .chars()
        .any(|character| character.is_whitespace() || matches!(character, '\'' | '"' | '\\'))
    {
        shlex::try_join([arg]).unwrap_or_else(|_| arg.to_string())
    } else {
        arg.to_string()
    }
}

/// The line of the variable of bindgen for a target: the arguments of the
/// toolchain, then those the user set in the environment. A user gives them
/// in the variable of the target, or in the one for every target, which the
/// variable of the target shadows in bindgen once that is set.
fn bindgen_args_line(
    args: String,
    key: &str,
    variable: impl Fn(&str) -> Option<OsString>,
) -> String {
    let user = [key, "BINDGEN_EXTRA_CLANG_ARGS"]
        .into_iter()
        .filter_map(variable)
        .find(|value| !value.is_empty())
        .map(|value| value.to_string_lossy().into_owned());
    match user {
        Some(user) => format!("{args} {user}"),
        None => args,
    }
}

/// Set GCC library search paths for rustc
pub fn set_gcc_lib_paths(env: &mut CrossEnv, compiler_dir: &Path, target_prefix: &str) {
    add_gcc_lib_dir(env, compiler_dir, target_prefix);

    // Add target library directory
    let target_lib = compiler_dir.join(target_prefix).join("lib");
    if target_lib.exists() {
        env.add_library_search(target_lib);
    }
}

/// Put the library directory of GCC in the search path of rustc
pub fn add_gcc_lib_dir(env: &mut CrossEnv, compiler_dir: &Path, target_prefix: &str) {
    // The library directory of GCC comes first, as in the search order of
    // the gcc driver. The sysroot of FreeBSD holds a libgcc.a of its own, a
    // link to libcompiler_rt.a without the helper routines of GCC such as
    // the register save and restore routines of PowerPC; searched first it
    // is what -lgcc picks, and C code of GCC fails to link.
    let gcc_lib_base = compiler_dir.join("lib").join("gcc").join(target_prefix);
    if let Ok(entries) = std::fs::read_dir(&gcc_lib_base) {
        for entry in entries.filter_map(std::result::Result::ok) {
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                env.add_library_search(entry.path());
                break;
            }
        }
    }
}

/// Link the static libgcc of the toolchain, which `set_gcc_lib_paths` puts
/// in reach first. rustc passes -nodefaultlibs, so the gcc driver adds no
/// library of its own, and C code of GCC may need a routine that only the
/// static libgcc holds, as the register save and restore routines of 32-bit
/// PowerPC
pub fn link_static_libgcc(env: &mut CrossEnv) {
    env.add_rustflag("-Clink-arg=-lgcc");
}

/// Compile the C and C++ code of the target position independent: rustc links
/// the executables of the BSD targets as PIE, as the clang of a BSD host
/// builds them, while the gcc of the toolchain leaves absolute addresses in
/// the code, which the linker of a PIE executable rejects. The cc crate adds
/// -fPIC on its own; these flags reach the build systems that read `CFLAGS`.
/// The flags the user passes follow, so a later flag wins.
pub fn compile_position_independent_code(env: &mut CrossEnv) {
    env.add_cflag("-fPIC");
    env.add_cxxflag("-fPIC");
}

/// Setup `BINDGEN_EXTRA_CLANG_ARGS` and related environment variables for cross-compilation sysroot.
/// The directories go in with forward slashes, which the compilers take on
/// Windows as well, where a backslash in an argument is an escape to bindgen.
pub fn setup_sysroot_env(
    env: &mut CrossEnv,
    compiler_dir: &Path,
    bin_prefix: &str,
    rust_target: &str,
) {
    let sysroot = compiler_dir.join(bin_prefix);
    if !sysroot.exists() {
        return;
    }
    env.set_sysroot(&sysroot);

    // Build clang args: --sysroot plus any additional GCC internal include dirs.
    // The include directories go in as system directories: clang takes its
    // own stddef.h and stdarg.h ahead of the ones of GCC, which include them
    // next. As ordinary directories the ones of GCC come first, and with a
    // libclang of another release than GCC max_align_t is defined twice.
    let mut clang_args = vec![format!("--sysroot={}", to_cmake_path(&sysroot))];

    // Find GCC internal include directory (contains mm_malloc.h, stddef.h, etc.)
    let gcc_include_base = compiler_dir.join("lib").join("gcc").join(bin_prefix);
    if let Ok(entries) = std::fs::read_dir(&gcc_include_base) {
        for entry in entries.filter_map(std::result::Result::ok) {
            let include_dir = entry.path().join("include");
            if include_dir.exists() {
                clang_args.push(format!("-isystem{}", to_cmake_path(&include_dir)));
                break;
            }
        }
    }

    // Add sysroot include paths
    let usr_include = sysroot.join("usr").join("include");
    let include = sysroot.join("include");

    if usr_include.exists() {
        clang_args.push(format!("-isystem{}", to_cmake_path(&usr_include)));
    } else if include.exists() {
        clang_args.push(format!("-isystem{}", to_cmake_path(&include)));
    }

    env.set_bindgen_args(rust_target, clang_args);
}

/// Keep pkg-config to the sysroot of the target for a build whose target is the
/// triple of the host: the pkg-config crate takes that for a native build and
/// finds the libraries of the host, whose headers are not in the search path of
/// the toolchain. The variables the user set are left alone.
pub fn setup_pkg_config_sysroot(env: &mut CrossEnv, sysroot: &Path) {
    const USER_VARIABLES: [&str; 3] = [
        "PKG_CONFIG_LIBDIR",
        "PKG_CONFIG_PATH",
        "PKG_CONFIG_SYSROOT_DIR",
    ];
    if USER_VARIABLES
        .iter()
        .any(|key| std::env::var_os(key).is_some_and(|value| !value.is_empty()))
    {
        return;
    }
    env.set_env("PKG_CONFIG_LIBDIR", pkg_config_dirs(sysroot));
    env.set_env("PKG_CONFIG_SYSROOT_DIR", sysroot.display().to_string());
}

/// The directories pkg-config searches when it is pointed at a sysroot
fn pkg_config_dirs(sysroot: &Path) -> String {
    const DIRS: [&str; 5] = [
        "usr/local/lib/pkgconfig",
        "usr/local/share/pkgconfig",
        "usr/lib/pkgconfig",
        "usr/share/pkgconfig",
        "lib/pkgconfig",
    ];
    let separator = if cfg!(windows) { ";" } else { ":" };
    DIRS.iter()
        .map(|dir| sysroot.join(dir).display().to_string())
        .collect::<Vec<_>>()
        .join(separator)
}

/// Get standard build-std crates configuration
///
/// Crates explicitly listed for user visibility and completeness:
/// - std: standard library (depends on core, alloc, panic_*, `compiler_builtins`, etc.)
/// - core: `no_std` core library
/// - alloc: memory allocation (`no_std` + alloc)
/// - `proc_macro`: procedural macros
/// - test: test framework
/// - `panic_abort`: panic=abort strategy
/// - `panic_unwind`: panic=unwind strategy (cargo adds this automatically but we keep it explicit)
///
/// Note: When "std" is specified, cargo's `std_crates()` automatically adds:
/// core, alloc, `proc_macro`, `panic_unwind`, `compiler_builtins`
///
/// References:
/// - Rust standard library: <https://github.com/rust-lang/rust/tree/main/library>
/// - Cargo build-std: <https://github.com/rust-lang/cargo/blob/master/src/cargo/core/compiler/standard_lib.rs>
#[must_use]
pub const fn get_build_std_config() -> &'static str {
    "std,core,alloc,proc_macro,test,panic_abort,panic_unwind"
}

/// Sanitize environment variables that could cause cargo errors
/// Call this once at program startup
pub fn sanitize_cargo_env() {
    // Remove empty CARGO_TARGET_DIR to prevent cargo error:
    // "the target directory is set to an empty string in the `CARGO_TARGET_DIR` environment variable"
    if std::env::var("CARGO_TARGET_DIR").is_ok_and(|v| v.is_empty()) {
        std::env::remove_var("CARGO_TARGET_DIR");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_the_code_of_the_target_is_position_independent_ahead_of_the_flags_of_the_user() {
        let mut env = CrossEnv::new();
        compile_position_independent_code(&mut env);
        env.add_cflag("-fno-pie");
        assert_eq!(env.cflags, ["-fPIC", "-fno-pie"]);
        assert_eq!(env.cxxflags, ["-fPIC"]);
    }

    #[test]
    fn test_pkg_config_looks_in_the_sysroot_of_the_target() {
        let sysroot = Path::new("/toolchain/x86_64-linux-gnu");
        // Compared as paths: the separator of the list and the spelling of a
        // directory are those of the host
        let dirs: Vec<PathBuf> = [
            "usr/local/lib/pkgconfig",
            "usr/local/share/pkgconfig",
            "usr/lib/pkgconfig",
            "usr/share/pkgconfig",
            "lib/pkgconfig",
        ]
        .iter()
        .map(|dir| sysroot.join(dir))
        .collect();
        let listed: Vec<PathBuf> = std::env::split_paths(&pkg_config_dirs(sysroot)).collect();
        assert_eq!(listed, dirs);

        let mut env = CrossEnv::new();
        setup_pkg_config_sysroot(&mut env, sysroot);
        let user_set_one = [
            "PKG_CONFIG_LIBDIR",
            "PKG_CONFIG_PATH",
            "PKG_CONFIG_SYSROOT_DIR",
        ]
        .iter()
        .any(|key| std::env::var_os(key).is_some_and(|value| !value.is_empty()));
        let sysroot = sysroot.display().to_string();
        assert_eq!(
            env.extra_env.get("PKG_CONFIG_SYSROOT_DIR"),
            if user_set_one { None } else { Some(&sysroot) }
        );
    }

    #[test]
    fn test_cross_env_build() {
        let mut env = CrossEnv::new();
        env.set_cc("aarch64-linux-gnu-gcc");
        env.set_cxx("aarch64-linux-gnu-g++");
        env.set_ar("aarch64-linux-gnu-ar");
        env.set_ranlib("aarch64-linux-gnu-ranlib");
        env.set_linker("aarch64-linux-gnu-gcc");

        let host = HostPlatform::detect();
        let vars = env.build_env("aarch64-unknown-linux-gnu", &host, false);

        assert_eq!(
            vars.get("CC_aarch64_unknown_linux_gnu"),
            Some(&"aarch64-linux-gnu-gcc".to_string())
        );
        assert_eq!(
            vars.get("CXX_aarch64_unknown_linux_gnu"),
            Some(&"aarch64-linux-gnu-g++".to_string())
        );
        assert_eq!(
            vars.get("AR_aarch64_unknown_linux_gnu"),
            Some(&"aarch64-linux-gnu-ar".to_string())
        );
        assert_eq!(
            vars.get("RANLIB_aarch64_unknown_linux_gnu"),
            Some(&"aarch64-linux-gnu-ranlib".to_string())
        );
        assert!(!vars.contains_key("CC"));
        assert!(!vars.contains_key("CXX"));
        assert!(!vars.contains_key("AR"));
        assert!(!vars.contains_key("RANLIB"));
        assert!(!vars.contains_key("CMAKE_C_COMPILER"));
        assert!(!vars.contains_key("CMAKE_CXX_COMPILER"));
        assert!(!vars.contains_key("CMAKE_AR"));
        assert!(vars.contains_key("CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER"));
    }

    #[test]
    fn test_the_static_libgcc_comes_from_the_directory_of_gcc() {
        let root =
            std::env::temp_dir().join(format!("cargo-cross-lib-paths-{}", std::process::id()));
        // Joined piece by piece: a directory is spelled as the host spells it
        let gcc_lib = root
            .join("lib")
            .join("gcc")
            .join("powerpc-unknown-freebsd13")
            .join("16.2.0");
        let target_lib = root.join("powerpc-unknown-freebsd13").join("lib");
        std::fs::create_dir_all(&gcc_lib).unwrap();
        std::fs::create_dir_all(&target_lib).unwrap();

        let mut env = CrossEnv::new();
        set_gcc_lib_paths(&mut env, &root, "powerpc-unknown-freebsd13");
        link_static_libgcc(&mut env);
        let _ = std::fs::remove_dir_all(&root);

        assert_eq!(
            env.rustflags,
            [
                "-L".to_string(),
                gcc_lib.display().to_string(),
                "-L".to_string(),
                target_lib.display().to_string(),
                "-Clink-arg=-lgcc".to_string(),
            ]
        );
    }

    #[test]
    fn test_the_include_directories_of_bindgen_are_system_directories() {
        let root = std::env::temp_dir().join(format!("cargo-cross-bindgen-{}", std::process::id()));
        let prefix = "x86_64-w64-mingw32";
        let gcc_include = root.join("lib/gcc").join(prefix).join("16.2.0/include");
        let sysroot_include = root.join(prefix).join("include");
        std::fs::create_dir_all(&gcc_include).unwrap();
        std::fs::create_dir_all(&sysroot_include).unwrap();
        let key = "BINDGEN_EXTRA_CLANG_ARGS_x86_64_pc_windows_gnu";

        let mut env = CrossEnv::new();
        setup_sysroot_env(&mut env, &root, prefix, "x86_64-pc-windows-gnu");
        let args = env.extra_env.get(key).unwrap();
        assert!(
            args.starts_with(&format!("--sysroot={}", to_cmake_path(&root.join(prefix)))),
            "{args}"
        );
        assert!(
            args.contains(&format!("-isystem{}", to_cmake_path(&gcc_include))),
            "{args}"
        );
        assert!(
            args.ends_with(&format!("-isystem{}", to_cmake_path(&sysroot_include))),
            "{args}"
        );

        // The arguments of the user follow
        std::env::set_var(key, "-DUSER=1");
        setup_sysroot_env(&mut env, &root, prefix, "x86_64-pc-windows-gnu");
        std::env::remove_var(key);
        assert!(env.extra_env.get(key).unwrap().ends_with(" -DUSER=1"));

        let _ = std::fs::remove_dir_all(&root);
    }

    // Only on a host of Windows does a directory come with backslashes; a
    // backslash is an escape to bindgen, which splits the line as a shell does
    #[cfg(windows)]
    #[test]
    fn test_the_directories_of_bindgen_are_written_with_forward_slashes_on_windows() {
        let root = std::env::temp_dir();
        let prefix = "x86_64-w64-mingw32";
        let sysroot_include = root.join(prefix).join("include");
        std::fs::create_dir_all(&sysroot_include).unwrap();

        let mut env = CrossEnv::new();
        setup_sysroot_env(&mut env, &root, prefix, "x86_64-pc-windows-gnu");
        let _ = std::fs::remove_dir_all(root.join(prefix));

        let args = env
            .extra_env
            .get("BINDGEN_EXTRA_CLANG_ARGS_x86_64_pc_windows_gnu")
            .unwrap();
        assert!(args.contains("/"), "{args}");
        assert!(!args.contains('\\'), "{args}");
    }

    #[test]
    fn test_flags_with_a_space_in_them_are_quoted_when_the_cc_crate_reads_the_shell_way() {
        let target = "testflags-unknown-linux-gnu";
        let suffix = "testflags_unknown_linux_gnu";
        let include = "/tmp/tool chains/msvc-sdk/splat/crt/include";
        let mut env = CrossEnv::new();
        env.add_cflag("--target=x86_64-pc-windows-msvc");
        env.add_cflag(include);
        env.add_cxxflag(include);
        env.add_ldflag("-fuse-ld=/tmp/tool chains/ld");

        // The way the cc crate reads them with CC_SHELL_ESCAPED_FLAGS set
        let vars = env.build_env(target, &HostPlatform::detect(), true);
        let split = |key: &str| shlex::split(&vars[key]).unwrap_or_default();
        assert_eq!(
            split(&format!("CFLAGS_{suffix}")),
            ["--target=x86_64-pc-windows-msvc", include].map(String::from)
        );
        assert_eq!(
            split("CFLAGS"),
            ["--target=x86_64-pc-windows-msvc", include].map(String::from)
        );
        assert_eq!(
            split(&format!("CXXFLAGS_{suffix}")),
            [include].map(String::from)
        );
        assert_eq!(split("CXXFLAGS"), [include].map(String::from));
        assert_eq!(
            split("LDFLAGS"),
            ["-fuse-ld=/tmp/tool chains/ld"].map(String::from)
        );

        // The way it reads them without: a line split on whitespace, in which
        // the path is cut in two
        let vars = env.build_env(target, &HostPlatform::detect(), false);
        assert_eq!(
            vars[&format!("CFLAGS_{suffix}")],
            "--target=x86_64-pc-windows-msvc /tmp/tool chains/msvc-sdk/splat/crt/include"
        );
        assert_eq!(vars["CFLAGS"], vars[&format!("CFLAGS_{suffix}")]);
    }

    #[test]
    fn test_bindgen_splits_the_line_into_the_arguments_they_were() {
        // A directory with a space in its name, and one as Windows writes it
        let args = [
            "--target=x86_64-pc-windows-msvc".to_string(),
            "-Xclang".to_string(),
            "-internal-isystem".to_string(),
            "-Xclang".to_string(),
            "/tmp/tool chains/msvc-sdk/splat/crt/include".to_string(),
            "-Xclang".to_string(),
            "-internal-isystem".to_string(),
            "-Xclang".to_string(),
            r"C:\Users\me\msvc-sdk\splat\crt\include".to_string(),
        ];
        let mut env = CrossEnv::new();
        env.set_bindgen_args("testbindgen-unknown-linux-gnu", args.iter());
        let line = env
            .extra_env
            .get("BINDGEN_EXTRA_CLANG_ARGS_testbindgen_unknown_linux_gnu")
            .unwrap();
        let split = shlex::split(line).unwrap();
        assert_eq!(&split[..args.len()], &args[..], "{line}");
    }

    #[test]
    fn test_bindgen_takes_the_variable_of_every_target_until_the_target_has_one() {
        let key = "BINDGEN_EXTRA_CLANG_ARGS_probe_unknown_linux_gnu";
        let line = |variables: &[(&str, &str)]| {
            bindgen_args_line("--sysroot=/toolchains/probe".to_string(), key, |name| {
                variables
                    .iter()
                    .find(|(variable, _)| *variable == name)
                    .map(|(_, value)| OsString::from(value))
            })
        };

        // Without a variable of the user the arguments of the toolchain stand
        // alone
        assert_eq!(line(&[]), "--sysroot=/toolchains/probe");

        // The variable for every target is what bindgen falls back to for a
        // target without one of its own
        assert_eq!(
            line(&[("BINDGEN_EXTRA_CLANG_ARGS", "-I/opt/probe/include")]),
            "--sysroot=/toolchains/probe -I/opt/probe/include"
        );

        // The variable of the target shadows it, as it does in bindgen
        assert_eq!(
            line(&[
                ("BINDGEN_EXTRA_CLANG_ARGS", "-I/opt/probe/include"),
                (key, "-I/opt/other/include"),
            ]),
            "--sysroot=/toolchains/probe -I/opt/other/include"
        );

        // A variable set to nothing is one that is not set
        assert_eq!(
            line(&[
                ("BINDGEN_EXTRA_CLANG_ARGS", "-I/opt/probe/include"),
                (key, ""),
            ]),
            "--sysroot=/toolchains/probe -I/opt/probe/include"
        );
    }

    #[test]
    fn test_the_runner_the_user_set_stays() {
        let key = "CARGO_TARGET_TESTRUNNER_UNKNOWN_LINUX_GNU_RUNNER";
        let target = "testrunner-unknown-linux-gnu";
        let mut env = CrossEnv::new();
        env.set_runner(["wine"]);
        let vars = env.build_env(target, &HostPlatform::detect(), false);
        assert_eq!(vars.get(key), Some(&"wine".to_string()));
        // A runner that fits the variable needs no entry of the configuration
        assert_eq!(env.runner_config(target), None);

        std::env::set_var(key, "my-runner");
        let vars = env.build_env(target, &HostPlatform::detect(), false);
        let config = env.runner_config(target);
        std::env::remove_var(key);
        assert!(!vars.contains_key(key));
        assert_eq!(config, None);
    }

    #[test]
    fn test_a_runner_with_a_space_in_it_goes_through_the_configuration() {
        let key = "CARGO_TARGET_TESTRUNNER_UNKNOWN_LINUX_GNU_RUNNER";
        let target = "testrunner-unknown-linux-gnu";
        let mut env = CrossEnv::new();
        // A program under a directory with a space in its name, and an
        // argument with one
        env.set_runner(["/tmp/tool chains/run it.sh", "-L", "/tmp/tool chains/root"]);
        let vars = env.build_env(target, &HostPlatform::detect(), false);
        // The variable would be split on the spaces by cargo
        assert!(!vars.contains_key(key));
        let config = env.runner_config(target).unwrap();
        let entry: toml::Value = toml::from_str(&config).unwrap();
        let expected: toml::Value = toml::from_str(
            r#"
target.testrunner-unknown-linux-gnu.runner = ["/tmp/tool chains/run it.sh", "-L", "/tmp/tool chains/root"]
"#,
        )
        .unwrap();
        assert_eq!(entry, expected);
    }

    #[test]
    fn test_the_runner_from_a_value_is_split_the_way_cargo_splits_it() {
        let mut env = CrossEnv::new();
        env.set_runner_from_value("qemu-x86_64  -L /root  -E LD_LIBRARY_PATH=/root/lib");
        assert_eq!(
            env.runner.as_deref(),
            Some(
                [
                    "qemu-x86_64",
                    "-L",
                    "/root",
                    "-E",
                    "LD_LIBRARY_PATH=/root/lib"
                ]
                .map(String::from)
                .as_slice()
            )
        );
    }

    #[test]
    fn test_a_default_variable_gives_way_to_one_of_the_user() {
        let key = "CARGO_CROSS_TEST_DEFAULT_VARIABLE";
        let mut env = CrossEnv::new();
        env.set_default_env(key, "default");
        assert_eq!(env.extra_env.get(key), Some(&"default".to_string()));

        // A value of the user stays, an empty one counts as unset
        for value in ["13.0", ""] {
            std::env::set_var(key, value);
            let mut env = CrossEnv::new();
            env.set_default_env(key, "default");
            std::env::remove_var(key);
            if value.is_empty() {
                assert_eq!(env.extra_env.get(key), Some(&"default".to_string()));
            } else {
                assert!(!env.extra_env.contains_key(key));
            }
        }
    }
}
