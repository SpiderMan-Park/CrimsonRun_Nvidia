fn main() {
    println!("cargo:rustc-link-arg-cdylib=/DELAYLOAD:crimson-probe-delayed.dll");
    println!("cargo:rustc-link-lib=delayimp");
}
