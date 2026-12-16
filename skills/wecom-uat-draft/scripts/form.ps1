param($c)
$ErrorActionPreference='Stop'
$ProgressPreference='SilentlyContinue'
if($env:COMPUTERNAME -ne $c.computer -or $c.submit -ne $false){throw 'wrong host or mode'}
$env:AIB_HOME=Join-Path $env:USERPROFILE '.aib'
Set-Location -LiteralPath $env:AIB_HOME
$url='https://retail-wecom-uat.shell.com.cn/newconstruction'
function Invoke-Aib {
    $result=& "$env:AIB_HOME\bin\aib.exe" @args
    if($LASTEXITCODE){throw "AIB failed at $($args[0])"}
    $result
}
function Invoke-View {Invoke-Aib --session $c.session @args}
# One response per action, scoped to this execution. Never replay an action to refresh.
$view=@{lines=$null}
function Set-FormView($lines) {
    $view.lines=$null
    if($lines -notcontains $url -or $lines -match 'LOGIN FORM|HUMAN VERIFICATION|人机验证|验证码|fill: \d+ of \d+ fields failed'){
        throw 'page changed, action failed or human review required'
    }
    $view.lines=$lines
}
function Read-Form {
    $view.lines=$null
    Set-FormView (Invoke-View read --fresh --budget 24000)
    $view.lines
}
function Invoke-FormAction {
    $view.lines=$null
    Set-FormView (Invoke-View @args --after-read --budget 24000)
}
function Get-Control($pattern,[int]$count=1,[int]$index=0){
    for($j=0;$j -lt 5;$j++){
        if(!$view.lines -or $j -gt 0){Read-Form | Out-Null}
        $hits=[regex]::Matches(($view.lines -join ' '),$pattern)
        if($hits.Count -eq $count){return $hits[$index].Groups[1].Value}
        if($hits.Count -gt $count){throw "ambiguous control $pattern"}
        if($j -lt 4){Start-Sleep -Milliseconds 200}
    }
    throw "missing control $pattern"
}
function Select-Control($pattern){
    $id=Get-Control $pattern
    Invoke-FormAction click $id
}
function Show-Time($stage){Write-Output "$stage $($timer.ElapsedMilliseconds) ms cumulative"}
if(!((Invoke-Aib status) -match ('^'+[regex]::Escape($c.session)+': running \(pid \d+, at '+[regex]::Escape($url)+'(?=,|\))'))){throw 'expected open UAT draft'}
$pkg=@(Invoke-View plugin list | ConvertFrom-Json | ForEach-Object {$_} | Where-Object {$_.id -eq 'batch-select' -and $_.enabled})
if($pkg.Count -ne 1 -or $pkg[0].digest -ne $c.digest){throw 'unexpected plugin'}
if([datetime]$c.sendAt -le (Get-Date)){throw 'choose a future test time'}
$timer=[Diagnostics.Stopwatch]::StartNew()
Set-FormView (Invoke-View open $url --budget 24000)
$target=Get-Control '\[(\d+) input text placeholder="请选择员工"\]'
Show-Time reload
Invoke-FormAction type $target $c.filter
Start-Sleep -Milliseconds 550
Read-Form | Out-Null
$target=Get-Control '\[(\d+) input text placeholder="请选择员工"'
$key='skill'+[DateTime]::UtcNow.Ticks
$file=Join-Path $env:AIB_HOME "$key.txt"
try{
    [IO.File]::WriteAllLines($file,[string[]]$c.employees,[Text.UTF8Encoding]::new($false))
    $cmd=@('--session',$c.session,'plugin','run','--match','--task','批量选择','--component','cascader','--target',$target,'--file',$file)
    $p=Invoke-Aib @cmd --preview | ConvertFrom-Json
    if(!$p.preview -or $p.digest -ne $c.digest -or $p.matched -ne $c.employees.Count -or $p.selected -ne 0 -or $p.skipped.Count){throw 'employee preview mismatch'}
    Invoke-Aib plugin grant batch-select --preview-id $p.task --task-id $key | Out-Null
    $sw=[Diagnostics.Stopwatch]::StartNew()
    $view.lines=$null
    $r=Invoke-Aib @cmd --apply --task-id $key | ConvertFrom-Json
    if($r.added -ne $p.matched -or $r.rowsDigest -ne $p.rowsDigest -or $r.task -ne $key){throw 'wrong receipt'}
    Write-Output "batch-select $key added=$($r.added) apply=$($sw.ElapsedMilliseconds) ms"
}finally{Remove-Item -LiteralPath $file -ErrorAction SilentlyContinue}
Invoke-FormAction press Escape
Show-Time employees
$title=Get-Control '\[(\d+) input text placeholder="请输入，群发名字仅内部可见"'
$body=Get-Control '\[(\d+) textarea placeholder="请输入内容"'
Invoke-FormAction fill "$title=$($c.title)" "$body=$($c.body)"
Select-Control '\[(\d+) toggle radio: 定时发送\]'
$datePattern='\[(\d+) input text placeholder="选择日期时间"'
Invoke-FormAction type (Get-Control $datePattern 2 0) $c.sendAt
Invoke-FormAction press Tab
Invoke-FormAction type (Get-Control $datePattern 2 1) $c.endAt
Invoke-FormAction press Tab
Show-Time timing
Select-Control '\[(\d+) toggle radio: 指定客户\]'
Select-Control '\[(\d+) input text placeholder="请选择" readonly\]'
Select-Control ('\[(\d+) click: '+[regex]::Escape($c.tag)+'\]')
Invoke-FormAction press Escape
Select-Control '\[(\d+) input text placeholder="开始日期"'
foreach($date in $c.start,$c.end){
    $d=[datetime]$date
    $month="$($d.Year) 年 $($d.Month) 月"
    $day=$d.Day
    Select-Control ($month+'(?:(?!\d{4} 年 \d+ 月).)*?\[(\d+) click: '+$day+'\]')
}
Select-Control '\[\d+ button: 清空\] \[(\d+) button: 确定\]'
Show-Time filters
Select-Control '\[(\d+) button: 从素材库选择\]'
Select-Control ('modal dialog "添加素材".*?\[(\d+) click: '+[regex]::Escape($c.asset)+'\]')
Select-Control 'modal dialog "添加素材".*?\[(\d+) button: 添加\]'
Show-Time attachment
Select-Control '\[(\d+) input text placeholder="请输入，群发名字仅内部可见"'
Select-Control '\[(\d+) button: 查看\]'
Start-Sleep -Milliseconds 500
$lines=Read-Form
$text=$lines -join ' '
$tags=($lines | Where-Object {$_ -match 'click: remove '}) -join ' '
foreach($path in $c.employees){if(!$tags.Contains("$path [")){throw 'selected employee missing'}}
foreach($value in @($c.title,$c.body,('remove '+$c.tag+' ×'),'指定客户 checked','否 checked',('素材库-图片 | ('+$c.asset+')'),'定时发送 checked',$c.sendAt,$c.endAt,($c.start+' 00:00:00'),($c.end+' 00:00:00'),'新建客户群发')){
    if(!$text.Contains($value)){throw 'field readback mismatch'}
}
if(!$text.Contains('添加时间 checked') -or !$text.Contains('企微客户标签 checked') -or [regex]::Matches($text,[regex]::Escape($c.body)).Count -lt 2){throw 'filter or preview mismatch'}
if($text -notmatch 'button: 查看\] \[\d+ button: (\d+)\]'){throw 'estimate unavailable'}
Write-Output "VERIFIED_NO_SUBMIT employees=$($r.added) customers=$($Matches[1])"
Show-Time verified
