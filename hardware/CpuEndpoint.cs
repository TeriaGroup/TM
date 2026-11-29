using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;

namespace TM.Hardware {
    internal static class CpuEndpoint {
        internal const int Capacity = 1024 * 1024;

        [DefaultDllImportSearchPaths(DllImportSearchPath.AssemblyDirectory | DllImportSearchPath.System32)]
        [DllImport("TM.CpuMonitor.dll", ExactSpelling=true)]
        static extern UIntPtr TmCaptureCpu([Out] byte[] data, UIntPtr capacity);

        internal static ArraySegment<byte> Capture(byte[] data) {
            ulong size = TmCaptureCpu(data,(UIntPtr)(uint)data.Length).ToUInt64();
            return new ArraySegment<byte>(data,0,size <= (ulong)data.Length ? (int)size : 0);
        }

        internal static void Run(WaitHandle stop) {
            var data = new byte[Capacity-8];
            try {
                SensorEndpoint.RunBytes(@"Global\Dufa.TM.Cpu.v1",true,stop,()=>true,Capacity,()=>Capture(data));
            } catch(IOException) {} catch(UnauthorizedAccessException) {} catch(WaitHandleCannotBeOpenedException) {}
              catch(DllNotFoundException) {} catch(EntryPointNotFoundException) {} catch(BadImageFormatException) {}
        }
    }
}
