using Microsoft.VisualStudio.TestTools.UnitTesting;
using Newtonsoft.Json.Linq;
using YTray.Core;

namespace YTray.Tests
{
    [TestClass]
    public class McpConfigurationTests
    {
        [TestMethod]
        [DataRow(false, false, false)]
        [DataRow(true, false, false)]
        [DataRow(false, true, false)]
        [DataRow(false, false, true)]
        [DataRow(true, true, false)]
        [DataRow(true, false, true)]
        [DataRow(false, true, true)]
        [DataRow(true, true, true)]
        public void CombinedImportMatchesRunningServicesAndPreservesTheirCredentials(
            bool ytrayOn, bool computerOn, bool browserOn)
        {
            var computer = ProtectedService("http://127.0.0.1:51373/system/mcp", "Bearer computer-fixture");
            var browser = ProtectedService("http://127.0.0.1:51374/browser/mcp", "Bearer browser-fixture");
            var (configuration, count) = McpConfiguration.Combine(ytrayOn,
                computerOn ? ClientConfiguration("ytray-system", computer) : null,
                browserOn ? ClientConfiguration("ytray-browser", browser) : null);

            Assert.AreEqual((ytrayOn ? 1 : 0) + (computerOn ? 1 : 0) + (browserOn ? 1 : 0), count);
            if (count == 0)
            {
                Assert.IsNull(configuration);
                return;
            }

            var services = (JObject)JObject.Parse(configuration)["mcpServers"];
            Assert.AreEqual(count, services.Count);
            var ytray = ytrayOn ? new JObject { ["type"] = "http", ["url"] = McpServer.Endpoint } : null;
            Assert.IsTrue(JToken.DeepEquals(ytray, services["ytray"]), "YTray instance orchestration entry");
            Assert.IsTrue(JToken.DeepEquals(computerOn ? computer : null, services["ytray-system"]), "Computer control entry");
            Assert.IsTrue(JToken.DeepEquals(browserOn ? browser : null, services["ytray-browser"]), "Browser control entry");
        }

        private static JObject ProtectedService(string url, string authorization) => new JObject
        {
            ["type"] = "http",
            ["url"] = url,
            ["headers"] = new JObject { ["Authorization"] = authorization },
        };

        private static string ClientConfiguration(string name, JObject service) =>
            new JObject { ["mcpServers"] = new JObject { [name] = service } }.ToString();
    }
}
