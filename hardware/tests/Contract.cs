using System;
using System.Collections.Generic;
using System.Linq;
using System.IO;
using System.IO.MemoryMappedFiles;
using System.Threading;
using System.Security.Cryptography;
using LibreHardwareMonitor.Hardware;
namespace TM.Hardware {
    // Compile with the sensor sources and /main:TM.Hardware.Contract. No hardware or elevation required.
    internal static class Contract {
        static void Require(bool v){if(!v)throw new InvalidOperationException("Hardware contract failed");}
        sealed class Device : IDieReader {
            internal ThermalRead sample, memory;
            internal bool memoryFails;
            internal int memoryReads,closed;
            public ThermalRead Die(NvidiaThermals.Board b){return sample;}
            public ThermalRead Memory(NvidiaThermals.Board b){++memoryReads;if(memoryFails)throw new InvalidOperationException();return memory;}
            public void Dispose(){++closed;}
        }
        static void Reconnect(){
            var boards=new[]{new NvidiaThermals.Board{Id="PCI-A",Bus=1}};
            var device=new Device{sample=new ThermalRead{Error=1167}};
            var at=DateTime.UtcNow;int opens=0;
            using(var reader=new NvidiaThermals()){
                NvidiaThermals.OpenReader open=delegate(out string state,out int error){
                    ++opens;state=opens==1?"client-missing":"ready";error=opens==1?126:0;
                    return opens==1?null:device;
                };
                Func<int,Frame> poll=n=>{var f=new Frame();reader.ReadBoards(f,boards,b=>true,open,at.AddSeconds(n),false);return f;};
                Require(poll(0).nvidia_error==126 && poll(1).nvidia=="client-missing" && opens==1);
                Require(poll(5).hotspots.Single().state=="device-lost" && device.closed==1 && opens==2);
                Require(poll(5).channels.Count==0 && opens==2);
                device.sample=new ThermalRead{Values=new long[]{0x40000000,0,0,0,0,0}};
                Require(poll(6).channels.Single(c=>c.key=="hotspot").value==0 && opens==3 && device.memoryReads==0);
            }
            Require(device.closed==2);
            Console.WriteLine("Hotspot session: missing client, retry interval, device loss, release and fresh reopen OK.");
        }
        static void HotspotReadout(){
            var device=new Device{memoryFails=true,sample=new ThermalRead{Values=new long[]{0x40003c80,0,0,0x40004040,0,0}}};
            var card=new NvidiaThermals.Board{Id="PCI-A",Bus=1};bool lost;
            var f=NvidiaThermals.ReadBoard(device,card,b=>true,out lost);
            var result=f.hotspots.Single();
            Require(!lost && result.state=="measured" && result.sampled_ms>0 && result.points[0]==60.5 && !result.points[1].HasValue && result.points[3]==64.25);
            Require(f.channels.Single(c=>c.key=="hotspot").value==60.5);
            var dieOnly=NvidiaThermals.ReadBoard(device,card,b=>true,out lost,false);
            Require(device.memoryReads==1 && dieOnly.hotspots.Single().points[3]==64.25);
            Require(NvidiaThermals.ReadBoard(device,card,b=>false,out lost)==null);
            device.memoryFails=false;
            var chips=Enumerable.Repeat((long)int.MinValue,50).ToArray();chips[1]=48;chips[2]=94;
            device.memory=new ThermalRead{Values=chips};
            foreach(var test in new[]{Tuple.Create(new ThermalRead{Values=new long[2]},"short-read"),Tuple.Create(new ThermalRead{Values=new long[6]},"no-valid-points"),
                Tuple.Create(new ThermalRead{Error=5},"access-denied"),Tuple.Create(new ThermalRead{Error=50},"unsupported"),Tuple.Create(new ThermalRead{Error=6},"device-lost")}) {
                device.sample=test.Item1;f=NvidiaThermals.ReadBoard(device,card,b=>true,out lost);
                result=f.hotspots.Single();Require(result.state==test.Item2 && result.error==test.Item1.Error && lost==(test.Item1.Error==6));
                Require(result.points.All(t=>!t.HasValue) && f.channels.All(c=>c.key!="hotspot") && f.channels.Single(c=>c.key=="chip-1").value==94);
            }
            Console.WriteLine("Hotspot: independent die/VRAM failures, six sparse channels, primary and maximum, device loss and board revalidation OK.");
        }
        static void GpuReadings() {
            Require(NvidiaModule.SignedImage()!=null);
            using(var stream=typeof(NvidiaThermals).Assembly.GetManifestResourceStream("TM.Nvidia.bin"))
            using(var sha=SHA256.Create()) {
                Require(stream!=null && BitConverter.ToString(sha.ComputeHash(stream)).Replace("-","").ToLowerInvariant()
                    =="2a51262b7215bf3ea82c0f507bc4af50243141f82542dfe611a885c71ce2629a");
            }
            var f=new Frame(); var chips=Enumerable.Repeat((long)int.MinValue,50).ToArray();
            chips[1]=48;chips[2]=53;chips[49]=55;
            NvidiaThermals.Decode(f,"PCI-A",new long[]{0,0x40003E80,0x40004000,0x40000000,0xffffffff,900},chips);
            Require(f.channels.Count==5 && f.channels.All(c=>c.device=="PCI-A"));
            Require(f.channels.All(c=>c.key!="hotspot") && f.hotspots.Single().state=="no-primary");
            Require(f.channels.Single(c=>c.key=="die-2").value==62.5 && f.channels.Single(c=>c.key=="die-4").value==0);
            Require(f.channels.Single(c=>c.key=="chip-48").value==55);
            chips[1]=47;
            NvidiaThermals.Decode(f,"PCI-B",new long[6],chips);
            NvidiaThermals.Decode(f,"PCI-B",new long[]{0x40004000},new long[49]);
            Require(f.channels.Count==5);
            Collector.Gpu(f,HardwareType.GpuNvidia,"PCI-B","GTX",SensorType.Clock,"GPU Shader",1800);
            Collector.Gpu(f,HardwareType.GpuNvidia,"PCI-B","RTX",SensorType.Fan,"GPU Fan 2",0);
            Collector.Gpu(f,HardwareType.GpuNvidia,"PCI-B","RTX",SensorType.Voltage,"GPU Core Voltage",0.975);
            Collector.Gpu(f,HardwareType.GpuAmd,"PCI-C","RX",SensorType.Voltage,"GPU Memory",1.25);
            Collector.Gpu(f,HardwareType.GpuAmd,"PCI-C","RX",SensorType.Temperature,"GPU Hot Spot",null);
            Collector.Gpu(f,HardwareType.GpuNvidia,"PCI-B","RTX",SensorType.Temperature,"GPU Hot Spot",0);
            Collector.Gpu(f,HardwareType.GpuNvidia,"PCI-B","RTX",SensorType.Voltage,"12VHPWR Pin 1",12.08);
            Require(f.channels.Count==10);
            Require(f.channels.Single(c=>c.key=="fan-2").value==0 && f.channels.Single(c=>c.key=="shader-clock").unit=="MHz");
            Require(f.channels.Single(c=>c.key=="connector-pin-1").unit=="V" && f.channels.Single(c=>c.key=="core-voltage").value==0.975);
            Require(f.channels.Single(c=>c.key=="memory-voltage").device=="PCI-C");
            var crowded=new Frame();
            var boards=Enumerable.Range(0,12).Select(i=>{
                string id="PCI-"+i;var frame=new Frame();
                var memory=Enumerable.Repeat(51L,50).ToArray();memory[1]=48;
                NvidiaThermals.Decode(frame,id,new long[]{0x40003E80,0,0,0,0,0},memory);
                return new System.Collections.Generic.KeyValuePair<string,Frame>(id,frame);
            });
            NvidiaThermals.PublishBoards(crowded,boards);
            Require(crowded.channels.Count==384 && crowded.nvidia_probed.Count==12 &&
                crowded.channels.Take(12).All(c=>c.key=="hotspot") &&
                crowded.channels.Take(12).Select(c=>c.device).SequenceEqual(crowded.nvidia_probed));
            Console.WriteLine("GPU contract: pinned Nvidia module, valid die maximum, sparse VRAM, distinct rails, clocks and stopped fan OK.");
        }
        static void MemoryTimings() {
            var regs=new Dictionary<uint,uint>{{0x50008,1},{0x50200,3000},{0x50204,0x2826601e},{0x50208,0x00260086},
                {0x5020c,0x0c000804},{0x50210,0xa0},{0x50214,0x0010081c},{0x50218,0x98},{0x50230,0x1234ffff},
                {0x50260,0x00C00138},{0x50268,0x01900270},{0x502c8,0x000300f0}};
            Func<uint,uint> read=k=>regs.ContainsKey(k)?regs[k]:0;
            var f=new Frame();RyzenTimings.ChannelTimings(f,"A",true,read);
            Func<string,string,double> v=(ch,k)=>f.channels.Single(c=>c.owner=="umc"&&c.device==ch&&c.key==k&&c.unit=="cycles").value;
            Require(v("A","CL")==30 && v("A","tRAS")==96 && v("A","tRCDRD")==38 && v("A","tRCDWR")==40 && v("A","tRC")==134);
            Require(v("A","tFAW")==160 && v("A","tCWL")==28 && v("A","tRRDS")==4 && v("A","tRRDL")==8 && v("A","tRTP")==12);
            Require(v("A","tWTRS")==8 && v("A","tWTRL")==16 && v("A","tWR")==152 && v("A","tREFI")==65535);
            Require(v("A","tRFC")==624 && v("A","tRFC2")==400 && v("A","tRFCsb")==240);
            int n=f.channels.Count;
            regs[0x50008]=uint.MaxValue;RyzenTimings.ChannelTimings(f,"A",true,read);
            regs[0x50008]=1;regs[0x50df0]=1u<<19;RyzenTimings.ChannelTimings(f,"A",true,read);
            regs[0x50df0]=0;regs[0x50200]=0;RyzenTimings.ChannelTimings(f,"A",true,read);Require(f.channels.Count==n);
            regs[0x50200]=48;regs[0x50204]=0x12122410;regs[0x50208]=0x00120036;
            regs[0x50260]=0x21060138;regs[0x50264]=192u<<22 | 256u<<11 | 480u;regs[0x50214]=uint.MaxValue;
            RyzenTimings.ChannelTimings(f,"B",false,read);
            Require(v("B","CL")==16 && v("B","tRP")==18 && v("B","tFAW")==32 && v("B","tWR")==24);
            Require(v("B","tRFC")==480 && v("B","tRFC2")==256 && v("B","tRFC4")==192);
            Require(!f.channels.Any(c=>c.device=="B" && (c.key=="tRFCsb"||c.key=="tCWL")));
            regs[0x50260]=0x01400238;var mixed=new Frame();RyzenTimings.ChannelTimings(mixed,"A",true,read);
            Require(!mixed.channels.Any(c=>c.key=="tRFC"||c.key=="tRFC2") && mixed.channels.Any(c=>c.key=="CL"));
            Console.WriteLine("UMC: active chip selects, independent DDR4/DDR5 fields, rank disagreement, reset words and 16-bit tREFI OK.");
        }
        static void Clocks() {
            Require(RyzenClocks.SignedImage()!=null);
            foreach(bool zen5 in new[]{false,true}){
                int size=zen5?0x140:0xd0;
                var bytes=new byte[size];
                Action<int,float> set=(i,v)=>Buffer.BlockCopy(BitConverter.GetBytes(v),0,bytes,i,4);
                set(zen5?0x11c:0xc0,2000);set(zen5?0x12c:0xc8,1500);set(zen5?0x13c:0xcc,3000);
                set(zen5?0xd4:0xb0,1.4f);set(zen5?0xd8:0xb4,1.125f); // VID and measured rail deliberately differ
                bool transfer=true,shortRead=false;long version=zen5?0x621202:0x380905;int reads=0;
                Func<string,uint,long[]> run=(op,n)=>{
                    if(op=="ioctl_resolve_pm_table")return new[]{version,1L};
                    if(op=="ioctl_update_pm_table")return transfer?new long[0]:null;
                    Require(op=="ioctl_read_pm_table" && n*8==bytes.Length);++reads;
                    var data=new long[n];Buffer.BlockCopy(bytes,0,data,0,bytes.Length);return shortRead?data.Take(data.Length-1).ToArray():data;
                };
                Func<Frame> poll=()=>{var f=new Frame();RyzenClocks.Sample(f,zen5?0x1au:0x19u,zen5?0x44u:0x21u,run);return f;};
                var s=poll().channels.ToDictionary(c=>c.key,c=>c.value);
                Require(s["FCLK"]==2000 && s["UCLK"]==1500 && s["MCLK"]==3000 && s["VSOC"]==1.125);
                transfer=false;Require(poll().channels.Count==0 && reads==1);transfer=true;
                shortRead=true;Require(poll().channels.Count==0);shortRead=false;
                set(zen5?0x12c:0xc8,float.NaN);Require(poll().channels.Count==3 && !poll().channels.Any(c=>c.key=="UCLK"));
                version=0x621201;int old=reads;Require(poll().channels.Count==0 && reads==old);
            }
            Console.WriteLine("SMU: same-table clocks, SVI telemetry instead of VID, transfer failure, unknown layout and short read OK.");
        }
        static void Rails() {
            var spd=new byte[1024];spd[2]=0x12;spd[3]=2;spd[198]=0x81;spd[199]=0xd2;spd[200]=0x82;
            Require(DimmVoltage.Supported(spd));spd[200]=2;Require(!DimmVoltage.Supported(spd));
            int original=3,setting=original,bank=1,waits=0;bool restore=true,failSecond=false;
            Func<byte,int> read=k=>{
                if(k==0x3c)return bank;if(k==0x3d)return 0xd2;if(k==0x30)return setting;
                Require(k==0x31);
                if(setting==0x93 && failSecond)throw new InvalidOperationException();
                return setting==0x83?80:setting==0x93?82:setting==0x9b?120:-1;
            };
            Func<Frame,bool> poll=frame=>DimmVoltage.Sample(frame,"SPD 2 / 0x52",0x81,0xd2,read,
                v=>{if(v==original&&!restore)return false;setting=v;return true;},()=>++waits);
            var f=new Frame();Require(poll(f)&&setting==original&&waits==3);
            Require(f.channels.All(c=>c.owner=="pmic5100"&&c.device=="SPD 2 / 0x52"&&c.unit=="V"));
            Require(Math.Abs(f.channels.Single(c=>c.key=="VDD").value-1.2)<1e-6 && Math.Abs(f.channels.Single(c=>c.key=="VDDQ").value-1.23)<1e-6
                 && Math.Abs(f.channels.Single(c=>c.key=="VPP").value-1.8)<1e-6);
            bank=5;var denied=new Frame();Require(poll(denied)&&waits==3&&denied.channels.Count==0);
            bank=1;failSecond=true;Require(poll(denied)&&setting==original&&denied.channels.Single().key=="VDD");
            failSecond=false;restore=false;var failed=new Frame();Require(!poll(failed)&&failed.channels.Count==0);
            Console.WriteLine("PMIC5100: identified DIMM, three actual ADC outputs, selector restore on exceptions, denied and ambiguous samples OK.");
        }
        static void IntelCpuReadings() {
            var f=new Frame();
            Collector.Cpu(f,1,true,SensorType.Temperature,"P-Core #1",71,true);
            Collector.Cpu(f,1,true,SensorType.Temperature,"E-Core #1",53,true);
            Collector.Cpu(f,0,true,SensorType.Temperature,"CPU Core",48,true);
            Collector.Cpu(f,1,true,SensorType.Temperature,"Core Max",75,true);
            Collector.Cpu(f,1,true,SensorType.Temperature,"P-Core #1 Distance to TjMax",29,true);
            Collector.Cpu(f,1,true,SensorType.Power,"CPU Cores",null,true);
            Collector.Cpu(f,1,true,SensorType.Power,"CPU Cores",18,false);
            Collector.Cpu(f,1,true,SensorType.Power,"CPU Cores",12,true);
            Collector.Cpu(f,1,true,SensorType.Power,"CPU Memory",0,true);
            Collector.Cpu(f,1,false,SensorType.Temperature,"P-Core #1",90,true);
            Require(f.channels.Count==6);
            Require(f.channels.Single(c=>c.key=="p-core-1").value==71 && f.channels.Single(c=>c.key=="e-core-1").value==53);
            Require(f.channels.Single(c=>c.key=="core-1").device=="0" && f.channels.Single(c=>c.key=="core-max").value==75);
            Require(f.channels.Single(c=>c.key=="cores-power").value==12 && f.channels.Single(c=>c.key=="dram-power").value==0);
            Console.WriteLine("Intel CPU: hybrid core temperatures, single core, core maximum and independent RAPL domains OK.");
        }
        static void CpuPublicationRecovers() {
            var name=@"Local\TM.Hardware.Contract."+Guid.NewGuid().ToString("N");
            using(var stop=new ManualResetEvent(false))
            using(var finished=new ManualResetEvent(false)){
                var producer=new Thread(()=>{
                    try {
                        int attempts=0;
                        SensorEndpoint.RunService(stop,()=>{
                            if(++attempts==1)throw new IOException("Injected publication failure");
                            SensorEndpoint.Run(name,false,stop,()=>true,()=>{
                                if(attempts==2)throw new IOException("Injected read failure after opening the publication");
                                var f=new Frame{stamp=SensorWire.Now,mode="driver",memory="unavailable"};
                                Collector.Cpu(f,0,false,SensorType.Temperature,"Core (Tctl/Tdie)",71,true);
                                return f;
                            });
                        });
                    } finally {finished.Set();}
                });
                producer.IsBackground=true;
                producer.Start();
                try {
                    var timeout=System.Diagnostics.Stopwatch.StartNew();
                    while(timeout.ElapsedMilliseconds<8000 && !finished.WaitOne(20)){
                        try {
                            using(var refresh=EventWaitHandle.OpenExisting(name+".Refresh"))
                            using(var file=MemoryMappedFile.OpenExisting(name,MemoryMappedFileRights.Read))
                            using(var view=file.CreateViewAccessor(0,0,MemoryMappedFileAccess.Read)){
                                refresh.Set();
                                int seq=view.ReadInt32(0);
                                if(seq==0 || (seq&1)!=0)continue;
                                var bytes=new byte[view.ReadInt32(4)];
                                view.ReadArray(8,bytes,0,bytes.Length);
                                if(view.ReadInt32(0)!=seq)continue;
                                var text=System.Text.Encoding.UTF8.GetString(bytes);
                                Require(text.Contains("\"owner\":\"cpu\"") && text.Contains("\"value\":71"));
                                Console.WriteLine("CPU sensors: publisher recovers from startup and runtime I/O failures and delivers a committed frame.");
                                return;
                            }
                        } catch(WaitHandleCannotBeOpenedException){} catch(FileNotFoundException){}
                    }
                    throw new InvalidOperationException("CPU sensor publication never recovered");
                } finally {
                    stop.Set();
                    Require(producer.Join(3000));
                }
            }
        }
        static void WatchdogIgnoresIdle() {
            var name=@"Local\TM.Hardware.Idle."+Guid.NewGuid().ToString("N");
            Require(SensorWire.InFlightMs(name)==0);
            Require(!Host.AnyStalled(new[]{name},0));
            SensorWire.MarkReadStart(name);
            SensorWire.MarkReadEnd(name);
            Require(SensorWire.InFlightMs(name)==0);
            Require(!Host.AnyStalled(new[]{name},0));
            using(var stop=new ManualResetEvent(false))
            using(var failed=new ManualResetEvent(false)) {
                var producer=new Thread(()=>{
                    try {
                        SensorEndpoint.RunBytes(name,false,stop,()=>true,SensorWire.Capacity,()=>{
                            failed.Set();
                            throw new IOException("Injected read failure");
                        });
                    } catch(IOException) { }
                });
                producer.IsBackground=true;
                producer.Start();
                try {
                    var timeout=System.Diagnostics.Stopwatch.StartNew();
                    bool signaled=false;
                    while(!signaled && timeout.ElapsedMilliseconds<3000) {
                        try {
                            using(var refresh=EventWaitHandle.OpenExisting(name+".Refresh")) {
                                refresh.Set();
                                signaled=true;
                            }
                        } catch(WaitHandleCannotBeOpenedException) { Thread.Sleep(15); }
                    }
                    Require(signaled && failed.WaitOne(3000));
                    Require(producer.Join(3000));
                    Require(SensorWire.InFlightMs(name)==0);
                    Require(!Host.AnyStalled(new[]{name},0));
                } finally {
                    stop.Set();
                    producer.Join(3000);
                }
            }
            Console.WriteLine("Watchdog: idle endpoints and failed reads never trigger a stall.");
        }
        static void WatchdogDetectsInFlightStall() {
            var name=@"Local\TM.Hardware.Stall."+Guid.NewGuid().ToString("N");
            using(var stop=new ManualResetEvent(false))
            using(var entered=new ManualResetEvent(false))
            using(var release=new ManualResetEvent(false))
            using(var cancelWatchdog=new ManualResetEvent(false))
            using(var stalled=new ManualResetEvent(false)) {
                var producer=new Thread(()=>{
                    SensorEndpoint.Run(name,false,stop,()=>true,()=>{
                        entered.Set();
                        release.WaitOne(5000);
                        return new Frame{stamp=SensorWire.Now,mode="driver",memory="unavailable"};
                    });
                });
                producer.IsBackground=true;
                producer.Start();
                var watcher=new Thread(()=>{
                    Host.RunWatchdog(cancelWatchdog,new[]{name},250,50,()=>stalled.Set());
                });
                watcher.IsBackground=true;
                watcher.Start();
                try {
                    var timeout=System.Diagnostics.Stopwatch.StartNew();
                    bool signaled=false;
                    while(!signaled && timeout.ElapsedMilliseconds<3000) {
                        try {
                            using(var refresh=EventWaitHandle.OpenExisting(name+".Refresh")) {
                                refresh.Set();
                                signaled=true;
                            }
                        } catch(WaitHandleCannotBeOpenedException) { Thread.Sleep(15); }
                    }
                    Require(signaled && entered.WaitOne(3000));
                    Require(stalled.WaitOne(3000));
                } finally {
                    release.Set();
                    stop.Set();
                    cancelWatchdog.Set();
                    Require(watcher.Join(3000));
                    Require(producer.Join(3000));
                    Require(SensorWire.InFlightMs(name)==0);
                }
            }
            Console.WriteLine("Watchdog: detects a genuine in-flight read stall and clears after exit.");
        }
        static void SupervisorRestartsChild() {
            int launches=0, stopCalls=0;
            using(var stop=new ManualResetEvent(false))
            using(var secondStarted=new ManualResetEvent(false)) {
                var supervisor=new Thread(()=>{
                    Host.Supervise(stop,()=>{
                        int n=Interlocked.Increment(ref launches);
                        var info=new System.Diagnostics.ProcessStartInfo{
                            FileName=Environment.GetEnvironmentVariable("COMSPEC") ?? "cmd.exe",
                            Arguments=n==1 ? "/c exit 1" : "/c more",
                            UseShellExecute=false,
                            CreateNoWindow=true,
                            RedirectStandardInput=n!=1,
                        };
                        var p=System.Diagnostics.Process.Start(info);
                        if(n==2) secondStarted.Set();
                        return p;
                    },child=>{
                        Interlocked.Increment(ref stopCalls);
                        try { child.StandardInput.Close(); } catch { }
                        try {
                            if(!child.WaitForExit(2000)) {
                                child.Kill();
                                child.WaitForExit(2000);
                            }
                        } catch { }
                    },100);
                });
                supervisor.IsBackground=true;
                supervisor.Start();
                try {
                    Require(secondStarted.WaitOne(5000));
                    Require(Volatile.Read(ref launches)==2);
                    stop.Set();
                    Require(supervisor.Join(3000));
                    Require(Volatile.Read(ref stopCalls)==1);
                } finally {
                    stop.Set();
                    supervisor.Join(3000);
                }
            }
            Console.WriteLine("Supervisor: restarts exited collector child and stops cleanly on service stop.");
        }
        static void Main(){
            WatchdogIgnoresIdle();
            WatchdogDetectsInFlightStall();
            SupervisorRestartsChild();
            try {
                var interval=NetworkEndpoint.Capture(new byte[NetworkEndpoint.Capacity-8]);
                Require(System.Text.Encoding.UTF8.GetString(interval.Array,interval.Offset,interval.Count)=="null");
                Console.WriteLine("Network monitoring: native collector/export loaded; no incomplete interval was published.");
            } finally {NetworkEndpoint.TmStopNetwork();}
            try {
                var data=PagingEndpoint.Capture(new byte[PagingEndpoint.Capacity-8]);
                var text=System.Text.Encoding.UTF8.GetString(data.Array,data.Offset,data.Count);
                var paging=new System.Web.Script.Serialization.JavaScriptSerializer().DeserializeObject(text) as Dictionary<string,object>;
                Require(paging.ContainsKey("issuers") && paging.ContainsKey("files") && Convert.ToInt64(paging["at"])>0);
            } finally {PagingEndpoint.TmStopPaging();}
            var cpu=CpuEndpoint.Capture(new byte[CpuEndpoint.Capacity-8]);
            var json=System.Text.Encoding.UTF8.GetString(cpu.Array,cpu.Offset,cpu.Count);
            var frame=new System.Web.Script.Serialization.JavaScriptSerializer().DeserializeObject(json) as Dictionary<string,object>;
            var sample=frame["sample"] as Dictionary<string,object>;
            Require(Convert.ToInt64(frame["stamp"])>0 && (sample.ContainsKey("Ok") || sample.ContainsKey("Err")));
            Console.WriteLine("CPU monitoring: packaged native collector returned a "+(sample.ContainsKey("Ok")?"measurement":"diagnostic")+" through the service ABI.");
            CpuPublicationRecovers();HotspotReadout();Reconnect();GpuReadings();IntelCpuReadings();
            MemoryTimings();Clocks();Rails();
        }
    }
}
