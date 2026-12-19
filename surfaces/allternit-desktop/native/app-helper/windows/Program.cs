using System;
using System.IO;
using System.Windows.Forms;
using System.Text.Json;
using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.WinForms;

namespace AccountApp;

internal sealed record Client(string Name, string Slug);
internal static class Program {
    [STAThread]
    static void Main() {
        ApplicationConfiguration.Initialize();
        var client = JsonSerializer.Deserialize<Client>(File.ReadAllText(Path.Combine(AppContext.BaseDirectory, "client.json")))!;
        if (!System.Text.RegularExpressions.Regex.IsMatch(client.Slug, "^[a-z0-9]{1,32}$")) return;
        var home = new Uri($"https://ai.allternit.com/app/{client.Slug}");
        var app = new Form { Text = client.Name, Width = 1180, Height = 800, StartPosition = FormStartPosition.CenterScreen };
        var view = new WebView2 { Dock = DockStyle.Fill };
        var retry = new Button { Dock = DockStyle.Fill, Text = "Opening " + client.Name, Enabled = false };
        app.Controls.Add(view);
        app.Controls.Add(retry);
        retry.BringToFront();
        async void Open(object? sender, EventArgs args) {
            retry.Enabled = false;
            try {
                if (view.CoreWebView2 == null) {
                    var path = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                        "Allternit", "Clients", client.Slug);
                    var env = await CoreWebView2Environment.CreateAsync(null, path);
                    await view.EnsureCoreWebView2Async(env);
                    var core = view.CoreWebView2;
                    core.Settings.AreDevToolsEnabled = false;
                    core.Settings.AreHostObjectsAllowed = false;
                    core.Settings.IsWebMessageEnabled = false;
                    core.NavigationStarting += (_, e) => {
                        if (!Uri.TryCreate(e.Uri, UriKind.Absolute, out var target) ||
                            target.Scheme != "https" || !target.IsDefaultPort ||
                            (target.Host != home.Host && target.Host != "accounts.allternit.com"))
                            e.Cancel = true;
                    };
                    core.NewWindowRequested += (_, e) => {
                        e.Handled = true;
                        if (e.IsUserInitiated && Uri.TryCreate(e.Uri, UriKind.Absolute, out var url) &&
                            url.Scheme == "https" && url.IsDefaultPort && url.Host == "ai.allternit.com")
                            core.Navigate(url.AbsoluteUri);
                    };
                    core.NavigationCompleted += (_, e) => {
                        if (e.IsSuccess) { retry.Visible = false; return; }
                        retry.Text = "Could not open this app. Check the connection and retry.";
                        retry.Enabled = retry.Visible = true;
                    };
                }
                view.CoreWebView2.Navigate(home.AbsoluteUri);
            } catch (Exception) {
                retry.Text = "Check that Microsoft Edge WebView2 is installed. Click to retry.";
                retry.Enabled = retry.Visible = true;
            }
        }
        retry.Click += Open;
        app.Shown += Open;
        Application.Run(app);
    }
}
