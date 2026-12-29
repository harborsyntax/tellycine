//! Links SDL: into the program for the TV (the webOS build, from the SDK), or the system's on a PC.

fn main() {
    println!("cargo:rerun-if-env-changed=WEBOS_SYSROOT");
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("arm") {
        let sysroot = std::env::var("WEBOS_SYSROOT").expect("WEBOS_SYSROOT isn't set: build with tools/build.sh");
        println!("cargo:rustc-link-search=native={sysroot}/usr/lib");
        println!("cargo:rustc-link-lib=static=SDL2");
        for lib in ["m", "dl", "pthread", "rt"] {
            println!("cargo:rustc-link-lib={lib}");
        }
        // Functions Rust uses that the SDK's old C library doesn't have.
        println!("cargo:rustc-link-lib=static=glibc_polyfills");
    } else {
        println!("cargo:rustc-link-lib=SDL2");
    }
}
