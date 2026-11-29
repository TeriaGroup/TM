using System;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Reflection;
using System.Windows.Forms;

[assembly: AssemblyTitle("TM — ярлык диспетчера задач")]
[assembly: AssemblyCompany("DUFA14")]

namespace TM.Setup {
    // Launched only by the opt-in personal Start shortcut. Never accepts a path or forwards arguments.
    internal static class Launcher {
        internal static void Open(string programs,string system,Func<string,bool> exists,Action<string> start) {
            if(!Path.IsPathRooted(system))throw new IOException("Не найден системный каталог Windows.");
            if(Path.IsPathRooted(programs)) {
                var tm=Path.Combine(programs,"TM Task Manager","task-manager.exe");
                if(exists(tm))try {start(tm);return;}
                catch(Win32Exception e) {
                    // Also covers removal between the existence check and CreateProcess.
                    if(e.NativeErrorCode!=2 && e.NativeErrorCode!=3 && e.NativeErrorCode!=193)throw;
                }
            }
            start(Path.Combine(system,"Taskmgr.exe"));
        }
        [STAThread]
        static int Main(string[] args) {
            if(args.Length!=0)return 2;
            try {
                Open(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),Environment.SystemDirectory,
                    File.Exists,p=>{using(Process.Start(new ProcessStartInfo(p){UseShellExecute=true,WorkingDirectory=Path.GetDirectoryName(p)})){}});
                return 0;
            } catch(Exception e) {
                MessageBox.Show("Не удалось открыть диспетчер задач. Попробуйте Ctrl+Shift+Esc.\n\n"+e.Message,
                    "Диспетчер задач TM",MessageBoxButtons.OK,MessageBoxIcon.Error);
                return 1;
            }
        }
    }
}
