using System;
using LibreHardwareMonitor.Hardware;
using LibreHardwareMonitor.Hardware.Cpu;

namespace TM.Hardware {
    // Current SMU PM-table fields, in MHz / volts. These are not the DPM state tables or voltage requests.
    // Sources: ZenStates-Core Hardware/PowerTable.cs, nwinfo ioctl/ryzen_smu.c,
    // ryzen_monitor src/pm_tables.c (SOC_TELEMETRY_VOLTAGE vs SOC_SET_VOLTAGE).
    internal sealed class RyzenClocks : IDisposable {
        PawnSensorModule module;
        DateTime retry;
        static readonly long[] NoArgs=new long[0];
        internal static byte[] SignedImage(){
            return PawnSensorModule.SignedImage(typeof(Computer).Assembly,"LibreHardwareMonitor.Resources.PawnIo.RyzenSMU.bin",
                38036,"0cf0fe1296c5c38f4bee0f96352b35f14d32ab97cb58fd17600646d98507d8aa");
        }
        sealed class Layout {
            internal readonly int Fabric,Controller,Memory,Soc;
            internal Layout(int f,int u,int m,int v){Fabric=f;Controller=u;Memory=m;Soc=v;}
            internal uint Words {get{return (uint)(Math.Max(Memory,Soc)+8)/8;}}
        }
        // Byte offsets from a versioned table, never guessed from an adjacent firmware version.
        static Layout Fields(uint family,uint model,long version) {
            if(family==0x17 && model==0x71 && (version==0x240803||version==0x240903) ||
               family==0x19 && model==0x21 && (version==0x380804||version==0x380805||version==0x380904||version==0x380905))
                return new Layout(0xC0,0xC8,0xCC,0xB4);
            if(family==0x19 && model==0x50 && version==0x400005)return new Layout(0x664,0x668,0x66C,0x19C);
            if(family==0x19 && model==0x61){
                if(version>=0x540000 && version<=0x540005 || version>=0x540100 && version<=0x540105 || version==0x540108)
                    return new Layout(0x118,0x128,0x138,0xD0);
                if(version==0x540208)return new Layout(0x11C,0x12C,0x13C,0xD4);
            }
            if(family==0x1a && model==0x44 && (version==0x620105||version==0x620205||version==0x621102||version==0x621202))
                return new Layout(0x11C,0x12C,0x13C,0xD8);
            return null;
        }
        internal static bool Sample(Frame f,uint family,uint model,Func<string,uint,long[]> run) {
            var header=run("ioctl_resolve_pm_table",2);
            if(header==null||header.Length!=2||header[1]==0)return false;
            var layout=Fields(family,model,header[0]);
            // A failed transfer can leave the previous table readable. Require success before reading it.
            if(layout==null || run("ioctl_update_pm_table",0)==null)return false;
            var data=run("ioctl_read_pm_table",layout.Words);
            if(data==null||data.Length!=layout.Words)return false;
            var bytes=new byte[data.Length*8];Buffer.BlockCopy(data,0,bytes,0,bytes.Length);
            Add(f,bytes,layout.Memory,"MCLK",false);Add(f,bytes,layout.Controller,"UCLK",false);
            Add(f,bytes,layout.Fabric,"FCLK",false);Add(f,bytes,layout.Soc,"VSOC",true);
            return true;
        }
        static void Add(Frame f,byte[] bytes,int offset,string key,bool voltage) {
            double v=BitConverter.ToSingle(bytes,offset);
            if(v>=(voltage?0.2:50) && v<=(voltage?2.5:10000) && f.channels.Count<384)
                f.channels.Add(new Channel{owner="smu",device="0",name="",key=key,unit=voltage?"V":"MHz",value=v});
        }
        // Called under the same Global\Access_PCI guard as the UMC sample.
        internal void Read(Frame f,CpuId id) {
            if(DateTime.UtcNow<retry || id.Family==0x17 && id.Model!=0x71)return;
            try {
                if(module==null){string state;int error;module=PawnSensorModule.Open(SignedImage(),out state,out error);}
                if(module!=null && Sample(f,id.Family,id.Model,(op,n)=>{int error;return module.Read(op,NoArgs,n,out error);}))return;
            } catch(Exception){}
            Dispose();retry=DateTime.UtcNow.AddSeconds(10);
        }
        public void Dispose(){if(module!=null){module.Dispose();module=null;}retry=DateTime.MinValue;}
    }
}
