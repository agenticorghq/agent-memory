// The S-1 light CLI (am-tls) plus the keystore enabled by this binary's features (see Cargo.toml).
fn main() {
    if let Some(code) = lc::dispatch() {
        std::process::exit(code)
    }
    lc::cli_main()
}
