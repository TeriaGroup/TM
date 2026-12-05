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
        Thread worker, cpu, paging;
        Host() { ServiceName = ServiceId; CanStop = true; AutoLog = false; }
        protected override void OnStart(string[] args) {
            cpu = new Thread(delegate() { CpuEndpoint.Run(cpuStop); });
            cpu.IsBackground = true;
            cpu.Start();
            paging = new Thread(delegate() { PagingEndpoint.Run(cpuStop); });
            paging.IsBackground = true;
            paging.Start();
            worker = new Thread(delegate() { Publish(GlobalName,true,null); });
            worker.IsBackground = true;
            worker.Start();
        }
        internal static void RunSensor(WaitHandle stop,Action run) {
            while(!stop.WaitOne(0)){
                try {run();}
                catch(IOException){} catch(UnauthorizedAccessException){} catch(WaitHandleCannotBeOpenedException){}
                // A failed endpoint must not take the other publishers down or spin.
                if(stop.WaitOne(2000))break;
            }
        }
        protected override void OnStop() {
            stop.Set(); cpuStop.Set();
            if (cpu != null && !cpu.Join(3000)) { RequestAdditionalTime(10000); cpu.Join(10000); }
            if (paging != null && !paging.Join(3000)) { RequestAdditionalTime(10000); paging.Join(10000); }
            if (worker != null) worker.Join(3500);
        }
        static bool Admin { get { return new WindowsPrincipal(WindowsIdentity.GetCurrent()).IsInRole(WindowsBuiltInRole.Administrator); } }
        void Publish(string name, bool service, Process parent) {
            using(var collector=new Collector(service,!service)) {
                Thread die=null,controller=null;
                if(service) {
                    die=new Thread(delegate(){
                        RunSensor(stop,()=>SensorEndpoint.Run(name+".Hotspot",true,stop,()=>true,collector.ReadHotspot));
                    });
                    die.IsBackground=true;
                    die.Start();
                    controller=new Thread(delegate(){
                        RunSensor(stop,()=>SensorEndpoint.Run(name+".Controller",true,stop,()=>true,collector.ReadController));
                    });
                    controller.IsBackground=true;
                    controller.Start();
                }
                try {
                    if(service) RunSensor(stop,()=>SensorEndpoint.Run(name,true,stop,()=>true,collector.Read));
                    else SensorEndpoint.Run(name,false,stop,()=>!parent.HasExited,collector.Read);
                } finally {
                    if(die!=null){stop.Set();die.Join();controller.Join();}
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
                    using(var h=new Host()) h.Publish(@"Local\Dufa.TM.Sensors.v1."+pid,false,parent);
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
