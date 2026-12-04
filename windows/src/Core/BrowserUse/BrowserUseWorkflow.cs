#nullable enable
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using Newtonsoft.Json.Linq;

namespace YTray.Core.BrowserUse
{
    internal sealed class BrowserUseWorkflow
    {
        private readonly object _gate = new object();
        private readonly LinkedList<ActionReceipt> _actions = new LinkedList<ActionReceipt>();
        private readonly Dictionary<string, Handoff> _handoffs = new Dictionary<string, Handoff>(StringComparer.Ordinal);
        private readonly Queue<(string Id, string PageId)> _resumed = new Queue<(string, string)>();
        private readonly Dictionary<string, int> _active = new Dictionary<string, int>(StringComparer.Ordinal);

        internal sealed class ActionReceipt
        {
            internal string Id { get; } = Guid.NewGuid().ToString("N");
            internal string PageId { get; }
            internal Guid InstanceId { get; }
            internal string Origin { get; }
            internal string Scope { get; }
            internal long DocumentVersion { get; }
            internal string Method { get; }
            internal bool RequireReadback { get; }
            internal long StartedTick { get; }
            internal long? ReadbackAllowedTick { get; set; }
            internal JObject Entry { get; }

            internal ActionReceipt(BrowserUseSession page, string method, long startedTick, bool requireReadback)
            {
                PageId = page.Id;
                InstanceId = page.InstanceId;
                Origin = page.Origin;
                Scope = page.WorkflowScope;
                DocumentVersion = page.DocumentVersion;
                Method = method;
                RequireReadback = requireReadback;
                StartedTick = startedTick;
                Entry = Summary(page);
                Entry["id"] = Id;
                Entry["method"] = method;
                Entry["state"] = "running";
                Entry["started_at"] = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds();
            }
        }

        private sealed class Handoff
        {
            internal string Id { get; } = Guid.NewGuid().ToString("N");
            internal string Scope { get; }
            internal string PageId { get; }
            internal JObject Entry { get; }
            internal TaskCompletionSource<bool> Resumed { get; } = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);

            internal Handoff(BrowserUseSession page, string reason)
            {
                Scope = page.WorkflowScope;
                PageId = page.Id;
                Entry = Summary(page);
                Entry["id"] = Id;
                Entry["reason"] = reason;
            }
        }

        private sealed class Operation : IDisposable
        {
            private Action? _release;
            internal Operation(Action release) => _release = release;
            public void Dispose() => Interlocked.Exchange(ref _release, null)?.Invoke();
        }

        internal static string GroupScope(Guid instance, Guid group) => instance.ToString("N") + "/" + group.ToString("N");

        internal IDisposable Enter(string scope)
        {
            lock (_gate)
            {
                if (_handoffs.TryGetValue(scope, out var handoff))
                    throw new BrowserUseException("handoff_required", "This browser task is paused. Resume it in Memfit after the user finishes.", handoffId: handoff.Id);
                _active.TryGetValue(scope, out var count);
                _active[scope] = count + 1;
            }
            return new Operation(() =>
            {
                lock (_gate)
                {
                    if (_active[scope] == 1) _active.Remove(scope);
                    else _active[scope]--;
                }
            });
        }

        internal ActionReceipt Start(BrowserUseSession page, string method, long? startedTick = null, bool requireReadback = false)
        {
            var receipt = new ActionReceipt(page, method, startedTick ?? Stopwatch.GetTimestamp(), requireReadback);
            lock (_gate)
            {
                _actions.AddFirst(receipt);
                if (_actions.Count > 60) _actions.RemoveLast();
            }
            return receipt;
        }

        internal void Complete(ActionReceipt action, JObject? result, string? error, bool verifying = false)
        {
            lock (_gate)
            {
                action.Entry["state"] = error != null ? "failed" : verifying ? "verifying" : "dispatched";
                if (error != null) action.Entry["error_code"] = error;
                if (result?["label"]?.Type == JTokenType.String && (string?)result["label"] is string label)
                    action.Entry["label"] = label.Substring(0, Math.Min(label.Length, 160));
                action.Entry["can_preview"] = error == null && result?.Value<bool>("preview_ready") == true;
            }
        }

        internal ActionReceipt FindAction(string id, bool preview = false)
        {
            lock (_gate)
            {
                var action = _actions.FirstOrDefault(item => item.Id == id);
                if (action == null || (string?)action.Entry["state"] is "running" or "failed")
                    throw new BrowserUseException("action_unavailable", "The browser action is unavailable.");
                if (preview && action.Entry.Value<bool>("can_preview") != true)
                    throw new BrowserUseException("preview_unavailable", "This action has no page preview.");
                return action;
            }
        }

        internal void RecordVerification(ActionReceipt action, JObject verification)
        {
            lock (_gate)
            {
                if ((string?)action.Entry["state"] == "verified") return;
                var status = verification.Value<string>("status");
                action.Entry["state"] = status == "failed" ? "verification_failed" : status;
                if ((status is "observed" or "unverified") && action.ReadbackAllowedTick == null)
                    action.ReadbackAllowedTick = Stopwatch.GetTimestamp();
                action.Entry["verification_reason"] = verification["reason"]?.DeepClone();
                if (verification["http_status"] != null)
                    action.Entry["http_status"] = verification["http_status"]!.DeepClone();
            }
        }

        internal bool CanUseReadback(ActionReceipt action, ActionReceipt readback)
        {
            lock (_gate) return action.ReadbackAllowedTick is long allowed && readback.Method == "open" && readback.StartedTick > allowed;
        }

        internal JObject RequestHandoff(BrowserUseSession page, string reason)
        {
            lock (_gate)
            {
                if (!_handoffs.TryGetValue(page.WorkflowScope, out var handoff))
                {
                    if (_handoffs.Count >= 32)
                        throw new BrowserUseException("handoff_limit", "Resume an existing browser handoff before starting another.");
                    handoff = new Handoff(page, reason);
                    _handoffs.Add(handoff.Scope, handoff);
                }
                return Describe(handoff);
            }
        }

        internal string GetHandoffPage(string id)
        {
            lock (_gate) return ReadyHandoff(id).PageId;
        }

        internal void Resume(string id, IEnumerable<BrowserUseSession> sessions)
        {
            lock (_gate)
            {
                var handoff = ReadyHandoff(id);
                foreach (var page in sessions)
                    if (page.WorkflowScope == handoff.Scope) page.InvalidateCapture();
                _handoffs.Remove(handoff.Scope);
                _resumed.Enqueue((handoff.Id, handoff.PageId));
                if (_resumed.Count > 32) _resumed.Dequeue();
                handoff.Resumed.TrySetResult(true);
            }
        }

        internal async Task<JObject> WaitForHandoffAsync(string id, CancellationToken cancellation)
        {
            Handoff handoff;
            lock (_gate)
            {
                var completed = _resumed.FirstOrDefault(item => item.Id == id);
                if (completed.PageId != null) return HandoffOutcome(id, completed.PageId, "resumed");
                handoff = _handoffs.Values.FirstOrDefault(item => item.Id == id)
                    ?? throw new BrowserUseException("handoff_unavailable", "The browser handoff is unavailable.");
            }
            using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancellation);
            await Task.WhenAny(handoff.Resumed.Task, Task.Delay(TimeSpan.FromSeconds(20), timeout.Token)).ConfigureAwait(false);
            timeout.Cancel();
            cancellation.ThrowIfCancellationRequested();
            lock (_gate)
                return HandoffOutcome(id, handoff.PageId, handoff.Resumed.Task.IsCompleted
                    ? "resumed" : (string)Describe(handoff)["state"]!);
        }

        internal JObject Snapshot(IEnumerable<BrowserUseSession> sessions)
        {
            lock (_gate)
            {
                return new JObject
                {
                    ["activities"] = new JArray(_actions.Select(action => action.Entry.DeepClone())),
                    ["handoffs"] = new JArray(_handoffs.Values.Select(Describe)),
                    ["selections"] = new JArray(sessions.SelectMany(page => page.Selections()).OrderByDescending(item => item.Value<long>("selected_at")).Take(24)),
                };
            }
        }

        private Handoff ReadyHandoff(string id)
        {
            var handoff = _handoffs.Values.FirstOrDefault(item => item.Id == id)
                ?? throw new BrowserUseException("handoff_unavailable", "The browser handoff has already ended.");
            if (_active.ContainsKey(handoff.Scope))
                throw new BrowserUseException("handoff_pending", "Wait for the current browser action to finish.");
            return handoff;
        }

        private JObject Describe(Handoff handoff)
        {
            var item = (JObject)handoff.Entry.DeepClone();
            item["state"] = _active.ContainsKey(handoff.Scope) ? "pausing" : "waiting_for_user";
            return item;
        }

        private static JObject HandoffOutcome(string id, string page, string status) => new JObject
        {
            ["handoff_id"] = id, ["page_id"] = page, ["status"] = status,
        };

        private static JObject Summary(BrowserUseSession page)
        {
            var info = page.Info;
            info.Remove("url");
            info.Remove("managed");
            if ((string?)info["title"] is string title && title.Length > 160)
                info["title"] = title.Substring(0, 160);
            return info;
        }
    }
}
