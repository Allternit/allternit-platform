using System.IO.Pipes;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Text;

namespace Allternit.DeviceHost;

/// <summary>
/// Named pipe \\.\pipe\allternit-device-&lt;SID&gt; (contract section 2, Windows):
/// one JSON object per line, UTF-8, "\n" ended; a line over 1 MB closes the
/// connection; replies may come out of order (the client matches by id).
/// Access: the current user only (PipeSecurity with one allow rule for the
/// user's SID, network logons denied); the first instance is created with
/// FirstPipeInstance so the host never joins a pipe someone else made first.
/// </summary>
internal sealed class PipeServer
{
    private const int MaxInstances = 8;
    private const int MaxLine = 1 << 20;
    private readonly string name;
    private readonly Host host;
    private bool first = true;

    public PipeServer(string name, Host host)
    {
        this.name = name;
        this.host = host;
    }

    public static string PipePath(string name) => @"\\.\pipe\" + name;

    private PipeSecurity Security()
    {
        var security = new PipeSecurity();
        var user = WindowsIdentity.GetCurrent().User!;
        security.SetOwner(user);
        security.AddAccessRule(new PipeAccessRule(user, PipeAccessRights.FullControl, AccessControlType.Allow));
        security.AddAccessRule(new PipeAccessRule(new SecurityIdentifier(WellKnownSidType.NetworkSid, null), PipeAccessRights.FullControl, AccessControlType.Deny));
        return security;
    }

    private NamedPipeServerStream NewInstance()
    {
        var options = PipeOptions.Asynchronous | PipeOptions.WriteThrough;
        if (first) options |= PipeOptions.FirstPipeInstance;
        first = false;
        return NamedPipeServerStreamAcl.Create(name, PipeDirection.InOut, MaxInstances, PipeTransmissionMode.Byte, options, 0, 0, Security());
    }

    public async Task RunAsync()
    {
        while (true)
        {
            var pipe = NewInstance();
            try
            {
                await pipe.WaitForConnectionAsync();
            }
            catch
            {
                pipe.Dispose();
                await Task.Delay(250);
                continue;
            }
            _ = Task.Run(() => Serve(pipe));
        }
    }

    private async Task Serve(NamedPipeServerStream pipe)
    {
        using var pipeLifetime = pipe;
        var writeLock = new SemaphoreSlim(1, 1);
        var line = new MemoryStream();
        var buf = new byte[16 * 1024];
        try
        {
            while (pipe.IsConnected)
            {
                var n = await pipe.ReadAsync(buf);
                if (n <= 0) break;
                var start = 0;
                for (var i = 0; i < n; i++)
                {
                    if (buf[i] != (byte)'\n') continue;
                    line.Write(buf, start, i - start);
                    start = i + 1;
                    var text = Encoding.UTF8.GetString(line.GetBuffer(), 0, (int)line.Length).Trim();
                    line.SetLength(0);
                    if (text.Length == 0) continue;
                    _ = Task.Run(async () =>
                    {
                        var reply = await host.Handle(text);
                        var bytes = Encoding.UTF8.GetBytes(reply + "\n");
                        await writeLock.WaitAsync();
                        try
                        {
                            if (pipe.IsConnected) await pipe.WriteAsync(bytes);
                        }
                        catch
                        {
                            // client went away; nothing to tell
                        }
                        finally
                        {
                            writeLock.Release();
                        }
                    });
                }
                line.Write(buf, start, n - start);
                if (line.Length > MaxLine) break; // contract: a line over 1 MB closes the connection
            }
        }
        catch
        {
            // broken pipe: the client reconnects
        }
    }
}
