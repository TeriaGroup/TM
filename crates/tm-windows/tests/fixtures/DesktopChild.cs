using System;
using System.Diagnostics;
using System.IO;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Threading;

// A windowless integration-test child. It records its own level; it executes no commands.
internal static class DesktopChild {
    static int Main(string[] args) {
        if(args.Length!=2 || !args[0].StartsWith(@"Local\Dufa.TM.DesktopTest.",StringComparison.Ordinal) ||
           args[1]!="тест с пробелом")return 2;
        bool admin=new WindowsPrincipal(WindowsIdentity.GetCurrent()).IsInRole(WindowsBuiltInRole.Administrator);
        File.WriteAllText(Path.Combine(AppDomain.CurrentDomain.BaseDirectory,"observed.txt"),
            Process.GetCurrentProcess().Id+"\n"+(admin?"admin":"regular"));
        using(var done=EventWaitHandle.OpenExisting(args[0],EventWaitHandleRights.Modify)) done.Set();
        return 0;
    }
}
