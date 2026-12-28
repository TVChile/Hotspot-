# Monta un "cliente" (contenedor) detras de la Conexion compartida a Internet real de Windows.
$ErrorActionPreference = "Continue"
docker network create -d internal --subnet 192.168.137.0/24 --gateway 192.168.137.1 cliente
Start-Sleep 3
# El adaptador que crea Docker esta oculto para la conexion compartida: se anade uno normal al mismo conmutador.
$viejo = Get-NetIPAddress -IPAddress 192.168.137.1
$sw = Get-VMNetworkAdapter -ManagementOS | Where-Object { $viejo.InterfaceAlias -like "*$($_.Name)*" }
"conmutador: $($sw.SwitchName)"
$viejo | Remove-NetIPAddress -Confirm:$false
Add-VMNetworkAdapter -ManagementOS -SwitchName $sw.SwitchName -Name clientes
Start-Sleep 5
$priv = "vEthernet (clientes)"
$pub = (Get-NetRoute 0.0.0.0/0 | Sort-Object { $_.RouteMetric + $_.InterfaceMetric } | Select-Object -First 1).InterfaceAlias
"privada: $priv   publica: $pub"
Set-Service SharedAccess -StartupType Manual
$m = New-Object -ComObject HNetCfg.HNetShare
"conexiones: " + (($m.EnumEveryConnection | ForEach-Object { $m.NetConnectionProps.Invoke($_).Name }) -join ", ")
foreach ($c in $m.EnumEveryConnection) {
  $n = $m.NetConnectionProps.Invoke($c).Name
  if ($n -eq $pub) { $m.INetSharingConfigurationForINetConnection.Invoke($c).EnableSharing(0); "compartida: $n" }
}
foreach ($c in $m.EnumEveryConnection) {
  $n = $m.NetConnectionProps.Invoke($c).Name
  if ($n -eq $priv) { $m.INetSharingConfigurationForINetConnection.Invoke($c).EnableSharing(1); "red de clientes: $n" }
}
Start-Sleep 5
Get-Service SharedAccess | Format-Table Name, Status
Get-NetIPAddress -AddressFamily IPv4 | Format-Table IPAddress, InterfaceAlias, PrefixLength
docker run --rm --network cliente --dns 8.8.8.8 mcr.microsoft.com/windows/nanoserver:ltsc2022 cmd /c "ipconfig & ping -n 2 192.168.137.1 & ping -n 2 8.8.8.8"
exit 0
