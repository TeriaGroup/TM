using System;
using System.Security.AccessControl;
using System.Threading;
using LibreHardwareMonitor.Hardware.Cpu;
using LibreHardwareMonitor.PawnIo;

namespace TM.Hardware {
    // Trained timings, not an SPD profile. Known desktop UMC layouts only.
    // Field reference: memtest86plus/system/imc/x86/amd_zen.c and ZenStates-Core DDR4/DDR5 timing dictionaries.
    internal sealed class RyzenTimings : IDisposable {
        AmdFamily17 sensor;
        readonly RyzenClocks clocks=new RyzenClocks();
        internal static bool Supported(CpuId id) {
            return id!=null && id.Vendor==Vendor.AMD &&
                (id.Family==0x17 && (id.Model==0x01||id.Model==0x08||id.Model==0x71)
                || id.Family==0x19 && (id.Model==0x21||id.Model==0x50||id.Model==0x61)
                || id.Family==0x1a && id.Model==0x44);
        }
        static bool Word(uint v){return v!=0 && v!=uint.MaxValue;}
        static void Add(Frame f,string channel,string key,uint v) {
            if(v!=0 && v<=(key=="tREFI"?65535u:10000u) && f.channels.Count<384)
                f.channels.Add(new Channel{owner="umc",device=channel,name="",key=key,unit="cycles",value=v});
        }
        // On an empty chip-select the refresh registers may contain reset timings.
        // Do not call disagreeing rank values a single channel-wide timing.
        static uint Refresh(Func<uint,uint> read,uint start,int count,uint reset,uint mask) {
            uint result=0;
            for(uint i=0;i<count;i++){
                uint v=read(start+4*i);
                if(!Word(v)||v==reset)continue;
                v&=mask;
                if(v==0)continue;
                if(result!=0 && result!=v)return 0;
                result=v;
            }
            return result;
        }
        internal static void ChannelTimings(Frame f,string channel,bool ddr5,Func<uint,uint> read) {
            uint state=read(0x50DF0);
            if((state&(1u<<19))!=0)return;
            bool populated=false;
            for(uint cs=0;cs<4 && !populated;cs++){
                uint address=read(0x50000+4*cs);populated=Word(address)&&(address&1)!=0;
            }
            if(!populated)return;
            uint config=read(0x50200),primaries=read(0x50204),row=read(0x50208);
            if(!Word(config)||!Word(primaries)||!Word(row)||(config&(ddr5?0xffffu:127u))==0)return;
            uint cl=primaries&63, rd=(primaries>>16)&63, wr=(primaries>>24)&63, ras=(primaries>>8)&127, rp=(row>>16)&63, rc=row&255;
            if(cl<4||rd<3||rp<3||ras<4||rc<rp)return;
            Action<string,uint> add=(key,v)=>Add(f,channel,key,v);
            add("CL",cl);add("tRCDRD",rd);add("tRCDWR",wr);add("tRP",rp);add("tRAS",ras);add("tRC",rc);
            uint r=read(0x5020C);
            if(Word(r)){add("tRRDS",r&31);add("tRRDL",(r>>8)&31);add("tRTP",(r>>24)&31);}
            r=read(0x50210);if(Word(r))add("tFAW",r&(ddr5?255u:127u));
            r=read(0x50214);if(Word(r)){add("tCWL",r&63);add("tWTRS",(r>>8)&31);add("tWTRL",(r>>16)&127);}
            r=read(0x50218);if(Word(r))add("tWR",r&(ddr5?255u:127u));
            r=read(0x50230);if(Word(r))add("tREFI",r&0xffff);
            if(ddr5){
                r=Refresh(read,0x50260,4,0x00C00138,uint.MaxValue);
                add("tRFC",r&0xffff);add("tRFC2",r>>16);
                add("tRFCsb",Refresh(read,0x502C0,4,0,0x7ff));
            }else{
                r=Refresh(read,0x50260,2,0x21060138,uint.MaxValue);
                add("tRFC",r&0x7ff);add("tRFC2",(r>>11)&0x7ff);add("tRFC4",r>>22);
            }
        }
        internal void Read(Frame f,CpuId id) {
            if(!Supported(id))return;
            // Coordinate with every other publisher using the same PCI bus, without blocking monitoring.
            try {using(var bus=Mutex.OpenExisting(@"Global\Access_PCI",MutexRights.Synchronize|MutexRights.Modify)){
                bool held=false;
                try {
                    try {held=bus.WaitOne(12);}catch(AbandonedMutexException){held=true;return;}
                    if(!held)return;
                    clocks.Read(f,id);
                    if(sensor==null)sensor=new AmdFamily17();
                    bool ddr5=id.Family==0x1a||id.Family==0x19&&id.Model==0x61;
                    ChannelTimings(f,"A",ddr5,sensor.ReadSmn);
                    ChannelTimings(f,"B",ddr5,offset=>sensor.ReadSmn(0x100000+offset));
                }finally{if(held)bus.ReleaseMutex();}
            }}catch(Exception){ /* Unsupported topology or suspended driver. */ }
        }
        public void Dispose(){clocks.Dispose();if(sensor!=null){sensor.Close();sensor=null;}}
    }
}
