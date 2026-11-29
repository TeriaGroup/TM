using System;

namespace TM.Hardware {
    internal struct ThermalRead {
        internal long[] Values;
        internal int Error;
    }
    internal interface IDieReader : IDisposable {
        ThermalRead Die(NvidiaThermals.Board board);
        ThermalRead Memory(NvidiaThermals.Board board);
    }
    internal sealed class NvidiaModule : IDieReader {
        readonly PawnSensorModule client;
        NvidiaModule(PawnSensorModule client){this.client=client;}
        internal static byte[] SignedImage(){
            return PawnSensorModule.SignedImage(typeof(NvidiaModule).Assembly,"TM.Nvidia.bin",20796,
                "2a51262b7215bf3ea82c0f507bc4af50243141f82542dfe611a885c71ce2629a");
        }
        internal static IDieReader Open(out string state,out int error){
            var client=PawnSensorModule.Open(SignedImage(),out state,out error);
            return client==null?null:new NvidiaModule(client);
        }
        ThermalRead Read(NvidiaThermals.Board b,string op,uint count){
            int error;
            var values=client.Read(op,new long[]{b.Bus,b.Device,b.Function},count,out error);
            return new ThermalRead{Values=values,Error=error};
        }
        public ThermalRead Die(NvidiaThermals.Board b){return Read(b,"ioctl_read_thermal_registers",6);}
        public ThermalRead Memory(NvidiaThermals.Board b){return Read(b,"ioctl_read_memory_temperatures",50);}
        public void Dispose(){client.Dispose();}
    }
}
