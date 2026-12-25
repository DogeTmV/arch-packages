pub const SHELL_NAME: &str = "DogeSh";

/// Full package version, including the Arch `pkgrel` when built via PKGBUILD.
pub fn full_version() -> String {
    match option_env!("DOGE_PKGREL") {
        Some(pkgrel) if !pkgrel.is_empty() => {
            format!("{}-{pkgrel}", env!("CARGO_PKG_VERSION"))
        }
        _ => env!("CARGO_PKG_VERSION").to_string(),
    }
}

/// Human-friendly launch label, e.g. `DogeSh 0.1.0-8`.
pub fn display_version() -> String {
    format!("{SHELL_NAME} {}", full_version())
}
