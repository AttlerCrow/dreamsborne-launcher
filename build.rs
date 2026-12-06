fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/windows/app.rc");

    #[cfg(target_os = "windows")]
    {
        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
            let resource_dir = std::path::Path::new("assets/windows");
            embed_resource::compile(
                resource_dir.join("app.rc"),
                embed_resource::ParamsIncludeDirs([resource_dir]),
            )
            .manifest_required()
            .expect("failed to compile Windows icon/version resources");
        }
    }
}
