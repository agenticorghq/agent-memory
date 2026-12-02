// tonic service stubs only; the messages are amc's prost types (extern_path).
fn main() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../proto");
    let fds = protox::compile(["agentmemory/v1/service.proto"], [root]).expect("protox");
    let feature = |f: &str| std::env::var_os(format!("CARGO_FEATURE_{f}")).is_some();
    tonic_prost_build::configure()
        .build_client(feature("CLIENT"))
        .build_server(feature("SERVER"))
        .build_transport(false)
        .extern_path(".agentmemory.v1", "::amc::pb")
        .compile_fds(fds)
        .expect("tonic-prost-build");
    println!("cargo:rerun-if-changed={root}");
}
