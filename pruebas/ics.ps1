# Monta "clientes" (contenedores) detras de la Conexion compartida (ICS) y del NAT normal.
$ErrorActionPreference = "Continue"
docker network create -d ics --subnet 192.168.137.0/24 --gateway 192.168.137.1 cliente
docker network ls
Start-Sleep 5
Get-Service SharedAccess | Format-Table Name, Status
Get-NetIPAddress -AddressFamily IPv4 | Format-Table IPAddress, InterfaceAlias, PrefixLength
docker run --rm --network cliente --dns 8.8.8.8 mcr.microsoft.com/windows/nanoserver:ltsc2022 cmd /c "ipconfig & ping -n 2 192.168.137.1 & ping -n 2 8.8.8.8"
Get-VMSwitch | Format-Table Name, SwitchType
New-VMSwitch -Name prueba -SwitchType Internal | Out-Null
Start-Sleep 4
$m = New-Object -ComObject HNetCfg.HNetShare
"conexiones: " + (($m.EnumEveryConnection | ForEach-Object { $m.NetConnectionProps.Invoke($_).Name }) -join ", ")
docker network ls
Get-HnsNetwork | Format-Table Name, Type, ID
exit 0
