using System;
using System.Diagnostics;
using System.Reflection;
using System.Threading;

namespace SixSeven
{
    static class PreparationProcessTests
    {
        static void Main(string[] args)
        {
            if (args.Length == 1 && args[0] == "--child")
            {
                Thread.Sleep(30000);
                return;
            }

            BeforeStart();
            DuringRun(cancel: false);
            DuringRun(cancel: true);
            Console.WriteLine("Launcher preparation tests passed.");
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
            string exe = Assembly.GetExecutingAssembly().Location;
            var info = new ProcessStartInfo(exe, "--child");
            if (Type.GetType("Mono.Runtime") != null)
            {
                using (Process parent = Process.GetCurrentProcess())
                    info.FileName = parent.MainModule.FileName;
                info.Arguments = "\"" + exe + "\" --child";
            }
            info.UseShellExecute = false;
            info.CreateNoWindow = true;
            using (Process child = new Process { StartInfo = info })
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

        static void Check(bool condition, string message)
        {
            if (!condition) throw new InvalidOperationException(message);
        }
    }
}
