using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.Linq;
using System.ServiceProcess;
using System.Threading;
using System.Threading.Tasks;
using LibreHardwareMonitor.Hardware;
using LibreHardwareMonitor.Hardware.Gpu;
using LibreHardwareMonitor.Hardware.Cpu;

namespace TM.Hardware {
    internal sealed class Inventory {
        internal readonly long Stamp=Collector.Now;
        internal readonly List<Dump> Spd=new List<Dump>();
        internal readonly List<Channel> Firmware=new List<Channel>();
        internal readonly List<DimmVoltage> Power=new List<DimmVoltage>();
    }
    internal sealed class Collector : IDisposable {
        readonly bool privileged,graphics;
        Computer computer;
        readonly RyzenTimings trained=new RyzenTimings();
        volatile CpuId controllerId;
        Frame recentController;
        readonly NvidiaThermals nvidia=new NvidiaThermals();
        string mode;
        long openedMs=-1, lastSampleMs=-1, inventoryAtMs=-1;
        Task<Inventory> inventory;
        readonly CancellationTokenSource closing=new CancellationTokenSource();
        internal Collector(bool privileged,bool graphics) { this.privileged=privileged;this.graphics=graphics; }
        internal static long Now { get { return SensorWire.Now; } }
        static bool DriverRunning() {
            try { using(var sc=new ServiceController("PawnIO")) return sc.Status==ServiceControllerStatus.Running; }
            catch(InvalidOperationException) { return false; }
        }
        // Does not open the CPU/GPU monitoring library or queue a memory inventory.
        internal Frame ReadHotspot() {
            var f=new Frame{mode=privileged && DriverRunning()?"driver":"driver-missing",memory="unavailable",nvidia="unavailable"};
            if(f.mode=="driver")nvidia.Read(f,false);
            else nvidia.Dispose();
            f.stamp=Now;
            return f;
        }
        // Also served on its own refresh event: a slow general hardware poll must
        // not hold up clocks. Both routes reuse the same reader, never concurrently.
        internal Frame ReadController() {
            var f=new Frame{mode=privileged && DriverRunning()?"driver":"driver-missing",memory="unavailable"};
            if(f.mode=="driver") SampleController(f);
            f.stamp=Now;
            return f;
        }
        void SampleController(Frame frame) {
            if(!Monitor.TryEnter(trained))return;
            try {
                var id=controllerId;
                if(id==null)return;
                long at=Now;
                if(recentController==null || at<recentController.memory_sample_ms || at-recentController.memory_sample_ms>=500) {
                    var fresh=new Frame{memory_sample_ms=at};
                    trained.Read(fresh,id);
                    recentController=fresh;
                }
                frame.channels.AddRange(recentController.channels);
                frame.memory_sample_ms=recentController.memory_sample_ms;
            } finally { Monitor.Exit(trained); }
        }
        void Open() {
            long nowMs=SensorWire.MonoMs;
            // Never publish the library's placeholder CPU values when the driver is unavailable.
            string next=!privileged?"user": DriverRunning()?"driver":"driver-missing";
            if(computer!=null && (next==mode || (inventory!=null && !inventory.IsCompleted))) return;
            if(computer!=null) {controllerId=null;lock(trained){trained.Dispose();recentController=null;}nvidia.Dispose();computer.Close();computer=null;inventory=null;}
            if(mode==next && openedMs>=0 && nowMs-openedMs<10000) return;
            openedMs=nowMs;mode=next;lastSampleMs=-1;
            var c=new Computer{IsGpuEnabled=graphics,IsCpuEnabled=mode=="driver",IsMemoryEnabled=mode=="driver"};
            try { c.Open();computer=c; } catch { c.Close(); }
        }
        static void Add(Frame f,string owner,string dev,string name,string key,string unit,double v) {
            if(f.channels.Count<384 && !double.IsNaN(v) && !double.IsInfinity(v))
                f.channels.Add(new Channel{owner=owner,device=dev??"",name=name??"",key=key,unit=unit,value=v});
        }
        static string Digits(string text,string prefix,string suffix) {
            if(!text.StartsWith(prefix,StringComparison.Ordinal)||!text.EndsWith(suffix,StringComparison.Ordinal)||text.Length<=prefix.Length+suffix.Length) return null;
            var s=text.Substring(prefix.Length,text.Length-prefix.Length-suffix.Length);int n;
            return int.TryParse(s,NumberStyles.None,CultureInfo.InvariantCulture,out n)&&n>=0&&n<=255?n.ToString(CultureInfo.InvariantCulture):null;
        }
        internal static void Cpu(Frame f,int socket,bool intel,SensorType type,string n,double? value,bool powerReady) {
            if(socket<0 || socket>63 || !value.HasValue || value.Value<0) return;
            string k=null,u=null;
            if(type==SensorType.Power && powerReady) {
                u="W";
                if(n=="Package" || n=="CPU Package") k="power";
                else if(intel && n=="CPU Cores") k="cores-power";
                else if(intel && n=="CPU Memory") k="dram-power";
                if(!intel && value.Value==0) return;
            }
            if(type==SensorType.Temperature && value.Value>0) {
                u="C";
                if(n=="Core (Tctl/Tdie)" || n=="CPU Package") k="temp";
                else if(n=="Core (Tdie)") k="tdie";
                else if(n=="Core (Tctl)") k="tctl";
                else if(Digits(n,"CCD"," (Tdie)")!=null) k="ccd-"+Digits(n,"CCD"," (Tdie)");
                else if(Digits(n,"CPU Core #","")!=null) k="core-"+Digits(n,"CPU Core #","");
                else if(n=="CPU Core") k="core-1";
                else if(intel && n=="Core Max") k="core-max";
                else if(intel) {
                    string p=Digits(n,"P-Core #",""), e=Digits(n,"E-Core #","");
                    if(p!=null && p!="0") k="p-core-"+p;
                    else if(e!=null && e!="0") k="e-core-"+e;
                }
            }
            if(k!=null) Add(f,"cpu",socket.ToString(CultureInfo.InvariantCulture),"",k,u,value.Value);
        }
        internal static void Gpu(Frame f,HardwareType vendor,string id,string model,SensorType type,string n,double? value) {
            if(!value.HasValue || value.Value<0 || (value.Value==0 && type!=SensorType.Fan)) return;
            string k=null,u=null;
            if(type==SensorType.Temperature) {
                u="C";
                if(n=="GPU Hot Spot") k="hotspot";
                else if(n=="GPU Memory Junction"||n=="GPU Memory") k="vram";
                else if(n=="GPU Core") k="temp";
                else if(n=="GPU Board") k="board-temp";
                else if(n=="GPU Power Supply") k="vrm-temp";
                else if(vendor==HardwareType.GpuAmd && n=="GPU VR VDDC") k="vrm-temp";
                else if(vendor==HardwareType.GpuAmd && n=="GPU VR MVDD") k="memory-vrm-temp";
                else if(vendor==HardwareType.GpuAmd && n=="GPU Liquid") k="liquid-temp";
            } else if(type==SensorType.Voltage) {
                u="V";
                if(n=="GPU Core"||n=="GPU Core Voltage") k="core-voltage";
                else if(n=="GPU Memory") k="memory-voltage";
                else if(n=="GPU SoC") k="soc-voltage";
            } else if(type==SensorType.Clock) {
                u="MHz";
                if(n=="GPU Core") k="core-clock";
                else if(n=="GPU Memory") k="memory-clock";
                else if(n=="GPU SoC") k="soc-clock";
                else if(n=="GPU Shader") k="shader-clock";
                else if(n=="GPU Video") k="video-clock";
            } else if(type==SensorType.Fan) {
                u="RPM";
                if(n=="GPU"||n=="GPU Fan") k="fan";
                else {
                    string idx=Digits(n,"GPU Fan ",""); int fan;
                    if(int.TryParse(idx,out fan) && fan>=1 && fan<=32) k="fan-"+idx;
                }
            } else if(type==SensorType.Power && vendor==HardwareType.GpuNvidia && n=="GPU Package"){k="board-power";u="W";}
            var pin=Digits(n,"12VHPWR Pin ","");int i;
            if(pin!=null && int.TryParse(pin,out i)&&i>=1&&i<=6){
                u=type==SensorType.Voltage?"V":type==SensorType.Current?"A":type==SensorType.Power?"W":null;
                if(u!=null) k="connector-pin-"+pin;
            } else if(n=="12VHPWR Connector" && (type==SensorType.Power||type==SensorType.Current)){
                k="connector";u=type==SensorType.Power?"W":"A";
            }
            if(k!=null && u!=null) Add(f,"gpu",id,model,k,u,value.Value);
        }
        internal Frame Read() {
            try { Open(); } catch { }
            var frame=new Frame{mode=computer==null?"unavailable":mode,memory="unavailable",nvidia="unavailable"};
            long nowMs=SensorWire.MonoMs;
            bool powerReady=lastSampleMs>=0 && nowMs-lastSampleMs<=8000;
            // Keep live controller readings ahead of optional GPU detail within the wire budget.
            if(privileged && mode=="driver"){
                if(computer!=null){
                    frame.memory_sample_ms=Now;
                    var cpus=computer.Hardware.OfType<GenericCpu>().Take(2).ToArray();
                    controllerId=cpus.Length==1?cpus[0].CpuId.SelectMany(x=>x).FirstOrDefault():null;
                    SampleController(frame);
                    if(inventory!=null && inventory.Status==TaskStatus.RanToCompletion && inventoryAtMs>=0 && nowMs-inventoryAtMs<300000)
                        foreach(var pmic in inventory.Result.Power)pmic.Read(frame);
                }
                nvidia.Read(frame,true);
            }
            if(computer!=null){
                var hardware=computer.Hardware;
                foreach(var h in hardware){
                    if(h.HardwareType!=HardwareType.Cpu && !(h is GenericGpu)) continue;
                    try{
                         var gpu=h as GenericGpu;
                         var path=h.Identifier.ToString();
                         bool intel=path.StartsWith("/intelcpu/",StringComparison.Ordinal);
                         int socket=-1;
                         if(gpu==null && !int.TryParse(path.Split('/').Last(),out socket)) continue;
                        // LHM can leave Value unchanged if a driver call fails. In our private
                        // Computer, Max is repopulated only by a fresh finite sensor assignment.
                         if(gpu!=null || intel) foreach(var previous in h.Sensors) previous.ResetMax();
                        h.Update();
                        var device=gpu==null?null:gpu.DeviceId;
                        foreach(var s in h.Sensors) {
                             if(h.HardwareType==HardwareType.Cpu) {
                                 if(!intel || s.Max.HasValue)
                                     Cpu(frame,socket,intel,s.SensorType,s.Name,s.Value,powerReady);
                             }
                            else if(s.Max.HasValue) Gpu(frame,h.HardwareType,device,h.Name,s.SensorType,s.Name,s.Value);
                        }
                    } catch { /* Some adapters disappear while the computer is running. */ }
                }
            }
            lastSampleMs=nowMs;
            if(privileged && (inventory==null || (inventory.IsCompleted && (inventoryAtMs<0 || nowMs-inventoryAtMs>=300000)))) {
                inventoryAtMs=nowMs;
                var useBus=computer!=null && mode=="driver";
                inventory=Task.Run(()=>MemoryInventory.Read(useBus,closing.Token));
            }
            if(inventory!=null) {
                if(inventory.Status==TaskStatus.RanToCompletion){
                    frame.spd=inventory.Result.Spd;frame.channels.AddRange(inventory.Result.Firmware.Take(Math.Max(0,384-frame.channels.Count)));frame.inventory_stamp=inventory.Result.Stamp;
                    frame.memory=frame.spd.Count==0?"unavailable":"ready";
                } else if(!inventory.IsCompleted) frame.memory="reading";
            }
            frame.stamp=Now;return frame;
        }
        internal void WaitForInventory(int ms) { if(inventory!=null) inventory.Wait(ms); }
        public void Dispose() {
            closing.Cancel();
            if(inventory==null || inventory.IsCompleted || ((IAsyncResult)inventory).AsyncWaitHandle.WaitOne(1200)){
                trained.Dispose();nvidia.Dispose();if(computer!=null) computer.Close();closing.Dispose();
            }
        }
    }
}
