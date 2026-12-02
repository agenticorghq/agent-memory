// Compile the IDL subset with protox (no protoc) and generate prost types.
fn main() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../proto");
    let files = ["agentmemory/v1/service.proto", "agentmemory/v1/frame.proto"];
    let fds = protox::compile(files, [root]).expect("protox");
    prost_build::Config::new()
        .compile_fds(fds)
        .expect("prost-build");
    println!("cargo:rerun-if-changed={root}");
}
