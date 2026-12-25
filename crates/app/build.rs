fn main() {
    println!("cargo:rerun-if-changed=assets/logo.rc");
    println!("cargo:rerun-if-changed=assets/logo.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        embed_resource::compile("assets/logo.rc", embed_resource::NONE)
            .manifest_required()
            .unwrap();
        // Text from Jira can be nested deep, and 1 MB is what a program gets by itself.
        println!("cargo:rustc-link-arg-bins=/STACK:{}", 8 * 1024 * 1024);
    }
}
