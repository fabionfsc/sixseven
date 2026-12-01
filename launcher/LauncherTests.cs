using System;
using System.Diagnostics;
using System.Reflection;
using System.Threading;

namespace SixSeven
{
    static class LauncherTests
    {
        static void Main(string[] args)
        {
            if (args.Length == 1 && args[0] == "--child")
            {
                Thread.Sleep(30000);
                return;
            }
            if (args.Length == 3 && args[0] == "--path" && args[2] == "--end")
            {
                Console.WriteLine(args[1]);
                return;
            }
            if (args.Length != 0) throw new ArgumentException("Unexpected test child arguments.");

            BeforeStart();
            DuringRun(cancel: false);
            DuringRun(cancel: true);
            PathArgument(@"C:\");
            PathArgument(@"C:\Game Files\game.exe");
            // Mono on Unix applies its own escaping rules to the leading UNC backslashes.
            if (Environment.OSVersion.Platform == PlatformID.Win32NT)
                PathArgument(@"\\server\game files\");
            Console.WriteLine("Launcher tests passed.");
        }

        static void BeforeStart()
        {
            // Without StartInfo, an attempt to start this process throws.
            using (Process child = new Process())
            {
                var skipped = new PreparationProcess();
                skipped.Stop(cancel: false);
                Check(!skipped.Start(child, warming: true), "Skip must prevent pending warmup.");
                Check(!skipped.Cancelled, "Skip must allow the game to start.");

                var cancelled = new PreparationProcess();
                cancelled.Stop(cancel: true);
                Check(!cancelled.Start(child, warming: false), "Cancel must prevent pending preparation.");
                Check(cancelled.Cancelled, "Cancel must prevent the game from starting.");
            }
        }

        static void DuringRun(bool cancel)
        {
            using (Process child = new Process { StartInfo = ChildInfo("--child") })
            {
                var preparation = new PreparationProcess();
                Check(preparation.Start(child, warming: !cancel), "Preparation must start normally.");
                try
                {
                    preparation.Stop(cancel);
                    Check(child.WaitForExit(5000), "Stop must terminate the running child.");
                    Check(preparation.Cancelled == cancel, "Only Cancel must prevent launch.");
                }
                finally
                {
                    preparation.Stop(cancel: true);
                    preparation.Finished();
                }
            }
        }

        static ProcessStartInfo ChildInfo(string args)
        {
            string exe = Assembly.GetExecutingAssembly().Location;
            var info = new ProcessStartInfo(exe, args);
            if (Type.GetType("Mono.Runtime") != null)
            {
                using (Process parent = Process.GetCurrentProcess())
                    info.FileName = parent.MainModule.FileName;
                info.Arguments = "\"" + exe + "\" " + args;
            }
            info.UseShellExecute = false;
            info.CreateNoWindow = true;
            return info;
        }

        static void PathArgument(string path)
        {
            var info = ChildInfo("--path " + MainForm.QuotePath(path) + " --end");
            info.RedirectStandardOutput = true;
            using (Process child = Process.Start(info))
            {
                bool exited = child.WaitForExit(5000);
                if (!exited) child.Kill();
                Check(exited && child.ExitCode == 0 && child.StandardOutput.ReadLine() == path,
                    "The child must receive the original path and following argument: " + path);
            }
        }

        static void Check(bool condition, string message)
        {
            if (!condition) throw new InvalidOperationException(message);
        }
    }
}
