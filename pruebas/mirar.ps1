# Muestra que ve WinDivert en cada capa mientras un cliente descarga.
Add-Type -TypeDefinition @'
using System; using System.Collections.Concurrent; using System.Runtime.InteropServices; using System.Threading;
public class Mirar {
  const string D = @"C:\Program Files\ElPaso\WinDivert.dll";
  [DllImport(D, SetLastError=true)] static extern IntPtr WinDivertOpen(string f, int l, short p, ulong fl);
  [DllImport(D)] static extern bool WinDivertRecv(IntPtr h, byte[] b, uint n, out uint r, byte[] a);
  public static ConcurrentDictionary<string,long> C = new ConcurrentDictionary<string,long>();
  public static void Abrir(string f, int capa) {
    var h = WinDivertOpen(f, capa, 0, 1); 
    C["capa " + capa + " abierta=" + (h != (IntPtr)(-1)) + " err=" + Marshal.GetLastWin32Error()] = 0;
    var t = new Thread(() => { var b = new byte[70000]; var a = new byte[80]; uint n;
      while (WinDivertRecv(h, b, 70000, out n, a)) if (b[0]>>4 == 4)
        C.AddOrUpdate(string.Format("capa {0} salida={1} {2}.{3}.{4}.{5} > {6}.{7}.{8}.{9}", capa, (a[10]>>1)&1, b[12],b[13],b[14],b[15],b[16],b[17],b[18],b[19]), n, (k,v)=>v+n); });
    t.IsBackground = true; t.Start(); }
}
'@
[Mirar]::Abrir("true", 1); [Mirar]::Abrir("true", 0)
Start-Sleep 1
foreach ($red in "cliente", "nat") {
  "--- $red"
  [Mirar]::C.Clear()
  docker run --rm --network $red --dns 8.8.8.8 mcr.microsoft.com/windows/nanoserver:ltsc2022 curl.exe -s -o NUL -m 30 -w "%{http_code} %{size_download} bytes a %{speed_download} B/s\n" "https://speed.cloudflare.com/__down?bytes=3000000"
  [Mirar]::C.GetEnumerator() | Sort-Object Value -Descending | Select-Object -First 14 | Format-Table Value, Key -AutoSize
}
exit 0
