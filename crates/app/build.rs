fn main() {
    println!("cargo:rerun-if-changed=resources/novel-genius.rc");
    println!("cargo:rerun-if-changed=resources/novel-genius.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("resources/novel-genius.rc", embed_resource::NONE)
            .manifest_required()
            .expect("无法嵌入 Novel Genius Windows 应用图标");
    }
}
