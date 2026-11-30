#nullable enable
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using Microsoft.Win32;
using Newtonsoft.Json.Linq;
using YTray.Core;
using YTray.Core.SystemControl;
using YTray.Models;

namespace YTray.Native
{
    internal static class WindowsApplicationControl
    {
        internal sealed class App
        {
            internal string Name = "", Path = "";
            internal bool IsBrowser;
            internal readonly HashSet<string> Labels = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            internal string Id => System.IO.Path.GetFileNameWithoutExtension(Path).ToLowerInvariant();
            internal string[] NotificationLabels()
            {
                var labels = new HashSet<string>(Labels, StringComparer.OrdinalIgnoreCase) { Name, Id };
                try {
                    var version = FileVersionInfo.GetVersionInfo(Path);
                    if (!string.IsNullOrWhiteSpace(version.FileDescription)) labels.Add(version.FileDescription!);
                    if (!string.IsNullOrWhiteSpace(version.ProductName)) labels.Add(version.ProductName!);
                } catch (Exception error) when (error is Win32Exception or IOException or UnauthorizedAccessException or ArgumentException) { }
                return labels.Where(label => !string.IsNullOrWhiteSpace(label)).Select(label => label.Trim()).ToArray();
            }
            internal JObject Json(WindowsControlTarget[] windows, bool? running, bool trayIconAvailable)
            {
                var item = new JObject { ["app"] = Id, ["name"] = Name, ["executable"] = Path, ["windows"] = new JArray(windows.Select(WindowJson)) };
                if (running.HasValue) {
                    item["running"] = running.Value || windows.Length != 0;
                    item["window_status"] = windows.Length != 0 ? "window_available" : trayIconAvailable ? "in_tray" : running.Value ? "running_without_window" : "not_running";
                }
                return item;
            }
        }
        private static List<App>? _installed;
        private static DateTime _scanned;
        internal static List<App> Installed()
        {
            lock (typeof(WindowsApplicationControl)) {
                if (_installed != null && DateTime.UtcNow - _scanned < TimeSpan.FromMinutes(2)) return _installed.ToList();
                var apps = new Dictionary<string, App>(StringComparer.OrdinalIgnoreCase);
                void Add(string? path, string? name = null, bool browser = false) {
                    if (path == null || string.IsNullOrWhiteSpace(path)) return;
                    path = Environment.ExpandEnvironmentVariables(path.Trim().Trim('"'));
                    if (!System.IO.Path.IsPathRooted(path) || !path.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) || !File.Exists(path)) return;
                    path = System.IO.Path.GetFullPath(path);
                    if (!apps.TryGetValue(path, out var app)) apps.Add(path, app = new App { Path = path, Name = name ?? DisplayName(path) });
                    if (!string.IsNullOrWhiteSpace(name)) app.Labels.Add(name!);
                    app.IsBrowser |= browser;
                }
                foreach (var browser in SystemBrowserDiscovery.Discover()) Add(browser.ExecutablePath, browser.DisplayTitle, browser: true);
                foreach (var hive in new[] { RegistryHive.CurrentUser, RegistryHive.LocalMachine }) foreach (var view in new[] { RegistryView.Registry64, RegistryView.Registry32 }) {
                    try {
                        using var root = RegistryKey.OpenBaseKey(hive, view);
                        using var paths = root.OpenSubKey(@"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths");
                        foreach (var keyName in paths?.GetSubKeyNames() ?? Array.Empty<string>()) {
                            using var key = paths!.OpenSubKey(keyName); Add(key?.GetValue(null) as string);
                        }
                    } catch { }
                }
                foreach (var folder in new[] { Environment.SpecialFolder.Programs, Environment.SpecialFolder.CommonPrograms }) {
                    var directory = Environment.GetFolderPath(folder);
                    try {
                        foreach (var link in Directory.EnumerateFiles(directory, "*.lnk", SearchOption.AllDirectories).Take(1000)) {
                            var shortcut = ShellLink.ReadTargetAndArgs(link);
                            // A bare app executable is sufficient. Shortcut command lines never
                            // become an additional command-execution interface.
                            if (string.IsNullOrWhiteSpace(shortcut.arguments)) Add(shortcut.target, System.IO.Path.GetFileNameWithoutExtension(link));
                        }
                    } catch { }
                }
                foreach (var name in new[] { "notepad.exe", "calc.exe", "mspaint.exe", "explorer.exe" })
                    Add(System.IO.Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), name));
                Add(System.IO.Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.System), "notepad.exe"));
                Add(System.IO.Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.System), "calc.exe"));
                _installed = apps.Values.OrderBy(a => a.Name).ToList(); _scanned = DateTime.UtcNow;
                return _installed.ToList();
            }
        }
        internal static List<App> Available(IEnumerable<WindowsControlTarget> windows)
        {
            var apps = Installed();
            var known = apps.Select(app => app.Path).ToHashSet(StringComparer.OrdinalIgnoreCase);
            foreach (var window in windows)
                if (known.Add(window.Executable))
                    apps.Add(new App { Name = DisplayName(window.Executable), Path = window.Executable });
            return apps;
        }
        internal static bool IsBrowserExecutable(string executable) => Installed().Any(app => app.IsBrowser && SamePath(app.Path, executable));

        internal static Dictionary<string, List<(int Pid, long Created)>> RunningProcesses(IEnumerable<string> executables)
        {
            var paths = new HashSet<string>(executables, StringComparer.OrdinalIgnoreCase);
            var result = new Dictionary<string, List<(int Pid, long Created)>>(StringComparer.OrdinalIgnoreCase);
            if (paths.Count == 0) return result;
            var names = new HashSet<string>(paths.Select(path => System.IO.Path.GetFileNameWithoutExtension(path)), StringComparer.OrdinalIgnoreCase);
            foreach (var process in Process.GetProcesses()) using (process) {
                try {
                    if (!names.Contains(process.ProcessName)) continue;
                    var path = WindowsControlTarget.ProcessExecutable(process);
                    if (!paths.Contains(path)) continue;
                    var instance = (process.Id, process.StartTime.ToUniversalTime().Ticks);
                    if (!result.TryGetValue(path, out var matches)) result.Add(path, matches = new List<(int, long)>());
                    matches.Add(instance);
                } catch (Exception error) when (error is Win32Exception or InvalidOperationException or ControlException or ArgumentException) { }
            }
            return result;
        }
        internal static App Find(string query, WindowsControlTarget[] windows)
        {
            if (string.IsNullOrWhiteSpace(query)) throw new ControlException("AppNotFound", "请提供应用名称，例如 chrome 或 notepad");
            var apps = Available(windows);
            if (System.IO.Path.IsPathRooted(query) && query.EndsWith(".exe", StringComparison.OrdinalIgnoreCase)) {
                var path = System.IO.Path.GetFullPath(query);
                var exact = apps.FirstOrDefault(app => SamePath(app.Path, path));
                if (exact != null) return exact;
                if (File.Exists(path)) return new App { Path = path, Name = DisplayName(path) };
            }
            var normalized = System.IO.Path.GetFileNameWithoutExtension(query.Trim());
            var matches = apps.Where(a => string.Equals(a.Id, normalized, StringComparison.OrdinalIgnoreCase)
                || string.Equals(a.Name, query, StringComparison.OrdinalIgnoreCase) || a.Labels.Contains(query)).ToArray();
            if (matches.Length == 0) matches = apps.Where(a => a.Name.Contains(query, StringComparison.OrdinalIgnoreCase)).ToArray();
            if (matches.Length > 1) {
                var running = matches.Where(app => windows.Any(window => SamePath(window.Executable, app.Path))).ToArray();
                if (running.Length == 1) return running[0];
                if (running.Length == 0) {
                    var processes = RunningProcesses(matches.Select(app => app.Path));
                    var active = matches.Where(app => processes.ContainsKey(app.Path)).ToArray();
                    if (active.Length == 1) return active[0];
                    if (active.Length == 0 && matches.All(app => string.Equals(app.Name, matches[0].Name, StringComparison.OrdinalIgnoreCase))) return matches[0];
                }
            }
            if (matches.Length != 1) throw new ControlException(matches.Length == 0 ? "AppNotFound" : "AppAmbiguous", matches.Length == 0
                ? "未找到应用，请先 list_apps(query) 查看名称，或提供应用的 EXE 路径" : "找到多个应用，请使用 list_apps 返回的 executable 指定应用");
            return matches[0];
        }
        internal static ProcessStartInfo FolderStartInfo(string path)
        {
            const string invalidPath = "请输入 Windows 文件夹的绝对路径";
            string directory;
            try
            {
                var root = Path.GetPathRoot(path);
                if (root == null || root.Length < 3 || root.StartsWith(@"\\?\", StringComparison.Ordinal)
                    || root.StartsWith(@"\\.\", StringComparison.Ordinal))
                    throw new ControlException("InvalidPath", invalidPath);
                directory = Path.GetFullPath(path);
            }
            catch (Exception error) when (error is ArgumentException || error is NotSupportedException || error is PathTooLongException)
            {
                throw new ControlException("InvalidPath", invalidPath);
            }
            if (!Directory.Exists(directory))
                throw new ControlException("FolderUnavailable", "找不到可访问的文件夹，请检查路径");
            return new ProcessStartInfo { FileName = directory, Verb = "open", UseShellExecute = true };
        }

        internal static async Task<(WindowsControlTarget Target, bool Reused, bool RestoredFromTray)> LaunchAsync(App app, bool newWindow, string? url = null,
            CancellationToken cancellation = default, Action<string, WindowsControlTarget?>? progress = null,
            Func<App, List<(int Pid, long Created)>, Task<(WindowsControlTarget Target, bool Invoked)>>? restoreTray = null,
            Action? requireActive = null, Func<IntPtr>? getCurrentProcessWindow = null)
        {
            requireActive?.Invoke();
            ControlCancellation.Check(cancellation);
            Uri? destination = null;
            if (url != null && (!app.IsBrowser || !Uri.TryCreate(url, UriKind.Absolute, out destination) || destination.UserInfo.Length != 0
                || destination.Scheme != "https" && destination.Scheme != "http"))
                throw new ControlException("InvalidArguments", "url 仅支持浏览器的 http/https 地址");
            List<WindowsControlTarget> AppWindows(string path) => WindowsControlTarget.Enumerate(path, getCurrentProcessWindow?.Invoke() ?? IntPtr.Zero);
            var before = AppWindows(app.Path);
            if (!newWindow && destination == null) {
                var existing = OrderAppWindows(before).FirstOrDefault();
                if (existing != null) {
                    progress?.Invoke("activate", existing);
                    await ActivateAsync(existing, cancellation, requireActive).ConfigureAwait(false);
                    return (WindowsControlTarget.Resolve(existing.Handle), true, false);
                }
                if (restoreTray != null && RunningProcesses(new[] { app.Path }).TryGetValue(app.Path, out var running)) {
                    (WindowsControlTarget Target, bool Invoked)? restored = null;
                    try {
                        restored = await restoreTray(app, running).ConfigureAwait(false);
                    } catch (ControlException error) when (error.ExecutionState == "NotStarted" && error.Code is ("TrayIconUnavailable" or "TrayScopeUnavailable")) { }
                    if (restored is { } result) try {
                        if (!IsForeground(result.Target.Handle)) {
                            progress?.Invoke("activate", result.Target);
                            await ActivateAsync(result.Target, cancellation, requireActive).ConfigureAwait(false);
                        }
                        result.Target.Revalidate();
                        return (result.Target, true, result.Invoked);
                    } catch (ControlException error) when (result.Invoked && error.ExecutionState == "NotStarted") {
                        throw new ControlException(error.Code, error.Message, "Unknown");
                    }
                }
            }

            var existingHandles = before.Select(window => window.Handle).ToHashSet();
            var start = new ProcessStartInfo(app.Path) { UseShellExecute = true, WorkingDirectory = System.IO.Path.GetDirectoryName(app.Path)! };
            if (newWindow && app.IsBrowser) start.Arguments = "--new-window";
            if (destination != null) start.Arguments += " \"" + destination.AbsoluteUri.Replace("\"", "%22") + "\"";
            ControlCancellation.Check(cancellation);
            progress?.Invoke("launch", null);
            requireActive?.Invoke();
            using var launched = Process.Start(start);
            (int Pid, long Created, string Path)? redirected = null;
            if (launched != null) try {
                var actualPath = WindowsControlTarget.ProcessExecutable(launched);
                if (!SamePath(actualPath, app.Path))
                    redirected = (launched.Id, launched.StartTime.ToUniversalTime().Ticks, actualPath);
            } catch (Exception error) when (error is Win32Exception or InvalidOperationException or ArgumentException or ControlException) { }
            var elapsed = Stopwatch.StartNew();
            try { while (elapsed.Elapsed < TimeSpan.FromSeconds(12)) {
                requireActive?.Invoke();
                ControlCancellation.Check(cancellation, "Unknown");
                IEnumerable<WindowsControlTarget> candidates = AppWindows(app.Path);
                if (redirected is { } instance)
                    candidates = candidates.Concat(AppWindows(instance.Path)
                        .Where(window => window.Pid == instance.Pid && window.Created == instance.Created));
                if (app.IsBrowser) candidates = candidates.Where(window => window.Bounds.Right - window.Bounds.Left >= 400 && window.Bounds.Bottom - window.Bounds.Top >= 300);
                var windows = OrderAppWindows(candidates).ToArray();
                var fresh = windows.FirstOrDefault(window => !existingHandles.Contains(window.Handle));
                // A second native instance can take time to create its HWND. Do
                // not bind immediately to an older window from the same exe.
                var reused = !newWindow || !app.IsBrowser && launched?.HasExited == true && elapsed.ElapsedMilliseconds >= 750;
                var target = fresh ?? (reused ? windows.OrderByDescending(window => window.Handle == GetForegroundWindow()).FirstOrDefault() : null);
                if (target != null) {
                    progress?.Invoke("activate", target);
                    await ActivateAsync(target, cancellation, requireActive).ConfigureAwait(false);
                    return (WindowsControlTarget.Resolve(target.Handle), existingHandles.Contains(target.Handle), false);
                }
                await Task.Delay(150, cancellation).ConfigureAwait(false);
            } } catch (Exception error) when (cancellation.IsCancellationRequested && (error is OperationCanceledException || error is ControlException)) {
                throw ControlCancellation.Error("Unknown");
            } catch (ControlException error) when (error.ExecutionState == "NotStarted") {
                throw new ControlException(error.Code, "应用启动请求已提交。" + error.Message, "Unknown");
            }
            throw new ControlException("WindowNotReady", "应用已启动，但尚未出现可操作窗口；请 list_windows 查看", "Unknown");
        }
        private static IOrderedEnumerable<WindowsControlTarget> OrderAppWindows(IEnumerable<WindowsControlTarget> windows)
        {
            var foreground = GetForegroundWindow();
            return windows.OrderBy(window => GetWindow(window.Handle, 4) != IntPtr.Zero)
                .ThenByDescending(WindowArea).ThenByDescending(window => window.Handle == foreground);
        }
        internal static WindowsControlTarget? FindVisibleAppWindow(string path, HashSet<(int Pid, long Created)> processes) =>
            OrderAppWindows(WindowsControlTarget.Enumerate(path).Where(window =>
                processes.Contains((window.Pid, window.Created)) && window.IsDisplayed)).FirstOrDefault();
        private static long WindowArea(WindowsControlTarget window)
        {
            var bounds = window.Bounds;
            if (IsIconic(window.Handle)) {
                var placement = new WindowPlacement { Length = Marshal.SizeOf<WindowPlacement>() };
                if (GetWindowPlacement(window.Handle, ref placement)) bounds = placement.NormalPosition;
            }
            return (long)(bounds.Right - bounds.Left) * (bounds.Bottom - bounds.Top);
        }
        internal static async Task<(Rectangle Requested, Rectangle Applied)> SetBoundsAsync(WindowsControlTarget target,
            int? x, int? y, int? width, int? height, bool allowRestore, CancellationToken cancellation, Action requireActive, Action markInput)
        {
            if (x == null && y == null && width == null && height == null)
                throw new ControlException("InvalidArguments", "至少指定一项窗口位置或尺寸。");

            var window = target.Handle;
            bool dispatched = false;
            void CheckTarget() {
                ControlCancellation.Check(cancellation, dispatched ? "Unknown" : "NotStarted");
                requireActive();
                target.Revalidate();
                if (!IsWindowVisible(window)) throw new ControlException("WindowNotReady", "请先打开要调整的窗口。");
            }
            Rectangle ReadBounds() {
                var bounds = WindowsControlTarget.ReadBounds(window);
                return Rectangle.FromLTRB(bounds.Left, bounds.Top, bounds.Right, bounds.Bottom);
            }
            Rectangle RequestedBounds(Rectangle current) => new Rectangle(x ?? current.X, y ?? current.Y,
                width ?? current.Width, height ?? current.Height);
            void RequireVisibleDestination(Rectangle bounds) {
                if (bounds.Width <= 0 || bounds.Height <= 0 || !System.Windows.Forms.Screen.AllScreens.Any(screen => screen.Bounds.IntersectsWith(bounds)))
                    throw new ControlException("InvalidWindowBounds", "窗口目标区域必须与一块显示器相交。");
            }

            try {
                CheckTarget();
                var current = ReadBounds();
                if (IsIconic(window) || IsZoomed(window)) {
                    if (!allowRestore) throw new ControlException("ForegroundRequired", "调整最小化或最大化窗口需要显式指定 delivery_mode 为 foreground，以便还原窗口。");
                    if (x.HasValue && y.HasValue && width.HasValue && height.HasValue)
                        RequireVisibleDestination(RequestedBounds(current));
                    markInput();
                    if (!Win32.ShowWindowAsync(window, Win32.SW_RESTORE)) throw new ControlException("WindowRestoreFailed", "Windows 未接受窗口还原请求。");
                    dispatched = true;
                    var settling = Stopwatch.StartNew();
                    while (IsIconic(window) || IsZoomed(window)) {
                        if (settling.ElapsedMilliseconds >= 750) throw new ControlException("WindowRestoreFailed", "窗口尚未完成还原。", "Unknown");
                        await Task.Delay(40, cancellation).ConfigureAwait(false);
                        CheckTarget();
                    }
                    current = ReadBounds();
                }
                var requested = RequestedBounds(current);
                RequireVisibleDestination(requested);
                if (requested == current) return (requested, current);

                CheckTarget();
                const uint noZOrder = 0x0004, noActivate = 0x0010, asyncPosition = 0x4000;
                markInput();
                if (!SetWindowPos(window, IntPtr.Zero, requested.X, requested.Y, requested.Width, requested.Height, noZOrder | noActivate | asyncPosition))
                    throw new ControlException("WindowBoundsFailed", "Windows 未接受窗口位置或大小的修改。");
                dispatched = true;
                var waiting = Stopwatch.StartNew();
                var previous = current;
                while (true) {
                    await Task.Delay(50, cancellation).ConfigureAwait(false);
                    CheckTarget();
                    var applied = ReadBounds();
                    if (applied == requested || applied != current && applied == previous || waiting.ElapsedMilliseconds >= 750)
                        return (requested, applied);
                    previous = applied;
                }
            } catch (OperationCanceledException) when (dispatched && cancellation.IsCancellationRequested) {
                throw ControlCancellation.Error("Unknown");
            } catch (ControlException error) when (dispatched && error.ExecutionState == "NotStarted") {
                throw new ControlException(error.Code, error.Message, "Unknown");
            }
        }

        internal static async Task ActivateAsync(WindowsControlTarget target, CancellationToken cancellation = default, Action? requireActive = null)
        {
            requireActive?.Invoke();
            ControlCancellation.Check(cancellation);
            target.Revalidate();
            try
            {
                // Request focus while YTray may still own the foreground, then dismiss any
                // topmost widget that could cover the target during subsequent input.
                var activated = await TryBringToForegroundAsync(target.Handle, cancellation, requireActive).ConfigureAwait(false);
                var application = System.Windows.Application.Current;
                if (application != null && application.Dispatcher.Thread.IsAlive && !application.Dispatcher.HasShutdownStarted) {
                    if (application.Dispatcher.CheckAccess()) Views.WidgetView.DismissForComputerUse();
                    else await application.Dispatcher.InvokeAsync(Views.WidgetView.DismissForComputerUse, System.Windows.Threading.DispatcherPriority.Send, cancellation);
                }
                requireActive?.Invoke();
                cancellation.ThrowIfCancellationRequested();
                if (activated && IsForeground(target.Handle)) return;
            }
            catch (OperationCanceledException) when (cancellation.IsCancellationRequested) { throw ControlCancellation.Error("Unknown"); }
            throw new ControlException("WindowNotActive", "窗口未能切到前台，已返回当前窗口信息", "Unknown");
        }

        internal static Task<bool> TryBringToForegroundAsync(IntPtr window, CancellationToken cancellation, Action? requireActive = null)
        {
            var thread = Win32.GetWindowThreadProcessId(window, out var process);
            bool IsSameWindow() => thread != 0 && Win32.GetWindowThreadProcessId(window, out var owner) == thread && owner == process;

            // Keeping the input queues independent lets Windows deliver the activation across
            // threads asynchronously. Make the request off the UI thread, then verify focus.
            return Task.Run(async () =>
            {
                requireActive?.Invoke();
                cancellation.ThrowIfCancellationRequested();
                if (!IsSameWindow()) return false;
                if (IsIconic(window)) Win32.ShowWindowAsync(window, Win32.SW_RESTORE);
                if (!IsForeground(window))
                {
                    var previousForeground = GetForegroundWindow();
                    bool CanRetry() => previousForeground != IntPtr.Zero && GetForegroundWindow() == previousForeground && IsSameWindow();
                    if (!Win32.SetForegroundWindow(window) && CanRetry())
                    {
                        requireActive?.Invoke();
                        cancellation.ThrowIfCancellationRequested();
                        // A background caller can retry after registering an empty mouse packet.
                        if (WindowsNativeInput.TrySendEmptyMouseInput() && CanRetry())
                            Win32.SetForegroundWindow(window);
                    }
                }

                for (var remaining = 10; ; remaining--)
                {
                    requireActive?.Invoke();
                    cancellation.ThrowIfCancellationRequested();
                    if (!IsSameWindow()) return false;
                    if (IsForeground(window)) return true;
                    if (remaining == 0) return false;
                    await Task.Delay(50, cancellation).ConfigureAwait(false);
                }
            }, cancellation);
        }
        internal static bool IsForeground(IntPtr window)
        {
            var root = GetAncestor(window, 2);
            return root != IntPtr.Zero && GetAncestor(GetForegroundWindow(), 2) == root;
        }
        internal static bool UsesWpfKeyboardMessages(IntPtr window)
        {
            var name = new StringBuilder(256);
            GetClassName(window, name, name.Capacity);
            return name.ToString().StartsWith("HwndWrapper", StringComparison.Ordinal);
        }
        internal static bool IsMinimized(IntPtr window) => IsIconic(window);
        internal static long ForegroundWindow => GetForegroundWindow().ToInt64();
        internal static bool SamePath(string a, string b) => string.Equals(a, b, StringComparison.OrdinalIgnoreCase);
        internal static string DisplayName(string path) { try { return FileVersionInfo.GetVersionInfo(path).FileDescription ?? System.IO.Path.GetFileNameWithoutExtension(path); } catch { return System.IO.Path.GetFileNameWithoutExtension(path); } }
        internal static JObject WindowJson(WindowsControlTarget target) => new JObject {
            ["window_id"] = target.Handle.ToInt64(), ["pid"] = target.Pid, ["title"] = target.Title,
            ["app"] = System.IO.Path.GetFileNameWithoutExtension(target.Executable), ["executable"] = target.Executable
        };
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetClassName(IntPtr window, StringBuilder name, int capacity);
        [DllImport("user32.dll")] private static extern IntPtr GetForegroundWindow();
        [DllImport("user32.dll")] private static extern IntPtr GetWindow(IntPtr window, uint command);
        [DllImport("user32.dll")] private static extern bool GetWindowPlacement(IntPtr window, ref WindowPlacement placement);
        [DllImport("user32.dll")] private static extern IntPtr GetAncestor(IntPtr window, uint flags);
        [DllImport("user32.dll")] private static extern bool IsIconic(IntPtr window);
        [DllImport("user32.dll")] private static extern bool IsZoomed(IntPtr window);
        [DllImport("user32.dll")] private static extern bool IsWindowVisible(IntPtr window);
        [DllImport("user32.dll")] private static extern bool SetWindowPos(IntPtr window, IntPtr after, int x, int y, int width, int height, uint flags);
        [StructLayout(LayoutKind.Sequential)]
        private struct WindowPlacement
        {
            internal int Length, Flags, ShowCommand;
            internal WindowsAutomation.NativePoint MinimumPosition, MaximumPosition;
            internal WindowsControlTarget.Rect NormalPosition;
        }
    }
}
