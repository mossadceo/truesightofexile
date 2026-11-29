fn main() {
    println!("cargo:rerun-if-changed=data/Truuesight.rc");
    println!("cargo:rerun-if-changed=data/Truuesight.ico");
    embed_resource::compile("data/Truuesight.rc", embed_resource::NONE)
        .manifest_required()
        .expect("compile the Truuesight icon resource");
}
