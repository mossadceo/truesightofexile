fn main() {
    if std::env::var("PROFILE").as_deref() == Ok("release") {
        println!("cargo:rustc-link-arg-bins=/DEBUG:NONE");
    }

    println!("cargo:rerun-if-changed=data/truesightofexile.rc");
    println!("cargo:rerun-if-changed=data/truesightofexile.ico");
    let version = [
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR"),
        env!("CARGO_PKG_VERSION_PATCH"),
        "0",
    ]
    .join(",");
    let macros = [
        format!("TSOE_VERSION={version}"),
        format!("TSOE_VERSION_TEXT=\"{}\"", env!("CARGO_PKG_VERSION")),
    ];
    embed_resource::compile("data/truesightofexile.rc", &macros)
        .manifest_required()
        .expect("compile the TrueSight Of Exile icon and version resources");
}
