using System;
using System.Collections.Generic;
using System.Linq;
using System.Management;
using System.Threading;
using RAMSPDToolkit.I2CSMBus;
using RAMSPDToolkit.SPD;
using RAMSPDToolkit.SPD.Interop.Shared;

namespace TM.Hardware {
    internal static class MemoryInventory {
        internal static Inventory Read(bool bus,CancellationToken stop) {
            var inv=new Inventory();
            try { Firmware(inv,stop); } catch { }
            if(!bus || stop.IsCancellationRequested) return inv;
            var raw=new List<Dump>();
            try {
                int controller=0;
                // The Computer's memory group registered the library's signed-module provider.
                foreach(var b in SMBusManager.RegisteredSMBuses.ToArray()) {
                    if(++controller>8) break;
                    for(byte address=0x50;address<=0x57 && raw.Count<32;++address) {
                        if(stop.IsCancellationRequested) return inv;
                        try {
                            var a=new SPDDetector(b,address).Accessor;
                            int length=a is DDR5Accessor?1024:a is DDR4Accessor?512:0;
                            if(length==0) continue;
                            var bytes=new byte[length];
                            for(ushort i=0;i<length;i++){if(stop.IsCancellationRequested)return inv;bytes[i]=a.At(i);}
                             string slot="SPD "+controller+" / 0x"+address.ToString("X2");
                             if(Save(raw,slot,bytes) && inv.Power.Count<8){
                                 var pmic=DimmVoltage.Identify(b,address,slot,bytes);
                                 if(pmic!=null)inv.Power.Add(pmic);
                             }
                        } catch { }
                    }
                }
            } catch { }
            // A failed transfer must not replace a checked firmware image.
            inv.Spd.RemoveAll(f=>raw.Any(x=>x.hex==f.hex));inv.Spd.AddRange(raw.Take(32-inv.Spd.Count));
            return inv;
        }
        static bool Check(byte[] b,int n) {
            if(b==null || b.Length<n+2)return false;
            ushort crc=0;
            for(int i=0;i<n;++i){crc^=(ushort)(b[i]<<8);for(int j=0;j<8;++j)crc=(ushort)((crc&0x8000)!=0?(crc<<1)^0x1021:crc<<1);}
            return crc==(b[n]|b[n+1]<<8);
        }
        static bool Save(List<Dump> dst,string slot,byte[] b) {
            if(dst.Count>=32 || b==null || !(b.Length==512&&b[2]==0x0c&&Check(b,126) || b.Length==1024&&b[2]==0x12&&Check(b,510)))return false;
            dst.Add(new Dump{slot=slot,hex=BitConverter.ToString(b).Replace("-","")});
            return true;
        }
        static ManagementBaseObject Get(ManagementObject o,string method,string input,uint number,string result){
            using(var p=o.GetMethodParameters(method)){
                if(input!=null)p[input]=number;
                using(var response=o.InvokeMethod(method,p,null)){return response==null?null:response[result] as ManagementBaseObject;}
            }
        }
        static readonly Dictionary<string,string> Timings=new Dictionary<string,string>(StringComparer.OrdinalIgnoreCase){
            {"Tcl","CL"},{"Trcdrd","tRCDRD"},{"Trcdwr","tRCDWR"},{"Trcd","tRCD"},{"Trp","tRP"},{"Tras","tRAS"},{"Trc","tRC"},{"Trfc","tRFC"},{"Tcwl","tCWL"}
        };
        static void Fields(ManagementObject o,Inventory inv,string list,CancellationToken stop) {
            using(var pack=Get(o,list,null,0,"pack")) {
                if(pack==null)return;
                var ids=pack["ID"] as uint[];var names=pack["IDstring"] as string[];
                if(ids==null||names==null)return;
                int count=Math.Min(Math.Min((int)Math.Min(64u,Convert.ToUInt32(pack["Length"])),ids.Length),names.Length);
                for(int i=0;i<count&&!stop.IsCancellationRequested;i++){
                    string name=(names[i]??"").Trim();
                    bool current=name.StartsWith("Get current ",StringComparison.OrdinalIgnoreCase);
                    if(!current&&!name.StartsWith("Set ",StringComparison.OrdinalIgnoreCase))continue;
                    string key;if(!Timings.TryGetValue(name.Substring(current?12:4).Trim(),out key))continue;
                    // Getdvalues is the typed getter; the firmware's setter is never invoked.
                    using(var v=Get(o,"Getdvalues","ID",ids[i],"pack")){
                        if(v==null || Convert.ToUInt32(v["ID"])!=ids[i])continue;
                        uint n=Convert.ToUInt32(v["Current"]);if(n==0||n>4096)continue;
                        if(!inv.Firmware.Exists(x=>x.owner==(current?"timing":"firmware")&&x.key==key))
                            inv.Firmware.Add(new Channel{owner=current?"timing":"firmware",device="",name="",key=key,unit="cycles",value=n});
                    }
                }
            }
        }
        static void Firmware(Inventory inv,CancellationToken stop) {
            using(var query=new ManagementObjectSearcher(@"root\wmi","SELECT * FROM AMD_ACPI"))
            using(var objects=query.Get()){
                // This firmware interface does not name CPU sockets. Avoid joining two controllers.
                if(objects.Count!=1)return;
                foreach(ManagementObject o in objects) using(o){
                    foreach(var list in new[]{"GetObjectID","GetObjectID2"})try{Fields(o,inv,list,stop);}catch{}
                    for(uint i=0;i<8&&!stop.IsCancellationRequested;i++)try{
                        using(var v=Get(o,"GetDimmSpdData","Index",i,"DimmSpdData")){
                            if(v==null)continue;var b=v["DimmSpd"] as byte[];if(b==null)continue;
                            if(b.Length==512||b.Length==1024)Save(inv.Spd,"UEFI DIMM "+i,b);
                            else if(b.Length==532){Save(inv.Spd,"UEFI DIMM "+i,b.Take(512).ToArray());Save(inv.Spd,"UEFI DIMM "+i,b.Skip(20).ToArray());}
                        }
                    }catch{break;}
                }
            }
        }
    }
}
