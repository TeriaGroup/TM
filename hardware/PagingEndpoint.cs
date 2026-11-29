using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;

namespace TM.Hardware {
    internal static class PagingEndpoint {
        internal const int Capacity=256*1024;
        [DefaultDllImportSearchPaths(DllImportSearchPath.AssemblyDirectory | DllImportSearchPath.System32)]
        [DllImport("TM.CpuMonitor.dll", ExactSpelling=true)]
        static extern UIntPtr TmCapturePaging([Out] byte[] output, UIntPtr capacity);
        [DefaultDllImportSearchPaths(DllImportSearchPath.AssemblyDirectory | DllImportSearchPath.System32)]
        [DllImport("TM.CpuMonitor.dll", ExactSpelling=true)]
        internal static extern void TmStopPaging();
        internal static ArraySegment<byte> Capture(byte[] data) {
            ulong size=TmCapturePaging(data,(UIntPtr)(uint)data.Length).ToUInt64();
            return new ArraySegment<byte>(data,0,size<=(ulong)data.Length?(int)size:0);
        }
        internal static void Run(WaitHandle stop) {
            try {
                var data=new byte[Capacity-8];
                try {
                    SensorEndpoint.RunBytes(@"Global\Dufa.TM.Paging.v1",true,stop,()=>true,Capacity,()=>Capture(data),TmStopPaging);
                } finally {TmStopPaging();}
            } catch(IOException) {} catch(UnauthorizedAccessException) {} catch(WaitHandleCannotBeOpenedException) {}
              catch(DllNotFoundException) {} catch(EntryPointNotFoundException) {} catch(BadImageFormatException) {}
        }
    }
}
