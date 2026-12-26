$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '..')
try {
    $metadata = cargo metadata --format-version 1 --no-deps --locked | ConvertFrom-Json
    if ($LASTEXITCODE) { exit $LASTEXITCODE }
    foreach ($package in $metadata.packages) {
        foreach ($platform in 'windows', 'linux', 'android') {
            if ($platform -notin $package.features.PSObject.Properties.Name) {
                throw "Missing $platform feature in $($package.name)"
            }
        }
    }
    cargo fmt --all -- --check
    if ($LASTEXITCODE) { exit $LASTEXITCODE }
    cargo check --workspace --locked
    if ($LASTEXITCODE) { exit $LASTEXITCODE }
    cargo check --workspace --all-features --locked
    if ($LASTEXITCODE) { exit $LASTEXITCODE }
    cargo clippy --workspace --all-features --all-targets --locked -- -D warnings
    if ($LASTEXITCODE) { exit $LASTEXITCODE }
    cargo test --workspace --locked --features windows,linux,android
    if ($LASTEXITCODE) { exit $LASTEXITCODE }
} finally {
    Pop-Location
}
