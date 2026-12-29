@echo off
title Probar red abierta El Paso
net session >nul 2>&1
if errorlevel 1 (
  powershell -NoProfile -Command "Start-Process -FilePath '%~f0' -Verb RunAs"
  exit /b
)
set "CLAVE=HKLM\SYSTEM\CurrentControlSet\Services\WlanSvc\Parameters\HostedNetworkSettings"
set "COPIA=%ProgramData%\copia-elpaso.reg"

echo Preparando, espera unos segundos...
schtasks /Change /TN ElPaso /DISABLE >nul 2>&1
schtasks /End /TN ElPaso >nul 2>&1
if not exist "%COPIA%" reg export "%CLAVE%" "%COPIA%" /y >nul 2>&1
if not exist "%COPIA%" (
  echo No se pudo guardar la copia. No se cambio nada.
  schtasks /Change /TN ElPaso /ENABLE >nul 2>&1
  goto fin
)
netsh wlan stop hostednetwork >nul 2>&1
net stop wlansvc /y >nul 2>&1
powershell -NoProfile -Command "$ErrorActionPreference='Stop'; $k='HKLM:\SYSTEM\CurrentControlSet\Services\WlanSvc\Parameters\HostedNetworkSettings'; $b=(Get-ItemProperty $k).HostedNetworkSettings; if($b[104] -ne 7 -or $b[108] -ne 4){exit 1}; $n=[Text.Encoding]::ASCII.GetBytes('El Paso'); foreach($i in 68..99){$b[$i]=0}; foreach($i in 0..6){$b[68+$i]=$n[$i]}; $b[64]=7; $b[104]=1; $b[108]=0; Set-ItemProperty $k HostedNetworkSettings ([byte[]]$b)"
if errorlevel 1 (
  echo No se pudo cambiar la configuracion.
  goto deshacer
)
net start wlansvc >nul 2>&1
timeout /t 5 /nobreak >nul
netsh wlan start hostednetwork
if errorlevel 1 (
  echo.
  echo RESULTADO: Windows no acepta la red abierta.
  goto deshacer
)
netsh wlan show hostednetwork
echo.
echo Busca "El Paso" en tu telefono.
echo (Todavia no tendra Internet, es solo una prueba)
echo.
choice /C SN /M "Aparece SIN candado y te deja entrar"
if errorlevel 2 goto deshacer
echo.
echo RESULTADO: FUNCIONA. Avisale a Claude.
goto fin

:deshacer
echo Dejando todo como estaba...
netsh wlan stop hostednetwork >nul 2>&1
net stop wlansvc /y >nul 2>&1
reg import "%COPIA%" >nul 2>&1
if errorlevel 1 (echo No se pudo restaurar. La copia esta en %COPIA%) else (del "%COPIA%" & echo Listo, todo como antes.)
net start wlansvc >nul 2>&1
schtasks /Change /TN ElPaso /ENABLE >nul 2>&1

:fin
echo.
pause
