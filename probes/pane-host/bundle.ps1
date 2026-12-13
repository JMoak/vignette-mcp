$ErrorActionPreference = "Stop"
Push-Location (Join-Path $PSScriptRoot "../..")
try {
    cargo build --locked --release -p panes-mover -p pane-host
    if ($LASTEXITCODE -ne 0) { throw "Building the native pair failed" }

    $folder = New-Item -ItemType Directory -Path (Join-Path "target" ("preview-" + [guid]::NewGuid().ToString("N")))
    $hostFile = Copy-Item -LiteralPath "target/release/kw-pane-host.exe" -Destination $folder.FullName -PassThru
    $moverFile = Copy-Item -LiteralPath "target/release/kw-panes-mover.exe" -Destination $folder.FullName -PassThru

    $sums = foreach ($file in @($hostFile, $moverFile)) {
        (Get-FileHash -LiteralPath $file.FullName).Hash.ToLowerInvariant() + "  " + $file.Name
    }
    $manifest = Join-Path $folder.FullName "SHA256SUMS"
    [IO.File]::WriteAllText($manifest, ($sums -join [char]10) + [char]10, [Text.Encoding]::ASCII)
    $zip = $folder.FullName + ".zip"
    Compress-Archive -LiteralPath $hostFile.FullName,$moverFile.FullName,$manifest -DestinationPath $zip
    [PSCustomObject]@{
        Folder = $folder.FullName
        ManifestSHA256 = (Get-FileHash -LiteralPath $manifest).Hash.ToLowerInvariant()
        Archive = $zip
        ArchiveSHA256 = (Get-FileHash -LiteralPath $zip).Hash.ToLowerInvariant()
    }
} finally {
    Pop-Location
}
