mod link {
    include!("../user-build.rs");
    pub fn configure() {
        main();
    }
}
mod landscape;

fn main() {
    link::configure();
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../user-build.rs");
    println!("cargo:rerun-if-changed=landscape.rs");
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(out.join("landscape.bin"), landscape::encode()).unwrap();
}
