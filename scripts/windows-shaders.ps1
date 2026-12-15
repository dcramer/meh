# Compiles GPUI's shaders with the compiler that comes with Windows. scripts/windows.sh
# runs this from WSL: windows-shaders.ps1 <shaders.hlsl> <folder>
param([string]$Source, [string]$To)
$ErrorActionPreference = "Stop"
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
using System.Text;
[ComImport, Guid("8BA5FB08-5195-40e2-AC58-0D989C3A0102"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
public interface Blob { [PreserveSig] IntPtr Pointer(); [PreserveSig] UIntPtr Size(); }
public static class Fxc {
    [DllImport("d3dcompiler_47.dll")]
    static extern int D3DCompile(byte[] source, UIntPtr length, [MarshalAs(UnmanagedType.LPStr)] string name, IntPtr defines, IntPtr include,
        [MarshalAs(UnmanagedType.LPStr)] string entry, [MarshalAs(UnmanagedType.LPStr)] string profile, uint flags, uint effects, out Blob code, out Blob errors);
    static byte[] Read(Blob blob) { var bytes = new byte[(int)blob.Size()]; Marshal.Copy(blob.Pointer(), bytes, 0, bytes.Length); return bytes; }
    public static byte[] Compile(byte[] source, string entry, string profile) {
        Blob code, errors;
        const uint O3 = 1 << 15;
        int result = D3DCompile(source, (UIntPtr)source.Length, "shaders.hlsl", IntPtr.Zero, IntPtr.Zero, entry, profile, O3, 0, out code, out errors);
        if (result < 0) throw new Exception(entry + ": " + (errors == null ? result.ToString("x") : Encoding.ASCII.GetString(Read(errors))));
        return Read(code);
    }
}
"@
$bytes = [IO.File]::ReadAllBytes($Source)
foreach ($module in "quad", "opaque_quad", "shadow", "path_tile", "underline", "monochrome_sprite", "subpixel_sprite", "polychrome_sprite") {
    foreach ($stage in @("vertex", "vs"), @("fragment", "ps")) {
        $code = [Fxc]::Compile($bytes, "$($module)_$($stage[0])", "$($stage[1])_4_1")
        [IO.File]::WriteAllBytes("$To\$($module)_$($stage[1]).cso", $code)
        "$($module)_$($stage[1]).cso $($code.Length)"
    }
}
