#nullable enable
using System;
using System.Collections.Generic;
using System.Collections.ObjectModel;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.CompilerServices;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Threading;
using Newtonsoft.Json.Linq;
using YTray.Core.SystemControl;
using YTray.Models;
using YTray.Native;

namespace YTray.Core
{
    /// <summary>
    /// Central observable state + process lifecycle manager (mirrors macOS InstanceStore).
    /// </summary>
    public class InstanceStore : INotifyPropertyChanged, IDisposable
    {
        public string ApplicationDirectory { get; }
        private SystemControl.SystemControlController? _systemControl;
        private SystemControl.ControlGateway? _controlGateway;
        public SystemControl.SystemControlController SystemControl => _systemControl ??= new SystemControl.SystemControlController(ApplicationDirectory);
        public void StartControlGateway()
        {
            if (_controlGateway != null) return;
            var gateway = new SystemControl.ControlGateway(SystemControl);
            try { gateway.Start(); _controlGateway = gateway; } catch { gateway.Dispose(); throw; }
        }
        public async Task SetComputerControlEnabledAsync(bool enabled)
        {
            if (enabled) {
                StartControlGateway();
                Settings.ComputerControlEnabled = true; SaveSettings();
                try { await SystemControl.EnableAsync(); }
                catch { Settings.ComputerControlEnabled = SystemControl.IsEnabled; SaveSettings(); throw; }
            } else { Settings.ComputerControlEnabled = false; SaveSettings(); SystemControl.Stop(); }
            Settings.ComputerControlEnabled = SystemControl.IsEnabled;
            SaveSettings();
        }
        public async Task RestoreComputerControlAsync()
        {
            if (!Settings.ComputerControlEnabled) return;
            StartControlGateway();
            await SystemControl.EnableAsync();
        }
        public async Task RepairComputerControlAsync()
        {
            if (!SystemControl.IsElevated) { await Task.Run(() => YTray.Core.SystemControl.ControlElevation.RequestRepair()); return; }
            await SystemControl.RepairAsync();
        }
        private readonly DispatcherTimer _timer;
        private DateTime _nextEngineDiscovery;
        private bool _refreshingEngineTargets;
        private readonly HashSet<Guid> _engineSwitches = new HashSet<Guid>();
        private readonly DispatcherTimer _persistenceTimer;
        private readonly McpServer _mcpServer;
        private BrowserUse.BrowserUseServer? _browserUse;
        private readonly BrowserUse.BrowserUseEnrollment _browserUseEnrollment;
        private readonly ControlAccessStore _browserUseAccess;
        private readonly Dictionary<Guid, BrowserLauncher.LaunchResult> _launches =
            new Dictionary<Guid, BrowserLauncher.LaunchResult>();
        private readonly Dictionary<Guid, BrowserWindowTaskbarController> _taskbarControllers =
            new Dictionary<Guid, BrowserWindowTaskbarController>();
        private readonly Dictionary<Guid, YakitLaunchApproval> _yakitLaunchApprovals =
            new Dictionary<Guid, YakitLaunchApproval>();
        private readonly HashSet<Guid> _thumbnailInFlight = new HashSet<Guid>();
        private Dictionary<Guid, DateTime> _lastThumbnailAttempt = new Dictionary<Guid, DateTime>();
        private bool _pageRefreshInFlight;
        private bool _stateDirty;
        private bool _disposed;
        private Guid? _discardingLaunchID;
        private static readonly TimeSpan ThumbnailRefreshInterval = TimeSpan.FromSeconds(12);
        private static readonly TimeSpan PageRefreshInterval = TimeSpan.FromSeconds(3);
        private static readonly TimeSpan YakitLaunchApprovalLifetime = TimeSpan.FromMinutes(2);
        // Private persistence compatibility only. Keep this exact historical directory name so
        // installations made before the YTray rebrand can migrate their local data once.
        private const string LegacyDirectoryName = "Instance" + "Dock";

        // Observable collections
        public ObservableCollection<BrowserEnvironment> BrowserEnvironments { get; } = new ObservableCollection<BrowserEnvironment>();
        public ObservableCollection<BrowserRuntime> Runtimes { get; } = new ObservableCollection<BrowserRuntime>();
        public ObservableCollection<BrowserPlugin> Plugins { get; } = new ObservableCollection<BrowserPlugin>();
        public ObservableCollection<BrowserInstance> Instances { get; } = new ObservableCollection<BrowserInstance>();
        public LaunchSettings Settings { get; private set; } = new LaunchSettings();
        public List<MirrorVersion> AvailableVersions { get; private set; } = new List<MirrorVersion>();

        // Launch / activity UI state
        public bool IsInstalling { get; private set; }
        public bool IsInstallingExtension { get; private set; }
        public string ActivityMessage { get; private set; } = "";
        public int InstallProgressPercent { get; private set; }
        public long InstallBytesReceived { get; private set; }
        public long? InstallBytesTotal { get; private set; }
        public string? ErrorMessage { get; private set; }
        public Func<ExtensionLaunchPrompt, bool>? ConfirmLaunchWithoutPlugins { get; set; }
        public bool IsConfirmingLaunch { get; private set; }
        public bool LaunchWasCancelled { get; private set; }
        public ExtensionManifest? ExtensionManifest { get; private set; }
        public string ExtensionStatusMessage { get; private set; } = "";
        public int ExtensionInstallPercent { get; private set; }
        public BrowserPlugin? ManagedExtension => Plugins.FirstOrDefault(p =>
            p.Name == ExtensionInstaller.ExtensionName
            && (p.Path ?? "").StartsWith(ExtensionInstaller.PluginsRoot(ApplicationDirectory),
                StringComparison.OrdinalIgnoreCase));
        public BrowserLaunchPhase LaunchPhase { get; private set; } = BrowserLaunchPhase.Idle;
        public string LaunchMessage { get; private set; } = "";
        public LaunchMode? LaunchingMode { get; private set; }
        public bool? LaunchingUsesProxy { get; private set; }
        public Guid? LaunchingInstanceID { get; private set; }
        public Guid? RestoringInstanceID { get; private set; }
        public ProxyCheckPhase ProxyCheckPhase { get; private set; } = ProxyCheckPhase.Idle;
        public string ProxyCheckMessage { get; private set; } = "";
        public ProxyCheckReport? ProxyCheckReport { get; private set; }
        public bool IsProxyAdvancedExpanded { get; set; }
        public Guid? LaunchToken { get; private set; }
        public bool IsMcpAvailable { get; private set; }
        public bool IsMcpAutoStartEnabled => Settings.McpAutoStart;
        public string McpStatusMessage { get; private set; } = "等待 MCP 服务启动";

        public bool IsLaunching => LaunchPhase == BrowserLaunchPhase.Preparing || LaunchPhase == BrowserLaunchPhase.Waiting;

        internal void SetMcpStatus(bool available, string message)
        {
            IsMcpAvailable = available;
            McpStatusMessage = message;
            OnPropertyChanged(nameof(IsMcpAvailable));
            OnPropertyChanged(nameof(McpStatusMessage));
        }

        public bool StartMcpService() => _mcpServer.Start();

        public void StopMcpService() => _mcpServer.Stop();

        internal string? BrowserUseConfiguration => _browserUse?.ConfigurationJSON;
        internal BrowserUse.BrowserUseServer? BrowserWorkflow => _browserUse;
        internal string BrowserUseEndpoint => "http://127.0.0.1:" + BrowserUse.BrowserUseServer.Port + "/browser/mcp";

        internal void SetBrowserUseEnabled(bool enabled)
        {
            if (enabled)
            {
                StartBrowserUse(restore: Settings.BrowserUseEnabled);
                Settings.BrowserUseEnabled = true;
            }
            else
            {
                _browserUse?.Dispose();
                _browserUse = null;
                Settings.BrowserUseEnabled = false;
            }
            SaveSettings();
            OnPropertyChanged(nameof(BrowserUseConfiguration));
            if (!enabled) _browserUseAccess.Clear();
        }

        internal void RestoreBrowserUse()
        {
            if (!Settings.BrowserUseEnabled) return;
            try { StartBrowserUse(restore: true); }
            catch (Exception error) { DiagnosticLog.Error("browser-use.restore", error); }
            OnPropertyChanged(nameof(BrowserUseConfiguration));
        }

        private void StartBrowserUse(bool restore)
        {
            if (_browserUse != null) return;
            using var process = Process.GetCurrentProcess();
            var executable = process.MainModule?.FileName ?? throw new InvalidOperationException("无法定位 YTray 程序");
            _browserUse = new BrowserUse.BrowserUseServer(Path.Combine(ApplicationDirectory, "BrowserUse"), executable,
                accessToken: _browserUseAccess.Open(restore), enrollment: _browserUseEnrollment, store: this);
        }

        private string? IssueBrowserUseEnrollment(Guid instanceId)
        {
            try { return _browserUseEnrollment.Issue(instanceId); }
            catch (Exception error) { DiagnosticLog.Error("browser-use.enrollment", error); return null; }
        }

        public void SetMcpAutoStart(bool enabled)
        {
            if (Settings.McpAutoStart == enabled) return;
            Settings.McpAutoStart = enabled;
            SaveSettings();
            OnPropertyChanged(nameof(IsMcpAutoStartEnabled));
        }

        public void SetAutoConnectYakit(bool enabled)
        {
            if (Settings.AutoConnectYakit == enabled) return;
            Settings.AutoConnectYakit = enabled;
            if (!enabled) _yakitLaunchApprovals.Clear();
            SaveSettings();
        }

        internal void RememberYakitLaunch(Guid instanceID, DateTime? now = null)
        {
            if (!Settings.AutoConnectYakit) return;
            _yakitLaunchApprovals[instanceID] = new YakitLaunchApproval
            {
                ExpiresAt = (now ?? DateTime.UtcNow) + YakitLaunchApprovalLifetime,
            };
        }

        internal bool TryClaimYakitLaunch(Guid instanceID, string requestID, out string reason,
            DateTime? now = null)
        {
            reason = "";
            if (!Settings.AutoConnectYakit)
            {
                reason = "disabled";
                return false;
            }
            if (!_yakitLaunchApprovals.TryGetValue(instanceID, out var approval))
            {
                reason = "not_found";
                return false;
            }
            if ((now ?? DateTime.UtcNow) > approval.ExpiresAt)
            {
                _yakitLaunchApprovals.Remove(instanceID);
                reason = "expired";
                return false;
            }
            if (!Instances.Any(instance => instance.Id == instanceID && instance.Status == InstanceStatus.Running))
            {
                _yakitLaunchApprovals.Remove(instanceID);
                reason = "not_running";
                return false;
            }
            if (approval.RequestID == null)
            {
                approval.RequestID = requestID;
                return true;
            }
            if (approval.RequestID == requestID) return true;
            reason = "already_claimed";
            return false;
        }

        private sealed class YakitLaunchApproval
        {
            internal DateTime ExpiresAt { get; set; }
            internal string? RequestID { get; set; }
        }

        public List<BrowserInstance> RunningInstances => Instances.Where(i => i.Status == InstanceStatus.Running).ToList();
        public List<BrowserInstance> HistoryInstances => Instances.Where(i => i.Status != InstanceStatus.Running).ToList();
        public List<BrowserRuntime> SystemRuntimes => Runtimes.Where(r => r.IsSystemEnvironment).OrderBy(r => r.DisplayTitle).ToList();
        public List<BrowserRuntime> ManagedRuntimes => Runtimes.Where(r => r.Source == RuntimeSource.Managed).OrderByDescending(r => r.CreatedAt).ToList();
        public List<BrowserRuntime> LocalBrowserRuntimes => Runtimes.Where(r => r.Source != RuntimeSource.Managed).OrderBy(r => r.DisplayTitle).ToList();

        public BrowserRuntime? DefaultRuntime =>
            Runtimes.FirstOrDefault(r => r.Id == Settings.DefaultRuntimeID)
            ?? SystemRuntimes.FirstOrDefault()
            ?? Runtimes.FirstOrDefault();

        public InstanceStore(string? applicationDirectory = null, bool discoverSystemBrowsers = true,
            bool runMaintenance = true)
        {
            var usesDefaultApplicationDirectory = applicationDirectory == null;
            ApplicationDirectory = applicationDirectory ?? StatePersistence.DefaultApplicationDirectory;
            _mcpServer = new McpServer(this);
            _browserUseEnrollment = new BrowserUse.BrowserUseEnrollment(ApplicationDirectory);
            _browserUseAccess = new ControlAccessStore(ApplicationDirectory, "BrowserUse",
                corruptMessage: "浏览器控制配置已损坏，请关闭后重新开启。");
            // Best-effort migration from the private pre-rebrand persistence directory to YTray.
            if (usesDefaultApplicationDirectory) MigrateLegacyDirectoryIfNeeded();
            try { Directory.CreateDirectory(ApplicationDirectory); } catch { }

            Load();
            if (usesDefaultApplicationDirectory) InstallBundledExtensionIfNeeded();
            if (discoverSystemBrowsers) RefreshSystemBrowsers();
            RefreshProcessStates();

            _timer = new DispatcherTimer(DispatcherPriority.Background);
            _timer.Interval = PageRefreshInterval;
            _timer.Tick += OnMaintenanceTick;
            _persistenceTimer = new DispatcherTimer(DispatcherPriority.ApplicationIdle)
            {
                Interval = TimeSpan.FromMilliseconds(450),
            };
            _persistenceTimer.Tick += OnPersistenceTick;
            if (runMaintenance) _timer.Start();
            DiagnosticLog.Info("store.ready",
                $"state loaded; runtimes={Runtimes.Count}; plugins={Plugins.Count}; instances={Instances.Count}");
        }

        private void OnMaintenanceTick(object? sender, EventArgs e)
        {
            if (_disposed) return;
            RefreshProcessStates();
            CrashGuard.Observe(RefreshRunningPageTitlesAsync(), "refresh-page-state");
            ScheduleAutomaticThumbnailRefresh();
            if (!_refreshingEngineTargets && DateTime.UtcNow >= _nextEngineDiscovery)
            {
                _nextEngineDiscovery = DateTime.UtcNow.AddSeconds(5);
                CrashGuard.Observe(RefreshBrowserEngineTargetsAsync(), "refresh-engine-targets");
            }
        }

        private void OnPersistenceTick(object? sender, EventArgs e)
        {
            _persistenceTimer.Stop();
            PersistPendingState();
        }

        private void MigrateLegacyDirectoryIfNeeded()
        {
            try
            {
                var legacy = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), LegacyDirectoryName);
                if (Directory.Exists(legacy) && !Directory.Exists(ApplicationDirectory))
                    Directory.Move(legacy, ApplicationDirectory);
            }
            catch { }
        }

        private bool InstallBundledExtensionIfNeeded(bool force = false)
        {
            var previous = ManagedExtension;
            if (!ExtensionInstaller.TryGetBundledVersion(out var bundledVersion)
                || !ExtensionInstaller.ShouldInstallBundledVersion(
                    bundledVersion, previous?.Version, allowSameVersion: force))
                return false;
            try
            {
                if (!ExtensionInstaller.TryInstallBundled(ApplicationDirectory, out var directory,
                        out var version, ignoreOptOut: force, replaceExisting: force)) return false;
                RegisterManagedExtension(directory, previous?.Id, previous?.Enabled ?? true);
                ExtensionInstaller.ClearManagedExtensionRemoved(ApplicationDirectory);
                ExtensionInstaller.CleanupOldVersions(ApplicationDirectory, version);
                ExtensionStatusMessage = previous == null
                    ? $"已准备内置 Yakit 插件 {version}"
                    : ExtensionInstaller.CompareVersions(version, previous.Version) > 0
                        ? $"已从内置包升级 Yakit 插件 {previous.Version} → {version}"
                        : $"已重新准备内置 Yakit 插件 {version}";
                DiagnosticLog.Info("extension.bundled", ExtensionStatusMessage);
                return true;
            }
            catch (Exception ex)
            {
                CrashGuard.Record("bundled-extension", ex);
                return false;
            }
        }

        public void RefreshSystemBrowsers()
        {
            var discovered = SystemBrowserDiscovery.Discover();
            var discoveredPaths = discovered.Select(d => d.ExecutablePath).ToHashSet();
            // Remove system runtimes that no longer exist.
            var toRemove = Runtimes.Where(r => r.Source == RuntimeSource.System && !discoveredPaths.Contains(r.ExecutablePath)).ToList();
            foreach (var r in toRemove)
                Runtimes.Remove(r);
            // Upsert discovered.
            foreach (var rt in discovered) Upsert(rt, persist: false);
            if (Settings.DefaultRuntimeID == null || !Runtimes.Any(r => r.Id == Settings.DefaultRuntimeID))
                Settings.DefaultRuntimeID = SystemRuntimes.FirstOrDefault()?.Id ?? Runtimes.FirstOrDefault()?.Id;
            Save();
        }

        public BrowserRuntime? AddLocalRuntime(string selectedPath)
        {
            var runtime = SystemBrowserDiscovery.Inspect(selectedPath);
            if (runtime == null)
            {
                Report(new YTrayException(YTrayError.InvalidExecutable, selectedPath));
                return null;
            }
            return Upsert(runtime);
        }

        public BrowserRuntime Upsert(BrowserRuntime runtime, bool persist = true)
        {
            var existing = Runtimes.FirstOrDefault(r => r.ExecutablePath == runtime.ExecutablePath);
            if (existing != null)
            {
                runtime.Id = existing.Id;
                runtime.CreatedAt = existing.CreatedAt;
                var idx = Runtimes.IndexOf(existing);
                Runtimes[idx] = runtime;
            }
            else
            {
                Runtimes.Add(runtime);
            }
            if (Settings.DefaultRuntimeID == null) Settings.DefaultRuntimeID = runtime.Id;
            if (persist) Save();
            return runtime;
        }

        public bool RemoveRuntime(BrowserRuntime runtime)
        {
            if (RunningInstances.Any(i => i.RuntimeID == runtime.Id))
            {
                Report(new YTrayException(YTrayError.LaunchFailed, "该运行时仍有实例正在运行"));
                return false;
            }
            var r = Runtimes.FirstOrDefault(x => x.Id == runtime.Id);
            if (r == null) return false;
            Runtimes.Remove(r);
            if (Settings.DefaultRuntimeID == runtime.Id) Settings.DefaultRuntimeID = Runtimes.FirstOrDefault()?.Id;
            Save();
            return true;
        }

        public bool UninstallRuntime(BrowserRuntime runtime)
        {
            if (runtime == null || runtime.Source != RuntimeSource.Managed) return false;
            if (RunningInstances.Any(i => i.RuntimeID == runtime.Id))
            {
                Report(new InvalidOperationException("该浏览器仍有实例正在运行，请先停止实例"));
                return false;
            }
            try
            {
                var runtimesRoot = Path.GetFullPath(Path.Combine(ApplicationDirectory, "Runtimes"))
                    .TrimEnd(Path.DirectorySeparatorChar) + Path.DirectorySeparatorChar;
                var installation = Path.GetFullPath(Path.Combine(
                    ApplicationDirectory, "Runtimes", runtime.Version, RuntimeInstaller.Platform));
                var executable = Path.GetFullPath(runtime.ExecutablePath);
                if (!installation.StartsWith(runtimesRoot, StringComparison.OrdinalIgnoreCase)
                    || !executable.StartsWith(installation.TrimEnd(Path.DirectorySeparatorChar) + Path.DirectorySeparatorChar,
                        StringComparison.OrdinalIgnoreCase))
                    throw new InvalidOperationException("浏览器不在 YTray 管理的安装目录中");

                if (Directory.Exists(installation)) Directory.Delete(installation, true);
                var versionDirectory = Directory.GetParent(installation)?.FullName;
                if (versionDirectory != null && Directory.Exists(versionDirectory)
                    && !Directory.EnumerateFileSystemEntries(versionDirectory).Any())
                    Directory.Delete(versionDirectory);
                if (!RemoveRuntime(runtime)) return false;
                DiagnosticLog.Info("runtime.uninstall", $"uninstalled Chrome for Testing {runtime.Version}");
                return true;
            }
            catch (Exception ex)
            {
                Report(new InvalidOperationException("卸载 Chrome for Testing 失败：" + ex.Message, ex));
                return false;
            }
        }

        public void AddPlugin(string directory)
        {
            AddPlugins(new[] { directory });
        }

        public int AddPlugins(IEnumerable<string> roots)
        {
            var selectedRoots = (roots ?? Enumerable.Empty<string>()).ToList();
            var count = 0;
            var discovered = PluginDiscovery.FindDirectories(selectedRoots);
            foreach (var directory in discovered)
            {
                try
                {
                    var manifestPath = Path.Combine(directory, "manifest.json");
                    var manifest = Newtonsoft.Json.JsonConvert.DeserializeObject<PluginManifest>(
                        File.ReadAllText(manifestPath));
                    if (manifest == null || string.IsNullOrWhiteSpace(manifest.Name)) continue;
                    var existing = Plugins.FirstOrDefault(p => string.Equals(
                        (p.Path ?? "").TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar),
                        directory, StringComparison.OrdinalIgnoreCase));
                    var plugin = new BrowserPlugin
                    {
                        Id = existing?.Id ?? Guid.NewGuid(),
                        Name = manifest.Name, Version = manifest.Version,
                        Path = directory,
                        IconPath = PluginIconSource.ResolveIconPath(directory),
                        ManifestVersion = manifest.ManifestVersion,
                        Enabled = existing?.Enabled ?? true,
                        PinToToolbar = existing?.PinToToolbar ?? (manifest.Name == ExtensionInstaller.ExtensionName
                            && directory.StartsWith(ExtensionInstaller.PluginsRoot(ApplicationDirectory),
                                StringComparison.OrdinalIgnoreCase)),
                        CreatedAt = existing?.CreatedAt ?? DateTime.Now,
                    };
                    if (existing != null) Plugins[Plugins.IndexOf(existing)] = plugin;
                    else Plugins.Add(plugin);
                    count++;
                }
                catch { }
            }
            if (count == 0)
            {
                var selected = selectedRoots.FirstOrDefault() ?? "未选择目录";
                Report(new YTrayException(YTrayError.InvalidPlugin, selected));
                return 0;
            }
            ErrorMessage = null;
            SynchronizeDefaultPluginIDs();
            Save();
            return count;
        }

        public void UpdatePlugin(BrowserPlugin plugin)
        {
            if (plugin == null) return;
            var idx = Plugins.ToList().FindIndex(p => p.Id == plugin.Id);
            if (idx >= 0) Plugins[idx] = plugin;
            SynchronizeDefaultPluginIDs();
            Save();
        }

        public void RemovePlugin(BrowserPlugin plugin)
        {
            if (plugin == null) return;
            // The bundled Yakit Browser Agent is a managed part of YTray. Users may
            // disable its default loading, but it cannot be removed from the plugin list.
            if (ManagedExtension?.Id == plugin.Id) return;
            var p = Plugins.FirstOrDefault(x => x.Id == plugin.Id);
            if (p != null) Plugins.Remove(p);
            SynchronizeDefaultPluginIDs();
            Save();
        }

        private void SynchronizeDefaultPluginIDs()
        {
            // The plugin-page checkbox is the single persistent source of truth.
            // Custom launch may still supply a one-off plugin list without changing it.
            Settings.DefaultPluginIDs = Plugins
                .Where(plugin => plugin.Enabled)
                .Select(plugin => plugin.Id)
                .ToList();
        }

        public void SelectDefaultRuntime(BrowserRuntime runtime)
        {
            if (runtime == null) return;
            if (!Runtimes.Any(r => r.Id == runtime.Id)) return;
            Settings.DefaultRuntimeID = runtime.Id;
            Save();
            DiagnosticLog.Info("runtime.default",
                $"selected {runtime.DisplayTitle}; version={runtime.VersionLabel}; source={runtime.Source}");
        }

        public BrowserRuntime? RuntimeFor(BrowserInstance? instance) =>
            instance == null ? null : Runtimes.FirstOrDefault(r => r.Id == instance.RuntimeID);

        public void Stop(BrowserInstance? instance) =>
            CrashGuard.Observe(StopAsync(instance), "stop-browser");

        public async Task<bool> StopAsync(BrowserInstance? instance)
        {
            var current = Instances.FirstOrDefault(x => x.Id == instance?.Id);
            if (current == null || current.Status != InstanceStatus.Running || current.IsStopping) return false;

            current.IsStopping = true;
            if (_launches.TryGetValue(current.Id, out var pendingLaunch)) pendingLaunch.CancelInitialization();
            ErrorMessage = null;
            OnPropertyChanged(string.Empty);
            try
            {
                // Preserve the last visible state when CDP responds promptly, but never make the
                // stop button wait indefinitely for a screenshot or page-title request.
                var preserveTask = Task.WhenAll(
                    CaptureAndStoreThumbnailAsync(current),
                    RefreshPageTitleAsync(current));
                await Task.WhenAny(preserveTask, Task.Delay(900));
                // The preservation workflow may legitimately outlive the 900ms interaction
                // budget, but its eventual fault must still be observed.
                CrashGuard.Observe(preserveTask, "preserve-before-stop");

                Process? process = null;
                var ownsTemporaryProcess = false;
                if (_launches.TryGetValue(current.Id, out var launch) && IsProcessUsable(launch.Process))
                    process = launch.Process;
                else if (current.ProcessID > 0 && IsExpectedInstanceProcess(current))
                {
                    try
                    {
                        process = System.Diagnostics.Process.GetProcessById(current.ProcessID);
                        ownsTemporaryProcess = true;
                    }
                    catch { process = null; }
                }

                var gracefulCloseRequested = false;
                try
                {
                    using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(2));
                    using var browser = new BrowserDevTools();
                    await browser.ConnectAsync(current.DebugPort, timeout.Token);
                    gracefulCloseRequested = true;
                    await browser.SendAsync("Browser.close", new JObject(), timeout.Token);
                }
                catch { /* Browser.close commonly closes its own CDP socket before replying. */ }

                for (var attempt = 0; gracefulCloseRequested && attempt < 30
                    && current.ProcessID > 0 && IsExpectedInstanceProcess(current); attempt++)
                    await Task.Delay(100);

                try
                {
                    if (process != null && IsProcessUsable(process)) process.Kill();
                }
                finally
                {
                    if (ownsTemporaryProcess) process?.Dispose();
                }

                // Exited may dispose the tracked Process while this operation is awaiting. Polling
                // by PID avoids using a process wrapper with a competing lifetime.
                for (var attempt = 0; attempt < 14 && current.ProcessID > 0 && IsExpectedInstanceProcess(current); attempt++)
                    await Task.Delay(100);

                if (current.ProcessID > 0 && IsExpectedInstanceProcess(current))
                    throw new YTrayException(YTrayError.LaunchFailed, "浏览器进程没有响应停止请求");

                MarkStopped(current.Id);
                DiagnosticLog.Info("instance.stop", $"stopped instance={current.Id}; pid={current.ProcessID}");
                return true;
            }
            catch (Exception ex)
            {
                Report(ex);
                return false;
            }
            finally
            {
                current.IsStopping = false;
                OnPropertyChanged(string.Empty);
            }
        }

        private static bool IsProcessUsable(Process? process)
        {
            if (process == null) return false;
            try { return !process.HasExited; }
            catch (ObjectDisposedException) { return false; }
            catch (InvalidOperationException) { return false; }
        }

        public void RemoveHistory(BrowserInstance instance)
        {
            if (instance == null) return;
            if (instance.Status == InstanceStatus.Running) return;
            var i = Instances.FirstOrDefault(x => x.Id == instance.Id);
            if (i != null) Instances.Remove(i);
            BrowserProcessIcon.Remove(instance.Id, ApplicationDirectory);
            InstanceThumbnailStorage.RemoveThumbnail(instance, ApplicationDirectory);
            Save();
        }

        public void RemoveAllHistory()
        {
            var history = HistoryInstances;
            foreach (var i in history)
            {
                BrowserProcessIcon.Remove(i.Id, ApplicationDirectory);
                InstanceThumbnailStorage.RemoveThumbnail(i, ApplicationDirectory);
            }
            foreach (var i in history.ToList()) Instances.Remove(i);
            Save();
        }

        public void RenameHistory(BrowserInstance instance, string? name)
        {
            if (instance == null) return;
            var i = Instances.FirstOrDefault(x => x.Id == instance.Id);
            if (i == null || i.Status == InstanceStatus.Running) return;
            var v = name?.Trim();
            if (v == null || v.Length == 0) return;
            i.Name = v;
            Save();
        }

        public async Task<string?> CaptureAsync(BrowserInstance? instance)
        {
            var current = Instances.FirstOrDefault(x => x.Id == instance?.Id);
            if (current == null || current.Status != InstanceStatus.Running || current.IsCapturing || current.IsStopping)
                return null;

            current.IsCapturing = true;
            current.PreviewError = null;
            ErrorMessage = null;
            OnPropertyChanged(string.Empty);
            try
            {
                var pictures = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.MyPictures), "YTray");
                Directory.CreateDirectory(pictures);
                var output = await ScreenshotService.CaptureAsync(current.DebugPort, current.Id, pictures);
                var i = Instances.FirstOrDefault(x => x.Id == current.Id);
                if (i != null)
                {
                    i.LastScreenshotPath = output;
                    // Reuse the successful full-size capture immediately instead of waiting for
                    // the next 12-second thumbnail cycle.
                    i.ThumbnailPath = output;
                    i.ThumbnailUpdatedAt = DateTime.Now;
                    i.PreviewError = null;
                }
                Save();
                DiagnosticLog.Info("instance.capture", $"captured instance={current.Id}; output={output}");
                return output;
            }
            catch (Exception ex)
            {
                current.PreviewError = "页面预览暂不可用";
                Report(ex);
                return null;
            }
            finally
            {
                current.IsCapturing = false;
                OnPropertyChanged(string.Empty);
            }
        }

        public void RevealProfile(BrowserInstance instance)
        {
            try
            {
                if (instance == null || string.IsNullOrWhiteSpace(instance.ProfilePath)
                    || !Directory.Exists(instance.ProfilePath)) return;
                System.Diagnostics.Process.Start(new ProcessStartInfo("explorer.exe", instance.ProfilePath) { UseShellExecute = true });
            }
            catch { }
        }

        public void Focus(BrowserInstance instance)
        {
            try
            {
                if (instance == null || instance.ProcessID <= 0 || !IsExpectedInstanceProcess(instance)) return;
                var p = System.Diagnostics.Process.GetProcessById(instance.ProcessID);
                using (p)
                {
                    var hwnd = YTray.Native.WindowEnum.FindFirstVisibleWindow(p.Id);
                    if (hwnd != IntPtr.Zero)
                    {
                        YTray.Native.Win32.ShowWindowAsync(hwnd, YTray.Native.Win32.SW_RESTORE);
                        YTray.Native.Win32.SetForegroundWindow(hwnd);
                    }
                }
            }
            catch { }
        }

        internal IntPtr ResolveBrowserUseWindow(Guid instanceId)
        {
            var instance = RunningInstances.FirstOrDefault(item => item.Id == instanceId && !item.IsStopping);
            return instance != null && IsExpectedInstanceProcess(instance)
                ? WindowEnum.FindSingleVisibleBrowserWindow(instance.ProcessID) : IntPtr.Zero;
        }

        internal int ResolveBrowserUseDebugPort(Guid instanceId)
        {
            var instance = RunningInstances.FirstOrDefault(item => item.Id == instanceId && !item.IsStopping);
            if (instance == null || !IsExpectedInstanceProcess(instance)
                || TcpListenerProcess.FindOwnerProcessId(instance.DebugPort) != instance.ProcessID)
                throw new BrowserUse.BrowserUseException("preview_unavailable", "当前浏览器实例的预览连接已断开。");
            return instance.DebugPort;
        }

        public void SaveSettings() => Save();

        public BrowserEngineTarget DefaultBrowserEngine => Settings.EngineTarget?.Clone()
            ?? new BrowserEngineTarget { Mode = Settings.AutoConnectYakit ? "auto" : "none" };

        internal void SetDefaultBrowserEngine(BrowserEngineTarget target)
        {
            Settings.EngineTarget = target.Clone();
            Save();
            OnPropertyChanged(nameof(DefaultBrowserEngine));
        }

        internal bool CanManageBrowserEngine(BrowserInstance instance) => RunningInstances.Contains(instance) && !instance.IsStopping
            && instance.PluginIDs?.Any(id => id == ManagedExtension?.Id) == true;

        internal async Task<JObject> BrowserEngineConnectionAsync(BrowserInstance instance, BrowserEngineTarget? target = null)
        {
            if (!CanManageBrowserEngine(instance) || !IsExpectedInstanceProcess(instance)
                || TcpListenerProcess.FindOwnerProcessId(instance.DebugPort) != instance.ProcessID)
                throw new InvalidOperationException("找不到该实例的 YTray 浏览器插件。");
            var extensionId = ExtensionInstaller.ChromiumExtensionId(ManagedExtension!)
                ?? throw new InvalidOperationException("无法验证 YTray 浏览器插件。");
            if (target != null && !_engineSwitches.Add(instance.Id))
                throw new InvalidOperationException("正在更新这个实例的引擎连接，请稍后再试。");
            var processId = instance.ProcessID;
            try
            {
                var result = await BrowserEngineControl.CallAsync(instance.DebugPort, extensionId, instance.Id, target);
                if (!CanManageBrowserEngine(instance) || instance.ProcessID != processId)
                    throw new InvalidOperationException("浏览器实例连接已变化。");
                if (target != null)
                {
                    instance.SettingsSnapshot ??= new LaunchSettings(instance.RuntimeID);
                    instance.SettingsSnapshot.EngineTarget = target.Clone();
                    Save();
                    OnPropertyChanged(nameof(Instances));
                }
                return result;
            }
            finally { if (target != null) _engineSwitches.Remove(instance.Id); }
        }

        // Rediscovery verifies the app and stable engine identity before the plugin
        // learns the replacement process ID. A nearby engine can never take over.
        internal async Task RefreshBrowserEngineTargetsAsync()
        {
            if (_refreshingEngineTargets || _disposed) return;
            var instances = RunningInstances.Where(instance => instance.SettingsSnapshot?.EngineTarget?.Mode == "engine"
                && CanManageBrowserEngine(instance)).ToArray();
            if (instances.Length == 0) return;
            _refreshingEngineTargets = true;
            try
            {
                var entries = instances.Select(instance => (Instance: instance, Target: instance.SettingsSnapshot!.EngineTarget!)).ToArray();
                var online = await BrowserEngineDiscovery.FindForTargetsAsync(entries.Select(entry => entry.Target));
                foreach (var (instance, selected) in entries)
                {
                    if (_disposed || _engineSwitches.Contains(instance.Id) || !ReferenceEquals(instance.SettingsSnapshot?.EngineTarget, selected)) continue;
                    var current = BrowserEngineDiscovery.ResolveRemembered(selected, online);
                    if (current == null || (current.EngineInstanceId == selected.EngineInstanceId
                        && current.Endpoint == selected.Endpoint && current.PipeName == selected.PipeName && current.FrontendId == selected.FrontendId)) continue;
                    try { await BrowserEngineConnectionAsync(instance, current); }
                    catch (Exception error) { DiagnosticLog.Error("browser.engine.reconnect", error); }
                }
            }
            finally { _refreshingEngineTargets = false; }
        }

        public string DefaultProfileRoot => Path.GetFullPath(Path.Combine(ApplicationDirectory, "Profiles"));

        public string ResolveProfileRoot(LaunchSettings? settings = null)
        {
            var configured = (settings ?? Settings).ProfileRootPath?.Trim();
            return string.IsNullOrWhiteSpace(configured) ? DefaultProfileRoot : Path.GetFullPath(configured!);
        }

        public bool TryPrepareProfileRoot(string? selectedPath, out string normalizedPath, out string error)
        {
            normalizedPath = "";
            error = "";
            string probe = "";
            try
            {
                var root = string.IsNullOrWhiteSpace(selectedPath)
                    ? DefaultProfileRoot
                    : Path.GetFullPath(selectedPath!.Trim());
                Directory.CreateDirectory(root);
                probe = Path.Combine(root, ".ytray-write-test-" + Guid.NewGuid().ToString("N"));
                Directory.CreateDirectory(probe);
                Directory.Delete(probe);
                normalizedPath = string.Equals(root.TrimEnd(Path.DirectorySeparatorChar),
                    DefaultProfileRoot.TrimEnd(Path.DirectorySeparatorChar), StringComparison.OrdinalIgnoreCase)
                    ? ""
                    : root;
                return true;
            }
            catch (Exception ex)
            {
                try { if (!string.IsNullOrEmpty(probe) && Directory.Exists(probe)) Directory.Delete(probe); } catch { }
                error = "无法使用该数据目录：" + ex.Message;
                return false;
            }
        }

        public bool SetProfileRoot(string? selectedPath, out string error)
        {
            if (!TryPrepareProfileRoot(selectedPath, out var normalizedPath, out error)) return false;
            Settings.ProfileRootPath = normalizedPath;
            Save();
            return true;
        }

        public void SetThemePreference(AppThemePreference preference)
        {
            if (!Enum.IsDefined(typeof(AppThemePreference), preference))
                preference = AppThemePreference.System;
            Settings.ThemePreference = preference;
            ThemeManager.SetPreference(preference);
            Save();
        }

        public bool Launch(LaunchMode mode, LaunchSettings? customSettings = null, List<Guid>? customPluginIDs = null,
            BrowserInstance? restoring = null, bool? launchUsesProxy = null)
            => LaunchCore(mode, customSettings, customPluginIDs, restoring, launchUsesProxy, browserUse: false);

        private bool LaunchCore(LaunchMode mode, LaunchSettings? customSettings, List<Guid>? customPluginIDs,
            BrowserInstance? restoring, bool? launchUsesProxy, bool browserUse)
        {
            if (IsLaunching) return false;
            LaunchWasCancelled = false;
            var token = Guid.NewGuid();
            LaunchToken = token;
            LaunchingMode = mode;
            LaunchingUsesProxy = launchUsesProxy;
            RestoringInstanceID = restoring?.Id;
            LaunchMessage = "正在准备浏览器…";
            LaunchPhase = BrowserLaunchPhase.Preparing;
            ErrorMessage = null;
            OnPropertyChanged(string.Empty);

            // A launch owns an isolated settings value. Never let BrowserLauncher or restore
            // mutations alias the live application settings or a historical snapshot.
            var configuration = (customSettings ?? Settings).Clone();
            if (mode == LaunchMode.Isolated)
                configuration = new LaunchSettings(configuration.DefaultRuntimeID ?? Settings.DefaultRuntimeID)
                {
                    ColorizeBrowserInstances = configuration.ColorizeBrowserInstances,
                    ProfileRootPath = configuration.ProfileRootPath,
                    EngineTarget = configuration.EngineTarget?.Clone(),
                };
            if (restoring != null)
            {
                configuration.DefaultRuntimeID = restoring.RuntimeID;
                configuration.HomeURL = restoring.StartURL;
                configuration.DockBadge = restoring.DockBadge ?? "";
            }

            if (configuration.Environment != null)
            {
                try
                {
                    if (restoring == null && configuration.Environment.RandomizeOnLaunch)
                        configuration.Environment = BrowserEnvironmentSettings.Randomized(configuration.Environment);
                    BrowserEnvironmentSettings.Validate(configuration.Environment);
                    if (restoring == null) ApplyEnvironment(configuration);
                }
                catch (Exception error)
                {
                    FinishLaunchFailure(error, token);
                    return false;
                }
                LaunchingUsesProxy = !string.IsNullOrWhiteSpace(configuration.ProxyServer);
            }
            var runtimeID = configuration.DefaultRuntimeID ?? Runtimes.FirstOrDefault()?.Id;
            if (runtimeID == null || !Runtimes.Any(r => r.Id == runtimeID))
            {
                FinishLaunchFailure(new YTrayException(YTrayError.NoRuntime, ""), token);
                return false;
            }
            var runtime = Runtimes.First(r => r.Id == runtimeID);
            var selectedIDs = customPluginIDs ?? configuration.DefaultPluginIDs;
            var selectedPlugins = Plugins.Where(p => selectedIDs.Contains(p.Id) && p.Enabled).ToList();
            DiagnosticLog.Info("instance.launch",
                $"requested runtime={runtime.DisplayTitle}; version={runtime.VersionLabel}; mode={mode}; " +
                $"proxy={!string.IsNullOrWhiteSpace(configuration.ProxyServer)}; plugins={selectedPlugins.Count}; restoring={restoring != null}");

            try
            {
                var target = browserUse ? new BrowserEngineTarget { Mode = "none" }
                    : configuration.EngineTarget ?? (restoring == null ? DefaultBrowserEngine : null);
                var engines = target?.Mode == "engine"
                    ? BrowserEngineDiscovery.FindForTargetsAsync(new[] { target }).GetAwaiter().GetResult()
                    : Array.Empty<BrowserEngineTarget>();
                configuration.EngineTarget = BrowserEngineDiscovery.ResolveForLaunch(target, engines);
                var requestedBadge = (restoring?.DockBadge ?? configuration.DockBadge ?? "").Trim();
                var badge = string.IsNullOrEmpty(requestedBadge) ? NextAvailableDockBadge() : DockBadgeLabel.Normalize(requestedBadge);
                if (RunningInstances.Any(i => i.DockBadge == badge))
                    throw new YTrayException(YTrayError.LaunchFailed, $"Dock 角标 {badge} 已被运行中的实例使用");

                var result = BrowserLauncher.Launch(runtime, mode, configuration, selectedPlugins,
                    ApplicationDirectory, Instances.Count + 1, badge, restoring,
                    configuredPlugins: Plugins.ToList(), profileRoot: ResolveProfileRoot(configuration),
                    browserUseEnrollment: IssueBrowserUseEnrollment, startInBackground: browserUse);
                if (_launches.TryGetValue(result.Instance.Id, out var previousLaunch))
                {
                    _launches.Remove(result.Instance.Id);
                    previousLaunch.Dispose();
                }
                _launches[result.Instance.Id] = result;
                ReleaseTaskbarController(result.Instance.Id);
                var taskbarController = result.TakeTaskbarController();
                if (taskbarController != null)
                    _taskbarControllers[result.Instance.Id] = taskbarController;
                result.Process.EnableRaisingEvents = true;
                result.Process.Exited += (s, e) =>
                {
                    var dispatcher = System.Windows.Application.Current?.Dispatcher;
                    if (dispatcher == null || dispatcher.HasShutdownStarted) return;
                    dispatcher.BeginInvoke(new Action(() =>
                        CrashGuard.Observe(RecoverTransferredProcessAsync(result), "browser-process-transfer")),
                        DispatcherPriority.Background);
                };

                if (restoring != null)
                {
                    var old = Instances.FirstOrDefault(i => i.Id == restoring.Id);
                    if (old != null) Instances.Remove(old);
                }
                Instances.Insert(0, result.Instance);
                if (!browserUse) RememberYakitLaunch(result.Instance.Id);
                Save();
                LaunchingInstanceID = result.Instance.Id;
                LaunchMessage = $"正在启动 {runtime.DisplayTitle}…";
                LaunchPhase = BrowserLaunchPhase.Waiting;
                DiagnosticLog.Info("instance.launch",
                    $"process created; instance={result.Instance.Id}; pid={result.Instance.ProcessID}; debugPort={result.Instance.DebugPort}");

                CrashGuard.Observe(WaitForBrowserAsync(result, token, runtime, configuration, selectedPlugins, restoring, browserUse), "wait-for-browser");
                return true;
            }
            catch (Exception ex)
            {
                FinishLaunchFailure(ex, token);
                return false;
            }
        }

        internal BrowserInstance LaunchForBrowserUse(Guid? runtimeId, Uri url, bool useProxy, Guid? environmentId = null)
        {
            if (IsLaunching)
                throw new BrowserUse.BrowserUseException("instance_busy", "YTray is already starting a browser instance.");
            var environment = environmentId == null ? null : BrowserEnvironments.FirstOrDefault(item => item.Id == environmentId)
                ?? throw new BrowserUse.BrowserUseException("environment_not_found", "Choose an environment from browser_list_environments.");
            if (runtimeId.HasValue && environment?.RuntimeId is Guid configuredRuntime && configuredRuntime != runtimeId.Value)
                throw new BrowserUse.BrowserUseException("environment_runtime_conflict", "The selected environment uses another browser runtime.");
            runtimeId = runtimeId ?? environment?.RuntimeId ?? DefaultRuntime?.Id;
            if (!Runtimes.Any(runtime => runtime.Id == runtimeId))
                throw new BrowserUse.BrowserUseException("runtime_not_found", "Choose a runtime from browser_list_runtimes.");
            var plugin = ManagedExtension;
            if (plugin?.Enabled != true
                || "chrome-extension://" + ExtensionInstaller.ChromiumExtensionId(plugin) + "/" != BrowserUse.BrowserUseNativeHost.AllowedOrigin)
                throw new BrowserUse.BrowserUseException("extension_unavailable", "Enable the bundled YTray browser extension before starting a Browser Use instance.");

            var configuration = QuickLaunchConfiguration(useProxy && (environment == null || environment.Network == BrowserEnvironmentNetwork.LaunchChoice));
            if (configuration == null)
                throw new BrowserUse.BrowserUseException("invalid_proxy", ErrorMessage ?? "The configured proxy is invalid.");
            configuration.Environment = environment?.Clone();
            configuration.DefaultRuntimeID = runtimeId;
            configuration.HomeURL = "chrome://newtab/";
            configuration.DockBadge = "";
            configuration.AdditionalFlags = BrowserLauncher.BrowserUseFlags(configuration.AdditionalFlags);
            if (!configuration.DefaultPluginIDs.Contains(plugin.Id)) configuration.DefaultPluginIDs.Add(plugin.Id);
            if (!LaunchCore(LaunchMode.Quick, configuration, null, null, useProxy, browserUse: true)
                || LaunchingInstanceID is not Guid instanceId)
                throw new BrowserUse.BrowserUseException("launch_failed", ErrorMessage ?? "YTray could not start the browser instance.");
            var instance = Instances.First(item => item.Id == instanceId);
            // History should record the requested start page, even though the profile first opens
            // the extension bootstrap and receives the real URL on its authenticated connection.
            instance.StartURL = url.AbsoluteUri;
            if (instance.SettingsSnapshot != null) instance.SettingsSnapshot.HomeURL = instance.StartURL;
            Save();
            return instance;
        }

        public bool LaunchConfigured(bool usePresetProxy, ProxyPreset? proxy = null, BrowserEnvironment? environment = null, BrowserEngineTarget? engineTarget = null)
        {
            LaunchWasCancelled = false;
            var cfg = QuickLaunchConfiguration(usePresetProxy && (environment == null || environment.Network == BrowserEnvironmentNetwork.LaunchChoice), proxy);
            if (cfg == null) return false;
            cfg.Environment = environment?.Clone();
            cfg.EngineTarget = engineTarget?.Clone();
            return Launch(LaunchMode.Quick, cfg, launchUsesProxy: usePresetProxy);
        }

        public LaunchSettings? QuickLaunchConfiguration(bool usePresetProxy, ProxyPreset? proxy = null)
        {
            var cfg = new LaunchSettings
            {
                DefaultRuntimeID = Settings.DefaultRuntimeID,
                HomeURL = Settings.HomeURL,
                DebugPort = Settings.DebugPort,
                RestrictWebRTC = Settings.RestrictWebRTC,
                DisableNotifications = Settings.DisableNotifications,
                IgnoreCertificateErrors = Settings.IgnoreCertificateErrors,
                UseTestType = Settings.UseTestType,
                ColorizeBrowserInstances = Settings.ColorizeBrowserInstances,
                AdditionalFlags = Settings.AdditionalFlags,
                ProfileRootPath = Settings.ProfileRootPath,
                DefaultPluginIDs = Settings.DefaultPluginIDs.ToList(),
                DockBadge = Settings.DockBadge,
            };
            if (usePresetProxy)
            {
                if (proxy != null)
                {
                    try { ApplyProxy(cfg, proxy); }
                    catch (Exception error) { Report(error); return null; }
                }
                else
                {
                    var server = RememberPresetProxy();
                    if (server == null) return null;
                    cfg.ProxyServer = server;
                    cfg.ProxyUsername = Settings.PresetProxyUsername;
                    cfg.ProxyPassword = Settings.PresetProxyPassword;
                }
            }
            else
            {
                cfg.ProxyServer = "";
                cfg.ProxyUsername = "";
                cfg.ProxyPassword = "";
            }
            return cfg;
        }

        internal bool IsBrowserEnvironmentConnected(BrowserInstance instance) =>
            instance.SettingsSnapshot?.Environment?.RequiresPageEmulation != true
            || (_launches.TryGetValue(instance.Id, out var launch) && launch.EnvironmentConnected);

        public async Task<JObject> ReadBrowserEnvironmentAsync(BrowserInstance instance)
        {
            if (!RunningInstances.Any(candidate => ReferenceEquals(candidate, instance)) || instance.IsStopping
                || !IsExpectedInstanceProcess(instance) || TcpListenerProcess.FindOwnerProcessId(instance.DebugPort) != instance.ProcessID)
                throw new InvalidOperationException("浏览器实例已关闭或连接已变化。");
            var values = await ScreenshotService.ReadEnvironmentAsync(instance.DebugPort);
            if (instance.IsStopping || !RunningInstances.Any(candidate => ReferenceEquals(candidate, instance)))
                throw new InvalidOperationException("读回期间浏览器实例已关闭。");
            values["proxy"] = string.IsNullOrEmpty(instance.SettingsSnapshot?.ProxyServer) ? "直连" : instance.SettingsSnapshot!.ProxyServer;
            values["environment_connected"] = IsBrowserEnvironmentConnected(instance);
            return values;
        }

        public void SaveBrowserEnvironment(BrowserEnvironment environment)
        {
            var value = environment.Clone();
            value.Name = value.Name.Trim();
            BrowserEnvironmentSettings.Validate(value);
            if (value.RuntimeId.HasValue && !Runtimes.Any(runtime => runtime.Id == value.RuntimeId))
                throw new InvalidOperationException("请选择已安装的浏览器。");
            if (value.Network == BrowserEnvironmentNetwork.SavedProxy && !Settings.RecentProxyPresets.Any(proxy => proxy.Id == value.ProxyPresetId))
                throw new InvalidOperationException("请选择已保存的代理。");
            var existing = BrowserEnvironments.FirstOrDefault(item => item.Id == value.Id);
            if (existing != null) BrowserEnvironments[BrowserEnvironments.IndexOf(existing)] = value;
            else BrowserEnvironments.Add(value);
            Save();
        }

        public void RemoveBrowserEnvironment(Guid id)
        {
            var saved = BrowserEnvironments.FirstOrDefault(item => item.Id == id);
            if (saved == null) return;
            BrowserEnvironments.Remove(saved);
            Save();
        }

        internal string? EnvironmentNetworkDescription(BrowserEnvironment? environment)
        {
            if (environment?.Network == BrowserEnvironmentNetwork.Direct) return "直连";
            if (environment?.Network != BrowserEnvironmentNetwork.SavedProxy) return null;
            var proxy = Settings.RecentProxyPresets.FirstOrDefault(item => item.Id == environment.ProxyPresetId);
            return proxy == null ? "保存的代理已不存在"
                : string.IsNullOrWhiteSpace(proxy.Remark) ? proxy.Server : proxy.Remark + " · " + proxy.Server;
        }

        private static void ApplyProxy(LaunchSettings launch, ProxyPreset? proxy)
        {
            launch.ProxyServer = proxy == null ? "" : HTTPProxyAddress.Normalize(proxy.Server);
            launch.ProxyUsername = proxy?.Username ?? "";
            launch.ProxyPassword = proxy?.Password ?? "";
        }

        private void ApplyEnvironment(LaunchSettings launch)
        {
            var environment = launch.Environment!;
            if (environment.RuntimeId.HasValue) launch.DefaultRuntimeID = environment.RuntimeId;
            if (environment.Network == BrowserEnvironmentNetwork.Direct) ApplyProxy(launch, null);
            if (environment.Network == BrowserEnvironmentNetwork.SavedProxy)
            {
                var proxy = Settings.RecentProxyPresets.FirstOrDefault(item => item.Id == environment.ProxyPresetId)
                    ?? throw new InvalidOperationException("模板的代理已不存在，请重新选择代理。");
                ApplyProxy(launch, proxy);
            }
        }

        public void RestoreHistory(BrowserInstance instance, BrowserEngineTarget? engineTarget = null)
        {
            if (instance == null) return;
            if (instance.Status == InstanceStatus.Running) return;
            var cfg = instance.SettingsSnapshot?.Clone() ?? new LaunchSettings(instance.RuntimeID)
            {
                HomeURL = instance.StartURL,
                DockBadge = instance.DockBadge ?? "",
            };
            if (cfg.Environment?.Network == BrowserEnvironmentNetwork.SavedProxy && string.IsNullOrEmpty(cfg.ProxyPassword))
            {
                var saved = Settings.RecentProxyPresets.FirstOrDefault(item => item.Id == cfg.Environment.ProxyPresetId
                    && string.Equals(item.Server, cfg.ProxyServer, StringComparison.OrdinalIgnoreCase) && item.Username == cfg.ProxyUsername);
                if (saved != null) cfg.ProxyPassword = saved.Password;
            }
            cfg.DefaultRuntimeID = instance.RuntimeID;
            cfg.HomeURL = instance.StartURL;
            cfg.DockBadge = instance.DockBadge ?? "";
            if (engineTarget != null) cfg.EngineTarget = engineTarget.Clone();
            var restoredPluginIDs = instance.PluginIDs ?? cfg.DefaultPluginIDs;
            Launch(instance.Mode, cfg, restoredPluginIDs, instance,
                launchUsesProxy: !string.IsNullOrEmpty(cfg.ProxyServer?.Trim()));
        }

        internal bool IsCurrentLaunch(BrowserLauncher.LaunchResult launch, Guid token) => !_disposed
            && LaunchToken == token && !launch.Instance.IsStopping && launch.Instance.Status == InstanceStatus.Running
            && _launches.TryGetValue(launch.Instance.Id, out var current) && ReferenceEquals(current, launch);

        private async Task WaitForBrowserAsync(BrowserLauncher.LaunchResult launch, Guid token,
            BrowserRuntime runtime, LaunchSettings configuration, List<BrowserPlugin> plugins, BrowserInstance? restoring, bool browserUse)
        {
            var instance = launch.Instance;
            var ready = await ScreenshotService.WaitUntilReadyAsync(instance.DebugPort);
            if (!IsCurrentLaunch(launch, token)) return;
            if (!ready)
            {
                var stillRunning = instance.ProcessID > 0 && IsExpectedInstanceProcess(instance);
                var detail = stillRunning
                    ? "浏览器进程已经创建，但调试端口未在 15 秒内就绪"
                    : runtime?.Source == RuntimeSource.Managed
                        ? $"Chrome for Testing {runtime.VersionLabel} 启动后异常退出；安装文件可能不完整，请在“浏览器”页重新安装此版本"
                        : "浏览器进程在完成启动前退出";
                FinishLaunchFailure(new YTrayException(YTrayError.LaunchFailed, detail), token);
                return;
            }

            if (configuration.Environment?.RequiresPageEmulation == true)
            {
                try
                {
                    var owner = TcpListenerProcess.FindOwnerProcessId(instance.DebugPort);
                    if (!IsExpectedInstanceProcess(instance) || (owner != instance.ProcessID && !TryAdoptDebugPortProcess(instance)))
                        throw new YTrayException(YTrayError.LaunchFailed, "浏览器调试端口与启动实例不匹配");
                    if (!browserUse) await launch.InitializeEnvironmentAsync();
                }
                catch (Exception error)
                {
                    if (IsCurrentLaunch(launch, token))
                    {
                        // The browser still has only its startup blank tab at this point.
                        var failure = new YTrayException(YTrayError.LaunchFailed, "无法应用浏览器环境：" + error.Message);
                        await DiscardIncompleteLaunchAsync(launch, configuration, restoring);
                        FinishLaunchFailure(failure, token);
                    }
                    return;
                }
                if (!IsCurrentLaunch(launch, token)) return;
            }

            if (launch.ExtensionPaths.Count > 0)
            {
                LaunchMessage = "正在验证并加载插件…";
                OnPropertyChanged(string.Empty);
                try { await launch.InitializeExtensionsAsync(); }
                catch (OperationCanceledException) { return; }
                catch (ExtensionLoadingException ex)
                {
                    await RecoverExtensionLaunchAsync(launch, token, runtime, configuration, plugins, restoring, ex, browserUse);
                    return;
                }
                if (!IsCurrentLaunch(launch, token)) return;
            }

            if (browserUse && launch.DeferredStartupURL is string bootstrap)
            {
                try
                {
                    Task OpenBootstrap() => CreateBrowserStartupTabAsync(launch, token, bootstrap, background: true);
                    if (configuration.Environment?.RequiresPageEmulation == true)
                        await launch.InitializeEnvironmentAsync(OpenBootstrap);
                    else
                        await OpenBootstrap();
                }
                catch (Exception error)
                {
                    if (IsCurrentLaunch(launch, token))
                    {
                        await DiscardIncompleteLaunchAsync(launch, configuration, restoring);
                        FinishLaunchFailure(error, token);
                    }
                    return;
                }
                if (!IsCurrentLaunch(launch, token)) return;
            }

            // The staged controller normally installs the custom AUMID/ICO before the window becomes
            // visible. Keep the former post-launch path only as a fallback when WinEvent/DWM staging
            // is unavailable on this machine.
            var taskbarReady = false;
            if (_taskbarControllers.TryGetValue(instance.Id, out var taskbarController))
            {
                try { taskbarReady = await taskbarController.WaitForInitialWindowAsync(TimeSpan.FromSeconds(3)); }
                catch { taskbarReady = false; }
                if (!IsCurrentLaunch(launch, token)) return;
                if (!taskbarReady) ReleaseTaskbarController(instance.Id);
            }

            if (!taskbarReady)
            {
                try
                {
                    var aumid = await AumidResolver.ResolveAsync(instance.ProcessID, instance.ProfilePath,
                        instance.RuntimeKind ?? BrowserKind.Chrome, TimeSpan.FromSeconds(5));
                    if (!IsCurrentLaunch(launch, token)) return;
                    var i = Instances.FirstOrDefault(x => x.Id == instance.Id);
                    if (i != null)
                    {
                        var appliedAumid = string.IsNullOrEmpty(i.AppUserModelId)
                            ? aumid
                            : i.AppUserModelId!;
                        i.AppUserModelId = appliedAumid;
                        await BrowserProcessIcon.ApplyToProcessWindowAsync(i.Id, i.ProcessID, ApplicationDirectory,
                            appliedAumid, launch.InitializationCancellation);
                        if (!IsCurrentLaunch(launch, token)) return;
                        Save();
                    }
                }
                catch { /* live taskbar metadata remains best-effort on the fallback path */ }
            }

            if (!IsCurrentLaunch(launch, token)) return;
            var usesProxyAuth = !string.IsNullOrEmpty(instance.SettingsSnapshot?.ProxyUsername)
                || !string.IsNullOrEmpty(instance.SettingsSnapshot?.ProxyPassword);
            var restoreURL = instance.LastPageURL?.Trim();
            var navigationTarget = launch.DeferredStartupURL ?? (RestoringInstanceID == instance.Id
                ? (!string.IsNullOrEmpty(restoreURL) ? restoreURL : instance.StartURL)
                : (usesProxyAuth ? instance.StartURL : null));

            if (!browserUse && !string.IsNullOrEmpty(navigationTarget))
            {
                try
                {
                    if (usesProxyAuth) await Task.Delay(900);
                    if (!IsCurrentLaunch(launch, token)) return;
                    if (configuration.Environment != null)
                    {
                        // The launch tab can be replaced during Chromium's first run. Give the
                        // extension bootstrap its own target and wait for its native connection.
                        await CreateBrowserStartupTabAsync(launch, token, navigationTarget!, background: false);
                    }
                    else await ScreenshotService.NavigateAsync(instance.DebugPort, navigationTarget!);
                }
                catch (Exception ex)
                {
                    if (IsCurrentLaunch(launch, token)) FinishLaunchFailure(ex, token);
                    return;
                }
            }

            // Populate the compact widget immediately; the periodic poll keeps it current later.
            if (!IsCurrentLaunch(launch, token)) return;
            await RefreshPageTitleAsync(instance);
            if (!IsCurrentLaunch(launch, token)) return;

            LaunchMessage = $"{instance.RuntimeName} 已启动";
            LaunchPhase = BrowserLaunchPhase.Succeeded;
            DiagnosticLog.Info("instance.ready",
                $"instance ready; instance={instance.Id}; pid={instance.ProcessID}; debugPort={instance.DebugPort}");
            LaunchingMode = null;
            LaunchingUsesProxy = null;
            LaunchingInstanceID = null;
            RestoringInstanceID = null;
            OnPropertyChanged(string.Empty);
            ScheduleAutomaticThumbnailRefresh(instance.Id);
            await Task.Delay(1200);
            if (!IsCurrentLaunch(launch, token) || LaunchPhase != BrowserLaunchPhase.Succeeded) return;
            LaunchMessage = "";
            LaunchPhase = BrowserLaunchPhase.Idle;
            LaunchToken = null;
            OnPropertyChanged(string.Empty);
        }

        private async Task CreateBrowserStartupTabAsync(BrowserLauncher.LaunchResult launch, Guid token, string url, bool background)
        {
            var instance = launch.Instance;
            using var timeout = CancellationTokenSource.CreateLinkedTokenSource(launch.InitializationCancellation);
            timeout.CancelAfter(TimeSpan.FromSeconds(5));
            using var browser = new BrowserDevTools();
            var owner = TcpListenerProcess.FindOwnerProcessId(instance.DebugPort);
            if (!IsExpectedInstanceProcess(instance) || (owner != instance.ProcessID && !TryAdoptDebugPortProcess(instance)))
                throw new YTrayException(YTrayError.LaunchFailed, "浏览器调试端口与启动实例不匹配");
            await browser.ConnectAsync(instance.DebugPort, timeout.Token);
            if (!IsCurrentLaunch(launch, token)) return;
            var options = new JObject { ["url"] = url };
            if (background)
            {
                options["newWindow"] = true;
                options["background"] = true;
                options["focus"] = false;
            }
            var result = await browser.SendAsync("Target.createTarget", options, timeout.Token);
            if (string.IsNullOrEmpty((string?)result["targetId"]))
                throw new YTrayException(YTrayError.LaunchFailed, "浏览器未创建插件启动页");
        }

        private async Task RecoverExtensionLaunchAsync(BrowserLauncher.LaunchResult launch, Guid token,
            BrowserRuntime runtime, LaunchSettings configuration, List<BrowserPlugin> plugins,
            BrowserInstance? restoring, ExtensionLoadingException failure, bool browserUse)
        {
            if (LaunchToken != token) return;
            DiagnosticLog.Error("extension.load", failure);
            var mode = launch.Instance.Mode;
            var usesProxy = LaunchingUsesProxy;
            if (!await DiscardIncompleteLaunchAsync(launch, configuration, restoring))
            {
                FinishLaunchFailure(new YTrayException(YTrayError.LaunchFailed, "插件加载失败，且未能关闭未完成的浏览器实例"), token);
                return;
            }
            if (browserUse)
            {
                FinishLaunchFailure(failure, token);
                return;
            }
            var prompt = new ExtensionLaunchPrompt(runtime, configuration, plugins.Count, failure.Message);
            bool proceed = false;
            try
            {
                IsConfirmingLaunch = true;
                if (ConfirmLaunchWithoutPlugins != null) proceed = ConfirmLaunchWithoutPlugins(prompt);
                else { FinishLaunchFailure(failure, token); return; }
            }
            catch (Exception ex) { FinishLaunchFailure(ex, token); return; }
            finally { IsConfirmingLaunch = false; }
            LaunchWasCancelled = !proceed;
            LaunchPhase = BrowserLaunchPhase.Idle;
            LaunchMessage = "";
            LaunchingMode = null;
            LaunchingUsesProxy = null;
            RestoringInstanceID = null;
            LaunchToken = null;
            OnPropertyChanged(string.Empty);
            if (!proceed) return;
            if (!prompt.CanSkipPlugins)
            {
                Report(new YTrayException(YTrayError.LaunchFailed, "代理认证插件未就绪，无法跳过认证继续启动"));
                return;
            }
            var retry = configuration.Clone();
            retry.DefaultPluginIDs.Clear();
            // Restored profiles can already contain plugins, including a partial successful load.
            retry.AdditionalFlags = (retry.AdditionalFlags ?? "") + "\n--disable-extensions";
            Launch(mode, retry, new List<Guid>(), restoring, usesProxy);
        }

        private async Task<bool> DiscardIncompleteLaunchAsync(BrowserLauncher.LaunchResult launch,
            LaunchSettings configuration, BrowserInstance? restoring)
        {
            // Keep the launch gate held while closing the incomplete process and asking the user.
            LaunchingInstanceID = null;
            bool stopped;
            _discardingLaunchID = launch.Instance.Id;
            try { stopped = await StopAsync(launch.Instance); }
            finally { _discardingLaunchID = null; }
            if (!stopped) return false;
            Instances.Remove(launch.Instance);
            _yakitLaunchApprovals.Remove(launch.Instance.Id);
            if (restoring != null) Instances.Insert(0, restoring);
            else
            {
                // Only remove the new profile owned by this failed launch, never a restored profile.
                var root = ResolveProfileRoot(configuration).TrimEnd(Path.DirectorySeparatorChar)
                    + Path.DirectorySeparatorChar;
                var profile = Path.GetFullPath(launch.Instance.ProfilePath);
                if (profile.StartsWith(root, StringComparison.OrdinalIgnoreCase)
                    && Path.GetFileName(profile) == launch.Instance.Id.ToString())
                {
                    try { if (Directory.Exists(profile)) Directory.Delete(profile, true); }
                    catch (Exception ex) { CrashGuard.Record("failed-profile-cleanup", ex); }
                }
            }
            Save();
            return true;
        }

        private void FinishLaunchFailure(Exception ex, Guid token)
        {
            if (LaunchToken != token) return;
            var failedInstanceID = LaunchingInstanceID;
            LaunchPhase = BrowserLaunchPhase.Idle;
            LaunchMessage = "";
            LaunchingMode = null;
            LaunchingUsesProxy = null;
            LaunchingInstanceID = null;
            RestoringInstanceID = null;
            LaunchToken = null;
            if (failedInstanceID is Guid id)
            {
                var failed = Instances.FirstOrDefault(instance => instance.Id == id);
                if (failed != null && (failed.ProcessID <= 0 || !IsExpectedInstanceProcess(failed)))
                    MarkStopped(id);
            }
            Report(ex);
        }

        public string? RememberPresetProxy()
        {
            try
            {
                var normalized = HTTPProxyAddress.Build(Settings.PresetProxyScheme, Settings.PresetProxyHost, Settings.PresetProxyPort);
                var remark = (Settings.PresetProxyRemark ?? "").Trim();
                var username = (Settings.PresetProxyUsername ?? "").Trim();
                var password = Settings.PresetProxyPassword;
                Settings.PresetProxyServer = normalized;
                Settings.PresetProxyHost = HTTPProxyAddress.Split(normalized).Host;
                Settings.PresetProxyUsername = username;
                Settings.PresetProxyRemark = remark;
                var recent = Settings.RecentProxyPresets;
                var existing = recent.FirstOrDefault(p =>
                    string.Equals(p.Server, normalized, StringComparison.OrdinalIgnoreCase) && p.Username == username);
                if (existing != null) recent.Remove(existing);
                var preset = new ProxyPreset(normalized, remark, username, password);
                if (existing != null) preset.Id = existing.Id;
                recent.Insert(0, preset);
                var retained = new HashSet<Guid>(BrowserEnvironments.Where(item => item.ProxyPresetId.HasValue)
                    .Select(item => item.ProxyPresetId!.Value));
                Settings.RecentProxyPresets = recent.Where((item, index) => index < 5 || retained.Contains(item.Id)).ToList();
                Save();
                return normalized;
            }
            catch (Exception ex)
            {
                Report(ex);
                return null;
            }
        }

        public async Task CheckPresetProxyAsync()
        {
            if (ProxyCheckPhase == ProxyCheckPhase.Checking) return;
            ProxyEndpoint endpoint;
            try
            {
                var server = HTTPProxyAddress.Build(Settings.PresetProxyScheme, Settings.PresetProxyHost, Settings.PresetProxyPort);
                endpoint = HTTPProxyAddress.Split(server);
            }
            catch (Exception ex)
            {
                ProxyCheckPhase = ProxyCheckPhase.Failure;
                ProxyCheckMessage = ex.Message;
                OnPropertyChanged(string.Empty);
                return;
            }
            ProxyCheckPhase = ProxyCheckPhase.Checking;
            ProxyCheckMessage = "检测中 · 最多 10 秒";
            ProxyCheckReport = null;
            OnPropertyChanged(string.Empty);
            var username = (Settings.PresetProxyUsername ?? "").Trim();
            var password = Settings.PresetProxyPassword;
            try
            {
                var report = await ProxyConnectivityChecker.CheckDefaultTargetsAsync(endpoint, username,
                    password, Settings.PresetProxyCheckTarget, ProxyConnectivityChecker.DefaultTimeout);
                if (_disposed) return;
                ProxyCheckReport = report;
                ProxyCheckPhase = report.IsSuccess ? ProxyCheckPhase.Success : ProxyCheckPhase.Failure;
                ProxyCheckMessage = report.Message;
            }
            catch (Exception ex)
            {
                ProxyCheckPhase = ProxyCheckPhase.Failure;
                ProxyCheckMessage = ex.Message;
                CrashGuard.Record("proxy-check", ex);
            }
            OnPropertyChanged(string.Empty);
        }

        public void SelectProxyPreset(ProxyPreset preset)
        {
            if (preset == null) return;
            try
            {
                var endpoint = HTTPProxyAddress.Split(preset.Server);
                Settings.PresetProxyServer = endpoint.Server;
                Settings.PresetProxyScheme = endpoint.Scheme;
                Settings.PresetProxyHost = endpoint.Host;
                Settings.PresetProxyPort = endpoint.Port;
                Settings.PresetProxyUsername = preset.Username;
                Settings.PresetProxyPassword = preset.Password;
                Settings.PresetProxyRemark = preset.Remark;
                ResetProxyCheck();
                Save();
            }
            catch { }
        }

        public void RemoveProxyPreset(ProxyPreset preset)
        {
            if (preset == null) return;
            var removed = Settings.RecentProxyPresets.RemoveAll(item => item != null && item.Id == preset.Id);
            if (removed > 0) Save();
        }

        public void UpdatePresetProxyServer(string value)
        {
            Settings.PresetProxyServer = value;
            try
            {
                var endpoint = HTTPProxyAddress.Split(value);
                Settings.PresetProxyScheme = endpoint.Scheme;
                Settings.PresetProxyHost = endpoint.Host;
                Settings.PresetProxyPort = endpoint.Port;
            }
            catch { }
            ResetProxyCheck();
            Save();
        }
        public void UpdatePresetProxyScheme(ProxyScheme v) { Settings.PresetProxyScheme = v; SyncPresetProxyServer(); }
        public void UpdatePresetProxyHost(string v) { Settings.PresetProxyHost = v; SyncPresetProxyServer(); }
        public void UpdatePresetProxyPort(int v) { Settings.PresetProxyPort = v; SyncPresetProxyServer(); }
        public void UpdatePresetProxyUsername(string v) { Settings.PresetProxyUsername = v; ResetProxyCheck(); Save(); }
        public void UpdatePresetProxyPassword(string v) { Settings.PresetProxyPassword = v; ResetProxyCheck(); Save(); }
        public void UpdatePresetProxyRemark(string v) { Settings.PresetProxyRemark = v; Save(); }
        public void UpdatePresetProxyCheckTarget(string v) { Settings.PresetProxyCheckTarget = v; ResetProxyCheck(); Save(); }

        private void SyncPresetProxyServer()
        {
            try
            {
                var server = HTTPProxyAddress.Build(Settings.PresetProxyScheme, Settings.PresetProxyHost, Settings.PresetProxyPort);
                Settings.PresetProxyServer = server;
            }
            catch { }
            ResetProxyCheck();
            Save();
        }

        private void ResetProxyCheck()
        {
            ProxyCheckPhase = ProxyCheckPhase.Idle;
            ProxyCheckMessage = "";
            ProxyCheckReport = null;
        }

        private string NextAvailableDockBadge()
        {
            var used = new HashSet<string>(RunningInstances
                .Where(i => !string.IsNullOrEmpty(i.DockBadge))
                .Select(i => i.DockBadge!));
            for (int ordinal = 1; ordinal <= 702; ordinal++)
            {
                var candidate = DockBadgeLabel.DefaultLabel(ordinal);
                if (!used.Contains(candidate)) return candidate;
            }
            return "ZZ";
        }

        public async Task RefreshManifestAsync()
        {
            ErrorMessage = null;
            try { AvailableVersions = await RuntimeInstaller.FetchVersionsAsync(); }
            catch (Exception ex) { Report(ex); }
            OnPropertyChanged(string.Empty);
        }

        public async Task RefreshExtensionManifestAsync()
        {
            ExtensionStatusMessage = "正在获取插件版本…";
            OnPropertyChanged(string.Empty);
            try
            {
                ExtensionManifest = await ExtensionInstaller.FetchManifestAsync();
                ExtensionStatusMessage = "";
            }
            catch (Exception ex)
            {
                ExtensionStatusMessage = ex.Message;
                Report(ex);
            }
            OnPropertyChanged(string.Empty);
        }

        internal ExtensionReleaseVersion? AvailableExtensionUpdate
        {
            get
            {
                var installedVersion = ManagedExtension?.Version;
                var bundledVersion = ExtensionInstaller.BundledExtension?.Version;
                return ExtensionManifest?.Versions.FirstOrDefault(release =>
                    ExtensionInstaller.EnterpriseArtifact(release) != null
                    && ExtensionInstaller.CompareVersions(release.Version, installedVersion) > 0
                    && ExtensionInstaller.CompareVersions(release.Version, bundledVersion) > 0);
            }
        }

        public bool IsExtensionUpdateAvailable => AvailableExtensionUpdate != null;

        public async Task InstallExtensionAsync(ExtensionReleaseVersion? version = null)
        {
            if (IsInstallingExtension) return;
            var target = version ?? AvailableExtensionUpdate;
            if (target == null)
            {
                if (InstallBundledExtensionIfNeeded(force: true))
                {
                    ExtensionInstallPercent = 100;
                    OnPropertyChanged(string.Empty);
                    return;
                }
                Report(new YTrayException(YTrayError.ExtensionInstallFailed, "没有可安装的插件版本，请先刷新插件清单"));
                return;
            }
            IsInstallingExtension = true;
            ErrorMessage = null;
            ExtensionInstallPercent = 0;
            ExtensionStatusMessage = $"正在准备 Yakit 插件 {target.Version}…";
            var previousId = ManagedExtension?.Id;
            var wasEnabled = ManagedExtension?.Enabled ?? true;
            OnPropertyChanged(string.Empty);
            try
            {
                var progress = new Progress<RuntimeInstaller.InstallProgress>(value =>
                {
                    ExtensionInstallPercent = value.Percent;
                    ExtensionStatusMessage = value.Message ?? "正在安装…";
                    OnPropertyChanged(string.Empty);
                });
                var directory = await ExtensionInstaller.InstallAsync(target, ApplicationDirectory, progress);
                RegisterManagedExtension(directory, previousId, wasEnabled);
                ExtensionInstaller.ClearManagedExtensionRemoved(ApplicationDirectory);
                ExtensionInstaller.CleanupOldVersions(ApplicationDirectory, target.Version);
                ExtensionInstallPercent = 100;
                ExtensionStatusMessage = $"Yakit 插件 {target.Version} 安装完成";
            }
            catch (Exception ex)
            {
                Report(ex);
                ExtensionStatusMessage = ErrorMessage ?? "插件安装失败";
            }
            finally
            {
                IsInstallingExtension = false;
                OnPropertyChanged(string.Empty);
            }
        }

        /// <summary>
        /// Upserts the extracted managed-extension directory. Unlike AddPlugin this keeps the
        /// previous plugin Id on upgrades so Settings.DefaultPluginIDs stays valid, and throws
        /// inward errors to the caller instead of swallowing them.
        /// </summary>
        private void RegisterManagedExtension(string directory, Guid? previousId, bool enabled)
        {
            var manifestPath = Path.Combine(directory, "manifest.json");
            var manifest = Newtonsoft.Json.JsonConvert.DeserializeObject<PluginManifest>(File.ReadAllText(manifestPath));
            if (manifest == null || string.IsNullOrWhiteSpace(manifest.Name))
                throw new YTrayException(YTrayError.InvalidPlugin, directory);
            var fullDirectory = Path.GetFullPath(directory)
                .TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar);
            var existing = Plugins.FirstOrDefault(p => p.Id == previousId) ?? Plugins.FirstOrDefault(p =>
                string.Equals((p.Path ?? "").TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar),
                    fullDirectory, StringComparison.OrdinalIgnoreCase));
            var plugin = new BrowserPlugin
            {
                Id = existing?.Id ?? Guid.NewGuid(),
                Name = manifest.Name, Version = manifest.Version,
                Path = fullDirectory,
                IconPath = PluginIconSource.ResolveIconPath(fullDirectory),
                ManifestVersion = manifest.ManifestVersion,
                Enabled = existing?.Enabled ?? enabled,
                PinToToolbar = existing?.PinToToolbar ?? true,
                CreatedAt = existing?.CreatedAt ?? DateTime.Now,
            };
            if (existing != null) Plugins[Plugins.IndexOf(existing)] = plugin;
            else Plugins.Add(plugin);
            SynchronizeDefaultPluginIDs();
            Save();
        }

        public async Task InstallAsync(MirrorVersion version)
        {
            IsInstalling = true;
            ErrorMessage = null;
            InstallProgressPercent = 0;
            InstallBytesReceived = 0;
            InstallBytesTotal = null;
            ActivityMessage = $"正在准备 {version.Version}…";
            OnPropertyChanged(string.Empty);
            try
            {
                var progress = new Progress<RuntimeInstaller.InstallProgress>(value =>
                {
                    InstallProgressPercent = value.Percent;
                    InstallBytesReceived = value.BytesReceived;
                    InstallBytesTotal = value.TotalBytes;
                    ActivityMessage = value.Message ?? "正在安装…";
                    OnPropertyChanged(string.Empty);
                });
                var rt = await RuntimeInstaller.InstallAsync(version, ApplicationDirectory, progress);
                Upsert(rt);
                InstallProgressPercent = 100;
                ActivityMessage = $"已安装 {version.Version}";
                DiagnosticLog.Info("runtime.install", $"installed Chrome for Testing {version.Version}");
            }
            catch (Exception ex)
            {
                Report(ex);
                ActivityMessage = ErrorMessage ?? "安装失败";
            }
            finally
            {
                IsInstalling = false;
                OnPropertyChanged(string.Empty);
            }
        }

        private void RefreshProcessStates()
        {
            var changed = false;
            foreach (var i in Instances.ToList())
            {
                if (i.Status != InstanceStatus.Running) continue;
                if (i.ProcessID <= 0 || !IsExpectedInstanceProcess(i))
                {
                    i.Status = InstanceStatus.Stopped;
                    _yakitLaunchApprovals.Remove(i.Id);
                    ReleaseTaskbarController(i.Id);
                    BrowserProcessIcon.Remove(i.Id, ApplicationDirectory);
                    ProxyAuthenticationExtension.Remove(i.Id, ApplicationDirectory);
                    changed = true;
                }
            }
            if (changed) { ConsolidateHistoryBadges(); Save(); }
        }

        private bool IsExpectedInstanceProcess(BrowserInstance instance)
        {
            if (instance == null || instance.ProcessID <= 0) return false;
            if (_launches.TryGetValue(instance.Id, out var owned))
            {
                if (owned.Process.Id == instance.ProcessID && IsProcessUsable(owned.Process)) return true;
            }

            if (IsExpectedProcess(instance, instance.ProcessID)) return true;
            return TryAdoptDebugPortProcess(instance);
        }

        private bool IsExpectedProcess(BrowserInstance instance, int processID)
        {
            var expectedExecutable = RuntimeFor(instance)?.ExecutablePath;
            if (processID <= 0 || string.IsNullOrWhiteSpace(expectedExecutable) || !File.Exists(expectedExecutable)) return false;
            try
            {
                using (var process = System.Diagnostics.Process.GetProcessById(processID))
                {
                    if (process.HasExited) return false;
                    var actualExecutable = process.MainModule?.FileName;
                    if (string.IsNullOrWhiteSpace(actualExecutable)
                        || !string.Equals(Path.GetFullPath(actualExecutable), Path.GetFullPath(expectedExecutable),
                            StringComparison.OrdinalIgnoreCase)) return false;

                    // StartedAt is recorded immediately after Process.Start. A reused PID points to
                    // a different process generation and must never be focused or terminated.
                    return Math.Abs((process.StartTime - instance.StartedAt).TotalSeconds) <= 10;
                }
            }
            catch { return false; }
        }

        private bool TryAdoptDebugPortProcess(BrowserInstance instance)
        {
            var processID = TcpListenerProcess.FindOwnerProcessId(instance.DebugPort);
            if (processID <= 0 || processID == instance.ProcessID || !IsExpectedProcess(instance, processID)) return false;
            var previousProcessID = instance.ProcessID;
            instance.ProcessID = processID;
            ReleaseTaskbarController(instance.Id);
            Save();
            DiagnosticLog.Info("instance.process-transfer",
                $"adopted browser process; instance={instance.Id}; oldPid={previousProcessID}; pid={processID}; debugPort={instance.DebugPort}");
            return true;
        }

        private async Task RecoverTransferredProcessAsync(BrowserLauncher.LaunchResult launch)
        {
            for (var attempt = 0; attempt < 30; attempt++)
            {
                if (!_launches.TryGetValue(launch.Instance.Id, out var current) || !ReferenceEquals(current, launch)) return;
                if (TryAdoptDebugPortProcess(launch.Instance)) return;
                await Task.Delay(100);
            }
            if (_launches.TryGetValue(launch.Instance.Id, out var pending) && ReferenceEquals(pending, launch))
                MarkStopped(launch.Instance.Id);
        }

        private void MarkStopped(Guid id)
        {
            _yakitLaunchApprovals.Remove(id);
            if (_launches.TryGetValue(id, out var launch))
            {
                _launches.Remove(id);
                launch.Dispose();
            }
            ReleaseTaskbarController(id);
            BrowserProcessIcon.Remove(id, ApplicationDirectory);
            ProxyAuthenticationExtension.Remove(id, ApplicationDirectory);
            if (LaunchingInstanceID == id && IsLaunching && LaunchToken is Guid token)
                FinishLaunchFailure(new YTrayException(YTrayError.LaunchFailed, "浏览器进程在完成启动前退出"), token);
            var i = Instances.FirstOrDefault(x => x.Id == id);
            if (i != null)
            {
                var wasRunning = i.Status == InstanceStatus.Running;
                i.Status = InstanceStatus.Stopped;
                ConsolidateHistoryBadges();
                Save();
                if (wasRunning)
                    DiagnosticLog.Info("instance.exit", $"browser exited; instance={i.Id}; pid={i.ProcessID}");
            }
        }

        private void ReleaseTaskbarController(Guid id)
        {
            if (!_taskbarControllers.TryGetValue(id, out var controller)) return;
            _taskbarControllers.Remove(id);
            try { controller.Dispose(); } catch { }
        }

        private void ConsolidateHistoryBadges()
        {
            var history = HistoryInstances.Where(instance => instance.Id != _discardingLaunchID).ToList();
            var newestByBadge = new Dictionary<string, BrowserInstance>();
            foreach (var i in history)
            {
                var badge = i.DockBadge;
                if (string.IsNullOrEmpty(badge)) continue;
                if (newestByBadge.TryGetValue(badge!, out var cur) && cur.StartedAt >= i.StartedAt) continue;
                newestByBadge[badge!] = i;
            }
            var removed = history.Where(i => !string.IsNullOrEmpty(i.DockBadge)
                && newestByBadge.TryGetValue(i.DockBadge!, out var n) && n.Id != i.Id).ToList();
            foreach (var i in removed)
            {
                Instances.Remove(i);
                BrowserProcessIcon.Remove(i.Id, ApplicationDirectory);
                InstanceThumbnailStorage.RemoveThumbnail(i, ApplicationDirectory);
            }
        }

        private async Task RefreshRunningPageTitlesAsync()
        {
            if (_disposed || _pageRefreshInFlight) return;
            var targets = RunningInstances.Select(i => (i.Id, i.DebugPort)).ToList();
            if (targets.Count == 0) return;
            _pageRefreshInFlight = true;
            try
            {
                var requests = targets.Select(async target =>
                {
                    var state = await ScreenshotService.CurrentPageStateAsync(target.DebugPort);
                    return (target.Id, State: state);
                }).ToArray();
                var results = await Task.WhenAll(requests);
                if (_disposed) return;
                var changed = false;
                foreach (var result in results)
                {
                    if (!result.State.HasValue) continue;
                    var state = result.State.Value;
                    var i = Instances.FirstOrDefault(x => x.Id == result.Id);
                    if (i == null) continue;
                    if (!string.IsNullOrEmpty(state.Title) && i.LastPageTitle != state.Title) { i.LastPageTitle = state.Title; changed = true; }
                    var url = ScreenshotService.PageUrlForHistory(state.URL);
                    if (!string.IsNullOrEmpty(url) && i.LastPageURL != url) { i.LastPageURL = url; changed = true; }
                }
                if (changed) SaveDeferred();
            }
            catch (Exception ex)
            {
                CrashGuard.Record("refresh-page-state", ex);
            }
            finally { _pageRefreshInFlight = false; }
        }

        private async Task RefreshPageTitleAsync(BrowserInstance instance)
        {
            var state = await ScreenshotService.CurrentPageStateAsync(instance.DebugPort, 5);
            if (_disposed || !state.HasValue) return;
            var s = state.Value;
            var i = Instances.FirstOrDefault(x => x.Id == instance.Id);
            if (i == null || !ReferenceEquals(i, instance)) return;
            if (!string.IsNullOrEmpty(s.Title)) i.LastPageTitle = s.Title;
            var url = ScreenshotService.PageUrlForHistory(s.URL);
            if (!string.IsNullOrEmpty(url)) i.LastPageURL = url;
            SaveDeferred();
        }

        private void ScheduleAutomaticThumbnailRefresh(Guid? forceInstanceID = null)
        {
            var now = DateTime.UtcNow;
            foreach (var instance in RunningInstances)
            {
                var isForced = instance.Id == forceInstanceID;
                var last = _lastThumbnailAttempt.TryGetValue(instance.Id, out var t)
                    ? t : (instance.ThumbnailUpdatedAt ?? DateTime.MinValue);
                if (!isForced && now - last < ThumbnailRefreshInterval) continue;
                if (_thumbnailInFlight.Contains(instance.Id)) continue;
                _thumbnailInFlight.Add(instance.Id);
                _lastThumbnailAttempt[instance.Id] = now;
                CrashGuard.Observe(CaptureAutomaticThumbnailAsync(instance), "automatic-thumbnail");
            }
        }

        private async Task CaptureAutomaticThumbnailAsync(BrowserInstance instance)
        {
            try { await CaptureAndStoreThumbnailAsync(instance); }
            finally
            {
                if (!_disposed) _thumbnailInFlight.Remove(instance.Id);
            }
        }

        private async Task CaptureAndStoreThumbnailAsync(BrowserInstance instance)
        {
            if (!Instances.Any(i => i.Id == instance.Id && i.Status == InstanceStatus.Running)) return;
            var output = InstanceThumbnailStorage.ThumbnailURL(instance.Id, ApplicationDirectory);
            try
            {
                var captured = await ScreenshotService.CaptureThumbnailAsync(instance.DebugPort, instance.Id, output);
                var i = Instances.FirstOrDefault(x => x.Id == instance.Id);
                if (!_disposed && i != null)
                {
                    i.ThumbnailPath = captured;
                    i.ThumbnailUpdatedAt = DateTime.Now;
                    i.PreviewError = null;
                    SaveDeferred();
                }
            }
            catch
            {
                var i = Instances.FirstOrDefault(x => x.Id == instance.Id);
                if (i != null && string.IsNullOrWhiteSpace(i.ThumbnailPath))
                {
                    i.PreviewError = "页面预览暂不可用";
                    OnPropertyChanged(string.Empty);
                }
            }
        }

        private void Load()
        {
            var state = StatePersistence.Load(ApplicationDirectory);
            if (state == null) return;
            Runtimes.Clear();
            foreach (var r in state.Runtimes ?? Enumerable.Empty<BrowserRuntime>())
                if (r != null) Runtimes.Add(r);
            Plugins.Clear();
            foreach (var p in state.Plugins ?? Enumerable.Empty<BrowserPlugin>())
                if (p != null) Plugins.Add(p);
            Instances.Clear();
            foreach (var i in state.Instances ?? Enumerable.Empty<BrowserInstance>())
                if (i != null) Instances.Add(i);
            Settings = state.Settings ?? new LaunchSettings();
            BrowserEnvironments.Clear();
            foreach (var environment in state.BrowserEnvironments ?? Enumerable.Empty<BrowserEnvironment>())
                if (environment != null) BrowserEnvironments.Add(environment);
            NormalizeLoadedState();
            Save();
        }

        private void Save()
        {
            if (_disposed) return;
            _stateDirty = true;
            PersistPendingState();
            OnPropertyChanged(string.Empty);
        }

        private void SaveDeferred()
        {
            if (_disposed) return;
            _stateDirty = true;
            _persistenceTimer.Stop();
            _persistenceTimer.Start();
            OnPropertyChanged(string.Empty);
        }

        private void PersistPendingState()
        {
            if (!_stateDirty) return;
            var state = new PersistedState
            {
                BrowserEnvironments = BrowserEnvironments.ToList(),
                Runtimes = Runtimes.ToList(),
                Plugins = Plugins.ToList(),
                Instances = Instances.ToList(),
                Settings = Settings,
            };
            try
            {
                StatePersistence.Save(ApplicationDirectory, state);
                _stateDirty = false;
            }
            catch (Exception ex)
            {
                CrashGuard.Record("state-save", ex);
            }
        }

        private void NormalizeLoadedState()
        {
            Settings.HomeURL = Settings.HomeURL ?? "chrome://newtab";
            Settings.ProxyServer = Settings.ProxyServer ?? "";
            Settings.ProxyUsername = Settings.ProxyUsername ?? "";
            Settings.ProxyPassword = Settings.ProxyPassword ?? "";
            Settings.PresetProxyServer = Settings.PresetProxyServer ?? LaunchSettings.DefaultPresetProxyServer;
            Settings.PresetProxyHost = Settings.PresetProxyHost ?? "127.0.0.1";
            Settings.PresetProxyUsername = Settings.PresetProxyUsername ?? "";
            Settings.PresetProxyPassword = Settings.PresetProxyPassword ?? "";
            Settings.PresetProxyRemark = Settings.PresetProxyRemark ?? "";
            Settings.PresetProxyCheckTarget = Settings.PresetProxyCheckTarget ?? "";
            Settings.AdditionalFlags = Settings.AdditionalFlags ?? "";
            Settings.ProfileRootPath = Settings.ProfileRootPath ?? "";
            Settings.DockBadge = Settings.DockBadge ?? "";
            Settings.DefaultPluginIDs = Settings.DefaultPluginIDs ?? new List<Guid>();
            Settings.RecentProxyPresets = Settings.RecentProxyPresets ?? new List<ProxyPreset>();

            foreach (var runtime in Runtimes)
            {
                runtime.Name = runtime.Name ?? "";
                runtime.Version = runtime.Version ?? "";
                runtime.Architecture = runtime.Architecture ?? "";
                runtime.ExecutablePath = runtime.ExecutablePath ?? "";
                var previousKind = runtime.Kind;
                if (SystemBrowserDiscovery.NormalizeIdentity(runtime) && runtime.Kind != previousKind)
                {
                    var migratedInstances = MigrateAssociatedInstanceRuntimeIdentity(
                        runtime, previousKind, Instances);
                    DiagnosticLog.Info("runtime.identity",
                        $"reclassified {previousKind.Title()} -> {runtime.DisplayTitle}; " +
                        $"path={runtime.ExecutablePath}; history={migratedInstances}");
                }
            }
            foreach (var plugin in Plugins)
            {
                plugin.Name = plugin.Name ?? "";
                plugin.Version = plugin.Version ?? "";
                plugin.Path = plugin.Path ?? "";
                plugin.IconPath = plugin.IconPath ?? "";
                if (string.IsNullOrWhiteSpace(plugin.IconPath) || !File.Exists(plugin.IconPath))
                    plugin.IconPath = PluginIconSource.ResolveIconPath(plugin.Path);
            }
            var managedPluginId = ManagedExtension?.Id;
            foreach (var plugin in Plugins.Where(plugin => !plugin.PinToToolbar.HasValue))
                plugin.PinToToolbar = plugin.Id == managedPluginId;
            SynchronizeDefaultPluginIDs();
            foreach (var instance in Instances)
            {
                instance.Name = instance.Name ?? "浏览器实例";
                instance.RuntimeName = instance.RuntimeName ?? "浏览器";
                instance.ProfilePath = instance.ProfilePath ?? "";
                instance.StartURL = instance.StartURL ?? "chrome://newtab";
                instance.LastPageURL = ScreenshotService.PageUrlForHistory(instance.LastPageURL);
                instance.PluginIDs = instance.PluginIDs ?? new List<Guid>();
                if (instance.Status == InstanceStatus.Running && !IsExpectedInstanceProcess(instance))
                    instance.Status = InstanceStatus.Stopped;
            }
        }

        internal static int MigrateAssociatedInstanceRuntimeIdentity(BrowserRuntime runtime,
            BrowserKind previousKind, IEnumerable<BrowserInstance> instances)
        {
            if (runtime == null || instances == null || runtime.Kind == previousKind) return 0;
            var migrated = 0;
            foreach (var instance in instances.Where(item => item != null && item.RuntimeID == runtime.Id))
            {
                if (instance.RuntimeKind != null && instance.RuntimeKind != previousKind) continue;
                instance.RuntimeKind = runtime.Kind;
                instance.RuntimeName = runtime.DisplayTitle;
                migrated++;
            }
            return migrated;
        }

        private void Report(Exception ex)
        {
            DiagnosticLog.Error("store.error", ex);
            ErrorMessage = ex is YTrayException ye ? ((Exception)ye).Message : ex.Message;
            OnPropertyChanged(nameof(ErrorMessage));
        }

        public event PropertyChangedEventHandler? PropertyChanged;
        protected void OnPropertyChanged([CallerMemberName] string? name = null) =>
            PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(name));

        public void Dispose()
        {
            if (_disposed) return;
            _systemControl?.Dispose();
            _controlGateway?.Dispose();
            _mcpServer.Dispose();
            _browserUse?.Dispose();
            _timer?.Stop();
            _persistenceTimer?.Stop();
            PersistPendingState();
            _disposed = true;
            foreach (var launch in _launches.Values.ToList())
            {
                try { launch.Dispose(); } catch { }
            }
            _launches.Clear();
            foreach (var controller in _taskbarControllers.Values.ToList())
            {
                try { controller.Dispose(); } catch { }
            }
            _taskbarControllers.Clear();
            _thumbnailInFlight.Clear();
            _lastThumbnailAttempt.Clear();
            PropertyChanged = null;
        }
    }

    public static class InstanceThumbnailStorage
    {
        public static string ThumbnailURL(Guid instanceId, string applicationDirectory) =>
            Path.Combine(applicationDirectory, "Thumbnails", instanceId + ".jpg");

        public static void RemoveThumbnail(BrowserInstance instance, string applicationDirectory)
        {
            try { var p = ThumbnailURL(instance.Id, applicationDirectory); if (File.Exists(p)) File.Delete(p); } catch { }
        }
    }
}
