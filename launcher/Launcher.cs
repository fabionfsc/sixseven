// The launcher: one window for everything a player sets before the title starts.
//
//  - asks once for the folder of the player's own copy of the title (a folder is enough: the
//    executable in it is found);
//  - settings: resolution and console profile, DLSS, frame generation, display mode, the card's
//    memory limit, texture loading, frame-rate target, priority, log, further switches;
//  - before the title starts, behind a loading screen: the title's shaders are translated (once
//    per build of the layer and set of switches) and the pipelines earlier runs asked for are
//    compiled, with the very switches of the run;
//  - starts the title, makes its window what "Display" says, and stays in the background:
//    F1 while playing opens the settings (each marked "at once" or "after restart"), with
//    "Restart the game" and "Quit the game";
//  - makes a desktop shortcut on the first start.
//
// It only starts sixseven.exe (beside it) with environment switches; nothing of the title is in
// it. Settings: %LOCALAPPDATA%\SixSeven\launcher.ini. Logs: %LOCALAPPDATA%\SixSeven\logs.
//
// Built by scripts\build-launcher.ps1 with the C# compiler of the .NET Framework that every
// Windows 10/11 has (C# 5: no newer syntax here).
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.IO;
using System.Globalization;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;
using System.Windows.Forms;
using System.Xml;
using Microsoft.Win32;

[assembly: AssemblyTitle("SixSeven launcher")]
[assembly: AssemblyProduct("SixSeven")]
[assembly: AssemblyDescription("Settings and start for the SixSeven layer")]
[assembly: AssemblyCompany("SixSeven")]
[assembly: AssemblyCopyright("GPL-3.0-or-later")]
[assembly: AssemblyVersion("0.1.0.0")]
[assembly: AssemblyFileVersion("0.1.0.40")]
[assembly: AssemblyInformationalVersion("0.1.0-preview.40")]

namespace SixSeven
{
    // The launcher reads no keys, changes no other program's window and starts no system tools: the
    // game's own window tells it of F1 and F2 (SIXSEVEN_LAUNCHER_KEYS) and takes its display mode itself
    // (SIXSEVEN_DISPLAY). Those things, done from outside the game, made antivirus programs flag it.
    static class Native
    {
        [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
        [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
        [DllImport("dxgi.dll")] public static extern int CreateDXGIFactory1([In] ref Guid iid, out IDxgiFactory1 factory);
    }

    // DXGI's list of graphics adapters (only the calls the card choice makes; the others hold their
    // places in the interfaces' tables).
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct DxgiAdapterDesc1
    {
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string Description;
        public uint VendorId, DeviceId, SubSysId, Revision;
        public UIntPtr DedicatedVideoMemory, DedicatedSystemMemory, SharedSystemMemory;
        public uint LuidLow;
        public int LuidHigh;
        public uint Flags;
    }

    [ComImport, InterfaceType(ComInterfaceType.InterfaceIsIUnknown), Guid("29038f61-3839-4626-91fd-086879011a05")]
    interface IDxgiAdapter1
    {
        void SetPrivateData(); void SetPrivateDataInterface(); void GetPrivateData(); void GetParent();
        void EnumOutputs(); void GetDesc(); void CheckInterfaceSupport();
        [PreserveSig] int GetDesc1(out DxgiAdapterDesc1 desc);
    }

    [ComImport, InterfaceType(ComInterfaceType.InterfaceIsIUnknown), Guid("770aae78-f26f-4dba-a829-253c83d1b387")]
    interface IDxgiFactory1
    {
        void SetPrivateData(); void SetPrivateDataInterface(); void GetPrivateData(); void GetParent();
        void EnumAdapters(); void MakeWindowAssociation(); void GetWindowAssociation(); void CreateSwapChain(); void CreateSoftwareAdapter();
        [PreserveSig] int EnumAdapters1(uint index, out IDxgiAdapter1 adapter);
    }

    [ComImport, Guid("00021401-0000-0000-C000-000000000046")] class ShellLinkObject { }

    [ComImport, InterfaceType(ComInterfaceType.InterfaceIsIUnknown), Guid("000214F9-0000-0000-C000-000000000046")]
    interface IShellLinkW
    {
        void GetPath([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder file, int max, IntPtr data, uint flags);
        void GetIDList(out IntPtr list);
        void SetIDList(IntPtr list);
        void GetDescription([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder name, int max);
        void SetDescription([MarshalAs(UnmanagedType.LPWStr)] string name);
        void GetWorkingDirectory([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder dir, int max);
        void SetWorkingDirectory([MarshalAs(UnmanagedType.LPWStr)] string dir);
        void GetArguments([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder args, int max);
        void SetArguments([MarshalAs(UnmanagedType.LPWStr)] string args);
        void GetHotkey(out short key);
        void SetHotkey(short key);
        void GetShowCmd(out int cmd);
        void SetShowCmd(int cmd);
        void GetIconLocation([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder path, int max, out int index);
        void SetIconLocation([MarshalAs(UnmanagedType.LPWStr)] string path, int index);
        void SetRelativePath([MarshalAs(UnmanagedType.LPWStr)] string path, uint reserved);
        void Resolve(IntPtr window, uint flags);
        void SetPath([MarshalAs(UnmanagedType.LPWStr)] string file);
    }

    // launcher.ini: key=value lines; in a value a line break is written as \n, a backslash as two.
    class Store
    {
        public static readonly string Dir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "SixSeven");
        public static readonly string LogDir = Path.Combine(Dir, "logs");
        readonly Dictionary<string, string> values = new Dictionary<string, string>();
        readonly Dictionary<string, string> defaults = new Dictionary<string, string>();
        static string File_ { get { return Path.Combine(Dir, "launcher.ini"); } }

        public static Store Load()
        {
            Store s = new Store();
            try
            {
                foreach (string line in File.ReadAllLines(File_, Encoding.UTF8))
                {
                    int eq = line.IndexOf('=');
                    if (eq > 0) s.values[line.Substring(0, eq)] = Unescape(line.Substring(eq + 1));
                }
            }
            catch (IOException) { }
            catch (UnauthorizedAccessException) { }
            return s;
        }

        // \\ is a backslash, \n a line break (a path may hold "\n" itself).
        static string Unescape(string v)
        {
            StringBuilder b = new StringBuilder(v.Length);
            for (int i = 0; i < v.Length; i++)
            {
                if (v[i] == '\\' && i + 1 < v.Length) { i++; b.Append(v[i] == 'n' ? '\n' : v[i]); }
                else b.Append(v[i]);
            }
            return b.ToString();
        }

        public string Get(string key, string otherwise)
        {
            string v;
            return values.TryGetValue(key, out v) || defaults.TryGetValue(key, out v) ? v : otherwise;
        }

        public bool Has(string key) { return values.ContainsKey(key); }

        public void SetDefault(string key, string value) { defaults[key] = value; }

        public void UseDefault(string key) { values.Remove(key); }

        public void Set(string key, string value) { values[key] = value ?? ""; }

        public void Save()
        {
            try
            {
                Directory.CreateDirectory(Dir);
                List<string> lines = new List<string>();
                foreach (KeyValuePair<string, string> p in values) lines.Add(p.Key + "=" + p.Value.Replace("\r", "").Replace("\\", "\\\\").Replace("\n", "\\n"));
                lines.Sort(StringComparer.Ordinal);
                File.WriteAllLines(File_, lines.ToArray(), new UTF8Encoding(false));
            }
            catch (IOException) { }
            catch (UnauthorizedAccessException) { }
        }
    }

    // Whether Windows can give programs the memory the game needs: RAM and page file together (the
    // commit limit). While the game runs the test PC commits about 48 GB in all (31 GB of RAM, the rest
    // in its page file); past the limit allocations fail and the title stops ("Failed to allocate ...").
    // A page file whose size Windows manages grows as needed: no warning then.
    // Windows 10's own Direct3D 12 refuses the root signatures every translated shader uses (descriptor
    // heaps indexed directly); sixseven.exe then loads Microsoft's newer runtime (the D3D12 Agility SDK)
    // from a D3D12 folder beside it (apps\sixseven\src\agility.rs). `sixseven get-d3d12` fetches it.
    static class D3d12Check
    {
        public static bool Windows10()
        {
            int build = WindowsBuild();
            return build > 0 && build < 22000;
        }

        public static int WindowsBuild()
        {
            try
            {
                using (RegistryKey k = Registry.LocalMachine.OpenSubKey(@"SOFTWARE\Microsoft\Windows NT\CurrentVersion"))
                {
                    int build;
                    return k != null && int.TryParse(Convert.ToString(k.GetValue("CurrentBuildNumber", "")), out build) ? build : 0;
                }
            }
            catch (Exception) { return 0; }
        }

        public const string Question =
            "Windows 10 needs the Direct3D 12 Agility SDK to run the game. The copy beside sixseven.exe is missing or invalid.\n\n" +
            "Download Microsoft's signed runtime from nuget.org and install it in the D3D12 folder?";
    }

    static class MemoryCheck
    {
        [StructLayout(LayoutKind.Sequential)]
        class Status
        {
            public uint Length = 64;
            public uint Load;
            public ulong TotalPhys, AvailPhys, TotalPageFile, AvailPageFile, TotalVirtual, AvailVirtual, AvailExtended;
        }

        [DllImport("kernel32.dll")] static extern bool GlobalMemoryStatusEx([In, Out] Status s);

        // RAM and page file at least, in GB.
        const double Needed = 52;

        // The PC's RAM in GB (0: not known).
        public static double RamGb()
        {
            Status s = new Status();
            return GlobalMemoryStatusEx(s) ? s.TotalPhys / 1073741824.0 : 0;
        }

        // Null when there is enough, else the warning's text.
        public static string Warning()
        {
            Status s = new Status();
            if (!GlobalMemoryStatusEx(s)) return null;
            double ram = s.TotalPhys / 1073741824.0;
            double most = MostPageFileGb();
            if (most < 0) return ManagedWarning(PagingFiles(), s.TotalPhys, s.TotalPageFile, DriveGb);
            if (ram + most >= Needed) return null;
            string file = most == 0 ? "no page file" : string.Format("a page file of at most {0:0} GB", most);
            return string.Format(
                "Windows can give programs at most {0:0} GB of memory on this PC: {1:0} GB of RAM and {2}.\n\n" +
                "While the game runs, the test PC uses about 48 GB of it. When Windows runs out, the game stops, often with \"Failed to allocate\".\n\n" +
                "Fix: Start, type \"View advanced system settings\", then Performance: Settings, Advanced, Virtual memory: Change. Tick \"Automatically manage paging file size for all drives\" (or set a maximum of at least {3:0} MB), then restart Windows.\n\n" +
                "Play anyway?",
                ram + most, ram, file, Math.Ceiling(Needed - ram) * 1024);
        }

        // For a page file whose size Windows manages: null when it can grow far enough, else the
        // warning's text. Windows grows such a file only as far as the drive's free space and its own
        // cap (three times the RAM or 4 GB, at most an eighth of the drive) let it. Issue #9: a PC with
        // 32 GB of RAM stood at a limit of 35 GB, 3.3 GB of it left, when the title stopped with
        // "Failed to allocate upload buffer" as its world loaded.
        // A drive's free space and size in GB, null when they cannot be read.
        static double[] DriveGb(string drive)
        {
            try
            {
                DriveInfo info = new DriveInfo(drive);
                return new double[] { info.AvailableFreeSpace / 1073741824.0, info.TotalSize / 1073741824.0 };
            }
            catch (Exception) { return null; }
        }

        internal static string ManagedWarning(string[] files, ulong physicalBytes, ulong commitLimitBytes, Func<string, double[]> readDrive)
        {
            if (files == null) return null;
            double ram = physicalBytes / 1073741824.0;
            // The process-visible commit limit can be lower than physical RAM.
            ulong pageFileEstimate = commitLimitBytes > physicalBytes ? commitLimitBytes - physicalBytes : 0;
            double now = pageFileEstimate / 1073741824.0;
            List<string> drives = new List<string>();
            foreach (string f in files)
            {
                string[] p = f.Trim().Split(new char[] { ' ' }, StringSplitOptions.RemoveEmptyEntries);
                if (p.Length == 0) continue;
                long min = 0, max = 0;
                bool managed = p[0].StartsWith("?") || p.Length < 3
                    || (long.TryParse(p[1], out min) && long.TryParse(p[2], out max) && min == 0 && max == 0);
                if (!managed) return null;                                  // fixed and managed together: not judged
                if (!p[0].StartsWith("?") && (p[0].Length < 2 || p[0][1] != ':')) return null;
                string drive = p[0].StartsWith("?") ? (Environment.GetEnvironmentVariable("SystemDrive") ?? "C:") : p[0].Substring(0, 2);
                if (!drives.Contains(drive.ToUpperInvariant())) drives.Add(drive.ToUpperInvariant());
            }
            if (drives.Count == 0) return null;
            double free = 0, cap = 0;
            foreach (string d in drives)
            {
                double[] gb = readDrive(d);
                if (gb == null) return null;
                free += gb[0];
                cap += Math.Min(Math.Max(3 * ram, 4), gb[1] / 8);
            }
            // A model of future growth cannot lower the current estimate.
            cap = Math.Max(cap, now);
            double reach = ram + Math.Min(now + free, cap);
            if (reach >= Needed) return null;
            string where = string.Join(", ", drives.ToArray());
            // (Space freed helps only while Windows' own cap is far enough off.)
            bool byDisk = now + free < cap && ram + cap >= Needed;
            return string.Format(
                "Windows manages the page file's size, but it can grow only so far: Windows can give programs at most about {0:0} GB of memory on this PC ({1:0} GB of RAM, a page file of {2:0} GB now on {3}, {4}).\n\n" +
                "While the game runs, the test PC uses about 48 GB of it. When Windows runs out, the game stops, often with \"Failed to allocate\".\n\n" +
                "Fix: {5}, then restart Windows.\n\n" +
                "Play anyway?",
                reach, ram, now, where,
                byDisk ? string.Format("{0:0} GB free there", free) : string.Format("Windows grows it to at most {0:0} GB there", cap),
                byDisk
                    ? string.Format("free at least {0:0} GB on {1}, or put the page file on a drive with more free space (Start, type \"View advanced system settings\", then Performance: Settings, Advanced, Virtual memory: Change)", Math.Ceiling(Needed - reach), where)
                    : string.Format("set a page file of a fixed size instead (Start, type \"View advanced system settings\", then Performance: Settings, Advanced, Virtual memory: Change; untick \"Automatically manage\", choose \"Custom size\" with a maximum of at least {0:0} MB)", Math.Ceiling(Needed - ram) * 1024));
        }

        // The registry's page file entries ("path min max" in MB), null when they cannot be read.
        static string[] PagingFiles()
        {
            try
            {
                using (RegistryKey k = Registry.LocalMachine.OpenSubKey(@"SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management"))
                {
                    return k == null ? null : k.GetValue("PagingFiles") as string[];
                }
            }
            catch (Exception) { return null; }
        }

        // The most the page files may grow to, in GB: -1 when Windows manages a size (it grows as
        // needed, ManagedWarning) or the setting cannot be read.
        static double MostPageFileGb()
        {
            string[] files = PagingFiles();
            if (files == null) return -1;
            double sum = 0;
            foreach (string f in files)
            {
                string[] p = f.Trim().Split(new char[] { ' ' }, StringSplitOptions.RemoveEmptyEntries);
                if (p.Length == 0) continue;
                if (p[0].StartsWith("?") || p.Length < 3) return -1;    // managed by Windows
                long min, max;
                if (!long.TryParse(p[1], out min) || !long.TryParse(p[2], out max)) return -1;
                if (min == 0 && max == 0) return -1;                    // "System managed size"
                sum += max / 1024.0;
            }
            return sum;                                                 // 0: no page file
        }
    }

    // Match the runtime's DXGI selection rule and use vendor IDs for feature defaults.
    class Card
    {
        public string Name = "";
        public double Gb;
        public uint VendorId;
        public bool Detected { get { return Name.Length > 0; } }
        public string Description { get { return Detected ? string.Format("{0}, {1:0.#} GB dedicated", Name, Gb) : "not found"; } }
        public bool Nvidia { get { return VendorId == 0x10de || VendorId == 0 && Name.IndexOf("NVIDIA", StringComparison.OrdinalIgnoreCase) >= 0; } }
        public int GeForceRtxSeries
        {
            get
            {
                if (!Nvidia) return 0;
                Match match = Regex.Match(Name, @"\bGeForce\s+RTX\s*(20|30|40|50)\d{2}\b", RegexOptions.IgnoreCase | RegexOptions.CultureInvariant);
                return match.Success ? int.Parse(match.Groups[1].Value, CultureInfo.InvariantCulture) : 0;
            }
        }
        public bool Rtx50 { get { return GeForceRtxSeries == 50; } }
        public bool DlssFrameGeneration { get { return GeForceRtxSeries >= 40; } }
        public bool Rtx { get { return Nvidia && Regex.IsMatch(Name, @"\bRTX\b", RegexOptions.IgnoreCase | RegexOptions.CultureInvariant); } }
        public bool Amd { get { return VendorId == 0x1002 || VendorId == 0x1022 || VendorId == 0 &&
            (Name.IndexOf("AMD", StringComparison.OrdinalIgnoreCase) >= 0 || Name.IndexOf("Radeon", StringComparison.OrdinalIgnoreCase) >= 0); } }

        public static Card Detect(Store store)
        {
            string named;
            Settings.Switches(store).TryGetValue("SIXSEVEN_ADAPTER", out named);
            named = named ?? "";
            Card best = new Card();
            try
            {
                Guid iid = typeof(IDxgiFactory1).GUID;
                IDxgiFactory1 factory;
                if (Native.CreateDXGIFactory1(ref iid, out factory) == 0 && factory != null)
                {
                    try
                    {
                        ulong most = 0;
                        for (uint i = 0; ; i++)
                        {
                            IDxgiAdapter1 adapter;
                            if (factory.EnumAdapters1(i, out adapter) != 0 || adapter == null) break;
                            DxgiAdapterDesc1 desc;
                            int hr;
                            try { hr = adapter.GetDesc1(out desc); }
                            finally { Marshal.ReleaseComObject(adapter); }
                            if (hr != 0 || (desc.Flags & 2) != 0) continue;
                            ulong own = desc.DedicatedVideoMemory.ToUInt64();
                            string name = (desc.Description ?? "").Trim();
                            bool match = named.Length > 0 && name.IndexOf(named, StringComparison.OrdinalIgnoreCase) >= 0;
                            if (match || best.Name.Length == 0 || own > most)
                            {
                                best = new Card { Name = name, Gb = own / 1073741824.0, VendorId = desc.VendorId };
                                most = own;
                            }
                            if (match) break;
                        }
                    }
                    finally { Marshal.ReleaseComObject(factory); }
                }
            }
            catch (Exception) { }
            return best.Name.Length == 0 ? FromRegistry() : best;
        }

        // The registry provides an estimate when DXGI cannot enumerate the card.
        static Card FromRegistry()
        {
            Card best = new Card();
            try
            {
                using (RegistryKey cls = Registry.LocalMachine.OpenSubKey(@"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}"))
                {
                    if (cls == null) return best;
                    foreach (string sub in cls.GetSubKeyNames())
                    {
                        try
                        {
                            using (RegistryKey k = cls.OpenSubKey(sub))
                            {
                                if (k == null) continue;
                                object size = k.GetValue("HardwareInformation.qwMemorySize");
                                object name = k.GetValue("DriverDesc");
                                if (size == null || name == null) continue;
                                double gb = Convert.ToInt64(size) / 1073741824.0;
                                if (gb > best.Gb) { best.Gb = gb; best.Name = name.ToString(); }
                            }
                        }
                        catch (Exception) { }   // subkeys this user may not open
                    }
                }
            }
            catch (Exception) { }
            return best;
        }
    }

    class Opt
    {
        public string Key, Label, Otherwise, Hint;
        public string[] Values, Names;
        public bool Live;   // takes effect at once, in a running game
        public Opt(string key, string label, bool live, string otherwise, string[] values, string[] names, string hint)
        {
            Key = key; Label = label; Live = live; Otherwise = otherwise; Values = values; Names = names; Hint = hint;
        }
    }

    static class Settings
    {
        internal const string FrameCsvDefault = "off";

        public static Opt[] Options(Card card)
        {
            return new Opt[] {
                new Opt("resolution", "Resolution", false, "1440",
                    new string[] { "1080", "1440", "4k" },
                    new string[] { "1080p class: Series S profile (lightest)", "1440p: Series X profile", "4K: Series X profile" },
                    "Sets the console profile and output size. The 1080p option uses less graphics memory. In the 4K profile, the default internal resolution is 1440p and DLSS can change it."),
                new Opt("dlss", "DLSS", false, "balanced",
                    new string[] { "off", "dlaa", "quality", "balanced", "performance" },
                    new string[] { "Off (the title's own upscaling)", "DLAA (scene at full size)", "Quality (scene at 67%)", "Balanced (scene at 58%)", "Performance (scene at 50%)" },
                    "NVIDIA RTX cards, both profiles (on Series S it takes the place of the title's own upscaling to 1080p). Needs the folder of NVIDIA's Streamline SDK (set above; NVIDIA's licence does not let it be shipped here). A smaller scene is less work for the card; where the processor is the limit it changes nothing."),
                new Opt("framegen", "Frame Generation", false, "0",
                    card.Rtx50 ? new string[] { "0", "1", "3", "4", "fsr", "lossless" }
                        : card.DlssFrameGeneration ? new string[] { "0", "1", "fsr", "lossless" } : new string[] { "0", "fsr", "lossless" },
                    card.Rtx50
                        ? new string[] { "Off", "NVIDIA DLSS — 2×", "NVIDIA DLSS Multi Frame Generation — 3×", "NVIDIA DLSS Multi Frame Generation — 4×", "AMD FSR 3 — 2×", "Lossless Scaling (external app)" }
                        : card.DlssFrameGeneration ? new string[] { "Off", "NVIDIA DLSS — 2×", "AMD FSR 3 — 2×", "Lossless Scaling (external app)" }
                        : new string[] { "Off", "AMD FSR 3 — 2×", "Lossless Scaling (external app)" },
                    ""),
                new Opt("display", "Display", false, "fullscreen",
                    new string[] { "fullscreen", "borderless", "windowed" },
                    new string[] { "Fullscreen (borderless, fills the monitor)", "Borderless window", "Window with a title bar (shows fps)" },
                    "How the game's window is shown (the game sets it when it starts). Exclusive fullscreen is not available."),
                new Opt("vram", "VRAM limit", false, "auto",
                    new string[] { "auto", "6", "8", "10", "12", "16", "20", "24" },
                    new string[] { "Auto (Windows budget; " + card.Description + ")", "6 GB", "8 GB", "10 GB", "12 GB", "16 GB", "20 GB", "24 GB" },
                    "Auto follows the budget reported by Windows. A lower limit leaves more headroom for other programs."),
                new Opt("textures", "Texture detail", false, "auto",
                    new string[] { "auto", "sharp", "ondemand" },
                    new string[] { "Auto (full detail)", "Full detail", "One mip level lower" },
                    "Lower texture detail reduces VRAM use and can make some surfaces look softer."),
                new Opt("fps", "Render FPS target", false, "title",
                    new string[] { "title", "40", "60" },
                    new string[] { "30 fps (title default)", "40 fps (experimental)", "60 fps (experimental)" },
                    "Actual rendered FPS varies by scene and hardware. Frame Generation adds interpolated frames to the output."),
                new Opt("warmup", "Pipeline warmup", false, "full",
                    new string[] { "full", "selective" },
                    new string[] { "Full (default)", "Selective (experimental)" },
                    "Selective prepares compute pipelines and previous draws. New effects may pause briefly on first use."),
                new Opt("profile", "Profile", false, "1",
                    new string[] { "1", "2", "3", "4" },
                    new string[] { "Profile 1 (the saves so far)", "Profile 2", "Profile 3", "Profile 4" },
                    "Separate players on one PC: each profile has its own saves and game settings (a data folder of its own under %LOCALAPPDATA%\\SixSeven), and its own name in the game (Player, Player 2, ...). Profile 1 uses the default save folder."),
                new Opt("priority", "Process priority", true, "normal",
                    new string[] { "normal", "above", "high" },
                    new string[] { "Normal", "Above normal", "High" },
                    "The priority Windows gives the game's process. Changes at once. Higher can steady frame times when other programs are busy."),
                new Opt("build", "Layer build", false, "release",
                    new string[] { "release", "diag" },
                    new string[] { "Release", "Diagnostics (slower; F2 saves the frame)" },
                    "Diagnostics: for finding faults. Needs sixseven-diag.exe beside the launcher (built from the source with the diagnostics feature; not in the release). While playing, F2 saves the frame being drawn, with everything needed to look at it later, under %LOCALAPPDATA%\\SixSeven\\captures (several GB each)."),
                new Opt("frame_csv", "Performance CSV", false, FrameCsvDefault,
                    new string[] { "off", "on" },
                    new string[] { "Off", "Record to Logs" },
                    "Records frame timing, hardware models and draw counts. A companion CSV records process CPU use, RAM and VRAM. Generated frames are not counted."),
                new Opt("dred", "GPU crash diagnostics", false, "off",
                    new string[] { "off", "on" },
                    new string[] { "Off", "Record DRED" },
                    "Enable before reproducing a GPU crash. Direct3D 12 can record command progress and page faults in the runtime log. May slow rendering. Turn off for benchmarks."),
                new Opt("log", "Log", false, "full",
                    new string[] { "full", "warn" },
                    new string[] { "Full (for bug reports)", "Warnings only" },
                    "What a run writes to its log file (about 50 MB an hour when full; the last 8 logs are kept)."),
            };
        }

        // The switch set tested on an RTX 4070 SUPER (see scripts\play-sixseven.ps1 for what each is).
        static readonly string[] Base = {
            "SIXSEVEN_THIN=1", "SIXSEVEN_JOIN_PARTS=8", "SIXSEVEN_RELAY=2", "SIXSEVEN_RELAY_COPY=1", "SIXSEVEN_WIDE_BACK=1",
            "SIXSEVEN_CARD_REHASH_RUNS=1", "SIXSEVEN_JOIN_COPIES=1", "SIXSEVEN_CARD_STEPS=2", "SIXSEVEN_CARD_AWAKE=1",
            "SIXSEVEN_CARD_BUFFERS_MIN_KB=64", "SIXSEVEN_INDIRECT_WINDOW=1", "SIXSEVEN_INDIRECT_BATCH=2", "SIXSEVEN_UPLOAD_AHEAD=1",
            "SIXSEVEN_SHOW_AFTER=1", "SIXSEVEN_MAP_THREADS=1", "SIXSEVEN_WC_NO_BACK=1", "SIXSEVEN_WC_NO_BACK_MIN_KB=1024",
            "SIXSEVEN_SOFT_VIEWS=copies", "SIXSEVEN_TEXTURE_POOL=1", "SIXSEVEN_RIPE_BLOCKS=0", "SIXSEVEN_TEXTURE_NO_WAIT=1",
            "SIXSEVEN_TEXTURE_CATCHUP=0", "SIXSEVEN_TEXTURE_STAGE_MS=16", "SIXSEVEN_LEVELS_ON_DEMAND=0", "SIXSEVEN_PRELUDE_UPLOADS=1",
            "SIXSEVEN_SHOW_NEW_LATER=1", "SIXSEVEN_POOL_SMALL=0", "SIXSEVEN_TABLED_REREAD=1", "SIXSEVEN_QUEUE_HOST_TEXTURES=0",
            // A frame's texture passes within 8 ms together; helpers woken at each submission's start (PR #13).
            "SIXSEVEN_TEXSPK_PASS_MS=8", "SIXSEVEN_PASSES_HOT=1",
            // Submissions prepared while the one before is sent, the write watch asked beside the first steps,
            // card steps' slots on the sender (v0.8.2; measured with DLSS Balanced and 60 fps on an RTX 4070 SUPER).
            "SIXSEVEN_SUBMIT_SPLIT=1", "SIXSEVEN_ASK_FIRST=1", "SIXSEVEN_OFF_LINE=1",
            // Write faults open guarded blocks without the guards' lock (issue #8): the title's threads
            // waited 13-17 ms a frame for it; frame time 2-3 % lower (runs mem5/mem6).
            "SIXSEVEN_FAULT_UNLOCKED=1",
            // Stores of the title's into guarded memory done beside the guard, and blocks written again and again
            // left open for 50 ms (session opt1, 2026-11-28, 34 A/B phases: waits for the guards 8.7 -> 2.5 ms a
            // frame, changes of protection 14.3 -> 8.7 ms; on in every short launch after it, no fault seen).
            "SIXSEVEN_STORE_BESIDE=1", "SIXSEVEN_GUARD_HOT=50",
            "SIXSEVEN_HEAP_SYNC_FIRST=1", "SIXSEVEN_SYNC_IN_PLACE=1", "SIXSEVEN_SPANS_QUICK=1", "SIXSEVEN_SYNC_FINE=1",
            "SIXSEVEN_HEAP_SYNC_AT_SUBMIT=1", "SIXSEVEN_HELPER_PRIORITY=1", "SIXSEVEN_AMBIENT=0.8", "SIXSEVEN_AMBIENT_AIR=1.5",
            "SIXSEVEN_AMBIENT_SPECULAR=1", "SIXSEVEN_EARLY_DEPTH=1", "SIXSEVEN_LEAVE_OUT=02384a60fda6f2d0,731a39171b568298",
            "SIXSEVEN_PIPELINE_BOOK=1",
        };

        public static bool SeriesS(Store s) { return s.Get("resolution", "1440") == "1080"; }

        public static readonly string CaptureDir = Path.Combine(Store.Dir, "captures");

        public static bool DiagThere() { return File.Exists(Path.Combine(Path.GetDirectoryName(Application.ExecutablePath), "sixseven-diag.exe")); }

        public static bool Diag(Store s) { return s.Get("build", "release") == "diag" && DiagThere(); }

        public static string StreamlineDir(Store s)
        {
            string dir = s.Get("streamline_dir", "");
            return dir.Length > 0 && File.Exists(Path.Combine(dir, "sl.interposer.dll")) ? dir : "";
        }

        // Where the layer keeps its caches unless told otherwise (sixseven-core's default).
        public static readonly string DefaultCacheDir = Path.Combine(Store.Dir, "cache");

        // An explicit runtime override may point to a folder the runtime will create.
        public static string CacheDir(Store s)
        {
            string selected;
            if (Switches(s).TryGetValue("SIXSEVEN_CACHE_DIR", out selected))
                return selected.Trim().Trim(new[] { '"' }).Trim();
            string dir = s.Get("cache_dir", "");
            return dir.Length > 0 && Directory.Exists(dir) ? dir : "";
        }

        public static string RuntimeCacheDir(Store store)
        {
            string root = CacheDir(store);
            return root.Length == 0 ? DefaultCacheDir : root;
        }

        public static string FidelityFxDir(Store s)
        {
            var switches = Switches(s);
            string dir;
            if (!switches.TryGetValue("SIXSEVEN_FSR_PATH", out dir) &&
                !switches.TryGetValue("SIXSEVEN_FIDELITYFX_DIR", out dir))
                dir = s.Get("fidelityfx_dir", "");
            dir = dir.Trim().Trim(new[] { '"' }).Trim();
            return dir.Length > 0 ? dir : Path.Combine(Path.GetDirectoryName(Application.ExecutablePath), "fidelityfx");
        }

        // Inspect headers only. The runtime verifies signatures before loading any library.
        static bool X64Dll(string path)
        {
            using (var reader = new BinaryReader(File.OpenRead(path)))
            {
                Stream file = reader.BaseStream;
                if (file.Length < 64 || reader.ReadUInt16() != 0x5a4d) return false;
                file.Position = 60;
                long pe = reader.ReadUInt32();
                if (pe < 64 || pe > file.Length - 26) return false;
                file.Position = pe;
                if (reader.ReadUInt32() != 0x4550 || reader.ReadUInt16() != 0x8664) return false;
                int sections = reader.ReadUInt16();
                file.Position = pe + 20;
                int optional = reader.ReadUInt16();
                return sections > 0 && optional >= 112 && pe + 24 + optional + sections * 40 <= file.Length &&
                    (reader.ReadUInt16() & 0x2000) != 0 && reader.ReadUInt16() == 0x20b;
            }
        }

        public static string FidelityFxProblem(string dir, bool dlss)
        {
            try
            {
                foreach (string effect in new[] { "loader", "framegeneration", "upscaler" })
                {
                    string name = "amd_fidelityfx_" + effect + "_dx12.dll";
                    string path = Path.Combine(dir, name);
                    if (!File.Exists(path))
                    {
                        if (effect != "upscaler") return "FidelityFX files missing";
                        if (!dlss) return "Missing " + name;
                        continue;
                    }
                    // The runtime loads every effect beside the loader, even with DLSS.
                    if (!X64Dll(path)) return "Invalid x64 FidelityFX " + effect + " DLL";
                }
                return null;
            }
            catch (ArgumentException) { return "Invalid FidelityFX folder"; }
            catch (NotSupportedException) { return "Invalid FidelityFX folder"; }
            catch (IOException) { return "Cannot read FidelityFX files"; }
            catch (UnauthorizedAccessException) { return "Cannot read FidelityFX files"; }
        }

        public static bool DlssUsable(Store s, Card card)
        {
            return card.Rtx && StreamlineDir(s).Length > 0;
        }

        public static Dictionary<string, string> Environment_(Store s, Card card)
        {
            Dictionary<string, string> env = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            foreach (string kv in Base) { int eq = kv.IndexOf('='); env[kv.Substring(0, eq)] = kv.Substring(eq + 1); }
            string res = s.Get("resolution", "1440");
            if (res == "1440") env["SIXSEVEN_NATIVE_1440P"] = "1";
            string dlss = s.Get("dlss", "balanced");
            if (dlss != "off" && DlssUsable(s, card))
            {
                env["SIXSEVEN_DLSS"] = "1";
                env["SIXSEVEN_DLSS_MODE"] = dlss;
                env["SIXSEVEN_STREAMLINE_DIR"] = StreamlineDir(s);
                string fg = s.Get("framegen", "0");
                if ((fg == "1" && card.DlssFrameGeneration) || (card.Rtx50 && (fg == "3" || fg == "4")))
                {
                    env["SIXSEVEN_FRAMEGEN"] = "1";
                    // 3x and 4x: Multi Frame Generation, RTX 50 only (the layer asks no more than the card can).
                    if (fg != "1" && card.Rtx50) env["SIXSEVEN_FRAMEGEN_FRAMES"] = fg;
                }
            }
            double limit;
            if (double.TryParse(s.Get("vram", "auto"), out limit)) env["SIXSEVEN_VRAM_BUDGET_MB"] = ((int)(limit * 1024)).ToString();
            string textures = s.Get("textures", "auto");
            // (auto was "on demand under 11 GB" until 2026-11-28: on a 6 GB card it left the opening's textures and
            // models missing, ~19,600 waiting; off, as the layer's default, they load)
            if (textures == "ondemand") env["SIXSEVEN_LEVELS_ON_DEMAND"] = "1";
            env["SIXSEVEN_DISPLAY"] = s.Get("display", "fullscreen");
            // Lossless Scaling (an app the player starts): DLSS Frame Generation off (the DLSS block above sets it only
            // for 1, 3 and 4), borderless full screen, and frames shown at the next refresh, so its capture of the
            // window gets whole frames.
            // AMD FSR 3 frame generation (the layer checks AMD's signatures; without the files it stays off and says so).
            if (s.Get("framegen", "0") == "fsr")
            {
                env["SIXSEVEN_FSR_FRAMEGEN"] = "1";
                string sdk = s.Get("fidelityfx_dir", "");
                if (sdk.Length > 0) env["SIXSEVEN_FIDELITYFX_DIR"] = sdk;
                // Generation kept inside the picture, the letterbox and binocular bars cleared (VIctory-NVIDIA 12e9a1c9).
                env["SIXSEVEN_FG_RECT"] = "auto";
                env["SIXSEVEN_FG_BARS_CLEAR"] = "1";
            }
            if (s.Get("framegen", "0") == "lossless")
            {
                // As in the one Lossless Scaling session that did not freeze the development PC (2026-11-30): a window
                // (the app scales it), our helper threads at normal priority, frames at the next refresh, and 2.5 GB of
                // the card left to the app when the card's memory is set to automatic.
                env["SIXSEVEN_DISPLAY"] = "windowed";
                env["SIXSEVEN_TEARING"] = "0";
                env["SIXSEVEN_HELPER_PRIORITY"] = "0";
                if (!env.ContainsKey("SIXSEVEN_VRAM_BUDGET_MB") && card.Gb > 4) env["SIXSEVEN_VRAM_BUDGET_MB"] = ((int)((card.Gb - 2.5) * 1024)).ToString();
            }
            env["SIXSEVEN_LAUNCHER_KEYS"] = "1";
            string cache = CacheDir(s);
            if (cache.Length > 0) env["SIXSEVEN_CACHE_DIR"] = cache;
            string fps = s.Get("fps", "title");
            if (fps == "40") env["SIXSEVEN_FRAME_INTERVAL_MS"] = "25";
            else if (fps == "60") env["SIXSEVEN_FRAME_INTERVAL_MS"] = "16.667";
            // Profiles 2-4: saves and settings in a data folder of their own (issue #11).
            string profile = s.Get("profile", "1");
            if (profile == "2" || profile == "3" || profile == "4")
            {
                env["SIXSEVEN_DATA_DIR"] = Path.Combine(Store.Dir, "data-profile" + profile);
                env["SIXSEVEN_GAMERTAG"] = "Player " + profile;
            }
            if (s.Get("log", "full") == "warn") env["SIXSEVEN_LOG"] = "warn";
            if (Diag(s)) env["SIXSEVEN_RECORD"] = CaptureDir;
            foreach (KeyValuePair<string, string> option in Switches(s)) env[option.Key] = option.Value;
            return env;
        }

        internal static Dictionary<string, string> Switches(Store store)
        {
            var env = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            string adapter = (Environment.GetEnvironmentVariable("SIXSEVEN_ADAPTER") ?? "").Trim();
            if (adapter.Length > 0) env["SIXSEVEN_ADAPTER"] = adapter;
            foreach (string raw in store.Get("extra", "").Split(new[] { '\n' }))
            {
                string line = raw.Trim();
                int eq = line.IndexOf('=');
                if (eq <= 0 || line.StartsWith("#")) continue;
                string name = line.Substring(0, eq).Trim();
                // Resolve launcher-visible aliases in input order, before hardware detection.
                if (name.Equals("LARP_ADAPTER", StringComparison.OrdinalIgnoreCase) ||
                    name.Equals("LARP_CACHE_DIR", StringComparison.OrdinalIgnoreCase) ||
                    name.Equals("LARP_FSR_PATH", StringComparison.OrdinalIgnoreCase))
                    name = name.Substring(5);
                if (!name.StartsWith("SIXSEVEN_", StringComparison.OrdinalIgnoreCase)) name = "SIXSEVEN_" + name;
                env[name.ToUpperInvariant()] = line.Substring(eq + 1).Trim();
            }
            return env;
        }

        // The title's executable in a folder (or one folder below it); null: none or several.
        public static string FindExecutable(string folder, out string missingExecutable)
        {
            missingExecutable = null;
            try
            {
                string found = OneExecutable(folder, out missingExecutable);
                if (found != null || missingExecutable != null) return found;
                foreach (string sub in Directory.GetDirectories(folder))
                {
                    string missing;
                    found = OneExecutable(sub, out missing);
                    if (found != null)
                    {
                        missingExecutable = null;
                        return found;
                    }
                    if (missingExecutable == null) missingExecutable = missing;
                }
            }
            catch (IOException) { }
            catch (UnauthorizedAccessException) { }
            return null;
        }

        static string ManifestExecutable(string folder)
        {
            string path = Path.Combine(folder, "appxmanifest.xml");
            if (!File.Exists(path)) return null;
            try
            {
                var settings = new XmlReaderSettings { DtdProcessing = DtdProcessing.Prohibit, XmlResolver = null, MaxCharactersInDocument = 1024 * 1024 };
                using (XmlReader xml = XmlReader.Create(path, settings))
                {
                    string expected = null;
                    while (xml.Read())
                    {
                        if (xml.NodeType != XmlNodeType.Element || xml.LocalName != "Application") continue;
                        string exe = xml.GetAttribute("Executable");
                        if (String.IsNullOrEmpty(exe) || !exe.EndsWith(".exe", StringComparison.OrdinalIgnoreCase)
                            || exe.IndexOfAny(Path.GetInvalidFileNameChars()) >= 0 || exe.IndexOfAny(new[] { '/', '\\', ':' }) >= 0) continue;
                        if (expected != null && !String.Equals(expected, exe, StringComparison.OrdinalIgnoreCase)) return null;
                        expected = exe;
                    }
                    return expected;
                }
            }
            catch (XmlException) { }
            catch (IOException) { }
            catch (UnauthorizedAccessException) { }
            return null;
        }

        static string OneExecutable(string folder, out string missingExecutable)
        {
            missingExecutable = null;
            string expected = ManifestExecutable(folder);
            if (expected != null)
            {
                string path = Path.Combine(folder, expected);
                if (File.Exists(path)) return path;
                missingExecutable = path;
                return null;
            }
            string[] exes;
            try { exes = Directory.GetFiles(folder, "*.exe"); }
            catch (IOException) { return null; }
            catch (UnauthorizedAccessException) { return null; }
            if (exes.Length == 1) return exes[0];
            string game = null;
            int games = 0;
            foreach (string e in exes)
                if (Path.GetFileName(e).StartsWith("game", StringComparison.OrdinalIgnoreCase)) { game = e; games++; }
            return games == 1 ? game : null;
        }
    }

    // Starting settings based on the detected adapter, memory and display.
    static class Recommended
    {
        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        struct DevMode
        {
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string DeviceName;
            public short SpecVersion, DriverVersion, Size, DriverExtra;
            public int Fields, PositionX, PositionY, DisplayOrientation, DisplayFixedOutput;
            public short Color, Duplex, YResolution, TTOption, Collate;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string FormName;
            public short LogPixels;
            public int BitsPerPel, PelsWidth, PelsHeight, DisplayFlags, DisplayFrequency;
            public int ICMMethod, ICMIntent, MediaType, DitherType, Reserved1, Reserved2, PanningWidth, PanningHeight;
        }

        [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern bool EnumDisplaySettingsW(string device, int mode, ref DevMode dm);

        // The primary monitor's mode in real pixels (whatever Windows' scaling is) and its refresh rate; zeros: not known.
        public static void Monitor(out int width, out int height, out int hz)
        {
            width = height = hz = 0;
            try
            {
                DevMode dm = new DevMode();
                dm.Size = (short)Marshal.SizeOf(typeof(DevMode));
                if (EnumDisplaySettingsW(null, -1, ref dm)) { width = dm.PelsWidth; height = dm.PelsHeight; hz = dm.DisplayFrequency; }
            }
            catch (Exception) { }
        }

        // What was found, the values to set (list key, value) in the lists' order, and what the user should know.
        public static List<KeyValuePair<string, string>> For(Store store, Card card, out string found, List<string> notes)
        {
            int width, height, hz;
            Monitor(out width, out height, out hz);
            return For(store, card, width, height, hz, MemoryCheck.RamGb(), Environment.ProcessorCount, out found, notes);
        }

        internal static List<KeyValuePair<string, string>> For(Store store, Card card, int width, int height, int hz,
            double ram, int threads, out string found, List<string> notes)
        {
            found = string.Format("Graphics card: {0}\nMonitor: {1}\nRAM: {2}\nProcessor: {3}, {4} logical processors",
                card.Description,
                width > 0 ? string.Format("{0} x {1}{2}", width, height, hz > 1 ? ", " + hz + " Hz" : "") : "not found",
                // (Windows reports a little less than is installed: 31.2 of 32 GB.)
                ram > 0 ? string.Format("{0:0} GB", Math.Ceiling(ram)) : "not found",
                MainForm.ProcessorName(), threads);
            List<KeyValuePair<string, string>> picks = new List<KeyValuePair<string, string>>();
            // Choose a starting profile from the memory capacity and display.
            string res = "1080";
            if (!card.Detected) notes.Add("Graphics adapter unavailable. Automatic mode uses the Series S profile.");
            else if (ram > 0 && ram < 30)
            {
                res = "1080";
                notes.Add("The Series S profile reduces memory pressure on PCs with less than 30 GB of usable RAM.");
            }
            else if (card.Gb < 10 || threads <= 8 || (height > 0 && height < 1440))
            {
                res = "1080";
                notes.Add("The Series S profile targets limited VRAM, lower CPU thread counts or a 1080p display.");
            }
            else if (card.Gb >= 15.5 && ram >= 30 && threads >= 12 && height >= 2160)
            {
                res = "4k";
                notes.Add("4K output matches the monitor.");
            }
            else
            {
                res = "1440";
                if (height >= 2160) notes.Add("The 1440p profile leaves more headroom on this PC.");
            }
            picks.Add(new KeyValuePair<string, string>("resolution", res));
            if (card.Rtx && !Settings.DlssUsable(store, card))
                notes.Add("Choose a Streamline folder to make DLSS available.");
            picks.Add(new KeyValuePair<string, string>("dlss", DlssDefault(store, card, res)));
            picks.Add(new KeyValuePair<string, string>("framegen", "0"));
            picks.Add(new KeyValuePair<string, string>("fps", "title"));
            picks.Add(new KeyValuePair<string, string>("vram", "auto"));
            picks.Add(new KeyValuePair<string, string>("textures", "auto"));
            if (card.Amd) notes.Add("The title uses its own FidelityFX upscaling on AMD.");
            return picks;
        }

        internal static string DlssDefault(Store store, Card card, string resolution)
        {
            if (!Settings.DlssUsable(store, card)) return "off";
            return resolution == "4k" || (resolution == "1080" && card.Gb < 8) ? "balanced" : "quality";
        }

        internal static void ApplyDefaults(Store store, IEnumerable<KeyValuePair<string, string>> picks)
        {
            foreach (KeyValuePair<string, string> pick in picks) store.SetDefault(pick.Key, pick.Value);
        }

        public static void RefreshDefaults(Store store, Card card)
        {
            string found;
            ApplyDefaults(store, For(store, card, out found, new List<string>()));
            RefreshDlssDefault(store, card);
        }

        internal static void RefreshDlssDefault(Store store, Card card)
        {
            string mode = DlssDefault(store, card, store.Get("resolution", "1080"));
            string generation = store.Get("framegen", "0");
            if (mode == "quality" && (generation == "fsr" || generation == "lossless")) mode = "balanced";
            store.SetDefault("dlss", mode);
        }

        public static bool Ask(IWin32Window owner, Store store, Card card)
        {
            string found;
            List<string> notes = new List<string>();
            List<KeyValuePair<string, string>> picks = For(store, card, out found, notes);
            Opt[] options = Settings.Options(card);
            StringBuilder text = new StringBuilder();
            text.Append("Found on this PC\n").Append(found).Append("\n\nRecommended\n");
            int overrides = 0;
            foreach (KeyValuePair<string, string> pick in picks)
            {
                Opt o = Array.Find(options, delegate(Opt x) { return x.Key == pick.Key; });
                if (o == null) continue;
                int to = Array.IndexOf(o.Values, pick.Value), from = Array.IndexOf(o.Values, store.Get(o.Key, o.Otherwise));
                if (to < 0) continue;
                text.Append(o.Label).Append(": ").Append(o.Names[to]);
                if (store.Has(o.Key)) overrides++;
                if (from != to) text.Append("   (now: ").Append(from < 0 ? "?" : o.Names[from]).Append(")");
                text.Append("\n");
            }
            if (notes.Count > 0)
            {
                text.Append("\nNotes\n");
                foreach (string note in notes) text.Append("- ").Append(note).Append("\n");
            }
            if (overrides == 0)
            {
                MessageBox.Show(owner, text + "\nAutomatic settings are active.", "Automatic profile", MessageBoxButtons.OK, MessageBoxIcon.Information);
                return false;
            }
            if (MessageBox.Show(owner, text + "\nRestore automatic settings for these options?",
                    "Automatic profile", MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes)
                return false;
            foreach (KeyValuePair<string, string> pick in picks) store.UseDefault(pick.Key);
            ApplyDefaults(store, picks);
            store.Save();
            return true;
        }
    }

    // Display scaling (issue #38). The forms are laid out by hand in pixels of a 96-DPI screen, while their
    // fonts, given in points, grow with the display's scaling; at 150 % the text no longer fitted its places.
    // Each form's finished layout is scaled once by the display's DPI before it is shown (WinForms' own
    // automatic scaling is off, so nothing is scaled twice). FOXHOUND_TEST_DPI=<dpi> lays the windows out as
    // at that DPI on any screen (fonts made bigger to match), to check them without changing Windows.
    static class Scaling
    {
        static readonly float screen = ScreenDpi();
        public static readonly float Dpi = TestDpi() > 0 ? TestDpi() : screen;

        static float ScreenDpi()
        {
            try { using (Graphics g = Graphics.FromHwnd(IntPtr.Zero)) return g.DpiX > 0 ? g.DpiX : 96f; }
            catch (Exception) { return 96f; }
        }

        static float TestDpi()
        {
            float v;
            string t = Environment.GetEnvironmentVariable("FOXHOUND_TEST_DPI");
            return t != null && float.TryParse(t, NumberStyles.Float, CultureInfo.InvariantCulture, out v) && v >= 72f && v <= 480f ? v : 0f;
        }

        // A font of `points` as it looks at Dpi (the screen's own unless testing).
        public static Font Font(string name, float points)
        {
            return new Font(name, points * Dpi / screen);
        }

        public static void Fit(Form f)
        {
            float k = Dpi / 96f;
            Point at = f.Location;
            Rectangle work = (f.Owner == null ? Screen.FromRectangle(f.Bounds) : Screen.FromControl(f.Owner)).WorkingArea;
            if (Math.Abs(k - 1f) >= 0.01f)
                f.Scale(new SizeF(k, k));

            Size full = f.ClientSize;
            int chromeW = f.Width - full.Width, chromeH = f.Height - full.Height;
            bool needsScroll = f.Width > work.Width || f.Height > work.Height;
            if (needsScroll)
            {
                int scrollbar = f.Height > work.Height ? SystemInformation.VerticalScrollBarWidth : 0;
                f.Size = new Size(Math.Min(full.Width + chromeW + scrollbar, work.Width), Math.Min(full.Height + chromeH, work.Height));
                f.AutoScrollMinSize = full;
                f.AutoScroll = true;
            }
            f.Location = new Point(
                Math.Max(work.Left, Math.Min(at.X, work.Right - f.Width)),
                Math.Max(work.Top, Math.Min(at.Y, work.Bottom - f.Height)));
        }
    }

    class ScaledForm : Form
    {
        static readonly Icon AppIcon = LoadAppIcon();
        bool fitted;

        static Icon LoadAppIcon()
        {
            // The Framework rejects UNC paths. Keep the window usable from a share.
            try { return Icon.ExtractAssociatedIcon(Application.ExecutablePath); }
            catch (ArgumentException) { return null; }
        }

        protected override void OnLoad(EventArgs e)
        {
            if (AppIcon != null) Icon = AppIcon;
            if (!fitted) { fitted = true; Scaling.Fit(this); }
            base.OnLoad(e);
        }
    }

    static class Theme
    {
        public static readonly Color Back = Color.FromArgb(24, 26, 31);
        public static readonly Color Panel = Color.FromArgb(34, 37, 44);
        public static readonly Color Text = Color.FromArgb(232, 234, 238);
        public static readonly Color Dim = Color.FromArgb(160, 166, 178);
        public static readonly Color Accent = Color.FromArgb(232, 142, 48);
        public static readonly Color Good = Color.FromArgb(120, 200, 130);
        public static readonly Font Body = Scaling.Font("Segoe UI", 9.5f);
        public static readonly Font Small = Scaling.Font("Segoe UI", 8.5f);
        public static readonly Font Head = Scaling.Font("Segoe UI Semibold", 17f);

        public static Button Button(string text, bool accent)
        {
            Button b = new Button();
            b.Text = text;
            b.FlatStyle = FlatStyle.Flat;
            b.FlatAppearance.BorderColor = accent ? Accent : Color.FromArgb(70, 75, 88);
            b.BackColor = accent ? Accent : Panel;
            b.ForeColor = accent ? Color.Black : Text;
            b.Font = accent ? Scaling.Font("Segoe UI Semibold", 10.5f) : Body;
            b.Height = 34;
            return b;
        }

        public static Label Label(string text, Font font, Color color)
        {
            Label l = new Label();
            l.Text = text; l.Font = font; l.ForeColor = color; l.BackColor = Color.Transparent; l.AutoSize = true;
            return l;
        }
    }

    // The rows of options: a label, a list, and (in the F1 menu) when a change takes effect.
    class OptionsPanel : Panel
    {
        readonly Store store;
        Card card;
        Opt[] options;
        readonly Dictionary<string, ComboBox> boxes = new Dictionary<string, ComboBox>();
        readonly Dictionary<string, string> atStart = new Dictionary<string, string>();
        bool filling;
        readonly Label frameGenerationHelp;
        readonly Label fidelityFxStatus;
        readonly LinkLabel fidelityFxLink;
        readonly LinkLabel fidelityFxDownload;
        public Label Hint;
        public event Action<Opt> Changed;

        public OptionsPanel(Store store, Card card, bool menu, int width)
        {
            this.store = store; this.card = card;
            options = Settings.Options(card);
            BackColor = Theme.Back;
            Width = width;
            int y = 0, labelWidth = 130, tagWidth = menu ? 96 : 0;
            // Fonts already reflect display scaling. Fit scales the layout later.
            foreach (Opt option in options)
            {
                int pixels = TextRenderer.MeasureText(option.Label, Theme.Body).Width;
                labelWidth = Math.Max(labelWidth, (int)Math.Ceiling(pixels * 96f / Scaling.Dpi) + 12);
            }
            foreach (Opt o in options)
            {
                Label l = Theme.Label(o.Label, Theme.Body, Theme.Text);
                l.Location = new Point(0, y + 5);
                Controls.Add(l);
                ComboBox c = new ComboBox();
                c.DropDownStyle = ComboBoxStyle.DropDownList;
                c.FlatStyle = FlatStyle.Flat;
                c.BackColor = Theme.Panel; c.ForeColor = Theme.Text; c.Font = Theme.Body;
                c.Location = new Point(labelWidth, y);
                c.Width = width - labelWidth - tagWidth - (menu ? 10 : 0);
                c.Items.AddRange(o.Names);
                c.AccessibleName = o.Label;
                c.Tag = o;
                c.SelectedIndexChanged += OnPick;
                c.Enter += delegate(object sender, EventArgs e) { ShowHint((Opt)((ComboBox)sender).Tag); };
                Controls.Add(c);
                boxes[o.Key] = c;
                if (menu)
                {
                    Label tag = Theme.Label(o.Live ? "at once" : "after restart", Theme.Small, o.Live ? Theme.Good : Theme.Accent);
                    tag.Location = new Point(width - tagWidth, y + 6);
                    Controls.Add(tag);
                }
                y += 32;
                if (o.Key != "framegen") continue;
                frameGenerationHelp = Theme.Label("", Theme.Small, Theme.Text);
                frameGenerationHelp.AutoSize = false;
                frameGenerationHelp.Location = new Point(labelWidth, y - 3);
                frameGenerationHelp.Size = new Size(c.Width, 38);
                Controls.Add(frameGenerationHelp);
                fidelityFxStatus = Theme.Label("", Theme.Small, Theme.Text);
                fidelityFxStatus.Name = "FidelityFxStatus";
                fidelityFxStatus.Location = new Point(labelWidth, y + 36);
                Controls.Add(fidelityFxStatus);
                if (!menu)
                {
                    fidelityFxLink = new LinkLabel();
                    fidelityFxLink.Text = "Locate FidelityFX files…";
                    fidelityFxLink.Font = Theme.Small;
                    fidelityFxLink.LinkColor = Theme.Accent;
                    fidelityFxLink.ActiveLinkColor = Theme.Text;
                    fidelityFxLink.AutoSize = true;
                    fidelityFxLink.Location = new Point(labelWidth, y + 56);
                    fidelityFxLink.LinkClicked += delegate { PickFidelityFx(); };
                    Controls.Add(fidelityFxLink);
                    fidelityFxDownload = new LinkLabel();
                    fidelityFxDownload.Text = "Download SDK";
                    fidelityFxDownload.Font = Theme.Small;
                    fidelityFxDownload.LinkColor = Theme.Accent;
                    fidelityFxDownload.ActiveLinkColor = Theme.Text;
                    fidelityFxDownload.AutoSize = true;
                    fidelityFxDownload.Location = new Point(labelWidth + 170, y + 56);
                    fidelityFxDownload.LinkClicked += delegate
                    {
                        const string url = "https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/releases/tag/v2.0.0";
                        try { Process.Start(new ProcessStartInfo(url) { UseShellExecute = true }); }
                        catch (System.ComponentModel.Win32Exception)
                        {
                            MessageBox.Show(FindForm(), "Open this page in your browser:\n" + url, "FidelityFX SDK");
                        }
                    };
                    Controls.Add(fidelityFxDownload);
                }
                y += menu ? 57 : 77;
            }
            Hint = new Label();
            Hint.Font = Theme.Small; Hint.ForeColor = Theme.Dim; Hint.BackColor = Theme.Back;
            Hint.Location = new Point(0, y + 4);
            Hint.Size = new Size(width, 64);
            Controls.Add(Hint);
            Height = y + 72;
            Fill();
            foreach (Opt o in options) atStart[o.Key] = store.Get(o.Key, o.Otherwise);
        }

        public void RefreshCard(Card selected)
        {
            if (card.Name == selected.Name && card.Gb == selected.Gb && card.VendorId == selected.VendorId) return;
            card = selected;
            options = Settings.Options(card);
            filling = true;
            foreach (Opt option in options)
            {
                ComboBox box = boxes[option.Key];
                box.Tag = option;
                if (option.Key != "framegen" && option.Key != "vram") continue;
                box.Items.Clear();
                box.Items.AddRange(option.Names);
            }
            Fill();
        }

        // Selections from the store; lists that cannot apply are greyed.
        public void Fill()
        {
            filling = true;
            foreach (Opt o in options)
            {
                ComboBox c = boxes[o.Key];
                int at = Array.IndexOf(o.Values, store.Get(o.Key, o.Otherwise));
                c.SelectedIndex = at < 0 ? Array.IndexOf(o.Values, o.Otherwise) : at;
            }
            bool dlss = Settings.DlssUsable(store, card);
            boxes["dlss"].Enabled = dlss;
            // (Lossless Scaling needs no DLSS: the choice stays open on every card.)
            boxes["framegen"].Enabled = true;
            boxes["build"].Enabled = Settings.DiagThere();
            UpdateFrameGenerationHelp();
            filling = false;
        }

        // The options changed since this panel was made that need a restart.
        public int WaitingForRestart()
        {
            int n = 0;
            foreach (Opt o in options)
                if (!o.Live && atStart[o.Key] != store.Get(o.Key, o.Otherwise)) n++;
            return n;
        }

        void ShowHint(Opt o)
        {
            string more = "";
            if (o.Key == "dlss" && !Settings.DlssUsable(store, card))
                more = !card.Rtx ? " (DLSS needs an NVIDIA RTX adapter.)" : " (Set the Streamline folder in the launcher window first.)";
            Hint.Text = o.Hint + more;
        }

        void UpdateFrameGenerationHelp()
        {
            ComboBox box = boxes["framegen"];
            string mode = box.SelectedIndex < 0 ? "0" : ((Opt)box.Tag).Values[box.SelectedIndex];
            fidelityFxStatus.Visible = mode == "fsr";
            if (fidelityFxLink != null) fidelityFxLink.Visible = mode == "fsr";
            if (fidelityFxDownload != null) fidelityFxDownload.Visible = mode == "fsr";
            switch (mode)
            {
                case "fsr":
                    string folder = Settings.FidelityFxDir(store);
                    bool dlss = Settings.DlssUsable(store, card) && store.Get("dlss", "balanced") != "off";
                    string problem = Settings.FidelityFxProblem(folder, dlss);
                    fidelityFxStatus.Text = problem ?? "FidelityFX files found";
                    fidelityFxStatus.ForeColor = problem == null ? Theme.Good : Theme.Accent;
                    frameGenerationHelp.Text = dlss ? "Uses motion data from DLSS upscaling."
                        : "Uses FidelityFX upscaling. Needs all three FidelityFX DirectX 12 DLLs.";
                    break;
                case "lossless":
                    frameGenerationHelp.Text = "Start the Lossless Scaling app separately and enable LSFG there.";
                    break;
                case "1":
                case "3":
                case "4":
                    frameGenerationHelp.Text = "Needs DLSS upscaling, fullscreen and hardware-accelerated GPU scheduling.";
                    break;
                default:
                    frameGenerationHelp.Text = "Off by default. Generated frames smooth motion. Render FPS still determines responsiveness.";
                    break;
            }
        }

        void PickFidelityFx()
        {
            using (FolderBrowserDialog dialog = new FolderBrowserDialog())
            {
                dialog.Description = "Choose the folder containing the AMD FidelityFX DirectX 12 DLLs.";
                dialog.ShowNewFolderButton = false;
                if (dialog.ShowDialog(FindForm()) != DialogResult.OK) return;
                bool dlss = Settings.DlssUsable(store, card) && store.Get("dlss", "balanced") != "off";
                string problem = Settings.FidelityFxProblem(dialog.SelectedPath, dlss);
                if (problem != null)
                {
                    MessageBox.Show(FindForm(), problem, "FidelityFX", MessageBoxButtons.OK, MessageBoxIcon.Warning);
                    return;
                }
                store.Set("fidelityfx_dir", dialog.SelectedPath);
                store.Save();
                UpdateFrameGenerationHelp();
            }
        }

        void OnPick(object sender, EventArgs e)
        {
            if (filling) return;
            ComboBox c = (ComboBox)sender;
            Opt o = (Opt)c.Tag;
            if (c.SelectedIndex < 0) return;
            store.Set(o.Key, o.Values[c.SelectedIndex]);
            if (o.Key == "resolution" || o.Key == "framegen")
                Recommended.RefreshDlssDefault(store, card);
            store.Save();
            Fill();
            ShowHint(o);
            if (Changed != null) Changed(o);
        }
    }

    class LoadingForm : ScaledForm
    {
        readonly Label stage, detail;
        readonly ProgressBar bar;
        readonly Button skip;
        public event Action Cancelled, Skipped;

        public LoadingForm()
        {
            Text = "SixSeven";
            FormBorderStyle = FormBorderStyle.FixedDialog;
            MaximizeBox = false; MinimizeBox = false; ControlBox = false;
            StartPosition = FormStartPosition.CenterScreen;
            BackColor = Theme.Back;
            AutoScaleMode = AutoScaleMode.None;
            ClientSize = new Size(560, 236);
            Label head = Theme.Label("Getting ready", Theme.Head, Theme.Text);
            head.Location = new Point(24, 18);
            stage = Theme.Label("", Theme.Body, Theme.Text);
            stage.Location = new Point(26, 66);
            bar = new ProgressBar();
            bar.Location = new Point(26, 94); bar.Size = new Size(508, 14);
            bar.Style = ProgressBarStyle.Marquee; bar.MarqueeAnimationSpeed = 25;
            detail = new Label();
            detail.Font = Theme.Small; detail.ForeColor = Theme.Dim;
            detail.Location = new Point(26, 114); detail.Size = new Size(508, 66);
            Button cancel = Theme.Button("Cancel", false);
            cancel.Location = new Point(444, 186); cancel.Width = 90;
            cancel.Click += delegate { if (Cancelled != null) Cancelled(); };
            skip = Theme.Button("Skip: compile while playing", false);
            skip.Location = new Point(236, 186); skip.Width = 198;
            skip.Visible = false;
            skip.Click += delegate { skip.Enabled = false; if (Skipped != null) Skipped(); };
            Controls.AddRange(new Control[] { head, stage, bar, detail, skip, cancel });
        }

        // done < 0 or total <= 0: no known end (the bar runs to and fro).
        // The pipelines can be left to the run (it compiles what is missing while playing).
        public void CanSkip(bool can) { skip.Visible = can; skip.Enabled = can; }

        public void Show_(string stageText, string detailText, int done, int total)
        {
            stage.Text = stageText;
            detail.Text = detailText;
            if (total > 0 && done >= 0)
            {
                bar.Style = ProgressBarStyle.Continuous;
                bar.Maximum = total; bar.Value = Math.Min(done, total);
            }
            else bar.Style = ProgressBarStyle.Marquee;
        }
    }

    // The settings while playing (F1).
    // The keyboard and mouse controls: %LOCALAPPDATA%\SixSeven\controls.txt. The game reads it
    // (SIXSEVEN_CONTROLS_FILE) when it starts and again within half a second of every change.
    // Lines "<function> <key> <key>" (virtual keys in hex, 0 for none), "mouse 0|1",
    // "sensitivity <x>", "invert_y 0|1", "deadzone <x>". A gamepad works beside them.
    class ControlSet
    {
        public static readonly string FilePath = Path.Combine(Store.Dir, "controls.txt");
        public static readonly string RuntimePath = Path.Combine(Store.Dir, "controls.ini");
        public static readonly string[] Names = {
            "menu", "view", "a", "b", "x", "y", "up", "down", "left", "right", "lb", "rb",
            "ls", "rs", "lt", "rt", "move_up", "move_down", "move_left", "move_right",
            "look_up", "look_down", "look_left", "look_right",
        };
        public static readonly string[] Labels = {
            "Menu (Start)", "View (Back)", "A", "B", "X", "Y", "D-pad up", "D-pad down", "D-pad left", "D-pad right",
            "Left bumper (LB)", "Right bumper (RB)", "Left stick click (LS)", "Right stick click (RS)",
            "Left trigger (LT)", "Right trigger (RT)", "Move forward", "Move back", "Move left", "Move right",
            "Look up", "Look down", "Look left", "Look right",
        };
        // The same as the game's own defaults (gameinput.rs, FUNCTIONS).
        static readonly int[] Defaults = {
            0x1B, 0, 0x09, 0, 0x0D, 0x20, 0x08, 0, 0x58, 0, 0x59, 0, 0x26, 0, 0x28, 0, 0x25, 0, 0x27, 0,
            0x51, 0, 0x45, 0, 0x46, 0x10, 0x48, 0x04, 0x5A, 0x02, 0x43, 0x01,
            0x57, 0, 0x53, 0, 0x41, 0, 0x44, 0, 0x49, 0, 0x4B, 0, 0x4A, 0, 0x4C, 0,
        };
        public readonly int[] Keys = new int[48];
        public bool Mouse = true;
        public double Sensitivity = 1.0;
        public bool InvertY;
        public double Deadzone = 0.2;

        public ControlSet() { Reset(); }

        public void Reset()
        {
            Array.Copy(Defaults, Keys, Keys.Length);
            Mouse = true; Sensitivity = 1.0; InvertY = false; Deadzone = 0.2;
        }

        public static ControlSet Load()
        {
            ControlSet c = new ControlSet();
            if (!File.Exists(FilePath)) return c;
            try
            {
                foreach (string line in File.ReadAllLines(FilePath))
                {
                    string[] w = line.Split(new char[] { ' ', '\t' }, StringSplitOptions.RemoveEmptyEntries);
                    if (w.Length < 2) continue;
                    double v;
                    if (w[0] == "mouse") c.Mouse = w[1] != "0";
                    else if (w[0] == "invert_y") c.InvertY = w[1] == "1";
                    else if (w[0] == "sensitivity" && double.TryParse(w[1], NumberStyles.Float, CultureInfo.InvariantCulture, out v)) c.Sensitivity = v;
                    else if (w[0] == "deadzone" && double.TryParse(w[1], NumberStyles.Float, CultureInfo.InvariantCulture, out v)) c.Deadzone = v;
                    else
                    {
                        int i = Array.IndexOf(Names, w[0]);
                        if (i < 0) continue;
                        for (int k = 0; k < 2; k++)
                        {
                            int key = 0;
                            if (k + 1 < w.Length) int.TryParse(w[k + 1], NumberStyles.HexNumber, CultureInfo.InvariantCulture, out key);
                            c.Keys[2 * i + k] = key & 0xFF;
                        }
                    }
                }
            }
            catch (IOException) { }
            return c;
        }

        public static void MigrateRuntimeBindings()
        {
            if (File.Exists(RuntimePath) || !File.Exists(FilePath)) return;
            var old = Load();
            var map = new[] { "menu", "view", "a", "b", "x", "y", "dpad_up", "dpad_down", "dpad_left", "dpad_right",
                "lb", "rb", "ls", "rs", "lt", "rt", "move_up", "move_down", "move_left", "move_right",
                "right_stick_up", "right_stick_down", "right_stick_left", "right_stick_right" };
            var ini = new StringBuilder("profile = custom\n");
            for (int i = 0; i < map.Length; i++)
            {
                int first = old.Keys[2 * i], second = old.Keys[2 * i + 1];
                if (i == 14 || i == 15) { first = first == 0 ? second : first; second = 0; }
                var keys = new List<string>(2);
                if (first != 0) keys.Add("0x" + first.ToString("X2", CultureInfo.InvariantCulture));
                if (second != 0 && second != first) keys.Add("0x" + second.ToString("X2", CultureInfo.InvariantCulture));
                ini.Append(map[i]).Append(" = ").AppendLine(keys.Count == 0 ? "none" : string.Join(", ", keys.ToArray()));
            }
            ini.AppendFormat(CultureInfo.InvariantCulture, "sensitivity = {0:0.##}\ninvert_y = {1}\n",
                old.Sensitivity, old.InvertY ? 1 : 0);
            string temporary = RuntimePath + "." + Guid.NewGuid().ToString("N") + ".tmp";
            try
            {
                File.WriteAllText(temporary, ini.ToString(), new UTF8Encoding(false));
                File.Move(temporary, RuntimePath);
            }
            catch (IOException)
            {
                if (!File.Exists(RuntimePath)) throw;
            }
            finally
            {
                if (File.Exists(temporary)) File.Delete(temporary);
            }
        }

        static readonly string[][] RuntimeNames = {
            new[] { "menu", "start" }, new[] { "view", "back", "select" },
            new[] { "a", "sprint" }, new[] { "b", "reload" }, new[] { "x", "jump" }, new[] { "y", "enter_vehicle" },
            new[] { "dpadup", "dpad_up" }, new[] { "dpaddown", "dpad_down" },
            new[] { "dpadleft", "dpad_left" }, new[] { "dpadright", "dpad_right" },
            new[] { "lb", "weapon_wheel" }, new[] { "rb", "cover" }, new[] { "ls", "crouch" }, new[] { "rs", "look_behind" },
            new[] { "lt", "aim_key" }, new[] { "rt", "shoot_key" },
            new[] { "moveup", "move_up" }, new[] { "movedown", "move_down" },
            new[] { "moveleft", "move_left" }, new[] { "moveright", "move_right" },
            new[] { "rightstickup", "right_stick_up" }, new[] { "rightstickdown", "right_stick_down" },
            new[] { "rightstickleft", "right_stick_left" }, new[] { "rightstickright", "right_stick_right" },
        };

        static readonly int[] RuntimeDefaults = {
            0x1B, 0, 'V', 'M', 0x20, 0, 0x11, 0, 'B', 0, 'F', 'E',
            0x26, 'T', 0x28, 0, 0x25, 0, 0x27, 0, 0x09, 0, 'Q', 0x04, 0x10, 0, 'C', 0,
            'Z', 0, 'X', 0, 'W', 0, 'S', 0, 'A', 0, 'D', 0, 'I', 0, 'K', 0, 'J', 0, 'L', 0,
        };

        static readonly int[] BuiltInDefaults = {
            0x1B, 0, 'V', 0, 0x10, 0, 'R', 0, 0x20, 0, 'F', 0,
            0x26, 0, 0x28, 0, 0x25, 0, 0x27, 0, 0x09, 0, 'Q', 0, 0x11, 0, 'C', 0,
            'Z', 0, 'X', 0, 'W', 0, 'S', 0, 'A', 0, 'D', 0, 'I', 0, 'K', 0, 'J', 0, 'L', 0,
        };

        static Dictionary<string, string> ReadEntries(IEnumerable<string> lines)
        {
            var entries = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            foreach (string line in lines)
            {
                string name = IniKey(line);
                if (name.Length == 0) continue;
                string value = line.Substring(line.IndexOf('=') + 1).Split(new[] { ';', '#' }, 2)[0].Trim();
                if (value.Length > 0) entries[name] = value;
            }
            return entries;
        }

        static readonly Dictionary<string, string> ClassicBindings = ReadClassicBindings();

        static Dictionary<string, string> ReadClassicBindings()
        {
            var lines = new List<string>();
            using (var stream = typeof(ControlSet).Assembly.GetManifestResourceStream("SixSeven.Controls.ini"))
            using (var reader = new StreamReader(stream))
            {
                string line;
                while ((line = reader.ReadLine()) != null) lines.Add(line);
            }
            var entries = ReadEntries(lines);
            entries.Remove("profile");
            return entries;
        }

        static bool UsesClassic(Dictionary<string, string> entries)
        {
            string profile;
            if (entries.TryGetValue("profile", out profile))
                return profile.Equals("classic", StringComparison.OrdinalIgnoreCase);
            if (Array.Exists(RuntimeNames, names => Array.Exists(names, entries.ContainsKey)) || entries.ContainsKey("melee"))
                return false;
            foreach (string key in ClassicBindings.Keys)
                if (entries.ContainsKey(key)) return false;
            return true;
        }

        public void ResetRuntime()
        {
            Array.Copy(RuntimeDefaults, Keys, Keys.Length);
            Sensitivity = 1.0;
            InvertY = false;
        }

        static string IniKey(string line)
        {
            string entry = line.Split(new[] { ';', '#' }, 2)[0];
            int separator = entry.IndexOf('=');
            return separator < 0 ? "" : entry.Substring(0, separator).Trim();
        }

        static int ReadVirtualKey(string name)
        {
            name = name.Trim().ToUpperInvariant();
            if (name.Length == 1 && ((name[0] >= 'A' && name[0] <= 'Z') || (name[0] >= '0' && name[0] <= '9')))
                return name[0];
            int number;
            if (name.StartsWith("0X", StringComparison.Ordinal) &&
                int.TryParse(name.Substring(2), NumberStyles.HexNumber, CultureInfo.InvariantCulture, out number))
                return number > 0 && number < 256 ? number : 0;
            if (name.Length == 4 && name.StartsWith("NUM", StringComparison.Ordinal) && name[3] >= '0' && name[3] <= '9')
                return 0x60 + name[3] - '0';
            switch (name)
            {
                case "MOUSE1": case "LMB": case "LEFTMOUSE": return 1;
                case "MOUSE2": case "RMB": case "RIGHTMOUSE": return 2;
                case "MOUSE3": case "MMB": return 4;
                case "MOUSE4": case "XBUTTON1": return 5;
                case "MOUSE5": case "XBUTTON2": return 6;
                case "CTRL": case "CONTROL": return 0x11;
                case "ALT": return 0x12;
                case "SHIFT": return 0x10;
                case "ESC": case "ESCAPE": return 0x1B;
                case "ENTER": case "RETURN": return 0x0D;
                case "SPACE": case "SPACEBAR": return 0x20;
            }
            Keys key;
            return Enum.TryParse<Keys>(name, true, out key) && (int)key > 0 && (int)key < 256 ? (int)key : 0;
        }

        internal static ControlSet ReadRuntime(string path)
        {
            var controls = new ControlSet();
            controls.ResetRuntime();
            if (!File.Exists(path)) return controls;
            var entries = ReadEntries(File.ReadAllLines(path));
            if (!UsesClassic(entries)) Array.Copy(BuiltInDefaults, controls.Keys, controls.Keys.Length);
            for (int row = 0; row < RuntimeNames.Length; row++)
            {
                foreach (string name in RuntimeNames[row])
                {
                    string value;
                    if (!entries.TryGetValue(name, out value)) continue;
                    string[] parts = value.Split(',');
                    controls.Keys[2 * row] = ReadVirtualKey(parts[0]);
                    controls.Keys[2 * row + 1] = parts.Length > 1 && HasAlternate(row) ? ReadVirtualKey(parts[1]) : 0;
                    break;
                }
            }
            string setting;
            double amount;
            if ((entries.TryGetValue("sensitivity", out setting) || entries.TryGetValue("mouse_sensitivity", out setting)) && double.TryParse(setting, NumberStyles.Float, CultureInfo.InvariantCulture, out amount)
                && amount >= 0.1 && amount <= 5.0) controls.Sensitivity = amount;
            if (entries.TryGetValue("invert_y", out setting)) controls.InvertY = setting == "1" || setting.Equals("true", StringComparison.OrdinalIgnoreCase) || setting.Equals("on", StringComparison.OrdinalIgnoreCase);
            return controls;
        }

        public static bool HasAlternate(int row) { return row != 14 && row != 15; }

        internal void WriteRuntime(string path, int? changedRow, bool writeMouseOptions)
        {
            var lines = File.Exists(path) ? new List<string>(File.ReadAllLines(path)) : new List<string>();
            if (changedRow.HasValue || !writeMouseOptions)
            {
                var entries = ReadEntries(lines);
                if (UsesClassic(entries))
                {
                    foreach (var binding in ClassicBindings)
                    {
                        string[] aliases = Array.Find(RuntimeNames, names => Array.IndexOf(names, binding.Key) >= 0);
                        bool present = aliases == null ? entries.ContainsKey(binding.Key) : Array.Exists(aliases, entries.ContainsKey);
                        if (!present) lines.Add(binding.Key + " = " + binding.Value);
                    }
                    if (!entries.ContainsKey("keyboard_driving")) lines.Add("keyboard_driving = 1");
                }
                WriteEntry(lines, new[] { "profile" }, "custom");
                int start = changedRow ?? 0;
                int end = changedRow.HasValue ? start + 1 : RuntimeNames.Length;
                for (int row = start; row < end; row++)
                {
                    var bindings = new List<string>(2);
                    int first = Keys[2 * row], second = HasAlternate(row) ? Keys[2 * row + 1] : 0;
                    if (first != 0) bindings.Add("0x" + first.ToString("X2", CultureInfo.InvariantCulture));
                    if (second != 0 && second != first) bindings.Add("0x" + second.ToString("X2", CultureInfo.InvariantCulture));
                    WriteEntry(lines, RuntimeNames[row], bindings.Count > 0 ? string.Join(", ", bindings.ToArray()) : "none");
                }
            }
            if (writeMouseOptions || !changedRow.HasValue)
            {
                WriteEntry(lines, new[] { "sensitivity" }, Sensitivity.ToString("0.##", CultureInfo.InvariantCulture));
                WriteEntry(lines, new[] { "invert_y" }, InvertY ? "1" : "0");
            }
            Directory.CreateDirectory(Path.GetDirectoryName(path));
            string temporary = path + "." + Guid.NewGuid().ToString("N") + ".tmp";
            try
            {
                File.WriteAllLines(temporary, lines, new UTF8Encoding(false));
                if (File.Exists(path)) File.Replace(temporary, path, null);
                else File.Move(temporary, path);
            }
            finally
            {
                if (File.Exists(temporary)) File.Delete(temporary);
            }
        }

        static void WriteEntry(List<string> lines, string[] aliases, string value)
        {
            int first = lines.FindIndex(line => Array.Exists(aliases, a => a.Equals(IniKey(line), StringComparison.OrdinalIgnoreCase)));
            lines.RemoveAll(line => Array.Exists(aliases, a => a.Equals(IniKey(line), StringComparison.OrdinalIgnoreCase)));
            lines.Insert(first < 0 ? lines.Count : first, aliases[aliases.Length - 1] + " = " + value);
        }

        public static string KeyName(int vk)
        {
            switch (vk)
            {
                case 0: return "-";
                case 0x01: return "Mouse left";
                case 0x02: return "Mouse right";
                case 0x04: return "Mouse middle";
                case 0x05: return "Mouse side 1";
                case 0x06: return "Mouse side 2";
                case 0x08: return "Backspace";
                case 0x09: return "Tab";
                case 0x0D: return "Enter";
                case 0x10: return "Shift";
                case 0x11: return "Ctrl";
                case 0x12: return "Alt";
                case 0x14: return "Caps Lock";
                case 0x1B: return "Esc";
                case 0x20: return "Space";
                case 0x21: return "Page Up";
                case 0x22: return "Page Down";
                case 0x23: return "End";
                case 0x24: return "Home";
                case 0x25: return "Left";
                case 0x26: return "Up";
                case 0x27: return "Right";
                case 0x28: return "Down";
                case 0x2D: return "Insert";
                case 0x2E: return "Delete";
            }
            if ((vk >= 0x30 && vk <= 0x39) || (vk >= 0x41 && vk <= 0x5A)) return ((char)vk).ToString();
            if (vk >= 0x60 && vk <= 0x69) return "Num " + (vk - 0x60);
            if (vk >= 0x70 && vk <= 0x87) return "F" + (vk - 0x6F);
            return ((Keys)vk).ToString();
        }
    }

    // Keys and mouse buttons for each pad function, and the mouse's camera settings. Each change
    // is saved at once (a running game takes it within half a second).
    class ControlsForm : ScaledForm
    {
        readonly ControlSet set;
        readonly Button[] cells = new Button[48];
        readonly Label hint;
        readonly CheckBox invert;
        readonly NumericUpDown sensitivity;
        Button listening;
        bool justBound;
        bool filling;   // (setting the boxes saves nothing)

        public static void ShowEditor(IWin32Window owner, bool overGame, Label status)
        {
            try
            {
                using (var form = new ControlsForm(overGame)) form.ShowDialog(owner);
            }
            catch (IOException) { status.Text = "Could not read controls.ini."; }
            catch (UnauthorizedAccessException) { status.Text = "Could not access controls.ini."; }
        }

        public ControlsForm(bool overGame)
        {
            ControlSet.MigrateRuntimeBindings();
            set = ControlSet.ReadRuntime(ControlSet.RuntimePath);
            Text = "SixSeven controls";
            FormBorderStyle = FormBorderStyle.FixedDialog; MaximizeBox = false; MinimizeBox = false;
            ShowInTaskbar = false; TopMost = overGame; KeyPreview = true;
            StartPosition = FormStartPosition.CenterParent;
            BackColor = Theme.Back; ForeColor = Theme.Text; Font = Theme.Body;
            AutoScaleMode = AutoScaleMode.None;
            Label head = Theme.Label("Controls: keyboard and mouse", Theme.Head, Theme.Text);
            head.Location = new Point(24, 16);
            hint = Theme.Label("Click a key, then press a key or a mouse button for it. Delete clears it. A gamepad works beside these.", Theme.Small, Theme.Dim);
            hint.Location = new Point(26, 54);
            Controls.AddRange(new Control[] { head, hint });
            for (int i = 0; i < 24; i++)
            {
                int col = i / 12, row = i % 12;
                int x = 24 + col * 440, y = 84 + row * 32;
                Label l = Theme.Label(ControlSet.Labels[i], Theme.Body, Theme.Text);
                l.Location = new Point(x, y + 6);
                Controls.Add(l);
                for (int k = 0; k < 2; k++)
                {
                    Button b = Theme.Button("", false);
                    b.Height = 28; b.Width = 118;
                    b.Location = new Point(x + 170 + k * 126, y);
                    b.Tag = 2 * i + k;
                    b.Enabled = k == 0 || ControlSet.HasAlternate(i);
                    b.Click += delegate(object sender, EventArgs e) { Clicked((Button)sender); };
                    b.MouseDown += delegate(object sender, MouseEventArgs e) { Pressed((Button)sender, e); };
                    cells[2 * i + k] = b;
                    Controls.Add(b);
                }
            }
            int my = 84 + 12 * 32 + 14;
            Label sl = Theme.Label("Sensitivity", Theme.Body, Theme.Text);
            sl.Location = new Point(26, my + 34);
            sensitivity = new NumericUpDown();
            sensitivity.DecimalPlaces = 1; sensitivity.Increment = 0.1m; sensitivity.Minimum = 0.1m; sensitivity.Maximum = 5m;
            sensitivity.Width = 70; sensitivity.Location = new Point(110, my + 31);
            sensitivity.ValueChanged += delegate { if (filling) return; set.Sensitivity = (double)sensitivity.Value; Save(null, true); };
            invert = new CheckBox(); invert.Text = "Invert vertical"; invert.AutoSize = true; invert.ForeColor = Theme.Text;
            invert.Location = new Point(210, my + 33);
            invert.CheckedChanged += delegate { if (filling) return; set.InvertY = invert.Checked; Save(null, true); };
            Button defaults = Theme.Button("Defaults", false);
            defaults.Width = 120; defaults.Location = new Point(24 + 880 - 254, my + 26);
            defaults.Click += delegate { set.ResetRuntime(); Save(null, false); Fill(); };
            Button done = Theme.Button("Done", true);
            done.Width = 120; done.Location = new Point(24 + 880 - 120, my + 26);
            done.Click += delegate { Close(); };
            Controls.AddRange(new Control[] { sl, sensitivity, invert, defaults, done });
            ClientSize = new Size(24 + 880 + 24, my + 26 + 34 + 20);
            Fill();
        }

        void Fill()
        {
            filling = true;
            for (int n = 0; n < 48; n++) cells[n].Text = ControlSet.KeyName(set.Keys[n]);
            sensitivity.Value = Math.Max(sensitivity.Minimum, Math.Min(sensitivity.Maximum, (decimal)set.Sensitivity));
            invert.Checked = set.InvertY;
            filling = false;
        }

        void Clicked(Button b)
        {
            if (justBound) { justBound = false; return; }
            if (listening != null) listening.Text = ControlSet.KeyName(set.Keys[(int)listening.Tag]);
            listening = b;
            b.Text = "press a key...";
        }

        // While a key is being chosen, a mouse button pressed over it is the choice.
        void Pressed(Button b, MouseEventArgs e)
        {
            if (listening == null) return;
            int vk = e.Button == MouseButtons.Left ? 0x01 : e.Button == MouseButtons.Right ? 0x02 : e.Button == MouseButtons.Middle ? 0x04
                : e.Button == MouseButtons.XButton1 ? 0x05 : e.Button == MouseButtons.XButton2 ? 0x06 : 0;
            if (vk == 0) return;
            justBound = e.Button == MouseButtons.Left;
            Bind(vk);
        }

        void Bind(int vk)
        {
            int n = (int)listening.Tag;
            set.Keys[n] = vk;
            bool saved = Save(n / 2, false);
            listening.Text = ControlSet.KeyName(vk);
            listening = null;
            string also = "";
            for (int m = 0; m < 48; m++)
                if (vk != 0 && m != n && set.Keys[m] == vk) also += (also.Length > 0 ? ", " : "") + ControlSet.Labels[m / 2];
            if (saved) hint.Text = also.Length > 0 ? ControlSet.KeyName(vk) + " is also: " + also + "." : "Saved.";
        }

        bool Save(int? row, bool mouseOnly)
        {
            try { set.WriteRuntime(ControlSet.RuntimePath, row, mouseOnly); return true; }
            catch (IOException) { hint.Text = "Could not save controls.ini."; }
            catch (UnauthorizedAccessException) { hint.Text = "Could not write controls.ini."; }
            return false;
        }

        protected override bool ProcessCmdKey(ref Message msg, Keys keyData)
        {
            if (listening != null)
            {
                Keys k = keyData & System.Windows.Forms.Keys.KeyCode;
                if (k == System.Windows.Forms.Keys.F9 || k == System.Windows.Forms.Keys.F10)
                {
                    hint.Text = "F9 and F10 are reserved for performance and settings.";
                    return true;
                }
                Bind(k == System.Windows.Forms.Keys.Delete ? 0 : (int)k & 0xFF);
                return true;
            }
            return base.ProcessCmdKey(ref msg, keyData);
        }
    }

    class MenuForm : ScaledForm
    {
        readonly OptionsPanel panel;
        readonly Label waiting;
        public event Action Back, Restart, Quit;
        public event Action<Opt> Changed;

        public MenuForm(Store store, Card card)
        {
            Text = "SixSeven settings";
            FormBorderStyle = FormBorderStyle.None;
            ShowInTaskbar = false; TopMost = true; KeyPreview = true;
            StartPosition = FormStartPosition.Manual;
            BackColor = Theme.Back;
            AutoScaleMode = AutoScaleMode.None;
            ClientSize = new Size(680, 520);
            Padding = new Padding(1);
            Label head = Theme.Label("Settings", Theme.Head, Theme.Text);
            head.Location = new Point(28, 20);
            Label note = Theme.Label("F1 or Esc: back to the game. The game keeps running behind this menu.", Theme.Small, Theme.Dim);
            note.Location = new Point(30, 58);
            panel = new OptionsPanel(store, card, true, 624);
            panel.Location = new Point(28, 88);
            panel.Changed += delegate(Opt o) { Count(); if (Changed != null) Changed(o); };
            waiting = Theme.Label("", Theme.Small, Theme.Accent);
            waiting.Location = new Point(30, 88 + panel.Height + 2);
            Label other = Theme.Label("Game folder, Streamline folder and further switches: in the launcher window, after quitting.", Theme.Small, Theme.Dim);
            other.Location = new Point(30, 88 + panel.Height + 22);
            int by = 88 + panel.Height + 52;
            Button back = Theme.Button("Back to the game", true);
            back.Location = new Point(28, by); back.Width = 160;
            Button keys = Theme.Button("Controls", false);
            keys.Location = new Point(198, by); keys.Width = 130;
            keys.Click += delegate { ControlsForm.ShowEditor(this, true, waiting); };
            back.Click += delegate { if (Back != null) Back(); };
            Button restart = Theme.Button("Restart the game", false);
            restart.Location = new Point(338, by); restart.Width = 150;
            restart.Click += delegate
            {
                if (Ask("Restart the game now?\n\nSettings marked \"after restart\" take effect. Progress since the title's last save is lost.") && Restart != null) Restart();
            };
            Button quit = Theme.Button("Quit the game", false);
            quit.Location = new Point(498, by); quit.Width = 154;
            quit.Click += delegate
            {
                if (Ask("Quit the game?\n\nProgress since the title's last save is lost.") && Quit != null) Quit();
            };
            Controls.AddRange(new Control[] { head, note, panel, waiting, other, back, keys, restart, quit });
            ClientSize = new Size(680, by + 34 + 26);
            KeyDown += delegate(object sender, KeyEventArgs e) { if ((e.KeyCode == Keys.Escape || e.KeyCode == Keys.F1) && Back != null) Back(); };
            Paint += delegate(object sender, PaintEventArgs e)
            {
                using (Pen p = new Pen(Theme.Accent)) e.Graphics.DrawRectangle(p, 0, 0, Width - 1, Height - 1);
            };
            Count();
        }

        bool Ask(string text)
        {
            return MessageBox.Show(this, text, "SixSeven", MessageBoxButtons.YesNo, MessageBoxIcon.Question, MessageBoxDefaultButton.Button2) == DialogResult.Yes;
        }

        void Count()
        {
            int n = panel.WaitingForRestart();
            waiting.Text = n == 0 ? "" : n == 1 ? "1 changed setting takes effect after a restart of the game." : n + " changed settings take effect after a restart of the game.";
        }

        public void Refill() { panel.Fill(); Count(); }
    }

    sealed class PreparationProcess
    {
        readonly object gate = new object();
        volatile bool cancelled;
        bool skipWarm;
        Process current;

        public bool Cancelled { get { return cancelled; } }

        public bool Start(Process process, bool warming)
        {
            lock (gate)
            {
                if (cancelled || (warming && skipWarm)) return false;
                if (!process.Start()) return false;
                current = process;
                return true;
            }
        }

        public void Finished()
        {
            lock (gate) { current = null; }
        }

        public void Stop(bool cancel)
        {
            lock (gate)
            {
                if (cancel) cancelled = true;
                else skipWarm = true;
                if (current == null) return;
                try { current.Kill(); }
                catch (InvalidOperationException) { }
                catch (System.ComponentModel.Win32Exception) { }
            }
        }
    }

    class MainForm : ScaledForm
    {
        readonly Bitmap graffiti = LoadGraffiti();
        readonly Store store = Store.Load();
        Card card;
        readonly string here = Path.GetDirectoryName(Application.ExecutablePath);
        readonly TextBox gameBox, streamlineBox, cacheBox, extraBox;
        readonly Label status;
        readonly OptionsPanel panel;
        readonly System.Windows.Forms.Timer watch = new System.Windows.Forms.Timer();

        LoadingForm loading;
        MenuForm menu;
        Process game;          // the running title
        PreparationProcess preparation;
        sealed class RuntimeOutput
        {
            public int OpenStreams = 2;
            public string LastError;
        }

        StreamWriter log;
        RuntimeOutput runtimeOutput;
        readonly Stopwatch outputDrain = new Stopwatch();
        string logPath = "";
        IntPtr window = IntPtr.Zero;
        bool quitting;

        string RuntimeExecutable { get { return Path.Combine(here, Settings.Diag(store) ? "sixseven-diag.exe" : "sixseven.exe"); } }

        readonly bool playAtOnce;
        readonly bool prepareOnly;

        // Arguments: --game <folder or executable> sets the game folder; --play starts at once
        // with the saved settings; --prepare checks the runtime configuration without starting the title.
        public MainForm(string[] args, bool startupCheck)
        {
            string gameSelectionError = null;
            for (int n = 0; n < args.Length; n++)
            {
                if (args[n] == "--play") playAtOnce = true;
                else if (args[n] == "--prepare") { playAtOnce = true; prepareOnly = true; }
                else if (args[n] == "--game" && n + 1 < args.Length)
                {
                    string given = args[++n];
                    string missing = null;
                    string exe = File.Exists(given) ? given : Directory.Exists(given) ? Settings.FindExecutable(given, out missing) : null;
                    if (exe != null) { store.Set("game_exe", Path.GetFullPath(exe)); store.Save(); }
                    gameSelectionError = exe != null ? null : GameSelectionError(given, missing);
                }
            }
            Text = "SixSeven";
            FormBorderStyle = FormBorderStyle.FixedSingle;
            MaximizeBox = false;
            StartPosition = FormStartPosition.CenterScreen;
            BackColor = Theme.Back;
            AutoScaleMode = AutoScaleMode.None;
            const int w = 600, x = 28;
            DoubleBuffered = true;
            Label head = Theme.Label("SixSeven", Theme.Head, Theme.Text);
            head.Location = new Point(x, 18);
            Label sub = Theme.Label("Runs your own copy of the title. No game files are included.", Theme.Small, Theme.Dim);
            sub.Location = new Point(x + 2, 56);
            int y = 88;
            gameBox = PathRow("Game folder", x, y, w, PickGame);
            y += 34;
            streamlineBox = PathRow("Streamline folder", x, y, w, PickStreamline);
            y += 34;
            cacheBox = PathRow("Cache folder", x, y, w, PickCache);
            y += 42;
            card = Card.Detect(store);
            if (Settings.StreamlineDir(store).Length == 0) FindStreamline();
            Recommended.RefreshDefaults(store, card);
            panel = new OptionsPanel(store, card, false, w);
            panel.Location = new Point(x, y);
            y += panel.Height + 4;
            Label extraLabel = Theme.Label("Further switches", Theme.Body, Theme.Text);
            extraLabel.Location = new Point(x, y + 4);
            extraBox = new TextBox();
            extraBox.Multiline = true; extraBox.ScrollBars = ScrollBars.Vertical;
            extraBox.BackColor = Theme.Panel; extraBox.ForeColor = Theme.Text; extraBox.BorderStyle = BorderStyle.FixedSingle;
            extraBox.Font = Scaling.Font("Consolas", 9f);
            extraBox.Location = new Point(x + 130, y); extraBox.Size = new Size(w - 130, 50);
            extraBox.Text = store.Get("extra", "").Replace("\n", "\r\n");
            extraBox.Enter += delegate { panel.Hint.Text = "One runtime switch per line, for example LARP_EXPOSURE=0.5. These override the lists above."; };
            extraBox.Leave += delegate { RefreshAdapter(); };
            y += 60;
            status = new Label();
            status.Font = Theme.Small; status.ForeColor = Theme.Accent;
            status.Location = new Point(x, y); status.Size = new Size(w, 34);
            y += 38;
            Button play = Theme.Button("Play", true);
            play.Location = new Point(x, y); play.Size = new Size(200, 40);
            Button keys = Theme.Button("Controls", false);
            keys.Location = new Point(x + 212, y + 3); keys.Width = 104;
            keys.Click += delegate { ControlsForm.ShowEditor(this, false, status); };
            play.Click += delegate { Play(); };
            Button shortcut = Theme.Button("Desktop shortcut", false);
            shortcut.Location = new Point(x + 324, y + 3); shortcut.Width = 128;
            shortcut.Click += delegate { status.Text = MakeShortcut() ? "A shortcut to this launcher is on the desktop." : "The shortcut could not be made."; };
            Button logs = Theme.Button("Logs", false);
            logs.Location = new Point(x + 460, y + 3); logs.Width = 64;
            logs.Click += delegate { Directory.CreateDirectory(Store.LogDir); Process.Start("explorer.exe", "\"" + Store.LogDir + "\""); };
            Button quit = Theme.Button("Close", false);
            quit.Location = new Point(x + 532, y + 3); quit.Width = 68;
            quit.Click += delegate { Close(); };
            // Looks at the card, the monitor, the RAM and the processor, and sets the lists (after asking).
            Button recommend = Theme.Button("Automatic profile", false);
            recommend.Location = new Point(x + w - 176, 22); recommend.Size = new Size(176, 30);
            recommend.Enter += delegate { panel.Hint.Text = "Uses the graphics adapter, CPU, memory and display to choose defaults. You can override each option."; };
            recommend.Click += delegate
            {
                if (Recommended.Ask(this, store, card)) { panel.Fill(); status.Text = "Automatic settings restored."; }
            };
            Controls.AddRange(new Control[] { head, sub, recommend, panel, extraLabel, extraBox, status, play, keys, shortcut, logs, quit });
            ClientSize = new Size(w + 2 * x, y + 62);
            AcceptButton = play;
            watch.Interval = 40;
            watch.Tick += delegate { Watch(); };
            Shown += delegate
            {
                if (startupCheck)
                {
                    BeginInvoke(new Action(Close));
                    return;
                }
                if (gameSelectionError == null) FirstStart();
                else MessageBox.Show(this, gameSelectionError, "SixSeven", MessageBoxButtons.OK, MessageBoxIcon.Warning);
            };
            FormClosing += delegate(object sender, FormClosingEventArgs e)
            {
                if (startupCheck) return;
                store.Set("extra", extraBox.Text.Replace("\r", ""));
                store.Save();
                if (game != null && !quitting) { e.Cancel = true; Hide(); }
            };
            ShowPaths();
            panel.Fill();
        }

        static Bitmap LoadGraffiti()
        {
            using (Stream source = typeof(MainForm).Assembly.GetManifestResourceStream("SixSeven.Graffiti.png"))
            {
                if (source == null) return null;
                using (Image image = Image.FromStream(source))
                    return new Bitmap(image);
            }
        }

        protected override void OnPaintBackground(PaintEventArgs e)
        {
            base.OnPaintBackground(e);
            if (graffiti == null || SystemInformation.HighContrast) return;

            float scale = Scaling.Dpi / 96f;
            int width = (int)Math.Round(320 * scale);
            int height = Math.Max(1, width * graffiti.Height / graffiti.Width);
            Point scroll = AutoScrollPosition;
            int top = scroll.Y - height / 5;
            var bounds = new Rectangle(scroll.X - (int)(48 * scale), top, width, height);
            if (!e.ClipRectangle.IntersectsWith(bounds)) return;

            GraphicsState state = e.Graphics.Save();
            try
            {
                e.Graphics.InterpolationMode = InterpolationMode.HighQualityBicubic;
                using (var ink = new ImageAttributes())
                {
                    ink.SetColorMatrix(new ColorMatrix { Matrix33 = 0.32f });
                    e.Graphics.DrawImage(graffiti, bounds, 0, 0, graffiti.Width, graffiti.Height, GraphicsUnit.Pixel, ink);
                }
                int fadeTop = scroll.Y + (int)(42 * scale);
                int bottom = bounds.Bottom;
                if (bottom > fadeTop)
                {
                    var fadeArea = Rectangle.FromLTRB(bounds.Left, fadeTop, bounds.Right, bottom);
                    using (var fade = new LinearGradientBrush(fadeArea, Color.FromArgb(0, BackColor), BackColor, 90f))
                        e.Graphics.FillRectangle(fade, fadeArea);
                }
            }
            finally { e.Graphics.Restore(state); }
        }

        protected override void Dispose(bool disposing)
        {
            if (disposing && graffiti != null) graffiti.Dispose();
            base.Dispose(disposing);
        }

        TextBox PathRow(string label, int x, int y, int w, Action pick)
        {
            Label l = Theme.Label(label, Theme.Body, Theme.Text);
            l.Location = new Point(x, y + 5);
            TextBox t = new TextBox();
            t.ReadOnly = true; t.BackColor = Theme.Panel; t.ForeColor = Theme.Text; t.BorderStyle = BorderStyle.FixedSingle;
            t.Font = Theme.Body;
            t.Location = new Point(x + 130, y + 1); t.Width = w - 130 - 96;
            Button b = Theme.Button("Change...", false);
            b.Location = new Point(x + w - 88, y - 1); b.Size = new Size(88, 28);
            b.Click += delegate { pick(); };
            Controls.AddRange(new Control[] { l, t, b });
            return t;
        }

        void ShowPaths()
        {
            string exe = store.Get("game_exe", "");
            gameBox.Text = exe.Length > 0 ? Path.GetDirectoryName(exe) : "(not set)";
            string sl = Settings.StreamlineDir(store);
            streamlineBox.Text = sl.Length > 0 ? sl : "(not set: no DLSS)";
            string cache = Settings.CacheDir(store);
            cacheBox.Text = cache.Length > 0 ? cache : "(default: " + Settings.DefaultCacheDir + ")";
        }

        void FirstStart()
        {
            if (!File.Exists(RuntimeExecutable))
            {
                status.Text = "sixseven.exe is not beside this launcher. Keep the files of the release together.";
                return;
            }
            string exe = store.Get("game_exe", "");
            if (exe.Length == 0 || !File.Exists(exe))
            {
                MessageBox.Show(this, "Welcome.\n\nChoose the folder that holds your own copy of the title (the folder with its .exe). It is asked once.", "SixSeven", MessageBoxButtons.OK, MessageBoxIcon.Information);
                PickGame();
            }
            if (store.Get("shortcut_made", "0") != "1" && File.Exists(store.Get("game_exe", "")))
            {
                if (MakeShortcut()) status.Text = "A shortcut to this launcher was put on the desktop.";
                store.Set("shortcut_made", "1");
                store.Save();
            }
            if (playAtOnce && File.Exists(store.Get("game_exe", ""))) Play();
        }

        void PickGame()
        {
            while (true)
            {
                using (FolderBrowserDialog d = new FolderBrowserDialog())
                {
                    d.Description = "The folder that holds your own copy of the title (the folder with its .exe).";
                    d.ShowNewFolderButton = false;
                    string now = store.Get("game_exe", "");
                    if (now.Length > 0) d.SelectedPath = Path.GetDirectoryName(now);
                    if (d.ShowDialog(this) != DialogResult.OK) return;
                    string missing;
                    string exe = Settings.FindExecutable(d.SelectedPath, out missing);
                    if (exe != null)
                    {
                        store.Set("game_exe", exe);
                        store.Save();
                        ShowPaths();
                        status.Text = "";
                        return;
                    }
                    if (MessageBox.Show(this, GameSelectionError(d.SelectedPath, missing) + "\n\nChoose another folder?", "SixSeven", MessageBoxButtons.RetryCancel, MessageBoxIcon.Warning) != DialogResult.Retry) return;
                }
            }
        }

        static string GameSelectionError(string path, string missingExecutable)
        {
            return missingExecutable != null
                ? "The game manifest names an executable that is missing:\n" + missingExecutable
                : "The title's executable was not found at:\n" + path;
        }

        // The folder of sl.interposer.dll: the folder given, or below it (an SDK's bin\x64).
        static string InterposerFolder(string folder, int depth)
        {
            try
            {
                if (File.Exists(Path.Combine(folder, "sl.interposer.dll"))) return folder;
                if (depth == 0) return null;
                foreach (string sub in Directory.GetDirectories(folder))
                {
                    string name = Path.GetFileName(sub).ToLowerInvariant();
                    if (name == "development" || name == "arm64" || name == "x86") continue;   // unsigned or other builds
                    string found = InterposerFolder(sub, depth - 1);
                    if (found != null) return found;
                }
            }
            catch (IOException) { }
            catch (UnauthorizedAccessException) { }
            return null;
        }

        void FindStreamline()
        {
            foreach (string guess in new string[] { Environment.GetEnvironmentVariable("SIXSEVEN_STREAMLINE_DIR"), Path.Combine(here, "streamline") })
            {
                if (string.IsNullOrEmpty(guess) || !Directory.Exists(guess)) continue;
                string found = InterposerFolder(guess, 3);
                if (found != null) { store.Set("streamline_dir", found); return; }
            }
        }

        // The folder of the translated shaders and pipelines (several GB): another drive when C: is full.
        void PickCache()
        {
            using (FolderBrowserDialog d = new FolderBrowserDialog())
            {
                d.Description = "Choose a cache location with several GB free. SixSeven stores translated shaders and compiled pipelines under the selected folder.";
                d.ShowNewFolderButton = true;
                if (d.ShowDialog(this) != DialogResult.OK) return;
                string chosen = Path.GetFullPath(d.SelectedPath);
                char[] separators = { Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar };
                bool isDefault = string.Equals(chosen.TrimEnd(separators), Settings.DefaultCacheDir.TrimEnd(separators), StringComparison.OrdinalIgnoreCase);
                store.Set("cache_dir", isDefault ? "" : chosen);
                store.Save();
                ShowPaths();
            }
        }

        void PickStreamline()
        {
            using (FolderBrowserDialog d = new FolderBrowserDialog())
            {
                d.Description = "The folder of NVIDIA's Streamline SDK (the one you downloaded from NVIDIA and unpacked; its bin\\x64 holds sl.interposer.dll).";
                d.ShowNewFolderButton = false;
                if (d.ShowDialog(this) != DialogResult.OK) return;
                string found = InterposerFolder(d.SelectedPath, 3);
                if (found == null)
                {
                    MessageBox.Show(this, "No sl.interposer.dll in that folder or below it.", "SixSeven", MessageBoxButtons.OK, MessageBoxIcon.Warning);
                    return;
                }
                store.Set("streamline_dir", found);
                Recommended.RefreshDefaults(store, card);
                store.Save();
                ShowPaths();
                panel.Fill();
            }
        }

        bool MakeShortcut()
        {
            try
            {
                string path = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory), "SixSeven.lnk");
                IShellLinkW link = (IShellLinkW)new ShellLinkObject();
                link.SetPath(Application.ExecutablePath);
                link.SetWorkingDirectory(here);
                link.SetDescription("SixSeven launcher");
                ((System.Runtime.InteropServices.ComTypes.IPersistFile)link).Save(path, false);
                return true;
            }
            catch (Exception) { return false; }
        }

        // ---- preparing and starting ----

        void RefreshAdapter()
        {
            store.Set("extra", extraBox.Text.Replace("\r", ""));
            store.Save();
            ShowPaths();
            card = Card.Detect(store);
            Recommended.RefreshDefaults(store, card);
            panel.RefreshCard(card);
            panel.Fill();
        }

        void Play()
        {
            if (game != null || loading != null) return;
            RefreshAdapter();
            if (!File.Exists(RuntimeExecutable)) { status.Text = "sixseven.exe is not beside this launcher."; return; }
            string exe = store.Get("game_exe", "");
            if (exe.Length == 0 || !File.Exists(exe)) { PickGame(); exe = store.Get("game_exe", ""); if (exe.Length == 0 || !File.Exists(exe)) return; }
            string memory = MemoryCheck.Warning();
            if (memory != null && MessageBox.Show(this, memory, "SixSeven", MessageBoxButtons.YesNo, MessageBoxIcon.Warning, MessageBoxDefaultButton.Button2) != DialogResult.Yes) return;
            Dictionary<string, string> env = Settings.Environment_(store, card);
            env["SIXSEVEN_GAME_DIR"] = Path.GetDirectoryName(exe);
            string console = Settings.SeriesS(store) ? "series-s" : "series-x";
            preparation = new PreparationProcess();
            loading = new LoadingForm();
            loading.Skipped += delegate { preparation.Stop(cancel: false); };
            loading.Cancelled += delegate { preparation.Stop(cancel: true); EndProcess(game); };
            loading.Show();
            Hide();
            Thread t = new Thread(delegate() { Prepare(exe, console, env); });
            t.IsBackground = true;
            t.Start();
        }

        void Ui(Action a)
        {
            try { if (IsHandleCreated) BeginInvoke(a); }
            catch (InvalidOperationException) { }
        }

        void Stage(string stage, string detail, int done, int total)
        {
            Ui(delegate { if (loading != null) loading.Show_(stage, detail, done, total); });
        }

        // (Worker thread.) Use the runtime's probe for both missing and invalid local copies.
        bool PrepareD3d12(Dictionary<string, string> env)
        {
            if (!D3d12Check.Windows10()) return true;
            string sdkLog = Path.Combine(Store.LogDir, "get-d3d12.log");
            File.WriteAllText(sdkLog, "");
            Stage("Checking the Direct3D 12 runtime", "", -1, 0);
            int check = RunTool("check-d3d12", env, sdkLog, delegate(string line) { });
            if (!preparation.Cancelled && check == 0) return true;
            string message = "Microsoft's Direct3D 12 runtime could not be checked (see get-d3d12.log under Logs).";
            if (!preparation.Cancelled && check == 1)
            {
                bool install = (bool)Invoke(new Func<bool>(delegate
                {
                    return !preparation.Cancelled &&
                        MessageBox.Show(loading, D3d12Check.Question, "SixSeven", MessageBoxButtons.YesNo, MessageBoxIcon.Question) == DialogResult.Yes;
                }));
                message = "Windows 10 needs Microsoft's Direct3D 12 runtime beside sixseven.exe.";
                if (install)
                {
                    Stage("Fetching Microsoft's Direct3D 12 runtime", "Downloading the signed runtime from nuget.org.", -1, 0);
                    int got = RunTool("get-d3d12", env, sdkLog, delegate(string line) { });
                    if (!preparation.Cancelled && got == 0) return true;
                    message = "Microsoft's Direct3D 12 runtime could not be installed (see get-d3d12.log under Logs).";
                }
            }
            Ui(delegate { BackToLauncher(preparation.Cancelled ? "Cancelled." : message); });
            return false;
        }

        // The runtime owns shader and pipeline preparation for this release.
        void Prepare(string exe, string console, Dictionary<string, string> env)
        {
            try
            {
                Directory.CreateDirectory(Store.LogDir);
                ControlSet.MigrateRuntimeBindings();
                if (!PrepareD3d12(env)) return;
                if (preparation.Cancelled) { Ui(delegate { BackToLauncher("Cancelled."); }); return; }
                if (prepareOnly)
                {
                    string prepLog = Path.Combine(Store.LogDir, "prepare.log");
                    File.WriteAllText(prepLog, "");
                    int code = RunTool("config", env, prepLog, delegate(string line) { });
                    Ui(delegate { if (code == 0) Application.Exit(); else BackToLauncher("Configuration failed. See prepare.log in Logs."); });
                    return;
                }
                string runtimeHash = RuntimeHash(RuntimeExecutable);
                Stage("Starting the title", "The runtime prepares shaders and pipelines. F9 shows performance and F10 opens settings in game.", -1, 0);
                Ui(delegate { Start(exe, console, env, runtimeHash); });
            }
            catch (Exception e)
            {
                string text = e.Message;
                Ui(delegate { BackToLauncher("Could not prepare: " + text); });
            }
        }

        internal static string QuotePath(string path)
        {
            // A trailing backslash must be escaped so it cannot escape the closing quote.
            int trailing = path.Length - path.TrimEnd(new[] { '\\' }).Length;
            return "\"" + path + new string('\\', trailing) + "\"";
        }

        internal static string RuntimeHash(string path)
        {
            using (FileStream runtime = File.OpenRead(path))
            using (SHA256 sha = new SHA256CryptoServiceProvider())
                return BitConverter.ToString(sha.ComputeHash(runtime)).Replace("-", "").ToLowerInvariant();
        }

        internal static string ShaderPreparationStamp(string folder, string line)
        {
            const string prefix = "cache_dir   : ";
            if (!line.StartsWith(prefix, StringComparison.Ordinal) || line.Length == prefix.Length) return "";
            string cache = Path.GetFullPath(Path.Combine(folder, line.Substring(prefix.Length)));
            return Path.Combine(cache, "shaders", "launcher-prepared.txt");
        }

        internal static bool HasShaderPreparation(string file, string stamp)
        {
            if (file.Length == 0) return false;
            try { return File.ReadAllText(file) == stamp; }
            catch (IOException) { return false; }
            catch (UnauthorizedAccessException) { return false; }
        }

        internal static Dictionary<string, string> RuntimeEnvironment(Store store, Dictionary<string, string> launch)
        {
            var runtime = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            foreach (string key in new[] { "GAME_DIR", "DATA_DIR", "GAMERTAG", "LOG", "BENCH_CSV", "BENCH_CPU_MODEL", "BENCH_RAM_GIB", "BENCH_WINDOWS_BUILD" })
            {
                string value;
                if (launch.TryGetValue("SIXSEVEN_" + key, out value)) runtime["LARP_" + key] = value;
            }
            runtime["LARP_CACHE_DIR"] = Settings.RuntimeCacheDir(store);
            if (store.Get("dred", "off") == "on") runtime["LARP_D3D12_DRED"] = "1";
            runtime["LARP_LAZY_PIPELINES"] = store.Get("warmup", "full") == "selective" ? "1" : "0";
            string resolution = store.Get("resolution", "1440");
            runtime["LARP_RESOLUTION"] = resolution == "4k" ? "3840x2160" : resolution == "1080" ? "1920x1080" : "2560x1440";
            string display;
            runtime["LARP_DISPLAY_MODE"] = launch.TryGetValue("SIXSEVEN_DISPLAY", out display) ? display : "fullscreen";
            runtime["LARP_UPSCALER"] = "off";
            if (Settings.Diag(store)) runtime["LARP_CAPTURE"] = Settings.CaptureDir;
            if (store.Get("framegen", "0") == "lossless") runtime["LARP_NO_TEARING"] = "1";
            string adapter;
            if (launch.TryGetValue("SIXSEVEN_ADAPTER", out adapter)) runtime["LARP_ADAPTER"] = adapter;
            string fps = store.Get("fps", "title");
            if (fps != "title") runtime["LARP_FRAME_RATE"] = fps;
            runtime["LARP_TEXTURE_DETAIL"] = store.Get("textures", "auto") == "ondemand" ? "1 level down" : "full";
            runtime["LARP_NO_MODS"] = "1";
            runtime["LARP_CONTROLS_INI"] = ControlSet.RuntimePath;

            string dlss;
            if (launch.TryGetValue("SIXSEVEN_DLSS_MODE", out dlss))
            {
                runtime["LARP_UPSCALER"] = "dlss";
                runtime["LARP_UPSCALER_SCALE"] = dlss == "dlaa" ? "native" : dlss;
                string streamline;
                if (launch.TryGetValue("SIXSEVEN_STREAMLINE_DIR", out streamline))
                {
                    runtime["LARP_DLSS_PATH"] = streamline;
                    runtime["LARP_STREAMLINE_DIR"] = streamline;
                }
            }
            runtime["LARP_FRAME_GENERATION"] = "off";
            if (launch.ContainsKey("SIXSEVEN_FSR_FRAMEGEN"))
            {
                string fidelityFx = Settings.FidelityFxDir(store);
                bool hasDlss = runtime["LARP_UPSCALER"] == "dlss";
                if (Settings.FidelityFxProblem(fidelityFx, hasDlss) == null)
                {
                    runtime["LARP_FSR_PATH"] = fidelityFx;
                    runtime["LARP_FRAME_GENERATION"] = "2x";
                    runtime["LARP_FRAME_GENERATOR"] = "fsr";
                    if (!hasDlss)
                    {
                        runtime["LARP_UPSCALER"] = "fsr";
                        runtime["LARP_UPSCALER_SCALE"] = "quality";
                    }
                }
            }
            else if (launch.ContainsKey("SIXSEVEN_FRAMEGEN"))
            {
                string frames;
                runtime["LARP_FRAME_GENERATION"] = (launch.TryGetValue("SIXSEVEN_FRAMEGEN_FRAMES", out frames) ? frames : "2") + "x";
                runtime["LARP_FRAME_GENERATOR"] = "dlss";
                runtime["LARP_FG_BACKEND"] = "streamline";
            }
            // Only explicitly entered switches carry over. The previous base used
            // different memory and rendering defaults.
            foreach (var item in Settings.Switches(store))
            {
                string name = item.Key.Substring("SIXSEVEN_".Length);
                if (name == "FIDELITYFX_DIR" || name == "CACHE_DIR") continue;
                if (name == "FSR_PATH" && launch.ContainsKey("SIXSEVEN_FSR_FRAMEGEN")) continue;
                if (name.StartsWith("LARP_", StringComparison.OrdinalIgnoreCase)) name = name.Substring(5);
                runtime["LARP_" + name] = item.Value;
            }
            return runtime;
        }

        ProcessStartInfo Info(string exe, string arguments, string folder, Dictionary<string, string> env)
        {
            ProcessStartInfo i = new ProcessStartInfo(exe, arguments);
            i.UseShellExecute = false; i.CreateNoWindow = true;
            i.RedirectStandardOutput = true; i.RedirectStandardError = true;
            i.StandardOutputEncoding = Encoding.UTF8; i.StandardErrorEncoding = Encoding.UTF8;
            i.WorkingDirectory = folder;
            // Start with settings selected by the launcher.
            List<string> old = new List<string>();
            foreach (System.Collections.DictionaryEntry e in i.EnvironmentVariables)
                if (e.Key.ToString().StartsWith("SIXSEVEN_", StringComparison.OrdinalIgnoreCase) || e.Key.ToString().StartsWith("LARP_", StringComparison.OrdinalIgnoreCase)) old.Add(e.Key.ToString());
            foreach (string k in old) i.EnvironmentVariables.Remove(k);
            foreach (KeyValuePair<string, string> p in RuntimeEnvironment(store, env)) i.EnvironmentVariables[p.Key] = p.Value;
            return i;
        }

        internal static string ProcessorName()
        {
            try
            {
                using (RegistryKey key = Registry.LocalMachine.OpenSubKey(@"HARDWARE\DESCRIPTION\System\CentralProcessor\0"))
                {
                    return key == null ? "" : Convert.ToString(key.GetValue("ProcessorNameString", "")).Trim();
                }
            }
            catch (Exception) { return ""; }
        }

        internal static string RunSettings(string console, IDictionary<string, string> env)
        {
            Func<string, string, string> setting = delegate(string key, string fallback)
            {
                string value;
                return env.TryGetValue(key, out value) && value.Length > 0 ? value : fallback;
            };
            return string.Format(CultureInfo.InvariantCulture,
                "console={0}; display={1}; requested_output_mode={2}; native_1440p={3}; render_1080p={4}; " +
                "frame_interval_ms={5}; dlss_requested={6}; dlss_mode={7}; dlss_fg_requested={8}; fsr_fg_requested={9}; vram_limit_mib={10}",
                console, setting("SIXSEVEN_DISPLAY", "fullscreen"), setting("SIXSEVEN_DISPLAY_MODE", "profile default"),
                setting("SIXSEVEN_NATIVE_1440P", "0"), setting("SIXSEVEN_RENDER_1080P", "0"),
                setting("SIXSEVEN_FRAME_INTERVAL_MS", "title default"), setting("SIXSEVEN_DLSS", "0"),
                setting("SIXSEVEN_DLSS_MODE", "default"), setting("SIXSEVEN_FRAMEGEN", "0"),
                setting("SIXSEVEN_FSR_FRAMEGEN", "0"), setting("SIXSEVEN_VRAM_BUDGET_MB", "auto"));
        }

        int RunTool(string arguments, Dictionary<string, string> env, string logFile, Action<string> line, bool warming = false)
        {
            object gate = new object();
            using (StreamWriter w = new StreamWriter(logFile, true, new UTF8Encoding(false)))
            using (Process p = new Process())
            {
                w.AutoFlush = true;
                p.StartInfo = Info(RuntimeExecutable, arguments, here, env);
                DataReceivedEventHandler on = delegate(object sender, DataReceivedEventArgs e)
                {
                    if (e.Data == null) return;
                    lock (gate) { w.WriteLine(e.Data); }
                    line(e.Data);
                };
                p.OutputDataReceived += on;
                p.ErrorDataReceived += on;
                lock (gate) { w.WriteLine("> " + Path.GetFileName(p.StartInfo.FileName) + " " + arguments); }
                if (!preparation.Start(p, warming)) return -1;
                try
                {
                    p.BeginOutputReadLine(); p.BeginErrorReadLine();
                    p.WaitForExit();
                    return p.ExitCode;
                }
                finally { preparation.Finished(); }
            }
        }

        // Ends a tool or the game. The processes `sixseven warm` starts end by themselves at their
        // next line once the one that started them is gone.
        static void EndProcess(Process p)
        {
            if (p == null) return;
            try
            {
                if (p.HasExited) return;
                p.Kill();
                p.WaitForExit(5000);
            }
            catch (Exception) { }
        }

        internal static void SetFrameCapture(Store store, Dictionary<string, string> env, string run, string cpu, double ram, int windowsBuild)
        {
            if (store.Get("frame_csv", Settings.FrameCsvDefault) == "on" && !env.ContainsKey("SIXSEVEN_BENCH_CSV"))
                env["SIXSEVEN_BENCH_CSV"] = Path.Combine(Store.LogDir, "frames-" + run + ".csv");
            if (!env.ContainsKey("SIXSEVEN_BENCH_CSV")) return;
            if (cpu.Length > 0) env["SIXSEVEN_BENCH_CPU_MODEL"] = cpu;
            if (ram > 0) env["SIXSEVEN_BENCH_RAM_GIB"] = ram.ToString("0.00", CultureInfo.InvariantCulture);
            if (windowsBuild > 0) env["SIXSEVEN_BENCH_WINDOWS_BUILD"] = windowsBuild.ToString(CultureInfo.InvariantCulture);
        }

        void Start(string exe, string console, Dictionary<string, string> env, string runtimeHash)
        {
            if (preparation.Cancelled) { BackToLauncher("Cancelled."); return; }
            try
            {
                // The last 8 logs are kept.
                string[] old = Directory.GetFiles(Store.LogDir, "sixseven-*.log");
                Array.Sort(old, StringComparer.Ordinal);
                for (int n = 0; n < old.Length - 7; n++) { try { File.Delete(old[n]); } catch (IOException) { } }
                // A capture trigger left by an earlier run (the layer watches the file and does not remove it) would
                // capture this run's first frame, and a run takes one capture: F2 then did nothing (2026-11-29).
                try { File.Delete(Path.Combine(Settings.CaptureDir, "go")); } catch (IOException) { } catch (UnauthorizedAccessException) { }
                // Let the launcher own priority for both startup and live changes.
                string run = DateTime.Now.ToString("yyyyMMdd-HHmmss", CultureInfo.InvariantCulture) + "-" + Guid.NewGuid().ToString("N");
                logPath = Path.Combine(Store.LogDir, "sixseven-" + run + ".log");
                string cpu = ProcessorName();
                int windowsBuild = D3d12Check.WindowsBuild();
                double ram = MemoryCheck.RamGb();
                SetFrameCapture(store, env, run, cpu, ram, windowsBuild);
                log = new StreamWriter(new FileStream(logPath, FileMode.CreateNew, FileAccess.Write, FileShare.Read), new UTF8Encoding(false));
                log.AutoFlush = true;
                List<string> parts = new List<string>();
                foreach (KeyValuePair<string, string> p in RuntimeEnvironment(store, env)) if (p.Key != "LARP_GAME_DIR") parts.Add(p.Key + "=" + p.Value);
                parts.Sort(StringComparer.Ordinal);
                log.WriteLine("# launcher {0}; card: {1}; adapter_vendor=0x{2:X4}; runtime={3}",
                    Application.ProductVersion, card.Description, card.VendorId, Path.GetFileName(RuntimeExecutable));
                log.WriteLine("# runtime_sha256={0}; shader_preparation=runtime-managed", runtimeHash);
                log.WriteLine("# session={0}; launch_utc={1}", run,
                    DateTime.UtcNow.ToString("o", CultureInfo.InvariantCulture));
                log.WriteLine("# system windows_build={0}; cpu={1}; logical_processors={2}; ram_gib={3}",
                    windowsBuild > 0 ? windowsBuild.ToString(CultureInfo.InvariantCulture) : "unknown",
                    cpu.Length > 0 ? cpu : "unknown", Environment.ProcessorCount,
                    ram > 0 ? ram.ToString("0.00", CultureInfo.InvariantCulture) : "unknown");
                log.WriteLine("# settings " + RunSettings(console, env) + "; switches: " + string.Join(" ", parts.ToArray()));
                Process p2 = new Process();
                string budget;
                string budgetArgument = env.TryGetValue("SIXSEVEN_VRAM_BUDGET_MB", out budget) && Regex.IsMatch(budget, @"^[0-9]+$")
                    ? " --card-budget " + budget : "";
                p2.StartInfo = Info(RuntimeExecutable, "run " + QuotePath(exe) + " --console " + console + budgetArgument + " --execute", here, env);
                StreamWriter w = log;
                RuntimeOutput output = new RuntimeOutput();
                runtimeOutput = output;
                outputDrain.Reset();
                DataReceivedEventHandler on = delegate(object sender, DataReceivedEventArgs e)
                {
                    if (e.Data == null)
                    {
                        Interlocked.Decrement(ref output.OpenStreams);
                        return;
                    }
                    string key = GameKeyFromLog(e.Data);
                    if (key != null) Ui(delegate { if (game == p2) GameKey(key); });
                    lock (w)
                    {
                        if (e.Data.StartsWith("Error: ", StringComparison.Ordinal)) output.LastError = e.Data.Substring(7);
                        try { w.WriteLine(e.Data); }
                        catch (ObjectDisposedException) { }
                        catch (IOException) { }
                    }
                };
                p2.OutputDataReceived += on;
                p2.ErrorDataReceived += on;
                p2.Start();
                game = p2;
                p2.BeginOutputReadLine(); p2.BeginErrorReadLine();
                SetPriority();
                window = IntPtr.Zero;
                watch.Start();
            }
            catch (Exception e)
            {
                EndProcess(game);
                BackToLauncher("The title could not be started: " + e.Message);
            }
        }

        void BackToLauncher(string text)
        {
            watch.Stop();
            if (loading != null) { loading.Close(); loading = null; }
            if (menu != null) { menu.Close(); menu = null; }
            if (game != null) { try { game.Dispose(); } catch (Exception) { } game = null; }
            if (log != null) { lock (log) { log.Dispose(); } log = null; }
            runtimeOutput = null;
            window = IntPtr.Zero;
            status.Text = text;
            panel.Fill();
            Show();
            Activate();
        }

        // ---- while the title runs (every 40 ms) ----

        void Watch()
        {
            if (game == null) return;
            if (game.HasExited)
            {
                // A child process may still hold a redirected pipe open.
                // Give queued lines time to arrive without blocking the UI.
                if (!outputDrain.IsRunning) outputDrain.Start();
                if (runtimeOutput != null && Interlocked.CompareExchange(ref runtimeOutput.OpenStreams, 0, 0) > 0
                    && outputDrain.ElapsedMilliseconds < 750) return;
                int code = game.ExitCode;
                string lastError = "";
                if (log != null)
                {
                    try
                    {
                        lock (log)
                        {
                            log.WriteLine("# runtime_exit_utc={0}; exit_code=0x{1:X8}",
                                DateTime.UtcNow.ToString("o", CultureInfo.InvariantCulture), code);
                            if (runtimeOutput != null && !string.IsNullOrEmpty(runtimeOutput.LastError))
                                lastError = "\n\n" + runtimeOutput.LastError + "\n\n";
                        }
                    }
                    catch (IOException) { }
                }
                if (quitting) { Application.Exit(); return; }
                BackToLauncher(window == IntPtr.Zero
                    ? "The title ended before its window appeared (code " + code + ")." + lastError + " The rest is at the end of the newest log (Logs)."
                    : "The title ended (code " + code + "). Log: " + Path.GetFileName(logPath));
                return;
            }
            if (window == IntPtr.Zero)
            {
                game.Refresh();
                IntPtr h = game.MainWindowHandle;
                if (h == IntPtr.Zero) return;
                window = h;
                if (loading != null) { loading.Close(); loading = null; }
            }
        }

        internal static string GameKeyFromLog(string line)
        {
            const string prefix = "sixseven-key ";
            return line.StartsWith(prefix, StringComparison.Ordinal) ? line.Substring(prefix.Length).Trim() : null;
        }

        // A key the game's window was given (its line "sixseven-key F1" on standard output).
        void GameKey(string key)
        {
            if (game == null) return;
            if (key == "F1")
            {
                if (menu != null && menu.Visible) CloseMenu();
                else OpenMenu();
            }
            // F2 (diagnostics build): the frame being drawn is saved.
            else if (key == "F2" && Settings.Diag(store))
            {
                try
                {
                    Directory.CreateDirectory(Settings.CaptureDir);
                    File.WriteAllText(Path.Combine(Settings.CaptureDir, "go"), "go");
                    File.AppendAllText(Path.Combine(Settings.CaptureDir, "notes.txt"), DateTime.Now.ToString("yyyy-MM-dd HH:mm:ss") + " F2, log " + Path.GetFileName(logPath) + "\r\n");
                }
                catch (IOException) { }
            }
        }

        void SetPriority()
        {
            if (game == null) return;
            try
            {
                string p = store.Get("priority", "normal");
                game.PriorityClass = p == "high" ? ProcessPriorityClass.High : p == "above" ? ProcessPriorityClass.AboveNormal : ProcessPriorityClass.Normal;
            }
            catch (Exception) { }
        }

        void OpenMenu()
        {
            if (menu == null)
            {
                menu = new MenuForm(store, card);
                menu.Back += CloseMenu;
                menu.Changed += delegate(Opt o)
                {
                    if (o.Key == "priority") SetPriority();
                };
                menu.Restart += delegate { RestartGame(); };
                menu.Quit += delegate { quitting = true; EndGame(); };
            }
            menu.Refill();
            PlaceMenu();
            menu.Show();
            menu.Activate();
        }

        void PlaceMenu()
        {
            Rectangle m = window != IntPtr.Zero ? Screen.FromHandle(window).Bounds : Screen.PrimaryScreen.Bounds;
            menu.Location = new Point(m.Left + (m.Width - menu.Width) / 2, m.Top + (m.Height - menu.Height) / 2);
        }

        void CloseMenu()
        {
            if (menu != null) menu.Hide();
            if (window != IntPtr.Zero) Native.SetForegroundWindow(window);
        }

        // Asks the window to close, then ends the process (the title has no way out of its own).
        void EndGame()
        {
            if (menu != null) menu.Hide();
            Process p = game;
            if (p == null) return;
            try
            {
                if (!p.HasExited) { p.CloseMainWindow(); if (!p.WaitForExit(2500)) EndProcess(p); p.WaitForExit(5000); }
            }
            catch (Exception) { }
        }

        void RestartGame()
        {
            EndGame();
            BackToLauncher("");
            Play();
        }
    }

    static class Program
    {
        [STAThread]
        static int Main(string[] args)
        {
            bool startupCheck = args.Length == 1 && args[0] == "--check-startup";
            try
            {
                Native.SetProcessDPIAware();
                Application.EnableVisualStyles();
                Application.SetCompatibleTextRenderingDefault(false);
                if (startupCheck)
                {
                    Application.SetUnhandledExceptionMode(UnhandledExceptionMode.ThrowException);
                    using (MainForm form = new MainForm(args, true)) Application.Run(form);
                    return 0;
                }
                bool first;
                using (Mutex one = new Mutex(true, "SixSevenLauncher-7c1e", out first))
                {
                    if (!first)
                    {
                        MessageBox.Show("SixSeven is running already (press F10 in the game for its settings).", "SixSeven", MessageBoxButtons.OK, MessageBoxIcon.Information);
                        return 0;
                    }
                    Application.Run(new MainForm(args, false));
                }
                return 0;
            }
            catch (Exception error)
            {
                string path = StartupLog(error);
                if (!startupCheck)
                {
                    string detail = path == null ? error.Message : error.Message + "\n\nStartup log: " + path;
                    try { MessageBox.Show(detail, "SixSeven could not open", MessageBoxButtons.OK, MessageBoxIcon.Error); }
                    catch (Exception) { }
                }
                return 1;
            }
        }

        static string StartupLog(Exception error)
        {
            try
            {
                Directory.CreateDirectory(Store.LogDir);
                string path = Path.Combine(Store.LogDir, "launcher-startup.log");
                File.AppendAllText(path, DateTimeOffset.Now.ToString("o", CultureInfo.InvariantCulture) +
                    Environment.NewLine + error.ToString() + Environment.NewLine);
                return path;
            }
            catch (Exception) { return null; }
        }
    }
}
