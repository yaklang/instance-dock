#nullable enable
using Newtonsoft.Json;
using Newtonsoft.Json.Linq;

namespace YTray.Core
{
    internal static class McpConfiguration
    {
        internal static string YTray => Combine(true, null, null).Configuration!;

        internal static (string? Configuration, int Count) Combine(bool includeYTray,
            string? computerConfiguration, string? browserConfiguration)
        {
            var services = new JObject();
            if (includeYTray)
                services["ytray"] = new JObject { ["type"] = "http", ["url"] = McpServer.Endpoint };
            AddService(services, "ytray-system", computerConfiguration);
            AddService(services, "ytray-browser", browserConfiguration);

            if (services.Count == 0) return (null, 0);
            var configuration = new JObject { ["mcpServers"] = services };
            return (configuration.ToString(Formatting.Indented), services.Count);
        }

        private static void AddService(JObject services, string name, string? configuration)
        {
            if (configuration != null && JObject.Parse(configuration)["mcpServers"]?[name] is JObject service)
                services[name] = service.DeepClone();
        }
    }
}
