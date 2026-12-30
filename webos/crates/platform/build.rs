//! Links SDL: into the program for the TV (the webOS build, from the SDK), or the system's on a PC.

fn main() {
    println!("cargo:rerun-if-env-changed=WEBOS_SDK");
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("arm") {
        let sdk = std::env::var("WEBOS_SDK").expect("WEBOS_SDK isn't set: build with tools/build.sh");
        // Ours first: the SDK's own SDL is a placeholder that can't open a window.
        println!("cargo:rerun-if-changed={sdk}/sdl-webos/commit");
        println!("cargo:rustc-link-search=native={sdk}/sdl-webos/lib");
        println!("cargo:rustc-link-search=native={sdk}/arm-webos-linux-gnueabi/sysroot/usr/lib");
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
