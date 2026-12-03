using System;
using System.Threading.Tasks;

namespace CCSBar;

public static class Pairing
{
    public static async Task<bool> ConfigureAsync(ConnectionSettings settings, string path)
    {
        settings.Validate();
        if (settings.HasPassword && !settings.IsPaired)
        {
            try
            {
                var origin = settings.ValidateAddress();
                var local = origin.Scheme != "http" || await LocalNetwork.ResolvesLocally(origin.Host, TimeSpan.FromSeconds(5)) == true;
                if (local)
                {
                    using var api = new AuthApi(origin, TimeSpan.FromSeconds(10));
                    var check = await api.Check();
                    if (check.SupportsPairing && check.CanPair && check.AccessMode == "login")
                    {
                        var installId = settings.InstallId is { Length: 36 } kept && Guid.TryParse(kept, out _) ? kept : StoredInstallId(path) ?? Guid.NewGuid().ToString("D");
                        var version = System.Reflection.Assembly.GetExecutingAssembly().GetName().Version?.ToString(3) ?? "1.0.0";
                        var answer = await api.Pair(settings.Username.Trim(), settings.Password!, Environment.MachineName, installId, version);
                        if (PairedDevice.From(answer) is { } device)
                        {
                            var paired = new ConnectionSettings
                            {
                                Version = 2, BaseURL = origin.GetLeftPart(UriPartial.Authority), Username = settings.Username.Trim(), DeviceId = device.DeviceId,
                                DeviceToken = device.Token, InstallId = installId, PairedAt = device.PairedAt ?? DateTimeOffset.UtcNow.ToString("O"), RotateAfter = device.RotateAfter,
                            };
                            using var keyed = new DashboardClient(paired);
                            var me = await keyed.DeviceMe();
                            paired.RotateAfter = me.RotateAfter ?? paired.RotateAfter;
                            SecureStore.Save(paired, path);
                            return true;
                        }
                    }
                }
            }
            catch (NotLocalNetworkException) { throw; }
            catch (Exception) {  }
        }
        SecureStore.Save(settings, path);
        return false;
    }

    private static string? StoredInstallId(string path)
    {
        try { return SecureStore.Load(path)?.InstallId is { Length: 36 } id && Guid.TryParse(id, out _) ? id : null; }
        catch (Exception) { return null; }
    }
}
