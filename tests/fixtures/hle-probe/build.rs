fn main() {
    println!("cargo:rustc-link-arg-cdylib=/DELAYLOAD:sixseven-probe-delayed.dll");
    println!("cargo:rustc-link-lib=delayimp");
}
