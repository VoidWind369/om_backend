# 放行 om_backend 的 8005 端口（需要管理员权限）
#
# 用法：右键「以管理员身份运行」，或在管理员 PowerShell 里执行：
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\allow_firewall.ps1
#
# 说明：
# - 本机网络位置是「公用网络」时，Windows 默认拒绝一切入站连接，所以规则覆盖
#   域/专用/公用三种配置，否则手机连不上。
# - 规则只开 TCP 8005 这一个端口，不影响其他服务。
# - 如果这台机器经常连外面的 WiFi，建议把常用网络改成「专用网络」，
#   再把下面 -Profile 改成 "Private, Domain"，公用环境下就不放行。

$port = 8005
$name = "om_backend $port"

$existing = Get-NetFirewallRule -DisplayName $name -ErrorAction SilentlyContinue
if ($existing) {
    Write-Host "规则「$name」已存在，重建以应用最新设置。" -ForegroundColor Yellow
    Remove-NetFirewallRule -DisplayName $name -ErrorAction SilentlyContinue
}

New-NetFirewallRule `
    -DisplayName $name `
    -Direction Inbound `
    -Action Allow `
    -Protocol TCP `
    -LocalPort $port `
    -Profile Domain, Private, Public `
    -Description "部落冲突联盟登记服务 Web 端口" | Out-Null
Write-Host "已放行 TCP $port（域/专用/公用）。" -ForegroundColor Green

Write-Host "`n局域网访问地址：" -ForegroundColor Cyan
Get-NetIPAddress -AddressFamily IPv4 |
    Where-Object { $_.IPAddress -notlike "127.*" -and $_.IPAddress -notlike "169.254.*" } |
    ForEach-Object { Write-Host ("  http://{0}:{1}/" -f $_.IPAddress, $port) }

Write-Host "`n提示：手机需与本机连同一个 WiFi；若路由器开了「AP 隔离」，同网段设备之间也互访不了。"
Write-Host "验证命令（在手机上打开浏览器即可，或在本机另开一个 PowerShell 执行）："
Write-Host "  Test-NetConnection -ComputerName 127.0.0.1 -Port $port"
