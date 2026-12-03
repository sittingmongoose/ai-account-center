using System;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;

namespace CCSBar;

public static class SecureStore
{
    public static readonly string StateDirectory = Environment.GetEnvironmentVariable("AAC_TRAY_STATE_DIR") is { Length: > 0 } isolated && Path.IsPathFullyQualified(isolated)
        ? isolated : Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "CCS Bar");
    public static readonly string SettingsPath = Path.Combine(StateDirectory, "connection.dpapi");
    private static readonly byte[] Entropy = Encoding.UTF8.GetBytes("CCSBar/dashboard-connection/v1");
    private static readonly JsonSerializerOptions StoreJson = new(Formatting.Json) { DefaultIgnoreCondition = System.Text.Json.Serialization.JsonIgnoreCondition.WhenWritingNull };

    public static string RollbackPath(string path) => Path.Combine(Path.GetDirectoryName(Path.GetFullPath(path))!, "connection.v1-rollback.dpapi");

    [StructLayout(LayoutKind.Sequential)] private struct DataBlob { public int Length; public IntPtr Data; }
    [DllImport("crypt32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    [return: MarshalAs(UnmanagedType.Bool)] private static extern bool CryptProtectData(ref DataBlob input, string? description, ref DataBlob entropy, IntPtr reserved, IntPtr prompt, int flags, out DataBlob output);
    [DllImport("crypt32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    [return: MarshalAs(UnmanagedType.Bool)] private static extern bool CryptUnprotectData(ref DataBlob input, IntPtr description, ref DataBlob entropy, IntPtr reserved, IntPtr prompt, int flags, out DataBlob output);
    [DllImport("kernel32.dll")] private static extern IntPtr LocalFree(IntPtr data);

    public static ConnectionSettings? Load() => Load(SettingsPath);

    public static ConnectionSettings? Load(string path)
    {
        if (!File.Exists(path)) return null;
        byte[] decrypted = Transform(File.ReadAllBytes(path), false);
        try
        {
            var settings = JsonSerializer.Deserialize<ConnectionSettings>(decrypted, Formatting.Json);
            settings?.ValidateStored();
            return settings;
        }
        finally { CryptographicOperations.ZeroMemory(decrypted); }
    }

    public static void KeepRollback(string path)
    {
        var rollback = RollbackPath(path);
        var temporary = rollback + ".tmp-" + Guid.NewGuid().ToString("N");
        try
        {
            File.Copy(path, temporary, true);
            File.SetLastWriteTimeUtc(temporary, DateTime.UtcNow);
            File.Move(temporary, rollback, true);
        }
        finally { if (File.Exists(temporary)) File.Delete(temporary); }
    }

    public static void RestoreRollback(string path)
    {
        var rollback = RollbackPath(path);
        if (!File.Exists(rollback)) return;
        File.Move(rollback, path, true);
    }

    public static void DeleteRollback(string path)
    {
        var rollback = RollbackPath(path);
        if (File.Exists(rollback)) File.Delete(rollback);
    }

    public static TimeSpan? RollbackAge(string path)
    {
        var rollback = RollbackPath(path);
        return File.Exists(rollback) ? DateTime.UtcNow - File.GetLastWriteTimeUtc(rollback) : null;
    }

    public static ConnectionSettings? LoadRollback(string path) => File.Exists(RollbackPath(path)) ? Load(RollbackPath(path)) : null;

    public static void Save(ConnectionSettings settings) => Save(settings, SettingsPath);

    public static void Save(ConnectionSettings settings, string path)
    {
        settings.ValidateStored();
        if (settings.IsPaired && settings.HasPassword) throw new ArgumentException("A paired connection never stores the password.");
        var bytes = JsonSerializer.SerializeToUtf8Bytes(settings, StoreJson);
        try
        {
            var encrypted = Transform(bytes, true);
            Directory.CreateDirectory(Path.GetDirectoryName(Path.GetFullPath(path))!);
            var temporary = path + ".tmp-" + Guid.NewGuid().ToString("N");
            try
            {
                File.WriteAllBytes(temporary, encrypted);
                File.Move(temporary, path, true);
            }
            finally { if (File.Exists(temporary)) File.Delete(temporary); }
        }
        finally { CryptographicOperations.ZeroMemory(bytes); }
    }

    internal static string[] StoredKeysForCheck(string path)
    {
        byte[] decrypted = Transform(File.ReadAllBytes(path), false);
        try
        {
            using var json = JsonDocument.Parse(decrypted);
            var keys = new System.Collections.Generic.List<string>();
            foreach (var property in json.RootElement.EnumerateObject()) keys.Add(property.Name);
            return keys.ToArray();
        }
        finally { CryptographicOperations.ZeroMemory(decrypted); }
    }

    internal static bool CheckRoundTrip(byte[] plaintext)
    {
        var ciphertext = Transform(plaintext, true);
        var decoded = Transform(ciphertext, false);
        try { return ciphertext.AsSpan().IndexOf(plaintext.AsSpan()) < 0 && CryptographicOperations.FixedTimeEquals(plaintext, decoded); }
        finally { CryptographicOperations.ZeroMemory(decoded); }
    }

    private static byte[] Transform(byte[] bytes, bool protect)
    {
        var input = MakeBlob(bytes);
        var entropy = MakeBlob(Entropy);
        var output = new DataBlob();
        try
        {
            var ok = protect
                ? CryptProtectData(ref input, null, ref entropy, IntPtr.Zero, IntPtr.Zero, 1, out output)
                : CryptUnprotectData(ref input, IntPtr.Zero, ref entropy, IntPtr.Zero, IntPtr.Zero, 1, out output);
            if (!ok) throw new Win32Exception(Marshal.GetLastWin32Error(), "Windows could not unlock the dashboard connection.");
            var result = new byte[output.Length];
            Marshal.Copy(output.Data, result, 0, result.Length);
            return result;
        }
        finally
        {
            ClearBlob(input); ClearBlob(entropy);
            if (output.Data != IntPtr.Zero)
            {
                for (int i = 0; i < output.Length; i++) Marshal.WriteByte(output.Data, i, 0);
                LocalFree(output.Data);
            }
        }
    }

    private static DataBlob MakeBlob(byte[] bytes)
    {
        var data = Marshal.AllocHGlobal(bytes.Length);
        Marshal.Copy(bytes, 0, data, bytes.Length);
        return new DataBlob { Length = bytes.Length, Data = data };
    }

    private static void ClearBlob(DataBlob blob)
    {
        if (blob.Data == IntPtr.Zero) return;
        for (int i = 0; i < blob.Length; i++) Marshal.WriteByte(blob.Data, i, 0);
        Marshal.FreeHGlobal(blob.Data);
    }
}
