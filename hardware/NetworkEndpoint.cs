using System;
using System.Runtime.InteropServices;
using System.Threading;

namespace TM.Hardware {
    internal static class NetworkEndpoint {
        internal const int Capacity=256*1024;
        [DefaultDllImportSearchPaths(DllImportSearchPath.AssemblyDirectory | DllImportSearchPath.System32)]
        [DllImport("TM.CpuMonitor.dll", ExactSpelling=true)]
        static extern UIntPtr TmCaptureNetwork([Out] byte[] output, UIntPtr capacity);
        [DefaultDllImportSearchPaths(DllImportSearchPath.AssemblyDirectory | DllImportSearchPath.System32)]
        [DllImport("TM.CpuMonitor.dll", ExactSpelling=true)]
        internal static extern void TmStopNetwork();
        internal static ArraySegment<byte> Capture(byte[] data) {
            ulong size=TmCaptureNetwork(data,(UIntPtr)(uint)data.Length).ToUInt64();
            return new ArraySegment<byte>(data,0,size<=(ulong)data.Length?(int)size:0);
        }
        internal static void Run(WaitHandle stop) {
            var data=new byte[Capacity-8];
            try {
                SensorEndpoint.RunService(stop,()=>{
                    try {
                        SensorEndpoint.RunBytes(@"Global\Dufa.TM.Network.v1",true,stop,()=>true,Capacity,()=>Capture(data),TmStopNetwork);
                    } finally {TmStopNetwork();}
                });
            } catch(DllNotFoundException) {} catch(EntryPointNotFoundException) {} catch(BadImageFormatException) {}
        }
    }
}
