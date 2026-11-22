using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.Cryptography;

namespace TM.Hardware {
    internal struct ThermalRead {
        internal long[] Values;
        internal int Error;
    }
    internal interface IDieReader : IDisposable {
        ThermalRead Die(NvidiaThermals.Board board);
        ThermalRead Memory(NvidiaThermals.Board board);
    }

    // The service owns the signed image, both operations and the adapter inventory.
    // There is no interface for choosing a module, register, operation or output size.
    internal sealed class NvidiaModule : IDieReader {
        internal const string Digest="2a51262b7215bf3ea82c0f507bc4af50243141f82542dfe611a885c71ce2629a";
        const int ImageSize=20796;
        [DllImport("kernel32.dll",CharSet=CharSet.Unicode,ExactSpelling=true,SetLastError=true)]
        static extern IntPtr LoadLibraryExW(string path,IntPtr file,uint flags);
        [DllImport("kernel32.dll",CharSet=CharSet.Ansi,ExactSpelling=true)]
        static extern IntPtr GetProcAddress(IntPtr library,string name);
        [DllImport("kernel32.dll",ExactSpelling=true)] static extern bool FreeLibrary(IntPtr library);
        [UnmanagedFunctionPointer(CallingConvention.Winapi,SetLastError=true)] delegate bool OpenFn(out IntPtr session);
        [UnmanagedFunctionPointer(CallingConvention.Winapi,SetLastError=true)] delegate bool LoadFn(IntPtr session,[In]byte[] image,UIntPtr bytes);
        [UnmanagedFunctionPointer(CallingConvention.Winapi,CharSet=CharSet.Ansi,SetLastError=true)]
        delegate bool ExecuteFn(IntPtr session,string name,[In]long[] input,UIntPtr inCount,[Out]long[] output,UIntPtr outCount,out UIntPtr returned);
        [UnmanagedFunctionPointer(CallingConvention.Winapi)] delegate bool CloseFn(IntPtr session);
        IntPtr library,session;
        ExecuteFn execute;
        CloseFn close;

        T Bind<T>(string name) where T:class {
            IntPtr p=GetProcAddress(library,name);
            return p==IntPtr.Zero?null:Marshal.GetDelegateForFunctionPointer(p,typeof(T)) as T;
        }
        internal static byte[] SignedImage() {
            using(var s=typeof(NvidiaModule).Assembly.GetManifestResourceStream("TM.Nvidia.bin")) {
                if(s==null || s.Length!=ImageSize) return null;
                using(var copy=new MemoryStream(ImageSize)) using(var sha=SHA256.Create()) {
                    s.CopyTo(copy);
                    var image=copy.ToArray();
                    return BitConverter.ToString(sha.ComputeHash(image)).Replace("-","").ToLowerInvariant()==Digest ? image : null;
                }
            }
        }
        internal static IDieReader Open(out string state,out int error) {
            var client=new NvidiaModule();
            bool owned=false;
            error=0;state="module-invalid";
            try {
                var image=SignedImage();
                if(image==null) return null;
                string programFiles=Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles);
                state="client-missing";
                if(String.IsNullOrEmpty(programFiles)||!Path.IsPathRooted(programFiles))return null;
                // This x64 client is installed by the unmodified PawnIO setup in the TM bundle.
                client.library=LoadLibraryExW(Path.Combine(programFiles,"PawnIO","PawnIOLib.dll"),IntPtr.Zero,0x800);
                if(client.library==IntPtr.Zero){
                    error=Marshal.GetLastWin32Error();
                    if(error==5)state="access-denied";
                    else if(error==193 || error==127)state="client-incompatible";
                    else if(error!=2 && error!=3 && error!=126)state="open-failed";
                    return null;
                }
                var open=client.Bind<OpenFn>("pawnio_open_win32");
                var load=client.Bind<LoadFn>("pawnio_load_win32");
                client.execute=client.Bind<ExecuteFn>("pawnio_execute_win32");
                client.close=client.Bind<CloseFn>("pawnio_close_win32");
                if(open==null || load==null || client.execute==null || client.close==null){state="client-incompatible";return null;}
                IntPtr handle;
                if(!open(out handle)){error=Marshal.GetLastWin32Error();state=error==5?"access-denied":"open-failed";return null;}
                if(handle==IntPtr.Zero || handle==new IntPtr(-1)){state="open-failed";error=6;return null;}
                client.session=handle;
                if(!load(handle,image,new UIntPtr((uint)image.Length))){error=Marshal.GetLastWin32Error();state="module-rejected";return null;}
                state="ready";owned=true;return client;
            } finally {if(!owned)client.Dispose();}
        }
        ThermalRead Read(NvidiaThermals.Board b,string name,uint count) {
            var values=new long[count];UIntPtr used;
            // Sizes and the return count are in ULONG64 elements, not bytes (PawnIOLib.h).
            if(!execute(session,name,new long[]{b.Bus,b.Device,b.Function},new UIntPtr(3),values,new UIntPtr(count),out used)) {
                int error=Marshal.GetLastWin32Error();
                return new ThermalRead{Error=error==0?31:error};
            }
            return new ThermalRead{Values=used.ToUInt64()==count?values:null};
        }
        public ThermalRead Die(NvidiaThermals.Board b){return Read(b,"ioctl_read_thermal_registers",6);}
        public ThermalRead Memory(NvidiaThermals.Board b){return Read(b,"ioctl_read_memory_temperatures",50);}
        public void Dispose(){
            if(session!=IntPtr.Zero){close(session);session=IntPtr.Zero;}
            if(library!=IntPtr.Zero){FreeLibrary(library);library=IntPtr.Zero;}
        }
    }
}
