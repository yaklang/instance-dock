#nullable enable
using System;
using System.IO;
using System.IO.Pipes;
using System.Linq;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using Newtonsoft.Json;
using Newtonsoft.Json.Linq;
using YTray.Models;

namespace YTray.Core
{
    /// <summary>Current-user IPC used by first-party desktop clients. Independent from MCP.</summary>
    internal sealed class NativeControlServer : IDisposable
    {
        internal const string PipeName = "ytray-control-v1";
        private readonly InstanceStore _store;
        private readonly CancellationTokenSource _shutdown = new CancellationTokenSource();
        private Task? _listener;

        internal NativeControlServer(InstanceStore store) => _store = store;

        internal void Start() => _listener = Task.Run(ListenAsync);

        private async Task ListenAsync()
        {
            while (!_shutdown.IsCancellationRequested)
            {
                try
                {
                    using var pipe = CreatePipe();
                    await pipe.WaitForConnectionAsync(_shutdown.Token).ConfigureAwait(false);
                    using var reader = new StreamReader(pipe, new UTF8Encoding(false), false, 4096, true);
                    using var writer = new StreamWriter(pipe, new UTF8Encoding(false), 4096, true) { AutoFlush = true };
                    var line = await reader.ReadLineAsync().ConfigureAwait(false);
                    var response = await Application.Current.Dispatcher
                        .InvokeAsync(() => HandleAsync(line)).Task.Unwrap().ConfigureAwait(false);
                    await writer.WriteLineAsync(response).ConfigureAwait(false);
                }
                catch (OperationCanceledException) when (_shutdown.IsCancellationRequested) { }
                catch (Exception error)
                {
                    DiagnosticLog.Error("native-control", error);
                }
            }
        }

        private static NamedPipeServerStream CreatePipe()
        {
            var security = new PipeSecurity();
            security.SetAccessRuleProtection(true, false);
            var user = WindowsIdentity.GetCurrent().User
                ?? throw new InvalidOperationException("无法识别当前 Windows 用户");
            security.AddAccessRule(new PipeAccessRule(user, PipeAccessRights.ReadWrite, AccessControlType.Allow));
            return new NamedPipeServerStream(PipeName, PipeDirection.InOut, 1, PipeTransmissionMode.Byte,
                PipeOptions.Asynchronous, 4096, 4096, security);
        }

        internal async Task<string> HandleAsync(string? line)
        {
            try
            {
                var requestLine = line ?? throw new InvalidOperationException("原生控制请求无效");
                if (string.IsNullOrWhiteSpace(requestLine) || Encoding.UTF8.GetByteCount(requestLine) > 64 * 1024)
                    throw new InvalidOperationException("原生控制请求无效");
                var request = JObject.Parse(requestLine);
                switch (request.Value<string>("action"))
                {
                    case "get_status":
                        return JsonConvert.SerializeObject(new
                        {
                            ok = true,
                            version = YTrayBuildInfo.Version,
                            protocolVersion = 1,
                            browserWorkflow = _store.BrowserWorkflow?.GetWorkflow(),
                            defaultRuntimeId = _store.DefaultRuntime?.Id,
                            runtimes = _store.Runtimes.Select(runtime => new { id = runtime.Id, name = runtime.DisplayTitle, version = runtime.Version }),
                            launchOptions = new
                            {
                                hasCurrentProxy = !string.IsNullOrWhiteSpace(_store.Settings.PresetProxyHost),
                                proxies = _store.Settings.RecentProxyPresets.Select(proxy => new
                                {
                                    id = proxy.Id,
                                    name = !string.IsNullOrWhiteSpace(proxy.Remark) ? proxy.Remark
                                        : Uri.TryCreate(proxy.Server, UriKind.Absolute, out var endpoint) ? endpoint.Authority : "保存的代理",
                                }),
                                environments = _store.BrowserEnvironments.Select(environment => new
                                {
                                    id = environment.Id,
                                    name = environment.Name,
                                    runtimeId = environment.RuntimeId,
                                    networkFromTemplate = environment.Network != BrowserEnvironmentNetwork.LaunchChoice,
                                }),
                            },
                            services = McpServices(),
                        });
                    case "launch_browser":
                        return LaunchBrowser(request);
                    case "set_mcp_enabled":
                        if (request["enabled"]?.Type != JTokenType.Boolean)
                            throw new InvalidOperationException("MCP 开关状态无效");
                        await SetMcpEnabled(request.Value<string>("service"), request.Value<bool>("enabled"));
                        return JsonConvert.SerializeObject(new { ok = true, services = McpServices() });
                    case "get_mcp_configuration":
                        return JsonConvert.SerializeObject(new
                        {
                            ok = true,
                            configuration = McpConfigurationFor(request.Value<string>("service")),
                        });
                    case "pause_browser_task":
                        RequireBrowserWorkflow().PauseForUser(request.Value<string>("pageId") ?? "");
                        return JsonConvert.SerializeObject(new { ok = true });
                    case "open_browser_handoff":
                        await RequireBrowserWorkflow().FocusHandoffAsync(WorkflowReference(request), _shutdown.Token);
                        return JsonConvert.SerializeObject(new { ok = true });
                    case "resume_browser_handoff":
                        RequireBrowserWorkflow().ResumeHandoff(WorkflowReference(request));
                        return JsonConvert.SerializeObject(new { ok = true });
                    case "preview_browser_action":
                        var preview = await RequireBrowserWorkflow().PreviewActionAsync(WorkflowReference(request), _shutdown.Token);
                        return JsonConvert.SerializeObject(new { ok = true, preview });
                    case "list_history":
                        return JsonConvert.SerializeObject(new
                        {
                            ok = true,
                            instances = _store.HistoryInstances
                                .OrderByDescending(instance => instance.StartedAt)
                                .Select(instance => new
                                {
                                    id = instance.Id,
                                    name = instance.Name,
                                    runtime = string.Join(" ", new[] { instance.RuntimeName, instance.RuntimeVersion }
                                        .Where(value => !string.IsNullOrWhiteSpace(value))),
                                    status = instance.Status == InstanceStatus.Failed ? "failed" : "stopped",
                                    startUrl = instance.StartURL,
                                    pageTitle = instance.LastPageTitle ?? "",
                                    pageUrl = instance.LastPageURL ?? "",
                                    badge = instance.DockBadge ?? "",
                                    startedAt = new DateTimeOffset(instance.StartedAt).ToUnixTimeMilliseconds(),
                                }),
                        });
                    case "claim_launch_approval":
                        if (!Guid.TryParse(request.Value<string>("id"), out var approvalID))
                            throw new InvalidOperationException("浏览器实例 ID 无效");
                        var requestID = request.Value<string>("requestId")?.Trim() ?? "";
                        if (requestID.Length < 1 || requestID.Length > 160
                            || requestID.Any(char.IsControl))
                            throw new InvalidOperationException("配对请求 ID 无效");
                        var approved = _store.TryClaimYakitLaunch(approvalID, requestID, out var reason);
                        return JsonConvert.SerializeObject(new { ok = true, approved, reason });
                    case "restore_history":
                        if (_store.IsLaunching) throw new InvalidOperationException("YTray 正在启动另一个浏览器实例");
                        if (!Guid.TryParse(request.Value<string>("id"), out var id))
                            throw new InvalidOperationException("浏览器实例 ID 无效");
                        var history = _store.HistoryInstances.FirstOrDefault(instance => instance.Id == id)
                            ?? throw new InvalidOperationException("没有找到可恢复的浏览器实例");
                        _store.RestoreHistory(history);
                        return JsonConvert.SerializeObject(new { ok = true });
                    default:
                        throw new InvalidOperationException("不支持的原生控制命令");
                }
            }
            catch (Exception error)
            {
                return JsonConvert.SerializeObject(new { ok = false, error = error.Message });
            }
        }

        private BrowserUse.BrowserUseServer RequireBrowserWorkflow() => _store.BrowserWorkflow
            ?? throw new InvalidOperationException("请先开启 YTray 浏览器控制 MCP。");

        private static string WorkflowReference(JObject request)
        {
            var id = request["id"]?.Type == JTokenType.String ? request.Value<string>("id") : null;
            if (!BrowserUse.BrowserUseTools.IsReferenceId(id))
                throw new InvalidOperationException("无效的浏览器操作引用。");
            return id!;
        }

        private object[] McpServices()
        {
            var browserEnabled = _store.BrowserUseConfiguration != null;
            return new object[]
            {
                new { id = "instances", enabled = _store.IsMcpAvailable, ready = _store.IsMcpAvailable },
                new { id = "browser", enabled = browserEnabled, ready = browserEnabled },
                new { id = "computer", enabled = _store.SystemControl.IsEnabled, ready = _store.SystemControl.IsRunning },
            };
        }

        private string McpConfigurationFor(string? service)
        {
            var config = service switch
            {
                "instances" when _store.IsMcpAvailable => McpConfiguration.YTray,
                "browser" => _store.BrowserUseConfiguration,
                "computer" when _store.SystemControl.IsRunning => _store.SystemControl.ConfigurationJSON,
                _ => null,
            };
            return config ?? throw new InvalidOperationException("YTray MCP 服务尚未就绪");
        }

        private async Task SetMcpEnabled(string? service, bool enabled)
        {
            switch (service)
            {
                case "instances":
                    if (!enabled) _store.StopMcpService();
                    else if (!_store.StartMcpService()) throw new InvalidOperationException(_store.McpStatusMessage);
                    break;
                case "browser":
                    _store.SetBrowserUseEnabled(enabled);
                    break;
                case "computer":
                    if (enabled && !_store.SystemControl.IsEnabled &&
                        MessageBox.Show("允许 Memfit 启用 YTray 电脑控制？", "YTray", MessageBoxButton.YesNo,
                            MessageBoxImage.Question, MessageBoxResult.No) != MessageBoxResult.Yes)
                        throw new InvalidOperationException("YTray 电脑控制未获授权");
                    await _store.SetComputerControlEnabledAsync(enabled);
                    break;
                default:
                    throw new InvalidOperationException("不支持的 YTray MCP 服务");
            }
        }

        private string LaunchBrowser(JObject request)
        {
            if (_store.IsLaunching) throw new InvalidOperationException("YTray 正在启动另一个浏览器实例");

            var environmentId = ReadOptionalId(request, "environmentId", "环境模板 ID 无效");
            var environment = environmentId == null ? null
                : _store.BrowserEnvironments.FirstOrDefault(item => item.Id == environmentId)
                    ?? throw new InvalidOperationException("未找到所选环境模板");
            var runtimeId = ReadOptionalId(request, "runtimeId", "浏览器运行时 ID 无效") ?? environment?.RuntimeId;
            var runtime = runtimeId == null
                ? _store.DefaultRuntime
                : _store.Runtimes.FirstOrDefault(item => item.Id == runtimeId);
            if (runtime == null) throw new InvalidOperationException("没有找到可启动的浏览器");
            if (environment?.RuntimeId is Guid templateRuntime && templateRuntime != runtime.Id)
                throw new InvalidOperationException("请使用环境模板指定的浏览器");

            var startUrl = request.Value<string>("startUrl")?.Trim();
            if (startUrl != null && (startUrl.Length > 8192 || startUrl.Any(char.IsControl) ||
                (startUrl != "about:blank" && startUrl != "chrome://newtab" &&
                    (!Uri.TryCreate(startUrl, UriKind.Absolute, out var targetUrl) ||
                        (targetUrl.Scheme != Uri.UriSchemeHttp && targetUrl.Scheme != Uri.UriSchemeHttps) ||
                        string.IsNullOrEmpty(targetUrl.Host)))))
                throw new InvalidOperationException("起始地址无效");

            var proxySelection = request.Value<string>("proxy");
            var useProxy = !string.IsNullOrEmpty(proxySelection);
            if (useProxy && environment != null && environment.Network != BrowserEnvironmentNetwork.LaunchChoice)
                throw new InvalidOperationException("所选环境模板已指定网络");
            var proxyId = proxySelection == "current" ? null : ReadOptionalId(request, "proxy", "代理选项无效");
            var proxy = proxyId == null ? null : _store.Settings.RecentProxyPresets.FirstOrDefault(item => item.Id == proxyId)
                ?? throw new InvalidOperationException("未找到所选代理");
            var configuration = _store.QuickLaunchConfiguration(useProxy, proxy)
                ?? throw new InvalidOperationException("无法读取 YTray 的浏览器启动配置");
            configuration.Environment = environment?.Clone();
            configuration.DefaultRuntimeID = runtime.Id;
            if (startUrl != null) configuration.HomeURL = startUrl;
            var targets = BrowserEngineDiscovery.Find(null).Where(target => target.EffectiveFrontendId == "memfit").ToList();
            if (targets.Count == 1) configuration.EngineTarget = targets[0];
            if (!_store.Launch(LaunchMode.Quick, configuration, launchUsesProxy: useProxy)
                || _store.LaunchingInstanceID is not Guid instanceId)
                throw new InvalidOperationException(_store.ErrorMessage ?? "YTray 无法启动浏览器");
            return JsonConvert.SerializeObject(new { ok = true, instanceId });
        }

        private static Guid? ReadOptionalId(JObject request, string key, string message)
        {
            var value = request.Value<string>(key);
            if (string.IsNullOrEmpty(value)) return null;
            return Guid.TryParse(value, out var id) ? id : throw new InvalidOperationException(message);
        }

        public void Dispose()
        {
            _shutdown.Cancel();
            try
            {
                using var wake = new NamedPipeClientStream(".", PipeName, PipeDirection.Out);
                wake.Connect(100);
            }
            catch { }
            try { _listener?.Wait(500); } catch { }
            _shutdown.Dispose();
        }
    }
}
