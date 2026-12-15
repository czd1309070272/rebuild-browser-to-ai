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
function Read-Form {
    $lines=Invoke-View read --budget 24000
    if($lines -notcontains $url -or $lines -match 'LOGIN FORM|人机验证|验证码'){throw 'page changed or human review required'}
    $lines
}
function Get-Control($pattern){
    for($j=0;$j -lt 5;$j++){
        $page=(Read-Form) -join ' '
        $hits=[regex]::Matches($page,$pattern)
        if($hits.Count -eq 1){return $hits[0].Groups[1].Value}
        if($hits.Count -gt 1){throw "ambiguous control $pattern"}
        Start-Sleep -Milliseconds 200
    }
    throw "missing control $pattern"
}
function Select-Control($pattern){
    $id=Get-Control $pattern
    Invoke-View click $id | Out-Null
}
function Show-Time($stage){Write-Output "$stage $($timer.ElapsedMilliseconds) ms cumulative"}
if(!((Invoke-Aib status) -match ('^'+[regex]::Escape($c.session)+': running \(pid \d+, at '+[regex]::Escape($url)+'(?=,|\))'))){throw 'expected open UAT draft'}
$pkg=@(Invoke-View plugin list | ConvertFrom-Json | ForEach-Object {$_} | Where-Object {$_.id -eq 'batch-select' -and $_.enabled})
if($pkg.Count -ne 1 -or $pkg[0].digest -ne $c.digest){throw 'unexpected plugin'}
if([datetime]$c.sendAt -le (Get-Date)){throw 'choose a future test time'}
$timer=[Diagnostics.Stopwatch]::StartNew()
Invoke-View open $url | Out-Null
$target=Get-Control '\[(\d+) input text placeholder="请选择员工"\]'
Show-Time reload
Invoke-View type $target $c.filter | Out-Null
Start-Sleep -Milliseconds 550
$key='skill'+[DateTime]::UtcNow.Ticks
$file=Join-Path $env:AIB_HOME "$key.txt"
try{
    [IO.File]::WriteAllLines($file,[string[]]$c.employees,[Text.UTF8Encoding]::new($false))
    $cmd=@('--session',$c.session,'plugin','run','--match','--task','批量选择','--component','cascader','--target',$target,'--file',$file)
    $p=Invoke-Aib @cmd --preview | ConvertFrom-Json
    if(!$p.preview -or $p.digest -ne $c.digest -or $p.matched -ne $c.employees.Count -or $p.selected -ne 0 -or $p.skipped.Count){throw 'employee preview mismatch'}
    Invoke-Aib plugin grant batch-select --preview-id $p.task --task-id $key | Out-Null
    $sw=[Diagnostics.Stopwatch]::StartNew()
    $r=Invoke-Aib @cmd --apply --task-id $key | ConvertFrom-Json
    if($r.added -ne $p.matched -or $r.rowsDigest -ne $p.rowsDigest -or $r.task -ne $key){throw 'wrong receipt'}
    Write-Output "batch-select $key added=$($r.added) apply=$($sw.ElapsedMilliseconds) ms"
}finally{Remove-Item -LiteralPath $file -ErrorAction SilentlyContinue}
Invoke-View press Escape | Out-Null
Show-Time employees
$title=Get-Control '\[(\d+) input text placeholder="请输入，群发名字仅内部可见"'
$body=Get-Control '\[(\d+) textarea placeholder="请输入内容"'
Invoke-View fill "$title=$($c.title)" "$body=$($c.body)" | Out-Null
Select-Control '\[(\d+) toggle radio: 定时发送\]'
$dates=[regex]::Matches(((Read-Form) -join ' '),'\[(\d+) input text placeholder="选择日期时间"')
if($dates.Count -ne 2){throw 'ambiguous date inputs'}
Invoke-View type $dates[0].Groups[1].Value $c.sendAt | Out-Null
Invoke-View press Tab | Out-Null
Invoke-View type $dates[1].Groups[1].Value $c.endAt | Out-Null
Invoke-View press Tab | Out-Null
Show-Time timing
Select-Control '\[(\d+) toggle radio: 指定客户\]'
Select-Control '\[(\d+) input text placeholder="请选择" readonly\]'
Select-Control ('\[(\d+) click: '+[regex]::Escape($c.tag)+'\]')
Invoke-View press Escape | Out-Null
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
