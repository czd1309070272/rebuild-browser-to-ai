param([string]$Exe = 'target-dev/release/aib.exe')
$ErrorActionPreference='Stop'
$binary=(Resolve-Path $Exe).Path
$homePath=Join-Path $env:TEMP ([guid]::NewGuid().ToString())
$oldHome=$env:AIB_HOME
$oldRemote=$env:AIB_REMOTE
$token=[guid]::NewGuid().ToString()
$socket=[Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback,0)
$socket.Start()
$address="127.0.0.1:$($socket.LocalEndpoint.Port)"
$socket.Stop()
$server=$null
try {
    $env:AIB_HOME=$homePath
    $env:AIB_REMOTE=$null
    $server=Start-Process -WindowStyle Hidden -FilePath $binary -ArgumentList @('serve','--listen',$address,'--token',$token) -PassThru
    Start-Sleep 2
    if ($server.HasExited) { throw 'Server startup failed' }
    & $binary remote add baseline $address $token | Out-Null
    if ($LASTEXITCODE) { throw 'Register failed' }
    $ms=1..21 | ForEach-Object {
        (Measure-Command {
            & $binary remote ping baseline | Out-Null
            if ($LASTEXITCODE) { throw 'Ping failed' }
        }).TotalMilliseconds
    }
    $sorted=$ms | Sort-Object
    "p50=$($sorted[10]) p95=$($sorted[19]) size=$((Get-Item $binary).Length)"
    $server.Refresh()
    $c=$server.CPU
    $mem=1..30 | ForEach-Object {
        Start-Sleep 10
        $server.Refresh()
        if ($server.HasExited) { throw 'Server stopped' }
        $server.WorkingSet64
    }
    $mem | Measure-Object -Average -Maximum
    "cpu seconds=$($server.CPU-$c)"
} finally {
    if ($server -and !$server.HasExited) { $server.Kill(); $server.WaitForExit() }
    $env:AIB_HOME=$oldHome
    $env:AIB_REMOTE=$oldRemote
    if ((Test-Path -LiteralPath $homePath) -and ([IO.Path]::GetDirectoryName($homePath) -eq [IO.Path]::TrimEndingDirectorySeparator($env:TEMP))) {
        Remove-Item -LiteralPath $homePath -Recurse -Force
    }
}
