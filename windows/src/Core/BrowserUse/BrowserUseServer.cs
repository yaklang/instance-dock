#nullable enable
using System;
using System.Collections.Concurrent;
using System.Globalization;
using System.Diagnostics;
using System.IO;
using System.IO.Pipes;
using System.Linq;
using System.Net;
using System.Net.Sockets;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Threading;
using Newtonsoft.Json;
using Newtonsoft.Json.Linq;
using YTray.Core.SystemControl;
using YTray.Models;
using YTray.Native;
using HttpRequest = YTray.Core.SystemControl.ControlGateway.HttpRequest;
using HttpResponse = YTray.Core.SystemControl.ControlGateway.HttpResponse;

namespace YTray.Core.BrowserUse
{
    internal sealed class BrowserUseServer : IDisposable
    {
        internal const int Port = 51374;
        private const string Path = "/browser/mcp";
        private const int ConnectionLimit = 16;
        private const int SharedPageLimit = 16;
        private const int InstanceLimit = 16;
        private static readonly string[] ProtocolVersions = { "2025-11-25", "2025-06-18", "2025-03-26" };
        private readonly CancellationTokenSource _shutdown = new CancellationTokenSource();
        private readonly SemaphoreSlim _connections = new SemaphoreSlim(ConnectionLimit);
        private readonly SemaphoreSlim _pipeConnections = new SemaphoreSlim(SharedPageLimit + InstanceLimit + 4);
        private readonly SemaphoreSlim _focus = new SemaphoreSlim(1, 1);
        private readonly SemaphoreSlim _automaticOpen = new SemaphoreSlim(1, 1);
        private readonly SemaphoreSlim _pageSlots = new SemaphoreSlim(SharedPageLimit);
        private readonly SemaphoreSlim _instanceSlots = new SemaphoreSlim(InstanceLimit);
        private readonly ConcurrentDictionary<string, BrowserUseSession> _sessions = new ConcurrentDictionary<string, BrowserUseSession>();
        private readonly ConcurrentDictionary<Guid, BrowserUseInstanceConnection> _instances = new ConcurrentDictionary<Guid, BrowserUseInstanceConnection>();
        private readonly BrowserUseWorkflow _workflow = new BrowserUseWorkflow();
        private readonly TcpListener _listener;
        private readonly BrowserUseNativeHost? _host;
        private readonly string _authorization;
        private readonly BrowserUseEnrollment? _enrollment;
        private readonly InstanceStore? _store;
        private readonly Dispatcher? _dispatcher;
        private readonly string _pageIdPrefix = "p" + Guid.NewGuid().ToString("N").Substring(0, 8) + "-";
        private long _nextPageId;
        private BrowserUseSession? _focusedPage;
        internal string Endpoint { get; }
        internal int BoundPort { get; }
        internal string ConfigurationJSON => new JObject
        {
            ["mcpServers"] = new JObject
            {
                ["ytray-browser"] = new JObject
                {
                    ["type"] = "http", ["url"] = Endpoint,
                    ["headers"] = new JObject { ["Authorization"] = _authorization },
                },
            },
        }.ToString(Formatting.Indented);

        internal BrowserUseServer(string directory, string executable, int port = Port,
            string? accessToken = null, BrowserUseEnrollment? enrollment = null, InstanceStore? store = null)
        {
            _authorization = "Bearer " + (accessToken ?? ControlJson.Secret());
            _enrollment = enrollment;
            _store = store;
            _dispatcher = store == null ? null : Dispatcher.CurrentDispatcher;
            _listener = new TcpListener(IPAddress.Loopback, port);
            try
            {
                _listener.Start(ConnectionLimit);
                BoundPort = ((IPEndPoint)_listener.LocalEndpoint).Port;
                Endpoint = "http://127.0.0.1:" + BoundPort + Path;
                if (!string.IsNullOrEmpty(executable))
                {
                    _host = new BrowserUseNativeHost(directory, executable, BoundPort);
                    _host.Register();
                }
                _ = Task.Run(AcceptHttpAsync);
                _ = Task.Run(AcceptBrowserAsync);
            }
            catch
            {
                Dispose();
                throw;
            }
        }

        private async Task AcceptHttpAsync()
        {
            while (!_shutdown.IsCancellationRequested)
            {
                try
                {
                    var client = await _listener.AcceptTcpClientAsync().ConfigureAwait(false);
                    if (_connections.Wait(0)) _ = HandleClientAsync(client);
                    else client.Dispose();
                }
                catch (Exception) when (_shutdown.IsCancellationRequested) { return; }
                catch (SocketException error) { DiagnosticLog.Error("browser-use.http.accept", error); return; }
            }
        }

        private async Task HandleClientAsync(TcpClient client)
        {
            using (client)
            using (var deadline = CancellationTokenSource.CreateLinkedTokenSource(_shutdown.Token))
            {
                deadline.CancelAfter(TimeSpan.FromSeconds(15));
                using var close = deadline.Token.Register(client.Close);
                try
                {
                    var stream = client.GetStream();
                    var request = await ControlGateway.ReadAsync(stream, deadline.Token).ConfigureAwait(false);
                    deadline.CancelAfter(TimeSpan.FromSeconds(70));
                    var result = await HandleRequestAsync(request, deadline.Token).ConfigureAwait(false);
                    await ControlGateway.WriteAsync(stream, result, deadline.Token).ConfigureAwait(false);
                }
                catch (Exception error) when (error is IOException || error is ObjectDisposedException || error is OperationCanceledException) { }
                catch (Exception error) { DiagnosticLog.Error("browser-use.http.request", error); }
                finally { _connections.Release(); }
            }
        }

        private async Task AcceptBrowserAsync()
        {
            while (!_shutdown.IsCancellationRequested)
            {
                NamedPipeServerStream? pipe = null;
                try
                {
                    pipe = CreatePipe();
                    // Closing the async pipe cancels overlapped I/O. Passing the
                    // same cancellation to the pipe can race CancelIoEx with disposal.
                    using (var stop = _shutdown.Token.Register(pipe.Dispose))
                        await pipe.WaitForConnectionAsync().ConfigureAwait(false);
                    if (!_pipeConnections.Wait(0)) continue;
                    _ = HandleBrowserAsync(pipe);
                    pipe = null;
                }
                catch (Exception) when (_shutdown.IsCancellationRequested) { return; }
                catch (Exception error) { DiagnosticLog.Error("browser-use.pipe.accept", error); return; }
                finally { pipe?.Dispose(); }
            }
        }

        private NamedPipeServerStream CreatePipe()
        {
            using var identity = WindowsIdentity.GetCurrent();
            var user = identity.User ?? throw new InvalidOperationException("无法识别当前 Windows 用户");
            var security = new PipeSecurity();
            security.SetAccessRuleProtection(true, false);
            security.AddAccessRule(new PipeAccessRule(new SecurityIdentifier(WellKnownSidType.NetworkSid, null),
                PipeAccessRights.FullControl, AccessControlType.Deny));
            security.AddAccessRule(new PipeAccessRule(user, PipeAccessRights.FullControl, AccessControlType.Allow));
            return new NamedPipeServerStream(BrowserUseNativeHost.PipeName(BoundPort), PipeDirection.InOut,
                NamedPipeServerStream.MaxAllowedServerInstances, PipeTransmissionMode.Byte, PipeOptions.Asynchronous,
                4096, 4096, security);
        }

        private async Task HandleBrowserAsync(NamedPipeServerStream pipe)
        {
            BrowserUseSession? session = null;
            var added = false;
            var pageSlot = false;
            using (pipe)
            using (_shutdown.Token.Register(pipe.Dispose))
            {
                try
                {
                    using (var deadline = CancellationTokenSource.CreateLinkedTokenSource(_shutdown.Token))
                    {
                        deadline.CancelAfter(TimeSpan.FromSeconds(5));
                        using var abort = deadline.Token.Register(pipe.Dispose);
                        var share = await BrowserUseWire.ReadAsync(pipe, CancellationToken.None).ConfigureAwait(false);
                        if ((string?)share["type"] == "instance")
                        {
                            abort.Dispose();
                            await HandleInstanceAsync(pipe, share, deadline.Token).ConfigureAwait(false);
                            return;
                        }
                        var pageId = _pageIdPrefix + Interlocked.Increment(ref _nextPageId).ToString(CultureInfo.InvariantCulture);
                        if (!_pageSlots.Wait(0)) throw new InvalidDataException("The Browser Use page limit has been reached.");
                        pageSlot = true;
                        var candidate = new BrowserUseSession(pipe, share, pageId, _enrollment);
                        if (candidate.OpenRequestId is string openId && (!candidate.Managed
                            || !_instances.TryGetValue(candidate.InstanceId, out var instance)
                            || !instance.TryClaimPage(openId, candidate.Origin)))
                            throw new InvalidDataException("This tab does not match a pending Browser Use request.");
                        session = candidate;
                        added = _sessions.TryAdd(session.Id, session);
                        if (!added) throw new InvalidDataException("Duplicate Browser Use page");
                        await session.SendReadyAsync(CancellationToken.None).ConfigureAwait(false);
                    }
                    await session.ReceiveAsync(CancellationToken.None).ConfigureAwait(false);
                }
                catch (Exception error) when (error is IOException || error is ObjectDisposedException || error is OperationCanceledException) { }
                catch (InvalidDataException error) when (session == null)
                {
                    DiagnosticLog.Warning("browser-use.pipe.enrollment", error.Message);
                    try
                    {
                        await BrowserUseWire.WriteAsync(pipe, new JObject { ["type"] = "rejected" },
                            CancellationToken.None).ConfigureAwait(false);
                    }
                    catch (Exception) { /* the browser already closed */ }
                }
                catch (Exception error) { DiagnosticLog.Error("browser-use.pipe.session", error); }
                finally
                {
                    session?.Dispose();
                    if (added && session != null) _sessions.TryRemove(session.Id, out _);
                    if (pageSlot) _pageSlots.Release();
                    _pipeConnections.Release();
                }
            }
        }

        private async Task HandleInstanceAsync(NamedPipeServerStream pipe, JObject hello, CancellationToken handshake)
        {
            var connection = new BrowserUseInstanceConnection(pipe, hello, _enrollment);
            if (!_instanceSlots.Wait(0)) throw new InvalidDataException("The Browser Use instance limit has been reached.");
            var added = false;
            try
            {
                added = _instances.TryAdd(connection.Id, connection);
                if (!added) throw new InvalidDataException("This browser instance is already connected.");
                using (handshake.Register(pipe.Dispose)) await connection.SendReadyAsync(CancellationToken.None).ConfigureAwait(false);
                await connection.ReceiveAsync(CancellationToken.None).ConfigureAwait(false);
            }
            finally
            {
                if (added) _instances.TryRemove(connection.Id, out _);
                _instanceSlots.Release();
                if (added) connection.Dispose();
            }
        }

        internal async Task<HttpResponse> HandleRequestAsync(HttpRequest request, CancellationToken cancellation)
        {
            if (request.Path != Path) return new HttpResponse(404, "");
            var host = new Uri(Endpoint).Authority;
            if (!string.Equals(request.Header("Host"), host, StringComparison.OrdinalIgnoreCase) || request.Header("Origin") != null)
                return new HttpResponse(403, "");
            if (!ControlJson.EqualSecret(request.Header("Authorization") ?? "", _authorization))
                return new HttpResponse(401, "", new System.Collections.Generic.Dictionary<string, string> { ["WWW-Authenticate"] = "Bearer" });
            if (request.Method != "POST")
                return new HttpResponse(405, "", new System.Collections.Generic.Dictionary<string, string> { ["Allow"] = "POST" });
            var mediaType = request.Header("Content-Type")?.Split(';')[0].Trim();
            if (!string.Equals(mediaType, "application/json", StringComparison.OrdinalIgnoreCase))
                return new HttpResponse(415, "");

            JObject rpc;
            try { rpc = JObject.Parse(request.Body); }
            catch (JsonException) { return Error(null, -32700, "Parse error", 400); }
            var id = rpc["id"];
            if ((string?)rpc["jsonrpc"] != "2.0" || rpc["method"]?.Type != JTokenType.String
                || (id != null && id.Type != JTokenType.String && id.Type != JTokenType.Integer))
                return Error(null, -32600, "Invalid request", 400);
            if (id == null) return new HttpResponse(202, "");
            var method = (string)rpc["method"]!;
            var protocol = request.Header("MCP-Protocol-Version");
            if (method != "initialize" && protocol != null && !ProtocolVersions.Contains(protocol))
                return Error(id, -32600, "Unsupported MCP protocol version", 400);
            if (rpc["params"] != null && !(rpc["params"] is JObject))
                return Error(id, -32602, "params must be an object");
            var parameters = rpc["params"] as JObject ?? new JObject();
            JObject result;
            switch (method)
            {
                case "initialize":
                    var requested = parameters["protocolVersion"]?.Type == JTokenType.String
                        ? (string?)parameters["protocolVersion"] : null;
                    result = new JObject
                    {
                        ["protocolVersion"] = requested != null && ProtocolVersions.Contains(requested) ? requested : ProtocolVersions[0],
                        ["capabilities"] = new JObject { ["tools"] = new JObject() },
                        ["serverInfo"] = new JObject { ["name"] = "ytray-browser", ["version"] = YTrayBuildInfo.Version },
                        ["instructions"] = "Start a task with browser_open using url and an optional group_name. YTray automatically reuses a ready managed instance or starts its default browser. Reuse the returned instance_id and group_id for subsequent tabs in the task. Observe with browser_observe, using a listed frame_id for an embedded document or browser_observe_selection for a user-selected element. Re-observe after navigation or a stale node. For submissions, use browser_click with expect containing require_readback=true, the expected new text or URL, and the request method and path when known. If the outcome is observed or unverified, open a fresh read-only result page in this task and pass its open action_id as readback_action_id to browser_verify_action with the expected saved record text. Check the result before proceeding. Never repeat a submission just because verification timed out. Use browser_request_handoff and browser_wait_handoff for manual steps. Observe again after resume. Call browser_focus only when the user asks for foreground activation.",
                    };
                    break;
                case "ping": result = new JObject(); break;
                case "tools/list": result = new JObject { ["tools"] = BrowserUseTools.Definitions.DeepClone() }; break;
                case "tools/call": result = await CallToolAsync(parameters, cancellation).ConfigureAwait(false); break;
                default: return Error(id, -32601, "Method not found");
            }
            return Json(new JObject { ["jsonrpc"] = "2.0", ["id"] = id.DeepClone(), ["result"] = result });
        }

        private async Task<JObject> CallToolAsync(JObject parameters, CancellationToken cancellation)
        {
            try
            {
                var (method, arguments) = BrowserUseTools.Parse(parameters);
                if (method == "list_pages")
                {
                    var instance = arguments["instance_id"] is JToken id ? Guid.Parse((string)id!) : (Guid?)null;
                    var pages = new JArray(_sessions.Values.Where(page => page.IsConnected
                            && (instance == null || page.InstanceId == instance)).OrderBy(page => page.Id.Length)
                        .ThenBy(page => page.Id, StringComparer.Ordinal).Select(page => page.Info));
                    return BrowserUseTools.Result(new JObject
                    {
                        ["pages"] = pages,
                        ["hint"] = pages.Count == 0
                            ? "Open an HTTP(S) tab in a browser launched by YTray. For an existing unmanaged browser, use the extension's Share this page button."
                            : null,
                    });
                }
                if (method == "list_runtimes" || method == "list_instances" || method == "list_environments" || method == "open")
                {
                    var store = _store ?? throw new BrowserUseException("instance_management_unavailable", "This MCP server is not attached to YTray instance management.");
                    if (method == "open")
                    {
                        var group = (string?)arguments["group_id"];
                        using var operation = group == null ? null : _workflow.Enter(BrowserUseWorkflow.GroupScope(
                            Guid.Parse((string)arguments["instance_id"]!), Guid.Parse(group)));
                        var startedAt = Stopwatch.GetTimestamp();
                        var opened = await OpenPageAsync(store, arguments, cancellation).ConfigureAwait(false);
                        var action = _workflow.Start(FindPage((string)opened["page_id"]!), method, startedAt);
                        _workflow.Complete(action, opened, null);
                        opened["action_id"] = action.Id;
                        return BrowserUseTools.Result(opened);
                    }
                    var list = await OnDispatcherAsync(() => method switch
                    {
                        "list_runtimes" => new JObject { ["runtimes"] = new JArray(store.Runtimes.Select(runtime => McpServer.RuntimeJson(runtime, store.DefaultRuntime?.Id))) },
                        "list_environments" => new JObject { ["environments"] = new JArray(store.BrowserEnvironments.Select(environment => new JObject {
                            ["environment_id"] = environment.Id, ["name"] = environment.Name, ["runtime_id"] = environment.RuntimeId,
                            ["language"] = environment.RandomizeOnLaunch ? null : environment.Language,
                            ["timezone"] = environment.RandomizeOnLaunch ? null : environment.TimeZone,
                            ["randomize_on_launch"] = environment.RandomizeOnLaunch, ["network"] = environment.Network.ToString()
                        })) },
                        _ => new JObject { ["instances"] = new JArray(store.RunningInstances.Select(DescribeInstance)) },
                    }, cancellation).ConfigureAwait(false);
                    return BrowserUseTools.Result(list);
                }
                if (method == "verify_action")
                {
                    var verification = await VerifyActionAsync(arguments, cancellation).ConfigureAwait(false);
                    return BrowserUseTools.Result(verification, verification["code"] != null);
                }
                if (method == "wait_handoff")
                    return BrowserUseTools.Result(await _workflow.WaitForHandoffAsync((string)arguments["handoff_id"]!, cancellation).ConfigureAwait(false));
                if (method == "observe_selection")
                {
                    var selection = (string)arguments["selection_id"]!;
                    var selected = _sessions.Values.FirstOrDefault(page => page.HasSelection(selection))
                        ?? throw new BrowserUseException("stale_selection", "The selected element has expired. Ask the user to select it again.");
                    using var reading = _workflow.Enter(selected.WorkflowScope);
                    var observation = await selected.CallAsync(method, arguments, cancellation).ConfigureAwait(false);
                    observation["page_id"] = selected.Id;
                    return BrowserUseTools.Result(observation);
                }
                var session = FindPage((string)arguments["page_id"]!);
                if (method == "request_handoff")
                {
                    var handoff = _workflow.RequestHandoff(session, (string)arguments["reason"]!);
                    handoff["handoff_id"] = handoff["id"]!.DeepClone();
                    return BrowserUseTools.Result(handoff);
                }
                if (method == "observe" && (int?)arguments["frame_id"] > 0 && !session.SupportsFrameCapture)
                    throw new BrowserUseException("extension_update_required", "Update the browser extension to observe frames.");
                if (method is "click" or "type" or "scroll")
                {
                    var action = await RunPageActionAsync(session, method, arguments, cancellation).ConfigureAwait(false);
                    action["page_id"] = session.Id;
                    return BrowserUseTools.Result(action, action["code"] != null);
                }
                using var availability = _workflow.Enter(session.WorkflowScope);
                var result = method == "focus"
                    ? await FocusPageAsync(session, arguments, cancellation).ConfigureAwait(false)
                    : await session.CallAsync(method, arguments, cancellation).ConfigureAwait(false);
                result["page_id"] = session.Id;
                return BrowserUseTools.Result(result);
            }
            catch (BrowserUseException error)
            {
                var failure = new JObject { ["code"] = error.Code, ["message"] = error.Message };
                if (error.InstanceId is Guid instanceId) failure["instance_id"] = instanceId.ToString("D");
                if (error.HandoffId != null) failure["handoff_id"] = error.HandoffId;
                return BrowserUseTools.Result(failure, true);
            }
        }

        private BrowserUseSession FindPage(string id) => _sessions.TryGetValue(id, out var page) && page.IsConnected
            ? page
            : throw new BrowserUseException("page_not_shared", "The page is not shared. List the currently shared pages.");

        private async Task<JObject> RunPageActionAsync(BrowserUseSession page, string method, JObject arguments, CancellationToken cancellation)
        {
            var expected = arguments["expect"] as JObject;
            arguments.Remove("expect");
            if (expected != null && !page.SupportsActionEvidence)
                throw new BrowserUseException("extension_update_required", "Update the browser extension before clicking with expected results.");
            if (method == "type" && !page.SupportsActionEvidence
                && (arguments["input_method"] != null || (string?)arguments["mode"] == "insert"))
                throw new BrowserUseException("extension_update_required", "Update the browser extension to use native input.");

            BrowserUseWorkflow.ActionReceipt action;
            JObject result;
            using (var operation = _workflow.Enter(page.WorkflowScope))
            {
                var write = expected?.Value<bool>("require_readback") == true
                    || (string?)expected?["expected_request"]?["method"] is "POST" or "PUT" or "PATCH" or "DELETE";
                action = _workflow.Start(page, method, requireReadback: write);
                if (page.SupportsWorkflow) arguments["action_id"] = action.Id;
                try
                {
                    result = await page.CallAsync(method, arguments, cancellation).ConfigureAwait(false);
                    _workflow.Complete(action, result, null, verifying: expected != null);
                }
                catch (BrowserUseException error) when (expected != null && error.Code is ("action_unconfirmed" or "page_timeout" or "page_disconnected"))
                {
                    _workflow.Complete(action, null, error.Code);
                    return IncompleteVerification(action, error);
                }
                catch (Exception error)
                {
                    _workflow.Complete(action, null, (error as BrowserUseException)?.Code ?? "page_operation_failed");
                    throw;
                }
            }
            result.Remove("preview_ready");
            result["action_id"] = action.Id;
            if (expected == null) return result;

            expected["action_id"] = action.Id;
            JObject verification;
            try { verification = await VerifyActionAsync(expected, cancellation).ConfigureAwait(false); }
            catch (BrowserUseException error)
            {
                // The dispatch already returned. Preserve the receipt even if
                // the page disconnects or the user pauses before verification.
                verification = IncompleteVerification(action, error);
            }
            foreach (var property in verification.Properties())
                result[property.Name] = property.Value.DeepClone();
            return result;
        }

        private async Task<JObject> VerifyActionAsync(JObject arguments, CancellationToken cancellation)
        {
            var action = _workflow.FindAction((string)arguments["action_id"]!);
            BrowserUseSession page;
            var parameters = (JObject)arguments.DeepClone();
            if ((string?)parameters["readback_action_id"] is string readbackId)
            {
                var readback = _workflow.FindAction(readbackId);
                page = FindPage(readback.PageId);
                if (!_workflow.CanUseReadback(action, readback) || page.Id == action.PageId || page.InstanceId != action.InstanceId
                    || page.Origin != action.Origin || page.DocumentVersion != readback.DocumentVersion
                    || (action.Scope != action.PageId && page.WorkflowScope != action.Scope))
                    throw new BrowserUseException("readback_unavailable", "Open a fresh read-only result page in this task after the verification result.");
                parameters.Remove("readback_action_id");
                parameters.Remove("expected_request");
                parameters.Remove("require_readback");
                parameters["action_id"] = readback.Id;
                parameters["opened_page"] = true;
            }
            else
            {
                page = FindPage(action.PageId);
                if (action.RequireReadback) parameters["require_readback"] = true;
                if (action.Method == "open")
                {
                    if (parameters["expected_request"] != null || parameters.Value<bool>("require_readback"))
                        throw new BrowserUseException("invalid_arguments", "Verify an opened page by its text or URL.");
                    parameters["opened_page"] = true;
                }
            }
            if (!page.SupportsActionEvidence)
                throw new BrowserUseException("extension_update_required", "Update the browser extension to verify action outcomes.");

            var result = new JObject
            {
                ["action_id"] = action.Id, ["page_id"] = action.PageId, ["status"] = "unverified",
                ["reason"] = "condition_not_observed",
            };
            if (page.Id != action.PageId) result["readback_page_id"] = page.Id;
            var elapsed = Stopwatch.StartNew();
            while (true)
            {
                using (var reading = _workflow.Enter(action.Scope))
                using (var readback = page.WorkflowScope != action.Scope ? _workflow.Enter(page.WorkflowScope) : null)
                {
                    try
                    {
                        var check = await page.CallAsync("verify", (JObject)parameters.DeepClone(), cancellation).ConfigureAwait(false);
                        foreach (var field in new[] { "dom_changed", "url_changed" })
                            if (check[field]?.Type == JTokenType.Boolean) result[field] = check[field]!.DeepClone();
                        if (check["http_status"]?.Type == JTokenType.Integer && check.Value<int>("http_status") is >= 100 and <= 599)
                            result["http_status"] = check["http_status"]!.DeepClone();
                        var reason = check.Value<string>("reason");
                        if (reason != null) result["reason"] = reason;
                        var status = check.Value<string>("status");
                        if (status is "verified" or "observed" or "failed" or "unverified")
                        {
                            result["status"] = status;
                            if (status == "verified") result.Remove("reason");
                            break;
                        }
                    }
                    catch (BrowserUseException error) when (error.Code is "stale_document" or "page_busy") { }
                }
                if (elapsed.Elapsed >= TimeSpan.FromSeconds(5)) break;
                await Task.Delay(200, cancellation).ConfigureAwait(false);
            }
            return CompleteVerification(action, result);
        }

        private JObject IncompleteVerification(BrowserUseWorkflow.ActionReceipt action, BrowserUseException error)
        {
            var result = new JObject
            {
                ["action_id"] = action.Id, ["page_id"] = action.PageId, ["status"] = "unverified",
                ["reason"] = error.Code == "handoff_required" ? "verification_paused" : "verification_interrupted",
            };
            if (error.HandoffId != null) result["handoff_id"] = error.HandoffId;
            return CompleteVerification(action, result);
        }

        private JObject CompleteVerification(BrowserUseWorkflow.ActionReceipt action, JObject result)
        {
            var outcome = result.Value<string>("status");
            if (outcome == "failed")
            {
                result["code"] = "verification_failed";
                result["message"] = $"The request returned HTTP {result.Value<int>("http_status")}. Check the saved state before repeating the action.";
            }
            else if (outcome == "unverified")
            {
                result["code"] = "verification_unconfirmed";
                result["message"] = "The outcome is unknown. Open a fresh read-only result page and check the saved state before continuing.";
            }
            else if (outcome == "observed")
            {
                result["message"] = "Open a fresh read-only result page and verify the saved state with readback_action_id.";
            }
            _workflow.RecordVerification(action, result);
            return result;
        }

        internal JObject GetWorkflow() => _workflow.Snapshot(_sessions.Values);

        internal void PauseForUser(string pageId) => _workflow.RequestHandoff(FindPage(pageId), "manual");

        internal void ResumeHandoff(string id) => _workflow.Resume(id, _sessions.Values);

        internal Task<JObject> FocusHandoffAsync(string id, CancellationToken cancellation) =>
            FocusPageAsync(FindPage(_workflow.GetHandoffPage(id)), new JObject(), cancellation);

        internal async Task<JObject> PreviewActionAsync(string id, CancellationToken cancellation)
        {
            var action = _workflow.FindAction(id, preview: true);
            var page = FindPage(action.PageId);
            if (!page.Managed || _store == null)
                throw new BrowserUseException("preview_unavailable", "Page previews require a YTray-managed browser.");
            using var operation = _workflow.Enter(page.WorkflowScope);
            var previewParams = new JObject { ["action_id"] = id };
            if (page.DocumentVersion != action.DocumentVersion)
                throw new BrowserUseException("preview_stale", "The page has changed since the action.");
            var before = await page.CallAsync("preview_state", (JObject)previewParams.DeepClone(), cancellation).ConfigureAwait(false);
            var port = await OnDispatcherAsync(() => _store.ResolveBrowserUseDebugPort(page.InstanceId), cancellation).ConfigureAwait(false);
            var image = await ScreenshotService.CaptureBrowserUsePreviewAsync(port, before, cancellation).ConfigureAwait(false);
            var after = await page.CallAsync("preview_state", previewParams, cancellation).ConfigureAwait(false);
            if (page.DocumentVersion != action.DocumentVersion || !JToken.DeepEquals(before, after))
                throw new BrowserUseException("preview_stale", "The page changed while generating the preview.");
            return new JObject { ["image"] = image, ["bounds"] = before["bounds"]!.DeepClone() };
        }

        private async Task<JObject> FocusPageAsync(BrowserUseSession session, JObject arguments, CancellationToken cancellation)
        {
            // Concurrent sessions share a single Windows foreground window.
            await _focus.WaitAsync(cancellation).ConfigureAwait(false);
            try
            {
                var window = _store != null && session.Managed && session.SupportsTabSelection
                    ? await OnDispatcherAsync(() => _store.ResolveBrowserUseWindow(session.InstanceId), cancellation).ConfigureAwait(false)
                    : IntPtr.Zero;
                var previous = _focusedPage;
                if (previous != null && previous != session && previous.SupportsTabSelection && previous.IsConnected)
                {
                    try { await previous.CallAsync("clear_feedback", new JObject(), cancellation).ConfigureAwait(false); }
                    catch (BrowserUseException error) when (error.Code is "page_not_shared" or "stale_document" or "page_busy")
                    {
                        // A closed or navigating document clears its own feedback.
                        // A concurrent action still clears feedback on window blur.
                    }
                }
                JObject result;
                if (window == IntPtr.Zero)
                {
                    // Chromium can identify the exact window when a profile has several.
                    result = await session.CallAsync("focus", arguments, cancellation).ConfigureAwait(false);
                }
                else
                {
                    // Complete tab selection before activating the native window. A second
                    // window activation after Chromium starts processing its visibility
                    // transition can leave the foreground page classified as hidden.
                    await session.CallAsync("select_tab", arguments, cancellation).ConfigureAwait(false);
                    await OnDispatcherAsync(async () =>
                    {
                        if (!session.IsConnected)
                            throw new BrowserUseException("page_not_shared", "The page is no longer shared.", session.InstanceId);
                        if (_store!.ResolveBrowserUseWindow(session.InstanceId) != window)
                            throw new BrowserUseException("window_changed", "The browser window changed during tab selection.", session.InstanceId);
                        if (!await WindowsApplicationControl.TryBringToForegroundAsync(window, cancellation).ConfigureAwait(false))
                            throw new BrowserUseException("window_not_focused", "Windows did not activate the selected browser window.", session.InstanceId);
                    }, cancellation).Unwrap().ConfigureAwait(false);
                    result = await session.CallAsync("presentation", arguments, cancellation).ConfigureAwait(false);
                    if (!WindowsApplicationControl.IsForeground(window))
                        throw new BrowserUseException("window_not_focused", "The selected browser window lost the foreground.", session.InstanceId);
                    result["window_focused"] = true;
                }
                if ((string?)result["visibility"] != "visible")
                    throw new BrowserUseException("page_not_visible", "The selected tab is not visible. Check whether its window is covered or on another desktop.", session.InstanceId);
                _focusedPage = session;
                return result;
            }
            finally { _focus.Release(); }
        }

        private JObject DescribeInstance(BrowserInstance instance) => new JObject
        {
            ["instance_id"] = instance.Id.ToString("D"),
            ["instance_label"] = instance.DockBadge,
            ["name"] = instance.Name,
            ["runtime"] = instance.RuntimeName,
            ["runtime_id"] = instance.RuntimeID.ToString("D"),
            ["environment_id"] = instance.SettingsSnapshot?.Environment?.Id,
            ["environment_name"] = instance.SettingsSnapshot?.Environment?.Name,
            ["environment_language"] = instance.SettingsSnapshot?.Environment?.Language,
            ["environment_timezone"] = instance.SettingsSnapshot?.Environment?.TimeZone,
            ["environment_connected"] = _store?.IsBrowserEnvironmentConnected(instance),
            ["extension_ready"] = _instances.TryGetValue(instance.Id, out var connection) && connection.IsConnected,
            ["tab_options_supported"] = connection?.IsConnected == true && connection.SupportsOpenOptions,
        };

        private Task<T> OnDispatcherAsync<T>(Func<T> action, CancellationToken cancellation) =>
            _dispatcher!.InvokeAsync(action, DispatcherPriority.Normal, cancellation).Task;

        private async Task<JObject> OpenPageAsync(InstanceStore store, JObject arguments, CancellationToken cancellation)
        {
            // Leave time to serialize a structured timeout before the HTTP connection closes.
            using var deadline = CancellationTokenSource.CreateLinkedTokenSource(cancellation);
            deadline.CancelAfter(TimeSpan.FromSeconds(65));
            var runtimeId = (string?)arguments["runtime_id"];
            var environmentId = (string?)arguments["environment_id"];
            var instanceId = arguments.Value<string>("instance_id") is string target ? Guid.Parse(target) : (Guid?)null;
            var automatic = instanceId == null && runtimeId == null && environmentId == null;
            var url = new Uri((string)arguments["url"]!);
            var background = (bool?)arguments["background"] != false;
            var groupName = ((string?)arguments["group_name"])?.Trim();
            var groupId = (string?)arguments["group_id"];
            var locked = false;
            try
            {
                // Keep two automatic requests from racing between instance selection and open.
                if (automatic)
                {
                    await _automaticOpen.WaitAsync(deadline.Token).ConfigureAwait(false);
                    locked = true;
                }
                var selected = await OnDispatcherAsync(() =>
                {
                    if (automatic)
                    {
                        var ready = store.RunningInstances
                            .Where(instance => !instance.IsStopping && store.IsBrowserEnvironmentConnected(instance)
                                && _instances.TryGetValue(instance.Id, out var connection) && connection.IsConnected
                                && (connection.SupportsOpenOptions || (!background && groupName == null)))
                            .OrderByDescending(instance => instance.StartedAt)
                            .FirstOrDefault();
                        if (ready != null) return (Id: ready.Id, Created: false, Starting: false);
                        if (store.LaunchingInstanceID is Guid starting
                            && store.RunningInstances.Any(instance => instance.Id == starting && !instance.IsStopping))
                            return (Id: starting, Created: false, Starting: true);
                    }
                    if (instanceId == null)
                    {
                        var launched = store.LaunchForBrowserUse(runtimeId == null ? (Guid?)null : Guid.Parse(runtimeId), url,
                            (bool?)arguments["use_proxy"] == true, environmentId == null ? (Guid?)null : Guid.Parse(environmentId));
                        return (Id: launched.Id, Created: true, Starting: true);
                    }
                    var instance = store.RunningInstances.FirstOrDefault(item => item.Id == instanceId && !item.IsStopping);
                    if (instance != null)
                    {
                        if (!store.IsBrowserEnvironmentConnected(instance))
                            throw new BrowserUseException("environment_disconnected", "Restart this instance to restore its saved browser environment.", instanceId);
                        return (Id: instance.Id, Created: false, Starting: false);
                    }
                    throw new BrowserUseException("instance_not_found", "Choose a running instance from browser_list_instances.");
                }, deadline.Token).ConfigureAwait(false);
                var id = selected.Id;
                instanceId = id;

                // A new browser may need to load the extension before the native profile connection appears.
                var connection = await WaitForInstanceAsync(store, id, selected.Starting, deadline.Token).ConfigureAwait(false);
                var (requestId, pageId) = await connection.OpenAsync(url, deadline.Token, background, groupName, groupId)
                    .ConfigureAwait(false);
                if (!_sessions.TryGetValue(pageId, out var page) || page.InstanceId != id || page.OpenRequestId != requestId || !page.IsConnected)
                    throw new BrowserUseException("target_unavailable", "The opened tab is no longer connected. List the instance's pages before retrying.", id);
                var result = page.Info;
                result["created_instance"] = selected.Created;
                return result;
            }
            catch (OperationCanceledException) when (!cancellation.IsCancellationRequested)
            {
                throw new BrowserUseException("open_timeout", "YTray timed out waiting for the extension or target tab. Check the instance's pages before retrying.", instanceId);
            }
            finally { if (locked) _automaticOpen.Release(); }
        }

        private async Task<BrowserUseInstanceConnection> WaitForInstanceAsync(InstanceStore store, Guid id, bool starting, CancellationToken cancellation)
        {
            var wait = Stopwatch.StartNew();
            var timeout = TimeSpan.FromSeconds(starting ? 43 : 6);
            do
            {
                if (_instances.TryGetValue(id, out var connection) && connection.IsConnected) return connection;
                await OnDispatcherAsync(() =>
                {
                    if (!store.RunningInstances.Any(instance => instance.Id == id && !instance.IsStopping))
                    {
                        if (starting && store.LaunchingInstanceID != id && store.ErrorMessage is string failure)
                            throw new BrowserUseException("launch_failed", failure, id);
                        throw new BrowserUseException("instance_stopped", "The selected instance stopped while waiting for the extension.", id);
                    }
                    return true;
                }, cancellation).ConfigureAwait(false);
                await Task.Delay(150, cancellation).ConfigureAwait(false);
            }
            while (wait.Elapsed < timeout);
            throw new BrowserUseException("extension_not_ready", "The selected instance has no Browser Use connection. Check the bundled extension and restart that instance from YTray if it is using an older version.", id);
        }

        private static HttpResponse Error(JToken? id, int code, string message, int status = 200) =>
            Json(new JObject
            {
                ["jsonrpc"] = "2.0", ["id"] = id?.DeepClone(),
                ["error"] = new JObject { ["code"] = code, ["message"] = message },
            }, status);

        private static HttpResponse Json(JObject value, int status = 200) =>
            new HttpResponse(status, value.ToString(Formatting.None),
                new System.Collections.Generic.Dictionary<string, string> { ["Content-Type"] = "application/json" });

        public void Dispose()
        {
            try { _shutdown.Cancel(); }
            finally
            {
                _listener.Stop();
                foreach (var session in _sessions.Values) session.Dispose();
                foreach (var instance in _instances.Values) instance.Dispose();
                _host?.Dispose();
            }
        }
    }
}
