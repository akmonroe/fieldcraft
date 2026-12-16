//! Build stamp and Android pthread TLS wrap (tls_keys.rs).

#[path = "build_stamp.rs"]
mod build_stamp;

const WRAPPED: [&str; 4] = ["pthread_key_create", "pthread_key_delete", "pthread_getspecific", "pthread_setspecific"];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=build_stamp.rs");
    build_stamp::stamp();
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "android") {
        for function in WRAPPED {
            println!("cargo:rustc-cdylib-link-arg=-Wl,--wrap={function}");
        }
    }
}