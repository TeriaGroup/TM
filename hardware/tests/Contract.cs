using System;
using System.Linq;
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
        static void Main(){
            HotspotReadout();
            Reconnect();
            GpuReadings();
            var f=new Frame();
            uint a=30u|(96u<<8)|(38u<<16)|(40u<<24),b=134u|(38u<<16);
            RyzenTimings.Decode(f,"A",true,6000,a,b);
            RyzenTimings.Decode(f,"B",false,48,16u|(36u<<8)|(18u<<16)|(18u<<24),54u|(18u<<16));
            Require(f.channels.Count==12);
            foreach(var entry in new[]{Tuple.Create("A","CL",30),Tuple.Create("A","tRCDRD",38),Tuple.Create("A","tRCDWR",40),Tuple.Create("A","tRAS",96),Tuple.Create("A","tRC",134),Tuple.Create("B","CL",16),Tuple.Create("B","tRP",18)}) {
                Require(f.channels.Single(x=>x.owner=="umc"&&x.device==entry.Item1&&x.key==entry.Item2).value==entry.Item3);
            }
            RyzenTimings.Decode(f,"A",true,0,a,b);
            RyzenTimings.Decode(f,"A",true,6000,uint.MaxValue,b);
            RyzenTimings.Decode(f,"A",false,48,a,0);
            Require(f.channels.Count==12);
            Console.WriteLine("DDR4/DDR5 trained timings: two independent channels; inactive and failed readings omitted.");
        }
    }
}
