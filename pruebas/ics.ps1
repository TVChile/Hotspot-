# Monta un "cliente" (contenedor) detras de la Conexion compartida clasica, activada como lo hace ElPaso.
$ErrorActionPreference = "Continue"
New-VMSwitch -Name prueba -SwitchType Internal | Out-Null
Start-Sleep 5
$id = (Get-HnsNetwork | Where-Object Name -eq prueba).ID
$pub = (Get-NetRoute 0.0.0.0/0 | Select-Object -First 1).InterfaceAlias
$m = New-Object -ComObject HNetCfg.HNetShare
foreach ($par in @($pub, 0), @("vEthernet (prueba)", 1)) {
  foreach ($c in $m.EnumEveryConnection) {
    if ($m.NetConnectionProps.Invoke($c).Name -eq $par[0]) {
      $m.INetSharingConfigurationForINetConnection.Invoke($c).EnableSharing($par[1]); "compartir: $par"
    }
  }
}
Start-Sleep 4
docker network create -d internal --subnet 192.168.137.0/24 --gateway 192.168.137.1 -o com.docker.network.windowsshim.hnsid=$id cliente
Start-Sleep 3
Get-NetIPAddress -AddressFamily IPv4 | Format-Table IPAddress, InterfaceAlias, PrefixLength
Get-NetIPInterface -AddressFamily IPv4 | Format-Table InterfaceAlias, Forwarding
Get-NetNat
Get-HnsNetwork | ConvertTo-Json -Depth 4 | Select-Object -First 60
docker run --rm --network cliente --dns 8.8.8.8 mcr.microsoft.com/windows/nanoserver:ltsc2022 cmd /c "ipconfig & ping -n 4 192.168.137.1 & ping -n 6 8.8.8.8"
exit 0
