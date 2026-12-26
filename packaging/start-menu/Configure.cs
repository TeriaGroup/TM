using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text;
using System.Windows.Forms;

#if !CONTRACT
[assembly: AssemblyTitle("TM - personal shortcut setup")]
#endif

namespace TM.Setup {
    internal static class Configure {
        // Only the personal shortcut product family; never the machine app or its driver.
        const string MenuFamily="{AA49CE1F-2568-4B7F-8316-F4F48ED37644}";
        [DllImport("msi.dll",CharSet=CharSet.Unicode,ExactSpelling=true)]
        static extern uint MsiEnumRelatedProductsW(string family,uint reserved,uint index,StringBuilder product);
        [DllImport("msi.dll",CharSet=CharSet.Unicode,ExactSpelling=true)]
        static extern uint MsiGetProductInfoExW(string product,string sid,uint context,string property,StringBuilder value,ref uint size);

        static List<Guid> PersonalProducts() {
            var result=new List<Guid>();
            for(uint i=0;;++i){
                var name=new StringBuilder(39);var rc=MsiEnumRelatedProductsW(MenuFamily,0,i,name);
                if(rc==259)return result;
                if(rc!=0)throw new Win32Exception((int)rc);
                Guid id=Guid.ParseExact(name.ToString(),"B");
                foreach(uint context in new uint[]{1,2}) { // user-managed / user-unmanaged, current SID
                    uint chars=0;
                    rc=MsiGetProductInfoExW(name.ToString(),null,context,"VersionString",null,ref chars);
                    if(rc==0||rc==234){result.Add(id);break;}
                    if(rc!=1605)throw new Win32Exception((int)rc);
                }
            }
        }
        static bool Occupied(string path){
            try{File.GetAttributes(path);return true;}
            catch(FileNotFoundException){return false;}
            catch(DirectoryNotFoundException){return false;}
        }
        internal static void Apply(bool enable,List<Guid> owned,bool occupied,string package,Action<string> run) {
            if(enable) {
                if(owned.Count==0 && occupied)throw new IOException("Your personal menu already has its own Task Manager shortcut. It is kept unchanged.");
                run("/i \""+package+"\" TM_APPLY=1 /qb /norestart");
            } else foreach(var id in owned)run("/x "+id.ToString("B")+" /qb /norestart");
        }
        [STAThread]
        static int Main(string[] args) {
            if(args.Length!=1 || (args[0]!="0" && args[0]!="1"))return 2;
            bool enable=args[0]=="1";
            try {
                string pf=Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles);
                string programs=Environment.GetFolderPath(Environment.SpecialFolder.Programs,Environment.SpecialFolderOption.DoNotVerify);
                if(!Path.IsPathRooted(pf)||!Path.IsPathRooted(programs))throw new IOException("Windows did not provide the installation folders.");
                string link=Path.Combine(programs,@"System Tools\Task Manager.lnk");
                string package=Path.Combine(pf,@"TM Task Manager\setup\TM-StartMenu.msi");
                Apply(enable,PersonalProducts(),Occupied(link),package,arguments=>{
                    var start=new ProcessStartInfo(Path.Combine(Environment.SystemDirectory,"msiexec.exe"),arguments) {
                        UseShellExecute=false, WorkingDirectory=Environment.SystemDirectory
                    };
                    using(var p=Process.Start(start)){p.WaitForExit();if(p.ExitCode!=0 && p.ExitCode!=3010)throw new Win32Exception(p.ExitCode);}
                });
                if((PersonalProducts().Count!=0)!=enable || enable && !File.Exists(link))
                    throw new IOException("Failed to confirm the personal shortcut change.");
                MessageBox.Show(enable?"The personal Task Manager shortcut now opens TM.":
                    Occupied(link)?"Your custom personal shortcut is kept.":
                    "The TM personal shortcut was removed. The system launch mode is unchanged.","Start menu launch",MessageBoxButtons.OK,MessageBoxIcon.Information);
                return 0;
            } catch(Exception e) {
                MessageBox.Show("Failed to apply the Start menu mode.\n\n"+e.Message,"TM Task Manager",MessageBoxButtons.OK,MessageBoxIcon.Error);
                return 1;
            }
        }
    }
}
