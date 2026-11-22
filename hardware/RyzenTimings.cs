using System;
using System.Security.AccessControl;
using System.Threading;
using LibreHardwareMonitor.Hardware.Cpu;
using LibreHardwareMonitor.PawnIo;

namespace TM.Hardware {
    // Trained primary timings, not an SPD profile. Known desktop UMC layouts only.
    // Field reference: memtest86plus/system/imc/x86/amd_zen.c and ZenStates-Core DDR4/DDR5 timing dictionaries.
    internal sealed class RyzenTimings : IDisposable {
        AmdFamily17 sensor;
        internal static bool Supported(CpuId id) {
            return id!=null && id.Vendor==Vendor.AMD &&
                (id.Family==0x17 && (id.Model==0x01||id.Model==0x08||id.Model==0x71)
                || id.Family==0x19 && (id.Model==0x21||id.Model==0x50||id.Model==0x61)
                || id.Family==0x1a && id.Model==0x44);
        }
        internal static void Decode(Frame f,string channel,bool ddr5,uint config,uint primaries,uint row) {
            if(config==0 || config==uint.MaxValue || primaries==0 || primaries==uint.MaxValue || row==0 || row==uint.MaxValue)return;
            // An unused controller can have readable default register values; require an active memory clock.
            uint rate=ddr5?(config&0xffff)*((config&(1u<<18))!=0?2u:1u):((config&127)*200+1)/3;
            if(rate<400 || rate>16000)return;
            uint cl=primaries&63, rd=(primaries>>16)&63, wr=(primaries>>24)&63, ras=(primaries>>8)&127, rp=(row>>16)&63, rc=row&255;
            if(cl<4||rd<3||rp<3||ras<4||rc<rp)return;
            string[] keys={"CL","tRCDRD","tRCDWR","tRP","tRAS","tRC"};uint[] values={cl,rd,wr,rp,ras,rc};
            for(int i=0;i<keys.Length && f.channels.Count<384;i++) if(values[i]!=0)
                f.channels.Add(new Channel{owner="umc",device=channel,name="",key=keys[i],unit="cycles",value=values[i]});
        }
        internal void Read(Frame f,CpuId id) {
            if(!Supported(id))return;
            // Coordinate with every other publisher using the same PCI bus, without blocking monitoring.
            try {using(var bus=Mutex.OpenExisting(@"Global\Access_PCI",MutexRights.Synchronize|MutexRights.Modify)){
                bool held=false;
                try {
                    try {held=bus.WaitOne(12);}catch(AbandonedMutexException){held=true;return;}
                    if(!held)return;
                    if(sensor==null)sensor=new AmdFamily17();
                    bool ddr5=id.Family==0x1a||id.Family==0x19&&id.Model==0x61;
                    // No caller-supplied offsets; only configuration and two timing words per channel.
                    Decode(f,"A",ddr5,sensor.ReadSmn(0x50200),sensor.ReadSmn(0x50204),sensor.ReadSmn(0x50208));
                    Decode(f,"B",ddr5,sensor.ReadSmn(0x150200),sensor.ReadSmn(0x150204),sensor.ReadSmn(0x150208));
                }finally{if(held)bus.ReleaseMutex();}
            }}catch(Exception){ /* Unsupported topology or suspended driver. */ }
        }
        public void Dispose(){if(sensor!=null){sensor.Close();sensor=null;}}
    }
}
