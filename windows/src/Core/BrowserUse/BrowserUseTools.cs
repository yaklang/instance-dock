#nullable enable
using System;
using System.Linq;
using System.Text.RegularExpressions;
using Newtonsoft.Json;
using Newtonsoft.Json.Linq;

namespace YTray.Core.BrowserUse
{
    internal static class BrowserUseTools
    {
        private const string Prefix = "browser_";
        private const string PageIdPattern = @"p(?:[0-9a-f]{8}-)?[1-9][0-9]{0,18}";
        private static readonly Regex PageId = new Regex("^" + PageIdPattern + "$", RegexOptions.CultureInvariant);
        private static readonly Regex CaptureId = new Regex("^" + PageIdPattern + @"c[1-9][0-9]{0,18}$", RegexOptions.CultureInvariant);
        private static readonly Regex NodeId = new Regex(@"^n[0-9a-z]{1,12}$", RegexOptions.CultureInvariant);
        private static readonly Regex ReferenceId = new Regex(@"\A[0-9a-f]{32}\z", RegexOptions.CultureInvariant);
        private static readonly JObject Page = new JObject { ["page_id"] = String("Page ID from browser_list_pages.") };
        private static readonly JObject Open = new JObject
        {
            ["url"] = String("HTTP or HTTPS URL to open."),
            ["instance_id"] = String("Running YTray browser instance ID from browser_list_instances."),
            ["environment_id"] = String("Saved environment ID from browser_list_environments. Applies only when creating an instance."),
            ["runtime_id"] = String("Browser runtime ID from browser_list_runtimes. Starts a new profile."),
            ["use_proxy"] = new JObject { ["type"] = "boolean", ["description"] = "Use the YTray preset proxy when starting a new instance. Defaults to false." },
            ["background"] = new JObject { ["type"] = "boolean", ["default"] = true, ["description"] = "Leave the current tab selected by default. false selects the new tab inside its browser window. Use browser_focus to bring that window to the foreground." },
            ["group_name"] = new JObject { ["type"] = "string", ["minLength"] = 1, ["maxLength"] = 80, ["description"] = "Create a task tab group with this title." },
            ["group_id"] = String("Reuse a Browser Use tab group ID from a previous browser_open result in this instance."),
        };
        private static readonly JObject Node = new JObject
        {
            ["page_id"] = Page["page_id"]!.DeepClone(),
            ["capture_id"] = String("Capture ID from the latest browser_observe on this page."),
            ["node_id"] = String("Node ID from the same observation."),
        };
        private static readonly JObject Observe = new JObject(Page)
        {
            ["frame_id"] = new JObject
            {
                ["type"] = "integer", ["minimum"] = 0, ["maximum"] = int.MaxValue,
                ["description"] = "Use 0 for the main document, or a same-origin frame_id from the previous observation.",
            },
        };
        private static readonly JObject ExpectedOutcome = new JObject
        {
            ["expected_text"] = new JObject { ["type"] = "string", ["minLength"] = 1, ["maxLength"] = 300 },
            ["expected_url"] = String("Exact HTTP(S) URL of the document."),
            ["require_readback"] = new JObject
            {
                ["type"] = "boolean", ["description"] = "Set true for a write. A page change alone leaves the result unverified until a fresh readback.",
            },
            ["expected_request"] = new JObject
            {
                ["type"] = "object", ["additionalProperties"] = false, ["required"] = new JArray("method", "path"),
                ["description"] = "Match a same-origin request initiated by this action.",
                ["properties"] = new JObject
                {
                    ["method"] = new JObject { ["type"] = "string", ["enum"] = new JArray("GET", "POST", "PUT", "PATCH", "DELETE") },
                    ["path"] = new JObject { ["type"] = "string", ["maxLength"] = 512, ["description"] = "Exact URL path without a query or fragment." },
                },
            },
        };
        private static readonly JObject Click = new JObject(Node)
        {
            ["expect"] = new JObject
            {
                ["type"] = "object", ["additionalProperties"] = false, ["properties"] = ExpectedOutcome.DeepClone(),
                ["oneOf"] = new JArray(Requires("expected_text"), Requires("expected_url")),
                ["description"] = "For submissions, provide the expected new state and a request method and path when known. Click once and verify the outcome in the same call.",
            },
        };
        private static readonly JObject Type = new JObject(Node)
        {
            ["text"] = new JObject { ["type"] = "string", ["maxLength"] = 8_000, ["description"] = "Text to enter." },
            ["mode"] = new JObject { ["type"] = "string", ["enum"] = new JArray("replace", "insert"), ["default"] = "replace",
                ["description"] = "Use insert to type at the current caret or selection in an editor." },
            ["input_method"] = new JObject { ["type"] = "string", ["enum"] = new JArray("native"),
                ["description"] = "Use native browser editing for controls that require trusted input events." },
        };
        private static readonly JObject Scroll = new JObject(Node)
        {
            ["delta_y"] = new JObject
            {
                ["type"] = "integer", ["minimum"] = -5_000, ["maximum"] = 5_000,
                ["description"] = "Vertical pixels. Omit when scrolling to a node.",
            },
        };

        private static readonly JArray ScrollModes = new JArray(
            new JObject { ["required"] = new JArray("page_id", "delta_y"), ["not"] = new JObject { ["anyOf"] = new JArray(Requires("capture_id"), Requires("node_id")) } },
            new JObject { ["required"] = new JArray("page_id", "capture_id", "node_id"), ["not"] = Requires("delta_y") });

        internal static readonly JArray Definitions = new JArray(
            Define("list_runtimes", "List browsers installed or configured in YTray. Use a runtime ID to start a new browser instance.", new JObject(), true),
            Define("list_environments", "List saved browser environments for opening a new browser instance.", new JObject(), true),
            Define("list_instances", "List running YTray instances, runtimes, and extension readiness. An empty list does not require user action. Call browser_open with the URL to start a browser automatically.", new JObject(), true),
            DefineOpen(),
            Define("list_pages", "List available tabs from YTray-managed instances and tabs shared manually. Use the instance label, title, or URL to match the user's target.", new JObject { ["instance_id"] = Open["instance_id"]!.DeepClone() }, true),
            Define("observe", "Read the target document and list available same-origin frames. Use frame_id to observe a listed frame. Operations use the frame of the latest capture_id.", Observe, true, "page_id"),
            Define("focus", "Activate the tab and bring its browser window to the foreground. Use only when the user explicitly asks to see or activate the page.", Page, false, "page_id"),
            Define("click", "Click a node from the latest observation. Use expect on submissions to verify after dispatch. If verification fails, use the returned action_id to check the result before repeating anything.", Click, false, "page_id", "capture_id", "node_id"),
            Define("type", "Enter text in an editable node from the latest observation. Read back the input result before using it. Returns an action_id.", Type, false, "page_id", "capture_id", "node_id", "text"),
            Define("observe_selection", "Resolve the exact element the user highlighted in the extension. Use the returned page_id, capture_id and selected_node.node_id. If the selection is stale, ask the user to select again.", new JObject
            {
                ["selection_id"] = String("Selection ID the user attached to the conversation."),
            }, true, "selection_id"),
            Define("request_handoff", "Pause this task's tab group, or this page if ungrouped. Use for login, verification or manual steps. Wait for the user to resume in Memfit, then inspect the page again.", new JObject(Page)
            {
                ["reason"] = new JObject { ["type"] = "string", ["enum"] = new JArray("sign_in", "verification", "manual") },
            }, false, "page_id", "reason"),
            Define("wait_handoff", "Wait up to twenty seconds for the user to resume a handoff in Memfit. Wait again while it is pending. Observe a fresh page when status is resumed.", new JObject
            {
                ["handoff_id"] = String("ID returned by browser_request_handoff."),
            }, true, "handoff_id"),
            DefineVerify(),
            DefineScroll());

        private static JObject String(string description) => new JObject { ["type"] = "string", ["description"] = description };
        private static JObject Requires(string name) => new JObject { ["required"] = new JArray(name) };

        private static JObject Define(string name, string description, JObject properties, bool readOnly, params string[] required) => new JObject
        {
            ["name"] = Prefix + name,
            ["description"] = description,
            ["inputSchema"] = new JObject
            {
                ["type"] = "object", ["properties"] = properties.DeepClone(), ["additionalProperties"] = false,
                ["required"] = new JArray(required),
            },
            ["annotations"] = new JObject { ["readOnlyHint"] = readOnly, ["openWorldHint"] = true },
        };

        private static JObject DefineScroll()
        {
            var tool = Define("scroll", "Scroll a shared page by delta_y pixels or scroll to a node from its latest observation.", Scroll, false, "page_id");
            tool["inputSchema"]!["oneOf"] = ScrollModes.DeepClone();
            return tool;
        }

        private static JObject DefineOpen()
        {
            var tool = Define("open", "Open a URL through YTray Browser MCP. Call this tool directly with url for ordinary navigation. YTray reuses a ready managed instance or starts its default browser and waits for it automatically. Use group_name to create a task group or group_id to reuse one. Returns the exact page_id to observe. On navigation_timeout, retry the same URL and group in the returned instance_id to resume the existing open.", Open, false, "url");
            tool["inputSchema"]!["oneOf"] = new JArray(
                new JObject { ["required"] = new JArray("instance_id"), ["not"] = new JObject { ["anyOf"] = new JArray(Requires("runtime_id"), Requires("environment_id"), Requires("use_proxy")) } },
                new JObject { ["anyOf"] = new JArray(Requires("runtime_id"), Requires("environment_id")), ["not"] = new JObject { ["anyOf"] = new JArray(Requires("instance_id"), Requires("group_id")) } },
                new JObject { ["not"] = new JObject { ["anyOf"] = new JArray(Requires("instance_id"), Requires("runtime_id"), Requires("environment_id"), Requires("group_id"), Requires("use_proxy")) } });
            return tool;
        }

        private static JObject DefineVerify()
        {
            var tool = Define("verify_action", "Check whether a previous action produced the expected state. Use a fresh read-only result page to resolve a pending or interrupted write. Never repeat a submission just because verification timed out.", new JObject(ExpectedOutcome)
            {
                ["action_id"] = String("Action ID returned by Browser Use."),
                ["readback_action_id"] = String("After status observed or unverified, open a fresh read-only result page in the same task. Pass that browser_open action_id and the expected saved state."),
            }, true, "action_id");
            tool["inputSchema"]!["oneOf"] = new JArray(Requires("expected_text"), Requires("expected_url"));
            return tool;
        }

        internal static bool IsReferenceId(string? value) => value != null && ReferenceId.IsMatch(value);

        internal static bool TryPageUrl(string? value, out Uri uri)
        {
            if (value?.Length <= 8_192 && !value.Any(char.IsControl) && Uri.TryCreate(value, UriKind.Absolute, out var parsed)
                && (parsed.Scheme == Uri.UriSchemeHttp || parsed.Scheme == Uri.UriSchemeHttps)
                && parsed.Host.Length > 0 && parsed.UserInfo.Length == 0)
            {
                uri = parsed;
                return true;
            }
            uri = null!;
            return false;
        }

        internal static string Origin(Uri uri) => new UriBuilder(uri.Scheme, uri.IdnHost, uri.Port).Uri.GetLeftPart(UriPartial.Authority);

        private static void ValidateId(JObject arguments, string field)
        {
            if (arguments[field] is JToken value && (value.Type != JTokenType.String || !Guid.TryParseExact((string?)value, "D", out _)))
                throw new BrowserUseException("invalid_arguments", field + " must be an ID from the corresponding list tool.");
        }

        internal static (string Method, JObject Arguments) Parse(JObject parameters)
        {
            var name = parameters["name"]?.Type == JTokenType.String ? (string?)parameters["name"] : null;
            var tool = Definitions.FirstOrDefault(definition => (string?)definition["name"] == name);
            if (tool == null || name == null) throw new BrowserUseException("unknown_tool", "Unknown Browser Use tool.");
            if (parameters["arguments"] != null && !(parameters["arguments"] is JObject))
                throw new BrowserUseException("invalid_arguments", "arguments must be an object.");
            var arguments = parameters["arguments"] as JObject ?? new JObject();
            var schema = tool["inputSchema"]!;
            if (arguments.Properties().Any(property => schema["properties"]?[property.Name] == null)
                || schema["required"]!.Values<string>().Any(field => arguments[field!] == null))
                throw new BrowserUseException("invalid_arguments", "Check the tool's required and accepted fields.");
            if (name == Prefix + "observe_selection")
            {
                if (arguments["selection_id"]?.Type != JTokenType.String || !IsReferenceId((string?)arguments["selection_id"]))
                    throw new BrowserUseException("invalid_arguments", "Use the selection ID attached by the user.");
                return ("observe_selection", arguments);
            }
            if (name == Prefix + "wait_handoff")
            {
                if (arguments["handoff_id"]?.Type != JTokenType.String || !IsReferenceId((string?)arguments["handoff_id"]))
                    throw new BrowserUseException("invalid_arguments", "Use the handoff ID returned by browser_request_handoff.");
                return ("wait_handoff", arguments);
            }
            if (name == Prefix + "verify_action")
            {
                if (arguments["action_id"]?.Type != JTokenType.String || !IsReferenceId((string?)arguments["action_id"]))
                    throw new BrowserUseException("invalid_arguments", "Use an action_id returned by Browser Use.");
                ValidateExpectedOutcome(arguments);
                if (arguments["readback_action_id"] is JToken readback && (readback.Type != JTokenType.String
                    || !IsReferenceId((string?)readback) || arguments["expected_text"] == null))
                    throw new BrowserUseException("invalid_arguments", "Use the action ID from browser_open and the saved record's text for readback.");
                return ("verify_action", arguments);
            }
            ValidateId(arguments, "instance_id");
            if (name == Prefix + "list_pages" || name == Prefix + "list_instances" || name == Prefix + "list_runtimes" || name == Prefix + "list_environments")
                return (name.Substring(Prefix.Length), arguments);
            if (name == Prefix + "open")
            {
                ValidateId(arguments, "runtime_id");
                ValidateId(arguments, "environment_id");
                ValidateId(arguments, "group_id");
                var existingInstance = arguments["instance_id"] != null;
                var newInstance = arguments["runtime_id"] != null || arguments["environment_id"] != null;
                if ((existingInstance && newInstance)
                    || (arguments["use_proxy"] is JToken proxy && (!newInstance || proxy.Type != JTokenType.Boolean)))
                    throw new BrowserUseException("invalid_arguments", "Use url for automatic browser selection. Use instance_id for a specific running instance or runtime_id and/or environment_id to create a new one.");
                if (arguments["background"] is JToken background && background.Type != JTokenType.Boolean)
                    throw new BrowserUseException("invalid_arguments", "background must be a boolean.");
                if (arguments["group_id"] != null && (!existingInstance || arguments["group_name"] != null))
                    throw new BrowserUseException("invalid_arguments", "Reuse group_id in a running instance, or use group_name to create a group.");
                if (arguments["group_name"] is JToken title && (title.Type != JTokenType.String
                    || title.Value<string>() is not string groupName || string.IsNullOrWhiteSpace(groupName)
                    || groupName.Length > 80 || groupName.Any(char.IsControl)))
                    throw new BrowserUseException("invalid_arguments", "Group names must contain 1 to 80 characters.");
                if (arguments["url"]?.Type != JTokenType.String || !TryPageUrl((string?)arguments["url"], out _))
                    throw new BrowserUseException("invalid_arguments", "Use an absolute HTTP(S) URL without credentials.");
                return ("open", arguments);
            }
            if (arguments["page_id"]?.Type != JTokenType.String || !PageId.IsMatch((string)arguments["page_id"]!))
                throw new BrowserUseException("invalid_arguments", "page_id must be copied from browser_list_pages.");
            if (name == Prefix + "request_handoff")
            {
                if (arguments["reason"]?.Type != JTokenType.String || (string?)arguments["reason"] is not ("sign_in" or "verification" or "manual"))
                    throw new BrowserUseException("invalid_arguments", "Choose sign_in, verification or manual for the handoff reason.");
                return ("request_handoff", arguments);
            }
            if (name == Prefix + "observe" && arguments["frame_id"] is JToken frame
                && (frame.Type != JTokenType.Integer || !int.TryParse(frame.ToString(Formatting.None), out var frameId) || frameId < 0))
                throw new BrowserUseException("invalid_arguments", "Use a frame_id returned by browser_observe.");
            if (name == Prefix + "observe" || name == Prefix + "focus") return (name.Substring(Prefix.Length), arguments);
            if (name == Prefix + "scroll" && arguments["delta_y"] is JToken delta)
            {
                if (arguments["capture_id"] != null || arguments["node_id"] != null
                    || delta.Type != JTokenType.Integer || !int.TryParse(delta.ToString(Formatting.None), out var pixels)
                    || pixels < -5_000 || pixels > 5_000 || pixels == 0)
                    throw new BrowserUseException("invalid_arguments", "delta_y must be a nonzero integer between -5000 and 5000. Omit capture_id and node_id for pixel scrolling.");
                return ("scroll", arguments);
            }
            if (arguments["capture_id"]?.Type != JTokenType.String || !CaptureId.IsMatch((string)arguments["capture_id"]!))
                throw new BrowserUseException("invalid_arguments", "capture_id must be copied from browser_observe.");
            if (arguments["node_id"]?.Type != JTokenType.String || !NodeId.IsMatch((string)arguments["node_id"]!))
                throw new BrowserUseException("invalid_arguments", "node_id must be from browser_observe.");
            if (name == Prefix + "click" && arguments["expect"] is JToken expectation)
            {
                if (expectation is not JObject expected || expected.Properties().Any(property => ExpectedOutcome[property.Name] == null))
                    throw new BrowserUseException("invalid_arguments", "Check the supported fields inside expect.");
                ValidateExpectedOutcome(expected);
            }
            if (name == Prefix + "type")
            {
                if (arguments["text"]?.Type != JTokenType.String || ((string)arguments["text"]!).Length > 8_000)
                    throw new BrowserUseException("invalid_arguments", "text must be a string with at most 8000 characters.");
                if (arguments["mode"] is JToken mode && (mode.Type != JTokenType.String || (string?)mode is not ("replace" or "insert")))
                    throw new BrowserUseException("invalid_arguments", "Use replace or insert for the input mode.");
                if (arguments["input_method"] is JToken input && (input.Type != JTokenType.String || (string?)input != "native"))
                    throw new BrowserUseException("invalid_arguments", "Use native for the input method, or omit it.");
            }
            return (name.Substring(Prefix.Length), arguments);
        }

        private static void ValidateExpectedOutcome(JObject arguments)
        {
            var text = arguments["expected_text"];
            var url = arguments["expected_url"];
            if ((text == null) == (url == null)
                || (text != null && (text.Type != JTokenType.String || (string?)text is not string value
                    || string.IsNullOrWhiteSpace(value) || value.Length > 300))
                || (url != null && (url.Type != JTokenType.String || !TryPageUrl((string?)url, out _))))
                throw new BrowserUseException("invalid_arguments", "Supply either 1 to 300 characters of visible text or an exact HTTP(S) URL.");
            if (arguments["expected_request"] is JToken request && !ValidRequestExpectation(request))
                throw new BrowserUseException("invalid_arguments", "Supply a supported HTTP method and a same-origin request path without query or fragment.");
            if (arguments["require_readback"] is JToken readback && readback.Type != JTokenType.Boolean)
                throw new BrowserUseException("invalid_arguments", "require_readback must be a boolean.");
        }

        private static bool ValidRequestExpectation(JToken value)
        {
            if (value is not JObject request || request.Count != 2
                || request["method"]?.Type != JTokenType.String || (string?)request["method"] is not ("GET" or "POST" or "PUT" or "PATCH" or "DELETE")
                || request["path"]?.Type != JTokenType.String || (string?)request["path"] is not string path)
                return false;
            return path.Length is > 0 and <= 512 && path[0] == '/' && !path.StartsWith("//", StringComparison.Ordinal)
                && !path.Any(character => char.IsWhiteSpace(character) || char.IsControl(character) || character is '?' or '#' or '\\');
        }

        internal static JObject Result(JObject value, bool failed = false)
        {
            var text = failed ? (string?)value["code"] + ": " + (string?)value["message"] : value.ToString(Formatting.None);
            if (failed && value.Value<string>("action_id") is string receipt)
                text += " Action ID: " + receipt;
            return new JObject
            {
                ["content"] = new JArray(new JObject { ["type"] = "text", ["text"] = text }),
                ["structuredContent"] = value,
                ["isError"] = failed,
            };
        }
    }
}
