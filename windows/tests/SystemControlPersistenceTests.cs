#nullable enable
using System;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Net;
using System.Net.Http;
using System.Text;
using System.Threading.Tasks;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Newtonsoft.Json.Linq;
using YTray.Core;
using YTray.Core.SystemControl;
using YTray.Models;

namespace YTray.Tests
{
    [TestClass]
    public class SystemControlPersistenceTests
    {
        [TestMethod, TestCategory("ControlAuthorization")]
        public void DefaultControlAllowsAllDesktopOperationsWithoutLeaseTimers()
        {
            var grant = new ControlSessionOptions();
            Assert.IsFalse(grant.ReadOnly); Assert.IsTrue(grant.AllowForeground); Assert.IsTrue(grant.AllowDesktop);
            Assert.AreEqual(0, grant.Executables.Length);
            Assert.IsFalse(SystemControlController.UsesResourceManifest(grant), "The all-app switch must not generate an empty app allowlist");
            Assert.IsTrue(SystemControlController.UsesResourceManifest(new ControlSessionOptions { Executables = new[] { @"C:\fixture.exe" } }));
            var manifest = SystemControlController.CapabilityManifest(grant);
            Assert.IsNull(manifest["expires_after"]); Assert.IsNull(manifest["idle_timeout"]);
            Assert.IsTrue(manifest["resources"]!["desktop"]!.Value<bool>("display"));
            var tools = (JArray)manifest["allow"]!["tools"]!;
            foreach (var name in new[] { "get_window_state", "get_desktop_state", "click", "type_text", "press_key", "scroll" }) Assert.IsTrue(tools.ToString().Contains("\"" + name + "\""));
            Assert.IsNull(SystemControlController.ToolPolicy(grant)["resources"]);
        }
        [TestMethod, TestCategory("ControlAuthorization")]
        public void CredentialSurvivesReloadEncryptedAndExplicitRefreshRotatesIt()
        {
            var root = Path.Combine(Path.GetTempPath(), "ytray-control-key-" + Guid.NewGuid().ToString("N"));
            try {
                var first = new ControlAccessStore(root);
                var token = first.Open(restore: true);
                Assert.AreEqual(token, new ControlAccessStore(root).Open(restore: true));
                Assert.IsFalse(Encoding.UTF8.GetString(File.ReadAllBytes(first.Path)).Contains(token), "Credential was saved as plaintext");
                var replacement = first.Open(restore: false);
                Assert.AreNotEqual(token, replacement);
                Assert.AreEqual(replacement, new ControlAccessStore(root).Open(restore: true));
            } finally { if (Directory.Exists(root)) Directory.Delete(root, true); }
        }
        [TestMethod, TestCategory("ControlAuthorization")]
        public async Task GatewayReusesExistingConfigurationUntilTheUserRefreshesAuthorization()
        {
            var root = Path.Combine(Path.GetTempPath(), "ytray-control-gateway-key-" + Guid.NewGuid().ToString("N"));
            using var http = new HttpClient(new HttpClientHandler { UseProxy = false }) { Timeout = TimeSpan.FromSeconds(5) };
            async Task<HttpResponseMessage> Send(ControlGateway gateway, string bearer, string method, string? session = null)
            {
                using var request = new HttpRequestMessage(HttpMethod.Post, "http://127.0.0.1:" + gateway.BoundPort + "/system/mcp");
                request.Headers.TryAddWithoutValidation("Authorization", bearer);
                if (session != null) request.Headers.Add("Mcp-Session-Id", session);
                var body = new JObject { ["jsonrpc"] = "2.0", ["id"] = 1, ["method"] = method };
                request.Content = new StringContent(body.ToString(), Encoding.UTF8, "application/json");
                return await http.SendAsync(request);
            }

            try {
                var legacyBearer = "Bearer " + new ControlAccessStore(root).Open(restore: false);
                string configuration, session;
                using (var controller = new SystemControlController(root))
                using (var gateway = new ControlGateway(controller)) {
                    gateway.Start(0);
                    await controller.EnableAsync();
                    configuration = controller.ConfigurationJSON!;
                    Assert.AreEqual(legacyBearer, Bearer(configuration));
                    using var connected = await Send(gateway, legacyBearer, "initialize");
                    Assert.AreEqual(HttpStatusCode.OK, connected.StatusCode);
                    session = connected.Headers.GetValues("Mcp-Session-Id").Single();

                    controller.Stop();
                    Assert.IsNull(controller.ConfigurationJSON);
                    using var disabled = await Send(gateway, legacyBearer, "ping", session);
                    Assert.AreEqual(HttpStatusCode.Unauthorized, disabled.StatusCode);
                    await controller.EnableAsync();
                    Assert.AreEqual(configuration, controller.ConfigurationJSON);
                    using var enabled = await Send(gateway, legacyBearer, "ping", session);
                    Assert.AreEqual(HttpStatusCode.OK, enabled.StatusCode);
                }
                string replacement;
                using (var controller = new SystemControlController(root))
                using (var gateway = new ControlGateway(controller)) {
                    gateway.Start(0);
                    await controller.EnableAsync();
                    Assert.AreEqual(configuration, controller.ConfigurationJSON);
                    using var restarted = await Send(gateway, legacyBearer, "ping", session);
                    Assert.AreEqual(HttpStatusCode.OK, restarted.StatusCode);

                    await controller.RefreshAuthorizationAsync();
                    Assert.IsTrue(controller.IsEnabled);
                    replacement = Bearer(controller.ConfigurationJSON!);
                    Assert.AreNotEqual(legacyBearer, replacement);
                    using var revoked = await Send(gateway, legacyBearer, "initialize");
                    Assert.AreEqual(HttpStatusCode.Unauthorized, revoked.StatusCode);
                    using var oldSession = await Send(gateway, replacement, "ping", session);
                    Assert.AreEqual(HttpStatusCode.NotFound, oldSession.StatusCode);
                    using var renewed = await Send(gateway, replacement, "initialize");
                    Assert.AreEqual(HttpStatusCode.OK, renewed.StatusCode);
                }
                using var restored = new SystemControlController(root);
                await restored.EnableAsync();
                Assert.AreEqual(replacement, Bearer(restored.ConfigurationJSON!));
            } finally { if (Directory.Exists(root)) Directory.Delete(root, true); }
        }
        [TestMethod, TestCategory("ControlAuthorization")]
        public async Task RefreshReplacesAnUnreadableCredentialWhileControlRemainsOff()
        {
            var root = Path.Combine(Path.GetTempPath(), "ytray-control-unreadable-key-" + Guid.NewGuid().ToString("N"));
            try {
                var access = new ControlAccessStore(root);
                var previous = access.Open(restore: true);
                var unreadable = new byte[] { 1, 2, 3 };
                File.WriteAllBytes(access.Path, unreadable);
                using var controller = new SystemControlController(root);
                var error = await Assert.ThrowsExactlyAsync<IOException>(() => controller.EnableAsync());
                StringAssert.Contains(error.Message, "刷新授权");
                CollectionAssert.AreEqual(unreadable, File.ReadAllBytes(access.Path));

                await controller.RefreshAuthorizationAsync();
                Assert.IsFalse(controller.IsEnabled);
                Assert.IsNull(controller.ConfigurationJSON);
                var replacement = "Bearer " + access.Open(restore: true);
                Assert.AreNotEqual("Bearer " + previous, replacement);
                Assert.IsFalse(controller.Authorized(replacement, null));
                await controller.EnableAsync();
                Assert.AreEqual(replacement, Bearer(controller.ConfigurationJSON!));
            } finally { if (Directory.Exists(root)) Directory.Delete(root, true); }
        }
        [TestMethod, TestCategory("ControlAuthorization")]
        public void MasterSwitchSurvivesSettingsSaveAndReload()
        {
            var root = Path.Combine(Path.GetTempPath(), "ytray-control-setting-" + Guid.NewGuid().ToString("N"));
            using (var store = new InstanceStore(root, false, false)) { store.Settings.ComputerControlEnabled = true; store.SaveSettings(); Assert.IsTrue(store.Settings.Clone().ComputerControlEnabled); }
            using (var restored = new InstanceStore(root, false, false)) Assert.IsTrue(restored.Settings.ComputerControlEnabled);
        }
        [TestMethod, TestCategory("ControlAuthorization")]
        public void PermissionRepairRequestsNativeUacForTheExactCurrentExecutable()
        {
            using var current = Process.GetCurrentProcess(); var start = ControlElevation.RepairStartInfo();
            Assert.IsTrue(start.UseShellExecute); Assert.AreEqual("runas", start.Verb);
            Assert.AreEqual(current.MainModule!.FileName, start.FileName);
            StringAssert.Contains(start.Arguments, "--repair-computer-control");
            StringAssert.Contains(start.Arguments, "--replace-process " + current.Id);
        }
        [TestMethod, TestCategory("ControlAlwaysOn")]
        public async Task IdleCrashApplicationRestartAndSwitchOffKeepConfiguration()
        {
            if (Environment.GetEnvironmentVariable("YTRAY_CONTROL_LONGRUN") != "1") Assert.Inconclusive("Set YTRAY_CONTROL_LONGRUN=1 for the real-runtime persistence test");
            var root = Path.Combine(Path.GetTempPath(), "ytray-control-persistent-" + Guid.NewGuid().ToString("N"));
            string configuration, bearer;
            using (var controller = new SystemControlController(root)) {
                await controller.EnableAsync(); Assert.IsTrue(controller.IsRunning, controller.LastError);
                configuration = controller.ConfigurationJSON!; bearer = Bearer(configuration);
                // No requests or synthetic keepalives during the former two-minute idle limit.
                await Task.Delay(TimeSpan.FromSeconds(130));
                Assert.IsTrue(controller.IsEnabled); Assert.IsTrue(controller.Authorized(bearer, null)); Assert.AreEqual(configuration, controller.ConfigurationJSON);
                Assert.IsFalse((await controller.CallAsync("check_permissions", new JObject())).Value<bool>("isError"));
                var previousGeneration = controller.Generation;
                using (var driver = Process.GetProcessById(controller.WorkerProcessId!.Value)) { driver.Kill(); Assert.IsTrue(driver.WaitForExit(3000)); }
                await Ready(() => controller.IsRunning && controller.Generation != previousGeneration);
                Assert.AreEqual(configuration, controller.ConfigurationJSON); Assert.IsTrue(controller.Authorized(bearer, null));
                await controller.CallAsync("end_session", new JObject());
                Assert.IsTrue(controller.IsEnabled); await Ready(() => controller.IsRunning);
                Assert.AreEqual(configuration, controller.ConfigurationJSON);
            }
            using (var restored = new SystemControlController(root)) {
                await restored.EnableAsync(); Assert.IsTrue(restored.IsRunning, restored.LastError);
                Assert.AreEqual(configuration, restored.ConfigurationJSON); Assert.IsTrue(restored.Authorized(bearer, null));
                restored.Stop(); Assert.IsFalse(restored.IsEnabled); Assert.IsFalse(restored.Authorized(bearer, null));
                await restored.EnableAsync(); Assert.IsTrue(restored.IsRunning, restored.LastError);
                Assert.AreEqual(configuration, restored.ConfigurationJSON); Assert.IsTrue(restored.Authorized(bearer, null));
                restored.Stop();
            }
        }
        private static string Bearer(string config) => (string)JObject.Parse(config)["mcpServers"]!["ytray-system"]!["headers"]!["Authorization"]!;
        private static async Task Ready(Func<bool> condition) { var timer = Stopwatch.StartNew(); while (timer.Elapsed < TimeSpan.FromSeconds(20)) { if (condition()) return; await Task.Delay(100); } Assert.Fail("The enabled control service did not recover automatically"); }
    }
}
