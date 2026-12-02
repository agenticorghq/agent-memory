// A standalone keystore helper: the keystore code of this binary's features, without the CLI.
fn main() {
    let code = lc::dispatch().unwrap_or_else(|| lc::die("usage", "expected a keystore subcommand (ks-*, ss-*, tpm-*)"));
    std::process::exit(code)
}
