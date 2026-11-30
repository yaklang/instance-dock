#nullable enable
using System;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Interop;
using System.Windows.Threading;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using YTray.Core;
using YTray.Native;

namespace YTray.Tests
{
    [TestClass]
    public class WindowResponsivenessTests
    {
        [STATestMethod]
        public async Task ForegroundActivationLeavesTheCallingDispatcher()
        {
            var dispatcher = Dispatcher.CurrentDispatcher;
            Assert.IsFalse(await WindowsApplicationControl.TryBringToForegroundAsync(IntPtr.Zero, CancellationToken.None,
                () => Assert.IsFalse(dispatcher.CheckAccess())));
        }

        [TestMethod, TestCategory("ControlDesktop")]
        public async Task ForegroundActivationSwitchesAndRestoresFixtureWindows()
        {
            if (Environment.GetEnvironmentVariable("YTRAY_CONTROL_INTERACTIVE") != "1")
                Assert.Inconclusive("Run the independent desktop fixtures with -Interactive");

            var ready = new TaskCompletionSource<(IntPtr Anchor, IntPtr Target, Dispatcher Dispatcher)>(TaskCreationOptions.RunContinuationsAsynchronously);
            var thread = new Thread(() =>
            {
                try
                {
                    using var anchor = new HwndSource(ActivationWindow("YTray foreground fixture", 60));
                    using var target = new HwndSource(ActivationWindow("YTray activation target", 340));
                    ready.SetResult((anchor.Handle, target.Handle, anchor.Dispatcher));
                    Dispatcher.Run();
                }
                catch (Exception error) { ready.TrySetException(error); }
            }) { IsBackground = true };
            thread.SetApartmentState(ApartmentState.STA);
            thread.Start();

            Dispatcher? dispatcher = null;
            try
            {
                Assert.AreSame(ready.Task, await Task.WhenAny(ready.Task, Task.Delay(5000)), "Fixtures did not start.");
                var windows = await ready.Task;
                dispatcher = windows.Dispatcher;
                using var deadline = new CancellationTokenSource(TimeSpan.FromSeconds(5));
                // Establish foreground permission by clicking only inside the test fixture.
                var bounds = WindowsControlTarget.ReadBounds(windows.Anchor);
                var center = new WindowsAutomation.NativePoint { X = (bounds.Left + bounds.Right) / 2, Y = (bounds.Top + bounds.Bottom) / 2 };
                WindowsNativeInput.RequirePointerTarget(windows.Anchor, center, includeOwnedWindows: false);
                WindowsNativeInput.Click(IntPtr.Zero, center.X, center.Y, "left", 1, foreground: true, deadline.Token.WaitHandle);
                while (!WindowsApplicationControl.IsForeground(windows.Anchor)) await Task.Delay(25, deadline.Token);

                await WindowsApplicationControl.ActivateAsync(WindowsControlTarget.Resolve(windows.Target), deadline.Token);
                Assert.IsTrue(WindowsApplicationControl.IsForeground(windows.Target));
                await Minimize(windows.Target, deadline.Token);
                Assert.IsTrue(await WindowsApplicationControl.TryBringToForegroundAsync(windows.Target, deadline.Token));
                Assert.IsFalse(WindowsApplicationControl.IsMinimized(windows.Target));
            }
            finally
            {
                dispatcher?.BeginInvokeShutdown(DispatcherPriority.Send);
                thread.Join(5000);
            }

            async Task Minimize(IntPtr window, CancellationToken cancellation)
            {
                const int minimize = 6;
                Assert.IsTrue(Win32.ShowWindowAsync(window, minimize));
                while (!WindowsApplicationControl.IsMinimized(window)) await Task.Delay(25, cancellation);
            }
        }

        [TestMethod]
        public async Task IconUpdateTimesOutAndKeepsTheIconAliveForTheWindow()
        {
            var entered = new TaskCompletionSource<IntPtr>(TaskCreationOptions.RunContinuationsAsynchronously);
            var ready = new TaskCompletionSource<(IntPtr Handle, Dispatcher Dispatcher)>(TaskCreationOptions.RunContinuationsAsynchronously);
            using var finishMessage = new ManualResetEventSlim();
            var thread = new Thread(() =>
            {
                try
                {
                    var parameters = OffscreenWindow("YTray slow icon fixture");
                    parameters.ExtendedWindowStyle |= 0x08000000; // WS_EX_NOACTIVATE
                    parameters.HwndSourceHook = HoldIconMessage;
                    using var window = new HwndSource(parameters);
                    ready.SetResult((window.Handle, window.Dispatcher));
                    Dispatcher.Run();
                }
                catch (Exception error) { ready.TrySetException(error); }
            }) { IsBackground = true };
            thread.SetApartmentState(ApartmentState.STA);

            var root = Path.Combine(Path.GetTempPath(), "ytray-slow-icon-" + Guid.NewGuid().ToString("N"));
            var instanceId = Guid.NewGuid();
            var iconPath = BrowserProcessIcon.IconPath(instanceId, root);
            const string aumid = "YTray.SlowIconFixture";
            var (windowHandle, dispatcher) = (IntPtr.Zero, (Dispatcher?)null);
            thread.Start();
            try
            {
                Assert.AreSame(ready.Task, await Task.WhenAny(ready.Task, Task.Delay(5000)), "Fixture did not start.");
                (windowHandle, dispatcher) = await ready.Task;
                using var process = Process.GetCurrentProcess();
                Assert.AreEqual(windowHandle, WindowEnum.FindAnyVisibleWindow(process.Id));
                Directory.CreateDirectory(Path.GetDirectoryName(iconPath)!);
                using (var output = File.Create(iconPath)) SystemIcons.Application.Save(output);

                var update = BrowserProcessIcon.ApplyToProcessWindowAsync(instanceId, process.Id, root, aumid);
                Assert.AreSame(entered.Task, await Task.WhenAny(entered.Task, Task.Delay(5000)), "The fixture never received WM_SETICON.");
                Assert.AreSame(update, await Task.WhenAny(update, Task.Delay(3000)), "The caller waited for the window procedure.");
                Assert.IsFalse(await update);

                // A message already in the window procedure can apply the icon after the sender times out.
                finishMessage.Set();
                Assert.IsTrue(Win32.TrySendMessage(windowHandle, Win32.WM_GETICON, (IntPtr)Win32.ICON_BIG,
                    IntPtr.Zero, 3000, out var installed));
                Assert.AreEqual(await entered.Task, installed);
                using var icon = Icon.FromHandle(installed);
                using var bitmap = icon.ToBitmap();
                Assert.IsTrue(bitmap.Width > 0);
                Assert.IsTrue(await BrowserProcessIcon.ApplyToProcessWindowAsync(instanceId, process.Id, root, aumid));
                Assert.AreEqual(aumid, Win32.GetWindowAumid(windowHandle));
            }
            finally
            {
                finishMessage.Set();
                dispatcher?.BeginInvokeShutdown(DispatcherPriority.Send);
                thread.Join(5000);
                BrowserProcessIcon.Remove(instanceId, root);
                var iconDirectory = Path.GetDirectoryName(iconPath)!;
                if (Directory.Exists(iconDirectory)) Directory.Delete(iconDirectory);
                if (Directory.Exists(root)) Directory.Delete(root);
            }

            IntPtr HoldIconMessage(IntPtr handle, int message, IntPtr wParam, IntPtr lParam, ref bool handled)
            {
                if (message == Win32.WM_SETICON)
                {
                    entered.TrySetResult(lParam);
                    finishMessage.Wait(8000);
                }
                return IntPtr.Zero;
            }
        }

        private static HwndSourceParameters OffscreenWindow(string title) => new HwndSourceParameters(title, 1, 1) {
            PositionX = -30000, PositionY = -30000,
            WindowStyle = unchecked((int)0x90000000), // WS_POPUP | WS_VISIBLE
            ExtendedWindowStyle = 0x00000080 // WS_EX_TOOLWINDOW
        };

        private static HwndSourceParameters ActivationWindow(string title, int x) => new HwndSourceParameters(title, 220, 140) {
            PositionX = x, PositionY = 60,
            WindowStyle = 0x10cf0000, // WS_VISIBLE | WS_OVERLAPPEDWINDOW
            ExtendedWindowStyle = 0x00000088 // WS_EX_TOOLWINDOW | WS_EX_TOPMOST
        };
    }
}
