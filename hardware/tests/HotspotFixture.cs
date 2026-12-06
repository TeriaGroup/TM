// Test process only. Same publisher and decoding as the service; an in-memory thermometer, no driver.
using System;
using System.Threading;
using System.Diagnostics;
using System.Text;
using System.Runtime.InteropServices;

namespace TM.Hardware {
    internal static class HotspotFixture {
        [DllImport("kernel32.dll")] static extern uint GetActiveProcessorCount(ushort group);
        static ArraySegment<byte> CpuFrame() {
            using(var process=Process.GetCurrentProcess()) {
                long end=DateTime.UtcNow.ToFileTimeUtc();
                var lanes=new string[GetActiveProcessorCount(ushort.MaxValue)];
                for(int i=0;i<lanes.Length;i++)lanes[i]="{}";
                lanes[0]="{\""+process.Id+"\":3750000}";
                string data="{\"stamp\":"+end+",\"sample\":{\"Ok\":{\"start\":"+(end-10000000)+",\"end\":"+end+
                    ",\"processes\":{\""+process.Id+"\":"+process.StartTime.ToUniversalTime().ToFileTimeUtc()+
                    "},\"cpus\":["+String.Join(",",lanes)+"]}}}";
                return new ArraySegment<byte>(Encoding.UTF8.GetBytes(data));
            }
        }
        static ArraySegment<byte> NetworkFrame(bool stale) {
            using(var process=Process.GetCurrentProcess()) {
                long end=DateTime.UtcNow.ToFileTimeUtc()-(stale?60000000:0);
                string data="{\"start\":"+(end-10000000)+",\"end\":"+end+
                    ",\"transfers\":{\""+process.Id+"\":{\"bytes\":65536,\"first\":"+end+"}}}";
                return new ArraySegment<byte>(Encoding.UTF8.GetBytes(data));
            }
        }
        sealed class Thermometer : IDieReader {
            internal bool previous;
            public ThermalRead Die(NvidiaThermals.Board b){
                return new ThermalRead{Values=new long[]{b.Bus==2?0:previous?0x40006300:0x40003c80,0,0,0x40004040,0,0}};
            }
            public ThermalRead Memory(NvidiaThermals.Board b){throw new NotSupportedException();}
            public void Dispose(){}
        }
        static int Main(string[] args) {
            if(args.Length!=2 || !args[0].StartsWith(@"Local\TM.Hotspot.Contract.",StringComparison.Ordinal))return 2;
            int polls=0;
            using(var stop=new ManualResetEvent(false))
            using(var reader=new Thermometer()) {
                var input=new Thread(delegate(){Console.ReadLine();stop.Set();});
                input.IsBackground=true;input.Start();
                if(args[1]=="cpu") {
                    SensorEndpoint.RunBytes(args[0],false,stop,()=>true,1024*1024,CpuFrame);
                    return 0;
                }
                if(args[1]=="network" || args[1]=="network-stale") {
                    SensorEndpoint.RunBytes(args[0],false,stop,()=>true,256*1024,()=>NetworkFrame(args[1]=="network-stale"));
                    return 0;
                }
                SensorEndpoint.Run(args[0],false,stop,()=>true,()=>{
                    ++polls;
                    if(args[1]=="stall")Thread.Sleep(900);
                    reader.previous=polls==1;
                    var f=new Frame{mode="driver",memory="unavailable",nvidia="ready"};
                    for(uint bus=1;bus<=2;++bus){
                        var b=new NvidiaThermals.Board{Id=@"PCI\FIXTURE-"+bus,Bus=bus};
                        bool lost;
                        var board=NvidiaThermals.ReadBoard(reader,b,_=>true,out lost,false);
                        if(reader.previous)board.hotspots[0].sampled_ms-=2000;
                        f.nvidia_probed.Add(b.Id);f.hotspots.AddRange(board.hotspots);f.channels.AddRange(board.channels);
                    }
                    if(args[1]=="legacy")f.hotspots=null;
                    f.stamp=SensorWire.Now;
                    return f;
                });
            }
            return 0;
        }
    }
}
