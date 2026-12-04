fn main() {
    if std::env::var("PROFILE").as_deref() == Ok("release") {
        println!("cargo:rustc-link-arg-bins=/DEBUG:NONE");
    }

    println!("cargo:rerun-if-changed=data/truesightofexile.rc");
    println!("cargo:rerun-if-changed=data/truesightofexile.ico");
    embed_resource::compile("data/truesightofexile.rc", embed_resource::NONE)
        .manifest_required()
        .expect("compile the TrueSight Of Exile icon resource");
}
