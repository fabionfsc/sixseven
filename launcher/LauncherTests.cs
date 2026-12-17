using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Reflection;
using System.Threading;

namespace SixSeven
{
    static class LauncherTests
    {
        [STAThread]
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

            RuntimeControls();
            BeforeStart();
            DuringRun(cancel: false);
            DuringRun(cancel: true);
            PathArgument(@"C:\");
            PathArgument(@"C:\Game Files\game.exe");
            // Mono on Unix applies its own escaping rules to the leading UNC backslashes.
            if (Environment.OSVersion.Platform == PlatformID.Win32NT)
                PathArgument(@"\\server\game files\");
            ManagedCommitWarning();
            AdapterSettings();
            RecommendedSettings();
            FrameGenerationCapabilities();
            OptionLabelsFitBeforeSelectors();
            FidelityFxStatusFollowsSelectedModeAndFolder();
            RunLogSettings();
            ShaderPreparationFollowsCache();
            PerformanceCaptureSettings();
            RuntimeSettingsBridge();
            Check(MainForm.GameKeyFromLog("sixseven-key F1") == "F1", "The launcher reads the runtime's menu key.");
            Check(MainForm.GameKeyFromLog("sixseven-key F2") == "F2", "The launcher reads the runtime's capture key.");
            Check(MainForm.GameKeyFromLog("frame 100") == null, "Ordinary output does not act as a key.");
            Console.WriteLine("Launcher tests passed.");
        }

        static void RuntimeControls()
        {
            string folder = Path.Combine(Path.GetTempPath(), "sixseven-controls-" + Guid.NewGuid().ToString("N"));
            Directory.CreateDirectory(folder);
            try
            {
                string path = Path.Combine(folder, "controls.ini");
                var controls = ControlSet.ReadRuntime(path);
                Check(controls.Keys[4] == 0x20, "A fresh launcher shows the runtime's Classic A key.");
                controls.Sensitivity = 1.6;
                controls.WriteRuntime(path, null, true);
                Check(!File.ReadAllText(path).Contains("profile"), "Mouse edits must preserve automatic layout selection.");
                controls.Keys[6] = 'R';
                controls.WriteRuntime(path, 3, false);
                string text = File.ReadAllText(path);
                Check(text.Contains("profile = custom") && text.Contains("map = none") && text.Contains("flight_pitch_up = NUM5, K"),
                    "The first binding edit must preserve the rest of the Classic layout.");
                controls = ControlSet.ReadRuntime(path);
                Check(controls.Keys[6] == 'R' && controls.Keys[4] == 0x20 && controls.Sensitivity == 1.6,
                    "The edited binding and mouse settings must survive reopening.");
                File.WriteAllText(path, "; keep this comment\nprofile = custom\na = NUM5\nsprint = X\nwalk_scale = 0.8\n");
                controls = ControlSet.ReadRuntime(path);
                Check(controls.Keys[4] == 0x65 && controls.Keys[8] == 0x20, "Custom aliases and unedited runtime defaults must be shown.");
                controls.Keys[4] = 'J';
                controls.WriteRuntime(path, 2, false);
                text = File.ReadAllText(path);
                Check(!text.Contains("a = NUM5") && text.Contains("sprint = 0x4A") &&
                    text.Contains("walk_scale = 0.8") && text.Contains("; keep this comment"),
                    "Editing an alias must remove shadowing keys and preserve unrelated entries.");
            }
            finally { Directory.Delete(folder, true); }
        }

        static void AdapterSettings()
        {
            var nvidia = new Card { Name = "GeForce RTX 5070", VendorId = 0x10de, Gb = 8 };
            var amd = new Card { Name = "Integrated Graphics", VendorId = 0x1002 };
            Check(nvidia.Nvidia && nvidia.Rtx50 && !nvidia.Amd, "DXGI vendor ID identifies NVIDIA.");
            Check(amd.Amd && !amd.Nvidia, "DXGI vendor ID identifies integrated AMD.");
            string previous = Environment.GetEnvironmentVariable("SIXSEVEN_ADAPTER");
            try
            {
                Environment.SetEnvironmentVariable("SIXSEVEN_ADAPTER", " GeForce ");
                var store = new Store();
                Check(Settings.Environment_(store, nvidia)["SIXSEVEN_ADAPTER"] == "GeForce",
                    "The environment adapter must reach the runtime.");
                store.Set("extra", "# ADAPTER=ignored\nadapter= AMD \nSIXSEVEN_ADAPTER= Radeon ");
                Check(Settings.Switches(store)["SIXSEVEN_ADAPTER"] == "Radeon",
                    "Both adapter spellings must share the same precedence.");
                Check(Settings.Environment_(store, amd)["SIXSEVEN_ADAPTER"] == "Radeon",
                    "The launcher and runtime must use the same override.");
                store.Set("extra", "adapter=GeForce\nlarp_adapter=Radeon");
                var launch = Settings.Environment_(store, amd);
                Check(Settings.Switches(store)["SIXSEVEN_ADAPTER"] == "Radeon" &&
                    MainForm.RuntimeEnvironment(store, launch)["LARP_ADAPTER"] == "Radeon",
                    "A native adapter switch must affect both card detection and execution.");
                store.Set("extra", "LARP_ADAPTER=Radeon\nADAPTER=");
                Check(Settings.Environment_(store, amd)["SIXSEVEN_ADAPTER"] == "",
                    "An empty explicit adapter must restore automatic selection.");
            }
            finally { Environment.SetEnvironmentVariable("SIXSEVEN_ADAPTER", previous); }
        }

        static void RecommendedSettings()
        {
            var store = new Store();
            store.Set("resolution", "4k");
            var notes = new List<string>();
            string found;
            var integrated = new Card { Name = "Integrated Graphics", VendorId = 0x1002 };
            var picks = Recommended.For(store, integrated, 3840, 2160, 60, 32, 12, out found, notes);
            Check(found.Contains("Integrated Graphics, 0 GB dedicated"), "Zero dedicated VRAM must still show the detected adapter.");
            Check(picks.Find(p => p.Key == "resolution").Value == "1080", "An adapter without dedicated VRAM must receive the lighter profile.");
            Check(picks.Find(p => p.Key == "fps").Value == "title", "Recommendations must preserve the default frame-rate target.");
            Check(picks.Find(p => p.Key == "vram").Value == "auto", "Recommendations must use the Windows memory budget.");

            picks = Recommended.For(store, new Card(), 3840, 2160, 60, 32, 12, out found, notes);
            Check(found.Contains("Graphics card: not found"), "An unknown adapter must be identified as such.");
            Recommended.ApplyDefaults(store, picks);
            Check(store.Get("resolution", "") == "4k", "Automatic defaults must preserve an explicit resolution.");
            store.UseDefault("resolution");
            Check(store.Get("resolution", "") == "1080", "An unknown adapter uses the light profile in automatic mode.");

            var ampere = new Card { Name = "NVIDIA GeForce RTX 3070", VendorId = 0x10de, Gb = 8 };
            picks = Recommended.For(store, ampere, 3840, 2160, 60, 32, 12, out found, notes);
            Check(found.Contains("NVIDIA GeForce RTX 3070, 8 GB dedicated"), "Recommendations must identify the discrete adapter and its memory.");
            Check(picks.Find(p => p.Key == "resolution").Value == "1080", "The 8 GB profile must retain its existing resolution recommendation.");

            var radeon = new Card { Name = "Radeon RX 7900 XTX", VendorId = 0x1002, Gb = 24 };
            Check(Recommended.For(store, radeon, 3840, 2160, 60, 16, 16, out found, notes).Find(p => p.Key == "resolution").Value == "1080",
                "Limited system RAM must take precedence over VRAM.");
            Check(Recommended.For(store, radeon, 3840, 2160, 60, 32, 8, out found, notes).Find(p => p.Key == "resolution").Value == "1080",
                "A lower CPU thread count must take precedence over VRAM.");
            Check(Recommended.For(store, radeon, 3840, 2160, 60, 32, 16, out found, notes).Find(p => p.Key == "resolution").Value == "4k",
                "A high-capacity PC and 4K display can use the higher profile.");
        }

        static void FrameGenerationCapabilities()
        {
            string folder = Path.Combine(Path.GetTempPath(), "sixseven-streamline-" + Guid.NewGuid().ToString("N"));
            Directory.CreateDirectory(folder);
            try
            {
                File.WriteAllText(Path.Combine(folder, "sl.interposer.dll"), "");
                var store = new Store();
                store.Set("streamline_dir", folder);
                store.Set("dlss", "quality");
                foreach (int model in new int[] { 2060, 3070, 4070, 5070 })
                {
                    var card = new Card { Name = "NVIDIA GeForce RTX " + model + " Ti", VendorId = 0x10de, Gb = 8 };
                    var framegen = Array.Find(Settings.Options(card), o => o.Key == "framegen");
                    Check((Array.IndexOf(framegen.Values, "1") >= 0) == (model >= 4000), "The launcher must show 2x only on supported families.");
                    Check((Array.IndexOf(framegen.Values, "3") >= 0) == (model >= 5000), "The launcher must show 3x only on the 50-series.");
                    store.Set("framegen", "1");
                    var env = Settings.Environment_(store, card);
                    Check(env.ContainsKey("SIXSEVEN_DLSS"), "All listed RTX families support DLSS upscaling.");
                    Check(env.ContainsKey("SIXSEVEN_FRAMEGEN") == (model >= 4000), "A saved unsupported 2x mode must stay off.");
                    store.Set("framegen", "4");
                    env = Settings.Environment_(store, card);
                    Check(env.ContainsKey("SIXSEVEN_FRAMEGEN_FRAMES") == (model >= 5000), "A saved unsupported 4x mode must stay off.");
                }
                var workstation = new Card { Name = "NVIDIA RTX 4000 Ada Generation", VendorId = 0x10de };
                Check(!workstation.DlssFrameGeneration, "Workstation model numbers must not be mistaken for GeForce families.");
                var gtx = new Card { Name = "NVIDIA GeForce GTX 1080", VendorId = 0x10de };
                Check(!Settings.Environment_(store, gtx).ContainsKey("SIXSEVEN_DLSS"), "GTX must not request DLSS.");
                var radeon = new Card { Name = "AMD Radeon RX 7800 XT", VendorId = 0x1002, Gb = 16 };
                store.Set("framegen", "fsr");
                store.Set("resolution", "1440");
                Check(Settings.Environment_(store, radeon).ContainsKey("SIXSEVEN_FSR_FRAMEGEN"), "Series X can request FSR without DLSS on the new runtime.");
                store.Set("resolution", "1080");
                Check(Settings.Environment_(store, radeon).ContainsKey("SIXSEVEN_FSR_FRAMEGEN"), "Series S keeps the FSR opt-in available.");
            }
            finally { Directory.Delete(folder, true); }
        }

        static void OptionLabelsFitBeforeSelectors()
        {
            foreach (bool menu in new bool[] { false, true })
            using (var panel = new OptionsPanel(new Store(), new Card(), menu, menu ? 624 : 600))
            {
                panel.Scale(new System.Drawing.SizeF(Scaling.Dpi / 96f, Scaling.Dpi / 96f));
                panel.PerformLayout();
                int checkedRows = 0;
                foreach (System.Windows.Forms.Control box in panel.Controls)
                {
                    if (!(box is System.Windows.Forms.ComboBox)) continue;
                    foreach (System.Windows.Forms.Control label in panel.Controls)
                    {
                        if (!(label is System.Windows.Forms.Label) || label.Text != box.AccessibleName) continue;
                        Check(label.PreferredSize.Width + label.Left < box.Left, label.Text + " overlaps its selector.");
                        checkedRows++;
                    }
                }
                Check(checkedRows == Settings.Options(new Card()).Length, "Check every option label.");
            }
        }

        // A synthetic PE header only. No fixture is ever loaded.
        static void WriteDllHeader(string path, ushort machine)
        {
            using (var writer = new BinaryWriter(File.Create(path)))
            {
                writer.BaseStream.SetLength(512);
                writer.Write((ushort)0x5a4d);
                writer.BaseStream.Position = 60;
                writer.Write(128);
                writer.BaseStream.Position = 128;
                writer.Write(0x4550);
                writer.Write(machine);
                writer.Write((ushort)1);
                writer.BaseStream.Position = 148;
                writer.Write((ushort)240);
                writer.Write((ushort)0x2002);
                writer.Write((ushort)0x20b);
            }
        }

        static void FidelityFxStatusFollowsSelectedModeAndFolder()
        {
            string folder = Path.Combine(Path.GetTempPath(), "sixseven-fidelityfx-" + Guid.NewGuid().ToString("N"));
            Directory.CreateDirectory(folder);
            try
            {
                var store = new Store();
                store.Set("resolution", "1080");
                store.Set("framegen", "fsr");
                store.Set("fidelityfx_dir", folder);
                var card = new Card { Name = "NVIDIA GeForce RTX 3070", VendorId = 0x10de, Gb = 8 };
                using (var panel = new OptionsPanel(store, card, false, 624))
                {
                    var status = panel.Controls.Find("FidelityFxStatus", false)[0];
                    Check(status.Visible && status.Text == "FidelityFX files missing", "Missing SDK files must be shown separately.");
                    string loader = Path.Combine(folder, "amd_fidelityfx_loader_dx12.dll");
                    File.WriteAllText(loader, "");
                    panel.Fill();
                    Check(status.Text.Contains("Invalid x64"), "An empty loader must fail preflight.");
                    WriteDllHeader(loader, 0x8664);
                    panel.Fill();
                    Check(status.Text == "FidelityFX files missing", "One DLL is insufficient.");
                    WriteDllHeader(Path.Combine(folder, "amd_fidelityfx_framegeneration_dx12.dll"), 0x8664);
                    panel.Fill();
                    Check(status.Text == "Missing amd_fidelityfx_upscaler_dx12.dll", "Frame generation without DLSS also needs the FidelityFX upscaler.");
                    var settings = Settings.Environment_(store, card);
                    Check(MainForm.RuntimeEnvironment(store, settings)["LARP_FRAME_GENERATION"] == "off",
                        "Missing motion-input support must keep FSR generation off.");
                    string upscaler = Path.Combine(folder, "amd_fidelityfx_upscaler_dx12.dll");
                    WriteDllHeader(upscaler, 0x14c);
                    panel.Fill();
                    Check(status.Text.Contains("Invalid x64") &&
                        MainForm.RuntimeEnvironment(store, settings)["LARP_FRAME_GENERATION"] == "off",
                        "An x86 effect must not enable x64 frame generation.");
                    WriteDllHeader(upscaler, 0x8664);
                    panel.Fill();
                    Check(status.Visible && status.Text == "FidelityFX files found", "All three DLLs must make the readiness status visible.");
                    var runtime = MainForm.RuntimeEnvironment(store, settings);
                    Check(runtime["LARP_UPSCALER"] == "fsr" && runtime["LARP_FRAME_GENERATOR"] == "fsr"
                        && runtime["LARP_FRAME_GENERATION"] == "2x", "Standalone FSR must enable its upscaler for motion inputs.");
                    store.Set("extra", "LARP_FSR_PATH=" + Path.Combine(folder, "missing"));
                    panel.Fill();
                    Check(status.Text == "FidelityFX files missing" &&
                        MainForm.RuntimeEnvironment(store, settings)["LARP_FRAME_GENERATION"] == "off",
                        "An overridden SDK path must be checked instead of the saved folder.");
                    store.Set("extra", "FSR_PATH=\"" + folder + "\"");
                    runtime = MainForm.RuntimeEnvironment(store, settings);
                    Check(runtime["LARP_FSR_PATH"] == folder, "The checked path must reach the runtime.");
                    store.Set("extra", "");
                    File.WriteAllText(upscaler, "");
                    Check(Settings.FidelityFxProblem(folder, true) != null,
                        "DLSS can omit the upscaler but a broken sibling would still be loaded.");
                    File.Delete(upscaler);
                    File.WriteAllText(Path.Combine(folder, "sl.interposer.dll"), "");
                    store.Set("streamline_dir", folder);
                    Recommended.RefreshDlssDefault(store, card);
                    Check(store.Get("dlss", "") == "balanced" && !store.Has("dlss"),
                        "FSR should recommend Balanced without persisting a manual setting.");
                    foreach (string mode in new[] { "quality", "dlaa" })
                    {
                        store.Set("dlss", mode);
                        Recommended.RefreshDlssDefault(store, card);
                        Check(store.Get("dlss", "") == mode, "Frame generation must preserve explicit DLSS preferences.");
                    }
                    store.Set("dlss", "quality");
                    runtime = MainForm.RuntimeEnvironment(store, Settings.Environment_(store, card));
                    Check(runtime["LARP_UPSCALER"] == "dlss" && runtime["LARP_FRAME_GENERATOR"] == "fsr"
                        && runtime["LARP_FRAME_GENERATION"] == "2x" && runtime["LARP_STREAMLINE_DIR"] == folder,
                        "With DLSS, two FidelityFX DLLs suffice and the Streamline folder reaches the runtime.");
                    Check(Settings.Environment_(store, card)["SIXSEVEN_FIDELITYFX_DIR"] == folder,
                        "The same selected SDK folder must reach the runtime.");
                    store.Set("framegen", "0");
                    panel.Fill();
                    Check(!status.Visible, "The FidelityFX status must be hidden with frame generation off.");
                }
            }
            finally { Directory.Delete(folder, true); }
        }

        static void RunLogSettings()
        {
            var env = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            string defaults = MainForm.RunSettings("series-s", env);
            Check(defaults.Contains("console=series-s") && defaults.Contains("frame_interval_ms=title default")
                && defaults.Contains("vram_limit_mib=auto"), "The run log must identify default values.");
            env["sixseven_display"] = "windowed";
            env["SIXSEVEN_RENDER_1080P"] = "1";
            env["SIXSEVEN_FRAME_INTERVAL_MS"] = "25";
            env["SIXSEVEN_DLSS"] = "1";
            env["SIXSEVEN_DLSS_MODE"] = "quality";
            env["SIXSEVEN_VRAM_BUDGET_MB"] = "6144";
            env["SIXSEVEN_GAME_DIR"] = @"C:\Game Files";
            string custom = MainForm.RunSettings("series-x", env);
            Check(custom.Contains("console=series-x") && custom.Contains("display=windowed")
                && custom.Contains("render_1080p=1") && custom.Contains("frame_interval_ms=25")
                && custom.Contains("dlss_requested=1") && custom.Contains("dlss_mode=quality")
                && custom.Contains("vram_limit_mib=6144") && !custom.Contains("Game Files"),
                "The summary must use the final runtime settings without including the game path.");
        }

        static void PerformanceCaptureSettings()
        {
            var store = new Store();
            var env = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            MainForm.SetFrameCapture(store, env, "test", "Core i7-9700K", 31.92, 26100);
            Check(env.Count == 0, "Performance capture defaults to off.");
            store.Set("frame_csv", "on");
            MainForm.SetFrameCapture(store, env, "test", "Core i7-9700K", 31.92, 26100);
            Check(env["SIXSEVEN_BENCH_CSV"].EndsWith("frames-test.csv") &&
                env["SIXSEVEN_BENCH_CPU_MODEL"] == "Core i7-9700K" && env["SIXSEVEN_BENCH_RAM_GIB"] == "31.92" &&
                env["SIXSEVEN_BENCH_WINDOWS_BUILD"] == "26100", "An enabled capture must receive the run path and system details.");
            env["SIXSEVEN_BENCH_CSV"] = "custom.csv";
            MainForm.SetFrameCapture(store, env, "test", "", 0, 0);
            Check(env["SIXSEVEN_BENCH_CSV"] == "custom.csv", "A custom capture path must be preserved.");
        }

        static void RuntimeSettingsBridge()
        {
            var store = new Store();
            store.Set("resolution", "1080");
            store.Set("textures", "ondemand");
            store.Set("fps", "40");
            store.Set("extra", "LARP_EXPOSURE=0.5");
            var launch = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase)
            {
                { "SIXSEVEN_DISPLAY", "windowed" },
                { "SIXSEVEN_DATA_DIR", "another-profile" },
                { "SIXSEVEN_BENCH_CSV", "capture.csv" },
                { "SIXSEVEN_FSR_FRAMEGEN", "1" }
            };
            var runtime = MainForm.RuntimeEnvironment(store, launch);
            Check(runtime["LARP_LAZY_PIPELINES"] == "0", "Full pipeline warmup must remain the default.");
            Check(!runtime.ContainsKey("LARP_D3D12_DRED"), "Performance CSV must not enable DRED.");
            store.Set("dred", "on");
            Check(MainForm.RuntimeEnvironment(store, launch)["LARP_D3D12_DRED"] == "1",
                "Crash diagnostics must reach the release runtime before device creation.");
            store.Set("dred", "off");
            Check(!MainForm.RuntimeEnvironment(store, launch).ContainsKey("LARP_D3D12_DRED"),
                "Disabling crash diagnostics must remove the runtime switch.");
            store.Set("warmup", "selective");
            Check(MainForm.RuntimeEnvironment(store, launch)["LARP_LAZY_PIPELINES"] == "1",
                "Selective warmup must reach the runtime.");
            Check(runtime["LARP_CACHE_DIR"] == Settings.DefaultCacheDir, "The launcher must use the shared cache root.");
            store.Set("cache_dir", Path.GetTempPath());
            store.Set("extra", "CACHE_DIR=earlier\nLARP_CACHE_DIR=\"different cache\"");
            Check(Settings.CacheDir(store) == "different cache" &&
                MainForm.RuntimeEnvironment(store, launch)["LARP_CACHE_DIR"] == "different cache",
                "The cache field and runtime must follow a quoted override even before creation.");
            store.Set("extra", "LARP_CACHE_DIR=earlier\nCACHE_DIR=");
            Check(Settings.CacheDir(store) == "" &&
                MainForm.RuntimeEnvironment(store, launch)["LARP_CACHE_DIR"] == Settings.DefaultCacheDir,
                "Clearing the final cache override must use the default root.");
            Check(runtime["LARP_DATA_DIR"] == "another-profile", "Saves must keep the selected profile.");
            Check(runtime["LARP_RESOLUTION"] == "1920x1080" && runtime["LARP_FRAME_RATE"] == "40"
                && runtime["LARP_TEXTURE_DETAIL"] == "1 level down" && runtime["LARP_DISPLAY_MODE"] == "windowed",
                "The runtime must receive the picture settings in its native format.");
            Check(runtime["LARP_UPSCALER"] == "off", "The title keeps its upscaler when there is no usable SDK.");
            Check(runtime["LARP_BENCH_CSV"] == "capture.csv" && runtime["LARP_EXPOSURE"] == "0.5",
                "Capture and explicit runtime switches must reach the process.");
        }

        static void ShaderPreparationFollowsCache()
        {
            string root = Path.Combine(Path.GetTempPath(), "sixseven-preparation-" + Guid.NewGuid().ToString("N"));
            string first = MainForm.ShaderPreparationStamp(root, "cache_dir   : first cache");
            string second = MainForm.ShaderPreparationStamp(root, "cache_dir   : " + Path.Combine(root, "second") + Path.DirectorySeparatorChar);
            Check(first == Path.Combine(root, "first cache", "shaders", "launcher-prepared.txt")
                && second == Path.Combine(root, "second", "shaders", "launcher-prepared.txt"),
                "The stamp must follow both relative and absolute runtime cache paths.");
            Check(MainForm.ShaderPreparationStamp(root, "data_dir    : saves") == "",
                "The save path must not be used as a preparation cache.");
            try
            {
                Directory.CreateDirectory(Path.GetDirectoryName(first));
                File.WriteAllText(first, "same build");
                Check(MainForm.HasShaderPreparation(first, "same build")
                    && !MainForm.HasShaderPreparation(first, "new build")
                    && !MainForm.HasShaderPreparation(second, "same build"),
                    "A cache is reusable only with its own matching stamp.");
                string runtime = Path.Combine(root, "runtime.bin");
                File.WriteAllBytes(runtime, new byte[] { 97, 98, 99 });
                Check(MainForm.RuntimeHash(runtime) == "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
                    "The log must identify the runtime bytes by SHA-256.");
                Directory.Delete(Path.GetDirectoryName(first), true);
                Check(!MainForm.HasShaderPreparation(first, "same build"), "Clearing the shader cache must require preparation.");
            }
            finally
            {
                if (Directory.Exists(root)) Directory.Delete(root, true);
            }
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

        static void ManagedCommitWarning()
        {
            const ulong GiB = 1UL << 30;
            string[] files = { @"C:\pagefile.sys 0 0" };
            Func<string, double[]> drive = delegate { return new double[] { 4, 200 }; };
            string belowRam = MemoryCheck.ManagedWarning(files, 32 * GiB, 31 * GiB, drive);
            string atRam = MemoryCheck.ManagedWarning(files, 32 * GiB, 32 * GiB, drive);
            Check(belowRam != null && belowRam == atRam,
                "A commit limit below RAM must give the same warning as a zero page-file estimate.");
            Check(MemoryCheck.ManagedWarning(files, 32 * GiB, 52 * GiB, drive) == null,
                "A positive page-file estimate must still count toward available growth.");
            Func<string, double[]> smallDrive = delegate { return new double[] { 20, 128 }; };
            Check(MemoryCheck.ManagedWarning(files, 32 * GiB, 56 * GiB, smallDrive) == null,
                "The estimated growth cap must not trigger a warning when the current limit is already sufficient.");
            string belowThreshold = MemoryCheck.ManagedWarning(files, 32 * GiB, 50 * GiB, smallDrive);
            Check(belowThreshold != null && belowThreshold.Contains("about 50 GB"),
                "When the current limit is low, the advisory must not report less than is already available.");
        }

        static void Check(bool condition, string message)
        {
            if (!condition) throw new InvalidOperationException(message);
        }
    }
}
