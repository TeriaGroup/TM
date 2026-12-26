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
        [DllImport("kernel32.dll",SetLastError=true)] static extern bool SetDefaultDllDirectories(uint flags);
        readonly ManualResetEvent stop = new ManualResetEvent(false);
        readonly ManualResetEvent cpuStop = new ManualResetEvent(false);
        ManualResetEvent generalStop;
        Thread worker, cpu, paging, network, watchdog;
        Host() { ServiceName = ServiceId; CanStop = true; AutoLog = false; generalStop = new ManualResetEvent(false); }
        internal static Thread RestartStalled(Thread current, ManualResetEvent cancellation, ManualResetEvent fresh, Action<ManualResetEvent> launch) {
            cancellation.Set();
            if (current != null && !current.Join(3000)) {
                // A hung native sensor call cannot be cancelled; leave that
                // thread alone and run a fresh Collector on a new thread.
                var orphan = current;
                var abandoned = new Thread(delegate() { orphan.Join(); cancellation.Close(); });
                abandoned.IsBackground = true;
                abandoned.Start();
            } else cancellation.Close();
            var started = new Thread(delegate() { launch(fresh); });
            started.IsBackground = true;
            started.Start();
            return started;
        }
        void StartGeneral(bool service, Process parent, string name) {
            var previous = generalStop;
            var fresh = new ManualResetEvent(false);
            worker = RestartStalled(worker,previous,fresh,token=>Publish(name,service,parent,token));
            generalStop = fresh;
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
            StartGeneral(true,null,GlobalName);
            watchdog = new Thread(delegate() {
                while(!stop.WaitOne(5000)) {
                    if(SensorWire.AgeMs(GlobalName)>20000) StartGeneral(true,null,GlobalName);
                }
            });
            watchdog.IsBackground = true;
            watchdog.Start();
        }
        protected override void OnStop() {
            stop.Set(); cpuStop.Set(); generalStop.Set();
            if (cpu != null && !cpu.Join(3000)) { RequestAdditionalTime(10000); cpu.Join(10000); }
            if (paging != null && !paging.Join(3000)) { RequestAdditionalTime(10000); paging.Join(10000); }
            if (network != null && !network.Join(3000)) { RequestAdditionalTime(10000); network.Join(10000); }
            if (worker != null && !worker.Join(3500)) worker.Interrupt();
        }
        static bool Admin { get { return new WindowsPrincipal(WindowsIdentity.GetCurrent()).IsInRole(WindowsBuiltInRole.Administrator); } }
        void Publish(string name, bool service, Process parent, ManualResetEvent generalStop) {
            using(var collector=new Collector(service,!service)) {
                Thread die=null,controller=null;
                if(service) {
                    die=new Thread(delegate(){
                        SensorEndpoint.RunService(stop,()=>SensorEndpoint.Run(name+".Hotspot",true,stop,()=>true,collector.ReadHotspot));
                    });
                    die.IsBackground=true;
                    die.Start();
                    controller=new Thread(delegate(){
                        SensorEndpoint.RunService(stop,()=>SensorEndpoint.Run(name+".Controller",true,stop,()=>true,collector.ReadController));
                    });
                    controller.IsBackground=true;
                    controller.Start();
                }
                var alive=service ? (Func<bool>)(()=>!generalStop.WaitOne(0)) : (()=>!parent.HasExited);
                try {
                    if(service) SensorEndpoint.RunService(generalStop,()=>SensorEndpoint.Run(name,true,generalStop,alive,collector.Read));
                    else SensorEndpoint.Run(name,false,generalStop,alive,collector.Read);
                } finally {
                    if(die!=null){generalStop.Set();stop.Set();die.Join();controller.Join();}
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
                } else if(args.Length==2 && args[0]=="--user") {
                    int pid;
                    var installed=Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),"TM Task Manager","sensors");
                    if((Admin && !String.Equals(AppDomain.CurrentDomain.BaseDirectory.TrimEnd('\\'),installed,StringComparison.OrdinalIgnoreCase)) ||
                       !int.TryParse(args[1],out pid) || pid<=0) return 2;
                    using(var parent=Process.GetProcessById(pid))
                    using(var h=new Host()) h.Publish(@"Local\Dufa.TM.Sensors.v1."+pid,false,parent,h.generalStop);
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
