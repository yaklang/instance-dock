using System;
using System.IO;
using System.Linq;
using System.Threading.Tasks;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Newtonsoft.Json.Linq;
using YTray.Core;

namespace YTray.Tests
{
    [TestClass]
    public class NativeControlServerTests
    {
        [TestMethod]
        public async Task StatusReportsAvailableServicesWithoutConnectionCredentials()
        {
            var directory = Path.Combine(Path.GetTempPath(), "ytray-native-test-" + Guid.NewGuid());
            try
            {
                using var store = new InstanceStore(directory, false, false);
                using var server = new NativeControlServer(store);
                var status = JObject.Parse(await server.HandleAsync("{\"action\":\"get_status\"}"));
                Assert.IsTrue(status.Value<bool>("ok"));
                Assert.AreEqual(1, status.Value<int>("protocolVersion"));
                var services = status["services"]!.Children<JObject>().ToArray();
                CollectionAssert.AreEqual(new[] { "instances", "browser", "computer" },
                    services.Select(item => item.Value<string>("id")).ToArray());
                Assert.IsTrue(services.All(item => !item.Value<bool>("enabled") && !item.Value<bool>("ready")));
                Assert.IsNull(status["configuration"]);

                var enable = JObject.Parse(await server.HandleAsync(
                    "{\"action\":\"set_mcp_enabled\",\"service\":\"instances\",\"enabled\":true}"));
                Assert.IsTrue(enable.Value<bool>("ok"));
                Assert.IsTrue(enable["services"]![0]!.Value<bool>("ready"));
                var config = JObject.Parse(await server.HandleAsync(
                    "{\"action\":\"get_mcp_configuration\",\"service\":\"instances\"}"));
                Assert.AreEqual(McpConfiguration.YTray, config.Value<string>("configuration"));
                var disable = JObject.Parse(await server.HandleAsync(
                    "{\"action\":\"set_mcp_enabled\",\"service\":\"instances\",\"enabled\":false}"));
                Assert.IsTrue(disable.Value<bool>("ok"));
                Assert.IsFalse(disable["services"]![0]!.Value<bool>("enabled"));
            }
            finally { if (Directory.Exists(directory)) Directory.Delete(directory, true); }
        }

        [TestMethod]
        public async Task RejectsUnlistedRuntimesAndInvalidMcpRequests()
        {
            var directory = Path.Combine(Path.GetTempPath(), "ytray-native-test-" + Guid.NewGuid());
            try
            {
                using var store = new InstanceStore(directory, false, false);
                using var server = new NativeControlServer(store);
                foreach (var request in new[]
                {
                    "{\"action\":\"launch_browser\",\"runtimeId\":\"invalid\"}",
                    "{\"action\":\"get_mcp_configuration\",\"service\":\"computer\"}",
                    "{\"action\":\"set_mcp_enabled\",\"service\":\"unknown\",\"enabled\":true}",
                    "{\"action\":\"set_mcp_enabled\",\"service\":\"computer\",\"enabled\":\"true\"}",
                })
                {
                    var response = JObject.Parse(await server.HandleAsync(request));
                    Assert.IsFalse(response.Value<bool>("ok"));
                    Assert.IsNull(response["configuration"]);
                }
            }
            finally { if (Directory.Exists(directory)) Directory.Delete(directory, true); }
        }
    }
}
