//! 链接脚本注入（绝对路径，cwd 无关——workspace/分目录构建都成立）
fn main() {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg=-T{}/src/boot/linker.ld", manifest);
    println!("cargo:rerun-if-changed=src/boot/linker.ld");
    println!("cargo:rerun-if-changed=build.rs");
}
