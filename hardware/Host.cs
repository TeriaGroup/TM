// TM's one-way hardware publisher. The GUI can request a refresh, never a hardware operation.
using System;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.Principal;
using System.ServiceProcess;
using System.Threading;

namespace TM.Hardware {
    internal sealed class Host : ServiceBase {
        internal const string ServiceId = "TMHardwareSensors";
        internal const string GlobalName = @"Global\Dufa.TM.Sensors.v1";
        internal const long StallThresholdMs = 20000;
        [DllImport("kernel32.dll",SetLastError=true)] static extern bool SetDefaultDllDirectories(uint flags);
        [DllImport("kernel32.dll",ExactSpelling=true)] static extern IntPtr GetCurrentProcess();
        [DllImport("kernel32.dll",ExactSpelling=true,SetLastError=true)] static extern bool TerminateProcess(IntPtr process, uint exitCode);
        static void TerminateSelf() { TerminateProcess(GetCurrentProcess(), 1); }
        readonly ManualResetEvent stop = new ManualResetEvent(false);
        readonly ManualResetEvent cpuStop = new ManualResetEvent(false);
        readonly ManualResetEvent generalStop = new ManualResetEvent(false);
        Thread worker, cpu, paging, network;
        Host() { ServiceName = ServiceId; CanStop = true; AutoLog = false; }
        internal static bool AnyStalled(string[] endpoints, long thresholdMs) {
            foreach (var endpoint in endpoints) {
                if (SensorWire.InFlightMs(endpoint) > thresholdMs) return true;
            }
            return false;
        }
        internal static void RunWatchdog(WaitHandle stop, string[] endpoints, long thresholdMs, int pollMs, Action onStall) {
            while (!stop.WaitOne(pollMs)) {
                if (AnyStalled(endpoints, thresholdMs)) {
                    onStall();
                    return;
                }
            }
        }
        static Thread StartWatchdog(WaitHandle stop, string[] endpoints, long thresholdMs, int pollMs, Action onStall) {
            var thread = new Thread(delegate() { RunWatchdog(stop, endpoints, thresholdMs, pollMs, onStall); });
            thread.IsBackground = true;
            thread.Start();
            return thread;
        }
        static void StartParentInputWatcher(ManualResetEvent cancel, Action onHung) {
            var thread = new Thread(delegate() {
                try {
                    using (var input = Console.OpenStandardInput()) {
                        while (input.ReadByte() != -1) { }
                    }
                } catch { }
                cancel.Set();
                Thread.Sleep(5000);
                onHung();
            });
            thread.IsBackground = true;
            thread.Start();
        }
        internal static void Supervise(WaitHandle stop, Func<Process> launch, Action<Process> stopChild, int retryMs) {
            int failures = 0;
            while (!stop.WaitOne(0)) {
                var started = Stopwatch.StartNew();
                Process child = null;
                try {
                    child = launch();
                    while (child != null && !stop.WaitOne(0)) {
                        if (child.WaitForExit(250)) break;
                    }
                    if (child != null && stop.WaitOne(0) && !child.HasExited) stopChild(child);
                } catch {
                } finally {
                    if (child != null) {
                        try { if (!child.HasExited) child.Kill(); } catch { }
                        child.Dispose();
                    }
                }
                if (stop.WaitOne(0)) break;
                if (started.ElapsedMilliseconds >= 60000) failures = 0;
                else failures = Math.Min(failures + 1, 4);
                int delay = failures <= 1 ? retryMs : Math.Min(10000, retryMs * (1 << (failures - 1)));
                if (stop.WaitOne(delay)) break;
            }
        }
        static Process LaunchCollector() {
            using (var self = Process.GetCurrentProcess()) {
                var info = new ProcessStartInfo {
                    FileName = typeof(Host).Assembly.Location,
                    Arguments = "--collector " + self.Id,
                    WorkingDirectory = AppDomain.CurrentDomain.BaseDirectory,
                    UseShellExecute = false,
                    CreateNoWindow = true,
                    RedirectStandardInput = true,
                };
                return Process.Start(info);
            }
        }
        static void StopCollector(Process child) {
            try { child.StandardInput.Close(); } catch { }
            try {
                if (!child.WaitForExit(3000)) {
                    child.Kill();
                    child.WaitForExit(2000);
                }
            } catch { }
        }
        protected override void OnStart(string[] args) {
            cpu = new Thread(delegate() { CpuEndpoint.Run(cpuStop); });
            cpu.IsBackground = true;
            cpu.Start();
            paging = new Thread(delegate() { PagingEndpoint.Run(cpuStop); });
            paging.IsBackground = true;
            paging.Start();
            network = new Thread(delegate() { NetworkEndpoint.Run(cpuStop); });
            network.IsBackground = true;
            network.Start();
            worker = new Thread(delegate() { Supervise(stop, LaunchCollector, StopCollector, 1000); });
            worker.IsBackground = true;
            worker.Start();
        }
        protected override void OnStop() {
            stop.Set(); cpuStop.Set();
            if (cpu != null && !cpu.Join(3000)) { RequestAdditionalTime(10000); cpu.Join(10000); }
            if (paging != null && !paging.Join(3000)) { RequestAdditionalTime(10000); paging.Join(10000); }
            if (network != null && !network.Join(3000)) { RequestAdditionalTime(10000); network.Join(10000); }
            if (worker != null && !worker.Join(3500)) { RequestAdditionalTime(10000); worker.Join(6000); }
        }
        static bool Admin { get { return new WindowsPrincipal(WindowsIdentity.GetCurrent()).IsInRole(WindowsBuiltInRole.Administrator); } }
        static bool IsLocalSystem {
            get {
                using (var identity = WindowsIdentity.GetCurrent()) {
                    return identity.User != null && identity.User.IsWellKnown(WellKnownSidType.LocalSystemSid);
                }
            }
        }
        void Publish(string name, bool service, Process parent, ManualResetEvent cancel) {
            using(var collector=new Collector(service,!service)) {
                Thread die=null,controller=null;
                Func<bool> childAlive=()=>!cancel.WaitOne(0);
                if(service) {
                    die=new Thread(delegate(){
                        SensorEndpoint.RunService(cancel,()=>SensorEndpoint.Run(name+".Hotspot",true,cancel,childAlive,collector.ReadHotspot));
                    });
                    die.IsBackground=true;
                    die.Start();
                    controller=new Thread(delegate(){
                        SensorEndpoint.RunService(cancel,()=>SensorEndpoint.Run(name+".Controller",true,cancel,childAlive,collector.ReadController));
                    });
                    controller.IsBackground=true;
                    controller.Start();
                }
                Func<bool> alive=()=>{
                    if(cancel.WaitOne(0)) return false;
                    if(parent!=null) {
                        try { if(parent.HasExited){cancel.Set();return false;} }
                        catch { cancel.Set();return false; }
                    }
                    return true;
                };
                try {
                    if(service) SensorEndpoint.RunService(cancel,()=>SensorEndpoint.Run(name,true,cancel,alive,collector.Read));
                    else SensorEndpoint.Run(name,false,cancel,alive,collector.Read);
                } finally {
                    cancel.Set();
                    if(die!=null) die.Join(3000);
                    if(controller!=null) controller.Join(3000);
                }
            }
        }
        static int Main(string[] args) {
            try {
                if(!SetDefaultDllDirectories(0x200 | 0x800)) return 1; // application directory and System32
                if(args.Length==1 && args[0]=="--once") {
                    using(var c=new Collector(Admin,true)) {
                        c.Read(); Thread.Sleep(1100);
                        c.WaitForInventory(25000);
                        Console.OpenStandardOutput().WriteWithNewline(SensorWire.Encode(c.Read()));
                    }
                } else if(args.Length==2 && args[0]=="--collector") {
                    int pid;
                    if(!IsLocalSystem || !int.TryParse(args[1],out pid) || pid<=0) return 2;
                    using(var parent=Process.GetProcessById(pid))
                    using(var h=new Host()) {
                        StartParentInputWatcher(h.generalStop, TerminateSelf);
                        var endpoints=new[]{GlobalName,GlobalName+".Hotspot",GlobalName+".Controller"};
                        var watchdog=StartWatchdog(h.generalStop,endpoints,StallThresholdMs,2000,TerminateSelf);
                        try { h.Publish(GlobalName,true,parent,h.generalStop); }
                        finally { h.generalStop.Set(); watchdog.Join(1000); }
                    }
                } else if(args.Length==2 && args[0]=="--user") {
                    int pid;
                    var installed=Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),"TM Task Manager","sensors");
                    if((Admin && !String.Equals(AppDomain.CurrentDomain.BaseDirectory.TrimEnd('\\'),installed,StringComparison.OrdinalIgnoreCase)) ||
                       !int.TryParse(args[1],out pid) || pid<=0) return 2;
                    string localName=@"Local\Dufa.TM.Sensors.v1."+pid;
                    using(var parent=Process.GetProcessById(pid))
                    using(var h=new Host()) {
                        var watchdog=StartWatchdog(h.generalStop,new[]{localName},StallThresholdMs,2000,TerminateSelf);
                        try { h.Publish(localName,false,parent,h.generalStop); }
                        finally { h.generalStop.Set(); watchdog.Join(1000); }
                    }
                } else if(args.Length==0) ServiceBase.Run(new Host());
                else return 2;
                return 0;
            } catch(Exception e) { Console.Error.WriteLine(e.GetType().Name+": "+e.Message); return 1; }
        }
    }
    internal static class Output {
        public static void WriteWithNewline(this Stream stream, byte[] data) { stream.Write(data,0,data.Length);stream.WriteByte(10);stream.Flush(); }
    }
}
