#requires -Version 7.2
param(
    [string] $ReleaseDir = 'target/release',
    [string] $OutputDir = 'target/packages'
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
Set-Location (Join-Path $PSScriptRoot '..')

$target = (rustc -vV | Select-String '^host: (.+)$').Matches[0].Groups[1].Value
$metadata = cargo metadata --format-version 1 --locked --filter-platform $target | ConvertFrom-Json
if ($LASTEXITCODE) { throw 'Could not read the Cargo workspace' }
$studio = $metadata.packages | Where-Object name -EQ 'fay-pixel-studio'
$fonts = $metadata.packages | Where-Object name -EQ 'epaint_default_fonts'
$version = $studio.version
$name = "fay-pixel-studio-$version-$target"
$stageParent = [IO.Path]::GetFullPath((Join-Path $PWD 'target/package-stage'))
$stage = Join-Path $stageParent ([guid]::NewGuid().ToString())
$root = Join-Path $stage $name
$bin = $root
$suffix = if ($IsWindows) { '.exe' } else { '' }
$player = "fay-player$suffix"
$editor = "fay-pixel-studio$suffix"
$extension = if ($IsWindows) { '.zip' } else { '.tar.gz' }
$archive = Join-Path $OutputDir "$name$extension"
if (Test-Path -LiteralPath $archive) { throw "Archive already exists at $archive" }

New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null
New-Item -ItemType Directory -Path "$root/licenses" | Out-Null
if ($IsMacOS) {
    $bundle = Join-Path $root 'Fay Pixel Studio.app/Contents'
    $bin = Join-Path $bundle 'MacOS'
    New-Item -ItemType Directory -Path $bin | Out-Null
    (Get-Content -Raw "$PSScriptRoot/Info.plist").Replace('@VERSION@', $version) |
        Set-Content -Encoding utf8NoBOM "$bundle/Info.plist"
    plutil -lint "$bundle/Info.plist"
    if ($LASTEXITCODE) { throw 'Invalid application metadata' }
}
Copy-Item -LiteralPath "$ReleaseDir/$editor" -Destination $bin
Copy-Item -LiteralPath "$ReleaseDir/$player" -Destination $root
Copy-Item -LiteralPath 'docs/getting-started.md' -Destination $root
Copy-Item -LiteralPath 'plugins/sources/fonts/OFL-Tiny5.txt', 'plugins/sources/fonts/OFL-Interface.txt' -Destination "$root/licenses"
Copy-Item -LiteralPath 'plugins/bk-light/LICENSE-BK-LIGHT.txt' -Destination "$root/licenses"
$fontDir = Join-Path (Split-Path $fonts.manifest_path) 'fonts'
foreach ($file in 'Hack-Regular.txt', 'OFL.txt', 'UFL.txt', 'emoji-icon-font-mit-license.txt') {
    Copy-Item -LiteralPath (Join-Path $fontDir $file) -Destination "$root/licenses"
}
Copy-Item -LiteralPath LICENSE, THIRD_PARTY.md, THIRD-PARTY.txt -Destination $root
$rustDocs = Join-Path (rustc --print sysroot) 'share/doc/rust'
New-Item -ItemType Directory -Path "$root/licenses/rust" | Out-Null
Copy-Item -LiteralPath "$rustDocs/COPYRIGHT-library.html" -Destination "$root/licenses/rust"
Copy-Item -LiteralPath "$rustDocs/licenses" -Destination "$root/licenses/rust" -Recurse

# Preserve the exact source archives for components with source availability terms.
$lock = Get-Content -Raw -LiteralPath Cargo.lock
foreach ($pkg in $metadata.packages | Where-Object name -In 'option-ext', 'wayland-protocols-plasma') {
    $id = "$($pkg.name)-$($pkg.version)"
    $registry = Get-Item -LiteralPath (Split-Path (Split-Path $pkg.manifest_path))
    $source = Join-Path $registry.Parent.Parent.FullName "cache/$($registry.Name)/$id.crate"
    $hash = (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash.ToLowerInvariant()
    $entry = $lock -split '\[\[package\]\]' | Where-Object {
        $_.Contains(('name = "{0}"' -f $pkg.name)) -and
        $_.Contains(('version = "{0}"' -f $pkg.version)) -and
        $_.Contains(('source = "{0}"' -f $pkg.source))
    }
    if (!$entry -or !$entry.Contains(('checksum = "{0}"' -f $hash))) { throw "Unverified source for $id" }
    Copy-Item -LiteralPath $source -Destination "$root/licenses"
}
New-Item -ItemType Directory -Path "$root/north-pole" | Out-Null
Copy-Item -LiteralPath 'projects/north-pole/north-pole.json' -Destination "$root/north-pole"
foreach ($file in '01 Winter Village.gif', '02 Midnight Sleigh.gif', '03 Ho Ho Ho.gif',
                  '04 Skate Break.gif', '05 Surprise Gifts.gif', '06 Merry Xmas.gif') {
    Copy-Item -LiteralPath "projects/north-pole/$file" -Destination "$root/north-pole"
}
& "$root/$player" "$root/north-pole/north-pole.json"
if ($LASTEXITCODE) { throw 'Bundled playlist failed to compile' }

if ($IsWindows) {
    Compress-Archive -LiteralPath $root -DestinationPath $archive
} else {
    tar -czf $archive -C $stage $name
    if ($LASTEXITCODE) { throw 'Failed to create portable package' }
}
Get-FileHash -LiteralPath $archive -Algorithm SHA256
$resolved = (Resolve-Path -LiteralPath $stage).Path
if ($resolved -ne $stage -or (Split-Path $resolved) -ne $stageParent) {
    throw "Unexpected staging directory: $resolved"
}
Remove-Item -LiteralPath $resolved -Recurse -Force
