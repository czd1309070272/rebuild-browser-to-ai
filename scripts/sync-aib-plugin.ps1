# Explicit operator deployment over an existing trusted SSH profile. No installation over aib serve.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Aib,
    [Parameter(Mandatory)][string]$Folder,
    [Parameter(Mandatory)][string]$SshConfig,
    [Parameter(Mandatory)][ValidatePattern('^[A-Za-z0-9][A-Za-z0-9_.-]*$')][string]$Peer,
    [switch]$Enable
)
$ErrorActionPreference = 'Stop'
$manifest = Get-Content -LiteralPath (Join-Path $Folder 'plugin.json') -Raw -Encoding UTF8 | ConvertFrom-Json
$id = $manifest.id
$version = $manifest.version
if ($id -cnotmatch '^[a-z0-9-]{1,48}$' -or $version -notmatch '^\d+\.\d+\.\d+$') { throw 'Invalid id or version' }
$report = & $Aib plugin test $Folder | ConvertFrom-Json
if ($LASTEXITCODE -or !$report.pass) { throw 'Local verification failed' }
$hash = $report.digest
if ($hash -cnotmatch '^[a-f0-9]{64}$') { throw 'Invalid digest' }
$known = & $Aib plugin list --all | ConvertFrom-Json
if ($LASTEXITCODE -or !($known | Where-Object { $_.digest -eq $hash -and $_.installed })) { throw 'Install the verified version locally first' }
$site = ($known | Where-Object { $_.digest -eq $hash }).site
if (!$site) { throw 'Bind the local plugin to a site first' }
$encodedSite = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($site))
$sshOptions = @('-F', $SshConfig, '-o', 'BatchMode=yes', '-o', 'StrictHostKeyChecking=yes')
$stage = ".aib/plugin-inbox/$([guid]::NewGuid().ToString('N'))"
$mkdir = "`$ProgressPreference='SilentlyContinue'; [void](New-Item -ItemType Directory -Path '$stage' -ErrorAction Stop)"
$code = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($mkdir))
& ssh @sshOptions $Peer "powershell -NoProfile -NonInteractive -EncodedCommand $code"
if ($LASTEXITCODE) { throw 'Remote staging failed' }
$files = @((Resolve-Path -LiteralPath (Join-Path $Folder 'plugin.json')).Path,
           (Resolve-Path -LiteralPath (Join-Path $Folder 'main.js')).Path)
& scp @sshOptions @files "${Peer}:$stage/"
if ($LASTEXITCODE) { throw 'Transfer failed' }
$remote = @'
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$bin = '.\.aib\bin\aib.exe'
$folder = '__STAGE__'
try {
    $r = & $bin plugin test $folder | ConvertFrom-Json
    if ($LASTEXITCODE -or $r.digest -ne '__DIGEST__') { throw 'Remote verification failed' }
    $site = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('__SITE__'))
    & $bin plugin bind '__ID__' --site $site
    if ($LASTEXITCODE) { throw 'Remote site binding failed' }
    & $bin plugin install $folder --digest $r.digest
    if ($LASTEXITCODE) { throw 'Remote install failed' }
    if ('__ENABLE__' -eq 'True') {
        & $bin plugin enable '__KEY__'
        if ($LASTEXITCODE) { throw 'Remote enable failed' }
    }
} finally {
    Remove-Item -LiteralPath (Join-Path $folder 'plugin.json'), (Join-Path $folder 'main.js') -ErrorAction SilentlyContinue
    [IO.Directory]::Delete((Resolve-Path -LiteralPath $folder).Path, $false)
}
'@
$remote = $remote.Replace('__ID__',$id).Replace('__SITE__',$encodedSite).Replace('__STAGE__',$stage).Replace('__DIGEST__',$hash).Replace('__KEY__',"$id@$version").Replace('__ENABLE__',$Enable.ToString())
$code = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($remote))
& ssh @sshOptions $Peer "powershell -NoProfile -NonInteractive -EncodedCommand $code"
if ($LASTEXITCODE) { throw 'Remote deployment failed. Check installed and active versions before retrying.' }
