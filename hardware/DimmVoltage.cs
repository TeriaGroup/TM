using System;
using System.Diagnostics;
using System.Security.AccessControl;
using System.Threading;
using RAMSPDToolkit.I2CSMBus;

namespace TM.Hardware {
    // DDR5 client PMIC5100 (JESD301-2). SPD identifies a device; only R31 provides a measurement.
    internal sealed class DimmVoltage {
        readonly SMBusPawnIO bus;
        readonly byte address,bank,code;
        readonly string slot;
        bool restoreFailed;
        DimmVoltage(SMBusPawnIO bus,byte hub,string slot,byte[] spd) {
            this.bus=bus;this.slot=slot;address=(byte)(0x48+(hub&7));bank=spd[198];code=spd[199];
        }
        internal static bool Supported(byte[] spd) {
            if(spd==null||spd.Length!=1024||spd[2]!=0x12)return false;
            int form=spd[3]&15, vendor=spd[199]&127;
            return (form==2||form==3) && (spd[200]&0x8f)==0x82 && spd[198]!=255 && vendor!=0 && vendor!=127;
        }
        internal static DimmVoltage Identify(SMBusInterface bus,byte hub,string slot,byte[] checkedSpd) {
            var physical=bus as SMBusPawnIO;
            return physical!=null && hub>=0x50 && hub<=0x57 && Supported(checkedSpd)
                ? new DimmVoltage(physical,hub,slot,checkedSpd):null;
        }
        static readonly string[] Rails={"VDD","VDDQ","VPP"};
        static readonly byte[] Inputs={0,2,3}; // SWA, SWB, SWC
        static void Settle() {
            var timer=Stopwatch.StartNew();
            do{Thread.Sleep(10);}while(timer.ElapsedMilliseconds<9);
        }
        // The only writable byte is the ADC input selector (R30), never a rail set point.
        // False means restoration could not be verified: stop using this descriptor until rediscovery.
        internal static bool Sample(Frame f,string slot,byte bank,byte code,Func<byte,int> read,Func<byte,bool> select,Action settle) {
            int b=read(0x3C),c=read(0x3D);
            if(b<0||b>254||c<=0||c>=255||(b&127)!=(bank&127)||(c&127)!=(code&127))return true;
            int original=read(0x30);
            if(original<0||original>=255)return true;
            var values=new double[Rails.Length];bool restored=false;
            try {
                for(int i=0;i<Rails.Length;++i){
                    byte setting=(byte)(0x80|(Inputs[i]<<3)|(original&7));
                    if(!select(setting))break;
                    settle();
                    if(read(0x30)!=setting)break;
                    int raw=read(0x31);
                    if(read(0x30)!=setting)break;
                    double v=raw*0.015;
                    if(raw>0 && raw<255 && v>=0.3 && v<=2.6)values[i]=v;
                }
            } catch(Exception) { /* Report only completed measurements. */ }
            finally {
                try{restored=select((byte)original)&&read(0x30)==original;}catch(Exception){}
            }
            if(restored)for(int i=0;i<Rails.Length && f.channels.Count<384;++i)
                if(values[i]>0)f.channels.Add(new Channel{owner="pmic5100",device=slot,name="",key=Rails[i],unit="V",value=values[i]});
            return restored;
        }
        internal void Read(Frame f) {
            if(restoreFailed)return;
            // The inventory worker is finished before this call. RAMSPDToolkit takes this same
            // reentrant Windows mutex for individual transfers; hold it across selector/ADC/restore.
            try {using(var guard=Mutex.OpenExisting(@"Global\Access_SMBUS.HTP.Method",MutexRights.Synchronize|MutexRights.Modify)){
                bool held=false;
                try {
                    try{held=guard.WaitOne(5);}catch(AbandonedMutexException){held=true;return;}
                    if(held)restoreFailed=!Sample(f,slot,bank,code,k=>bus.i2c_smbus_read_byte_data(address,k),
                        v=>bus.i2c_smbus_write_byte_data(address,0x30,v)==0,Settle);
                }finally{if(held)guard.ReleaseMutex();}
            }}catch(Exception){}
        }
    }
}
