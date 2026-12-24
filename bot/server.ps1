# 本機測試伺服器：平坦世界，不驗證帳號，所以只讓這台電腦連。
# 第一次執行會下載伺服器。資料放在 OneDrive 外面，世界檔才不會一直同步。
$ErrorActionPreference = 'Stop'
$dir = "$env:LOCALAPPDATA\mc-self-learn\server"
$jar = "$dir\server-26.4.1.jar"
$sha1 = '20079a472e74225dc17f924ae69eb7710b372f58'

# 26.4.1 要 Java 25。Minecraft 啟動器自己帶了一份，找不到才用 PATH 裡的
$java = Get-ChildItem "$env:LOCALAPPDATA\Packages\Microsoft.4297127D64EC6_8wekyb3d8bbwe\LocalCache\Local\runtime\java-runtime-epsilon\*\*\bin\java.exe" -ErrorAction SilentlyContinue |
    Select-Object -First 1 -ExpandProperty FullName
if (-not $java) { $java = 'java' }

New-Item -ItemType Directory -Force $dir | Out-Null
if (-not (Test-Path $jar)) {
    curl.exe -fL -o "$jar.part" "https://piston-data.mojang.com/v1/objects/$sha1/server.jar"
    if ((Get-FileHash "$jar.part" -Algorithm SHA1).Hash -ne $sha1) { throw '伺服器檔案下載不完整，請再執行一次' }
    Move-Item "$jar.part" $jar
}
if (-not (Test-Path "$dir\server.properties")) {
    # spawn-protection=0：不然一般玩家不能挖出生點附近的方塊
    @'
online-mode=false
white-list=false
server-ip=127.0.0.1
level-type=minecraft\:flat
generate-structures=false
spawn-protection=0
'@ | Set-Content "$dir\server.properties" -Encoding ascii
}

Push-Location $dir
try { & $java -Xmx2G -jar $jar nogui } finally { Pop-Location }
if (-not (Select-String 'eula=true' "$dir\eula.txt" -Quiet)) {
    Write-Host "還沒同意 Minecraft EULA（https://aka.ms/MinecraftEULA）。同意的話，把 $dir\eula.txt 裡的 false 改成 true，再執行一次。"
}
