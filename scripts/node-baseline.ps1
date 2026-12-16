$ErrorActionPreference='Stop'
$psi=[Diagnostics.ProcessStartInfo]::new((Resolve-Path target-dev/release/aib-node.exe).Path)
$psi.UseShellExecute=$false
$psi.CreateNoWindow=$true
$psi.RedirectStandardInput=$true
$psi.RedirectStandardOutput=$true
$proc=[Diagnostics.Process]::Start($psi)
try{
$req=@{version=1;id="h";site="fixture";action="health";deadline_ms=[DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()+30000;target=@{workspace="local";actor="operator";gateway="local";device="node";session="trial"}}
$proc.StandardInput.WriteLine(($req|ConvertTo-Json -Compress))
$proc.StandardOutput.ReadLine()
$proc.Refresh()
$start=$proc.CPU
$samples=1..30|ForEach-Object{Start-Sleep 10;$proc.Refresh();if($proc.HasExited){throw "early exit"};$proc.WorkingSet64}
$samples|Measure-Object -Average -Maximum
"CPU seconds=$($proc.CPU-$start)"
}finally{$proc.StandardInput.Close(); if(!$proc.WaitForExit(5000)){$proc.Kill()}}
