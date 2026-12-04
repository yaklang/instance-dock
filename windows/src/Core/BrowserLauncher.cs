#nullable enable
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Net.Sockets;
using System.Net;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using Newtonsoft.Json;
using Newtonsoft.Json.Linq;
using YTray.Models;

namespace YTray.Core
{
    /// <summary>
    /// Builds Chrome launch arguments and starts isolated browser instances.
    /// Mirrors macOS BrowserLauncher; on Windows we launch chrome.exe directly (no execv relay)
    /// and rely on the per-instance --user-data-dir + AUMID for taskbar separation.
    /// </summary>
    public static class BrowserLauncher
    {
        public const string ProxyAuthenticationBootstrapURL = "data:text/html,<title>YTray</title>";

        public static bool SupportsCommandLineExtensions(BrowserKind kind)
        {
            switch (kind)
            {
                case BrowserKind.Chrome:
                case BrowserKind.ChromeBeta:
                case BrowserKind.ChromeCanary:
                    return false;
                case BrowserKind.ChromeForTesting:
                case BrowserKind.Chromium:
                case BrowserKind.Edge:
                    return true;
                default:
                    return true;
            }
        }

        /// <summary>
        /// Unique owner of every resource created for one browser launch. Keeping the process,
        /// redirected log stream and taskbar controller in one disposable object prevents the
        /// three resources from drifting into different lifetimes.
        /// </summary>
        public sealed class LaunchResult : IDisposable
        {
            private readonly FileStream _logStream;
            private readonly CancellationTokenSource _initialization = new CancellationTokenSource();
            private int _disposed;
            private BrowserEnvironmentSession? _environmentSession;
            internal List<string> ExtensionPaths { get; set; } = new List<string>();
            internal bool LegacyExtensionLoadingExpected { get; set; }
            internal bool SuppressInstallOptions { get; set; }
            internal string? DeferredStartupURL { get; set; }

            internal Task InitializeExtensionsAsync() => ExtensionPaths.Count == 0 ? Task.CompletedTask
                : BrowserExtensionService.EnsureLoadedAsync(Instance.DebugPort, ExtensionPaths,
                    LegacyExtensionLoadingExpected, _initialization.Token, SuppressInstallOptions);

            internal bool EnvironmentConnected => Instance.SettingsSnapshot?.Environment?.RequiresPageEmulation != true
                || _environmentSession?.IsConnected == true;

            internal async Task InitializeEnvironmentAsync(Func<Task>? openInitialPage = null)
            {
                var environment = Instance.SettingsSnapshot?.Environment;
                if (environment?.RequiresPageEmulation != true) return;
                _environmentSession = new BrowserEnvironmentSession(environment, _initialization.Token);
                await _environmentSession.StartAsync(Instance.DebugPort, openInitialPage);
            }

            internal CancellationToken InitializationCancellation => _initialization.Token;
            internal void CancelInitialization() => _initialization.Cancel();

            public Process Process { get; }
            public BrowserInstance Instance { get; }
            public BrowserWindowTaskbarController? TaskbarController { get; private set; }

            internal LaunchResult(Process process, BrowserInstance instance,
                BrowserWindowTaskbarController? taskbarController, FileStream logStream)
            {
                Process = process ?? throw new ArgumentNullException(nameof(process));
                Instance = instance ?? throw new ArgumentNullException(nameof(instance));
                TaskbarController = taskbarController;
                _logStream = logStream ?? throw new ArgumentNullException(nameof(logStream));
            }

            internal void ReleaseTaskbarController()
            {
                var controller = TaskbarController;
                TaskbarController = null;
                try { controller?.Dispose(); }
                catch (Exception ex) { CrashGuard.Record("taskbar-controller-dispose", ex); }
            }

            internal BrowserWindowTaskbarController? TakeTaskbarController()
            {
                var controller = TaskbarController;
                TaskbarController = null;
                return controller;
            }

            public void Dispose()
            {
                if (Interlocked.Exchange(ref _disposed, 1) != 0) return;
                _initialization.Cancel();
                _environmentSession?.Dispose();
                _initialization.Dispose();
                ReleaseTaskbarController();
                try { Process.CancelOutputRead(); } catch { }
                try { Process.CancelErrorRead(); } catch { }
                try { Process.EnableRaisingEvents = false; } catch { }
                try { Process.Dispose(); } catch { }
                lock (_logStream)
                {
                    try { _logStream.Dispose(); } catch { }
                }
            }
        }

        internal static string BrowserUseFlags(string flags)
        {
            // Chromium can retain a stale native occlusion result after YTray moves
            // a managed window to the foreground. Browser Use confirms foreground
            // and tab selection separately for profiles it creates.
            const string option = "--disable-features=";
            const string occlusion = "CalculateNativeWinOcclusion";
            var lines = flags.Split('\n').Select(line => line.Trim()).Where(line => line.Length != 0).ToList();
            var index = lines.FindLastIndex(line => line.StartsWith(option, StringComparison.Ordinal));
            if (index < 0) lines.Add(option + occlusion);
            else
            {
                var disabled = lines[index].Substring(option.Length).Split(',');
                if (!disabled.Contains(occlusion, StringComparer.Ordinal))
                    lines[index] = option + string.Join(",", disabled.Append(occlusion).Where(feature => feature.Length != 0));
            }
            return string.Join("\n", lines);
        }

        public static List<string> BuildArguments(LaunchMode mode, LaunchSettings settings,
            string profilePath, int debugPort, List<BrowserPlugin> plugins,
            BrowserKind? runtimeKind = null, List<string>? internalExtensionPaths = null,
            bool restoreLastSession = false, Guid? managedInstanceId = null,
            string? instanceBadge = null, bool isNewProfile = true, bool deferExtensionStartup = false,
            string? runtimeVersion = null)
        {
            var arguments = new List<string>
            {
                $"--user-data-dir={profilePath}",
                "--remote-debugging-address=127.0.0.1",
                $"--remote-debugging-port={debugPort}",
                $"--remote-allow-origins=http://127.0.0.1:{debugPort}",
                "--no-first-run",
                "--no-default-browser-check",
                "--hide-crash-restore-bubble",
            };

            // Only initialize brand-new profiles. A restored profile may have a user-selected
            // theme, including when proxy authentication suppresses --restore-last-session.
            if (isNewProfile && !restoreLastSession && settings.ColorizeBrowserInstances
                && !string.IsNullOrWhiteSpace(instanceBadge))
                arguments.Add(BrowserIdentityColor.ThemeArgument(instanceBadge!));

            if (runtimeKind == BrowserKind.ChromeForTesting)
                arguments.Add("--disable-infobars");

            if (settings.IgnoreCertificateErrors)
                arguments.Add("--ignore-certificate-errors");
            if (settings.UseTestType)
                arguments.Add("--test-type");

            if (mode != LaunchMode.Isolated)
            {
                arguments.AddRange(new[]
                {
                    "--disable-background-networking", "--disable-component-update",
                    "--disable-default-apps", "--disable-sync", "--disable-translate",
                });
                if (settings.DisableNotifications) arguments.Add("--disable-notifications");
                if (settings.RestrictWebRTC)
                {
                    arguments.AddRange(new[]
                    {
                        "--disable-webrtc",
                        "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
                        "--webrtc-ip-handling-policy=disable_non_proxied_udp",
                    });
                }
                var proxy = (settings.ProxyServer ?? "").Trim();
                if (string.IsNullOrEmpty(proxy))
                    arguments.Add("--no-proxy-server");
                else
                    arguments.Add($"--proxy-server={proxy}");

                var paths = (internalExtensionPaths ?? new List<string>())
                    .Concat(plugins.Where(p => p.Enabled).Select(p => p.Path)).ToList();
                if (paths.Count > 0)
                {
                    var joined = string.Join(",", paths);
                    arguments.Add($"--disable-extensions-except={joined}");
                    arguments.Add($"--load-extension={joined}");
                }

                foreach (var line in (settings.AdditionalFlags ?? "").Split('\n'))
                {
                    var flag = line.Trim();
                    if (string.IsNullOrEmpty(flag)) continue;
                    if (!flag.StartsWith("--")) throw new YTrayException(YTrayError.InvalidFlag, flag);
                    if (LaunchSettings.BlockedCustomPrefixes.Any(p => flag.StartsWith(p)))
                        throw new YTrayException(YTrayError.InvalidFlag, flag);
                    arguments.Add(flag);
                }
            }

            var environment = settings.Environment;
            if (environment?.Language is string language && language.Length != 0)
            {
                arguments.RemoveAll(argument => argument.Equals("--lang", StringComparison.Ordinal) || argument.StartsWith("--lang=", StringComparison.Ordinal));
                arguments.Add("--lang=" + language);
            }
            if (environment?.WindowWidth is int width && environment.WindowHeight is int height)
            {
                arguments.RemoveAll(argument => argument.Equals("--window-size", StringComparison.Ordinal) || argument.StartsWith("--window-size=", StringComparison.Ordinal));
                arguments.Add($"--window-size={width},{height}");
            }

            var target = (settings.HomeURL ?? "").Trim();
            if (string.IsNullOrEmpty(target) || (!target.StartsWith("chrome://") && !Uri.IsWellFormedUriString(target, UriKind.Absolute)))
                throw new YTrayException(YTrayError.InvalidURL, target);
            if (deferExtensionStartup)
            {
                if (restoreLastSession) arguments.Add("--restore-last-session");
                arguments.Add("about:blank");
                return arguments;
            }
            var managedExtensionId = plugins
                .Where(plugin => plugin.Enabled && plugin.Name == ExtensionInstaller.ExtensionName)
                .Select(ExtensionInstaller.ChromiumExtensionId)
                .FirstOrDefault(id => !string.IsNullOrWhiteSpace(id));
            var managedExtensionLoaded = mode != LaunchMode.Isolated && managedInstanceId.HasValue
                && !string.IsNullOrWhiteSpace(instanceBadge) && managedExtensionId != null;
            if (restoreLastSession)
            {
                arguments.Add("--restore-last-session");
                if (managedExtensionLoaded)
                    arguments.Add(ManagedBrowserBootstrapURL(managedExtensionId!, managedInstanceId!.Value, instanceBadge!, target, true, settings.ProxyServer, runtimeKind, runtimeVersion, settings.EngineTarget));
                return arguments;
            }
            arguments.Add(managedExtensionLoaded
                ? ManagedBrowserBootstrapURL(managedExtensionId!, managedInstanceId!.Value, instanceBadge!, target, false, settings.ProxyServer, runtimeKind, runtimeVersion, settings.EngineTarget)
                : target);
            return arguments;
        }

        internal static string ManagedBrowserBootstrapURL(string extensionId, Guid instanceId, string badge, string target,
            bool restore, string? proxyServer = null, BrowserKind? browserKind = null, string? browserVersion = null,
            BrowserEngineTarget? engineTarget = null, string? browserUseTicket = null)
        {
            var browserIdentity = browserKind.HasValue
                ? $"&browserName={Uri.EscapeDataString(browserKind.Value.Title())}"
                : "";
            if (!string.IsNullOrWhiteSpace(browserVersion))
                browserIdentity += $"&browserVersion={Uri.EscapeDataString(browserVersion!.Trim())}";
            var connection = engineTarget ?? new BrowserEngineTarget { Mode = "auto" };
            var connectionParameter = connection.Mode == "auto" || connection.Mode == "engine"
                ? "engineTargetV2" : "engineTarget";
            return $"chrome-extension://{extensionId}/ytray-bootstrap.html" +
                $"?manager=ytray&instanceId={Uri.EscapeDataString(instanceId.ToString())}" +
                $"&badge={Uri.EscapeDataString(DockBadgeLabel.Normalize(badge))}" +
                $"&target={Uri.EscapeDataString(target)}&restore={(restore ? "1" : "0")}" +
                $"&startupProxy={Uri.EscapeDataString(string.IsNullOrWhiteSpace(proxyServer) ? "direct" : HTTPProxyAddress.Normalize(proxyServer))}" +
                browserIdentity + (browserUseTicket == null ? "" : "&browserUseTicket=" + Uri.EscapeDataString(browserUseTicket)) +
                "&" + connectionParameter + "=" + Uri.EscapeDataString(connection.ToWire().ToString(Newtonsoft.Json.Formatting.None));
        }

        internal static void PreparePinnedExtensions(string profilePath, IEnumerable<BrowserPlugin> loadedPlugins,
            IEnumerable<BrowserPlugin>? configuredPlugins = null)
        {
            var loaded = (loadedPlugins ?? Enumerable.Empty<BrowserPlugin>())
                .Select(plugin => new { Plugin = plugin, Id = ExtensionInstaller.ChromiumExtensionId(plugin) })
                .Where(item => !string.IsNullOrWhiteSpace(item.Id))
                .ToList();
            var controlled = new HashSet<string>(
                (configuredPlugins ?? loadedPlugins ?? Enumerable.Empty<BrowserPlugin>())
                    .Select(ExtensionInstaller.ChromiumExtensionId)
                    .Where(id => !string.IsNullOrWhiteSpace(id))
                    .Select(id => id!),
                StringComparer.Ordinal);
            if (controlled.Count == 0) return;

            var defaultProfile = Path.Combine(profilePath, "Default");
            var preferencesPath = Path.Combine(defaultProfile, "Preferences");
            Directory.CreateDirectory(defaultProfile);
            var preferences = File.Exists(preferencesPath)
                ? JObject.Parse(File.ReadAllText(preferencesPath))
                : new JObject();
            var extensions = preferences["extensions"] as JObject;
            if (extensions == null)
            {
                extensions = new JObject();
                preferences["extensions"] = extensions;
            }
            var pinned = (extensions["pinned_extensions"] as JArray)?.Values<string>()
                .Where(id => !string.IsNullOrWhiteSpace(id) && !controlled.Contains(id!))
                .Select(id => id!)
                .Distinct(StringComparer.Ordinal)
                .ToList() ?? new List<string>();
            foreach (var item in loaded.Where(item => item.Plugin.PinToToolbar == true))
                if (!pinned.Contains(item.Id!, StringComparer.Ordinal)) pinned.Add(item.Id!);
            extensions["pinned_extensions"] = new JArray(pinned);

            var temporary = preferencesPath + ".ytray.tmp";
            try
            {
                File.WriteAllText(temporary, preferences.ToString(Formatting.None), new UTF8Encoding(false));
                if (File.Exists(preferencesPath)) File.Replace(temporary, preferencesPath, null);
                else File.Move(temporary, preferencesPath);
            }
            finally
            {
                try { if (File.Exists(temporary)) File.Delete(temporary); } catch { }
            }
        }

        public static int NextAvailablePort(int startingAt)
        {
            for (var port = Math.Max(1024, startingAt); port <= Math.Min(startingAt + 200, 65535); port++)
                if (CanBind(port)) return port;
            return startingAt;
        }

        private static bool CanBind(int port)
        {
            try
            {
                var listener = new TcpListener(IPAddress.Loopback, port);
                listener.Start();
                listener.Stop();
                return true;
            }
            catch
            {
                return false;
            }
        }

        public static LaunchResult Launch(BrowserRuntime runtime, LaunchMode mode, LaunchSettings settings,
            List<BrowserPlugin> plugins, string applicationDirectory, int ordinal, string dockBadge,
            BrowserInstance? restoring = null, Func<int, Task>? onWindowReady = null,
            IEnumerable<BrowserPlugin>? configuredPlugins = null, string? profileRoot = null,
            Func<Guid, string?>? browserUseEnrollment = null, bool startInBackground = false)
        {
            if (runtime == null) throw new ArgumentNullException(nameof(runtime));
            if (settings == null) throw new ArgumentNullException(nameof(settings));
            plugins = plugins ?? new List<BrowserPlugin>();
            if (string.IsNullOrWhiteSpace(applicationDirectory))
                throw new ArgumentException("Application directory is required.", nameof(applicationDirectory));
            if (!File.Exists(runtime.ExecutablePath))
                throw new YTrayException(YTrayError.InvalidExecutable, runtime.ExecutablePath);

            var id = restoring?.Id ?? Guid.NewGuid();
            var normalizedBadge = DockBadgeLabel.Normalize(dockBadge);
            var profile = restoring != null
                ? restoring.ProfilePath
                : NewProfilePath(applicationDirectory, profileRoot, normalizedBadge, id);
            Directory.CreateDirectory(profile);

            var port = NextAvailablePort(Math.Max(1024, settings.DebugPort));

            var usesProxyAuth = mode != LaunchMode.Isolated && (!string.IsNullOrEmpty(settings.ProxyUsername) || !string.IsNullOrEmpty(settings.ProxyPassword));
            var launchSettings = settings.Clone();

            var proxyAuthExt = usesProxyAuth
                ? ProxyAuthenticationExtension.Write(id, settings.ProxyUsername ?? "", settings.ProxyPassword ?? "", applicationDirectory, settings.ProxyServer ?? "")
                : null;
            var internalPaths = new List<string>();
            if (proxyAuthExt != null) internalPaths.Add(proxyAuthExt);
            var extensionPaths = mode == LaunchMode.Isolated ? new List<string>()
                : internalPaths.Concat(plugins.Where(p => p.Enabled).Select(p => p.Path)).ToList();

            List<string> arguments;
            try
            {
                if (launchSettings.Environment != null) BrowserEnvironmentSettings.PrepareProfile(profile, launchSettings.Environment);
                arguments = BuildArguments(mode, launchSettings, profile, port, plugins, runtime.Kind,
                    internalPaths, restoring != null && !usesProxyAuth && launchSettings.Environment == null, id, normalizedBadge,
                    isNewProfile: restoring == null, deferExtensionStartup: extensionPaths.Count > 0 || launchSettings.Environment != null,
                    runtimeVersion: runtime.Version);
                if (startInBackground) arguments.Add("--no-startup-window");
                // In branded Chrome 137+, this obsolete allowlist can discard a successful
                // Extensions.loadUnpacked result. Keep it only for the supported legacy path.
                if (!BrowserExtensionService.LegacyLoadingExpected(runtime))
                    arguments.RemoveAll(argument => argument.StartsWith("--disable-extensions-except=", StringComparison.Ordinal));
                if (mode != LaunchMode.Isolated) PreparePinnedExtensions(profile, plugins, configuredPlugins);
            }
            catch (Exception)
            {
                ProxyAuthenticationExtension.Remove(id, applicationDirectory);
                throw;
            }

            // Write the badged icon for the instance.
            string? icoPath = null;
            try
            {
                icoPath = BrowserProcessIcon.Write(runtime.ExecutablePath, normalizedBadge, id, applicationDirectory);
            }
            catch
            {
                // Non-fatal: instance can still launch; taskbar grouping still works via AUMID.
            }

            var psi = new ProcessStartInfo(runtime.ExecutablePath)
            {
                UseShellExecute = false,
                RedirectStandardOutput = true,
                RedirectStandardError = true,
                CreateNoWindow = true,
            };
            // .NET Framework 4.8 has no ProcessStartInfo.ArgumentList; build the raw argument string.
            psi.Arguments = string.Join(" ", arguments.Select(a => a.Contains(" ") ? "\"" + a + "\"" : a));

            // Both the shortcut and the live HWND must use the same stable, application-defined
            // identity. Create the shortcut before launch so Explorer never has to reconcile a
            // shortcut that appeared after the Chrome taskbar button.
            var expectedAumid = AumidResolver.BuildInstanceAumid(runtime.Kind, normalizedBadge, id);
            var displayName = $"{runtime.DisplayTitle} · {normalizedBadge}";
            if (!string.IsNullOrEmpty(icoPath))
            {
                try
                {
                    BrowserProcessIcon.WriteInstanceShortcut(runtime.ExecutablePath, psi.Arguments,
                        Path.GetDirectoryName(runtime.ExecutablePath) ?? applicationDirectory,
                        id, expectedAumid, displayName, applicationDirectory);
                }
                catch { /* shortcut creation remains best-effort */ }
            }

            // Log file
            var logs = Path.Combine(applicationDirectory, "Logs");
            Directory.CreateDirectory(logs);
            var logFile = Path.Combine(logs, id + ".log");
            var logStream = new FileStream(logFile, FileMode.Create, FileAccess.Write, FileShare.Read);

            // The hook must already be installed and pumping messages before Process.Start. This
            // ordering is what prevents Explorer from drawing Chrome's stock icon for one frame.
            BrowserWindowTaskbarController? taskbarController = null;
            if (!string.IsNullOrEmpty(icoPath))
            {
                var taskbarIconPath = icoPath!;
                try
                {
                    taskbarController = new BrowserWindowTaskbarController(
                        runtime.ExecutablePath, expectedAumid, taskbarIconPath, activateInitialWindow: !startInBackground);
                }
                catch
                {
                    taskbarController?.Dispose();
                    taskbarController = null;
                }
            }

            Process? process = null;
            try
            {
                process = new Process { StartInfo = psi };
                process.OutputDataReceived += (s, e) => { if (e.Data != null) LogLine(logStream, e.Data); };
                process.ErrorDataReceived += (s, e) => { if (e.Data != null) LogLine(logStream, e.Data); };
                process.Start();
                process.BeginOutputReadLine();
                process.BeginErrorReadLine();
                try { taskbarController?.AttachProcess(process.Id); }
                catch
                {
                    taskbarController?.Dispose();
                    taskbarController = null;
                }
            }
            catch (Exception ex)
            {
                taskbarController?.Dispose();
                if (process != null)
                {
                    try { if (!process.HasExited) process.Kill(); } catch { }
                    try { process.Dispose(); } catch { }
                }
                try { logStream.Dispose(); } catch { }
                BrowserProcessIcon.Remove(id, applicationDirectory);
                ProxyAuthenticationExtension.Remove(id, applicationDirectory);
                throw new YTrayException(YTrayError.LaunchFailed, ex.Message);
            }

            // Process.Start either completed above or control escaped through the catch. Keep the
            // invariant explicit so a future edit cannot accidentally construct a running model
            // around a missing native process.
            var runningProcess = process
                ?? throw new InvalidOperationException("Browser process was not created.");

            var instance = new BrowserInstance
            {
                Id = id,
                Name = restoring?.Name ?? $"浏览器实例 {ordinal}",
                RuntimeID = runtime.Id,
                RuntimeName = runtime.DisplayTitle,
                RuntimeVersion = runtime.Version,
                RuntimeKind = runtime.Kind,
                RuntimeSource = runtime.Source,
                Mode = mode,
                ProcessID = runningProcess.Id,
                DebugPort = port,
                ProfilePath = profile,
                StartURL = restoring?.StartURL ?? settings.HomeURL,
                StartedAt = DateTime.Now,
                Status = InstanceStatus.Running,
                LastScreenshotPath = restoring?.LastScreenshotPath,
                ThumbnailPath = restoring?.ThumbnailPath,
                ThumbnailUpdatedAt = restoring?.ThumbnailUpdatedAt,
                LastPageTitle = restoring?.LastPageTitle,
                LastPageURL = restoring?.LastPageURL,
                DockBadge = normalizedBadge,
                SettingsSnapshot = settings.Clone(),
                PluginIDs = plugins.Select(p => p.Id).ToList(),
                AppUserModelId = expectedAumid,
            };

            var startupURL = restoring?.LastPageURL ?? settings.HomeURL;
            if (string.IsNullOrWhiteSpace(startupURL)) startupURL = settings.HomeURL;
            var managedPlugin = plugins.FirstOrDefault(p => p.Enabled && p.Name == ExtensionInstaller.ExtensionName);
            var managedID = managedPlugin == null ? null : ExtensionInstaller.ChromiumExtensionId(managedPlugin);
            var browserUseTicket = mode != LaunchMode.Isolated
                && "chrome-extension://" + managedID + "/" == BrowserUse.BrowserUseNativeHost.AllowedOrigin
                ? browserUseEnrollment?.Invoke(id) : null;
            return new LaunchResult(runningProcess, instance, taskbarController, logStream)
            {
                ExtensionPaths = extensionPaths,
                LegacyExtensionLoadingExpected = BrowserExtensionService.LegacyLoadingExpected(runtime),
                SuppressInstallOptions = restoring == null,
                DeferredStartupURL = extensionPaths.Count == 0 && launchSettings.Environment == null ? null : managedID == null ? startupURL
                    : ManagedBrowserBootstrapURL(managedID, id, normalizedBadge, startupURL, restoring != null,
                        settings.ProxyServer, runtime.Kind, runtime.Version, settings.EngineTarget, browserUseTicket),
            };
        }

        internal static string NewProfilePath(string applicationDirectory, string? profileRoot,
            string normalizedBadge, Guid instanceId)
        {
            var root = string.IsNullOrWhiteSpace(profileRoot)
                ? Path.Combine(applicationDirectory, "Profiles")
                : Path.GetFullPath(profileRoot!);
            return Path.Combine(root, "Inst" + normalizedBadge, instanceId.ToString());
        }

        private static void LogLine(FileStream stream, string line)
        {
            try
            {
                // stdout and stderr callbacks may run concurrently. FileStream is not safe for
                // overlapping writes, so the stream itself is also the ownership lock.
                lock (stream)
                {
                    if (!stream.CanWrite) return;
                    var bytes = System.Text.Encoding.UTF8.GetBytes(line + "\n");
                    stream.Write(bytes, 0, bytes.Length);
                }
            }
            catch { }
        }
    }
}
