#requires -Version 7.2
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')

$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
$existing = $env:CARGO_ENCODED_RUSTFLAGS
$nativeFlags = $env:AWS_LC_SYS_CFLAGS
$flags = if ($existing) { $existing } elseif ($env:RUSTFLAGS) { $env:RUSTFLAGS -split '\s+' }
try {
    $remap = @(
        "--remap-path-prefix=$HOME=/home/build"
        "--remap-path-prefix=$cargoHome=/cargo"
        "--remap-path-prefix=$PWD=/studio"
    )
    if ($IsWindows) {
        $remap += $remap.Replace('\', '/')
        if ((rustc -vV) -match '^host: .+-msvc$') {
            $remap += '-Clink-arg=/PDBALTPATH:%_PDB%'
            if ($HOME -notmatch '\s') {
                $env:AWS_LC_SYS_CFLAGS = "$nativeFlags /experimental:deterministic /pathmap:$HOME=/home/build"
            }
        }
    }
    $env:CARGO_ENCODED_RUSTFLAGS = (@($flags) + $remap | Where-Object { $_ }) -join [char]31
    cargo build --locked --release --workspace @args
    if ($LASTEXITCODE) { throw 'Release build failed' }
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $existing
    $env:AWS_LC_SYS_CFLAGS = $nativeFlags
}
