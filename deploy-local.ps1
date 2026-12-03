$ErrorActionPreference = 'Stop'

$installDir = Join-Path $env:USERPROFILE 'bin/mameo'
$installedExe = Join-Path $installDir 'mameo.exe'
$targetDir = Join-Path $PSScriptRoot 'target'
$deploymentLock = [Threading.Mutex]::new($false, 'Local\mameo-deploy-local')
$ownsLock = $false
$stoppedMameo = $false
$files = @()

try {
    try {
        $ownsLock = $deploymentLock.WaitOne(0)
    } catch [Threading.AbandonedMutexException] {
        $ownsLock = $true
    }
    if (-not $ownsLock) { throw 'Another mameo deployment is in progress.' }

    Push-Location -LiteralPath $PSScriptRoot
    try {
        cargo build --locked --release --bin mameo --bin mameo-config --target-dir $targetDir
        if ($LASTEXITCODE -ne 0) { throw "Cargo build failed (exit $LASTEXITCODE)." }
    } finally {
        Pop-Location
    }

    New-Item -ItemType Directory -Path $installDir -Force | Out-Null
    $revision = [Guid]::NewGuid().ToString('N')
    foreach ($name in @('mameo.exe', 'mameo-config.exe')) {
        $file = @{
            Destination = Join-Path $installDir $name
            Staged = Join-Path $installDir ".$name.$revision.new"
            Backup = Join-Path $installDir ".$name.$revision.bak"
            Installed = $false
        }
        $files += $file
        Copy-Item -LiteralPath (Join-Path $targetDir "release/$name") -Destination $file.Staged
    }

    $running = Get-Process -Name mameo -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -eq $installedExe }
    foreach ($process in $running) {
        Stop-Process -InputObject $process
        $stoppedMameo = $true
        Wait-Process -InputObject $process -Timeout 10
    }

    foreach ($file in $files) {
        if (Test-Path -LiteralPath $file.Destination) {
            [IO.File]::Replace($file.Staged, $file.Destination, $file.Backup)
        } else {
            [IO.File]::Move($file.Staged, $file.Destination)
        }
        $file.Installed = $true
    }

    $started = Start-Process -FilePath $installedExe -WorkingDirectory $installDir -WindowStyle Hidden -PassThru
    if ($started.WaitForExit(1500)) { throw "mameo exited during startup (exit $($started.ExitCode))." }
    Write-Output "Installed both binaries in $installDir and started mameo (PID $($started.Id))."
} catch {
    foreach ($file in $files) {
        if (Test-Path -LiteralPath $file.Backup) {
            if (Test-Path -LiteralPath $file.Destination) {
                [IO.File]::Replace($file.Backup, $file.Destination, $file.Staged)
            } else {
                [IO.File]::Move($file.Backup, $file.Destination)
            }
        } elseif ($file.Installed) {
            Remove-Item -LiteralPath $file.Destination
        }
    }
    if ($stoppedMameo) {
        Start-Process -FilePath $installedExe -WorkingDirectory $installDir -WindowStyle Hidden
    }
    throw
} finally {
    foreach ($file in $files) {
        Remove-Item -LiteralPath $file.Staged -ErrorAction SilentlyContinue
    }
    if ($ownsLock) { $deploymentLock.ReleaseMutex() }
    $deploymentLock.Dispose()
}

foreach ($file in $files) {
    Remove-Item -LiteralPath $file.Backup -ErrorAction SilentlyContinue
}
